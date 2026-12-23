use base64::Engine;
use egui::{
    Align2, Color32, ColorImage, CornerRadius, FontId, Margin, Painter, Pos2, Rect, Sense, Shadow,
    Stroke, StrokeKind, TextureHandle, TextureId, TextureOptions, Vec2, Visuals,
};
use killa_protocol::{AvatarCosmetic, PresenceStatus, ThemePreset, MAX_AVATAR_B64_LEN};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiDensity {
    Compact,
    #[default]
    Comfortable,
    Spacious,
}

impl UiDensity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Comfortable => "Comfortable",
            Self::Spacious => "Spacious",
        }
    }
}

/// Persisted user UI customization settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiCustomization {
    pub custom_accent_override: bool,
    pub custom_accent_rgb: [u8; 3],
    pub custom_bg_rgb: [u8; 3],
    pub custom_panel_rgb: [u8; 3],
    pub custom_crimson_rgb: [u8; 3],
    pub corner_radius: u8,
    pub density: UiDensity,
    pub ambient_glow: bool,
    pub sidebar_width: f32,
    pub avatar_rgb: [u8; 3],
}

impl Default for UiCustomization {
    fn default() -> Self {
        Self {
            custom_accent_override: false,
            custom_accent_rgb: [163, 230, 0],
            custom_bg_rgb: [10, 12, 16],
            custom_panel_rgb: [18, 22, 30],
            custom_crimson_rgb: [239, 35, 60],
            corner_radius: 12,
            density: UiDensity::Comfortable,
            ambient_glow: true,
            sidebar_width: 252.0,
            avatar_rgb: [163, 230, 0],
        }
    }
}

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
    pub corner_radius: u8,
}

fn shift_rgb(rgb: [u8; 3], delta: i16) -> Color32 {
    Color32::from_rgb(
        (rgb[0] as i16 + delta).clamp(0, 255) as u8,
        (rgb[1] as i16 + delta).clamp(0, 255) as u8,
        (rgb[2] as i16 + delta).clamp(0, 255) as u8,
    )
}

