use dashmap::DashMap;
use killa_protocol::{
    is_private_call_channel, AudioReceiverConfig, ChannelId, OfflineMember, ServerMsg, ServerStats,
    UserId, UserInfo, VideoReceiverConfig, PRIVATE_CALL_CHANNEL_BASE,
};
use parking_lot::{Mutex, RwLock};
use quinn::Connection;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc;

use crate::db::Database;
use crate::mailer::SmtpConfig;
use crate::sysmon::HostMonitor;

#[derive(Debug, Clone)]
pub struct PrivateCall {
    pub call_id: u64,
    pub channel_id: ChannelId,
    pub caller_id: UserId,
    pub callee_id: UserId,
    pub accepted: bool,
}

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

#[derive(Debug)]
pub struct VideoRelayStats {
    pub ingress_pkts: u64,
    pub fwd_pkts: u64,
    pub send_errs: u64,
    pub last_log: Instant,
}

impl Default for VideoRelayStats {
    fn default() -> Self {
        Self {
            ingress_pkts: 0,
            fwd_pkts: 0,
            send_errs: 0,
            last_log: Instant::now(),
        }
    }
}

pub struct PeerState {
    pub id: UserId,
    pub account_id: Option<i64>,
    pub info: RwLock<UserInfo>,
    pub conn: Connection,
    pub ctrl_tx: mpsc::Sender<ServerMsg>,
    pub subscriptions: RwLock<HashMap<UserId, Subscription>>,
    pub video_stats: Mutex<VideoRelayStats>,
    pub echo_enabled: AtomicBool,
}

