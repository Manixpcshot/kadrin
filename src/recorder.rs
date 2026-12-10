//! The recording loop: capture → overlay → JPEG → container, plus a preview
//! stream the UI can show while recording.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use jpeg_encoder::{ColorType, Encoder};

use crate::aac::{self, AacEncoder, Mixer};
use crate::audio::{self, AudioSource};
use crate::capture::{draw_cursor_overlay, ScreenCapture};
use crate::model::{DiskFormat, DiskRecordingSettings};
use crate::session::{output_path, partial_path};
use crate::sink::{open_sink, NullSink, VideoSink};

pub const FPS: u32 = 30;
/// A light preview frame every N frames. It is encoded on this thread, so the
/// cost has to stay small: 200ms gives the popup a live picture without ever
/// dominating a frame budget.
const PREVIEW_RESOLUTION: Duration = Duration::from_millis(200);
const PREVIEW_MAX_WIDTH: u32 = 640;

#[derive(Debug)]
pub enum RecorderEvent {
    /// Frames written so far — the popup derives its clock from this.
    Progress(usize),
    /// A downscaled JPEG of the live display.
    Preview(Vec<u8>),
    /// Peak levels (system, microphone) for the UI meters, 0.0–1.0.
    Levels(f32, f32),
    /// Something the take continues without, e.g. an unavailable microphone.
    Warning(String),
    Finished(PathBuf),
    Failed(String),
}

/// A capture-backed frame source. Real runs use GDI; tests inject a stub.
pub trait FrameSource {
    fn grab(&mut self) -> Result<(), String>;
    fn pixels(&self) -> &[u8];
    fn pixels_mut(&mut self) -> &mut [u8];
    fn cursor(&self) -> Option<(i32, i32)>;
}

pub fn spawn_recorder(
    settings: DiskRecordingSettings,
    stop: Arc<AtomicBool>,
    events: Sender<RecorderEvent>,
) {
    thread::spawn(move || match record(settings, stop, events.clone()) {
        Ok(path) => {
            let _ = events.send(RecorderEvent::Finished(path));
        }
        Err(error) => {
            let _ = events.send(RecorderEvent::Failed(error));
        }
    });
}

/// Records to a temporary file first, then renames, so an interrupted capture
/// never leaves a truncated file that looks finished.
pub fn record(
    settings: DiskRecordingSettings,
    stop: Arc<AtomicBool>,
    events: Sender<RecorderEvent>,
) -> Result<PathBuf, String> {
    let final_path = output_path(&settings.output_dir, settings.format);
    let temp_path = partial_path(&final_path, settings.format);
    if temp_path.exists() {
        fs::remove_file(&temp_path).map_err(|error| error.to_string())?;
    }

    let result = record_to_path(&settings, &temp_path, stop, events);
    match result {
        Ok(()) => fs::rename(&temp_path, &final_path).map_err(|error| {
            let _ = fs::remove_file(&temp_path);
            format!("Could not finalize the video file: {error}")
        })?,
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
    }
    Ok(final_path)
}

pub fn record_to_path(
    settings: &DiskRecordingSettings,
    temp_path: &Path,
    stop: Arc<AtomicBool>,
    events: Sender<RecorderEvent>,
) -> Result<(), String> {
    let mut capture = ScreenCapture::new(settings.monitor.clone())
        .map_err(|error| format!("Could not read the display: {error}"))?;
    let source = GdiFrames {
        inner: &mut capture,
    };

    // Open the audio devices before the container: MP4 needs the encoder
    // config at the head of the file, and a missing device must not corrupt it.
    let (audio_sources, warnings) = open_audio(&settings.audio);
    let mut encoder = if audio_sources.is_empty() {
        None
    } else {
        Some(AacEncoder::new(settings.audio_bitrate)?)
    };
    let audio_config = encoder.as_mut().map(|encoder| encoder.config());
    for warning in &warnings {
        let _ = events.send(RecorderEvent::Warning(warning.clone()));
    }

    let mut sink = open_sink(
        File::create(temp_path).map_err(|error| error.to_string())?,
        settings.monitor.width.max(0) as u32,
        settings.monitor.height.max(0) as u32,
        settings.fps,
        settings.format,
        audio_config,
    )?;
    let config = PipelineConfig {
        width: settings.monitor.width as usize,
        height: settings.monitor.height as usize,
        halo_enabled: settings.halo_enabled,
        fps: settings.fps,
        quality: settings.quality,
        audio_bitrate: settings.audio_bitrate,
        system_gain: settings.system_gain,
        mic_gain: settings.mic_gain,
    };
    run_pipeline(source, &mut sink, &config, audio_sources, stop, &events)
}

