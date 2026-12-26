use anyhow::Result;
use bytes::Bytes;
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use killa_media::{
    create_decoder, create_encoder, fragment_video_frame, list_audio_devices, list_capture_windows,
    list_monitors, probe_hardware_capabilities, AppAudioCapture, AudioEngine, AudioMeter,
    BuiltinSfx, CaptureSource, CapturedFrame, FrameReassembler, IncomingAudioPacket,
    KillaOpusEncoder, LoopbackMode, MonitorTarget, OutgoingAudioPacket, ReplayAudioFrame,
    ReplayBuffer, ReplayVideoFrame, ScreenCapturer, VideoDecoder, WindowTarget,
};
use killa_media::killa_raw::fit_dimensions_even;
use crate::net::{IncomingDgramRouter, OutgoingDgramChannels};
use killa_protocol::{
    decode_datagram, encode_datagram, AudioCodec, AudioReceiverConfig, AudioSenderConfig,
    HardwareCapabilities, MediaHeader, PacketKind, RoomCipher, UserId, VideoCodec,
    VideoReceiverConfig, VideoSenderConfig, FLAG_E2EE, FLAG_SAVER_AUDIO, FLAG_STEREO,
    SERVER_RELAY_BITRATE_KBPS, SERVER_RELAY_MAX_HEIGHT, SERVER_RELAY_MAX_WIDTH,
};
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Latest decoded frame waiting to be uploaded into an `egui::TextureHandle` at 120Hz+.
#[derive(Clone)]
pub struct LatestVideoFrame {
    pub seq: u64,
    pub rgba: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    #[allow(dead_code)]
    pub backend_name: String,
    pub fps: f32,
    pub kbps: u32,
    #[allow(dead_code)]
    pub dropped_frames: u64,
    #[allow(dead_code)]
    pub codec: VideoCodec,
}

/// Live per-peer video diagnostics displayed on the Stage placeholder while waiting for frames.
#[derive(Debug, Clone, Default)]
pub struct PeerVideoDebug {
    pub rx_datagrams: u64,
    pub completed_frames: u64,
    pub dropped_frames: u64,
    pub decode_errors: u64,
    pub waiting_for_keyframe: bool,
    pub last_codec: Option<VideoCodec>,
    pub last_error: Option<String>,
}

struct PeerDecoderState {
    decoder: Option<Box<dyn VideoDecoder>>,
    reassembler: FrameReassembler,
    last_codec: Option<VideoCodec>,
    last_pref_hw: bool,
    using_hw: bool,
    got_keyframe: bool,
    keyframes_seen: u32,
    frames_fed: u32,
    decode_errors: u32,
    fell_back_sw: bool,
    last_key_req: Option<Instant>,
    seq: u64,
}

impl Default for PeerDecoderState {
    fn default() -> Self {
        Self {
            decoder: None,
            reassembler: FrameReassembler::default(),
            last_codec: None,
            last_pref_hw: true,
            using_hw: true,
            got_keyframe: false,
            keyframes_seen: 0,
            frames_fed: 0,
            decode_errors: 0,
            fell_back_sw: false,
            last_key_req: None,
            seq: 0,
        }
    }
}

pub struct StreamSessionStats {
    pub active_backend: String,
    pub active_codec: VideoCodec,
    pub sent_fps: f32,
    pub sent_kbps: u32,
    pub abr_target_kbps: u32,
    pub abr_ceiling_kbps: u32,
    #[allow(dead_code)]
    pub replay_secs: f32,
    #[allow(dead_code)]
    pub replay_frames: usize,
}

/// Which audio source(s) to record into 30-second `.mkv` replay clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ClipAudioSource {
    /// Whole Windows desktop audio (games, browser, music, and friends' voices).
    Desktop,
    /// Captured game/app window audio only (falls back to Desktop when streaming a full monitor).
    Application,
    /// Whole Windows desktop audio (Track 2) + your Microphone (Track 3).
    #[default]
    DesktopAndMic,
    /// Captured Application audio (Track 2) + your Microphone (Track 3).
    ApplicationAndMic,
}

impl ClipAudioSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Desktop => "Whole Desktop",
            Self::Application => "Captured App Only",
            Self::DesktopAndMic => "Desktop + Mic",
            Self::ApplicationAndMic => "App + Mic",
        }
    }

    pub fn includes_mic(self) -> bool {
        matches!(self, Self::DesktopAndMic | Self::ApplicationAndMic)
    }

    pub fn prefers_app_only(self) -> bool {
        matches!(self, Self::Application | Self::ApplicationAndMic)
    }
}

/// Shared lock-free / lightweight runtime state accessed by the dedicated background media threads
/// so audio capture, playback, E2EE decrypt, and video decoding continue running at 100% speed
/// even when the desktop window is minimized!
pub struct MediaRuntimeState {
    pub my_user_id: AtomicU32,
    pub in_voice: AtomicBool,
    pub e2ee_enabled: AtomicBool,
    pub am_speaking: AtomicBool,
    pub is_streaming: AtomicBool,
    pub replay_enabled: AtomicBool,
    pub replay_bg_active: AtomicBool,
    pub clip_record_mic: AtomicBool,
    /// Live QUIC RTT in tenths of a millisecond (fed into video ABR controller).
    pub live_rtt_tenths_ms: AtomicU32,
    /// Counts viewer keyframe/drop requests so ABR can back off smoothly on packet loss.
    pub viewer_nack_count: AtomicU32,
    pub room_cipher: RwLock<Option<RoomCipher>>,
    pub outgoing_dgram_tx: RwLock<Option<OutgoingDgramChannels>>,
}

impl Default for MediaRuntimeState {
    fn default() -> Self {
        Self {
            my_user_id: AtomicU32::new(0),
            in_voice: AtomicBool::new(false),
            e2ee_enabled: AtomicBool::new(true),
            am_speaking: AtomicBool::new(false),
            is_streaming: AtomicBool::new(false),
            replay_enabled: AtomicBool::new(true),
            replay_bg_active: AtomicBool::new(false),
            clip_record_mic: AtomicBool::new(true),
            live_rtt_tenths_ms: AtomicU32::new(0),
            viewer_nack_count: AtomicU32::new(0),
            room_cipher: RwLock::new(None),
            outgoing_dgram_tx: RwLock::new(None),
        }
    }
}

pub struct MediaBridge {
    pub hw_caps: HardwareCapabilities,
    pub input_devices: Vec<String>,
    pub output_devices: Vec<String>,
    pub monitors: Vec<MonitorTarget>,
    pub windows: Vec<WindowTarget>,

    pub runtime: Arc<MediaRuntimeState>,
    audio: Arc<RwLock<Option<AudioEngine>>>,
    audio_out_tx: Sender<OutgoingAudioPacket>,
    in_router: IncomingDgramRouter,
    app_audio_capture: Option<AppAudioCapture>,
    app_audio_stop: Arc<AtomicBool>,
    clip_audio_capture: Option<AppAudioCapture>,
    clip_audio_stop: Arc<AtomicBool>,

    // Preserved across audio device restarts
    saved_muted: Arc<AtomicBool>,
    saved_deafened: Arc<AtomicBool>,
    saved_ptt: Arc<AtomicBool>,
    saved_loopback: Arc<AtomicBool>,
    saved_master_volume: Arc<AtomicU32>,
    saved_audio_rx: Arc<RwLock<HashMap<UserId, AudioReceiverConfig>>>,
    saved_stream_vols: Arc<RwLock<HashMap<UserId, (f32, bool)>>>,

    capturer: Option<ScreenCapturer>,
    video_enc_stop: Arc<AtomicBool>,
    force_keyframe: Arc<AtomicBool>,
    stream_stats: Arc<RwLock<StreamSessionStats>>,

    // Dedicated standalone background replay clip recorder (works even when not streaming!)
    replay_capturer: Option<ScreenCapturer>,
    replay_enc_stop: Arc<AtomicBool>,
    replay_audio_capture: Option<AppAudioCapture>,
    replay_audio_stop: Arc<AtomicBool>,
    replay_backend_name: Arc<RwLock<String>>,

