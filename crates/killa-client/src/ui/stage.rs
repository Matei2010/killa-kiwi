use egui::{
    Align2, Color32, ColorImage, CornerRadius, Margin, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Vec2,
};
use killa_protocol::{ClientMsg, UserId};

use crate::app::KillaApp;
use crate::theme::{
    card_shadow, draw_avatar_styled, icon_button, paint_icon, pill_badge, segmented_button,
    segmented_pill_frame, UiIcon,
};

/// Compute a centered, strictly aspect-ratio-preserving rect inside `container` for a video texture.
/// Prevents stretching 16:9, 21:9 ultrawide, 16:10, 4:3, portrait, or resized window streams!
fn fit_aspect_rect(container: Rect, tex_size: Vec2) -> Rect {
    if tex_size.x <= 0.0
        || tex_size.y <= 0.0
        || container.width() <= 0.0
        || container.height() <= 0.0
    {
        return container;
    }
    let scale = (container.width() / tex_size.x).min(container.height() / tex_size.y);
    let sz = Vec2::new(
        (tex_size.x * scale).max(1.0),
        (tex_size.y * scale).max(1.0),
    );
    Rect::from_center_size(container.center(), sz)
}

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let pal = app.palette();

    // Sync any newly decoded frames from MediaBridge into GPU TextureHandles at 120Hz+.
    let peer_ids: Vec<UserId> = app.media.latest_frames.read().keys().copied().collect();
    for uid in peer_ids {
        let frame_opt = app.media.latest_frames.read().get(&uid).cloned();
        if let Some(frame) = frame_opt {
            let prev_seq = app.video_textures.get(&uid).map(|(s, _)| *s).unwrap_or(0);
            if frame.seq != prev_seq && frame.rgba.len() == (frame.width * frame.height * 4) as usize
            {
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

    // Gather ONLY active streamers in our CURRENT voice channel!
    // If you left the voice call, you must NEVER see someone's stream on the Stage.
    let streamers: Vec<(UserId, String, Option<killa_protocol::VideoSenderConfig>)> =
        if let Some(my_vc) = app.my_voice_channel {
            app.users
                .iter()
                .filter(|u| u.streaming.is_some() && u.voice_channel == Some(my_vc))
                .map(|u| (u.id, u.name.clone(), u.streaming.clone()))
                .collect()
        } else {
            Vec::new()
        };

    if streamers.is_empty() {
        let in_vc = app.my_voice_channel.is_some();
        let active_call = app.active_private_call.clone();
        let card_w = 460.0_f32.min((ui.available_width() - 32.0).max(280.0));
        let top_pad = ((ui.available_height() - 280.0) * 0.42).max(24.0);
        let left_pad = ((ui.available_width() - card_w) * 0.5).max(0.0);
        ui.add_space(top_pad);
        let mut hangup_clicked = false;
        ui.horizontal(|ui| {
            ui.add_space(left_pad);
            egui::Frame::new()
                .fill(pal.panel)
                .stroke(Stroke::new(
                    1.0,
                    if active_call.is_some() {
                        pal.accent.gamma_multiply(0.65)
                    } else {
                        pal.border
                    },
                ))
                .corner_radius(CornerRadius::same(16))
                .shadow(card_shadow(&pal))
                .inner_margin(Margin::same(32))
                .show(ui, |ui| {
                    ui.set_width(card_w - 64.0);
                    ui.vertical_centered(|ui| {
                        if let Some(ref call) = active_call {
                            let peer_info =
                                app.users.iter().find(|u| u.id == call.peer_user_id).cloned();
                            let (ac, av, cos, spk) = peer_info
                                .map(|u| {
                                    (u.accent_color, u.avatar_b64, u.avatar_cosmetic, u.speaking)
                                })
                                .unwrap_or((
                                    [148, 200, 62],
                                    None,
                                    killa_protocol::AvatarCosmetic::None,
                                    false,
                                ));
                            let elapsed = call.connected_at.elapsed().as_secs();
                            let mm = elapsed / 60;
                            let ss = elapsed % 60;
                            draw_avatar_styled(
                                ui,
                                &call.peer_name,
                                ac,
                                av.as_deref(),
                                cos,
                                30.0,
                                spk,
                                Some(killa_protocol::PresenceStatus::Online),
                                pal.panel,
                                &pal,
                            );
                            ui.add_space(12.0);
                            pill_badge(
                                ui,
                                &format!("PRIVATE CALL · {mm:02}:{ss:02}"),
                                pal.accent_soft,
                                pal.accent,
                            );
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(&call.peer_name)
                                    .size(21.0)
                                    .strong()
                                    .color(pal.text),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(
                                    "End-to-end encrypted 1-on-1 voice & 120 FPS screen share. Only you two can hear or view this call.",
                                )
                                .size(12.0)
                                .color(pal.text_dim),
                            );
                            ui.add_space(18.0);
                            ui.horizontal(|ui| {
                                let share_btn = egui::Button::new(
                                    RichText::new("Share Screen (120 FPS)")
                                        .size(12.5)
                                        .strong()
                                        .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                                )
                                .fill(pal.accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(190.0, 38.0));
                                if ui.add(share_btn).clicked() {
                                    app.toggle_streaming();
                                }
                                ui.add_space(8.0);
                                let end_btn = egui::Button::new(
                                    RichText::new("Hang Up")
                                        .size(12.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(pal.crimson)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(110.0, 38.0));
                                if ui.add(end_btn).clicked() {
                                    hangup_clicked = true;
                                }
                            });
                            return;
                        }

                        let (emblem_r, _) =
                            ui.allocate_exact_size(Vec2::splat(62.0), Sense::hover());
                        ui.painter()
                            .circle_filled(emblem_r.center(), 30.0, pal.accent_soft);
                        ui.painter().circle_stroke(
                            emblem_r.center(),
                            30.0,
                            Stroke::new(1.2, pal.accent.gamma_multiply(0.45)),
                        );
                        paint_icon(
                            ui.painter(),
                            emblem_r.center(),
                            26.0,
                            UiIcon::Broadcast,
                            pal.accent,
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(if in_vc {
                                "Ready for 120 FPS Streaming"
                            } else {
                                "Join a Voice Channel"
                            })
                            .size(20.0)
                            .strong()
                            .color(pal.text),
                        );
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(if in_vc {
                                    "Start sharing your screen or game window with hardware GPU encoding and adaptive bitrate."
                                } else {
                                    "Join a voice channel from the sidebar, or click Call next to a friend for a private 1-on-1 call."
                                })
                                .size(12.5)
                                .color(pal.text_dim),
                            )
                            .wrap(),
                        );
                        ui.add_space(18.0);
                        let btn = egui::Button::new(
                            RichText::new(if in_vc {
                                "Go Live (120 FPS)"
                            } else {
                                "Join Voice & Go Live"
                            })
                            .size(13.0)
                            .strong()
                            .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                        )
                        .fill(pal.accent)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(10))
                        .min_size(Vec2::new(200.0, 40.0));
                        if ui.add(btn).clicked() {
                            app.toggle_streaming();
                        }
                    });
                });
        });
        if hangup_clicked {
            app.hang_up_private_call();
        }
        return;
    }

    // Modern Stage header toolbar
    let mut header_hangup = false;
    ui.horizontal(|ui| {
        let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter()
            .circle_filled(dot_r.center(), 5.0, pal.crimson.gamma_multiply(0.35));
        ui.painter()
            .circle_filled(dot_r.center(), 3.2, pal.crimson);
        if let Some(ref call) = app.active_private_call {
            let elapsed = call.connected_at.elapsed().as_secs();
            ui.label(
                RichText::new(format!("PRIVATE CALL · {}", call.peer_name))
                    .strong()
                    .size(13.0)
                    .color(pal.text),
            );
            pill_badge(
                ui,
                &format!("{:02}:{:02}", elapsed / 60, elapsed % 60),
                pal.accent_soft,
                pal.accent,
            );
        } else {
            ui.label(
                RichText::new("LIVE STAGE")
                    .strong()
                    .size(13.0)
                    .color(pal.text),
            );
            pill_badge(
                ui,
                &format!("{}", streamers.len()),
                pal.crimson_soft,
                pal.crimson,
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.active_private_call.is_some() {
                let end_btn = egui::Button::new(
                    RichText::new("Hang Up")
                        .size(11.0)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(pal.crimson)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(255));
                if ui.add(end_btn).clicked() {
                    header_hangup = true;
                }
            }
            let hk_lbl = app.hotkeys.save_clip.display_label();
            let clip_text = if !app.replay_clips_enabled {
                "Replay Clips Off".to_string()
            } else if app.hotkeys.save_clip.enabled {
                format!("Save {}s Clip ({hk_lbl})", app.clip_length_secs)
            } else {
                format!("Save {}s Clip", app.clip_length_secs)
            };
            let clip_btn = egui::Button::new(
                RichText::new(clip_text)
                    .size(11.0)
                    .strong()
                    .color(pal.text),
            )
            .fill(pal.card)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(255));
            if ui
                .add(clip_btn)
                .on_hover_text(format!(
                    "Audio: {} (change in Settings -> Video)",
                    app.clip_audio_source.label()
                ))
                .clicked()
            {
                app.save_replay_clip();
            }
            if app.focused_stream.is_some() {
                let grid_btn = egui::Button::new(
                    RichText::new("Grid View").size(11.0).color(pal.text),
                )
                .fill(pal.card)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(255));
                if ui.add(grid_btn).clicked() {
                    app.focused_stream = None;
                    app.sync_auto_layer_subscriptions();
                }
            }
        });
    });
    if header_hangup {
        app.hang_up_private_call();
        return;
    }
    ui.add_space(6.0);

    let display_list: Vec<_> = if let Some(foc) = app.focused_stream {
        streamers
            .iter()
            .filter(|(id, _, _)| *id == foc)
            .cloned()
            .collect()
    } else {
        streamers.clone()
    };

    let avail = ui.available_size();
    let n = display_list.len().max(1);
    let cols = if n == 1 {
        1
    } else if n <= 4 {
        2
    } else {
        3
    };
    let rows = (n + cols - 1) / cols;
    let gap = 12.0;
    let tile_w = ((avail.x - (cols as f32 - 1.0) * gap) / cols as f32).max(240.0);
    let tile_h = ((avail.y - (rows as f32 - 1.0) * gap - 4.0) / rows as f32).max(180.0);

    egui::Grid::new("killa_stream_grid")
        .spacing(Vec2::new(gap, gap))
        .show(ui, |ui| {
            for (idx, (uid, uname, st_cfg)) in display_list.iter().enumerate() {
                let uid = *uid;
                let mut rx_cfg = app.video_rx_cfgs.get(&uid).cloned().unwrap_or_default();
                let mut changed = false;
                let is_remote = Some(uid) != app.my_user_id;
                let is_focused = app.focused_stream == Some(uid);

                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(Stroke::new(
                        if is_focused { 1.8 } else { 1.0 },
                        if is_focused { pal.accent } else { pal.border },
                    ))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        let inner_w = (tile_w - 18.0).max(220.0);
                        let inner_h = (tile_h - 18.0).max(160.0);
                        ui.set_width(inner_w);
                        ui.set_height(inner_h);

                        ui.vertical(|ui| {
                            ui.set_width(inner_w);
                            let ctrl_reserve = if is_remote { 44.0 } else { 4.0 };
                            let video_h = (inner_h - ctrl_reserve).max(110.0);
                            let video_sz = Vec2::new(inner_w, video_h);

                            // Theater video surface with STRICT aspect-ratio preservation (letterbox/pillarbox, zero stretching!)
                            let video_rect = if let Some((_, tex)) = app.video_textures.get(&uid) {
                                let (canvas_rect, resp) =
                                    ui.allocate_exact_size(video_sz, Sense::click());
                                ui.painter().rect_filled(
                                    canvas_rect,
                                    CornerRadius::same(8),
                                    Color32::from_rgb(8, 10, 11),
                                );
                                let draw_rect = fit_aspect_rect(canvas_rect, tex.resolution_vec2());
                                egui::Image::new((tex.id(), draw_rect.size()))
                                    .corner_radius(CornerRadius::same(6))
                                    .paint_at(ui, draw_rect);
                                if resp.clicked() {
                                    app.focused_stream = if is_focused { None } else { Some(uid) };
                                    app.sync_auto_layer_subscriptions();
                                }
                                canvas_rect
                            } else {
                                let (rect, resp) =
                                    ui.allocate_exact_size(video_sz, Sense::click());
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(8),
                                    Color32::from_rgb(8, 10, 11),
                                );
                                ui.painter().rect_stroke(
                                    rect,
                                    CornerRadius::same(8),
                                    Stroke::new(1.0, pal.border.gamma_multiply(0.7)),
                                    egui::StrokeKind::Inside,
                                );
                                let dbg_opt =
                                    app.media.peer_video_debug.read().get(&uid).cloned();
                                let (headline, sub) = if !is_remote {
                                    (
                                        "You are LIVE".to_string(),
                                        "Encoding & sending video to the room".to_string(),
                                    )
                                } else if let Some(d) = dbg_opt {
                                    let codec_lbl =
                                        d.last_codec.map(|c| c.short_name()).unwrap_or("?");
                                    if let Some(err_msg) = &d.last_error {
                                        (
                                            format!("Cannot decode {codec_lbl} video"),
                                            err_msg.clone(),
                                        )
                                    } else {
                                        let phase = if d.waiting_for_keyframe {
                                            "Waiting for keyframe..."
                                        } else if d.rx_datagrams > 0 {
                                            "Decoding video..."
                                        } else {
                                            "Waiting for video packets..."
                                        };
                                        (
                                            phase.to_string(),
                                            format!(
                                                "{} pkts · {} frames · {} drops · {codec_lbl}  (click to retry)",
                                                d.rx_datagrams, d.completed_frames, d.dropped_frames
                                            ),
                                        )
                                    }
                                } else {
                                    (
                                        format!("Connecting to {uname}'s stream..."),
                                        "Click anywhere here to request a keyframe".to_string(),
                                    )
                                };
                                let p = ui.painter();
                                paint_icon(
                                    p,
                                    rect.center() - Vec2::new(0.0, 22.0),
                                    22.0,
                                    UiIcon::Broadcast,
                                    pal.text_dim.gamma_multiply(0.7),
                                );
                                p.text(
                                    rect.center() + Vec2::new(0.0, 6.0),
                                    Align2::CENTER_CENTER,
                                    headline,
                                    egui::FontId::proportional(14.0),
                                    pal.text,
                                );
                                let sub_galley = p.layout(
                                    sub,
                                    egui::FontId::proportional(11.0),
                                    pal.text_dim,
                                    (rect.width() - 48.0).max(180.0),
                                );
                                p.galley(
                                    Pos2::new(
                                        rect.center().x - sub_galley.size().x * 0.5,
                                        rect.center().y + 20.0,
                                    ),
                                    sub_galley,
                                    pal.text_dim,
                                );
                                if resp.clicked() && is_remote {
                                    if let Some(net) = &app.net {
                                        net.send_ctrl(ClientMsg::RequestKeyframe {
                                            target_user_id: uid,
                                            low_layer: rx_cfg.prefer_low_layer,
                                        });
                                    }
                                }
                                rect
                            };

                            // Paint clean translucent glass badges over top corners of the video canvas
                            let p = ui.painter();
                            let glass_bg = Color32::from_rgba_unmultiplied(10, 12, 14, 195);

                            // Top-left: LIVE + streamer name
                            let tl_text = format!("LIVE  ·  {uname}");
                            let tl_galley = p.layout_no_wrap(
                                tl_text,
                                egui::FontId::proportional(11.0),
                                Color32::WHITE,
                            );
                            let tl_rect = Rect::from_min_size(
                                video_rect.left_top() + Vec2::new(10.0, 10.0),
                                Vec2::new(tl_galley.size().x + 28.0, 24.0),
                            );
                            p.rect_filled(tl_rect, CornerRadius::same(255), glass_bg);
                            p.circle_filled(
                                Pos2::new(tl_rect.left() + 12.0, tl_rect.center().y),
                                3.6,
                                pal.crimson,
                            );
                            p.galley(
                                Pos2::new(tl_rect.left() + 21.0, tl_rect.center().y - tl_galley.size().y * 0.5),
                                tl_galley,
                                Color32::WHITE,
                            );

                            // Top-right: live resolution / FPS / bitrate telemetry chip
                            let stats_txt = if let Some(latest) =
                                app.media.latest_frames.read().get(&uid)
                            {
                                let abr_tag = if !is_remote && app.video_sender.adaptive_bitrate {
                                    let (abr_cur, abr_ceil) = app.media.abr_status();
                                    if abr_cur > 0 && abr_cur < abr_ceil {
                                        format!(" · ABR {abr_cur}k")
                                    } else {
                                        " · ABR".to_string()
                                    }
                                } else {
                                    String::new()
                                };
                                format!(
                                    "{}×{} · {:.0} FPS · {} kbps{abr_tag}",
                                    latest.width, latest.height, latest.fps, latest.kbps
                                )
                            } else if let Some(sc) = st_cfg {
                                format!("{}p{} · {}", sc.height, sc.fps, sc.codec.short_name())
                            } else {
                                String::new()
                            };
                            if !stats_txt.is_empty() {
                                let sg = p.layout_no_wrap(
                                    stats_txt,
                                    egui::FontId::monospace(10.0),
                                    pal.accent,
                                );
                                let sr = Rect::from_min_size(
                                    Pos2::new(
                                        video_rect.right() - sg.size().x - 26.0,
                                        video_rect.top() + 10.0,
                                    ),
                                    Vec2::new(sg.size().x + 16.0, 24.0),
                                );
                                p.rect_filled(sr, CornerRadius::same(255), glass_bg);
                                p.galley(
                                    Pos2::new(sr.left() + 8.0, sr.center().y - sg.size().y * 0.5),
                                    sg,
                                    pal.accent,
                                );
                            }

                            // Clean single-row receiver control bar below remote video
                            if is_remote {
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    segmented_pill_frame(&pal).show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 2.0;
                                            for fps in [30u32, 60, 120] {
                                                if segmented_button(
                                                    ui,
                                                    &format!("{fps}"),
                                                    rx_cfg.max_fps == fps,
                                                    &pal,
                                                )
                                                .clicked()
                                                {
                                                    rx_cfg.max_fps = fps;
                                                    changed = true;
                                                }
                                            }
                                        });
                                    });

                                    let tier_lbl = if rx_cfg.prefer_low_layer {
                                        "Saver"
                                    } else {
                                        "Source"
                                    };
                                    let tier_btn = egui::Button::new(
                                        RichText::new(tier_lbl).size(10.5).color(pal.text),
                                    )
                                    .fill(pal.card)
                                    .stroke(Stroke::new(1.0, pal.border))
                                    .corner_radius(CornerRadius::same(8));
                                    if ui.add(tier_btn).clicked() {
                                        rx_cfg.prefer_low_layer = !rx_cfg.prefer_low_layer;
                                        changed = true;
                                    }

                                    let hw_lbl = if rx_cfg.prefer_hw_decode {
                                        "HW Dec"
                                    } else {
                                        "SW Dec"
                                    };
                                    let hw_btn = egui::Button::new(
                                        RichText::new(hw_lbl).size(10.5).color(pal.text),
                                    )
                                    .fill(pal.card)
                                    .stroke(Stroke::new(1.0, pal.border))
                                    .corner_radius(CornerRadius::same(8));
                                    if ui.add(hw_btn).clicked() {
                                        rx_cfg.prefer_hw_decode = !rx_cfg.prefer_hw_decode;
                                        changed = true;
                                    }

                                    let mute_resp = icon_button(
                                        ui,
                                        if rx_cfg.muted {
                                            UiIcon::HeadphonesOff
                                        } else {
                                            UiIcon::Headphones
                                        },
                                        Vec2::splat(26.0),
                                        if rx_cfg.muted {
                                            pal.crimson_soft
                                        } else {
                                            pal.card
                                        },
                                        if rx_cfg.muted {
                                            pal.crimson
                                        } else {
                                            pal.text
                                        },
                                        Stroke::new(1.0, pal.border),
                                        None,
                                    );
                                    if mute_resp.on_hover_text("Mute stream audio").clicked() {
                                        rx_cfg.muted = !rx_cfg.muted;
                                        changed = true;
                                    }

                                    ui.scope(|ui| {
                                        let vis = ui.visuals_mut();
                                        vis.widgets.inactive.bg_fill = pal.bg;
                                        vis.widgets.inactive.bg_stroke =
                                            Stroke::new(1.0, pal.border_strong);
                                        if ui
                                            .add_sized(
                                                Vec2::new(92.0, 20.0),
                                                egui::Slider::new(&mut rx_cfg.volume, 0.0..=5.0)
                                                    .show_value(false),
                                            )
                                            .on_hover_text(format!(
                                                "Stream audio: {:.0}%",
                                                rx_cfg.volume * 100.0
                                            ))
                                            .changed()
                                        {
                                            changed = true;
                                        }
                                    });

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let pip_on = app.pip_streams.contains(&uid);
                                            let pip_btn = egui::Button::new(
                                                RichText::new("PiP").size(10.5).strong().color(
                                                    if pip_on {
                                                        if pal.is_light {
                                                            Color32::WHITE
                                                        } else {
                                                            pal.bg
                                                        }
                                                    } else {
                                                        pal.text
                                                    },
                                                ),
                                            )
                                            .fill(if pip_on { pal.accent } else { pal.card })
                                            .stroke(Stroke::new(
                                                1.0,
                                                if pip_on { pal.accent } else { pal.border },
                                            ))
                                            .corner_radius(CornerRadius::same(8));
                                            if ui.add(pip_btn).clicked() {
                                                if pip_on {
                                                    app.pip_streams.retain(|&id| id != uid);
                                                } else {
                                                    app.pip_streams.push(uid);
                                                }
                                            }
                                        },
                                    );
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
    let Some(my_vc) = app.my_voice_channel else {
        app.pip_streams.clear();
        return;
    };
    app.pip_streams.retain(|&uid| {
        app.users
            .iter()
            .any(|u| u.id == uid && u.streaming.is_some() && u.voice_channel == Some(my_vc))
    });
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
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(pal.bg))
                .show(vui, |ui| {
                    let sz = ui.available_size();
                    if let Some((_, tex)) = app.video_textures.get(&uid) {
                        let (canvas_rect, _) = ui.allocate_exact_size(sz, Sense::hover());
                        ui.painter().rect_filled(
                            canvas_rect,
                            CornerRadius::ZERO,
                            Color32::from_rgb(8, 10, 11),
                        );
                        let draw_rect = fit_aspect_rect(canvas_rect, tex.resolution_vec2());
                        egui::Image::new((tex.id(), draw_rect.size())).paint_at(ui, draw_rect);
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