impl PeerState {
    pub fn send_ctrl(&self, msg: ServerMsg) {
        let _ = self.ctrl_tx.try_send(msg);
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
    // Persistent monthly egress tracking in SQLite.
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
    pub server_icon_b64: RwLock<Option<String>>,
    pub invite_token: String,
    pub max_upload_mb: u64,
    pub egress_quota_bytes: u64,
    /// Optional GitHub `owner/repo` advertised to clients for automatic update checks.
    pub update_repo: String,
    /// Require verified email+password accounts instead of guest `Hello`.
    pub require_auth: bool,
    /// Allow already-logged-in Killa Kiwi users to join via `AuthFederated` with the same identity.
    pub allow_federated: bool,
    /// Optional Gmail / SMTPS configuration for sending 6-digit verification codes.
    pub smtp: Option<SmtpConfig>,
    pub db: Arc<Database>,
    pub peers: DashMap<UserId, Arc<PeerState>>,
    pub offline_members: DashMap<String, OfflineMember>,
    pub active_calls: DashMap<u64, PrivateCall>,
    pub next_call_id: AtomicU64,
    pub next_user_id: AtomicU32,
    pub metrics: ServerMetrics,
    pub host_mon: Mutex<HostMonitor>,
}

impl ServerState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        server_name: String,
        invite_token: String,
        max_upload_mb: u64,
        egress_quota_bytes: u64,
        update_repo: String,
        require_auth: bool,
        allow_federated: bool,
        smtp: Option<SmtpConfig>,
        db: Arc<Database>,
    ) -> Arc<Self> {
        let mk = current_utc_month_key();
        let initial = db.load_month_egress(&mk).ok();
        let metrics = ServerMetrics {
            month_key: RwLock::new(mk),
            month_egress_total: AtomicU64::new(initial.as_ref().map_or(0, |r| r.egress_bytes)),
            month_media_relay_total: AtomicU64::new(
                initial.as_ref().map_or(0, |r| r.media_relay_bytes),
            ),
            month_blob_total: AtomicU64::new(
                initial.as_ref().map_or(0, |r| r.blob_download_bytes),
            ),
            ..ServerMetrics::default()
        };
        let initial_icon = db.get_server_icon();
        Arc::new(Self {
            server_name,
            server_icon_b64: RwLock::new(initial_icon),
            invite_token,
            max_upload_mb,
            egress_quota_bytes,
            update_repo,
            require_auth,
            allow_federated,
            smtp,
            db,
            peers: DashMap::new(),
            offline_members: DashMap::new(),
            active_calls: DashMap::new(),
            next_call_id: AtomicU64::new(1),
            next_user_id: AtomicU32::new(1),
            metrics,
            host_mon: Mutex::new(HostMonitor::new()),
        })
    }

    /// Evict any existing stale/duplicate connection belonging to the same verified account.
    pub fn evict_existing_account_sessions(&self, account_id: i64, keep_user_id: Option<UserId>) {
        let stale: Vec<(UserId, quinn::Connection)> = self
            .peers
            .iter()
            .filter(|e| {
                e.value().account_id == Some(account_id) && Some(*e.key()) != keep_user_id
            })
            .map(|e| (*e.key(), e.value().conn.clone()))
            .collect();
        for (old_id, old_conn) in stale {
            self.peers.remove(&old_id);
            old_conn.close(1u32.into(), b"signed in from another session");
            self.broadcast_ctrl(ServerMsg::UserLeft { user_id: old_id }, keep_user_id);
        }
    }

    pub fn snapshot_offline_members(&self) -> Vec<OfflineMember> {
        if self.require_auth {
            let online_acc_ids: std::collections::HashSet<i64> = self
                .peers
                .iter()
                .filter_map(|e| e.value().account_id)
                .collect();
            let mut list: Vec<OfflineMember> = self
                .db
                .list_verified_accounts()
                .unwrap_or_default()
                .into_iter()
                .filter(|a| !online_acc_ids.contains(&a.id))
                .map(|a| OfflineMember {
                    name: a.username,
                    accent_color: a.accent_color,
                    last_seen_unix_ms: a.last_seen_unix_ms,
                    avatar_b64: a.avatar_b64,
                    avatar_cosmetic: a.avatar_cosmetic,
                })
                .collect();
            list.sort_by(|a, b| b.last_seen_unix_ms.cmp(&a.last_seen_unix_ms));
            return list;
        }
        let mut list: Vec<OfflineMember> = self
            .offline_members
            .iter()
            .map(|e| e.value().clone())
            .collect();
        list.sort_by(|a, b| b.last_seen_unix_ms.cmp(&a.last_seen_unix_ms));
        list
    }

    #[inline]
    pub fn record_media_egress(&self, bytes: u64) {
        self.metrics.egress_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .month_egress_total
            .fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .month_media_relay_total
            .fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .pending_total
            .fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .pending_media
            .fetch_add(bytes, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_blob_egress(&self, bytes: u64) {
        self.metrics.egress_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .month_egress_total
            .fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .month_blob_total
            .fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .pending_total
            .fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .pending_blob
            .fetch_add(bytes, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_control_egress(&self, bytes: u64) {
        self.metrics
            .month_egress_total
            .fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .pending_total
            .fetch_add(bytes, Ordering::Relaxed);
        self.metrics
            .pending_ctrl
            .fetch_add(bytes, Ordering::Relaxed);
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
            self.metrics.month_media_relay_total.store(
                fresh.as_ref().map_or(0, |r| r.media_relay_bytes),
                Ordering::Relaxed,
            );
            self.metrics.month_blob_total.store(
                fresh.as_ref().map_or(0, |r| r.blob_download_bytes),
                Ordering::Relaxed,
            );
        }
    }

    pub fn alloc_user_id(&self) -> UserId {
        self.next_user_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn alloc_call_id(&self) -> (u64, ChannelId) {
        let id = self.next_call_id.fetch_add(1, Ordering::Relaxed);
        (id, PRIVATE_CALL_CHANNEL_BASE + id)
    }

    pub fn find_user_call(&self, user_id: UserId) -> Option<PrivateCall> {
        self.active_calls
            .iter()
            .find(|e| e.value().caller_id == user_id || e.value().callee_id == user_id)
            .map(|e| e.value().clone())
    }

    pub fn can_join_voice_channel(&self, user_id: UserId, channel_id: ChannelId) -> bool {
        if !is_private_call_channel(channel_id) {
            return true;
        }
        self.active_calls.iter().any(|e| {
            let c = e.value();
            c.channel_id == channel_id
                && c.accepted
                && (c.caller_id == user_id || c.callee_id == user_id)
        })
    }

    /// Mask private 1-on-1 call voice/stream status from non-participants so private calls stay hidden.
    pub fn mask_user_info_for(&self, info: &UserInfo, viewer_id: UserId) -> UserInfo {
        let mut out = info.clone();
        if let Some(vc) = out.voice_channel {
            if is_private_call_channel(vc) && viewer_id != out.id {
                let is_participant = self.active_calls.iter().any(|e| {
                    let c = e.value();
                    c.channel_id == vc
                        && (c.caller_id == viewer_id || c.callee_id == viewer_id)
                });
                if !is_participant {
                    out.voice_channel = None;
                    out.streaming = None;
                    out.speaking = false;
                }
            }
        }
        out
    }

    pub fn snapshot_users(&self) -> Vec<UserInfo> {
        self.peers
            .iter()
            .map(|e| e.value().info.read().clone())
            .collect()
    }

    pub fn snapshot_users_for(&self, viewer_id: UserId) -> Vec<UserInfo> {
        self.peers
            .iter()
            .map(|e| {
                let raw = e.value().info.read().clone();
                self.mask_user_info_for(&raw, viewer_id)
            })
            .collect()
    }

    pub fn broadcast_user_updated(&self, info: &UserInfo) {
        for entry in self.peers.iter() {
            let viewer_id = *entry.key();
            let masked = self.mask_user_info_for(info, viewer_id);
            entry.value().send_ctrl(ServerMsg::UserUpdated(masked));
        }
    }

    /// Terminate any active or ringing private call involving `user_id` and notify both participants.
    pub fn end_calls_for_user(&self, user_id: UserId, reason: &str) {
        let ids: Vec<u64> = self
            .active_calls
            .iter()
            .filter(|e| e.value().caller_id == user_id || e.value().callee_id == user_id)
            .map(|e| *e.key())
            .collect();
        for call_id in ids {
            if let Some((_, call)) = self.active_calls.remove(&call_id) {
                for pid in [call.caller_id, call.callee_id] {
                    if let Some(p) = self.peers.get(&pid) {
                        if call.accepted {
                            let updated = {
                                let mut info = p.info.write();
                                if info.voice_channel == Some(call.channel_id) {
                                    info.voice_channel = None;
                                    info.speaking = false;
                                    info.streaming = None;
                                }
                                info.clone()
                            };
                            self.broadcast_user_updated(&updated);
                        }
                        p.send_ctrl(ServerMsg::CallEnded {
                            call_id: call.call_id,
                            reason: reason.to_string(),
                        });
                    }
                }
            }
        }
    }

    pub fn broadcast_ctrl(&self, msg: ServerMsg, except: Option<UserId>) {
        for entry in self.peers.iter() {
            if Some(*entry.key()) == except {
                continue;
            }
            entry.value().send_ctrl(msg.clone());
        }
    }

    pub fn broadcast_voice_channel(
        &self,
        channel_id: u64,
        msg: ServerMsg,
        except: Option<UserId>,
    ) {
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
        let drp = self
            .metrics
            .dropped_temporal_packets
            .swap(0, Ordering::Relaxed);
        let secs = window_secs.max(0.1);
        let active_streams = self
            .peers
            .iter()
            .filter(|e| e.value().info.read().streaming.is_some())
            .count() as u32;
        let host = self.host_mon.lock().sample(secs);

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
            month_media_relay_bytes: self
                .metrics
                .month_media_relay_total
                .load(Ordering::Relaxed),
            month_blob_bytes: self.metrics.month_blob_total.load(Ordering::Relaxed),
            month_quota_bytes: self.egress_quota_bytes,
            cpu_usage_pct: host.cpu_usage_pct,
            cpu_cores: host.cpu_cores,
            load_avg_1m: host.load_avg_1m,
            ram_used_bytes: host.ram_used_bytes,
            ram_total_bytes: host.ram_total_bytes,
            swap_used_bytes: host.swap_used_bytes,
            swap_total_bytes: host.swap_total_bytes,
            disk_used_bytes: host.disk_used_bytes,
            disk_total_bytes: host.disk_total_bytes,
            net_rx_kbps: host.net_rx_kbps,
            net_tx_kbps: host.net_tx_kbps,
        }
    }
}
