use chrono::{DateTime, Local};
use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Sense, Stroke, Vec2};
use killa_protocol::ClientMsg;

use crate::app::KillaApp;
use crate::net::NetCommand;
use crate::theme::{draw_avatar_styled, icon_button, paint_icon, pill_badge, UiIcon};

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

    // Elevated channel header bar
    egui::Frame::new()
        .fill(pal.panel)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("#").strong().size(17.0).color(pal.accent));
                ui.label(RichText::new(&ch_name).strong().size(15.5).color(pal.text));
                if app.e2ee_enabled {
                    pill_badge(ui, "E2EE", pal.accent_soft, pal.accent);
                }
                if !ch_topic.is_empty() {
                    ui.label(
                        RichText::new(format!("· {ch_topic}"))
                            .size(12.0)
                            .color(pal.text_dim),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let s_btn = egui::Button::new(
                        RichText::new("Search").size(11.0).color(pal.text),
                    )
                    .fill(pal.card)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(8));
                    if ui.add(s_btn).clicked() && !app.search_query.trim().is_empty() {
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
                    egui::Frame::new()
                        .fill(pal.bg)
                        .stroke(Stroke::new(1.0, pal.border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (ir, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                                paint_icon(ui.painter(), ir.center(), 12.0, UiIcon::Search, pal.text_dim);
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.search_query)
                                        .frame(egui::Frame::NONE)
                                        .desired_width(160.0)
                                        .hint_text("Search messages..."),
                                );
                            });
                        });
                });
            });
        });

    ui.add_space(6.0);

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
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(10))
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
        ui.add_space(6.0);
    }

    // Clean modern message feed
    let composer_reserve = if app.reply_to_msg.is_some() { 94.0 } else { 68.0 };
    let list_h = (ui.available_height() - composer_reserve).max(120.0);
    let messages = app
        .messages_by_channel
        .get(&channel_id)
        .cloned()
        .unwrap_or_default();
    let mut toggle_react: Option<(u64, String)> = None;
    let mut reply_target: Option<u64> = None;
    let mut delete_target: Option<u64> = None;
    let mut download_target: Option<(String, String)> = None;

    ScrollArea::vertical()
        .id_salt("killa_chat_feed")
        .max_height(list_h)
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(4.0);
            if messages.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(format!("Welcome to #{ch_name}"))
                            .size(18.0)
                            .strong()
                            .color(pal.text),
                    );
                    ui.label(
                        RichText::new("Messages here are end-to-end encrypted when E2EE is enabled.")
                            .size(12.0)
                            .color(pal.text_dim),
                    );
                });
            }
            for msg in &messages {
                let (author_accent, author_avatar, author_cosmetic) = app
                    .users
                    .iter()
                    .find(|u| u.id == msg.author_id || u.name.eq_ignore_ascii_case(&msg.author_name))
                    .map(|u| (u.accent_color, u.avatar_b64.as_deref(), u.avatar_cosmetic))
                    .or_else(|| {
                        app.offline_members
                            .iter()
                            .find(|m| m.name.eq_ignore_ascii_case(&msg.author_name))
                            .map(|m| (m.accent_color, m.avatar_b64.as_deref(), m.avatar_cosmetic))
                    })
                    .unwrap_or(([163, 230, 0], None, killa_protocol::AvatarCosmetic::None));
                let display_text = if msg.encrypted {
                    app.room_cipher
                        .as_ref()
                        .and_then(|c| c.decrypt_chat_b64(&msg.content).ok())
                        .unwrap_or_else(|| "[encrypted message — key unavailable]".into())
                } else {
                    msg.content.clone()
                };
                let time_str = DateTime::from_timestamp_millis(msg.timestamp_unix_ms)
                    .map(|dt| dt.with_timezone(&Local).format("%H:%M").to_string())
                    .unwrap_or_default();

                let row_id = ui.scope_id().with(("chat_msg", msg.id));
                let hovered = ui
                    .ctx()
                    .data(|d| d.get_temp::<bool>(row_id).unwrap_or(false));
                let resp = egui::Frame::new()
                    .fill(if hovered {
                        pal.panel
                    } else {
                        Color32::TRANSPARENT
                    })
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_top(|ui| {
                            draw_avatar_styled(
                                ui,
                                &msg.author_name,
                                author_accent,
                                author_avatar,
                                author_cosmetic,
                                16.0,
                                false,
                                None,
                                pal.panel,
                                &pal,
                            );
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&msg.author_name)
                                            .strong()
                                            .size(13.0)
                                            .color(pal.text),
                                    );
                                    ui.label(
                                        RichText::new(&time_str)
                                            .size(10.5)
                                            .color(pal.text_dim),
                                    );
                                    if msg.encrypted {
                                        pill_badge(ui, "E2EE", pal.accent_soft, pal.accent);
                                    }
                                    if msg.edited {
                                        ui.label(
                                            RichText::new("(edited)")
                                                .size(9.5)
                                                .color(pal.text_dim),
                                        );
                                    }
                                    if let Some(rid) = msg.reply_to {
                                        pill_badge(
                                            ui,
                                            &format!("↩ #{rid}"),
                                            pal.card,
                                            pal.text_dim,
                                        );
                                    }
                                });
                                if !display_text.is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&display_text)
                                                .size(13.5)
                                                .color(pal.text),
                                        )
                                        .wrap(),
                                    );
                                }
                                if let Some(att) = &msg.attachment {
                                    let mb = att.size_bytes as f64 / (1024.0 * 1024.0);
                                    egui::Frame::new()
                                        .fill(pal.card)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(10, 6))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "📎 {}  ({:.2} MB)",
                                                        att.filename, mb
                                                    ))
                                                    .size(12.0)
                                                    .color(pal.text),
                                                );
                                                let dl = egui::Button::new(
                                                    RichText::new("Save")
                                                        .size(10.5)
                                                        .strong()
                                                        .color(pal.accent),
                                                )
                                                .fill(pal.accent_soft)
                                                .corner_radius(CornerRadius::same(255));
                                                if ui.add(dl).clicked() {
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
                                        let mine =
                                            rx.users.contains(&app.my_user_id.unwrap_or(0));
                                        let btn = egui::Button::new(
                                            RichText::new(label).size(11.0).color(if mine {
                                                pal.accent
                                            } else {
                                                pal.text
                                            }),
                                        )
                                        .fill(if mine { pal.accent_soft } else { pal.card })
                                        .stroke(Stroke::new(
                                            1.0,
                                            if mine { pal.accent } else { pal.border },
                                        ))
                                        .corner_radius(CornerRadius::same(255));
                                        if ui.add(btn).clicked() {
                                            toggle_react = Some((msg.id, rx.emoji.clone()));
                                        }
                                    }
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
                                    if ui
                                        .small_button("Reply")
                                        .on_hover_text("Reply to message")
                                        .clicked()
                                    {
                                        reply_target = Some(msg.id);
                                    }
                                    if msg.author_id == app.my_user_id.unwrap_or(0)
                                        && ui
                                            .small_button("Delete")
                                            .on_hover_text("Delete message")
                                            .clicked()
                                    {
                                        delete_target = Some(msg.id);
                                    }
                                });
                            });
                        });
                    });
                let now_hovered = resp.response.hovered() || resp.response.contains_pointer();
                ui.ctx().data_mut(|d| d.insert_temp(row_id, now_hovered));
                ui.add_space(2.0);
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

    // Floating pill composer bar
    ui.add_space(6.0);
    if let Some(rid) = app.reply_to_msg {
        ui.horizontal(|ui| {
            pill_badge(
                ui,
                &format!("Replying to #{rid}"),
                pal.accent_soft,
                pal.accent,
            );
            if ui.small_button("✕ Cancel").clicked() {
                app.reply_to_msg = None;
            }
        });
        ui.add_space(4.0);
    }
    egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let attach = icon_button(
                    ui,
                    UiIcon::Plus,
                    Vec2::splat(30.0),
                    pal.panel,
                    pal.text,
                    Stroke::new(1.0, pal.border),
                    None,
                );
                if attach
                    .on_hover_text("Attach file, image, or .mkv clip")
                    .clicked()
                {
                    if let Some(path) = rfd::FileDialog::new().pick_file() {
                        app.upload_file_to_chat(channel_id, path);
                    }
                }
                let edit_w = (ui.available_width() - 84.0).max(120.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut app.chat_draft)
                        .frame(egui::Frame::NONE)
                        .desired_width(edit_w)
                        .hint_text(format!(
                            "Message #{ch_name}{}... (drag & drop files supported)",
                            if app.e2ee_enabled { " · E2EE" } else { "" }
                        )),
                );
                let send_pressed =
                    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let btn_clicked = ui
                    .add(
                        egui::Button::new(
                            RichText::new("Send")
                                .size(12.0)
                                .strong()
                                .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                        )
                        .fill(pal.accent)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(66.0, 30.0)),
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
        });
}