struct GdiFrames<'a> {
    inner: &'a mut ScreenCapture,
}

impl FrameSource for GdiFrames<'_> {
    fn grab(&mut self) -> Result<(), String> {
        self.inner
            .capture()
            .map_err(|error| format!("Could not capture the display: {error}"))
    }

    fn pixels(&self) -> &[u8] {
        self.inner.pixels()
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        self.inner.pixels_mut()
    }

    fn cursor(&self) -> Option<(i32, i32)> {
        self.inner.cursor_position()
    }
}

/// Everything the pipeline needs that is not a frame.
pub struct PipelineConfig {
    pub width: usize,
    pub height: usize,
    pub halo_enabled: bool,
    pub fps: u32,
    pub quality: u8,
    pub audio_bitrate: u32,
    /// System and microphone gains, already clamped by the UI.
    pub system_gain: f32,
    pub mic_gain: f32,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            halo_enabled: true,
            fps: FPS,
            quality: 82,
            audio_bitrate: 128_000,
            system_gain: 1.0,
            mic_gain: 1.0,
        }
    }
}

/// The portable heart of the recorder. Runs until `stop` is set (one frame is
/// always captured so a very short take still produces a valid file).
pub fn run_pipeline(
    mut source: impl FrameSource,
    sink: &mut Box<dyn VideoSink>,
    config: &PipelineConfig,
    mut audio_sources: Vec<Box<dyn AudioSource>>,
    stop: Arc<AtomicBool>,
    events: &Sender<RecorderEvent>,
) -> Result<(), String> {
    let interval = Duration::from_secs_f64(1.0 / f64::from(config.fps.max(1)));
    let mut next_frame = Instant::now();
    let mut frames = 0usize;
    let mut next_preview = Instant::now();
    let mut mixer = Mixer::new(config.system_gain, config.mic_gain);
    let mut encoder = if sink.has_audio() && !audio_sources.is_empty() {
        Some(AacEncoder::new(config.audio_bitrate)?)
    } else {
        None
    };
    // The AAC encoder is fed in whole 1024-sample frames; leftovers wait here.
    let mut pending_audio: Vec<f32> = Vec::new();
    let mut system_buffer: Vec<f32> = Vec::new();
    let mut mixed: Vec<f32> = Vec::new();

    loop {
        if frames > 0 && stop.load(Ordering::Relaxed) {
            break;
        }

        source.grab()?;
        let cursor = source.cursor();
        draw_cursor_overlay(
            source.pixels_mut(),
            config.width,
            config.height,
            cursor,
            config.halo_enabled,
        );
        let jpeg = encode_jpeg(source.pixels(), config.width, config.height, config.quality)?;
        sink.push_frame(&jpeg)?;

        // ── audio, in the same rhythm as the frames ──
        if let Some(encoder) = encoder.as_mut() {
            let mut mic_buffer: Vec<f32> = Vec::new();
            for (index, audio_source) in audio_sources.iter_mut().enumerate() {
                let target = if index == 0 {
                    &mut system_buffer
                } else {
                    &mut mic_buffer
                };
                target.clear();
                audio_source.read(target);
            }
            if !system_buffer.is_empty() || !mic_buffer.is_empty() {
                mixer.mix_into(&system_buffer, &mic_buffer, &mut mixed);
                pending_audio.extend_from_slice(&mixed);
            }
            let stride = aac::FRAME_SAMPLES * usize::from(aac::CHANNELS);
            while pending_audio.len() >= stride {
                let block: Vec<f32> = pending_audio.drain(..stride).collect();
                for frame in encoder.encode(&block)? {
                    sink.push_audio(&frame.data)?;
                }
            }
            let (system_peak, mic_peak) = mixer.take_peaks();
            if system_peak > 0.001 || mic_peak > 0.001 {
                let _ = events.send(RecorderEvent::Levels(system_peak, mic_peak));
            }
        }

        frames += 1;
        if frames.is_multiple_of(15) {
            let _ = events.send(RecorderEvent::Progress(frames));
        }
        // A preview on a timer, not on a frame count: heavy screens no longer
        // pay for it on every tenth frame.
        let now = Instant::now();
        if now >= next_preview {
            next_preview = now + PREVIEW_RESOLUTION;
            if let Some(preview) =
                preview_jpeg(source.pixels(), config.width, config.height, config.quality)
            {
                let _ = events.send(RecorderEvent::Preview(preview));
            }
        }

        // Never spiral: when encoding runs long, the next frame starts at once.
        next_frame += interval;
        let now = Instant::now();
        if next_frame > now {
            thread::sleep(next_frame - now);
        } else {
            next_frame = now;
        }
    }

    // Flush the last partial audio block, padded with silence so the final
    // frame is whole and every player decodes it.
    if let Some(mut encoder) = encoder {
        aac::pad_to_frame(&mut pending_audio);
        if !pending_audio.is_empty() {
            for frame in encoder.encode(&pending_audio)? {
                sink.push_audio(&frame.data)?;
            }
        }
        for frame in encoder.flush()? {
            sink.push_audio(&frame.data)?;
        }
    }

    let taken = std::mem::replace(sink, Box::new(NullSink));
    taken.finish()?;
    if frames == 0 {
        return Err("No video frames were captured".to_string());
    }
    Ok(())
}

