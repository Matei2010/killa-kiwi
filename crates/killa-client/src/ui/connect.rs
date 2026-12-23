use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, Stroke, Vec2};
use killa_protocol::ThemePreset;

use crate::app::{AuthScreenMode, KillaApp};
use crate::theme::{
    card_shadow, draw_killa_logo, draw_update_banner, paint_ambient_backdrop, pill_badge,
    pill_badge_bordered, preset_short_label, segmented_button, segmented_pill_frame,
};
use crate::updater::UpdateState;

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let full_rect = ui.max_rect();
    if app.ui_custom.ambient_glow {
        paint_ambient_backdrop(ui.painter(), full_rect, &pal);
    }

    // Top bar: version + manual Update button on the left, segmented theme switcher on the right.
    egui::Frame::new()
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                pill_badge_bordered(
                    ui,
                    &format!("v{}", crate::updater::CURRENT_VERSION),
                    pal.card,
                    pal.border,
                    pal.text_dim,
                );
                match app.updater.state() {
                    UpdateState::Available(rel) => {
                        let btn = egui::Button::new(
                            RichText::new(format!("⬇ Update to v{}", rel.version))
                                .size(11.0)
                                .strong()
                                .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                        )
                        .fill(pal.accent)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(255));
                        if ui.add(btn).clicked() {
                            app.install_update_and_restart(rel);
                        }
                    }
                    UpdateState::Checking => {
                        ui.add_enabled(
                            false,
                            egui::Button::new(
                                RichText::new("Checking...").size(11.0).color(pal.text_dim),
                            )
                            .fill(pal.card)
                            .corner_radius(CornerRadius::same(255)),
                        );
                    }
                    UpdateState::Downloading {
                        downloaded, total, ..
                    } => {
                        let lbl = if total > 0 {
                            let pct =
                                ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
                            format!("Updating {pct:.0}%...")
                        } else {
                            "Updating...".to_string()
                        };
                        ui.label(RichText::new(lbl).size(11.0).strong().color(pal.accent));
                    }
                    UpdateState::Error(_) => {
                        let btn = egui::Button::new(
                            RichText::new("Retry Update")
                                .size(11.0)
                                .strong()
                                .color(pal.crimson),
                        )
                        .fill(pal.crimson_soft)
                        .stroke(Stroke::new(1.0, pal.crimson))
                        .corner_radius(CornerRadius::same(255));
                        if ui.add(btn).clicked() {
                            app.trigger_manual_update_check();
                        }
                    }
                    UpdateState::UpToDate(_) => {
                        let btn = egui::Button::new(
                            RichText::new("Check updates").size(11.0).color(pal.text),
                        )
                        .fill(pal.card)
                        .stroke(Stroke::new(1.0, pal.border))
                        .corner_radius(CornerRadius::same(6));
                        if ui.add(btn).clicked() {
                            app.trigger_manual_update_check();
                        }
                        ui.label(RichText::new("Up to date").size(10.5).color(pal.text_dim));
                    }
                    UpdateState::Idle => {
                        let btn = egui::Button::new(
                            RichText::new("Check updates").size(11.0).color(pal.text),
                        )
                        .fill(pal.card)
                        .stroke(Stroke::new(1.0, pal.border))
                        .corner_radius(CornerRadius::same(6));
                        if ui.add(btn).clicked() {
                            app.trigger_manual_update_check();
                        }
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    egui::ComboBox::from_id_salt("connect_theme_picker")
                        .width(142.0)
                        .selected_text(format!("Style: {}", preset_short_label(app.theme)))
                        .show_ui(ui, |ui| {
                            for &preset in ThemePreset::all() {
                                if ui
                                    .selectable_label(app.theme == preset, preset_short_label(preset))
                                    .clicked()
                                {
                                    app.set_theme(preset, ui.ctx());
                                }
                            }
                        });
                    segmented_pill_frame(&pal).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for preset in [
                                ThemePreset::MidnightCyan,
                                ThemePreset::KillaEnergy,
                                ThemePreset::KillaDryLight,
                                ThemePreset::KillaKiwiDark,
                            ] {
                                if segmented_button(
                                    ui,
                                    preset_short_label(preset),
                                    app.theme == preset,
                                    &pal,
                                )
                                .clicked()
                                {
                                    app.set_theme(preset, ui.ctx());
                                }
                            }
                        });
                    });
                });
            });
        });

    let update_repo = app.effective_update_repo();
    let mut banner_install = None;
    egui::Frame::new()
        .inner_margin(Margin::symmetric(24, 0))
        .show(ui, |ui| {
            banner_install = draw_update_banner(ui, &app.updater, &update_repo, &pal);
        });
    if let Some(rel) = banner_install {
        app.install_update_and_restart(rel);
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let card_outer_w = 500.0_f32.min((ui.available_width() - 32.0).max(320.0));
            let card_inner_w = (card_outer_w - 56.0).max(260.0);
            let card_est_h = 460.0;
            let top_pad = ((ui.available_height() - card_est_h) * 0.36).max(14.0);
            let left_pad = ((ui.available_width() - card_outer_w) * 0.5).max(0.0);

            ui.add_space(top_pad);
            ui.horizontal(|ui| {
                ui.add_space(left_pad);
                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(pal.corner_radius.clamp(6, 20)))
                    .shadow(card_shadow(&pal))
                    .inner_margin(Margin::same(28))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(card_inner_w);

                            ui.vertical_centered(|ui| {
                                draw_killa_logo(ui, &pal, app.theme, false);
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("Low-latency voice, 120 fps streaming & encrypted chat")
                                        .size(12.0)
                                        .color(pal.text_dim),
                                );
                            });

                            ui.add_space(12.0);
                            // Centered hardware capability badges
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
                                + 18.0;
                            let codec_w = ui
                                .painter()
                                .layout_no_wrap(
                                    codec_text.clone(),
                                    egui::FontId::proportional(10.0),
                                    pal.accent,
                                )
                                .size()
                                .x
                                + 18.0;
                            let badges_w = gpu_w + 8.0 + codec_w;
                            if badges_w <= card_inner_w {
                                let bpad = ((card_inner_w - badges_w) * 0.5).max(0.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(bpad);
                                    pill_badge_bordered(
                                        ui,
                                        &gpu_text,
                                        pal.card,
                                        pal.border,
                                        pal.text,
                                    );
                                    pill_badge(ui, &codec_text, pal.accent_soft, pal.accent);
                                });
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    pill_badge_bordered(
                                        ui,
                                        &gpu_text,
                                        pal.card,
                                        pal.border,
                                        pal.text,
                                    );
                                    pill_badge(ui, &codec_text, pal.accent_soft, pal.accent);
                                });
                            }

                            ui.add_space(16.0);

                            // Quick 1-click saved session banner if the user is already signed in
                            if !app.auth_session_token.is_empty()
                                && matches!(app.auth_mode, AuthScreenMode::SignIn)
                            {
                                egui::Frame::new()
                                    .fill(pal.accent_soft)
                                    .stroke(Stroke::new(1.0, pal.accent.gamma_multiply(0.5)))
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::symmetric(12, 10))
                                    .show(ui, |ui| {
                                        ui.set_width(card_inner_w - 24.0);
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(format!("Welcome back, {}", app.username))
                                                        .size(13.0)
                                                        .strong()
                                                        .color(pal.text),
                                                );
                                                if !app.auth_email.is_empty() {
                                                    ui.label(
                                                        RichText::new(&app.auth_email)
                                                            .size(10.5)
                                                            .color(pal.text_dim),
                                                    );
                                                }
                                            });
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    let go = egui::Button::new(
                                                        RichText::new(if app.auth_busy {
                                                            "Connecting..."
                                                        } else {
                                                            "Continue ->"
                                                        })
                                                        .size(12.0)
                                                        .strong()
                                                        .color(if pal.is_light {
                                                            Color32::WHITE
                                                        } else {
                                                            pal.bg
                                                        }),
                                                    )
                                                    .fill(pal.accent)
                                                    .corner_radius(CornerRadius::same(8));
                                                    if ui.add_enabled(!app.auth_busy, go).clicked() {
                                                        app.auth_resume_session();
                                                    }
                                                },
                                            );
                                        });
                                    });
                                ui.add_space(12.0);
                            }

                            // Mode selector pills (Sign In / Create Account / Reset)
                            if !matches!(
                                app.auth_mode,
                                AuthScreenMode::VerifyCode | AuthScreenMode::ConfirmReset
                            ) {
                                ui.horizontal(|ui| {
                                    segmented_pill_frame(&pal).show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 2.0;
                                            for (m, lbl) in [
                                                (AuthScreenMode::SignIn, "Sign In"),
                                                (AuthScreenMode::Register, "Create Account"),
                                                (AuthScreenMode::ForgotPassword, "Reset Password"),
                                            ] {
                                                if segmented_button(
                                                    ui,
                                                    lbl,
                                                    app.auth_mode == m,
                                                    &pal,
                                                )
                                                .clicked()
                                                {
                                                    app.auth_mode = m;
                                                    app.status_error = None;
                                                    app.auth_info_msg = None;
                                                }
                                            }
                                        });
                                    });
                                });
                                ui.add_space(14.0);
                            }

                            let mut submit_action = false;

                            match app.auth_mode {
                                AuthScreenMode::SignIn => {
                                    ui.label(
                                        RichText::new("EMAIL")
                                            .size(10.0)
                                            .strong()
                                            .color(pal.text_dim),
                                    );
                                    ui.add_space(2.0);
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut app.auth_email)
                                                    .frame(egui::Frame::NONE)
                                                    .desired_width(card_inner_w - 22.0)
                                                    .hint_text("you@gmail.com"),
                                            );
                                        });

                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("PASSWORD")
                                                .size(10.0)
                                                .strong()
                                                .color(pal.text_dim),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui
                                                .small_button(if app.show_password {
                                                    "Hide"
                                                } else {
                                                    "Show"
                                                })
                                                .clicked()
                                            {
                                                app.show_password = !app.show_password;
                                            }
                                        });
                                    });
                                    ui.add_space(2.0);
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            let r = ui.add(
                                                egui::TextEdit::singleline(&mut app.auth_password)
                                                    .password(!app.show_password)
                                                    .frame(egui::Frame::NONE)
                                                    .desired_width(card_inner_w - 22.0)
                                                    .hint_text("Enter your password"),
                                            );
                                            if r.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                            {
                                                submit_action = true;
                                            }
                                        });
                                }
                                AuthScreenMode::Register => {
                                    ui.label(
                                        RichText::new("EMAIL")
                                            .size(10.0)
                                            .strong()
                                            .color(pal.text_dim),
                                    );
                                    ui.add_space(2.0);
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut app.auth_email)
                                                    .frame(egui::Frame::NONE)
                                                    .desired_width(card_inner_w - 22.0)
                                                    .hint_text("you@gmail.com"),
                                            );
                                        });

                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("USERNAME")
                                            .size(10.0)
                                            .strong()
                                            .color(pal.text_dim),
                                    );
                                    ui.add_space(2.0);
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut app.username)
                                                    .frame(egui::Frame::NONE)
                                                    .desired_width(card_inner_w - 22.0)
                                                    .hint_text("Unique username (e.g. Matei)"),
                                            );
                                        });

                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("PASSWORD (MIN 6 CHARS)")
                                                .size(10.0)
                                                .strong()
                                                .color(pal.text_dim),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui
                                                .small_button(if app.show_password {
                                                    "Hide"
                                                } else {
                                                    "Show"
                                                })
                                                .clicked()
                                            {
                                                app.show_password = !app.show_password;
                                            }
                                        });
                                    });
                                    ui.add_space(2.0);
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            let r = ui.add(
                                                egui::TextEdit::singleline(&mut app.auth_password)
                                                    .password(!app.show_password)
                                                    .frame(egui::Frame::NONE)
                                                    .desired_width(card_inner_w - 22.0)
                                                    .hint_text("Create a strong password"),
                                            );
                                            if r.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                            {
                                                submit_action = true;
                                            }
                                        });
                                }
                                AuthScreenMode::VerifyCode => {
                                    ui.label(
                                        RichText::new("VERIFY YOUR EMAIL")
                                            .size(13.0)
                                            .strong()
                                            .color(pal.accent),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "Enter the 6-digit code sent to {}",
                                            app.auth_email
                                        ))
                                        .size(11.5)
                                        .color(pal.text_dim),
                                    );
                                    ui.add_space(10.0);
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.2, pal.accent))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(12, 9))
                                        .show(ui, |ui| {
                                            let r = ui.add(
                                                egui::TextEdit::singleline(&mut app.auth_code)
                                                    .frame(egui::Frame::NONE)
                                                    .font(egui::FontId::monospace(20.0))
                                                    .desired_width(card_inner_w - 26.0)
                                                    .hint_text("000000"),
                                            );
                                            if r.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                            {
                                                submit_action = true;
                                            }
                                        });
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        if ui.small_button("↻ Resend Code").clicked() {
                                            app.auth_resend_code();
                                        }
                                        if ui.small_button("<- Back").clicked() {
                                            app.auth_mode = AuthScreenMode::SignIn;
                                            app.status_error = None;
                                            app.auth_info_msg = None;
                                        }
                                    });
                                }
                                AuthScreenMode::ForgotPassword => {
                                    ui.label(
                                        RichText::new("ACCOUNT EMAIL")
                                            .size(10.0)
                                            .strong()
                                            .color(pal.text_dim),
                                    );
                                    ui.add_space(2.0);
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            let r = ui.add(
                                                egui::TextEdit::singleline(&mut app.auth_email)
                                                    .frame(egui::Frame::NONE)
                                                    .desired_width(card_inner_w - 22.0)
                                                    .hint_text("you@gmail.com"),
                                            );
                                            if r.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                            {
                                                submit_action = true;
                                            }
                                        });
                                }
                                AuthScreenMode::ConfirmReset => {
                                    ui.label(
                                        RichText::new("6-DIGIT RESET CODE")
                                            .size(10.0)
                                            .strong()
                                            .color(pal.accent),
                                    );
                                    ui.add_space(2.0);
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.0, pal.accent))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut app.auth_code)
                                                    .frame(egui::Frame::NONE)
                                                    .font(egui::FontId::monospace(16.0))
                                                    .desired_width(card_inner_w - 22.0)
                                                    .hint_text("000000"),
                                            );
                                        });
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("NEW PASSWORD")
                                            .size(10.0)
                                            .strong()
                                            .color(pal.text_dim),
                                    );
                                    ui.add_space(2.0);
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            let r = ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut app.auth_new_password,
                                                )
                                                .password(!app.show_password)
                                                .frame(egui::Frame::NONE)
                                                .desired_width(card_inner_w - 22.0)
                                                .hint_text("Enter new password"),
                                            );
                                            if r.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                            {
                                                submit_action = true;
                                            }
                                        });
                                    ui.add_space(4.0);
                                    if ui.small_button("<- Back to Sign In").clicked() {
                                        app.auth_mode = AuthScreenMode::SignIn;
                                        app.status_error = None;
                                    }
                                }
                            }

                            // Collapsible Server Invite Link (shows actual active host!)
                            ui.add_space(10.0);
                            let active_host_lbl = killa_protocol::InviteLink::parse(app.invite_input.trim())
                                .map(|inv| {
                                    if inv.host == "92.5.113.142" && inv.port == 7777 {
                                        "SERVER: Killa Kiwi HQ (92.5.113.142:7777)".to_string()
                                    } else {
                                        format!("SERVER: {}:{}", inv.host, inv.port)
                                    }
                                })
                                .unwrap_or_else(|_| "SERVER: Invalid invite link".to_string());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(active_host_lbl)
                                        .size(10.0)
                                        .color(pal.text_dim),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .small_button(if app.show_invite_editor {
                                            "Hide Invite"
                                        } else {
                                            "Change Server"
                                        })
                                        .clicked()
                                    {
                                        app.show_invite_editor = !app.show_invite_editor;
                                    }
                                    if app.show_invite_editor
                                        && ui.small_button("Reset to HQ").clicked()
                                    {
                                        app.reset_invite_to_hq();
                                    }
                                });
                            });
                            if app.show_invite_editor {
                                ui.add_space(4.0);
                                let inv_frame_w = (card_inner_w - 76.0).max(150.0);
                                ui.horizontal(|ui| {
                                    egui::Frame::new()
                                        .fill(pal.bg)
                                        .stroke(Stroke::new(1.0, pal.border))
                                        .corner_radius(CornerRadius::same(9))
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut app.invite_input)
                                                    .frame(egui::Frame::NONE)
                                                    .desired_width(inv_frame_w - 22.0)
                                                    .hint_text("killa://host:port/token#pin"),
                                            );
                                        });
                                    let paste_btn = egui::Button::new(
                                        RichText::new("Paste")
                                            .size(11.5)
                                            .strong()
                                            .color(pal.text),
                                    )
                                    .fill(pal.card)
                                    .stroke(Stroke::new(1.0, pal.border))
                                    .corner_radius(CornerRadius::same(9))
                                    .min_size(Vec2::new(68.0, 32.0));
                                    if ui.add(paste_btn).clicked() {
                                        match arboard::Clipboard::new()
                                            .and_then(|mut cb| cb.get_text())
                                        {
                                            Ok(txt) => {
                                                app.invite_input = txt.trim().to_string();
                                                app.status_error = None;
                                            }
                                            Err(e) => {
                                                app.status_error =
                                                    Some(format!("Clipboard read failed: {e}"));
                                            }
                                        }
                                    }
                                });
                            }

                            if let Some(info) = &app.auth_info_msg {
                                ui.add_space(8.0);
                                egui::Frame::new()
                                    .fill(pal.accent_soft)
                                    .stroke(Stroke::new(1.0, pal.accent.gamma_multiply(0.5)))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(info).color(pal.accent).size(11.5),
                                            )
                                            .wrap(),
                                        );
                                    });
                            }

                            let mut reset_hq_clicked = false;
                            if let Some(err) = &app.status_error {
                                ui.add_space(8.0);
                                let is_conn_err = err.contains("QUIC")
                                    || err.contains("timed out")
                                    || err.contains("pin")
                                    || err.contains("refused")
                                    || err.contains("resolve");
                                egui::Frame::new()
                                    .fill(pal.crimson_soft)
                                    .stroke(Stroke::new(1.0, pal.crimson.gamma_multiply(0.5)))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(err).color(pal.crimson).size(11.5),
                                            )
                                            .wrap(),
                                        );
                                        if is_conn_err {
                                            ui.add_space(4.0);
                                            if ui.small_button("Reset to Killa Kiwi HQ Server").clicked() {
                                                reset_hq_clicked = true;
                                            }
                                        }
                                    });
                            }
                            if reset_hq_clicked {
                                app.reset_invite_to_hq();
                            }

                            ui.add_space(14.0);
                            let primary_lbl = if app.auth_busy {
                                "CONNECTING..."
                            } else {
                                match app.auth_mode {
                                    AuthScreenMode::SignIn => "SIGN IN",
                                    AuthScreenMode::Register => "CREATE ACCOUNT & SEND CODE",
                                    AuthScreenMode::VerifyCode => "VERIFY CODE & SIGN IN",
                                    AuthScreenMode::ForgotPassword => "SEND 6-DIGIT RESET CODE",
                                    AuthScreenMode::ConfirmReset => "UPDATE PASSWORD",
                                }
                            };
                            let connect_btn = egui::Button::new(
                                RichText::new(primary_lbl)
                                    .size(13.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(pal.crimson)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(card_inner_w, 42.0));
                            if (ui.add_enabled(!app.auth_busy, connect_btn).clicked()
                                || submit_action)
                                && !app.auth_busy
                            {
                                match app.auth_mode {
                                    AuthScreenMode::SignIn => app.auth_sign_in(),
                                    AuthScreenMode::Register => app.auth_register(),
                                    AuthScreenMode::VerifyCode => app.auth_verify_code(),
                                    AuthScreenMode::ForgotPassword => app.auth_request_reset(),
                                    AuthScreenMode::ConfirmReset => app.auth_confirm_reset(),
                                }
                            }

                            ui.add_space(10.0);
                            let host_btn = egui::Button::new(
                                RichText::new("Start Local Test Server")
                                    .size(12.0)
                                    .strong()
                                    .color(pal.accent),
                            )
                            .fill(pal.accent_soft)
                            .stroke(Stroke::new(1.0, pal.accent.gamma_multiply(0.55)))
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(card_inner_w, 36.0));
                            if ui.add(host_btn).clicked() {
                                app.start_local_server_and_connect();
                            }

                            ui.add_space(12.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(
                                        "Zero-domain SHA-256 cert pinning · Pure Rust · Zero transcode SFU",
                                    )
                                    .size(10.0)
                                    .color(pal.text_dim),
                                );
                            });
                        });
                    });
            });
            ui.add_space(20.0);
        });
}
