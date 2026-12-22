use egui::{Color32, ColorImage, CornerRadius, RichText, Stroke, TextureHandle, TextureOptions, Vec2};
use killa_protocol::{ClientMsg, UserId};

use crate::app::KillaApp;
use crate::theme::pill_badge;

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let pal = app.palette();

    // Sync any newly decoded frames from MediaBridge into GPU TextureHandles at 120Hz+.
    let peer_ids: Vec<UserId> = app.media.latest_frames.read().keys().copied().collect();
    for uid in peer_ids {
        let frame_opt = app.media.latest_frames.read().get(&uid).cloned();
        if let Some(frame) = frame_opt {
            let prev_seq = app.video_textures.get(&uid).map(|(s, _)| *s).unwrap_or(0);
            if frame.seq != prev_seq && frame.rgba.len() == (frame.width * frame.height * 4) as usize {
                let img = ColorImage::from_rgba_unmultiplied(
                    [frame.width as usize, frame.height as usize],
                    &frame.rgba,
                );
                if let Some((s, tex)) = app.video_textures.get_mut(&uid) {
                    tex.set(img, TextureOptions::LINEAR);
                    *s = frame.seq;
                } else {
                    let tex: TextureHandle =
                        ctx.load_texture(format!("stream_{uid}"), img, TextureOptions::LINEAR);
                    app.video_textures.insert(uid, (frame.seq, tex));
                }
            }
        }
    }

    // Gather all active streamers in our voice channel (including self if streaming!).
    let streamers: Vec<(UserId, String, Option<killa_protocol::VideoSenderConfig>)> = app
        .users
        .iter()
        .filter(|u| u.streaming.is_some())
        .map(|u| (u.id, u.name.clone(), u.streaming.clone()))
        .collect();

    if streamers.is_empty() {
        let top_pad = ((ui.available_height() - 150.0) * 0.42).max(24.0);
        ui.add_space(top_pad);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("NO ACTIVE STREAMS YET").size(22.0).strong().color(pal.text));
            ui.add_space(8.0);
            ui.label(
                RichText::new("Join a voice channel and hit \"Live\" in the bottom dock to start a 120fps stream.")
                    .size(13.0)
                    .color(pal.text_dim),
            );
            ui.add_space(16.0);
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("🖥  GO LIVE (120FPS)").strong().color(pal.bg),
                    )
                    .fill(pal.accent)
                    .min_size(Vec2::new(200.0, 38.0)),
                )
                .clicked()
            {
                app.toggle_streaming();
            }
        });
        return;
    }

    // Toolbar above stream grid
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("LIVE STREAMS ({})", streamers.len()))
                .strong()
                .size(12.0)
                .color(pal.accent),
        );
        if app.focused_stream.is_some() && ui.small_button("⊞ Show Grid").clicked() {
            app.focused_stream = None;
            app.sync_auto_layer_subscriptions();
        }
        if ui.small_button("🎬 Save 30s Clip").clicked() {
            app.save_replay_clip();
        }
    });
    ui.separator();

    let display_list: Vec<_> = if let Some(foc) = app.focused_stream {
        streamers.iter().filter(|(id, _, _)| *id == foc).cloned().collect()
    } else {
        streamers.clone()
    };

    let avail = ui.available_size();
    let n = display_list.len().max(1);
    let cols = if n == 1 { 1 } else if n <= 4 { 2 } else { 3 };
    let rows = (n + cols - 1) / cols;
    let tile_w = ((avail.x - (cols as f32 + 1.0) * 10.0) / cols as f32).max(220.0);
    let tile_h = ((avail.y - (rows as f32 + 1.0) * 10.0) / rows as f32).max(160.0);

    egui::Grid::new("killa_stream_grid")
        .spacing(Vec2::new(10.0, 10.0))
        .show(ui, |ui| {
            for (idx, (uid, uname, st_cfg)) in display_list.iter().enumerate() {
                let uid = *uid;
                let mut rx_cfg = app.video_rx_cfgs.get(&uid).cloned().unwrap_or_default();
                let mut changed = false;

                egui::Frame::new()
                    .fill(pal.card)
                    .stroke(Stroke::new(
                        if app.focused_stream == Some(uid) { 2.0 } else { 1.0 },
                        if app.focused_stream == Some(uid) { pal.accent } else { pal.border },
                    ))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(tile_w - 16.0);
                        ui.set_height(tile_h - 16.0);
                        ui.vertical(|ui| {
                            ui.set_width(tile_w - 16.0);

                            // Video surface
                            let video_h = (tile_h - 86.0).max(110.0);
                            if let Some((_, tex)) = app.video_textures.get(&uid) {
                                let sz = Vec2::new(tile_w - 16.0, video_h);
                                let resp = ui.add(
                                    egui::Image::new((tex.id(), sz))
                                        .fit_to_exact_size(sz)
                                        .sense(egui::Sense::click()),
                                );
                                if resp.clicked() {
                                    app.focused_stream = if app.focused_stream == Some(uid) {
                                        None
                                    } else {
                                        Some(uid)
                                    };
                                    app.sync_auto_layer_subscriptions();
                                }
                            } else {
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(tile_w - 16.0, video_h),
                                    egui::Sense::click(),
                                );
                                ui.painter().rect_filled(rect, CornerRadius::same(6), pal.bg);
                                let dbg_opt = app.media.peer_video_debug.read().get(&uid).cloned();
                                let label = if Some(uid) == app.my_user_id {
                                    "You are LIVE (encoding & sending to room)".to_string()
                                } else if let Some(d) = dbg_opt {
                                    let codec_lbl = d
                                        .last_codec
                                        .map(|c| c.short_name())
                                        .unwrap_or("?");
                                    let phase = if d.waiting_for_keyframe {
                                        "Waiting for keyframe"
                                    } else if d.rx_datagrams > 0 {
                                        "Decoding video"
                                    } else {
                                        "Waiting for video packets"
                                    };
                                    format!(
                                        "{phase} · {} pkts rx · {} frames · {} drops · {codec_lbl} (click to retry)",
                                        d.rx_datagrams, d.completed_frames, d.dropped_frames
                                    )
                                } else {
                                    format!("Waiting for {uname}'s video frames... (click to request keyframe)")
                                };
                                ui.painter().text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    label,
                                    egui::FontId::proportional(13.0),
                                    pal.text_dim,
                                );
                                if resp.clicked() {
                                    if let Some(net) = &app.net {
                                        net.send_ctrl(ClientMsg::RequestKeyframe {
                                            target_user_id: uid,
                                            low_layer: rx_cfg.prefer_low_layer,
                                        });
                                    }
                                }
                            }

                            // Live badge + per-stream receiver control strip!
                            ui.add_space(6.0);
                            let is_server_relayed = !app.network_cfg.p2p_enabled
                                || app.net.as_ref().is_some_and(|n| {
                                    if Some(uid) == app.my_user_id {
                                        n.p2p.needs_server_video_relay()
                                    } else {
                                        let my_id = app.my_user_id.unwrap_or(0);
                                        n.p2p.trees.get(&uid).is_some_and(|t| {
                                            t.parent_of.get(&my_id)
                                                == Some(&killa_protocol::RelayParent::EmergencyServer)
                                        })
                                    }
                                });
                            ui.horizontal_wrapped(|ui| {
                                pill_badge(ui, "LIVE", pal.crimson, Color32::WHITE);
                                if is_server_relayed {
                                    pill_badge(
                                        ui,
                                        "480p SERVER RELAY (<=30 FPS)",
                                        pal.card,
                                        pal.warn,
                                    );
                                }
                                ui.label(RichText::new(uname).strong().size(12.0));
                                if let Some(latest) = app.media.latest_frames.read().get(&uid) {
                                    pill_badge(
                                        ui,
                                        &format!("{:.0} FPS · {} kbps", latest.fps, latest.kbps),
                                        pal.accent_dim,
                                        pal.accent,
                                    );
                                    ui.label(
                                        RichText::new(&latest.backend_name)
                                            .size(9.5)
                                            .color(pal.text_dim),
                                    );
                                } else if let Some(sc) = st_cfg {
                                    ui.label(
                                        RichText::new(format!(
                                            "{}p{} · {}",
                                            sc.height,
                                            sc.fps,
                                            sc.codec.short_name()
                                        ))
                                        .size(10.0)
                                        .color(pal.text_dim),
                                    );
                                }
                            });

                            if Some(uid) != app.my_user_id {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    for fps in [30u32, 60, 120] {
                                        let on = rx_cfg.max_fps == fps;
                                        if ui
                                            .add(
                                                egui::Button::new(RichText::new(format!("{fps}p")).size(9.5))
                                                    .fill(if on { pal.accent_dim } else { pal.panel }),
                                            )
                                            .clicked()
                                        {
                                            rx_cfg.max_fps = fps;
                                            changed = true;
                                        }
                                    }
                                    let tier_lbl = if rx_cfg.prefer_low_layer { "Saver" } else { "Source" };
                                    if ui.small_button(tier_lbl).clicked() {
                                        rx_cfg.prefer_low_layer = !rx_cfg.prefer_low_layer;
                                        changed = true;
                                    }
                                    let hw_lbl = if rx_cfg.prefer_hw_decode { "HW Dec" } else { "SW Dec" };
                                    if ui.small_button(hw_lbl).clicked() {
                                        rx_cfg.prefer_hw_decode = !rx_cfg.prefer_hw_decode;
                                        changed = true;
                                    }
                                    if ui.small_button(if rx_cfg.muted { "🔇" } else { "🔊" }).clicked() {
                                        rx_cfg.muted = !rx_cfg.muted;
                                        changed = true;
                                    }
                                    ui.add_sized(
                                        Vec2::new(88.0, 18.0),
                                        egui::Slider::new(&mut rx_cfg.volume, 0.0..=2.0)
                                            .show_value(false)
                                            .text(""),
                                    );
                                    if ui.small_button("🗗 PiP").clicked() {
                                        if app.pip_streams.contains(&uid) {
                                            app.pip_streams.retain(|&id| id != uid);
                                        } else {
                                            app.pip_streams.push(uid);
                                        }
                                    }
                                });
                            }
                        });
                    });

                if changed {
                    app.update_video_rx(uid, rx_cfg);
                }

                if (idx + 1) % cols == 0 {
                    ui.end_row();
                }
            }
        });
}