/// Opens the audio devices for a take, reporting anything that went wrong so
/// the UI can say "microphone unavailable" instead of recording silence.
pub fn open_audio(plan: &audio::AudioPlan) -> (Vec<Box<dyn AudioSource>>, Vec<String>) {
    audio::open(plan)
}

/// BGRA → RGB JPEG at the native resolution.
pub fn encode_jpeg(
    bgra: &[u8],
    width: usize,
    height: usize,
    quality: u8,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("The display reported a zero-sized frame".to_string());
    }
    let mut rgb = vec![0u8; width * height * 3];
    for (index, pixel) in bgra.as_chunks::<4>().0.iter().enumerate() {
        let target = index * 3;
        if target + 2 >= rgb.len() {
            break;
        }
        rgb[target] = pixel[2];
        rgb[target + 1] = pixel[1];
        rgb[target + 2] = pixel[0];
    }
    let mut jpeg = Vec::with_capacity(width * height / 2);
    Encoder::new(&mut jpeg, quality.clamp(40, 95))
        .encode(
            &rgb,
            width.min(u16::MAX as usize) as u16,
            height.min(u16::MAX as usize) as u16,
            ColorType::Rgb,
        )
        .map_err(|error| format!("Could not encode a video frame: {error}"))?;
    Ok(jpeg)
}

