use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::DEFAULT_PORT;

#[derive(Debug, Error)]
pub enum InviteError {
    #[error("invite link must start with killa://")]
    BadScheme,
    #[error("invalid host:port in invite link")]
    BadHost,
    #[error("missing invite token")]
    MissingToken,
    #[error("missing or invalid SHA-256 certificate pin (#<base64url>)")]
    BadCertPin,
}

/// Self-contained zero-domain invite link with SHA-256 TLS certificate pinning:
/// `killa://<host>:<port>/<invite_token>#<cert_pin_base64url>`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteLink {
    pub host: String,
    pub port: u16,
    pub token: String,
    pub cert_pin: [u8; 32],
}

impl InviteLink {
    pub fn from_cert_der(host: impl Into<String>, port: u16, token: impl Into<String>, cert_der: &[u8]) -> Self {
        Self {
            host: host.into(),
            port,
            token: token.into(),
            cert_pin: sha256_bytes(cert_der),
        }
    }

    pub fn cert_pin_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.cert_pin)
    }

    pub fn format_url(&self) -> String {
        let host_disp = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!(
            "killa://{}:{}/{}#{}",
            host_disp,
            self.port,
            self.token,
            self.cert_pin_b64()
        )
    }

    pub fn parse(raw: &str) -> Result<Self, InviteError> {
        let trimmed = raw.trim();
        let rest = trimmed
            .strip_prefix("killa://")
            .ok_or(InviteError::BadScheme)?;

        let (before_hash, pin_b64) = rest.split_once('#').ok_or(InviteError::BadCertPin)?;
        let pin_vec = URL_SAFE_NO_PAD
            .decode(pin_b64.trim())
            .map_err(|_| InviteError::BadCertPin)?;
        if pin_vec.len() != 32 {
            return Err(InviteError::BadCertPin);
        }
        let mut cert_pin = [0u8; 32];
        cert_pin.copy_from_slice(&pin_vec);

        let (host_port, token) = before_hash
            .split_once('/')
            .ok_or(InviteError::MissingToken)?;
        if token.trim().is_empty() {
            return Err(InviteError::MissingToken);
        }

        let (host, port) = if let Some(after_open) = host_port.strip_prefix('[') {
            let (ipv6, rem) = after_open.split_once(']').ok_or(InviteError::BadHost)?;
            let port = if let Some(p) = rem.strip_prefix(':') {
                p.parse::<u16>().map_err(|_| InviteError::BadHost)?
            } else {
                DEFAULT_PORT
            };
            (ipv6.to_string(), port)
        } else if let Some((h, p)) = host_port.rsplit_once(':') {
            (
                h.to_string(),
                p.parse::<u16>().map_err(|_| InviteError::BadHost)?,
            )
        } else {
            (host_port.to_string(), DEFAULT_PORT)
        };

        if host.trim().is_empty() {
            return Err(InviteError::BadHost);
        }

        Ok(Self {
            host,
            port,
            token: token.trim().to_string(),
            cert_pin,
        })
    }
}

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_link_roundtrip() {
        let link = InviteLink::from_cert_der("195.201.10.5", 7777, "killa-abc123", b"fake-cert-der");
        let url = link.format_url();
        assert!(url.starts_with("killa://195.201.10.5:7777/killa-abc123#"));
        let parsed = InviteLink::parse(&url).unwrap();
        assert_eq!(parsed, link);
    }

    #[test]
    fn invite_link_ipv6() {
        let link = InviteLink::from_cert_der("::1", 7777, "local", b"cert");
        let url = link.format_url();
        let parsed = InviteLink::parse(&url).unwrap();
        assert_eq!(parsed.host, "::1");
        assert_eq!(parsed.port, 7777);
    }
}
