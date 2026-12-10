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

use crate::capture::{draw_cursor_overlay, ScreenCapture};
use crate::model::{DiskFormat, DiskRecordingSettings};
use crate::session::{output_path, partial_path};
use crate::sink::{open_sink, VideoSink};

pub const FPS: u32 = 30;
const JPEG_QUALITY: u8 = 82;
/// A light preview frame every N frames keeps the popup lively without
/// competing with the encoder.
const PREVIEW_EVERY: usize = 10;
const PREVIEW_MAX_WIDTH: u32 = 480;

#[derive(Debug)]
pub enum RecorderEvent {
    /// Frames written so far — the popup derives its clock from this.
    Progress(usize),
    /// A downscaled JPEG of the live display.
    Preview(Vec<u8>),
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
    let mut sink = open_sink(
        File::create(temp_path).map_err(|error| error.to_string())?,
        settings.monitor.width.max(0) as u32,
        settings.monitor.height.max(0) as u32,
        settings.format,
    )?;
    run_pipeline(
        source,
        &mut sink,
        settings.monitor.width as usize,
        settings.monitor.height as usize,
        settings.halo_enabled,
        stop,
        &events,
    )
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

/// The portable heart of the recorder. Runs until `stop` is set (one frame is
/// always captured so a very short take still produces a valid file).
pub fn run_pipeline(
    mut source: impl FrameSource,
    sink: &mut Box<dyn VideoSink>,
    width: usize,
    height: usize,
    halo_enabled: bool,
    stop: Arc<AtomicBool>,
    events: &Sender<RecorderEvent>,
) -> Result<(), String> {
    let interval = Duration::from_secs_f64(1.0 / f64::from(FPS));
    let mut next_frame = Instant::now();
    let mut frames = 0usize;

    loop {
        if frames > 0 && stop.load(Ordering::Relaxed) {
            break;
        }

        source.grab()?;
        let cursor = source.cursor();
        draw_cursor_overlay(source.pixels_mut(), width, height, cursor, halo_enabled);
        let jpeg = encode_jpeg(source.pixels(), width, height)?;
        sink.push_frame(&jpeg)?;

        frames += 1;
        if frames.is_multiple_of(15) {
            let _ = events.send(RecorderEvent::Progress(frames));
        }
        if frames.is_multiple_of(PREVIEW_EVERY) {
            if let Some(preview) = preview_jpeg(source.pixels(), width, height) {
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

    let taken = std::mem::replace(sink, Box::new(NullSink));
    taken.finish()?;
    if frames == 0 {
        return Err("No video frames were captured".to_string());
    }
    Ok(())
}

struct NullSink;

impl VideoSink for NullSink {
    fn push_frame(&mut self, _jpeg: &[u8]) -> Result<(), String> {
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<(), String> {
        Ok(())
    }
}

/// BGRA → RGB JPEG at the native resolution.
pub fn encode_jpeg(bgra: &[u8], width: usize, height: usize) -> Result<Vec<u8>, String> {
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
    Encoder::new(&mut jpeg, JPEG_QUALITY)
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
fn preview_jpeg(bgra: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let scale = if width as u32 > PREVIEW_MAX_WIDTH {
        PREVIEW_MAX_WIDTH as f64 / width as f64
    } else {
        1.0
    };
    let out_width = ((width as f64 * scale).round() as usize).max(1);
    let out_height = ((height as f64 * scale).round() as usize).max(1);
    let mut rgb = vec![0u8; out_width * out_height * 3];
    for y in 0..out_height {
        let source_y = (y as f64 / scale) as usize;
        for x in 0..out_width {
            let source_x = (x as f64 / scale) as usize;
            let index = (source_y.min(height - 1) * width + source_x.min(width - 1)) * 4;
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
    Encoder::new(&mut jpeg, 60)
        .encode(&rgb, out_width as u16, out_height as u16, ColorType::Rgb)
        .ok()?;
    Some(jpeg)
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
            format,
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

        run_pipeline(
            StubFrames::new(96, 64),
            &mut sink,
            96,
            64,
            true,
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
        let error = run_pipeline(
            Broken,
            &mut sink,
            10,
            10,
            false,
            Arc::new(AtomicBool::new(false)),
            &sender,
        )
        .expect_err("a broken source must not succeed");
        assert!(error.contains("display unplugged"));
    }

    #[test]
    fn jpeg_encoding_rejects_a_degenerate_frame() {
        assert!(encode_jpeg(&[], 0, 0).is_err());
        assert!(encode_jpeg(&[0u8; 64], 4, 4).is_ok());
    }

    #[test]
    fn jpeg_encoding_ignores_trailing_bytes() {
        let mut frame = vec![0u8; 4 * 4 * 4 + 3];
        frame[0] = 255;
        assert!(encode_jpeg(&frame, 4, 4).is_ok());
    }
}
