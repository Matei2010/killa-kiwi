use egui::{
    Align2, Color32, CornerRadius, FontId, Margin, Painter, Pos2, Rect, Sense, Shadow, Stroke,
    StrokeKind, Vec2, Visuals,
};
use killa_protocol::ThemePreset;

#[derive(Debug, Clone, Copy)]
pub struct KillaPalette {
    pub bg: Color32,
    pub rail: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub crimson: Color32,
    pub crimson_soft: Color32,
    pub accent: Color32,
    #[allow(dead_code)]
    pub accent_dim: Color32,
    pub accent_soft: Color32,
    pub warn: Color32,
    pub warn_soft: Color32,
    pub shadow_col: Color32,
    pub is_light: bool,
}

impl KillaPalette {
    pub fn for_preset(preset: ThemePreset) -> Self {
        match preset {
            ThemePreset::KillaKiwiDark => Self {
                bg: Color32::from_rgb(10, 12, 13),            // #0A0C0D
                rail: Color32::from_rgb(14, 17, 19),          // #0E1113
                panel: Color32::from_rgb(18, 22, 25),         // #121619
                card: Color32::from_rgb(24, 29, 33),          // #181D21
                card_hover: Color32::from_rgb(33, 40, 46),    // #21282E
                border: Color32::from_rgb(38, 46, 53),        // #262E35
                border_strong: Color32::from_rgb(54, 66, 76), // #36424C
                text: Color32::from_rgb(243, 245, 247),       // #F3F5F7
                text_dim: Color32::from_rgb(142, 154, 164),   // #8E9AA4
                crimson: Color32::from_rgb(239, 35, 60),      // #EF233C
                crimson_soft: Color32::from_rgba_unmultiplied(239, 35, 60, 36),
                accent: Color32::from_rgb(163, 230, 0),       // #A3E600
                accent_dim: Color32::from_rgb(61, 87, 8),     // #3D5708
                accent_soft: Color32::from_rgba_unmultiplied(163, 230, 0, 32),
                warn: Color32::from_rgb(255, 183, 3),         // #FFB703
                warn_soft: Color32::from_rgba_unmultiplied(255, 183, 3, 34),
                shadow_col: Color32::from_black_alpha(110),
                is_light: false,
            },
            ThemePreset::KillaDryLight => Self {
                bg: Color32::from_rgb(245, 246, 244),            // #F5F6F4
                rail: Color32::from_rgb(232, 234, 230),          // #E8EAE6
                panel: Color32::from_rgb(239, 241, 237),         // #EFF1ED
                card: Color32::from_rgb(255, 255, 255),          // #FFFFFF
                card_hover: Color32::from_rgb(242, 244, 240),    // #F2F4F0
                border: Color32::from_rgb(220, 224, 218),        // #DCE0DA
                border_strong: Color32::from_rgb(191, 198, 188), // #BFC6BC
                text: Color32::from_rgb(20, 24, 22),             // #141816
                text_dim: Color32::from_rgb(95, 107, 100),       // #5F6B64
                crimson: Color32::from_rgb(220, 38, 38),         // #DC2626
                crimson_soft: Color32::from_rgba_unmultiplied(220, 38, 38, 26),
                accent: Color32::from_rgb(104, 176, 0),          // #68B000
                accent_dim: Color32::from_rgb(228, 244, 204),    // #E4F4CC
                accent_soft: Color32::from_rgba_unmultiplied(111, 184, 0, 28),
                warn: Color32::from_rgb(217, 119, 6),            // #D97706
                warn_soft: Color32::from_rgba_unmultiplied(217, 119, 6, 28),
                shadow_col: Color32::from_black_alpha(26),
                is_light: true,
            },
            ThemePreset::KillaEnergy => Self {
                bg: Color32::from_rgb(13, 9, 11),             // #0D090B
                rail: Color32::from_rgb(18, 12, 15),          // #120C0F
                panel: Color32::from_rgb(23, 16, 19),         // #171013
                card: Color32::from_rgb(33, 22, 27),          // #21161B
                card_hover: Color32::from_rgb(44, 30, 36),    // #2C1E24
                border: Color32::from_rgb(56, 36, 44),        // #38242C
                border_strong: Color32::from_rgb(82, 51, 63), // #52333F
                text: Color32::from_rgb(250, 244, 245),       // #FAF4F5
                text_dim: Color32::from_rgb(172, 146, 154),   // #AC929A
                crimson: Color32::from_rgb(244, 43, 61),      // #F42B3D
                crimson_soft: Color32::from_rgba_unmultiplied(244, 43, 61, 38),
                accent: Color32::from_rgb(255, 184, 0),       // #FFB800
                accent_dim: Color32::from_rgb(89, 62, 6),     // #593E06
                accent_soft: Color32::from_rgba_unmultiplied(255, 184, 0, 34),
                warn: Color32::from_rgb(163, 230, 0),         // #A3E600
                warn_soft: Color32::from_rgba_unmultiplied(163, 230, 0, 32),
                shadow_col: Color32::from_black_alpha(120),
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
        vis.faint_bg_color = self.card_hover;

        vis.widgets.noninteractive.bg_fill = self.panel;
        vis.widgets.noninteractive.weak_bg_fill = self.panel;
        vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        vis.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        vis.widgets.noninteractive.corner_radius = CornerRadius::same(8);

        vis.widgets.inactive.bg_fill = self.card;
        vis.widgets.inactive.weak_bg_fill = self.card;
        vis.widgets.inactive.bg_stroke = Stroke::new(1.0, self.border);
        vis.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text);
        vis.widgets.inactive.corner_radius = CornerRadius::same(8);

        vis.widgets.hovered.bg_fill = self.card_hover;
        vis.widgets.hovered.weak_bg_fill = self.card_hover;
        vis.widgets.hovered.bg_stroke = Stroke::new(1.0, self.border_strong);
        vis.widgets.hovered.fg_stroke = Stroke::new(1.0, self.text);
        vis.widgets.hovered.corner_radius = CornerRadius::same(8);

        vis.widgets.active.bg_fill = self.accent_soft;
        vis.widgets.active.weak_bg_fill = self.accent_soft;
        vis.widgets.active.bg_stroke = Stroke::new(1.2, self.accent);
        vis.widgets.active.fg_stroke = Stroke::new(1.0, self.text);
        vis.widgets.active.corner_radius = CornerRadius::same(8);

        vis.selection.bg_fill = self.accent;
        vis.selection.stroke = Stroke::new(1.2, self.accent);
        vis.slider_trailing_fill = true;

        vis.window_corner_radius = CornerRadius::same(14);
        vis.window_stroke = Stroke::new(1.0, self.border);
        vis.window_shadow = Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: self.shadow_col,
        };
        vis.popup_shadow = Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: self.shadow_col,
        };
        vis.menu_corner_radius = CornerRadius::same(10);

