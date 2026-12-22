use chrono::{DateTime, Local};
use egui::{CornerRadius, RichText, ScrollArea, Stroke, Vec2};
use killa_protocol::ClientMsg;

use crate::app::KillaApp;
use crate::net::NetCommand;
use crate::theme::{draw_avatar_circle, pill_badge};

const QUICK_REACTIONS: &[&str] = &["🥝", "💀", "🦋", "⚡", "🔥", "😂"];

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let Some(channel_id) = app.active_text_channel else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("Select a text channel on the left.").color(pal.text_dim));
        });
        return;
    };

    let ch_name = app
        .channels
        .iter()
        .find(|c| c.id == channel_id)
        .map(|c| c.name.clone())
        .unwrap_or_else(|| "chat".into());
    let ch_topic = app
        .channels
        .iter()
        .find(|c| c.id == channel_id)
        .map(|c| c.topic.clone())
        .unwrap_or_default();

    // Header + FTS5 search
    egui::Frame::new()
        .fill(pal.panel)
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("# {ch_name}")).strong().size(16.0));
                if !ch_topic.is_empty() {
                    ui.label(RichText::new(format!("· {ch_topic}")).size(12.0).color(pal.text_dim));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Search").clicked() && !app.search_query.trim().is_empty() {
                        if let Some(net) = &app.net {
                            net.send_ctrl(ClientMsg::SearchMessages {
                                channel_id: Some(channel_id),
                                query: app.search_query.clone(),
                            });
                        }
                    }
                    if !app.search_query.is_empty() && ui.small_button("✕").clicked() {
                        app.search_query.clear();
                        app.search_results.clear();
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut app.search_query)
                            .desired_width(180.0)
                            .hint_text("🔍 Search (FTS5)..."),
                    );
                });
            });
        });

    ui.separator();

    // Handle drag-and-drop files onto the chat window!
    let dropped = ui.ctx().input(|i| i.raw.dropped_files.clone());
    for df in dropped {
        app.upload_file_to_chat(channel_id, df.path().to_path_buf());
    }

    // Search results drawer if active
    if !app.search_results.is_empty() {
        egui::Frame::new()
            .fill(pal.card)
            .stroke(Stroke::new(1.0, pal.accent))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!("Search matches ({}):", app.search_results.len()))
                        .size(11.0)
                        .strong()
                        .color(pal.accent),
                );
                for sr in app.search_results.iter().take(5) {
                    ui.label(
                        RichText::new(format!("  {}: {}", sr.author_name, sr.content))
                            .size(11.5)
                            .color(pal.text),
                    );
                }
            });
    }

    // Message list
    let list_h = (ui.available_height() - 88.0).max(120.0);
    let messages = app.messages_by_channel.get(&channel_id).cloned().unwrap_or_default();
    let mut toggle_react: Option<(u64, String)> = None;
    let mut reply_target: Option<u64> = None;
    let mut delete_target: Option<u64> = None;
    let mut download_target: Option<(String, String)> = None;

    ScrollArea::vertical()
        .max_height(list_h)
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(6.0);
            for msg in &messages {
                let author_accent = app
                    .users
                    .iter()
                    .find(|u| u.id == msg.author_id)
                    .map(|u| u.accent_color)
                    .unwrap_or([163, 230, 0]);
                let display_text = if msg.encrypted {
                    app.room_cipher
                        .as_ref()
                        .and_then(|c| c.decrypt_chat_b64(&msg.content).ok())
                        .unwrap_or_else(|| "[🔒 encrypted message — key unavailable]".into())
                } else {
                    msg.content.clone()
                };
                let time_str = DateTime::from_timestamp_millis(msg.timestamp_unix_ms)
                    .map(|dt| dt.with_timezone(&Local).format("%H:%M").to_string())
                    .unwrap_or_default();

                egui::Frame::new()
                    .fill(pal.panel.gamma_multiply(0.5))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            draw_avatar_circle(ui, &msg.author_name, author_accent, 14.0, false, &pal);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&msg.author_name).strong().size(13.0));
                                    ui.label(RichText::new(&time_str).size(10.0).color(pal.text_dim));
                                    if msg.encrypted {
                                        pill_badge(ui, "🔒 E2EE", pal.accent_dim, pal.accent);
                                    }
                                    if msg.edited {
                                        ui.label(RichText::new("(edited)").size(9.5).color(pal.text_dim));
                                    }
                                    if let Some(rid) = msg.reply_to {
                                        ui.label(
                                            RichText::new(format!("↩ #{rid}"))
                                                .size(10.0)
                                                .color(pal.text_dim),
                                        );
                                    }
                                });
                                if !display_text.is_empty() {
                                    ui.label(RichText::new(&display_text).size(13.5).color(pal.text));
                                }
                                if let Some(att) = &msg.attachment {
                                    let mb = att.size_bytes as f64 / (1024.0 * 1024.0);
                                    ui.horizontal(|ui| {
                                        egui::Frame::new()
                                            .fill(pal.card)
                                            .stroke(Stroke::new(1.0, pal.border))
                                            .corner_radius(CornerRadius::same(6))
                                            .inner_margin(egui::Margin::symmetric(8, 4))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "📎 {} ({:.2} MB)",
                                                        att.filename, mb
                                                    ))
                                                    .size(12.0),
                                                );
                                                if ui.small_button("⬇ Save").clicked() {
                                                    download_target = Some((
                                                        att.id.clone(),
                                                        att.filename.clone(),
                                                    ));
                                                }
                                            });
                                    });
                                }
                                ui.horizontal_wrapped(|ui| {
                                    for rx in &msg.reactions {
                                        let label = format!("{} {}", rx.emoji, rx.users.len());
                                        let mine = rx.users.contains(&app.my_user_id.unwrap_or(0));
                                        let btn = egui::Button::new(RichText::new(label).size(11.0))
                                            .fill(if mine { pal.accent_dim } else { pal.card });
                                        if ui.add(btn).clicked() {
                                            toggle_react = Some((msg.id, rx.emoji.clone()));
                                        }
                                    }
                                    // Compact quick-react & reply controls
                                    ui.menu_button("☺", |ui| {
                                        ui.horizontal(|ui| {
                                            for &em in QUICK_REACTIONS {
                                                if ui.button(em).clicked() {
                                                    toggle_react = Some((msg.id, em.to_string()));
                                                    ui.close();
                                                }
                                            }
                                        });
                                    });
                                    if ui.small_button("↩").on_hover_text("Reply").clicked() {
                                        reply_target = Some(msg.id);
                                    }
                                    if msg.author_id == app.my_user_id.unwrap_or(0)
                                        && ui.small_button("🗑").on_hover_text("Delete").clicked()
                                    {
                                        delete_target = Some(msg.id);
                                    }
                                });
                            });
                        });
                    });
                ui.add_space(4.0);
            }
        });

    if let Some((mid, em)) = toggle_react {
        if let Some(net) = &app.net {
            net.send_ctrl(ClientMsg::ToggleReaction {
                message_id: mid,
                emoji: em,
            });
        }
    }
    if let Some(mid) = reply_target {
        app.reply_to_msg = Some(mid);
    }
    if let Some(mid) = delete_target {
        if let Some(net) = &app.net {
            net.send_ctrl(ClientMsg::DeleteMessage { message_id: mid });
        }
    }
    if let Some((aid, fname)) = download_target {
        if let Some(save_path) = rfd::FileDialog::new().set_file_name(&fname).save_file() {
            if let Some(net) = &app.net {
                let _ = net.cmd_tx.send(NetCommand::DownloadFile {
                    attachment_id: aid,
                    save_path,
                });
            }
        }
    }

    // Composer bar
    ui.separator();
    if let Some(rid) = app.reply_to_msg {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Replying to message #{rid}")).size(11.0).color(pal.accent));
            if ui.small_button("✕ Cancel").clicked() {
                app.reply_to_msg = None;
            }
        });
    }
    ui.horizontal(|ui| {
        if ui.button("📎").on_hover_text("Attach file / image / .mkv clip").clicked() {
            if let Some(path) = rfd::FileDialog::new().pick_file() {
                app.upload_file_to_chat(channel_id, path);
            }
        }
        let resp = ui.add(
            egui::TextEdit::singleline(&mut app.chat_draft)
                .desired_width((ui.available_width() - 88.0).max(120.0))
                .hint_text(format!(
                    "Message #{ch_name}{}... (drag & drop files supported)",
                    if app.e2ee_enabled { " [E2EE]" } else { "" }
                )),
        );
        let send_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let btn_clicked = ui
            .add(
                egui::Button::new(RichText::new("SEND").strong().color(pal.bg))
                    .fill(pal.accent)
                    .min_size(Vec2::new(68.0, 26.0)),
            )
            .clicked();

        if (send_pressed || btn_clicked) && !app.chat_draft.trim().is_empty() {
            let plain = app.chat_draft.trim().to_string();
            app.chat_draft.clear();
            let (content, encrypted) = if app.e2ee_enabled {
                if let Some(cipher) = &app.room_cipher {
                    if let Ok(ct) = cipher.encrypt_chat_b64(&plain) {
                        (ct, true)
                    } else {
                        (plain, false)
                    }
                } else {
                    (plain, false)
                }
            } else {
                (plain, false)
            };
            let reply_to = app.reply_to_msg.take();
            if let Some(net) = &app.net {
                net.send_ctrl(ClientMsg::SendMessage {
                    channel_id,
                    content,
                    encrypted,
                    reply_to,
                    attachment: None,
                });
            }
            resp.request_focus();
        }
    });
}
