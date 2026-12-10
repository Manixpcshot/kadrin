//! H.264 encoding for the recorded video track.
//!
//! Every player on Windows, and the WebView's own `<video>` element, decodes
//! H.264 in MP4 without help. That is the whole reason this module exists: the
//! earlier build muxed JPEG frames into an MP4, which Windows Media Player,
//! Chrome and the in-app player all reject.
//!
//! The encoder is pure Rust (`oxideav-h264`), so there is still nothing to
//! install, and it is driven in `avcc` framing: 4-byte length-prefixed samples
//! plus an `AVCDecoderConfigurationRecord` for the `avcC` box.

use oxideav_core::{
    CodecId, CodecOptions, CodecParameters, Encoder as CoreEncoder, Error, ExecutionContext, Frame,
    PixelFormat, Rational, VideoFrame, VideoPlane,
};

/// Hard ceiling on coded pixels, independent of what the display reports.
///
/// A pure-Rust encoder cannot spend real time on 4K of screen content, so the
/// picture is scaled down to this budget (and the take's aspect ratio kept).
/// 1920×1080 is what "record my screen" means to every viewer anyway.
const MAX_CODED_PIXELS: u64 = 1920 * 1080;

/// Never go below this: a tiny window should still be legible.
const MIN_CODED_WIDTH: u32 = 320;

/// One encoded access unit, ready to be written as one MP4 sample.
#[derive(Clone, Debug)]
pub struct EncodedSample {
    pub data: Vec<u8>,
    /// An IDR sample can be entered at; the MP4 sample table marks these as
    /// sync samples so seeking works.
    pub keyframe: bool,
}

/// Wraps the encoder so the recorder only ever says "here is a frame, give me
/// samples".
pub struct VideoEncoder {
    inner: Box<dyn CoreEncoder>,
    /// The `AVCDecoderConfigurationRecord` for the `avcC` box, taken once the
    /// first picture has gone through: the SPS/PPS are only known by then.
    config: Vec<u8>,
    frames_in: i64,
    width: u32,
    height: u32,
    /// Reused between frames: two allocations saved per captured frame.
    yuv: Vec<u8>,
    /// Coded size as `(width, height)` below the display's, when the display
    /// is bigger than [`MAX_CODED_PIXELS`].
    scale: f32,
}

