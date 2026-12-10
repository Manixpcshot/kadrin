//! A single sink for encoded video (and audio, when enabled), so the frame
//! pipeline never has to know which container it is writing.

use std::fs::File;

use crate::mkv::MkvWriter;
use crate::model::DiskFormat;
use crate::mp4::Mp4Writer;

pub trait VideoSink {
    fn push_frame(&mut self, jpeg: &[u8]) -> Result<(), String>;
    /// One encoded audio access unit. Containers without audio ignore it.
    fn push_audio(&mut self, _frame: &[u8]) -> Result<(), String> {
        Ok(())
    }
    fn has_audio(&self) -> bool {
        false
    }
    fn finish(self: Box<Self>) -> Result<(), String>;
}

/// A sink that keeps nothing. It only exists so a finished sink can be moved
/// out of the `&mut Box<dyn VideoSink>` the pipeline holds.
pub struct NullSink;

impl VideoSink for NullSink {
    fn push_frame(&mut self, _jpeg: &[u8]) -> Result<(), String> {
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<(), String> {
        Ok(())
    }
}

struct Mp4Sink(Mp4Writer<File>);
struct MkvSink(MkvWriter<File>);

impl VideoSink for Mp4Sink {
    fn push_frame(&mut self, jpeg: &[u8]) -> Result<(), String> {
        self.0
            .push_frame(jpeg)
            .map_err(|error| format!("Could not write a video frame: {error}"))
    }

    fn push_audio(&mut self, frame: &[u8]) -> Result<(), String> {
        self.0
            .push_audio(frame)
            .map_err(|error| format!("Could not write an audio frame: {error}"))
    }

    fn has_audio(&self) -> bool {
        self.0.has_audio()
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        self.0
            .finish()
            .map_err(|error| format!("Could not finalize the video file: {error}"))
    }
}

impl VideoSink for MkvSink {
    fn push_frame(&mut self, jpeg: &[u8]) -> Result<(), String> {
        self.0
            .push_frame(jpeg)
            .map_err(|error| format!("Could not write a video frame: {error}"))
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        self.0
            .finish()
            .map_err(|error| format!("Could not finalize the video file: {error}"))
    }
}

/// Opens the container. `audio_config` is the AAC `AudioSpecificConfig`, and is
/// only honoured by MP4: MKV audio is not written yet, so asking for it there
/// returns a clear error rather than a broken file.
pub fn open_sink(
    file: File,
    width: u32,
    height: u32,
    fps: u32,
    format: DiskFormat,
    audio_config: Option<Vec<u8>>,
) -> Result<Box<dyn VideoSink>, String> {
    match format {
        DiskFormat::Mp4 => Mp4Writer::open(file, width, height, fps, audio_config)
            .map(|writer| Box::new(Mp4Sink(writer)) as Box<dyn VideoSink>)
            .map_err(|error| format!("Could not create the MP4 file: {error}")),
        DiskFormat::Mkv => {
            if audio_config.is_some() {
                return Err(
                    "Audio recording needs the MP4 container. Choose MP4 or turn audio off."
                        .to_string(),
                );
            }
            MkvWriter::create(file, width, height)
                .map(|writer| Box::new(MkvSink(writer)) as Box<dyn VideoSink>)
                .map_err(|error| format!("Could not create the MKV file: {error}"))
        }
    }
}
