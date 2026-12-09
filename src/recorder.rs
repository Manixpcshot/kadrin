use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use jpeg_encoder::{ColorType, Encoder};

use crate::capture::{draw_cursor_overlay, list_monitors, Monitor, ScreenCapture};
use crate::mkv::MkvWriter;
use crate::mp4::Mp4Writer;

const FPS: u32 = 30;
const JPEG_QUALITY: u8 = 82;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoFormat {
    Mp4,
    Mkv,
}

impl VideoFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
        }
    }
}

#[derive(Clone, Debug)]
pub struct RecordingSettings {
    pub monitor: Monitor,
    pub output_dir: PathBuf,
    pub halo_enabled: bool,
    pub format: VideoFormat,
}

#[derive(Debug)]
pub enum RecorderEvent {
    Progress(usize),
    Finished(PathBuf),
    Failed(String),
}

trait FrameWriter {
    fn push_frame(&mut self, frame: &[u8]) -> io::Result<()>;
    fn finish(self: Box<Self>) -> io::Result<()>;
}

impl<W: Write + io::Seek> FrameWriter for Mp4Writer<W> {
    fn push_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        Mp4Writer::push_frame(self, frame)
    }

    fn finish(self: Box<Self>) -> io::Result<()> {
        Mp4Writer::finish(*self)
    }
}

impl<W: Write> FrameWriter for MkvWriter<W> {
    fn push_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        MkvWriter::push_frame(self, frame)
    }

    fn finish(self: Box<Self>) -> io::Result<()> {
        MkvWriter::finish(*self)
    }
}

pub fn spawn_recorder(
    settings: RecordingSettings,
    stop: Arc<AtomicBool>,
    events: Sender<RecorderEvent>,
) {
    thread::spawn(move || {
        let result = record(settings, stop, events.clone());
        match result {
            Ok(path) => {
                let _ = events.send(RecorderEvent::Finished(path));
            }
            Err(error) => {
                let _ = events.send(RecorderEvent::Failed(error));
            }
        }
    });
}

fn record(
    settings: RecordingSettings,
    stop: Arc<AtomicBool>,
    events: Sender<RecorderEvent>,
) -> Result<PathBuf, String> {
    let output_path = output_path(&settings.output_dir, settings.format);
    let temporary_path =
        output_path.with_extension(format!("{}.partial", settings.format.extension()));
    if temporary_path.exists() {
        fs::remove_file(&temporary_path).map_err(|error| error.to_string())?;
    }

    let result = record_to_path(&settings, &temporary_path, stop, events);
    match result {
        Ok(()) => match fs::rename(&temporary_path, &output_path) {
            Ok(()) => Ok(output_path),
            Err(error) => {
                let _ = fs::remove_file(&temporary_path);
                Err(format!("Could not finalize the video file: {error}"))
            }
        },
        Err(error) => {
            let _ = fs::remove_file(&temporary_path);
            Err(error)
        }
    }
}

fn record_to_path(
    settings: &RecordingSettings,
    temporary_path: &Path,
    stop: Arc<AtomicBool>,
    events: Sender<RecorderEvent>,
) -> Result<(), String> {
    let mut capture =
        ScreenCapture::new(settings.monitor.clone()).map_err(|error| error.to_string())?;
    let file = File::create(temporary_path).map_err(|error| error.to_string())?;
    let mut writer = create_writer(
        file,
        settings.monitor.width as u32,
        settings.monitor.height as u32,
        settings.format,
    )
    .map_err(|error| error.to_string())?;

    let frame_interval = Duration::from_secs_f64(1.0 / f64::from(FPS));
    let mut next_frame = Instant::now();
    let mut frame_count = 0usize;

    loop {
        if frame_count > 0 && stop.load(Ordering::Relaxed) {
            break;
        }

        capture.capture().map_err(|error| error.to_string())?;
        let cursor = capture.cursor_position();
        draw_cursor_overlay(
            capture.pixels_mut(),
            settings.monitor.width as usize,
            settings.monitor.height as usize,
            cursor,
            settings.halo_enabled,
        );
        let jpeg = encode_jpeg(
            capture.pixels(),
            settings.monitor.width,
            settings.monitor.height,
        )
        .map_err(|error| format!("Could not encode a video frame: {error}"))?;
        writer
            .push_frame(&jpeg)
            .map_err(|error| error.to_string())?;

        frame_count += 1;
        if frame_count.is_multiple_of(15) {
            let _ = events.send(RecorderEvent::Progress(frame_count));
        }

        next_frame += frame_interval;
        let now = Instant::now();
        if next_frame > now {
            thread::sleep(next_frame - now);
        } else {
            // Do not spiral if encoding a frame took longer than the target
            // frame interval. The next frame starts immediately instead.
            next_frame = now;
        }
    }

    writer.finish().map_err(|error| error.to_string())?;
    if frame_count == 0 {
        return Err("No video frames were captured".to_string());
    }
    Ok(())
}

