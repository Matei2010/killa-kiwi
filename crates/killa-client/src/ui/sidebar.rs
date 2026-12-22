use egui::{Color32, CornerRadius, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Vec2};
use killa_protocol::{ChannelKind, ClientMsg};

use crate::app::{AppTab, KillaApp};
use crate::theme::{
    draw_avatar_circle, draw_kiwi_emblem, draw_quota_bar, icon_button, pill_badge, UiIcon,
};
use crate::updater::UpdateState;

/// Modern 60px vertical navigation rail on the far left of the workspace.
pub fn show_nav_rail(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let anyone_live = app.users.iter().any(|u| u.streaming.is_some());
    let upd_state = app.updater.state();

    ui.vertical_centered(|ui| {
        ui.add_space(10.0);

        // Brand emblem button (switches to Stage)
        let (logo_rect, logo_resp) =
            ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
        let lp = ui.painter();
        lp.rect_filled(
            logo_rect,
            CornerRadius::same(12),
            if logo_resp.hovered() {
                pal.card_hover
            } else {
                pal.card
            },
        );
        lp.rect_stroke(
            logo_rect,
            CornerRadius::same(12),
            Stroke::new(
                1.0,
                if app.active_tab == AppTab::Stage {
                    pal.accent
                } else {
                    pal.border
                },
            ),
            egui::StrokeKind::Inside,
        );
        draw_kiwi_emblem(lp, logo_rect.center(), 12.5, pal.accent);
        if logo_resp
            .on_hover_text("Killa Kiwi — Go to Live Stage")
            .clicked()
        {
            app.active_tab = AppTab::Stage;
        }

        ui.add_space(8.0);
        let (div_rect, _) = ui.allocate_exact_size(Vec2::new(28.0, 1.0), Sense::hover());
        ui.painter().rect_filled(div_rect, 0, pal.border);
        ui.add_space(8.0);

        // Primary tabs
        for (tab, icon, tip) in [
            (AppTab::Stage, UiIcon::Stage, "Live Stage (120 FPS)"),
            (AppTab::Chat, UiIcon::Chat, "Text Chat"),
            (AppTab::Soundboard, UiIcon::Soundboard, "Soundboard SFX"),
            (AppTab::Settings, UiIcon::Settings, "Settings & Devices"),
        ] {
            let active = app.active_tab == tab;
            let fill = if active {
                pal.accent_soft
            } else {
                Color32::TRANSPARENT
            };
            let fg = if active { pal.accent } else { pal.text_dim };
            let active_bar = if active { Some(pal.accent) } else { None };
            let resp = icon_button(
                ui,
                icon,
                Vec2::splat(42.0),
                fill,
                fg,
                Stroke::NONE,
                active_bar,
            );
            // Glowing crimson dot when someone is actively streaming
            if tab == AppTab::Stage && anyone_live {
                let dot_c = Pos2::new(resp.rect.right() - 7.0, resp.rect.top() + 7.0);
                ui.painter()
                    .circle_filled(dot_c, 6.0, pal.crimson.gamma_multiply(0.35));
                ui.painter().circle_filled(dot_c, 3.6, pal.crimson);
            }
            if resp.on_hover_text(tip).clicked() {
                app.active_tab = tab;
            }
            ui.add_space(4.0);
        }

        // Deterministic spacer to pin Telemetry & Update to bottom of rail (no bottom_up quirks).
        let bottom_reserve = 104.0;
        let gap = (ui.available_height() - bottom_reserve).max(8.0);
        ui.add_space(gap);

        let hud_active = app.show_telemetry_hud;
        let hud_resp = icon_button(
            ui,
            UiIcon::Telemetry,
            Vec2::splat(40.0),
            if hud_active {
                pal.accent_soft
            } else {
                Color32::TRANSPARENT
            },
            if hud_active { pal.accent } else { pal.text_dim },
            Stroke::NONE,
            if hud_active { Some(pal.accent) } else { None },
        );
        if hud_resp.on_hover_text("Toggle Telemetry HUD").clicked() {
            app.show_telemetry_hud = !app.show_telemetry_hud;
        }
        ui.add_space(4.0);

        let (upd_fill, upd_fg, upd_tip, upd_dot) = match &upd_state {
            UpdateState::Available(rel) => (
                pal.accent_soft,
                pal.accent,
                format!("Update v{} ready — click to install!", rel.version),
                Some(pal.accent),
            ),
            UpdateState::Error(_) => (
                pal.crimson_soft,
                pal.crimson,
                "Update check failed — click to retry".to_string(),
                Some(pal.crimson),
            ),
            UpdateState::Checking => (
                pal.card,
                pal.text_dim,
                "Checking GitHub Releases...".to_string(),
                None,
            ),
            _ => (
                Color32::TRANSPARENT,
                pal.text_dim,
                format!(
                    "v{} — Click to check for updates",
                    crate::updater::CURRENT_VERSION
                ),
                None,
            ),
        };
        let upd_resp = icon_button(
            ui,
            UiIcon::Update,
            Vec2::splat(40.0),
            upd_fill,
            upd_fg,
            Stroke::NONE,
            None,
        );
        if let Some(col) = upd_dot {
            let dot_c = Pos2::new(upd_resp.rect.right() - 7.0, upd_resp.rect.top() + 7.0);
            ui.painter()
                .circle_filled(dot_c, 5.5, col.gamma_multiply(0.32));
            ui.painter().circle_filled(dot_c, 3.2, col);
        }
        if upd_resp.on_hover_text(upd_tip).clicked() {
            if let UpdateState::Available(rel) = upd_state {
                app.updater.install_and_restart(rel);
            } else {
                app.trigger_manual_update_check();
            }
        }
        ui.add_space(8.0);
    });
}