        ctx.all_styles_mut(|style| {
            style.visuals = vis.clone();
            style.spacing.item_spacing = Vec2::new(8.0, 6.0);
            style.spacing.button_padding = Vec2::new(10.0, 6.0);
            style.spacing.interact_size.y = 26.0;
            style.spacing.slider_width = 210.0;
            style.spacing.combo_width = 240.0;
            style.spacing.scroll = egui::style::ScrollStyle::floating();
        });
    }
}

pub fn card_shadow(pal: &KillaPalette) -> Shadow {
    Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: pal.shadow_col,
    }
}

/// Register crisp static Windows UI & monospace fonts (`segoeui.ttf` + `consola.ttf`)
/// plus symbol & emoji fallbacks so Unicode glyphs render cleanly with proper weight.
pub fn install_system_fallback_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut added_any = false;

    // Static Segoe UI as primary Proportional font (avoid variable fonts which ab_glyph renders thin).
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts.font_data.insert(
            "segoe_ui".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
        added_any = true;
    }

    // Static Segoe UI Semibold named family for crisp headers.
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisb.ttf") {
        fonts.font_data.insert(
            "segoe_sb".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        let mut fam = vec!["segoe_sb".to_owned()];
        if fonts.font_data.contains_key("segoe_ui") {
            fam.push("segoe_ui".to_owned());
        }
        fonts
            .families
            .insert(egui::FontFamily::Name("semibold".into()), fam);
        added_any = true;
    }

    // Static Consolas as primary Monospace font.
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts.font_data.insert(
            "consola".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "consola".to_owned());
        added_any = true;
    }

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
        ThemePreset::KillaDryLight => "Killa Dry Light",
        ThemePreset::KillaEnergy => "Killa Energy",
    }
}

pub fn preset_short_label(p: ThemePreset) -> &'static str {
    match p {
        ThemePreset::KillaKiwiDark => "Kiwi Dark",
        ThemePreset::KillaDryLight => "Dry Light",
        ThemePreset::KillaEnergy => "Energy",
    }
}

