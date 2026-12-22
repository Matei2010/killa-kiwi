use egui::{Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use killa_media::BuiltinSfx;
use killa_protocol::ClientMsg;

use crate::app::KillaApp;
use crate::net::NetCommand;
use crate::theme::{paint_icon, section_card, UiIcon};

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Killa Kiwi Soundboard")
                .size(20.0)
                .strong()
                .color(pal.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let upload_btn = egui::Button::new(
                RichText::new("+ Upload WAV")
                    .size(12.0)
                    .strong()
                    .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
            )
            .fill(pal.accent)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(120.0, 32.0));
            if ui.add(upload_btn).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("WAV Audio", &["wav"])
                    .pick_file()
                {
                    let name = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Custom Clip")
                        .to_string();
                    let id = format!("sfx_{}", uuid::Uuid::new_v4().simple());
                    if let Some(net) = &app.net {
                        let _ = net.cmd_tx.send(NetCommand::UploadSoundboard {
                            id,
                            name,
                            path,
                            duration_ms: 2000,
                        });
                        app.push_toast("Uploading soundboard clip to VPS...");
                    }
                }
            }
        });
    });
    ui.label(
        RichText::new("Trigger instant SFX for everyone in your voice channel, or upload custom WAV clips to your VPS.")
            .color(pal.text_dim)
            .size(12.0),
    );
    ui.add_space(12.0);

    section_card(ui, "BUILT-IN KILLA SFX", None, &pal, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
            for &(_sfx, id, label) in BuiltinSfx::all() {
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(178.0, 56.0), Sense::click());
                let p = ui.painter();
                let bg = if resp.hovered() {
                    pal.card_hover
                } else {
                    pal.panel
                };
                p.rect_filled(rect, CornerRadius::same(10), bg);
                p.rect_stroke(
                    rect,
                    CornerRadius::same(10),
                    Stroke::new(
                        1.0,
                        if resp.hovered() {
                            pal.accent
                        } else {
                            pal.border
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                let accent_bar = Rect::from_min_size(
                    Pos2::new(rect.left(), rect.top() + 10.0),
                    Vec2::new(3.5, rect.height() - 20.0),
                );
                p.rect_filled(accent_bar, CornerRadius::same(255), pal.accent);
                paint_icon(
                    p,
                    Pos2::new(rect.left() + 24.0, rect.center().y),
                    16.0,
                    UiIcon::Soundboard,
                    if resp.hovered() {
                        pal.accent
                    } else {
                        pal.text_dim
                    },
                );
                let clean_label = label
                    .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
                    .trim();
                p.text(
                    Pos2::new(rect.left() + 42.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    clean_label,
                    egui::FontId::proportional(12.5),
                    pal.text,
                );
                if resp.clicked() {
                    app.media.play_builtin_sfx(id);
                    if let Some(net) = &app.net {
                        net.send_ctrl(ClientMsg::TriggerSoundboard {
                            clip_id: id.to_string(),
                        });
                    }
                }
            }
        });
    });

    ui.add_space(12.0);
    section_card(ui, "SERVER CUSTOM CLIPS", None, &pal, |ui| {
        let clips = app.soundboard_clips.clone();
        if clips.is_empty() {
            ui.label(
                RichText::new("No custom clips uploaded yet. Click \"+ Upload WAV\" above to share one with your server.")
                    .color(pal.text_dim)
                    .size(12.0),
            );
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                for c in clips {
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(178.0, 58.0), Sense::click());
                    let p = ui.painter();
                    let bg = if resp.hovered() {
                        pal.card_hover
                    } else {
                        pal.panel
                    };
                    p.rect_filled(rect, CornerRadius::same(10), bg);
                    p.rect_stroke(
                        rect,
                        CornerRadius::same(10),
                        Stroke::new(
                            1.0,
                            if resp.hovered() {
                                pal.crimson
                            } else {
                                pal.border
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    let accent_bar = Rect::from_min_size(
                        Pos2::new(rect.left(), rect.top() + 10.0),
                        Vec2::new(3.5, rect.height() - 20.0),
                    );
                    p.rect_filled(accent_bar, CornerRadius::same(255), pal.crimson);
                    p.text(
                        Pos2::new(rect.left() + 16.0, rect.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        &c.name,
                        egui::FontId::proportional(12.5),
                        pal.text,
                    );
                    p.text(
                        Pos2::new(rect.left() + 16.0, rect.center().y + 10.0),
                        Align2::LEFT_CENTER,
                        format!("by {}", c.uploader_name),
                        egui::FontId::proportional(10.5),
                        pal.text_dim,
                    );
                    if resp.clicked() {
                        if let Some(net) = &app.net {
                            net.send_ctrl(ClientMsg::TriggerSoundboard { clip_id: c.id });
                        }
                    }
                }
            });
        }
    });
}
