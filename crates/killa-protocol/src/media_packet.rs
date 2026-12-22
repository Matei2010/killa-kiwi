use bytes::{Buf, BufMut, Bytes, BytesMut};
use thiserror::Error;

/// Exact wire size of the unencrypted routing header carried on every media QUIC datagram.
/// Layout (24 bytes, little-endian):
/// - `[0]`      kind: u8
/// - `[1]`      codec: u8
/// - `[2]`      flags: u8
/// - `[3]`      temporal_id: u8
/// - `[4..8]`   sender_id: u32
/// - `[8..12]`  frame_id: u32
/// - `[12..14]` frag_idx: u16
/// - `[14..16]` frag_count: u16
/// - `[16..24]` timestamp_us: u64
pub const MEDIA_HEADER_LEN: usize = 24;

pub const FLAG_KEYFRAME: u8 = 1 << 0;
pub const FLAG_E2EE: u8 = 1 << 1;
pub const FLAG_LOW_LAYER: u8 = 1 << 2;
pub const FLAG_STEREO: u8 = 1 << 3;
pub const FLAG_SAVER_AUDIO: u8 = 1 << 4;
pub const FLAG_P2P_DIRECT: u8 = 1 << 5;
pub const FLAG_EMERGENCY_RELAY: u8 = 1 << 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketKind {
    MicAudio = 1,
    AppStreamAudio = 2,
    VideoFragment = 3,
    SoundboardAudio = 4,
}

impl PacketKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::MicAudio),
            2 => Some(Self::AppStreamAudio),
            3 => Some(Self::VideoFragment),
            4 => Some(Self::SoundboardAudio),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaHeader {
    pub kind: PacketKind,
    pub codec: u8,
    pub flags: u8,
    pub temporal_id: u8,
    pub sender_id: u32,
    pub frame_id: u32,
    pub frag_idx: u16,
    pub frag_count: u16,
    pub timestamp_us: u64,
}

impl MediaHeader {
    #[inline]
    pub fn is_keyframe(&self) -> bool {
        (self.flags & FLAG_KEYFRAME) != 0
    }

    #[inline]
    pub fn is_e2ee(&self) -> bool {
        (self.flags & FLAG_E2EE) != 0
    }

    #[inline]
    pub fn is_low_layer(&self) -> bool {
        (self.flags & FLAG_LOW_LAYER) != 0
    }

    #[inline]
    pub fn is_stereo(&self) -> bool {
        (self.flags & FLAG_STEREO) != 0
    }

    #[inline]
    pub fn is_saver_audio(&self) -> bool {
        (self.flags & FLAG_SAVER_AUDIO) != 0
    }

    pub fn to_bytes(&self) -> [u8; MEDIA_HEADER_LEN] {
        let mut buf = [0u8; MEDIA_HEADER_LEN];
        let mut w = &mut buf[..];
        w.put_u8(self.kind as u8);
        w.put_u8(self.codec);
        w.put_u8(self.flags);
        w.put_u8(self.temporal_id);
        w.put_u32_le(self.sender_id);
        w.put_u32_le(self.frame_id);
        w.put_u16_le(self.frag_idx);
        w.put_u16_le(self.frag_count);
        w.put_u64_le(self.timestamp_us);
        buf
    }

    pub fn parse(raw: &[u8]) -> Result<Self, PacketError> {
        if raw.len() < MEDIA_HEADER_LEN {
            return Err(PacketError::TooShort(raw.len()));
        }
        let mut r = &raw[..MEDIA_HEADER_LEN];
        let kind_byte = r.get_u8();
        let kind = PacketKind::from_u8(kind_byte).ok_or(PacketError::InvalidKind(kind_byte))?;
        let codec = r.get_u8();
        let flags = r.get_u8();
        let temporal_id = r.get_u8();
        let sender_id = r.get_u32_le();
        let frame_id = r.get_u32_le();
        let frag_idx = r.get_u16_le();
        let frag_count = r.get_u16_le();
        let timestamp_us = r.get_u64_le();
        Ok(Self {
            kind,
            codec,
            flags,
            temporal_id,
            sender_id,
            frame_id,
            frag_idx,
            frag_count,
            timestamp_us,
        })
    }
}

#[derive(Debug, Error)]
pub enum PacketError {
    #[error("media datagram too short: {0} bytes (expected >= 24)")]
    TooShort(usize),
    #[error("invalid media packet kind: {0}")]
    InvalidKind(u8),
}

/// Encode header + payload into a single contiguous `Bytes` datagram.
pub fn encode_datagram(header: &MediaHeader, payload: &[u8]) -> Bytes {
    let mut out = BytesMut::with_capacity(MEDIA_HEADER_LEN + payload.len());
    out.extend_from_slice(&header.to_bytes());
    out.extend_from_slice(payload);
    out.freeze()
}

/// Zero-copy decode of a `Bytes` datagram into `(MediaHeader, payload_slice)`.
pub fn decode_datagram(raw: Bytes) -> Result<(MediaHeader, Bytes), PacketError> {
    let header = MediaHeader::parse(&raw)?;
    let payload = raw.slice(MEDIA_HEADER_LEN..);
    Ok((header, payload))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_header_and_payload() {
        let header = MediaHeader {
            kind: PacketKind::VideoFragment,
            codec: 2,
            flags: FLAG_KEYFRAME | FLAG_E2EE | FLAG_LOW_LAYER,
            temporal_id: 2,
            sender_id: 42,
            frame_id: 1337,
            frag_idx: 3,
            frag_count: 10,
            timestamp_us: 987_654_321,
        };
        let payload = b"killa-kiwi-encrypted-bytes";
        let dg = encode_datagram(&header, payload);
        assert_eq!(dg.len(), MEDIA_HEADER_LEN + payload.len());
        let (parsed, body) = decode_datagram(dg).unwrap();
        assert_eq!(parsed, header);
        assert_eq!(&body[..], payload);
        assert!(parsed.is_keyframe());
        assert!(parsed.is_e2ee());
        assert!(parsed.is_low_layer());
        assert!(!parsed.is_stereo());
    }
}
