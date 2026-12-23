pub mod codec;
pub mod e2ee;
pub mod invite;
pub mod media_packet;
pub mod messages;

pub use codec::*;
pub use e2ee::*;
pub use invite::*;
pub use media_packet::*;
pub use messages::*;

/// Default UDP port for the single-port QUIC server.
pub const DEFAULT_PORT: u16 = 7777;

/// ALPN identifier negotiated between `killa-client` and `killa-server`.
pub const QUIC_ALPN: &[u8] = b"killa-kiwi/1";

/// Maximum size of a single control message frame (8 MiB).
pub const MAX_CONTROL_MSG_BYTES: usize = 8 * 1024 * 1024;

/// Safe maximum payload bytes per QUIC media datagram (980 + 24 = 1004B total;
/// fits cleanly inside every QUIC/PPPoE/DS-Lite MTU without silent TooLarge drops).
pub const MAX_MEDIA_FRAG_PAYLOAD: usize = 980;

/// Unique peer/user identifier assigned by the server on login.
pub type UserId = u32;

/// Unique channel identifier.
pub type ChannelId = u64;

/// Unique message identifier.
pub type MessageId = u64;

/// Built-in & customizable color themes for Killa Kiwi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemePreset {
    #[default]
    KillaKiwiDark,
    KillaDryLight,
    KillaEnergy,
    MidnightCyan,
    CyberCrimson,
    NordicFrost,
    VaporMint,
    Custom,
}

impl ThemePreset {
    pub fn all() -> &'static [ThemePreset] {
        &[
            ThemePreset::KillaKiwiDark,
            ThemePreset::KillaDryLight,
            ThemePreset::KillaEnergy,
            ThemePreset::MidnightCyan,
            ThemePreset::CyberCrimson,
            ThemePreset::NordicFrost,
            ThemePreset::VaporMint,
            ThemePreset::Custom,
        ]
    }
}

use serde::{Deserialize, Serialize};
