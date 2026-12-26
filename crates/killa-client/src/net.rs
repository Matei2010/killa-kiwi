use anyhow::{anyhow, Result};
use bytes::Bytes;
use crossbeam_channel::{unbounded, Receiver, Sender};
use killa_protocol::{
    sha256_bytes, BlobStreamReq, BlobStreamResp, ClientMsg, InviteLink, PacketKind, RoomCipher,
    ServerMsg, QUIC_ALPN,
};
use quinn::{congestion, ClientConfig, Connection, Endpoint, RecvStream, SendStream, TransportConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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

/// Separated outgoing media datagram channels:
/// - `audio_tx` (Voice + Stream Audio) has strict priority and 64 KiB reserved QUIC send headroom.
/// - `video_tx` is bounded so congested uplinks drop excess video frames immediately (zero 30s bufferbloat!).
#[derive(Clone)]
pub struct OutgoingDgramChannels {
    pub audio_tx: tokio::sync::mpsc::Sender<Bytes>,
    pub video_tx: tokio::sync::mpsc::Sender<Bytes>,
    pub tx_video_drops: Arc<AtomicU32>,
}

impl OutgoingDgramChannels {
    pub fn dummy() -> Self {
        let (audio_tx, _) = tokio::sync::mpsc::channel(16);
        let (video_tx, _) = tokio::sync::mpsc::channel(16);
        Self {
            audio_tx,
            video_tx,
            tx_video_drops: Arc::new(AtomicU32::new(0)),
        }
    }

    #[inline]
    pub fn send_audio(&self, data: Bytes) {
        let _ = self.audio_tx.try_send(data);
    }

    /// Non-blocking video send; returns `false` if the bounded video queue is saturated.
    #[inline]
    pub fn send_video(&self, data: Bytes) -> bool {
        if self.video_tx.try_send(data).is_ok() {
            true
        } else {
            self.tx_video_drops.fetch_add(1, Ordering::Relaxed);
            false
        }
    }

    #[inline]
    pub fn take_video_drops(&self) -> u32 {
        self.tx_video_drops.swap(0, Ordering::Relaxed)
    }
}

/// Separated incoming media datagram router so heavy video decoding NEVER stalls or jitters audio!
#[derive(Clone)]
pub struct IncomingDgramRouter {
    pub audio_tx: Sender<Bytes>,
    pub video_tx: Sender<Bytes>,
}

impl IncomingDgramRouter {
    #[inline]
    pub fn route(&self, dg: Bytes) {
        if dg.first().copied() == Some(PacketKind::VideoFragment as u8) {
            let _ = self.video_tx.try_send(dg);
        } else {
            let _ = self.audio_tx.try_send(dg);
        }
    }
}

pub struct NetHandle {
    pub cmd_tx: Sender<NetCommand>,
    pub ev_rx: Receiver<NetEvent>,
    pub dgram_tx: OutgoingDgramChannels,
}

impl NetHandle {
    pub fn send_ctrl(&self, msg: ClientMsg) {
        let _ = self.cmd_tx.send(NetCommand::SendControl(msg));
    }

    #[allow(dead_code)]
    pub fn send_dgram(&self, data: Bytes) {
        self.dgram_tx.send_audio(data);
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
    // Pin initial MTU to 1200 and disable PMTUD so ISP/PPPoE/VPN/router MTU blackholes
    // never cause QUIC connect timeouts or stalled streams (same fix that solved mobile data!).
    transport.initial_mtu(1200);
    transport.mtu_discovery_config(None);
    transport.keep_alive_interval(Some(Duration::from_secs(4)));
    transport.max_idle_timeout(Some(Duration::from_secs(30).try_into()?));
    // Strictly bounded datagram buffers (256 KiB send / 512 KiB recv) so saturated uplinks
    // NEVER queue 30+ seconds of stale video & voice packets!
    transport.datagram_receive_buffer_size(Some(512 * 1024));
    transport.datagram_send_buffer_size(256 * 1024);
    transport.send_window(32 * 1024 * 1024);
    transport.receive_window((16 * 1024 * 1024u32).into());
    transport.stream_receive_window((8 * 1024 * 1024u32).into());
    transport.congestion_controller_factory(Arc::new(congestion::BbrConfig::default()));
    client_cfg.transport_config(Arc::new(transport));
    Ok(client_cfg)
}

/// Spawn a pure QUIC SFU client with SHA-256 certificate pinning and prioritized media datagram I/O.
pub fn spawn_client(
    rt: &tokio::runtime::Handle,
    invite: InviteLink,
    initial_msg: ClientMsg,
    in_router: IncomingDgramRouter,
) -> NetHandle {
    let (cmd_tx, cmd_rx) = unbounded::<NetCommand>();
    let (ev_tx, ev_rx) = unbounded::<NetEvent>();
    let (audio_tx, mut audio_rx) = tokio::sync::mpsc::channel::<Bytes>(128);
    let (video_tx, mut video_rx) = tokio::sync::mpsc::channel::<Bytes>(64);
    let tx_video_drops = Arc::new(AtomicU32::new(0));
    let dgram_tx = OutgoingDgramChannels {
        audio_tx,
        video_tx,
        tx_video_drops: tx_video_drops.clone(),
    };

    rt.spawn(async move {
        let addr_str = format!("{}:{}", invite.host, invite.port);
        let addr: SocketAddr = match addr_str.to_socket_addrs().ok().and_then(|mut it| it.next()) {
            Some(a) => a,
            None => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!(
                    "could not resolve {addr_str}"
                )));
                return;
            }
        };

        let bind_addr: SocketAddr = if addr.is_ipv6() {
            "[::]:0".parse().unwrap()
        } else {
            "0.0.0.0:0".parse().unwrap()
        };

        let mut endpoint = match Endpoint::client(bind_addr) {
            Ok(ep) => ep,
            Err(e) => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("UDP socket error: {e}")));
                return;
            }
        };

        let cfg = match build_pinned_client_config(invite.cert_pin) {
            Ok(c) => c,
            Err(e) => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("TLS config error: {e}")));
                return;
            }
        };
        endpoint.set_default_client_config(cfg);

        tracing::info!("NET connecting QUIC to {addr} (invite host={}:{})", invite.host, invite.port);
        let conn = match endpoint.connect(addr, "killa-kiwi.local") {
            Ok(connecting) => match tokio::time::timeout(Duration::from_secs(10), connecting).await {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => {
                    tracing::warn!("NET QUIC connect to {addr} failed: {e}");
                    let _ = ev_tx.send(NetEvent::Disconnected(format!(
                        "QUIC connect to {addr} failed: {e}"
                    )));
                    return;
                }
                Err(_) => {
                    tracing::warn!("NET QUIC connect to {addr} timed out after 10s");
                    let _ = ev_tx.send(NetEvent::Disconnected(format!(
                        "QUIC connect to {addr} timed out (UDP port {} may be blocked by firewall/router or wrong server IP)",
                        addr.port()
                    )));
                    return;
                }
            },
            Err(e) => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("connect init failed: {e}")));
                return;
            }
        };

        let (mut send, mut recv) = match conn.open_bi().await {
            Ok(p) => p,
            Err(e) => {
                let _ = ev_tx.send(NetEvent::Disconnected(format!("control stream failed: {e}")));
                return;
            }
        };

        if let Err(e) = write_json_frame(&mut send, &initial_msg).await {
            let _ = ev_tx.send(NetEvent::Disconnected(format!("Handshake send failed: {e}")));
            return;
        }
        let _ = ev_tx.send(NetEvent::Connected);

        let (ctrl_out_tx, mut ctrl_out_rx) = tokio::sync::mpsc::unbounded_channel::<ClientMsg>();

        // Control reader
        let ev_r = ev_tx.clone();
        let read_task = tokio::spawn(async move {
            loop {
                match read_json_frame::<ServerMsg>(&mut recv).await {
                    Ok(msg) => {
                        let _ = ev_r.send(NetEvent::Control(msg));
                    }
                    Err(e) => {
                        let _ =
                            ev_r.send(NetEvent::Disconnected(format!("connection closed: {e}")));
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

        // Server datagram reader -> separates Audio vs Video immediately so decoding never delays voice!
        let in_r = in_router.clone();
        let dg_conn_r = conn.clone();
        let dg_read_task = tokio::spawn(async move {
            loop {
                match dg_conn_r.read_datagram().await {
                    Ok(dg) => in_r.route(dg),
                    Err(_) => break,
                }
            }
        });

        // High-priority Audio writer (Voice + Stream Audio) — NEVER blocked behind video bursts!
        let dg_conn_a = conn.clone();
        let dg_audio_write_task = tokio::spawn(async move {
            while let Some(dg) = audio_rx.recv().await {
                let _ = dg_conn_a.send_datagram(dg);
            }
        });

        // Bounded Video writer — reserves 64 KiB of QUIC send buffer strictly for Audio, and drops
        // congested video fragments (feeding ABR) instead of building a 30-second backlog!
        let dg_conn_v = conn.clone();
        let v_drops = tx_video_drops.clone();
        let dg_video_write_task = tokio::spawn(async move {
            const AUDIO_HEADROOM_BYTES: usize = 64 * 1024;
            while let Some(dg) = video_rx.recv().await {
                let need = dg.len() + AUDIO_HEADROOM_BYTES;
                if dg_conn_v.datagram_send_buffer_space() >= need {
                    let _ = dg_conn_v.send_datagram(dg);
                } else {
                    // Brief pacing wait (up to 12ms) to smooth micro-bursts without letting delay accumulate.
                    let mut sent = false;
                    for _ in 0..6 {
                        tokio::time::sleep(Duration::from_millis(2)).await;
                        if dg_conn_v.datagram_send_buffer_space() >= need {
                            let _ = dg_conn_v.send_datagram(dg);
                            sent = true;
                            break;
                        }
                    }
                    if !sent {
                        v_drops.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        });

        // Periodic RTT telemetry
        let ev_p = ev_tx.clone();
        let p_conn = conn.clone();
        let p_ctrl = ctrl_out_tx.clone();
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
                        let _ = conn.send_datagram(dg);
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
                            match upload_blob(&c, &attachment_id, &filename, &mime_type, &path)
                                .await
                            {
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
                                    let _ =
                                        ev.send(NetEvent::Toast(format!("SFX upload failed: {e}")));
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
                                    let _ =
                                        ev.send(NetEvent::Toast(format!("Download failed: {e}")));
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

        ping_task.abort();
        read_task.abort();
        write_task.abort();
        dg_read_task.abort();
        dg_audio_write_task.abort();
        dg_video_write_task.abort();
        conn.close(0u32.into(), b"bye");
    });

    NetHandle {
        cmd_tx,
        ev_rx,
        dgram_tx,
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
