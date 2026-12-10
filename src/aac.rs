//! AAC-LC encoding for the recorded audio track.
//!
//! MP4 carries AAC, and that is what the WebView's `<video>` element can play.
//! The encoder is pure Rust (no FFmpeg, nothing to install), wrapped here so the
//! rest of the app only sees "here is interleaved f32 stereo, give me frames".

use oxideav_aac::codec_encoder::make_encoder;
use oxideav_core::{
    AudioFrame, ChannelLayout, CodecId, CodecParameters, Error, Frame, SampleFormat,
};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
/// AAC-LC always encodes in 1024-sample frames.
pub const FRAME_SAMPLES: usize = 1024;

/// One encoded access unit, ready to be written as an MP4 sample.
#[derive(Clone, Debug)]
pub struct EncodedFrame {
    pub data: Vec<u8>,
}

pub struct AacEncoder {
    inner: Box<dyn oxideav_core::Encoder>,
    /// Built up front rather than read from the encoder: its `extradata` is
    /// only filled once the first frame has gone in, and the MP4 header has to
    /// be written before then.
    config: Vec<u8>,
}

impl AacEncoder {
    pub fn new(bitrate: u32) -> Result<Self, String> {
        let mut params = CodecParameters::audio(CodecId::new("aac"));
        params.sample_rate = Some(SAMPLE_RATE);
        params.channels = Some(CHANNELS);
        params.sample_format = Some(SampleFormat::S16);
        params.channel_layout = Some(ChannelLayout::Stereo);
        params.bit_rate = Some(u64::from(bitrate));
        let inner = make_encoder(&params).map_err(|error| error.to_string())?;
        let config = oxideav_aac::asc_writer::aac_lc_asc(SAMPLE_RATE, 2);
        Ok(Self { inner, config })
    }

    /// `AudioSpecificConfig`, the header an MP4 `esds` box needs.
    pub fn config(&self) -> Vec<u8> {
        self.config.clone()
    }

    /// Encodes interleaved stereo audio. `samples` must be a whole number of
    /// frames: pad the last call rather than ending mid-frame.
    ///
    /// The mixer works in f32, but the encoder takes interleaved 16-bit PCM,
    /// which is also what every MP4 player expects to decode.
    pub fn encode(&mut self, samples: &[f32]) -> Result<Vec<EncodedFrame>, String> {
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for sample in samples {
            bytes.extend_from_slice(&f32_to_s16_bytes(*sample));
        }
        let count = (samples.len() / usize::from(CHANNELS)) as u32;

        self.inner
            .send_frame(&Frame::Audio(AudioFrame {
                samples: count,
                pts: None,
                data: vec![bytes],
            }))
            .map_err(|error| error.to_string())?;
        self.collect()
    }

    /// Flushes whatever the encoder is still holding.
    pub fn flush(&mut self) -> Result<Vec<EncodedFrame>, String> {
        self.inner.flush().map_err(|error| error.to_string())?;
        self.collect()
    }

    fn collect(&mut self) -> Result<Vec<EncodedFrame>, String> {
        let mut frames = Vec::new();
        loop {
            match self.inner.receive_packet() {
                Ok(packet) => frames.push(EncodedFrame { data: packet.data }),
                Err(Error::Eof) | Err(Error::NeedMore) => break,
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(frames)
    }
}

/// Interleaved stereo mix of any number of sources, each with its own gain.
/// Working here rather than in the capture thread keeps that thread simple.
#[derive(Clone, Debug, Default)]
pub struct Mixer {
    pub system_gain: f32,
    pub mic_gain: f32,
    peak_system: f32,
    peak_mic: f32,
}

impl Mixer {
    pub fn new(system_gain: f32, mic_gain: f32) -> Self {
        Self {
            system_gain: system_gain.clamp(0.0, 2.0),
            mic_gain: mic_gain.clamp(0.0, 2.0),
            peak_system: 0.0,
            peak_mic: 0.0,
        }
    }

    /// Mixes two equally sized stereo buffers into `out`, with soft clipping so
    /// a loud moment distorts gently instead of clicking.
    pub fn mix_into(&mut self, system: &[f32], mic: &[f32], out: &mut Vec<f32>) {
        out.clear();
        out.resize(system.len().max(mic.len()), 0.0);
        for (index, slot) in out.iter_mut().enumerate() {
            let left = system.get(index).copied().unwrap_or(0.0);
            let right = mic.get(index).copied().unwrap_or(0.0);
            self.peak_system = self.peak_system.max(left.abs());
            self.peak_mic = self.peak_mic.max(right.abs());
            *slot = soft_clip(left * self.system_gain + right * self.mic_gain);
        }
    }

    /// Peak levels since the last call, for the UI meters. Resets the peaks.
    pub fn take_peaks(&mut self) -> (f32, f32) {
        let peaks = (self.peak_system, self.peak_mic);
        self.peak_system = 0.0;
        self.peak_mic = 0.0;
        peaks
    }
}

/// Below `KNEE` the signal is untouched; above it the curve bends toward a
/// ceiling just under the rail, so loud mixes distort gently instead of
/// clipping into a square wave.
fn soft_clip(value: f32) -> f32 {
    const KNEE: f32 = 0.9;
    const CEILING: f32 = 0.99;

    let magnitude = value.abs();
    if magnitude <= KNEE {
        return value;
    }
    let over = (magnitude - KNEE) / (1.0 - KNEE);
    let shaped = KNEE + (CEILING - KNEE) * (over / (1.0 + over));
    shaped.copysign(value)
}

/// −1.0 … 1.0 → one little-endian 16-bit sample.
fn f32_to_s16_bytes(sample: f32) -> [u8; 2] {
    let scaled = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
    scaled.to_le_bytes()
}

/// Turns an arbitrary byte count of 16-bit PCM into interleaved f32 samples.
#[cfg(test)]
pub fn pcm16_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32_768.0)
        .collect()
}

