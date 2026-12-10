use std::io::{self, Seek, SeekFrom, Write};

use crate::aac::{FRAME_SAMPLES, SAMPLE_RATE};

const MOVIE_TIMESCALE: u32 = 90_000;

/// A small ISO Base Media (MP4) writer for Motion-JPEG video, with an optional
/// AAC audio track.
///
/// Kadrin intentionally keeps the release dependency-free at runtime: screen
/// frames are JPEG and audio is AAC, both muxed straight into an MP4 container.
/// Without audio this is exactly the video-only file earlier releases produced.
pub struct Mp4Writer<W: Write + Seek> {
    writer: W,
    width: u32,
    height: u32,
    fps: u32,
    mdat_start: u64,
    mdat_size_position: u64,
    sample_sizes: Vec<u32>,
    chunk_offsets: Vec<u64>,
    audio: Option<AudioTrack>,
}

/// The audio half of the file: its frames and the decoder config they need.
struct AudioTrack {
    /// `AudioSpecificConfig` from the AAC encoder.
    config: Vec<u8>,
    sample_sizes: Vec<u32>,
    chunk_offsets: Vec<u64>,
}

impl<W: Write + Seek> Mp4Writer<W> {
    pub fn create(writer: W, width: u32, height: u32, fps: u32) -> io::Result<Self> {
        Self::open(writer, width, height, fps, None)
    }

    /// `audio_config` is the AAC `AudioSpecificConfig`; `None` keeps the file
    /// video-only.
    pub fn open(
        mut writer: W,
        width: u32,
        height: u32,
        fps: u32,
        audio_config: Option<Vec<u8>>,
    ) -> io::Result<Self> {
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
        // to patch a 32-bit size. Audio and video samples interleave inside it,
        // in capture order, which is what players want.
        writer.write_all(&1u32.to_be_bytes())?;
        writer.write_all(b"mdat")?;
        let mdat_size_position = writer.stream_position()?;
        writer.write_all(&0u64.to_be_bytes())?;

        Ok(Self {
            writer,
            width,
            height,
            fps: fps.max(1),
            mdat_start,
            mdat_size_position,
            sample_sizes: Vec::new(),
            chunk_offsets: Vec::new(),
            audio: audio_config.map(|config| AudioTrack {
                config,
                sample_sizes: Vec::new(),
                chunk_offsets: Vec::new(),
            }),
        })
    }

    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    pub fn push_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        let size = u32::try_from(frame.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "JPEG frame is too large"))?;
        self.chunk_offsets.push(self.writer.stream_position()?);
        self.writer.write_all(frame)?;
        self.sample_sizes.push(size);
        Ok(())
    }

    /// Writes one AAC access unit. Ignored when the file has no audio track, so
    /// the recorder can stay branch-free.
    pub fn push_audio(&mut self, frame: &[u8]) -> io::Result<()> {
        let Some(audio) = self.audio.as_mut() else {
            return Ok(());
        };
        let size = u32::try_from(frame.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "AAC frame is too large"))?;
        audio.chunk_offsets.push(self.writer.stream_position()?);
        self.writer.write_all(frame)?;
        audio.sample_sizes.push(size);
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
        let frame_duration = MOVIE_TIMESCALE / self.fps;
        // The audio track runs as long as the samples written for it, which is
        // what keeps A/V in sync when the capture drops frames.
        let video_duration = frame_count.saturating_mul(frame_duration);
        let audio_samples = self
            .audio
            .as_ref()
            .map(|audio| audio.sample_sizes.len() as u32)
            .unwrap_or(0);
        let audio_duration = (u64::from(audio_samples)
            * u64::from(FRAME_SAMPLES as u32)
            * u64::from(MOVIE_TIMESCALE)
            / u64::from(SAMPLE_RATE)) as u32;
        let duration = video_duration.max(audio_duration);

        let mut tracks = vec![self.build_trak(video_duration, frame_count, frame_duration)];
        if let Some(audio) = self.audio.as_ref() {
            tracks.push(audio_trak(audio_duration, &audio.config, audio));
        }
        let track_count = tracks.len() as u32;
        let mvhd = full_box(
            b"mvhd",
            0,
            0,
            &mvhd_payload(MOVIE_TIMESCALE, duration, track_count + 1),
        );
        make_box(b"moov", &[mvhd, tracks.concat()].concat())
    }

    fn build_trak(&self, duration: u32, frame_count: u32, frame_duration: u32) -> Vec<u8> {
        make_box(
            b"trak",
            &[
                tkhd(1, duration, self.width, self.height, 0),
                self.mdia(duration, frame_count, frame_duration),
            ]
            .concat(),
        )
    }
}

