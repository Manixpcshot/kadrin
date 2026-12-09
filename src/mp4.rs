use std::io::{self, Seek, SeekFrom, Write};

const FPS: u32 = 30;
const MOVIE_TIMESCALE: u32 = 90_000;
const FRAME_DURATION: u32 = MOVIE_TIMESCALE / FPS;

/// A small ISO Base Media (MP4) writer for Motion-JPEG video.
///
/// Kadrin intentionally keeps the first release dependency-free at runtime: the
/// screen frames are encoded as JPEG and muxed directly into an MP4 container.
pub struct Mp4Writer<W: Write + Seek> {
    writer: W,
    width: u32,
    height: u32,
    mdat_start: u64,
    mdat_size_position: u64,
    sample_sizes: Vec<u32>,
    chunk_offsets: Vec<u64>,
}

impl<W: Write + Seek> Mp4Writer<W> {
    pub fn create(mut writer: W, width: u32, height: u32) -> io::Result<Self> {
        let ftyp_payload = [
            b"isom".as_slice(),
            &512u32.to_be_bytes(),
            b"isom",
            b"iso2",
            b"mp41",
        ]
        .concat();
        let ftyp = make_box(b"ftyp", &ftyp_payload);
        writer.write_all(&ftyp)?;

        let mdat_start = writer.stream_position()?;
        // An extended-size mdat box lets us stream frames without seeking back
        // to patch a 32-bit size after every frame.
        writer.write_all(&1u32.to_be_bytes())?;
        writer.write_all(b"mdat")?;
        let mdat_size_position = writer.stream_position()?;
        writer.write_all(&0u64.to_be_bytes())?;

        Ok(Self {
            writer,
            width,
            height,
            mdat_start,
            mdat_size_position,
            sample_sizes: Vec::new(),
            chunk_offsets: Vec::new(),
        })
    }

    pub fn push_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        let size = u32::try_from(frame.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "JPEG frame is too large"))?;
        self.chunk_offsets.push(self.writer.stream_position()?);
        self.writer.write_all(frame)?;
        self.sample_sizes.push(size);
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        if self.sample_sizes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot create an MP4 without video frames",
            ));
        }

        let data_end = self.writer.stream_position()?;
        let mdat_size = data_end - self.mdat_start;
        self.writer.seek(SeekFrom::Start(self.mdat_size_position))?;
        self.writer.write_all(&mdat_size.to_be_bytes())?;
        self.writer.seek(SeekFrom::Start(data_end))?;

        let moov = self.build_moov();
        self.writer.write_all(&moov)?;
        self.writer.flush()?;
        Ok(())
    }

    fn build_moov(&self) -> Vec<u8> {
        let frame_count = self.sample_sizes.len() as u32;
        let duration = frame_count * FRAME_DURATION;

        let mvhd = full_box(b"mvhd", 0, 0, &mvhd_payload(MOVIE_TIMESCALE, duration));
        let trak = self.build_trak(duration, frame_count);
        make_box(b"moov", &[mvhd, trak].concat())
    }

    fn build_trak(&self, duration: u32, frame_count: u32) -> Vec<u8> {
        make_box(
            b"trak",
            &[
                tkhd(self.width, self.height, duration),
                self.mdia(self.width, self.height, duration, frame_count),
            ]
            .concat(),
        )
    }
}

// Keep the box-building helpers close to the writer so the on-disk layout is
// easy to audit in one place.
fn mvhd_payload(timescale: u32, duration: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(100);
    out.extend(0u32.to_be_bytes()); // creation time
    out.extend(0u32.to_be_bytes()); // modification time
    out.extend(timescale.to_be_bytes());
    out.extend(duration.to_be_bytes());
    out.extend(0x0001_0000u32.to_be_bytes()); // rate: 1.0
    out.extend(0x0100u16.to_be_bytes()); // volume: 1.0
    out.extend(0u16.to_be_bytes());
    out.extend([0u8; 8]);
    out.extend(identity_matrix());
    out.extend([0u8; 24]); // pre_defined
    out.extend(2u32.to_be_bytes()); // next_track_ID
    out
}

