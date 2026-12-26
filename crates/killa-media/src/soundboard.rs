use std::f32::consts::PI;

/// Built-in synthesized Killa Kiwi sound effects (48 kHz stereo f32 PCM) — zero external files required.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinSfx {
    CanSnap,
    JoinChime,
    LeaveTone,
    ClipSaved,
    KiwiZap,
    CallRing,
}

impl BuiltinSfx {
    pub fn all() -> &'static [(BuiltinSfx, &'static str, &'static str)] {
        &[
            (BuiltinSfx::CanSnap, "builtin:can_snap", "🥫 Can Snap"),
            (BuiltinSfx::JoinChime, "builtin:join", "🥝 Join Chime"),
            (BuiltinSfx::LeaveTone, "builtin:leave", "💀 Leave Tone"),
            (BuiltinSfx::ClipSaved, "builtin:clip", "🎬 Clip Saved"),
            (BuiltinSfx::KiwiZap, "builtin:zap", "⚡ Energy Zap"),
        ]
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "builtin:can_snap" => Some(Self::CanSnap),
            "builtin:join" => Some(Self::JoinChime),
            "builtin:leave" => Some(Self::LeaveTone),
            "builtin:clip" => Some(Self::ClipSaved),
            "builtin:zap" => Some(Self::KiwiZap),
            "builtin:ring" => Some(Self::CallRing),
            _ => None,
        }
    }

    /// Generate 48 kHz interleaved stereo samples for this SFX.
    pub fn synthesize(&self) -> Vec<f32> {
        let sr = 48_000.0f32;
        match self {
            BuiltinSfx::CanSnap => {
                // Crisp metallic click + short hiss snap like popping a snus can lid.
                let frames = (sr * 0.14) as usize;
                let mut out = Vec::with_capacity(frames * 2);
                let mut rng = 0x1234_5678u32;
                for i in 0..frames {
                    let t = i as f32 / sr;
                    rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise = ((rng as f32 / u32::MAX as f32) * 2.0 - 1.0) * (-t * 55.0).exp();
                    let ping = (2.0 * PI * 1450.0 * t).sin() * (-t * 42.0).exp() * 0.55;
                    let body = (2.0 * PI * 240.0 * t).sin() * (-t * 60.0).exp() * 0.65;
                    let s = (noise * 0.35 + ping + body) * 0.55;
                    out.push(s);
                    out.push(s);
                }
                out
            }
            BuiltinSfx::JoinChime => synth_notes(&[(523.25, 0.0, 0.12), (659.25, 0.07, 0.14), (783.99, 0.14, 0.22)], 0.38),
            BuiltinSfx::LeaveTone => synth_notes(&[(493.88, 0.0, 0.12), (392.00, 0.09, 0.20)], 0.32),
            BuiltinSfx::ClipSaved => synth_notes(&[(659.25, 0.0, 0.09), (880.0, 0.06, 0.09), (1174.66, 0.12, 0.28)], 0.42),
            BuiltinSfx::KiwiZap => {
                let frames = (sr * 0.22) as usize;
                let mut out = Vec::with_capacity(frames * 2);
                let mut phase = 0.0f32;
                for i in 0..frames {
                    let t = i as f32 / sr;
                    let freq = 980.0 * (-t * 9.0).exp() + 140.0;
                    phase += 2.0 * PI * freq / sr;
                    let env = (1.0 - (-t * 160.0).exp()) * (-t * 14.0).exp();
                    let s = phase.sin().tanh() * env * 0.45;
                    out.push(s);
                    out.push(s * 0.92);
                }
                out
            }
            BuiltinSfx::CallRing => {
                // Warm, crisp two-pulse dual-tone private call chime (non-harsh, ~0.85s).
                synth_notes(
                    &[
                        (587.33, 0.00, 0.18), // D5
                        (880.00, 0.00, 0.18), // A5
                        (659.25, 0.24, 0.22), // E5
                        (987.77, 0.24, 0.22), // B5
                        (587.33, 0.50, 0.30), // D5
                        (880.00, 0.50, 0.30), // A5
                    ],
                    0.85,
                )
            }
        }
    }
}

fn synth_notes(notes: &[(f32, f32, f32)], dur_s: f32) -> Vec<f32> {
    let sr = 48_000.0f32;
    let frames = (sr * dur_s) as usize;
    let mut out = vec![0.0f32; frames * 2];
    for &(freq, start, len) in notes {
        let s0 = (start * sr) as usize;
        let s1 = ((start + len) * sr).min(frames as f32) as usize;
        for i in s0..s1 {
            let t = (i - s0) as f32 / sr;
            let env = (t / 0.008).min(1.0) * (-t * (4.5 / len)).exp();
            let v = ((2.0 * PI * freq * t).sin() * 0.7 + (4.0 * PI * freq * t).sin() * 0.15) * env * 0.35;
            out[i * 2] = (out[i * 2] + v).clamp(-0.95, 0.95);
            out[i * 2 + 1] = (out[i * 2 + 1] + v).clamp(-0.95, 0.95);
        }
    }
    out
}

/// Load a WAV file from disk and convert to 48 kHz interleaved stereo f32 PCM.
pub fn load_wav_48k_stereo(path: &std::path::Path) -> anyhow::Result<Vec<f32>> {
    let reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.into_samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let max_val = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .into_samples::<i32>()
                .map(|s| s.map(|v| v as f32 / max_val))
                .collect::<Result<_, _>>()?
        }
    };
    let ch = spec.channels as usize;
    let resampled = crate::audio_dsp::resample_linear(&raw, ch, spec.sample_rate, 48_000);
    if ch == 2 {
        Ok(resampled)
    } else {
        let mut stereo = Vec::with_capacity(resampled.len() * 2);
        for s in resampled {
            stereo.push(s);
            stereo.push(s);
        }
        Ok(stereo)
    }
}
