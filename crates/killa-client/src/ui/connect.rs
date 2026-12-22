use egui::{Align, CornerRadius, Layout, RichText, Stroke, Vec2};
use killa_protocol::ThemePreset;

use crate::app::KillaApp;
use crate::p2p::run_p2p_self_check;
use crate::theme::{
    draw_flashy_warning_banner, draw_killa_logo, draw_update_banner, paint_splatter, pill_badge,
    preset_label,
};

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let full_rect = ui.max_rect();
    paint_splatter(ui.painter(), full_rect, pal.crimson, 777);

    // Top bar: version + manual Update button on the left, theme switcher on the right.
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                pill_badge(
                    ui,
                    &format!("v{}", crate::updater::CURRENT_VERSION),
                    pal.card,
                    pal.text_dim,
                );
                match app.updater.state() {
                    crate::updater::UpdateState::Available(rel) => {
                        let btn = egui::Button::new(
                            RichText::new(format!("⬇ Update to v{}", rel.version))
                                .size(11.0)
                                .strong()
                                .color(pal.bg),
                        )
                        .fill(pal.accent);
                        if ui.add(btn).clicked() {
                            app.updater.install_and_restart(rel);
                        }
                    }
                    crate::updater::UpdateState::Checking => {
                        ui.add_enabled(
                            false,
                            egui::Button::new(
                                RichText::new("⏳ Checking...").size(11.0).color(pal.text_dim),
                            )
                            .fill(pal.card),
                        );
                    }
                    crate::updater::UpdateState::Downloading {
                        downloaded, total, ..
                    } => {
                        let lbl = if total > 0 {
                            let pct = ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
                            format!("⬇ Updating {pct:.0}%...")
                        } else {
                            "⬇ Updating...".to_string()
                        };
                        ui.label(RichText::new(lbl).size(11.0).strong().color(pal.accent));
                    }
                    crate::updater::UpdateState::Error(_) => {
                        let btn = egui::Button::new(
                            RichText::new("⚠ Retry Update")
                                .size(11.0)
                                .strong()
                                .color(pal.crimson),
                        )
                        .fill(pal.card)
                        .stroke(Stroke::new(1.0, pal.crimson));
                        if ui.add(btn).clicked() {
                            app.trigger_manual_update_check();
                        }
                    }
                    crate::updater::UpdateState::UpToDate(_) => {
                        let btn = egui::Button::new(
                            RichText::new("↻ Check Update").size(11.0).color(pal.text),
                        )
                        .fill(pal.card)
                        .stroke(Stroke::new(1.0, pal.border));
                        if ui.add(btn).clicked() {
                            app.trigger_manual_update_check();
                        }
                        ui.label(RichText::new("✓ Up to date").size(10.5).color(pal.accent));
                    }
                    crate::updater::UpdateState::Idle => {
                        let btn = egui::Button::new(
                            RichText::new("↻ Check Update").size(11.0).color(pal.text),
                        )
                        .fill(pal.card)
                        .stroke(Stroke::new(1.0, pal.border));
                        if ui.add(btn).clicked() {
                            app.trigger_manual_update_check();
                        }
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for preset in [
                        ThemePreset::KillaEnergy,
                        ThemePreset::KillaDryLight,
                        ThemePreset::KillaKiwiDark,
                    ] {
                        let selected = app.theme == preset;
                        let btn = egui::Button::new(
                            RichText::new(preset_label(preset))
                                .size(11.0)
                                .color(if selected { pal.bg } else { pal.text_dim }),
                        )
                        .fill(if selected { pal.accent } else { pal.card });
                        if ui.add(btn).clicked() {
                            app.set_theme(preset, ui.ctx());
                        }
                    }
                });
            });
        });

    ui.add_space(4.0);
    let update_repo = app.effective_update_repo();
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(24, 0))
        .show(ui, |ui| {
            draw_update_banner(ui, &app.updater, &update_repo, &pal);
        });
    // BIG FLASHY WARNING RIGHT AT THE START if any P2P peer feature is missing or disabled!
    let p2p_missing = !app.network_cfg.p2p_enabled
        || !app.network_cfg.allow_p2p_relay
        || !app.p2p_self_check.ok;
    if p2p_missing {
        let (title, body, btn_lbl) = if !app.p2p_self_check.ok {
            (
                "CRITICAL: YOUR PC IS MISSING P2P NETWORK SUPPORT!",
                app.p2p_self_check.detail.clone(),
                "↻ RECHECK P2P",
            )
        } else if !app.network_cfg.p2p_enabled {
            (
                "WARNING: PEER-TO-PEER (P2P) FEATURES ARE TURNED OFF!",
                "Without P2P, streams fall back to the VPS server (automatically capped at 480p, 15–30 FPS to protect your 200 GB monthly quota). Turn P2P ON for 1080p/120fps!".to_string(),
                "⚡ ENABLE ALL P2P",
            )
        } else {
            (
                "WARNING: P2P RELAYING IS DISABLED (LEAF-ONLY MODE)!",
                "You will not help relay encrypted video for friends — streamers may fall back to the 200 GB VPS emergency relay if nobody else has spare upload.".to_string(),
                "⚡ ENABLE P2P RELAY",
            )
        };
        let ctx = ui.ctx().clone();
        let clicked = egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(24, 0))
            .show(ui, |ui| {
                draw_flashy_warning_banner(ui, &ctx, title, &body, &pal, Some(btn_lbl))
            })
            .inner;
        if clicked {
            if !app.p2p_self_check.ok {
                app.p2p_self_check = run_p2p_self_check();
            } else {
                app.network_cfg.p2p_enabled = true;
                app.network_cfg.allow_p2p_relay = true;
            }
        }
    } else {
        let text = format!("✓ P2P PEER FEATURES READY · {}", app.p2p_self_check.detail);
        let text_w = ui
            .painter()
            .layout_no_wrap(text.clone(), egui::FontId::proportional(10.0), pal.accent)
            .size()
            .x;
        let pill_w = (text_w + 16.0).min((ui.available_width() - 24.0).max(120.0));
        let pad = ((ui.available_width() - pill_w) * 0.5).max(0.0);
        ui.horizontal(|ui| {
            ui.add_space(pad);
            pill_badge(ui, &text, pal.accent_dim, pal.accent);
        });
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let card_outer_w = 520.0_f32.min((ui.available_width() - 32.0).max(320.0));
            let card_inner_w = (card_outer_w - 56.0).max(260.0);
            let card_est_h = 460.0;
            let top_pad = ((ui.available_height() - card_est_h) * 0.35).max(12.0);
            let left_pad = ((ui.available_width() - card_outer_w) * 0.5).max(0.0);

            ui.add_space(top_pad);
            ui.horizontal(|ui| {
                ui.add_space(left_pad);
                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(Stroke::new(1.5, pal.border))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(28))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(card_inner_w);

                            ui.vertical_centered(|ui| {
                                draw_killa_logo(ui, &pal, app.theme, false);
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("120FPS P2P + QUIC · UP TO 510 KBPS OPUS · E2EE VOICE & CHAT")
                                        .size(11.0)
                                        .strong()
                                        .color(pal.text_dim),
                                );
                            });

                            ui.add_space(10.0);
                            // Live hardware capability badges centered cleanly
                            let gpu_text = format!("GPU: {}", app.media.hw_caps.gpu_name);
                            let codec_text = app.media.hw_caps.summary_badge();
                            let gpu_w = ui
                                .painter()
                                .layout_no_wrap(
                                    gpu_text.clone(),
                                    egui::FontId::proportional(10.0),
                                    pal.text,
                                )
                                .size()
                                .x
                                + 16.0;
                            let codec_w = ui
                                .painter()
                                .layout_no_wrap(
                                    codec_text.clone(),
                                    egui::FontId::proportional(10.0),
                                    pal.accent,
                                )
                                .size()
                                .x
                                + 16.0;
                            let badges_w = gpu_w + 8.0 + codec_w;
                            if badges_w <= card_inner_w {
                                let bpad = ((card_inner_w - badges_w) * 0.5).max(0.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(bpad);
                                    pill_badge(ui, &gpu_text, pal.card, pal.text);
                                    pill_badge(ui, &codec_text, pal.accent_dim, pal.accent);
                                });
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    pill_badge(ui, &gpu_text, pal.card, pal.text);
                                    pill_badge(ui, &codec_text, pal.accent_dim, pal.accent);
                                });
                            }

                            let mut submit_connect = false;

                            ui.add_space(18.0);
                            ui.label(
                                RichText::new("DISPLAY NAME")
                                    .size(10.5)
                                    .strong()
                                    .color(pal.text_dim),
                            );
                            let name_resp = ui.add(
                                egui::TextEdit::singleline(&mut app.username)
                                    .desired_width(card_inner_w)
                                    .hint_text("e.g. Matei"),
                            );
                            if name_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                && !app.invite_input.trim().is_empty()
                            {
                                submit_connect = true;
                            }

                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("INVITE LINK (killa://host:port/token#cert_pin)")
                                    .size(10.5)
                                    .strong()
                                    .color(pal.text_dim),
                            );
                            let inv_w = (card_inner_w - 72.0).max(160.0);
                            let mut inv_enter = false;
                            ui.horizontal(|ui| {
                                let inv_resp = ui.add(
                                    egui::TextEdit::singleline(&mut app.invite_input)
                                        .desired_width(inv_w)
                                        .hint_text("Paste with Ctrl+V or click Paste..."),
                                );
                                if inv_resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    inv_enter = true;
                                }
                                let paste_btn = egui::Button::new(
                                    RichText::new("Paste")
                                        .size(11.5)
                                        .strong()
                                        .color(pal.text),
                                )
                                .fill(pal.card)
                                .min_size(Vec2::new(64.0, 24.0));
                                if ui.add(paste_btn).clicked() {
                                    match arboard::Clipboard::new().and_then(|mut cb| cb.get_text()) {
                                        Ok(txt) => {
                                            app.invite_input = txt.trim().to_string();
                                            app.status_error = None;
                                        }
                                        Err(e) => {
                                            app.status_error = Some(format!("Clipboard read failed: {e}"));
                                        }
                                    }
                                }
                            });
                            if inv_enter {
                                submit_connect = true;
                            }

                            if let Some(err) = &app.status_error {
                                ui.add_space(8.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(err).color(pal.crimson).size(12.0),
                                    )
                                    .wrap(),
                                );
                            }

                            ui.add_space(10.0);
                            let mut prefs_changed = false;
                            ui.horizontal(|ui| {
                                prefs_changed |= ui
                                    .checkbox(&mut app.network_cfg.p2p_enabled, "P2P Direct Mode")
                                    .changed();
                                prefs_changed |= ui
                                    .checkbox(&mut app.network_cfg.allow_p2p_relay, "Help Relay (1x Tree)")
                                    .changed();
                            });
                            if prefs_changed {
                                app.save_prefs();
                            }

                            ui.add_space(12.0);
                            let connect_btn = egui::Button::new(
                                RichText::new("⚡  CONNECT TO SERVER")
                                    .size(14.0)
                                    .strong()
                                    .color(egui::Color32::WHITE),
                            )
                            .fill(pal.crimson)
                            .min_size(Vec2::new(card_inner_w, 40.0));
                            if ui.add(connect_btn).clicked() || submit_connect {
                                app.connect_from_input();
                            }

                            ui.add_space(10.0);
                            let host_btn = egui::Button::new(
                                RichText::new("🥝  START LOCAL TEST SERVER & CONNECT (1-CLICK)")
                                    .size(12.0)
                                    .strong()
                                    .color(pal.bg),
                            )
                            .fill(pal.accent)
                            .min_size(Vec2::new(card_inner_w, 34.0));
                            if ui.add(host_btn).clicked() {
                                app.start_local_server_and_connect();
                            }

                            ui.add_space(10.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Zero-domain SHA-256 TLS cert pinning · Pure Rust · Zero transcode SFU")
                                        .size(10.5)
                                        .color(pal.text_dim),
                                );
                            });
                        });
                    });
            });
            ui.add_space(20.0);
        });
}
