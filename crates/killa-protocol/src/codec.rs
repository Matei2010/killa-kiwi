use serde::{Deserialize, Serialize};

/// Supported video codecs for 120fps streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum VideoCodec {
    /// Automatically pick the most efficient hardware-accelerated codec available.
    #[default]
    Auto,
    /// AV1 — best compression efficiency (HW encode on RTX 40/50, RX 7000+, Arc).
    Av1,
    /// HEVC / H.265 — great 120fps efficiency + 10-bit (HW on RTX 20/30/40/50, RX 5000+, Intel 6th+).
    Hevc,
    /// H.264 / AVC — universal ultra-low-latency hardware fallback.
    H264,
    /// Pure-Rust tiled LZ4+delta codec — guaranteed fallback if no HW/SW MFT is available.
    KillaRaw,
}

impl VideoCodec {
    pub fn from_wire(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Auto),
            1 => Some(Self::Av1),
            2 => Some(Self::Hevc),
            3 => Some(Self::H264),
            4 => Some(Self::KillaRaw),
            _ => None,
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::Av1 => 1,
            Self::Hevc => 2,
            Self::H264 => 3,
            Self::KillaRaw => 4,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Auto => "Auto (Best HW)",
            Self::Av1 => "AV1",
            Self::Hevc => "HEVC (H.265)",
            Self::H264 => "H.264 (AVC)",
            Self::KillaRaw => "KillaRaw (LZ4)",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::Av1 => "AV1",
            Self::Hevc => "HEVC",
            Self::H264 => "H.264",
            Self::KillaRaw => "RAW",
        }
    }

    /// Efficiency rank (higher is more efficient for the same bitrate).
    pub fn efficiency_rank(self) -> u8 {
        match self {
            Self::Av1 => 4,
            Self::Hevc => 3,
            Self::H264 => 2,
            Self::KillaRaw => 1,
            Self::Auto => 0,
        }
    }
}

/// Audio codec identifier on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum AudioCodec {
    #[default]
    Opus,
    PcmF32,
}

impl AudioCodec {
    pub fn from_wire(v: u8) -> Option<Self> {
        match v {
            10 => Some(Self::Opus),
            11 => Some(Self::PcmF32),
            _ => None,
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            Self::Opus => 10,
            Self::PcmF32 => 11,
        }
    }
}

/// Per-codec hardware acceleration probe result.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CodecCapability {
    pub codec: VideoCodec,
    pub hw_encode: bool,
    pub hw_decode: bool,
    pub sw_encode: bool,
    pub sw_decode: bool,
    pub encoder_name: Option<String>,
    pub decoder_name: Option<String>,
}

/// Complete GPU & codec capability profile reported by each client on login.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HardwareCapabilities {
    pub gpu_name: String,
    pub adapter_vendor: String,
    pub codecs: Vec<CodecCapability>,
}

impl HardwareCapabilities {
    /// Choose the highest-efficiency hardware-accelerated encode codec, falling back cleanly.
    pub fn best_encode_codec(&self) -> VideoCodec {
        let mut best_hw: Option<VideoCodec> = None;
        let mut best_sw: Option<VideoCodec> = None;
        for c in &self.codecs {
            if c.hw_encode && best_hw.map_or(true, |b| c.codec.efficiency_rank() > b.efficiency_rank()) {
                best_hw = Some(c.codec);
            }
            if c.sw_encode && best_sw.map_or(true, |b| c.codec.efficiency_rank() > b.efficiency_rank()) {
                best_sw = Some(c.codec);
            }
        }
        best_hw.or(best_sw).unwrap_or(VideoCodec::KillaRaw)
    }

    /// Choose the highest-efficiency hardware-accelerated decode codec.
    pub fn best_decode_codec(&self) -> VideoCodec {
        let mut best_hw: Option<VideoCodec> = None;
        let mut best_sw: Option<VideoCodec> = None;
        for c in &self.codecs {
            if c.hw_decode && best_hw.map_or(true, |b| c.codec.efficiency_rank() > b.efficiency_rank()) {
                best_hw = Some(c.codec);
            }
            if c.sw_decode && best_sw.map_or(true, |b| c.codec.efficiency_rank() > b.efficiency_rank()) {
                best_sw = Some(c.codec);
            }
        }
        best_hw.or(best_sw).unwrap_or(VideoCodec::KillaRaw)
    }

