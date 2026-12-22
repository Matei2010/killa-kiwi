use bytes::Bytes;
use killa_protocol::{
    encode_datagram, E2eeError, MediaHeader, PacketKind, RoomCipher, VideoCodec, FLAG_E2EE,
    FLAG_KEYFRAME, FLAG_LOW_LAYER, MAX_MEDIA_FRAG_PAYLOAD,
};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Split an encoded video frame into safe MTU-friendly QUIC datagrams (≤1120B payload each).
/// Optionally encrypts each fragment with E2EE ChaCha20-Poly1305 binding the 24-byte header as AAD.
#[allow(clippy::too_many_arguments)]
pub fn fragment_video_frame(
    sender_id: u32,
    frame_id: u32,
    codec: VideoCodec,
    temporal_id: u8,
    is_keyframe: bool,
    low_layer: bool,
    timestamp_us: u64,
    encoded: &[u8],
    e2ee: Option<&RoomCipher>,
) -> Result<Vec<Bytes>, E2eeError> {
    let max_plain = if e2ee.is_some() {
        MAX_MEDIA_FRAG_PAYLOAD - 16 // reserve Poly1305 auth tag
    } else {
        MAX_MEDIA_FRAG_PAYLOAD
    };
    let frag_count = ((encoded.len() + max_plain - 1) / max_plain).max(1);
    let frag_count_u16 = frag_count.min(u16::MAX as usize) as u16;
    let mut flags = 0u8;
    if is_keyframe {
        flags |= FLAG_KEYFRAME;
    }
    if low_layer {
        flags |= FLAG_LOW_LAYER;
    }
    if e2ee.is_some() {
        flags |= FLAG_E2EE;
    }

    let mut out = Vec::with_capacity(frag_count_u16 as usize);
    for idx in 0..frag_count_u16 {
        let start = (idx as usize) * max_plain;
        let end = (start + max_plain).min(encoded.len());
        let chunk = &encoded[start..end];
        let header = MediaHeader {
            kind: PacketKind::VideoFragment,
            codec: codec.to_wire(),
            flags,
            temporal_id,
            sender_id,
            frame_id,
            frag_idx: idx,
            frag_count: frag_count_u16,
            timestamp_us,
        };
        let dg = if let Some(cipher) = e2ee {
            let ct = cipher.encrypt_media(&header, chunk)?;
            encode_datagram(&header, &ct)
        } else {
            encode_datagram(&header, chunk)
        };
        out.push(dg);
    }
    Ok(out)
}

pub struct ReassembledFrame {
    pub frame_id: u32,
    pub codec: VideoCodec,
    pub is_keyframe: bool,
    pub low_layer: bool,
    pub temporal_id: u8,
    pub timestamp_us: u64,
    pub data: Vec<u8>,
}

struct PartialFrame {
    codec: VideoCodec,
    is_keyframe: bool,
    low_layer: bool,
    temporal_id: u8,
    timestamp_us: u64,
    frag_count: usize,
    received: usize,
    created: Instant,
    parts: Vec<Option<Vec<u8>>>,
}

/// Reassembles fragmented video datagrams per sender and tracks loss / FPS / bitrate.
pub struct FrameReassembler {
    partials: HashMap<u32, PartialFrame>,
    last_completed_frame: Option<u32>,
    last_completed_at: Option<Instant>,
    pub completed_frames: u64,
    pub dropped_frames: u64,
    pub bytes_received: u64,
    window_start: Instant,
    window_frames: u64,
    window_bytes: u64,
    pub current_fps: f32,
    pub current_kbps: u32,
}

impl Default for FrameReassembler {
    fn default() -> Self {
        Self {
            partials: HashMap::new(),
            last_completed_frame: None,
            last_completed_at: None,
            completed_frames: 0,
            dropped_frames: 0,
            bytes_received: 0,
            window_start: Instant::now(),
            window_frames: 0,
            window_bytes: 0,
            current_fps: 0.0,
            current_kbps: 0,
        }
    }
}

impl FrameReassembler {
    pub fn push(&mut self, header: &MediaHeader, payload: &[u8]) -> Option<ReassembledFrame> {
        let now = Instant::now();
        self.bytes_received += payload.len() as u64;
        self.window_bytes += payload.len() as u64;

        // Prune stale incomplete frames (>600ms old — tolerant of 130ms+ RTT bursts).
        let before = self.partials.len();
        self.partials
            .retain(|_, pf| now.duration_since(pf.created) < Duration::from_millis(600));
        if self.partials.len() < before {
            self.dropped_frames += (before - self.partials.len()) as u64;
        }

        // Always allow keyframes after stream restart / encoder switch (or after >2s idle).
        let idle_reset = self
            .last_completed_at
            .is_some_and(|t| now.duration_since(t) > Duration::from_secs(2));
        if let Some(last) = self.last_completed_frame {
            if !header.is_keyframe()
                && !idle_reset
                && header.frame_id <= last
                && last.wrapping_sub(header.frame_id) < 10_000
            {
                return None;
            }
        }

        let frag_count = header.frag_count.max(1) as usize;
        let frag_idx = header.frag_idx as usize;
        if frag_idx >= frag_count {
            return None;
        }

        let codec = VideoCodec::from_wire(header.codec).unwrap_or(VideoCodec::H264);
        let entry = self.partials.entry(header.frame_id).or_insert_with(|| PartialFrame {
            codec,
            is_keyframe: header.is_keyframe(),
            low_layer: header.is_low_layer(),
            temporal_id: header.temporal_id,
            timestamp_us: header.timestamp_us,
            frag_count,
            received: 0,
            created: now,
            parts: vec![None; frag_count],
        });

        if entry.parts.len() != frag_count {
            return None;
        }
        if entry.parts[frag_idx].is_none() {
            entry.parts[frag_idx] = Some(payload.to_vec());
            entry.received += 1;
        }

        if entry.received == entry.frag_count {
            let pf = self.partials.remove(&header.frame_id)?;
            let total: usize = pf.parts.iter().filter_map(|p| p.as_ref()).map(|v| v.len()).sum();
            let mut data = Vec::with_capacity(total);
            for part in pf.parts.into_iter().flatten() {
                data.extend_from_slice(&part);
            }
            self.last_completed_frame = Some(header.frame_id);
            self.last_completed_at = Some(now);
            self.completed_frames += 1;
            self.window_frames += 1;

            let dt = now.duration_since(self.window_start).as_secs_f32();
            if dt >= 0.5 {
                self.current_fps = self.window_frames as f32 / dt;
                self.current_kbps = ((self.window_bytes as f32 * 8.0) / 1000.0 / dt) as u32;
                self.window_frames = 0;
                self.window_bytes = 0;
                self.window_start = now;
            }

            return Some(ReassembledFrame {
                frame_id: header.frame_id,
                codec: pf.codec,
                is_keyframe: pf.is_keyframe,
                low_layer: pf.low_layer,
                temporal_id: pf.temporal_id,
                timestamp_us: pf.timestamp_us,
                data,
            });
        }

        None
    }
}
