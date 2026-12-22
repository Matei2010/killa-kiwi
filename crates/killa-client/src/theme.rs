use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke, Vec2, Visuals};
use killa_protocol::ThemePreset;

#[derive(Debug, Clone, Copy)]
pub struct KillaPalette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub crimson: Color32,
    pub accent: Color32,
    pub accent_dim: Color32,
    pub warn: Color32,
    pub is_light: bool,
}

impl KillaPalette {
    pub fn for_preset(preset: ThemePreset) -> Self {
        match preset {
            ThemePreset::KillaKiwiDark => Self {
                bg: Color32::from_rgb(11, 13, 12),
                panel: Color32::from_rgb(18, 22, 20),
                card: Color32::from_rgb(26, 32, 28),
                card_hover: Color32::from_rgb(34, 42, 37),
                border: Color32::from_rgb(46, 56, 49),
                text: Color32::from_rgb(245, 246, 243),
                text_dim: Color32::from_rgb(154, 166, 158),
                crimson: Color32::from_rgb(230, 25, 25),
                accent: Color32::from_rgb(163, 230, 0),     // Electric Kiwi Lime
                accent_dim: Color32::from_rgb(80, 118, 12),
                warn: Color32::from_rgb(255, 184, 0),
                is_light: false,
            },
            ThemePreset::KillaDryLight => Self {
                bg: Color32::from_rgb(246, 246, 243),
                panel: Color32::from_rgb(235, 235, 230),
                card: Color32::from_rgb(225, 225, 218),
                card_hover: Color32::from_rgb(212, 212, 204),
                border: Color32::from_rgb(190, 190, 182),
                text: Color32::from_rgb(18, 20, 19),
                text_dim: Color32::from_rgb(88, 94, 90),
                crimson: Color32::from_rgb(218, 22, 22),
                accent: Color32::from_rgb(112, 182, 0),     // Can Kiwi Green
                accent_dim: Color32::from_rgb(80, 132, 0),
                warn: Color32::from_rgb(214, 132, 0),
                is_light: true,
            },
            ThemePreset::KillaEnergy => Self {
                bg: Color32::from_rgb(13, 10, 11),
                panel: Color32::from_rgb(22, 16, 17),
                card: Color32::from_rgb(33, 24, 26),
                card_hover: Color32::from_rgb(44, 32, 34),
                border: Color32::from_rgb(64, 42, 44),
                text: Color32::from_rgb(248, 244, 240),
                text_dim: Color32::from_rgb(176, 152, 150),
                crimson: Color32::from_rgb(235, 28, 28),
                accent: Color32::from_rgb(255, 184, 0),     // Energy Lightning Amber
                accent_dim: Color32::from_rgb(140, 96, 8),
                warn: Color32::from_rgb(163, 230, 0),
                is_light: false,
            },
        }
    }

    pub fn apply_to_egui(&self, ctx: &egui::Context) {
        let mut vis = if self.is_light {
            Visuals::light()
        } else {
            Visuals::dark()
        };
        vis.override_text_color = Some(self.text);
        vis.panel_fill = self.panel;
        vis.window_fill = self.card;
        vis.extreme_bg_color = self.bg;
        vis.faint_bg_color = self.card;
        vis.widgets.noninteractive.bg_fill = self.panel;
        vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        vis.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        vis.widgets.inactive.bg_fill = self.card;
        vis.widgets.inactive.bg_stroke = Stroke::new(1.0, self.border);
        vis.widgets.inactive.corner_radius = CornerRadius::same(6);
        vis.widgets.hovered.bg_fill = self.card_hover;
        vis.widgets.hovered.bg_stroke = Stroke::new(1.2, self.accent);
        vis.widgets.hovered.corner_radius = CornerRadius::same(6);
        vis.widgets.active.bg_fill = self.crimson;
        vis.widgets.active.bg_stroke = Stroke::new(1.2, self.text);
        vis.widgets.active.corner_radius = CornerRadius::same(6);
        vis.selection.bg_fill = self.accent_dim;
        vis.selection.stroke = Stroke::new(1.0, self.accent);
        vis.window_corner_radius = CornerRadius::same(10);
        vis.window_stroke = Stroke::new(1.0, self.border);
        ctx.set_visuals(vis);
    }
}