    pub fn supports_hw_encode(&self, codec: VideoCodec) -> bool {
        self.codecs.iter().any(|c| c.codec == codec && c.hw_encode)
    }

    pub fn supports_hw_decode(&self, codec: VideoCodec) -> bool {
        self.codecs.iter().any(|c| c.codec == codec && c.hw_decode)
    }

    pub fn summary_badge(&self) -> String {
        let mut hw = Vec::new();
        for c in &self.codecs {
            if c.hw_encode || c.hw_decode {
                let tag = match (c.hw_encode, c.hw_decode) {
                    (true, true) => "E/D",
                    (true, false) => "E",
                    (false, true) => "D",
                    (false, false) => "",
                };
                hw.push(format!("{} ({})", c.codec.short_name(), tag));
            }
        }
        if hw.is_empty() {
            "SW Fallback (KillaRaw)".to_string()
        } else {
            hw.join(" · ")
        }
    }
}

/// Noise cancellation mode (available independently on BOTH sender and receiver).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DenoiseMode {
    Off,
    /// Pure-Rust RNNoise (nnnoiseless) — crisp, <1% CPU, 10ms latency.
    #[default]
    Rnnoise,
    /// RNNoise + adaptive spectral floor attenuation + soft expander + vocal de-esser.
    KillaUltra,
}

impl DenoiseMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off (Raw Studio)",
            Self::Rnnoise => "RNNoise (Fast AI)",
            Self::KillaUltra => "Killa Ultra (Max AI)",
        }
    }
}

/// Server-relayed video stream safety limits (prevents 200 GiB/mo VPS quota exhaustion
/// while guaranteeing streams always work even behind strict Symmetric NAT / CGNAT).
pub const SERVER_RELAY_MAX_WIDTH: u32 = 848;
pub const SERVER_RELAY_MAX_HEIGHT: u32 = 480;
pub const SERVER_RELAY_MIN_FPS: u32 = 15;
pub const SERVER_RELAY_MAX_FPS: u32 = 30;
pub const SERVER_RELAY_DEFAULT_FPS: u32 = 30;
pub const SERVER_RELAY_BITRATE_KBPS: u32 = 850;

fn default_server_relay_fps() -> u32 {
    SERVER_RELAY_DEFAULT_FPS
}

fn default_true() -> bool {
    true
}

fn default_encode_quality() -> u8 {
    72
}

/// Sender-side video encoding & capture configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSenderConfig {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub ten_bit: bool,
    pub temporal_layers: bool,
    pub simulcast_low: bool,
    pub capture_app_audio: bool,
    pub app_audio_bitrate_kbps: u32,
    pub active_backend: String,
    /// Target FPS (15–30) used whenever a stream is relayed via the VPS server at 480p.
    #[serde(default = "default_server_relay_fps")]
    pub server_relay_fps: u32,
    /// Dynamically lowers bitrate on network lag / viewer drops and smoothly recovers when stable.
    #[serde(default = "default_true")]
    pub adaptive_bitrate: bool,
    /// Aggressive low-latency lossy compression mode (speed-biased VBR/QP for smooth 120 FPS on tight uploads).
    #[serde(default)]
    pub lossy_encoding: bool,
    /// Lossy encoding quality target (15 = ultra-lossy data saver, 72 = balanced, 95 = crisp).
    #[serde(default = "default_encode_quality")]
    pub encode_quality: u8,
}

impl Default for VideoSenderConfig {
    fn default() -> Self {
        Self {
            codec: VideoCodec::Auto,
            width: 1920,
            height: 1080,
            fps: 120,
            bitrate_kbps: 6_000,
            ten_bit: false,
            temporal_layers: true,
            simulcast_low: false,
            capture_app_audio: true,
            app_audio_bitrate_kbps: 160,
            active_backend: "Auto".to_string(),
            server_relay_fps: SERVER_RELAY_DEFAULT_FPS,
            adaptive_bitrate: true,
            lossy_encoding: false,
            encode_quality: default_encode_quality(),
        }
    }
}

