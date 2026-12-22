use dashmap::DashMap;
use killa_protocol::{
    AudioReceiverConfig, MediaHeader, PeerEndpointInfo, RelayTreePlan, ServerMsg, ServerStats,
    UserId, UserInfo, VideoReceiverConfig, SERVER_RELAY_MAX_FPS, SERVER_RELAY_MIN_FPS,
};
use parking_lot::{Mutex, RwLock};
use quinn::Connection;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

use crate::db::Database;
use crate::p2p_coord::{compute_relay_tree, PeerNetNode};

#[derive(Debug, Clone)]
pub struct Subscription {
    pub video: VideoReceiverConfig,
    pub audio: AudioReceiverConfig,
}

impl Default for Subscription {
    fn default() -> Self {
        Self {
            video: VideoReceiverConfig::default(),
            audio: AudioReceiverConfig::default(),
        }
    }
}

/// Per-sender server video relay limiter:
/// - Always allows 480p low-layer video frames up to `max_fps` (15–30 FPS).
/// - Drops full HD frames once a 480p low layer is active.
/// - For legacy clients without a 480p layer, caps to base temporal layer (`temporal_id == 0`).
/// - Tracks accepted/rejected `frame_id` so multi-fragment frames stay completely intact.
#[derive(Debug)]
pub struct ServerVideoRelayLimiter {
    last_low_layer_at: Option<Instant>,
    last_accepted_frame_id: Option<u32>,
    last_rejected_frame_id: Option<u32>,
    last_accepted_at: Option<Instant>,
    pub debug_ingress_pkts: u64,
    pub debug_fwd_pkts: u64,
    pub debug_dropped_lim: u64,
    pub debug_send_errs: u64,
    pub debug_last_log: Instant,
}

impl Default for ServerVideoRelayLimiter {
    fn default() -> Self {
        Self {
            last_low_layer_at: None,
            last_accepted_frame_id: None,
            last_rejected_frame_id: None,
            last_accepted_at: None,
            debug_ingress_pkts: 0,
            debug_fwd_pkts: 0,
            debug_dropped_lim: 0,
            debug_send_errs: 0,
            debug_last_log: Instant::now(),
        }
    }
}

impl ServerVideoRelayLimiter {
    pub fn allow_server_video(&mut self, header: &MediaHeader, max_fps: u32, now: Instant) -> bool {
        if max_fps == 0 {
            return true;
        }
        if self.last_accepted_frame_id == Some(header.frame_id) {
            return true;
        }
        if self.last_rejected_frame_id == Some(header.frame_id) {
            return false;
        }

        if header.is_low_layer() {
            self.last_low_layer_at = Some(now);
        } else {
            if self
                .last_low_layer_at
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(2))
            {
                self.last_rejected_frame_id = Some(header.frame_id);
                return false;
            }
            if header.temporal_id > 0 {
                self.last_rejected_frame_id = Some(header.frame_id);
                return false;
            }
        }

        if !header.is_keyframe() {
            let fps = max_fps.clamp(SERVER_RELAY_MIN_FPS, SERVER_RELAY_MAX_FPS);
            // Allow generous burst margin (0.80x) for 480p low-layer packets arriving over jittery WANs.
            let margin = if header.is_low_layer() { 0.80 } else { 0.92 };
            let min_iv = Duration::from_secs_f64(margin / fps as f64);
            if self
                .last_accepted_at
                .is_some_and(|t| now.duration_since(t) < min_iv)
            {
                self.last_rejected_frame_id = Some(header.frame_id);
                return false;
            }
        }

        self.last_accepted_frame_id = Some(header.frame_id);
        self.last_accepted_at = Some(now);
        true
    }
}

pub struct PeerState {
    pub id: UserId,
    pub info: RwLock<UserInfo>,
    pub conn: Connection,
    pub public_addr: SocketAddr,
    pub local_addrs: RwLock<Vec<String>>,
    pub p2p_cert_pin: RwLock<[u8; 32]>,
    pub direct_peers: RwLock<HashSet<UserId>>,
    pub ctrl_tx: mpsc::Sender<ServerMsg>,
    pub subscriptions: RwLock<HashMap<UserId, Subscription>>,
    pub video_relay_limiter: Mutex<ServerVideoRelayLimiter>,
    pub echo_enabled: AtomicBool,
}

