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

// ---------------------------------------------------------------------------
// Pure-Rust Real-Time Acoustic Echo Canceller (AEC)
// ---------------------------------------------------------------------------
// Architecture:
//   1. 48 kHz -> 16 kHz decimated circular far-end reference buffer (256 ms tail).
//   2. Automatic normalized cross-correlation delay tracker scanning 0..200 ms
//      (handles 0 ms headset crosstalk, ~30 ms WASAPI latency, and ~150 ms speakers/BT).
//   3. 512-tap (32 ms @ 16 kHz) Normalized LMS adaptive filter centered around the
//      tracked acoustic delay, with double-talk freeze protection.
//   4. Zero-coloration full-48 kHz subtraction (`mic_48k - upsample(echo_est_16k)`)
//      plus double-talk-aware smooth Residual Echo Suppressor (RES).
//   5. Bit-exact transparent bypass whenever far-end playback is silent.

const AEC_DECIM: usize = 3; // 48 kHz -> 16 kHz
const AEC_FAR_HIST_16K: usize = 4096; // 256 ms @ 16 kHz
const AEC_TAPS_16K: usize = 512; // 32 ms active NLMS impulse window @ 16 kHz
const AEC_MAX_LAG_16K: usize = 3200; // 200 ms max speaker->mic delay
const AEC_CORR_WIN_16K: usize = 320; // 20 ms correlation window @ 16 kHz

pub struct AcousticEchoCanceller {
    /// Circular/sliding 16 kHz far-end playback history (most recent sample at end).
    far_hist: Vec<f32>,
    /// Sliding 16 kHz mic history used for periodic delay estimation.
    mic_hist: Vec<f32>,
    /// 512-tap NLMS adaptive filter weights @ 16 kHz.
    weights: Vec<f32>,
    /// Tracked start lag (in 16 kHz samples) for the 512-tap NLMS window.
    delay_offset_16k: usize,
    /// True once delay tracker has locked onto a real echo peak.
    delay_locked: bool,
    /// Smoothed normalized cross-correlation peak (0.0..1.0).
    peak_corr: f32,
    /// Smoothed acoustic coupling ratio (mic_rms / far_rms) when far-end dominates.
    est_coupling: f32,
    /// Current sample-smoothed residual echo suppressor gain (0.04..1.0).
    res_gain: f32,
    /// Previous 16 kHz echo estimate sample for glitch-free linear upsampling to 48 kHz.
    prev_echo_16k: f32,
    /// Counts 16 kHz samples processed since last delay correlation sweep.
    samples_since_delay_check: usize,
    /// Smoothed ERLE (echo return loss enhancement) tracker.
    smoothed_erle: f32,
}

impl Default for AcousticEchoCanceller {
    fn default() -> Self {
        Self::new()
    }
}

impl AcousticEchoCanceller {
    pub fn new() -> Self {
        Self {
            far_hist: vec![0.0; AEC_FAR_HIST_16K],
            mic_hist: vec![0.0; AEC_CORR_WIN_16K],
            weights: vec![0.0; AEC_TAPS_16K],
            delay_offset_16k: 0,
            delay_locked: false,
            peak_corr: 0.0,
            est_coupling: 0.35,
            res_gain: 1.0,
            prev_echo_16k: 0.0,
            samples_since_delay_check: AEC_CORR_WIN_16K,
            smoothed_erle: 1.0,
        }
    }

    pub fn reset(&mut self) {
        self.far_hist.fill(0.0);
        self.mic_hist.fill(0.0);
        self.weights.fill(0.0);
        self.delay_offset_16k = 0;
        self.delay_locked = false;
        self.peak_corr = 0.0;
        self.est_coupling = 0.35;
        self.res_gain = 1.0;
        self.prev_echo_16k = 0.0;
        self.samples_since_delay_check = AEC_CORR_WIN_16K;
        self.smoothed_erle = 1.0;
    }

