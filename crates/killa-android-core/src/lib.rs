use anyhow::{Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jlong, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use killa_protocol::{
    ActivityInfo, AvatarCosmetic, ChannelId, ChannelInfo, ChannelKind, ChatMessage, ClientMsg,
    HardwareCapabilities, IdentityKeyPair, InviteLink, OfflineMember, PresenceStatus, RoomCipher,
    ServerMsg, ServerStats, UserId, UserInfo, MAX_AVATAR_B64_LEN, MAX_CONTROL_MSG_BYTES, QUIC_ALPN,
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

#[derive(Debug, Clone, Serialize, Default)]
struct AndroidCallInfo {
    call_id: u64,
    peer_user_id: UserId,
    peer_name: String,
    channel_id: ChannelId,
}

/// Full JSON snapshot polled by Kotlin Jetpack Compose at ~10 Hz.
#[derive(Debug, Clone, Serialize, Default)]
struct AndroidUiSnapshot {
    connected: bool,
    connecting: bool,
    status_error: Option<String>,
    auth_info_msg: Option<String>,
    /// "signin", "verify", "confirm_reset"
    auth_stage: String,
    auth_email: String,
    auth_username: String,
    auth_session_token: String,
    server_name: String,
    server_icon_b64: Option<String>,
    my_user_id: Option<UserId>,
    rtt_ms: f32,
    server_stats: ServerStats,
    channels: Vec<ChannelInfo>,
    users: Vec<UserInfo>,
    offline_members: Vec<OfflineMember>,
    messages_by_channel: HashMap<ChannelId, Vec<ChatMessage>>,
    my_voice_channel: Option<ChannelId>,
    e2ee_enabled: bool,
    incoming_call: Option<AndroidCallInfo>,
    outgoing_call: Option<AndroidCallInfo>,
    active_private_call: Option<AndroidCallInfo>,
    call_notice: Option<String>,
}

enum CtrlCmd {
    Send(ClientMsg),
    Disconnect,
}

struct SessionHandle {
    invite_key: String,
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
            auth_stage: "signin".into(),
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

/// CRITICAL: Little-endian u32 length framing — MUST match `killa-server/src/handler.rs`!
async fn write_ctrl(send: &mut quinn::SendStream, msg: &ClientMsg) -> Result<()> {
    let payload = serde_json::to_vec(msg)?;
    let len = payload.len() as u32;
    send.write_all(&len.to_le_bytes()).await?;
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
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_CONTROL_MSG_BYTES {
        anyhow::bail!("invalid control frame length: {len}");
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await?;
    Ok(Some(serde_json::from_slice(&buf)?))
}

/// Mobile-hardened QUIC config:
/// - `initial_mtu(1200)` + `mtu_discovery_config(None)` avoids silent UDP packet drops on 4G/5G CGNAT/NAT64.
/// - `keep_alive_interval(3s)` keeps aggressive mobile carrier UDP NAT bindings open.
fn build_client_config(pin: [u8; 32]) -> Result<quinn::ClientConfig> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedCertVerifier {
            expected_sha256: pin,
        }))
        .with_no_client_auth();
    tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls)?;
    let mut transport = quinn::TransportConfig::default();
    transport.initial_mtu(1200);
    transport.mtu_discovery_config(None);
    transport.keep_alive_interval(Some(Duration::from_secs(3)));
    transport.max_idle_timeout(Some(Duration::from_secs(25).try_into()?));
    transport.datagram_receive_buffer_size(Some(512 * 1024));
    transport.datagram_send_buffer_size(256 * 1024);
    transport.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    let mut cfg = quinn::ClientConfig::new(Arc::new(quic_crypto));
    cfg.transport_config(Arc::new(transport));
    Ok(cfg)
}

