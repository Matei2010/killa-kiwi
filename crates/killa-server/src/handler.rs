use anyhow::{anyhow, Result};
use chrono::Utc;
use killa_protocol::{
    ActivityInfo, AudioSenderConfig, BlobStreamReq, BlobStreamResp, ClientMsg, NetworkConfig,
    OfflineMember, PresenceStatus, ServerMsg, SoundboardClipInfo, UserInfo, MAX_CONTROL_MSG_BYTES,
};
use parking_lot::RwLock;
use quinn::{Connection, RecvStream, SendStream};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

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

pub async fn handle_connection(state: Arc<ServerState>, conn: Connection) {
    let remote = conn.remote_address();
    let (mut send, mut recv) = match conn.accept_bi().await {
        Ok(pair) => pair,
        Err(e) => {
            debug!("failed to accept control bi stream from {remote}: {e}");
            return;
        }
    };

    let hello: ClientMsg = match read_json_frame(&mut recv).await {
        Ok(m) => m,
        Err(e) => {
            debug!("bad Hello from {remote}: {e}");
            return;
        }
    };

    let (username, invite_token, pubkey, hw_caps, accent_color) = match hello {
        ClientMsg::Hello {
            username,
            invite_token,
            pubkey,
            hw_caps,
            accent_color,
        } => (username, invite_token, pubkey, hw_caps, accent_color),
        _ => {
            let _ = write_json_frame(
                &mut send,
                &ServerMsg::Error {
                    message: "expected Hello handshake".into(),
                },
            )
            .await;
            return;
        }
    };

    if invite_token.trim() != state.invite_token {
        let _ = write_json_frame(
            &mut send,
            &ServerMsg::Error {
                message: "invalid invite token".into(),
            },
        )
        .await;
        warn!("rejected invalid invite token from {remote}");
        return;
    }

    let user_id = state.alloc_user_id();
    let clean_name = username.trim();
    let display_name = if clean_name.is_empty() {
        format!("KillaUser-{user_id}")
    } else {
        clean_name.chars().take(32).collect()
    };

    let user_info = UserInfo {
        id: user_id,
        name: display_name.clone(),
        pubkey,
        voice_channel: None,
        muted: false,
        deafened: false,
        speaking: false,
        audio_config: AudioSenderConfig::default(),
        streaming: None,
        hw_caps,
        accent_color,
        network: NetworkConfig::default(),
        presence: PresenceStatus::Online,
        custom_status: String::new(),
        activity: ActivityInfo::default(),
    };

    let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<ServerMsg>(256);
    let peer = Arc::new(PeerState {
        id: user_id,
        info: RwLock::new(user_info.clone()),
        conn: conn.clone(),
        ctrl_tx,
        subscriptions: RwLock::new(HashMap::new()),
        video_stats: parking_lot::Mutex::new(crate::state::VideoRelayStats::default()),
        echo_enabled: std::sync::atomic::AtomicBool::new(false),
    });

    state.peers.insert(user_id, peer.clone());
    // User is now connected: remove from offline members list if present.
    let was_offline = state
        .offline_members
        .remove(&display_name.to_ascii_lowercase())
        .is_some();
    info!("peer #{user_id} '{display_name}' joined from {remote}");

    let channels = state.db.list_channels().unwrap_or_default();
    let soundboard = state.db.list_soundboard_clips().unwrap_or_default();
    let offline_snapshot = state.snapshot_offline_members();
    let welcome = ServerMsg::Welcome {
        user_id,
        server_name: state.server_name.clone(),
        channels: channels.clone(),
        users: state.snapshot_users(),
        soundboard,
        stats: state.snapshot_stats(1.0),
        max_upload_mb: state.max_upload_mb,
        update_repo: state.update_repo.clone(),
        offline_members: offline_snapshot.clone(),
    };
    if let Err(e) = write_json_frame(&mut send, &welcome).await {
        warn!("failed sending Welcome to #{user_id}: {e}");
        state.peers.remove(&user_id);
        return;
    }

    state.broadcast_ctrl(ServerMsg::UserJoined(user_info), Some(user_id));
    if was_offline {
        state.broadcast_ctrl(ServerMsg::OfflineMembersUpdated(offline_snapshot), None);
    }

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
    let last_accent = peer.info.read().accent_color;
    state.peers.remove(&user_id);
    // Mark user offline when connection drops or app closes (unless another session with the same name is still online).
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
            },
        );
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
            let updated = {
                let mut info = peer.info.write();
                info.voice_channel = Some(channel_id);
                info.clone()
            };
            state.broadcast_ctrl(ServerMsg::UserUpdated(updated), None);
        }
        ClientMsg::LeaveVoice => {
            let updated = {
                let mut info = peer.info.write();
                info.voice_channel = None;
                info.speaking = false;
                info.streaming = None;
                info.clone()
            };
            state.broadcast_ctrl(ServerMsg::UserUpdated(updated), None);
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
            state.broadcast_ctrl(ServerMsg::UserUpdated(updated), None);
        }
        ClientMsg::StartStream { mut config } => {
            config.clamp();
            let updated = {
                let mut info = peer.info.write();
                info.streaming = Some(config);
                info.clone()
            };
            state.broadcast_ctrl(ServerMsg::UserUpdated(updated), None);
        }
        ClientMsg::StopStream => {
            let updated = {
                let mut info = peer.info.write();
                info.streaming = None;
                info.clone()
            };
            state.broadcast_ctrl(ServerMsg::UserUpdated(updated), None);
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
            state.broadcast_ctrl(ServerMsg::UserUpdated(updated), None);
        }
        ClientMsg::UpdateProfile { accent_color } => {
            let updated = {
                let mut info = peer.info.write();
                info.accent_color = accent_color;
                info.clone()
            };
            state.broadcast_ctrl(ServerMsg::UserUpdated(updated), None);
        }
        // Legacy P2P messages from pre-v0.4.0 clients: harmlessly ignored during auto-update.
        ClientMsg::AnnounceP2p { .. }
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
