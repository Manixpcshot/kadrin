//! A single sink for encoded video, so the frame pipeline never has to know
//! whether it is writing an MP4, an MKV, or an in-memory buffer in a test.

use std::fs::File;

use crate::mkv::MkvWriter;
use crate::model::DiskFormat;
use crate::mp4::Mp4Writer;

pub trait VideoSink {
    fn push_frame(&mut self, jpeg: &[u8]) -> Result<(), String>;
    fn finish(self: Box<Self>) -> Result<(), String>;
}

struct Mp4Sink(Mp4Writer<File>);
struct MkvSink(MkvWriter<File>);

impl VideoSink for Mp4Sink {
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

pub fn open_sink(
    file: File,
    width: u32,
    height: u32,
    format: DiskFormat,
) -> Result<Box<dyn VideoSink>, String> {
    match format {
        DiskFormat::Mp4 => Mp4Writer::create(file, width, height)
            .map(|writer| Box::new(Mp4Sink(writer)) as Box<dyn VideoSink>)
            .map_err(|error| format!("Could not create the MP4 file: {error}")),
        DiskFormat::Mkv => MkvWriter::create(file, width, height)
            .map(|writer| Box::new(MkvSink(writer)) as Box<dyn VideoSink>)
            .map_err(|error| format!("Could not create the MKV file: {error}")),
    }
}