impl KillaPalette {
    pub fn for_preset_with_custom(preset: ThemePreset, custom: &UiCustomization) -> Self {
        let mut pal = match preset {
            ThemePreset::KillaKiwiDark => Self {
                bg: Color32::from_rgb(10, 12, 13),
                rail: Color32::from_rgb(14, 17, 19),
                panel: Color32::from_rgb(18, 22, 25),
                card: Color32::from_rgb(24, 29, 33),
                card_hover: Color32::from_rgb(33, 40, 46),
                border: Color32::from_rgb(38, 46, 53),
                border_strong: Color32::from_rgb(54, 66, 76),
                text: Color32::from_rgb(243, 245, 247),
                text_dim: Color32::from_rgb(142, 154, 164),
                crimson: Color32::from_rgb(239, 35, 60),
                crimson_soft: Color32::from_rgba_unmultiplied(239, 35, 60, 36),
                accent: Color32::from_rgb(163, 230, 0),
                accent_dim: Color32::from_rgb(61, 87, 8),
                accent_soft: Color32::from_rgba_unmultiplied(163, 230, 0, 32),
                warn: Color32::from_rgb(255, 183, 3),
                warn_soft: Color32::from_rgba_unmultiplied(255, 183, 3, 34),
                shadow_col: Color32::from_black_alpha(110),
                is_light: false,
                corner_radius: custom.corner_radius,
            },
            ThemePreset::KillaDryLight => Self {
                bg: Color32::from_rgb(245, 246, 244),
                rail: Color32::from_rgb(232, 234, 230),
                panel: Color32::from_rgb(239, 241, 237),
                card: Color32::from_rgb(255, 255, 255),
                card_hover: Color32::from_rgb(242, 244, 240),
                border: Color32::from_rgb(220, 224, 218),
                border_strong: Color32::from_rgb(191, 198, 188),
                text: Color32::from_rgb(20, 24, 22),
                text_dim: Color32::from_rgb(95, 107, 100),
                crimson: Color32::from_rgb(220, 38, 38),
                crimson_soft: Color32::from_rgba_unmultiplied(220, 38, 38, 26),
                accent: Color32::from_rgb(104, 176, 0),
                accent_dim: Color32::from_rgb(228, 244, 204),
                accent_soft: Color32::from_rgba_unmultiplied(111, 184, 0, 28),
                warn: Color32::from_rgb(217, 119, 6),
                warn_soft: Color32::from_rgba_unmultiplied(217, 119, 6, 28),
                shadow_col: Color32::from_black_alpha(26),
                is_light: true,
                corner_radius: custom.corner_radius,
            },
            ThemePreset::KillaEnergy => Self {
                bg: Color32::from_rgb(13, 9, 11),
                rail: Color32::from_rgb(18, 12, 15),
                panel: Color32::from_rgb(23, 16, 19),
                card: Color32::from_rgb(33, 22, 27),
                card_hover: Color32::from_rgb(44, 30, 36),
                border: Color32::from_rgb(56, 36, 44),
                border_strong: Color32::from_rgb(82, 51, 63),
                text: Color32::from_rgb(250, 244, 245),
                text_dim: Color32::from_rgb(172, 146, 154),
                crimson: Color32::from_rgb(244, 43, 61),
                crimson_soft: Color32::from_rgba_unmultiplied(244, 43, 61, 38),
                accent: Color32::from_rgb(255, 184, 0),
                accent_dim: Color32::from_rgb(89, 62, 6),
                accent_soft: Color32::from_rgba_unmultiplied(255, 184, 0, 34),
                warn: Color32::from_rgb(163, 230, 0),
                warn_soft: Color32::from_rgba_unmultiplied(163, 230, 0, 32),
                shadow_col: Color32::from_black_alpha(120),
                is_light: false,
                corner_radius: custom.corner_radius,
            },
            ThemePreset::MidnightCyan => Self {
                bg: Color32::from_rgb(8, 11, 20),
                rail: Color32::from_rgb(11, 15, 28),
                panel: Color32::from_rgb(15, 21, 36),
                card: Color32::from_rgb(21, 29, 48),
                card_hover: Color32::from_rgb(29, 40, 66),
                border: Color32::from_rgb(36, 49, 78),
                border_strong: Color32::from_rgb(56, 76, 118),
                text: Color32::from_rgb(238, 244, 255),
                text_dim: Color32::from_rgb(138, 156, 192),
                crimson: Color32::from_rgb(244, 63, 94),
                crimson_soft: Color32::from_rgba_unmultiplied(244, 63, 94, 34),
                accent: Color32::from_rgb(34, 211, 238),
                accent_dim: Color32::from_rgb(14, 92, 110),
                accent_soft: Color32::from_rgba_unmultiplied(34, 211, 238, 32),
                warn: Color32::from_rgb(251, 191, 36),
                warn_soft: Color32::from_rgba_unmultiplied(251, 191, 36, 32),
                shadow_col: Color32::from_black_alpha(125),
                is_light: false,
                corner_radius: custom.corner_radius,
            },
            ThemePreset::CyberCrimson => Self {
                bg: Color32::from_rgb(9, 8, 12),
                rail: Color32::from_rgb(14, 11, 18),
                panel: Color32::from_rgb(19, 15, 25),
                card: Color32::from_rgb(27, 20, 34),
                card_hover: Color32::from_rgb(38, 28, 48),
                border: Color32::from_rgb(54, 36, 66),
                border_strong: Color32::from_rgb(84, 52, 100),
                text: Color32::from_rgb(250, 242, 248),
                text_dim: Color32::from_rgb(172, 146, 178),
                crimson: Color32::from_rgb(255, 42, 109),
                crimson_soft: Color32::from_rgba_unmultiplied(255, 42, 109, 38),
                accent: Color32::from_rgb(236, 72, 153),
                accent_dim: Color32::from_rgb(112, 26, 72),
                accent_soft: Color32::from_rgba_unmultiplied(236, 72, 153, 34),
                warn: Color32::from_rgb(250, 204, 21),
                warn_soft: Color32::from_rgba_unmultiplied(250, 204, 21, 32),
                shadow_col: Color32::from_black_alpha(130),
                is_light: false,
                corner_radius: custom.corner_radius,
            },
            ThemePreset::NordicFrost => Self {
                bg: Color32::from_rgb(20, 24, 32),
                rail: Color32::from_rgb(25, 30, 40),
                panel: Color32::from_rgb(30, 36, 48),
                card: Color32::from_rgb(38, 46, 60),
                card_hover: Color32::from_rgb(47, 57, 74),
                border: Color32::from_rgb(58, 69, 88),
                border_strong: Color32::from_rgb(78, 92, 118),
                text: Color32::from_rgb(236, 239, 244),
                text_dim: Color32::from_rgb(156, 168, 188),
                crimson: Color32::from_rgb(191, 97, 106),
                crimson_soft: Color32::from_rgba_unmultiplied(191, 97, 106, 38),
                accent: Color32::from_rgb(136, 192, 208),
                accent_dim: Color32::from_rgb(58, 96, 110),
                accent_soft: Color32::from_rgba_unmultiplied(136, 192, 208, 34),
                warn: Color32::from_rgb(235, 203, 139),
                warn_soft: Color32::from_rgba_unmultiplied(235, 203, 139, 32),
                shadow_col: Color32::from_black_alpha(100),
                is_light: false,
                corner_radius: custom.corner_radius,
            },
            ThemePreset::VaporMint => Self {
                bg: Color32::from_rgb(12, 14, 18),
                rail: Color32::from_rgb(16, 19, 26),
                panel: Color32::from_rgb(21, 25, 34),
                card: Color32::from_rgb(28, 33, 45),
                card_hover: Color32::from_rgb(37, 44, 60),
                border: Color32::from_rgb(46, 56, 74),
                border_strong: Color32::from_rgb(66, 80, 106),
                text: Color32::from_rgb(240, 250, 246),
                text_dim: Color32::from_rgb(144, 168, 164),
                crimson: Color32::from_rgb(251, 113, 133),
                crimson_soft: Color32::from_rgba_unmultiplied(251, 113, 133, 36),
                accent: Color32::from_rgb(52, 211, 153),
                accent_dim: Color32::from_rgb(20, 96, 70),
                accent_soft: Color32::from_rgba_unmultiplied(52, 211, 153, 34),
                warn: Color32::from_rgb(192, 132, 252),
                warn_soft: Color32::from_rgba_unmultiplied(192, 132, 252, 34),
                shadow_col: Color32::from_black_alpha(115),
                is_light: false,
                corner_radius: custom.corner_radius,
            },
            ThemePreset::Custom => {
                let bg_rgb = custom.custom_bg_rgb;
                let pn_rgb = custom.custom_panel_rgb;
                let ac = custom.custom_accent_rgb;
                let cr = custom.custom_crimson_rgb;
                let luma = (bg_rgb[0] as u32 * 299 + bg_rgb[1] as u32 * 587 + bg_rgb[2] as u32 * 114) / 1000;
                let is_light = luma > 140;
                let step = if is_light { -10 } else { 10 };
                Self {
                    bg: Color32::from_rgb(bg_rgb[0], bg_rgb[1], bg_rgb[2]),
                    rail: shift_rgb(bg_rgb, step / 2),
                    panel: Color32::from_rgb(pn_rgb[0], pn_rgb[1], pn_rgb[2]),
                    card: shift_rgb(pn_rgb, step),
                    card_hover: shift_rgb(pn_rgb, step * 2),
                    border: shift_rgb(pn_rgb, step * 3),
                    border_strong: shift_rgb(pn_rgb, step * 4),
                    text: if is_light {
                        Color32::from_rgb(18, 22, 24)
                    } else {
                        Color32::from_rgb(243, 246, 248)
                    },
                    text_dim: if is_light {
                        Color32::from_rgb(92, 102, 108)
                    } else {
                        Color32::from_rgb(148, 160, 170)
                    },
                    crimson: Color32::from_rgb(cr[0], cr[1], cr[2]),
                    crimson_soft: Color32::from_rgba_unmultiplied(cr[0], cr[1], cr[2], 36),
                    accent: Color32::from_rgb(ac[0], ac[1], ac[2]),
                    accent_dim: Color32::from_rgb(ac[0] / 3, ac[1] / 3, ac[2] / 3),
                    accent_soft: Color32::from_rgba_unmultiplied(ac[0], ac[1], ac[2], 34),
                    warn: Color32::from_rgb(255, 183, 3),
                    warn_soft: Color32::from_rgba_unmultiplied(255, 183, 3, 34),
                    shadow_col: Color32::from_black_alpha(if is_light { 28 } else { 115 }),
                    is_light,
                    corner_radius: custom.corner_radius,
                }
            }
        };

        if custom.custom_accent_override && preset != ThemePreset::Custom {
            let ac = custom.custom_accent_rgb;
            pal.accent = Color32::from_rgb(ac[0], ac[1], ac[2]);
            pal.accent_soft = Color32::from_rgba_unmultiplied(ac[0], ac[1], ac[2], 34);
            pal.accent_dim = Color32::from_rgb(ac[0] / 3, ac[1] / 3, ac[2] / 3);
        }
        pal
    }

