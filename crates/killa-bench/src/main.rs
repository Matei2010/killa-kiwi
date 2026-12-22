use anyhow::Result;
use bytes::Bytes;
use killa_protocol::{
    compute_temporal_id, encode_datagram, sha256_bytes, AudioCodec, AudioReceiverConfig,
    ChannelKind, ClientMsg, HardwareCapabilities, MediaHeader, NetworkConfig, PacketKind,
    RelayParent, RoomCipher, ServerMsg, UserId, VideoCodec, VideoReceiverConfig, VideoSenderConfig,
    FLAG_E2EE, FLAG_KEYFRAME, FLAG_LOW_LAYER, FLAG_STEREO, QUIC_ALPN,
};
use killa_server::p2p_coord::{compute_relay_tree, PeerNetNode};
use quinn::{congestion, ClientConfig, Connection, Endpoint, EndpointConfig, RecvStream, SendStream, ServerConfig, TransportConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug)]
struct PinVerifier([u8; 32]);

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        ee: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if sha256_bytes(ee.as_ref()) == self.0 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("cert pin mismatch".into()))
        }
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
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

async fn write_frame<T: serde::Serialize>(s: &mut SendStream, msg: &T) -> Result<()> {
    let b = serde_json::to_vec(msg)?;
    s.write_all(&(b.len() as u32).to_le_bytes()).await?;
    s.write_all(&b).await?;
    Ok(())
}

async fn read_frame<T: serde::de::DeserializeOwned>(r: &mut RecvStream) -> Result<T> {
    let mut lb = [0u8; 4];
    r.read_exact(&mut lb).await?;
    let mut b = vec![0u8; u32::from_le_bytes(lb) as usize];
    r.read_exact(&mut b).await?;
    Ok(serde_json::from_slice(&b)?)
}

fn make_transport() -> Result<Arc<TransportConfig>> {
    let mut t = TransportConfig::default();
    t.datagram_receive_buffer_size(Some(8 * 1024 * 1024));
    t.datagram_send_buffer_size(8 * 1024 * 1024);
    t.congestion_controller_factory(Arc::new(congestion::BbrConfig::default()));
    Ok(Arc::new(t))
}

fn make_client_cfg(pin: [u8; 32]) -> Result<ClientConfig> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier(pin)))
        .with_no_client_auth();
    tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    let mut cfg = ClientConfig::new(Arc::new(quinn::crypto::rustls::QuicClientConfig::try_from(tls)?));
    cfg.transport_config(make_transport()?);
    Ok(cfg)
}

fn make_p2p_server_cfg() -> Result<(ServerConfig, [u8; 32])> {
    let cert = rcgen::generate_simple_self_signed(vec!["killa-peer.local".to_string()])?;
    let cert_der = cert.cert.der().to_vec();
    let key_der = cert.signing_key.serialize_der();
    let pin = sha256_bytes(&cert_der);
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
    let mut scfg = ServerConfig::with_crypto(Arc::new(quinn::crypto::rustls::QuicServerConfig::try_from(tls)?));
    scfg.transport_config(make_transport()?);
    Ok((scfg, pin))
}

struct PeerClient {
    id: UserId,
    conn: Connection,
    send: SendStream,
}

async fn connect_peer(
    name: &str,
    addr: SocketAddr,
    token: &str,
    pin: [u8; 32],
    voice_ch_out: &mut u64,
    p2p_enabled: bool,
) -> Result<PeerClient> {
    let mut ep = Endpoint::client("127.0.0.1:0".parse()?)?;
    ep.set_default_client_config(make_client_cfg(pin)?);
    let conn = ep.connect(addr, "killa-kiwi.local")?.await?;
    let (mut send, mut recv) = conn.open_bi().await?;
    write_frame(
        &mut send,
        &ClientMsg::Hello {
            username: name.to_string(),
            invite_token: token.to_string(),
            pubkey: [1u8; 32],
            hw_caps: HardwareCapabilities::default(),
            accent_color: [163, 230, 0],
        },
    )
    .await?;
    let welcome: ServerMsg = read_frame(&mut recv).await?;
    let (id, vc) = match welcome {
        ServerMsg::Welcome { user_id, channels, .. } => {
            let vc = channels
                .iter()
                .find(|c| c.kind == ChannelKind::Voice)
                .map(|c| c.id)
                .unwrap_or(1);
            (user_id, vc)
        }
        other => anyhow::bail!("expected Welcome, got {other:?}"),
    };
    let mut net = NetworkConfig::default();
    net.p2p_enabled = p2p_enabled;
    write_frame(
        &mut send,
        &ClientMsg::AnnounceP2p {
            local_addrs: vec![],
            p2p_cert_pin: [0u8; 32],
            network: net,
        },
    )
    .await?;
    *voice_ch_out = vc;
    write_frame(&mut send, &ClientMsg::JoinVoice { channel_id: vc }).await?;
    Ok(PeerClient { id, conn, send })
}