/// Register Windows system symbol & emoji fallback fonts so glyphs like ✓, ⚠, ↻, ⊞, 🗗
/// render crisply instead of missing-glyph □ boxes.
pub fn install_system_fallback_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut added_any = false;

    for (key, path) in [
        ("segoe_sym", r"C:\Windows\Fonts\seguisym.ttf"),
        ("segoe_emoji", r"C:\Windows\Fonts\seguiemj.ttf"),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                key.to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .push(key.to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push(key.to_owned());
            added_any = true;
        }
    }

    if added_any {
        ctx.set_fonts(fonts);
    }
}

pub fn preset_label(p: ThemePreset) -> &'static str {
    match p {
        ThemePreset::KillaKiwiDark => "Killa Kiwi Dark",
        ThemePreset::KillaDryLight => "Killa Dry (White)",
        ThemePreset::KillaEnergy => "Killa Energy",
    }
}

/// Paint Killa Kiwi subtle crimson paint-splatter dots inside a rect (inspired by KILLA DRY KIWI can).
pub fn paint_splatter(painter: &Painter, rect: Rect, color: Color32, seed: u32) {
    let mut s = seed.wrapping_add(0x9E37_79B9);
    let mut next_f = || -> f32 {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        (s >> 8) as f32 / ((1u32 << 24) as f32)
    };
    let alpha = color.gamma_multiply(0.45);
    for _ in 0..18 {
        let edge = next_f();
        let x = if edge < 0.5 {
            rect.left() + next_f() * rect.width() * 0.25
        } else {
            rect.right() - next_f() * rect.width() * 0.28
        };
        let y = rect.top() + next_f() * rect.height();
        let r = 1.2 + next_f() * 3.8;
        painter.circle_filled(Pos2::new(x, y), r, alpha);
    }
}

/// Draw the bold distressed KILLA brand badge + kiwi/energy subtitle pill.
pub fn draw_killa_logo(ui: &mut egui::Ui, pal: &KillaPalette, preset: ThemePreset, compact: bool) {
    let size = if compact {
        Vec2::new(180.0, 42.0)
    } else {
        Vec2::new(300.0, 74.0)
    };
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter();
    paint_splatter(p, rect, pal.crimson, 42);

    let title_sz = if compact { 24.0 } else { 44.0 };
    let center = rect.center() - Vec2::new(0.0, if compact { 5.0 } else { 10.0 });
    // Shadow/grunge offset
    p.text(
        center + Vec2::new(2.0, 2.0),
        Align2::CENTER_CENTER,
        "KILLA",
        FontId::proportional(title_sz),
        Color32::from_rgba_unmultiplied(0, 0, 0, 140),
    );
    p.text(
        center,
        Align2::CENTER_CENTER,
        "KILLA",
        FontId::proportional(title_sz),
        pal.crimson,
    );

    // Subtle diagonal DRY / ENERGY tag + KIWI lime tag
    let sub_y = rect.center().y + if compact { 12.0 } else { 20.0 };
    let (badge_txt, sub_txt) = match preset {
        ThemePreset::KillaEnergy => ("ENERGY", "120HZ"),
        ThemePreset::KillaDryLight => ("DRY", "KIWI"),
        ThemePreset::KillaKiwiDark => ("DRY", "KIWI"),
    };
    let badge_w = if compact { 38.0 } else { 54.0 };
    let badge_h = if compact { 14.0 } else { 19.0 };
    let badge_rect = Rect::from_center_size(
        Pos2::new(rect.center().x - badge_w * 0.55, sub_y),
        Vec2::new(badge_w, badge_h),
    );
    p.rect_filled(badge_rect, CornerRadius::same(2), pal.crimson);
    p.text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        badge_txt,
        FontId::proportional(if compact { 9.5 } else { 11.5 }),
        Color32::WHITE,
    );
    p.text(
        Pos2::new(rect.center().x + badge_w * 0.42, sub_y),
        Align2::CENTER_CENTER,
        sub_txt,
        FontId::proportional(if compact { 11.0 } else { 14.0 }),
        pal.accent,
    );

    // Small crisp kiwi slice icon on the left side when non-compact
    if !compact {
        draw_kiwi_emblem(p, Pos2::new(rect.left() + 26.0, rect.center().y - 2.0), 17.0, pal.accent);
        draw_bolt_emblem(p, Pos2::new(rect.right() - 26.0, rect.center().y - 2.0), 15.0, pal.crimson);
    }
}