impl VideoSenderConfig {
    pub fn clamp(&mut self) {
        self.width = self.width.clamp(640, 3840);
        self.height = self.height.clamp(360, 2160);
        self.fps = self.fps.clamp(15, 240);
        self.bitrate_kbps = self.bitrate_kbps.clamp(1_000, 80_000);
        self.app_audio_bitrate_kbps = self.app_audio_bitrate_kbps.clamp(64, 510);
        self.server_relay_fps = self.server_relay_fps.clamp(SERVER_RELAY_MIN_FPS, SERVER_RELAY_MAX_FPS);
        self.encode_quality = self.encode_quality.clamp(15, 100);
    }
}

/// Receiver-side per-stream video preferences (enforced by SFU with zero transcode!).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoReceiverConfig {
    pub max_fps: u32,
    pub prefer_low_layer: bool,
    pub prefer_hw_decode: bool,
    pub jitter_ms: u32,
    pub volume: f32,
    pub muted: bool,
    pub paused: bool,
}

impl Default for VideoReceiverConfig {
    fn default() -> Self {
        Self {
            max_fps: 120,
            prefer_low_layer: false,
            prefer_hw_decode: true,
            jitter_ms: 20,
            volume: 1.0,
            muted: false,
            paused: false,
        }
    }
}

impl VideoReceiverConfig {
    pub fn clamp(&mut self) {
        self.max_fps = self.max_fps.clamp(15, 240);
        self.jitter_ms = self.jitter_ms.clamp(5, 250);
        self.volume = self.volume.clamp(0.0, 3.0);
    }

    /// Max temporal layer allowed for this receiver's FPS cap.
    /// 0 = base ~30fps, 1 = ~60fps, 2 = 90–240fps full stream.
    pub fn max_temporal_id(&self) -> u8 {
        if self.max_fps <= 35 {
            0
        } else if self.max_fps <= 65 {
            1
        } else {
            2
        }
    }
}

/// Sender-side audio quality & DSP configuration (up to 510 kbps stereo Opus!).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSenderConfig {
    pub bitrate_kbps: u32,
    pub frame_ms: u32,
    pub stereo: bool,
    pub fec: bool,
    pub dtx: bool,
    pub denoise: DenoiseMode,
    pub noise_gate_db: f32,
    pub high_pass_hz: f32,
    pub compressor_agc: bool,
    pub push_to_talk: bool,
    pub vad_threshold: f32,
    pub input_gain: f32,
    pub dual_saver_layer: bool,
    /// Real-time Acoustic Echo Cancellation (removes speaker/headset playback leaking into mic).
    #[serde(default = "default_true")]
    pub echo_cancellation: bool,
}

impl Default for AudioSenderConfig {
    fn default() -> Self {
        Self {
            bitrate_kbps: 128,
            frame_ms: 10,
            stereo: true,
            fec: true,
            dtx: false,
            denoise: DenoiseMode::Rnnoise,
            noise_gate_db: -48.0,
            high_pass_hz: 75.0,
            compressor_agc: true,
            push_to_talk: false,
            vad_threshold: 0.35,
            input_gain: 1.0,
            dual_saver_layer: false,
            echo_cancellation: true,
        }
    }
}

impl AudioSenderConfig {
    pub fn clamp(&mut self) {
        self.bitrate_kbps = self.bitrate_kbps.clamp(16, 510);
        self.frame_ms = match self.frame_ms {
            0..=7 => 5,
            8..=15 => 10,
            _ => 20,
        };
        self.noise_gate_db = self.noise_gate_db.clamp(-80.0, -10.0);
        self.high_pass_hz = self.high_pass_hz.clamp(0.0, 220.0);
        self.vad_threshold = self.vad_threshold.clamp(0.05, 0.95);
        self.input_gain = self.input_gain.clamp(0.0, 4.0);
    }

    pub fn samples_per_frame_48k(&self) -> usize {
        (48 * self.frame_ms) as usize
    }
}

/// Receiver-side per-participant audio quality, DSP & noise cancellation settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioReceiverConfig {
    pub volume: f32,
    pub muted: bool,
    pub denoise: DenoiseMode,
    pub noise_gate_db: f32,
    pub high_pass_hz: f32,
    pub compressor: bool,
    pub mono_downmix: bool,
    pub pan: f32,
    pub jitter_ms: u32,
    pub request_saver_layer: bool,
}