    pub fn apply_to_egui(&self, ctx: &egui::Context, density: UiDensity) {
        let mut vis = if self.is_light {
            Visuals::light()
        } else {
            Visuals::dark()
        };
        let cr_ctrl = (self.corner_radius.saturating_sub(3)).clamp(4, 14);
        vis.override_text_color = Some(self.text);
        vis.panel_fill = self.panel;
        vis.window_fill = self.card;
        vis.extreme_bg_color = self.bg;
        vis.faint_bg_color = self.card_hover;

        vis.widgets.noninteractive.bg_fill = self.panel;
        vis.widgets.noninteractive.weak_bg_fill = self.panel;
        vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        vis.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        vis.widgets.noninteractive.corner_radius = CornerRadius::same(cr_ctrl);

        vis.widgets.inactive.bg_fill = self.card;
        vis.widgets.inactive.weak_bg_fill = self.card;
        vis.widgets.inactive.bg_stroke = Stroke::new(1.0, self.border);
        vis.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text);
        vis.widgets.inactive.corner_radius = CornerRadius::same(cr_ctrl);

        vis.widgets.hovered.bg_fill = self.card_hover;
        vis.widgets.hovered.weak_bg_fill = self.card_hover;
        vis.widgets.hovered.bg_stroke = Stroke::new(1.0, self.border_strong);
        vis.widgets.hovered.fg_stroke = Stroke::new(1.0, self.text);
        vis.widgets.hovered.corner_radius = CornerRadius::same(cr_ctrl);

        vis.widgets.active.bg_fill = self.accent_soft;
        vis.widgets.active.weak_bg_fill = self.accent_soft;
        vis.widgets.active.bg_stroke = Stroke::new(1.2, self.accent);
        vis.widgets.active.fg_stroke = Stroke::new(1.0, self.text);
        vis.widgets.active.corner_radius = CornerRadius::same(cr_ctrl);

        vis.selection.bg_fill = self.accent;
        vis.selection.stroke = Stroke::new(1.2, self.accent);
        vis.slider_trailing_fill = true;

        vis.window_corner_radius = CornerRadius::same(self.corner_radius.clamp(6, 18));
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
        vis.menu_corner_radius = CornerRadius::same(cr_ctrl);

        let (item_sp, btn_pad, row_h) = match density {
            UiDensity::Compact => (Vec2::new(6.0, 4.0), Vec2::new(8.0, 4.0), 22.0),
            UiDensity::Comfortable => (Vec2::new(8.0, 6.0), Vec2::new(10.0, 6.0), 26.0),
            UiDensity::Spacious => (Vec2::new(10.0, 8.0), Vec2::new(12.0, 8.0), 30.0),
        };

        ctx.all_styles_mut(|style| {
            style.visuals = vis.clone();
            style.spacing.item_spacing = item_sp;
            style.spacing.button_padding = btn_pad;
            style.spacing.interact_size.y = row_h;
            style.spacing.slider_width = 210.0;
            style.spacing.combo_width = 240.0;
            style.spacing.scroll = egui::style::ScrollStyle::floating();
        });
    }
}

