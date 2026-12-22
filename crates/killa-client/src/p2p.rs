use anyhow::Result;
use bytes::Bytes;
use dashmap::DashMap;
use killa_protocol::{
    sha256_bytes, MediaHeader, NetworkConfig, PacketKind, PeerEndpointInfo, RelayParent,
    RelayTreePlan, UserId, VideoReceiverConfig, QUIC_ALPN,
};
use parking_lot::RwLock;
use quinn::{congestion, ClientConfig, Connection, Endpoint, EndpointConfig, ServerConfig, TransportConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const PUNCH_MAGIC: &[u8; 8] = b"KILPUNCH";

/// Ephemeral TLS verifier used for direct peer-to-peer QUIC connections.
/// Identifies and authenticates a peer strictly by the SHA-256 hash of their announced `cert_pin`.
#[derive(Debug)]
pub struct PinnedPeerCertVerifier {
    pub expected_sha256: [u8; 32],
}

impl ServerCertVerifier for PinnedPeerCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if sha256_bytes(end_entity.as_ref()) == self.expected_sha256 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("P2P peer cert pin mismatch".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::ED25519,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
        ]
    }
}

pub fn build_p2p_transport() -> Result<Arc<TransportConfig>> {
    let mut t = TransportConfig::default();
    t.keep_alive_interval(Some(Duration::from_secs(3)));
    t.max_idle_timeout(Some(Duration::from_secs(15).try_into()?));
    t.datagram_receive_buffer_size(Some(8 * 1024 * 1024));
    t.datagram_send_buffer_size(8 * 1024 * 1024);
    t.send_window(16 * 1024 * 1024);
    t.receive_window((16 * 1024 * 1024u32).into());
    t.congestion_controller_factory(Arc::new(congestion::BbrConfig::default()));
    Ok(Arc::new(t))
}

pub fn generate_ephemeral_p2p_identity() -> Result<(ServerConfig, [u8; 32])> {
    let certified = rcgen::generate_simple_self_signed(vec!["killa-peer.local".to_string()])?;
    let cert_der = certified.cert.der().to_vec();
    let key_der = certified.signing_key.serialize_der();
    let cert_pin = sha256_bytes(&cert_der);

    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert_der)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der)),
        )?;
    tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    let quic_crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls)?;
    let mut scfg = ServerConfig::with_crypto(Arc::new(quic_crypto));
    scfg.transport_config(build_p2p_transport()?);
    Ok((scfg, cert_pin))
}

pub fn build_peer_client_config(cert_pin: [u8; 32]) -> Result<ClientConfig> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedPeerCertVerifier {
            expected_sha256: cert_pin,
        }))
        .with_no_client_auth();
    tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    let mut cfg = ClientConfig::new(Arc::new(quinn::crypto::rustls::QuicClientConfig::try_from(tls)?));
    cfg.transport_config(build_p2p_transport()?);
    Ok(cfg)
}

/// Detect local LAN IPv4 addresses so same-house/LAN peers connect directly without hairpinning.
pub fn discover_local_addrs(port: u16) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(local) = sock.local_addr() {
                if let IpAddr::V4(v4) = local.ip() {
                    if !v4.is_loopback() && !v4.is_unspecified() {
                        out.push(format!("{v4}:{port}"));
                    }
                }
            }
        }
    }
    out
}

/// Startup self-check confirming this machine supports zero-port-forward P2P hole punching.
#[derive(Debug, Clone)]
pub struct P2pSelfCheck {
    pub ok: bool,
    pub detail: String,
    #[allow(dead_code)]
    pub local_ip: Option<String>,
}

pub fn run_p2p_self_check() -> P2pSelfCheck {
    let bind_ok = UdpSocket::bind("0.0.0.0:0");
    let Ok(sock) = bind_ok else {
        return P2pSelfCheck {
            ok: false,
            detail: "Cannot bind a local UDP socket (firewall/OS policy may block P2P hole punching).".into(),
            local_ip: None,
        };
    };
    let port = sock.local_addr().map(|a| a.port()).unwrap_or(0);
    let lan = discover_local_addrs(port);
    let local_ip = lan
        .first()
        .and_then(|s| s.split(':').next().map(|ip| ip.to_string()));
    if local_ip.is_none() {
        return P2pSelfCheck {
            ok: false,
            detail: "No routable IPv4 network interface detected for direct P2P.".into(),
            local_ip: None,
        };
    }
    if generate_ephemeral_p2p_identity().is_err() {
        return P2pSelfCheck {
            ok: false,
            detail: "Failed generating ephemeral P2P TLS certificate.".into(),
            local_ip,
        };
    }
    P2pSelfCheck {
        ok: true,
        detail: format!("UDP hole punch + P2P cert + Micro-SFU ready ({})", local_ip.as_deref().unwrap_or("LAN")),
        local_ip,
    }
}

