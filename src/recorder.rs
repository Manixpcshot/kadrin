use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use jpeg_encoder::{ColorType, Encoder};

use crate::capture::{draw_cursor_overlay, Monitor, ScreenCapture};
use crate::mp4::Mp4Writer;

const FPS: u32 = 30;
const JPEG_QUALITY: u8 = 82;

#[derive(Clone, Debug)]
pub struct RecordingSettings {
    pub monitor: Monitor,
    pub output_dir: PathBuf,
    pub halo_enabled: bool,
}

#[derive(Debug)]
pub enum RecorderEvent {
    Progress(usize),
    Finished(PathBuf),
    Failed(String),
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
    let output_path = output_path(&settings.output_dir);
    let temporary_path = output_path.with_extension("mp4.partial");
    if temporary_path.exists() {
        fs::remove_file(&temporary_path).map_err(|error| error.to_string())?;
    }

    let result = record_to_path(&settings, &temporary_path, stop, events);
    match result {
        Ok(()) => match fs::rename(&temporary_path, &output_path) {
            Ok(()) => Ok(output_path),
            Err(error) => {
                let _ = fs::remove_file(&temporary_path);
                Err(format!("Could not finalize the MP4 file: {error}"))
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
    let mut writer = Mp4Writer::create(
        file,
        settings.monitor.width as u32,
        settings.monitor.height as u32,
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

fn output_path(directory: &Path) -> PathBuf {
    let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    directory.join(format!("Kadrin-{timestamp}.mp4"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_encoder_produces_a_jpeg() {
        let bgra = [0u8, 0, 255, 255].repeat(16);
        let jpeg = encode_jpeg(&bgra, 4, 4).unwrap();
        assert_eq!(&jpeg[0..2], &[0xff, 0xd8]);
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xff, 0xd9]);
    }

    #[test]
    fn output_name_uses_kadrin_prefix_and_mp4_extension() {
        let path = output_path(Path::new("recordings"));
        let name = path.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("Kadrin-"));
        assert!(name.ends_with(".mp4"));
    }
}