pub fn presence_color(status: PresenceStatus) -> Color32 {
    match status {
        PresenceStatus::Online => Color32::from_rgb(35, 197, 94),
        PresenceStatus::Away => Color32::from_rgb(245, 158, 11),
        PresenceStatus::DoNotDisturb => Color32::from_rgb(239, 35, 60),
        PresenceStatus::Offline => Color32::from_rgb(112, 124, 136),
    }
}

/// Draw a Discord-style presence status dot with background cutout ring.
pub fn draw_presence_dot(
    p: &Painter,
    center: Pos2,
    r: f32,
    status: PresenceStatus,
    cutout_bg: Color32,
) {
    p.circle_filled(center, r + 1.8, cutout_bg);
    let col = presence_color(status);
    p.circle_filled(center, r, col);
    match status {
        PresenceStatus::DoNotDisturb => {
            p.line_segment(
                [
                    Pos2::new(center.x - r * 0.55, center.y),
                    Pos2::new(center.x + r * 0.55, center.y),
                ],
                Stroke::new((r * 0.36).max(1.2), Color32::WHITE),
            );
        }
        PresenceStatus::Offline => {
            p.circle_filled(center, r * 0.48, cutout_bg);
        }
        PresenceStatus::Away => {
            p.circle_filled(
                center - Vec2::new(r * 0.28, r * 0.26),
                r * 0.44,
                cutout_bg,
            );
        }
        PresenceStatus::Online => {}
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
        ThemePreset::MidnightCyan => "Midnight Cyan",
        ThemePreset::CyberCrimson => "Cyber Crimson",
        ThemePreset::NordicFrost => "Nordic Frost",
        ThemePreset::VaporMint => "Vapor Mint",
        ThemePreset::Custom => "Custom Theme",
    }
}

pub fn preset_short_label(p: ThemePreset) -> &'static str {
    match p {
        ThemePreset::KillaKiwiDark => "Kiwi Dark",
        ThemePreset::KillaDryLight => "Dry Light",
        ThemePreset::KillaEnergy => "Energy",
        ThemePreset::MidnightCyan => "Midnight",
        ThemePreset::CyberCrimson => "Crimson",
        ThemePreset::NordicFrost => "Nordic",
        ThemePreset::VaporMint => "Vapor Mint",
        ThemePreset::Custom => "Custom",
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
        ThemePreset::MidnightCyan => ("MIDNIGHT", "CYAN"),
        ThemePreset::CyberCrimson => ("CYBER", "CRIMSON"),
        ThemePreset::NordicFrost => ("NORDIC", "FROST"),
        ThemePreset::VaporMint => ("VAPOR", "MINT"),
        ThemePreset::Custom => ("CUSTOM", "STUDIO"),
        ThemePreset::KillaDryLight | ThemePreset::KillaKiwiDark => ("DRY", "KIWI"),
    };
    let badge_font = FontId::proportional(if compact { 8.5 } else { 10.5 });
    let sub_font = FontId::proportional(if compact { 10.5 } else { 13.0 });
    let badge_w = ((badge_txt.len() as f32) * if compact { 6.2 } else { 7.6 }
        + if compact { 12.0 } else { 18.0 })
    .max(if compact { 36.0 } else { 48.0 });
    let badge_h = if compact { 13.0 } else { 18.0 };
    let sub_est_w = (sub_txt.len() as f32) * if compact { 6.8 } else { 8.4 };
    let gap = if compact { 5.0 } else { 8.0 };
    let total_w = badge_w + gap + sub_est_w;
    let start_x = rect.center().x - total_w * 0.5;
    let badge_rect = Rect::from_center_size(
        Pos2::new(start_x + badge_w * 0.5, sub_y),
        Vec2::new(badge_w, badge_h),
    );
    p.rect_filled(badge_rect, CornerRadius::same(255), pal.crimson);
    p.text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        badge_txt,
        badge_font,
        Color32::WHITE,
    );
    p.text(
        Pos2::new(badge_rect.right() + gap, sub_y),
        Align2::LEFT_CENTER,
        sub_txt,
        sub_font,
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

/// Compute exact pixel crop square `(x0, y0, crop_side)` inside a source image of size `(src_w, src_h)`
/// for a given `zoom` (`1.0..=4.0`) and source-pixel pan offset `(offset_x, offset_y)`.
/// Dragging the image right/down increases `offset_x`/`offset_y`, shifting the crop window left/up.
pub fn compute_crop_square(
    src_w: u32,
    src_h: u32,
    zoom: f32,
    offset_x: f32,
    offset_y: f32,
) -> (f32, f32, f32, f32, f32) {
    let sw = (src_w.max(1)) as f32;
    let sh = (src_h.max(1)) as f32;
    let base_side = sw.min(sh);
    let z = zoom.clamp(1.0, 4.0);
    let crop_side = (base_side / z).clamp(16.0_f32.min(base_side), base_side);
    let max_dx = ((sw - crop_side) * 0.5).max(0.0);
    let max_dy = ((sh - crop_side) * 0.5).max(0.0);
    let clamped_ox = offset_x.clamp(-max_dx, max_dx);
    let clamped_oy = offset_y.clamp(-max_dy, max_dy);
    let cx = sw * 0.5 - clamped_ox;
    let cy = sh * 0.5 - clamped_oy;
    let x0 = (cx - crop_side * 0.5).clamp(0.0, (sw - crop_side).max(0.0));
    let y0 = (cy - crop_side * 0.5).clamp(0.0, (sh - crop_side).max(0.0));
    (x0, y0, crop_side, clamped_ox, clamped_oy)
}

/// Crop `img` using exact `(zoom, offset_x, offset_y)`, Lanczos3-resize to 128×128, and JPEG-encode to base64.
pub fn encode_cropped_image_to_avatar_b64(
    img: &image::DynamicImage,
    zoom: f32,
    offset_x: f32,
    offset_y: f32,
) -> anyhow::Result<String> {
    let (w, h) = (img.width().max(1), img.height().max(1));
    let (x0, y0, crop_side, _, _) = compute_crop_square(w, h, zoom, offset_x, offset_y);
    let side = (crop_side.round() as u32).clamp(1, w.min(h));
    let xi = (x0.round() as u32).min(w.saturating_sub(side));
    let yi = (y0.round() as u32).min(h.saturating_sub(side));
    let cropped = img.crop_imm(xi, yi, side, side);
    let resized = cropped.resize_exact(128, 128, image::imageops::FilterType::Lanczos3);
    let rgb = resized.to_rgb8();

    for quality in [84u8, 72, 58] {
        let mut buf = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
        enc.encode(rgb.as_raw(), 128, 128, image::ExtendedColorType::Rgb8)?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
        if b64.len() <= MAX_AVATAR_B64_LEN {
            return Ok(b64);
        }
    }
    anyhow::bail!("Image too large even after compression")
}

/// Resize, center-crop to 128×128, and JPEG-encode an image file into base64 suitable for avatars / server icons.
#[allow(dead_code)]
pub fn encode_image_file_to_avatar_b64(path: &std::path::Path) -> anyhow::Result<String> {
    let img = image::open(path)?;
    encode_cropped_image_to_avatar_b64(&img, 1.0, 0.0, 0.0)
}

/// Return a cached 256×256 translucent dark vignette texture with an anti-aliased transparent cutout
/// (circle for user avatars, rounded-square for server icons) for WYSIWYG crop framing.
pub fn resolve_crop_vignette_mask(ctx: &egui::Context, rounded_square: bool) -> TextureId {
    let id = egui::Id::unique(if rounded_square {
        "killa_crop_mask_squircle"
    } else {
        "killa_crop_mask_circle"
    });
    if let Some(existing) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return existing.id();
    }

    let sz = 256usize;
    let half = sz as f32 * 0.5;
    let mut rgba = vec![0u8; sz * sz * 4];
    for py in 0..sz {
        for px in 0..sz {
            let dx = (px as f32 + 0.5) - half;
            let dy = (py as f32 + 0.5) - half;
            let dist = if rounded_square {
                let r = 52.0f32;
                let inset = half - 6.0 - r;
                let qx = dx.abs() - inset;
                let qy = dy.abs() - inset;
                (qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0)) - r
            } else {
                dx.hypot(dy) - (half - 6.0)
            };
            // Outside the shape => dark vignette (alpha ~172), inside => fully transparent (0).
            let outside = (dist * 0.7 + 0.5).clamp(0.0, 1.0);
            let idx = (py * sz + px) * 4;
            rgba[idx] = 8;
            rgba[idx + 1] = 10;
            rgba[idx + 2] = 14;
            rgba[idx + 3] = (outside * 172.0).round() as u8;
        }
    }
    let img = ColorImage::from_rgba_unmultiplied([sz, sz], &rgba);
    let tex = ctx.load_texture(
        if rounded_square {
            "killa_crop_vignette_sq"
        } else {
            "killa_crop_vignette_ci"
        },
        img,
        TextureOptions::LINEAR,
    );
    let tex_id = tex.id();
    ctx.data_mut(|d| d.insert_temp(id, tex));
    tex_id
}