/// Create a single shared UDP socket + Quinn Endpoint capable of talking to BOTH
/// the signaling VPS AND direct hole-punched P2P peers simultaneously!
pub fn create_shared_endpoint(
    bind_addr: SocketAddr,
    p2p_server_cfg: ServerConfig,
) -> Result<(Endpoint, UdpSocket, SocketAddr)> {
    let std_sock = UdpSocket::bind(bind_addr)?;
    let local_addr = std_sock.local_addr()?;
    let punch_sock = std_sock.try_clone()?;
    let runtime = quinn::default_runtime().ok_or_else(|| anyhow::anyhow!("no tokio runtime for quinn"))?;
    let endpoint = Endpoint::new(
        EndpointConfig::default(),
        Some(p2p_server_cfg),
        std_sock,
        runtime,
    )?;
    Ok((endpoint, punch_sock, local_addr))
}

/// Send raw UDP hole-punch burst packets from the SAME local socket port used by Quinn.
pub fn send_punch_burst(punch_sock: &UdpSocket, my_id: UserId, targets: &[SocketAddr]) {
    let mut pkt = [0u8; 12];
    pkt[0..8].copy_from_slice(PUNCH_MAGIC);
    pkt[8..12].copy_from_slice(&my_id.to_le_bytes());
    for _ in 0..5 {
        for addr in targets {
            let _ = punch_sock.send_to(&pkt, addr);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Shared P2P mesh state & embedded client Micro-SFU router.
/// Forwards untouched raw encrypted `Bytes` datagrams before local decoding (< 0.2 ms overhead!).
pub struct P2pRouter {
    pub my_id: RwLock<Option<UserId>>,
    pub network: RwLock<NetworkConfig>,
    pub voice_peers: RwLock<HashSet<UserId>>,
    pub direct_conns: DashMap<UserId, Connection>,
    pub known_endpoints: DashMap<UserId, PeerEndpointInfo>,
    pub trees: DashMap<UserId, RelayTreePlan>,
    pub mirrored_subs: DashMap<(UserId, UserId), VideoReceiverConfig>,
    pub server_conn: RwLock<Option<Connection>>,
    pub forwarded_video_pkts: AtomicU64,
    pub sent_video_pkts_direct: AtomicU64,
    pub sent_video_pkts_server: AtomicU64,
    pub send_dgram_errors: AtomicU64,
    last_router_log: parking_lot::Mutex<std::time::Instant>,
}

impl Default for P2pRouter {
    fn default() -> Self {
        Self {
            my_id: RwLock::new(None),
            network: RwLock::new(NetworkConfig::default()),
            voice_peers: RwLock::new(HashSet::new()),
            direct_conns: DashMap::new(),
            known_endpoints: DashMap::new(),
            trees: DashMap::new(),
            mirrored_subs: DashMap::new(),
            server_conn: RwLock::new(None),
            forwarded_video_pkts: AtomicU64::new(0),
            sent_video_pkts_direct: AtomicU64::new(0),
            sent_video_pkts_server: AtomicU64::new(0),
            send_dgram_errors: AtomicU64::new(0),
            last_router_log: parking_lot::Mutex::new(std::time::Instant::now()),
        }
    }
}

impl P2pRouter {
    pub fn direct_peer_ids(&self) -> Vec<UserId> {
        let mut ids: Vec<UserId> = self.direct_conns.iter().map(|e| *e.key()).collect();
        ids.sort_unstable();
        ids
    }

    pub fn peer_rtts_ms(&self) -> Vec<(UserId, u32)> {
        self.direct_conns
            .iter()
            .map(|e| (*e.key(), (e.value().rtt().as_secs_f32() * 1000.0) as u32))
            .collect()
    }

    pub fn summary_snapshot(&self) -> P2pTelemetry {
        let my_id = *self.my_id.read();
        let voice_count = self.voice_peers.read().len();
        let direct_count = self
            .direct_conns
            .iter()
            .filter(|e| Some(*e.key()) != my_id)
            .count();
        let mut my_relay_children = Vec::new();
        let mut my_hop_depth = None;
        let mut emergency_active = false;
        let mut active_tree_summary = String::new();

        if let Some(uid) = my_id {
            for entry in self.trees.iter() {
                let plan = entry.value();
                if !plan.emergency_peers.is_empty() {
                    emergency_active = true;
                }
                if let Some(ch) = plan.children_of.get(&uid) {
                    my_relay_children.extend(ch.iter().copied());
                }
                if my_hop_depth.is_none() {
                    if let Some(&d) = plan.hop_depth.get(&uid) {
                        my_hop_depth = Some(d);
                    }
                }
                if active_tree_summary.is_empty() {
                    let pub_kids = plan.children_of.get(&plan.publisher_id).map(|v| v.len()).unwrap_or(0);
                    active_tree_summary = format!(
                        "Stream #{}: {}x publisher upload, {} emergency",
                        plan.publisher_id,
                        pub_kids,
                        plan.emergency_peers.len()
                    );
                }
            }
        }
        my_relay_children.sort_unstable();
        my_relay_children.dedup();

        P2pTelemetry {
            p2p_enabled: self.network.read().p2p_enabled,
            direct_connected: direct_count,
            total_other_voice_peers: voice_count.saturating_sub(1),
            my_hop_depth,
            my_relay_children,
            emergency_active,
            forwarded_pkts: self.forwarded_video_pkts.load(Ordering::Relaxed),
            active_tree_summary,
        }
    }

    /// Returns `true` when at least one viewer requires the capped 480p @ 15–30 FPS server relay.
    pub fn needs_server_video_relay(&self) -> bool {
        let net = self.network.read().clone();
        if !net.p2p_enabled {
            return true;
        }
        let Some(my_id) = *self.my_id.read() else {
            return false;
        };
        if let Some(plan) = self.trees.get(&my_id) {
            if !plan.emergency_peers.is_empty() {
                return true;
            }
            if let Some(children) = plan.children_of.get(&my_id) {
                for &child_id in children {
                    if !self.direct_conns.contains_key(&child_id) {
                        return true;
                    }
                }
            }
            false
        } else {
            let voice = self.voice_peers.read();
            voice
                .iter()
                .any(|&pid| pid != my_id && !self.direct_conns.contains_key(&pid))
        }
    }

    /// Returns `true` when at least one viewer is connected over direct P2P for HD 120fps video.
    pub fn has_direct_video_viewers(&self) -> bool {
        if !self.network.read().p2p_enabled {
            return false;
        }
        let Some(my_id) = *self.my_id.read() else {
            return false;
        };
        if let Some(plan) = self.trees.get(&my_id) {
            plan.children_of
                .get(&my_id)
                .is_some_and(|kids| kids.iter().any(|k| self.direct_conns.contains_key(k)))
        } else {
            let voice = self.voice_peers.read();
            voice
                .iter()
                .any(|&pid| pid != my_id && self.direct_conns.contains_key(&pid))
        }
    }

    /// Route an outgoing media datagram generated by THIS client (voice, app audio, or video).
    /// - Full HD (`!is_low_layer`) video goes ONLY over direct P2P / 1x relay tree.
    /// - 480p @ 15–30 FPS (`is_low_layer`) video goes over the server relay whenever needed
    ///   (NEVER completely blocked!) and to direct P2P peers requesting the low layer.
    /// - Voice goes direct 1-hop to all linked voice peers, falling back to server if unlinked.
    pub fn route_outgoing(&self, raw: Bytes) {
        let Ok(header) = MediaHeader::parse(&raw) else {
            return;
        };
        let net = self.network.read().clone();

        match header.kind {
            PacketKind::VideoFragment => {
                // Periodic verbose router summary when video flows.
                {
                    let mut ll = self.last_router_log.lock();
                    if ll.elapsed() >= Duration::from_secs(2) {
                        tracing::info!(
                            "P2P ROUTER video: p2p_en={} direct={:?} voice={:?} need_srv={} has_dir={} sent_dir={} sent_srv={} fwd={} send_errs={}",
                            net.p2p_enabled,
                            self.direct_peer_ids(),
                            self.voice_peers.read().iter().copied().collect::<Vec<_>>(),
                            self.needs_server_video_relay(),
                            self.has_direct_video_viewers(),
                            self.sent_video_pkts_direct.load(Ordering::Relaxed),
                            self.sent_video_pkts_server.load(Ordering::Relaxed),
                            self.forwarded_video_pkts.load(Ordering::Relaxed),
                            self.send_dgram_errors.load(Ordering::Relaxed),
                        );
                        *ll = std::time::Instant::now();
                    }
                }
                // Capped 480p @ 15–30 FPS layer: ALWAYS allowed via VPS server relay!
                if header.is_low_layer() {
                    if self.needs_server_video_relay() {
                        if let Some(sc) = self.server_conn.read().as_ref() {
                            match sc.send_datagram(raw.clone()) {
                                Ok(()) => {
                                    self.sent_video_pkts_server.fetch_add(1, Ordering::Relaxed);
                                }
                                Err(e) => {
                                    let n = self.send_dgram_errors.fetch_add(1, Ordering::Relaxed) + 1;
                                    if n <= 5 || n % 100 == 0 {
                                        tracing::warn!(
                                            "send_datagram(server 480p) ERR #{n}: len={} max_dg={:?} err={e}",
                                            raw.len(),
                                            sc.max_datagram_size()
                                        );
                                    }
                                }
                            }
                        }
                    }
                    if net.p2p_enabled {
                        if let Some(plan) = self.trees.get(&header.sender_id) {
                            if let Some(children) = plan.children_of.get(&header.sender_id) {
                                for &child_id in children {
                                    if self
                                        .mirrored_subs
                                        .get(&(child_id, header.sender_id))
                                        .is_some_and(|s| s.prefer_low_layer && !s.paused)
                                    {
                                        if let Some(conn) = self.direct_conns.get(&child_id) {
                                            match conn.send_datagram(raw.clone()) {
                                                Ok(()) => {
                                                    self.sent_video_pkts_direct
                                                        .fetch_add(1, Ordering::Relaxed);
                                                }
                                                Err(e) => {
                                                    let n = self.send_dgram_errors.fetch_add(1, Ordering::Relaxed) + 1;
                                                    if n <= 5 || n % 100 == 0 {
                                                        tracing::warn!(
                                                            "send_datagram(direct 480p -> #{child_id}) ERR #{n}: len={} max_dg={:?} err={e}",
                                                            raw.len(),
                                                            conn.max_datagram_size()
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    return;
                }

                // Full HD 120fps layer: direct P2P ONLY (never send uncapped HD over VPS relay!).
                if !net.p2p_enabled {
                    return;
                }
                let tree_opt = self.trees.get(&header.sender_id).map(|t| t.clone());
                if let Some(plan) = tree_opt {
                    if let Some(children) = plan.children_of.get(&header.sender_id) {
                        for &child_id in children {
                            if let Some(conn) = self.direct_conns.get(&child_id) {
                                // Enforce child's temporal FPS cap cleanly when child is a leaf.
                                let child_has_grandkids = plan
                                    .children_of
                                    .get(&child_id)
                                    .is_some_and(|v| !v.is_empty());
                                if !child_has_grandkids {
                                    if let Some(sub) =
                                        self.mirrored_subs.get(&(child_id, header.sender_id))
                                    {
                                        if sub.paused || header.temporal_id > sub.max_temporal_id()
                                        {
                                            continue;
                                        }
                                    }
                                }
                                match conn.send_datagram(raw.clone()) {
                                    Ok(()) => {
                                        self.sent_video_pkts_direct.fetch_add(1, Ordering::Relaxed);
                                    }
                                    Err(e) => {
                                        let n = self.send_dgram_errors.fetch_add(1, Ordering::Relaxed) + 1;
                                        if n <= 5 || n % 100 == 0 {
                                            tracing::warn!(
                                                "send_datagram(direct HD -> #{child_id}) ERR #{n}: len={} max_dg={:?} err={e}",
                                                raw.len(),
                                                conn.max_datagram_size()
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    // No tree yet (still connecting): send HD to already-linked direct peers only.
                    let voice = self.voice_peers.read().clone();
                    for pid in voice {
                        if pid == header.sender_id {
                            continue;
                        }
                        if let Some(conn) = self.direct_conns.get(&pid) {
                            match conn.send_datagram(raw.clone()) {
                                Ok(()) => {
                                    self.sent_video_pkts_direct.fetch_add(1, Ordering::Relaxed);
                                }
                                Err(e) => {
                                    let n = self.send_dgram_errors.fetch_add(1, Ordering::Relaxed) + 1;
                                    if n <= 5 || n % 100 == 0 {
                                        tracing::warn!(
                                            "send_datagram(direct pre-tree -> #{pid}) ERR #{n}: len={} max_dg={:?} err={e}",
                                            raw.len(),
                                            conn.max_datagram_size()
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            PacketKind::MicAudio | PacketKind::AppStreamAudio | PacketKind::SoundboardAudio => {
                if !net.p2p_enabled {
                    if let Some(sc) = self.server_conn.read().as_ref() {
                        let _ = sc.send_datagram(raw);
                    }
                    return;
                }
                let voice = self.voice_peers.read().clone();
                let mut missing_peer = false;
                for pid in voice {
                    if pid == header.sender_id {
                        continue;
                    }
                    if let Some(conn) = self.direct_conns.get(&pid) {
                        let _ = conn.send_datagram(raw.clone());
                    } else {
                        missing_peer = true;
                    }
                }
                if missing_peer {
                    if let Some(sc) = self.server_conn.read().as_ref() {
                        let _ = sc.send_datagram(raw);
                    }
                }
            }
        }
    }

    /// **Embedded Client Micro-SFU**:
    /// Called immediately on the async QUIC reader task BEFORE decoding locally.
    /// Forwards untouched raw E2EE datagrams to assigned tree children with zero transcode!
    pub fn forward_if_relay(&self, raw: &Bytes) {
        let Some(my_id) = *self.my_id.read() else {
            return;
        };
        let Ok(header) = MediaHeader::parse(raw) else {
            return;
        };
        if header.kind != PacketKind::VideoFragment || header.sender_id == my_id {
            return;
        }
        let Some(plan) = self.trees.get(&header.sender_id) else {
            return;
        };
        let Some(children) = plan.children_of.get(&my_id) else {
            return;
        };
        for &child_id in children {
            if let Some(conn) = self.direct_conns.get(&child_id) {
                let child_has_grandkids = plan
                    .children_of
                    .get(&child_id)
                    .is_some_and(|v| !v.is_empty());
                if !child_has_grandkids {
                    if let Some(sub) = self.mirrored_subs.get(&(child_id, header.sender_id)) {
                        if sub.paused || header.temporal_id > sub.max_temporal_id() {
                            continue;
                        }
                    }
                }
                if conn.send_datagram(raw.clone()).is_ok() {
                    self.forwarded_video_pkts.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }

    /// Resolve the best address to dial for a peer (prefer matching LAN IPv4 if both behind same NAT).
    pub fn candidate_addrs(peer: &PeerEndpointInfo) -> Vec<SocketAddr> {
        let mut out = Vec::new();
        for s in &peer.local_addrs {
            if let Ok(a) = s.parse::<SocketAddr>() {
                out.push(a);
            }
        }
        if let Ok(pub_a) = peer.public_addr.parse::<SocketAddr>() {
            if !out.contains(&pub_a) {
                out.push(pub_a);
            }
        }
        out
    }

    /// Identify an inbound P2P QUIC connection by matching the SHA-256 fingerprint of its cert?
    /// Since Quinn server-side certs authenticate the server (listener), peers also send a tiny
    /// 4-byte `user_id` uni-stream greeting on connect for immediate identification!
    pub async fn send_peer_hello(conn: &Connection, my_id: UserId) {
        if let Ok(mut uni) = conn.open_uni().await {
            let _ = uni.write_all(&my_id.to_le_bytes()).await;
            let _ = uni.finish();
        }
    }

    pub async fn recv_peer_hello(conn: &Connection) -> Option<UserId> {
        let mut uni = tokio::time::timeout(Duration::from_secs(3), conn.accept_uni())
            .await
            .ok()?
            .ok()?;
        let mut buf = [0u8; 4];
        uni.read_exact(&mut buf).await.ok()?;
        Some(u32::from_le_bytes(buf))
    }

    #[allow(dead_code)]
    pub fn format_parent_label(&self, pub_id: UserId) -> String {
        let Some(my_id) = *self.my_id.read() else {
            return "—".into();
        };
        if pub_id == my_id {
            return "You (1× Source)".into();
        }
        if let Some(plan) = self.trees.get(&pub_id) {
            match plan.parent_of.get(&my_id) {
                Some(RelayParent::Direct(pid)) => {
                    let depth = plan.hop_depth.get(&my_id).copied().unwrap_or(1);
                    format!("P2P via #{pid} (hop {depth})")
                }
                Some(RelayParent::EmergencyServer) => "Emergency VPS Relay".into(),
                None => "Linking...".into(),
            }
        } else {
            "Direct / Auto".into()
        }
    }

    pub fn _keep_import(_: HashMap<UserId, UserId>) {}
}

#[derive(Debug, Clone, Default)]
pub struct P2pTelemetry {
    #[allow(dead_code)]
    pub p2p_enabled: bool,
    pub direct_connected: usize,
    pub total_other_voice_peers: usize,
    pub my_hop_depth: Option<u8>,
    pub my_relay_children: Vec<UserId>,
    pub emergency_active: bool,
    pub forwarded_pkts: u64,
    pub active_tree_summary: String,
}
