use anyhow::Result;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Stream, StreamConfig};
use crossbeam_channel::{bounded, Receiver, Sender};
use killa_protocol::{AudioReceiverConfig, AudioSenderConfig, DenoiseMode, UserId};
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use crate::audio_codec::{KillaOpusDecoder, KillaOpusEncoder, OPUS_SAMPLE_RATE};
use crate::audio_dsp::{resample_linear, AcousticEchoCanceller, AudioMeter, VoiceDsp};

/// Outgoing encoded audio frame ready for QUIC datagram transmission.
pub struct OutgoingAudioPacket {
    pub opus_bytes: Vec<u8>,
    pub saver_opus_bytes: Option<Vec<u8>>,
    pub stereo: bool,
    pub is_app_audio: bool,
    pub speaking: bool,
}

/// Incoming decoded-ready audio packet pushed from the QUIC receiver.
pub struct IncomingAudioPacket {
    pub sender_id: UserId,
    pub opus_bytes: Vec<u8>,
    pub stereo: bool,
    pub is_app_audio: bool,
}

/// Enumerate audio input & output device names.
pub fn list_audio_devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let inputs = host
        .input_devices()
        .map(|it| {
            it.filter_map(|d| d.description().ok().map(|desc| desc.name().to_string()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let outputs = host
        .output_devices()
        .map(|it| {
            it.filter_map(|d| d.description().ok().map(|desc| desc.name().to_string()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    (inputs, outputs)
}

struct PeerAudioState {
    decoder: KillaOpusDecoder,
    dsp: VoiceDsp,
    jitter: VecDeque<f32>, // interleaved stereo @ 48 kHz
    stereo: bool,
    primed: bool,
    /// Last output stereo sample (used for smooth exponential fade-out on brief packet underruns instead of hard clicks).
    last_l: f32,
    last_r: f32,
    /// Consecutive 10ms ticks with an empty jitter buffer before requiring re-prime.
    underrun_ticks: u8,
    /// Remaining frames of 2ms fade-in when resuming after an underrun/re-prime.
    fade_in_rem: u16,
}

impl PeerAudioState {
    fn new(stereo: bool) -> Result<Self> {
        Ok(Self {
            decoder: KillaOpusDecoder::new(stereo)?,
            dsp: VoiceDsp::new(OPUS_SAMPLE_RATE as f32),
            jitter: VecDeque::with_capacity(OPUS_SAMPLE_RATE as usize / 2),
            stereo,
            primed: false,
            last_l: 0.0,
            last_r: 0.0,
            underrun_ticks: 0,
            fade_in_rem: 0,
        })
    }
}

/// Complete real-time 48 kHz audio engine:
/// - Sender mic capture -> HPF -> RNNoise / Killa Ultra -> Gate -> Compressor/AGC -> 32–510kbps Opus
/// - Optional live mic loopback test (hear your own post-DSP/post-Opus voice!)
/// - Per-participant Receiver jitter buffer + independent RNNoise / Killa Ultra / Gate / Volume (0–300%) / Pan / Mono mixer
/// - Soundboard SFX mixer
pub struct AudioEngine {
    sender_cfg: Arc<RwLock<AudioSenderConfig>>,
    receiver_cfgs: Arc<RwLock<HashMap<UserId, AudioReceiverConfig>>>,
    stream_volumes: Arc<RwLock<HashMap<UserId, (f32, bool)>>>,
    master_volume: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
    deafened: Arc<AtomicBool>,
    ptt_active: Arc<AtomicBool>,
    loopback_test: Arc<AtomicBool>,
    mic_meter: Arc<RwLock<AudioMeter>>,
    sfx_queue: Arc<Mutex<VecDeque<f32>>>,
    incoming_tx: Sender<IncomingAudioPacket>,
    _in_stream: Option<Stream>,
    _out_stream: Option<Stream>,
    stop: Arc<AtomicBool>,
}

impl AudioEngine {
    pub fn start(
        input_device_name: Option<&str>,
        output_device_name: Option<&str>,
        sender_cfg: AudioSenderConfig,
        outgoing_tx: Sender<OutgoingAudioPacket>,
    ) -> Result<Self> {
        let sender_cfg = Arc::new(RwLock::new(sender_cfg));
        let receiver_cfgs = Arc::new(RwLock::new(HashMap::new()));
        let stream_volumes = Arc::new(RwLock::new(HashMap::new()));
        let master_volume = Arc::new(AtomicU32::new(2.0f32.to_bits()));
        let muted = Arc::new(AtomicBool::new(false));
        let deafened = Arc::new(AtomicBool::new(false));
        let ptt_active = Arc::new(AtomicBool::new(false));
        let loopback_test = Arc::new(AtomicBool::new(false));
        let mic_meter = Arc::new(RwLock::new(AudioMeter::default()));
        let sfx_queue = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(96_000)));
        let stop = Arc::new(AtomicBool::new(false));

        let (raw_in_tx, raw_in_rx) = bounded::<Vec<f32>>(64);
        let (incoming_tx, incoming_rx) = bounded::<IncomingAudioPacket>(256);
        let (loopback_tx, loopback_rx) = bounded::<Vec<f32>>(32);
        // Shared mono 48 kHz far-end playback reference fed into Acoustic Echo Cancellation (AEC).
        let aec_ref_buf = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(9_600)));

        let host = cpal::default_host();

        // Pick input device.
        let in_dev = input_device_name
            .and_then(|name| {
                host.input_devices()
                    .ok()?
                    .find(|d| d.description().ok().is_some_and(|desc| desc.name() == name))
            })
            .or_else(|| host.default_input_device());

        let mut in_stream = None;
        if let Some(dev) = in_dev {
            match build_input_stream(&dev, raw_in_tx) {
                Ok(s) => {
                    let _ = s.play();
                    in_stream = Some(s);
                }
                Err(e) => tracing::warn!("input audio stream unavailable: {e}"),
            }
        }

        // Sender DSP + Opus encoder worker thread.
        {
            let cfg_arc = sender_cfg.clone();
            let muted_a = muted.clone();
            let ptt_a = ptt_active.clone();
            let lb_a = loopback_test.clone();
            let meter_a = mic_meter.clone();
            let aec_ref_a = aec_ref_buf.clone();
            let stop_a = stop.clone();
            std::thread::Builder::new()
                .name("killa-audio-tx".into())
                .spawn(move || {
                    sender_worker(
                        raw_in_rx,
                        outgoing_tx,
                        loopback_tx,
                        cfg_arc,
                        muted_a,
                        ptt_a,
                        lb_a,
                        meter_a,
                        aec_ref_a,
                        stop_a,
                    );
                })?;
        }

        // Receiver mixer + output device.
        let out_dev = output_device_name
            .and_then(|name| {
                host.output_devices()
                    .ok()?
                    .find(|d| d.description().ok().is_some_and(|desc| desc.name() == name))
            })
            .or_else(|| host.default_output_device());

        let mix_out_buf = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(96_000)));
        {
            let rx_cfgs = receiver_cfgs.clone();
            let st_vols = stream_volumes.clone();
            let master_vol = master_volume.clone();
            let deaf_a = deafened.clone();
            let sfx_a = sfx_queue.clone();
            let out_buf = mix_out_buf.clone();
            let aec_ref_r = aec_ref_buf.clone();
            let lb_r = loopback_test.clone();
            let stop_a = stop.clone();
            std::thread::Builder::new()
                .name("killa-audio-rx".into())
                .spawn(move || {
                    receiver_mixer_worker(
                        incoming_rx,
                        loopback_rx,
                        rx_cfgs,
                        st_vols,
                        master_vol,
                        deaf_a,
                        sfx_a,
                        out_buf,
                        aec_ref_r,
                        lb_r,
                        stop_a,
                    );
                })?;
        }

        let mut out_stream = None;
        if let Some(dev) = out_dev {
            match build_output_stream(&dev, mix_out_buf) {
                Ok(s) => {
                    let _ = s.play();
                    out_stream = Some(s);
                }
                Err(e) => tracing::warn!("output audio stream unavailable: {e}"),
            }
        }

        Ok(Self {
            sender_cfg,
            receiver_cfgs,
            stream_volumes,
            master_volume,
            muted,
            deafened,
            ptt_active,
            loopback_test,
            mic_meter,
            sfx_queue,
            incoming_tx,
            _in_stream: in_stream,
            _out_stream: out_stream,
            stop,
        })
    }

    pub fn update_sender_config(&self, mut cfg: AudioSenderConfig) {
        cfg.clamp();
        *self.sender_cfg.write() = cfg;
    }

    pub fn set_peer_receiver_config(&self, peer_id: UserId, mut cfg: AudioReceiverConfig) {
        cfg.clamp();
        self.receiver_cfgs.write().insert(peer_id, cfg);
    }

    pub fn set_stream_volume(&self, peer_id: UserId, volume: f32, muted: bool) {
        self.stream_volumes
            .write()
            .insert(peer_id, (volume.clamp(0.0, 5.0), muted));
    }

    pub fn set_master_volume(&self, volume: f32) {
        self.master_volume
            .store(volume.clamp(0.0, 5.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }

    pub fn set_deafened(&self, deafened: bool) {
        self.deafened.store(deafened, Ordering::Relaxed);
    }

    pub fn set_ptt_active(&self, active: bool) {
        self.ptt_active.store(active, Ordering::Relaxed);
    }

    pub fn set_loopback_test(&self, enabled: bool) {
        self.loopback_test.store(enabled, Ordering::Relaxed);
    }

    pub fn mic_meter(&self) -> AudioMeter {
        *self.mic_meter.read()
    }

    pub fn push_incoming(&self, pkt: IncomingAudioPacket) {
        let _ = self.incoming_tx.try_send(pkt);
    }

    pub fn play_sfx_stereo_48k(&self, samples: &[f32]) {
        let mut q = self.sfx_queue.lock();
        if q.len() < 48_000 * 20 {
            q.extend(samples.iter().copied());
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn build_input_stream(dev: &Device, tx: Sender<Vec<f32>>) -> Result<Stream> {
    let default_cfg = dev.default_input_config()?;
    let sr = default_cfg.sample_rate();
    let ch = default_cfg.channels() as usize;
    let sample_fmt = default_cfg.sample_format();
    let cfg: StreamConfig = default_cfg.into();

    let send_mono = move |mono: Vec<f32>| {
        let resampled = resample_linear(&mono, 1, sr, OPUS_SAMPLE_RATE);
        if !resampled.is_empty() {
            let _ = tx.try_send(resampled);
        }
    };

    // On multi-channel virtual devices (e.g. 8ch Voicemeeter Out), average only the first 2 active
    // channels so inactive channels 3..8 don't attenuate the mic by -12 dB.
    let active_ch = ch.clamp(1, 2);

    let stream = match sample_fmt {
        cpal::SampleFormat::F32 => dev.build_input_stream(
            cfg,
            move |data: &[f32], _| {
                let frames = data.len() / ch.max(1);
                let mut mono = Vec::with_capacity(frames);
                for i in 0..frames {
                    let mut sum = 0.0f32;
                    for c in 0..active_ch {
                        sum += data[i * ch + c];
                    }
                    mono.push(sum / active_ch as f32);
                }
                send_mono(mono);
            },
            |e| tracing::debug!("audio input error: {e}"),
            None,
        )?,
        cpal::SampleFormat::I16 => dev.build_input_stream(
            cfg,
            move |data: &[i16], _| {
                let frames = data.len() / ch.max(1);
                let mut mono = Vec::with_capacity(frames);
                for i in 0..frames {
                    let mut sum = 0.0f32;
                    for c in 0..active_ch {
                        sum += data[i * ch + c] as f32 / 32768.0;
                    }
                    mono.push(sum / active_ch as f32);
                }
                send_mono(mono);
            },
            |e| tracing::debug!("audio input error: {e}"),
            None,
        )?,
        cpal::SampleFormat::I32 => dev.build_input_stream(
            cfg,
            move |data: &[i32], _| {
                let frames = data.len() / ch.max(1);
                let mut mono = Vec::with_capacity(frames);
                for i in 0..frames {
                    let mut sum = 0.0f32;
                    for c in 0..active_ch {
                        sum += data[i * ch + c] as f32 / 2_147_483_648.0;
                    }
                    mono.push(sum / active_ch as f32);
                }
                send_mono(mono);
            },
            |e| tracing::debug!("audio input error: {e}"),
            None,
        )?,
        cpal::SampleFormat::U16 => dev.build_input_stream(
            cfg,
            move |data: &[u16], _| {
                let frames = data.len() / ch.max(1);
                let mut mono = Vec::with_capacity(frames);
                for i in 0..frames {
                    let mut sum = 0.0f32;
                    for c in 0..active_ch {
                        sum += (data[i * ch + c] as f32 - 32768.0) / 32768.0;
                    }
                    mono.push(sum / active_ch as f32);
                }
                send_mono(mono);
            },
            |e| tracing::debug!("audio input error: {e}"),
            None,
        )?,
        other => return Err(anyhow::anyhow!("unsupported input sample format: {other:?}")),
    };
    Ok(stream)
}

fn build_output_stream(dev: &Device, mix_buf: Arc<Mutex<VecDeque<f32>>>) -> Result<Stream> {
    let default_cfg = dev.default_output_config()?;
    let sr = default_cfg.sample_rate();
    let ch = default_cfg.channels() as usize;
    let sample_fmt = default_cfg.sample_format();
    let cfg: StreamConfig = default_cfg.into();

    let fill_stereo = move |out_frames: usize| -> Vec<f32> {
        let need_48k_frames = if sr == OPUS_SAMPLE_RATE {
            out_frames
        } else {
            ((out_frames as f64) * (OPUS_SAMPLE_RATE as f64) / (sr as f64)).ceil() as usize
        };
        let mut stereo_48k = vec![0.0f32; need_48k_frames * 2];
        {
            let mut q = mix_buf.lock();
            for s in &mut stereo_48k {
                if let Some(v) = q.pop_front() {
                    *s = v;
                } else {
                    break;
                }
            }
        }
        resample_linear(&stereo_48k, 2, OPUS_SAMPLE_RATE, sr)
    };

    let stream = match sample_fmt {
        cpal::SampleFormat::F32 => dev.build_output_stream(
            cfg,
            move |out: &mut [f32], _| {
                let out_frames = out.len() / ch.max(1);
                let final_stereo = fill_stereo(out_frames);
                for i in 0..out_frames {
                    let l = final_stereo.get(i * 2).copied().unwrap_or(0.0);
                    let r = final_stereo.get(i * 2 + 1).copied().unwrap_or(l);
                    if ch == 1 {
                        out[i] = 0.5 * (l + r);
                    } else {
                        out[i * ch] = l;
                        out[i * ch + 1] = r;
                        for c in 2..ch {
                            out[i * ch + c] = 0.0;
                        }
                    }
                }
            },
            |e| tracing::debug!("audio output error: {e}"),
            None,
        )?,
        cpal::SampleFormat::I16 => dev.build_output_stream(
            cfg,
            move |out: &mut [i16], _| {
                let out_frames = out.len() / ch.max(1);
                let final_stereo = fill_stereo(out_frames);
                for i in 0..out_frames {
                    let l = (final_stereo.get(i * 2).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0) as i16;
                    let r = (final_stereo.get(i * 2 + 1).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0) as i16;
                    if ch == 1 {
                        out[i] = ((l as i32 + r as i32) / 2) as i16;
                    } else {
                        out[i * ch] = l;
                        out[i * ch + 1] = r;
                        for c in 2..ch {
                            out[i * ch + c] = 0;
                        }
                    }
                }
            },
            |e| tracing::debug!("audio output error: {e}"),
            None,
        )?,
        cpal::SampleFormat::I32 => dev.build_output_stream(
            cfg,
            move |out: &mut [i32], _| {
                let out_frames = out.len() / ch.max(1);
                let final_stereo = fill_stereo(out_frames);
                for i in 0..out_frames {
                    let l = (final_stereo.get(i * 2).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 2_147_483_647.0) as i32;
                    let r = (final_stereo.get(i * 2 + 1).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 2_147_483_647.0) as i32;
                    if ch == 1 {
                        out[i] = ((l as i64 + r as i64) / 2) as i32;
                    } else {
                        out[i * ch] = l;
                        out[i * ch + 1] = r;
                        for c in 2..ch {
                            out[i * ch + c] = 0;
                        }
                    }
                }
            },
            |e| tracing::debug!("audio output error: {e}"),
            None,
        )?,
        cpal::SampleFormat::U16 => dev.build_output_stream(
            cfg,
            move |out: &mut [u16], _| {
                let out_frames = out.len() / ch.max(1);
                let final_stereo = fill_stereo(out_frames);
                for i in 0..out_frames {
                    let l = ((final_stereo.get(i * 2).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0) as u16;
                    let r = ((final_stereo.get(i * 2 + 1).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0) as u16;
                    if ch == 1 {
                        out[i] = ((l as u32 + r as u32) / 2) as u16;
                    } else {
                        out[i * ch] = l;
                        out[i * ch + 1] = r;
                        for c in 2..ch {
                            out[i * ch + c] = 32768;
                        }
                    }
                }
            },
            |e| tracing::debug!("audio output error: {e}"),
            None,
        )?,
        other => return Err(anyhow::anyhow!("unsupported output sample format: {other:?}")),
    };
    Ok(stream)
}

#[allow(clippy::too_many_arguments)]
fn sender_worker(
    raw_in_rx: Receiver<Vec<f32>>,
    outgoing_tx: Sender<OutgoingAudioPacket>,
    loopback_tx: Sender<Vec<f32>>,
    cfg_arc: Arc<RwLock<AudioSenderConfig>>,
    muted: Arc<AtomicBool>,
    ptt_active: Arc<AtomicBool>,
    loopback_test: Arc<AtomicBool>,
    meter_arc: Arc<RwLock<AudioMeter>>,
    aec_ref_buf: Arc<Mutex<VecDeque<f32>>>,
    stop: Arc<AtomicBool>,
) {
    let mut dsp = VoiceDsp::new(OPUS_SAMPLE_RATE as f32);
    let mut aec = AcousticEchoCanceller::new();
    let mut far_ref = Vec::<f32>::with_capacity(960);
    let mut acc = VecDeque::<f32>::with_capacity(8192);
    let mut cur_cfg = cfg_arc.read().clone();
    let mut enc = KillaOpusEncoder::new(cur_cfg.stereo, cur_cfg.frame_ms, cur_cfg.bitrate_kbps).ok();
    let mut saver_enc = KillaOpusEncoder::new(false, cur_cfg.frame_ms, 48).ok();
    let mut loopback_dec = KillaOpusDecoder::new(cur_cfg.stereo).ok();

    while !stop.load(Ordering::Relaxed) {
        let Ok(chunk) = raw_in_rx.recv_timeout(std::time::Duration::from_millis(20)) else {
            continue;
        };
        let cfg = cfg_arc.read().clone();
        if cfg.echo_cancellation != cur_cfg.echo_cancellation {
            aec.reset();
        }
        if cfg.stereo != cur_cfg.stereo || cfg.frame_ms != cur_cfg.frame_ms {
            enc = KillaOpusEncoder::new(cfg.stereo, cfg.frame_ms, cfg.bitrate_kbps).ok();
            saver_enc = KillaOpusEncoder::new(false, cfg.frame_ms, 48).ok();
            loopback_dec = KillaOpusDecoder::new(cfg.stereo).ok();
        } else if cfg.bitrate_kbps != cur_cfg.bitrate_kbps {
            if let Some(e) = enc.as_mut() {
                e.set_bitrate_kbps(cfg.bitrate_kbps);
            }
        }
        cur_cfg = cfg;

        acc.extend(chunk);
        // Bound mic input accumulator to ~60ms so capture jitter never adds voice delay.
        if acc.len() > 2880 {
            let drop_n = acc.len() - 1440;
            acc.drain(0..drop_n);
        }
        let frame_samples = cur_cfg.samples_per_frame_48k();
        while acc.len() >= frame_samples {
            let mut mono: Vec<f32> = acc.drain(0..frame_samples).collect();

            // Pull synchronized mono far-end playback reference for Acoustic Echo Cancellation.
            far_ref.clear();
            {
                let mut rbuf = aec_ref_buf.lock();
                for _ in 0..frame_samples {
                    far_ref.push(rbuf.pop_front().unwrap_or(0.0));
                }
            }
            if cur_cfg.echo_cancellation && !loopback_test.load(Ordering::Relaxed) {
                aec.process_frame(&mut mono, &far_ref);
            }

            let meter = dsp.process_mono(
                &mut mono,
                cur_cfg.denoise,
                cur_cfg.high_pass_hz,
                cur_cfg.noise_gate_db,
                cur_cfg.compressor_agc,
                cur_cfg.input_gain,
            );
            *meter_arc.write() = meter;

            let is_muted = muted.load(Ordering::Relaxed);
            let speaking = if is_muted {
                false
            } else if cur_cfg.push_to_talk {
                ptt_active.load(Ordering::Relaxed)
            } else {
                meter.vad_prob >= cur_cfg.vad_threshold || meter.gate_open
            };

            if !speaking && cur_cfg.dtx && !loopback_test.load(Ordering::Relaxed) {
                continue;
            }
            if is_muted {
                mono.fill(0.0);
            }

            let pcm_for_enc: Vec<f32> = if cur_cfg.stereo {
                let mut st = Vec::with_capacity(frame_samples * 2);
                for &s in &mono {
                    st.push(s);
                    st.push(s);
                }
                st
            } else {
                mono.clone()
            };

            if let Some(e) = enc.as_mut() {
                if let Ok(opus_bytes) = e.encode(&pcm_for_enc) {
                    // Audition actual post-DSP + post-Opus audio when Live Mic Loopback Test is toggled!
                    if loopback_test.load(Ordering::Relaxed) {
                        if let Some(dec) = loopback_dec.as_mut() {
                            if let Ok(decoded) = dec.decode(&opus_bytes) {
                                let st = if cur_cfg.stereo {
                                    decoded
                                } else {
                                    decoded.into_iter().flat_map(|s| [s, s]).collect()
                                };
                                let _ = loopback_tx.try_send(st);
                            }
                        }
                    }

                    if speaking {
                        let saver_opus_bytes = if cur_cfg.dual_saver_layer {
                            saver_enc.as_mut().and_then(|se| se.encode(&mono).ok())
                        } else {
                            None
                        };
                        let _ = outgoing_tx.try_send(OutgoingAudioPacket {
                            opus_bytes,
                            saver_opus_bytes,
                            stereo: cur_cfg.stereo,
                            is_app_audio: false,
                            speaking: true,
                        });
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn receiver_mixer_worker(
    incoming_rx: Receiver<IncomingAudioPacket>,
    loopback_rx: Receiver<Vec<f32>>,
    rx_cfgs: Arc<RwLock<HashMap<UserId, AudioReceiverConfig>>>,
    stream_vols: Arc<RwLock<HashMap<UserId, (f32, bool)>>>,
    master_volume: Arc<AtomicU32>,
    deafened: Arc<AtomicBool>,
    sfx_queue: Arc<Mutex<VecDeque<f32>>>,
    mix_out_buf: Arc<Mutex<VecDeque<f32>>>,
    aec_ref_buf: Arc<Mutex<VecDeque<f32>>>,
    loopback_test: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let mut voice_peers: HashMap<UserId, PeerAudioState> = HashMap::new();
    let mut app_peers: HashMap<UserId, PeerAudioState> = HashMap::new();
    let mix_frames = 480usize; // 10ms tick @ 48 kHz
    let tick = std::time::Duration::from_millis(10);
    let mut next_tick = std::time::Instant::now();

    while !stop.load(Ordering::Relaxed) {
        // Drain all arriving Opus packets into per-peer jitter buffers.
        while let Ok(pkt) = incoming_rx.try_recv() {
            let map = if pkt.is_app_audio {
                &mut app_peers
            } else {
                &mut voice_peers
            };
            let needs_reset = map
                .get(&pkt.sender_id)
                .map_or(true, |p| p.stereo != pkt.stereo);
            if needs_reset {
                if let Ok(st) = PeerAudioState::new(pkt.stereo) {
                    map.insert(pkt.sender_id, st);
                }
            }
            if let Some(peer) = map.get_mut(&pkt.sender_id) {
                if let Ok(mut pcm) = peer.decoder.decode(&pkt.opus_bytes) {
                    // Convert mono decoded to interleaved stereo.
                    if !peer.stereo {
                        pcm = pcm.into_iter().flat_map(|s| [s, s]).collect();
                    }
                    // Apply per-participant RECEIVER-SIDE noise cancellation & DSP on voice packets!
                    if !pkt.is_app_audio {
                        let cfg = rx_cfgs
                            .read()
                            .get(&pkt.sender_id)
                            .cloned()
                            .unwrap_or_default();
                        if cfg.denoise != DenoiseMode::Off
                            || cfg.noise_gate_db > -79.0
                            || cfg.high_pass_hz >= 5.0
                            || cfg.compressor
                        {
                            peer.dsp.process_interleaved_stereo(
                                &mut pcm,
                                cfg.denoise,
                                cfg.high_pass_hz,
                                cfg.noise_gate_db,
                                cfg.compressor,
                                1.0,
                            );
                        }
                    }
                    peer.jitter.extend(pcm);
                    // Tight low-latency jitter caps (trim OLDEST frames on overflow so audio stays live!):
                    // - Voice: max 140 ms (13,440 stereo samples), trim down to 60 ms (5,760)
                    // - Stream Audio: max 180 ms (17,280 stereo samples), trim down to 70 ms (6,720)
                    let (max_cap, trim_to) = if pkt.is_app_audio {
                        (17_280usize, 6_720usize)
                    } else {
                        (13_440usize, 5_760usize)
                    };
                    if peer.jitter.len() > max_cap {
                        let drop_n = (peer.jitter.len() - trim_to) & !1;
                        peer.jitter.drain(0..drop_n);
                        peer.fade_in_rem = 96; // 2ms smooth crossfade after trim
                    }
                }
            }
        }

        let is_deaf = deafened.load(Ordering::Relaxed);
        let mut mix = vec![0.0f32; mix_frames * 2];

        // Mix voice peers honoring each receiver-side volume/mute/pan/mono/jitter setting.
        if !is_deaf {
            let cfgs = rx_cfgs.read();
            for (&uid, peer) in voice_peers.iter_mut() {
                let cfg = cfgs.get(&uid).cloned().unwrap_or_default();
                let target_prime = (cfg.jitter_ms.clamp(20, 120) * 48 * 2) as usize;
                if !peer.primed && peer.jitter.len() >= target_prime {
                    peer.primed = true;
                    peer.underrun_ticks = 0;
                    peer.fade_in_rem = 96;
                }
                if peer.primed && !cfg.muted {
                    let pan_l = (1.0 - cfg.pan.max(0.0)).clamp(0.0, 1.0);
                    let pan_r = (1.0 + cfg.pan.min(0.0)).clamp(0.0, 1.0);
                    let mut had_samples = false;
                    for i in 0..mix_frames {
                        let (mut l, mut r) = if peer.jitter.len() >= 2 {
                            had_samples = true;
                            let sl = peer.jitter.pop_front().unwrap_or(0.0);
                            let sr = peer.jitter.pop_front().unwrap_or(0.0);
                            if peer.fade_in_rem > 0 {
                                let g = 1.0 - (peer.fade_in_rem as f32 / 96.0);
                                peer.fade_in_rem -= 1;
                                (sl * g, sr * g)
                            } else {
                                (sl, sr)
                            }
                        } else {
                            // Smooth exponential decay on brief packet underrun (zero hard clicks!).
                            peer.last_l *= 0.96;
                            peer.last_r *= 0.96;
                            (peer.last_l, peer.last_r)
                        };
                        peer.last_l = l;
                        peer.last_r = r;
                        if cfg.mono_downmix {
                            let m = 0.5 * (l + r);
                            l = m;
                            r = m;
                        }
                        mix[i * 2] += l * cfg.volume * pan_l;
                        mix[i * 2 + 1] += r * cfg.volume * pan_r;
                    }
                    if had_samples {
                        peer.underrun_ticks = 0;
                    } else {
                        peer.underrun_ticks = peer.underrun_ticks.saturating_add(1);
                        if peer.underrun_ticks >= 3 {
                            peer.primed = false;
                            peer.last_l = 0.0;
                            peer.last_r = 0.0;
                        }
                    }
                } else if cfg.muted {
                    for _ in 0..(mix_frames * 2) {
                        peer.jitter.pop_front();
                    }
                }
            }
            drop(cfgs);

            // Mix app-stream game audio with 50ms jitter cushion & click-free underrun smoothing!
            let vols = stream_vols.read();
            for (&uid, peer) in app_peers.iter_mut() {
                let (vol, muted) = vols.get(&uid).copied().unwrap_or((1.0, false));
                // Prime to 50ms (4,800 interleaved stereo samples = 5 x 10ms Opus frames) so normal
                // internet jitter never starves continuous game/music audio.
                if !peer.primed && peer.jitter.len() >= 4_800 {
                    peer.primed = true;
                    peer.underrun_ticks = 0;
                    peer.fade_in_rem = 96;
                }
                if peer.primed && !muted {
                    let mut had_samples = false;
                    for i in 0..mix_frames {
                        let (l, r) = if peer.jitter.len() >= 2 {
                            had_samples = true;
                            let sl = peer.jitter.pop_front().unwrap_or(0.0);
                            let sr = peer.jitter.pop_front().unwrap_or(0.0);
                            if peer.fade_in_rem > 0 {
                                let g = 1.0 - (peer.fade_in_rem as f32 / 96.0);
                                peer.fade_in_rem -= 1;
                                (sl * g, sr * g)
                            } else {
                                (sl, sr)
                            }
                        } else {
                            // Soft exponential decay over ~2ms instead of hard-zero square-wave pops!
                            peer.last_l *= 0.965;
                            peer.last_r *= 0.965;
                            (peer.last_l, peer.last_r)
                        };
                        peer.last_l = l;
                        peer.last_r = r;
                        mix[i * 2] += l * vol;
                        mix[i * 2 + 1] += r * vol;
                    }
                    if had_samples {
                        peer.underrun_ticks = 0;
                    } else {
                        // Tolerate up to 40ms of brief jitter gap before re-priming (eliminates choppy restarts!).
                        peer.underrun_ticks = peer.underrun_ticks.saturating_add(1);
                        if peer.underrun_ticks >= 4 {
                            peer.primed = false;
                            peer.last_l = 0.0;
                            peer.last_r = 0.0;
                        }
                    }
                } else if muted {
                    for _ in 0..(mix_frames * 2) {
                        peer.jitter.pop_front();
                    }
                }
            }
        }

        // Mix live mic loopback audition.
        while let Ok(lb) = loopback_rx.try_recv() {
            for (i, s) in lb.iter().take(mix.len()).enumerate() {
                mix[i] += *s;
            }
        }

        // Mix soundboard SFX.
        {
            let mut sfx = sfx_queue.lock();
            for m in &mut mix {
                if let Some(s) = sfx.pop_front() {
                    *m += s;
                } else {
                    break;
                }
            }
        }

        // Apply master output volume (default 200%, adjustable 0-500%) + soft limiter to prevent clipping!
        let master_gain = f32::from_bits(master_volume.load(Ordering::Relaxed)).clamp(0.0, 5.0);
        for s in &mut mix {
            *s = (*s * master_gain).tanh();
        }

        // Feed post-gain mono playback signal to Acoustic Echo Cancellation (AEC) reference buffer!
        if !loopback_test.load(Ordering::Relaxed) {
            let mut rbuf = aec_ref_buf.lock();
            for i in 0..mix_frames {
                rbuf.push_back(0.5 * (mix[i * 2] + mix[i * 2 + 1]));
            }
            // Keep max ~100ms (4,800 mono samples) so AEC reference stays tight and synchronized.
            if rbuf.len() > 4_800 {
                let drop_n = rbuf.len() - 2_400;
                rbuf.drain(0..drop_n);
            }
        }

        {
            let mut out = mix_out_buf.lock();
            out.extend(mix);
            // Tight 80ms stereo output buffer cap (7,680 samples) instead of 500ms -> crisp low-latency playback!
            if out.len() > 7_680 {
                let drop_n = (out.len() - 5_760) & !1;
                out.drain(0..drop_n);
            }
        }

        next_tick += tick;
        let now = std::time::Instant::now();
        if next_tick > now {
            std::thread::sleep(next_tick - now);
        } else {
            next_tick = now;
        }
    }
}
