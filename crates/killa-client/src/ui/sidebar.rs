use egui::{Color32, CornerRadius, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Vec2};
use killa_protocol::{ActivityInfo, ChannelKind, ClientMsg, PresenceStatus};

use crate::activity::{format_elapsed_since, send_spotify_media_cmd, SpotifyMediaCmd};
use crate::app::{AppTab, KillaApp};
use crate::theme::{
    draw_avatar_styled, draw_kiwi_emblem, draw_presence_dot, draw_quota_bar,
    draw_server_icon_into, font_semibold, icon_button, pill_badge, presence_color, UiIcon,
};
use crate::updater::UpdateState;

const SPOTIFY_GREEN: Color32 = Color32::from_rgb(29, 185, 84);

/// Modern 60px vertical navigation rail on the far left of the workspace.
pub fn show_nav_rail(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let anyone_live = app.my_voice_channel.is_some()
        && app
            .users
            .iter()
            .any(|u| u.streaming.is_some() && u.voice_channel == app.my_voice_channel);
    let upd_state = app.updater.state();

    ui.vertical_centered(|ui| {
        ui.add_space(10.0);

        // Brand emblem button (switches to Stage)
        let (logo_rect, logo_resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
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
        ui.add_space(6.0);

        // Multi-server switcher pills (HQ + user-hosted / joined servers) + '+' Add/Host button
        let servers_snapshot = app.saved_servers.clone();
        let active_srv_id = app.active_server_id.clone();
        let mut switch_target: Option<String> = None;
        let mut remove_target: Option<String> = None;
        let mut copy_invite_target: Option<String> = None;
        let mut change_icon_clicked = false;
        let mut clear_icon_clicked = false;

        for srv in &servers_snapshot {
            let is_active = srv.id == active_srv_id;
            let is_running_local = app.hosted_servers.contains_key(&srv.id);
            let (srect, sresp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
            let sp = ui.painter();
            let fill = if is_active {
                pal.card_hover
            } else if sresp.hovered() {
                pal.card_hover
            } else {
                pal.card
            };
            let radius = if is_active { 10 } else { 18 };
            let text_col = if is_active { pal.text } else { pal.text_dim };
            draw_server_icon_into(
                sp,
                ui.ctx(),
                srect,
                srv.icon_b64.as_deref(),
                &srv.initials(),
                fill,
                text_col,
                radius,
            );
            sp.rect_stroke(
                srect,
                CornerRadius::same(radius),
                Stroke::new(
                    1.0,
                    if is_active { pal.border_strong } else { pal.border },
                ),
                egui::StrokeKind::Inside,
            );
            if is_active {
                let bar = Rect::from_min_size(
                    Pos2::new(srect.left() - 9.0, srect.center().y - 10.0),
                    Vec2::new(3.5, 20.0),
                );
                sp.rect_filled(bar, CornerRadius::same(255), pal.text);
            }
            if is_running_local {
                let dot = Pos2::new(srect.right() - 4.0, srect.bottom() - 4.0);
                sp.circle_filled(dot, 4.5, pal.rail);
                sp.circle_filled(dot, 3.0, Color32::from_rgb(34, 197, 94));
            }
            let tip = if is_running_local {
                format!("{} (Hosting on :{}) — Click to switch · Right-click options", srv.name, srv.local_port)
            } else {
                format!("{} — Click to switch · Right-click options", srv.name)
            };
            let sresp = sresp.on_hover_text(tip);
            if sresp.clicked() && !is_active {
                switch_target = Some(srv.id.clone());
            }
            sresp.context_menu(|ui| {
                if ui.button("Copy Invite Link").clicked() {
                    copy_invite_target = Some(srv.invite_url.clone());
                    ui.close();
                }
                if is_active {
                    if ui.button("📷 Change Server Picture").clicked() {
                        change_icon_clicked = true;
                        ui.close();
                    }
                    if app.server_icon_b64.is_some()
                        && ui.button("✕ Remove Server Picture").clicked()
                    {
                        clear_icon_clicked = true;
                        ui.close();
                    }
                }
                if srv.id != "hq-main" && ui.button("Remove Server").clicked() {
                    remove_target = Some(srv.id.clone());
                    ui.close();
                }
            });
            ui.add_space(4.0);
        }

        // '+' Add or Host Server button
        let (add_rect, add_resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
        let ap = ui.painter();
        ap.rect_filled(
            add_rect,
            CornerRadius::same(18),
            if add_resp.hovered() {
                pal.accent_soft
            } else {
                pal.card
            },
        );
        ap.rect_stroke(
            add_rect,
            CornerRadius::same(18),
            Stroke::new(
                1.0,
                if add_resp.hovered() { pal.accent } else { pal.border },
            ),
            egui::StrokeKind::Inside,
        );
        ap.text(
            add_rect.center(),
            egui::Align2::CENTER_CENTER,
            "+",
            egui::FontId::proportional(19.0),
            if add_resp.hovered() { pal.accent } else { pal.text_dim },
        );
        if add_resp
            .on_hover_text("Join a Server or Host Your Own (:7778+)")
            .clicked()
        {
            app.show_server_modal = true;
        }

        if let Some(id) = switch_target {
            app.switch_to_server(&id);
        }
        if let Some(inv) = copy_invite_target {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.set_text(inv);
            }
            app.push_toast("Copied server invite link!");
        }
        if let Some(id) = remove_target {
            app.remove_saved_server(&id);
        }
        if change_icon_clicked {
            app.pick_and_upload_server_icon();
        }
        if clear_icon_clicked {
            app.clear_server_icon();
        }

        ui.add_space(6.0);
        let (div_rect2, _) = ui.allocate_exact_size(Vec2::new(28.0, 1.0), Sense::hover());
        ui.painter().rect_filled(div_rect2, 0, pal.border);
        ui.add_space(6.0);

        // Primary tabs (restrained neutral active state — Discord / Linear style)
        for (tab, icon, tip) in [
            (AppTab::Stage, UiIcon::Stage, "Live Stage (120 FPS)"),
            (AppTab::Chat, UiIcon::Chat, "Text Chat"),
            (AppTab::Soundboard, UiIcon::Soundboard, "Soundboard"),
            (AppTab::Settings, UiIcon::Settings, "Settings"),
        ] {
            let active = app.active_tab == tab;
            let fill = if active {
                pal.card_hover
            } else {
                Color32::TRANSPARENT
            };
            let fg = if active { pal.text } else { pal.text_dim };
            let active_bar = if active { Some(pal.text) } else { None };
            let resp = icon_button(
                ui,
                icon,
                Vec2::splat(42.0),
                fill,
                fg,
                Stroke::NONE,
                active_bar,
            );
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

        // Deterministic spacer to pin Telemetry & Update to bottom of rail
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
            app.save_prefs();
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
                app.install_update_and_restart(rel);
            } else {
                app.trigger_manual_update_check();
            }
        }
        ui.add_space(8.0);
    });
}

fn format_activity_line(act: &ActivityInfo, custom_status: &str) -> Option<(String, Color32)> {
    if let Some(game) = &act.game_name {
        let elapsed = act
            .game_started_unix_ms
            .map(|ts| format!(" · {}", format_elapsed_since(ts)))
            .unwrap_or_default();
        return Some((
            format!("Playing {game}{elapsed}"),
            Color32::from_rgb(138, 178, 122),
        ));
    }
    if act.spotify_playing {
        if let Some(track) = &act.spotify_track {
            let sub = match &act.spotify_artist {
                Some(a) => format!("Listening: {track} — {a}"),
                None => format!("Listening: {track}"),
            };
            return Some((sub, Color32::from_rgb(82, 184, 118)));
        }
    }
    if !custom_status.trim().is_empty() {
        return Some((custom_status.trim().to_string(), Color32::from_rgb(154, 166, 178)));
    }
    None
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Modern channel, members, Spotify plugin & presence sidebar.
pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let show_spotify_card = app.share_spotify_activity && app.local_activity.spotify_running;

    egui::Frame::new()
        .fill(pal.panel)
        .inner_margin(Margin::symmetric(12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // 1. Server header (clickable server profile picture + name + E2EE badge)
            let mut pick_srv_icon = false;
            ui.horizontal(|ui| {
                let (s_rect, s_resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                let initials: String = app
                    .server_name
                    .split_whitespace()
                    .take(2)
                    .filter_map(|w| w.chars().next())
                    .collect::<String>()
                    .to_uppercase();
                draw_server_icon_into(
                    ui.painter(),
                    ui.ctx(),
                    s_rect,
                    app.server_icon_b64.as_deref(),
                    if initials.is_empty() { "KK" } else { &initials },
                    pal.card,
                    pal.accent,
                    7,
                );
                ui.painter().rect_stroke(
                    s_rect,
                    CornerRadius::same(7),
                    Stroke::new(
                        1.0,
                        if s_resp.hovered() { pal.accent } else { pal.border },
                    ),
                    egui::StrokeKind::Inside,
                );
                if s_resp
                    .on_hover_text("Click to change Server Profile Picture")
                    .clicked()
                {
                    pick_srv_icon = true;
                }
                ui.label(
                    RichText::new(&app.server_name)
                        .font(font_semibold(14.0))
                        .color(pal.text),
                );
                if app.e2ee_enabled {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        pill_badge(ui, "E2EE", pal.card, pal.text_dim);
                    });
                }
            });
            if pick_srv_icon {
                app.pick_and_upload_server_icon();
            }
            ui.add_space(2.0);
            let online_count = app
                .users
                .iter()
                .filter(|u| u.presence != PresenceStatus::Offline)
                .count();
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
                    RichText::new(format!("{:.0} ms · {online_count} online", app.rtt_ms))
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

            // Version + manual Update button (clean proportional UI text, no monospace)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("v{}", crate::updater::CURRENT_VERSION))
                        .size(10.5)
                        .color(pal.text_dim),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    match app.updater.state() {
                        UpdateState::Available(rel) => {
                            let btn = egui::Button::new(
                                RichText::new(format!("Update v{}", rel.version))
                                    .font(font_semibold(10.0))
                                    .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                            )
                            .fill(pal.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6))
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
                            ui.label(RichText::new(lbl).font(font_semibold(10.0)).color(pal.text));
                        }
                        UpdateState::Error(_) => {
                            let btn = egui::Button::new(
                                RichText::new("Retry")
                                    .font(font_semibold(10.0))
                                    .color(pal.crimson),
                            )
                            .fill(pal.crimson_soft)
                            .stroke(Stroke::new(1.0, pal.crimson))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(0.0, 20.0));
                            if ui.add(btn).clicked() {
                                app.trigger_manual_update_check();
                            }
                        }
                        UpdateState::Idle | UpdateState::UpToDate(_) => {
                            let btn = egui::Button::new(
                                RichText::new("Check updates").size(10.0).color(pal.text_dim),
                            )
                            .fill(pal.card)
                            .stroke(Stroke::new(1.0, pal.border))
                            .corner_radius(CornerRadius::same(6))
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

            // 2. Channels + Members scroll area with exact deterministic bottom dock reserve
            let dock_reserve = if show_spotify_card { 184.0 } else { 118.0 };
            let scroll_h = (ui.available_height() - dock_reserve).max(80.0);
            ScrollArea::vertical()
                .id_salt("killa_sidebar_channels")
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Active or Outgoing Private 1-on-1 Call banner
                    if let Some(call) = app.active_private_call.clone() {
                        let elapsed = call.connected_at.elapsed().as_secs();
                        let mm = elapsed / 60;
                        let ss = elapsed % 60;
                        let peer_info = app.users.iter().find(|u| u.id == call.peer_user_id).cloned();
                        let mut hangup = false;
                        let mut goto_stage = false;
                        egui::Frame::new()
                            .fill(pal.card)
                            .stroke(Stroke::new(1.0, pal.accent.gamma_multiply(0.7)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("PRIVATE CALL")
                                            .size(9.5)
                                            .strong()
                                            .color(pal.accent),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(format!("{mm:02}:{ss:02}"))
                                                    .size(10.0)
                                                    .color(pal.text_dim),
                                            );
                                        },
                                    );
                                });
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    let (ac, av, cos, spk) = peer_info
                                        .map(|u| (u.accent_color, u.avatar_b64, u.avatar_cosmetic, u.speaking))
                                        .unwrap_or(([148, 200, 62], None, killa_protocol::AvatarCosmetic::None, false));
                                    draw_avatar_styled(
                                        ui,
                                        &call.peer_name,
                                        ac,
                                        av.as_deref(),
                                        cos,
                                        11.0,
                                        spk,
                                        Some(PresenceStatus::Online),
                                        pal.card,
                                        &pal,
                                    );
                                    ui.label(
                                        RichText::new(truncate_chars(&call.peer_name, 15))
                                            .size(12.0)
                                            .strong()
                                            .color(pal.text),
                                    );
                                });
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    let stage_btn = egui::Button::new(
                                        RichText::new("Stage").size(10.5).color(pal.text),
                                    )
                                    .fill(pal.panel)
                                    .stroke(Stroke::new(1.0, pal.border))
                                    .corner_radius(CornerRadius::same(6));
                                    if ui.add(stage_btn).clicked() {
                                        goto_stage = true;
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let end_btn = egui::Button::new(
                                                RichText::new("Hang Up")
                                                    .size(10.5)
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(pal.crimson)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(CornerRadius::same(6));
                                            if ui.add(end_btn).clicked() {
                                                hangup = true;
                                            }
                                        },
                                    );
                                });
                            });
                        if goto_stage {
                            app.active_tab = AppTab::Stage;
                        }
                        if hangup {
                            app.hang_up_private_call();
                        }
                        ui.add_space(10.0);
                    } else if let Some(out) = app.outgoing_call.clone() {
                        let mut cancel = false;
                        egui::Frame::new()
                            .fill(pal.card)
                            .stroke(Stroke::new(1.0, pal.border_strong))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.label(
                                            RichText::new("CALLING...")
                                                .size(9.5)
                                                .strong()
                                                .color(pal.accent),
                                        );
                                        ui.label(
                                            RichText::new(truncate_chars(&out.target_name, 16))
                                                .size(12.0)
                                                .strong()
                                                .color(pal.text),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let c_btn = egui::Button::new(
                                                RichText::new("Cancel")
                                                    .size(10.5)
                                                    .color(pal.crimson),
                                            )
                                            .fill(pal.crimson_soft)
                                            .stroke(Stroke::new(1.0, pal.crimson.gamma_multiply(0.5)))
                                            .corner_radius(CornerRadius::same(6));
                                            if ui.add(c_btn).clicked() {
                                                cancel = true;
                                            }
                                        },
                                    );
                                });
                            });
                        if cancel {
                            app.cancel_outgoing_call();
                        }
                        ui.add_space(10.0);
                    }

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
                            ui.allocate_exact_size(Vec2::new(row_w, 28.0), Sense::click());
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
                                Vec2::new(3.0, 15.0),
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
                            egui::FontId::proportional(12.5),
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

                    ui.add_space(10.0);
                    // Voice channels (clicking ALWAYS switches to Stage!)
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
                            ui.allocate_exact_size(Vec2::new(row_w, 30.0), Sense::click());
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
                            egui::FontId::proportional(12.5),
                            if in_here { pal.text } else { pal.text_dim },
                        );
                        if resp.clicked() {
                            if in_here {
                                app.active_tab = AppTab::Stage;
                            } else {
                                app.join_voice_channel(ch.id);
                            }
                        }

                        // Connected voice members with presence dot & activity line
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
                                    let (g_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(14.0, 26.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().line_segment(
                                        [
                                            Pos2::new(g_rect.center().x, g_rect.top()),
                                            Pos2::new(g_rect.center().x, g_rect.bottom()),
                                        ],
                                        Stroke::new(1.0, pal.border),
                                    );
                                    draw_avatar_styled(
                                        ui,
                                        &u.name,
                                        u.accent_color,
                                        u.avatar_b64.as_deref(),
                                        u.avatar_cosmetic,
                                        11.0,
                                        u.speaking,
                                        Some(u.presence),
                                        pal.panel,
                                        &pal,
                                    );
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        let name_resp = ui.selectable_label(
                                            app.selected_peer_for_settings == Some(u.id),
                                            RichText::new(&u.name).size(12.0).color(if u.speaking {
                                                pal.text
                                            } else {
                                                pal.text_dim
                                            }),
                                        );
                                        if name_resp.clicked()
                                            && u.id != app.my_user_id.unwrap_or(0)
                                        {
                                            app.selected_peer_for_settings = Some(u.id);
                                            app.active_tab = AppTab::Settings;
                                            app.settings_tab =
                                                crate::ui::settings::SettingsTab::Participants;
                                        }
                                        if let Some((act_txt, act_col)) =
                                            format_activity_line(&u.activity, &u.custom_status)
                                        {
                                            ui.label(
                                                RichText::new(truncate_chars(&act_txt, 22))
                                                    .size(9.5)
                                                    .color(act_col),
                                            );
                                        }
                                    });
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

                    // 2b. Members list grouped by Online / Offline with Rich Presence!
                    let active_members: Vec<_> = app
                        .users
                        .iter()
                        .filter(|u| u.presence != PresenceStatus::Offline)
                        .cloned()
                        .collect();
                    let invisible_members: Vec<_> = app
                        .users
                        .iter()
                        .filter(|u| u.presence == PresenceStatus::Offline)
                        .cloned()
                        .collect();

                    if !active_members.is_empty() {
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(format!("ONLINE — {}", active_members.len()))
                                .size(9.5)
                                .strong()
                                .color(pal.text_dim),
                        );
                        ui.add_space(3.0);
                        let mut call_target_uid: Option<killa_protocol::UserId> = None;
                        for u in &active_members {
                            let is_me = Some(u.id) == app.my_user_id;
                            let in_call_with_u = app
                                .active_private_call
                                .as_ref()
                                .is_some_and(|c| c.peer_user_id == u.id);
                            let calling_u = app
                                .outgoing_call
                                .as_ref()
                                .is_some_and(|c| c.target_user_id == u.id);
                            ui.horizontal(|ui| {
                                draw_avatar_styled(
                                    ui,
                                    &u.name,
                                    u.accent_color,
                                    u.avatar_b64.as_deref(),
                                    u.avatar_cosmetic,
                                    11.0,
                                    u.speaking,
                                    Some(u.presence),
                                    pal.panel,
                                    &pal,
                                );
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    let name_resp = ui.selectable_label(
                                        app.selected_peer_for_settings == Some(u.id),
                                        RichText::new(truncate_chars(&u.name, 14)).size(12.0).color(pal.text),
                                    );
                                    if name_resp.clicked() && !is_me {
                                        app.selected_peer_for_settings = Some(u.id);
                                        app.active_tab = AppTab::Settings;
                                        app.settings_tab =
                                            crate::ui::settings::SettingsTab::Participants;
                                    }
                                    if !is_me {
                                        name_resp.context_menu(|ui| {
                                            if ui.button("Start Private Call").clicked() {
                                                call_target_uid = Some(u.id);
                                                ui.close();
                                            }
                                            if ui.button("Audio & Volume Settings").clicked() {
                                                app.selected_peer_for_settings = Some(u.id);
                                                app.active_tab = AppTab::Settings;
                                                app.settings_tab =
                                                    crate::ui::settings::SettingsTab::Participants;
                                                ui.close();
                                            }
                                        });
                                    }
                                    if let Some((act_txt, act_col)) =
                                        format_activity_line(&u.activity, &u.custom_status)
                                    {
                                        ui.label(
                                            RichText::new(truncate_chars(&act_txt, 18))
                                                .size(9.5)
                                                .color(act_col),
                                        );
                                    } else if u.presence != PresenceStatus::Online {
                                        ui.label(
                                            RichText::new(u.presence.label())
                                                .size(9.5)
                                                .color(presence_color(u.presence)),
                                        );
                                    }
                                });
                                if !is_me && u.presence != PresenceStatus::DoNotDisturb {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let lbl = if in_call_with_u {
                                                "In Call"
                                            } else if calling_u {
                                                "..."
                                            } else {
                                                "Call"
                                            };
                                            let btn = egui::Button::new(
                                                RichText::new(lbl).size(10.0).color(
                                                    if in_call_with_u {
                                                        pal.accent
                                                    } else {
                                                        pal.text_dim
                                                    },
                                                ),
                                            )
                                            .fill(if in_call_with_u {
                                                pal.accent_soft
                                            } else {
                                                pal.card
                                            })
                                            .stroke(Stroke::new(
                                                1.0,
                                                if in_call_with_u {
                                                    pal.accent
                                                } else {
                                                    pal.border
                                                },
                                            ))
                                            .corner_radius(CornerRadius::same(6))
                                            .min_size(Vec2::new(36.0, 20.0));
                                            if ui
                                                .add_enabled(!in_call_with_u && !calling_u, btn)
                                                .on_hover_text(format!(
                                                    "Start private 1-on-1 call with {}",
                                                    u.name
                                                ))
                                                .clicked()
                                            {
                                                call_target_uid = Some(u.id);
                                            }
                                        },
                                    );
                                }
                            });
                            ui.add_space(2.0);
                        }
                        if let Some(uid) = call_target_uid {
                            app.start_private_call(uid);
                        }
                    }

                    let offline_total = invisible_members.len() + app.offline_members.len();
                    if offline_total > 0 {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("OFFLINE — {offline_total}"))
                                .size(9.5)
                                .strong()
                                .color(pal.text_dim),
                        );
                        ui.add_space(3.0);
                        for u in &invisible_members {
                            ui.horizontal(|ui| {
                                draw_avatar_styled(
                                    ui,
                                    &u.name,
                                    u.accent_color,
                                    u.avatar_b64.as_deref(),
                                    u.avatar_cosmetic,
                                    10.0,
                                    false,
                                    Some(PresenceStatus::Offline),
                                    pal.panel,
                                    &pal,
                                );
                                ui.label(RichText::new(&u.name).size(11.5).color(pal.text_dim));
                            });
                        }
                        for om in &app.offline_members {
                            ui.horizontal(|ui| {
                                draw_avatar_styled(
                                    ui,
                                    &om.name,
                                    om.accent_color,
                                    om.avatar_b64.as_deref(),
                                    om.avatar_cosmetic,
                                    10.0,
                                    false,
                                    Some(PresenceStatus::Offline),
                                    pal.panel,
                                    &pal,
                                );
                                ui.label(RichText::new(&om.name).size(11.5).color(pal.text_dim));
                            });
                        }
                    }
                });

            // 3. Mini Spotify Plugin Card (visible whenever Spotify is running!)
            if show_spotify_card {
                ui.add_space(6.0);
                let sp_frame = egui::Frame::new()
                    .fill(pal.card)
                    .stroke(Stroke::new(1.0, SPOTIFY_GREEN.gamma_multiply(0.55)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                let track = app
                                    .local_activity
                                    .spotify_track
                                    .as_deref()
                                    .unwrap_or(if app.local_activity.spotify_playing {
                                        "Playing on Spotify"
                                    } else {
                                        "Spotify Paused"
                                    });
                                let artist = app
                                    .local_activity
                                    .spotify_artist
                                    .as_deref()
                                    .unwrap_or("Spotify");
                                ui.label(
                                    RichText::new(truncate_chars(&format!("🎵 {track}"), 20))
                                        .strong()
                                        .size(11.0)
                                        .color(pal.text),
                                );
                                ui.label(
                                    RichText::new(truncate_chars(artist, 22))
                                        .size(9.5)
                                        .color(SPOTIFY_GREEN),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    if ui
                                        .small_button("⏭")
                                        .on_hover_text("Next track")
                                        .clicked()
                                    {
                                        send_spotify_media_cmd(SpotifyMediaCmd::Next);
                                    }
                                    let pp_lbl = if app.local_activity.spotify_playing {
                                        "⏸"
                                    } else {
                                        "▶"
                                    };
                                    if ui
                                        .small_button(pp_lbl)
                                        .on_hover_text("Play / Pause Spotify")
                                        .clicked()
                                    {
                                        send_spotify_media_cmd(SpotifyMediaCmd::PlayPause);
                                    }
                                    if ui
                                        .small_button("⏮")
                                        .on_hover_text("Previous track")
                                        .clicked()
                                    {
                                        send_spotify_media_cmd(SpotifyMediaCmd::Prev);
                                    }
                                },
                            );
                        });
                    });
                let sr = sp_frame.response.rect;
                ui.painter().rect_filled(
                    Rect::from_min_size(
                        Pos2::new(sr.left(), sr.top() + 8.0),
                        Vec2::new(3.0, (sr.height() - 16.0).max(8.0)),
                    ),
                    CornerRadius::same(255),
                    SPOTIFY_GREEN,
                );
            }

            ui.add_space(6.0);

            // 4. Elevated bottom user control dock with interactive Presence Selector!
            egui::Frame::new()
                .fill(pal.card)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let my_av_resp = draw_avatar_styled(
                            ui,
                            &app.username,
                            app.my_accent,
                            app.my_avatar_b64.as_deref(),
                            app.my_avatar_cosmetic,
                            13.5,
                            app.am_speaking,
                            Some(app.effective_presence),
                            pal.card,
                            &pal,
                        );
                        if my_av_resp
                            .on_hover_text("Customize Profile Picture & Icon Cosmetics")
                            .clicked()
                        {
                            app.active_tab = AppTab::Settings;
                            app.settings_tab = crate::ui::settings::SettingsTab::SecurityAndTheme;
                        }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(
                                RichText::new(&app.username)
                                    .strong()
                                    .size(12.5)
                                    .color(pal.text),
                            );
                            let auto_tag = if app.selected_presence == PresenceStatus::Online
                                && app.effective_presence == PresenceStatus::Away
                            {
                                "Away (Auto)"
                            } else {
                                app.effective_presence.label()
                            };
                            let status_col = presence_color(app.effective_presence);
                            ui.menu_button(
                                RichText::new(format!("● {auto_tag}"))
                                    .size(10.0)
                                    .color(status_col),
                                |ui| {
                                    ui.set_min_width(185.0);
                                    ui.label(
                                        RichText::new("SET STATUS")
                                            .size(9.5)
                                            .strong()
                                            .color(pal.text_dim),
                                    );
                                    ui.add_space(2.0);
                                    for (st, lbl, hint) in [
                                        (
                                            PresenceStatus::Online,
                                            "Online",
                                            "Auto-switches to Away when idle",
                                        ),
                                        (PresenceStatus::Away, "Away", "Stay marked as Away"),
                                        (
                                            PresenceStatus::DoNotDisturb,
                                            "Do Not Disturb",
                                            "Mutes SFX & notification chimes",
                                        ),
                                        (
                                            PresenceStatus::Offline,
                                            "Offline",
                                            "Appear offline to friends",
                                        ),
                                    ] {
                                        let sel = app.selected_presence == st;
                                        ui.horizontal(|ui| {
                                            let (dr, _) = ui.allocate_exact_size(
                                                Vec2::splat(12.0),
                                                Sense::hover(),
                                            );
                                            draw_presence_dot(
                                                ui.painter(),
                                                dr.center(),
                                                4.2,
                                                st,
                                                pal.card,
                                            );
                                            if ui
                                                .selectable_label(sel, lbl)
                                                .on_hover_text(hint)
                                                .clicked()
                                            {
                                                app.set_presence_choice(st);
                                                ui.close();
                                            }
                                        });
                                    }
                                    ui.separator();
                                    ui.label(
                                        RichText::new("Custom status")
                                            .size(10.0)
                                            .color(pal.text_dim),
                                    );
                                    let cs_resp = ui.add(
                                        egui::TextEdit::singleline(&mut app.custom_status)
                                            .desired_width(170.0)
                                            .hint_text("What are you up to?"),
                                    );
                                    if cs_resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                    {
                                        app.save_prefs();
                                        app.push_presence_if_needed(true);
                                        ui.close();
                                    }
                                },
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
                            if app.replay_clips_enabled {
                                pal.text
                            } else {
                                pal.text_dim
                            },
                            Stroke::new(1.0, pal.border),
                            None,
                        );
                        if app.replay_clips_enabled {
                            let dot = Pos2::new(clip_resp.rect.right() - 6.0, clip_resp.rect.top() + 6.0);
                            ui.painter().circle_filled(dot, 2.8, pal.accent);
                        }
                        let clip_tip = if app.replay_clips_enabled {
                            format!(
                                "Save {}s Replay Clip ({})",
                                app.clip_length_secs,
                                app.hotkeys.save_clip.display_label()
                            )
                        } else {
                            "Replay clips are off — click to open Settings -> Video".to_string()
                        };
                        if clip_resp.on_hover_text(clip_tip).clicked() {
                            if app.replay_clips_enabled {
                                app.save_replay_clip();
                            } else {
                                app.active_tab = AppTab::Settings;
                                app.settings_tab = crate::ui::settings::SettingsTab::VideoSender;
                            }
                        }
                    });
                });
        });
}