fn hash_avatar_key(b64: &str, rounded_square: bool) -> u64 {
    let mut h: u64 = if rounded_square {
        0xcbf2_9ce4_8422_2325
    } else {
        0x8422_2325_cbf2_9ce4
    };
    for &b in b64.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Decode and GPU-cache a base64 avatar/icon image with smooth anti-aliased circular or rounded-square alpha masking.
pub fn resolve_cached_image_tex(
    ctx: &egui::Context,
    b64: &str,
    rounded_square: bool,
) -> Option<TextureId> {
    let trimmed = b64.trim();
    if trimmed.is_empty() {
        return None;
    }
    let key = hash_avatar_key(trimmed, rounded_square);
    let cache_id = egui::Id::unique("killa_avatar_tex_cache");
    let cache: Arc<parking_lot::Mutex<HashMap<u64, Option<TextureHandle>>>> =
        ctx.data_mut(|d| {
            d.get_temp_mut_or_insert_with(cache_id, || {
                Arc::new(parking_lot::Mutex::new(HashMap::new()))
            })
            .clone()
        });

    if let Some(entry) = cache.lock().get(&key) {
        return entry.as_ref().map(|t| t.id());
    }

    let raw = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed))
        .ok();
    let tex_opt = raw.and_then(|bytes| {
        let dyn_img = image::load_from_memory(&bytes).ok()?;
        let (w, h) = (dyn_img.width(), dyn_img.height());
        let side = w.min(h).max(1);
        let cropped = dyn_img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
        let mut rgba = cropped
            .resize_exact(128, 128, image::imageops::FilterType::Lanczos3)
            .to_rgba8();

        // Smooth anti-aliased alpha mask (circle for user avatars, squircle for server icons).
        let half = 64.0f32;
        for py in 0..128u32 {
            for px in 0..128u32 {
                let dx = (px as f32 + 0.5) - half;
                let dy = (py as f32 + 0.5) - half;
                let dist = if rounded_square {
                    let r = 28.0f32;
                    let qx = dx.abs() - (half - 1.0 - r);
                    let qy = dy.abs() - (half - 1.0 - r);
                    (qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0)) - r
                } else {
                    dx.hypot(dy) - (half - 1.0)
                };
                let mask = (0.75 - dist * 0.65).clamp(0.0, 1.0);
                let pixel = rgba.get_pixel_mut(px, py);
                pixel[3] = ((pixel[3] as f32) * mask).round() as u8;
            }
        }
        let color_img = ColorImage::from_rgba_unmultiplied([128, 128], rgba.as_raw());
        Some(ctx.load_texture(
            format!("killa_av_{key:x}"),
            color_img,
            TextureOptions::LINEAR,
        ))
    });

    let id = tex_opt.as_ref().map(|t| t.id());
    let mut guard = cache.lock();
    if guard.len() > 256 {
        guard.clear();
    }
    guard.insert(key, tex_opt);
    id
}