/// Paint smooth subtle layered ambient glow + restrained edge micro-accents.
pub fn paint_ambient_backdrop(painter: &Painter, rect: Rect, pal: &KillaPalette) {
    let base_alpha = if pal.is_light { 0.011 } else { 0.016 };
    let tl_center = Pos2::new(rect.left() + rect.width() * 0.14, rect.top() + rect.height() * 0.14);
    let br_center = Pos2::new(
        rect.right() - rect.width() * 0.12,
        rect.bottom() - rect.height() * 0.12,
    );
    let base_r = rect.width().max(rect.height()) * 0.46;

    // 14 overlapping concentric low-alpha circles create a smooth, band-free radial glow.
    let steps = 14usize;
    for i in 0..steps {
        let t = 1.0 - (i as f32 / steps as f32);
        let frac = t;
        painter.circle_filled(
            tl_center,
            base_r * frac,
            pal.accent.gamma_multiply(base_alpha),
        );
        painter.circle_filled(
            br_center,
            base_r * 0.92 * frac,
            pal.crimson.gamma_multiply(base_alpha * 0.85),
        );
    }

    // Very restrained fine micro-dots near the outer margins only.
    let mut s = 777u32.wrapping_add(0x9E37_79B9);
    let mut next_f = || -> f32 {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        (s >> 8) as f32 / ((1u32 << 24) as f32)
    };
    let dot_col = pal.crimson.gamma_multiply(if pal.is_light { 0.14 } else { 0.22 });
    for _ in 0..10 {
        let x = if next_f() < 0.5 {
            rect.left() + 18.0 + next_f() * rect.width() * 0.16
        } else {
            rect.right() - 18.0 - next_f() * rect.width() * 0.16
        };
        let y = rect.top() + 50.0 + next_f() * (rect.height() - 100.0).max(20.0);
        let r = 1.0 + next_f() * 2.2;
        painter.circle_filled(Pos2::new(x, y), r, dot_col);
    }
}

/// Draw the clean modern KILLA brand mark with kiwi slice & bolt vector emblems.
pub fn draw_killa_logo(ui: &mut egui::Ui, pal: &KillaPalette, preset: ThemePreset, compact: bool) {
    let size = if compact {
        Vec2::new(150.0, 34.0)
    } else {
        Vec2::new(280.0, 68.0)
    };
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();

    let title_sz = if compact { 20.0 } else { 40.0 };
    let center = rect.center() - Vec2::new(0.0, if compact { 5.0 } else { 10.0 });
    p.text(
        center + Vec2::new(0.0, if compact { 1.0 } else { 2.0 }),
        Align2::CENTER_CENTER,
        "KILLA",
        FontId::proportional(title_sz),
        pal.crimson.gamma_multiply(0.32),
    );
    p.text(
        center,
        Align2::CENTER_CENTER,
        "KILLA",
        FontId::proportional(title_sz),
        pal.crimson,
    );

    let sub_y = rect.center().y + if compact { 11.0 } else { 19.0 };
    let (badge_txt, sub_txt) = match preset {
        ThemePreset::KillaEnergy => ("ENERGY", "120HZ"),
        ThemePreset::KillaDryLight => ("DRY", "KIWI"),
        ThemePreset::KillaKiwiDark => ("DRY", "KIWI"),
    };
    let badge_w = if compact { 38.0 } else { 52.0 };
    let badge_h = if compact { 13.0 } else { 18.0 };
    let badge_rect = Rect::from_center_size(
        Pos2::new(rect.center().x - badge_w * 0.56, sub_y),
        Vec2::new(badge_w, badge_h),
    );
    p.rect_filled(badge_rect, CornerRadius::same(255), pal.crimson);
    p.text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        badge_txt,
        FontId::proportional(if compact { 8.5 } else { 10.5 }),
        Color32::WHITE,
    );
    p.text(
        Pos2::new(rect.center().x + badge_w * 0.44, sub_y),
        Align2::CENTER_CENTER,
        sub_txt,
        FontId::proportional(if compact { 10.5 } else { 13.0 }),
        pal.accent,
    );

    if !compact {
        draw_kiwi_emblem(
            p,
            Pos2::new(rect.left() + 26.0, rect.center().y - 2.0),
            16.5,
            pal.accent,
        );
        draw_bolt_emblem(
            p,
            Pos2::new(rect.right() - 26.0, rect.center().y - 2.0),
            14.5,
            pal.crimson,
        );
    }
}

