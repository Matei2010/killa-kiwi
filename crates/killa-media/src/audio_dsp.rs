use killa_protocol::DenoiseMode;
use nnnoiseless::DenoiseState;

pub const RNNOISE_FRAME_SIZE: usize = 480; // 10ms @ 48 kHz

/// Real-time level & voice-activity meter snapshot for UI meters.
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioMeter {
    pub rms_db: f32,
    pub peak_db: f32,
    pub vad_prob: f32,
    pub gate_open: bool,
}

#[inline]
pub fn lin_to_db(x: f32) -> f32 {
    if x <= 1e-6 {
        -96.0
    } else {
        20.0 * x.log10()
    }
}

#[inline]
pub fn db_to_lin(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// 2nd-order Butterworth high-pass biquad filter (removes rumble, desk bumps, AC hum).
#[derive(Debug, Clone)]
pub struct HighPassFilter {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
    cutoff_hz: f32,
    sample_rate: f32,
}

impl HighPassFilter {
    pub fn new(cutoff_hz: f32, sample_rate: f32) -> Self {
        let mut s = Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
            cutoff_hz: -1.0,
            sample_rate,
        };
        s.set_cutoff(cutoff_hz);
        s
    }

    pub fn set_cutoff(&mut self, cutoff_hz: f32) {
        if (self.cutoff_hz - cutoff_hz).abs() < 0.5 {
            return;
        }
        self.cutoff_hz = cutoff_hz;
        if cutoff_hz < 5.0 {
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            return;
        }
        let w0 = 2.0 * std::f32::consts::PI * cutoff_hz / self.sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 + cos_w0) * 0.5) / a0;
        self.b1 = (-(1.0 + cos_w0)) / a0;
        self.b2 = ((1.0 + cos_w0) * 0.5) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        if self.cutoff_hz < 5.0 {
            return x;
        }
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// Smooth hysteresis noise gate (prevents keyboard clicks & breathing from triggering).
#[derive(Debug, Clone)]
pub struct NoiseGate {
    open_thresh: f32,
    close_thresh: f32,
    env: f32,
    gain: f32,
    hold_samples: usize,
    hold_counter: usize,
    attack_coeff: f32,
    release_coeff: f32,
    pub is_open: bool,
}

impl NoiseGate {
    pub fn new(threshold_db: f32, sample_rate: f32) -> Self {
        Self {
            open_thresh: db_to_lin(threshold_db),
            close_thresh: db_to_lin(threshold_db - 4.0),
            env: 0.0,
            gain: 0.0,
            hold_samples: (sample_rate * 0.12) as usize, // 120ms hold
            hold_counter: 0,
            attack_coeff: (-1.0 / (sample_rate * 0.004)).exp(),
            release_coeff: (-1.0 / (sample_rate * 0.085)).exp(),
            is_open: false,
        }
    }

    pub fn set_threshold_db(&mut self, threshold_db: f32) {
        self.open_thresh = db_to_lin(threshold_db);
        self.close_thresh = db_to_lin(threshold_db - 4.0);
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let abs_x = x.abs();
        let coeff = if abs_x > self.env { 0.9 } else { 0.998 };
        self.env = coeff * self.env + (1.0 - coeff) * abs_x;

        if self.env >= self.open_thresh {
            self.is_open = true;
            self.hold_counter = self.hold_samples;
        } else if self.env < self.close_thresh {
            if self.hold_counter > 0 {
                self.hold_counter -= 1;
            } else {
                self.is_open = false;
            }
        }

        let target = if self.is_open { 1.0 } else { 0.0 };
        let g_coeff = if target > self.gain {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.gain = g_coeff * self.gain + (1.0 - g_coeff) * target;
        x * self.gain
    }
}

/// Soft-knee compressor / AGC + brickwall limiter (-0.5 dBFS).
#[derive(Debug, Clone)]
pub struct CompressorAgc {
    env: f32,
    makeup: f32,
    threshold: f32,
    ratio: f32,
    ceiling: f32,
    attack: f32,
    release: f32,
}

impl CompressorAgc {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            env: 0.0,
            makeup: db_to_lin(3.5),
            threshold: db_to_lin(-18.0),
            ratio: 3.0,
            ceiling: db_to_lin(-0.5),
            attack: (-1.0 / (sample_rate * 0.006)).exp(),
            release: (-1.0 / (sample_rate * 0.09)).exp(),
        }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let abs_x = x.abs();
        let coeff = if abs_x > self.env {
            self.attack
        } else {
            self.release
        };
        self.env = coeff * self.env + (1.0 - coeff) * abs_x;

        let gain = if self.env > self.threshold {
            let over_db = lin_to_db(self.env / self.threshold);
            let reduced_db = over_db * (1.0 - 1.0 / self.ratio);
            db_to_lin(-reduced_db)
        } else {
            1.0
        };

