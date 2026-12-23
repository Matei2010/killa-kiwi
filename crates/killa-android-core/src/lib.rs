use anyhow::{Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jlong, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use killa_protocol::{
    ActivityInfo, ChannelId, ChannelInfo, ChannelKind, ChatMessage, ClientMsg,
    HardwareCapabilities, IdentityKeyPair, InviteLink, OfflineMember, PresenceStatus, RoomCipher,
    ServerMsg, ServerStats, UserId, UserInfo, MAX_CONTROL_MSG_BYTES, QUIC_ALPN,
};
use parking_lot::Mutex;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error as TlsError, SignatureScheme};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Full JSON snapshot polled by Kotlin Jetpack Compose at ~10 Hz (zero JNI callback hazards).
#[derive(Debug, Clone, Serialize, Default)]
struct AndroidUiSnapshot {
    connected: bool,
    connecting: bool,
    status_error: Option<String>,
    server_name: String,
    my_user_id: Option<UserId>,
    rtt_ms: f32,
    server_stats: ServerStats,
    channels: Vec<ChannelInfo>,
    users: Vec<UserInfo>,
    offline_members: Vec<OfflineMember>,
    messages_by_channel: HashMap<ChannelId, Vec<ChatMessage>>,
    my_voice_channel: Option<ChannelId>,
    e2ee_enabled: bool,
}

enum CtrlCmd {
    Send(ClientMsg),
    Disconnect,
}

struct SessionHandle {
    cmd_tx: mpsc::UnboundedSender<CtrlCmd>,
    room_cipher: Option<RoomCipher>,
}

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
static STATE: OnceLock<Arc<Mutex<AndroidUiSnapshot>>> = OnceLock::new();
static SESSION: OnceLock<Mutex<Option<SessionHandle>>> = OnceLock::new();

fn rt() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

fn state() -> &'static Arc<Mutex<AndroidUiSnapshot>> {
    STATE.get_or_init(|| {
        Arc::new(Mutex::new(AndroidUiSnapshot {
            e2ee_enabled: true,
            ..Default::default()
        }))
    })
}

fn session_slot() -> &'static Mutex<Option<SessionHandle>> {
    SESSION.get_or_init(|| Mutex::new(None))
}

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
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, TlsError> {
        let mut hasher = Sha256::new();
        hasher.update(end_entity.as_ref());
        let got: [u8; 32] = hasher.finalize().into();
        if got == self.expected_sha256 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(TlsError::General(
                "Server certificate SHA-256 does not match invite link!".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::ED25519,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PKCS1_SHA256,
        ]
    }
}

fn derive_room_cipher(invite: &InviteLink) -> RoomCipher {
    let mut hasher = Sha256::new();
    hasher.update(b"killa-kiwi-e2ee-v1:");
    hasher.update(invite.token.as_bytes());
    hasher.update(invite.cert_pin);
    let key: [u8; 32] = hasher.finalize().into();
    RoomCipher::from_raw_key(1, key)
}

async fn write_ctrl(send: &mut quinn::SendStream, msg: &ClientMsg) -> Result<()> {
    let payload = serde_json::to_vec(msg)?;
    let len = payload.len() as u32;
    send.write_all(&len.to_be_bytes()).await?;
    send.write_all(&payload).await?;
    Ok(())
}

async fn read_ctrl(recv: &mut quinn::RecvStream) -> Result<Option<ServerMsg>> {
    let mut len_buf = [0u8; 4];
    match recv.read_exact(&mut len_buf).await {
        Ok(()) => {}
        Err(quinn::ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_CONTROL_MSG_BYTES {
        anyhow::bail!("invalid control frame length: {len}");
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await?;
    Ok(Some(serde_json::from_slice(&buf)?))
}

fn build_client_config(pin: [u8; 32]) -> Result<quinn::ClientConfig> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut tls = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCertVerifier {
            expected_sha256: pin,
        }))
        .with_no_client_auth();
    tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls)?;
    let mut transport = quinn::TransportConfig::default();
    transport.keep_alive_interval(Some(Duration::from_secs(5)));
    transport.max_idle_timeout(Some(Duration::from_secs(20).try_into()?));
    let mut cfg = quinn::ClientConfig::new(Arc::new(quic_crypto));
    cfg.transport_config(Arc::new(transport));
    Ok(cfg)
}

fn resolve_addr(invite: &InviteLink) -> Result<SocketAddr> {
    let target = format!("{}:{}", invite.host, invite.port);
    let mut addrs: Vec<SocketAddr> = target
        .to_socket_addrs()
        .with_context(|| format!("DNS lookup failed for {target}"))?
        .collect();
    addrs.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });
    addrs
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("No address resolved for {target}"))
}

fn encrypt_chat_str(cipher: &RoomCipher, text: &str) -> String {
    cipher
        .encrypt_chat(text.as_bytes())
        .map(|b| URL_SAFE_NO_PAD.encode(b))
        .unwrap_or_else(|_| text.to_string())
}

