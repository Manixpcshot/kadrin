use std::io::{self, Write};

const FPS: u32 = 30;
const FRAMES_PER_CLUSTER: usize = FPS as usize;
const CLUSTER_DURATION_MS: u64 = 1_000;
const DEFAULT_FRAME_DURATION_NS: u64 = 33_333_333;

/// A small streaming Matroska writer for Motion-JPEG video.
///
/// The Segment uses the EBML unknown-size marker, so frames can be appended
/// without seeking. Frames are grouped into one-second clusters with known
/// sizes, which keeps memory bounded and remains valid Matroska.
pub struct MkvWriter<W: Write> {
    writer: W,
    pending_frames: Vec<Vec<u8>>,
    total_frames: u64,
    cluster_index: u64,
}

impl<W: Write> MkvWriter<W> {
    pub fn create(mut writer: W, width: u32, height: u32) -> io::Result<Self> {
        writer.write_all(&element(0x1A45DFA3, &ebml_header()))?;
        writer.write_all(&[0x18, 0x53, 0x80, 0x67])?;
        writer.write_all(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF])?;
        writer.write_all(&element(0x1549A966, &info()))?;
        writer.write_all(&element(0x1654AE6B, &tracks(width, height)))?;

        Ok(Self {
            writer,
            pending_frames: Vec::with_capacity(FRAMES_PER_CLUSTER),
            total_frames: 0,
            cluster_index: 0,
        })
    }

    pub fn push_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        self.pending_frames.push(frame.to_vec());
        self.total_frames += 1;
        if self.pending_frames.len() == FRAMES_PER_CLUSTER {
            self.flush_cluster()?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        if self.total_frames == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot create an MKV without video frames",
            ));
        }
        self.flush_cluster()?;
        self.writer.flush()?;
        Ok(())
    }

    fn flush_cluster(&mut self) -> io::Result<()> {
        if self.pending_frames.is_empty() {
            return Ok(());
        }

        let timecode = self.cluster_index * CLUSTER_DURATION_MS;
        let mut payload = uint_element(0xE7, timecode);
        for (index, frame) in self.pending_frames.iter().enumerate() {
            let relative_timecode = (index as u32 * 1_000 / FPS) as i16;
            let mut block = Vec::with_capacity(4 + frame.len());
            block.push(0x81); // Track number 1 as a one-byte EBML vint.
            block.extend(relative_timecode.to_be_bytes());
            block.push(0x80); // Keyframe flag; every MJPEG frame is independent.
            block.extend(frame);
            payload.extend(element(0xA3, &block));
        }

        self.writer.write_all(&element(0x1F43B675, &payload))?;
        self.pending_frames.clear();
        self.cluster_index += 1;
        Ok(())
    }
}

fn ebml_header() -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend(uint_element(0x4286, 1)); // EBMLVersion
    out.extend(uint_element(0x42F7, 1)); // EBMLReadVersion
    out.extend(uint_element(0x42F2, 4)); // EBMLMaxIDLength
    out.extend(uint_element(0x42F3, 8)); // EBMLMaxSizeLength
    out.extend(text_element(0x4282, b"matroska"));
    out.extend(uint_element(0x4287, 4)); // DocTypeVersion
    out.extend(uint_element(0x4285, 2)); // DocTypeReadVersion
    out
}

fn info() -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend(uint_element(0x2AD7B1, 1_000_000)); // TimecodeScale: 1 ms.
    out.extend(text_element(0x4D80, b"Kadrin"));
    out.extend(text_element(0x5741, b"Kadrin"));
    out
}

fn tracks(width: u32, height: u32) -> Vec<u8> {
    let video = element(
        0xE0,
        &[
            uint_element(0xB0, u64::from(width)),
            uint_element(0xBA, u64::from(height)),
        ]
        .concat(),
    );
    let mut track = Vec::with_capacity(96);
    track.extend(uint_element(0xD7, 1)); // TrackNumber
    track.extend(uint_element(0x73C5, 1)); // TrackUID
    track.extend(uint_element(0x83, 1)); // TrackType: video
    track.extend(uint_element(0x9C, 0)); // FlagLacing
    track.extend(text_element(0x86, b"V_MJPEG"));
    track.extend(uint_element(0x23E383, DEFAULT_FRAME_DURATION_NS));
    track.extend(video);
    element(0xAE, &track)
}

fn element(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 8 + payload.len());
    out.extend(id.to_be_bytes());
    out.extend(encode_size(payload.len()));
    out.extend(payload);
    out
}

fn uint_element(id: u32, value: u64) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let first_nonzero = bytes
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(bytes.len() - 1);
    element(id, &bytes[first_nonzero..])
}

fn text_element(id: u32, value: &[u8]) -> Vec<u8> {
    element(id, value)
}

fn encode_size(size: usize) -> Vec<u8> {
    let value = size as u64;
    for length in 1..=8 {
        let marker = 1u64 << (7 * length);
        if value < marker - 1 {
            let encoded = value | marker;
            let bytes = encoded.to_be_bytes();
            return bytes[8 - length..].to_vec();
        }
    }
    panic!("Matroska element is too large");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn writes_matroska_header_track_and_cluster() {
        let mut output = Cursor::new(Vec::new());
        let mut writer = MkvWriter::create(&mut output, 640, 480).unwrap();
        writer.push_frame(b"first-jpeg-frame").unwrap();
        writer.push_frame(b"second-jpeg-frame").unwrap();
        writer.finish().unwrap();

        let bytes = output.into_inner();
        assert_eq!(&bytes[0..4], &[0x1A, 0x45, 0xDF, 0xA3]);
        assert!(bytes.windows(8).any(|window| window == b"matroska"));
        assert!(bytes
            .windows(b"V_MJPEG".len())
            .any(|window| window == b"V_MJPEG"));
        assert!(bytes
            .windows(4)
            .any(|window| window == [0x1F, 0x43, 0xB6, 0x75]));
        assert_eq!(
            bytes
                .windows(b"first-jpeg-frame".len())
                .filter(|window| *window == b"first-jpeg-frame")
                .count(),
            1
        );
    }

    #[test]
    fn size_vints_never_use_the_unknown_size_value() {
        assert_eq!(encode_size(0), vec![0x80]);
        assert_eq!(encode_size(126), vec![0xFE]);
        assert_eq!(encode_size(127), vec![0x40, 0x7F]);
        assert_eq!(encode_size(16_382), vec![0x7F, 0xFE]);
        assert_eq!(encode_size(16_383), vec![0x20, 0x3F, 0xFF]);
    }

    #[test]
    fn rejects_empty_video() {
        let mut output = Cursor::new(Vec::new());
        let writer = MkvWriter::create(&mut output, 320, 240).unwrap();
        assert!(writer.finish().is_err());
    }
}