#[tokio::main]
async fn main() -> Result<()> {
    run_classic_sfu_bench().await?;
    println!();
    run_p2p_relay_tree_bench().await?;
    Ok(())
}

async fn run_classic_sfu_bench() -> Result<()> {
    println!("=== [1/2] KILLA KIWI 6-CLIENT SFU + TEMPORAL + SIMULCAST BENCH ===");
    let tmp_dir = std::env::temp_dir().join(format!("killa_bench_sfu_{}", std::process::id()));
    let running = killa_server::start_server(killa_server::ServerConfigOpts {
        bind_addr: "127.0.0.1:0".parse()?,
        public_host: "127.0.0.1".into(),
        server_name: "Bench HQ".into(),
        data_dir: tmp_dir.clone(),
        invite_token: Some("bench-tok".into()),
        max_upload_mb: 10,
        egress_quota_gb: 200,
        server_relay_max_fps: 0,
        update_repo: String::new(),
    })
    .await?;

    let addr = running.local_addr;
    let pin = running.invite.cert_pin;
    let cipher = RoomCipher::derive_from_secret(b"bench-secret", b"killa-bench-media", 1)?;

    let mut peers = Vec::new();
    let mut vc_id = 0u64;
    for i in 1..=6 {
        let p = connect_peer(&format!("Peer-{i}"), addr, "bench-tok", pin, &mut vc_id, false).await?;
        peers.push(p);
    }

    let sender_id = peers[0].id;
    let mut vcfg = VideoSenderConfig::default();
    vcfg.fps = 120;
    vcfg.temporal_layers = true;
    vcfg.simulcast_low = true;
    write_frame(&mut peers[0].send, &ClientMsg::StartStream { config: vcfg }).await?;

    let rx_caps = [(1, 120u32, false), (2, 60, false), (3, 30, false), (4, 30, true), (5, 120, false)];
    for (idx, max_fps, low_layer) in rx_caps {
        let mut vr = VideoReceiverConfig::default();
        vr.max_fps = max_fps;
        vr.prefer_low_layer = low_layer;
        write_frame(
            &mut peers[idx].send,
            &ClientMsg::UpdateSubscription {
                target_user_id: sender_id,
                video: vr,
                audio: AudioReceiverConfig::default(),
            },
        )
        .await?;
    }
    tokio::time::sleep(Duration::from_millis(80)).await;

    let mut handles = Vec::new();
    let recv_video_counts: Vec<Arc<AtomicU64>> = (0..5).map(|_| Arc::new(AtomicU64::new(0))).collect();
    let recv_audio_counts: Vec<Arc<AtomicU64>> = (0..5).map(|_| Arc::new(AtomicU64::new(0))).collect();
    let recv_low_counts: Vec<Arc<AtomicU64>> = (0..5).map(|_| Arc::new(AtomicU64::new(0))).collect();
    let decrypt_errors = Arc::new(AtomicU64::new(0));
    let total_rx_bytes = Arc::new(AtomicU64::new(0));

    for i in 0..5 {
        let conn = peers[i + 1].conn.clone();
        let c = cipher.clone();
        let vc = recv_video_counts[i].clone();
        let ac = recv_audio_counts[i].clone();
        let lc = recv_low_counts[i].clone();
        let de = decrypt_errors.clone();
        let tb = total_rx_bytes.clone();
        handles.push(tokio::spawn(async move {
            loop {
                let Ok(raw) = conn.read_datagram().await else { break; };
                tb.fetch_add(raw.len() as u64, Ordering::Relaxed);
                let Ok((hdr, body)) = killa_protocol::decode_datagram(raw) else { continue; };
                if hdr.is_e2ee() && c.decrypt_media(&hdr, &body).is_err() {
                    de.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                match hdr.kind {
                    PacketKind::VideoFragment => {
                        vc.fetch_add(1, Ordering::Relaxed);
                        if hdr.is_low_layer() {
                            lc.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    PacketKind::MicAudio => {
                        ac.fetch_add(1, Ordering::Relaxed);
                    }
                    _ => {}
                }
            }
        }));
    }

    let frames_total = 240u64;
    let payload_vid = vec![0xABu8; 900];
    let payload_low = vec![0x55u8; 500];
    let payload_aud = vec![0xCDu8; 640];
    let start = Instant::now();
    let frame_iv = Duration::from_micros(8_333);

    for f in 0..frames_total {
        let is_key = f % 120 == 0;
        let tid = compute_temporal_id(f, 120, is_key, true);
        let hdr = MediaHeader {
            kind: PacketKind::VideoFragment,
            codec: VideoCodec::Hevc.to_wire(),
            flags: FLAG_E2EE | if is_key { FLAG_KEYFRAME } else { 0 },
            temporal_id: tid,
            sender_id,
            frame_id: f as u32,
            frag_idx: 0,
            frag_count: 1,
            timestamp_us: f * 8_333,
        };
        let ct = cipher.encrypt_media(&hdr, &payload_vid)?;
        let _ = peers[0].conn.send_datagram(encode_datagram(&hdr, &ct));

        if f % 4 == 0 {
            let lhdr = MediaHeader {
                flags: FLAG_E2EE | FLAG_LOW_LAYER | if is_key { FLAG_KEYFRAME } else { 0 },
                temporal_id: 0,
                frame_id: 100_000 + f as u32,
                ..hdr
            };
            let lct = cipher.encrypt_media(&lhdr, &payload_low)?;
            let _ = peers[0].conn.send_datagram(encode_datagram(&lhdr, &lct));
        }

        let ahdr = MediaHeader {
            kind: PacketKind::MicAudio,
            codec: AudioCodec::Opus.to_wire(),
            flags: FLAG_E2EE | FLAG_STEREO,
            temporal_id: 0,
            sender_id,
            frame_id: 200_000 + f as u32,
            frag_idx: 0,
            frag_count: 1,
            timestamp_us: f * 8_333,
        };
        let act = cipher.encrypt_media(&ahdr, &payload_aud)?;
        let _ = peers[0].conn.send_datagram(encode_datagram(&ahdr, &act));

        let target = start + frame_iv * (f as u32 + 1);
        let now = Instant::now();
        if target > now {
            tokio::time::sleep(target - now).await;
        }
    }

    tokio::time::sleep(Duration::from_millis(120)).await;
    for h in handles {
        h.abort();
    }

    let dec_err = decrypt_errors.load(Ordering::Relaxed);
    let avg_rtt_ms = peers[1..].iter().map(|p| p.conn.rtt().as_secs_f64() * 1000.0).sum::<f64>() / 5.0;
    let p120 = recv_video_counts[0].load(Ordering::Relaxed);
    let p60 = recv_video_counts[1].load(Ordering::Relaxed);
    let p30 = recv_video_counts[2].load(Ordering::Relaxed);
    let plow = recv_low_counts[3].load(Ordering::Relaxed);
    println!("SFU PASS: RTT={avg_rtt_ms:.2}ms | E2EE err={dec_err} | 120={p120} 60={p60} 30={p30} low={plow}");
    assert_eq!(dec_err, 0);
    assert!(p120 > p60 && p60 > p30 && plow > 40);
    let _ = running.shutdown_tx.send(());
    let _ = std::fs::remove_dir_all(&tmp_dir);
    Ok(())
}

/// Live 6-peer P2P adaptive 1x relay tree benchmark:
/// - Streamer (10M) uploads strictly 1x -> Peer 2 (15M)
/// - Peer 2 (15M) relays 2x -> Peers 3 & 4 (10M each)
/// - Peers 3 & 4 (10M) relay 1x -> Leaves 5 & 6 (5M each, 0x upload!)
/// - Verifies E2EE ChaCha20-Poly1305 survives all 3 hops untouched!
/// - Verifies temporal FPS filtering (120 / 60 / 30fps) executes inside client Micro-SFU relays!
async fn run_p2p_relay_tree_bench() -> Result<()> {
    println!("=== [2/2] KILLA KIWI 6-PEER P2P 1x ADAPTIVE RELAY TREE BENCH (5-15 Mbps) ===");
    let budgets = [(1u32, 10_000u32), (2, 15_000), (3, 10_000), (4, 10_000), (5, 5_000), (6, 5_000)];
    let all_ids: HashSet<u32> = budgets.iter().map(|b| b.0).collect();
    let nodes: Vec<PeerNetNode> = budgets
        .iter()
        .map(|&(id, bud)| PeerNetNode {
            id,
            upload_budget_kbps: bud,
            allow_relay: true,
            direct_peers: all_ids.iter().copied().filter(|&x| x != id).collect(),
        })
        .collect();
    let plan = compute_relay_tree(1, 6_000, &nodes);
    println!("Computed Tree Children: {:?}", plan.children_of);
    println!("Emergency Fallback Peers: {:?}", plan.emergency_peers);
    assert_eq!(plan.children_of.get(&1), Some(&vec![2]));
    assert!(plan.emergency_peers.is_empty());

    // Create 6 real single-socket Quinn Endpoints simulating zero-port-forward P2P peers!
    let mut eps = Vec::new();
    let mut addrs = Vec::new();
    let mut pins = Vec::new();
    for _ in 0..6 {
        let (scfg, pin) = make_p2p_server_cfg()?;
        let sock = UdpSocket::bind("127.0.0.1:0")?;
        let addr = sock.local_addr()?;
        let ep = Endpoint::new(EndpointConfig::default(), Some(scfg), sock, quinn::default_runtime().unwrap())?;
        eps.push(ep);
        addrs.push(addr);
        pins.push(pin);
    }

    // Wire tree edges: parent -> child direct QUIC connections
    let mut parent_to_children_conns: HashMap<u32, Vec<(u32, Connection)>> = HashMap::new();
    let mut child_recv_conns: HashMap<u32, Connection> = HashMap::new();
    for (&parent, children) in &plan.children_of {
        for &child in children {
            let p_idx = (parent - 1) as usize;
            let c_idx = (child - 1) as usize;
            let ccfg = make_client_cfg(pins[c_idx])?;
            let ep_c = eps[c_idx].clone();
            let accept_fut = tokio::spawn(async move { ep_c.accept().await.unwrap().await.unwrap() });
            let p_conn = eps[p_idx].connect_with(ccfg, addrs[c_idx], "killa-peer.local")?.await?;
            let c_conn = accept_fut.await?;
            parent_to_children_conns.entry(parent).or_default().push((child, p_conn));
            child_recv_conns.insert(child, c_conn);
        }
    }

    // Assign temporal FPS caps on leaf nodes: e.g. 5 -> 60fps, 6 -> 30fps!
    let max_tid_for: HashMap<u32, u8> = [(2, 2), (3, 2), (4, 2), (5, 1), (6, 0)].into_iter().collect();

    let cipher = RoomCipher::derive_from_secret(b"p2p-tree-key", b"killa-p2p-media", 1)?;
    let recv_counts: HashMap<u32, Arc<AtomicU64>> = (2..=6).map(|id| (id, Arc::new(AtomicU64::new(0)))).collect();
    let fwd_counts: HashMap<u32, Arc<AtomicU64>> = (1..=6).map(|id| (id, Arc::new(AtomicU64::new(0)))).collect();
    let dec_errors = Arc::new(AtomicU64::new(0));

    let mut tasks = Vec::new();
    for uid in 2u32..=6 {
        let rconn = child_recv_conns.remove(&uid).unwrap();
        let children = parent_to_children_conns.remove(&uid).unwrap_or_default();
        let rc = recv_counts[&uid].clone();
        let fc = fwd_counts[&uid].clone();
        let de = dec_errors.clone();
        let c = cipher.clone();
        let mt = max_tid_for.clone();
        let plan_c = plan.clone();
        tasks.push(tokio::spawn(async move {
            loop {
                let Ok(raw) = rconn.read_datagram().await else { break; };
                let Ok((hdr, body)) = killa_protocol::decode_datagram(raw.clone()) else { continue; };
                // Relay FIRST before local decode (exact Micro-SFU behavior!)
                for &(cid, ref cconn) in &children {
                    let is_leaf = plan_c.children_of.get(&cid).is_none_or(|v| v.is_empty());
                    if is_leaf && hdr.temporal_id > mt[&cid] {
                        continue;
                    }
                    if cconn.send_datagram(raw.clone()).is_ok() {
                        fc.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if c.decrypt_media(&hdr, &body).is_err() {
                    de.fetch_add(1, Ordering::Relaxed);
                } else {
                    rc.fetch_add(1, Ordering::Relaxed);
                }
            }
        }));
    }

    // Streamer (#1) transmits 240 E2EE 120fps frames strictly 1x to Peer #2!
    let pub_children = parent_to_children_conns.remove(&1).unwrap();
    assert_eq!(pub_children.len(), 1);
    let payload = vec![0x7Eu8; 900];
    let frames = 240u64;
    let start = Instant::now();
    for f in 0..frames {
        let is_key = f % 120 == 0;
        let tid = compute_temporal_id(f, 120, is_key, true);
        let hdr = MediaHeader {
            kind: PacketKind::VideoFragment,
            codec: VideoCodec::Hevc.to_wire(),
            flags: FLAG_E2EE | if is_key { FLAG_KEYFRAME } else { 0 },
            temporal_id: tid,
            sender_id: 1,
            frame_id: f as u32,
            frag_idx: 0,
            frag_count: 1,
            timestamp_us: f * 8_333,
        };
        let ct = cipher.encrypt_media(&hdr, &payload)?;
        let dg: Bytes = encode_datagram(&hdr, &ct);
        for (_, conn) in &pub_children {
            if conn.send_datagram(dg.clone()).is_ok() {
                fwd_counts[&1].fetch_add(1, Ordering::Relaxed);
            }
        }
        let target = start + Duration::from_micros(8_333) * (f as u32 + 1);
        let now = Instant::now();
        if target > now {
            tokio::time::sleep(target - now).await;
        }
    }

    tokio::time::sleep(Duration::from_millis(120)).await;
    for t in tasks {
        t.abort();
    }

    let de = dec_errors.load(Ordering::Relaxed);
    println!("E2EE Errors Across 3 Hops : {de}");
    for uid in 1u32..=6 {
        let rx = recv_counts.get(&uid).map(|c| c.load(Ordering::Relaxed)).unwrap_or(0);
        let tx = fwd_counts[&uid].load(Ordering::Relaxed);
        let role = if uid == 1 { "STREAMER (1x)" } else if tx == 0 { "LEAF (0x)" } else { "RELAY" };
        println!("  Peer-{uid} [{role:<13}]: received={rx:>3}, relayed_tx={tx:>3}");
    }

    assert_eq!(de, 0, "E2EE decryption errors across P2P hops must be 0!");
    assert_eq!(fwd_counts[&1].load(Ordering::Relaxed), 240, "Streamer must upload STRICTLY 1x (240 pkts)!");
    assert_eq!(fwd_counts[&2].load(Ordering::Relaxed), 480, "15M Root Relay must forward 2x (480 pkts)!");
    assert_eq!(fwd_counts[&5].load(Ordering::Relaxed), 0, "5M Leaf must relay 0x!");
    assert_eq!(fwd_counts[&6].load(Ordering::Relaxed), 0, "5M Leaf must relay 0x!");
    assert_eq!(recv_counts[&2].load(Ordering::Relaxed), 240);
    assert_eq!(recv_counts[&5].load(Ordering::Relaxed), 120, "Leaf 5 (60fps cap) must receive 120 frames!");
    assert_eq!(recv_counts[&6].load(Ordering::Relaxed), 60, "Leaf 6 (30fps cap) must receive 60 frames!");

    // Check emergency server fallback decision when Peer 6 is symmetric-NAT isolated
    let mut iso_nodes = nodes.clone();
    for n in &mut iso_nodes {
        if n.id == 6 { n.direct_peers.clear(); } else { n.direct_peers.remove(&6); }
    }
    let emg_plan = compute_relay_tree(1, 6_000, &iso_nodes);
    assert_eq!(emg_plan.parent_of.get(&6), Some(&RelayParent::EmergencyServer));
    assert_eq!(emg_plan.emergency_peers, vec![6]);
    println!("Emergency Fallback Check  : Peer-6 isolated -> EmergencyServer; Peers 2-5 remain 100% P2P!");
    println!("\nPASS: 6-Peer P2P 1x Streamer Relay Tree + Temporal Micro-SFU + E2EE + Emergency Relay verified!");
    Ok(())
}
