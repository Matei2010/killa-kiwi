use anyhow::Result;
use bytes::Bytes;
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use killa_media::{
    create_decoder, create_encoder, fragment_video_frame, list_audio_devices, list_capture_windows,
    list_monitors, probe_hardware_capabilities, AppAudioCapture, AudioEngine, AudioMeter,
    BuiltinSfx, CaptureSource, CapturedFrame, FrameReassembler, IncomingAudioPacket,
    KillaOpusEncoder, MonitorTarget, OutgoingAudioPacket, ReplayAudioFrame, ReplayBuffer,
    ReplayVideoFrame, ScreenCapturer, VideoDecoder, WindowTarget,
};
use killa_protocol::{
    decode_datagram, encode_datagram, AudioCodec, AudioReceiverConfig, AudioSenderConfig,
    HardwareCapabilities, MediaHeader, PacketKind, RoomCipher, UserId, VideoCodec,
    VideoReceiverConfig, VideoSenderConfig, FLAG_E2EE, FLAG_SAVER_AUDIO, FLAG_STEREO,
    SERVER_RELAY_BITRATE_KBPS, SERVER_RELAY_MAX_FPS, SERVER_RELAY_MAX_HEIGHT,
    SERVER_RELAY_MAX_WIDTH, SERVER_RELAY_MIN_FPS,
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
}

struct PeerDecoderState {
    decoder: Option<Box<dyn VideoDecoder>>,
    reassembler: FrameReassembler,
    last_codec: Option<VideoCodec>,
    last_pref_hw: bool,
    using_hw: bool,
    got_keyframe: bool,
    keyframes_seen: u32,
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
            decode_errors: 0,
            fell_back_sw: false,
            last_key_req: None,
            seq: 0,
        }
    }
}

pub struct StreamSessionStats {
    pub active_backend: String,
    pub sent_fps: f32,
    pub sent_kbps: u32,
    #[allow(dead_code)]
    pub replay_secs: f32,
    #[allow(dead_code)]
    pub replay_frames: usize,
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
    pub room_cipher: RwLock<Option<RoomCipher>>,
    pub outgoing_dgram_tx: RwLock<Option<tokio::sync::mpsc::UnboundedSender<Bytes>>>,
}

