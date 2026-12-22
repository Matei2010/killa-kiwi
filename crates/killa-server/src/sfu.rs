use bytes::Bytes;
use killa_protocol::{
    MediaHeader, PacketKind, RelayParent, UserId, SERVER_RELAY_DEFAULT_FPS, SERVER_RELAY_MAX_FPS,
    SERVER_RELAY_MIN_FPS,
};
use std::sync::atomic::Ordering;
use std::time::Instant;

use crate::state::{PeerState, ServerState, Subscription};

/// Pure filtering decision extracted for zero-overhead routing & easy unit testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardDecision {
    Forward,
    DropTemporal,
    DropLayer,
    DropPausedOrMuted,
}

pub fn decide_forward(
    header: &MediaHeader,
    sub: &Subscription,
    publisher_has_simulcast: bool,
    publisher_has_dual_audio: bool,
) -> ForwardDecision {
    match header.kind {
        PacketKind::VideoFragment => {
            if sub.video.paused {
                return ForwardDecision::DropPausedOrMuted;
            }
            if publisher_has_simulcast {
                if sub.video.prefer_low_layer && !header.is_low_layer() {
                    return ForwardDecision::DropLayer;
                }
                if !sub.video.prefer_low_layer && header.is_low_layer() {
                    return ForwardDecision::DropLayer;
                }
            }
            // Enforce receiver's FPS cap via temporal layering (zero transcode!).
            if header.temporal_id > sub.video.max_temporal_id() {
                return ForwardDecision::DropTemporal;
            }
            ForwardDecision::Forward
        }
        PacketKind::MicAudio => {
            if sub.audio.muted {
                return ForwardDecision::DropPausedOrMuted;
            }
            if publisher_has_dual_audio {
                if sub.audio.request_saver_layer && !header.is_saver_audio() {
                    return ForwardDecision::DropLayer;
                }
                if !sub.audio.request_saver_layer && header.is_saver_audio() {
                    return ForwardDecision::DropLayer;
                }
            }
            ForwardDecision::Forward
        }
        PacketKind::AppStreamAudio => {
            if sub.video.muted || sub.video.paused {
                return ForwardDecision::DropPausedOrMuted;
            }
            ForwardDecision::Forward
        }
        PacketKind::SoundboardAudio => ForwardDecision::Forward,
    }
}