    decoders: Arc<Mutex<HashMap<UserId, PeerDecoderState>>>,
    pub latest_frames: Arc<RwLock<HashMap<UserId, LatestVideoFrame>>>,
    pub peer_video_debug: Arc<RwLock<HashMap<UserId, PeerVideoDebug>>>,
    pub video_rx_cfgs: Arc<RwLock<HashMap<UserId, VideoReceiverConfig>>>,
    #[allow(dead_code)]
    pub keyframe_req_tx: Sender<(UserId, bool)>,
    pub keyframe_req_rx: Receiver<(UserId, bool)>,

    pub replay: Arc<Mutex<ReplayBuffer>>,
    frame_id_seq: AtomicU32,
    audio_id_seq: Arc<AtomicU32>,
    start_instant: Instant,
    outgoing_dgram_tx: OutgoingDgramChannels,
    bg_stop: Arc<AtomicBool>,
}

impl MediaBridge {
    pub fn new(outgoing_dgram_tx: OutgoingDgramChannels) -> Self {
        let hw_caps = probe_hardware_capabilities();
        let (input_devices, output_devices) = list_audio_devices();
        let monitors = list_monitors();
        let windows = list_capture_windows();
        let (keyframe_req_tx, keyframe_req_rx) = unbounded();

        let runtime = Arc::new(MediaRuntimeState::default());
        *runtime.outgoing_dgram_tx.write() = Some(outgoing_dgram_tx.clone());

        let (audio_out_tx, audio_out_rx) = bounded::<OutgoingAudioPacket>(256);
        // Strictly separated bounded incoming channels: Audio NEVER waits behind video decoding!
        let (in_audio_tx, in_audio_rx) = bounded::<Bytes>(256);
        let (in_video_tx, in_video_rx) = bounded::<Bytes>(256);
        let in_router = IncomingDgramRouter {
            audio_tx: in_audio_tx,
            video_tx: in_video_tx,
        };

        let initial_audio =
            AudioEngine::start(None, None, AudioSenderConfig::default(), audio_out_tx.clone()).ok();
        let audio = Arc::new(RwLock::new(initial_audio));

        let decoders = Arc::new(Mutex::new(HashMap::<UserId, PeerDecoderState>::new()));
        let latest_frames = Arc::new(RwLock::new(HashMap::<UserId, LatestVideoFrame>::new()));
        let peer_video_debug = Arc::new(RwLock::new(HashMap::<UserId, PeerVideoDebug>::new()));
        let video_rx_cfgs = Arc::new(RwLock::new(HashMap::<UserId, VideoReceiverConfig>::new()));
        let replay = Arc::new(Mutex::new(ReplayBuffer::new(30)));
        let audio_id_seq = Arc::new(AtomicU32::new(1));
        let start_instant = Instant::now();
        let bg_stop = Arc::new(AtomicBool::new(false));

        // Dedicated background TX thread: encrypts & sends mic audio even when window is minimized!
        {
            let rt = runtime.clone();
            let seq = audio_id_seq.clone();
            let rb = replay.clone();
            let stop = bg_stop.clone();
            let _ = std::thread::Builder::new()
                .name("killa-audio-net-tx".into())
                .spawn(move || {
                    let mut last_voice_at = Instant::now() - Duration::from_secs(10);
                    while !stop.load(Ordering::Relaxed) {
                        let pkt = match audio_out_rx.recv_timeout(Duration::from_millis(50)) {
                            Ok(p) => p,
                            Err(_) => {
                                if last_voice_at.elapsed() > Duration::from_millis(260) {
                                    rt.am_speaking.store(false, Ordering::Relaxed);
                                }
                                continue;
                            }
                        };
                        // Always feed mic audio into the rolling replay clip buffer whenever replay recording is active
                        // (works even when not in a voice channel or not streaming!).
                        let ts_us = start_instant.elapsed().as_micros() as u64;
                        if rt.replay_enabled.load(Ordering::Relaxed)
                            && rt.clip_record_mic.load(Ordering::Relaxed)
                            && (rt.is_streaming.load(Ordering::Relaxed)
                                || rt.replay_bg_active.load(Ordering::Relaxed))
                        {
                            rb.lock().push_mic_audio(
                                ReplayAudioFrame {
                                    timestamp_ms: ts_us / 1000,
                                    opus_data: pkt.opus_bytes.clone(),
                                },
                                pkt.stereo,
                            );
                        }

                        let in_voice = rt.in_voice.load(Ordering::Relaxed);
                        let my_id = rt.my_user_id.load(Ordering::Relaxed);
                        if !in_voice || my_id == 0 {
                            rt.am_speaking.store(false, Ordering::Relaxed);
                            continue;
                        }
                        if pkt.speaking {
                            last_voice_at = Instant::now();
                            rt.am_speaking.store(true, Ordering::Relaxed);
                        }
                        let tx_opt = rt.outgoing_dgram_tx.read().clone();
                        let Some(dgram_tx) = tx_opt else {
                            continue;
                        };
                        let cipher_opt = if rt.e2ee_enabled.load(Ordering::Relaxed) {
                            rt.room_cipher.read().clone()
                        } else {
                            None
                        };

                        let frame_id = seq.fetch_add(1, Ordering::Relaxed);
                        let mut flags = 0u8;
                        if pkt.stereo {
                            flags |= FLAG_STEREO;
                        }
                        if cipher_opt.is_some() {
                            flags |= FLAG_E2EE;
                        }
                        let header = MediaHeader {
                            kind: PacketKind::MicAudio,
                            codec: AudioCodec::Opus.to_wire(),
                            flags,
                            temporal_id: 0,
                            sender_id: my_id,
                            frame_id,
                            frag_idx: 0,
                            frag_count: 1,
                            timestamp_us: ts_us,
                        };
                        let dg = if let Some(cipher) = &cipher_opt {
                            if let Ok(ct) = cipher.encrypt_media(&header, &pkt.opus_bytes) {
                                encode_datagram(&header, &ct)
                            } else {
                                continue;
                            }
                        } else {
                            encode_datagram(&header, &pkt.opus_bytes)
                        };
                        dgram_tx.send_audio(dg);

                        if let Some(saver) = pkt.saver_opus_bytes {
                            let mut s_header = header;
                            s_header.flags =
                                FLAG_SAVER_AUDIO | if cipher_opt.is_some() { FLAG_E2EE } else { 0 };
                            let s_dg = if let Some(cipher) = &cipher_opt {
                                if let Ok(ct) = cipher.encrypt_media(&s_header, &saver) {
                                    encode_datagram(&s_header, &ct)
                                } else {
                                    continue;
                                }
                            } else {
                                encode_datagram(&s_header, &saver)
                            };
                            dgram_tx.send_audio(s_dg);
                        }
                    }
                });
        }

        // Dedicated high-priority incoming AUDIO thread: decrypts & feeds Voice + Stream Audio immediately
        // with sub-millisecond latency — NEVER blocked behind 120 FPS video decoding!
        {
            let rt = runtime.clone();
            let audio_arc = audio.clone();
            let stop = bg_stop.clone();
            let _ = std::thread::Builder::new()
                .name("killa-audio-rx-net".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let Ok(raw) = in_audio_rx.recv_timeout(Duration::from_millis(50)) else {
                            continue;
                        };
                        let Ok((header, payload)) = decode_datagram(raw) else {
                            continue;
                        };
                        let plain = if header.is_e2ee() {
                            if !rt.e2ee_enabled.load(Ordering::Relaxed) {
                                continue;
                            }
                            let cipher_opt = rt.room_cipher.read().clone();
                            let Some(cipher) = cipher_opt else {
                                continue;
                            };
                            match cipher.decrypt_media(&header, &payload) {
                                Ok(p) => p,
                                Err(_) => continue,
                            }
                        } else {
                            payload.to_vec()
                        };
                        match header.kind {
                            PacketKind::MicAudio => {
                                if !rt.in_voice.load(Ordering::Relaxed) {
                                    continue;
                                }
                                if let Some(a) = audio_arc.read().as_ref() {
                                    a.push_incoming(IncomingAudioPacket {
                                        sender_id: header.sender_id,
                                        opus_bytes: plain,
                                        stereo: header.is_stereo(),
                                        is_app_audio: false,
                                    });
                                }
                            }
                            PacketKind::AppStreamAudio => {
                                if !rt.in_voice.load(Ordering::Relaxed) {
                                    continue;
                                }
                                if let Some(a) = audio_arc.read().as_ref() {
                                    a.push_incoming(IncomingAudioPacket {
                                        sender_id: header.sender_id,
                                        opus_bytes: plain,
                                        stereo: true,
                                        is_app_audio: true,
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                });
        }

        // Dedicated background VIDEO RX thread: decrypts, reassembles & decodes incoming streams.
        {
            let rt = runtime.clone();
            let decs_arc = decoders.clone();
            let frames_arc = latest_frames.clone();
            let dbg_arc = peer_video_debug.clone();
            let vrx_arc = video_rx_cfgs.clone();
            let key_tx = keyframe_req_tx.clone();
            let stop = bg_stop.clone();
            let _ = std::thread::Builder::new()
                .name("killa-video-rx".into())
                .spawn(move || {
                    let mut rx_last_log = Instant::now();
                    let mut rx_video_pkts: u64 = 0;
                    let mut rx_decrypt_errs: u64 = 0;
                    let mut rx_decoded_ok: u64 = 0;
                    let mut rx_decode_errs: u64 = 0;
                    let mut rx_last_dims = (0u32, 0u32);
                    let mut rx_last_backend = String::new();
                    while !stop.load(Ordering::Relaxed) {
                        let Ok(raw) = in_video_rx.recv_timeout(Duration::from_millis(50)) else {
                            continue;
                        };
                        let Ok((header, payload)) = decode_datagram(raw) else {
                            continue;
                        };
                        if header.kind != PacketKind::VideoFragment
                            || !rt.in_voice.load(Ordering::Relaxed)
                        {
                            continue;
                        }
                        let plain = if header.is_e2ee() {
                            if !rt.e2ee_enabled.load(Ordering::Relaxed) {
                                continue;
                            }
                            let cipher_opt = rt.room_cipher.read().clone();
                            let Some(cipher) = cipher_opt else {
                                continue;
                            };
                            match cipher.decrypt_media(&header, &payload) {
                                Ok(p) => p,
                                Err(_) => {
                                    rx_decrypt_errs += 1;
                                    continue;
                                }
                            }
                        } else {
                            payload.to_vec()
                        };

                        {
                            {
                                rx_video_pkts += 1;
                                let sender_id = header.sender_id;
                                {
                                    let mut dbg_map = dbg_arc.write();
                                    let d = dbg_map.entry(sender_id).or_default();
                                    d.rx_datagrams += 1;
                                    d.last_codec = VideoCodec::from_wire(header.codec);
                                }

                                let mut decs = decs_arc.lock();
                                let st = decs.entry(sender_id).or_default();
                                let prev_drop = st.reassembler.dropped_frames;
                                let frame_opt = st.reassembler.push(&header, &plain);
                                let cur_drops = st.reassembler.dropped_frames;
                                let cur_completed = st.reassembler.completed_frames;

                                if let Some(frame) = frame_opt {
                                    let rx_cfg = vrx_arc
                                        .read()
                                        .get(&sender_id)
                                        .cloned()
                                        .unwrap_or_default();
                                    let pref_hw = rx_cfg.prefer_hw_decode && !st.fell_back_sw;
                                    let need_new = st.decoder.is_none()
                                        || st.last_codec != Some(frame.codec)
                                        || st.last_pref_hw != pref_hw;
                                    if need_new {
                                        st.decoder = Some(create_decoder(frame.codec, pref_hw));
                                        st.last_codec = Some(frame.codec);
                                        st.last_pref_hw = pref_hw;
                                        st.using_hw = pref_hw;
                                        st.got_keyframe = false;
                                        st.keyframes_seen = 0;
                                        st.frames_fed = 0;
                                        st.decode_errors = 0;
                                    }

                                    // Gate non-KillaRaw Media Foundation decoders until a clean keyframe arrives
                                    // so orphan P-frames don't poison/stall the initial decoder pipeline.
                                    if frame.codec != VideoCodec::KillaRaw && !st.got_keyframe {
                                        if frame.is_keyframe {
                                            st.got_keyframe = true;
                                            st.keyframes_seen += 1;
                                        } else {
                                            let should_req = st
                                                .last_key_req
                                                .map_or(true, |t| t.elapsed() >= Duration::from_secs(1));
                                            if should_req {
                                                st.last_key_req = Some(Instant::now());
                                                let _ = key_tx.try_send((sender_id, false));
                                            }
                                            let mut dbg_map = dbg_arc.write();
                                            let d = dbg_map.entry(sender_id).or_default();
                                            d.completed_frames = cur_completed;
                                            d.dropped_frames = cur_drops;
                                            d.waiting_for_keyframe = true;
                                            continue;
                                        }
                                    } else if frame.is_keyframe {
                                        st.keyframes_seen += 1;
                                    }

                                    let mut decoded_ok = false;
                                    let mut had_error = false;
                                    let mut latest_err_msg: Option<String> = None;
                                    st.frames_fed = st.frames_fed.saturating_add(1);
                                    if let Some(dec) = st.decoder.as_mut() {
                                        match dec.decode(&frame.data) {
                                            Ok(Some(decoded)) => {
                                                decoded_ok = true;
                                                rx_decoded_ok += 1;
                                                rx_last_dims = (decoded.width, decoded.height);
                                                rx_last_backend = decoded.backend_name.clone();
                                                st.decode_errors = 0;
                                                st.seq += 1;
                                                if st.seq == 1 {
                                                    tracing::info!(
                                                        "RX FIRST DECODED VIDEO FRAME from peer #{sender_id}: {}x{} codec={:?} backend={}",
                                                        decoded.width,
                                                        decoded.height,
                                                        frame.codec,
                                                        decoded.backend_name
                                                    );
                                                }
                                                frames_arc.write().insert(
                                                    sender_id,
                                                    LatestVideoFrame {
                                                        seq: st.seq,
                                                        rgba: Arc::new(decoded.rgba),
                                                        width: decoded.width,
                                                        height: decoded.height,
                                                        backend_name: decoded.backend_name,
                                                        fps: st.reassembler.current_fps,
                                                        kbps: st.reassembler.current_kbps,
                                                        dropped_frames: cur_drops,
                                                        codec: frame.codec,
                                                    },
                                                );
                                            }
                                            Ok(None) => {}
                                            Err(e) => {
                                                had_error = true;
                                                rx_decode_errs += 1;
                                                st.decode_errors += 1;
                                                latest_err_msg = Some(e.to_string());
                                                if st.decode_errors <= 3 || st.decode_errors % 60 == 0 {
                                                    tracing::warn!("video decode error for peer #{sender_id} ({:?}): {e}", frame.codec);
                                                }
                                            }
                                        }
                                    }

                                    // Auto-fallback from HW decoder to SW MFT if HW repeatedly errors or produces 0 frames!
                                    if !decoded_ok
                                        && st.using_hw
                                        && !st.fell_back_sw
                                        && frame.codec != VideoCodec::KillaRaw
                                        && (st.decode_errors >= 3
                                            || (st.seq == 0
                                                && (st.keyframes_seen >= 2 || st.frames_fed >= 20)))
                                    {
                                        tracing::warn!(
                                            "peer #{sender_id}: HW {:?} decoder stalled (errs={}, keys={}, fed={}), falling back to SW decoder",
                                            frame.codec,
                                            st.decode_errors,
                                            st.keyframes_seen,
                                            st.frames_fed
                                        );
                                        st.fell_back_sw = true;
                                        st.using_hw = false;
                                        st.last_pref_hw = false;
                                        st.decoder = Some(create_decoder(frame.codec, false));
                                        st.got_keyframe = false;
                                        st.frames_fed = 0;
                                        st.decode_errors = 0;
                                        st.last_key_req = Some(Instant::now());
                                        let _ = key_tx.try_send((sender_id, false));
                                    } else if st.seq == 0 && !decoded_ok {
                                        let should_req = st
                                            .last_key_req
                                            .map_or(true, |t| t.elapsed() >= Duration::from_secs(1));
                                        if should_req {
                                            st.last_key_req = Some(Instant::now());
                                            let _ = key_tx.try_send((sender_id, false));
                                        }
                                    }

                                    let mut dbg_map = dbg_arc.write();
                                    let d = dbg_map.entry(sender_id).or_default();
                                    d.completed_frames = cur_completed;
                                    d.dropped_frames = cur_drops;
                                    d.waiting_for_keyframe = !st.got_keyframe;
                                    if decoded_ok {
                                        d.last_error = None;
                                    } else if had_error {
                                        d.decode_errors += 1;
                                        if latest_err_msg.is_some() {
                                            d.last_error = latest_err_msg;
                                        }
                                    }
                                } else if cur_drops > prev_drop {
                                    let should_req = st
                                        .last_key_req
                                        .map_or(true, |t| t.elapsed() >= Duration::from_millis(750));
                                    if should_req {
                                        st.last_key_req = Some(Instant::now());
                                        let _ = key_tx.try_send((sender_id, false));
                                    }
                                    let mut dbg_map = dbg_arc.write();
                                    let d = dbg_map.entry(sender_id).or_default();
                                    d.dropped_frames = cur_drops;
                                }
                                if rx_last_log.elapsed() >= Duration::from_secs(2) {
                                    tracing::info!(
                                        "VIDEO RX stats: peer=#{sender_id} video_pkts={rx_video_pkts} dec_err_e2ee={rx_decrypt_errs} reasm_frames={cur_completed} drops={cur_drops} decoded_ok={rx_decoded_ok} decode_errs={rx_decode_errs} last_dims={rx_last_dims:?} wait_key={} backend='{rx_last_backend}'",
                                        !st.got_keyframe
                                    );
                                    rx_last_log = Instant::now();
                                }
                            }
                        }
                    }
                });
        }

        Self {
            hw_caps,
            input_devices,
            output_devices,
            monitors,
            windows,
            runtime,
            audio,
            audio_out_tx,
            in_router,
            app_audio_capture: None,
            app_audio_stop: Arc::new(AtomicBool::new(false)),
            clip_audio_capture: None,
            clip_audio_stop: Arc::new(AtomicBool::new(false)),
            saved_muted: Arc::new(AtomicBool::new(false)),
            saved_deafened: Arc::new(AtomicBool::new(false)),
            saved_ptt: Arc::new(AtomicBool::new(false)),
            saved_loopback: Arc::new(AtomicBool::new(false)),
            saved_master_volume: Arc::new(AtomicU32::new(2.0f32.to_bits())),
            saved_audio_rx: Arc::new(RwLock::new(HashMap::new())),
            saved_stream_vols: Arc::new(RwLock::new(HashMap::new())),
            capturer: None,
            video_enc_stop: Arc::new(AtomicBool::new(false)),
            force_keyframe: Arc::new(AtomicBool::new(false)),
            stream_stats: Arc::new(RwLock::new(StreamSessionStats {
                active_backend: "Idle".into(),
                active_codec: VideoCodec::Auto,
                sent_fps: 0.0,
                sent_kbps: 0,
                abr_target_kbps: 0,
                abr_ceiling_kbps: 0,
                replay_secs: 0.0,
                replay_frames: 0,
            })),
            replay_capturer: None,
            replay_enc_stop: Arc::new(AtomicBool::new(false)),
            replay_audio_capture: None,
            replay_audio_stop: Arc::new(AtomicBool::new(false)),
            replay_backend_name: Arc::new(RwLock::new("Off".into())),
            decoders,
            latest_frames,
            peer_video_debug,
            video_rx_cfgs,
            keyframe_req_tx,
            keyframe_req_rx,
            replay,
            frame_id_seq: AtomicU32::new(1),
            audio_id_seq,
            start_instant,
            outgoing_dgram_tx,
            bg_stop,
        }
    }

    pub fn incoming_dgram_router(&self) -> IncomingDgramRouter {
        self.in_router.clone()
    }

    pub fn sync_runtime(
        &self,
        my_user_id: Option<UserId>,
        in_voice: bool,
        e2ee_enabled: bool,
        room_cipher: Option<RoomCipher>,
    ) {
        self.runtime
            .my_user_id
            .store(my_user_id.unwrap_or(0), Ordering::Relaxed);
        self.runtime.in_voice.store(in_voice, Ordering::Relaxed);
        self.runtime
            .e2ee_enabled
            .store(e2ee_enabled, Ordering::Relaxed);
        *self.runtime.room_cipher.write() = room_cipher;
    }

    pub fn am_speaking(&self) -> bool {
        self.runtime.am_speaking.load(Ordering::Relaxed)
    }

    pub fn set_dgram_sender(&mut self, tx: OutgoingDgramChannels) {
        *self.runtime.outgoing_dgram_tx.write() = Some(tx.clone());
        self.outgoing_dgram_tx = tx;
    }

    fn resolve_source_dims(&self, source: &CaptureSource, fallback_w: u32, fallback_h: u32) -> (u32, u32) {
        match source {
            CaptureSource::Monitor(idx) => self
                .monitors
                .get(*idx)
                .or_else(|| self.monitors.first())
                .map(|m| (m.width, m.height))
                .unwrap_or((fallback_w, fallback_h)),
            CaptureSource::Window { hwnd, .. } => self
                .windows
                .iter()
                .find(|w| w.hwnd == *hwnd)
                .map(|w| (w.width, w.height))
                .unwrap_or((fallback_w, fallback_h)),
        }
    }

    pub fn refresh_sources(&mut self) {
        let (i, o) = list_audio_devices();
        self.input_devices = i;
        self.output_devices = o;
        self.monitors = list_monitors();
        self.windows = list_capture_windows();
    }

    pub fn restart_audio(&mut self, input: Option<&str>, output: Option<&str>, cfg: AudioSenderConfig) {
        let fresh = AudioEngine::start(input, output, cfg, self.audio_out_tx.clone()).ok();
        if let Some(a) = &fresh {
            a.set_muted(self.saved_muted.load(Ordering::Relaxed));
            a.set_deafened(self.saved_deafened.load(Ordering::Relaxed));
            a.set_ptt_active(self.saved_ptt.load(Ordering::Relaxed));
            a.set_loopback_test(self.saved_loopback.load(Ordering::Relaxed));
            a.set_master_volume(f32::from_bits(
                self.saved_master_volume.load(Ordering::Relaxed),
            ));
            for (&uid, acfg) in self.saved_audio_rx.read().iter() {
                a.set_peer_receiver_config(uid, acfg.clone());
            }
            for (&uid, &(vol, muted)) in self.saved_stream_vols.read().iter() {
                a.set_stream_volume(uid, vol, muted);
            }
        }
        *self.audio.write() = fresh;
    }

    pub fn update_audio_sender(&self, cfg: AudioSenderConfig) {
        if let Some(a) = self.audio.read().as_ref() {
            a.update_sender_config(cfg);
        }
    }

    pub fn update_peer_audio_rx(&self, peer_id: UserId, cfg: AudioReceiverConfig) {
        self.saved_audio_rx.write().insert(peer_id, cfg.clone());
        if let Some(a) = self.audio.read().as_ref() {
            a.set_peer_receiver_config(peer_id, cfg);
        }
    }

    pub fn update_peer_video_rx(&self, peer_id: UserId, cfg: VideoReceiverConfig) {
        self.saved_stream_vols
            .write()
            .insert(peer_id, (cfg.volume, cfg.muted));
        if let Some(a) = self.audio.read().as_ref() {
            a.set_stream_volume(peer_id, cfg.volume, cfg.muted);
        }
        self.video_rx_cfgs.write().insert(peer_id, cfg);
    }

    pub fn set_muted(&self, m: bool) {
        self.saved_muted.store(m, Ordering::Relaxed);
        if let Some(a) = self.audio.read().as_ref() {
            a.set_muted(m);
        }
    }

    pub fn set_deafened(&self, d: bool) {
        self.saved_deafened.store(d, Ordering::Relaxed);
        if let Some(a) = self.audio.read().as_ref() {
            a.set_deafened(d);
        }
    }

    pub fn set_ptt_active(&self, p: bool) {
        self.saved_ptt.store(p, Ordering::Relaxed);
        if let Some(a) = self.audio.read().as_ref() {
            a.set_ptt_active(p);
        }
    }

    pub fn set_loopback_test(&self, on: bool) {
        self.saved_loopback.store(on, Ordering::Relaxed);
        if let Some(a) = self.audio.read().as_ref() {
            a.set_loopback_test(on);
        }
    }

    pub fn set_master_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 5.0);
        self.saved_master_volume
            .store(clamped.to_bits(), Ordering::Relaxed);
        if let Some(a) = self.audio.read().as_ref() {
            a.set_master_volume(clamped);
        }
    }

    pub fn mic_meter(&self) -> AudioMeter {
        self.audio
            .read()
            .as_ref()
            .map(|a| a.mic_meter())
            .unwrap_or_default()
    }

    pub fn play_builtin_sfx(&self, id: &str) {
        if let (Some(a), Some(sfx)) = (self.audio.read().as_ref(), BuiltinSfx::from_id(id)) {
            a.play_sfx_stereo_48k(&sfx.synthesize());
        }
    }

    pub fn report_rtt_ms(&self, rtt_ms: f32) {
        let tenths = (rtt_ms.max(0.0) * 10.0).round() as u32;
        self.runtime
            .live_rtt_tenths_ms
            .store(tenths, Ordering::Relaxed);
    }

    pub fn request_keyframe_send(&self) {
        self.force_keyframe.store(true, Ordering::Relaxed);
        self.runtime
            .viewer_nack_count
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn abr_status(&self) -> (u32, u32) {
        let s = self.stream_stats.read();
        (s.abr_target_kbps, s.abr_ceiling_kbps)
    }

    pub fn stream_stats(&self) -> (String, f32, u32, f32, usize) {
        let s = self.stream_stats.read();
        let rb = self.replay.lock();
        (
            s.active_backend.clone(),
            s.sent_fps,
            s.sent_kbps,
            rb.duration_secs(),
            rb.frame_count(),
        )
    }

    pub fn active_stream_codec(&self) -> VideoCodec {
        self.stream_stats.read().active_codec
    }

    pub fn set_replay_duration_secs(&self, secs: u64) {
        self.replay.lock().set_max_duration_secs(secs);
    }

    pub fn replay_status(&self) -> (bool, f32, u64, String) {
        let recording = self.runtime.replay_enabled.load(Ordering::Relaxed)
            && (self.runtime.is_streaming.load(Ordering::Relaxed)
                || self.runtime.replay_bg_active.load(Ordering::Relaxed));
        let rb = self.replay.lock();
        let backend = if self.runtime.is_streaming.load(Ordering::Relaxed) {
            self.stream_stats.read().active_backend.clone()
        } else {
            self.replay_backend_name.read().clone()
        };
        (recording, rb.duration_secs(), rb.max_duration_secs(), backend)
    }

    pub fn stop_background_replay(&mut self) {
        self.runtime.replay_bg_active.store(false, Ordering::Relaxed);
        self.replay_enc_stop.store(true, Ordering::Relaxed);
        self.replay_audio_stop.store(true, Ordering::Relaxed);
        if let Some(c) = self.replay_capturer.take() {
            c.stop();
        }
        if let Some(a) = self.replay_audio_capture.take() {
            a.stop();
        }
        *self.replay_backend_name.write() = "Off".into();
    }

    pub fn set_replay_enabled(&mut self, enabled: bool) {
        self.runtime.replay_enabled.store(enabled, Ordering::Relaxed);
        if !enabled {
            self.stop_background_replay();
            self.replay.lock().clear();
        }
    }

    /// Start continuous background replay recording even when not streaming (ShadowPlay / Medal style).
    pub fn start_background_replay(
        &mut self,
        source: CaptureSource,
        cfg: &VideoSenderConfig,
        clip_audio: ClipAudioSource,
        duration_secs: u64,
    ) -> Result<String> {
        self.runtime.replay_enabled.store(true, Ordering::Relaxed);
        self.runtime
            .clip_record_mic
            .store(clip_audio.includes_mic(), Ordering::Relaxed);
        self.replay.lock().set_max_duration_secs(duration_secs);

        // If already live-streaming, the active stream pipeline feeds `self.replay` directly (no double capture!).
        if self.runtime.is_streaming.load(Ordering::Relaxed) {
            self.stop_background_replay();
            return Ok(self.stream_stats.read().active_backend.clone());
        }

        self.stop_background_replay();

        // Cap background replay capture to 60 FPS (smooth clips with half the GPU/DWM MPO load)
        // and preserve true source aspect ratio (never stretches 21:9, 16:10, or window captures!).
        let rec_fps = cfg.fps.clamp(15, 60);
        let (src_w, src_h) = self.resolve_source_dims(&source, cfg.width, cfg.height);
        let (enc_w, enc_h) = fit_dimensions_even(src_w, src_h, cfg.width, cfg.height);
        let (cap_tx, cap_rx) = bounded::<CapturedFrame>(2);
        let capturer = ScreenCapturer::start(
            source.clone(),
            rec_fps,
            enc_w,
            enc_h,
            false,
            cap_tx,
        )?;
        self.replay_capturer = Some(capturer);

        let enc_stop = Arc::new(AtomicBool::new(false));
        self.replay_enc_stop = enc_stop.clone();

        let mut encoder = create_encoder(
            cfg.codec,
            &self.hw_caps,
            enc_w,
            enc_h,
            rec_fps,
            cfg.bitrate_kbps.clamp(2_000, 25_000),
        );
        let active_backend = encoder.backend_name().to_string();
        *self.replay_backend_name.write() = active_backend.clone();

        {
            let mut rb = self.replay.lock();
            rb.clear();
            rb.set_dimensions(enc_w, enc_h);
            rb.set_max_duration_secs(duration_secs);
        }

        self.runtime.replay_bg_active.store(true, Ordering::Relaxed);
        let replay_arc = self.replay.clone();
        let start_inst = self.start_instant;
        let rt_flag = self.runtime.clone();

        std::thread::Builder::new()
            .name("killa-replay-bg-enc".into())
            .spawn(move || {
                let mut last_key = Instant::now() - Duration::from_secs(5);
                while !enc_stop.load(Ordering::Relaxed) {
                    let Ok(frame) = cap_rx.recv_timeout(Duration::from_millis(25)) else {
                        continue;
                    };
                    if !rt_flag.replay_enabled.load(Ordering::Relaxed) {
                        continue;
                    }
                    let want_key = last_key.elapsed() >= Duration::from_secs(2);
                    if want_key {
                        last_key = Instant::now();
                    }
                    if let Ok(encoded_pkts) =
                        encoder.encode(&frame.rgba, frame.width, frame.height, want_key)
                    {
                        for ep in encoded_pkts {
                            let ts_us = start_inst.elapsed().as_micros() as u64;
                            replay_arc.lock().push_video(ReplayVideoFrame {
                                timestamp_ms: ts_us / 1000,
                                codec: ep.codec,
                                is_keyframe: ep.is_keyframe,
                                data: ep.data,
                            });
                        }
                    }
                }
            })?;

        let window_pid = match source {
            CaptureSource::Window { hwnd, .. } => self
                .windows
                .iter()
                .find(|w| w.hwnd == hwnd)
                .map(|w| w.pid)
                .unwrap_or(0),
            CaptureSource::Monitor(_) => 0,
        };
        let clip_pid = if clip_audio.prefers_app_only() {
            window_pid
        } else {
            0
        };

        let (pcm_tx, pcm_rx) = bounded::<Vec<f32>>(64);
        if let Ok(cap) = AppAudioCapture::start(clip_pid, pcm_tx) {
            self.replay_audio_capture = Some(cap);
            let stop_a = Arc::new(AtomicBool::new(false));
            self.replay_audio_stop = stop_a.clone();
            let replay_a = self.replay.clone();
            let start_a = self.start_instant;
            let _ = std::thread::Builder::new()
                .name("killa-replay-bg-audio".into())
                .spawn(move || {
                    let Ok(mut enc) = KillaOpusEncoder::new(true, 10, 192) else {
                        return;
                    };
                    let mut acc = Vec::<f32>::with_capacity(4800);
                    while !stop_a.load(Ordering::Relaxed) {
                        let Ok(chunk) = pcm_rx.recv_timeout(Duration::from_millis(25)) else {
                            continue;
                        };
                        acc.extend(chunk);
                        while acc.len() >= 960 {
                            let frame: Vec<f32> = acc.drain(0..960).collect();
                            if let Ok(opus) = enc.encode(&frame) {
                                let ts_us = start_a.elapsed().as_micros() as u64;
                                replay_a.lock().push_system_audio(ReplayAudioFrame {
                                    timestamp_ms: ts_us / 1000,
                                    opus_data: opus,
                                });
                            }
                        }
                    }
                });
        }

        tracing::info!(
            "BACKGROUND REPLAY started: {}x{}@{} ({duration_secs}s ring, backend='{active_backend}')",
            cfg.width,
            cfg.height,
            rec_fps
        );
        Ok(active_backend)
    }

    /// Start full-native-quality 120fps screen/window streaming + optional Saver simulcast + optional per-app WASAPI game audio loopback + replay clip audio capture.
    pub fn start_streaming(
        &mut self,
        my_id: UserId,
        source: CaptureSource,
        cfg: &VideoSenderConfig,
        e2ee: Option<RoomCipher>,
        clip_audio: ClipAudioSource,
    ) -> Result<String> {
        self.stop_background_replay();
        self.stop_streaming();
        self.runtime.is_streaming.store(true, Ordering::Relaxed);
        self.runtime
            .clip_record_mic
            .store(clip_audio.includes_mic(), Ordering::Relaxed);

        let (src_w, src_h) = self.resolve_source_dims(&source, cfg.width, cfg.height);
        let (enc_w, enc_h) = fit_dimensions_even(src_w, src_h, cfg.width, cfg.height);
        let (low_w, low_h) =
            fit_dimensions_even(enc_w, enc_h, SERVER_RELAY_MAX_WIDTH, SERVER_RELAY_MAX_HEIGHT);

        let (cap_tx, cap_rx) = bounded::<CapturedFrame>(2);
        let capturer = ScreenCapturer::start(
            source.clone(),
            cfg.fps,
            enc_w,
            enc_h,
            cfg.temporal_layers,
            cap_tx,
        )?;
        self.capturer = Some(capturer);

        let enc_stop = Arc::new(AtomicBool::new(false));
        self.video_enc_stop = enc_stop.clone();
        let force_key = self.force_keyframe.clone();
        force_key.store(true, Ordering::Relaxed);

        let mut hd_encoder = create_encoder(
            cfg.codec,
            &self.hw_caps,
            enc_w,
            enc_h,
            cfg.fps,
            cfg.bitrate_kbps,
        );
        hd_encoder.set_lossy_quality(cfg.lossy_encoding, cfg.encode_quality);
        let active_codec = hd_encoder.codec();
        let active_backend = hd_encoder.backend_name().to_string();
        let mut low_encoder = if cfg.simulcast_low {
            let mut le = create_encoder(
                active_codec,
                &self.hw_caps,
                low_w,
                low_h,
                30,
                SERVER_RELAY_BITRATE_KBPS,
            );
            le.set_lossy_quality(true, cfg.encode_quality.min(60));
            Some(le)
        } else {
            None
        };
        tracing::info!(
            "VIDEO TX starting: my_id={my_id} src={src_w}x{src_h} -> enc={enc_w}x{enc_h}@{} ({} kbps, abr={}, lossy={} q={}) simulcast_low={} ({low_w}x{low_h}) codec={active_codec:?} backend='{active_backend}'",
            cfg.fps,
            cfg.bitrate_kbps,
            cfg.adaptive_bitrate,
            cfg.lossy_encoding,
            cfg.encode_quality,
            cfg.simulcast_low,
        );

        {
            let mut rb = self.replay.lock();
            rb.clear();
            rb.set_dimensions(enc_w, enc_h);
        }
        let initial_bitrate_kbps = if cfg.lossy_encoding {
            // Lossy mode starts slightly leaner while letting ABR scale up to ceiling if clear.
            let q_scale = (0.45 + 0.55 * (cfg.encode_quality.clamp(15, 100) as f32 / 100.0)).clamp(0.45, 1.0);
            ((cfg.bitrate_kbps as f32 * q_scale).round() as u32).max(800)
        } else {
            cfg.bitrate_kbps
        };
        hd_encoder.set_bitrate_kbps(initial_bitrate_kbps);
        self.runtime.viewer_nack_count.store(0, Ordering::Relaxed);
        {
            let mut st = self.stream_stats.write();
            st.active_backend = active_backend.clone();
            st.active_codec = active_codec;
            st.abr_target_kbps = initial_bitrate_kbps;
            st.abr_ceiling_kbps = cfg.bitrate_kbps;
        }

        let abr_enabled = cfg.adaptive_bitrate;
        let abr_ceiling_kbps = cfg.bitrate_kbps.clamp(1_000, 80_000);
        let abr_floor_kbps = (abr_ceiling_kbps / 4).max(800);

        let dgram_tx = self
            .runtime
            .outgoing_dgram_tx
            .read()
            .clone()
            .unwrap_or_else(|| self.outgoing_dgram_tx.clone());
        let stats_arc = self.stream_stats.clone();
        let replay_arc = self.replay.clone();
        let replay_rt = self.runtime.clone();
        let preview_frames_arc = self.latest_frames.clone();
        let start_inst = self.start_instant;
        let cfg_codec = cfg.codec;
        let fid_base = self.frame_id_seq.fetch_add(10_000, Ordering::Relaxed);
        let e2ee_video = e2ee.clone();
        let low_interval = Duration::from_nanos(1_000_000_000 / 30);

        std::thread::Builder::new()
            .name("killa-video-tx".into())
            .spawn(move || {
                let mut frame_id = fid_base;
                let mut win_start = Instant::now();
                let mut win_frames = 0u32;
                let mut win_bytes = 0u64;
                let mut last_hd_key = Instant::now() - Duration::from_secs(5);
                let mut last_low_send = Instant::now() - low_interval;
                let mut last_low_key_req = Instant::now() - Duration::from_secs(3);
                let mut last_preview = Instant::now() - Duration::from_millis(100);
                let mut preview_seq = 0u64;
                let mut tx_log_at = Instant::now();
                let mut tx_cap_frames: u64 = 0;
                let mut tx_hd_pkts: u64 = 0;
                let mut tx_low_pkts: u64 = 0;
                let mut tx_frags_sent: u64 = 0;
                // Real-time Adaptive Bitrate (ABR) controller state:
                let mut abr_cur_kbps = initial_bitrate_kbps;
                let mut abr_baseline_rtt = 0.0f32;
                let mut abr_last_eval = Instant::now();
                let mut abr_stable_since = Instant::now();

                while !enc_stop.load(Ordering::Relaxed) {
                    let Ok(mut frame) = cap_rx.recv_timeout(Duration::from_millis(20)) else {
                        continue;
                    };
                    // Drain any older queued frame so encoder ALWAYS processes the freshest screen capture!
                    while let Ok(newer) = cap_rx.try_recv() {
                        frame = newer;
                    }
                    tx_cap_frames += 1;
                    // Force a clean keyframe on viewer request OR every 2 seconds so late joiners
                    // and brief UDP drops always recover in <=2s!
                    let periodic_key = last_hd_key.elapsed() >= Duration::from_secs(2);
                    let want_key = force_key.swap(false, Ordering::Relaxed) || periodic_key;
                    if want_key {
                        last_hd_key = Instant::now();
                    }

                    // Crisp local self-preview (~30fps) at native resolution (capped at 1080p for 4K monitors)
                    // so the streamer sees a sharp live preview without extra CPU downscaling overhead.
                    if last_preview.elapsed() >= Duration::from_millis(33) {
                        last_preview = Instant::now();
                        preview_seq += 1;
                        let (pw, ph, preview_rgba) = if frame.width <= 1920 && frame.height <= 1080
                        {
                            (frame.width, frame.height, frame.rgba.clone())
                        } else {
                            let scale = (1920.0 / frame.width as f32)
                                .min(1080.0 / frame.height as f32);
                            let nw = ((frame.width as f32 * scale).round() as usize).max(2) & !1;
                            let nh = ((frame.height as f32 * scale).round() as usize).max(2) & !1;
                            (
                                nw as u32,
                                nh as u32,
                                killa_media::killa_raw::scale_rgba(
                                    &frame.rgba,
                                    frame.width as usize,
                                    frame.height as usize,
                                    nw,
                                    nh,
                                ),
                            )
                        };
                        let (cur_backend, cur_fps, cur_kbps) = {
                            let s = stats_arc.read();
                            (s.active_backend.clone(), s.sent_fps, s.sent_kbps)
                        };
                        preview_frames_arc.write().insert(
                            my_id,
                            LatestVideoFrame {
                                seq: preview_seq,
                                rgba: Arc::new(preview_rgba),
                                width: pw,
                                height: ph,
                                backend_name: cur_backend,
                                fps: cur_fps,
                                kbps: cur_kbps,
                                dropped_frames: 0,
                                codec: cfg_codec,
                            },
                        );
                    }

                    // 1. Primary full-quality native encoder (unlimited resolution & FPS through QUIC SFU).
                    if let Ok(encoded_pkts) =
                        hd_encoder.encode(&frame.rgba, frame.width, frame.height, want_key)
                    {
                        for ep in encoded_pkts {
                            tx_hd_pkts += 1;
                            win_bytes += ep.data.len() as u64;
                            win_frames += 1;
                            let ts_us = start_inst.elapsed().as_micros() as u64;
                            if replay_rt.replay_enabled.load(Ordering::Relaxed) {
                                replay_arc.lock().push_video(ReplayVideoFrame {
                                    timestamp_ms: ts_us / 1000,
                                    codec: ep.codec,
                                    is_keyframe: ep.is_keyframe,
                                    data: ep.data.clone(),
                                });
                            }

                            let tid = if ep.is_keyframe { 0 } else { frame.temporal_id };
                            if let Ok(frags) = fragment_video_frame(
                                my_id,
                                frame_id,
                                ep.codec,
                                tid,
                                ep.is_keyframe,
                                false,
                                ts_us,
                                &ep.data,
                                e2ee_video.as_ref(),
                            ) {
                                for dg in frags {
                                    if dgram_tx.send_video(dg) {
                                        tx_frags_sent += 1;
                                    } else if !ep.is_keyframe {
                                        // Link saturated: abort sending remaining fragments of this non-keyframe
                                        // to prevent wasted bandwidth & keep latency sub-second!
                                        break;
                                    }
                                }
                            }
                            frame_id = frame_id.wrapping_add(1);
                        }
                    }

                    // 2. Optional 480p Saver simulcast layer (aspect-ratio preserved!).
                    if let Some(le) = low_encoder.as_mut() {
                        if last_low_send.elapsed() >= low_interval {
                            last_low_send = Instant::now();
                            let need_low_key =
                                want_key || last_low_key_req.elapsed() >= Duration::from_secs(1);
                            if need_low_key {
                                last_low_key_req = Instant::now();
                            }
                            let scaled = killa_media::killa_raw::scale_rgba(
                                &frame.rgba,
                                frame.width as usize,
                                frame.height as usize,
                                low_w as usize,
                                low_h as usize,
                            );
                            if let Ok(lpkts) = le.encode(&scaled, low_w, low_h, need_low_key) {
                                for ep in lpkts {
                                    tx_low_pkts += 1;
                                    let ts_us = start_inst.elapsed().as_micros() as u64;
                                    if let Ok(frags) = fragment_video_frame(
                                        my_id,
                                        frame_id,
                                        ep.codec,
                                        0,
                                        ep.is_keyframe,
                                        true,
                                        ts_us,
                                        &ep.data,
                                        e2ee_video.as_ref(),
                                    ) {
                                        for dg in frags {
                                            if dgram_tx.send_video(dg) {
                                                tx_frags_sent += 1;
                                            } else if !ep.is_keyframe {
                                                break;
                                            }
                                        }
                                    }
                                    frame_id = frame_id.wrapping_add(1);
                                }
                            }
                        }
                    }

                    let dt = win_start.elapsed().as_secs_f32();
                    if dt >= 0.5 {
                        let mut s = stats_arc.write();
                        s.sent_fps = win_frames as f32 / dt;
                        s.sent_kbps = ((win_bytes as f32 * 8.0) / 1000.0 / dt) as u32;
                        win_start = Instant::now();
                        win_frames = 0;
                        win_bytes = 0;
                    }

                    // Real-time Adaptive Bitrate (ABR) evaluation every 1.2s based on QUIC TX drops, RTT spikes & viewer drops.
                    if abr_enabled && abr_last_eval.elapsed() >= Duration::from_millis(1200) {
                        abr_last_eval = Instant::now();
                        let cur_rtt = replay_rt.live_rtt_tenths_ms.load(Ordering::Relaxed) as f32 / 10.0;
                        let nacks = replay_rt.viewer_nack_count.swap(0, Ordering::Relaxed);
                        let tx_drops = dgram_tx.take_video_drops();
                        if cur_rtt > 1.0 {
                            if abr_baseline_rtt <= 1.0 || cur_rtt < abr_baseline_rtt {
                                abr_baseline_rtt = cur_rtt;
                            } else {
                                // Slowly track legitimate baseline drift.
                                abr_baseline_rtt = abr_baseline_rtt * 0.96 + cur_rtt * 0.04;
                            }
                        }
                        let rtt_congested = abr_baseline_rtt > 1.0
                            && cur_rtt > (abr_baseline_rtt * 1.55 + 22.0);
                        let next_kbps = if tx_drops >= 6 || rtt_congested || nacks >= 2 {
                            abr_stable_since = Instant::now();
                            let factor = if tx_drops >= 25 { 0.65 } else { 0.75 };
                            ((abr_cur_kbps as f32 * factor).round() as u32).max(abr_floor_kbps)
                        } else if abr_cur_kbps < abr_ceiling_kbps
                            && abr_stable_since.elapsed() >= Duration::from_secs(3)
                            && nacks == 0
                            && tx_drops == 0
                            && (abr_baseline_rtt <= 1.0 || cur_rtt < abr_baseline_rtt * 1.25 + 12.0)
                        {
                            ((abr_cur_kbps as f32 * 1.12).round() as u32).min(abr_ceiling_kbps)
                        } else {
                            abr_cur_kbps
                        };
                        if next_kbps != abr_cur_kbps {
                            tracing::info!(
                                "VIDEO ABR adjust: {} -> {} kbps (rtt={:.1}ms base={:.1}ms nacks={nacks} tx_drops={tx_drops})",
                                abr_cur_kbps,
                                next_kbps,
                                cur_rtt,
                                abr_baseline_rtt
                            );
                            abr_cur_kbps = next_kbps;
                            hd_encoder.set_bitrate_kbps(abr_cur_kbps);
                            stats_arc.write().abr_target_kbps = abr_cur_kbps;
                        }
                    }

                    if tx_log_at.elapsed() >= Duration::from_secs(2) {
                        let s = stats_arc.read();
                        tracing::info!(
                            "VIDEO TX stats: cap_in={tx_cap_frames} hd_pkts={tx_hd_pkts} low_pkts={tx_low_pkts} frags={tx_frags_sent} fps={:.1} kbps={} abr={}/{} backend='{}'",
                            s.sent_fps,
                            s.sent_kbps,
                            s.abr_target_kbps,
                            s.abr_ceiling_kbps,
                            s.active_backend
                        );
                        tx_log_at = Instant::now();
                    }
                }
            })?;

        let window_pid = match source {
            CaptureSource::Window { hwnd, .. } => self
                .windows
                .iter()
                .find(|w| w.hwnd == hwnd)
                .map(|w| w.pid)
                .unwrap_or(0),
            CaptureSource::Monitor(_) => 0,
        };
        let stream_loopback_mode = if window_pid > 0 {
            LoopbackMode::IncludeProcess(window_pid)
        } else {
            // CRITICAL: For full-monitor streams, exclude Killa Kiwi's own process tree so friends
            // NEVER hear themselves echoed back inside your stream audio!
            LoopbackMode::ExcludeSelf
        };
        let clip_loopback_mode = if clip_audio.prefers_app_only() && window_pid > 0 {
            LoopbackMode::IncludeProcess(window_pid)
        } else {
            LoopbackMode::WholeDesktop
        };
        let share_loopback_for_clip = cfg.capture_app_audio && (stream_loopback_mode == clip_loopback_mode);

        let replay_a_rt = self.runtime.clone();
        // Per-app / self-excluded WASAPI game audio loopback (streams game/music audio, NEVER echoing friends!).
        if cfg.capture_app_audio {
            let (pcm_tx, pcm_rx) = bounded::<Vec<f32>>(32);
            if let Ok(cap) = AppAudioCapture::start_with_mode(stream_loopback_mode, pcm_tx) {
                self.app_audio_capture = Some(cap);
                let stop_a = Arc::new(AtomicBool::new(false));
                self.app_audio_stop = stop_a.clone();
                let dgram_a = self
                    .runtime
                    .outgoing_dgram_tx
                    .read()
                    .clone()
                    .unwrap_or_else(|| self.outgoing_dgram_tx.clone());
                let app_br = cfg.app_audio_bitrate_kbps;
                let replay_a = self.replay.clone();
                let rt_a = replay_a_rt.clone();
                let start_a = self.start_instant;
                let aid_base = self.audio_id_seq.fetch_add(10_000, Ordering::Relaxed);
                std::thread::Builder::new()
                    .name("killa-app-audio-tx".into())
                    .spawn(move || {
                        let Ok(mut enc) = KillaOpusEncoder::new(true, 10, app_br) else {
                            return;
                        };
                        let mut acc = Vec::<f32>::with_capacity(4800);
                        let mut fid = aid_base;
                        while !stop_a.load(Ordering::Relaxed) {
                            let Ok(chunk) = pcm_rx.recv_timeout(Duration::from_millis(20)) else {
                                continue;
                            };
                            acc.extend(chunk);
                            // Cap stream audio accumulator to 120ms so it never drifts behind video!
                            if acc.len() > 11_520 {
                                let drop_n = (acc.len() - 3_840) & !1;
                                acc.drain(0..drop_n);
                            }
                            while acc.len() >= 960 {
                                let frame: Vec<f32> = acc.drain(0..960).collect();
                                if let Ok(opus) = enc.encode(&frame) {
                                    let ts_us = start_a.elapsed().as_micros() as u64;
                                    let header = MediaHeader {
                                        kind: PacketKind::AppStreamAudio,
                                        codec: AudioCodec::Opus.to_wire(),
                                        flags: FLAG_STEREO | if e2ee.is_some() { FLAG_E2EE } else { 0 },
                                        temporal_id: 0,
                                        sender_id: my_id,
                                        frame_id: fid,
                                        frag_idx: 0,
                                        frag_count: 1,
                                        timestamp_us: ts_us,
                                    };
                                    fid = fid.wrapping_add(1);
                                    if share_loopback_for_clip
                                        && rt_a.replay_enabled.load(Ordering::Relaxed)
                                    {
                                        replay_a.lock().push_system_audio(ReplayAudioFrame {
                                            timestamp_ms: ts_us / 1000,
                                            opus_data: opus.clone(),
                                        });
                                    }
                                    let dg = if let Some(c) = &e2ee {
                                        if let Ok(ct) = c.encrypt_media(&header, &opus) {
                                            encode_datagram(&header, &ct)
                                        } else {
                                            continue;
                                        }
                                    } else {
                                        encode_datagram(&header, &opus)
                                    };
                                    // Send on high-priority AUDIO channel so video bursts NEVER jitter stream audio!
                                    dgram_a.send_audio(dg);
                                }
                            }
                        }
                    })?;
            }
        }

        // Dedicated WASAPI Desktop / Application loopback for Replay Clips
        // (runs whenever replay clips are enabled and not already shared with the stream loopback above).
        if !share_loopback_for_clip && self.runtime.replay_enabled.load(Ordering::Relaxed) {
            let (pcm_tx, pcm_rx) = bounded::<Vec<f32>>(64);
            if let Ok(cap) = AppAudioCapture::start_with_mode(clip_loopback_mode, pcm_tx) {
                self.clip_audio_capture = Some(cap);
                let stop_c = Arc::new(AtomicBool::new(false));
                self.clip_audio_stop = stop_c.clone();
                let replay_c = self.replay.clone();
                let start_c = self.start_instant;
                let _ = std::thread::Builder::new()
                    .name("killa-clip-audio".into())
                    .spawn(move || {
                        let Ok(mut enc) = KillaOpusEncoder::new(true, 10, 192) else {
                            return;
                        };
                        let mut acc = Vec::<f32>::with_capacity(4800);
                        while !stop_c.load(Ordering::Relaxed) {
                            let Ok(chunk) = pcm_rx.recv_timeout(Duration::from_millis(25)) else {
                                continue;
                            };
                            acc.extend(chunk);
                            while acc.len() >= 960 {
                                let frame: Vec<f32> = acc.drain(0..960).collect();
                                if let Ok(opus) = enc.encode(&frame) {
                                    let ts_us = start_c.elapsed().as_micros() as u64;
                                    replay_c.lock().push_system_audio(ReplayAudioFrame {
                                        timestamp_ms: ts_us / 1000,
                                        opus_data: opus,
                                    });
                                }
                            }
                        }
                    });
            }
        }

        Ok(active_backend)
    }

    pub fn stop_streaming(&mut self) {
        self.runtime.is_streaming.store(false, Ordering::Relaxed);
        self.video_enc_stop.store(true, Ordering::Relaxed);
        self.app_audio_stop.store(true, Ordering::Relaxed);
        self.clip_audio_stop.store(true, Ordering::Relaxed);
        if let Some(c) = self.capturer.take() {
            c.stop();
        }
        if let Some(a) = self.app_audio_capture.take() {
            a.stop();
        }
        if let Some(ca) = self.clip_audio_capture.take() {
            ca.stop();
        }
        {
            let mut st = self.stream_stats.write();
            st.active_backend = "Idle".into();
            st.sent_fps = 0.0;
            st.sent_kbps = 0;
            st.abr_target_kbps = 0;
            st.abr_ceiling_kbps = 0;
        }
    }

    /// Clear all remote peer video decoders/frames (called when leaving or switching voice channels!).
    pub fn clear_all_remote_streams(&self, my_id: Option<UserId>) {
        self.decoders
            .lock()
            .retain(|&uid, _| Some(uid) == my_id);
        self.latest_frames
            .write()
            .retain(|&uid, _| Some(uid) == my_id);
        self.peer_video_debug
            .write()
            .retain(|&uid, _| Some(uid) == my_id);
    }

    pub fn save_replay_clip(&self) -> Result<(PathBuf, usize)> {
        let base = directories::UserDirs::new()
            .and_then(|d| d.video_dir().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = base.join("KillaKiwiClips");
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let path = dir.join(format!("killa_clip_{ts}.mkv"));
        let bytes = self.replay.lock().export_mkv(&path)?;
        self.play_builtin_sfx("builtin:clip");
        Ok((path, bytes))
    }

    pub fn clear_peer(&self, user_id: UserId) {
        self.decoders.lock().remove(&user_id);
        self.latest_frames.write().remove(&user_id);
        self.peer_video_debug.write().remove(&user_id);
    }
}

impl Drop for MediaBridge {
    fn drop(&mut self) {
        self.bg_stop.store(true, Ordering::Relaxed);
        self.stop_background_replay();
        self.stop_streaming();
    }
}