/// Pads a buffer to a whole number of AAC frames with silence, so a take never
/// ends with a truncated frame that some players refuse to decode.
pub fn pad_to_frame(samples: &mut Vec<f32>) {
    let stride = FRAME_SAMPLES * usize::from(CHANNELS);
    let remainder = samples.len() % stride;
    if remainder != 0 {
        samples.resize(samples.len() + (stride - remainder), 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aac_encoding_produces_a_config_and_frames() {
        let mut encoder = AacEncoder::new(128_000).expect("the encoder starts");
        let config = encoder.config();
        // AAC-LC, 48 kHz (index 3), stereo: the two bytes every player expects.
        assert_eq!(config, vec![0x11, 0x90], "the config is AAC-LC 48k stereo");

        // Half a second of a quiet tone.
        let frames = 48_000 / 2;
        let mut samples = Vec::with_capacity(frames * 2);
        for index in 0..frames {
            let value = (index as f32 * 0.05).sin() * 0.2;
            samples.push(value);
            samples.push(value);
        }
        let mut encoded = encoder.encode(&samples).expect("the tone encodes");
        encoded.extend(encoder.flush().expect("the encoder flushes"));
        assert!(!encoded.is_empty(), "encoding produced access units");
        assert!(
            encoded.iter().all(|frame| frame.data.len() <= 2048),
            "no access unit is absurdly large"
        );
    }

    #[test]
    fn a_mixer_respects_gain_and_reports_peaks() {
        let mut mixer = Mixer::new(0.5, 1.0);
        let system = [0.8, -0.8, 0.4, -0.4];
        let mic = [0.2, 0.2, 0.2, 0.2];
        let mut out = Vec::new();
        mixer.mix_into(&system, &mic, &mut out);
        assert_eq!(out.len(), 4);
        assert!((out[0] - 0.6).abs() < 0.001, "0.8*0.5 + 0.2*1.0 = 0.6");
        let (system_peak, mic_peak) = mixer.take_peaks();
        assert!((system_peak - 0.8).abs() < 0.001);
        assert!((mic_peak - 0.2).abs() < 0.001);
        assert_eq!(mixer.take_peaks(), (0.0, 0.0), "peaks reset between reads");
    }

    #[test]
    fn a_mixer_never_clips_hard() {
        let mut mixer = Mixer::new(2.0, 2.0);
        let loud = [1.0f32, -1.0, 1.0, -1.0];
        let mut out = Vec::new();
        mixer.mix_into(&loud, &loud, &mut out);
        // Both sources at full scale and both gains at 2.0: the sum is 4.0, so
        // the ceiling is what keeps the sample on the rail.
        assert!(
            out.iter().all(|value| value.abs() < 1.0),
            "never reaches the rail: {out:?}"
        );
        // Below the knee nothing is touched; above it, everything lands under
        // the ceiling, which is the whole promise of the curve.
        let mut quiet = Vec::new();
        let mut second = Mixer::new(1.0, 1.0);
        second.mix_into(&[0.4, -0.4, 0.2, -0.2], &[0.0; 4], &mut quiet);
        assert!((quiet[0] - 0.4).abs() < 0.001, "a quiet mix passes through");
        assert!(out[0] > quiet[0], "a loud mix is louder, and still bounded");
    }

    #[test]
    fn pcm_is_read_little_endian() {
        let samples = pcm16_to_f32(&[0x00, 0x40, 0x00, 0xC0]);
        assert!((samples[0] - 0.5).abs() < 0.001);
        assert!((samples[1] + 0.5).abs() < 0.001);
        assert!(pcm16_to_f32(&[0x01]).is_empty(), "a half sample is dropped");
    }

    #[test]
    fn padding_lands_on_a_frame_boundary() {
        let mut samples = vec![0.0f32; 100];
        pad_to_frame(&mut samples);
        assert_eq!(samples.len(), FRAME_SAMPLES * usize::from(CHANNELS));

        let mut aligned = vec![0.0f32; FRAME_SAMPLES * 2];
        pad_to_frame(&mut aligned);
        assert_eq!(aligned.len(), FRAME_SAMPLES * 2);
    }
}