pub fn draw_kiwi_emblem(p: &Painter, center: Pos2, r: f32, kiwi: Color32) {
    p.circle_filled(center, r, Color32::from_rgb(84, 62, 38));
    p.circle_filled(center, r * 0.85, kiwi);
    p.circle_filled(center, r * 0.30, Color32::from_rgb(242, 250, 218));
    for i in 0..8 {
        let ang = (i as f32) * std::f32::consts::TAU / 8.0;
        let pt = center + Vec2::new(ang.cos(), ang.sin()) * (r * 0.54);
        p.circle_filled(pt, (r * 0.085).max(1.1), Color32::from_rgb(16, 20, 16));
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
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    let center = rect.center();
    if speaking {
        p.circle_stroke(
            center,
            radius + 3.0,
            Stroke::new(1.5, pal.accent.gamma_multiply(0.35)),
        );
        p.circle_stroke(center, radius + 1.8, Stroke::new(2.0, pal.accent));
    }
    let fill = Color32::from_rgb(accent[0], accent[1], accent[2]);
    p.circle_filled(center, radius, fill);
    p.circle_stroke(
        center,
        radius,
        Stroke::new(1.0, Color32::from_white_alpha(28)),
    );
    let initial = name
        .chars()
        .next()
        .unwrap_or('K')
        .to_ascii_uppercase()
        .to_string();
    p.text(
        center,
        Align2::CENTER_CENTER,
        initial,
        FontId::proportional(radius * 0.98),
        Color32::WHITE,
    );
}

pub fn pill_badge(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).color(fg).size(10.0).strong());
        });
}

pub fn pill_badge_bordered(
    ui: &mut egui::Ui,
    text: &str,
    bg: Color32,
    border: Color32,
    fg: Color32,
) {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).color(fg).size(10.0).strong());
        });
}

/// Sleek animated 38×20px pill toggle switch.
pub fn toggle_switch(ui: &mut egui::Ui, on: &mut bool, pal: &KillaPalette) -> egui::Response {
    let desired_size = Vec2::new(38.0, 20.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let how_on = ui.ctx().animate_bool(response.id, *on);
    let track_bg = if *on {
        pal.accent
    } else if pal.is_light {
        pal.border_strong
    } else {
        pal.card_hover
    };
    let track_border = if response.hovered() {
        pal.accent
    } else if *on {
        pal.accent
    } else {
        pal.border_strong
    };

    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(255),
        track_bg,
        Stroke::new(1.0, track_border),
        StrokeKind::Inside,
    );
    let thumb_r = 7.0;
    let x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), how_on);
    let thumb_col = if *on && !pal.is_light {
        pal.bg
    } else {
        Color32::WHITE
    };
    p.circle_filled(Pos2::new(x, rect.center().y), thumb_r, thumb_col);
    response
}

/// Full-width modern settings row with title, optional hint, and right-aligned toggle switch.
pub fn toggle_row(
    ui: &mut egui::Ui,
    label: &str,
    hint: Option<&str>,
    on: &mut bool,
    pal: &KillaPalette,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let text_w = (ui.available_width() - 50.0).max(120.0);
        ui.allocate_ui(Vec2::new(text_w, 0.0), |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(egui::RichText::new(label).size(12.5).color(pal.text));
                if let Some(h) = hint {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(h).size(11.0).color(pal.text_dim),
                        )
                        .wrap(),
                    );
                }
            });
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_switch(ui, on, pal).changed() {
                changed = true;
            }
        });
    });
    changed
}

/// Modern elevated card section container with title header and optional subtitle.
pub fn section_card(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: Option<&str>,
    pal: &KillaPalette,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    egui::RichText::new(title)
                        .size(11.0)
                        .strong()
                        .color(pal.accent),
                );
                if let Some(sub) = subtitle {
                    ui.add(
                        egui::Label::new(egui::RichText::new(sub).size(11.5).color(pal.text_dim))
                            .wrap(),
                    );
                }
                ui.add_space(2.0);
                // Give recessed inputs & slider tracks clean contrast against the card surface.
                ui.scope(|ui| {
                    let vis = ui.visuals_mut();
                    vis.widgets.inactive.bg_fill = pal.bg;
                    vis.widgets.inactive.weak_bg_fill = pal.bg;
                    vis.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border_strong);
                    vis.widgets.hovered.bg_fill = pal.card_hover;
                    vis.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.accent);
                    add_contents(ui);
                });
            });
        });
}

/// Outer rounded container frame for segmented pill tabs / switches.
pub fn segmented_pill_frame(pal: &KillaPalette) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.bg)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(3))
}

/// Crisp button styled to live inside a `segmented_pill_frame`.
pub fn segmented_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    pal: &KillaPalette,
) -> egui::Response {
    let fg = if selected {
        if pal.is_light {
            Color32::WHITE
        } else {
            pal.bg
        }
    } else {
        pal.text_dim
    };
    let fill = if selected {
        pal.accent
    } else {
        Color32::TRANSPARENT
    };
    let btn = egui::Button::new(egui::RichText::new(label).size(11.5).strong().color(fg))
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(0.0, 24.0));
    ui.add(btn)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiIcon {
    Stage,
    Chat,
    Soundboard,
    Settings,
    Telemetry,
    Update,
    Mic,
    MicOff,
    Headphones,
    HeadphonesOff,
    Broadcast,
    Clip,
    Leave,
    Plus,
    Search,
    #[allow(dead_code)]
    Lock,
}

