use bytes::Bytes;
use killa_protocol::{MediaHeader, PacketKind, UserId};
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
            // Enforce receiver's optional FPS cap via temporal layering (zero transcode!).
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

/// Zero-transcode unlimited QUIC SFU datagram forwarder.
/// Inspects only the 24-byte unencrypted `MediaHeader` so E2EE ciphertexts pass untouched.
pub fn route_datagram(state: &ServerState, sender: &PeerState, raw: Bytes) {
    let Ok(header) = MediaHeader::parse(&raw) else {
        return;
    };
    // Prevent spoofed sender_id even when E2EE is disabled.
    if header.sender_id != sender.id {
        return;
    }

    let (voice_channel, pub_simulcast, pub_dual_audio) = {
        let info = sender.info.read();
        let sim = info.streaming.as_ref().is_some_and(|s| s.simulcast_low);
        let dual_a = info.audio_config.dual_saver_layer;
        (info.voice_channel, sim, dual_a)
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
        let mut st = sender.video_stats.lock();
        st.ingress_pkts += 1;
        if st.last_log.elapsed() >= std::time::Duration::from_secs(2) {
            tracing::info!(
                "SFU VIDEO sender=#{sender_id} in_pkts={} fwd_pkts={} errs={} low_layer={}",
                st.ingress_pkts,
                st.fwd_pkts,
                st.send_errs,
                header.is_low_layer(),
            );
            st.last_log = Instant::now();
        }
    }

    for entry in state.peers.iter() {
        let peer = entry.value();
        if peer.id == sender_id && !echo {
            continue;
        }
        if peer.info.read().voice_channel != Some(channel_id) {
            continue;
        }

        let sub = peer
            .subscriptions
            .read()
            .get(&sender_id)
            .cloned()
            .unwrap_or_default();

        match decide_forward(&header, &sub, pub_simulcast, pub_dual_audio) {
            ForwardDecision::Forward => {
                // Strictly reserve 64 KiB of each viewer's 256 KiB QUIC datagram send buffer for
                // Voice (MicAudio) & Stream Audio (AppStreamAudio) so video bursts NEVER evict
                // audio packets or build multi-second bufferbloat toward slower viewers!
                const AUDIO_HEADROOM_BYTES: usize = 64 * 1024;
                if is_video
                    && peer.conn.datagram_send_buffer_space() < raw.len() + AUDIO_HEADROOM_BYTES
                {
                    state
                        .metrics
                        .dropped_temporal_packets
                        .fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                match peer.conn.send_datagram(raw.clone()) {
                    Ok(()) => {
                        if is_video {
                            sender.video_stats.lock().fwd_pkts += 1;
                        }
                        state.record_media_egress(len);
                        state
                            .metrics
                            .forwarded_packets
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    Err(e) => {
                        if is_video {
                            let mut st = sender.video_stats.lock();
                            st.send_errs += 1;
                            if st.send_errs <= 5 || st.send_errs % 100 == 0 {
                                tracing::warn!(
                                    "SFU send_datagram ERR #{}: sender=#{sender_id} -> peer=#{} len={} max_dg={:?} err={e}",
                                    st.send_errs,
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

        assert_eq!(
            decide_forward(&make_vid(0, false), &sub, true, false),
            ForwardDecision::Forward
        );
        assert_eq!(
            decide_forward(&make_vid(1, false), &sub, true, false),
            ForwardDecision::Forward
        );
        assert_eq!(
            decide_forward(&make_vid(2, false), &sub, true, false),
            ForwardDecision::DropTemporal
        );
        assert_eq!(
            decide_forward(&make_vid(0, true), &sub, true, false),
            ForwardDecision::DropLayer
        );

        // Receiver switches to 30fps saver layer.
        sub.video.max_fps = 30;
        sub.video.prefer_low_layer = true;
        assert_eq!(
            decide_forward(&make_vid(0, true), &sub, true, false),
            ForwardDecision::Forward
        );
        assert_eq!(
            decide_forward(&make_vid(1, true), &sub, true, false),
            ForwardDecision::DropTemporal
        );
        assert_eq!(
            decide_forward(&make_vid(0, false), &sub, true, false),
            ForwardDecision::DropLayer
        );

        // Audio saver layer selection.
        sub.audio.request_saver_layer = true;
        let full_a = MediaHeader {
            kind: PacketKind::MicAudio,
            codec: 10,
            flags: 0,
            temporal_id: 0,
            sender_id: 1,
            frame_id: 1,
            frag_idx: 0,
            frag_count: 1,
            timestamp_us: 0,
        };
        let save_a = MediaHeader {
            flags: FLAG_SAVER_AUDIO,
            ..full_a
        };
        assert_eq!(
            decide_forward(&full_a, &sub, false, true),
            ForwardDecision::DropLayer
        );
        assert_eq!(
            decide_forward(&save_a, &sub, false, true),
            ForwardDecision::Forward
        );
    }
}