impl Default for AudioReceiverConfig {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
            denoise: DenoiseMode::Off,
            noise_gate_db: -65.0,
            high_pass_hz: 0.0,
            compressor: false,
            mono_downmix: false,
            pan: 0.0,
            jitter_ms: 20,
            request_saver_layer: false,
        }
    }
}

impl AudioReceiverConfig {
    pub fn clamp(&mut self) {
        self.volume = self.volume.clamp(0.0, 5.0);
        self.noise_gate_db = self.noise_gate_db.clamp(-80.0, -10.0);
        self.high_pass_hz = self.high_pass_hz.clamp(0.0, 220.0);
        self.pan = self.pan.clamp(-1.0, 1.0);
        self.jitter_ms = self.jitter_ms.clamp(5, 250);
    }
}

/// Assigns a temporal layer ID for a given frame index & source FPS so the SFU
/// can drop intermediate frames cleanly to match each receiver's max FPS cap.
pub fn compute_temporal_id(frame_idx: u64, source_fps: u32, is_keyframe: bool, enabled: bool) -> u8 {
    if !enabled || is_keyframe || source_fps <= 35 {
        return 0;
    }
    if source_fps <= 65 {
        // Every 2nd frame is base 30fps (tid 0), odd frames are 60fps (tid 1).
        if frame_idx % 2 == 0 { 0 } else { 1 }
    } else {
        // 90–240fps: every 4th frame is base ~30fps (tid 0),
        // mod-2 frames are ~60fps (tid 1), odd frames are full 120fps+ (tid 2).
        match frame_idx % 4 {
            0 => 0,
            2 => 1,
            _ => 2,
        }
    }
}

/// Per-user P2P networking & upload budget configuration for the adaptive 1x relay tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkConfig {
    /// Comfortable sustained upload cap in kbps (default 10 Mbps for 5–15 Mbps home connections).
    pub upload_budget_kbps: u32,
    /// Allow forwarding encrypted video packets to other peers in the relay tree.
    /// Set to `false` for "Leaf Only" (0 Mbps video relay upload).
    pub allow_p2p_relay: bool,
    /// Enable zero-port-forwarding direct QUIC P2P mesh + adaptive relay tree.
    pub p2p_enabled: bool,
    /// Kept for backwards-compatible deserialization with older clients/prefs; server-relayed
    /// video is always allowed and capped to 480p @ 15–30 FPS.
    #[serde(default = "default_true")]
    pub emergency_relay_allow_video: bool,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            upload_budget_kbps: 10_000,
            allow_p2p_relay: true,
            p2p_enabled: true,
            emergency_relay_allow_video: true,
        }
    }
}

impl NetworkConfig {
    pub fn clamp(&mut self) {
        self.upload_budget_kbps = self.upload_budget_kbps.clamp(2_000, 500_000);
        self.emergency_relay_allow_video = true;
    }
}

/// Endpoint advertisement distributed by the STUN/signaling server for UDP hole punching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerEndpointInfo {
    pub user_id: crate::UserId,
    /// External `IP:port` observed by the signaling server on the peer's shared QUIC socket.
    pub public_addr: String,
    /// Local LAN `IP:port` candidates for same-house / LAN direct connections.
    pub local_addrs: Vec<String>,
    /// SHA-256 hash of the peer's ephemeral P2P TLS certificate (for pinned direct QUIC auth).
    pub cert_pin: [u8; 32],
    pub upload_budget_kbps: u32,
    pub allow_relay: bool,
}

/// Upstream parent node delivering a stream to a viewer inside a `RelayTreePlan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RelayParent {
    Direct(crate::UserId),
    EmergencyServer,
}

/// Computed minimum-depth adaptive relay tree for one active stream.
/// Keeps the streamer at 1x upload whenever at least one relay peer exists!
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RelayTreePlan {
    pub publisher_id: crate::UserId,
    pub stream_bitrate_kbps: u32,
    pub parent_of: std::collections::HashMap<crate::UserId, RelayParent>,
    pub children_of: std::collections::HashMap<crate::UserId, Vec<crate::UserId>>,
    pub hop_depth: std::collections::HashMap<crate::UserId, u8>,
    pub emergency_peers: Vec<crate::UserId>,
}