impl PeerState {
    pub fn send_ctrl(&self, msg: ServerMsg) {
        let _ = self.ctrl_tx.try_send(msg);
    }

    pub fn endpoint_info(&self) -> PeerEndpointInfo {
        let info = self.info.read();
        PeerEndpointInfo {
            user_id: self.id,
            public_addr: self.public_addr.to_string(),
            local_addrs: self.local_addrs.read().clone(),
            cert_pin: *self.p2p_cert_pin.read(),
            upload_budget_kbps: info.network.upload_budget_kbps,
            allow_relay: info.network.allow_p2p_relay,
        }
    }
}

pub fn current_utc_month_key() -> String {
    chrono::Utc::now().format("%Y-%m").to_string()
}

pub struct ServerMetrics {
    pub start_time: Instant,
    pub ingress_bytes: AtomicU64,
    pub egress_bytes: AtomicU64,
    pub forwarded_packets: AtomicU64,
    pub dropped_temporal_packets: AtomicU64,
    // Persistent monthly egress tracking (200 GiB GCP Standard Tier quota).
    pub month_key: RwLock<String>,
    pub month_egress_total: AtomicU64,
    pub month_media_relay_total: AtomicU64,
    pub month_blob_total: AtomicU64,
    pub pending_total: AtomicU64,
    pub pending_media: AtomicU64,
    pub pending_blob: AtomicU64,
    pub pending_ctrl: AtomicU64,
}

impl Default for ServerMetrics {
    fn default() -> Self {
        Self {
            start_time: Instant::now(),
            ingress_bytes: AtomicU64::new(0),
            egress_bytes: AtomicU64::new(0),
            forwarded_packets: AtomicU64::new(0),
            dropped_temporal_packets: AtomicU64::new(0),
            month_key: RwLock::new(current_utc_month_key()),
            month_egress_total: AtomicU64::new(0),
            month_media_relay_total: AtomicU64::new(0),
            month_blob_total: AtomicU64::new(0),
            pending_total: AtomicU64::new(0),
            pending_media: AtomicU64::new(0),
            pending_blob: AtomicU64::new(0),
            pending_ctrl: AtomicU64::new(0),
        }
    }
}

pub struct ServerState {
    pub server_name: String,
    pub invite_token: String,
    pub max_upload_mb: u64,
    pub egress_quota_bytes: u64,
    /// Max FPS allowed for server-relayed video (0 = unlimited for classic SFU benchmarks; otherwise 15–30).
    pub server_relay_max_fps: u32,
    /// Optional GitHub `owner/repo` advertised to clients for automatic update checks.
    pub update_repo: String,
    pub db: Arc<Database>,
    pub peers: DashMap<UserId, Arc<PeerState>>,
    pub active_trees: DashMap<UserId, RelayTreePlan>,
    pub next_user_id: AtomicU32,
    pub metrics: ServerMetrics,
}

impl ServerState {
    pub fn new(
        server_name: String,
        invite_token: String,
        max_upload_mb: u64,
        egress_quota_bytes: u64,
        server_relay_max_fps: u32,
        update_repo: String,
        db: Arc<Database>,
    ) -> Arc<Self> {
        let mk = current_utc_month_key();
        let initial = db.load_month_egress(&mk).ok();
        let metrics = ServerMetrics {
            month_key: RwLock::new(mk),
            month_egress_total: AtomicU64::new(initial.as_ref().map_or(0, |r| r.egress_bytes)),
            month_media_relay_total: AtomicU64::new(initial.as_ref().map_or(0, |r| r.media_relay_bytes)),
            month_blob_total: AtomicU64::new(initial.as_ref().map_or(0, |r| r.blob_download_bytes)),
            ..ServerMetrics::default()
        };
        let clamped_relay_fps = if server_relay_max_fps == 0 {
            0
        } else {
            server_relay_max_fps.clamp(SERVER_RELAY_MIN_FPS, SERVER_RELAY_MAX_FPS)
        };
        Arc::new(Self {
            server_name,
            invite_token,
            max_upload_mb,
            egress_quota_bytes,
            server_relay_max_fps: clamped_relay_fps,
            update_repo,
            db,
            peers: DashMap::new(),
            active_trees: DashMap::new(),
            next_user_id: AtomicU32::new(1),
            metrics,
        })
    }