/// Paint a selectable cosmetic frame / decoration around a user avatar icon.
pub fn draw_avatar_cosmetic(
    p: &Painter,
    center: Pos2,
    radius: f32,
    cosmetic: AvatarCosmetic,
    time_s: f64,
) {
    if cosmetic == AvatarCosmetic::None {
        return;
    }
    let t = time_s as f32;
    let stroke_w = (radius * 0.14).clamp(1.5, 3.6);
    let ring_r = radius + stroke_w * 0.55;

    match cosmetic {
        AvatarCosmetic::None => {}
        AvatarCosmetic::KiwiHalo => {
            let kiwi = Color32::from_rgb(163, 230, 0);
            p.circle_stroke(center, ring_r + 1.8, Stroke::new(stroke_w * 0.9, kiwi.gamma_multiply(0.28)));
            p.circle_stroke(center, ring_r, Stroke::new(stroke_w, kiwi));
            for i in 0..4 {
                let ang = t * 0.9 + (i as f32) * std::f32::consts::FRAC_PI_2;
                let dot = center + Vec2::new(ang.cos(), ang.sin()) * (ring_r + 1.2);
                p.circle_filled(dot, (radius * 0.11).clamp(1.6, 3.2), Color32::from_rgb(236, 255, 160));
            }
        }
        AvatarCosmetic::CrimsonFlame => {
            let crim = Color32::from_rgb(239, 35, 60);
            let orange = Color32::from_rgb(255, 122, 24);
            p.circle_stroke(center, ring_r + 2.0, Stroke::new(stroke_w * 1.1, crim.gamma_multiply(0.32)));
            p.circle_stroke(center, ring_r, Stroke::new(stroke_w, crim));
            for i in 0..5 {
                let phase = (t * 1.4 + i as f32 * 1.25).sin();
                let ang = -std::f32::consts::FRAC_PI_2 + (i as f32 - 2.0) * 0.42 + phase * 0.08;
                let ember = center + Vec2::new(ang.cos(), ang.sin()) * (ring_r + 1.5 + phase.abs() * 2.0);
                p.circle_filled(ember, (radius * 0.11).clamp(1.5, 3.4), if i % 2 == 0 { orange } else { crim });
            }
        }
        AvatarCosmetic::GoldCrown => {
            let gold = Color32::from_rgb(250, 204, 21);
            let gold_hi = Color32::from_rgb(254, 240, 138);
            p.circle_stroke(center, ring_r + 1.4, Stroke::new(stroke_w * 0.85, gold.gamma_multiply(0.32)));
            p.circle_stroke(center, ring_r, Stroke::new(stroke_w, gold));

            // 3-peak Royal Crown perched cleanly on top of the avatar!
            let cw = radius * 0.72;
            let ch = radius * 0.48;
            let base_y = center.y - radius * 0.78;
            let pts = vec![
                Pos2::new(center.x - cw * 0.62, base_y),
                Pos2::new(center.x - cw * 0.78, base_y - ch * 0.82),
                Pos2::new(center.x - cw * 0.28, base_y - ch * 0.36),
                Pos2::new(center.x, base_y - ch * 1.05),
                Pos2::new(center.x + cw * 0.28, base_y - ch * 0.36),
                Pos2::new(center.x + cw * 0.78, base_y - ch * 0.82),
                Pos2::new(center.x + cw * 0.62, base_y),
            ];
            p.add(egui::Shape::closed_line(
                pts.clone(),
                Stroke::new((radius * 0.12).clamp(1.4, 3.2), gold),
            ));
            // Solid triangular peaks + crimson center gem
            for tri in [
                vec![pts[0], pts[1], pts[2]],
                vec![pts[2], pts[3], pts[4]],
                vec![pts[4], pts[5], pts[6]],
                vec![pts[0], pts[2], pts[4], pts[6]],
            ] {
                p.add(egui::Shape::convex_polygon(tri, gold, Stroke::NONE));
            }
            p.line_segment(
                [Pos2::new(center.x - cw * 0.56, base_y - 0.5), Pos2::new(center.x + cw * 0.56, base_y - 0.5)],
                Stroke::new((radius * 0.10).clamp(1.2, 2.4), gold_hi),
            );
            p.circle_filled(
                Pos2::new(center.x, base_y - ch * 0.36),
                (radius * 0.10).clamp(1.4, 3.0),
                Color32::from_rgb(239, 35, 60),
            );
        }
        AvatarCosmetic::CyberNeon => {
            let cyan = Color32::from_rgb(34, 211, 238);
            let pink = Color32::from_rgb(236, 72, 153);
            let segs = 12usize;
            for (offset, col) in [(t * 1.1, cyan), (t * 1.1 + std::f32::consts::PI, pink)] {
                let mut arc = Vec::with_capacity(segs + 1);
                for s in 0..=segs {
                    let ang = offset + (s as f32 / segs as f32) * (std::f32::consts::PI * 0.82);
                    arc.push(center + Vec2::new(ang.cos(), ang.sin()) * ring_r);
                }
                p.add(egui::Shape::line(arc.clone(), Stroke::new(stroke_w * 1.5, col.gamma_multiply(0.28))));
                p.add(egui::Shape::line(arc, Stroke::new(stroke_w, col)));
            }
        }
        AvatarCosmetic::LightningArc => {
            let volt = Color32::from_rgb(255, 210, 20);
            let cyan = Color32::from_rgb(56, 189, 248);
            p.circle_stroke(center, ring_r + 1.5, Stroke::new(stroke_w * 0.9, cyan.gamma_multiply(0.32)));
            p.circle_stroke(center, ring_r, Stroke::new(stroke_w, volt));
            for side in [-1.0f32, 1.0] {
                let bx = center.x + side * (ring_r + 1.5);
                let by = center.y;
                let s = (radius * 0.32).clamp(3.6, 11.0);
                let pts = vec![
                    Pos2::new(bx + side * s * 0.1, by - s),
                    Pos2::new(bx - side * s * 0.35, by - s * 0.05),
                    Pos2::new(bx + side * s * 0.25, by + s * 0.05),
                    Pos2::new(bx - side * s * 0.15, by + s),
                ];
                p.add(egui::Shape::line(pts, Stroke::new((radius * 0.10).clamp(1.3, 2.8), volt)));
            }
        }
        AvatarCosmetic::FrostCrystal => {
            let ice = Color32::from_rgb(125, 211, 252);
            let bright = Color32::from_rgb(224, 242, 254);
            p.circle_stroke(center, ring_r + 1.6, Stroke::new(stroke_w * 0.9, ice.gamma_multiply(0.30)));
            p.circle_stroke(center, ring_r, Stroke::new(stroke_w, ice));
            let sp = (radius * 0.20).clamp(2.2, 6.5);
            for i in 0..4 {
                let ang = std::f32::consts::FRAC_PI_4 + (i as f32) * std::f32::consts::FRAC_PI_2;
                let c = center + Vec2::new(ang.cos(), ang.sin()) * (ring_r + 1.0);
                p.line_segment([c - Vec2::new(sp, 0.0), c + Vec2::new(sp, 0.0)], Stroke::new(1.3, bright));
                p.line_segment([c - Vec2::new(0.0, sp), c + Vec2::new(0.0, sp)], Stroke::new(1.3, bright));
            }
        }
        AvatarCosmetic::CatEars => {
            let outer = Color32::from_rgb(32, 38, 48);
            let rim = Color32::from_rgb(244, 114, 182);
            p.circle_stroke(center, ring_r, Stroke::new(stroke_w, rim));
            for side in [-1.0f32, 1.0] {
                let base_a = Pos2::new(center.x + side * radius * 0.26, center.y - radius * 0.86);
                let base_b = Pos2::new(center.x + side * radius * 0.84, center.y - radius * 0.44);
                let tip = Pos2::new(center.x + side * radius * 0.88, center.y - radius * 1.24);
                p.add(egui::Shape::convex_polygon(
                    vec![base_a, tip, base_b],
                    outer,
                    Stroke::new((radius * 0.09).clamp(1.2, 2.4), rim),
                ));
                let inner_a = base_a.lerp(tip, 0.26).lerp(base_b, 0.16);
                let inner_b = base_b.lerp(tip, 0.26).lerp(base_a, 0.16);
                let inner_t = tip.lerp(base_a.lerp(base_b, 0.5), 0.30);
                p.add(egui::Shape::convex_polygon(
                    vec![inner_a, inner_t, inner_b],
                    rim.gamma_multiply(0.85),
                    Stroke::NONE,
                ));
            }
        }
        AvatarCosmetic::DevilHorns => {
            let crim = Color32::from_rgb(239, 35, 60);
            let dark_red = Color32::from_rgb(138, 16, 36);
            p.circle_stroke(center, ring_r + 1.4, Stroke::new(stroke_w, crim.gamma_multiply(0.30)));
            p.circle_stroke(center, ring_r, Stroke::new(stroke_w, crim));
            for side in [-1.0f32, 1.0] {
                let b1 = Pos2::new(center.x + side * radius * 0.30, center.y - radius * 0.86);
                let b2 = Pos2::new(center.x + side * radius * 0.72, center.y - radius * 0.56);
                let mid = Pos2::new(center.x + side * radius * 0.94, center.y - radius * 1.04);
                let tip = Pos2::new(center.x + side * radius * 0.66, center.y - radius * 1.32);
                p.add(egui::Shape::convex_polygon(vec![b1, mid, b2], crim, Stroke::new(1.0, dark_red)));
                p.add(egui::Shape::convex_polygon(vec![b1.lerp(mid, 0.45), tip, mid], crim, Stroke::NONE));
            }
        }
        AvatarCosmetic::GalaxyOrbit => {
            let purple = Color32::from_rgb(168, 85, 247);
            let sky = Color32::from_rgb(56, 189, 248);
            p.circle_stroke(center, ring_r + 1.8, Stroke::new(stroke_w * 0.9, purple.gamma_multiply(0.34)));
            p.circle_stroke(center, ring_r, Stroke::new(stroke_w, purple));
            for i in 0..3 {
                let ang = t * 0.8 + (i as f32) * (std::f32::consts::TAU / 3.0);
                let pt = center + Vec2::new(ang.cos(), ang.sin()) * (ring_r + 1.4);
                p.circle_filled(pt, (radius * 0.13).clamp(1.8, 3.8), if i == 0 { sky } else { Color32::WHITE });
            }
        }
    }
}