fn resolve_addrs(invite: &InviteLink) -> Result<Vec<SocketAddr>> {
    let target = format!("{}:{}", invite.host, invite.port);
    let mut addrs: Vec<SocketAddr> = target
        .to_socket_addrs()
        .with_context(|| format!("DNS lookup failed for {target}"))?
        .collect();
    addrs.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });
    if addrs.is_empty() {
        anyhow::bail!("No address resolved for {target}");
    }
    Ok(addrs)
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
        ServerMsg::AuthChallenge { email, message } => {
            st.connecting = false;
            st.auth_email = email;
            st.auth_stage = "verify".into();
            st.auth_info_msg = Some(message);
            st.status_error = None;
        }
        ServerMsg::AuthResetSent { email, message } => {
            st.connecting = false;
            st.auth_email = email;
            st.auth_stage = "confirm_reset".into();
            st.auth_info_msg = Some(message);
            st.status_error = None;
        }
        ServerMsg::AuthSuccess {
            session_token,
            email,
            username,
        } => {
            st.auth_session_token = session_token;
            st.auth_email = email;
            st.auth_username = username;
            st.auth_info_msg = None;
            st.status_error = None;
        }
        ServerMsg::AuthError { message } => {
            st.connecting = false;
            if message.starts_with("Password updated!") {
                st.auth_stage = "signin".into();
                st.auth_info_msg = Some(message);
                st.status_error = None;
            } else {
                if message.contains("Session expired") {
                    st.auth_session_token.clear();
                }
                st.status_error = Some(message);
            }
        }
        ServerMsg::Welcome {
            user_id,
            server_name,
            channels,
            users,
            stats,
            offline_members,
            server_icon_b64,
            ..
        } => {
            st.connected = true;
            st.connecting = false;
            st.status_error = None;
            st.auth_info_msg = None;
            st.auth_stage = "signin".into();
            st.my_user_id = Some(user_id);
            st.server_name = server_name;
            st.server_icon_b64 = server_icon_b64;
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
        ServerMsg::ServerUpdated {
            server_name,
            server_icon_b64,
        } => {
            st.server_name = server_name;
            st.server_icon_b64 = server_icon_b64;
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
        ServerMsg::IncomingCall {
            call_id,
            from_user_id,
            from_name,
        } => {
            st.incoming_call = Some(AndroidCallInfo {
                call_id,
                peer_user_id: from_user_id,
                peer_name: from_name,
                channel_id: 0,
            });
            st.call_notice = None;
        }
        ServerMsg::CallRinging {
            call_id,
            target_user_id,
            target_name,
        } => {
            st.outgoing_call = Some(AndroidCallInfo {
                call_id,
                peer_user_id: target_user_id,
                peer_name: target_name,
                channel_id: 0,
            });
            st.call_notice = None;
        }
        ServerMsg::CallConnected {
            call_id,
            channel_id,
            peer_user_id,
            peer_name,
        } => {
            st.incoming_call = None;
            st.outgoing_call = None;
            st.my_voice_channel = Some(channel_id);
            st.active_private_call = Some(AndroidCallInfo {
                call_id,
                peer_user_id,
                peer_name,
                channel_id,
            });
            st.call_notice = None;
        }
        ServerMsg::CallEnded { call_id, reason } => {
            if st.incoming_call.as_ref().is_some_and(|c| c.call_id == call_id || call_id == 0) {
                st.incoming_call = None;
            }
            if st.outgoing_call.as_ref().is_some_and(|c| c.call_id == call_id || call_id == 0) {
                st.outgoing_call = None;
            }
            if let Some(active) = &st.active_private_call {
                if active.call_id == call_id || call_id == 0 {
                    if st.my_voice_channel == Some(active.channel_id) {
                        st.my_voice_channel = None;
                    }
                    st.active_private_call = None;
                }
            }
            if !reason.trim().is_empty() {
                st.call_notice = Some(reason);
            }
        }
        _ => {}
    }
}

fn mobile_hw_caps() -> HardwareCapabilities {
    HardwareCapabilities {
        gpu_name: "Android".into(),
        adapter_vendor: "Mobile".into(),
        codecs: Vec::new(),
    }
}