fn decrypt_chat_str(cipher: &RoomCipher, b64: &str) -> Option<String> {
    let raw = URL_SAFE_NO_PAD.decode(b64).ok()?;
    let plain = cipher.decrypt_chat(&raw).ok()?;
    String::from_utf8(plain).ok()
}

fn decrypt_chat_msg(msg: &mut ChatMessage, cipher: &RoomCipher) {
    if msg.encrypted && !msg.content.is_empty() {
        if let Some(plain) = decrypt_chat_str(cipher, &msg.content) {
            msg.content = plain;
        }
    }
}

fn apply_server_msg(
    msg: ServerMsg,
    cipher: &RoomCipher,
    cmd_tx: &mpsc::UnboundedSender<CtrlCmd>,
) {
    let mut st = state().lock();
    match msg {
        ServerMsg::Welcome {
            user_id,
            server_name,
            channels,
            users,
            stats,
            offline_members,
            ..
        } => {
            st.connected = true;
            st.connecting = false;
            st.status_error = None;
            st.my_user_id = Some(user_id);
            st.server_name = server_name;
            for ch in &channels {
                if ch.kind == ChannelKind::Text {
                    let _ = cmd_tx.send(CtrlCmd::Send(ClientMsg::FetchHistory {
                        channel_id: ch.id,
                        before_id: None,
                        limit: 100,
                    }));
                }
            }
            let _ = cmd_tx.send(CtrlCmd::Send(ClientMsg::UpdatePresence {
                presence: PresenceStatus::Online,
                custom_status: "On Android".into(),
                activity: ActivityInfo::default(),
            }));
            st.channels = channels;
            st.users = users;
            st.server_stats = stats;
            st.offline_members = offline_members;
            st.messages_by_channel.clear();
        }
        ServerMsg::Error { message } => {
            st.status_error = Some(message);
        }
        ServerMsg::UserJoined(u) => {
            st.offline_members
                .retain(|m| !m.name.eq_ignore_ascii_case(&u.name));
            st.users.retain(|x| x.id != u.id);
            st.users.push(u);
        }
        ServerMsg::UserUpdated(u) => {
            if let Some(slot) = st.users.iter_mut().find(|x| x.id == u.id) {
                *slot = u;
            } else {
                st.users.push(u);
            }
        }
        ServerMsg::UserLeft { user_id } => {
            st.users.retain(|x| x.id != user_id);
        }
        ServerMsg::OfflineMembersUpdated(list) => {
            st.offline_members = list;
        }
        ServerMsg::ChannelCreated(ch) => {
            st.channels.retain(|c| c.id != ch.id);
            st.channels.push(ch);
        }
        ServerMsg::History {
            channel_id,
            messages,
        } => {
            let mut decoded_list = Vec::with_capacity(messages.len());
            for mut m in messages {
                decrypt_chat_msg(&mut m, cipher);
                decoded_list.push(m);
            }
            st.messages_by_channel.insert(channel_id, decoded_list);
        }
        ServerMsg::MessageCreated(mut m) => {
            decrypt_chat_msg(&mut m, cipher);
            st.messages_by_channel
                .entry(m.channel_id)
                .or_default()
                .push(m);
        }
        ServerMsg::MessageEdited {
            message_id,
            content,
            encrypted,
            ..
        } => {
            let decoded = if encrypted {
                decrypt_chat_str(cipher, &content).unwrap_or(content)
            } else {
                content
            };
            for list in st.messages_by_channel.values_mut() {
                if let Some(m) = list.iter_mut().find(|x| x.id == message_id) {
                    m.content = decoded.clone();
                    m.edited = true;
                }
            }
        }
        ServerMsg::MessageDeleted { message_id, .. } => {
            for list in st.messages_by_channel.values_mut() {
                list.retain(|x| x.id != message_id);
            }
        }
        ServerMsg::ReactionsUpdated {
            message_id,
            reactions,
            ..
        } => {
            for list in st.messages_by_channel.values_mut() {
                if let Some(m) = list.iter_mut().find(|x| x.id == message_id) {
                    m.reactions = reactions.clone();
                }
            }
        }
        ServerMsg::Stats(s) => {
            st.server_stats = s;
        }
        _ => {}
    }
}