/// Draw crisp geometric vector icons directly with `egui::Painter`.
pub fn paint_icon(p: &Painter, c: Pos2, size: f32, icon: UiIcon, color: Color32) {
    let r = size * 0.5;
    let sw = (size * 0.105).clamp(1.3, 2.2);
    let st = Stroke::new(sw, color);

    match icon {
        UiIcon::Stage => {
            let screen = Rect::from_center_size(
                c - Vec2::new(0.0, r * 0.12),
                Vec2::new(size * 0.88, size * 0.62),
            );
            p.rect_stroke(screen, CornerRadius::same(3), st, StrokeKind::Middle);
            // Play triangle inside monitor
            let tri = vec![
                screen.center() + Vec2::new(-r * 0.16, -r * 0.22),
                screen.center() + Vec2::new(r * 0.24, 0.0),
                screen.center() + Vec2::new(-r * 0.16, r * 0.22),
            ];
            p.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
            // Stand
            let base_y = screen.bottom() + r * 0.26;
            p.line_segment(
                [
                    Pos2::new(c.x, screen.bottom()),
                    Pos2::new(c.x, base_y),
                ],
                st,
            );
            p.line_segment(
                [
                    Pos2::new(c.x - r * 0.36, base_y),
                    Pos2::new(c.x + r * 0.36, base_y),
                ],
                st,
            );
        }
        UiIcon::Chat => {
            let bubble = Rect::from_center_size(
                c - Vec2::new(0.0, r * 0.08),
                Vec2::new(size * 0.84, size * 0.62),
            );
            p.rect_stroke(bubble, CornerRadius::same(4), st, StrokeKind::Middle);
            let tail = [
                Pos2::new(bubble.left() + r * 0.32, bubble.bottom()),
                Pos2::new(bubble.left() + r * 0.18, bubble.bottom() + r * 0.28),
                Pos2::new(bubble.left() + r * 0.62, bubble.bottom()),
            ];
            p.line_segment([tail[0], tail[1]], st);
            p.line_segment([tail[1], tail[2]], st);
            p.line_segment(
                [
                    Pos2::new(bubble.left() + r * 0.3, c.y - r * 0.18),
                    Pos2::new(bubble.right() - r * 0.3, c.y - r * 0.18),
                ],
                Stroke::new(sw * 0.85, color),
            );
            p.line_segment(
                [
                    Pos2::new(bubble.left() + r * 0.3, c.y + r * 0.06),
                    Pos2::new(bubble.right() - r * 0.52, c.y + r * 0.06),
                ],
                Stroke::new(sw * 0.85, color),
            );
        }
        UiIcon::Soundboard => {
            let heights = [0.36, 0.84, 0.54, 0.72];
            for (i, h) in heights.iter().enumerate() {
                let x = c.x + (i as f32 - 1.5) * r * 0.42;
                let half = r * h * 0.88;
                p.line_segment(
                    [Pos2::new(x, c.y - half), Pos2::new(x, c.y + half)],
                    Stroke::new(sw * 1.15, color),
                );
            }
        }
        UiIcon::Settings => {
            let ys = [-r * 0.48, 0.0, r * 0.48];
            let knob_xs = [-r * 0.22, r * 0.30, -r * 0.06];
            for (y, kx) in ys.iter().zip(knob_xs.iter()) {
                p.line_segment(
                    [
                        Pos2::new(c.x - r * 0.78, c.y + y),
                        Pos2::new(c.x + r * 0.78, c.y + y),
                    ],
                    st,
                );
                p.circle_filled(Pos2::new(c.x + kx, c.y + y), r * 0.20, color);
            }
        }
        UiIcon::Telemetry => {
            let box_r = Rect::from_center_size(c, Vec2::new(size * 0.88, size * 0.72));
            p.rect_stroke(box_r, CornerRadius::same(3), Stroke::new(sw * 0.9, color), StrokeKind::Middle);
            let pts = vec![
                Pos2::new(box_r.left() + r * 0.2, c.y + r * 0.16),
                Pos2::new(c.x - r * 0.26, c.y - r * 0.10),
                Pos2::new(c.x - r * 0.02, c.y + r * 0.20),
                Pos2::new(c.x + r * 0.24, c.y - r * 0.30),
                Pos2::new(box_r.right() - r * 0.2, c.y + r * 0.02),
            ];
            p.add(egui::Shape::line(pts, st));
        }
        UiIcon::Update => {
            let rad = r * 0.68;
            let segs = 16;
            let start = -0.35_f32;
            let end = std::f32::consts::TAU - 1.15;
            let mut pts = Vec::with_capacity(segs + 1);
            for i in 0..=segs {
                let t = i as f32 / segs as f32;
                let a = start + t * (end - start);
                pts.push(Pos2::new(c.x + a.cos() * rad, c.y + a.sin() * rad));
            }
            p.add(egui::Shape::line(pts.clone(), st));
            // Arrow head at start
            let tip = pts[0];
            p.line_segment([tip, tip + Vec2::new(-r * 0.28, -r * 0.28)], st);
            p.line_segment([tip, tip + Vec2::new(r * 0.08, -r * 0.34)], st);
        }
        UiIcon::Mic | UiIcon::MicOff => {
            let cap = Rect::from_center_size(
                c - Vec2::new(0.0, r * 0.22),
                Vec2::new(r * 0.56, r * 0.94),
            );
            p.rect_filled(cap, CornerRadius::same(255), color);
            let mut arc_pts = Vec::with_capacity(11);
            for i in 0..=10 {
                let a = (i as f32 / 10.0) * std::f32::consts::PI;
                arc_pts.push(Pos2::new(
                    c.x + a.cos() * r * 0.54,
                    c.y - r * 0.02 + a.sin() * r * 0.46,
                ));
            }
            p.add(egui::Shape::line(arc_pts, st));
            p.line_segment(
                [Pos2::new(c.x, c.y + r * 0.44), Pos2::new(c.x, c.y + r * 0.78)],
                st,
            );
            p.line_segment(
                [
                    Pos2::new(c.x - r * 0.34, c.y + r * 0.78),
                    Pos2::new(c.x + r * 0.34, c.y + r * 0.78),
                ],
                st,
            );
            if icon == UiIcon::MicOff {
                p.line_segment(
                    [
                        c + Vec2::new(-r * 0.72, -r * 0.72),
                        c + Vec2::new(r * 0.72, r * 0.72),
                    ],
                    Stroke::new(sw * 1.15, color),
                );
            }
        }
        UiIcon::Headphones | UiIcon::HeadphonesOff => {
            let mut arc_pts = Vec::with_capacity(13);
            for i in 0..=12 {
                let a = std::f32::consts::PI + (i as f32 / 12.0) * std::f32::consts::PI;
                arc_pts.push(Pos2::new(
                    c.x + a.cos() * r * 0.68,
                    c.y + r * 0.08 + a.sin() * r * 0.72,
                ));
            }
            p.add(egui::Shape::line(arc_pts, st));
            let ear_l = Rect::from_center_size(
                c + Vec2::new(-r * 0.62, r * 0.28),
                Vec2::new(r * 0.34, r * 0.62),
            );
            let ear_r = Rect::from_center_size(
                c + Vec2::new(r * 0.62, r * 0.28),
                Vec2::new(r * 0.34, r * 0.62),
            );
            p.rect_filled(ear_l, CornerRadius::same(3), color);
            p.rect_filled(ear_r, CornerRadius::same(3), color);
            if icon == UiIcon::HeadphonesOff {
                p.line_segment(
                    [
                        c + Vec2::new(-r * 0.74, -r * 0.70),
                        c + Vec2::new(r * 0.74, r * 0.74),
                    ],
                    Stroke::new(sw * 1.15, color),
                );
            }
        }
        UiIcon::Broadcast => {
            p.circle_filled(c, r * 0.22, color);
            for side in [-1.0_f32, 1.0] {
                for rad in [0.50_f32, 0.80] {
                    let mut pts = Vec::with_capacity(9);
                    for i in 0..=8 {
                        let a = -0.82 + (i as f32 / 8.0) * 1.64;
                        pts.push(Pos2::new(
                            c.x + side * a.cos() * r * rad,
                            c.y + a.sin() * r * rad,
                        ));
                    }
                    p.add(egui::Shape::line(pts, Stroke::new(sw * 0.9, color)));
                }
            }
        }
        UiIcon::Clip => {
            let box_r = Rect::from_center_size(c, Vec2::new(size * 0.84, size * 0.68));
            p.rect_stroke(box_r, CornerRadius::same(3), st, StrokeKind::Middle);
            p.line_segment(
                [
                    Pos2::new(box_r.left(), box_r.top() + r * 0.34),
                    Pos2::new(box_r.right(), box_r.top() + r * 0.34),
                ],
                st,
            );
            for i in 0..3 {
                let x = box_r.left() + r * (0.28 + i as f32 * 0.48);
                p.line_segment(
                    [
                        Pos2::new(x, box_r.top() + r * 0.34),
                        Pos2::new(x + r * 0.22, box_r.top()),
                    ],
                    Stroke::new(sw * 0.9, color),
                );
            }
        }
        UiIcon::Leave => {
            let frame = Rect::from_min_max(
                Pos2::new(c.x - r * 0.78, c.y - r * 0.68),
                Pos2::new(c.x - r * 0.08, c.y + r * 0.68),
            );
            p.line_segment([frame.left_top(), frame.right_top()], st);
            p.line_segment([frame.left_top(), frame.left_bottom()], st);
            p.line_segment([frame.left_bottom(), frame.right_bottom()], st);
            p.line_segment(
                [Pos2::new(c.x - r * 0.24, c.y), Pos2::new(c.x + r * 0.74, c.y)],
                st,
            );
            p.line_segment(
                [
                    Pos2::new(c.x + r * 0.36, c.y - r * 0.36),
                    Pos2::new(c.x + r * 0.74, c.y),
                ],
                st,
            );
            p.line_segment(
                [
                    Pos2::new(c.x + r * 0.36, c.y + r * 0.36),
                    Pos2::new(c.x + r * 0.74, c.y),
                ],
                st,
            );
        }
        UiIcon::Plus => {
            p.line_segment(
                [Pos2::new(c.x - r * 0.62, c.y), Pos2::new(c.x + r * 0.62, c.y)],
                st,
            );
            p.line_segment(
                [Pos2::new(c.x, c.y - r * 0.62), Pos2::new(c.x, c.y + r * 0.62)],
                st,
            );
        }
        UiIcon::Search => {
            let cc = c - Vec2::new(r * 0.14, r * 0.14);
            p.circle_stroke(cc, r * 0.48, st);
            p.line_segment(
                [
                    cc + Vec2::new(r * 0.34, r * 0.34),
                    c + Vec2::new(r * 0.72, r * 0.72),
                ],
                st,
            );
        }
        UiIcon::Lock => {
            let body = Rect::from_center_size(
                c + Vec2::new(0.0, r * 0.22),
                Vec2::new(r * 1.12, r * 0.86),
            );
            p.rect_filled(body, CornerRadius::same(3), color);
            let mut shackle = Vec::with_capacity(11);
            for i in 0..=10 {
                let a = std::f32::consts::PI + (i as f32 / 10.0) * std::f32::consts::PI;
                shackle.push(Pos2::new(
                    c.x + a.cos() * r * 0.34,
                    body.top() + a.sin() * r * 0.42,
                ));
            }
            p.add(egui::Shape::line(shackle, st));
        }
    }
}