fn send_or_start_auth(invite_str: String, initial_msg: ClientMsg) -> Result<()> {
    let invite = InviteLink::parse(invite_str.trim())?;
    let inv_key = format!("{}:{}/{}", invite.host, invite.port, invite.token);

    // Reuse existing open QUIC auth stream to the same server if still alive!
    {
        let guard = session_slot().lock();
        if let Some(existing) = guard.as_ref() {
            if existing.invite_key == inv_key {
                if existing.cmd_tx.send(CtrlCmd::Send(initial_msg.clone())).is_ok() {
                    let mut st = state().lock();
                    st.connecting = true;
                    st.status_error = None;
                    return Ok(());
                }
            }
        }
    }

    let cipher = derive_room_cipher(&invite);
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<CtrlCmd>();

    if let Some(old) = session_slot().lock().take() {
        let _ = old.cmd_tx.send(CtrlCmd::Disconnect);
    }

    {
        let mut st = state().lock();
        st.connected = false;
        st.connecting = true;
        st.status_error = None;
        st.e2ee_enabled = true;
    }

    *session_slot().lock() = Some(SessionHandle {
        invite_key: inv_key,
        cmd_tx: cmd_tx.clone(),
        room_cipher: Some(cipher.clone()),
    });

    rt().spawn(async move {
        let run = async {
            let addrs = resolve_addrs(&invite)?;
            let mut last_err = anyhow::anyhow!("QUIC connect failed");
            let mut connected_conn = None;

            for addr in addrs {
                // On mobile data (4G/5G NAT64 / CGNAT), try matching family socket cleanly.
                let bind_addr: SocketAddr = if addr.is_ipv6() {
                    "[::]:0".parse()?
                } else {
                    "0.0.0.0:0".parse()?
                };
                let mut ep = match quinn::Endpoint::client(bind_addr) {
                    Ok(e) => e,
                    Err(e) => {
                        last_err = e.into();
                        continue;
                    }
                };
                ep.set_default_client_config(build_client_config(invite.cert_pin)?);
                match ep.connect(addr, "killa-kiwi.local") {
                    Ok(connecting) => {
                        match tokio::time::timeout(Duration::from_secs(15), connecting).await {
                            Ok(Ok(conn)) => {
                                connected_conn = Some(conn);
                                break;
                            }
                            Ok(Err(e)) => {
                                last_err = anyhow::anyhow!("QUIC handshake failed ({addr}): {e}");
                            }
                            Err(_) => {
                                last_err = anyhow::anyhow!(
                                    "QUIC timed out ({addr}) — carrier may block UDP 7777 or network switched"
                                );
                            }
                        }
                    }
                    Err(e) => {
                        last_err = e.into();
                    }
                }
            }

            let conn = connected_conn.ok_or(last_err)?;
            let (mut send, mut recv) = conn.open_bi().await?;
            write_ctrl(&mut send, &initial_msg).await?;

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
                        if state().lock().connected {
                            last_ping_sent = Instant::now();
                            let _ = write_ctrl(&mut send, &ClientMsg::Ping { nonce: 1, client_time_us: 0 }).await;
                        }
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
        st.incoming_call = None;
        st.outgoing_call = None;
        st.active_private_call = None;
        if let Err(e) = run {
            st.status_error = Some(format!("{e}"));
        }
        *session_slot().lock() = None;
    });

    Ok(())
}

fn jstr(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(|v| v.into()).unwrap_or_default()
}

fn wrap_auth_call(res: Result<()>) -> jboolean {
    match res {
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
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeAuthLogin(
    mut env: JNIEnv,
    _class: JClass,
    invite: JString,
    email: JString,
    password: JString,
) -> jboolean {
    let inv_s = jstr(&mut env, &invite);
    let em = jstr(&mut env, &email);
    let pw = jstr(&mut env, &password);
    let token = InviteLink::parse(inv_s.trim()).map(|i| i.token).unwrap_or_default();
    let keys = IdentityKeyPair::generate();
    wrap_auth_call(send_or_start_auth(
        inv_s,
        ClientMsg::AuthLogin {
            invite_token: token,
            email: em,
            password: pw,
            pubkey: keys.public_bytes(),
            hw_caps: mobile_hw_caps(),
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeAuthRegister(
    mut env: JNIEnv,
    _class: JClass,
    invite: JString,
    email: JString,
    username: JString,
    password: JString,
) -> jboolean {
    let inv_s = jstr(&mut env, &invite);
    let em = jstr(&mut env, &email);
    let un = jstr(&mut env, &username);
    let pw = jstr(&mut env, &password);
    let token = InviteLink::parse(inv_s.trim()).map(|i| i.token).unwrap_or_default();
    wrap_auth_call(send_or_start_auth(
        inv_s,
        ClientMsg::AuthRegister {
            invite_token: token,
            email: em,
            username: un,
            password: pw,
            accent_color: [163, 230, 0],
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeAuthVerify(
    mut env: JNIEnv,
    _class: JClass,
    invite: JString,
    email: JString,
    code: JString,
) -> jboolean {
    let inv_s = jstr(&mut env, &invite);
    let em = jstr(&mut env, &email);
    let cd = jstr(&mut env, &code);
    let token = InviteLink::parse(inv_s.trim()).map(|i| i.token).unwrap_or_default();
    let keys = IdentityKeyPair::generate();
    wrap_auth_call(send_or_start_auth(
        inv_s,
        ClientMsg::AuthVerify {
            invite_token: token,
            email: em,
            code: cd,
            pubkey: keys.public_bytes(),
            hw_caps: mobile_hw_caps(),
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeAuthResendCode(
    mut env: JNIEnv,
    _class: JClass,
    invite: JString,
    email: JString,
) -> jboolean {
    let inv_s = jstr(&mut env, &invite);
    let em = jstr(&mut env, &email);
    let token = InviteLink::parse(inv_s.trim()).map(|i| i.token).unwrap_or_default();
    wrap_auth_call(send_or_start_auth(
        inv_s,
        ClientMsg::AuthResendCode {
            invite_token: token,
            email: em,
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeAuthResumeSession(
    mut env: JNIEnv,
    _class: JClass,
    invite: JString,
    session_token: JString,
) -> jboolean {
    let inv_s = jstr(&mut env, &invite);
    let tok = jstr(&mut env, &session_token);
    let inv_tok = InviteLink::parse(inv_s.trim()).map(|i| i.token).unwrap_or_default();
    let keys = IdentityKeyPair::generate();
    wrap_auth_call(send_or_start_auth(
        inv_s,
        ClientMsg::AuthSession {
            invite_token: inv_tok,
            session_token: tok,
            pubkey: keys.public_bytes(),
            hw_caps: mobile_hw_caps(),
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeAuthRequestReset(
    mut env: JNIEnv,
    _class: JClass,
    invite: JString,
    email: JString,
) -> jboolean {
    let inv_s = jstr(&mut env, &invite);
    let em = jstr(&mut env, &email);
    let token = InviteLink::parse(inv_s.trim()).map(|i| i.token).unwrap_or_default();
    wrap_auth_call(send_or_start_auth(
        inv_s,
        ClientMsg::AuthRequestReset {
            invite_token: token,
            email: em,
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeAuthConfirmReset(
    mut env: JNIEnv,
    _class: JClass,
    invite: JString,
    email: JString,
    code: JString,
    new_password: JString,
) -> jboolean {
    let inv_s = jstr(&mut env, &invite);
    let em = jstr(&mut env, &email);
    let cd = jstr(&mut env, &code);
    let pw = jstr(&mut env, &new_password);
    let token = InviteLink::parse(inv_s.trim()).map(|i| i.token).unwrap_or_default();
    wrap_auth_call(send_or_start_auth(
        inv_s,
        ClientMsg::AuthConfirmReset {
            invite_token: token,
            email: em,
            code: cd,
            new_password: pw,
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeAuthFederated(
    mut env: JNIEnv,
    _class: JClass,
    invite: JString,
    email: JString,
    username: JString,
    avatar_b64: JString,
    cosmetic_id: JString,
) -> jboolean {
    let inv_s = jstr(&mut env, &invite);
    let em = jstr(&mut env, &email);
    let un = jstr(&mut env, &username);
    let av = jstr(&mut env, &avatar_b64);
    let cos = AvatarCosmetic::from_id_str(&jstr(&mut env, &cosmetic_id));
    let token = InviteLink::parse(inv_s.trim()).map(|i| i.token).unwrap_or_default();
    let keys = IdentityKeyPair::generate();
    let safe_av = if av.trim().is_empty() || av.len() > MAX_AVATAR_B64_LEN {
        None
    } else {
        Some(av.trim().to_string())
    };
    wrap_auth_call(send_or_start_auth(
        inv_s,
        ClientMsg::AuthFederated {
            invite_token: token,
            email: em,
            username: un,
            accent_color: [163, 230, 0],
            avatar_b64: safe_av,
            avatar_cosmetic: cos,
            pubkey: keys.public_bytes(),
            hw_caps: mobile_hw_caps(),
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeUpdateProfile(
    mut env: JNIEnv,
    _class: JClass,
    r: jni::sys::jint,
    g: jni::sys::jint,
    b: jni::sys::jint,
    avatar_b64: JString,
    update_avatar: jboolean,
    cosmetic_id: JString,
) {
    let av = jstr(&mut env, &avatar_b64);
    let cos = AvatarCosmetic::from_id_str(&jstr(&mut env, &cosmetic_id));
    let av_opt = if update_avatar == JNI_TRUE {
        if av.len() > MAX_AVATAR_B64_LEN {
            return;
        }
        Some(av.trim().to_string())
    } else {
        None
    };
    if let Some(s) = session_slot().lock().as_ref() {
        let _ = s.cmd_tx.send(CtrlCmd::Send(ClientMsg::UpdateProfile {
            accent_color: [
                r.clamp(0, 255) as u8,
                g.clamp(0, 255) as u8,
                b.clamp(0, 255) as u8,
            ],
            avatar_b64: av_opt,
            avatar_cosmetic: Some(cos),
        }));
    }
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeUpdateServerIcon(
    mut env: JNIEnv,
    _class: JClass,
    icon_b64: JString,
) {
    let raw = jstr(&mut env, &icon_b64);
    let trimmed = raw.trim();
    if trimmed.len() > MAX_AVATAR_B64_LEN {
        return;
    }
    let icon_opt = if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    };
    if let Some(s) = session_slot().lock().as_ref() {
        let _ = s
            .cmd_tx
            .send(CtrlCmd::Send(ClientMsg::UpdateServerIcon { icon_b64: icon_opt }));
    }
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeSignOut(
    mut env: JNIEnv,
    _class: JClass,
    session_token: JString,
) {
    let tok = jstr(&mut env, &session_token);
    if let Some(s) = session_slot().lock().take() {
        if !tok.is_empty() {
            let _ = s.cmd_tx.send(CtrlCmd::Send(ClientMsg::AuthLogout {
                session_token: tok,
            }));
        }
        let _ = s.cmd_tx.send(CtrlCmd::Disconnect);
    }
    let mut st = state().lock();
    st.connected = false;
    st.connecting = false;
    st.incoming_call = None;
    st.outgoing_call = None;
    st.active_private_call = None;
    st.auth_session_token.clear();
    st.auth_stage = "signin".into();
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
    st.incoming_call = None;
    st.outgoing_call = None;
    st.active_private_call = None;
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeSendMessage(
    mut env: JNIEnv,
    _class: JClass,
    channel_id: jlong,
    content: JString,
    encrypted: jboolean,
) {
    let text = jstr(&mut env, &content);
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
    let p_str = jstr(&mut env, &presence);
    let cs_str = jstr(&mut env, &custom_status);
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
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeCallUser(
    _env: JNIEnv,
    _class: JClass,
    target_user_id: jlong,
) {
    if let Some(s) = session_slot().lock().as_ref() {
        let _ = s.cmd_tx.send(CtrlCmd::Send(ClientMsg::CallUser {
            target_user_id: target_user_id as UserId,
        }));
    }
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeAcceptCall(
    _env: JNIEnv,
    _class: JClass,
    call_id: jlong,
) {
    if let Some(s) = session_slot().lock().as_ref() {
        let _ = s.cmd_tx.send(CtrlCmd::Send(ClientMsg::AcceptCall {
            call_id: call_id as u64,
        }));
    }
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeDeclineCall(
    _env: JNIEnv,
    _class: JClass,
    call_id: jlong,
) {
    {
        let mut st = state().lock();
        if st.incoming_call.as_ref().is_some_and(|c| c.call_id == call_id as u64) {
            st.incoming_call = None;
        }
        if st.outgoing_call.as_ref().is_some_and(|c| c.call_id == call_id as u64) {
            st.outgoing_call = None;
        }
    }
    if let Some(s) = session_slot().lock().as_ref() {
        let _ = s.cmd_tx.send(CtrlCmd::Send(ClientMsg::DeclineCall {
            call_id: call_id as u64,
        }));
    }
}

#[no_mangle]
pub extern "system" fn Java_com_killakiwi_app_KillaNative_nativeEndCall(
    _env: JNIEnv,
    _class: JClass,
    call_id: jlong,
) {
    {
        let mut st = state().lock();
        if let Some(active) = &st.active_private_call {
            if active.call_id == call_id as u64 {
                if st.my_voice_channel == Some(active.channel_id) {
                    st.my_voice_channel = None;
                }
                st.active_private_call = None;
            }
        }
    }
    if let Some(s) = session_slot().lock().as_ref() {
        let _ = s.cmd_tx.send(CtrlCmd::Send(ClientMsg::EndCall {
            call_id: call_id as u64,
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
