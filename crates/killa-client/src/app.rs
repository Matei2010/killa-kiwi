use egui::{CornerRadius, RichText, Stroke, TextureHandle};
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use killa_media::CaptureSource;
use killa_protocol::{
    ActivityInfo, AudioReceiverConfig, AudioSenderConfig, AvatarCosmetic, ChannelId, ChannelInfo,
    ChannelKind, ChatMessage, ClientMsg, IdentityKeyPair, InviteLink, MessageId, NetworkConfig,
    OfflineMember, PresenceStatus, RoomCipher, ServerMsg, ServerStats, SoundboardClipInfo,
    ThemePreset, UserId, UserInfo, VideoReceiverConfig, VideoSenderConfig,
};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::activity::{ActivityMonitor, LocalActivitySnapshot};
use crate::hotkeys::{HotkeyAction, HotkeyConfig, HotkeyRegistry};
use crate::media_bridge::{ClipAudioSource, MediaBridge};
use crate::net::{
    derive_bootstrap_room_cipher, spawn_client, NetCommand, NetEvent, NetHandle,
    OutgoingDgramChannels,
};
use crate::theme::{
    card_shadow, draw_update_banner, install_system_fallback_fonts, segmented_button,
    segmented_pill_frame, KillaPalette, UiCustomization,
};
use crate::ui::settings::SettingsTab;
use crate::updater::{UpdateState, UpdaterHandle, DEFAULT_UPDATE_REPO};

const DEFAULT_VPS_INVITE: &str =
    "killa://92.5.113.142:7777/killa-4a9178d33b96947bf0ce9f0e#0pWglIeiBR2EWvMlWji9BzRFylYrMhLbXiZSbhUSINs";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SavedServer {
    pub id: String,
    pub name: String,
    pub invite_url: String,
    #[serde(default)]
    pub session_token: String,
    #[serde(default)]
    pub is_local_hosted: bool,
    #[serde(default)]
    pub local_port: u16,
    #[serde(default)]
    pub icon_b64: Option<String>,
}

impl SavedServer {
    pub fn hq_default() -> Self {
        Self {
            id: "hq-main".to_string(),
            name: "Killa Kiwi HQ".to_string(),
            invite_url: DEFAULT_VPS_INVITE.to_string(),
            session_token: String::new(),
            is_local_hosted: false,
            local_port: 7777,
            icon_b64: None,
        }
    }

