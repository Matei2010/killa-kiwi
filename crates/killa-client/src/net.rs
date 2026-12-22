use anyhow::{anyhow, Result};
use bytes::Bytes;
use crossbeam_channel::{unbounded, Receiver, Sender};
use killa_protocol::{
    sha256_bytes, BlobStreamReq, BlobStreamResp, ClientMsg, HardwareCapabilities, InviteLink,
    NetworkConfig, RoomCipher, ServerMsg, QUIC_ALPN,
};
use quinn::{congestion, ClientConfig, Connection, RecvStream, SendStream, TransportConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::p2p::{
    build_peer_client_config, create_shared_endpoint, discover_local_addrs,
    generate_ephemeral_p2p_identity, send_punch_burst, P2pRouter,
};

#[derive(Debug)]
struct PinnedCertVerifier {
    expected_sha256: [u8; 32],
}

impl ServerCertVerifier for PinnedCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let actual = sha256_bytes(end_entity.as_ref());
        if actual == self.expected_sha256 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "Killa Kiwi TLS certificate pin mismatch! Possible MITM or wrong invite link.".into(),
            ))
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

async fn write_json_frame<T: serde::Serialize>(send: &mut SendStream, msg: &T) -> Result<()> {
    let data = serde_json::to_vec(msg)?;
    let len = data.len() as u32;
    send.write_all(&len.to_le_bytes()).await?;
    send.write_all(&data).await?;
    Ok(())
}

async fn read_json_frame<T: serde::de::DeserializeOwned>(recv: &mut RecvStream) -> Result<T> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > killa_protocol::MAX_CONTROL_MSG_BYTES {
        return Err(anyhow!("server control frame too large: {len}"));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

pub enum NetCommand {
    SendControl(ClientMsg),
    #[allow(dead_code)]
    SendDatagram(Bytes),
    UploadFile {
        attachment_id: String,
        path: PathBuf,
        filename: String,
        mime_type: String,
        channel_id: u64,
    },
    UploadSoundboard {
        id: String,
        name: String,
        path: PathBuf,
        duration_ms: u32,
    },
    DownloadFile {
        attachment_id: String,
        save_path: PathBuf,
    },
    Disconnect,
}

#[allow(dead_code)]
pub enum NetEvent {
    Connected,
    Disconnected(String),
    Control(ServerMsg),
    Datagram(Bytes),
    RttMs(f32),
    FileUploaded {
        channel_id: u64,
        attachment_id: String,
        filename: String,
        mime_type: String,
        size_bytes: u64,
    },
    FileDownloaded {
        #[allow(dead_code)]
        attachment_id: String,
        path: PathBuf,
    },
    Toast(String),
}

pub struct NetHandle {
    pub cmd_tx: Sender<NetCommand>,
    pub ev_rx: Receiver<NetEvent>,
    pub dgram_tx: tokio::sync::mpsc::UnboundedSender<Bytes>,
    pub p2p: Arc<P2pRouter>,
}

impl NetHandle {
    pub fn send_ctrl(&self, msg: ClientMsg) {
        let _ = self.cmd_tx.send(NetCommand::SendControl(msg));
    }

    #[allow(dead_code)]
    pub fn send_dgram(&self, data: Bytes) {
        let _ = self.dgram_tx.send(data);
    }
}

pub fn build_pinned_client_config(cert_pin: [u8; 32]) -> Result<ClientConfig> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls_cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCertVerifier {
            expected_sha256: cert_pin,
        }))
        .with_no_client_auth();
    tls_cfg.alpn_protocols = vec![QUIC_ALPN.to_vec()];

    let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls_cfg)?;
    let mut client_cfg = ClientConfig::new(Arc::new(quic_crypto));

    let mut transport = TransportConfig::default();
    transport.keep_alive_interval(Some(Duration::from_secs(4)));
    transport.max_idle_timeout(Some(Duration::from_secs(30).try_into()?));
    transport.datagram_receive_buffer_size(Some(8 * 1024 * 1024));
    transport.datagram_send_buffer_size(8 * 1024 * 1024);
    transport.send_window(32 * 1024 * 1024);
    transport.receive_window((16 * 1024 * 1024u32).into());
    transport.stream_receive_window((8 * 1024 * 1024u32).into());
    transport.congestion_controller_factory(Arc::new(congestion::BbrConfig::default()));
    client_cfg.transport_config(Arc::new(transport));
    Ok(client_cfg)
}

