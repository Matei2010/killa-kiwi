use egui::{Color32, CornerRadius, RichText, ScrollArea, Stroke, Vec2};
use killa_protocol::{ChannelKind, ClientMsg};

use crate::app::{AppTab, KillaApp};
use crate::theme::{draw_avatar_circle, draw_killa_logo, draw_quota_bar, pill_badge};

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    egui::Frame::new()
        .fill(pal.panel)
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            draw_killa_logo(ui, &pal, app.theme, true);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&app.server_name).strong().size(12.5).color(pal.text));
                if app.e2ee_enabled {
                    pill_badge(ui, "🔒 E2EE", pal.accent_dim, pal.accent);
                }
            });
            ui.horizontal(|ui| {
                let ping_col = if app.rtt_ms < 35.0 {
                    pal.accent
                } else if app.rtt_ms < 85.0 {
                    pal.warn
                } else {
                    pal.crimson
                };
                ui.label(
                    RichText::new(format!("{:.0} ms · {} users", app.rtt_ms, app.users.len()))
                        .size(10.5)
                        .color(ping_col),
                );
                if ui.small_button("📋 Invite").clicked() {
                    if let Some(inv) = &app.active_invite {
                        ui.ctx().copy_text(inv.format_url());
                        app.push_toast("Copied invite link to clipboard!");
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("v{}", crate::updater::CURRENT_VERSION))
                        .monospace()
                        .size(10.0)
                        .color(pal.text_dim),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    match app.updater.state() {
                        crate::updater::UpdateState::Available(rel) => {
                            let btn = egui::Button::new(
                                RichText::new(format!("⬇ Update v{}", rel.version))
                                    .size(10.0)
                                    .strong()
                                    .color(pal.bg),
                            )
                            .fill(pal.accent);
                            if ui.add(btn).clicked() {
                                app.updater.install_and_restart(rel);
                            }
                        }
                        crate::updater::UpdateState::Checking => {
                            ui.label(
                                RichText::new("⏳ Checking...")
                                    .size(10.0)
                                    .color(pal.text_dim),
                            );
                        }
                        crate::updater::UpdateState::Downloading {
                            downloaded, total, ..
                        } => {
                            let lbl = if total > 0 {
                                let pct = ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
                                format!("⬇ {pct:.0}%")
                            } else {
                                "⬇ Updating...".to_string()
                            };
                            ui.label(RichText::new(lbl).size(10.0).strong().color(pal.accent));
                        }
                        crate::updater::UpdateState::Error(_) => {
                            if ui
                                .add(egui::Button::new(
                                    RichText::new("⚠ Retry Update")
                                        .size(10.0)
                                        .color(pal.crimson),
                                ))
                                .clicked()
                            {
                                app.trigger_manual_update_check();
                            }
                        }
                        crate::updater::UpdateState::Idle
                        | crate::updater::UpdateState::UpToDate(_) => {
                            let btn = ui.small_button("↻ Update").on_hover_text(format!(
                                "Installed: v{} — click to check GitHub Releases for updates",
                                crate::updater::CURRENT_VERSION
                            ));
                            if btn.clicked() {
                                app.trigger_manual_update_check();
                            }
                        }
                    }
                });
            });
            ui.add_space(4.0);
            draw_quota_bar(ui, &app.server_stats, &pal);
            ui.separator();

            // Reserve exact bottom height for tab strip + user dock (zero overlap, no bottom_up quirks).
            let dock_reserve = 168.0;
            let scroll_h = (ui.available_height() - dock_reserve).max(90.0);
            ScrollArea::vertical()
                .id_salt("killa_sidebar_channels")
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                // Text channels
                ui.horizontal(|ui| {
                    ui.label(RichText::new("TEXT CHANNELS").size(10.0).strong().color(pal.text_dim));
                    if ui.small_button("+").clicked() {
                        app.show_new_channel_modal = true;
                        app.new_channel_kind = ChannelKind::Text;
                    }
                });
                ui.add_space(2.0);
                let channels = app.channels.clone();
                for ch in channels.iter().filter(|c| c.kind == ChannelKind::Text) {
                    let selected = app.active_text_channel == Some(ch.id) && app.active_tab == AppTab::Chat;
                    let bg = if selected { pal.card_hover } else { Color32::TRANSPARENT };
                    let resp = ui.add(
                        egui::Button::new(
                            RichText::new(format!("# {}", ch.name))
                                .color(if selected { pal.accent } else { pal.text })
                                .size(13.0),
                        )
                        .fill(bg)
                        .min_size(Vec2::new(ui.available_width(), 24.0)),
                    );
                    if resp.clicked() {
                        app.active_text_channel = Some(ch.id);
                        app.active_tab = AppTab::Chat;
                        if let Some(net) = &app.net {
                            net.send_ctrl(ClientMsg::FetchHistory {
                                channel_id: ch.id,
                                before_id: None,
                                limit: 100,
                            });
                        }
                    }
                }

                ui.add_space(10.0);
                // Voice channels
                ui.horizontal(|ui| {
                    ui.label(RichText::new("VOICE CHANNELS").size(10.0).strong().color(pal.text_dim));
                    if ui.small_button("+").clicked() {
                        app.show_new_channel_modal = true;
                        app.new_channel_kind = ChannelKind::Voice;
                    }
                });
                ui.add_space(2.0);
                for ch in channels.iter().filter(|c| c.kind == ChannelKind::Voice) {
                    let in_here = app.my_voice_channel == Some(ch.id);
                    let resp = ui.add(
                        egui::Button::new(
                            RichText::new(format!("🔊 {}", ch.name))
                                .color(if in_here { pal.accent } else { pal.text })
                                .strong(),
                        )
                        .fill(if in_here { pal.card_hover } else { Color32::TRANSPARENT })
                        .min_size(Vec2::new(ui.available_width(), 26.0)),
                    );
                    if resp.clicked() {
                        app.join_voice_channel(ch.id);
                    }

                    // Show connected users under each voice channel with live speaking ring & LIVE badge.
                    let members: Vec<_> = app
                        .users
                        .iter()
                        .filter(|u| u.voice_channel == Some(ch.id))
                        .cloned()
                        .collect();
                    for u in members {
                        ui.horizontal(|ui| {
                            ui.add_space(10.0);
                            draw_avatar_circle(ui, &u.name, u.accent_color, 11.0, u.speaking, &pal);
                            let name_resp = ui.selectable_label(
                                app.selected_peer_for_settings == Some(u.id),
                                RichText::new(&u.name).size(12.0),
                            );
                            if name_resp.clicked() && u.id != app.my_user_id.unwrap_or(0) {
                                app.selected_peer_for_settings = Some(u.id);
                                app.active_tab = AppTab::Settings;
                                app.settings_tab = crate::ui::settings::SettingsTab::Participants;
                            }
                            if u.muted {
                                ui.label(RichText::new("🔇").size(10.0).color(pal.crimson));
                            }
                            if let Some(st) = &u.streaming {
                                pill_badge(
                                    ui,
                                    &format!("LIVE {}FPS", st.fps),
                                    pal.crimson,
                                    Color32::WHITE,
                                );
                            }
                        });
                    }
                }
            });

            // Bottom quick navigation + user dock in deterministic top_down layout.
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (tab, label) in [
                    (AppTab::Stage, "📺 Stage"),
                    (AppTab::Chat, "💬 Chat"),
                    (AppTab::Soundboard, "🔊 SFX"),
                    (AppTab::Settings, "⚙ Settings"),
                ] {
                    let active = app.active_tab == tab;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(label)
                                    .size(11.0)
                                    .color(if active { pal.bg } else { pal.text }),
                            )
                            .fill(if active { pal.accent } else { pal.card }),
                        )
                        .clicked()
                    {
                        app.active_tab = tab;
                    }
                }
                let hud_btn = ui.small_button(if app.show_telemetry_hud { "📊 HUD ON" } else { "📊 HUD" });
                if hud_btn.clicked() {
                    app.show_telemetry_hud = !app.show_telemetry_hud;
                }
            });

            ui.add_space(6.0);
            egui::Frame::new()
                .fill(pal.card)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        draw_avatar_circle(
                            ui,
                            &app.username,
                            app.my_accent,
                            13.0,
                            app.am_speaking,
                            &pal,
                        );
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&app.username).strong().size(12.5));
                            ui.label(
                                RichText::new(format!(
                                    "{} kbps · {}",
                                    app.audio_sender.bitrate_kbps,
                                    app.audio_sender.denoise.label().split(' ').next().unwrap_or("")
                                ))
                                .size(10.0)
                                .color(pal.accent),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        let mute_btn = egui::Button::new(
                            RichText::new(if app.muted { "🔇 Unmute" } else { "🎙 Mute" }).size(11.0),
                        )
                        .fill(if app.muted { pal.crimson } else { pal.panel });
                        if ui.add(mute_btn).clicked() {
                            app.toggle_mute();
                        }

                        let deaf_btn = egui::Button::new(
                            RichText::new(if app.deafened { "🔕 Undeaf" } else { "🎧 Deaf" }).size(11.0),
                        )
                        .fill(if app.deafened { pal.crimson } else { pal.panel });
                        if ui.add(deaf_btn).clicked() {
                            app.toggle_deafen();
                        }

                        let stream_btn = egui::Button::new(
                            RichText::new(if app.is_streaming { "⏹ Stop" } else { "🖥 Live" })
                                .size(11.0)
                                .color(if app.is_streaming { Color32::WHITE } else { pal.bg }),
                        )
                        .fill(if app.is_streaming { pal.crimson } else { pal.accent });
                        if ui.add(stream_btn).clicked() {
                            app.toggle_streaming();
                        }

                        if ui.small_button("🎬 30s Clip").clicked() {
                            app.save_replay_clip();
                        }
                        if app.my_voice_channel.is_some() && ui.small_button("✖ Leave").clicked() {
                            app.leave_voice();
                        }
                    });
                });
        });
}
