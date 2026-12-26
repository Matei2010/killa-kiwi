use anyhow::{anyhow, Result};
use chrono::Utc;
use killa_protocol::{
    ActivityInfo, AudioSenderConfig, AvatarCosmetic, BlobStreamReq, BlobStreamResp, ClientMsg,
    NetworkConfig, OfflineMember, PresenceStatus, ServerMsg, SoundboardClipInfo, UserInfo,
    MAX_AVATAR_B64_LEN, MAX_CONTROL_MSG_BYTES,
};
use parking_lot::RwLock;
use quinn::{Connection, RecvStream, SendStream};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::auth;
use crate::mailer;
use crate::sfu::route_datagram;
use crate::state::{PeerState, ServerState, Subscription};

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
    if len > MAX_CONTROL_MSG_BYTES {
        return Err(anyhow!("control frame exceeds max limit ({len})"));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

struct AuthedJoin {
    account_id: Option<i64>,
    display_name: String,
    pubkey: [u8; 32],
    hw_caps: killa_protocol::HardwareCapabilities,
    accent_color: [u8; 3],
    avatar_b64: Option<String>,
    avatar_cosmetic: AvatarCosmetic,
    auth_success: Option<(String, String, String)>, // (session_token, email, username)
}

async fn send_verification_code_email(
    state: &ServerState,
    email: &str,
    username: &str,
    purpose: &str,
    is_reset: bool,
) -> std::result::Result<String, String> {
    let code = auth::generate_6_digit_code();
    state
        .db
        .upsert_verification_code(email, purpose, &code, 15 * 60)
        .map_err(|e| format!("Failed saving verification code: {e}"))?;

    if let Some(smtp) = &state.smtp {
        match mailer::send_code_email(smtp, email, username, &code, is_reset).await {
            Ok(()) => {
                info!("sent {purpose} code email to {email}");
                Ok(format!(
                    "We sent a 6-digit code to {email}. Check your inbox (and spam folder)."
                ))
            }
            Err(e) => {
                warn!("SMTP delivery failed for {email}: {e}");
                Err(format!("Failed sending email: {e}"))
            }
        }
    } else {
        warn!("SMTP not configured! Admin fallback {purpose} code for {email}: {code}");
        Err("Email sending is not configured on the VPS yet. Ask the server owner to add KILLA_SMTP_USER & KILLA_SMTP_PASS.".into())
    }
}

pub async fn handle_connection(state: Arc<ServerState>, conn: Connection) {
    let remote = conn.remote_address();
    let (mut send, mut recv) = match conn.accept_bi().await {
        Ok(pair) => pair,
        Err(e) => {
            debug!("failed to accept control bi stream from {remote}: {e}");
            return;
        }
    };

    // Pre-authentication handshake loop: allows Register -> Verify / Resend / Reset / Login / Session
    // on the same TLS-pinned QUIC stream until the user is verified and enters the room.
    let joined: AuthedJoin = loop {
        let msg: ClientMsg = match read_json_frame(&mut recv).await {
            Ok(m) => m,
            Err(e) => {
                debug!("pre-auth stream closed from {remote}: {e}");
                return;
            }
        };

        match msg {
            ClientMsg::Hello {
                username,
                invite_token,
                pubkey,
                hw_caps,
                accent_color,
            } => {
                if invite_token.trim() != state.invite_token {
                    let _ = write_json_frame(
                        &mut send,
                        &ServerMsg::AuthError {
                            message: "Invalid invite link / server token.".into(),
                        },
                    )
                    .await;
                    warn!("rejected invalid invite token from {remote}");
                    return;
                }
                if state.require_auth {
                    let _ = write_json_frame(
                        &mut send,
                        &ServerMsg::AuthError {
                            message: "This server requires an account. Please update Killa Kiwi (v0.8.0+) and Sign In or Create Account.".into(),
                        },
                    )
                    .await;
                    continue;
                }
                let clean = username.trim();
                let display_name = if clean.is_empty() {
                    "KillaGuest".to_string()
                } else {
                    clean.chars().take(32).collect()
                };
                break AuthedJoin {
                    account_id: None,
                    display_name,
                    pubkey,
                    hw_caps,
                    accent_color,
                    avatar_b64: None,
                    avatar_cosmetic: AvatarCosmetic::None,
                    auth_success: None,
                };
            }
            ClientMsg::AuthRegister {
                invite_token,
                email,
                username,
                password,
                accent_color,
            } => {
                if invite_token.trim() != state.invite_token {
                    let _ = write_json_frame(
                        &mut send,
                        &ServerMsg::AuthError {
                            message: "Invalid invite link / server token.".into(),
                        },
                    )
                    .await;
                    continue;
                }
                let norm_email = match auth::normalize_email(&email) {
                    Ok(e) => e,
                    Err(e) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                        continue;
                    }
                };
                let norm_user = match auth::normalize_username(&username) {
                    Ok(u) => u,
                    Err(e) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                        continue;
                    }
                };
                if let Err(e) = auth::validate_password(&password) {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                    continue;
                }
                let pw_hash = auth::hash_password(&password);
                match state.db.create_or_update_unverified_account(
                    &norm_email,
                    &norm_user,
                    &pw_hash,
                    accent_color,
                ) {
                    Ok(acc) => {
                        match send_verification_code_email(&state, &acc.email, &acc.username, "verify", false).await {
                            Ok(msg_txt) => {
                                let _ = write_json_frame(
                                    &mut send,
                                    &ServerMsg::AuthChallenge {
                                        email: acc.email,
                                        message: msg_txt,
                                    },
                                )
                                .await;
                            }
                            Err(err_txt) => {
                                let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: err_txt }).await;
                            }
                        }
                    }
                    Err(err_txt) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: err_txt }).await;
                    }
                }
            }
            ClientMsg::AuthResendCode {
                invite_token,
                email,
            } => {
                if invite_token.trim() != state.invite_token {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Invalid invite token.".into() }).await;
                    continue;
                }
                let norm_email = match auth::normalize_email(&email) {
                    Ok(e) => e,
                    Err(e) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                        continue;
                    }
                };
                let Some(acc) = state.db.find_account_by_email(&norm_email) else {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "No account found for that email.".into() }).await;
                    continue;
                };
                if acc.verified {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "This account is already verified. Please Sign In.".into() }).await;
                    continue;
                }
                match send_verification_code_email(&state, &acc.email, &acc.username, "verify", false).await {
                    Ok(msg_txt) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthChallenge { email: acc.email, message: msg_txt }).await;
                    }
                    Err(err_txt) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: err_txt }).await;
                    }
                }
            }
            ClientMsg::AuthVerify {
                invite_token,
                email,
                code,
                pubkey,
                hw_caps,
            } => {
                if invite_token.trim() != state.invite_token {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Invalid invite token.".into() }).await;
                    continue;
                }
                let norm_email = match auth::normalize_email(&email) {
                    Ok(e) => e,
                    Err(e) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                        continue;
                    }
                };
                let Some(acc) = state.db.find_account_by_email(&norm_email) else {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Account not found. Please register again.".into() }).await;
                    continue;
                };
                if let Err(e) = state.db.verify_and_consume_code(&acc.email, "verify", &code) {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                    continue;
                }
                let _ = state.db.mark_account_verified(acc.id);
                let session_token = auth::generate_session_token();
                let _ = state.db.create_session(acc.id, &session_token);
                break AuthedJoin {
                    account_id: Some(acc.id),
                    display_name: acc.username.clone(),
                    pubkey,
                    hw_caps,
                    accent_color: acc.accent_color,
                    avatar_b64: acc.avatar_b64,
                    avatar_cosmetic: acc.avatar_cosmetic,
                    auth_success: Some((session_token, acc.email, acc.username)),
                };
            }
            ClientMsg::AuthLogin {
                invite_token,
                email,
                password,
                pubkey,
                hw_caps,
            } => {
                if invite_token.trim() != state.invite_token {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Invalid invite link / server token.".into() }).await;
                    continue;
                }
                let norm_email = match auth::normalize_email(&email) {
                    Ok(e) => e,
                    Err(e) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                        continue;
                    }
                };
                let Some(acc) = state.db.find_account_by_email(&norm_email) else {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Invalid email or password.".into() }).await;
                    continue;
                };
                if !auth::verify_password(&password, &acc.password_hash) {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Invalid email or password.".into() }).await;
                    continue;
                }
                if !acc.verified {
                    match send_verification_code_email(&state, &acc.email, &acc.username, "verify", false).await {
                        Ok(msg_txt) => {
                            let _ = write_json_frame(&mut send, &ServerMsg::AuthChallenge { email: acc.email, message: msg_txt }).await;
                        }
                        Err(err_txt) => {
                            let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: err_txt }).await;
                        }
                    }
                    continue;
                }
                state.db.touch_account_last_seen(acc.id);
                let session_token = auth::generate_session_token();
                let _ = state.db.create_session(acc.id, &session_token);
                break AuthedJoin {
                    account_id: Some(acc.id),
                    display_name: acc.username.clone(),
                    pubkey,
                    hw_caps,
                    accent_color: acc.accent_color,
                    avatar_b64: acc.avatar_b64,
                    avatar_cosmetic: acc.avatar_cosmetic,
                    auth_success: Some((session_token, acc.email, acc.username)),
                };
            }
            ClientMsg::AuthSession {
                invite_token,
                session_token,
                pubkey,
                hw_caps,
            } => {
                if invite_token.trim() != state.invite_token {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Invalid invite link / server token.".into() }).await;
                    continue;
                }
                let Some(acc) = state.db.resolve_session(session_token.trim()) else {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Session expired. Please Sign In with your email & password.".into() }).await;
                    continue;
                };
                state.db.touch_account_last_seen(acc.id);
                break AuthedJoin {
                    account_id: Some(acc.id),
                    display_name: acc.username.clone(),
                    pubkey,
                    hw_caps,
                    accent_color: acc.accent_color,
                    avatar_b64: acc.avatar_b64,
                    avatar_cosmetic: acc.avatar_cosmetic,
                    auth_success: Some((session_token, acc.email, acc.username)),
                };
            }
            ClientMsg::AuthRequestReset {
                invite_token,
                email,
            } => {
                if invite_token.trim() != state.invite_token {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Invalid invite token.".into() }).await;
                    continue;
                }
                let norm_email = match auth::normalize_email(&email) {
                    Ok(e) => e,
                    Err(e) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                        continue;
                    }
                };
                if let Some(acc) = state.db.find_account_by_email(&norm_email) {
                    match send_verification_code_email(&state, &acc.email, &acc.username, "reset", true).await {
                        Ok(msg_txt) => {
                            let _ = write_json_frame(&mut send, &ServerMsg::AuthResetSent { email: acc.email, message: msg_txt }).await;
                        }
                        Err(err_txt) => {
                            let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: err_txt }).await;
                        }
                    }
                } else {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "No account registered with that email.".into() }).await;
                }
            }
            ClientMsg::AuthConfirmReset {
                invite_token,
                email,
                code,
                new_password,
            } => {
                if invite_token.trim() != state.invite_token {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: "Invalid invite token.".into() }).await;
                    continue;
                }
                let norm_email = match auth::normalize_email(&email) {
                    Ok(e) => e,
                    Err(e) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                        continue;
                    }
                };
                if let Err(e) = auth::validate_password(&new_password) {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                    continue;
                }
                if let Err(e) = state.db.verify_and_consume_code(&norm_email, "reset", &code) {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e.into() }).await;
                    continue;
                }
                let pw_hash = auth::hash_password(&new_password);
                if let Err(e) = state.db.update_account_password(&norm_email, &pw_hash) {
                    let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: format!("Password update failed: {e}") }).await;
                    continue;
                }
                if let Some(acc) = state.db.find_account_by_email(&norm_email) {
                    state.db.delete_sessions_for_account(acc.id);
                }
                let _ = write_json_frame(
                    &mut send,
                    &ServerMsg::AuthError {
                        message: "Password updated! You can now Sign In with your new password.".into(),
                    },
                )
                .await;
            }
            ClientMsg::AuthLogout { session_token } => {
                state.db.delete_session(&session_token);
                return;
            }
            ClientMsg::AuthFederated {
                invite_token,
                email,
                username,
                accent_color,
                avatar_b64,
                avatar_cosmetic,
                pubkey,
                hw_caps,
            } => {
                if invite_token.trim() != state.invite_token {
                    let _ = write_json_frame(
                        &mut send,
                        &ServerMsg::AuthError {
                            message: "Invalid invite link / server token.".into(),
                        },
                    )
                    .await;
                    continue;
                }
                if !state.allow_federated && state.require_auth {
                    let _ = write_json_frame(
                        &mut send,
                        &ServerMsg::AuthError {
                            message: "This server requires direct Email + Password sign-in.".into(),
                        },
                    )
                    .await;
                    continue;
                }
                let norm_email = auth::normalize_email(&email)
                    .unwrap_or_else(|_| format!("{}@federated.killa", username.trim().to_ascii_lowercase()));
                let norm_user = auth::normalize_username(&username).unwrap_or_else(|_| "KillaUser".into());
                let safe_av = avatar_b64
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= MAX_AVATAR_B64_LEN);
                match state.db.upsert_federated_account(
                    &norm_email,
                    &norm_user,
                    accent_color,
                    safe_av,
                    avatar_cosmetic,
                ) {
                    Ok(acc) => {
                        let session_token = auth::generate_session_token();
                        let _ = state.db.create_session(acc.id, &session_token);
                        break AuthedJoin {
                            account_id: Some(acc.id),
                            display_name: acc.username.clone(),
                            pubkey,
                            hw_caps,
                            accent_color: acc.accent_color,
                            avatar_b64: acc.avatar_b64,
                            avatar_cosmetic: acc.avatar_cosmetic,
                            auth_success: Some((session_token, acc.email, acc.username)),
                        };
                    }
                    Err(e) => {
                        let _ = write_json_frame(&mut send, &ServerMsg::AuthError { message: e }).await;
                        continue;
                    }
                }
            }
            _ => {
                let _ = write_json_frame(
                    &mut send,
                    &ServerMsg::AuthError {
                        message: "Please sign in first.".into(),
                    },
                )
                .await;
            }
        }
    };

    let user_id = state.alloc_user_id();
    let display_name = joined.display_name;
    let account_id = joined.account_id;

    // Enforce single active connection per verified account (fixes duplicate online user bug!).
    if let Some(acc_id) = account_id {
        state.evict_existing_account_sessions(acc_id, Some(user_id));
    }

    let user_info = UserInfo {
        id: user_id,
        name: display_name.clone(),
        pubkey: joined.pubkey,
        voice_channel: None,
        muted: false,
        deafened: false,
        speaking: false,
        audio_config: AudioSenderConfig::default(),
        streaming: None,
        hw_caps: joined.hw_caps,
        accent_color: joined.accent_color,
        avatar_b64: joined.avatar_b64,
        avatar_cosmetic: joined.avatar_cosmetic,
        network: NetworkConfig::default(),
        presence: PresenceStatus::Online,
        custom_status: String::new(),
        activity: ActivityInfo::default(),
    };

    let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<ServerMsg>(256);
    let peer = Arc::new(PeerState {
        id: user_id,
        account_id,
        info: RwLock::new(user_info.clone()),
        conn: conn.clone(),
        ctrl_tx,
        subscriptions: RwLock::new(HashMap::new()),
        video_stats: parking_lot::Mutex::new(crate::state::VideoRelayStats::default()),
        echo_enabled: std::sync::atomic::AtomicBool::new(false),
    });

    state.peers.insert(user_id, peer.clone());
    if !state.require_auth {
        state.offline_members.remove(&display_name.to_ascii_lowercase());
    }
    info!("peer #{user_id} '{display_name}' (acc={account_id:?}) joined from {remote}");

    if let Some((session_token, email, username)) = joined.auth_success {
        if let Err(e) = write_json_frame(
            &mut send,
            &ServerMsg::AuthSuccess {
                session_token,
                email,
                username,
            },
        )
        .await
        {
            warn!("failed sending AuthSuccess to #{user_id}: {e}");
            state.peers.remove(&user_id);
    state.end_calls_for_user(user_id, &format!("{display_name} disconnected"));
            return;
        }
    }

    let channels = state.db.list_channels().unwrap_or_default();
    let soundboard = state.db.list_soundboard_clips().unwrap_or_default();
    let offline_snapshot = state.snapshot_offline_members();
    let welcome = ServerMsg::Welcome {
        user_id,
        server_name: state.server_name.clone(),
        channels: channels.clone(),
        users: state.snapshot_users_for(user_id),
        soundboard,
        stats: state.snapshot_stats(1.0),
        max_upload_mb: state.max_upload_mb,
        update_repo: state.update_repo.clone(),
        offline_members: offline_snapshot.clone(),
        server_icon_b64: state.server_icon_b64.read().clone(),
    };
    if let Err(e) = write_json_frame(&mut send, &welcome).await {
        warn!("failed sending Welcome to #{user_id}: {e}");
        state.peers.remove(&user_id);
    state.end_calls_for_user(user_id, &format!("{display_name} disconnected"));
        return;
    }

    state.broadcast_ctrl(ServerMsg::UserJoined(user_info), Some(user_id));
    state.broadcast_ctrl(ServerMsg::OfflineMembersUpdated(offline_snapshot), None);

    // Task 1: reliable control writer (tracks control egress bytes toward monthly quota).
    let w_state = state.clone();
    let writer_task = tokio::spawn(async move {
        while let Some(msg) = ctrl_rx.recv().await {
            let Ok(data) = serde_json::to_vec(&msg) else {
                continue;
            };
            let len = data.len() as u32;
            if send.write_all(&len.to_le_bytes()).await.is_err()
                || send.write_all(&data).await.is_err()
            {
                break;
            }
            w_state.record_control_egress(data.len() as u64 + 4);
        }
    });

    // Task 2: unreliable media datagram forwarder (zero-transcode SFU).
    let dg_state = state.clone();
    let dg_peer = peer.clone();
    let dg_conn = conn.clone();
    let datagram_task = tokio::spawn(async move {
        loop {
            match dg_conn.read_datagram().await {
                Ok(raw) => route_datagram(&dg_state, &dg_peer, raw),
                Err(_) => break,
            }
        }
    });

    // Task 3: additional bi-streams for file/clip/soundboard uploads & downloads.
    let blob_state = state.clone();
    let blob_conn = conn.clone();
    let blob_task = tokio::spawn(async move {
        while let Ok((s, r)) = blob_conn.accept_bi().await {
            let st = blob_state.clone();
            tokio::spawn(async move {
                if let Err(e) = handle_blob_stream(st, s, r).await {
                    debug!("blob stream ended: {e}");
                }
            });
        }
    });

    // Main control reader loop.
    loop {
        let msg: ClientMsg = match read_json_frame(&mut recv).await {
            Ok(m) => m,
            Err(_) => break,
        };
        dispatch_control_msg(&state, &peer, msg);
    }

    writer_task.abort();
    datagram_task.abort();
    blob_task.abort();
    let (last_accent, last_avatar, last_cosmetic) = {
        let info = peer.info.read();
        (info.accent_color, info.avatar_b64.clone(), info.avatar_cosmetic)
    };
    state.peers.remove(&user_id);
    state.end_calls_for_user(user_id, &format!("{display_name} disconnected"));
    if let Some(acc_id) = account_id {
        state.db.touch_account_last_seen(acc_id);
    } else if !state.require_auth {
        let still_online = state
            .peers
            .iter()
            .any(|p| p.value().info.read().name.eq_ignore_ascii_case(&display_name));
        if !still_online {
            state.offline_members.insert(
                display_name.to_ascii_lowercase(),
                OfflineMember {
                    name: display_name.clone(),
                    accent_color: last_accent,
                    last_seen_unix_ms: Utc::now().timestamp_millis(),
                    avatar_b64: last_avatar,
                    avatar_cosmetic: last_cosmetic,
                },
            );
        }
    }
    state.broadcast_ctrl(ServerMsg::UserLeft { user_id }, None);
    state.broadcast_ctrl(
        ServerMsg::OfflineMembersUpdated(state.snapshot_offline_members()),
        None,
    );
    info!("peer #{user_id} '{display_name}' left");
}