// Keep the box-building helpers close to the writer so the on-disk layout is
// easy to audit in one place.
fn mvhd_payload(timescale: u32, duration: u32, next_track_id: u32) -> Vec<u8> {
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
    out.extend(next_track_id.to_be_bytes());
    out
}

fn tkhd(track_id: u32, duration: u32, width: u32, height: u32, volume: i16) -> Vec<u8> {
    let mut payload = Vec::with_capacity(80);
    payload.extend(0u32.to_be_bytes()); // creation time
    payload.extend(0u32.to_be_bytes()); // modification time
    payload.extend(track_id.to_be_bytes());
    payload.extend(0u32.to_be_bytes());
    payload.extend(duration.to_be_bytes());
    payload.extend([0u8; 8]);
    payload.extend(0i16.to_be_bytes()); // layer
    payload.extend(0i16.to_be_bytes()); // alternate group
    payload.extend(volume.to_be_bytes());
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

fn hdlr(kind: &[u8; 4], name: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(32 + name.len());
    payload.extend(0u32.to_be_bytes());
    payload.extend(kind);
    payload.extend([0u8; 12]);
    payload.extend(name);
    full_box(b"hdlr", 0, 0, &payload)
}

fn vmhd() -> Vec<u8> {
    let mut payload = Vec::with_capacity(8);
    payload.extend(0u16.to_be_bytes()); // graphics mode
    payload.extend([0u8; 6]); // opcolor
    full_box(b"vmhd", 0, 1, &payload)
}

/// The audio media header: always exactly one channel-agnostic field.
fn smhd() -> Vec<u8> {
    let mut payload = Vec::with_capacity(4);
    payload.extend(0i16.to_be_bytes()); // balance
    payload.extend(0u16.to_be_bytes()); // reserved
    full_box(b"smhd", 0, 0, &payload)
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
    fn mdia(&self, duration: u32, frame_count: u32, frame_duration: u32) -> Vec<u8> {
        let stbl = make_box(
            b"stbl",
            &[
                stsd(self.width, self.height),
                stts(frame_count, frame_duration),
                stsc(),
                stsz(&self.sample_sizes),
                co64(&self.chunk_offsets),
                stss(frame_count),
            ]
            .concat(),
        );
        let minf = make_box(b"minf", &[vmhd(), dinf(), stbl].concat());
        make_box(
            b"mdia",
            &[
                mdhd(MOVIE_TIMESCALE, duration),
                hdlr(b"vide", b"Kadrin Video\0"),
                minf,
            ]
            .concat(),
        )
    }
}

/// The AAC track, with the `esds` box that carries the decoder config.
fn audio_trak(duration: u32, config: &[u8], audio: &AudioTrack) -> Vec<u8> {
    let count = audio.sample_sizes.len() as u32;
    // Every AAC frame is 1024 samples at 48 kHz, in the movie timescale.
    let frame_duration = (u64::from(FRAME_SAMPLES as u32) * u64::from(MOVIE_TIMESCALE)
        / u64::from(SAMPLE_RATE)) as u32;
    let stbl = make_box(
        b"stbl",
        &[
            audio_stsd(config),
            stts(count, frame_duration.max(1)),
            stsc(),
            stsz(&audio.sample_sizes),
            co64(&audio.chunk_offsets),
        ]
        .concat(),
    );
    let minf = make_box(b"minf", &[smhd(), dinf(), stbl].concat());
    let mdia = make_box(
        b"mdia",
        &[
            mdhd(MOVIE_TIMESCALE, duration),
            hdlr(b"soun", b"Kadrin Audio\0"),
            minf,
        ]
        .concat(),
    );
    make_box(b"trak", &[tkhd(2, duration, 0, 0, 0x0100), mdia].concat())
}

fn audio_stsd(config: &[u8]) -> Vec<u8> {
    let mut entry = Vec::with_capacity(64 + config.len());
    entry.extend([0u8; 6]); // reserved
    entry.extend(1u16.to_be_bytes()); // data reference index
    entry.extend(0u32.to_be_bytes()); // reserved (version/revision/vendor)
    entry.extend(2u16.to_be_bytes()); // channel count
    entry.extend(16u16.to_be_bytes()); // sample size, bits
    entry.extend(0u16.to_be_bytes()); // pre_defined
    entry.extend(0u16.to_be_bytes()); // reserved
    entry.extend((SAMPLE_RATE << 16).to_be_bytes()); // 16.16 sample rate
    entry.extend(esds(config));

    let mut out = Vec::with_capacity(8 + 8 + entry.len());
    let size = (entry.len() + 8) as u32;
    out.extend(size.to_be_bytes());
    out.extend(b"mp4a");
    out.extend(entry);

    let mut payload = Vec::with_capacity(8 + out.len());
    payload.extend(1u32.to_be_bytes());
    payload.extend(out);
    full_box(b"stsd", 0, 0, &payload)
}

/// An MPEG-4 descriptor chain: ES_Descriptor → DecoderConfig → DecSpecificInfo.
fn esds(config: &[u8]) -> Vec<u8> {
    // DecoderConfigDescriptor: AAC (0x40), audio stream type (0x15).
    let mut decoder_config = Vec::with_capacity(16 + config.len());
    decoder_config.push(0x40); // object type: MPEG-4 audio
    decoder_config.push(0x15); // stream type: audio
    decoder_config.extend([0, 0, 0]); // buffer size
    decoder_config.extend(128_000u32.to_be_bytes()); // max bitrate
    decoder_config.extend(128_000u32.to_be_bytes()); // avg bitrate
    decoder_config.extend(descriptor(0x05, config)); // DecoderSpecificInfo

    let mut es = Vec::with_capacity(8 + decoder_config.len());
    es.extend(1u16.to_be_bytes()); // ES_ID
    es.push(0); // flags
    es.extend(descriptor(0x04, &decoder_config)); // DecoderConfigDescriptor

    full_box(b"esds", 0, 0, &descriptor(0x03, &es))
}

/// An MPEG-4 descriptor with a one-byte length (the whole config fits easily).
fn descriptor(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + payload.len());
    out.push(tag);
    out.push(payload.len() as u8);
    out.extend(payload);
    out
}

