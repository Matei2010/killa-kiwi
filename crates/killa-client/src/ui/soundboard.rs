use egui::{CornerRadius, RichText, Stroke, Vec2};
use killa_media::BuiltinSfx;
use killa_protocol::ClientMsg;

use crate::app::KillaApp;
use crate::net::NetCommand;

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.heading(RichText::new("Killa Kiwi Soundboard").color(pal.accent));
    ui.label(
        RichText::new("Trigger instant SFX for everyone in your voice channel, or upload custom WAV clips to your VPS.")
            .color(pal.text_dim)
            .size(12.0),
    );
    ui.add_space(12.0);

    ui.label(RichText::new("BUILT-IN KILLA SFX").size(10.5).strong().color(pal.text_dim));
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for &(_sfx, id, label) in BuiltinSfx::all() {
            let btn = egui::Button::new(RichText::new(label).strong().size(13.0))
                .fill(pal.card)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(8))
                .min_size(Vec2::new(150.0, 46.0));
            if ui.add(btn).clicked() {
                app.media.play_builtin_sfx(id);
                if let Some(net) = &app.net {
                    net.send_ctrl(ClientMsg::TriggerSoundboard {
                        clip_id: id.to_string(),
                    });
                }
            }
        }
    });

    ui.add_space(18.0);
    ui.separator();
    ui.add_space(10.0);

    ui.horizontal(|ui| {
        ui.label(RichText::new("SERVER CUSTOM CLIPS").size(10.5).strong().color(pal.text_dim));
        if ui
            .add(
                egui::Button::new(RichText::new("+ Upload WAV").color(pal.bg))
                    .fill(pal.accent),
            )
            .clicked()
        {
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
    ui.add_space(6.0);

    let clips = app.soundboard_clips.clone();
    if clips.is_empty() {
        ui.label(
            RichText::new("No custom clips uploaded yet. Hit \"+ Upload WAV\" to add one!")
                .color(pal.text_dim),
        );
    } else {
        ui.horizontal_wrapped(|ui| {
            for c in clips {
                let btn = egui::Button::new(
                    RichText::new(format!("🔊 {}\nby {}", c.name, c.uploader_name)).size(12.0),
                )
                .fill(pal.card)
                .min_size(Vec2::new(150.0, 48.0));
                if ui.add(btn).clicked() {
                    if let Some(net) = &app.net {
                        net.send_ctrl(ClientMsg::TriggerSoundboard { clip_id: c.id });
                    }
                }
            }
        });
    }
}
