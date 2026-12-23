use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::RngExt;
use sha2::{Digest, Sha256};

const PBKDF2_ITERS: u32 = 100_000;

/// Pure-Rust HMAC-SHA256 (zero extra crate dependencies).
fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k_block = [0u8; 64];
    if key.len() > 64 {
        let hashed: [u8; 32] = Sha256::digest(key).into();
        k_block[..32].copy_from_slice(&hashed);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut i_pad = [0x36u8; 64];
    let mut o_pad = [0x5cu8; 64];
    for i in 0..64 {
        i_pad[i] ^= k_block[i];
        o_pad[i] ^= k_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(i_pad);
    inner.update(data);
    let inner_hash: [u8; 32] = inner.finalize().into();

    let mut outer = Sha256::new();
    outer.update(o_pad);
    outer.update(inner_hash);
    outer.finalize().into()
}

/// Pure-Rust PBKDF2-HMAC-SHA256 (32-byte derived key).
fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut salt_block = Vec::with_capacity(salt.len() + 4);
    salt_block.extend_from_slice(salt);
    salt_block.extend_from_slice(&1u32.to_be_bytes());

    let mut u = hmac_sha256(password, &salt_block);
    let mut acc = u;
    for _ in 1..iterations {
        u = hmac_sha256(password, &u);
        for i in 0..32 {
            acc[i] ^= u[i];
        }
    }
    acc
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Hash a password using PBKDF2-HMAC-SHA256 with a 16-byte random salt.
/// Encoded format: `pbkdf2_sha256$<iters>$<b64_salt>$<b64_dk>`.
pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    rand::rng().fill(&mut salt);
    let dk = pbkdf2_hmac_sha256(password.as_bytes(), &salt, PBKDF2_ITERS);
    format!(
        "pbkdf2_sha256${PBKDF2_ITERS}${}${}",
        URL_SAFE_NO_PAD.encode(salt),
        URL_SAFE_NO_PAD.encode(dk)
    )
}

/// Constant-time password verification against a stored `pbkdf2_sha256$...` hash.
pub fn verify_password(password: &str, stored: &str) -> bool {
    let mut parts = stored.split('$');
    if parts.next() != Some("pbkdf2_sha256") {
        return false;
    }
    let Some(iters) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    let Some(salt) = parts
        .next()
        .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
    else {
        return false;
    };
    let Some(expected) = parts
        .next()
        .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
    else {
        return false;
    };
    if iters < 1_000 || iters > 1_000_000 || expected.len() != 32 {
        return false;
    }
    let derived = pbkdf2_hmac_sha256(password.as_bytes(), &salt, iters);
    ct_eq(&derived, &expected)
}

/// Generate a cryptographically random 6-digit verification code (`000000`–`999999`).
pub fn generate_6_digit_code() -> String {
    let n: u32 = rand::rng().random_range(0..1_000_000);
    format!("{n:06}")
}

/// Generate a 256-bit URL-safe bearer session token.
pub fn generate_session_token() -> String {
    let mut raw = [0u8; 32];
    rand::rng().fill(&mut raw);
    URL_SAFE_NO_PAD.encode(raw)
}

/// Normalize & validate an email address.
pub fn normalize_email(raw: &str) -> Result<String, &'static str> {
    let email = raw.trim().to_ascii_lowercase();
    if email.len() < 5 || email.len() > 160 || email.contains(char::is_whitespace) {
        return Err("Please enter a valid email address.");
    }
    let Some((local, domain)) = email.split_once('@') else {
        return Err("Email must include '@'.");
    };
    if local.is_empty() || domain.len() < 3 || !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.') {
        return Err("Please enter a valid email domain (e.g. name@gmail.com).");
    }
    Ok(email)
}

/// Validate a display username.
pub fn normalize_username(raw: &str) -> Result<String, &'static str> {
    let u = raw.trim();
    if u.len() < 2 || u.len() > 28 {
        return Err("Username must be between 2 and 28 characters.");
    }
    if u.chars().any(|c| c.is_control()) {
        return Err("Username contains invalid characters.");
    }
    Ok(u.to_string())
}

/// Validate password strength.
pub fn validate_password(raw: &str) -> Result<(), &'static str> {
    if raw.len() < 6 {
        return Err("Password must be at least 6 characters.");
    }
    if raw.len() > 128 {
        return Err("Password is too long (max 128 characters).");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_and_verify_roundtrip() {
        let h = hash_password("KillaKiwi2026!");
        assert!(verify_password("KillaKiwi2026!", &h));
        assert!(!verify_password("wrong-pass", &h));
    }

    #[test]
    fn code_and_email_validation() {
        let c = generate_6_digit_code();
        assert_eq!(c.len(), 6);
        assert!(c.chars().all(|ch| ch.is_ascii_digit()));
        assert_eq!(normalize_email("  Alex@Gmail.com ").unwrap(), "alex@gmail.com");
        assert!(normalize_email("not-an-email").is_err());
    }
}