/// Spawn a single-socket shared QUIC client + zero-port-forward P2P hole puncher + Micro-SFU.
pub fn spawn_client(
    rt: &tokio::runtime::Handle,
    invite: InviteLink,
    username: String,
    pubkey: [u8; 32],
    hw_caps: HardwareCapabilities,
    accent_color: [u8; 3],
    initial_network: NetworkConfig,
    in_dgram_tx: Sender<Bytes>,
) -> NetHandle {
    let (cmd_tx, cmd_rx) = unbounded::<NetCommand>();
    let (ev_tx, ev_rx) = unbounded::<NetEvent>();
    let (dgram_tx, mut dgram_rx) = tokio::sync::mpsc::unbounded_channel::<Bytes>();
    let p2p = Arc::new(P2pRouter::default());
    *p2p.network.write() = initial_network.clone();
    let p2p_bg = p2p.clone();

    rt.spawn(async move {
        let addr_str = format!("{}:{}", invite.host, invite.port);
        let addr: SocketAddr = match addr_str.to_socket_addrs().ok().and_then(|mut it| it.next()) {
            Some(a) => a,
            None => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("could not resolve {addr_str}")));
                return;
            }
        };

        let bind_addr: SocketAddr = if addr.is_ipv6() {
            "[::]:0".parse().unwrap()
        } else {
            "0.0.0.0:0".parse().unwrap()
        };

        // Generate ephemeral P2P TLS cert & bind ONE shared UDP socket for server + all P2P peers!
        let (p2p_server_cfg, p2p_cert_pin) = match generate_ephemeral_p2p_identity() {
            Ok(v) => v,
            Err(e) => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("P2P TLS init error: {e}")));
                return;
            }
        };
        let (mut endpoint, punch_sock, local_sock_addr) = match create_shared_endpoint(bind_addr, p2p_server_cfg) {
            Ok(v) => v,
            Err(e) => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("UDP socket error: {e}")));
                return;
            }
        };
        let local_addrs = discover_local_addrs(local_sock_addr.port());
        let punch_sock = Arc::new(punch_sock);

        let cfg = match build_pinned_client_config(invite.cert_pin) {
            Ok(c) => c,
            Err(e) => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("TLS config error: {e}")));
                return;
            }
        };
        endpoint.set_default_client_config(cfg);

        let conn = match endpoint.connect(addr, "killa-kiwi.local") {
            Ok(connecting) => match connecting.await {
                Ok(c) => c,
                Err(e) => {
                    let _ = ev_tx.send(NetEvent::Disconnected(format!("QUIC connect failed: {e}")));
                    return;
                }
            },
            Err(e) => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("connect init failed: {e}")));
                return;
            }
        };

        *p2p_bg.server_conn.write() = Some(conn.clone());

        let (mut send, mut recv) = match conn.open_bi().await {
            Ok(p) => p,
            Err(e) => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("control stream failed: {e}")));
                return;
            }
        };

        let hello = ClientMsg::Hello {
            username,
            invite_token: invite.token.clone(),
            pubkey,
            hw_caps,
            accent_color,
        };
        if let Err(e) = write_json_frame(&mut send, &hello).await {
            let _ = ev_tx.send(NetEvent::Disconnected(format!("Hello send failed: {e}")));
            return;
        }
        let _ = ev_tx.send(NetEvent::Connected);

        let (ctrl_out_tx, mut ctrl_out_rx) = tokio::sync::mpsc::unbounded_channel::<ClientMsg>();

        // Helper to spawn direct peer datagram reader + Micro-SFU forwarder!
        let spawn_peer_reader = {
            let p2p_r = p2p_bg.clone();
            let in_r = in_dgram_tx.clone();
            let ctrl_r = ctrl_out_tx.clone();
            move |peer_id: u32, pconn: Connection| {
                let p2p_i = p2p_r.clone();
                let in_i = in_r.clone();
                let ctrl_i = ctrl_r.clone();
                p2p_i.direct_conns.insert(peer_id, pconn.clone());
                tracing::info!(
                    "P2P DIRECT LINK UP with peer #{peer_id} (remote={}, max_dg={:?})",
                    pconn.remote_address(),
                    pconn.max_datagram_size()
                );
                let _ = ctrl_i.send(ClientMsg::ReportP2pLinks {
                    direct_peers: p2p_i.direct_peer_ids(),
                    peer_rtts_ms: p2p_i.peer_rtts_ms(),
                });
                tokio::spawn(async move {
                    loop {
                        match pconn.read_datagram().await {
                            Ok(dg) => {
                                // Forward IMMEDIATELY to relay tree children BEFORE decoding locally!
                                p2p_i.forward_if_relay(&dg);
                                // Push straight to background media RX thread (works while minimized!).
                                let _ = in_i.try_send(dg);
                            }
                            Err(_) => break,
                        }
                    }
                    p2p_i.direct_conns.remove(&peer_id);
                    let _ = ctrl_i.send(ClientMsg::ReportP2pLinks {
                        direct_peers: p2p_i.direct_peer_ids(),
                        peer_rtts_ms: p2p_i.peer_rtts_ms(),
                    });
                });
            }
        };

        // Inbound P2P QUIC acceptor on the SAME shared socket!
        let accept_ep = endpoint.clone();
        let accept_spawn = spawn_peer_reader.clone();
        let accept_task = tokio::spawn(async move {
            while let Some(incoming) = accept_ep.accept().await {
                let sp = accept_spawn.clone();
                tokio::spawn(async move {
                    if let Ok(pconn) = incoming.await {
                        if let Some(peer_id) = P2pRouter::recv_peer_hello(&pconn).await {
                            sp(peer_id, pconn);
                        }
                    }
                });
            }
        });

        // Control reader (intercepts P2P signaling directly on the async thread for <5ms punch response!)
        let ev_r = ev_tx.clone();
        let p2p_ctrl = p2p_bg.clone();
        let ep_punch = endpoint.clone();
        let psock_punch = punch_sock.clone();
        let ctrl_punch = ctrl_out_tx.clone();
        let punch_spawn = spawn_peer_reader.clone();
        let local_addrs_announce = local_addrs.clone();
        let read_task = tokio::spawn(async move {
            loop {
                match read_json_frame::<ServerMsg>(&mut recv).await {
                    Ok(msg) => {
                        match &msg {
                            ServerMsg::Welcome { user_id, .. } => {
                                *p2p_ctrl.my_id.write() = Some(*user_id);
                                let net_cfg = p2p_ctrl.network.read().clone();
                                let _ = ctrl_punch.send(ClientMsg::AnnounceP2p {
                                    local_addrs: local_addrs_announce.clone(),
                                    p2p_cert_pin,
                                    network: net_cfg,
                                });
                            }
                            ServerMsg::PeerEndpointsUpdated(list) => {
                                let mut ids = std::collections::HashSet::new();
                                for ep in list {
                                    ids.insert(ep.user_id);
                                    p2p_ctrl.known_endpoints.insert(ep.user_id, ep.clone());
                                }
                                tracing::info!("PeerEndpointsUpdated: voice_peers={ids:?}");
                                *p2p_ctrl.voice_peers.write() = ids;
                            }
                            ServerMsg::RelayTreeUpdated(plan) => {
                                tracing::info!(
                                    "RelayTreeUpdated: pub=#{} bitrate={} children={:?} emergency={:?}",
                                    plan.publisher_id,
                                    plan.stream_bitrate_kbps,
                                    plan.children_of,
                                    plan.emergency_peers
                                );
                                p2p_ctrl.trees.insert(plan.publisher_id, plan.clone());
                            }
                            ServerMsg::SubscriptionMirrored {
                                subscriber_id,
                                target_user_id,
                                video,
                                ..
                            } => {
                                p2p_ctrl
                                    .mirrored_subs
                                    .insert((*subscriber_id, *target_user_id), video.clone());
                            }
                            ServerMsg::PunchNow { peer, initiator } => {
                                let peer = peer.clone();
                                let init = *initiator;
                                tracing::info!(
                                    "PunchNow: peer=#{} pub={} local={:?} initiator={init}",
                                    peer.user_id,
                                    peer.public_addr,
                                    peer.local_addrs
                                );
                                let p2p_p = p2p_ctrl.clone();
                                let ep_p = ep_punch.clone();
                                let ps_p = psock_punch.clone();
                                let sp_p = punch_spawn.clone();
                                tokio::spawn(async move {
                                    if p2p_p.direct_conns.contains_key(&peer.user_id) {
                                        return;
                                    }
                                    let my_id = p2p_p.my_id.read().unwrap_or(0);
                                    let targets = P2pRouter::candidate_addrs(&peer);
                                    let targets_bg = targets.clone();
                                    let ps_bg = ps_p.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        send_punch_burst(&ps_bg, my_id, &targets_bg);
                                    })
                                    .await;

                                    if init && !p2p_p.direct_conns.contains_key(&peer.user_id) {
                                        if let Ok(pcfg) = build_peer_client_config(peer.cert_pin) {
                                            for target_addr in targets {
                                                if let Ok(connecting) = ep_p.connect_with(
                                                    pcfg.clone(),
                                                    target_addr,
                                                    "killa-peer.local",
                                                ) {
                                                    if let Ok(Ok(pconn)) = tokio::time::timeout(
                                                        Duration::from_secs(3),
                                                        connecting,
                                                    )
                                                    .await
                                                    {
                                                        P2pRouter::send_peer_hello(&pconn, my_id).await;
                                                        sp_p(peer.user_id, pconn);
                                                        break;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                });
                            }
                            _ => {}
                        }
                        let _ = ev_r.send(NetEvent::Control(msg));
                    }
                    Err(e) => {
                        let _ = ev_r.send(NetEvent::Disconnected(format!("connection closed: {e}")));
                        break;
                    }
                }
            }
        });

        // Control writer
        let write_task = tokio::spawn(async move {
            while let Some(msg) = ctrl_out_rx.recv().await {
                if write_json_frame(&mut send, &msg).await.is_err() {
                    break;
                }
            }
        });

        // Server datagram reader (pushes straight to background media RX thread — works while minimized!)
        let in_d = in_dgram_tx.clone();
        let dg_conn_r = conn.clone();
        let dg_read_task = tokio::spawn(async move {
            loop {
                match dg_conn_r.read_datagram().await {
                    Ok(dg) => {
                        let _ = in_d.try_send(dg);
                    }
                    Err(_) => break,
                }
            }
        });

        // Outgoing media router (routes video via 1x relay tree, voice via direct P2P mesh, emergency fallback via server!)
        let p2p_w = p2p_bg.clone();
        let dg_write_task = tokio::spawn(async move {
            while let Some(dg) = dgram_rx.recv().await {
                p2p_w.route_outgoing(dg);
            }
        });

        // Periodic RTT telemetry & P2P link heartbeat
        let ev_p = ev_tx.clone();
        let p_conn = conn.clone();
        let p_ctrl = ctrl_out_tx.clone();
        let p2p_ping = p2p_bg.clone();
        let start = Instant::now();
        let ping_task = tokio::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_secs(1));
            let mut nonce = 0u64;
            loop {
                iv.tick().await;
                nonce += 1;
                let rtt = p_conn.rtt().as_secs_f32() * 1000.0;
                let _ = ev_p.send(NetEvent::RttMs(rtt));
                let _ = p_ctrl.send(ClientMsg::Ping {
                    nonce,
                    client_time_us: start.elapsed().as_micros() as u64,
                });
                if nonce % 3 == 0 {
                    let _ = p_ctrl.send(ClientMsg::ReportP2pLinks {
                        direct_peers: p2p_ping.direct_peer_ids(),
                        peer_rtts_ms: p2p_ping.peer_rtts_ms(),
                    });
                }
            }
        });

        // Bridge UI command channel (crossbeam) -> async handlers
        let mut disconnect = false;
        while !disconnect {
            tokio::time::sleep(Duration::from_millis(5)).await;
            while let Ok(cmd) = cmd_rx.try_recv() {
                match cmd {
                    NetCommand::SendControl(m) => {
                        let _ = ctrl_out_tx.send(m);
                    }
                    NetCommand::SendDatagram(dg) => {
                        p2p_bg.route_outgoing(dg);
                    }
                    NetCommand::UploadFile {
                        attachment_id,
                        path,
                        filename,
                        mime_type,
                        channel_id,
                    } => {
                        let c = conn.clone();
                        let ev = ev_tx.clone();
                        tokio::spawn(async move {
                            match upload_blob(&c, &attachment_id, &filename, &mime_type, &path).await {
                                Ok(size_bytes) => {
                                    let _ = ev.send(NetEvent::FileUploaded {
                                        channel_id,
                                        attachment_id,
                                        filename,
                                        mime_type,
                                        size_bytes,
                                    });
                                }
                                Err(e) => {
                                    let _ = ev.send(NetEvent::Toast(format!("Upload failed: {e}")));
                                }
                            }
                        });
                    }
                    NetCommand::UploadSoundboard {
                        id,
                        name,
                        path,
                        duration_ms,
                    } => {
                        let c = conn.clone();
                        let ev = ev_tx.clone();
                        let ctrl = ctrl_out_tx.clone();
                        tokio::spawn(async move {
                            let fname = path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("sfx.wav")
                                .to_string();
                            match upload_blob(&c, &id, &fname, "audio/wav", &path).await {
                                Ok(size_bytes) => {
                                    let _ = ctrl.send(ClientMsg::RegisterSoundboardClip {
                                        id,
                                        name,
                                        duration_ms,
                                        size_bytes,
                                    });
                                }
                                Err(e) => {
                                    let _ = ev.send(NetEvent::Toast(format!("SFX upload failed: {e}")));
                                }
                            }
                        });
                    }
                    NetCommand::DownloadFile {
                        attachment_id,
                        save_path,
                    } => {
                        let c = conn.clone();
                        let ev = ev_tx.clone();
                        tokio::spawn(async move {
                            match download_blob(&c, &attachment_id, &save_path).await {
                                Ok(()) => {
                                    let _ = ev.send(NetEvent::FileDownloaded {
                                        attachment_id,
                                        path: save_path,
                                    });
                                }
                                Err(e) => {
                                    let _ = ev.send(NetEvent::Toast(format!("Download failed: {e}")));
                                }
                            }
                        });
                    }
                    NetCommand::Disconnect => {
                        disconnect = true;
                        break;
                    }
                }
            }
        }

        accept_task.abort();
        ping_task.abort();
        read_task.abort();
        write_task.abort();
        dg_read_task.abort();
        dg_write_task.abort();
        for entry in p2p_bg.direct_conns.iter() {
            entry.value().close(0u32.into(), b"bye");
        }
        p2p_bg.direct_conns.clear();
        conn.close(0u32.into(), b"bye");
    });

    NetHandle {
        cmd_tx,
        ev_rx,
        dgram_tx,
        p2p,
    }
}

