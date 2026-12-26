use serde::{Deserialize, Serialize};

use crate::{
    codec::{
        AudioReceiverConfig, AudioSenderConfig, HardwareCapabilities, NetworkConfig,
        PeerEndpointInfo, RelayTreePlan, VideoReceiverConfig, VideoSenderConfig,
    },
    e2ee::KeyEnvelope,
    ChannelId, MessageId, UserId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelKind {
    Text,
    Voice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelInfo {
    pub id: ChannelId,
    pub name: String,
    pub kind: ChannelKind,
    pub topic: String,
}

/// User online presence status (Discord-style).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PresenceStatus {
    #[default]
    Online,
    Away,
    DoNotDisturb,
    Offline,
}

impl PresenceStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Away => "Away",
            Self::DoNotDisturb => "Do Not Disturb",
            Self::Offline => "Offline",
        }
    }
}

/// Live Rich Presence activity (current game + Spotify Now Playing).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityInfo {
    #[serde(default)]
    pub game_name: Option<String>,
    #[serde(default)]
    pub game_details: Option<String>,
    #[serde(default)]
    pub game_started_unix_ms: Option<i64>,
    #[serde(default)]
    pub spotify_track: Option<String>,
    #[serde(default)]
    pub spotify_artist: Option<String>,
    #[serde(default)]
    pub spotify_playing: bool,
}

/// Maximum allowed base64 length for a user profile picture or server icon (~1 MiB base64 ≈ 768 KiB static/animated GIF).
pub const MAX_AVATAR_B64_LEN: usize = 1024 * 1024;

/// Channel IDs at or above this threshold are reserved for isolated Private 1-on-1 Calls
/// (never shown in the public voice channel list; strictly limited to the two participants).
pub const PRIVATE_CALL_CHANNEL_BASE: ChannelId = 1_000_000_000;

#[inline]
pub fn is_private_call_channel(id: ChannelId) -> bool {
    id >= PRIVATE_CALL_CHANNEL_BASE
}

/// Selectable cosmetic frame / decoration rendered around a user's avatar icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum AvatarCosmetic {
    #[default]
    None,
    KiwiHalo,
    CrimsonFlame,
    GoldCrown,
    CyberNeon,
    LightningArc,
    FrostCrystal,
    CatEars,
    DevilHorns,
    GalaxyOrbit,
}

impl AvatarCosmetic {
    pub fn all() -> &'static [AvatarCosmetic] {
        &[
            Self::None,
            Self::KiwiHalo,
            Self::CrimsonFlame,
            Self::GoldCrown,
            Self::CyberNeon,
            Self::LightningArc,
            Self::FrostCrystal,
            Self::CatEars,
            Self::DevilHorns,
            Self::GalaxyOrbit,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::KiwiHalo => "Kiwi Halo",
            Self::CrimsonFlame => "Crimson Aura",
            Self::GoldCrown => "Royal Crown",
            Self::CyberNeon => "Cyber Neon",
            Self::LightningArc => "High Voltage",
            Self::FrostCrystal => "Nordic Frost",
            Self::CatEars => "Cyber Ears",
            Self::DevilHorns => "Killa Horns",
            Self::GalaxyOrbit => "Galaxy Orbit",
        }
    }

    pub fn id_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::KiwiHalo => "kiwi_halo",
            Self::CrimsonFlame => "crimson_flame",
            Self::GoldCrown => "gold_crown",
            Self::CyberNeon => "cyber_neon",
            Self::LightningArc => "lightning_arc",
            Self::FrostCrystal => "frost_crystal",
            Self::CatEars => "cat_ears",
            Self::DevilHorns => "devil_horns",
            Self::GalaxyOrbit => "galaxy_orbit",
        }
    }

    pub fn from_id_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "kiwi_halo" | "kiwihalo" => Self::KiwiHalo,
            "crimson_flame" | "crimsonflame" => Self::CrimsonFlame,
            "gold_crown" | "goldcrown" => Self::GoldCrown,
            "cyber_neon" | "cyberneon" => Self::CyberNeon,
            "lightning_arc" | "lightningarc" => Self::LightningArc,
            "frost_crystal" | "frostcrystal" => Self::FrostCrystal,
            "cat_ears" | "catears" => Self::CatEars,
            "devil_horns" | "devilhorns" => Self::DevilHorns,
            "galaxy_orbit" | "galaxyorbit" => Self::GalaxyOrbit,
            _ => Self::None,
        }
    }
}