    pub fn initials(&self) -> String {
        let words: Vec<&str> = self.name.split_whitespace().collect();
        if words.len() >= 2 {
            let a = words[0].chars().next().unwrap_or('K');
            let b = words[1].chars().next().unwrap_or('K');
            format!("{a}{b}").to_uppercase()
        } else {
            self.name.chars().take(2).collect::<String>().to_uppercase()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropTarget {
    MyAvatar,
    ActiveServerIcon,
    HostServerDraft,
}

impl CropTarget {
    pub fn is_server_icon(self) -> bool {
        !matches!(self, Self::MyAvatar)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::MyAvatar => "Crop Profile Picture",
            Self::ActiveServerIcon => "Crop Server Picture",
            Self::HostServerDraft => "Crop New Server Picture",
        }
    }
}

pub struct ImageCropState {
    pub target: CropTarget,
    pub image: image::DynamicImage,
    pub preview_tex: Option<TextureHandle>,
    /// Populated when cropping an animated GIF: `(rgba_frame, delay_ms)` for every animation frame.
    pub gif_frames: Vec<(image::RgbaImage, u32)>,
    pub gif_preview_texs: Vec<(TextureHandle, u64)>,
    pub gif_total_ms: u64,
    pub zoom: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServerModalTab {
    #[default]
    JoinInvite,
    HostOwn,
    VpsGuide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthScreenMode {
    #[default]
    SignIn,
    Register,
    VerifyCode,
    ForgotPassword,
    ConfirmReset,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct ClientPrefs {
    username: String,
    invite_input: String,
    theme: ThemePreset,
    update_repo: String,
    ui_custom: UiCustomization,
    selected_presence: PresenceStatus,
    custom_status: String,
    auto_away_minutes: u32,
    share_game_activity: bool,
    share_spotify_activity: bool,
    custom_game_override: String,
    master_output_volume: f32,
    clip_audio_source: ClipAudioSource,
    replay_clips_enabled: bool,
    clip_length_secs: u32,
    hotkeys: HotkeyConfig,
    auth_email: String,
    auth_session_token: String,
    saved_servers: Vec<SavedServer>,
    active_server_id: String,
    my_avatar_b64: Option<String>,
    my_avatar_cosmetic: AvatarCosmetic,
    // Full Audio / Video / Capture / Privacy / HUD / Per-Peer receiver persistence:
    audio_sender: AudioSenderConfig,
    video_sender: VideoSenderConfig,
    selected_input_dev: Option<String>,
    selected_output_dev: Option<String>,
    capture_mode_window: bool,
    selected_monitor_idx: usize,
    e2ee_enabled: bool,
    show_telemetry_hud: bool,
    /// False (default) = OpenGL (Glow) Anti-Flicker renderer; True = DirectX 12 (wgpu).
    use_wgpu_renderer: bool,
    peer_audio_rx_by_name: HashMap<String, AudioReceiverConfig>,
    peer_video_rx_by_name: HashMap<String, VideoReceiverConfig>,
}

impl Default for ClientPrefs {
    fn default() -> Self {
        Self {
            username: "KillaPlayer".to_string(),
            invite_input: DEFAULT_VPS_INVITE.to_string(),
            theme: ThemePreset::KillaKiwiDark,
            update_repo: DEFAULT_UPDATE_REPO.to_string(),
            ui_custom: UiCustomization::default(),
            selected_presence: PresenceStatus::Online,
            custom_status: String::new(),
            auto_away_minutes: 5,
            share_game_activity: true,
            share_spotify_activity: true,
            custom_game_override: String::new(),
            master_output_volume: 2.0,
            clip_audio_source: ClipAudioSource::default(),
            replay_clips_enabled: false,
            clip_length_secs: 30,
            hotkeys: HotkeyConfig::default(),
            auth_email: String::new(),
            auth_session_token: String::new(),
            saved_servers: Vec::new(),
            active_server_id: String::new(),
            my_avatar_b64: None,
            my_avatar_cosmetic: AvatarCosmetic::None,
            audio_sender: AudioSenderConfig::default(),
            video_sender: VideoSenderConfig::default(),
            selected_input_dev: None,
            selected_output_dev: None,
            capture_mode_window: false,
            selected_monitor_idx: 0,
            e2ee_enabled: true,
            show_telemetry_hud: false,
            use_wgpu_renderer: false,
            peer_audio_rx_by_name: HashMap::new(),
            peer_video_rx_by_name: HashMap::new(),
        }
    }
}

fn prefs_path() -> PathBuf {
    directories::ProjectDirs::from("com", "KillaKiwi", "Client")
        .map(|p| p.config_dir().join("prefs.json"))
        .unwrap_or_else(|| PathBuf::from("./killa-client-prefs.json"))
}

fn prefs_backup_path(primary: &std::path::Path) -> PathBuf {
    primary.with_extension("json.bak")
}

fn prefs_tmp_path(primary: &std::path::Path) -> PathBuf {
    primary.with_extension("json.tmp")
}

fn load_prefs_from_path(primary: &std::path::Path) -> Option<ClientPrefs> {
    if let Ok(bytes) = std::fs::read(primary) {
        match serde_json::from_slice::<ClientPrefs>(&bytes) {
            Ok(p) => return Some(p),
            Err(e) => {
                tracing::warn!(
                    "Failed to parse primary prefs '{}': {e}; trying backup",
                    primary.display()
                );
            }
        }
    }
    let bak = prefs_backup_path(primary);
    if let Ok(bytes) = std::fs::read(&bak) {
        match serde_json::from_slice::<ClientPrefs>(&bytes) {
            Ok(p) => {
                tracing::info!("Recovered settings from backup '{}'", bak.display());
                return Some(p);
            }
            Err(e) => {
                tracing::warn!("Failed to parse backup prefs '{}': {e}", bak.display());
            }
        }
    }
    None
}

fn write_prefs_atomic(primary: &std::path::Path, prefs: &ClientPrefs) -> std::io::Result<()> {
    if let Some(parent) = primary.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_vec_pretty(prefs)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp = prefs_tmp_path(primary);
    let bak = prefs_backup_path(primary);
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&json)?;
        let _ = f.sync_all();
    }
    if primary.exists() {
        let _ = std::fs::copy(primary, &bak);
    }
    if std::fs::rename(&tmp, primary).is_err() {
        // On Windows `std::fs::rename` does not overwrite an existing file.
        let _ = std::fs::remove_file(primary);
        if let Err(e) = std::fs::rename(&tmp, primary) {
            let _ = std::fs::write(primary, &json)?;
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    Ok(())
}

fn load_prefs() -> Option<ClientPrefs> {
    load_prefs_from_path(&prefs_path())
}

/// Lightweight startup helper used by `main.rs` before initializing `eframe`.
pub fn read_saved_use_wgpu_pref() -> bool {
    load_prefs().map(|p| p.use_wgpu_renderer).unwrap_or(false)
}

#[derive(Debug, Clone)]
pub struct IncomingCallState {
    pub call_id: u64,
    pub from_user_id: UserId,
    pub from_name: String,
    pub last_ring_at: Instant,
}

#[derive(Debug, Clone)]
pub struct OutgoingCallState {
    pub call_id: u64,
    pub target_user_id: UserId,
    pub target_name: String,
    #[allow(dead_code)]
    pub started_at: Instant,
}

#[derive(Debug, Clone)]
pub struct ActivePrivateCall {
    pub call_id: u64,
    pub channel_id: ChannelId,
    pub peer_user_id: UserId,
    pub peer_name: String,
    pub connected_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppTab {
    #[default]
    Stage,
    Chat,
    Soundboard,
    Settings,
}

/// Startup options passed from CLI parsing into `KillaApp::new`.
#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub auto_invite: Option<String>,
    pub auto_name: Option<String>,
    pub smoke_test: bool,
    pub screenshot_path: Option<PathBuf>,
    pub preview_stage: bool,
    pub preview_tab: Option<String>,
    pub preview_theme: Option<ThemePreset>,
    pub log_file_path: PathBuf,
    pub auto_join_voice: bool,
    pub auto_stream: bool,
    pub wait_for_video_screenshot: Option<PathBuf>,
    pub exit_after_secs: Option<u64>,
}

pub struct KillaApp {
    pub rt: tokio::runtime::Runtime,
    pub theme: ThemePreset,
    pub ui_custom: UiCustomization,
    pub active_tab: AppTab,
    pub settings_tab: SettingsTab,

    // Connection & Account Auth state
    pub username: String,
    pub invite_input: String,
    pub auth_mode: AuthScreenMode,
    pub auth_email: String,
    pub auth_password: String,
    pub auth_code: String,
    pub auth_new_password: String,
    pub auth_session_token: String,
    pub auth_info_msg: Option<String>,
    pub auth_busy: bool,
    pub show_password: bool,
    pub show_invite_editor: bool,
    pub status_error: Option<String>,
    pub connected: bool,
    pub server_name: String,
    pub server_icon_b64: Option<String>,
    pub active_invite: Option<InviteLink>,
    pub net: Option<NetHandle>,
    pub local_server_shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    pub hosted_servers: HashMap<String, tokio::sync::oneshot::Sender<()>>,
    pub saved_servers: Vec<SavedServer>,
    pub active_server_id: String,
    pub show_server_modal: bool,
    pub server_modal_tab: ServerModalTab,
    pub join_server_name_draft: String,
    pub join_server_invite_draft: String,
    pub host_server_name_draft: String,
    pub host_server_port_draft: String,
    pub host_server_public_host_draft: String,
    pub host_server_icon_draft: Option<String>,
    pub crop_modal: Option<ImageCropState>,

    // Identity & E2EE
    pub identity_keys: IdentityKeyPair,
    pub room_cipher: Option<RoomCipher>,
    pub e2ee_enabled: bool,
    pub my_user_id: Option<UserId>,
    pub my_accent: [u8; 3],
    pub my_avatar_b64: Option<String>,
    pub my_avatar_cosmetic: AvatarCosmetic,

    // Channels, users & chat
    pub channels: Vec<ChannelInfo>,
    pub users: Vec<UserInfo>,
    pub offline_members: Vec<OfflineMember>,
    pub active_text_channel: Option<ChannelId>,
    pub my_voice_channel: Option<ChannelId>,
    pub messages_by_channel: HashMap<ChannelId, Vec<ChatMessage>>,
    pub chat_draft: String,
    pub reply_to_msg: Option<MessageId>,
    pub search_query: String,
    pub search_results: Vec<ChatMessage>,
    pub soundboard_clips: Vec<SoundboardClipInfo>,
    pub show_new_channel_modal: bool,
    pub new_channel_name: String,
    pub new_channel_kind: ChannelKind,

    // Private 1-on-1 Call state
    pub incoming_call: Option<IncomingCallState>,
    pub outgoing_call: Option<OutgoingCallState>,
    pub active_private_call: Option<ActivePrivateCall>,

    // Voice & streaming configs
    pub media: MediaBridge,
    pub audio_sender: AudioSenderConfig,
    pub video_sender: VideoSenderConfig,
    pub audio_rx_cfgs: HashMap<UserId, AudioReceiverConfig>,
    pub video_rx_cfgs: HashMap<UserId, VideoReceiverConfig>,
    pub peer_audio_rx_by_name: HashMap<String, AudioReceiverConfig>,
    pub peer_video_rx_by_name: HashMap<String, VideoReceiverConfig>,
    pub selected_peer_for_settings: Option<UserId>,
    pub selected_input_dev: Option<String>,
    pub selected_output_dev: Option<String>,
    pub capture_mode_window: bool,
    pub selected_monitor_idx: usize,
    pub selected_window_hwnd: Option<isize>,
    pub muted: bool,
    pub deafened: bool,
    pub am_speaking: bool,
    pub is_streaming: bool,
    pub mic_loopback_test: bool,
    pub master_output_volume: f32,
    pub clip_audio_source: ClipAudioSource,
    pub replay_clips_enabled: bool,
    pub clip_length_secs: u32,

    // Rendering & telemetry
    pub video_textures: HashMap<UserId, (u64, TextureHandle)>,
    pub focused_stream: Option<UserId>,
    pub pip_streams: Vec<UserId>,
    pub show_telemetry_hud: bool,
    pub use_wgpu_renderer: bool,
    pub rtt_ms: f32,
    pub server_stats: ServerStats,
    pub fps_history: VecDeque<f32>,
    last_fps_sample: Instant,
    last_speaking_sent: bool,

    // Toasts & customizable global hotkeys
    toasts: VecDeque<(String, Instant)>,
    pub hotkeys: HotkeyConfig,
    pub recording_hotkey: Option<HotkeyAction>,
    hotkey_registry: HotkeyRegistry,

    // Optional automated smoke test exit
    smoke_frames_remaining: Option<u32>,

    // Presence, Rich Activity (Game) & Spotify Plugin
    pub activity_monitor: ActivityMonitor,
    pub local_activity: LocalActivitySnapshot,
    pub selected_presence: PresenceStatus,
    pub effective_presence: PresenceStatus,
    pub custom_status: String,
    pub auto_away_minutes: u32,
    pub share_game_activity: bool,
    pub share_spotify_activity: bool,
    pub custom_game_override: String,
    last_presence_sent: Option<(PresenceStatus, String, ActivityInfo)>,
    last_presence_poll: Instant,

    // Auto-updater (GitHub Releases)
    pub updater: UpdaterHandle,
    pub update_repo: String,
    pub manual_update_toast_pending: bool,
    pub log_file_path: PathBuf,

    // Optional automated screenshot capture & live test flags
    screenshot_path: Option<PathBuf>,
    screenshot_stage: u8,
    screenshot_wait_frames: u32,
    screenshot_done: Arc<AtomicBool>,
    wait_for_video_screenshot: Option<PathBuf>,
    auto_join_voice: bool,
    auto_stream: bool,
    auto_stream_started: bool,
    launch_instant: Instant,
    exit_after_secs: Option<u64>,
    persist_prefs: bool,
}

impl KillaApp {
    pub fn new(cc: &eframe::CreationContext<'_>, opts: LaunchOptions) -> Self {
        let LaunchOptions {
            auto_invite,
            auto_name,
            smoke_test,
            screenshot_path,
            preview_stage,
            preview_tab,
            preview_theme,
            log_file_path,
            auto_join_voice,
            auto_stream,
            wait_for_video_screenshot,
            exit_after_secs,
        } = opts;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("tokio runtime");

        let saved = load_prefs();
        let persist_prefs = !preview_stage
            && preview_tab.is_none()
            && preview_theme.is_none()
            && !smoke_test
            && screenshot_path.is_none()
            && !auto_join_voice
            && !auto_stream
            && wait_for_video_screenshot.is_none()
            && exit_after_secs.is_none();
        let update_repo = saved
            .as_ref()
            .map(|p| p.update_repo.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_UPDATE_REPO.to_string());
        let updater = UpdaterHandle::default();
        let ui_custom = saved
            .as_ref()
            .map(|p| p.ui_custom.clone())
            .unwrap_or_default();
        let theme = preview_theme
            .or_else(|| saved.as_ref().map(|p| p.theme))
            .unwrap_or(ThemePreset::KillaKiwiDark);
        let selected_presence = saved
            .as_ref()
            .map(|p| p.selected_presence)
            .unwrap_or(PresenceStatus::Online);
        let custom_status = saved
            .as_ref()
            .map(|p| p.custom_status.clone())
            .unwrap_or_default();
        let auto_away_minutes = saved
            .as_ref()
            .map(|p| p.auto_away_minutes.clamp(1, 60))
            .unwrap_or(5);
        let share_game_activity = saved
            .as_ref()
            .map(|p| p.share_game_activity)
            .unwrap_or(true);
        let share_spotify_activity = saved
            .as_ref()
            .map(|p| p.share_spotify_activity)
            .unwrap_or(true);
        let custom_game_override = saved
            .as_ref()
            .map(|p| p.custom_game_override.clone())
            .unwrap_or_default();
        let master_output_volume = saved
            .as_ref()
            .map(|p| p.master_output_volume.clamp(0.0, 5.0))
            .unwrap_or(2.0);
        let clip_audio_source = saved
            .as_ref()
            .map(|p| p.clip_audio_source)
            .unwrap_or_default();
        let replay_clips_enabled = saved
            .as_ref()
            .map(|p| p.replay_clips_enabled)
            .unwrap_or(false);
        let clip_length_secs = saved
            .as_ref()
            .map(|p| p.clip_length_secs.clamp(5, 180))
            .unwrap_or(30);
        let hotkeys = saved
            .as_ref()
            .map(|p| p.hotkeys.clone())
            .unwrap_or_default();
        let auth_email = saved
            .as_ref()
            .map(|p| p.auth_email.clone())
            .unwrap_or_default();
        let auth_session_token = saved
            .as_ref()
            .map(|p| p.auth_session_token.clone())
            .unwrap_or_default();
        let mut saved_servers = saved
            .as_ref()
            .map(|p| p.saved_servers.clone())
            .unwrap_or_default();
        if saved_servers.is_empty() {
            let mut hq = SavedServer::hq_default();
            hq.session_token = auth_session_token.clone();
            saved_servers.push(hq);
        } else {
            if let Some(hq) = saved_servers.iter_mut().find(|s| s.id == "hq-main") {
                // Keep HQ invite pinned to current live OCI HQ server & cert pin!
                if hq.invite_url != DEFAULT_VPS_INVITE {
                    hq.invite_url = DEFAULT_VPS_INVITE.to_string();
                }
                if !auth_session_token.is_empty() && hq.session_token.is_empty() {
                    hq.session_token = auth_session_token.clone();
                }
            }
        }
        let active_server_id = saved
            .as_ref()
            .map(|p| p.active_server_id.clone())
            .filter(|id| !id.is_empty() && saved_servers.iter().any(|s| &s.id == id))
            .unwrap_or_else(|| saved_servers[0].id.clone());
        let my_accent = ui_custom.avatar_rgb;
        let my_avatar_b64 = saved
            .as_ref()
            .and_then(|p| p.my_avatar_b64.clone())
            .filter(|s| !s.trim().is_empty());
        let my_avatar_cosmetic = saved
            .as_ref()
            .map(|p| p.my_avatar_cosmetic)
            .unwrap_or(AvatarCosmetic::None);
        let initial_server_icon = saved_servers
            .iter()
            .find(|s| s.id == active_server_id)
            .and_then(|s| s.icon_b64.clone());

        install_system_fallback_fonts(&cc.egui_ctx);
        KillaPalette::for_preset_with_custom(theme, &ui_custom)
            .apply_to_egui(&cc.egui_ctx, ui_custom.density);

        let mut audio_sender = saved
            .as_ref()
            .map(|p| p.audio_sender.clone())
            .unwrap_or_default();
        audio_sender.clamp();
        let mut video_sender = saved
            .as_ref()
            .map(|p| p.video_sender.clone())
            .unwrap_or_default();
        video_sender.clamp();
        let selected_input_dev = saved
            .as_ref()
            .and_then(|p| p.selected_input_dev.clone())
            .filter(|s| !s.trim().is_empty());
        let selected_output_dev = saved
            .as_ref()
            .and_then(|p| p.selected_output_dev.clone())
            .filter(|s| !s.trim().is_empty());
        let capture_mode_window = saved
            .as_ref()
            .map(|p| p.capture_mode_window)
            .unwrap_or(false);
        let e2ee_enabled = saved.as_ref().map(|p| p.e2ee_enabled).unwrap_or(true);
        let show_telemetry_hud = saved
            .as_ref()
            .map(|p| p.show_telemetry_hud)
            .unwrap_or(false);
        let use_wgpu_renderer = saved
            .as_ref()
            .map(|p| p.use_wgpu_renderer)
            .unwrap_or(false);
        let peer_audio_rx_by_name = saved
            .as_ref()
            .map(|p| p.peer_audio_rx_by_name.clone())
            .unwrap_or_default();
        let peer_video_rx_by_name = saved
            .as_ref()
            .map(|p| p.peer_video_rx_by_name.clone())
            .unwrap_or_default();

        let mut media = MediaBridge::new(OutgoingDgramChannels::dummy());
        media.set_master_volume(master_output_volume);
        media.set_replay_duration_secs(clip_length_secs as u64);
        media.update_audio_sender(audio_sender.clone());
        let effective_in = selected_input_dev
            .as_deref()
            .filter(|d| media.input_devices.iter().any(|avail| avail == d));
        let effective_out = selected_output_dev
            .as_deref()
            .filter(|d| media.output_devices.iter().any(|avail| avail == d));
        if effective_in.is_some() || effective_out.is_some() {
            media.restart_audio(effective_in, effective_out, audio_sender.clone());
        }
        let selected_monitor_idx = saved
            .as_ref()
            .map(|p| p.selected_monitor_idx)
            .unwrap_or(0)
            .min(media.monitors.len().saturating_sub(1));

        // Register customizable global hotkeys safely (non-fatal if another app already owns one).
        let hotkey_registry = HotkeyRegistry::new(&hotkeys);

        let default_win = media.windows.first().map(|w| w.hwnd);
        let should_auto_connect = auto_invite
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let initial_username = auto_name
            .or_else(|| saved.as_ref().map(|p| p.username.clone()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "KillaPlayer".into());
        let raw_initial_invite = auto_invite
            .or_else(|| saved.as_ref().map(|p| p.invite_input.clone()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_VPS_INVITE.to_string());
        // Auto-heal stale legacy GCP IPs, ephemeral 127.0.0.1 local-test links, or old OCI cert pins
        // saved in older prefs.json so nobody gets trapped on the sign-in screen with QUIC connect errors!
        let initial_invite = if should_auto_connect {
            raw_initial_invite
        } else if let Ok(parsed) = InviteLink::parse(raw_initial_invite.trim()) {
            let is_dead_legacy = matches!(
                parsed.host.as_str(),
                "136.71.107.214" | "35.208.49.121" | "127.0.0.1" | "localhost"
            );
            let is_stale_hq = parsed.host == "92.5.113.142"
                && parsed.port == 7777
                && raw_initial_invite.trim() != DEFAULT_VPS_INVITE;
            if is_dead_legacy || is_stale_hq {
                tracing::info!(
                    "Auto-migrated stale saved invite ({}:{}) -> live Killa Kiwi HQ",
                    parsed.host,
                    parsed.port
                );
                DEFAULT_VPS_INVITE.to_string()
            } else {
                raw_initial_invite
            }
        } else {
            DEFAULT_VPS_INVITE.to_string()
        };
        if !update_repo.trim().is_empty()
            && !smoke_test
            && screenshot_path.is_none()
            && wait_for_video_screenshot.is_none()
            && exit_after_secs.is_none()
        {
            updater.check_now(update_repo.clone());
        }

        let mut app = Self {
            rt,
            theme,
            ui_custom,
            active_tab: AppTab::Chat,
            settings_tab: SettingsTab::AudioSender,
            username: initial_username,
            invite_input: initial_invite,
            auth_mode: AuthScreenMode::SignIn,
            auth_email,
            auth_password: String::new(),
            auth_code: String::new(),
            auth_new_password: String::new(),
            auth_session_token,
            auth_info_msg: None,
            auth_busy: false,
            show_password: false,
            show_invite_editor: false,
            status_error: None,
            connected: false,
            server_name: "Killa Kiwi HQ".into(),
            server_icon_b64: initial_server_icon,
            active_invite: None,
            net: None,
            local_server_shutdown: None,
            hosted_servers: HashMap::new(),
            saved_servers,
            active_server_id,
            show_server_modal: false,
            server_modal_tab: ServerModalTab::JoinInvite,
            join_server_name_draft: String::new(),
            join_server_invite_draft: String::new(),
            host_server_name_draft: "My Killa Squad".into(),
            host_server_port_draft: "7778".into(),
            host_server_public_host_draft: "127.0.0.1".into(),
            host_server_icon_draft: None,
            crop_modal: None,
            identity_keys: IdentityKeyPair::generate(),
            room_cipher: None,
            e2ee_enabled,
            my_user_id: None,
            my_accent,
            my_avatar_b64,
            my_avatar_cosmetic,
            channels: Vec::new(),
            users: Vec::new(),
            offline_members: Vec::new(),
            active_text_channel: None,
            my_voice_channel: None,
            messages_by_channel: HashMap::new(),
            chat_draft: String::new(),
            reply_to_msg: None,
            search_query: String::new(),
            search_results: Vec::new(),
            soundboard_clips: Vec::new(),
            show_new_channel_modal: false,
            new_channel_name: String::new(),
            new_channel_kind: ChannelKind::Text,
            incoming_call: None,
            outgoing_call: None,
            active_private_call: None,
            media,
            audio_sender,
            video_sender,
            audio_rx_cfgs: HashMap::new(),
            video_rx_cfgs: HashMap::new(),
            peer_audio_rx_by_name,
            peer_video_rx_by_name,
            selected_peer_for_settings: None,
            selected_input_dev,
            selected_output_dev,
            capture_mode_window,
            selected_monitor_idx,
            selected_window_hwnd: default_win,
            muted: false,
            deafened: false,
            am_speaking: false,
            is_streaming: false,
            mic_loopback_test: false,
            master_output_volume,
            clip_audio_source,
            replay_clips_enabled,
            clip_length_secs,
            video_textures: HashMap::new(),
            focused_stream: None,
            pip_streams: Vec::new(),
            show_telemetry_hud,
            use_wgpu_renderer,
            rtt_ms: 0.0,
            server_stats: ServerStats::default(),
            fps_history: VecDeque::with_capacity(60),
            last_fps_sample: Instant::now(),
            last_speaking_sent: false,
            toasts: VecDeque::new(),
            hotkeys,
            recording_hotkey: None,
            hotkey_registry,
            smoke_frames_remaining: if smoke_test { Some(5) } else { None },
            activity_monitor: ActivityMonitor::start(),
            local_activity: LocalActivitySnapshot::default(),
            selected_presence,
            effective_presence: selected_presence,
            custom_status,
            auto_away_minutes,
            share_game_activity,
            share_spotify_activity,
            custom_game_override,
            last_presence_sent: None,
            last_presence_poll: Instant::now() - std::time::Duration::from_secs(5),
            updater,
            update_repo,
            manual_update_toast_pending: false,
            log_file_path,
            screenshot_path,
            screenshot_stage: 0,
            screenshot_wait_frames: 3,
            screenshot_done: Arc::new(AtomicBool::new(false)),
            wait_for_video_screenshot,
            auto_join_voice,
            auto_stream,
            auto_stream_started: false,
            launch_instant: Instant::now(),
            exit_after_secs,
            persist_prefs,
        };

        if preview_stage {
            app.connected = true;
            app.active_tab = match preview_tab.as_deref() {
                Some("chat") => AppTab::Chat,
                Some("soundboard") | Some("sfx") => AppTab::Soundboard,
                Some("settings") => AppTab::Settings,
                Some("video") => {
                    app.settings_tab = SettingsTab::VideoSender;
                    AppTab::Settings
                }
                Some("profile") => {
                    app.settings_tab = SettingsTab::SecurityAndTheme;
                    AppTab::Settings
                }
                Some("crop") => {
                    app.settings_tab = SettingsTab::SecurityAndTheme;
                    // Build a vibrant synthetic 640×400 sample image to visually inspect the interactive Crop & Zoom modal!
                    let mut buf = image::RgbImage::new(640, 400);
                    for (x, y, px) in buf.enumerate_pixels_mut() {
                        let fx = x as f32 / 640.0;
                        let fy = y as f32 / 400.0;
                        let dx = (x as f32 - 320.0) / 140.0;
                        let dy = (y as f32 - 200.0) / 140.0;
                        let r_dist = dx.hypot(dy);
                        if r_dist < 0.85 {
                            let ring = (1.0 - r_dist).clamp(0.0, 1.0);
                            *px = image::Rgb([
                                (80.0 + ring * 110.0) as u8,
                                (175.0 + ring * 70.0) as u8,
                                (20.0 + ring * 60.0) as u8,
                            ]);
                        } else {
                            *px = image::Rgb([
                                (24.0 + fx * 190.0) as u8,
                                (28.0 + (1.0 - fy) * 90.0) as u8,
                                (54.0 + fy * 165.0) as u8,
                            ]);
                        }
                    }
                    app.crop_modal = Some(ImageCropState {
                        target: CropTarget::MyAvatar,
                        image: image::DynamicImage::ImageRgb8(buf),
                        preview_tex: None,
                        gif_frames: Vec::new(),
                        gif_preview_texs: Vec::new(),
                        gif_total_ms: 0,
                        zoom: 1.45,
                        offset_x: 24.0,
                        offset_y: -12.0,
                    });
                    AppTab::Settings
                }
                Some("private_call") => {
                    app.incoming_call = Some(IncomingCallState {
                        call_id: 42,
                        from_user_id: 2,
                        from_name: "SS HH 88".into(),
                        last_ring_at: Instant::now(),
                    });
                    app.active_private_call = Some(ActivePrivateCall {
                        call_id: 7,
                        channel_id: killa_protocol::PRIVATE_CALL_CHANNEL_BASE + 7,
                        peer_user_id: 3,
                        peer_name: "Lemon_098".into(),
                        connected_at: Instant::now() - std::time::Duration::from_secs(125),
                    });
                    AppTab::Stage
                }
                _ => AppTab::Stage,
            };
            app.my_avatar_cosmetic = AvatarCosmetic::GoldCrown;
            app.my_user_id = Some(1);
            app.my_voice_channel = Some(2);
            app.active_text_channel = Some(1);
            app.rtt_ms = 28.0;
            app.channels = vec![
                ChannelInfo { id: 1, name: "general".into(), kind: ChannelKind::Text, topic: "Killa Kiwi HQ".into() },
                ChannelInfo { id: 4, name: "clips-and-media".into(), kind: ChannelKind::Text, topic: "120fps highlights".into() },
                ChannelInfo { id: 2, name: "Killa Lounge".into(), kind: ChannelKind::Voice, topic: String::new() },
                ChannelInfo { id: 3, name: "Gaming 120Hz".into(), kind: ChannelKind::Voice, topic: String::new() },
            ];
            let now_ms = chrono::Utc::now().timestamp_millis();
            app.messages_by_channel.insert(
                1,
                vec![
                    ChatMessage {
                        id: 1,
                        channel_id: 1,
                        author_id: 2,
                        author_name: "SS HH 88".into(),
                        content: "yo 120fps HEVC stream looks super crisp now 🔥".into(),
                        encrypted: false,
                        timestamp_unix_ms: now_ms - 120_000,
                        edited: false,
                        reply_to: None,
                        attachment: None,
                        reactions: vec![killa_protocol::ReactionSummary {
                            emoji: "🥝".into(),
                            users: vec![1, 2],
                        }],
                    },
                    ChatMessage {
                        id: 2,
                        channel_id: 1,
                        author_id: 1,
                        author_name: app.username.clone(),
                        content: "120fps QUIC SFU is silky smooth — 10 TB quota!".into(),
                        encrypted: false,
                        timestamp_unix_ms: now_ms - 45_000,
                        edited: false,
                        reply_to: Some(1),
                        attachment: None,
                        reactions: vec![killa_protocol::ReactionSummary {
                            emoji: "⚡".into(),
                            users: vec![2],
                        }],
                    },
                ],
            );
            let mut st_cfg = VideoSenderConfig::default();
            st_cfg.height = 1080;
            st_cfg.fps = 120;
            app.users = vec![
                UserInfo {
                    id: 1,
                    name: app.username.clone(),
                    pubkey: [0u8; 32],
                    voice_channel: Some(2),
                    muted: false,
                    deafened: false,
                    speaking: true,
                    audio_config: AudioSenderConfig::default(),
                    streaming: None,
                    hw_caps: app.media.hw_caps.clone(),
                    accent_color: [163, 230, 0],
                    avatar_b64: app.my_avatar_b64.clone(),
                    avatar_cosmetic: AvatarCosmetic::GoldCrown,
                    network: NetworkConfig::default(),
                    presence: PresenceStatus::Online,
                    custom_status: "Grinding Ranked".into(),
                    activity: ActivityInfo {
                        game_name: Some("VALORANT".into()),
                        game_details: None,
                        game_started_unix_ms: Some(now_ms - 18 * 60_000),
                        spotify_track: Some("Harder, Better, Faster, Stronger".into()),
                        spotify_artist: Some("Daft Punk".into()),
                        spotify_playing: true,
                    },
                },
                UserInfo {
                    id: 2,
                    name: "SS HH 88".into(),
                    pubkey: [0u8; 32],
                    voice_channel: Some(2),
                    muted: false,
                    deafened: false,
                    speaking: false,
                    audio_config: AudioSenderConfig::default(),
                    streaming: Some(st_cfg),
                    hw_caps: app.media.hw_caps.clone(),
                    accent_color: [230, 40, 40],
                    avatar_b64: None,
                    avatar_cosmetic: AvatarCosmetic::CyberNeon,
                    network: NetworkConfig::default(),
                    presence: PresenceStatus::Away,
                    custom_status: String::new(),
                    activity: ActivityInfo {
                        game_name: Some("Counter-Strike 2".into()),
                        game_details: None,
                        game_started_unix_ms: Some(now_ms - 42 * 60_000),
                        spotify_track: None,
                        spotify_artist: None,
                        spotify_playing: false,
                    },
                },
            ];
            app.offline_members = vec![OfflineMember {
                name: "Alex".into(),
                accent_color: [96, 165, 250],
                last_seen_unix_ms: now_ms - 3600_000,
                avatar_b64: None,
                avatar_cosmetic: AvatarCosmetic::FrostCrystal,
            }];
            app.local_activity = LocalActivitySnapshot {
                detected_game: Some("VALORANT".into()),
                detected_game_started_unix_ms: Some(now_ms - 18 * 60_000),
                spotify_running: true,
                spotify_playing: true,
                spotify_track: Some("Harder, Better, Faster, Stronger".into()),
                spotify_artist: Some("Daft Punk".into()),
                idle_secs: 0,
            };
            app.media.peer_video_debug.write().insert(
                2,
                crate::media_bridge::PeerVideoDebug {
                    rx_datagrams: 42,
                    completed_frames: 3,
                    dropped_frames: 0,
                    decode_errors: 0,
                    waiting_for_keyframe: true,
                    last_codec: Some(killa_protocol::VideoCodec::Hevc),
                    last_error: None,
                },
            );
            app.server_stats.month_key = "2026-12".into();
            app.server_stats.month_egress_bytes = 79 * 1024 * 1024;
            app.server_stats.month_quota_bytes = 10240 * 1024 * 1024 * 1024;
            app.server_stats.cpu_usage_pct = 14.2;
            app.server_stats.cpu_cores = 2;
            app.server_stats.load_avg_1m = 0.28;
            app.server_stats.ram_used_bytes = 362 * 1024 * 1024;
            app.server_stats.ram_total_bytes = 945 * 1024 * 1024;
            app.server_stats.swap_used_bytes = 0;
            app.server_stats.swap_total_bytes = 944 * 1024 * 1024;
            app.server_stats.disk_used_bytes = 11 * 1024 * 1024 * 1024;
            app.server_stats.disk_total_bytes = 46 * 1024 * 1024 * 1024;
            app.server_stats.net_rx_kbps = 6420;
            app.server_stats.net_tx_kbps = 12840;
            app.server_stats.uptime_secs = 43_215;
        } else if should_auto_connect {
            app.connect_from_input();
        }
        // Never run background DXGI Desktop Duplication on the Sign-In screen (prevents G-Sync/MPO
        // flicker before logging in). Background replay starts cleanly once connected on Welcome!
        app
    }

    pub fn sync_media_runtime(&self) {
        let cipher = if self.e2ee_enabled {
            self.room_cipher.clone()
        } else {
            None
        };
        self.media.sync_runtime(
            self.my_user_id,
            self.my_voice_channel.is_some(),
            self.e2ee_enabled,
            cipher,
        );
    }

    pub fn save_prefs(&self) {
        if !self.persist_prefs {
            return;
        }
        let path = prefs_path();
        let prefs = ClientPrefs {
            username: self.username.clone(),
            invite_input: self.invite_input.clone(),
            theme: self.theme,
            update_repo: self.update_repo.clone(),
            ui_custom: self.ui_custom.clone(),
            selected_presence: self.selected_presence,
            custom_status: self.custom_status.clone(),
            auto_away_minutes: self.auto_away_minutes,
            share_game_activity: self.share_game_activity,
            share_spotify_activity: self.share_spotify_activity,
            custom_game_override: self.custom_game_override.clone(),
            master_output_volume: self.master_output_volume,
            clip_audio_source: self.clip_audio_source,
            replay_clips_enabled: self.replay_clips_enabled,
            clip_length_secs: self.clip_length_secs,
            hotkeys: self.hotkeys.clone(),
            auth_email: self.auth_email.clone(),
            auth_session_token: self.auth_session_token.clone(),
            saved_servers: self.saved_servers.clone(),
            active_server_id: self.active_server_id.clone(),
            my_avatar_b64: self.my_avatar_b64.clone(),
            my_avatar_cosmetic: self.my_avatar_cosmetic,
            audio_sender: self.audio_sender.clone(),
            video_sender: self.video_sender.clone(),
            selected_input_dev: self.selected_input_dev.clone(),
            selected_output_dev: self.selected_output_dev.clone(),
            capture_mode_window: self.capture_mode_window,
            selected_monitor_idx: self.selected_monitor_idx,
            e2ee_enabled: self.e2ee_enabled,
            show_telemetry_hud: self.show_telemetry_hud,
            use_wgpu_renderer: self.use_wgpu_renderer,
            peer_audio_rx_by_name: self.peer_audio_rx_by_name.clone(),
            peer_video_rx_by_name: self.peer_video_rx_by_name.clone(),
        };
        if let Err(e) = write_prefs_atomic(&path, &prefs) {
            tracing::warn!("Failed to save prefs to '{}': {e}", path.display());
        }
    }

    pub fn install_update_and_restart(&mut self, rel: crate::updater::ReleaseInfo) {
        self.save_prefs();
        self.updater.install_and_restart(rel);
    }

    pub fn restart_app(&mut self) {
        self.save_prefs();
        if let Ok(cur) = std::env::current_exe() {
            let args: Vec<String> = std::env::args().skip(1).collect();
            if std::process::Command::new(&cur).args(args).spawn().is_ok() {
                std::process::exit(0);
            }
        }
        self.push_toast("Saved! Close and reopen Killa Kiwi to apply renderer.");
    }

    pub fn palette(&self) -> KillaPalette {
        KillaPalette::for_preset_with_custom(self.theme, &self.ui_custom)
    }

    pub fn apply_appearance(&self, ctx: &egui::Context) {
        KillaPalette::for_preset_with_custom(self.theme, &self.ui_custom)
            .apply_to_egui(ctx, self.ui_custom.density);
    }

    pub fn set_theme(&mut self, preset: ThemePreset, ctx: &egui::Context) {
        self.theme = preset;
        self.apply_appearance(ctx);
        self.save_prefs();
    }

    pub fn reapply_hotkeys(&mut self) {
        let warnings = self.hotkey_registry.apply(&self.hotkeys);
        self.save_prefs();
        for w in warnings {
            self.push_toast(w);
        }
    }

    pub fn set_presence_choice(&mut self, choice: PresenceStatus) {
        self.selected_presence = choice;
        self.effective_presence = choice;
        self.last_presence_sent = None;
        self.save_prefs();
        self.push_presence_if_needed(true);
    }

    pub fn build_outbound_activity(&self) -> ActivityInfo {
        let mut act = ActivityInfo::default();
        if self.share_game_activity {
            let manual = self.custom_game_override.trim();
            if !manual.is_empty() {
                act.game_name = Some(manual.to_string());
            } else if let Some(g) = &self.local_activity.detected_game {
                act.game_name = Some(g.clone());
                act.game_started_unix_ms = self.local_activity.detected_game_started_unix_ms;
            }
        }
        if self.share_spotify_activity && self.local_activity.spotify_playing {
            act.spotify_playing = true;
            act.spotify_track = self.local_activity.spotify_track.clone();
            act.spotify_artist = self.local_activity.spotify_artist.clone();
        }
        act
    }

    pub fn push_presence_if_needed(&mut self, force: bool) {
        let act = self.build_outbound_activity();
        let next = (self.effective_presence, self.custom_status.clone(), act);
        if !force && self.last_presence_sent.as_ref() == Some(&next) {
            return;
        }
        if let Some(my_id) = self.my_user_id {
            if let Some(me) = self.users.iter_mut().find(|u| u.id == my_id) {
                me.presence = next.0;
                me.custom_status = next.1.clone();
                me.activity = next.2.clone();
            }
        }
        if let Some(net) = &self.net {
            net.send_ctrl(ClientMsg::UpdatePresence {
                presence: next.0,
                custom_status: next.1.clone(),
                activity: next.2.clone(),
            });
            self.last_presence_sent = Some(next);
        }
    }

    pub fn push_avatar_color(&mut self) {
        self.my_accent = self.ui_custom.avatar_rgb;
        self.push_profile_update(false);
    }

    pub fn push_profile_update(&mut self, include_avatar: bool) {
        if let Some(my_id) = self.my_user_id {
            if let Some(me) = self.users.iter_mut().find(|u| u.id == my_id) {
                me.accent_color = self.my_accent;
                if include_avatar {
                    me.avatar_b64 = self.my_avatar_b64.clone();
                }
                me.avatar_cosmetic = self.my_avatar_cosmetic;
            }
        }
        if let Some(net) = &self.net {
            net.send_ctrl(ClientMsg::UpdateProfile {
                accent_color: self.my_accent,
                avatar_b64: if include_avatar {
                    Some(self.my_avatar_b64.clone().unwrap_or_default())
                } else {
                    None
                },
                avatar_cosmetic: Some(self.my_avatar_cosmetic),
            });
        }
        self.save_prefs();
    }

    pub fn open_crop_modal_from_path(&mut self, target: CropTarget, path: &std::path::Path) {
        use image::AnimationDecoder;
        // Detect animated GIFs so users can interactively crop & zoom animated GIF avatars & server icons!
        if let Ok(bytes) = std::fs::read(path) {
            if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
                if let Ok(dec) =
                    image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&bytes))
                {
                    if let Ok(raw_frames) = dec.into_frames().collect_frames() {
                        if raw_frames.len() > 1 {
                            // Downsample frame count gently if a GIF has >48 frames while keeping exact timing!
                            let step = ((raw_frames.len() + 47) / 48).max(1);
                            let mut frames = Vec::new();
                            let mut idx = 0usize;
                            while idx < raw_frames.len() && frames.len() < 48 {
                                let mut delay_sum = 0u32;
                                for k in 0..step {
                                    if let Some(f) = raw_frames.get(idx + k) {
                                        let (n, d) = f.delay().numer_denom_ms();
                                        delay_sum = delay_sum
                                            .saturating_add((n / d.max(1)).clamp(20, 2000));
                                    }
                                }
                                let rgba = raw_frames[idx].buffer().clone();
                                let capped_rgba = if rgba.width() > 640 || rgba.height() > 640 {
                                    image::DynamicImage::ImageRgba8(rgba)
                                        .resize(
                                            640,
                                            640,
                                            image::imageops::FilterType::Triangle,
                                        )
                                        .to_rgba8()
                                } else {
                                    rgba
                                };
                                frames.push((capped_rgba, delay_sum.clamp(25, 2000)));
                                idx += step;
                            }
                            if frames.len() > 1 {
                                let first_img =
                                    image::DynamicImage::ImageRgba8(frames[0].0.clone());
                                self.crop_modal = Some(ImageCropState {
                                    target,
                                    image: first_img,
                                    preview_tex: None,
                                    gif_frames: frames,
                                    gif_preview_texs: Vec::new(),
                                    gif_total_ms: 0,
                                    zoom: 1.0,
                                    offset_x: 0.0,
                                    offset_y: 0.0,
                                });
                                return;
                            }
                        }
                    }
                }
            }
        }

        match image::open(path) {
            Ok(img) => {
                // Keep reasonable max dimension for smooth real-time preview while preserving crisp crop quality.
                let capped = if img.width() > 1400 || img.height() > 1400 {
                    img.resize(1400, 1400, image::imageops::FilterType::Triangle)
                } else {
                    img
                };
                self.crop_modal = Some(ImageCropState {
                    target,
                    image: capped,
                    preview_tex: None,
                    gif_frames: Vec::new(),
                    gif_preview_texs: Vec::new(),
                    gif_total_ms: 0,
                    zoom: 1.0,
                    offset_x: 0.0,
                    offset_y: 0.0,
                });
            }
            Err(e) => {
                self.push_toast(format!("Could not open image: {e}"));
            }
        }
    }

    pub fn apply_cropped_image(&mut self, target: CropTarget, b64: String) {
        match target {
            CropTarget::MyAvatar => {
                self.my_avatar_b64 = Some(b64);
                self.push_profile_update(true);
                self.push_toast("Profile picture cropped & updated!");
            }
            CropTarget::ActiveServerIcon => {
                self.server_icon_b64 = Some(b64.clone());
                if let Some(srv) = self
                    .saved_servers
                    .iter_mut()
                    .find(|s| s.id == self.active_server_id)
                {
                    srv.icon_b64 = Some(b64.clone());
                }
                if let Some(net) = &self.net {
                    net.send_ctrl(ClientMsg::UpdateServerIcon {
                        icon_b64: Some(b64),
                    });
                }
                self.save_prefs();
                self.push_toast("Server profile picture cropped & updated!");
            }
            CropTarget::HostServerDraft => {
                self.host_server_icon_draft = Some(b64);
                self.push_toast("New server picture cropped & ready!");
            }
        }
    }

    pub fn pick_and_upload_my_avatar(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Choose Your Profile Picture")
            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
            .pick_file()
        {
            self.open_crop_modal_from_path(CropTarget::MyAvatar, &path);
        }
    }

    pub fn clear_my_avatar(&mut self) {
        self.my_avatar_b64 = None;
        self.push_profile_update(true);
        self.push_toast("Profile picture removed.");
    }

    pub fn set_my_cosmetic(&mut self, cosmetic: AvatarCosmetic) {
        self.my_avatar_cosmetic = cosmetic;
        self.push_profile_update(false);
    }

    pub fn pick_and_upload_server_icon(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Choose Server Profile Picture")
            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
            .pick_file()
        {
            self.open_crop_modal_from_path(CropTarget::ActiveServerIcon, &path);
        }
    }

    pub fn clear_server_icon(&mut self) {
        self.server_icon_b64 = None;
        if let Some(srv) = self
            .saved_servers
            .iter_mut()
            .find(|s| s.id == self.active_server_id)
        {
            srv.icon_b64 = None;
        }
        if let Some(net) = &self.net {
            net.send_ctrl(ClientMsg::UpdateServerIcon { icon_b64: None });
        }
        self.save_prefs();
        self.push_toast("Server profile picture removed.");
    }

    pub fn push_toast(&mut self, msg: impl Into<String>) {
        self.toasts.push_back((msg.into(), Instant::now()));
        while self.toasts.len() > 4 {
            self.toasts.pop_front();
        }
    }

    fn parse_active_invite(&mut self) -> Option<InviteLink> {
        let trimmed = self.invite_input.trim().to_string();
        let use_url = if trimmed.is_empty() {
            DEFAULT_VPS_INVITE.to_string()
        } else {
            trimmed
        };
        self.invite_input = use_url.clone();
        match InviteLink::parse(&use_url) {
            Ok(inv) => Some(inv),
            Err(e) => {
                self.status_error = Some(format!("Invalid invite link: {e}"));
                None
            }
        }
    }

    pub fn reset_invite_to_hq(&mut self) {
        self.invite_input = DEFAULT_VPS_INVITE.to_string();
        self.status_error = None;
        self.auth_busy = false;
        if let Some(old) = self.net.take() {
            let _ = old.cmd_tx.send(NetCommand::Disconnect);
        }
        self.active_invite = None;
        self.save_prefs();
        self.push_toast("Reset server link to Killa Kiwi HQ (92.5.113.142:7777).");
    }

    fn send_or_spawn_auth(&mut self, invite: InviteLink, msg: ClientMsg, toast: &str) {
        self.status_error = None;
        self.auth_busy = true;
        self.save_prefs();
        self.room_cipher = Some(derive_bootstrap_room_cipher(&invite));

        // Only reuse an existing QUIC handle if we are actually connected; never reuse a stale/half-open auth socket!
        let reuse = self.connected
            && self.active_invite.as_ref().is_some_and(|cur| {
                cur.host == invite.host && cur.port == invite.port && cur.token == invite.token
            });
        if reuse {
            if let Some(net) = &self.net {
                net.send_ctrl(msg);
                self.push_toast(toast);
                return;
            }
        }

        if let Some(old) = self.net.take() {
            let _ = old.cmd_tx.send(NetCommand::Disconnect);
        }
        let handle = spawn_client(
            self.rt.handle(),
            invite.clone(),
            msg,
            self.media.incoming_dgram_router(),
        );
        self.media.set_dgram_sender(handle.dgram_tx.clone());
        self.sync_media_runtime();
        self.active_invite = Some(invite);
        self.net = Some(handle);
        self.push_toast(toast);
    }

    pub fn connect_from_input(&mut self) {
        // Used by automated CLI `--invite` or 1-click Local Test Server (guest Hello).
        let Some(invite) = self.parse_active_invite() else {
            return;
        };
        let hello = ClientMsg::Hello {
            username: self.username.clone(),
            invite_token: invite.token.clone(),
            pubkey: self.identity_keys.public_bytes(),
            hw_caps: self.media.hw_caps.clone(),
            accent_color: self.my_accent,
        };
        self.send_or_spawn_auth(invite, hello, "Connecting via QUIC SFU...");
    }

    pub fn auth_sign_in(&mut self) {
        let Some(invite) = self.parse_active_invite() else {
            return;
        };
        let msg = ClientMsg::AuthLogin {
            invite_token: invite.token.clone(),
            email: self.auth_email.trim().to_string(),
            password: self.auth_password.clone(),
            pubkey: self.identity_keys.public_bytes(),
            hw_caps: self.media.hw_caps.clone(),
        };
        self.send_or_spawn_auth(invite, msg, "Signing in...");
    }

    pub fn auth_resume_session(&mut self) {
        if self.auth_session_token.trim().is_empty() {
            return;
        }
        let Some(invite) = self.parse_active_invite() else {
            return;
        };
        let msg = ClientMsg::AuthSession {
            invite_token: invite.token.clone(),
            session_token: self.auth_session_token.clone(),
            pubkey: self.identity_keys.public_bytes(),
            hw_caps: self.media.hw_caps.clone(),
        };
        self.send_or_spawn_auth(invite, msg, "Signing in with saved session...");
    }

    pub fn auth_register(&mut self) {
        let Some(invite) = self.parse_active_invite() else {
            return;
        };
        let msg = ClientMsg::AuthRegister {
            invite_token: invite.token.clone(),
            email: self.auth_email.trim().to_string(),
            username: self.username.trim().to_string(),
            password: self.auth_password.clone(),
            accent_color: self.my_accent,
        };
        self.send_or_spawn_auth(invite, msg, "Creating account & sending 6-digit code...");
    }

    pub fn auth_verify_code(&mut self) {
        let Some(invite) = self.parse_active_invite() else {
            return;
        };
        let msg = ClientMsg::AuthVerify {
            invite_token: invite.token.clone(),
            email: self.auth_email.trim().to_string(),
            code: self.auth_code.trim().to_string(),
            pubkey: self.identity_keys.public_bytes(),
            hw_caps: self.media.hw_caps.clone(),
        };
        self.send_or_spawn_auth(invite, msg, "Verifying 6-digit code...");
    }

    pub fn auth_resend_code(&mut self) {
        let Some(invite) = self.parse_active_invite() else {
            return;
        };
        let msg = ClientMsg::AuthResendCode {
            invite_token: invite.token.clone(),
            email: self.auth_email.trim().to_string(),
        };
        self.send_or_spawn_auth(invite, msg, "Resending verification code...");
    }

    pub fn auth_request_reset(&mut self) {
        let Some(invite) = self.parse_active_invite() else {
            return;
        };
        let msg = ClientMsg::AuthRequestReset {
            invite_token: invite.token.clone(),
            email: self.auth_email.trim().to_string(),
        };
        self.send_or_spawn_auth(invite, msg, "Sending password reset code...");
    }

    pub fn auth_confirm_reset(&mut self) {
        let Some(invite) = self.parse_active_invite() else {
            return;
        };
        let msg = ClientMsg::AuthConfirmReset {
            invite_token: invite.token.clone(),
            email: self.auth_email.trim().to_string(),
            code: self.auth_code.trim().to_string(),
            new_password: self.auth_new_password.clone(),
        };
        self.send_or_spawn_auth(invite, msg, "Updating password...");
    }

    pub fn sign_out(&mut self) {
        if !self.auth_session_token.is_empty() {
            if let Some(net) = &self.net {
                net.send_ctrl(ClientMsg::AuthLogout {
                    session_token: self.auth_session_token.clone(),
                });
            }
            self.auth_session_token.clear();
            self.save_prefs();
        }
        self.disconnect();
        self.auth_mode = AuthScreenMode::SignIn;
        self.push_toast("Signed out.");
    }

    /// Switch seamlessly to another saved server while logged in, keeping the exact same user account!
    pub fn switch_to_server(&mut self, server_id: &str) {
        let Some(srv) = self.saved_servers.iter().find(|s| s.id == server_id).cloned() else {
            return;
        };
        if self.connected && self.active_server_id == srv.id {
            return;
        }
        let Ok(invite) = InviteLink::parse(srv.invite_url.trim()) else {
            self.push_toast(format!("Invalid invite link for {}", srv.name));
            return;
        };

        // Cleanly tear down current room connection without killing any hosted servers or user identity!
        self.media.stop_streaming();
        self.is_streaming = false;
        if self.replay_clips_enabled {
            self.sync_replay_recorder();
        }
        if let Some(net) = self.net.take() {
            let _ = net.cmd_tx.send(NetCommand::Disconnect);
        }
        self.connected = false;
        self.active_server_id = srv.id.clone();
        self.invite_input = srv.invite_url.clone();
        self.server_name = srv.name.clone();
        self.server_icon_b64 = srv.icon_b64.clone();
        self.my_user_id = None;
        self.my_voice_channel = None;
        self.incoming_call = None;
        self.outgoing_call = None;
        self.active_private_call = None;
        self.channels.clear();
        self.users.clear();
        self.offline_members.clear();
        self.messages_by_channel.clear();
        self.video_textures.clear();
        self.focused_stream = None;
        self.pip_streams.clear();
        self.sync_media_runtime();

        // Pick best seamless login for the target server using the SAME logged-in user!
        let msg = if !srv.session_token.trim().is_empty() {
            ClientMsg::AuthSession {
                invite_token: invite.token.clone(),
                session_token: srv.session_token.clone(),
                pubkey: self.identity_keys.public_bytes(),
                hw_caps: self.media.hw_caps.clone(),
            }
        } else if !self.auth_email.trim().is_empty() || !self.username.trim().is_empty() {
            ClientMsg::AuthFederated {
                invite_token: invite.token.clone(),
                email: self.auth_email.trim().to_string(),
                username: self.username.trim().to_string(),
                accent_color: self.my_accent,
                avatar_b64: self.my_avatar_b64.clone(),
                avatar_cosmetic: self.my_avatar_cosmetic,
                pubkey: self.identity_keys.public_bytes(),
                hw_caps: self.media.hw_caps.clone(),
            }
        } else {
            self.auth_mode = AuthScreenMode::SignIn;
            self.save_prefs();
            return;
        };
        self.send_or_spawn_auth(invite, msg, &format!("Switching to {}...", srv.name));
    }

    /// Add an external server by invite link and immediately switch into it using the same user!
    pub fn add_and_join_server(&mut self, custom_name: String, invite_url: String) {
        let trimmed = invite_url.trim().to_string();
        let Ok(parsed) = InviteLink::parse(&trimmed) else {
            self.push_toast("Invalid killa:// invite link!");
            return;
        };
        // If already saved, just switch to it!
        if let Some(existing) = self
            .saved_servers
            .iter()
            .find(|s| s.invite_url.trim() == trimmed)
            .cloned()
        {
            self.show_server_modal = false;
            self.switch_to_server(&existing.id);
            return;
        }
        let id = format!("srv-{}", uuid::Uuid::new_v4().simple());
        let display = if custom_name.trim().is_empty() {
            format!("{}:{}", parsed.host, parsed.port)
        } else {
            custom_name.trim().to_string()
        };
        self.saved_servers.push(SavedServer {
            id: id.clone(),
            name: display,
            invite_url: trimmed,
            session_token: String::new(),
            is_local_hosted: false,
            local_port: parsed.port,
            icon_b64: None,
        });
        self.save_prefs();
        self.show_server_modal = false;
        self.join_server_name_draft.clear();
        self.join_server_invite_draft.clear();
        self.switch_to_server(&id);
    }

    /// Create and host a brand-new isolated `killa-server` on a chosen UDP port right inside the app,
    /// copy its shareable Invite Link, and switch into it as the same logged-in user!
    pub fn create_and_host_own_server(&mut self) {
        let name = self.host_server_name_draft.trim().to_string();
        let name = if name.is_empty() {
            "My Killa Server".to_string()
        } else {
            name
        };
        let port: u16 = self
            .host_server_port_draft
            .trim()
            .parse::<u16>()
            .unwrap_or(7778)
            .max(1024);
        let pub_host = self.host_server_public_host_draft.trim().to_string();
        let pub_host = if pub_host.is_empty() {
            "127.0.0.1".to_string()
        } else {
            pub_host
        };
        let slug: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(18)
            .collect::<String>()
            .to_lowercase();
        let slug = if slug.is_empty() { "custom".into() } else { slug };
        let data_dir = directories::ProjectDirs::from("com", "KillaKiwi", "HostedServers")
            .map(|p| p.data_dir().join(format!("{slug}-{port}")))
            .unwrap_or_else(|| PathBuf::from(format!("./killa-hosted-{slug}-{port}")));

        let opts = killa_server::ServerConfigOpts {
            bind_addr: format!("0.0.0.0:{port}").parse().unwrap(),
            public_host: pub_host,
            server_name: name.clone(),
            data_dir,
            invite_token: None,
            max_upload_mb: 100,
            egress_quota_gb: 10240,
            update_repo: self.effective_update_repo(),
            require_auth: true,
            allow_federated: true,
        };
        match self.rt.block_on(killa_server::start_server(opts)) {
            Ok(running) => {
                let draft_icon = self.host_server_icon_draft.take();
                if let Some(ref ic) = draft_icon {
                    let _ = running.state.db.set_server_icon(Some(ic));
                    *running.state.server_icon_b64.write() = Some(ic.clone());
                }
                let url = running.invite.format_url();
                let id = format!("hosted-{slug}-{port}");
                self.hosted_servers.insert(id.clone(), running.shutdown_tx);
                if let Some(existing) = self.saved_servers.iter_mut().find(|s| s.id == id) {
                    existing.name = name.clone();
                    existing.invite_url = url.clone();
                    existing.is_local_hosted = true;
                    existing.local_port = port;
                    if draft_icon.is_some() {
                        existing.icon_b64 = draft_icon.clone();
                    }
                } else {
                    self.saved_servers.push(SavedServer {
                        id: id.clone(),
                        name: name.clone(),
                        invite_url: url.clone(),
                        session_token: String::new(),
                        is_local_hosted: true,
                        local_port: port,
                        icon_b64: draft_icon,
                    });
                }
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    let _ = cb.set_text(url);
                }
                self.save_prefs();
                self.show_server_modal = false;
                self.push_toast(format!("Hosted '{name}' on UDP :{port} — Invite copied!"));
                self.switch_to_server(&id);
            }
            Err(e) => {
                self.push_toast(format!("Could not start server on :{port}: {e}"));
            }
        }
    }

    pub fn remove_saved_server(&mut self, server_id: &str) {
        if server_id == "hq-main" {
            return;
        }
        if let Some(tx) = self.hosted_servers.remove(server_id) {
            let _ = tx.send(());
        }
        self.saved_servers.retain(|s| s.id != server_id);
        if self.active_server_id == server_id {
            self.switch_to_server("hq-main");
        }
        self.save_prefs();
    }

    pub fn start_local_server_and_connect(&mut self) {
        let data_dir = directories::ProjectDirs::from("com", "KillaKiwi", "LocalServer")
            .map(|p| p.data_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("./killa-local-data"));
        let opts = killa_server::ServerConfigOpts {
            bind_addr: "127.0.0.1:7777".parse().unwrap(),
            public_host: "127.0.0.1".into(),
            server_name: "Killa Kiwi Local HQ".into(),
            data_dir,
            invite_token: None,
            max_upload_mb: 100,
            egress_quota_gb: 10240,
            update_repo: String::new(),
            require_auth: false,
            allow_federated: true,
        };
        match self.rt.block_on(killa_server::start_server(opts)) {
            Ok(running) => {
                let url = running.invite.format_url();
                let prev_invite = self.invite_input.clone();
                self.invite_input = url;
                self.local_server_shutdown = Some(running.shutdown_tx);
                self.connect_from_input();
                // Restore HQ invite in memory/prefs so restarting later never gets stuck on 127.0.0.1!
                self.invite_input = prev_invite;
                self.push_toast("Local Killa Kiwi server started on UDP :7777!");
            }
            Err(e) => {
                self.status_error = Some(format!("Failed to start local server: {e}"));
            }
        }
    }

    pub fn disconnect(&mut self) {
        self.media.stop_streaming();
        self.media.stop_background_replay();
        self.is_streaming = false;
        if let Some(net) = self.net.take() {
            let _ = net.cmd_tx.send(NetCommand::Disconnect);
        }
        if let Some(tx) = self.local_server_shutdown.take() {
            let _ = tx.send(());
        }
        self.connected = false;
        self.my_voice_channel = None;
        self.incoming_call = None;
        self.outgoing_call = None;
        self.active_private_call = None;
        self.sync_media_runtime();
        self.channels.clear();
        self.users.clear();
        self.video_textures.clear();
        self.pip_streams.clear();
    }

    pub fn join_voice_channel(&mut self, channel_id: ChannelId) {
        if self.active_private_call.as_ref().is_some_and(|c| c.channel_id != channel_id) {
            self.active_private_call = None;
        }
        if self.my_voice_channel != Some(channel_id) {
            self.media.clear_all_remote_streams(self.my_user_id);
            let my_id = self.my_user_id;
            self.video_textures.retain(|&uid, _| Some(uid) == my_id);
            self.focused_stream = None;
            self.pip_streams.clear();
        }
        self.my_voice_channel = Some(channel_id);
        self.active_tab = AppTab::Stage;
        self.sync_media_runtime();
        self.media.play_builtin_sfx("builtin:join");
        if let Some(net) = &self.net {
            net.send_ctrl(ClientMsg::JoinVoice { channel_id });
            self.push_voice_state();
        }
    }

    pub fn leave_voice(&mut self) {
        let active_call = self.active_private_call.take();
        if self.is_streaming {
            self.toggle_streaming();
        }
        self.my_voice_channel = None;
        self.media.clear_all_remote_streams(None);
        self.video_textures.clear();
        self.focused_stream = None;
        self.pip_streams.clear();
        self.sync_media_runtime();
        self.media.play_builtin_sfx("builtin:leave");
        if let Some(net) = &self.net {
            if let Some(c) = active_call {
                net.send_ctrl(ClientMsg::EndCall { call_id: c.call_id });
            } else {
                net.send_ctrl(ClientMsg::LeaveVoice);
            }
        }
    }

    pub fn start_private_call(&mut self, target_user_id: UserId) {
        if Some(target_user_id) == self.my_user_id {
            return;
        }
        if self.active_private_call.is_some() || self.outgoing_call.is_some() {
            self.push_toast("You are already in or placing a private call.");
            return;
        }
        if let Some(net) = &self.net {
            net.send_ctrl(ClientMsg::CallUser { target_user_id });
        }
    }

    pub fn accept_incoming_call(&mut self) {
        if let Some(inc) = self.incoming_call.take() {
            if let Some(net) = &self.net {
                net.send_ctrl(ClientMsg::AcceptCall {
                    call_id: inc.call_id,
                });
            }
        }
    }

    pub fn decline_incoming_call(&mut self) {
        if let Some(inc) = self.incoming_call.take() {
            if let Some(net) = &self.net {
                net.send_ctrl(ClientMsg::DeclineCall {
                    call_id: inc.call_id,
                });
            }
        }
    }

    pub fn cancel_outgoing_call(&mut self) {
        if let Some(out) = self.outgoing_call.take() {
            if let Some(net) = &self.net {
                net.send_ctrl(ClientMsg::DeclineCall {
                    call_id: out.call_id,
                });
            }
        }
    }

    pub fn hang_up_private_call(&mut self) {
        self.leave_voice();
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.media.set_muted(self.muted);
        self.push_voice_state();
    }

    pub fn toggle_deafen(&mut self) {
        self.deafened = !self.deafened;
        self.media.set_deafened(self.deafened);
        self.push_voice_state();
    }

    pub fn push_voice_state(&self) {
        if let Some(net) = &self.net {
            net.send_ctrl(ClientMsg::UpdateVoiceState {
                muted: self.muted,
                deafened: self.deafened,
                speaking: self.am_speaking,
                audio_config: self.audio_sender.clone(),
            });
        }
    }

    pub fn active_capture_source(&self) -> CaptureSource {
        if self.capture_mode_window {
            if let Some(hwnd) = self.selected_window_hwnd {
                let title = self
                    .media
                    .windows
                    .iter()
                    .find(|w| w.hwnd == hwnd)
                    .map(|w| w.title.clone())
                    .unwrap_or_default();
                return CaptureSource::Window { hwnd, title };
            }
        }
        CaptureSource::Monitor(self.selected_monitor_idx)
    }

    /// Start, reconfigure, or stop the standalone background replay recorder according to user settings.
    pub fn sync_replay_recorder(&mut self) {
        self.media
            .set_replay_duration_secs(self.clip_length_secs as u64);
        if !self.replay_clips_enabled || !self.connected {
            self.media.set_replay_enabled(self.replay_clips_enabled);
            if !self.connected {
                self.media.stop_background_replay();
            }
            return;
        }
        let source = self.active_capture_source();
        if let Err(e) = self.media.start_background_replay(
            source,
            &self.video_sender,
            self.clip_audio_source,
            self.clip_length_secs as u64,
        ) {
            tracing::warn!("Background replay start failed: {e}");
        }
    }

    /// Pick the highest-efficiency video codec that BOTH our GPU can encode AND every remote
    /// viewer in the room has verified decoder support for! Falls back cleanly to universal H.264
    /// (built into 100% of Windows 10/11 PCs) so no friend ever gets stuck on "Decoding video...".
    pub fn choose_compatible_auto_codec(&self) -> killa_protocol::VideoCodec {
        use killa_protocol::VideoCodec;
        let my_id = self.my_user_id.unwrap_or(0);
        let remote_peers: Vec<&UserInfo> = self
            .users
            .iter()
            .filter(|u| u.id != my_id)
            .collect();
        let all_can_decode = |codec: VideoCodec| -> bool {
            !remote_peers.is_empty()
                && remote_peers.iter().all(|u| {
                    u.hw_caps
                        .codecs
                        .iter()
                        .any(|c| c.codec == codec && (c.hw_decode || c.sw_decode))
                })
        };
        if self.media.hw_caps.supports_hw_encode(VideoCodec::Av1) && all_can_decode(VideoCodec::Av1)
        {
            VideoCodec::Av1
        } else if self.media.hw_caps.supports_hw_encode(VideoCodec::Hevc)
            && all_can_decode(VideoCodec::Hevc)
        {
            VideoCodec::Hevc
        } else if self.media.hw_caps.codecs.iter().any(|c| {
            c.codec == VideoCodec::H264 && (c.hw_encode || c.sw_encode)
        }) {
            VideoCodec::H264
        } else {
            self.media.hw_caps.best_encode_codec()
        }
    }

    pub fn toggle_streaming(&mut self) {
        if self.is_streaming {
            self.media.stop_streaming();
            self.is_streaming = false;
            if let Some(net) = &self.net {
                net.send_ctrl(ClientMsg::StopStream);
            }
            // Resume background replay buffer automatically if Instant Replay Clips are enabled!
            if self.replay_clips_enabled {
                self.sync_replay_recorder();
            }
            self.push_toast("Stream stopped.");
            return;
        }
        if self.my_voice_channel.is_none() {
            if let Some(vc) = self.channels.iter().find(|c| c.kind == ChannelKind::Voice) {
                self.join_voice_channel(vc.id);
            } else {
                self.push_toast("Join a voice channel first!");
                return;
            }
        }
        let source = self.active_capture_source();
        self.media
            .set_replay_duration_secs(self.clip_length_secs as u64);
        self.media
            .runtime
            .replay_enabled
            .store(self.replay_clips_enabled, Ordering::Relaxed);
        let my_id = self.my_user_id.unwrap_or(1);
        let cipher = if self.e2ee_enabled {
            self.room_cipher.clone()
        } else {
            None
        };
        let mut effective_cfg = self.video_sender.clone();
        if effective_cfg.codec == killa_protocol::VideoCodec::Auto {
            effective_cfg.codec = self.choose_compatible_auto_codec();
            tracing::info!(
                "VIDEO Auto codec negotiated {:?} for {} remote peers",
                effective_cfg.codec,
                self.users.len().saturating_sub(1)
            );
        }
        match self.media.start_streaming(
            my_id,
            source,
            &effective_cfg,
            cipher,
            self.clip_audio_source,
        ) {
            Ok(backend) => {
                self.is_streaming = true;
                self.video_sender.active_backend = backend.clone();
                effective_cfg.active_backend = backend.clone();
                self.active_tab = AppTab::Stage;
                if let Some(net) = &self.net {
                    net.send_ctrl(ClientMsg::StartStream {
                        config: effective_cfg,
                    });
                }
                self.push_toast(format!("LIVE using {backend}!"));
            }
            Err(e) => {
                self.push_toast(format!("Stream start failed: {e}"));
            }
        }
    }

    fn hydrate_peer_rx_prefs(&mut self, user_id: UserId, username: &str) {
        if Some(user_id) == self.my_user_id {
            return;
        }
        let key = username.trim().to_ascii_lowercase();
        if key.is_empty() {
            return;
        }
        let mut applied = false;
        if let Some(mut acfg) = self.peer_audio_rx_by_name.get(&key).cloned() {
            acfg.clamp();
            self.audio_rx_cfgs.insert(user_id, acfg.clone());
            self.media.update_peer_audio_rx(user_id, acfg);
            applied = true;
        }
        if let Some(mut vcfg) = self.peer_video_rx_by_name.get(&key).cloned() {
            vcfg.clamp();
            self.video_rx_cfgs.insert(user_id, vcfg.clone());
            self.media.update_peer_video_rx(user_id, vcfg);
            applied = true;
        }
        if applied {
            if let Some(net) = &self.net {
                net.send_ctrl(ClientMsg::UpdateSubscription {
                    target_user_id: user_id,
                    video: self.video_rx_cfgs.get(&user_id).cloned().unwrap_or_default(),
                    audio: self.audio_rx_cfgs.get(&user_id).cloned().unwrap_or_default(),
                });
            }
        }
    }

    pub fn update_audio_rx(&mut self, target_id: UserId, mut cfg: AudioReceiverConfig) {
        cfg.clamp();
        self.audio_rx_cfgs.insert(target_id, cfg.clone());
        self.media.update_peer_audio_rx(target_id, cfg.clone());
        if let Some(name) = self
            .users
            .iter()
            .find(|u| u.id == target_id)
            .map(|u| u.name.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
        {
            self.peer_audio_rx_by_name.insert(name, cfg.clone());
            self.save_prefs();
        }
        if let Some(net) = &self.net {
            let vcfg = self.video_rx_cfgs.get(&target_id).cloned().unwrap_or_default();
            net.send_ctrl(ClientMsg::UpdateSubscription {
                target_user_id: target_id,
                video: vcfg,
                audio: cfg,
            });
        }
    }

    fn apply_video_rx(&mut self, target_id: UserId, mut cfg: VideoReceiverConfig, persist: bool) {
        cfg.clamp();
        self.video_rx_cfgs.insert(target_id, cfg.clone());
        self.media.update_peer_video_rx(target_id, cfg.clone());
        if persist {
            if let Some(name) = self
                .users
                .iter()
                .find(|u| u.id == target_id)
                .map(|u| u.name.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
            {
                self.peer_video_rx_by_name.insert(name, cfg.clone());
                self.save_prefs();
            }
        }
        if let Some(net) = &self.net {
            let acfg = self.audio_rx_cfgs.get(&target_id).cloned().unwrap_or_default();
            net.send_ctrl(ClientMsg::UpdateSubscription {
                target_user_id: target_id,
                video: cfg,
                audio: acfg,
            });
        }
    }

    pub fn update_video_rx(&mut self, target_id: UserId, cfg: VideoReceiverConfig) {
        self.apply_video_rx(target_id, cfg, true);
    }

    /// Smart bandwidth saver: unfocused grid tiles ask for the 30fps low layer; focused tile gets 120fps Source!
    pub fn sync_auto_layer_subscriptions(&mut self) {
        let my_id = self.my_user_id.unwrap_or(0);
        let ids: Vec<UserId> = self
            .users
            .iter()
            .filter(|u| u.id != my_id && u.streaming.is_some())
            .map(|u| u.id)
            .collect();
        for uid in ids {
            let mut vcfg = self.video_rx_cfgs.get(&uid).cloned().unwrap_or_default();
            if let Some(foc) = self.focused_stream {
                if uid == foc || self.pip_streams.contains(&uid) {
                    vcfg.prefer_low_layer = false;
                    vcfg.max_fps = 120;
                } else {
                    vcfg.prefer_low_layer = true;
                    vcfg.max_fps = 30;
                }
            } else {
                vcfg.prefer_low_layer = false;
                vcfg.max_fps = 120;
            }
            self.apply_video_rx(uid, vcfg, false);
        }
    }

    pub fn save_replay_clip(&mut self) {
        if !self.replay_clips_enabled {
            self.push_toast("Replay clips are turned off — enable them in Settings -> Video.");
            return;
        }
        match self.media.save_replay_clip() {
            Ok((path, bytes)) => {
                let mb = bytes as f64 / (1024.0 * 1024.0);
                self.push_toast(format!(
                    "Saved {}s clip ({mb:.2} MB) -> {}",
                    self.clip_length_secs,
                    path.file_name().and_then(|s| s.to_str()).unwrap_or("clip.mkv")
                ));
            }
            Err(e) => self.push_toast(format!("Replay save skipped: {e}")),
        }
    }

    pub fn upload_file_to_chat(&mut self, channel_id: ChannelId, path: PathBuf) {
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file.bin")
            .to_string();
        let mime_type = match path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "mkv" => "video/x-matroska",
            "mp4" => "video/mp4",
            "wav" => "audio/wav",
            _ => "application/octet-stream",
        }
        .to_string();
        let attachment_id = uuid::Uuid::new_v4().simple().to_string();
        if let Some(net) = &self.net {
            let _ = net.cmd_tx.send(NetCommand::UploadFile {
                attachment_id,
                path,
                filename: filename.clone(),
                mime_type,
                channel_id,
            });
            self.push_toast(format!("Uploading {filename}..."));
        }
    }

    fn poll_network_and_media(&mut self) {
        // Customizable global hotkeys (paused while recording a new shortcut)
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if self.recording_hotkey.is_some() {
                continue;
            }
            if let Some(action) = self.hotkey_registry.lookup(ev.id) {
                match (action, ev.state) {
                    (HotkeyAction::ToggleMute, HotKeyState::Pressed) => self.toggle_mute(),
                    (HotkeyAction::ToggleDeafen, HotKeyState::Pressed) => self.toggle_deafen(),
                    (HotkeyAction::SaveClip, HotKeyState::Pressed) => self.save_replay_clip(),
                    (HotkeyAction::ToggleStream, HotKeyState::Pressed) => self.toggle_streaming(),
                    (HotkeyAction::PushToTalk, HotKeyState::Pressed) => {
                        self.media.set_ptt_active(true);
                    }
                    (HotkeyAction::PushToTalk, HotKeyState::Released) => {
                        self.media.set_ptt_active(false);
                    }
                    _ => {}
                }
            }
        }

        // Drain network events
        let mut events = Vec::new();
        if let Some(net) = &self.net {
            while let Ok(ev) = net.ev_rx.try_recv() {
                events.push(ev);
            }
        }
        // Keep runtime state synced for the dedicated background media threads.
        self.sync_media_runtime();

        for ev in events {
            match ev {
                NetEvent::Connected => {}
                NetEvent::Disconnected(reason) => {
                    self.connected = false;
                    self.auth_busy = false;
                    self.status_error = Some(reason);
                    self.net = None;
                    self.sync_media_runtime();
                }
                NetEvent::RttMs(rtt) => {
                    self.rtt_ms = rtt;
                    self.media.report_rtt_ms(rtt);
                }
                NetEvent::Toast(t) => self.push_toast(t),
                NetEvent::Datagram(_) => {}
                NetEvent::FileUploaded {
                    channel_id,
                    attachment_id,
                    filename,
                    mime_type,
                    size_bytes,
                } => {
                    if let Some(net) = &self.net {
                        net.send_ctrl(ClientMsg::SendMessage {
                            channel_id,
                            content: String::new(),
                            encrypted: false,
                            reply_to: None,
                            attachment: Some(killa_protocol::AttachmentMeta {
                                id: attachment_id,
                                filename,
                                mime_type,
                                size_bytes,
                            }),
                        });
                    }
                }
                NetEvent::FileDownloaded { path, .. } => {
                    self.push_toast(format!(
                        "Downloaded -> {}",
                        path.file_name().and_then(|s| s.to_str()).unwrap_or("file")
                    ));
                }
                NetEvent::Control(msg) => self.handle_server_msg(msg),
            }
        }

        // Speaking state is updated by the dedicated background audio TX thread.
        let speaking = self.media.am_speaking();
        self.am_speaking = speaking;
        if speaking != self.last_speaking_sent {
            self.last_speaking_sent = speaking;
            self.push_voice_state();
        }

        // Relay keyframe requests
        while let Ok((target_id, low_layer)) = self.media.keyframe_req_rx.try_recv() {
            if let Some(net) = &self.net {
                net.send_ctrl(ClientMsg::RequestKeyframe {
                    target_user_id: target_id,
                    low_layer,
                });
            }
        }

        // Sample FPS history for Telemetry HUD sparkline
        if self.last_fps_sample.elapsed().as_millis() >= 250 {
            self.last_fps_sample = Instant::now();
            let (_, tx_fps, _, _, _) = self.media.stream_stats();
            let sample_fps = if tx_fps > 0.1 {
                tx_fps
            } else {
                self.media
                    .latest_frames
                    .read()
                    .values()
                    .map(|f| f.fps)
                    .fold(0.0f32, f32::max)
            };
            self.fps_history.push_back(sample_fps);
            while self.fps_history.len() > 60 {
                self.fps_history.pop_front();
            }
        }

        // Surface manual update check outcomes via toast notifications.
        if self.manual_update_toast_pending {
            match self.updater.state() {
                UpdateState::UpToDate(v) => {
                    self.manual_update_toast_pending = false;
                    self.push_toast(format!("✓ Killa Kiwi v{v} is up to date!"));
                }
                UpdateState::Available(rel) => {
                    self.manual_update_toast_pending = false;
                    self.push_toast(format!(
                        "Update v{} available! Click Download & Restart.",
                        rel.version
                    ));
                }
                UpdateState::Error(e) => {
                    self.manual_update_toast_pending = false;
                    self.push_toast(format!("Update check failed: {e}"));
                }
                _ => {}
            }
        }

        // Poll Windows idle timer (Auto-Away when Online), Game Rich Presence & Spotify Plugin.
        if self.last_presence_poll.elapsed() >= std::time::Duration::from_secs(1) {
            self.last_presence_poll = Instant::now();
            if self.persist_prefs || self.net.is_some() {
                self.local_activity = self.activity_monitor.snapshot();
                let idle_limit_secs = (self.auto_away_minutes.clamp(1, 60) as u64) * 60;
                self.effective_presence = match self.selected_presence {
                    PresenceStatus::Online => {
                        if self.local_activity.idle_secs >= idle_limit_secs {
                            PresenceStatus::Away
                        } else {
                            PresenceStatus::Online
                        }
                    }
                    other => other,
                };
                if self.connected {
                    self.push_presence_if_needed(false);
                }
            }
        }

        // Repeat ringtone gently every 2.6s while an incoming private call is ringing!
        if let Some(inc) = self.incoming_call.as_mut() {
            if self.effective_presence != PresenceStatus::DoNotDisturb
                && inc.last_ring_at.elapsed() >= std::time::Duration::from_millis(2600)
            {
                inc.last_ring_at = Instant::now();
                self.media.play_builtin_sfx("builtin:ring");
            }
        }

        // Expire old toasts
        while let Some((_, ts)) = self.toasts.front() {
            if ts.elapsed().as_secs() >= 4 {
                self.toasts.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn effective_update_repo(&self) -> String {
        let trimmed = self.update_repo.trim();
        if trimmed.is_empty() {
            DEFAULT_UPDATE_REPO.to_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn trigger_manual_update_check(&mut self) {
        if self.update_repo.trim().is_empty() {
            self.update_repo = DEFAULT_UPDATE_REPO.to_string();
        }
        let repo = self.effective_update_repo();
        self.manual_update_toast_pending = true;
        self.updater.check_now(repo);
    }

    fn handle_server_msg(&mut self, msg: ServerMsg) {
        match msg {
            ServerMsg::AuthChallenge { email, message } => {
                self.auth_email = email;
                self.auth_mode = AuthScreenMode::VerifyCode;
                self.auth_info_msg = Some(message);
                self.status_error = None;
                self.auth_busy = false;
                self.auth_code.clear();
            }
            ServerMsg::AuthResetSent { email, message } => {
                self.auth_email = email;
                self.auth_mode = AuthScreenMode::ConfirmReset;
                self.auth_info_msg = Some(message);
                self.status_error = None;
                self.auth_busy = false;
                self.auth_code.clear();
                self.auth_new_password.clear();
            }
            ServerMsg::AuthSuccess {
                session_token,
                email,
                username,
            } => {
                if self.active_server_id == "hq-main" || self.auth_session_token.is_empty() {
                    self.auth_session_token = session_token.clone();
                }
                if let Some(srv) = self
                    .saved_servers
                    .iter_mut()
                    .find(|s| s.id == self.active_server_id)
                {
                    srv.session_token = session_token;
                }
                self.auth_email = email;
                self.username = username;
                self.auth_password.clear();
                self.auth_code.clear();
                self.auth_new_password.clear();
                self.auth_info_msg = None;
                self.status_error = None;
                self.save_prefs();
            }
            ServerMsg::AuthError { message } => {
                self.auth_busy = false;
                if message.starts_with("Password updated!") {
                    self.auth_mode = AuthScreenMode::SignIn;
                    self.auth_info_msg = Some(message);
                    self.status_error = None;
                    self.auth_code.clear();
                    self.auth_new_password.clear();
                } else {
                    if message.contains("Session expired") {
                        self.auth_session_token.clear();
                        self.save_prefs();
                    }
                    self.status_error = Some(message);
                }
            }
            ServerMsg::Welcome {
                user_id,
                server_name,
                channels,
                users,
                soundboard,
                stats,
                update_repo,
                offline_members,
                server_icon_b64,
                ..
            } => {
                self.connected = true;
                self.auth_busy = false;
                self.status_error = None;
                self.auth_info_msg = None;
                self.my_user_id = Some(user_id);
                if let Some(srv) = self
                    .saved_servers
                    .iter_mut()
                    .find(|s| s.id == self.active_server_id)
                {
                    srv.name = server_name.clone();
                    srv.icon_b64 = server_icon_b64.clone();
                }
                self.server_name = server_name;
                self.server_icon_b64 = server_icon_b64;
                self.channels = channels;
                self.users = users;
                self.offline_members = offline_members;
                self.soundboard_clips = soundboard;
                self.server_stats = stats;
                // Re-apply saved per-participant receiver audio/video prefs!
                let peer_list: Vec<(UserId, String)> =
                    self.users.iter().map(|u| (u.id, u.name.clone())).collect();
                for (pid, pname) in peer_list {
                    self.hydrate_peer_rx_prefs(pid, &pname);
                }
                // Hydrate or sync avatar & cosmetic between local prefs and server DB!
                let mut should_push_local_profile = false;
                if let Some(me) = self.users.iter().find(|u| u.id == user_id).cloned() {
                    if me.avatar_b64.is_some() {
                        self.my_avatar_b64 = me.avatar_b64;
                    } else if self.my_avatar_b64.is_some() {
                        should_push_local_profile = true;
                    }
                    if me.avatar_cosmetic != AvatarCosmetic::None {
                        self.my_avatar_cosmetic = me.avatar_cosmetic;
                    } else if self.my_avatar_cosmetic != AvatarCosmetic::None {
                        should_push_local_profile = true;
                    }
                }
                if should_push_local_profile {
                    self.push_profile_update(self.my_avatar_b64.is_some());
                } else {
                    self.save_prefs();
                }
                self.sync_media_runtime();
                if self.persist_prefs && self.replay_clips_enabled && !self.is_streaming {
                    self.sync_replay_recorder();
                }
                self.last_presence_sent = None;
                self.push_presence_if_needed(true);
                let repo_changed = !update_repo.trim().is_empty()
                    && update_repo.trim() != self.update_repo.trim();
                if repo_changed {
                    self.update_repo = update_repo.trim().to_string();
                    self.save_prefs();
                }
                if self.persist_prefs
                    && (repo_changed
                        || matches!(
                            self.updater.state(),
                            UpdateState::Idle | UpdateState::Error(_)
                        ))
                {
                    self.updater.check_now(self.effective_update_repo());
                }
                if let Some(first_text) = self.channels.iter().find(|c| c.kind == ChannelKind::Text) {
                    let cid = first_text.id;
                    self.active_text_channel = Some(cid);
                    if let Some(net) = &self.net {
                        net.send_ctrl(ClientMsg::FetchHistory {
                            channel_id: cid,
                            before_id: None,
                            limit: 100,
                        });
                    }
                }
                if self.auto_join_voice {
                    if let Some(vc) = self.channels.iter().find(|c| c.kind == ChannelKind::Voice) {
                        let vcid = vc.id;
                        tracing::info!("AUTO-JOIN voice channel #{vcid}");
                        self.join_voice_channel(vcid);
                        self.active_tab = AppTab::Stage;
                    }
                }
                if self.auto_stream && !self.auto_stream_started {
                    self.auto_stream_started = true;
                    self.capture_mode_window = false;
                    self.selected_monitor_idx = 0;
                    tracing::info!("AUTO-STREAM starting on Monitor(0)");
                    self.toggle_streaming();
                }
                if self.wait_for_video_screenshot.is_some() {
                    self.active_tab = AppTab::Stage;
                }
            }
            ServerMsg::ServerUpdated {
                server_name,
                server_icon_b64,
            } => {
                self.server_name = server_name.clone();
                self.server_icon_b64 = server_icon_b64.clone();
                if let Some(srv) = self
                    .saved_servers
                    .iter_mut()
                    .find(|s| s.id == self.active_server_id)
                {
                    srv.name = server_name;
                    srv.icon_b64 = server_icon_b64;
                }
                self.save_prefs();
            }
            ServerMsg::Error { message } => self.push_toast(format!("Server error: {message}")),
            ServerMsg::ChannelCreated(ch) => self.channels.push(ch),
            ServerMsg::UserJoined(u) => {
                if let (Some(my_id), Some(rc)) = (self.my_user_id, &self.room_cipher) {
                    if let Ok(env) = rc.wrap_for_peer(&self.identity_keys, my_id, u.id, &u.pubkey) {
                        if let Some(net) = &self.net {
                            net.send_ctrl(ClientMsg::SendKeyEnvelope(env));
                        }
                    }
                }
                let joined_id = u.id;
                let joined_name = u.name.clone();
                self.users.push(u);
                self.hydrate_peer_rx_prefs(joined_id, &joined_name);
                // If we are currently streaming in Auto mode using AV1/HEVC and the newcomer
                // doesn't have a decoder for it, seamlessly drop to universal H.264!
                if self.is_streaming
                    && self.video_sender.codec == killa_protocol::VideoCodec::Auto
                {
                    let active = self.media.active_stream_codec();
                    let next = self.choose_compatible_auto_codec();
                    if active != next
                        && matches!(
                            active,
                            killa_protocol::VideoCodec::Av1 | killa_protocol::VideoCodec::Hevc
                        )
                    {
                        tracing::info!(
                            "Auto-switching live stream {:?} -> {:?} for newcomer '{}'",
                            active,
                            next,
                            joined_name
                        );
                        self.toggle_streaming();
                        self.toggle_streaming();
                        self.push_toast(format!(
                            "Switched stream to {} so {joined_name} can watch!",
                            next.short_name()
                        ));
                    }
                }
            }
            ServerMsg::UserLeft { user_id } => {
                self.users.retain(|u| u.id != user_id);
                self.media.clear_peer(user_id);
                self.video_textures.remove(&user_id);
                self.pip_streams.retain(|&id| id != user_id);
            }
            ServerMsg::UserUpdated(u) => {
                let in_same_voice = self.my_voice_channel.is_some()
                    && u.voice_channel == self.my_voice_channel;
                if Some(u.id) != self.my_user_id {
                    if u.streaming.is_none() || !in_same_voice {
                        self.media.clear_peer(u.id);
                        self.video_textures.remove(&u.id);
                        self.pip_streams.retain(|&id| id != u.id);
                        if self.focused_stream == Some(u.id) {
                            self.focused_stream = None;
                        }
                    } else if !self.video_textures.contains_key(&u.id) {
                        if let Some(net) = &self.net {
                            net.send_ctrl(ClientMsg::RequestKeyframe {
                                target_user_id: u.id,
                                low_layer: false,
                            });
                        }
                    }
                }
                if let Some(existing) = self.users.iter_mut().find(|x| x.id == u.id) {
                    *existing = u;
                } else {
                    let joined_id = u.id;
                let joined_name = u.name.clone();
                self.users.push(u);
                self.hydrate_peer_rx_prefs(joined_id, &joined_name);
                // If we are currently streaming in Auto mode using AV1/HEVC and the newcomer
                // doesn't have a decoder for it, seamlessly drop to universal H.264!
                if self.is_streaming
                    && self.video_sender.codec == killa_protocol::VideoCodec::Auto
                {
                    let active = self.media.active_stream_codec();
                    let next = self.choose_compatible_auto_codec();
                    if active != next
                        && matches!(
                            active,
                            killa_protocol::VideoCodec::Av1 | killa_protocol::VideoCodec::Hevc
                        )
                    {
                        tracing::info!(
                            "Auto-switching live stream {:?} -> {:?} for newcomer '{}'",
                            active,
                            next,
                            joined_name
                        );
                        self.toggle_streaming();
                        self.toggle_streaming();
                        self.push_toast(format!(
                            "Switched stream to {} so {joined_name} can watch!",
                            next.short_name()
                        ));
                    }
                }
                }
            }
            ServerMsg::History {
                channel_id,
                messages,
            } => {
                self.messages_by_channel.insert(channel_id, messages);
            }
            ServerMsg::MessageCreated(m) => {
                self.messages_by_channel
                    .entry(m.channel_id)
                    .or_default()
                    .push(m);
            }
            ServerMsg::MessageEdited {
                message_id,
                channel_id,
                content,
                encrypted,
            } => {
                if let Some(list) = self.messages_by_channel.get_mut(&channel_id) {
                    if let Some(m) = list.iter_mut().find(|x| x.id == message_id) {
                        m.content = content;
                        m.encrypted = encrypted;
                        m.edited = true;
                    }
                }
            }
            ServerMsg::MessageDeleted {
                message_id,
                channel_id,
            } => {
                if let Some(list) = self.messages_by_channel.get_mut(&channel_id) {
                    list.retain(|x| x.id != message_id);
                }
            }
            ServerMsg::ReactionsUpdated {
                message_id,
                channel_id,
                reactions,
            } => {
                if let Some(list) = self.messages_by_channel.get_mut(&channel_id) {
                    if let Some(m) = list.iter_mut().find(|x| x.id == message_id) {
                        m.reactions = reactions;
                    }
                }
            }
            ServerMsg::SearchResults { messages, .. } => {
                self.search_results = messages;
            }
            ServerMsg::KeyframeRequested { .. } => {
                self.media.request_keyframe_send();
            }
            ServerMsg::KeyEnvelope(env) => {
                if let Ok(unwrapped) = RoomCipher::unwrap_from_peer(&self.identity_keys, &env) {
                    self.room_cipher = Some(unwrapped);
                    self.sync_media_runtime();
                }
            }
            ServerMsg::SoundboardAdded(clip) => self.soundboard_clips.push(clip),
            ServerMsg::SoundboardPlayed {
                clip_id, by_name, ..
            } => {
                if self.effective_presence != PresenceStatus::DoNotDisturb {
                    self.media.play_builtin_sfx(&clip_id);
                    self.push_toast(format!("🔊 {by_name} played SFX"));
                }
            }
            ServerMsg::Pong { .. } => {}
            ServerMsg::Stats(s) => self.server_stats = s,
            ServerMsg::OfflineMembersUpdated(list) => self.offline_members = list,
            ServerMsg::IncomingCall {
                call_id,
                from_user_id,
                from_name,
            } => {
                self.incoming_call = Some(IncomingCallState {
                    call_id,
                    from_user_id,
                    from_name: from_name.clone(),
                    last_ring_at: Instant::now(),
                });
                if self.effective_presence != PresenceStatus::DoNotDisturb {
                    self.media.play_builtin_sfx("builtin:ring");
                }
                self.push_toast(format!("Incoming private call from {from_name}"));
            }
            ServerMsg::CallRinging {
                call_id,
                target_user_id,
                target_name,
            } => {
                self.outgoing_call = Some(OutgoingCallState {
                    call_id,
                    target_user_id,
                    target_name: target_name.clone(),
                    started_at: Instant::now(),
                });
                self.push_toast(format!("Calling {target_name}..."));
            }
            ServerMsg::CallConnected {
                call_id,
                channel_id,
                peer_user_id,
                peer_name,
            } => {
                self.incoming_call = None;
                self.outgoing_call = None;
                if self.is_streaming && self.my_voice_channel != Some(channel_id) {
                    self.media.stop_streaming();
                    self.is_streaming = false;
                }
                self.media.clear_all_remote_streams(self.my_user_id);
                let my_id = self.my_user_id;
                self.video_textures.retain(|&uid, _| Some(uid) == my_id);
                self.focused_stream = None;
                self.pip_streams.clear();
                self.my_voice_channel = Some(channel_id);
                self.active_private_call = Some(ActivePrivateCall {
                    call_id,
                    channel_id,
                    peer_user_id,
                    peer_name: peer_name.clone(),
                    connected_at: Instant::now(),
                });
                self.active_tab = AppTab::Stage;
                self.sync_media_runtime();
                self.push_voice_state();
                self.media.play_builtin_sfx("builtin:join");
                self.push_toast(format!("Private call connected with {peer_name}"));
            }
            ServerMsg::CallEnded { call_id, reason } => {
                let mut was_active = false;
                if self.incoming_call.as_ref().is_some_and(|c| c.call_id == call_id || call_id == 0) {
                    self.incoming_call = None;
                }
                if self.outgoing_call.as_ref().is_some_and(|c| c.call_id == call_id || call_id == 0) {
                    self.outgoing_call = None;
                }
                if let Some(active) = self.active_private_call.as_ref() {
                    if active.call_id == call_id || call_id == 0 {
                        let priv_ch = active.channel_id;
                        self.active_private_call = None;
                        was_active = true;
                        if self.my_voice_channel == Some(priv_ch) {
                            if self.is_streaming {
                                self.media.stop_streaming();
                                self.is_streaming = false;
                                if let Some(net) = &self.net {
                                    net.send_ctrl(ClientMsg::StopStream);
                                }
                                if self.replay_clips_enabled {
                                    self.sync_replay_recorder();
                                }
                            }
                            self.my_voice_channel = None;
                            self.media.clear_all_remote_streams(None);
                            self.video_textures.clear();
                            self.focused_stream = None;
                            self.pip_streams.clear();
                            self.sync_media_runtime();
                        }
                    }
                }
                if was_active {
                    self.media.play_builtin_sfx("builtin:leave");
                }
                if !reason.trim().is_empty() {
                    self.push_toast(reason);
                }
            }
            ServerMsg::PeerEndpointsUpdated(_)
            | ServerMsg::PunchNow { .. }
            | ServerMsg::RelayTreeUpdated(_)
            | ServerMsg::SubscriptionMirrored { .. } => {}
        }
    }
}

impl eframe::App for KillaApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_network_and_media();

        // Keep rendering fluidly at high refresh rate while streaming/in voice, calm idle otherwise.
        if self.is_streaming || !self.media.latest_frames.read().is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(8));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        // Push-to-talk key check (V key while held).
        if self.audio_sender.push_to_talk {
            let ptt = ctx.input(|i| i.key_down(egui::Key::V));
            self.media.set_ptt_active(ptt);
        }

        if !self.connected {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(self.palette().bg))
                .show(ui, |ui| {
                    crate::ui::connect::show(self, ui);
                });
        } else {
            let pal = self.palette();
            egui::Panel::left("killa_nav_rail")
                .exact_size(60.0)
                .resizable(false)
                .frame(
                    egui::Frame::new()
                        .fill(pal.rail)
                        .stroke(Stroke::new(1.0, pal.border))
                        .inner_margin(egui::Margin::ZERO),
                )
                .show(ui, |ui| {
                    crate::ui::sidebar::show_nav_rail(self, ui);
                });

            let sb_w = self.ui_custom.sidebar_width.clamp(220.0, 300.0);
            egui::Panel::left("killa_sidebar")
                .exact_size(sb_w)
                .resizable(false)
                .frame(
                    egui::Frame::new()
                        .fill(pal.panel)
                        .stroke(Stroke::new(1.0, pal.border))
                        .inner_margin(egui::Margin::ZERO),
                )
                .show(ui, |ui| {
                    crate::ui::sidebar::show(self, ui);
                });

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(pal.bg)
                        .inner_margin(egui::Margin::same(14)),
                )
                .show(ui, |ui| {
                    // Auto-update banner if a newer GitHub Release exists or check failed.
                    let pal = self.palette();
                    let update_repo = self.effective_update_repo();
                    if let Some(rel) = draw_update_banner(ui, &self.updater, &update_repo, &pal) {
                        self.install_update_and_restart(rel);
                    }

                    match self.active_tab {
                        AppTab::Stage => crate::ui::stage::show(self, ui, &ctx),
                        AppTab::Chat => crate::ui::chat::show(self, ui),
                        AppTab::Soundboard => crate::ui::soundboard::show(self, ui),
                        AppTab::Settings => crate::ui::settings::show(self, ui),
                    }
                });

            crate::ui::telemetry::show_overlay(self, &ctx);
            crate::ui::stage::render_pip_viewports(self, &ctx);
        }

        // Interactive Crop & Zoom modal for Profile Pictures & Server Icons!
        if self.crop_modal.is_some() {
            let pal = self.palette();
            let mut action_apply = false;
            let mut action_cancel = false;
            let title = self
                .crop_modal
                .as_ref()
                .map(|c| c.target.title())
                .unwrap_or("Crop Picture");

            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .fade_in(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_width(370.0)
                .frame(
                    egui::Frame::new()
                        .fill(pal.panel)
                        .stroke(Stroke::new(1.2, pal.border_strong))
                        .corner_radius(CornerRadius::same(16))
                        .shadow(card_shadow(&pal))
                        .inner_margin(egui::Margin::same(18)),
                )
                .show(&ctx, |ui| {
                    if let Some(crop) = self.crop_modal.as_mut() {
                        let is_sq = crop.target.is_server_icon();
                        let src_w = crop.image.width().max(1);
                        let src_h = crop.image.height().max(1);

                        // Lazily upload preview texture(s) to GPU once (animates live for GIFs!).
                        if !crop.gif_frames.is_empty() {
                            if crop.gif_preview_texs.is_empty() {
                                let mut total = 0u64;
                                for (idx, (rgba, delay_ms)) in crop.gif_frames.iter().enumerate() {
                                    let ci = egui::ColorImage::from_rgba_unmultiplied(
                                        [rgba.width() as usize, rgba.height() as usize],
                                        rgba.as_raw(),
                                    );
                                    let tex = ctx.load_texture(
                                        format!("killa_crop_gif_prev_{idx}"),
                                        ci,
                                        egui::TextureOptions::LINEAR,
                                    );
                                    let d = (*delay_ms as u64).clamp(25, 2000);
                                    total += d;
                                    crop.gif_preview_texs.push((tex, d));
                                }
                                crop.gif_total_ms = total.max(50);
                            }
                        } else if crop.preview_tex.is_none() {
                            let rgba = crop.image.to_rgba8();
                            let color_img = egui::ColorImage::from_rgba_unmultiplied(
                                [src_w as usize, src_h as usize],
                                rgba.as_raw(),
                            );
                            crop.preview_tex = Some(ctx.load_texture(
                                "killa_crop_preview_src",
                                color_img,
                                egui::TextureOptions::LINEAR,
                            ));
                        }

                        let hint = if !crop.gif_frames.is_empty() {
                            format!(
                                "Animated GIF ({} frames) · Drag to reposition · Scroll or slider to zoom",
                                crop.gif_frames.len()
                            )
                        } else {
                            "Drag to reposition · Scroll wheel or slider to zoom".to_string()
                        };
                        ui.label(RichText::new(hint).size(11.5).color(pal.text_dim));
                        ui.add_space(10.0);

                        // Interactive 296×296 crop canvas
                        let canvas_side = 296.0f32;
                        ui.vertical_centered(|ui| {
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::Vec2::splat(canvas_side),
                                egui::Sense::click_and_drag(),
                            );

                            // Scroll wheel zoom when pointer hovers canvas
                            if resp.hovered() {
                                let scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
                                if scroll_y.abs() > 0.1 {
                                    crop.zoom = (crop.zoom + scroll_y * 0.004).clamp(1.0, 4.0);
                                }
                            }

                            let (_, _, cur_crop_side, _, _) = crate::theme::compute_crop_square(
                                src_w,
                                src_h,
                                crop.zoom,
                                crop.offset_x,
                                crop.offset_y,
                            );

                            // Dragging moves image directly in exact source-pixel ratio
                            if resp.dragged() {
                                let delta = resp.drag_delta();
                                let px_per_pt = cur_crop_side / canvas_side;
                                crop.offset_x += delta.x * px_per_pt;
                                crop.offset_y += delta.y * px_per_pt;
                            }

                            let (x0, y0, crop_side, clamped_ox, clamped_oy) =
                                crate::theme::compute_crop_square(
                                    src_w,
                                    src_h,
                                    crop.zoom,
                                    crop.offset_x,
                                    crop.offset_y,
                                );
                            crop.offset_x = clamped_ox;
                            crop.offset_y = clamped_oy;

                            let uv = egui::Rect::from_min_max(
                                egui::Pos2::new(x0 / src_w as f32, y0 / src_h as f32),
                                egui::Pos2::new(
                                    (x0 + crop_side) / src_w as f32,
                                    (y0 + crop_side) / src_h as f32,
                                ),
                            );

                            let p = ui.painter();
                            p.rect_filled(rect, CornerRadius::same(12), pal.bg);
                            if !crop.gif_preview_texs.is_empty() && crop.gif_total_ms > 0 {
                                let now_ms = (ctx.input(|i| i.time) * 1000.0) as u64;
                                let mut t = now_ms % crop.gif_total_ms;
                                let mut active_id = crop.gif_preview_texs[0].0.id();
                                for (tex, d) in &crop.gif_preview_texs {
                                    if t < *d {
                                        active_id = tex.id();
                                        ctx.request_repaint_after(
                                            std::time::Duration::from_millis((*d - t).clamp(25, 160)),
                                        );
                                        break;
                                    }
                                    t -= *d;
                                }
                                p.image(active_id, rect, uv, egui::Color32::WHITE);
                            } else if let Some(tex) = &crop.preview_tex {
                                p.image(tex.id(), rect, uv, egui::Color32::WHITE);
                            }

                            // Smooth anti-aliased dark vignette outside the circle or squircle
                            let mask_id = crate::theme::resolve_crop_vignette_mask(&ctx, is_sq);
                            p.image(
                                mask_id,
                                rect,
                                egui::Rect::from_min_max(
                                    egui::Pos2::ZERO,
                                    egui::Pos2::new(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );

                            // Subtle rule-of-thirds guides while dragging
                            if resp.dragged() {
                                let guide_col = egui::Color32::from_white_alpha(75);
                                for frac in [1.0 / 3.0, 2.0 / 3.0] {
                                    let gx = rect.left() + rect.width() * frac;
                                    let gy = rect.top() + rect.height() * frac;
                                    p.line_segment(
                                        [
                                            egui::Pos2::new(gx, rect.top() + 8.0),
                                            egui::Pos2::new(gx, rect.bottom() - 8.0),
                                        ],
                                        Stroke::new(1.0, guide_col),
                                    );
                                    p.line_segment(
                                        [
                                            egui::Pos2::new(rect.left() + 8.0, gy),
                                            egui::Pos2::new(rect.right() - 8.0, gy),
                                        ],
                                        Stroke::new(1.0, guide_col),
                                    );
                                }
                            }

                            // Crisp accent guide outline matching exact final cutout
                            let inset_rect = rect.shrink(6.0);
                            if is_sq {
                                p.rect_stroke(
                                    inset_rect,
                                    CornerRadius::same(58),
                                    Stroke::new(2.0, pal.accent),
                                    egui::StrokeKind::Inside,
                                );
                            } else {
                                p.circle_stroke(
                                    rect.center(),
                                    canvas_side * 0.5 - 6.0,
                                    Stroke::new(2.0, pal.accent),
                                );
                            }
                        });

                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Zoom").size(12.0).color(pal.text_dim));
                            ui.add(
                                egui::Slider::new(&mut crop.zoom, 1.0..=4.0)
                                    .suffix("x")
                                    .fixed_decimals(2),
                            );
                            if ui.small_button("Reset").clicked() {
                                crop.zoom = 1.0;
                                crop.offset_x = 0.0;
                                crop.offset_y = 0.0;
                            }
                        });

                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            let apply_btn = egui::Button::new(
                                RichText::new("✓ Apply & Save")
                                    .strong()
                                    .size(12.5)
                                    .color(if pal.is_light {
                                        egui::Color32::WHITE
                                    } else {
                                        pal.bg
                                    }),
                            )
                            .fill(pal.accent)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(egui::Vec2::new(150.0, 34.0));
                            if ui.add(apply_btn).clicked() {
                                action_apply = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("Cancel").size(12.0))
                                        .fill(pal.card)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(egui::Vec2::new(90.0, 34.0)),
                                )
                                .clicked()
                            {
                                action_cancel = true;
                            }
                        });
                    }
                });

            if action_cancel {
                self.crop_modal = None;
            } else if action_apply {
                if let Some(crop) = self.crop_modal.take() {
                    let res = if crop.gif_frames.len() > 1 {
                        crate::theme::encode_cropped_gif_to_avatar_b64(
                            &crop.gif_frames,
                            crop.zoom,
                            crop.offset_x,
                            crop.offset_y,
                        )
                    } else {
                        crate::theme::encode_cropped_image_to_avatar_b64(
                            &crop.image,
                            crop.zoom,
                            crop.offset_x,
                            crop.offset_y,
                        )
                    };
                    match res {
                        Ok(b64) => self.apply_cropped_image(crop.target, b64),
                        Err(e) => self.push_toast(format!("Crop failed: {e}")),
                    }
                }
            }
        }

        // Add / Host Server modal (multi-server switching while logged in!)
        if self.show_server_modal {
            let pal = self.palette();
            egui::Window::new("Servers — Join or Host Your Own")
                .collapsible(false)
                .resizable(false)
                .default_width(460.0)
                .max_width(460.0)
                .frame(
                    egui::Frame::new()
                        .fill(pal.panel)
                        .stroke(Stroke::new(1.0, pal.border_strong))
                        .corner_radius(CornerRadius::same(14))
                        .shadow(card_shadow(&pal))
                        .inner_margin(egui::Margin::same(18)),
                )
                .show(&ctx, |ui| {
                    segmented_pill_frame(&pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for (tab, lbl) in [
                                (ServerModalTab::JoinInvite, "Join by Invite"),
                                (ServerModalTab::HostOwn, "Host My Own"),
                                (ServerModalTab::VpsGuide, "VPS Self-Host"),
                            ] {
                                if segmented_button(ui, lbl, self.server_modal_tab == tab, &pal)
                                    .clicked()
                                {
                                    self.server_modal_tab = tab;
                                }
                            }
                        });
                    });
                    ui.add_space(12.0);

                    match self.server_modal_tab {
                        ServerModalTab::JoinInvite => {
                            ui.label(
                                RichText::new("Paste any friend's killa:// invite link — you'll join using your exact same logged-in account.")
                                    .size(11.5)
                                    .color(pal.text_dim),
                            );
                            ui.add_space(8.0);
                            ui.label(RichText::new("SERVER LABEL (OPTIONAL)").size(10.0).strong().color(pal.text_dim));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.join_server_name_draft)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("e.g. Alex's Server"),
                            );
                            ui.add_space(8.0);
                            ui.label(RichText::new("INVITE LINK").size(10.0).strong().color(pal.text_dim));
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.join_server_invite_draft)
                                        .desired_width(340.0)
                                        .hint_text("killa://host:port/token#pin"),
                                );
                                if ui.button("Paste").clicked() {
                                    if let Ok(mut cb) = arboard::Clipboard::new() {
                                        if let Ok(t) = cb.get_text() {
                                            self.join_server_invite_draft = t.trim().to_string();
                                        }
                                    }
                                }
                            });
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Join & Switch Server")
                                                .strong()
                                                .color(if pal.is_light {
                                                    egui::Color32::WHITE
                                                } else {
                                                    pal.bg
                                                }),
                                        )
                                        .fill(pal.accent)
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    let n = self.join_server_name_draft.clone();
                                    let u = self.join_server_invite_draft.clone();
                                    self.add_and_join_server(n, u);
                                }
                                if ui.button("Cancel").clicked() {
                                    self.show_server_modal = false;
                                }
                            });
                        }
                        ServerModalTab::HostOwn => {
                            ui.label(
                                RichText::new("Spin up your own dedicated Killa Kiwi server right on this PC on any UDP port (e.g. 7778) so it runs alongside HQ (:7777)!")
                                    .size(11.5)
                                    .color(pal.text_dim),
                            );
                            ui.add_space(8.0);
                            ui.label(RichText::new("SERVER NAME").size(10.0).strong().color(pal.text_dim));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.host_server_name_draft)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("My Killa Squad"),
                            );
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(RichText::new("UDP PORT").size(10.0).strong().color(pal.text_dim));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.host_server_port_draft)
                                            .desired_width(110.0)
                                            .hint_text("7778"),
                                    );
                                });
                                ui.add_space(8.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new("PUBLIC / LAN IP OR DOMAIN").size(10.0).strong().color(pal.text_dim));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.host_server_public_host_draft)
                                            .desired_width(280.0)
                                            .hint_text("127.0.0.1 or your IP"),
                                    );
                                });
                            });
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                let (ic_rect, _) = ui.allocate_exact_size(egui::Vec2::splat(38.0), egui::Sense::hover());
                                crate::theme::draw_server_icon_into(
                                    ui.painter(),
                                    ui.ctx(),
                                    ic_rect,
                                    self.host_server_icon_draft.as_deref(),
                                    "SV",
                                    pal.card,
                                    pal.text_dim,
                                    10,
                                );
                                ui.painter().rect_stroke(
                                    ic_rect,
                                    CornerRadius::same(10),
                                    Stroke::new(1.0, pal.border),
                                    egui::StrokeKind::Inside,
                                );
                                if ui.button("📷 Choose Server Picture").clicked() {
                                    if let Some(path) = rfd::FileDialog::new()
                                        .set_title("Choose Server Profile Picture")
                                        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
                                        .pick_file()
                                    {
                                        self.open_crop_modal_from_path(CropTarget::HostServerDraft, &path);
                                    }
                                }
                                if self.host_server_icon_draft.is_some() && ui.small_button("✕").clicked() {
                                    self.host_server_icon_draft = None;
                                }
                            });
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Create, Launch & Copy Invite")
                                                .strong()
                                                .color(if pal.is_light {
                                                    egui::Color32::WHITE
                                                } else {
                                                    pal.bg
                                                }),
                                        )
                                        .fill(pal.accent)
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    self.create_and_host_own_server();
                                }
                                if ui.button("Cancel").clicked() {
                                    self.show_server_modal = false;
                                }
                            });
                        }
                        ServerModalTab::VpsGuide => {
                            ui.label(
                                RichText::new("Run a 24/7 Killa Kiwi server on any Linux VPS (Oracle Cloud Free Tier, Hetzner, etc.) on any UDP port:")
                                    .size(11.5)
                                    .color(pal.text_dim),
                            );
                            ui.add_space(8.0);
                            let cmd = "curl -fsSL -o killa-server https://github.com/Matei2010/killa-kiwi/releases/latest/download/killa-server-linux-x86_64 && chmod +x killa-server && ./killa-server --bind 0.0.0.0:7778 --public-host YOUR_IP --name \"My Server\" --allow-federated";
                            egui::Frame::new()
                                .fill(pal.bg)
                                .stroke(Stroke::new(1.0, pal.border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(egui::Margin::same(10))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(cmd).monospace().size(10.5).color(pal.accent));
                                });
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if ui.button("Copy VPS Command").clicked() {
                                    if let Ok(mut cb) = arboard::Clipboard::new() {
                                        let _ = cb.set_text(cmd.to_string());
                                    }
                                    self.push_toast("Copied VPS self-host command!");
                                }
                                if ui.button("Close").clicked() {
                                    self.show_server_modal = false;
                                }
                            });
                        }
                    }
                });
        }

        // Create channel modal
        if self.show_new_channel_modal {
            let pal = self.palette();
            egui::Window::new("Create Channel")
                .collapsible(false)
                .resizable(false)
                .frame(
                    egui::Frame::new()
                        .fill(pal.panel)
                        .stroke(Stroke::new(1.0, pal.border_strong))
                        .corner_radius(CornerRadius::same(14))
                        .shadow(card_shadow(&pal))
                        .inner_margin(egui::Margin::same(16)),
                )
                .show(&ctx, |ui| {
                    segmented_pill_frame(&pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if segmented_button(
                                ui,
                                "# Text",
                                self.new_channel_kind == ChannelKind::Text,
                                &pal,
                            )
                            .clicked()
                            {
                                self.new_channel_kind = ChannelKind::Text;
                            }
                            if segmented_button(
                                ui,
                                "Voice",
                                self.new_channel_kind == ChannelKind::Voice,
                                &pal,
                            )
                            .clicked()
                            {
                                self.new_channel_kind = ChannelKind::Voice;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.text_edit_singleline(&mut self.new_channel_name);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let create_btn = egui::Button::new(
                            RichText::new("Create").strong().color(if pal.is_light {
                                egui::Color32::WHITE
                            } else {
                                pal.bg
                            }),
                        )
                        .fill(pal.accent)
                        .corner_radius(CornerRadius::same(8));
                        if ui.add(create_btn).clicked() && !self.new_channel_name.trim().is_empty() {
                            if let Some(net) = &self.net {
                                net.send_ctrl(ClientMsg::CreateChannel {
                                    name: self.new_channel_name.trim().to_string(),
                                    kind: self.new_channel_kind,
                                    topic: String::new(),
                                });
                            }
                            self.new_channel_name.clear();
                            self.show_new_channel_modal = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.show_new_channel_modal = false;
                        }
                    });
                });
        }

        // Floating Incoming Private Call overlay (top-center, always visible on any tab)
        if let Some(inc) = self.incoming_call.clone() {
            let pal = self.palette();
            let caller_info = self.users.iter().find(|u| u.id == inc.from_user_id).cloned();
            let (accent, avatar_b64, cosmetic) = caller_info
                .map(|u| (u.accent_color, u.avatar_b64, u.avatar_cosmetic))
                .unwrap_or(([148, 200, 62], None, AvatarCosmetic::None));
            let mut accept_clicked = false;
            let mut decline_clicked = false;

            egui::Area::new(egui::Id::unique("killa_incoming_call_card"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_TOP, egui::Vec2::new(0.0, 18.0))
                .show(&ctx, |ui| {
                    egui::Frame::new()
                        .fill(pal.panel)
                        .stroke(Stroke::new(1.5, pal.accent))
                        .corner_radius(CornerRadius::same(14))
                        .shadow(card_shadow(&pal))
                        .inner_margin(egui::Margin::symmetric(18, 14))
                        .show(ui, |ui| {
                            ui.set_min_width(340.0);
                            ui.horizontal(|ui| {
                                crate::theme::draw_avatar_styled(
                                    ui,
                                    &inc.from_name,
                                    accent,
                                    avatar_b64.as_deref(),
                                    cosmetic,
                                    20.0,
                                    true,
                                    Some(PresenceStatus::Online),
                                    pal.panel,
                                    &pal,
                                );
                                ui.add_space(6.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(
                                        RichText::new("Incoming Private Call")
                                            .size(10.5)
                                            .strong()
                                            .color(pal.accent),
                                    );
                                    ui.label(
                                        RichText::new(&inc.from_name)
                                            .size(15.0)
                                            .strong()
                                            .color(pal.text),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let dec_btn = egui::Button::new(
                                            RichText::new("Decline")
                                                .size(12.0)
                                                .strong()
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(pal.crimson)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(egui::Vec2::new(72.0, 32.0));
                                        if ui.add(dec_btn).clicked() {
                                            decline_clicked = true;
                                        }
                                        let acc_btn = egui::Button::new(
                                            RichText::new("Accept")
                                                .size(12.0)
                                                .strong()
                                                .color(if pal.is_light {
                                                    egui::Color32::WHITE
                                                } else {
                                                    pal.bg
                                                }),
                                        )
                                        .fill(pal.accent)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(egui::Vec2::new(72.0, 32.0));
                                        if ui.add(acc_btn).clicked() {
                                            accept_clicked = true;
                                        }
                                    },
                                );
                            });
                        });
                });

            if accept_clicked {
                self.accept_incoming_call();
            } else if decline_clicked {
                self.decline_incoming_call();
            }
        }

        // Toast notifications (bottom right)
        if !self.toasts.is_empty() {
            let pal = self.palette();
            egui::Area::new(egui::Id::unique("killa_toasts"))
                .anchor(egui::Align2::RIGHT_BOTTOM, egui::Vec2::new(-18.0, -18.0))
                .show(&ctx, |ui| {
                    for (txt, _) in &self.toasts {
                        let resp = egui::Frame::new()
                            .fill(pal.card)
                            .stroke(Stroke::new(1.0, pal.border_strong))
                            .corner_radius(CornerRadius::same(10))
                            .shadow(card_shadow(&pal))
                            .inner_margin(egui::Margin::symmetric(14, 9))
                            .show(ui, |ui| {
                                ui.label(RichText::new(txt).size(12.0).color(pal.text));
                            });
                        let r = resp.response.rect;
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(
                                egui::Pos2::new(r.left(), r.top() + 6.0),
                                egui::Vec2::new(3.5, (r.height() - 12.0).max(8.0)),
                            ),
                            CornerRadius::same(255),
                            pal.accent,
                        );
                        ui.add_space(6.0);
                    }
                });
        }

        // Automated screenshot capture mode
        if let Some(out_path) = self.screenshot_path.clone() {
            ctx.request_repaint();
            match self.screenshot_stage {
                0 => {
                    if self.screenshot_wait_frames == 0 {
                        self.screenshot_stage = 1;
                        self.screenshot_wait_frames = 60;
                        let done = self.screenshot_done.clone();
                        ctx.request_screenshot(move |img| {
                            if let Some(parent) = out_path.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            let pixels = img.pixels();
                            let mut rgba = Vec::with_capacity(pixels.len() * 4);
                            for px in pixels {
                                rgba.extend_from_slice(&px.to_srgba_unmultiplied());
                            }
                            let sz = img.resolution();
                            let _ = image::save_buffer(
                                &out_path,
                                &rgba,
                                sz[0] as u32,
                                sz[1] as u32,
                                image::ColorType::Rgba8,
                            );
                            done.store(true, Ordering::Release);
                        });
                    } else {
                        self.screenshot_wait_frames -= 1;
                    }
                }
                1 => {
                    if self.screenshot_done.load(Ordering::Acquire)
                        || self.screenshot_wait_frames == 0
                    {
                        self.screenshot_stage = 2;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        self.screenshot_wait_frames -= 1;
                    }
                }
                _ => {}
            }
        }

        // Automated wait-for-video screenshot capture mode (live 2-instance viewer verification!)
        if let Some(out_path) = self.wait_for_video_screenshot.clone() {
            ctx.request_repaint();
            let my_id = self.my_user_id.unwrap_or(0);
            let remote_ready = self
                .video_textures
                .iter()
                .find(|(&uid, &(seq, _))| uid != my_id && seq >= 5)
                .map(|(&uid, &(seq, _))| (uid, seq));
            let timed_out = self.launch_instant.elapsed().as_secs() >= 15;
            match self.screenshot_stage {
                0 => {
                    if remote_ready.is_some() || timed_out {
                        tracing::info!(
                            "WAIT_FOR_VIDEO trigger: remote_ready={remote_ready:?} timed_out={timed_out} debug={:?}",
                            *self.media.peer_video_debug.read()
                        );
                        self.screenshot_stage = 1;
                        self.screenshot_wait_frames = 60;
                        let done = self.screenshot_done.clone();
                        ctx.request_screenshot(move |img| {
                            if let Some(parent) = out_path.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            let pixels = img.pixels();
                            let mut rgba = Vec::with_capacity(pixels.len() * 4);
                            for px in pixels {
                                rgba.extend_from_slice(&px.to_srgba_unmultiplied());
                            }
                            let sz = img.resolution();
                            let _ = image::save_buffer(
                                &out_path,
                                &rgba,
                                sz[0] as u32,
                                sz[1] as u32,
                                image::ColorType::Rgba8,
                            );
                            done.store(true, Ordering::Release);
                        });
                    }
                }
                1 => {
                    if self.screenshot_done.load(Ordering::Acquire)
                        || self.screenshot_wait_frames == 0
                    {
                        self.screenshot_stage = 2;
                        tracing::info!("WAIT_FOR_VIDEO screenshot saved; closing cleanly");
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        self.screenshot_wait_frames -= 1;
                    }
                }
                _ => {}
            }
        }

        // Automated timed exit (for headless live test streamer/viewer instances).
        if let Some(secs) = self.exit_after_secs {
            if self.launch_instant.elapsed().as_secs() >= secs {
                tracing::info!("EXIT_AFTER_SECS ({secs}s) reached; shutting down cleanly");
                self.disconnect();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }

        // Smoke-test mode exits cleanly after rendering initial frames on wgpu.
        if let Some(rem) = self.smoke_frames_remaining.as_mut() {
            if *rem == 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                *rem -= 1;
                ctx.request_repaint();
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_prefs();
    }
}

impl Drop for KillaApp {
    fn drop(&mut self) {
        self.save_prefs();
    }
}

#[cfg(test)]
mod prefs_tests {
    use super::*;
    use killa_protocol::{DenoiseMode, VideoCodec};

    #[test]
    fn legacy_partial_prefs_json_deserializes_without_resetting() {
        // Simulate an old v0.8 / v0.10 prefs.json missing new audio/video/replay/peer fields.
        let legacy = r#"{
            "username": "Matei",
            "invite_input": "killa://92.5.113.142:7777/token#pin",
            "theme": "MidnightCyan",
            "master_output_volume": 3.5,
            "auth_email": "matei@example.com",
            "auth_session_token": "tok_123"
        }"#;
        let parsed: ClientPrefs = serde_json::from_str(legacy).expect("legacy prefs must parse");
        assert_eq!(parsed.username, "Matei");
        assert_eq!(parsed.theme, ThemePreset::MidnightCyan);
        assert!((parsed.master_output_volume - 3.5).abs() < 0.001);
        assert_eq!(parsed.auth_session_token, "tok_123");
        // New fields smoothly fall back to sensible defaults!
        assert!(!parsed.replay_clips_enabled);
        assert_eq!(parsed.clip_length_secs, 30);
        assert!(parsed.e2ee_enabled);
        assert_eq!(parsed.audio_sender.bitrate_kbps, 128);
        assert_eq!(parsed.video_sender.fps, 120);
    }

    #[test]
    fn full_prefs_atomic_roundtrip_and_backup_recovery() {
        let dir = std::env::temp_dir().join(format!(
            "killa_prefs_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let path = dir.join("prefs.json");

        let mut prefs = ClientPrefs::default();
        prefs.username = "KiwiPro".into();
        prefs.theme = ThemePreset::KillaEnergy;
        prefs.audio_sender.bitrate_kbps = 384;
        prefs.audio_sender.denoise = DenoiseMode::KillaUltra;
        prefs.audio_sender.noise_gate_db = -42.0;
        prefs.video_sender.codec = VideoCodec::Hevc;
        prefs.video_sender.width = 2560;
        prefs.video_sender.height = 1440;
        prefs.video_sender.fps = 144;
        prefs.video_sender.bitrate_kbps = 18_000;
        prefs.selected_input_dev = Some("HyperX QuadCast".into());
        prefs.selected_output_dev = Some("DT 990 Pro".into());
        prefs.capture_mode_window = true;
        prefs.selected_monitor_idx = 1;
        prefs.e2ee_enabled = false;
        prefs.show_telemetry_hud = true;
        prefs.replay_clips_enabled = false;
        prefs.clip_length_secs = 120;
        let mut prx = AudioReceiverConfig::default();
        prx.volume = 2.4;
        prx.denoise = DenoiseMode::Rnnoise;
        prefs.peer_audio_rx_by_name.insert("alex".into(), prx.clone());

        write_prefs_atomic(&path, &prefs).expect("first atomic write");
        // Second write creates .bak too
        write_prefs_atomic(&path, &prefs).expect("second atomic write");

        let loaded = load_prefs_from_path(&path).expect("load primary");
        assert_eq!(loaded.username, "KiwiPro");
        assert_eq!(loaded.audio_sender.bitrate_kbps, 384);
        assert_eq!(loaded.audio_sender.denoise, DenoiseMode::KillaUltra);
        assert_eq!(loaded.video_sender.codec, VideoCodec::Hevc);
        assert_eq!(loaded.video_sender.width, 2560);
        assert_eq!(loaded.video_sender.fps, 144);
        assert_eq!(loaded.selected_input_dev.as_deref(), Some("HyperX QuadCast"));
        assert_eq!(loaded.selected_output_dev.as_deref(), Some("DT 990 Pro"));
        assert!(loaded.capture_mode_window);
        assert_eq!(loaded.selected_monitor_idx, 1);
        assert!(!loaded.e2ee_enabled);
        assert!(loaded.show_telemetry_hud);
        assert!(!loaded.replay_clips_enabled);
        assert_eq!(loaded.clip_length_secs, 120);
        assert_eq!(loaded.peer_audio_rx_by_name.get("alex"), Some(&prx));

        // Corrupt primary prefs.json -> must recover seamlessly from prefs.json.bak!
        std::fs::write(&path, b"{truncated_corrupt_json").unwrap();
        let recovered = load_prefs_from_path(&path).expect("must recover from .bak");
        assert_eq!(recovered.username, "KiwiPro");
        assert_eq!(recovered.clip_length_secs, 120);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