pub fn draw_kiwi_emblem(p: &Painter, center: Pos2, r: f32, kiwi: Color32) {
    p.circle_filled(center, r, Color32::from_rgb(92, 66, 38)); // skin
    p.circle_filled(center, r * 0.85, kiwi);
    p.circle_filled(center, r * 0.30, Color32::from_rgb(240, 248, 210));
    for i in 0..8 {
        let ang = (i as f32) * std::f32::consts::TAU / 8.0;
        let pt = center + Vec2::new(ang.cos(), ang.sin()) * (r * 0.54);
        p.circle_filled(pt, (r * 0.085).max(1.2), Color32::from_rgb(18, 20, 18));
    }
}

pub fn draw_bolt_emblem(p: &Painter, center: Pos2, r: f32, color: Color32) {
    let pts = vec![
        center + Vec2::new(r * 0.15, -r),
        center + Vec2::new(-r * 0.55, r * 0.08),
        center + Vec2::new(0.0, r * 0.08),
        center + Vec2::new(-r * 0.18, r),
        center + Vec2::new(r * 0.55, -r * 0.10),
        center + Vec2::new(0.02, -r * 0.10),
    ];
    p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

pub fn draw_avatar_circle(
    ui: &mut egui::Ui,
    name: &str,
    accent: [u8; 3],
    radius: f32,
    speaking: bool,
    pal: &KillaPalette,
) {
    let size = Vec2::splat(radius * 2.0 + 6.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter();
    let center = rect.center();
    if speaking {
        p.circle_stroke(center, radius + 2.5, Stroke::new(2.5, pal.accent));
    }
    let fill = Color32::from_rgb(accent[0], accent[1], accent[2]);
    p.circle_filled(center, radius, fill);
    let initial = name.chars().next().unwrap_or('K').to_ascii_uppercase().to_string();
    p.text(
        center,
        Align2::CENTER_CENTER,
        initial,
        FontId::proportional(radius * 1.05),
        Color32::WHITE,
    );
}

pub fn pill_badge(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).color(fg).size(10.0).strong());
        });
}

/// Format bytes as readable GB / MB for the 200 GiB monthly VPS egress quota tracker.
pub fn format_quota_bytes(bytes: u64) -> String {
    let gib = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gib >= 0.1 {
        format!("{gib:.2} GB")
    } else {
        let mib = bytes as f64 / (1024.0 * 1024.0);
        format!("{mib:.1} MB")
    }
}