/// Draw a server icon (either uploaded custom profile picture or initials fallback) into `rect`.
pub fn draw_server_icon_into(
    p: &Painter,
    ctx: &egui::Context,
    rect: Rect,
    icon_b64: Option<&str>,
    initials: &str,
    fill: Color32,
    text_col: Color32,
    corner_radius: u8,
) {
    if let Some(tex_id) = icon_b64.and_then(|b| resolve_cached_image_tex(ctx, b, true)) {
        p.image(
            tex_id,
            rect.shrink(1.0),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        p.rect_filled(rect, CornerRadius::same(corner_radius), fill);
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            initials,
            FontId::proportional((rect.height() * 0.34).clamp(10.0, 18.0)),
            text_col,
        );
    }
}

#[allow(dead_code)]
pub fn draw_avatar_circle(
    ui: &mut egui::Ui,
    name: &str,
    accent: [u8; 3],
    radius: f32,
    speaking: bool,
    pal: &KillaPalette,
) {
    draw_avatar_styled(
        ui,
        name,
        accent,
        None,
        AvatarCosmetic::None,
        radius,
        speaking,
        None,
        pal.panel,
        pal,
    );
}

#[allow(dead_code, clippy::too_many_arguments)]
pub fn draw_avatar_with_presence(
    ui: &mut egui::Ui,
    name: &str,
    accent: [u8; 3],
    radius: f32,
    speaking: bool,
    presence: Option<PresenceStatus>,
    cutout_bg: Color32,
    pal: &KillaPalette,
) {
    draw_avatar_styled(
        ui,
        name,
        accent,
        None,
        AvatarCosmetic::None,
        radius,
        speaking,
        presence,
        cutout_bg,
        pal,
    );
}