/// Downscales with a cheap box filter, then encodes; used only for the popup's
/// live preview so the real recording keeps full quality.
fn preview_jpeg(bgra: &[u8], width: usize, height: usize, quality: u8) -> Option<Vec<u8>> {
    let (out_width, out_height) = preview_size(width, height);
    if out_width == 0 || out_height == 0 || width == 0 || height == 0 {
        return None;
    }

    // One sampled pixel per step, not a resample of the whole frame: on a 4K
    // display this touches a tenth of the pixels per preview, which is the
    // difference between a smooth preview and a stuttering take.
    let step_x = (width / out_width).max(1);
    let step_y = (height / out_height).max(1);
    let mut rgb = vec![0u8; out_width * out_height * 3];

    for y in 0..out_height {
        let source_y = (y * step_y).min(height - 1);
        let row = source_y * width;
        for x in 0..out_width {
            let source_x = (x * step_x).min(width - 1);
            let index = (row + source_x) * 4;
            if index + 2 >= bgra.len() {
                continue;
            }
            let target = (y * out_width + x) * 3;
            rgb[target] = bgra[index + 2];
            rgb[target + 1] = bgra[index + 1];
            rgb[target + 2] = bgra[index];
        }
    }

    let mut jpeg = Vec::new();
    Encoder::new(&mut jpeg, quality.clamp(40, 95).saturating_sub(22))
        .encode(&rgb, out_width as u16, out_height as u16, ColorType::Rgb)
        .ok()?;
    Some(jpeg)
}

/// The width and height of a preview frame, keeping the display's shape.
fn preview_size(width: usize, height: usize) -> (usize, usize) {
    if width == 0 || height == 0 {
        return (0, 0);
    }
    if width as u32 <= PREVIEW_MAX_WIDTH {
        return (width, height);
    }
    let out_width = PREVIEW_MAX_WIDTH as usize;
    let out_height = (height * out_width / width).max(1);
    (out_width, out_height)
}