async fn upload_blob(
    conn: &Connection,
    attachment_id: &str,
    filename: &str,
    mime_type: &str,
    path: &Path,
) -> Result<u64> {
    let mut file = tokio::fs::File::open(path).await?;
    let size_bytes = file.metadata().await?.len();
    let (mut send, mut recv) = conn.open_bi().await?;
    write_json_frame(
        &mut send,
        &BlobStreamReq::Upload {
            attachment_id: attachment_id.to_string(),
            filename: filename.to_string(),
            mime_type: mime_type.to_string(),
            size_bytes,
        },
    )
    .await?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        send.write_all(&buf[..n]).await?;
    }
    let _ = send.finish();
    let resp: BlobStreamResp = read_json_frame(&mut recv).await?;
    match resp {
        BlobStreamResp::Ok { size_bytes } => Ok(size_bytes),
        BlobStreamResp::Error(e) => Err(anyhow!(e)),
    }
}

async fn download_blob(conn: &Connection, attachment_id: &str, save_path: &Path) -> Result<()> {
    let (mut send, mut recv) = conn.open_bi().await?;
    write_json_frame(
        &mut send,
        &BlobStreamReq::Download {
            attachment_id: attachment_id.to_string(),
        },
    )
    .await?;
    let _ = send.finish();
    let resp: BlobStreamResp = read_json_frame(&mut recv).await?;
    let total = match resp {
        BlobStreamResp::Ok { size_bytes } => size_bytes,
        BlobStreamResp::Error(e) => return Err(anyhow!(e)),
    };
    if let Some(p) = save_path.parent() {
        let _ = tokio::fs::create_dir_all(p).await;
    }
    let mut file = tokio::fs::File::create(save_path).await?;
    let mut rem = total;
    let mut buf = vec![0u8; 64 * 1024];
    while rem > 0 {
        let to_read = rem.min(buf.len() as u64) as usize;
        let n = recv.read(&mut buf[..to_read]).await?;
        let Some(n) = n else {
            break;
        };
        file.write_all(&buf[..n]).await?;
        rem -= n as u64;
    }
    file.flush().await?;
    Ok(())
}

/// Derive a deterministic bootstrap E2EE cipher from the server invite token & cert pin
/// so joining members can communicate securely immediately before pairwise rekeying.
pub fn derive_bootstrap_room_cipher(invite: &InviteLink) -> RoomCipher {
    let mut secret = Vec::with_capacity(64);
    secret.extend_from_slice(invite.token.as_bytes());
    secret.extend_from_slice(&invite.cert_pin);
    RoomCipher::derive_from_secret(&secret, b"killa-room-media-v1", 1)
        .unwrap_or_else(|_| RoomCipher::generate_random(1))
}