/// Full-featured avatar renderer supporting custom uploaded profile pictures, selectable icon cosmetics,
/// speaking pulse ring, and Discord-style presence dot.
#[allow(clippy::too_many_arguments)]
pub fn draw_avatar_styled(
    ui: &mut egui::Ui,
    name: &str,
    accent: [u8; 3],
    avatar_b64: Option<&str>,
    cosmetic: AvatarCosmetic,
    radius: f32,
    speaking: bool,
    presence: Option<PresenceStatus>,
    cutout_bg: Color32,
    pal: &KillaPalette,
) -> egui::Response {
    let extra = if cosmetic != AvatarCosmetic::None {
        (radius * 0.42).clamp(6.0, 14.0)
    } else {
        6.0
    };
    let size = Vec2::splat(radius * 2.0 + extra);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    let center = rect.center();
    let offline = presence == Some(PresenceStatus::Offline);

    if speaking {
        p.circle_stroke(
            center,
            radius + 3.4,
            Stroke::new(1.5, pal.accent.gamma_multiply(0.35)),
        );
        p.circle_stroke(center, radius + 2.0, Stroke::new(2.0, pal.accent));
    }

    let img_rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    if let Some(tex_id) = avatar_b64.and_then(|b| resolve_cached_image_tex(ui.ctx(), b, false)) {
        let tint = if offline {
            Color32::from_rgba_unmultiplied(180, 180, 180, 175)
        } else {
            Color32::WHITE
        };
        p.image(
            tex_id,
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            tint,
        );
        p.circle_stroke(center, radius, Stroke::new(1.0, Color32::from_white_alpha(30)));
    } else {
        let fill = if offline {
            Color32::from_rgb(accent[0] / 2, accent[1] / 2, accent[2] / 2)
        } else {
            Color32::from_rgb(accent[0], accent[1], accent[2])
        };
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

    if cosmetic != AvatarCosmetic::None {
        let time_s = ui.ctx().input(|i| i.time);
        draw_avatar_cosmetic(p, center, radius, cosmetic, time_s);
    }

    if let Some(st) = presence {
        let dot_r = (radius * 0.34).clamp(3.2, 5.2);
        let dot_c = center + Vec2::new(radius * 0.72, radius * 0.72);
        draw_presence_dot(p, dot_c, dot_r, st, cutout_bg);
    }
    resp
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
        .corner_radius(CornerRadius::same(pal.corner_radius.clamp(6, 18)))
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

/// Compact modern monthly VPS egress quota card with hover breakdown.
pub fn draw_quota_bar(
    ui: &mut egui::Ui,
    stats: &killa_protocol::ServerStats,
    pal: &KillaPalette,
) {
    let quota = if stats.month_quota_bytes > 0 {
        stats.month_quota_bytes
    } else {
        10240 * 1024 * 1024 * 1024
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
            if stats.ram_total_bytes > 0 {
                ui.add_space(3.0);
                let ram_pct = (stats.ram_used_bytes as f64 / stats.ram_total_bytes as f64) * 100.0;
                let cpu_col = if stats.cpu_usage_pct >= 85.0 || ram_pct >= 85.0 {
                    pal.crimson
                } else if stats.cpu_usage_pct >= 65.0 || ram_pct >= 68.0 {
                    pal.warn
                } else {
                    pal.accent
                };
                ui.label(
                    egui::RichText::new(format!(
                        "CPU {:.0}% · RAM {:.0}% · ↑{}k",
                        stats.cpu_usage_pct, ram_pct, stats.net_tx_kbps
                    ))
                    .monospace()
                    .size(9.5)
                    .color(cpu_col),
                );
            }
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