fn create_writer(
    file: File,
    width: u32,
    height: u32,
    format: VideoFormat,
) -> io::Result<Box<dyn FrameWriter>> {
    match format {
        VideoFormat::Mp4 => Ok(Box::new(Mp4Writer::create(file, width, height)?)),
        VideoFormat::Mkv => Ok(Box::new(MkvWriter::create(file, width, height)?)),
    }
}

fn encode_jpeg(
    bgra: &[u8],
    width: i32,
    height: i32,
) -> Result<Vec<u8>, jpeg_encoder::EncodingError> {
    let width = width as usize;
    let height = height as usize;
    let mut rgb = vec![0u8; width * height * 3];
    let (source_chunks, source_remainder) = bgra.as_chunks::<4>();
    let (destination_chunks, destination_remainder) = rgb.as_chunks_mut::<3>();
    debug_assert!(source_remainder.is_empty());
    debug_assert!(destination_remainder.is_empty());
    for (source, destination) in source_chunks.iter().zip(destination_chunks.iter_mut()) {
        destination[0] = source[2];
        destination[1] = source[1];
        destination[2] = source[0];
    }

    let mut jpeg = Vec::with_capacity(width * height / 2);
    let encoder = Encoder::new(&mut jpeg, JPEG_QUALITY);
    encoder.encode(&rgb, width as u16, height as u16, ColorType::Rgb)?;
    Ok(jpeg)
}

fn output_path(directory: &Path, format: VideoFormat) -> PathBuf {
    let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    directory.join(format!("Kadrin-{timestamp}.{}", format.extension()))
}

/// Exercises the real launch-time capture and both container writers without
/// opening a window. Windows CI runs this against the built executable.
pub fn smoke_test() -> Result<(), String> {
    let monitors = list_monitors().map_err(|error| error.to_string())?;
    let monitor = monitors
        .first()
        .ok_or_else(|| "No display was found for the smoke test.".to_string())?
        .clone();
    let mut capture = ScreenCapture::new(monitor.clone()).map_err(|error| error.to_string())?;
    capture.capture().map_err(|error| error.to_string())?;
    let cursor = capture.cursor_position();
    draw_cursor_overlay(
        capture.pixels_mut(),
        monitor.width as usize,
        monitor.height as usize,
        cursor,
        true,
    );
    let frame = encode_jpeg(capture.pixels(), monitor.width, monitor.height)
        .map_err(|error| error.to_string())?;

    let directory = std::env::temp_dir().join(format!("Kadrin-smoke-{}", std::process::id()));
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    for format in [VideoFormat::Mp4, VideoFormat::Mkv] {
        let path = directory.join(format!("smoke.{}", format.extension()));
        let file = File::create(&path).map_err(|error| error.to_string())?;
        let mut writer = create_writer(file, monitor.width as u32, monitor.height as u32, format)
            .map_err(|error| error.to_string())?;
        writer
            .push_frame(&frame)
            .map_err(|error| error.to_string())?;
        writer.finish().map_err(|error| error.to_string())?;
        let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
        if metadata.len() == 0 {
            return Err(format!(
                "{} smoke test produced an empty file.",
                format.label()
            ));
        }
        let _ = fs::remove_file(&path);
    }
    let _ = fs::remove_dir(&directory);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn jpeg_encoder_produces_a_jpeg() {
        let bgra = [0u8, 0, 255, 255].repeat(16);
        let jpeg = encode_jpeg(&bgra, 4, 4).unwrap();
        assert_eq!(&jpeg[0..2], &[0xff, 0xd8]);
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xff, 0xd9]);
    }

    #[test]
    fn output_names_use_the_selected_extension() {
        for format in [VideoFormat::Mp4, VideoFormat::Mkv] {
            let path = output_path(Path::new("recordings"), format);
            let name = path.file_name().unwrap().to_string_lossy();
            assert!(name.starts_with("Kadrin-"));
            assert!(name.ends_with(&format!(".{}", format.extension())));
        }
    }

    #[test]
    fn both_writers_accept_the_same_frame() {
        let frame = b"test-jpeg-frame";
        let mut mp4: Box<dyn FrameWriter> =
            Box::new(Mp4Writer::create(Cursor::new(Vec::new()), 64, 64).unwrap());
        let mut mkv: Box<dyn FrameWriter> =
            Box::new(MkvWriter::create(Cursor::new(Vec::new()), 64, 64).unwrap());
        mp4.push_frame(frame).unwrap();
        mp4.finish().unwrap();
        mkv.push_frame(frame).unwrap();
        mkv.finish().unwrap();
    }
}
