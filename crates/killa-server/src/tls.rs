use anyhow::{Context, Result};
use quinn::{congestion, Endpoint, ServerConfig, TransportConfig};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use killa_protocol::{sha256_bytes, QUIC_ALPN};

pub struct ServerTlsMaterial {
    pub server_config: ServerConfig,
    pub cert_der: Vec<u8>,
    pub cert_pin: [u8; 32],
}

/// Load or generate a persistent Ed25519 self-signed certificate inside `data_dir`.
/// Clients pin the SHA-256 hash of `cert.der` from the `killa://` invite link.
pub fn load_or_generate_tls(data_dir: &Path) -> Result<ServerTlsMaterial> {
    std::fs::create_dir_all(data_dir).context("create data_dir")?;
    let cert_path = data_dir.join("server_cert.der");
    let key_path = data_dir.join("server_key.der");

    let (cert_der, key_der) = if cert_path.exists() && key_path.exists() {
        let cert = std::fs::read(&cert_path).context("read server_cert.der")?;
        let key = std::fs::read(&key_path).context("read server_key.der")?;
        (cert, key)
    } else {
        let certified = rcgen::generate_simple_self_signed(vec![
            "killa-kiwi.local".to_string(),
            "localhost".to_string(),
            "127.0.0.1".to_string(),
        ])
        .context("generate self-signed Ed25519 cert")?;
        let cert = certified.cert.der().to_vec();
        let key = certified.signing_key.serialize_der();
        std::fs::write(&cert_path, &cert).context("write server_cert.der")?;
        std::fs::write(&key_path, &key).context("write server_key.der")?;
        (cert, key)
    };

    let cert_pin = sha256_bytes(&cert_der);

    let cert_chain = vec![CertificateDer::from(cert_der.clone())];
    let priv_key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der));

    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls_cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .context("tls protocol versions")?
        .with_no_client_auth()
        .with_single_cert(cert_chain, priv_key)
        .context("install server cert")?;
    tls_cfg.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    tls_cfg.max_early_data_size = 0;

    let quic_crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls_cfg)
        .context("build quic rustls server config")?;
    let mut server_config = ServerConfig::with_crypto(Arc::new(quic_crypto));

    let mut transport = TransportConfig::default();
    transport.initial_mtu(1200);
    transport.mtu_discovery_config(None);
    transport.max_concurrent_bidi_streams(64u32.into());
    transport.max_concurrent_uni_streams(64u32.into());
    transport.keep_alive_interval(Some(Duration::from_secs(4)));
    transport.max_idle_timeout(Some(Duration::from_secs(30).try_into()?));
    // Strictly bounded datagram buffers (256 KiB send / 512 KiB recv) so congested links drop
    // stale video frames immediately instead of building a multi-second bufferbloat backlog!
    transport.datagram_receive_buffer_size(Some(512 * 1024));
    transport.datagram_send_buffer_size(256 * 1024);
    transport.send_window(32 * 1024 * 1024);
    transport.receive_window((16 * 1024 * 1024u32).into());
    transport.stream_receive_window((8 * 1024 * 1024u32).into());
    transport.congestion_controller_factory(Arc::new(congestion::BbrConfig::default()));

    server_config.transport_config(Arc::new(transport));

    Ok(ServerTlsMaterial {
        server_config,
        cert_der,
        cert_pin,
    })
}

pub fn bind_quic_endpoint(bind_addr: SocketAddr, server_config: ServerConfig) -> Result<Endpoint> {
    Endpoint::server(server_config, bind_addr).with_context(|| format!("bind UDP {bind_addr}"))
}