        (x * gain * self.makeup).clamp(-self.ceiling, self.ceiling)
    }
}

/// Complete per-channel DSP pipeline (instantiated for BOTH sender AND each receiver).
///
/// NOTE: `nnnoiseless` (RNNoise) operates on `f32` scaled to `[-32768.0, 32767.0]`,
/// NOT normalized `[-1.0, 1.0]`! Scaling is strictly applied on entry & exit.
pub struct VoiceDsp {
    sample_rate: f32,
    hpf: HighPassFilter,
    denoise_state: Box<DenoiseState<'static>>,
    in_acc: Vec<f32>,
    out_queue: Vec<f32>,
    rnnoise_in: [f32; RNNOISE_FRAME_SIZE],
    rnnoise_out: [f32; RNNOISE_FRAME_SIZE],
    ultra_noise_floor: f32,
    ultra_gain: f32,
    gate: NoiseGate,
    comp: CompressorAgc,
    last_vad: f32,
}

impl VoiceDsp {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            hpf: HighPassFilter::new(75.0, sample_rate),
            denoise_state: DenoiseState::new(),
            in_acc: Vec::with_capacity(RNNOISE_FRAME_SIZE * 2),
            out_queue: Vec::with_capacity(RNNOISE_FRAME_SIZE * 2),
            rnnoise_in: [0.0; RNNOISE_FRAME_SIZE],
            rnnoise_out: [0.0; RNNOISE_FRAME_SIZE],
            ultra_noise_floor: 0.002,
            ultra_gain: 1.0,
            gate: NoiseGate::new(-48.0, sample_rate),
            comp: CompressorAgc::new(sample_rate),
            last_vad: 0.0,
        }
    }

    pub fn last_vad(&self) -> f32 {
        self.last_vad
    }

    /// Process a mono buffer in-place with configurable noise cancellation, HPF, gate & AGC.
    #[allow(clippy::too_many_arguments)]
    pub fn process_mono(
        &mut self,
        samples: &mut [f32],
        denoise: DenoiseMode,
        high_pass_hz: f32,
        noise_gate_db: f32,
        use_compressor: bool,
        gain: f32,
    ) -> AudioMeter {
        self.hpf.set_cutoff(high_pass_hz);
        self.gate.set_threshold_db(noise_gate_db);

        // Step 1: High-pass + input gain.
        for s in samples.iter_mut() {
            *s = self.hpf.process(*s * gain);
        }

        // Step 2: Noise cancellation (RNNoise / Killa Ultra).
        match denoise {
            DenoiseMode::Off => {
                // Estimate VAD energy directly from RMS.
                let sum_sq: f32 = samples.iter().map(|v| v * v).sum();
                let rms = (sum_sq / samples.len().max(1) as f32).sqrt();
                self.last_vad = (rms * 14.0).clamp(0.0, 1.0);
            }
            DenoiseMode::Rnnoise | DenoiseMode::KillaUltra => {
                let ultra = denoise == DenoiseMode::KillaUltra;
                self.in_acc.extend_from_slice(samples);
                while self.in_acc.len() >= RNNOISE_FRAME_SIZE {
                    for i in 0..RNNOISE_FRAME_SIZE {
                        // CRITICAL: nnnoiseless expects 16-bit PCM range [-32768.0, 32767.0]
                        self.rnnoise_in[i] = self.in_acc[i].clamp(-1.0, 1.0) * 32768.0;
                    }
                    self.in_acc.drain(0..RNNOISE_FRAME_SIZE);
                    let vad = self
                        .denoise_state
                        .process_frame(&mut self.rnnoise_out, &self.rnnoise_in);
                    self.last_vad = vad;

                    // Compute frame energy for Killa Ultra post-expander.
                    let mut frame_sq = 0.0f32;
                    for i in 0..RNNOISE_FRAME_SIZE {
                        let y = self.rnnoise_out[i] / 32768.0;
                        self.rnnoise_out[i] = y;
                        frame_sq += y * y;
                    }
                    let frame_rms = (frame_sq / RNNOISE_FRAME_SIZE as f32).sqrt();

                    let mult = if ultra {
                        // Adaptive noise floor tracking during low-VAD frames.
                        if vad < 0.25 {
                            self.ultra_noise_floor =
                                0.92 * self.ultra_noise_floor + 0.08 * frame_rms.max(0.0002);
                        }
                        let target = if vad >= 0.55 {
                            1.0
                        } else if vad >= 0.22 || frame_rms > self.ultra_noise_floor * 3.5 {
                            // Smooth soft-expander ramp
                            let t = ((vad - 0.15) / 0.45).clamp(0.0, 1.0);
                            0.18 + 0.82 * t * t
                        } else {
                            // Deep suppression between words
                            0.04
                        };
                        self.ultra_gain = 0.65 * self.ultra_gain + 0.35 * target;
                        self.ultra_gain
                    } else {
                        1.0
                    };

                    for &y in &self.rnnoise_out {
                        self.out_queue.push(y * mult);
                    }
                }

                // Drain processed samples (zero-pad only during initial 10ms prime).
                for s in samples.iter_mut() {
                    if !self.out_queue.is_empty() {
                        *s = self.out_queue.remove(0);
                    } else {
                        *s = 0.0;
                    }
                }
            }
        }

        // Step 3: Noise gate + Compressor/AGC + metering.
        let mut sum_sq = 0.0f32;
        let mut peak = 0.0f32;
        for s in samples.iter_mut() {
            let mut v = *s;
            if noise_gate_db > -79.0 {
                v = self.gate.process(v);
            } else {
                self.gate.is_open = true;
            }
            if use_compressor {
                v = self.comp.process(v);
            }
            v = v.clamp(-1.0, 1.0);
            *s = v;
            sum_sq += v * v;
            let a = v.abs();
            if a > peak {
                peak = a;
            }
        }

        let rms = (sum_sq / samples.len().max(1) as f32).sqrt();
        AudioMeter {
            rms_db: lin_to_db(rms),
            peak_db: lin_to_db(peak),
            vad_prob: self.last_vad,
            gate_open: self.gate.is_open,
        }
    }

    /// Apply DSP to interleaved stereo samples by processing left/right via mono-summed sidechain.
    #[allow(clippy::too_many_arguments)]
    pub fn process_interleaved_stereo(
        &mut self,
        stereo: &mut [f32],
        denoise: DenoiseMode,
        high_pass_hz: f32,
        noise_gate_db: f32,
        use_compressor: bool,
        gain: f32,
    ) -> AudioMeter {
        let frames = stereo.len() / 2;
        if frames == 0 {
            return AudioMeter::default();
        }
        let mut mono = vec![0.0f32; frames];
        for i in 0..frames {
            mono[i] = 0.5 * (stereo[i * 2] + stereo[i * 2 + 1]);
        }
        let meter = self.process_mono(
            &mut mono,
            denoise,
            high_pass_hz,
            noise_gate_db,
            use_compressor,
            gain,
        );
        if denoise == DenoiseMode::Off {
            // Preserve true stereo width when denoiser is bypassed.
            let mut sum_sq = 0.0f32;
            let mut peak = 0.0f32;
            for i in 0..frames {
                let mut l = stereo[i * 2] * gain;
                let mut r = stereo[i * 2 + 1] * gain;
                if noise_gate_db > -79.0 && !self.gate.is_open {
                    l *= 0.05;
                    r *= 0.05;
                }
                if use_compressor {
                    l = l.clamp(-0.95, 0.95);
                    r = r.clamp(-0.95, 0.95);
                }
                stereo[i * 2] = l;
                stereo[i * 2 + 1] = r;
                sum_sq += 0.5 * (l * l + r * r);
                peak = peak.max(l.abs()).max(r.abs());
            }
            let rms = (sum_sq / frames as f32).sqrt();
            return AudioMeter {
                rms_db: lin_to_db(rms),
                peak_db: lin_to_db(peak),
                vad_prob: meter.vad_prob,
                gate_open: meter.gate_open,
            };
        }
        // When denoiser is active, output crisp denoised dual-mono stereo.
        for i in 0..frames {
            let v = mono[i];
            stereo[i * 2] = v;
            stereo[i * 2 + 1] = v;
        }
        meter
    }
}