fn tkhd(width: u32, height: u32, duration: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(80);
    payload.extend(0u32.to_be_bytes()); // creation time
    payload.extend(0u32.to_be_bytes()); // modification time
    payload.extend(1u32.to_be_bytes()); // track ID
    payload.extend(0u32.to_be_bytes());
    payload.extend(duration.to_be_bytes());
    payload.extend([0u8; 8]);
    payload.extend(0i16.to_be_bytes()); // layer
    payload.extend(0i16.to_be_bytes()); // alternate group
    payload.extend(0i16.to_be_bytes()); // volume
    payload.extend(0i16.to_be_bytes());
    payload.extend(identity_matrix());
    payload.extend((width << 16).to_be_bytes());
    payload.extend((height << 16).to_be_bytes());
    full_box(b"tkhd", 0, 0x000007, &payload)
}

fn mdhd(timescale: u32, duration: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(24);
    payload.extend(0u32.to_be_bytes());
    payload.extend(0u32.to_be_bytes());
    payload.extend(timescale.to_be_bytes());
    payload.extend(duration.to_be_bytes());
    payload.extend(0x55c4u16.to_be_bytes()); // language: und
    payload.extend(0u16.to_be_bytes());
    full_box(b"mdhd", 0, 0, &payload)
}

fn hdlr() -> Vec<u8> {
    let mut payload = Vec::with_capacity(32);
    payload.extend(0u32.to_be_bytes());
    payload.extend(b"vide");
    payload.extend([0u8; 12]);
    payload.extend(b"Kadrin Video\0");
    full_box(b"hdlr", 0, 0, &payload)
}

fn vmhd() -> Vec<u8> {
    let mut payload = Vec::with_capacity(8);
    payload.extend(0u16.to_be_bytes()); // graphics mode
    payload.extend([0u8; 6]); // opcolor
    full_box(b"vmhd", 0, 1, &payload)
}

fn dinf() -> Vec<u8> {
    let url = full_box(b"url ", 0, 1, &[]);
    let mut dref_payload = Vec::with_capacity(8 + url.len());
    dref_payload.extend(1u32.to_be_bytes());
    dref_payload.extend(url);
    let dref = make_box(b"dref", &full_box_bytes(0, 0, &dref_payload));
    make_box(b"dinf", &dref)
}

fn stsd(width: u32, height: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(8 + 86);
    payload.extend(1u32.to_be_bytes());
    payload.extend(jpeg_sample_entry(width, height));
    full_box(b"stsd", 0, 0, &payload)
}

fn jpeg_sample_entry(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(86);
    out.extend([0u8; 6]); // reserved
    out.extend(1u16.to_be_bytes()); // data reference index
    out.extend(0u16.to_be_bytes()); // pre_defined
    out.extend(0u16.to_be_bytes()); // reserved
    out.extend([0u8; 12]); // pre_defined[3]
    out.extend((width as u16).to_be_bytes());
    out.extend((height as u16).to_be_bytes());
    out.extend(0x0048_0000u32.to_be_bytes()); // horizontal resolution: 72 dpi
    out.extend(0x0048_0000u32.to_be_bytes()); // vertical resolution: 72 dpi
    out.extend(0u32.to_be_bytes()); // reserved
    out.extend(1u16.to_be_bytes()); // frame count
    let mut compressor_name = [0u8; 32];
    compressor_name[0] = 4;
    compressor_name[1..5].copy_from_slice(b"JPEG");
    out.extend(compressor_name);
    out.extend(0x0018u16.to_be_bytes()); // depth: 24-bit
    out.extend((-1i16).to_be_bytes()); // pre_defined
    out
}

impl<W: Write + Seek> Mp4Writer<W> {
    fn mdia(&self, width: u32, height: u32, duration: u32, frame_count: u32) -> Vec<u8> {
        let stbl = make_box(
            b"stbl",
            &[
                stsd(width, height),
                stts(frame_count),
                stsc(),
                self.stsz(),
                self.co64(),
                stss(frame_count),
            ]
            .concat(),
        );
        let minf = make_box(b"minf", &[vmhd(), dinf(), stbl].concat());
        make_box(
            b"mdia",
            &[mdhd(MOVIE_TIMESCALE, duration), hdlr(), minf].concat(),
        )
    }
}

fn stts(frame_count: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(16);
    payload.extend(1u32.to_be_bytes()); // entry count
    payload.extend(frame_count.to_be_bytes());
    payload.extend(FRAME_DURATION.to_be_bytes());
    full_box(b"stts", 0, 0, &payload)
}