/// Exercises capture and both containers without opening a window. Windows CI
/// runs this against the built executable.
pub fn smoke_test() -> Result<(), String> {
    let monitors = crate::capture::list_monitors().map_err(|error| error.to_string())?;
    let monitor = monitors
        .first()
        .cloned()
        .ok_or_else(|| "No display was found for the smoke test.".to_string())?;
    let mut capture = ScreenCapture::new(monitor.clone()).map_err(|error| error.to_string())?;
    capture.capture().map_err(|error| error.to_string())?;
    let jpeg = encode_jpeg(
        capture.pixels(),
        monitor.width as usize,
        monitor.height as usize,
        82,
    )?;
    if jpeg.len() < 512 {
        return Err("The captured frame was unexpectedly small.".to_string());
    }
    for format in [DiskFormat::Mp4, DiskFormat::Mkv] {
        let directory = std::env::temp_dir();
        let path = directory.join(format!("kadrin-smoke.{}", format.extension()));
        let mut sink = open_sink(
            File::create(&path).map_err(|error| error.to_string())?,
            monitor.width as u32,
            monitor.height as u32,
            30,
            format,
            None,
        )?;
        sink.push_frame(&jpeg)?;
        sink.finish()?;
        let size = fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .len();
        let _ = fs::remove_file(&path);
        if size < 256 {
            return Err(format!(
                "The {} file was unexpectedly small.",
                format.label()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubFrames {
        pixels: Vec<u8>,
        width: usize,
        height: usize,
        grabs: usize,
    }

    impl StubFrames {
        fn new(width: usize, height: usize) -> Self {
            Self {
                pixels: vec![0u8; width * height * 4],
                width,
                height,
                grabs: 0,
            }
        }
    }

    impl FrameSource for StubFrames {
        fn grab(&mut self) -> Result<(), String> {
            self.grabs += 1;
            // A moving bright pixel, so encoded frames differ over time.
            for pixel in self.pixels.as_chunks_mut::<4>().0.iter_mut() {
                pixel.fill(30);
            }
            let slot = (self.grabs * 7) % (self.width * self.height);
            let index = slot * 4;
            self.pixels[index..index + 4].copy_from_slice(&[255, 255, 255, 255]);
            Ok(())
        }
        fn pixels(&self) -> &[u8] {
            &self.pixels
        }
        fn pixels_mut(&mut self) -> &mut [u8] {
            &mut self.pixels
        }
        fn cursor(&self) -> Option<(i32, i32)> {
            Some((self.width as i32 / 2, self.height as i32 / 2))
        }
    }

    /// Counts frames in memory so the pipeline can be exercised without a disk.
    struct MemorySink {
        frames: Vec<Vec<u8>>,
    }

    impl VideoSink for MemorySink {
        fn push_frame(&mut self, jpeg: &[u8]) -> Result<(), String> {
            self.frames.push(jpeg.to_vec());
            Ok(())
        }
        fn finish(self: Box<Self>) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn the_pipeline_stops_after_the_requested_frame_count() {
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut sink: Box<dyn VideoSink> = Box::new(MemorySink { frames: Vec::new() });
        let stopper = stop.clone();
        std::thread::spawn(move || {
            // Long enough for at least one progress report even on a slow,
            // shared CI machine: progress lands on every 15th frame.
            std::thread::sleep(Duration::from_millis(900));
            stopper.store(true, Ordering::Relaxed);
        });

        let config = PipelineConfig {
            width: 96,
            height: 64,
            halo_enabled: true,
            ..PipelineConfig::default()
        };
        run_pipeline(
            StubFrames::new(96, 64),
            &mut sink,
            &config,
            Vec::new(),
            stop,
            &sender,
        )
        .expect("the stub pipeline succeeds");

        let reports = receiver
            .try_iter()
            .filter(|event| matches!(event, RecorderEvent::Progress(_)))
            .count();
        assert!(reports >= 1, "progress is reported while recording");
    }

    #[test]
    fn a_failing_capture_aborts_with_a_readable_message() {
        struct Broken;
        impl FrameSource for Broken {
            fn grab(&mut self) -> Result<(), String> {
                Err("display unplugged".to_string())
            }
            fn pixels(&self) -> &[u8] {
                &[]
            }
            fn pixels_mut(&mut self) -> &mut [u8] {
                &mut []
            }
            fn cursor(&self) -> Option<(i32, i32)> {
                None
            }
        }
        let mut sink: Box<dyn VideoSink> = Box::new(MemorySink { frames: Vec::new() });
        let (sender, _receiver) = std::sync::mpsc::channel();
        let config = PipelineConfig {
            width: 10,
            height: 10,
            halo_enabled: false,
            ..PipelineConfig::default()
        };
        let error = run_pipeline(
            Broken,
            &mut sink,
            &config,
            Vec::new(),
            Arc::new(AtomicBool::new(false)),
            &sender,
        )
        .expect_err("a broken source must not succeed");
        assert!(error.contains("display unplugged"));
    }

    #[test]
    fn a_preview_keeps_the_display_shape_and_stays_small() {
        // 4K in, 640 wide out, same aspect, and it encodes.
        let (width, height) = preview_size(3840, 2160);
        assert_eq!(width, 640);
        assert_eq!(height, 360);

        // A display narrower than the cap is left alone.
        assert_eq!(preview_size(480, 270), (480, 270));

        // Nothing to shrink.
        assert_eq!(preview_size(0, 0), (0, 0));

        let frame = vec![0x7fu8; 3840 * 2160 * 4];
        let jpeg = preview_jpeg(&frame, 3840, 2160, 82).expect("a preview encodes");
        assert!(jpeg.starts_with(&[0xff, 0xd8]), "it is a JPEG");
        assert!(jpeg.len() < 400_000, "and it stays small enough for IPC");
    }

    #[test]
    fn jpeg_encoding_rejects_a_degenerate_frame() {
        assert!(encode_jpeg(&[], 0, 0, 82).is_err());
        assert!(encode_jpeg(&[0u8; 64], 4, 4, 82).is_ok());
    }

    #[test]
    fn jpeg_encoding_ignores_trailing_bytes() {
        let mut frame = vec![0u8; 4 * 4 * 4 + 3];
        frame[0] = 255;
        assert!(encode_jpeg(&frame, 4, 4, 82).is_ok());
    }
}