/// Zero-transcode SFU datagram forwarder.
/// Inspects only the 24-byte unencrypted `MediaHeader` so E2EE ciphertexts pass untouched.
pub fn route_datagram(state: &ServerState, sender: &PeerState, raw: Bytes) {
    let Ok(header) = MediaHeader::parse(&raw) else {
        return;
    };
    // Prevent spoofed sender_id even when E2EE is disabled.
    if header.sender_id != sender.id {
        return;
    }

    let (voice_channel, pub_simulcast, pub_dual_audio, pub_p2p, pub_relay_fps) = {
        let info = sender.info.read();
        let sim = info.streaming.as_ref().is_some_and(|s| s.simulcast_low);
        let relay_fps = info
            .streaming
            .as_ref()
            .map(|s| s.server_relay_fps)
            .unwrap_or(SERVER_RELAY_DEFAULT_FPS);
        let dual_a = info.audio_config.dual_saver_layer;
        (
            info.voice_channel,
            sim,
            dual_a,
            info.network.p2p_enabled,
            relay_fps,
        )
    };
    let Some(channel_id) = voice_channel else {
        return;
    };

    let len = raw.len() as u64;
    state.metrics.ingress_bytes.fetch_add(len, Ordering::Relaxed);

    let sender_id: UserId = sender.id;
    let echo = sender.echo_enabled.load(Ordering::Relaxed);
    let is_video = header.kind == PacketKind::VideoFragment;

    if is_video {
        let mut lim = sender.video_relay_limiter.lock();
        lim.debug_ingress_pkts += 1;
        if lim.debug_last_log.elapsed() >= std::time::Duration::from_secs(2) {
            tracing::info!(
                "SFU VIDEO RELAY sender=#{sender_id} cap_fps={} in_pkts={} fwd_pkts={} drop_lim={} low_layer_seen={}",
                state.server_relay_max_fps,
                lim.debug_ingress_pkts,
                lim.debug_fwd_pkts,
                lim.debug_dropped_lim,
                header.is_low_layer(),
            );
            lim.debug_last_log = Instant::now();
        }
    }

    // Server-relayed video streams are ALWAYS allowed, strictly capped to 480p @ 15–30 FPS!
    if is_video && !echo && state.server_relay_max_fps > 0 {
        let effective_cap_fps = pub_relay_fps
            .clamp(SERVER_RELAY_MIN_FPS, SERVER_RELAY_MAX_FPS)
            .min(state.server_relay_max_fps);
        if !sender
            .video_relay_limiter
            .lock()
            .allow_server_video(&header, effective_cap_fps, Instant::now())
        {
            sender.video_relay_limiter.lock().debug_dropped_lim += 1;
            state
                .metrics
                .dropped_temporal_packets
                .fetch_add(1, Ordering::Relaxed);
            return;
        }
    }

    let tree = state.active_trees.get(&sender_id).map(|t| t.clone());
    let sender_direct = sender.direct_peers.read().clone();

    for entry in state.peers.iter() {
        let peer = entry.value();
        if peer.id == sender_id && !echo {
            continue;
        }
        if peer.info.read().voice_channel != Some(channel_id) {
            continue;
        }

        // In P2P mode, the VPS ONLY relays emergency fallback paths (Symmetric NAT / CGNAT)!
        // Healthy direct P2P peers NEVER duplicate or burn VPS egress.
        // Server-relayed video is NEVER blocked — it is capped to 480p @ 15–30 FPS above.
        if pub_p2p && peer.info.read().network.p2p_enabled && !echo {
            match header.kind {
                PacketKind::VideoFragment => {
                    if let Some(plan) = &tree {
                        if plan.parent_of.get(&peer.id) != Some(&RelayParent::EmergencyServer) {
                            continue;
                        }
                    } else if sender_direct.contains(&peer.id) {
                        continue;
                    }
                }
                PacketKind::MicAudio | PacketKind::AppStreamAudio => {
                    // Direct 1-hop voice mesh handles linked peers; server only bridges unlinked peers.
                    if sender_direct.contains(&peer.id) && peer.direct_peers.read().contains(&sender_id) {
                        continue;
                    }
                }
                PacketKind::SoundboardAudio => {}
            }
        }

        let sub = peer
            .subscriptions
            .read()
            .get(&sender_id)
            .cloned()
            .unwrap_or_default();

        // When the server is relaying a capped 480p low-layer packet, pass `pub_simulcast = false`
        // so viewers always receive it even if their default `prefer_low_layer` is `false`.
        let check_simulcast = if header.kind == PacketKind::VideoFragment
            && header.is_low_layer()
            && state.server_relay_max_fps > 0
        {
            false
        } else {
            pub_simulcast
        };

        match decide_forward(&header, &sub, check_simulcast, pub_dual_audio) {
            ForwardDecision::Forward => {
                match peer.conn.send_datagram(raw.clone()) {
                    Ok(()) => {
                        if is_video {
                            sender.video_relay_limiter.lock().debug_fwd_pkts += 1;
                        }
                        state.record_media_egress(len);
                        state
                            .metrics
                            .forwarded_packets
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    Err(e) => {
                        if is_video {
                            let mut lim = sender.video_relay_limiter.lock();
                            lim.debug_send_errs += 1;
                            if lim.debug_send_errs <= 5 || lim.debug_send_errs % 100 == 0 {
                                tracing::warn!(
                                    "SFU send_datagram ERR #{}: sender=#{sender_id} -> peer=#{} len={} max_dg={:?} err={e}",
                                    lim.debug_send_errs,
                                    peer.id,
                                    raw.len(),
                                    peer.conn.max_datagram_size()
                                );
                            }
                        }
                    }
                }
            }
            ForwardDecision::DropTemporal => {
                state
                    .metrics
                    .dropped_temporal_packets
                    .fetch_add(1, Ordering::Relaxed);
            }
            ForwardDecision::DropLayer | ForwardDecision::DropPausedOrMuted => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use killa_protocol::{FLAG_LOW_LAYER, FLAG_SAVER_AUDIO};

    #[test]
    fn temporal_fps_and_simulcast_filtering() {
        let mut sub = Subscription::default();
        sub.video.max_fps = 60;
        sub.video.prefer_low_layer = false;

        let make_vid = |tid: u8, low: bool| MediaHeader {
            kind: PacketKind::VideoFragment,
            codec: 2,
            flags: if low { FLAG_LOW_LAYER } else { 0 },
            temporal_id: tid,
            sender_id: 1,
            frame_id: 1,
            frag_idx: 0,
            frag_count: 1,
            timestamp_us: 0,
        };

        assert_eq!(decide_forward(&make_vid(0, false), &sub, true, false), ForwardDecision::Forward);
        assert_eq!(decide_forward(&make_vid(1, false), &sub, true, false), ForwardDecision::Forward);
        assert_eq!(decide_forward(&make_vid(2, false), &sub, true, false), ForwardDecision::DropTemporal);
        assert_eq!(decide_forward(&make_vid(0, true), &sub, true, false), ForwardDecision::DropLayer);

        // Receiver switches to 30fps saver layer.
        sub.video.max_fps = 30;
        sub.video.prefer_low_layer = true;
        assert_eq!(decide_forward(&make_vid(0, true), &sub, true, false), ForwardDecision::Forward);
        assert_eq!(decide_forward(&make_vid(1, true), &sub, true, false), ForwardDecision::DropTemporal);
        assert_eq!(decide_forward(&make_vid(0, false), &sub, true, false), ForwardDecision::DropLayer);

        // Audio saver layer selection.
        sub.audio.request_saver_layer = true;
        let full_a = MediaHeader { kind: PacketKind::MicAudio, codec: 10, flags: 0, temporal_id: 0, sender_id: 1, frame_id: 1, frag_idx: 0, frag_count: 1, timestamp_us: 0 };
        let save_a = MediaHeader { flags: FLAG_SAVER_AUDIO, ..full_a };
        assert_eq!(decide_forward(&full_a, &sub, false, true), ForwardDecision::DropLayer);
        assert_eq!(decide_forward(&save_a, &sub, false, true), ForwardDecision::Forward);
    }

    #[test]
    fn server_relay_limiter_allows_480p_and_caps_fps() {
        use crate::state::ServerVideoRelayLimiter;
        use std::time::Duration;

        let mut lim = ServerVideoRelayLimiter::default();
        let t0 = Instant::now();
        let mk = |fid: u32, frag: u16, tid: u8, low: bool, key: bool| MediaHeader {
            kind: PacketKind::VideoFragment,
            codec: 2,
            flags: (if low { FLAG_LOW_LAYER } else { 0 })
                | (if key { killa_protocol::FLAG_KEYFRAME } else { 0 }),
            temporal_id: tid,
            sender_id: 1,
            frame_id: fid,
            frag_idx: frag,
            frag_count: 3,
            timestamp_us: fid as u64 * 33_333,
        };

        // 1. Legacy client without 480p layer: base temporal layer (tid=0) passes, tid>0 dropped.
        assert!(lim.allow_server_video(&mk(1, 0, 0, false, true), 30, t0));
        assert!(lim.allow_server_video(&mk(1, 1, 0, false, true), 30, t0));
        assert!(lim.allow_server_video(&mk(1, 2, 0, false, true), 30, t0));
        assert!(!lim.allow_server_video(&mk(2, 0, 1, false, false), 30, t0 + Duration::from_millis(40)));
        assert!(!lim.allow_server_video(&mk(2, 1, 1, false, false), 30, t0 + Duration::from_millis(40)));

        // 2. 480p low-layer keyframe & multi-fragment P-frames at ~30fps pass completely intact.
        let t1 = t0 + Duration::from_millis(50);
        assert!(lim.allow_server_video(&mk(10, 0, 0, true, true), 30, t1));
        assert!(lim.allow_server_video(&mk(10, 1, 0, true, true), 30, t1));
        assert!(lim.allow_server_video(&mk(10, 2, 0, true, true), 30, t1));

        // 3. HD frames are dropped once 480p low layer is active!
        assert!(!lim.allow_server_video(&mk(11, 0, 0, false, false), 30, t1 + Duration::from_millis(40)));

        // 4. Rapid >30fps non-keyframes are rate-capped cleanly across all fragments.
        assert!(!lim.allow_server_video(&mk(12, 0, 0, true, false), 30, t1 + Duration::from_millis(12)));
        assert!(!lim.allow_server_video(&mk(12, 1, 0, true, false), 30, t1 + Duration::from_millis(12)));

        // 5. Frame arriving at ~33ms (30fps) passes cleanly.
        let t2 = t1 + Duration::from_millis(34);
        assert!(lim.allow_server_video(&mk(13, 0, 0, true, false), 30, t2));
        assert!(lim.allow_server_video(&mk(13, 1, 0, true, false), 30, t2));
        assert!(lim.allow_server_video(&mk(13, 2, 0, true, false), 30, t2));
    }
}