fn stsc() -> Vec<u8> {
    let mut payload = Vec::with_capacity(16);
    payload.extend(1u32.to_be_bytes());
    payload.extend(1u32.to_be_bytes()); // first chunk
    payload.extend(1u32.to_be_bytes()); // samples per chunk
    payload.extend(1u32.to_be_bytes()); // sample description index
    full_box(b"stsc", 0, 0, &payload)
}

impl<W: Write + Seek> Mp4Writer<W> {
    fn stsz(&self) -> Vec<u8> {
        let frame_count = self.sample_sizes.len() as u32;
        let mut payload = Vec::with_capacity(12 + self.sample_sizes.len() * 4);
        payload.extend(0u32.to_be_bytes()); // sample size: variable
        payload.extend(frame_count.to_be_bytes());
        for size in &self.sample_sizes {
            payload.extend(size.to_be_bytes());
        }
        full_box(b"stsz", 0, 0, &payload)
    }

    fn co64(&self) -> Vec<u8> {
        let frame_count = self.chunk_offsets.len() as u32;
        let mut payload = Vec::with_capacity(12 + self.chunk_offsets.len() * 8);
        payload.extend(frame_count.to_be_bytes());
        for offset in &self.chunk_offsets {
            payload.extend(offset.to_be_bytes());
        }
        full_box(b"co64", 0, 0, &payload)
    }
}

fn stss(frame_count: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(8 + frame_count as usize * 4);
    payload.extend(frame_count.to_be_bytes());
    for sample in 1..=frame_count {
        payload.extend(sample.to_be_bytes());
    }
    full_box(b"stss", 0, 0, &payload)
}

fn identity_matrix() -> [u8; 36] {
    let values = [
        0x0001_0000u32,
        0,
        0,
        0,
        0x0001_0000,
        0,
        0,
        0,
        0x4000_0000,
    ];
    let mut out = [0u8; 36];
    let (chunks, remainder) = out.as_chunks_mut::<4>();
    debug_assert!(remainder.is_empty());
    for (chunk, value) in chunks.iter_mut().zip(values) {
        chunk.copy_from_slice(&value.to_be_bytes());
    }
    out
}

fn make_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend(((payload.len() + 8) as u32).to_be_bytes());
    out.extend(kind);
    out.extend(payload);
    out
}

fn full_box(kind: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.extend(((u32::from(version) << 24) | (flags & 0x00ff_ffff)).to_be_bytes());
    body.extend(payload);
    make_box(kind, &body)
}

fn full_box_bytes(version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.extend(((u32::from(version) << 24) | (flags & 0x00ff_ffff)).to_be_bytes());
    body.extend(payload);
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn writes_extended_mdat_and_moov() {
        let mut output = Cursor::new(Vec::new());
        let mut writer = Mp4Writer::create(&mut output, 640, 480).unwrap();
        writer.push_frame(b"first-jpeg-frame").unwrap();
        writer.push_frame(b"second-jpeg-frame").unwrap();
        writer.finish().unwrap();

        let bytes = output.into_inner();
        assert_eq!(&bytes[4..8], b"ftyp");

        let mdat_start = 28;
        assert_eq!(&bytes[mdat_start + 4..mdat_start + 8], b"mdat");
        assert_eq!(u64::from_be_bytes(bytes[mdat_start..mdat_start + 8].try_into().unwrap()), 1);
        let mdat_size = u64::from_be_bytes(
            bytes[mdat_start + 8..mdat_start + 16].try_into().unwrap(),
        );
        assert_eq!(mdat_size, 16 + b"first-jpeg-frame".len() as u64 + b"second-jpeg-frame".len() as u64);

        let moov_offset = mdat_start + mdat_size as usize;
        assert_eq!(&bytes[moov_offset + 4..moov_offset + 8], b"moov");
        assert!(bytes.windows(4).any(|window| window == b"stsz"));
        assert!(bytes.windows(4).any(|window| window == b"co64"));
    }

    #[test]
    fn rejects_empty_video() {
        let mut output = Cursor::new(Vec::new());
        let writer = Mp4Writer::create(&mut output, 320, 240).unwrap();
        assert!(writer.finish().is_err());
    }
}