/// Rounded clickable vector icon button with optional left active indicator bar.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: UiIcon,
    size: Vec2,
    fill: Color32,
    fg: Color32,
    stroke: Stroke,
    active_bar: Option<Color32>,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    let eff_fill = if resp.hovered() && fill == Color32::TRANSPARENT {
        Color32::from_white_alpha(18)
    } else if resp.hovered() {
        fill.gamma_multiply(1.12)
    } else {
        fill
    };
    p.rect(
        rect,
        CornerRadius::same(10),
        eff_fill,
        stroke,
        StrokeKind::Inside,
    );
    if let Some(bar_col) = active_bar {
        let bar = Rect::from_center_size(
            Pos2::new(rect.left() + 2.0, rect.center().y),
            Vec2::new(3.5, (size.y * 0.52).max(12.0)),
        );
        p.rect_filled(bar, CornerRadius::same(255), bar_col);
    }
    let icon_sz = (size.x.min(size.y) * 0.46).clamp(13.0, 22.0);
    paint_icon(p, rect.center(), icon_sz, icon, fg);
    resp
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

/// Big flashy pulsing warning banner used when P2P peer features are disabled,
/// missing on a friend's client, or falling back to emergency VPS relay.
pub fn draw_flashy_warning_banner(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    title: &str,
    body: &str,
    pal: &KillaPalette,
    action_label: Option<&str>,
) -> bool {
    let t = ctx.input(|i| i.time) as f32;
    let pulse = 0.5 + 0.5 * (t * 5.8).sin();
    ctx.request_repaint_after(std::time::Duration::from_millis(60));

    let border_col = Color32::from_rgb(
        (225.0 + 28.0 * pulse) as u8,
        (36.0 + 132.0 * pulse) as u8,
        36,
    );
    let bg_col = if pal.is_light {
        Color32::from_rgb(255, (238.0 + 8.0 * pulse) as u8, 232)
    } else {
        Color32::from_rgb((42.0 + 18.0 * pulse) as u8, 16, 18)
    };
    let title_col = if pal.is_light {
        Color32::from_rgb(168, 28, 24)
    } else {
        Color32::from_rgb(255, 224, 102)
    };
    let body_col = if pal.is_light {
        Color32::from_rgb(66, 26, 26)
    } else {
        Color32::from_rgb(245, 236, 236)
    };
    let mut clicked = false;

    egui::Frame::new()
        .fill(bg_col)
        .stroke(Stroke::new(1.5, border_col))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 11))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (icon_rect, _) =
                    ui.allocate_exact_size(Vec2::new(34.0, 34.0), Sense::hover());
                let ip = ui.painter();
                ip.circle_filled(icon_rect.center(), 16.0, border_col);
                ip.text(
                    icon_rect.center(),
                    Align2::CENTER_CENTER,
                    "!",
                    FontId::proportional(20.0),
                    Color32::from_rgb(18, 10, 10),
                );
                ui.add_space(6.0);
                let reserved_right = if action_label.is_some() { 166.0 } else { 8.0 };
                let text_max_w = (ui.available_width() - reserved_right).max(160.0);
                ui.vertical(|ui| {
                    ui.set_max_width(text_max_w);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(title)
                                .size(13.5)
                                .strong()
                                .color(title_col),
                        )
                        .wrap(),
                    );
                    ui.add(
                        egui::Label::new(egui::RichText::new(body).size(11.5).color(body_col))
                            .wrap(),
                    );
                });
                if let Some(lbl) = action_label {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let btn = egui::Button::new(
                            egui::RichText::new(lbl)
                                .size(12.0)
                                .strong()
                                .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                        )
                        .fill(pal.accent)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(146.0, 32.0));
                        if ui.add(btn).clicked() {
                            clicked = true;
                        }
                    });
                }
            });
        });

    clicked
}