/// Render native OS Picture-in-Picture (PiP) pop-out windows using `egui::ViewportBuilder`.
pub fn render_pip_viewports(app: &mut KillaApp, ctx: &egui::Context) {
    let pip_ids = app.pip_streams.clone();
    let mut to_close = Vec::new();
    let pal = app.palette();

    for uid in pip_ids {
        let name = app
            .users
            .iter()
            .find(|u| u.id == uid)
            .map(|u| u.name.clone())
            .unwrap_or_else(|| format!("Peer #{uid}"));
        let vp_id = egui::ViewportId::from_hash_of(("killa_pip", uid));
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("Killa Kiwi PiP — {name}"))
            .with_inner_size([480.0, 290.0])
            .with_always_on_top();

        ctx.show_viewport_immediate(vp_id, builder, |vui, _class| {
            if vui.input(|i| i.viewport().close_requested()) {
                to_close.push(uid);
            }
            egui::CentralPanel::default().show(vui, |ui| {
                let sz = ui.available_size();
                if let Some((_, tex)) = app.video_textures.get(&uid) {
                    ui.add(egui::Image::new((tex.id(), sz)).fit_to_exact_size(sz));
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(format!("PiP: {name} (waiting for video)"))
                                .color(pal.text_dim),
                        );
                    });
                }
            });
        });
    }

    for id in to_close {
        app.pip_streams.retain(|&x| x != id);
    }
}