    #[inline]
    pub fn record_media_egress(&self, bytes: u64) {
        self.metrics.egress_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.month_egress_total.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.month_media_relay_total.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.pending_total.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.pending_media.fetch_add(bytes, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_blob_egress(&self, bytes: u64) {
        self.metrics.egress_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.month_egress_total.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.month_blob_total.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.pending_total.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.pending_blob.fetch_add(bytes, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_control_egress(&self, bytes: u64) {
        self.metrics.month_egress_total.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.pending_total.fetch_add(bytes, Ordering::Relaxed);
        self.metrics.pending_ctrl.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Flush pending egress deltas into SQLite and automatically roll over on UTC month boundaries.
    pub fn flush_monthly_egress(&self) {
        let now_key = current_utc_month_key();
        let active_key = self.metrics.month_key.read().clone();
        let tot = self.metrics.pending_total.swap(0, Ordering::Relaxed);
        let med = self.metrics.pending_media.swap(0, Ordering::Relaxed);
        let blb = self.metrics.pending_blob.swap(0, Ordering::Relaxed);
        let ctr = self.metrics.pending_ctrl.swap(0, Ordering::Relaxed);
        if tot > 0 || med > 0 || blb > 0 || ctr > 0 {
            let _ = self.db.add_month_egress(&active_key, tot, med, blb, ctr);
        }
        if now_key != active_key {
            let fresh = self.db.load_month_egress(&now_key).ok();
            *self.metrics.month_key.write() = now_key;
            self.metrics
                .month_egress_total
                .store(fresh.as_ref().map_or(0, |r| r.egress_bytes), Ordering::Relaxed);
            self.metrics
                .month_media_relay_total
                .store(fresh.as_ref().map_or(0, |r| r.media_relay_bytes), Ordering::Relaxed);
            self.metrics
                .month_blob_total
                .store(fresh.as_ref().map_or(0, |r| r.blob_download_bytes), Ordering::Relaxed);
        }
    }

    /// Broadcast updated P2P endpoint info to all peers in a voice channel.
    pub fn broadcast_channel_endpoints(&self, channel_id: u64) {
        let mut endpoints = Vec::new();
        for entry in self.peers.iter() {
            if entry.value().info.read().voice_channel == Some(channel_id) {
                endpoints.push(entry.value().endpoint_info());
            }
        }
        self.broadcast_voice_channel(channel_id, ServerMsg::PeerEndpointsUpdated(endpoints), None);
    }

    /// Send simultaneous `PunchNow` signals for every pair of peers in `channel_id` not yet linked.
    pub fn coordinate_channel_punches(&self, channel_id: u64) {
        let members: Vec<Arc<PeerState>> = self
            .peers
            .iter()
            .filter(|e| e.value().info.read().voice_channel == Some(channel_id))
            .map(|e| e.value().clone())
            .collect();

        for i in 0..members.len() {
            for j in (i + 1)..members.len() {
                let a = &members[i];
                let b = &members[j];
                let a_pin = *a.p2p_cert_pin.read();
                let b_pin = *b.p2p_cert_pin.read();
                if a_pin == [0u8; 32] || b_pin == [0u8; 32] {
                    continue;
                }
                if !a.info.read().network.p2p_enabled || !b.info.read().network.p2p_enabled {
                    continue;
                }
                let linked = a.direct_peers.read().contains(&b.id)
                    && b.direct_peers.read().contains(&a.id);
                if linked {
                    continue;
                }
                let (init_a, init_b) = (a.id < b.id, b.id < a.id);
                a.send_ctrl(ServerMsg::PunchNow {
                    peer: b.endpoint_info(),
                    initiator: init_a,
                });
                b.send_ctrl(ServerMsg::PunchNow {
                    peer: a.endpoint_info(),
                    initiator: init_b,
                });
            }
        }
    }

    /// Recompute and broadcast adaptive 1x relay trees for all active streams in `channel_id`.
    pub fn recompute_channel_trees(&self, channel_id: u64) {
        let members: Vec<Arc<PeerState>> = self
            .peers
            .iter()
            .filter(|e| e.value().info.read().voice_channel == Some(channel_id))
            .map(|e| e.value().clone())
            .collect();

        let nodes: Vec<PeerNetNode> = members
            .iter()
            .map(|p| {
                let info = p.info.read();
                PeerNetNode {
                    id: p.id,
                    upload_budget_kbps: info.network.upload_budget_kbps,
                    allow_relay: info.network.allow_p2p_relay && info.network.p2p_enabled,
                    direct_peers: p.direct_peers.read().clone(),
                }
            })
            .collect();

        let publishers: Vec<(UserId, u32)> = members
            .iter()
            .filter_map(|p| {
                let info = p.info.read();
                info.streaming
                    .as_ref()
                    .map(|s| (p.id, s.bitrate_kbps))
            })
            .collect();

        let pub_ids: HashSet<UserId> = publishers.iter().map(|p| p.0).collect();
        for m in &members {
            if !pub_ids.contains(&m.id) {
                self.active_trees.remove(&m.id);
            }
        }

        for (pub_id, bitrate) in publishers {
            let plan = compute_relay_tree(pub_id, bitrate, &nodes);
            self.active_trees.insert(pub_id, plan.clone());
            self.broadcast_voice_channel(channel_id, ServerMsg::RelayTreeUpdated(plan), None);
        }
    }

    pub fn alloc_user_id(&self) -> UserId {
        self.next_user_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn snapshot_users(&self) -> Vec<UserInfo> {
        self.peers.iter().map(|e| e.value().info.read().clone()).collect()
    }

    pub fn broadcast_ctrl(&self, msg: ServerMsg, except: Option<UserId>) {
        for entry in self.peers.iter() {
            if Some(*entry.key()) == except {
                continue;
            }
            entry.value().send_ctrl(msg.clone());
        }
    }

    pub fn broadcast_voice_channel(&self, channel_id: u64, msg: ServerMsg, except: Option<UserId>) {
        for entry in self.peers.iter() {
            if Some(*entry.key()) == except {
                continue;
            }
            if entry.value().info.read().voice_channel == Some(channel_id) {
                entry.value().send_ctrl(msg.clone());
            }
        }
    }

    pub fn snapshot_stats(&self, window_secs: f64) -> ServerStats {
        let in_b = self.metrics.ingress_bytes.swap(0, Ordering::Relaxed);
        let out_b = self.metrics.egress_bytes.swap(0, Ordering::Relaxed);
        let fwd = self.metrics.forwarded_packets.swap(0, Ordering::Relaxed);
        let drp = self.metrics.dropped_temporal_packets.swap(0, Ordering::Relaxed);
        let secs = window_secs.max(0.1);
        let active_streams = self
            .peers
            .iter()
            .filter(|e| e.value().info.read().streaming.is_some())
            .count() as u32;

        ServerStats {
            connected_users: self.peers.len() as u32,
            active_streams,
            ingress_kbps: ((in_b as f64 * 8.0) / 1000.0 / secs) as u64,
            egress_kbps: ((out_b as f64 * 8.0) / 1000.0 / secs) as u64,
            forwarded_packets_per_sec: (fwd as f64 / secs) as u64,
            dropped_temporal_packets_per_sec: (drp as f64 / secs) as u64,
            uptime_secs: self.metrics.start_time.elapsed().as_secs(),
            month_key: self.metrics.month_key.read().clone(),
            month_egress_bytes: self.metrics.month_egress_total.load(Ordering::Relaxed),
            month_media_relay_bytes: self.metrics.month_media_relay_total.load(Ordering::Relaxed),
            month_blob_bytes: self.metrics.month_blob_total.load(Ordering::Relaxed),
            month_quota_bytes: self.egress_quota_bytes,
        }
    }
}
