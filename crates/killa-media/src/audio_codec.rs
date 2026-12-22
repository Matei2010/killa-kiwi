use anyhow::{anyhow, Result};
use rusty_opus::{Application, OpusDecoder, OpusEncoder};

pub const OPUS_SAMPLE_RATE: u32 = 48_000;

/// Pure-Rust RFC 6716 Opus encoder wrapper supporting 32–510 kbps, 5/10/20 ms, mono/stereo.
pub struct KillaOpusEncoder {
    enc: OpusEncoder,
    channels: usize,
    frame_samples: usize,
    bitrate_bps: i32,
}

impl KillaOpusEncoder {
    pub fn new(stereo: bool, frame_ms: u32, bitrate_kbps: u32) -> Result<Self> {
        let channels = if stereo { 2 } else { 1 };
        let app = if bitrate_kbps >= 96 || stereo {
            Application::Audio
        } else {
            Application::Voip
        };
        let mut enc = OpusEncoder::new(OPUS_SAMPLE_RATE as i32, channels, app)
            .map_err(|e| anyhow!("rusty-opus encoder init failed: {e:?}"))?;
        let bps = (bitrate_kbps.clamp(16, 510) * 1000) as i32;
        enc.bitrate_bps = bps;
        let frame_samples = (48 * frame_ms.clamp(5, 20)) as usize;
        Ok(Self {
            enc,
            channels,
            frame_samples,
            bitrate_bps: bps,
        })
    }

    pub fn set_bitrate_kbps(&mut self, bitrate_kbps: u32) {
        let bps = (bitrate_kbps.clamp(16, 510) * 1000) as i32;
        if bps != self.bitrate_bps {
            self.bitrate_bps = bps;
            self.enc.bitrate_bps = bps;
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn frame_samples(&self) -> usize {
        self.frame_samples
    }

    /// Encode `frame_samples * channels` interleaved f32 samples into Opus packet bytes.
    pub fn encode(&mut self, pcm: &[f32]) -> Result<Vec<u8>> {
        let expected = self.frame_samples * self.channels;
        if pcm.len() < expected {
            return Err(anyhow!(
                "opus encode buffer too short: {} < {}",
                pcm.len(),
                expected
            ));
        }
        let mut out = vec![0u8; 4000];
        let len = self
            .enc
            .encode(&pcm[..expected], self.frame_samples, &mut out)
            .map_err(|e| anyhow!("opus encode failed: {e:?}"))?;
        out.truncate(len);
        Ok(out)
    }
}

/// Pure-Rust RFC 6716 Opus decoder wrapper supporting mono/stereo up to 510 kbps.
pub struct KillaOpusDecoder {
    dec: OpusDecoder,
    channels: usize,
}

impl KillaOpusDecoder {
    pub fn new(stereo: bool) -> Result<Self> {
        let channels = if stereo { 2 } else { 1 };
        let dec = OpusDecoder::new(OPUS_SAMPLE_RATE as i32, channels)
            .map_err(|e| anyhow!("rusty-opus decoder init failed: {e:?}"))?;
        Ok(Self { dec, channels })
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Decode an Opus packet into interleaved f32 samples (max 960 samples/ch = 20ms @ 48 kHz).
    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<f32>> {
        let max_frame = 960 * 2; // safely handles up to 40ms
        let mut pcm = vec![0.0f32; max_frame * self.channels];
        let samples = self
            .dec
            .decode(packet, max_frame, &mut pcm)
            .map_err(|e| anyhow!("opus decode failed: {e:?}"))?;
        pcm.truncate(samples * self.channels);
        Ok(pcm)
    }
}