/// Compact modern 200 GB monthly VPS egress quota card with hover breakdown.
pub fn draw_quota_bar(
    ui: &mut egui::Ui,
    stats: &killa_protocol::ServerStats,
    pal: &KillaPalette,
) {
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
        "month"
    } else {
        &stats.month_key
    };

    let resp = egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(
            1.0,
            if pct >= 85.0 { pal.crimson } else { pal.border },
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("VPS QUOTA")
                        .size(9.5)
                        .strong()
                        .color(pal.text_dim),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("{pct:.2}%"))
                            .monospace()
                            .size(9.5)
                            .strong()
                            .color(bar_col),
                    );
                });
            });
            ui.add_space(4.0);
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, CornerRadius::same(255), pal.bg);
            let mut fill = rect;
            fill.set_width((rect.width() * frac).max(if used > 0 { 3.0 } else { 0.0 }));
            ui.painter()
                .rect_filled(fill, CornerRadius::same(255), bar_col);
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!(
                    "{} / {:.0} GB · {month_lbl}",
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

/// Sleek modern update banner shown whenever a newer GitHub Release is available,
/// actively downloading, or fails to check.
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
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        pill_badge(ui, "UPDATE", pal.accent_soft, pal.accent);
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
                                egui::RichText::new("Release Notes")
                                    .size(11.0)
                                    .color(pal.accent),
                                &rel.html_url,
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("Download & Restart")
                                            .strong()
                                            .size(11.5)
                                            .color(if pal.is_light {
                                                Color32::WHITE
                                            } else {
                                                pal.bg
                                            }),
                                    )
                                    .fill(pal.accent)
                                    .corner_radius(CornerRadius::same(8)),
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
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(label_txt)
                                .size(12.0)
                                .strong()
                                .color(pal.accent),
                        );
                        ui.add(
                            egui::ProgressBar::new(frac)
                                .fill(pal.accent)
                                .corner_radius(CornerRadius::same(255)),
                        );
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
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        pill_badge(ui, "UPDATE ERR", pal.crimson_soft, pal.crimson);
                        let msg_w = (ui.available_width() - 180.0).max(120.0);
                        ui.allocate_ui(Vec2::new(msg_w, 0.0), |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(err).size(11.5).color(pal.text),
                                )
                                .wrap(),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✕").on_hover_text("Dismiss").clicked() {
                                updater.clear_error();
                            }
                            ui.hyperlink_to(
                                egui::RichText::new("GitHub").size(11.0).color(pal.accent),
                                &releases_url,
                            );
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("Retry")
                                            .strong()
                                            .size(11.0)
                                            .color(Color32::WHITE),
                                    )
                                    .fill(pal.crimson)
                                    .corner_radius(CornerRadius::same(8)),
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