fn stts(sample_count: u32, duration: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(16);
    payload.extend(1u32.to_be_bytes()); // entry count
    payload.extend(sample_count.to_be_bytes());
    payload.extend(duration.to_be_bytes());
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

fn stsz(sample_sizes: &[u32]) -> Vec<u8> {
    let count = sample_sizes.len() as u32;
    let mut payload = Vec::with_capacity(12 + sample_sizes.len() * 4);
    payload.extend(0u32.to_be_bytes()); // sample size: variable
    payload.extend(count.to_be_bytes());
    for size in sample_sizes {
        payload.extend(size.to_be_bytes());
    }
    full_box(b"stsz", 0, 0, &payload)
}

fn co64(chunk_offsets: &[u64]) -> Vec<u8> {
    let count = chunk_offsets.len() as u32;
    let mut payload = Vec::with_capacity(12 + chunk_offsets.len() * 8);
    payload.extend(count.to_be_bytes());
    for offset in chunk_offsets {
        payload.extend(offset.to_be_bytes());
    }
    full_box(b"co64", 0, 0, &payload)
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
    let values = [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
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
    make_box(kind, &full_box_bytes(version, flags, payload))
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
        let mut writer = Mp4Writer::create(&mut output, 640, 480, 30).unwrap();
        writer.push_frame(b"first-jpeg-frame").unwrap();
        writer.push_frame(b"second-jpeg-frame").unwrap();
        writer.finish().unwrap();

        let bytes = output.into_inner();
        assert_eq!(&bytes[4..8], b"ftyp");

        let mdat_start = 28;
        assert_eq!(&bytes[mdat_start..mdat_start + 4], &1u32.to_be_bytes());
        assert_eq!(&bytes[mdat_start + 4..mdat_start + 8], b"mdat");
        let mdat_size =
            u64::from_be_bytes(bytes[mdat_start + 8..mdat_start + 16].try_into().unwrap());
        assert_eq!(
            mdat_size,
            16 + b"first-jpeg-frame".len() as u64 + b"second-jpeg-frame".len() as u64
        );

        let moov_offset = mdat_start + mdat_size as usize;
        assert_eq!(&bytes[moov_offset + 4..moov_offset + 8], b"moov");
        assert!(bytes.windows(4).any(|window| window == b"stsz"));
        assert!(bytes.windows(4).any(|window| window == b"co64"));
        assert!(
            !bytes.windows(4).any(|window| window == b"mp4a"),
            "a video-only file has no audio track"
        );
    }

    #[test]
    fn rejects_empty_video() {
        let mut output = Cursor::new(Vec::new());
        let writer = Mp4Writer::create(&mut output, 320, 240, 30).unwrap();
        assert!(writer.finish().is_err());
    }

    #[test]
    fn an_audio_track_lands_beside_the_video_track() {
        let mut output = Cursor::new(Vec::new());
        // Two bytes is not a real ASC, but the muxer only has to carry them.
        let mut writer =
            Mp4Writer::open(&mut output, 640, 480, 30, Some(vec![0x11, 0x90])).unwrap();
        assert!(writer.has_audio());
        writer.push_frame(b"a-video-frame").unwrap();
        writer.push_audio(b"an-aac-frame").unwrap();
        writer.push_audio(b"another-aac-frame").unwrap();
        writer.finish().unwrap();

        let bytes = output.into_inner();
        assert!(bytes.windows(4).any(|window| window == b"mp4a"));
        assert!(bytes.windows(4).any(|window| window == b"esds"));
        assert!(bytes.windows(4).any(|window| window == b"soun"));
        assert_eq!(
            bytes.windows(4).filter(|window| *window == b"trak").count(),
            2,
            "one trak per track"
        );
    }

    #[test]
    fn audio_without_an_audio_track_is_a_no_op() {
        let mut output = Cursor::new(Vec::new());
        let mut writer = Mp4Writer::create(&mut output, 320, 240, 30).unwrap();
        writer.push_frame(b"frame").unwrap();
        writer.push_audio(b"ignored").unwrap();
        writer.finish().unwrap();
        let bytes = output.into_inner();
        assert!(!bytes.windows(4).any(|window| window == b"mp4a"));
    }

    #[test]
    fn frame_rate_changes_the_video_duration() {
        let duration_for = |fps: u32| {
            let mut output = Cursor::new(Vec::new());
            let mut writer = Mp4Writer::create(&mut output, 16, 16, fps).unwrap();
            for _ in 0..fps {
                writer.push_frame(b"f").unwrap();
            }
            writer.finish().unwrap();
            let bytes = output.into_inner();
            let position = bytes.windows(4).position(|w| w == b"mvhd").unwrap();
            // mvhd payload: version/flags(4) + created(4) + modified(4) + timescale(4) + duration
            let at = position + 4 + 12;
            u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
        };
        assert_eq!(duration_for(30), MOVIE_TIMESCALE, "one second at 30 fps");
        assert_eq!(duration_for(60), MOVIE_TIMESCALE, "one second at 60 fps");
    }
}
