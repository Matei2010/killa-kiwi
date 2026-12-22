use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};
use hkdf::Hkdf;
use rand::RngExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use x25519_dalek::{PublicKey, StaticSecret};

use crate::media_packet::{MediaHeader, MEDIA_HEADER_LEN};

pub const E2EE_TAG_LEN: usize = 16;
pub const CHAT_NONCE_LEN: usize = 12;

#[derive(Debug, Error)]
pub enum E2eeError {
    #[error("encryption failed")]
    EncryptFailed,
    #[error("decryption failed (wrong key or tampered packet)")]
    DecryptFailed,
    #[error("ciphertext too short")]
    TooShort,
    #[error("key derivation failed")]
    KeyDerivation,
}

/// Long-lived per-session X25519 identity keypair used for E2EE room key exchange.
pub struct IdentityKeyPair {
    secret: StaticSecret,
    public: PublicKey,
}

impl IdentityKeyPair {
    pub fn generate() -> Self {
        let secret = StaticSecret::random();
        let public = PublicKey::from(&secret);
        Self { secret, public }
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        self.public.to_bytes()
    }

    pub fn diffie_hellman(&self, peer_public: &[u8; 32]) -> [u8; 32] {
        let pk = PublicKey::from(*peer_public);
        self.secret.diffie_hellman(&pk).to_bytes()
    }

    /// Short human-readable safety fingerprint (e.g. `A4F1-90CD-33B2-E711`).
    pub fn safety_fingerprint(&self) -> String {
        fingerprint_of_bytes(&self.public_bytes())
    }
}

pub fn fingerprint_of_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let hash = hasher.finalize();
    format!(
        "{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}",
        hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7]
    )
}

/// Wrapped room key sent peer-to-peer over the server (server cannot decrypt it).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyEnvelope {
    pub from_user: u32,
    pub to_user: u32,
    pub sender_pubkey: [u8; 32],
    pub epoch: u32,
    pub wrapped_key_b64: String,
}

/// Symmetric ChaCha20-Poly1305 room cipher for E2EE voice, video, and chat.
///
/// Media packets use a deterministic 12-byte nonce `(epoch | frame_id | frag_idx | kind)`
/// so zero extra nonce bytes are added on the wire, and bind the 24-byte unencrypted
/// `MediaHeader` as AEAD Additional Authenticated Data (AAD) so an untrusted SFU cannot
/// forge sender IDs, timestamps, or layer flags.
#[derive(Clone)]
pub struct RoomCipher {
    epoch: u32,
    raw_key: [u8; 32],
    cipher: ChaCha20Poly1305,
}

impl RoomCipher {
    pub fn from_raw_key(epoch: u32, key: [u8; 32]) -> Self {
        let cipher = ChaCha20Poly1305::new(&Key::from(key));
        Self {
            epoch,
            raw_key: key,
            cipher,
        }
    }

    pub fn generate_random(epoch: u32) -> Self {
        let mut key = [0u8; 32];
        rand::rng().fill(&mut key);
        Self::from_raw_key(epoch, key)
    }

    /// Derive a deterministic room key from a shared secret (e.g., invite token + room salt)
    /// so joining members can also bootstrap E2EE immediately before pairwise rekeying.
    pub fn derive_from_secret(secret: &[u8], info: &[u8], epoch: u32) -> Result<Self, E2eeError> {
        let hk = Hkdf::<Sha256>::new(Some(b"killa-kiwi-e2ee-v1"), secret);
        let mut okm = [0u8; 32];
        hk.expand(info, &mut okm)
            .map_err(|_| E2eeError::KeyDerivation)?;
        Ok(Self::from_raw_key(epoch, okm))
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    pub fn raw_key(&self) -> &[u8; 32] {
        &self.raw_key
    }

    pub fn fingerprint(&self) -> String {
        fingerprint_of_bytes(&self.raw_key)
    }

    /// Wrap this room key for a specific peer using X25519 DH + HKDF + ChaCha20-Poly1305.
    pub fn wrap_for_peer(
        &self,
        my_keys: &IdentityKeyPair,
        my_id: u32,
        peer_id: u32,
        peer_pubkey: &[u8; 32],
    ) -> Result<KeyEnvelope, E2eeError> {
        let shared = my_keys.diffie_hellman(peer_pubkey);
        let wrap_cipher = Self::derive_from_secret(&shared, b"killa-key-wrap", self.epoch)?;
        let ct = wrap_cipher.encrypt_chat(&self.raw_key)?;
        Ok(KeyEnvelope {
            from_user: my_id,
            to_user: peer_id,
            sender_pubkey: my_keys.public_bytes(),
            epoch: self.epoch,
            wrapped_key_b64: URL_SAFE_NO_PAD.encode(ct),
        })
    }

    /// Unwrap a peer-sent room key envelope.
    pub fn unwrap_from_peer(my_keys: &IdentityKeyPair, env: &KeyEnvelope) -> Result<Self, E2eeError> {
        let shared = my_keys.diffie_hellman(&env.sender_pubkey);
        let wrap_cipher = Self::derive_from_secret(&shared, b"killa-key-wrap", env.epoch)?;
        let ct = URL_SAFE_NO_PAD
            .decode(&env.wrapped_key_b64)
            .map_err(|_| E2eeError::DecryptFailed)?;
        let key_bytes = wrap_cipher.decrypt_chat(&ct)?;
        if key_bytes.len() != 32 {
            return Err(E2eeError::DecryptFailed);
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&key_bytes);
        Ok(Self::from_raw_key(env.epoch, arr))
    }

    #[inline]
    fn media_nonce(&self, header: &MediaHeader) -> [u8; 12] {
        let mut n = [0u8; 12];
        n[0..4].copy_from_slice(&header.sender_id.to_le_bytes());
        n[4..8].copy_from_slice(&header.frame_id.to_le_bytes());
        n[8..10].copy_from_slice(&header.frag_idx.to_le_bytes());
        let kind_epoch = ((self.epoch & 0x0FFF) << 4) | ((header.kind as u32) & 0x0F);
        n[10..12].copy_from_slice(&(kind_epoch as u16).to_le_bytes());
        n
    }

    /// Encrypt a media payload binding the 24-byte `MediaHeader` as AAD.
    pub fn encrypt_media(&self, header: &MediaHeader, plaintext: &[u8]) -> Result<Vec<u8>, E2eeError> {
        let nonce_bytes = self.media_nonce(header);
        let nonce = Nonce::from(nonce_bytes);
        let aad: [u8; MEDIA_HEADER_LEN] = header.to_bytes();
        self.cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| E2eeError::EncryptFailed)
    }