    /// Process one mono 48 kHz mic frame in-place using the synchronized mono 48 kHz far-end playback reference.
    pub fn process_frame(&mut self, mic_48k: &mut [f32], far_48k: &[f32]) {
        let n48 = mic_48k.len();
        let n16 = n48 / AEC_DECIM;
        if n16 == 0 {
            return;
        }

        // 1. Decimate mic & far-end 48 kHz -> 16 kHz (3-tap anti-aliasing box filter).
        let mut far_16k = Vec::with_capacity(n16);
        let mut mic_16k = Vec::with_capacity(n16);
        for k in 0..n16 {
            let b = k * AEC_DECIM;
            let f0 = far_48k.get(b).copied().unwrap_or(0.0);
            let f1 = far_48k.get(b + 1).copied().unwrap_or(0.0);
            let f2 = far_48k.get(b + 2).copied().unwrap_or(0.0);
            far_16k.push((f0 + f1 + f2) * (1.0 / 3.0));
            mic_16k.push((mic_48k[b] + mic_48k[b + 1] + mic_48k[b + 2]) * (1.0 / 3.0));
        }

        // Append to fixed-length sliding histories.
        let keep_far = AEC_FAR_HIST_16K.saturating_sub(n16);
        self.far_hist.copy_within(n16..AEC_FAR_HIST_16K, 0);
        self.far_hist[keep_far..].copy_from_slice(&far_16k);

        let keep_mic = AEC_CORR_WIN_16K.saturating_sub(n16);
        if n16 >= AEC_CORR_WIN_16K {
            self.mic_hist
                .copy_from_slice(&mic_16k[n16 - AEC_CORR_WIN_16K..]);
        } else {
            self.mic_hist.copy_within(n16..AEC_CORR_WIN_16K, 0);
            self.mic_hist[keep_mic..].copy_from_slice(&mic_16k);
        }

        // 2. Check if far-end has meaningful energy anywhere in the 200 ms echo tail.
        let far_tail_slice = &self.far_hist[AEC_FAR_HIST_16K - AEC_MAX_LAG_16K - n16..];
        let far_tail_sq: f32 = far_tail_slice.iter().map(|v| v * v).sum();
        let far_tail_rms = (far_tail_sq / far_tail_slice.len().max(1) as f32).sqrt();
        if far_tail_rms < 0.0012 {
            // Far-end is silent -> transparent bypass (smoothly restore gain to 1.0 if needed).
            if (self.res_gain - 1.0).abs() > 1e-4 {
                for s in mic_48k.iter_mut() {
                    self.res_gain = self.res_gain * 0.985 + 0.015;
                    *s *= self.res_gain;
                }
            } else {
                self.res_gain = 1.0;
            }
            self.prev_echo_16k = 0.0;
            self.peak_corr *= 0.9;
            return;
        }

        // 3. Periodic fast delay tracking (every ~20 ms at 8 kHz stride = <0.1% CPU).
        self.samples_since_delay_check += n16;
        if self.samples_since_delay_check >= AEC_CORR_WIN_16K {
            self.samples_since_delay_check = 0;
            self.update_delay_estimate();
        }

        // Compute pre-NLMS mic & aligned far-end RMS for double-talk detection.
        let pre_mic_sq: f32 = mic_16k.iter().map(|v| v * v).sum();
        let pre_mic_rms = (pre_mic_sq / n16 as f32).sqrt();

        let far_base_end = AEC_FAR_HIST_16K - self.delay_offset_16k;
        let far_win_start = far_base_end.saturating_sub(AEC_TAPS_16K.min(far_base_end));
        let far_win_sq: f32 = self.far_hist[far_win_start..far_base_end]
            .iter()
            .map(|v| v * v)
            .sum();
        let far_win_rms =
            (far_win_sq / (far_base_end - far_win_start).max(1) as f32).sqrt();

        // Geigel / ratio double-talk detector: freeze adaptation if near-end speech clearly dominates.
        let expected_echo_rms = (far_win_rms * self.est_coupling).max(0.001);
        let likely_double_talk = self.delay_locked
            && pre_mic_rms > expected_echo_rms * 2.1 + 0.018
            && self.peak_corr < 0.42;

        // 4. 512-tap Normalized LMS linear echo cancellation @ 16 kHz.
        let mu = if likely_double_talk { 0.02 } else { 0.55 };
        let mut echo_est_16k = vec![0.0f32; n16];
        let mut err_sq_16k = 0.0f32;

        let hist_base = AEC_FAR_HIST_16K - n16;
        for k in 0..n16 {
            let cur_far_idx = hist_base + k;
            let lag_end = cur_far_idx.saturating_sub(self.delay_offset_16k);
            let avail_taps = AEC_TAPS_16K.min(lag_end + 1);
            let start = lag_end + 1 - avail_taps;
            let far_slice = &self.far_hist[start..=lag_end];
            // far_slice is chronological (oldest -> newest); weights[0] corresponds to newest (lag_end).
            let mut y_hat = 0.0f32;
            let mut x_energy = 1e-3f32;
            for t in 0..avail_taps {
                let x = far_slice[avail_taps - 1 - t];
                y_hat += self.weights[t] * x;
                x_energy += x * x;
            }
            let err = mic_16k[k] - y_hat;
            echo_est_16k[k] = y_hat;
            err_sq_16k += err * err;

            if far_win_rms > 0.0015 {
                let step = (mu * err) / (x_energy + 0.015);
                for t in 0..avail_taps {
                    let x = far_slice[avail_taps - 1 - t];
                    let w = self.weights[t] * 0.99995 + step * x;
                    self.weights[t] = w.clamp(-2.5, 2.5);
                }
            }
        }

        let err_rms_16k = (err_sq_16k / n16 as f32).sqrt();
        let frame_erle = (pre_mic_rms / (err_rms_16k + 1e-6)).clamp(0.5, 20.0);
        if !likely_double_talk && far_win_rms > 0.004 && pre_mic_rms > 0.002 {
            self.smoothed_erle = self.smoothed_erle * 0.85 + frame_erle * 0.15;
            let inst_coupling = (pre_mic_rms / far_win_rms).clamp(0.03, 2.5);
            if frame_erle > 1.35 || self.peak_corr > 0.35 {
                self.est_coupling = self.est_coupling * 0.92 + inst_coupling * 0.08;
            }
        }

        // 5. Subtract linearly upsampled echo estimate directly at full 48 kHz (zero speech coloration!).
        let mut prev_e = self.prev_echo_16k;
        let mut post_sq_48k = 0.0f32;
        for k in 0..n16 {
            let cur_e = echo_est_16k[k];
            let b = k * AEC_DECIM;
            let e0 = prev_e * (2.0 / 3.0) + cur_e * (1.0 / 3.0);
            let e1 = prev_e * (1.0 / 3.0) + cur_e * (2.0 / 3.0);
            let e2 = cur_e;
            mic_48k[b] -= e0;
            mic_48k[b + 1] -= e1;
            mic_48k[b + 2] -= e2;
            post_sq_48k += mic_48k[b] * mic_48k[b]
                + mic_48k[b + 1] * mic_48k[b + 1]
                + mic_48k[b + 2] * mic_48k[b + 2];
            prev_e = cur_e;
        }
        self.prev_echo_16k = prev_e;
        let post_rms_48k = (post_sq_48k / (n16 * AEC_DECIM) as f32).sqrt();

        // 6. Double-talk-aware Residual Echo Suppressor (removes nonlinear headset buzz & >8 kHz leak).
        let pred_echo_rms = (far_win_rms * self.est_coupling).max(0.001);
        let suppression_ratio = post_rms_48k / (pre_mic_rms + 1e-6);
        let target_gain = if far_win_rms < 0.0025 {
            1.0
        } else if (suppression_ratio < 0.62 && post_rms_48k < pred_echo_rms * 1.15)
            || (self.peak_corr > 0.42 && post_rms_48k < pred_echo_rms * 0.95)
        {
            // Far-end echo dominates and linear filter canceled most of it -> suppress remaining tail deeply.
            0.04
        } else if post_rms_48k > pred_echo_rms * 1.45 + 0.014 {
            // Near-end user is clearly speaking -> open cleanly (preserve double-talk!).
            1.0
        } else if self.peak_corr > 0.25 || self.smoothed_erle > 1.4 {
            // Transitional zone: smooth Wiener-like attenuation.
            let ratio = ((post_rms_48k - pred_echo_rms * 0.55) / (pred_echo_rms * 0.9 + 0.008))
                .clamp(0.0, 1.0);
            0.06 + 0.94 * ratio * ratio
        } else {
            1.0
        };

        // Smooth sample-by-sample gain (fast 6ms open, gentle 30ms close -> zero clicking/pumping).
        let coeff = if target_gain > self.res_gain {
            0.9965 // ~6ms attack @ 48 kHz
        } else {
            0.9992 // ~26ms release @ 48 kHz
        };
        for s in mic_48k.iter_mut() {
            self.res_gain = coeff * self.res_gain + (1.0 - coeff) * target_gain;
            *s = (*s * self.res_gain).clamp(-1.0, 1.0);
        }
    }