/// Big flashy pulsing warning banner with hazard stripes used when P2P peer features
/// are disabled, missing on a friend's client, or falling back to emergency VPS relay.
/// Returns `true` if the user clicked the optional action button.
pub fn draw_flashy_warning_banner(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    title: &str,
    body: &str,
    pal: &KillaPalette,
    action_label: Option<&str>,
) -> bool {
    let t = ctx.input(|i| i.time) as f32;
    let pulse = 0.5 + 0.5 * (t * 6.5).sin(); // smooth urgent pulse (~1 Hz)
    ctx.request_repaint_after(std::time::Duration::from_millis(50));

    let border_col = Color32::from_rgb(
        (225.0 + 30.0 * pulse) as u8,
        (25.0 + 150.0 * pulse) as u8,
        (25.0) as u8,
    );
    let bg_col = Color32::from_rgb(
        (48.0 + 22.0 * pulse) as u8,
        14,
        14,
    );
    let mut clicked = false;

    let frame = egui::Frame::new()
        .fill(bg_col)
        .stroke(Stroke::new(2.5, border_col))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(16, 12));

    let resp = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            // Left hazard icon badge
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::new(38.0, 38.0), egui::Sense::hover());
            let ip = ui.painter();
            ip.circle_filled(icon_rect.center(), 18.0, border_col);
            ip.text(
                icon_rect.center(),
                Align2::CENTER_CENTER,
                "⚠",
                FontId::proportional(22.0),
                Color32::from_rgb(20, 10, 10),
            );
            ui.add_space(6.0);
            let reserved_right = if action_label.is_some() { 172.0 } else { 12.0 };
            let text_max_w = (ui.available_width() - reserved_right).max(180.0);
            ui.vertical(|ui| {
                ui.set_max_width(text_max_w);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(title)
                            .size(15.0)
                            .strong()
                            .color(Color32::from_rgb(255, 224, 92)),
                    )
                    .wrap(),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(body)
                            .size(12.0)
                            .color(Color32::from_rgb(248, 240, 240)),
                    )
                    .wrap(),
                );
            });
            if let Some(lbl) = action_label {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn = egui::Button::new(
                        egui::RichText::new(lbl)
                            .size(12.5)
                            .strong()
                            .color(Color32::from_rgb(12, 14, 12)),
                    )
                    .fill(pal.accent)
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(150.0, 34.0));
                    if ui.add(btn).clicked() {
                        clicked = true;
                    }
                });
            }
        });
    });

    // Draw bold diagonal hazard stripes along left & right edges inside the banner rect
    let r = resp.response.rect;
    let p = ui.painter();
    let stripe_col = border_col.gamma_multiply(0.55);
    for edge_x in [r.left() + 4.0, r.right() - 10.0] {
        for y in (0..((r.height() as i32).max(1))).step_by(12) {
            let y0 = r.top() + y as f32;
            let y1 = (y0 + 6.0).min(r.bottom() - 2.0);
            if y1 > y0 {
                p.line_segment(
                    [Pos2::new(edge_x, y1), Pos2::new(edge_x + 6.0, y0)],
                    Stroke::new(2.5, stripe_col),
                );
            }
        }
    }

    clicked
}

/// Compact persistent 200 GB monthly VPS egress progress bar with detailed hover breakdown.
pub fn draw_quota_bar(ui: &mut egui::Ui, stats: &killa_protocol::ServerStats, pal: &KillaPalette) {
    let quota = if stats.month_quota_bytes > 0 {
        stats.month_quota_bytes
    } else {
        200 * 1024 * 1024 * 1024
    };
    let used = stats.month_egress_bytes;
    let frac = (used as f64 / quota as f64).clamp(0.0, 1.0) as f32;
    let pct = (used as f64 / quota as f64) * 100.0;
    let bar_col = if pct >= 85.0 {
        pal.crimson
    } else if pct >= 60.0 {
        pal.warn
    } else {
        pal.accent
    };
    let quota_gb = quota as f64 / (1024.0 * 1024.0 * 1024.0);
    let month_lbl = if stats.month_key.is_empty() {
        "THIS MONTH"
    } else {
        &stats.month_key
    };

    let resp = egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.0, if pct >= 85.0 { pal.crimson } else { pal.border }))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("VPS 200GB QUOTA").size(9.5).strong().color(pal.text_dim));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(format!("{pct:.2}%")).size(9.5).strong().color(bar_col));
                });
            });
            ui.add_space(2.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 7.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(3), pal.bg);
            let mut fill = rect;
            fill.set_width((rect.width() * frac).max(if used > 0 { 2.0 } else { 0.0 }));
            ui.painter().rect_filled(fill, CornerRadius::same(3), bar_col);
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(format!(
                    "{} / {:.0} GB ({month_lbl})",
                    format_quota_bytes(used),
                    quota_gb
                ))
                .monospace()
                .size(9.5)
                .color(pal.text_dim),
            );
        });

    let ctrl_bytes = used
        .saturating_sub(stats.month_media_relay_bytes)
        .saturating_sub(stats.month_blob_bytes);
    resp.response.on_hover_text(format!(
        "Persistent SQLite Egress ({month_lbl})\n• Emergency Media Relay: {}\n• File/Clip Downloads: {}\n• Chat & Signaling: {}\n• Remaining: {}",
        format_quota_bytes(stats.month_media_relay_bytes),
        format_quota_bytes(stats.month_blob_bytes),
        format_quota_bytes(ctrl_bytes),
        format_quota_bytes(quota.saturating_sub(used)),
    ));
}