    /// Decrypt and authenticate a media payload against the 24-byte `MediaHeader`.
    pub fn decrypt_media(&self, header: &MediaHeader, ciphertext: &[u8]) -> Result<Vec<u8>, E2eeError> {
        let nonce_bytes = self.media_nonce(header);
        let nonce = Nonce::from(nonce_bytes);
        let aad: [u8; MEDIA_HEADER_LEN] = header.to_bytes();
        self.cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| E2eeError::DecryptFailed)
    }

    /// Encrypt a chat message with a fresh random 12-byte nonce prepended.
    pub fn encrypt_chat(&self, plaintext: &[u8]) -> Result<Vec<u8>, E2eeError> {
        let mut nonce_bytes = [0u8; CHAT_NONCE_LEN];
        rand::rng().fill(&mut nonce_bytes);
        let nonce = Nonce::from(nonce_bytes);
        let ct = self
            .cipher
            .encrypt(&nonce, plaintext)
            .map_err(|_| E2eeError::EncryptFailed)?;
        let mut out = Vec::with_capacity(CHAT_NONCE_LEN + ct.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// Decrypt a chat message whose first 12 bytes are the random nonce.
    pub fn decrypt_chat(&self, blob: &[u8]) -> Result<Vec<u8>, E2eeError> {
        if blob.len() < CHAT_NONCE_LEN + E2EE_TAG_LEN {
            return Err(E2eeError::TooShort);
        }
        let (nonce_bytes, ct) = blob.split_at(CHAT_NONCE_LEN);
        let mut na = [0u8; CHAT_NONCE_LEN];
        na.copy_from_slice(nonce_bytes);
        let nonce = Nonce::from(na);
        self.cipher
            .decrypt(&nonce, ct)
            .map_err(|_| E2eeError::DecryptFailed)
    }

    pub fn encrypt_chat_b64(&self, text: &str) -> Result<String, E2eeError> {
        Ok(URL_SAFE_NO_PAD.encode(self.encrypt_chat(text.as_bytes())?))
    }

    pub fn decrypt_chat_b64(&self, b64: &str) -> Result<String, E2eeError> {
        let raw = URL_SAFE_NO_PAD
            .decode(b64)
            .map_err(|_| E2eeError::DecryptFailed)?;
        let plain = self.decrypt_chat(&raw)?;
        String::from_utf8(plain).map_err(|_| E2eeError::DecryptFailed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_packet::{FLAG_E2EE, FLAG_KEYFRAME, PacketKind};

    #[test]
    fn e2ee_media_roundtrip_and_tamper_rejection() {
        let alice = IdentityKeyPair::generate();
        let bob = IdentityKeyPair::generate();
        let room = RoomCipher::generate_random(1);

        let env = room.wrap_for_peer(&alice, 1, 2, &bob.public_bytes()).unwrap();
        let bob_room = RoomCipher::unwrap_from_peer(&bob, &env).unwrap();
        assert_eq!(room.fingerprint(), bob_room.fingerprint());

        let header = MediaHeader {
            kind: PacketKind::VideoFragment,
            codec: 2,
            flags: FLAG_E2EE | FLAG_KEYFRAME,
            temporal_id: 0,
            sender_id: 1,
            frame_id: 77,
            frag_idx: 0,
            frag_count: 1,
            timestamp_us: 123_456,
        };
        let msg = b"secret 120fps frame bytes";
        let ct = room.encrypt_media(&header, msg).unwrap();
        let pt = bob_room.decrypt_media(&header, &ct).unwrap();
        assert_eq!(pt, msg);

        // Tampering with the unencrypted header (e.g. spoofing sender_id) must fail auth!
        let mut tampered = header;
        tampered.sender_id = 99;
        assert!(bob_room.decrypt_media(&tampered, &ct).is_err());
    }

    #[test]
    fn e2ee_chat_roundtrip() {
        let room = RoomCipher::derive_from_secret(b"invite-secret", b"killa-chat", 1).unwrap();
        let ct = room.encrypt_chat_b64("killa kiwi 120fps").unwrap();
        assert_ne!(ct, "killa kiwi 120fps");
        let pt = room.decrypt_chat_b64(&ct).unwrap();
        assert_eq!(pt, "killa kiwi 120fps");
    }
}