    fn update_delay_estimate(&mut self) {
        let mic_e: f32 = self
            .mic_hist
            .iter()
            .step_by(2)
            .map(|v| v * v)
            .sum();
        if mic_e < 1e-5 {
            self.peak_corr *= 0.85;
            return;
        }

        let hist_end = AEC_FAR_HIST_16K;
        let max_lag = AEC_MAX_LAG_16K.min(hist_end.saturating_sub(AEC_CORR_WIN_16K + 1));
        let mut best_corr = 0.0f32;
        let mut best_lag = self.delay_offset_16k;

        // Coarse sweep over 0..200 ms with 0.5 ms step (8 samples @ 16 kHz).
        let mut lag = 0usize;
        while lag <= max_lag {
            let corr = self.eval_lag_corr(lag, mic_e);
            if corr > best_corr {
                best_corr = corr;
                best_lag = lag;
            }
            lag += 8;
        }

        // Fine refinement ±12 samples around peak.
        let fine_lo = best_lag.saturating_sub(12);
        let fine_hi = (best_lag + 12).min(max_lag);
        let mut fl = fine_lo;
        while fl <= fine_hi {
            let corr = self.eval_lag_corr(fl, mic_e);
            if corr > best_corr {
                best_corr = corr;
                best_lag = fl;
            }
            fl += 2;
        }

        if best_corr > 0.26 {
            self.peak_corr = self.peak_corr * 0.55 + best_corr * 0.45;
            // Place the detected impulse peak ~4 ms (64 samples @ 16 kHz) inside our 32 ms NLMS window.
            let target_offset = best_lag.saturating_sub(64);
            let jump = (target_offset as isize - self.delay_offset_16k as isize).abs();
            if !self.delay_locked || jump > 96 {
                self.delay_offset_16k = target_offset;
                self.delay_locked = true;
                // Reset weights only on a large delay jump so NLMS re-converges cleanly.
                if jump > 96 {
                    self.weights.fill(0.0);
                }
            }
        } else {
            self.peak_corr *= 0.88;
        }
    }

    #[inline]
    fn eval_lag_corr(&self, lag: usize, mic_e: f32) -> f32 {
        let start = AEC_FAR_HIST_16K - AEC_CORR_WIN_16K - lag;
        let far_slice = &self.far_hist[start..start + AEC_CORR_WIN_16K];
        let mut dot = 0.0f32;
        let mut far_e = 0.0f32;
        let mut i = 0usize;
        while i < AEC_CORR_WIN_16K {
            let m = self.mic_hist[i];
            let f = far_slice[i];
            dot += m * f;
            far_e += f * f;
            i += 2;
        }
        if far_e < 1e-5 {
            return 0.0;
        }
        dot.abs() / ((mic_e * far_e).sqrt() + 1e-9)
    }
}