fn start_connect(invite_str: String, username: String) -> Result<()> {
    let invite = InviteLink::parse(&invite_str)?;
    let cipher = derive_room_cipher(&invite);
    let keys = IdentityKeyPair::generate();
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<CtrlCmd>();

    // Disconnect any previous session first.
    if let Some(old) = session_slot().lock().take() {
        let _ = old.cmd_tx.send(CtrlCmd::Disconnect);
    }

    {
        let mut st = state().lock();
        *st = AndroidUiSnapshot {
            connected: false,
            connecting: true,
            e2ee_enabled: true,
            ..Default::default()
        };
    }

    *session_slot().lock() = Some(SessionHandle {
        cmd_tx: cmd_tx.clone(),
        room_cipher: Some(cipher.clone()),
    });

    rt().spawn(async move {
        let run = async {
            let addr = resolve_addr(&invite)?;
            let bind_addr: SocketAddr = if addr.is_ipv6() {
                "[::]:0".parse()?
            } else {
                "0.0.0.0:0".parse()?
            };
            let mut ep = quinn::Endpoint::client(bind_addr)?;
            ep.set_default_client_config(build_client_config(invite.cert_pin)?);

            let connecting = ep.connect(addr, "killa-kiwi.local")?;
            let conn = tokio::time::timeout(Duration::from_secs(12), connecting)
                .await
                .map_err(|_| anyhow::anyhow!("QUIC connect timed out"))??;

            let (mut send, mut recv) = conn.open_bi().await?;
            let hello = ClientMsg::Hello {
                invite_token: invite.token.clone(),
                username,
                pubkey: keys.public_bytes(),
                hw_caps: HardwareCapabilities {
                    gpu_name: "Android".into(),
                    adapter_vendor: "Mobile".into(),
                    codecs: Vec::new(),
                },
                accent_color: [163, 230, 0],
            };
            write_ctrl(&mut send, &hello).await?;

            let mut ping_interval = tokio::time::interval(Duration::from_secs(4));
            let mut last_ping_sent = Instant::now();
            let loop_cmd_tx = cmd_tx.clone();

            loop {
                tokio::select! {
                    Some(cmd) = cmd_rx.recv() => {
                        match cmd {
                            CtrlCmd::Disconnect => {
                                conn.close(0u32.into(), b"bye");
                                break;
                            }
                            CtrlCmd::Send(m) => {
                                write_ctrl(&mut send, &m).await?;
                            }
                        }
                    }
                    _ = ping_interval.tick() => {
                        last_ping_sent = Instant::now();
                        let _ = write_ctrl(&mut send, &ClientMsg::Ping { nonce: 1, client_time_us: 0 }).await;
                    }
                    res = read_ctrl(&mut recv) => {
                        match res? {
                            Some(ServerMsg::Pong { .. }) => {
                                let ms = last_ping_sent.elapsed().as_secs_f32() * 1000.0;
                                state().lock().rtt_ms = ms;
                            }
                            Some(smsg) => apply_server_msg(smsg, &cipher, &loop_cmd_tx),
                            None => break,
                        }
                    }
                }
            }
            Ok::<(), anyhow::Error>(())
        }
        .await;

        let mut st = state().lock();
        st.connected = false;
        st.connecting = false;
        if let Err(e) = run {
            st.status_error = Some(format!("{e}"));
        }
    });

    Ok(())
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeConnect(
    mut env: JNIEnv,
    _class: JClass,
    invite: JString,
    username: JString,
) -> jboolean {
    let inv: String = match env.get_string(&invite) {
        Ok(s) => s.into(),
        Err(_) => return JNI_FALSE,
    };
    let name: String = match env.get_string(&username) {
        Ok(s) => s.into(),
        Err(_) => "AndroidUser".into(),
    };
    match start_connect(inv, name) {
        Ok(()) => JNI_TRUE,
        Err(e) => {
            let mut st = state().lock();
            st.connecting = false;
            st.connected = false;
            st.status_error = Some(format!("{e}"));
            JNI_FALSE
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeDisconnect(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(s) = session_slot().lock().take() {
        let _ = s.cmd_tx.send(CtrlCmd::Disconnect);
    }
    let mut st = state().lock();
    st.connected = false;
    st.connecting = false;
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeSendMessage(
    mut env: JNIEnv,
    _class: JClass,
    channel_id: jlong,
    content: JString,
    encrypted: jboolean,
) {
    let Ok(text_j) = env.get_string(&content) else {
        return;
    };
    let text: String = text_j.into();
    if text.trim().is_empty() {
        return;
    }
    let guard = session_slot().lock();
    let Some(s) = guard.as_ref() else {
        return;
    };
    let use_e2ee = encrypted == JNI_TRUE;
    let wire_content = if use_e2ee {
        if let Some(c) = &s.room_cipher {
            encrypt_chat_str(c, &text)
        } else {
            text
        }
    } else {
        text
    };
    let _ = s.cmd_tx.send(CtrlCmd::Send(ClientMsg::SendMessage {
        channel_id: channel_id as u64,
        content: wire_content,
        encrypted: use_e2ee,
        reply_to: None,
        attachment: None,
    }));
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeSetPresence(
    mut env: JNIEnv,
    _class: JClass,
    presence: JString,
    custom_status: JString,
) {
    let p_str: String = env
        .get_string(&presence)
        .map(|s| s.into())
        .unwrap_or_default();
    let cs_str: String = env
        .get_string(&custom_status)
        .map(|s| s.into())
        .unwrap_or_default();
    let p = match p_str.as_str() {
        "away" => PresenceStatus::Away,
        "dnd" => PresenceStatus::DoNotDisturb,
        "offline" => PresenceStatus::Offline,
        _ => PresenceStatus::Online,
    };
    if let Some(s) = session_slot().lock().as_ref() {
        let _ = s.cmd_tx.send(CtrlCmd::Send(ClientMsg::UpdatePresence {
            presence: p,
            custom_status: cs_str,
            activity: ActivityInfo::default(),
        }));
    }
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativePollSnapshot(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let snap = state().lock().clone();
    let json = serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into());
    env.new_string(json)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