fn dispatch_control_msg(state: &ServerState, peer: &PeerState, msg: ClientMsg) {
    match msg {
        ClientMsg::Hello { .. } => {}
        ClientMsg::CreateChannel { name, kind, topic } => {
            if name.trim().is_empty() {
                return;
            }
            match state.db.create_channel(&name, kind, &topic) {
                Ok(ch) => state.broadcast_ctrl(ServerMsg::ChannelCreated(ch), None),
                Err(e) => peer.send_ctrl(ServerMsg::Error {
                    message: format!("create channel failed: {e}"),
                }),
            }
        }
        ClientMsg::FetchHistory {
            channel_id,
            before_id,
            limit,
        } => {
            if let Ok(messages) = state.db.fetch_history(channel_id, before_id, limit) {
                peer.send_ctrl(ServerMsg::History {
                    channel_id,
                    messages,
                });
            }
        }
        ClientMsg::SendMessage {
            channel_id,
            content,
            encrypted,
            reply_to,
            attachment,
        } => {
            if content.trim().is_empty() && attachment.is_none() {
                return;
            }
            let author_name = peer.info.read().name.clone();
            match state.db.insert_message(
                channel_id,
                peer.id,
                &author_name,
                &content,
                encrypted,
                reply_to,
                attachment.as_ref(),
            ) {
                Ok(saved) => state.broadcast_ctrl(ServerMsg::MessageCreated(saved), None),
                Err(e) => peer.send_ctrl(ServerMsg::Error {
                    message: format!("message save failed: {e}"),
                }),
            }
        }
        ClientMsg::EditMessage {
            message_id,
            content,
            encrypted,
        } => {
            if let Ok(Some(channel_id)) = state.db.edit_message(message_id, peer.id, &content, encrypted) {
                state.broadcast_ctrl(
                    ServerMsg::MessageEdited {
                        message_id,
                        channel_id,
                        content,
                        encrypted,
                    },
                    None,
                );
            }
        }
        ClientMsg::DeleteMessage { message_id } => {
            if let Ok(Some(channel_id)) = state.db.delete_message(message_id, peer.id) {
                state.broadcast_ctrl(
                    ServerMsg::MessageDeleted {
                        message_id,
                        channel_id,
                    },
                    None,
                );
            }
        }
        ClientMsg::ToggleReaction { message_id, emoji } => {
            if let Ok(Some((channel_id, reactions))) =
                state.db.toggle_reaction(message_id, peer.id, &emoji)
            {
                state.broadcast_ctrl(
                    ServerMsg::ReactionsUpdated {
                        message_id,
                        channel_id,
                        reactions,
                    },
                    None,
                );
            }
        }
        ClientMsg::SearchMessages { channel_id, query } => {
            if let Ok(messages) = state.db.search_messages(channel_id, &query) {
                peer.send_ctrl(ServerMsg::SearchResults { query, messages });
            }
        }
        ClientMsg::JoinVoice { channel_id } => {
            if !state.can_join_voice_channel(peer.id, channel_id) {
                peer.send_ctrl(ServerMsg::Error {
                    message: "Cannot join a private 1-on-1 call.".into(),
                });
                return;
            }
            // If leaving an existing private call for a public channel, close the private call cleanly.
            if let Some(call) = state.find_user_call(peer.id) {
                if call.channel_id != channel_id {
                    let my_name = peer.info.read().name.clone();
                    state.end_calls_for_user(peer.id, &format!("{my_name} left the private call"));
                }
            }
            let updated = {
                let mut info = peer.info.write();
                info.voice_channel = Some(channel_id);
                info.clone()
            };
            state.broadcast_user_updated(&updated);
        }
        ClientMsg::LeaveVoice => {
            if state.find_user_call(peer.id).is_some() {
                let my_name = peer.info.read().name.clone();
                state.end_calls_for_user(peer.id, &format!("{my_name} ended the call"));
            }
            let updated = {
                let mut info = peer.info.write();
                info.voice_channel = None;
                info.speaking = false;
                info.streaming = None;
                info.clone()
            };
            state.broadcast_user_updated(&updated);
        }
        ClientMsg::UpdateVoiceState {
            muted,
            deafened,
            speaking,
            mut audio_config,
        } => {
            audio_config.clamp();
            let updated = {
                let mut info = peer.info.write();
                info.muted = muted;
                info.deafened = deafened;
                info.speaking = speaking;
                info.audio_config = audio_config;
                info.clone()
            };
            state.broadcast_user_updated(&updated);
        }
        ClientMsg::StartStream { mut config } => {
            config.clamp();
            let updated = {
                let mut info = peer.info.write();
                info.streaming = Some(config);
                info.clone()
            };
            state.broadcast_user_updated(&updated);
        }
        ClientMsg::StopStream => {
            let updated = {
                let mut info = peer.info.write();
                info.streaming = None;
                info.clone()
            };
            state.broadcast_user_updated(&updated);
        }
        ClientMsg::UpdateSubscription {
            target_user_id,
            mut video,
            mut audio,
        } => {
            video.clamp();
            audio.clamp();
            peer.subscriptions
                .write()
                .insert(target_user_id, Subscription { video, audio });
        }
        ClientMsg::RequestKeyframe {
            target_user_id,
            low_layer,
        } => {
            if let Some(target) = state.peers.get(&target_user_id) {
                target.send_ctrl(ServerMsg::KeyframeRequested { low_layer });
            }
        }
        ClientMsg::SendKeyEnvelope(mut env) => {
            env.from_user = peer.id;
            if let Some(target) = state.peers.get(&env.to_user) {
                target.send_ctrl(ServerMsg::KeyEnvelope(env));
            }
        }
        ClientMsg::TriggerSoundboard { clip_id } => {
            let (vc, name) = {
                let info = peer.info.read();
                (info.voice_channel, info.name.clone())
            };
            if let Some(channel_id) = vc {
                state.broadcast_voice_channel(
                    channel_id,
                    ServerMsg::SoundboardPlayed {
                        clip_id,
                        by_user_id: peer.id,
                        by_name: name,
                    },
                    None,
                );
            }
        }
        ClientMsg::RegisterSoundboardClip {
            id,
            name,
            duration_ms,
            size_bytes,
        } => {
            let uploader_name = peer.info.read().name.clone();
            let clip = SoundboardClipInfo {
                id,
                name,
                uploader_name,
                duration_ms,
                size_bytes,
            };
            if state.db.add_soundboard_clip(&clip).is_ok() {
                state.broadcast_ctrl(ServerMsg::SoundboardAdded(clip), None);
            }
        }
        ClientMsg::Ping {
            nonce,
            client_time_us,
        } => {
            peer.send_ctrl(ServerMsg::Pong {
                nonce,
                client_time_us,
                server_time_us: Utc::now().timestamp_micros() as u64,
            });
        }
        ClientMsg::SetServerEcho { enabled } => {
            peer.echo_enabled.store(enabled, Ordering::Relaxed);
        }
        ClientMsg::UpdatePresence {
            presence,
            custom_status,
            activity,
        } => {
            let clean_status: String = custom_status.trim().chars().take(64).collect();
            let updated = {
                let mut info = peer.info.write();
                info.presence = presence;
                info.custom_status = clean_status;
                info.activity = activity;
                info.clone()
            };
            state.broadcast_user_updated(&updated);
        }
        ClientMsg::UpdateProfile {
            accent_color,
            avatar_b64,
            avatar_cosmetic,
        } => {
            if let Some(av) = &avatar_b64 {
                if av.len() > MAX_AVATAR_B64_LEN {
                    peer.send_ctrl(ServerMsg::Error {
                        message: "Profile picture exceeds maximum allowed size (1 MB).".into(),
                    });
                    return;
                }
            }
            if let Some(acc_id) = peer.account_id {
                state.db.update_account_profile(
                    acc_id,
                    accent_color,
                    avatar_b64.as_deref(),
                    avatar_cosmetic,
                );
            }
            let updated = {
                let mut info = peer.info.write();
                info.accent_color = accent_color;
                if let Some(av) = avatar_b64 {
                    let trimmed = av.trim();
                    info.avatar_b64 = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    };
                }
                if let Some(cos) = avatar_cosmetic {
                    info.avatar_cosmetic = cos;
                }
                info.clone()
            };
            state.broadcast_user_updated(&updated);
        }
        ClientMsg::UpdateServerIcon { icon_b64 } => {
            let cleaned = icon_b64
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(ref data) = cleaned {
                if data.len() > MAX_AVATAR_B64_LEN {
                    peer.send_ctrl(ServerMsg::Error {
                        message: "Server picture exceeds maximum allowed size (1 MB).".into(),
                    });
                    return;
                }
            }
            if let Err(e) = state.db.set_server_icon(cleaned.as_deref()) {
                peer.send_ctrl(ServerMsg::Error {
                    message: format!("Failed saving server icon: {e}"),
                });
                return;
            }
            *state.server_icon_b64.write() = cleaned.clone();
            state.broadcast_ctrl(
                ServerMsg::ServerUpdated {
                    server_name: state.server_name.clone(),
                    server_icon_b64: cleaned,
                },
                None,
            );
        }
        ClientMsg::AuthLogout { session_token } => {
            state.db.delete_session(&session_token);
        }
        ClientMsg::CallUser { target_user_id } => {
            if target_user_id == peer.id {
                peer.send_ctrl(ServerMsg::CallEnded {
                    call_id: 0,
                    reason: "You cannot call yourself.".into(),
                });
                return;
            }
            let Some(target) = state.peers.get(&target_user_id).map(|p| p.value().clone()) else {
                peer.send_ctrl(ServerMsg::CallEnded {
                    call_id: 0,
                    reason: "User is offline.".into(),
                });
                return;
            };
            let (target_name, target_presence) = {
                let info = target.info.read();
                (info.name.clone(), info.presence)
            };
            if target_presence == killa_protocol::PresenceStatus::DoNotDisturb {
                peer.send_ctrl(ServerMsg::CallEnded {
                    call_id: 0,
                    reason: format!("{target_name} is in Do Not Disturb."),
                });
                return;
            }
            if state.find_user_call(peer.id).is_some() {
                peer.send_ctrl(ServerMsg::CallEnded {
                    call_id: 0,
                    reason: "You are already in a private call.".into(),
                });
                return;
            }
            if state.find_user_call(target_user_id).is_some() {
                peer.send_ctrl(ServerMsg::CallEnded {
                    call_id: 0,
                    reason: format!("{target_name} is already in another call."),
                });
                return;
            }
            let from_name = peer.info.read().name.clone();
            let (call_id, channel_id) = state.alloc_call_id();
            state.active_calls.insert(
                call_id,
                crate::state::PrivateCall {
                    call_id,
                    channel_id,
                    caller_id: peer.id,
                    callee_id: target_user_id,
                    accepted: false,
                },
            );
            target.send_ctrl(ServerMsg::IncomingCall {
                call_id,
                from_user_id: peer.id,
                from_name: from_name.clone(),
            });
            peer.send_ctrl(ServerMsg::CallRinging {
                call_id,
                target_user_id,
                target_name: target_name.clone(),
            });
            info!("private call #{call_id}: '{from_name}' (#{}) -> '{target_name}' (#{target_user_id})", peer.id);
        }
        ClientMsg::AcceptCall { call_id } => {
            let call_opt = state.active_calls.get_mut(&call_id).and_then(|mut entry| {
                if entry.callee_id == peer.id && !entry.accepted {
                    entry.accepted = true;
                    Some(entry.clone())
                } else {
                    None
                }
            });
            let Some(call) = call_opt else {
                peer.send_ctrl(ServerMsg::CallEnded {
                    call_id,
                    reason: "Call is no longer available.".into(),
                });
                return;
            };
            let Some(caller) = state.peers.get(&call.caller_id).map(|p| p.value().clone()) else {
                state.active_calls.remove(&call_id);
                peer.send_ctrl(ServerMsg::CallEnded {
                    call_id,
                    reason: "Caller disconnected.".into(),
                });
                return;
            };
            let caller_updated = {
                let mut info = caller.info.write();
                info.voice_channel = Some(call.channel_id);
                info.streaming = None;
                info.clone()
            };
            let callee_updated = {
                let mut info = peer.info.write();
                info.voice_channel = Some(call.channel_id);
                info.streaming = None;
                info.clone()
            };
            // Broadcast masked UserUpdated so caller & callee see each other in the private channel,
            // while non-participants see them leave any public voice channel cleanly!
            state.broadcast_user_updated(&caller_updated);
            state.broadcast_user_updated(&callee_updated);

            caller.send_ctrl(ServerMsg::CallConnected {
                call_id,
                channel_id: call.channel_id,
                peer_user_id: peer.id,
                peer_name: callee_updated.name.clone(),
            });
            peer.send_ctrl(ServerMsg::CallConnected {
                call_id,
                channel_id: call.channel_id,
                peer_user_id: call.caller_id,
                peer_name: caller_updated.name.clone(),
            });
            info!(
                "private call #{call_id} CONNECTED on private ch={} ('{}' <-> '{}')",
                call.channel_id, caller_updated.name, callee_updated.name
            );
        }
        ClientMsg::DeclineCall { call_id } => {
            if let Some((_, call)) = state.active_calls.remove(&call_id) {
                if call.caller_id == peer.id || call.callee_id == peer.id {
                    let my_name = peer.info.read().name.clone();
                    let reason = if call.caller_id == peer.id {
                        format!("{my_name} cancelled the call.")
                    } else {
                        format!("{my_name} declined the call.")
                    };
                    for pid in [call.caller_id, call.callee_id] {
                        if let Some(p) = state.peers.get(&pid) {
                            p.send_ctrl(ServerMsg::CallEnded {
                                call_id,
                                reason: reason.clone(),
                            });
                        }
                    }
                } else {
                    // Not a participant — restore entry.
                    state.active_calls.insert(call_id, call);
                }
            }
        }
        ClientMsg::EndCall { call_id } => {
            if let Some(entry) = state.active_calls.get(&call_id) {
                let is_part = entry.caller_id == peer.id || entry.callee_id == peer.id;
                drop(entry);
                if is_part {
                    let my_name = peer.info.read().name.clone();
                    state.end_calls_for_user(peer.id, &format!("{my_name} ended the call."));
                }
            } else {
                let my_name = peer.info.read().name.clone();
                state.end_calls_for_user(peer.id, &format!("{my_name} ended the call."));
            }
        }
        // Auth handshake & legacy P2P messages ignored once inside room.
        ClientMsg::AuthRegister { .. }
        | ClientMsg::AuthVerify { .. }
        | ClientMsg::AuthResendCode { .. }
        | ClientMsg::AuthLogin { .. }
        | ClientMsg::AuthSession { .. }
        | ClientMsg::AuthRequestReset { .. }
        | ClientMsg::AuthConfirmReset { .. }
        | ClientMsg::AuthFederated { .. }
        | ClientMsg::AnnounceP2p { .. }
        | ClientMsg::ReportP2pLinks { .. }
        | ClientMsg::RequestPunch { .. } => {}
    }
}