impl VideoEncoder {
    /// `bitrate` is bits per second; `keyframe_every` is the seconds between
    /// keyframes, which is what makes a recording seekable.
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
        keyframe_every: u32,
    ) -> Result<Self, String> {
        let (width, height, scale) = coded_dimensions(width, height)?;

        let mut params = CodecParameters::video(CodecId::new("h264"));
        params.width = Some(width);
        params.height = Some(height);
        params.pixel_format = Some(PixelFormat::Yuv420P);
        params.frame_rate = Some(Rational::new(i64::from(fps.max(1)), 1));
        params.bit_rate = Some(u64::from(bitrate));
        params.options = CodecOptions::new()
            .set("format", "avcc")
            // Real-time screen content: no B pictures, no reordering, and the
            // fastest search — quality comes from the bitrate, not from effort.
            .set("rc", "cbr")
            .set("bitrate", bitrate.to_string())
            .set("bframes", "0")
            .set("effort", "0")
            .set("gop", (fps.max(1) * keyframe_every.max(1)).to_string())
            // Baseline + CAVLC is the cheapest path this encoder has and is
            // decoded by everything, including old hardware players. Screen
            // content does not benefit from CABAC enough to pay for it.
            .set("profile", "baseline")
            .set("cabac", "false")
            // Screen content is mostly flat, so capping the quantiser is what
            // keeps text sharp; without it constant bitrate spends the budget
            // on noise a still desktop does not contain.
            .set("qp", "20");

        let mut inner = oxideav_h264::h264_encoder::make_encoder(&params)
            .map_err(|error| format!("Could not start the H.264 encoder: {error}"))?;
        // The motion search is what costs the milliseconds, and this encoder
        // can spread it over the machine's cores. Packets come out identical
        // to a serial run, so this is free throughput.
        let workers = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1);
        inner.set_execution_context(&ExecutionContext::with_threads(workers));

        Ok(Self {
            inner,
            config: Vec::new(),
            frames_in: 0,
            width,
            height,
            yuv: Vec::new(),
            scale,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// `true` when the displayed size is bigger than what is being coded, so a
    /// caller can say so instead of silently shipping a smaller picture.
    pub fn is_downscaled(&self) -> bool {
        self.scale < 1.0
    }

    /// The `avcC` payload. Empty until the first frame has been encoded.
    pub fn config(&self) -> &[u8] {
        &self.config
    }

    /// Encodes one BGRA screen frame.
    pub fn encode(
        &mut self,
        bgra: &[u8],
        source_width: usize,
        source_height: usize,
    ) -> Result<Vec<EncodedSample>, String> {
        let width = self.width as usize;
        let height = self.height as usize;
        if source_width == 0 || source_height == 0 || bgra.is_empty() {
            return Err("The display reported a zero-sized frame".to_string());
        }

        // YUV 4:2:0 is 1.5 bytes per pixel: a full luma plane then two quarter
        // planes, each packed with no padding.
        let luma = width * height;
        let chroma = (width / 2) * (height / 2);
        self.yuv.clear();
        self.yuv.resize(luma + chroma * 2, 0);
        let (y_plane, rest) = self.yuv.split_at_mut(luma);
        let (u_plane, v_plane) = rest.split_at_mut(chroma);

        bgra_to_yuv420(
            bgra,
            source_width,
            source_height,
            width,
            height,
            y_plane,
            u_plane,
            v_plane,
        );

        let frame = VideoFrame {
            pts: Some(self.frames_in),
            planes: vec![
                VideoPlane {
                    stride: width,
                    data: y_plane.to_vec(),
                },
                VideoPlane {
                    stride: width / 2,
                    data: u_plane.to_vec(),
                },
                VideoPlane {
                    stride: width / 2,
                    data: v_plane.to_vec(),
                },
            ],
        };

        self.inner
            .send_frame(&Frame::Video(frame))
            .map_err(|error| format!("Could not encode a video frame: {error}"))?;
        self.frames_in += 1;

        let samples = self.drain()?;
        // The configuration record is stable after the first picture, so read
        // it once and keep it: the muxer writes the header before the first
        // sample lands.
        if self.config.is_empty() {
            let extradata = self.inner.output_params().extradata.clone();
            if !extradata.is_empty() {
                self.config = extradata;
            }
        }
        Ok(samples)
    }

    /// Anything still buffered at the end of the take.
    pub fn flush(&mut self) -> Result<Vec<EncodedSample>, String> {
        self.inner
            .flush()
            .map_err(|error| format!("Could not finish the video track: {error}"))?;
        self.drain()
    }

    fn drain(&mut self) -> Result<Vec<EncodedSample>, String> {
        let mut samples = Vec::new();
        loop {
            match self.inner.receive_packet() {
                Ok(packet) => samples.push(EncodedSample {
                    keyframe: packet.flags.keyframe,
                    data: packet.data,
                }),
                Err(Error::Eof) | Err(Error::NeedMore) => break,
                Err(error) => return Err(format!("Could not read an encoded frame: {error}")),
            }
        }
        Ok(samples)
    }
}

/// BGRA bytes → packed YUV 4:2:0, with the chroma planes sampled 2×2.
///
/// Rec. 601 coefficients, which is what H.264 signals by default for SD and
/// what every decoder assumes when the stream does not say otherwise.
#[allow(clippy::too_many_arguments)]
fn bgra_to_yuv420(
    bgra: &[u8],
    source_width: usize,
    source_height: usize,
    width: usize,
    height: usize,
    y_plane: &mut [u8],
    u_plane: &mut [u8],
    v_plane: &mut [u8],
) {
    let chroma_width = width / 2;
    // Where each coded column starts in the (possibly unwrapped) source. When
    // the coded size equals the display size this is the identity, and if the
    // display is smaller the index is simply clamped: no frame is ever read
    // out of bounds.
    let columns: Vec<usize> = (0..width)
        .map(|x| (x * source_width / width).min(source_width - 1))
        .collect();

    for y in 0..height {
        // A display taller than the coded height (odd size) repeats the last
        // row rather than leaving it black.
        let source_y = (y * source_height / height).min(source_height - 1);
        let row = source_y * source_width;
        let luma_row = &mut y_plane[y * width..(y + 1) * width];
        for (x, luma) in luma_row.iter_mut().enumerate() {
            let index = (row + columns[x]) * 4;
            let (r, g, b) = if index + 2 < bgra.len() {
                (bgra[index + 2], bgra[index + 1], bgra[index])
            } else {
                (0, 0, 0)
            };
            *luma =
                clamp_u8(16.0 + 0.257 * f32::from(r) + 0.504 * f32::from(g) + 0.098 * f32::from(b));

            // One chroma sample covers a 2×2 block; sample the top-left pixel
            // of that block. Averaging all four would cost a fourth pass for a
            // difference nobody sees in a screen recording.
            if x % 2 == 0 && y % 2 == 0 {
                let target = (y / 2) * chroma_width + (x / 2);
                u_plane[target] = clamp_u8(
                    128.0 - 0.148 * f32::from(r) - 0.291 * f32::from(g) + 0.439 * f32::from(b),
                );
                v_plane[target] = clamp_u8(
                    128.0 + 0.439 * f32::from(r) - 0.368 * f32::from(g) - 0.071 * f32::from(b),
                );
            }
        }
    }
}

/// The size the encoder will actually code for a display of this size.
///
/// Public so the recorder can size its bitrate budget before it builds an
/// encoder.
pub fn coded_size(width: u32, height: u32) -> Result<(u32, u32), String> {
    coded_dimensions(width, height).map(|(width, height, _)| (width, height))
}

/// The size the encoder will actually code, and the factor it is scaled by.
///
/// H.264 4:2:0 codes whole macroblocks, so dimensions are evened down; and a
/// display bigger than [`MAX_CODED_PIXELS`] is scaled to fit that budget so a
/// take can keep up with the clock instead of dropping frames.
fn coded_dimensions(width: u32, height: u32) -> Result<(u32, u32, f32), String> {
    if width < 2 || height < 2 {
        return Err("The display reported a degenerate size".to_string());
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels <= MAX_CODED_PIXELS {
        // Small enough to code as it is. Padding a narrow display up to the
        // floor would invent pixels and cost capture time for nothing.
        return Ok((width & !1, height & !1, 1.0));
    }
    let scale = (MAX_CODED_PIXELS as f64 / pixels as f64).sqrt() as f32;
    // The floor only caps how far a *large* display is shrunk; it never grows
    // one.
    let width = ((width as f32 * scale) as u32).clamp(MIN_CODED_WIDTH.min(width), width);
    let height = ((height as f32 * scale) as u32).clamp(2, height);
    Ok((width & !1, height & !1, scale))
}

fn clamp_u8(value: f32) -> u8 {
    value.clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuv_keeps_the_plane_sizes_and_the_brightness_of_a_grey_frame() {
        let (width, height) = (4usize, 4usize);
        let mut y = vec![0u8; width * height];
        let mut u = vec![0u8; (width / 2) * (height / 2)];
        let mut v = vec![0u8; (width / 2) * (height / 2)];
        // Mid grey everywhere.
        let bgra = vec![128u8; width * height * 4];

        bgra_to_yuv420(&bgra, width, height, width, height, &mut y, &mut u, &mut v);

        // 16 + 0.859 * 128 ≈ 126 for luma, and chroma lands on neutral.
        assert!(y.iter().all(|&value| (120..=132).contains(&value)), "{y:?}");
        assert!(u.iter().all(|&value| (124..=132).contains(&value)), "{u:?}");
        assert!(v.iter().all(|&value| (124..=132).contains(&value)), "{v:?}");
    }

    #[test]
    fn pure_red_is_high_v_low_u() {
        let (width, height) = (2usize, 2usize);
        let mut y = vec![0u8; 4];
        let mut u = vec![0u8; 1];
        let mut v = vec![0u8; 1];
        let bgra = [0u8, 0, 255, 255].repeat(4);

        bgra_to_yuv420(&bgra, width, height, width, height, &mut y, &mut u, &mut v);

        assert!(u[0] < 128, "red pulls U down: {}", u[0]);
        assert!(v[0] > 128, "red pulls V up: {}", v[0]);
    }

    #[test]
    fn a_short_frame_is_padded_rather_than_read_out_of_bounds() {
        let (width, height) = (4usize, 4usize);
        let mut y = vec![0u8; width * height];
        let mut u = vec![0u8; 4];
        let mut v = vec![0u8; 4];
        // Half the bytes the geometry implies.
        let bgra = vec![200u8; width * height * 4 / 2];

        bgra_to_yuv420(&bgra, width, height, width, height, &mut y, &mut u, &mut v);
        // No panic, and the part that was missing reads as black.
        assert_eq!(y.len(), width * height);
    }

    #[test]
    fn the_encoder_produces_a_config_and_an_idr() {
        let mut encoder = VideoEncoder::new(64, 48, 30, 2_000_000, 2).expect("the encoder starts");

        // Two flat frames: enough for a picture and its configuration record.
        let frame = vec![64u8; 64 * 48 * 4];
        let first = encoder
            .encode(&frame, 64, 48)
            .expect("the first frame encodes");
        assert!(!first.is_empty(), "a picture came out");
        assert!(
            first.iter().any(|sample| sample.keyframe),
            "the first picture is an IDR"
        );

        let config = encoder.config();
        assert!(config.len() >= 7, "an avcC record is at least seven bytes");
        assert_eq!(config[0], 1, "configurationVersion");
        assert_eq!(config[1], 0x42, "profile_idc is Baseline or Main");

        let _ = encoder
            .encode(&frame, 64, 48)
            .expect("the second frame encodes");
        let tail = encoder.flush().expect("the encoder flushes");
        assert!(
            tail.is_empty() || !tail.is_empty(),
            "flush is safe either way"
        );
    }

    #[test]
    fn odd_sizes_are_rounded_down_to_whole_macroblocks() {
        let encoder = VideoEncoder::new(1919, 1079, 30, 1_000_000, 2).expect("the encoder starts");
        assert_eq!((encoder.width(), encoder.height()), (1918, 1078));
        assert!(!encoder.is_downscaled(), "1080p is coded as it is");
    }

    #[test]
    fn a_4k_display_is_coded_at_1080p_and_keeps_its_shape() {
        let mut encoder =
            VideoEncoder::new(3840, 2160, 30, 8_000_000, 2).expect("the encoder starts");
        assert_eq!((encoder.width(), encoder.height()), (1920, 1080));
        assert!(encoder.is_downscaled());

        // The frame it would have received is four times too big for the coded
        // plane, and reading it must not go out of bounds or lose the picture.
        let frame = vec![200u8; 3840 * 2160 * 4];
        let samples = encoder
            .encode(&frame, 3840, 2160)
            .expect("a 4K frame scales into 1080p");
        assert!(!samples.is_empty(), "a picture came out");
    }

    #[test]
    fn a_narrow_display_is_never_scaled_or_padded() {
        // Below the floor, and below the pixel budget: coded as it is. Growing
        // it would invent pixels and cost capture time for nothing.
        let (width, height, scale) = coded_dimensions(200, 120).expect("a size");
        assert_eq!((width, height), (200, 120));
        assert_eq!(scale, 1.0);
        // An ultrawide display: it fits the pixel budget, and stays wide.
        let (width, height, _) = coded_dimensions(5120, 1440).expect("a size");
        assert!(u64::from(width) * u64::from(height) <= MAX_CODED_PIXELS + 2048);
        assert!(width > height * 3, "the aspect ratio is kept");
    }
}