/// Resample arbitrary-rate mono/stereo audio to 48 kHz using clean linear interpolation.
pub fn resample_linear(input: &[f32], channels: usize, src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if src_rate == dst_rate || input.is_empty() || channels == 0 {
        return input.to_vec();
    }
    let in_frames = input.len() / channels;
    let out_frames = ((in_frames as f64) * (dst_rate as f64) / (src_rate as f64)).round() as usize;
    if out_frames == 0 {
        return Vec::new();
    }
    let mut out = vec![0.0f32; out_frames * channels];
    let ratio = (src_rate as f64) / (dst_rate as f64);
    for i in 0..out_frames {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let idx1 = (idx + 1).min(in_frames - 1);
        for c in 0..channels {
            let a = input[idx * channels + c];
            let b = input[idx1 * channels + c];
            out[i * channels + c] = a + (b - a) * frac;
        }
    }
    out
}

pub fn make_sine_test_tone(sample_rate: f32, freq_hz: f32, frames: usize, amp: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| (2.0 * std::f32::consts::PI * freq_hz * (i as f32) / sample_rate).sin() * amp)
        .collect()
}

pub fn silence_sample_rate_guard(sr: f32) -> f32 {
    if sr > 1000.0 { sr } else { 48_000.0 }
}

pub fn _unused_sample_rate_ref(dsp: &VoiceDsp) -> f32 {
    dsp.sample_rate
}