/// Recently-seen member who is currently disconnected / offline.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineMember {
    pub name: String,
    pub accent_color: [u8; 3],
    pub last_seen_unix_ms: i64,
    #[serde(default)]
    pub avatar_b64: Option<String>,
    #[serde(default)]
    pub avatar_cosmetic: AvatarCosmetic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserInfo {
    pub id: UserId,
    pub name: String,
    pub pubkey: [u8; 32],
    pub voice_channel: Option<ChannelId>,
    pub muted: bool,
    pub deafened: bool,
    pub speaking: bool,
    pub audio_config: AudioSenderConfig,
    pub streaming: Option<VideoSenderConfig>,
    pub hw_caps: HardwareCapabilities,
    pub accent_color: [u8; 3],
    #[serde(default)]
    pub avatar_b64: Option<String>,
    #[serde(default)]
    pub avatar_cosmetic: AvatarCosmetic,
    #[serde(default)]
    pub network: NetworkConfig,
    #[serde(default)]
    pub presence: PresenceStatus,
    #[serde(default)]
    pub custom_status: String,
    #[serde(default)]
    pub activity: ActivityInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReactionSummary {
    pub emoji: String,
    pub users: Vec<UserId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentMeta {
    pub id: String,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: MessageId,
    pub channel_id: ChannelId,
    pub author_id: UserId,
    pub author_name: String,
    pub timestamp_unix_ms: i64,
    /// Plaintext body if `encrypted == false`, or base64url ciphertext if `encrypted == true`.
    pub content: String,
    pub encrypted: bool,
    pub reply_to: Option<MessageId>,
    pub attachment: Option<AttachmentMeta>,
    pub edited: bool,
    pub reactions: Vec<ReactionSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoundboardClipInfo {
    pub id: String,
    pub name: String,
    pub uploader_name: String,
    pub duration_ms: u32,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServerStats {
    pub connected_users: u32,
    pub active_streams: u32,
    pub ingress_kbps: u64,
    pub egress_kbps: u64,
    pub forwarded_packets_per_sec: u64,
    pub dropped_temporal_packets_per_sec: u64,
    pub uptime_secs: u64,
    /// UTC calendar month key (`YYYY-MM`) for persistent egress tracking.
    #[serde(default)]
    pub month_key: String,
    /// Total server egress bytes recorded this month (media relay + file downloads + signaling/chat).
    #[serde(default)]
    pub month_egress_bytes: u64,
    /// Portion of monthly egress caused by emergency media relay.
    #[serde(default)]
    pub month_media_relay_bytes: u64,
    /// Portion of monthly egress caused by chat file/clip downloads.
    #[serde(default)]
    pub month_blob_bytes: u64,
    /// Monthly egress quota limit in bytes (default 200 GiB = GCP Standard Tier free allowance).
    #[serde(default)]
    pub month_quota_bytes: u64,
    /// Live VPS host CPU utilization percentage (0.0 – 100.0).
    #[serde(default)]
    pub cpu_usage_pct: f32,
    /// Logical CPU core count on the server host.
    #[serde(default)]
    pub cpu_cores: u16,
    /// Linux 1-minute load average.
    #[serde(default)]
    pub load_avg_1m: f32,
    /// Live host RAM used & total in bytes.
    #[serde(default)]
    pub ram_used_bytes: u64,
    #[serde(default)]
    pub ram_total_bytes: u64,
    /// Live host Swap used & total in bytes.
    #[serde(default)]
    pub swap_used_bytes: u64,
    #[serde(default)]
    pub swap_total_bytes: u64,
    /// Root filesystem (`/`) storage used & total in bytes.
    #[serde(default)]
    pub disk_used_bytes: u64,
    #[serde(default)]
    pub disk_total_bytes: u64,
    /// Live total server NIC internet receive / transmit speed in kbps.
    #[serde(default)]
    pub net_rx_kbps: u64,
    #[serde(default)]
    pub net_tx_kbps: u64,
}

/// Control messages sent from Client -> Server over a reliable QUIC bidirectional stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello {
        username: String,
        invite_token: String,
        pubkey: [u8; 32],
        hw_caps: HardwareCapabilities,
        accent_color: [u8; 3],
    },
    CreateChannel {
        name: String,
        kind: ChannelKind,
        topic: String,
    },
    FetchHistory {
        channel_id: ChannelId,
        before_id: Option<MessageId>,
        limit: u32,
    },
    SendMessage {
        channel_id: ChannelId,
        content: String,
        encrypted: bool,
        reply_to: Option<MessageId>,
        attachment: Option<AttachmentMeta>,
    },
    EditMessage {
        message_id: MessageId,
        content: String,
        encrypted: bool,
    },
    DeleteMessage {
        message_id: MessageId,
    },
    ToggleReaction {
        message_id: MessageId,
        emoji: String,
    },
    SearchMessages {
        channel_id: Option<ChannelId>,
        query: String,
    },
    JoinVoice {
        channel_id: ChannelId,
    },
    LeaveVoice,
    UpdateVoiceState {
        muted: bool,
        deafened: bool,
        speaking: bool,
        audio_config: AudioSenderConfig,
    },
    StartStream {
        config: VideoSenderConfig,
    },
    StopStream,
    UpdateSubscription {
        target_user_id: UserId,
        video: VideoReceiverConfig,
        audio: AudioReceiverConfig,
    },
    RequestKeyframe {
        target_user_id: UserId,
        low_layer: bool,
    },
    /// Relays an E2EE wrapped room key to a specific peer (server cannot read contents).
    SendKeyEnvelope(KeyEnvelope),
    TriggerSoundboard {
        clip_id: String,
    },
    RegisterSoundboardClip {
        id: String,
        name: String,
        duration_ms: u32,
        size_bytes: u64,
    },
    Ping {
        nonce: u64,
        client_time_us: u64,
    },
    SetServerEcho {
        enabled: bool,
    },
    /// Announce this peer's local LAN candidates, P2P cert pin, and upload budget for zero-port-forward P2P.
    AnnounceP2p {
        local_addrs: Vec<String>,
        p2p_cert_pin: [u8; 32],
        network: NetworkConfig,
    },
    /// Report live direct P2P mesh connectivity & RTTs so the coordinator computes an optimal 1x relay tree.
    ReportP2pLinks {
        direct_peers: Vec<UserId>,
        peer_rtts_ms: Vec<(UserId, u32)>,
    },
    /// Ask the signaling server to coordinate a simultaneous UDP hole punch with `target_user_id`.
    RequestPunch {
        target_user_id: UserId,
    },
    /// Update user presence (Online / Away / DoNotDisturb / Offline), custom status, and game/Spotify activity.
    UpdatePresence {
        presence: PresenceStatus,
        custom_status: String,
        activity: ActivityInfo,
    },
    /// Update user display profile accent color, profile picture, and icon cosmetic live.
    /// `avatar_b64`: `None` leaves picture unchanged, `Some("")` removes picture, `Some(b64)` sets it.
    UpdateProfile {
        accent_color: [u8; 3],
        #[serde(default)]
        avatar_b64: Option<String>,
        #[serde(default)]
        avatar_cosmetic: Option<AvatarCosmetic>,
    },
    /// Update the server's profile picture (`None` or empty clears it).
    UpdateServerIcon {
        #[serde(default)]
        icon_b64: Option<String>,
    },
    /// Create a new email+password account (server sends a 6-digit verification code via SMTP).
    AuthRegister {
        invite_token: String,
        email: String,
        username: String,
        password: String,
        accent_color: [u8; 3],
    },
    /// Verify a 6-digit email code and sign into the server immediately.
    AuthVerify {
        invite_token: String,
        email: String,
        code: String,
        pubkey: [u8; 32],
        hw_caps: HardwareCapabilities,
    },
    /// Resend a fresh 6-digit verification code to an unverified email.
    AuthResendCode {
        invite_token: String,
        email: String,
    },
    /// Sign in with verified email + password.
    AuthLogin {
        invite_token: String,
        email: String,
        password: String,
        pubkey: [u8; 32],
        hw_caps: HardwareCapabilities,
    },
    /// Resume an existing signed-in session using a saved bearer token.
    AuthSession {
        invite_token: String,
        session_token: String,
        pubkey: [u8; 32],
        hw_caps: HardwareCapabilities,
    },
    /// Request a 6-digit password reset code via email.
    AuthRequestReset {
        invite_token: String,
        email: String,
    },
    /// Confirm a password reset with the 6-digit code and set a new password.
    AuthConfirmReset {
        invite_token: String,
        email: String,
        code: String,
        new_password: String,
    },
    /// Revoke a saved session token on sign out.
    AuthLogout {
        session_token: String,
    },
    /// Seamless cross-server switch using an already-signed-in user identity (accepted on user-hosted servers).
    AuthFederated {
        invite_token: String,
        email: String,
        username: String,
        accent_color: [u8; 3],
        #[serde(default)]
        avatar_b64: Option<String>,
        #[serde(default)]
        avatar_cosmetic: AvatarCosmetic,
        pubkey: [u8; 32],
        hw_caps: HardwareCapabilities,
    },
    /// Initiate a private 1-on-1 voice & screen-share call directly with another online user.
    CallUser {
        target_user_id: UserId,
    },
    /// Accept an incoming private 1-on-1 call.
    AcceptCall {
        call_id: u64,
    },
    /// Decline an incoming private 1-on-1 call (or cancel an outgoing ringing call).
    DeclineCall {
        call_id: u64,
    },
    /// Hang up an active or ringing private 1-on-1 call.
    EndCall {
        call_id: u64,
    },
}

/// Control messages sent from Server -> Client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerMsg {
    Welcome {
        user_id: UserId,
        server_name: String,
        channels: Vec<ChannelInfo>,
        users: Vec<UserInfo>,
        soundboard: Vec<SoundboardClipInfo>,
        stats: ServerStats,
        max_upload_mb: u64,
        /// Optional GitHub `owner/repo` advertised by the server for client auto-updates.
        #[serde(default)]
        update_repo: String,
        /// Recently-seen members who are currently offline.
        #[serde(default)]
        offline_members: Vec<OfflineMember>,
        /// Optional custom server profile picture (resized base64 JPEG/PNG).
        #[serde(default)]
        server_icon_b64: Option<String>,
    },
    /// Server metadata (name / server profile picture) updated live for all members.
    ServerUpdated {
        server_name: String,
        #[serde(default)]
        server_icon_b64: Option<String>,
    },
    Error {
        message: String,
    },
    ChannelCreated(ChannelInfo),
    UserJoined(UserInfo),
    UserLeft {
        user_id: UserId,
    },
    UserUpdated(UserInfo),
    History {
        channel_id: ChannelId,
        messages: Vec<ChatMessage>,
    },
    MessageCreated(ChatMessage),
    MessageEdited {
        message_id: MessageId,
        channel_id: ChannelId,
        content: String,
        encrypted: bool,
    },
    MessageDeleted {
        message_id: MessageId,
        channel_id: ChannelId,
    },
    ReactionsUpdated {
        message_id: MessageId,
        channel_id: ChannelId,
        reactions: Vec<ReactionSummary>,
    },
    SearchResults {
        query: String,
        messages: Vec<ChatMessage>,
    },
    KeyframeRequested {
        low_layer: bool,
    },
    KeyEnvelope(KeyEnvelope),
    SoundboardAdded(SoundboardClipInfo),
    SoundboardPlayed {
        clip_id: String,
        by_user_id: UserId,
        by_name: String,
    },
    Pong {
        nonce: u64,
        client_time_us: u64,
        server_time_us: u64,
    },
    Stats(ServerStats),
    /// Updated P2P endpoint list for peers in your voice channel.
    PeerEndpointsUpdated(Vec<PeerEndpointInfo>),
    /// Synchronized UDP hole-punch command: both peers punch at the same time.
    PunchNow {
        peer: PeerEndpointInfo,
        initiator: bool,
    },
    /// Updated adaptive minimum-depth relay tree for an active stream.
    RelayTreeUpdated(RelayTreePlan),
    /// Mirrored receiver subscription so P2P client micro-SFU relays can filter temporal layers cleanly.
    SubscriptionMirrored {
        subscriber_id: UserId,
        target_user_id: UserId,
        video: VideoReceiverConfig,
        audio: AudioReceiverConfig,
    },
    /// Updated list of offline / disconnected server members.
    OfflineMembersUpdated(Vec<OfflineMember>),
    /// Server sent a 6-digit verification code; client should prompt the user to enter it.
    AuthChallenge {
        email: String,
        message: String,
    },
    /// Server sent a 6-digit password reset code.
    AuthResetSent {
        email: String,
        message: String,
    },
    /// Authentication succeeded; client should persist `session_token` for auto-login.
    AuthSuccess {
        session_token: String,
        email: String,
        username: String,
    },
    /// Authentication or verification failed with a user-facing error.
    AuthError {
        message: String,
    },
    /// Sent to callee when another user is calling them privately (1-on-1).
    IncomingCall {
        call_id: u64,
        from_user_id: UserId,
        from_name: String,
    },
    /// Sent to caller confirming their private call is ringing on the target's device.
    CallRinging {
        call_id: u64,
        target_user_id: UserId,
        target_name: String,
    },
    /// Sent to both participants when the call is accepted; both are moved into the isolated `channel_id`.
    CallConnected {
        call_id: u64,
        channel_id: ChannelId,
        peer_user_id: UserId,
        peer_name: String,
    },
    /// Sent when a private call is declined, cancelled, missed, or ended.
    CallEnded {
        call_id: u64,
        reason: String,
    },
}

/// Binary stream header sent on dedicated file upload/download QUIC streams.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum BlobStreamReq {
    Upload {
        attachment_id: String,
        filename: String,
        mime_type: String,
        size_bytes: u64,
    },
    Download {
        attachment_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum BlobStreamResp {
    Ok { size_bytes: u64 },
    Error(String),
}