/// Modern 244px channel & voice sidebar with elevated user control dock.
pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();

    egui::Frame::new()
        .fill(pal.panel)
        .inner_margin(Margin::symmetric(12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // 1. Server header
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&app.server_name)
                        .strong()
                        .size(14.5)
                        .color(pal.text),
                );
                if app.e2ee_enabled {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        pill_badge(ui, "E2EE", pal.accent_soft, pal.accent);
                    });
                }
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let ping_col = if app.rtt_ms < 35.0 {
                    pal.accent
                } else if app.rtt_ms < 85.0 {
                    pal.warn
                } else {
                    pal.crimson
                };
                let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter().circle_filled(dot_r.center(), 3.4, ping_col);
                ui.label(
                    RichText::new(format!("{:.0} ms · {} online", app.rtt_ms, app.users.len()))
                        .size(10.5)
                        .color(pal.text_dim),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let inv_btn = egui::Button::new(
                        RichText::new("Invite").size(10.0).strong().color(pal.text),
                    )
                    .fill(pal.card)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(255))
                    .min_size(Vec2::new(46.0, 20.0));
                    if ui.add(inv_btn).clicked() {
                        if let Some(inv) = &app.active_invite {
                            ui.ctx().copy_text(inv.format_url());
                            app.push_toast("Copied invite link to clipboard!");
                        }
                    }
                });
            });
            ui.add_space(3.0);

            // Version + manual Update pill
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("v{}", crate::updater::CURRENT_VERSION))
                        .monospace()
                        .size(10.0)
                        .color(pal.text_dim),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    match app.updater.state() {
                        UpdateState::Available(rel) => {
                            let btn = egui::Button::new(
                                RichText::new(format!("⬇ v{}", rel.version))
                                    .size(10.0)
                                    .strong()
                                    .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                            )
                            .fill(pal.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(255))
                            .min_size(Vec2::new(0.0, 20.0));
                            if ui.add(btn).clicked() {
                                app.updater.install_and_restart(rel);
                            }
                        }
                        UpdateState::Checking => {
                            ui.label(
                                RichText::new("Checking...")
                                    .size(10.0)
                                    .color(pal.text_dim),
                            );
                        }
                        UpdateState::Downloading {
                            downloaded, total, ..
                        } => {
                            let lbl = if total > 0 {
                                let pct =
                                    ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
                                format!("Updating {pct:.0}%")
                            } else {
                                "Updating...".to_string()
                            };
                            ui.label(RichText::new(lbl).size(10.0).strong().color(pal.accent));
                        }
                        UpdateState::Error(_) => {
                            let btn = egui::Button::new(
                                RichText::new("Retry Update")
                                    .size(10.0)
                                    .strong()
                                    .color(pal.crimson),
                            )
                            .fill(pal.crimson_soft)
                            .stroke(Stroke::new(1.0, pal.crimson))
                            .corner_radius(CornerRadius::same(255))
                            .min_size(Vec2::new(0.0, 20.0));
                            if ui.add(btn).clicked() {
                                app.trigger_manual_update_check();
                            }
                        }
                        UpdateState::Idle | UpdateState::UpToDate(_) => {
                            let btn = egui::Button::new(
                                RichText::new("↻ Update").size(10.0).color(pal.text_dim),
                            )
                            .fill(pal.card)
                            .stroke(Stroke::new(1.0, pal.border))
                            .corner_radius(CornerRadius::same(255))
                            .min_size(Vec2::new(0.0, 20.0));
                            if ui
                                .add(btn)
                                .on_hover_text(format!(
                                    "Installed: v{} — check GitHub Releases",
                                    crate::updater::CURRENT_VERSION
                                ))
                                .clicked()
                            {
                                app.trigger_manual_update_check();
                            }
                        }
                    }
                });
            });

            ui.add_space(6.0);
            draw_quota_bar(ui, &app.server_stats, &pal);
            ui.add_space(8.0);

            // 2. Channels scroll area with exact deterministic bottom dock reserve
            let dock_reserve = 114.0;
            let scroll_h = (ui.available_height() - dock_reserve).max(90.0);
            ScrollArea::vertical()
                .id_salt("killa_sidebar_channels")
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Text channels
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("TEXT CHANNELS")
                                .size(9.5)
                                .strong()
                                .color(pal.text_dim),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let plus = icon_button(
                                ui,
                                UiIcon::Plus,
                                Vec2::splat(20.0),
                                Color32::TRANSPARENT,
                                pal.text_dim,
                                Stroke::NONE,
                                None,
                            );
                            if plus.on_hover_text("Create text channel").clicked() {
                                app.show_new_channel_modal = true;
                                app.new_channel_kind = ChannelKind::Text;
                            }
                        });
                    });
                    ui.add_space(3.0);

                    let channels = app.channels.clone();
                    for ch in channels.iter().filter(|c| c.kind == ChannelKind::Text) {
                        let selected = app.active_text_channel == Some(ch.id)
                            && app.active_tab == AppTab::Chat;
                        let row_w = ui.available_width();
                        let (row_rect, resp) =
                            ui.allocate_exact_size(Vec2::new(row_w, 30.0), Sense::click());
                        let p = ui.painter();
                        let bg = if selected {
                            pal.accent_soft
                        } else if resp.hovered() {
                            pal.card_hover
                        } else {
                            Color32::TRANSPARENT
                        };
                        p.rect_filled(row_rect, CornerRadius::same(8), bg);
                        if selected {
                            let bar = Rect::from_center_size(
                                Pos2::new(row_rect.left() + 2.5, row_rect.center().y),
                                Vec2::new(3.0, 16.0),
                            );
                            p.rect_filled(bar, CornerRadius::same(255), pal.accent);
                        }
                        p.text(
                            Pos2::new(row_rect.left() + 12.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            "#",
                            egui::FontId::proportional(14.0),
                            if selected { pal.accent } else { pal.text_dim },
                        );
                        p.text(
                            Pos2::new(row_rect.left() + 26.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            &ch.name,
                            egui::FontId::proportional(13.0),
                            if selected { pal.text } else { pal.text_dim },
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

                    ui.add_space(12.0);
                    // Voice channels
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("VOICE CHANNELS")
                                .size(9.5)
                                .strong()
                                .color(pal.text_dim),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let plus = icon_button(
                                ui,
                                UiIcon::Plus,
                                Vec2::splat(20.0),
                                Color32::TRANSPARENT,
                                pal.text_dim,
                                Stroke::NONE,
                                None,
                            );
                            if plus.on_hover_text("Create voice channel").clicked() {
                                app.show_new_channel_modal = true;
                                app.new_channel_kind = ChannelKind::Voice;
                            }
                        });
                    });
                    ui.add_space(3.0);

                    for ch in channels.iter().filter(|c| c.kind == ChannelKind::Voice) {
                        let in_here = app.my_voice_channel == Some(ch.id);
                        let row_w = ui.available_width();
                        let (row_rect, resp) =
                            ui.allocate_exact_size(Vec2::new(row_w, 32.0), Sense::click());
                        let p = ui.painter();
                        let bg = if in_here {
                            pal.card
                        } else if resp.hovered() {
                            pal.card_hover
                        } else {
                            Color32::TRANSPARENT
                        };
                        p.rect_filled(row_rect, CornerRadius::same(8), bg);
                        if in_here {
                            p.rect_stroke(
                                row_rect,
                                CornerRadius::same(8),
                                Stroke::new(1.0, pal.border_strong),
                                egui::StrokeKind::Inside,
                            );
                        }
                        crate::theme::paint_icon(
                            p,
                            Pos2::new(row_rect.left() + 14.0, row_rect.center().y),
                            13.0,
                            UiIcon::Soundboard,
                            if in_here { pal.accent } else { pal.text_dim },
                        );
                        p.text(
                            Pos2::new(row_rect.left() + 28.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            &ch.name,
                            egui::FontId::proportional(13.0),
                            if in_here { pal.text } else { pal.text_dim },
                        );
                        if resp.clicked() {
                            app.join_voice_channel(ch.id);
                        }

                        // Connected voice members with subtle vertical guide line
                        let members: Vec<_> = app
                            .users
                            .iter()
                            .filter(|u| u.voice_channel == Some(ch.id))
                            .cloned()
                            .collect();
                        if !members.is_empty() {
                            ui.add_space(2.0);
                            for u in members {
                                ui.horizontal(|ui| {
                                    let (g_rect, _) =
                                        ui.allocate_exact_size(Vec2::new(14.0, 26.0), Sense::hover());
                                    ui.painter().line_segment(
                                        [
                                            Pos2::new(g_rect.center().x, g_rect.top()),
                                            Pos2::new(g_rect.center().x, g_rect.bottom()),
                                        ],
                                        Stroke::new(1.0, pal.border),
                                    );
                                    draw_avatar_circle(
                                        ui,
                                        &u.name,
                                        u.accent_color,
                                        10.5,
                                        u.speaking,
                                        &pal,
                                    );
                                    let name_resp = ui.selectable_label(
                                        app.selected_peer_for_settings == Some(u.id),
                                        RichText::new(&u.name).size(12.0).color(if u.speaking {
                                            pal.text
                                        } else {
                                            pal.text_dim
                                        }),
                                    );
                                    if name_resp.clicked() && u.id != app.my_user_id.unwrap_or(0) {
                                        app.selected_peer_for_settings = Some(u.id);
                                        app.active_tab = AppTab::Settings;
                                        app.settings_tab =
                                            crate::ui::settings::SettingsTab::Participants;
                                    }
                                    if u.muted {
                                        let (mr, _) = ui.allocate_exact_size(
                                            Vec2::splat(13.0),
                                            Sense::hover(),
                                        );
                                        crate::theme::paint_icon(
                                            ui.painter(),
                                            mr.center(),
                                            11.0,
                                            UiIcon::MicOff,
                                            pal.crimson,
                                        );
                                    }
                                    if u.streaming.is_some() {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                pill_badge(
                                                    ui,
                                                    "LIVE",
                                                    pal.crimson,
                                                    Color32::WHITE,
                                                );
                                            },
                                        );
                                    }
                                });
                            }
                            ui.add_space(4.0);
                        }
                    }
                });

            ui.add_space(8.0);

            // 3. Elevated bottom user control dock (clean single-row 4-icon strip, ZERO wrapping!)
            egui::Frame::new()
                .fill(pal.card)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(10))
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
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(
                                RichText::new(&app.username)
                                    .strong()
                                    .size(12.5)
                                    .color(pal.text),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} kbps · {}",
                                    app.audio_sender.bitrate_kbps,
                                    app.audio_sender
                                        .denoise
                                        .label()
                                        .split(' ')
                                        .next()
                                        .unwrap_or("DSP")
                                ))
                                .size(10.0)
                                .color(pal.accent),
                            );
                        });
                        if app.my_voice_channel.is_some() {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let leave = icon_button(
                                        ui,
                                        UiIcon::Leave,
                                        Vec2::splat(28.0),
                                        pal.crimson_soft,
                                        pal.crimson,
                                        Stroke::new(1.0, pal.crimson.gamma_multiply(0.45)),
                                        None,
                                    );
                                    if leave.on_hover_text("Leave voice channel").clicked() {
                                        app.leave_voice();
                                    }
                                },
                            );
                        }
                    });

                    ui.add_space(8.0);
                    let gap = 6.0;
                    let btn_w = ((ui.available_width() - gap * 3.0) / 4.0).max(34.0);
                    let btn_sz = Vec2::new(btn_w, 30.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        let mute_resp = icon_button(
                            ui,
                            if app.muted {
                                UiIcon::MicOff
                            } else {
                                UiIcon::Mic
                            },
                            btn_sz,
                            if app.muted { pal.crimson } else { pal.panel },
                            if app.muted { Color32::WHITE } else { pal.text },
                            Stroke::new(1.0, if app.muted { pal.crimson } else { pal.border }),
                            None,
                        );
                        if mute_resp
                            .on_hover_text(if app.muted {
                                "Unmute Mic (Ctrl+Shift+M)"
                            } else {
                                "Mute Mic (Ctrl+Shift+M)"
                            })
                            .clicked()
                        {
                            app.toggle_mute();
                        }

                        let deaf_resp = icon_button(
                            ui,
                            if app.deafened {
                                UiIcon::HeadphonesOff
                            } else {
                                UiIcon::Headphones
                            },
                            btn_sz,
                            if app.deafened { pal.crimson } else { pal.panel },
                            if app.deafened {
                                Color32::WHITE
                            } else {
                                pal.text
                            },
                            Stroke::new(1.0, if app.deafened { pal.crimson } else { pal.border }),
                            None,
                        );
                        if deaf_resp
                            .on_hover_text(if app.deafened {
                                "Undeafen (Ctrl+Shift+D)"
                            } else {
                                "Deafen (Ctrl+Shift+D)"
                            })
                            .clicked()
                        {
                            app.toggle_deafen();
                        }

                        let live_resp = icon_button(
                            ui,
                            UiIcon::Broadcast,
                            btn_sz,
                            if app.is_streaming {
                                pal.crimson
                            } else {
                                pal.accent
                            },
                            if app.is_streaming {
                                Color32::WHITE
                            } else if pal.is_light {
                                Color32::WHITE
                            } else {
                                pal.bg
                            },
                            Stroke::NONE,
                            None,
                        );
                        if live_resp
                            .on_hover_text(if app.is_streaming {
                                "Stop 120fps Stream"
                            } else {
                                "Go Live (120fps)"
                            })
                            .clicked()
                        {
                            app.toggle_streaming();
                        }

                        let clip_resp = icon_button(
                            ui,
                            UiIcon::Clip,
                            btn_sz,
                            pal.panel,
                            pal.text,
                            Stroke::new(1.0, pal.border),
                            None,
                        );
                        if clip_resp
                            .on_hover_text("Save 30s Replay Clip (Ctrl+Shift+C)")
                            .clicked()
                        {
                            app.save_replay_clip();
                        }
                    });
                });
        });
}