impl Default for MediaRuntimeState {
    fn default() -> Self {
        Self {
            my_user_id: AtomicU32::new(0),
            in_voice: AtomicBool::new(false),
            e2ee_enabled: AtomicBool::new(true),
            am_speaking: AtomicBool::new(false),
            is_streaming: AtomicBool::new(false),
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
    in_dgram_tx: Sender<Bytes>,
    app_audio_capture: Option<AppAudioCapture>,
    app_audio_stop: Arc<AtomicBool>,

    // Preserved across audio device restarts
    saved_muted: Arc<AtomicBool>,
    saved_deafened: Arc<AtomicBool>,
    saved_ptt: Arc<AtomicBool>,
    saved_loopback: Arc<AtomicBool>,
    saved_audio_rx: Arc<RwLock<HashMap<UserId, AudioReceiverConfig>>>,
    saved_stream_vols: Arc<RwLock<HashMap<UserId, (f32, bool)>>>,

    capturer: Option<ScreenCapturer>,
    video_enc_stop: Arc<AtomicBool>,
    force_keyframe: Arc<AtomicBool>,
    stream_stats: Arc<RwLock<StreamSessionStats>>,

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
    outgoing_dgram_tx: tokio::sync::mpsc::UnboundedSender<Bytes>,
    bg_stop: Arc<AtomicBool>,
}

impl MediaBridge {
    pub fn new(outgoing_dgram_tx: tokio::sync::mpsc::UnboundedSender<Bytes>) -> Self {
        let hw_caps = probe_hardware_capabilities();
        let (input_devices, output_devices) = list_audio_devices();
        let monitors = list_monitors();
        let windows = list_capture_windows();
        let (keyframe_req_tx, keyframe_req_rx) = unbounded();

        let runtime = Arc::new(MediaRuntimeState::default());
        *runtime.outgoing_dgram_tx.write() = Some(outgoing_dgram_tx.clone());

        let (audio_out_tx, audio_out_rx) = bounded::<OutgoingAudioPacket>(256);
        let (in_dgram_tx, in_dgram_rx) = unbounded::<Bytes>();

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
                        let ts_us = start_instant.elapsed().as_micros() as u64;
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
                        let _ = dgram_tx.send(dg);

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
                            let _ = dgram_tx.send(s_dg);
                        }

                        if rt.is_streaming.load(Ordering::Relaxed) {
                            rb.lock().push_audio(ReplayAudioFrame {
                                timestamp_ms: ts_us / 1000,
                                opus_data: pkt.opus_bytes,
                            });
                        }
                    }
                });
        }

        // Dedicated background RX thread: decrypts incoming audio & decodes video immediately
        // without blocking on egui frame rendering (fixes silent audio when minimized!).
        {
            let rt = runtime.clone();
            let audio_arc = audio.clone();
            let decs_arc = decoders.clone();
            let frames_arc = latest_frames.clone();
            let dbg_arc = peer_video_debug.clone();
            let vrx_arc = video_rx_cfgs.clone();
            let key_tx = keyframe_req_tx.clone();
            let stop = bg_stop.clone();
            let _ = std::thread::Builder::new()
                .name("killa-media-rx".into())
                .spawn(move || {
                    let mut rx_last_log = Instant::now();
                    let mut rx_audio_pkts: u64 = 0;
                    let mut rx_video_pkts: u64 = 0;
                    let mut rx_decrypt_errs: u64 = 0;
                    let mut rx_decoded_ok: u64 = 0;
                    let mut rx_decode_errs: u64 = 0;
                    let mut rx_last_dims = (0u32, 0u32);
                    let mut rx_last_backend = String::new();
                    while !stop.load(Ordering::Relaxed) {
                        let Ok(raw) = in_dgram_rx.recv_timeout(Duration::from_millis(50)) else {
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
                                Err(_) => {
                                    rx_decrypt_errs += 1;
                                    continue;
                                }
                            }
                        } else {
                            payload.to_vec()
                        };

                        match header.kind {
                            PacketKind::MicAudio => {
                                rx_audio_pkts += 1;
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
                                rx_audio_pkts += 1;
                                if let Some(a) = audio_arc.read().as_ref() {
                                    a.push_incoming(IncomingAudioPacket {
                                        sender_id: header.sender_id,
                                        opus_bytes: plain,
                                        stereo: true,
                                        is_app_audio: true,
                                    });
                                }
                            }
                            PacketKind::SoundboardAudio => {}
                            PacketKind::VideoFragment => {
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
                                                tracing::debug!("video decode error for peer #{sender_id}: {e}");
                                            }
                                        }
                                    }

                                    // Auto-fallback from HW decoder to SW MFT if HW repeatedly errors or produces 0 frames across 3 keyframes!
                                    if !decoded_ok
                                        && st.using_hw
                                        && !st.fell_back_sw
                                        && frame.codec != VideoCodec::KillaRaw
                                        && (st.decode_errors >= 3 || (st.seq == 0 && st.keyframes_seen >= 3))
                                    {
                                        tracing::warn!(
                                            "peer #{sender_id}: HW {:?} decoder stalled (errs={}, keys={}), falling back to SW decoder",
                                            frame.codec,
                                            st.decode_errors,
                                            st.keyframes_seen
                                        );
                                        st.fell_back_sw = true;
                                        st.using_hw = false;
                                        st.last_pref_hw = false;
                                        st.decoder = Some(create_decoder(frame.codec, false));
                                        st.got_keyframe = false;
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
                                    if had_error {
                                        d.decode_errors += 1;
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
                                        "MEDIA RX stats: peer=#{sender_id} audio_pkts={rx_audio_pkts} video_pkts={rx_video_pkts} dec_err_e2ee={rx_decrypt_errs} reasm_frames={cur_completed} drops={cur_drops} decoded_ok={rx_decoded_ok} decode_errs={rx_decode_errs} last_dims={rx_last_dims:?} wait_key={} backend='{rx_last_backend}'",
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
            in_dgram_tx,
            app_audio_capture: None,
            app_audio_stop: Arc::new(AtomicBool::new(false)),
            saved_muted: Arc::new(AtomicBool::new(false)),
            saved_deafened: Arc::new(AtomicBool::new(false)),
            saved_ptt: Arc::new(AtomicBool::new(false)),
            saved_loopback: Arc::new(AtomicBool::new(false)),
            saved_audio_rx: Arc::new(RwLock::new(HashMap::new())),
            saved_stream_vols: Arc::new(RwLock::new(HashMap::new())),
            capturer: None,
            video_enc_stop: Arc::new(AtomicBool::new(false)),
            force_keyframe: Arc::new(AtomicBool::new(false)),
            stream_stats: Arc::new(RwLock::new(StreamSessionStats {
                active_backend: "Idle".into(),
                sent_fps: 0.0,
                sent_kbps: 0,
                replay_secs: 0.0,
                replay_frames: 0,
            })),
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

    pub fn incoming_dgram_sender(&self) -> Sender<Bytes> {
        self.in_dgram_tx.clone()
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

    pub fn set_dgram_sender(&mut self, tx: tokio::sync::mpsc::UnboundedSender<Bytes>) {
        *self.runtime.outgoing_dgram_tx.write() = Some(tx.clone());
        self.outgoing_dgram_tx = tx;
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

    pub fn request_keyframe_send(&self) {
        self.force_keyframe.store(true, Ordering::Relaxed);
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

    /// Start 120fps screen/window streaming + automatic 480p (15–30 FPS) server relay + optional per-app WASAPI game audio loopback.
    pub fn start_streaming(
        &mut self,
        my_id: UserId,
        source: CaptureSource,
        cfg: &VideoSenderConfig,
        e2ee: Option<RoomCipher>,
        p2p: Option<Arc<crate::p2p::P2pRouter>>,
    ) -> Result<String> {
        self.stop_streaming();
        self.runtime.is_streaming.store(true, Ordering::Relaxed);

        let (cap_tx, cap_rx) = bounded::<CapturedFrame>(4);
        let capturer = ScreenCapturer::start(
            source.clone(),
            cfg.fps,
            cfg.width,
            cfg.height,
            cfg.temporal_layers,
            cap_tx,
        )?;
        self.capturer = Some(capturer);

        let enc_stop = Arc::new(AtomicBool::new(false));
        self.video_enc_stop = enc_stop.clone();
        let force_key = self.force_keyframe.clone();
        force_key.store(true, Ordering::Relaxed);

        let initial_need_server = p2p.as_ref().is_some_and(|r| r.needs_server_video_relay());
        let initial_has_direct = p2p.as_ref().map_or(true, |r| r.has_direct_video_viewers());
        let initial_server_only = initial_need_server && !initial_has_direct;
        let relay_fps = cfg
            .server_relay_fps
            .clamp(SERVER_RELAY_MIN_FPS, SERVER_RELAY_MAX_FPS);
        let relay_interval = Duration::from_nanos(1_000_000_000 / relay_fps as u64);

        let mut hd_encoder = if !initial_server_only {
            Some(create_encoder(
                cfg.codec,
                &self.hw_caps,
                cfg.width,
                cfg.height,
                cfg.fps,
                cfg.bitrate_kbps,
            ))
        } else {
            None
        };
        let mut hd_backend = hd_encoder
            .as_ref()
            .map(|e| e.backend_name().to_string())
            .unwrap_or_else(|| "Idle (Server 480p Only)".to_string());
        let mut low_encoder = if cfg.simulcast_low || initial_need_server {
            Some(create_encoder(
                cfg.codec,
                &self.hw_caps,
                SERVER_RELAY_MAX_WIDTH,
                SERVER_RELAY_MAX_HEIGHT,
                relay_fps,
                SERVER_RELAY_BITRATE_KBPS,
            ))
        } else {
            None
        };
        let active_backend = if initial_server_only {
            let lb = low_encoder
                .as_ref()
                .map(|e| e.backend_name().to_string())
                .unwrap_or_else(|| hd_backend.clone());
            format!("{lb} [Server 480p {relay_fps}fps]")
        } else {
            hd_backend.clone()
        };
        tracing::info!(
            "VIDEO TX starting: my_id={my_id} {}x{}@{} ({} kbps) relay_fps={relay_fps} initial_need_srv={initial_need_server} initial_has_dir={initial_has_direct} backend='{active_backend}'",
            cfg.width,
            cfg.height,
            cfg.fps,
            cfg.bitrate_kbps,
        );

        {
            let mut rb = self.replay.lock();
            rb.set_dimensions(cfg.width, cfg.height);
        }
        self.stream_stats.write().active_backend = active_backend.clone();

        let dgram_tx = self
            .runtime
            .outgoing_dgram_tx
            .read()
            .clone()
            .unwrap_or_else(|| self.outgoing_dgram_tx.clone());
        let stats_arc = self.stream_stats.clone();
        let replay_arc = self.replay.clone();
        let preview_frames_arc = self.latest_frames.clone();
        let start_inst = self.start_instant;
        let sim_on = cfg.simulcast_low;
        let cfg_codec = cfg.codec;
        let cfg_w = cfg.width;
        let cfg_h = cfg.height;
        let cfg_fps = cfg.fps;
        let cfg_br = cfg.bitrate_kbps;
        let hw_caps_bg = self.hw_caps.clone();
        let fid_base = self.frame_id_seq.fetch_add(10_000, Ordering::Relaxed);
        let e2ee_video = e2ee.clone();

        std::thread::Builder::new()
            .name("killa-video-tx".into())
            .spawn(move || {
                let mut frame_id = fid_base;
                let mut win_start = Instant::now();
                let mut win_frames = 0u32;
                let mut win_bytes = 0u64;
                let mut last_low_send = Instant::now() - relay_interval;
                let mut last_low_key_req = Instant::now() - Duration::from_secs(3);
                let mut last_preview = Instant::now() - Duration::from_millis(100);
                let mut preview_seq = 0u64;
                let mut was_need_server = initial_need_server;
                let mut last_mode_server_only = initial_server_only;
                let mut tx_log_at = Instant::now();
                let mut tx_cap_frames: u64 = 0;
                let mut tx_hd_pkts: u64 = 0;
                let mut tx_low_pkts: u64 = 0;
                let mut tx_low_keys: u64 = 0;
                let mut tx_frags_sent: u64 = 0;

                while !enc_stop.load(Ordering::Relaxed) {
                    let Ok(frame) = cap_rx.recv_timeout(Duration::from_millis(20)) else {
                        continue;
                    };
                    tx_cap_frames += 1;
                    let want_key = force_key.swap(false, Ordering::Relaxed);
                    let need_server = p2p.as_ref().is_some_and(|r| r.needs_server_video_relay());
                    let has_direct = p2p.as_ref().map_or(true, |r| r.has_direct_video_viewers());
                    let server_only = need_server && !has_direct;
                    let low_needed = need_server || sim_on;

                    // Throttled local self-preview (~15fps) so the streamer always sees their own live image!
                    if last_preview.elapsed() >= Duration::from_millis(66) {
                        last_preview = Instant::now();
                        preview_seq += 1;
                        let pw = 424usize;
                        let ph = 240usize;
                        let thumb = killa_media::killa_raw::scale_rgba(
                            &frame.rgba,
                            frame.width as usize,
                            frame.height as usize,
                            pw,
                            ph,
                        );
                        let cur_backend = stats_arc.read().active_backend.clone();
                        let cur_fps = stats_arc.read().sent_fps;
                        let cur_kbps = stats_arc.read().sent_kbps;
                        preview_frames_arc.write().insert(
                            my_id,
                            LatestVideoFrame {
                                seq: preview_seq,
                                rgba: Arc::new(thumb),
                                width: pw as u32,
                                height: ph as u32,
                                backend_name: cur_backend,
                                fps: cur_fps,
                                kbps: cur_kbps,
                                dropped_frames: 0,
                                codec: cfg_codec,
                            },
                        );
                    }

                    // 1. Lazily create & run full HD 120fps encoder only when direct P2P viewers exist.
                    if !server_only {
                        if hd_encoder.is_none() {
                            let enc = create_encoder(
                                cfg_codec,
                                &hw_caps_bg,
                                cfg_w,
                                cfg_h,
                                cfg_fps,
                                cfg_br,
                            );
                            hd_backend = enc.backend_name().to_string();
                            tracing::info!("VIDEO TX lazily created HD encoder: '{hd_backend}'");
                            hd_encoder = Some(enc);
                        }
                        if let Some(encoder) = hd_encoder.as_mut() {
                            if let Ok(encoded_pkts) =
                                encoder.encode(&frame.rgba, frame.width, frame.height, want_key)
                            {
                                for ep in encoded_pkts {
                                    tx_hd_pkts += 1;
                                    win_bytes += ep.data.len() as u64;
                                    win_frames += 1;
                                    let ts_us = start_inst.elapsed().as_micros() as u64;
                                    replay_arc.lock().push_video(ReplayVideoFrame {
                                        timestamp_ms: ts_us / 1000,
                                        codec: ep.codec,
                                        is_keyframe: ep.is_keyframe,
                                        data: ep.data.clone(),
                                    });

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
                                            tx_frags_sent += 1;
                                            let _ = dgram_tx.send(dg);
                                        }
                                    }
                                    frame_id = frame_id.wrapping_add(1);
                                }
                            }
                        }
                        if last_mode_server_only {
                            last_mode_server_only = false;
                            stats_arc.write().active_backend = hd_backend.clone();
                        }
                    }

                    // 2. Encode capped 480p (848x480) @ 15–30 FPS layer strictly paced to `relay_interval`!
                    if low_needed {
                        if low_encoder.is_none() {
                            let enc = create_encoder(
                                cfg_codec,
                                &hw_caps_bg,
                                SERVER_RELAY_MAX_WIDTH,
                                SERVER_RELAY_MAX_HEIGHT,
                                relay_fps,
                                SERVER_RELAY_BITRATE_KBPS,
                            );
                            tracing::info!(
                                "VIDEO TX lazily created 480p relay encoder: '{}'",
                                enc.backend_name()
                            );
                            low_encoder = Some(enc);
                            was_need_server = false;
                        }
                        if last_low_send.elapsed() >= relay_interval {
                            last_low_send = Instant::now();
                            let newly_needed = need_server && !was_need_server;
                            let need_low_key = want_key
                                || newly_needed
                                || last_low_key_req.elapsed() >= Duration::from_secs(1);
                            if need_low_key {
                                last_low_key_req = Instant::now();
                            }
                            if let Some(le) = low_encoder.as_mut() {
                                let scaled = killa_media::killa_raw::scale_rgba(
                                    &frame.rgba,
                                    frame.width as usize,
                                    frame.height as usize,
                                    SERVER_RELAY_MAX_WIDTH as usize,
                                    SERVER_RELAY_MAX_HEIGHT as usize,
                                );
                                if let Ok(lpkts) = le.encode(
                                    &scaled,
                                    SERVER_RELAY_MAX_WIDTH,
                                    SERVER_RELAY_MAX_HEIGHT,
                                    need_low_key,
                                ) {
                                    for ep in lpkts {
                                        tx_low_pkts += 1;
                                        if ep.is_keyframe {
                                            tx_low_keys += 1;
                                        }
                                        let ts_us = start_inst.elapsed().as_micros() as u64;
                                        if server_only {
                                            win_bytes += ep.data.len() as u64;
                                            win_frames += 1;
                                            replay_arc.lock().push_video(ReplayVideoFrame {
                                                timestamp_ms: ts_us / 1000,
                                                codec: ep.codec,
                                                is_keyframe: ep.is_keyframe,
                                                data: ep.data.clone(),
                                            });
                                        }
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
                                                tx_frags_sent += 1;
                                                let _ = dgram_tx.send(dg);
                                            }
                                        }
                                        frame_id = frame_id.wrapping_add(1);
                                    }
                                }
                                if server_only && !last_mode_server_only {
                                    last_mode_server_only = true;
                                    stats_arc.write().active_backend = format!(
                                        "{} [Server 480p {relay_fps}fps]",
                                        le.backend_name()
                                    );
                                }
                            }
                            was_need_server = need_server;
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

                    if tx_log_at.elapsed() >= Duration::from_secs(2) {
                        let s = stats_arc.read();
                        tracing::info!(
                            "VIDEO TX stats: cap_in={tx_cap_frames} hd_pkts={tx_hd_pkts} low_pkts={tx_low_pkts} low_keys={tx_low_keys} frags={tx_frags_sent} need_srv={need_server} has_dir={has_direct} srv_only={server_only} fps={:.1} kbps={} backend='{}'",
                            s.sent_fps,
                            s.sent_kbps,
                            s.active_backend
                        );
                        tx_log_at = Instant::now();
                    }
                }
            })?;

        // Per-app WASAPI game audio loopback (streams ONLY the game, never echoing friends!).
        if cfg.capture_app_audio {
            let pid = match source {
                CaptureSource::Window { hwnd, .. } => self
                    .windows
                    .iter()
                    .find(|w| w.hwnd == hwnd)
                    .map(|w| w.pid)
                    .unwrap_or(0),
                CaptureSource::Monitor(_) => 0,
            };
            let (pcm_tx, pcm_rx) = bounded::<Vec<f32>>(64);
            if let Ok(cap) = AppAudioCapture::start(pid, pcm_tx) {
                self.app_audio_capture = Some(cap);
                let stop_a = Arc::new(AtomicBool::new(false));
                self.app_audio_stop = stop_a.clone();
                let dgram_a = self.outgoing_dgram_tx.clone();
                let app_br = cfg.app_audio_bitrate_kbps;
                let replay_a = self.replay.clone();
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
                            let Ok(chunk) = pcm_rx.recv_timeout(Duration::from_millis(25)) else {
                                continue;
                            };
                            acc.extend(chunk);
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
                                    replay_a.lock().push_audio(ReplayAudioFrame {
                                        timestamp_ms: ts_us / 1000,
                                        opus_data: opus.clone(),
                                    });
                                    let dg = if let Some(c) = &e2ee {
                                        if let Ok(ct) = c.encrypt_media(&header, &opus) {
                                            encode_datagram(&header, &ct)
                                        } else {
                                            continue;
                                        }
                                    } else {
                                        encode_datagram(&header, &opus)
                                    };
                                    let _ = dgram_a.send(dg);
                                }
                            }
                        }
                    })?;
            }
        }

        Ok(active_backend)
    }

    pub fn stop_streaming(&mut self) {
        self.runtime.is_streaming.store(false, Ordering::Relaxed);
        self.video_enc_stop.store(true, Ordering::Relaxed);
        self.app_audio_stop.store(true, Ordering::Relaxed);
        if let Some(c) = self.capturer.take() {
            c.stop();
        }
        if let Some(a) = self.app_audio_capture.take() {
            a.stop();
        }
        self.stream_stats.write().active_backend = "Idle".into();
        self.stream_stats.write().sent_fps = 0.0;
        self.stream_stats.write().sent_kbps = 0;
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
        self.stop_streaming();
    }
}