async fn handle_blob_stream(
    state: Arc<ServerState>,
    mut send: SendStream,
    mut recv: RecvStream,
) -> Result<()> {
    let req: BlobStreamReq = read_json_frame(&mut recv).await?;
    let max_bytes = state.max_upload_mb * 1024 * 1024;
    match req {
        BlobStreamReq::Upload {
            attachment_id,
            size_bytes,
            ..
        } => {
            if size_bytes > max_bytes {
                write_json_frame(
                    &mut send,
                    &BlobStreamResp::Error(format!("file exceeds max {} MB", state.max_upload_mb)),
                )
                .await?;
                return Ok(());
            }
            let path = state.db.blob_path(&attachment_id);
            let mut file = tokio::fs::File::create(&path).await?;
            let mut remaining = size_bytes;
            let mut buf = vec![0u8; 64 * 1024];
            while remaining > 0 {
                let to_read = remaining.min(buf.len() as u64) as usize;
                let n = recv.read(&mut buf[..to_read]).await?;
                let Some(n) = n else {
                    break;
                };
                file.write_all(&buf[..n]).await?;
                remaining -= n as u64;
            }
            file.flush().await?;
            write_json_frame(
                &mut send,
                &BlobStreamResp::Ok {
                    size_bytes: size_bytes - remaining,
                },
            )
            .await?;
            let _ = send.finish();
        }
        BlobStreamReq::Download { attachment_id } => {
            let path = state.db.blob_path(&attachment_id);
            match tokio::fs::File::open(&path).await {
                Ok(mut file) => {
                    let meta = file.metadata().await?;
                    let size = meta.len();
                    write_json_frame(&mut send, &BlobStreamResp::Ok { size_bytes: size }).await?;
                    let mut buf = vec![0u8; 64 * 1024];
                    loop {
                        let n = file.read(&mut buf).await?;
                        if n == 0 {
                            break;
                        }
                        send.write_all(&buf[..n]).await?;
                        state.record_blob_egress(n as u64);
                    }
                    let _ = send.finish();
                }
                Err(_) => {
                    write_json_frame(
                        &mut send,
                        &BlobStreamResp::Error("attachment not found".into()),
                    )
                    .await?;
                    let _ = send.finish();
                }
            }
        }
    }
    Ok(())
}