/// Sleek electric-kiwi banner shown on Connect screen and main workspace whenever
/// a newer GitHub Release is available, actively downloading, or fails to check.
pub fn draw_update_banner(
    ui: &mut egui::Ui,
    updater: &crate::updater::UpdaterHandle,
    repo_slug: &str,
    pal: &KillaPalette,
) {
    use crate::updater::{UpdateState, CURRENT_VERSION};
    match updater.state() {
        UpdateState::Available(rel) => {
            egui::Frame::new()
                .fill(pal.card)
                .stroke(Stroke::new(1.5, pal.accent))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        pill_badge(ui, "UPDATE", pal.accent, pal.bg);
                        ui.label(
                            egui::RichText::new(format!(
                                "Killa Kiwi v{} available (you have v{CURRENT_VERSION})",
                                rel.version
                            ))
                            .strong()
                            .size(12.5)
                            .color(pal.text),
                        );
                        if !rel.html_url.is_empty() {
                            ui.hyperlink_to(
                                egui::RichText::new("Releases").size(11.0).color(pal.accent),
                                &rel.html_url,
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("↻ Download & Restart")
                                            .strong()
                                            .size(11.5)
                                            .color(pal.bg),
                                    )
                                    .fill(pal.accent),
                                )
                                .clicked()
                            {
                                updater.install_and_restart(rel);
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
        UpdateState::Downloading {
            version,
            downloaded,
            total,
        } => {
            let frac = if total > 0 {
                (downloaded as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
            let label_txt = if total > 0 {
                format!(
                    "Downloading Killa Kiwi v{version}... {dl_mb:.1} / {:.1} MB",
                    total as f64 / (1024.0 * 1024.0)
                )
            } else {
                format!("Downloading Killa Kiwi v{version}... {dl_mb:.1} MB downloaded...")
            };
            egui::Frame::new()
                .fill(pal.card)
                .stroke(Stroke::new(1.5, pal.accent))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(label_txt)
                                .size(12.0)
                                .color(pal.accent),
                        );
                        ui.add(egui::ProgressBar::new(frac).fill(pal.accent));
                    });
                });
            ui.add_space(6.0);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(80));
        }
        UpdateState::Error(err) => {
            let slug = crate::updater::normalize_repo(repo_slug)
                .unwrap_or_else(|| crate::updater::DEFAULT_UPDATE_REPO.to_string());
            let releases_url = format!("https://github.com/{slug}/releases/latest");
            egui::Frame::new()
                .fill(pal.card)
                .stroke(Stroke::new(1.5, pal.crimson))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        pill_badge(ui, "UPDATE ERR", pal.crimson, Color32::WHITE);
                        let msg_w = (ui.available_width() - 180.0).max(120.0);
                        ui.allocate_ui(Vec2::new(msg_w, 0.0), |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(err)
                                        .size(11.5)
                                        .color(pal.text),
                                )
                                .wrap(),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✕").on_hover_text("Dismiss").clicked() {
                                updater.clear_error();
                            }
                            ui.hyperlink_to(
                                egui::RichText::new("🌐 GitHub").size(11.0).color(pal.accent),
                                &releases_url,
                            );
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("↻ Retry")
                                            .strong()
                                            .size(11.0)
                                            .color(Color32::WHITE),
                                    )
                                    .fill(pal.crimson),
                                )
                                .clicked()
                            {
                                updater.check_now(slug.clone());
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
        _ => {}
    }
}
