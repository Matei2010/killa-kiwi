use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Sense, Stroke, Vec2};
use killa_protocol::{AvatarCosmetic, DenoiseMode, ThemePreset, VideoCodec};

use crate::activity::{send_spotify_media_cmd, SpotifyMediaCmd};
use crate::app::KillaApp;
use crate::hotkeys::{egui_key_to_name, HotkeyAction, HotkeyBinding, HotkeyConfig};
use crate::media_bridge::ClipAudioSource;
use crate::theme::{
    draw_avatar_styled, draw_server_icon_into, font_bold, font_semibold, pill_badge, preset_label,
    section_card, segmented_button, segmented_pill_frame, toggle_row, KillaPalette,
    UiCustomization, UiDensity,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    AudioSender,
    VideoSender,
    Participants,
    Hotkeys,
    ServerMonitor,
    Hardware,
    SecurityAndTheme,
}

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();

    // Segmented pill navigation bar
    ui.horizontal_wrapped(|ui| {
        segmented_pill_frame(&pal).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (tab, label) in [
                    (SettingsTab::AudioSender, "Audio"),
                    (SettingsTab::VideoSender, "Video"),
                    (SettingsTab::Participants, "Participants"),
                    (SettingsTab::Hotkeys, "Hotkeys"),
                    (SettingsTab::ServerMonitor, "Server"),
                    (SettingsTab::Hardware, "GPU & Codecs"),
                    (SettingsTab::SecurityAndTheme, "Theme & App"),
                ] {
                    if segmented_button(ui, label, app.settings_tab == tab, &pal).clicked() {
                        app.settings_tab = tab;
                    }
                }
            });
        });
    });
    ui.add_space(10.0);

    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let max_w = 860.0_f32.min(ui.available_width());
            ui.set_max_width(max_w);
            match app.settings_tab {
                SettingsTab::AudioSender => show_audio_sender(app, ui),
                SettingsTab::VideoSender => show_video_sender(app, ui),
                SettingsTab::Participants => show_participants_receiver(app, ui),
                SettingsTab::Hotkeys => show_hotkeys(app, ui),
                SettingsTab::ServerMonitor => show_server_monitor(app, ui),
                SettingsTab::Hardware => show_hardware(app, ui),
                SettingsTab::SecurityAndTheme => show_security_theme(app, ui),
            }
            ui.add_space(18.0);
        });
}

fn show_audio_sender(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let mut changed = false;

    ui.label(
        RichText::new("Studio Audio & Noise Cancellation")
            .size(19.0)
            .strong()
            .color(pal.text),
    );
    ui.label(
        RichText::new("48 kHz pure-Rust Opus up to 510 kbps stereo with RNNoise / Killa Ultra AI denoiser.")
            .size(12.0)
            .color(pal.text_dim),
    );
    ui.add_space(10.0);

    // Master Output Volume Boost card (default 200%, adjustable 0-500% with soft limiter)
    section_card(
        ui,
        "MASTER OUTPUT VOLUME",
        Some("Global app loudness (voice, streams & SFX) with built-in soft clipping protection"),
        &pal,
        |ui| {
            let mut vol_pct = (app.master_output_volume * 100.0).round();
            if ui
                .add(
                    egui::Slider::new(&mut vol_pct, 0.0..=500.0)
                        .suffix("%")
                        .text("Master Output Boost (0% – 500%)"),
                )
                .changed()
            {
                app.master_output_volume = (vol_pct / 100.0).clamp(0.0, 5.0);
                app.media.set_master_volume(app.master_output_volume);
                app.save_prefs();
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Quick Presets").size(11.5).color(pal.text_dim));
                segmented_pill_frame(&pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for &(pct, lbl) in &[
                            (1.0f32, "100%"),
                            (2.0, "200%"),
                            (3.5, "350%"),
                            (5.0, "500%"),
                        ] {
                            let active = (app.master_output_volume - pct).abs() < 0.05;
                            if segmented_button(ui, lbl, active, &pal).clicked() {
                                app.master_output_volume = pct;
                                app.media.set_master_volume(pct);
                                app.save_prefs();
                            }
                        }
                    });
                });
            });
        },
    );

    ui.add_space(10.0);
    // Live mic meter card
    let meter = app.media.mic_meter();
    section_card(ui, "LIVE MIC METER", None, &pal, |ui| {
        ui.horizontal(|ui| {
            pill_badge(
                ui,
                if meter.gate_open {
                    "GATE OPEN"
                } else {
                    "GATE CLOSED"
                },
                if meter.gate_open {
                    pal.accent_soft
                } else {
                    pal.panel
                },
                if meter.gate_open {
                    pal.accent
                } else {
                    pal.text_dim
                },
            );
            ui.label(
                RichText::new(format!(
                    "RMS {:.1} dB  ·  Peak {:.1} dB  ·  VAD {:.0}%",
                    meter.rms_db,
                    meter.peak_db,
                    meter.vad_prob * 100.0
                ))
                .monospace()
                .size(11.0)
                .color(pal.text_dim),
            );
        });

        let norm = ((meter.rms_db + 72.0) / 72.0).clamp(0.0, 1.0);
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(255), pal.bg);
        let fill_w = rect.width() * norm;
        if fill_w > 2.0 {
            let bar_col = if norm > 0.85 {
                pal.crimson
            } else if norm > 0.65 {
                pal.warn
            } else {
                pal.accent
            };
            let mut fill = rect;
            fill.set_width(fill_w);
            p.rect_filled(fill, CornerRadius::same(255), bar_col);
        }

        ui.add_space(4.0);
        if toggle_row(
            ui,
            "Live Mic Loopback Test",
            Some("Hear your own post-DSP / post-Opus voice locally"),
            &mut app.mic_loopback_test,
            &pal,
        ) {
            app.media.set_loopback_test(app.mic_loopback_test);
        }
    });

    ui.add_space(10.0);
    // Devices & Encoding card
    section_card(ui, "DEVICES & ENCODING", None, &pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Input Mic").size(12.0).color(pal.text_dim));
            egui::ComboBox::from_id_salt("in_dev")
                .selected_text(app.selected_input_dev.as_deref().unwrap_or("System Default"))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(app.selected_input_dev.is_none(), "System Default")
                        .clicked()
                    {
                        app.selected_input_dev = None;
                        app.media.restart_audio(
                            None,
                            app.selected_output_dev.as_deref(),
                            app.audio_sender.clone(),
                        );
                        app.save_prefs();
                    }
                    for d in app.media.input_devices.clone() {
                        if ui
                            .selectable_label(app.selected_input_dev.as_deref() == Some(&d), &d)
                            .clicked()
                        {
                            app.selected_input_dev = Some(d.clone());
                            app.media.restart_audio(
                                Some(&d),
                                app.selected_output_dev.as_deref(),
                                app.audio_sender.clone(),
                            );
                            app.save_prefs();
                        }
                    }
                });
            if ui.small_button("↻ Refresh").clicked() {
                app.media.refresh_sources();
            }
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Output Speakers")
                    .size(12.0)
                    .color(pal.text_dim),
            );
            egui::ComboBox::from_id_salt("out_dev")
                .selected_text(
                    app.selected_output_dev
                        .as_deref()
                        .unwrap_or("System Default"),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(app.selected_output_dev.is_none(), "System Default")
                        .clicked()
                    {
                        app.selected_output_dev = None;
                        app.media.restart_audio(
                            app.selected_input_dev.as_deref(),
                            None,
                            app.audio_sender.clone(),
                        );
                        app.save_prefs();
                    }
                    for d in app.media.output_devices.clone() {
                        if ui
                            .selectable_label(app.selected_output_dev.as_deref() == Some(&d), &d)
                            .clicked()
                        {
                            app.selected_output_dev = Some(d.clone());
                            app.media.restart_audio(
                                app.selected_input_dev.as_deref(),
                                Some(&d),
                                app.audio_sender.clone(),
                            );
                            app.save_prefs();
                        }
                    }
                });
        });

        ui.add_space(4.0);
        changed |= ui
            .add(
                egui::Slider::new(&mut app.audio_sender.bitrate_kbps, 32..=510)
                    .text("Opus Bitrate (kbps) — 510 = Studio Max"),
            )
            .changed();

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Frame Size (Latency)")
                    .size(12.0)
                    .color(pal.text_dim),
            );
            segmented_pill_frame(&pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for ms in [5u32, 10, 20] {
                        if segmented_button(
                            ui,
                            &format!("{ms} ms"),
                            app.audio_sender.frame_ms == ms,
                            &pal,
                        )
                        .clicked()
                        {
                            app.audio_sender.frame_ms = ms;
                            changed = true;
                        }
                    }
                });
            });
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Noise Cancellation")
                    .size(12.0)
                    .color(pal.text_dim),
            );
            segmented_pill_frame(&pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for mode in [DenoiseMode::Off, DenoiseMode::Rnnoise, DenoiseMode::KillaUltra] {
                        if segmented_button(
                            ui,
                            mode.label(),
                            app.audio_sender.denoise == mode,
                            &pal,
                        )
                        .clicked()
                        {
                            app.audio_sender.denoise = mode;
                            changed = true;
                        }
                    }
                });
            });
        });
    });

    ui.add_space(10.0);
    // DSP & Voice processing card
    section_card(ui, "DSP & VOICE PROCESSING", None, &pal, |ui| {
        changed |= toggle_row(
            ui,
            "Acoustic Echo Cancellation (AEC)",
            Some("Eliminates speaker & headset bleed so friends never hear themselves echoed back"),
            &mut app.audio_sender.echo_cancellation,
            &pal,
        );
        changed |= toggle_row(
            ui,
            "Stereo Audio",
            Some("Transmit full stereo image instead of mono"),
            &mut app.audio_sender.stereo,
            &pal,
        );
        changed |= toggle_row(
            ui,
            "Voice Compressor / AGC + Brickwall Limiter",
            Some("Balances quiet and loud speech automatically"),
            &mut app.audio_sender.compressor_agc,
            &pal,
        );
        changed |= toggle_row(
            ui,
            "DTX (Silence Suppression)",
            Some("Saves bandwidth during silence"),
            &mut app.audio_sender.dtx,
            &pal,
        );
        changed |= toggle_row(
            ui,
            "In-Band FEC",
            Some("Recovers dropped voice packets gracefully"),
            &mut app.audio_sender.fec,
            &pal,
        );
        changed |= toggle_row(
            ui,
            "Dual Saver Audio Layer (48 kbps)",
            Some("Lets friends on slow Wi-Fi subscribe to low-bitrate voice"),
            &mut app.audio_sender.dual_saver_layer,
            &pal,
        );
        changed |= toggle_row(
            ui,
            "Push-to-Talk Mode (Right Alt / V)",
            None,
            &mut app.audio_sender.push_to_talk,
            &pal,
        );
        ui.add_space(4.0);
        changed |= ui
            .add(
                egui::Slider::new(&mut app.audio_sender.noise_gate_db, -80.0..=-15.0)
                    .text("Noise Gate (dB)"),
            )
            .changed();
        changed |= ui
            .add(
                egui::Slider::new(&mut app.audio_sender.high_pass_hz, 0.0..=180.0)
                    .text("High-Pass Rumble Filter (Hz)"),
            )
            .changed();
        changed |= ui
            .add(
                egui::Slider::new(&mut app.audio_sender.vad_threshold, 0.05..=0.95)
                    .text("VAD Trigger Threshold"),
            )
            .changed();
        changed |= ui
            .add(
                egui::Slider::new(&mut app.audio_sender.input_gain, 0.2..=3.0)
                    .text("Input Gain"),
            )
            .changed();
    });

    if changed {
        app.audio_sender.clamp();
        app.media.update_audio_sender(app.audio_sender.clone());
        app.push_voice_state();
        app.save_prefs();
    }
}

fn show_video_sender(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let mut video_changed = false;
    let mut replay_source_changed = false;
    ui.label(
        RichText::new("120 FPS Hardware Streaming")
            .size(19.0)
            .strong()
            .color(pal.text),
    );
    ui.label(
        RichText::new("Zero-transcode GPU capture + Media Foundation NVENC/AMF/QSV + Per-App Game Audio.")
            .size(12.0)
            .color(pal.text_dim),
    );
    ui.add_space(10.0);

    section_card(ui, "Capture Source", None, &pal, |ui| {
        ui.horizontal(|ui| {
            segmented_pill_frame(&pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if segmented_button(
                        ui,
                        "Full Monitor (DXGI)",
                        !app.capture_mode_window,
                        &pal,
                    )
                    .clicked()
                    {
                        app.capture_mode_window = false;
                        video_changed = true;
                        replay_source_changed = true;
                    }
                    if segmented_button(
                        ui,
                        "Game / App Window",
                        app.capture_mode_window,
                        &pal,
                    )
                    .clicked()
                    {
                        app.capture_mode_window = true;
                        video_changed = true;
                        replay_source_changed = true;
                    }
                });
            });
            if ui.small_button("↻ Refresh").clicked() {
                app.media.refresh_sources();
            }
        });

        if app.capture_mode_window {
            let cur_title = app
                .media
                .windows
                .iter()
                .find(|w| Some(w.hwnd) == app.selected_window_hwnd)
                .map(|w| w.title.clone())
                .unwrap_or_else(|| "Select a window...".into());
            egui::ComboBox::from_id_salt("win_src")
                .width(420.0)
                .selected_text(cur_title)
                .show_ui(ui, |ui| {
                    for w in &app.media.windows {
                        let lbl = format!("{} ({}x{}, PID {})", w.title, w.width, w.height, w.pid);
                        if ui
                            .selectable_label(app.selected_window_hwnd == Some(w.hwnd), lbl)
                            .clicked()
                        {
                            app.selected_window_hwnd = Some(w.hwnd);
                            replay_source_changed = true;
                        }
                    }
                });
        } else {
            let cur_mon = app
                .media
                .monitors
                .get(app.selected_monitor_idx)
                .map(|m| m.name.clone())
                .unwrap_or_else(|| "Display 1".into());
            egui::ComboBox::from_id_salt("mon_src")
                .width(420.0)
                .selected_text(cur_mon)
                .show_ui(ui, |ui| {
                    for m in &app.media.monitors {
                        if ui
                            .selectable_label(app.selected_monitor_idx == m.index, &m.name)
                            .clicked()
                        {
                            app.selected_monitor_idx = m.index;
                            video_changed = true;
                            replay_source_changed = true;
                        }
                    }
                });
        }
    });

    ui.add_space(10.0);
    let mut replay_toggle_changed = false;
    let mut replay_len_changed = false;
    let mut replay_audio_changed = false;
    let mut save_clip_now = false;
    let (is_rec, buf_secs, target_secs, rec_backend) = app.media.replay_status();
    section_card(
        ui,
        "Instant Replay Clips",
        Some("Continuously records a rolling buffer in the background — even when you are not streaming."),
        &pal,
        |ui| {
            replay_toggle_changed |= toggle_row(
                ui,
                "Record Replay Clips",
                Some("Turn off to pause background recording and free GPU/RAM"),
                &mut app.replay_clips_enabled,
                &pal,
            );

            ui.horizontal(|ui| {
                let status_txt = if !app.replay_clips_enabled {
                    "Off".to_string()
                } else if is_rec {
                    format!(
                        "Recording · {:.1}s / {}s buffered ({rec_backend})",
                        buf_secs, target_secs
                    )
                } else {
                    format!("Armed · {}s buffer", app.clip_length_secs)
                };
                pill_badge(
                    ui,
                    &status_txt,
                    if app.replay_clips_enabled && is_rec {
                        pal.accent_soft
                    } else {
                        pal.card
                    },
                    if app.replay_clips_enabled && is_rec {
                        pal.accent
                    } else {
                        pal.text_dim
                    },
                );
            });

            ui.add_space(4.0);
            replay_len_changed |= ui
                .add(
                    egui::Slider::new(&mut app.clip_length_secs, 5..=180)
                        .suffix("s")
                        .text("Clip Length (5s – 180s)"),
                )
                .changed();

            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Length Presets").size(11.5).color(pal.text_dim));
                segmented_pill_frame(&pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (secs, lbl) in [
                            (15u32, "15s"),
                            (30, "30s"),
                            (60, "60s"),
                            (120, "2 min"),
                            (180, "3 min"),
                        ] {
                            if segmented_button(ui, lbl, app.clip_length_secs == secs, &pal)
                                .clicked()
                            {
                                app.clip_length_secs = secs;
                                replay_len_changed = true;
                            }
                        }
                    });
                });
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Clip Audio Source").size(12.0).color(pal.text_dim));
                segmented_pill_frame(&pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for src in [
                            ClipAudioSource::Desktop,
                            ClipAudioSource::Application,
                            ClipAudioSource::DesktopAndMic,
                            ClipAudioSource::ApplicationAndMic,
                        ] {
                            if segmented_button(
                                ui,
                                src.label(),
                                app.clip_audio_source == src,
                                &pal,
                            )
                            .clicked()
                            {
                                app.clip_audio_source = src;
                                replay_audio_changed = true;
                            }
                        }
                    });
                });
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        app.replay_clips_enabled,
                        egui::Button::new(
                            RichText::new(format!("Save {}s Clip Now", app.clip_length_secs))
                                .font(font_semibold(11.5))
                                .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                        )
                        .fill(pal.accent)
                        .corner_radius(CornerRadius::same(6)),
                    )
                    .clicked()
                {
                    save_clip_now = true;
                }
                ui.label(
                    RichText::new(format!(
                        "Hotkey: {}",
                        app.hotkeys.save_clip.display_label()
                    ))
                    .size(11.5)
                    .color(pal.text_dim),
                );
                if ui.small_button("Change Hotkey").clicked() {
                    app.settings_tab = SettingsTab::Hotkeys;
                }
            });
        },
    );
    if replay_toggle_changed {
        app.save_prefs();
        app.sync_replay_recorder();
        app.push_toast(if app.replay_clips_enabled {
            format!("Background replay enabled ({}s)", app.clip_length_secs)
        } else {
            "Replay clips turned off.".into()
        });
    } else if replay_len_changed {
        app.media
            .set_replay_duration_secs(app.clip_length_secs as u64);
        app.save_prefs();
    }
    if replay_audio_changed {
        app.save_prefs();
        if app.replay_clips_enabled {
            app.sync_replay_recorder();
        }
    }
    if save_clip_now {
        app.save_replay_clip();
    }

    ui.add_space(10.0);
    section_card(ui, "Quality & Codec", None, &pal, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Codec").size(12.0).color(pal.text_dim));
            segmented_pill_frame(&pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for codec in [
                        VideoCodec::Auto,
                        VideoCodec::Av1,
                        VideoCodec::Hevc,
                        VideoCodec::H264,
                        VideoCodec::KillaRaw,
                    ] {
                        if segmented_button(
                            ui,
                            codec.display_name(),
                            app.video_sender.codec == codec,
                            &pal,
                        )
                        .clicked()
                        {
                            app.video_sender.codec = codec;
                            video_changed = true;
                            replay_source_changed = true;
                        }
                    }
                });
            });
        });

        ui.horizontal(|ui| {
            ui.label(RichText::new("Resolution").size(12.0).color(pal.text_dim));
            segmented_pill_frame(&pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (w, h, lbl) in [
                        (1280u32, 720u32, "720p"),
                        (1920, 1080, "1080p"),
                        (2560, 1440, "1440p"),
                        (3840, 2160, "4K"),
                    ] {
                        if segmented_button(
                            ui,
                            lbl,
                            app.video_sender.width == w && app.video_sender.height == h,
                            &pal,
                        )
                        .clicked()
                        {
                            app.video_sender.width = w;
                            app.video_sender.height = h;
                            video_changed = true;
                            replay_source_changed = true;
                        }
                    }
                });
            });
        });

        ui.horizontal(|ui| {
            ui.label(RichText::new("Frame Rate").size(12.0).color(pal.text_dim));
            segmented_pill_frame(&pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for fps in [30u32, 60, 90, 120, 144] {
                        if segmented_button(
                            ui,
                            &format!("{fps}"),
                            app.video_sender.fps == fps,
                            &pal,
                        )
                        .clicked()
                        {
                            app.video_sender.fps = fps;
                            video_changed = true;
                            replay_source_changed = true;
                        }
                    }
                });
            });
        });

        video_changed |= ui
            .add(
                egui::Slider::new(&mut app.video_sender.bitrate_kbps, 2_000..=50_000)
                    .text("Video Bitrate (kbps)"),
            )
            .changed();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Upload Presets")
                    .size(11.0)
                    .color(pal.text_dim),
            );
            for (br, lbl) in [
                (4_000u32, "4 Mbps"),
                (6_000, "6 Mbps"),
                (10_000, "10 Mbps"),
                (20_000, "20 Mbps"),
            ] {
                let sel = app.video_sender.bitrate_kbps == br;
                let btn = egui::Button::new(RichText::new(lbl).size(10.5).color(if sel {
                    if pal.is_light {
                        Color32::WHITE
                    } else {
                        pal.bg
                    }
                } else {
                    pal.text
                }))
                .fill(if sel { pal.accent } else { pal.panel })
                .corner_radius(CornerRadius::same(255));
                if ui.add(btn).clicked() {
                    app.video_sender.bitrate_kbps = br;
                    video_changed = true;
                }
            }
        });

        ui.add_space(4.0);
        video_changed |= toggle_row(
            ui,
            "Adaptive Bitrate (ABR)",
            Some("Automatically lowers bitrate on lag or packet loss and smoothly ramps back up"),
            &mut app.video_sender.adaptive_bitrate,
            &pal,
        );
        if app.is_streaming && app.video_sender.adaptive_bitrate {
            let (abr_cur, abr_ceil) = app.media.abr_status();
            if abr_ceil > 0 {
                pill_badge(
                    ui,
                    &format!("ABR Target: {} / {} kbps", abr_cur, abr_ceil),
                    pal.accent_soft,
                    pal.accent,
                );
            }
        }
        video_changed |= toggle_row(
            ui,
            "Lossy Encoding Mode",
            Some("Higher compression & speed-biased QP for smooth 120 FPS on slower uploads"),
            &mut app.video_sender.lossy_encoding,
            &pal,
        );
        if app.video_sender.lossy_encoding {
            video_changed |= ui
                .add(
                    egui::Slider::new(&mut app.video_sender.encode_quality, 15..=100)
                        .suffix("%")
                        .text("Lossy Quality (lower = smaller packets)"),
                )
                .changed();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Lossy Presets").size(11.0).color(pal.text_dim));
                segmented_pill_frame(&pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (q, lbl) in [
                            (40u8, "Ultra Lossy"),
                            (60, "Lossy"),
                            (75, "Balanced"),
                            (90, "Crisp"),
                        ] {
                            if segmented_button(
                                ui,
                                lbl,
                                app.video_sender.encode_quality == q,
                                &pal,
                            )
                            .clicked()
                            {
                                app.video_sender.encode_quality = q;
                                video_changed = true;
                            }
                        }
                    });
                });
            });
        }
        video_changed |= toggle_row(
            ui,
            "Temporal Layering",
            Some("Lets viewers cap 120→60→30 FPS with zero transcode"),
            &mut app.video_sender.temporal_layers,
            &pal,
        );
        video_changed |= toggle_row(
            ui,
            "480p Low Simulcast Layer",
            Some("Optional low-bandwidth tier for viewers on slow Wi-Fi"),
            &mut app.video_sender.simulcast_low,
            &pal,
        );
        video_changed |= toggle_row(
            ui,
            "Per-App Game Audio",
            Some("WASAPI Process Loopback — zero friend voice echo"),
            &mut app.video_sender.capture_app_audio,
            &pal,
        );
        if app.video_sender.capture_app_audio {
            video_changed |= ui
                .add(
                    egui::Slider::new(&mut app.video_sender.app_audio_bitrate_kbps, 64..=510)
                        .text("Game Audio Opus Bitrate (kbps)"),
                )
                .changed();
        }
    });
    if video_changed {
        app.video_sender.clamp();
        app.save_prefs();
    }
    if replay_source_changed && app.replay_clips_enabled && !app.is_streaming {
        app.sync_replay_recorder();
    }

    ui.add_space(12.0);
    let btn = egui::Button::new(
        RichText::new(if app.is_streaming {
            "STOP STREAM"
        } else {
            "START / APPLY STREAM"
        })
        .size(13.0)
        .strong()
        .color(if app.is_streaming {
            Color32::WHITE
        } else if pal.is_light {
            Color32::WHITE
        } else {
            pal.bg
        }),
    )
    .fill(if app.is_streaming {
        pal.crimson
    } else {
        pal.accent
    })
    .corner_radius(CornerRadius::same(10))
    .min_size(Vec2::new(220.0, 38.0));
    if ui.add(btn).clicked() {
        app.toggle_streaming();
    }
}

fn show_participants_receiver(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.label(
        RichText::new("Per-Participant Receiver Settings")
            .size(19.0)
            .strong()
            .color(pal.text),
    );
    ui.label(
        RichText::new("Customize every friend independently: volume up to 500%, AI noise cancellation, jitter buffer & FPS cap.")
            .size(12.0)
            .color(pal.text_dim),
    );
    ui.add_space(10.0);

    let my_id = app.my_user_id.unwrap_or(0);
    let peers: Vec<_> = app.users.iter().filter(|u| u.id != my_id).cloned().collect();
    if peers.is_empty() {
        section_card(ui, "NO REMOTE PARTICIPANTS", None, &pal, |ui| {
            ui.label(
                RichText::new("No other participants connected right now.").color(pal.text_dim),
            );
        });
        return;
    }

    ui.horizontal_wrapped(|ui| {
        for p in &peers {
            let sel = app.selected_peer_for_settings == Some(p.id);
            egui::Frame::new()
                .fill(if sel { pal.accent_soft } else { pal.card })
                .stroke(Stroke::new(
                    1.0,
                    if sel { pal.accent } else { pal.border },
                ))
                .corner_radius(CornerRadius::same(255))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        draw_avatar_styled(
                            ui,
                            &p.name,
                            p.accent_color,
                            p.avatar_b64.as_deref(),
                            p.avatar_cosmetic,
                            11.0,
                            p.speaking,
                            Some(p.presence),
                            pal.card,
                            &pal,
                        );
                        if ui
                            .selectable_label(sel, RichText::new(&p.name).size(12.0))
                            .clicked()
                        {
                            app.selected_peer_for_settings = Some(p.id);
                        }
                    });
                });
        }
    });
    ui.add_space(10.0);

    let target_id = app.selected_peer_for_settings.unwrap_or(peers[0].id);
    app.selected_peer_for_settings = Some(target_id);
    let Some(peer) = peers.iter().find(|p| p.id == target_id) else {
        return;
    };

    ui.label(
        RichText::new(format!(
            "{} — Sends {} kbps {} · GPU: {}",
            peer.name,
            peer.audio_config.bitrate_kbps,
            if peer.audio_config.stereo {
                "Stereo"
            } else {
                "Mono"
            },
            peer.hw_caps.gpu_name
        ))
        .size(11.5)
        .color(pal.accent),
    );
    ui.add_space(8.0);

    let mut acfg = app.audio_rx_cfgs.get(&target_id).cloned().unwrap_or_default();
    let mut a_changed = false;
    section_card(ui, "RECEIVER AUDIO DSP", None, &pal, |ui| {
        let mut peer_pct = (acfg.volume * 100.0).round();
        if ui
            .add(
                egui::Slider::new(&mut peer_pct, 0.0..=500.0)
                    .suffix("%")
                    .text("Volume (0–500%)"),
            )
            .changed()
        {
            acfg.volume = (peer_pct / 100.0).clamp(0.0, 5.0);
            a_changed = true;
        }
        a_changed |= toggle_row(ui, "Mute Participant Locally", None, &mut acfg.muted, &pal);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Local Noise Cancellation")
                    .size(12.0)
                    .color(pal.text_dim),
            );
            segmented_pill_frame(&pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for mode in [DenoiseMode::Off, DenoiseMode::Rnnoise, DenoiseMode::KillaUltra] {
                        if segmented_button(ui, mode.label(), acfg.denoise == mode, &pal).clicked() {
                            acfg.denoise = mode;
                            a_changed = true;
                        }
                    }
                });
            });
        });
        a_changed |= ui
            .add(
                egui::Slider::new(&mut acfg.noise_gate_db, -80.0..=-15.0)
                    .text("Receiver Noise Gate (dB)"),
            )
            .changed();
        a_changed |= ui
            .add(
                egui::Slider::new(&mut acfg.high_pass_hz, 0.0..=180.0)
                    .text("Receiver High-Pass (Hz)"),
            )
            .changed();
        a_changed |= toggle_row(
            ui,
            "Receiver Voice Compressor / Leveler",
            None,
            &mut acfg.compressor,
            &pal,
        );
        a_changed |= toggle_row(ui, "Mono Downmix", None, &mut acfg.mono_downmix, &pal);
        a_changed |= ui
            .add(egui::Slider::new(&mut acfg.pan, -1.0..=1.0).text("Stereo Pan (L ↔ R)"))
            .changed();
        a_changed |= ui
            .add(egui::Slider::new(&mut acfg.jitter_ms, 5..=120).text("Audio Jitter Buffer (ms)"))
            .changed();
        a_changed |= toggle_row(
            ui,
            "Request 48 kbps Saver Layer",
            Some("Only applies if sender publishes dual audio"),
            &mut acfg.request_saver_layer,
            &pal,
        );
    });
    if a_changed {
        app.update_audio_rx(target_id, acfg);
    }

    ui.add_space(10.0);
    let mut vcfg = app.video_rx_cfgs.get(&target_id).cloned().unwrap_or_default();
    let mut v_changed = false;
    section_card(ui, "RECEIVER VIDEO STREAM", None, &pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Max FPS (SFU Temporal Cap)")
                    .size(12.0)
                    .color(pal.text_dim),
            );
            segmented_pill_frame(&pal).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for fps in [30u32, 60, 90, 120, 144] {
                        if segmented_button(ui, &format!("{fps}"), vcfg.max_fps == fps, &pal)
                            .clicked()
                        {
                            vcfg.max_fps = fps;
                            v_changed = true;
                        }
                    }
                });
            });
        });
        v_changed |= toggle_row(
            ui,
            "Prefer Low Simulcast Layer",
            Some("Saver stream tier"),
            &mut vcfg.prefer_low_layer,
            &pal,
        );
        v_changed |= toggle_row(
            ui,
            "Prefer Hardware Decoder",
            Some("NVDEC / AMF / QSV"),
            &mut vcfg.prefer_hw_decode,
            &pal,
        );
        v_changed |= ui
            .add(
                egui::Slider::new(&mut vcfg.volume, 0.0..=3.0).text("Stream Game Audio Volume"),
            )
            .changed();
        v_changed |= toggle_row(ui, "Mute Stream Game Audio", None, &mut vcfg.muted, &pal);
        v_changed |= toggle_row(
            ui,
            "Pause Stream Video",
            Some("Saves VPS egress when you only need audio"),
            &mut vcfg.paused,
            &pal,
        );
    });
    if v_changed {
        app.update_video_rx(target_id, vcfg);
    }
}

fn show_hotkeys(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.label(
        RichText::new("Customizable Global Hotkeys")
            .size(19.0)
            .strong()
            .color(pal.text),
    );
    ui.label(
        RichText::new("Every shortcut works globally across games and fullscreen apps. Click Record and press any key combo (Esc to cancel).")
            .size(12.0)
            .color(pal.text_dim),
    );
    ui.add_space(10.0);

    // Live key capture when recording a shortcut
    if let Some(target_action) = app.recording_hotkey {
        let mut captured: Option<Option<HotkeyBinding>> = None;
        ui.ctx().input(|i| {
            if i.key_pressed(egui::Key::Escape) {
                captured = Some(None);
                return;
            }
            for ev in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = ev
                {
                    if let Some(key_name) = egui_key_to_name(*key) {
                        captured = Some(Some(HotkeyBinding::new(
                            modifiers.ctrl || modifiers.command,
                            modifiers.shift,
                            modifiers.alt,
                            key_name,
                        )));
                        break;
                    }
                }
            }
        });
        if let Some(result) = captured {
            app.recording_hotkey = None;
            if let Some(binding) = result {
                let lbl = binding.display_label();
                app.hotkeys.set(target_action, binding);
                app.reapply_hotkeys();
                app.push_toast(format!("Bound {} -> {lbl}", target_action.label()));
            }
        }
    }

    section_card(ui, "KEYBINDINGS", None, &pal, |ui| {
        for &action in HotkeyAction::all() {
            let is_rec = app.recording_hotkey == Some(action);
            let cur_lbl = app.hotkeys.get(action).display_label();

            egui::Frame::new()
                .fill(if is_rec { pal.accent_soft } else { pal.panel })
                .stroke(Stroke::new(
                    1.0,
                    if is_rec { pal.accent } else { pal.border },
                ))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(action.label())
                                    .size(13.0)
                                    .strong()
                                    .color(pal.text),
                            );
                            ui.label(
                                RichText::new(action.description())
                                    .size(11.0)
                                    .color(pal.text_dim),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Clear").size(11.0).color(pal.text_dim),
                                    )
                                    .fill(pal.card)
                                    .stroke(Stroke::new(1.0, pal.border))
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                app.recording_hotkey = None;
                                app.hotkeys.set(action, HotkeyBinding::unbound());
                                app.reapply_hotkeys();
                            }

                            let rec_btn = egui::Button::new(
                                RichText::new(if is_rec {
                                    "Press keys... (Esc)"
                                } else {
                                    "Record Key"
                                })
                                .size(11.0)
                                .strong()
                                .color(if is_rec {
                                    if pal.is_light {
                                        Color32::WHITE
                                    } else {
                                        pal.bg
                                    }
                                } else {
                                    pal.text
                                }),
                            )
                            .fill(if is_rec { pal.accent } else { pal.card })
                            .stroke(Stroke::new(
                                1.0,
                                if is_rec { pal.accent } else { pal.border },
                            ))
                            .corner_radius(CornerRadius::same(8));
                            if ui.add(rec_btn).clicked() {
                                app.recording_hotkey = if is_rec { None } else { Some(action) };
                            }

                            pill_badge(
                                ui,
                                &cur_lbl,
                                if app.hotkeys.get(action).enabled {
                                    pal.card
                                } else {
                                    pal.bg
                                },
                                if app.hotkeys.get(action).enabled {
                                    pal.accent
                                } else {
                                    pal.text_dim
                                },
                            );
                        });
                    });
                });
            ui.add_space(6.0);
        }

        ui.add_space(4.0);
        if ui
            .add(
                egui::Button::new(
                    RichText::new("Reset All Hotkeys to Defaults")
                        .size(11.5)
                        .color(pal.text),
                )
                .fill(pal.panel)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(8)),
            )
            .clicked()
        {
            app.recording_hotkey = None;
            app.hotkeys = HotkeyConfig::default();
            app.reapply_hotkeys();
            app.push_toast("Hotkeys reset to defaults!");
        }
    });
}

fn draw_meter_bar(
    ui: &mut egui::Ui,
    title: &str,
    right_text: &str,
    frac: f32,
    pal: &KillaPalette,
) {
    let frac = frac.clamp(0.0, 1.0);
    let col = if frac >= 0.85 {
        pal.crimson
    } else if frac >= 0.65 {
        pal.warn
    } else {
        pal.accent
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(12.0).strong().color(pal.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(right_text).monospace().size(11.5).color(col));
        });
    });
    ui.add_space(3.0);
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 9.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(255), pal.bg);
    if frac > 0.005 {
        let mut fill = rect;
        fill.set_width((rect.width() * frac).max(6.0));
        p.rect_filled(fill, CornerRadius::same(255), col);
    }
}

fn format_kbps_human(kbps: u64) -> String {
    if kbps >= 1000 {
        format!("{:.2} Mbps", kbps as f64 / 1000.0)
    } else {
        format!("{kbps} kbps")
    }
}

fn format_uptime(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if d > 0 {
        format!("{d}d {h}h {m}m")
    } else if h > 0 {
        format!("{h}h {m}m {s}s")
    } else {
        format!("{m}m {s}s")
    }
}

fn show_server_monitor(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let st = app.server_stats.clone();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Live VPS Server Monitor")
                .size(19.0)
                .strong()
                .color(pal.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            pill_badge(
                ui,
                &format!("Uptime {}", format_uptime(st.uptime_secs)),
                pal.accent_soft,
                pal.accent,
            );
        });
    });
    ui.label(
        RichText::new("Real-time CPU, RAM, Swap, Disk storage, and Internet bandwidth streamed every 2 seconds from your VPS.")
            .size(12.0)
            .color(pal.text_dim),
    );
    ui.add_space(10.0);

    // 0. Server Profile Picture card
    let mut pick_srv_icon = false;
    let mut clear_srv_icon = false;
    section_card(
        ui,
        "Server Profile Picture",
        Some("Displayed in everyone's server rail and header — synced across Desktop and Android."),
        &pal,
        |ui| {
            ui.horizontal(|ui| {
                let (srect, _) = ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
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
                    srect,
                    app.server_icon_b64.as_deref(),
                    if initials.is_empty() { "KK" } else { &initials },
                    pal.card,
                    pal.text,
                    10,
                );
                ui.painter().rect_stroke(
                    srect,
                    CornerRadius::same(10),
                    Stroke::new(1.0, pal.border_strong),
                    egui::StrokeKind::Inside,
                );
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(&app.server_name)
                            .font(font_semibold(14.0))
                            .color(pal.text),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Upload Server Picture")
                                        .font(font_semibold(11.5))
                                        .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                                )
                                .fill(pal.accent)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            pick_srv_icon = true;
                        }
                        if app.server_icon_b64.is_some()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Remove")
                                            .size(11.5)
                                            .color(pal.text_dim),
                                    )
                                    .fill(pal.card)
                                    .stroke(Stroke::new(1.0, pal.border))
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .clicked()
                        {
                            clear_srv_icon = true;
                        }
                    });
                });
            });
        },
    );
    if pick_srv_icon {
        app.pick_and_upload_server_icon();
    }
    if clear_srv_icon {
        app.clear_server_icon();
    }
    ui.add_space(10.0);

    // 1. CPU & Memory card
    section_card(ui, "COMPUTE & MEMORY", None, &pal, |ui| {
        let cpu_frac = (st.cpu_usage_pct / 100.0).clamp(0.0, 1.0);
        draw_meter_bar(
            ui,
            "CPU Usage",
            &format!(
                "{:.1}%  ·  {} cores  ·  load {:.2}",
                st.cpu_usage_pct,
                st.cpu_cores.max(1),
                st.load_avg_1m
            ),
            cpu_frac,
            &pal,
        );
        ui.add_space(10.0);

        if st.ram_total_bytes > 0 {
            let ram_frac = (st.ram_used_bytes as f64 / st.ram_total_bytes as f64) as f32;
            draw_meter_bar(
                ui,
                "RAM Memory",
                &format!(
                    "{} / {}  ({:.1}%)",
                    crate::theme::format_quota_bytes(st.ram_used_bytes),
                    crate::theme::format_quota_bytes(st.ram_total_bytes),
                    ram_frac * 100.0
                ),
                ram_frac,
                &pal,
            );
        } else {
            ui.label(
                RichText::new("Waiting for Linux VPS memory telemetry...")
                    .size(11.5)
                    .color(pal.text_dim),
            );
        }

        if st.swap_total_bytes > 0 {
            ui.add_space(10.0);
            let swap_frac = (st.swap_used_bytes as f64 / st.swap_total_bytes as f64) as f32;
            draw_meter_bar(
                ui,
                "Swap Space",
                &format!(
                    "{} / {}  ({:.1}%)",
                    crate::theme::format_quota_bytes(st.swap_used_bytes),
                    crate::theme::format_quota_bytes(st.swap_total_bytes),
                    swap_frac * 100.0
                ),
                swap_frac,
                &pal,
            );
        }
    });

    ui.add_space(10.0);

    // 2. Storage card
    section_card(ui, "STORAGE (ROOT DISK /)", None, &pal, |ui| {
        if st.disk_total_bytes > 0 {
            let disk_frac = (st.disk_used_bytes as f64 / st.disk_total_bytes as f64) as f32;
            let free_b = st.disk_total_bytes.saturating_sub(st.disk_used_bytes);
            draw_meter_bar(
                ui,
                "Disk Used",
                &format!(
                    "{} / {}  ({:.1}% · {} free)",
                    crate::theme::format_quota_bytes(st.disk_used_bytes),
                    crate::theme::format_quota_bytes(st.disk_total_bytes),
                    disk_frac * 100.0,
                    crate::theme::format_quota_bytes(free_b)
                ),
                disk_frac,
                &pal,
            );
        } else {
            ui.label(
                RichText::new("Disk storage metrics appear automatically on Linux VPS hosts.")
                    .size(11.5)
                    .color(pal.text_dim),
            );
        }
    });

    ui.add_space(10.0);

    // 3. Internet & QUIC SFU Bandwidth card
    section_card(ui, "INTERNET & QUIC SFU TRAFFIC", None, &pal, |ui| {
        let kv = |ui: &mut egui::Ui, k: &str, v: String, col: Color32| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(k).size(12.0).color(pal.text_dim));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(v).monospace().size(12.0).strong().color(col));
                });
            });
        };
        kv(
            ui,
            "VPS Total Internet (NIC)",
            format!(
                "↓ {}   /   ↑ {}",
                format_kbps_human(st.net_rx_kbps),
                format_kbps_human(st.net_tx_kbps)
            ),
            pal.accent,
        );
        ui.add_space(4.0);
        kv(
            ui,
            "Killa SFU Media Relay",
            format!(
                "↓ {}   /   ↑ {}",
                format_kbps_human(st.ingress_kbps),
                format_kbps_human(st.egress_kbps)
            ),
            pal.text,
        );
        ui.add_space(4.0);
        kv(
            ui,
            "SFU Packet Forwarding",
            format!(
                "{} pps forwarded  ·  {} pps temporal-saved",
                st.forwarded_packets_per_sec, st.dropped_temporal_packets_per_sec
            ),
            pal.text_dim,
        );
        ui.add_space(4.0);
        kv(
            ui,
            "Active Clients & Streams",
            format!(
                "{} users online  ·  {} live streams  ·  RTT {:.0} ms",
                st.connected_users, st.active_streams, app.rtt_ms
            ),
            pal.text,
        );

        ui.add_space(10.0);
        let q_max = st.month_quota_bytes.max(10240 * 1024 * 1024 * 1024);
        let q_frac = (st.month_egress_bytes as f64 / q_max as f64) as f32;
        draw_meter_bar(
            ui,
            "Monthly Egress Quota",
            &format!(
                "{} / {:.0} GB  ({:.2}%)",
                crate::theme::format_quota_bytes(st.month_egress_bytes),
                q_max as f64 / (1024.0 * 1024.0 * 1024.0),
                q_frac * 100.0
            ),
            q_frac,
            &pal,
        );
    });
}

fn show_hardware(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.label(
        RichText::new("GPU & Codec Auto-Discovery")
            .size(19.0)
            .strong()
            .color(pal.text),
    );
    ui.add_space(8.0);

    section_card(ui, "DETECTED HARDWARE", None, &pal, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(&app.media.hw_caps.gpu_name)
                    .size(15.0)
                    .strong()
                    .color(pal.text),
            );
            pill_badge(ui, &app.media.hw_caps.adapter_vendor, pal.panel, pal.text_dim);
            pill_badge(
                ui,
                &format!(
                    "Best Encode: {}",
                    app.media.hw_caps.best_encode_codec().display_name()
                ),
                pal.accent_soft,
                pal.accent,
            );
        });
    });

    ui.add_space(10.0);
    section_card(ui, "CODEC MATRIX", None, &pal, |ui| {
        egui::Grid::new("hw_table")
            .striped(true)
            .spacing(Vec2::new(22.0, 10.0))
            .show(ui, |ui| {
                ui.label(RichText::new("CODEC").size(10.5).strong().color(pal.text_dim));
                ui.label(RichText::new("HW ENC").size(10.5).strong().color(pal.text_dim));
                ui.label(RichText::new("HW DEC").size(10.5).strong().color(pal.text_dim));
                ui.label(RichText::new("ENCODER").size(10.5).strong().color(pal.text_dim));
                ui.label(RichText::new("DECODER").size(10.5).strong().color(pal.text_dim));
                ui.end_row();

                for c in &app.media.hw_caps.codecs {
                    ui.label(RichText::new(c.codec.display_name()).strong().size(12.5));
                    pill_badge(
                        ui,
                        if c.hw_encode { "YES" } else { "NO" },
                        if c.hw_encode { pal.accent_soft } else { pal.panel },
                        if c.hw_encode { pal.accent } else { pal.text_dim },
                    );
                    pill_badge(
                        ui,
                        if c.hw_decode { "YES" } else { "NO" },
                        if c.hw_decode { pal.accent_soft } else { pal.panel },
                        if c.hw_decode { pal.accent } else { pal.text_dim },
                    );
                    ui.label(
                        RichText::new(c.encoder_name.as_deref().unwrap_or("—"))
                            .size(11.5)
                            .color(pal.text_dim),
                    );
                    ui.label(
                        RichText::new(c.decoder_name.as_deref().unwrap_or("—"))
                            .size(11.5)
                            .color(pal.text_dim),
                    );
                    ui.end_row();
                }
            });
    });
}

fn show_security_theme(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.label(
        RichText::new("Profile, Cosmetics & Appearance")
            .font(font_bold(20.0))
            .color(pal.text),
    );
    ui.add_space(10.0);

    // Profile Picture & Icon Cosmetics Studio (live synced to server & cross-server!)
    let mut pick_my_pfp = false;
    let mut clear_my_pfp = false;
    let mut chosen_cosmetic: Option<AvatarCosmetic> = None;
    let mut pfp_color_changed = false;
    section_card(
        ui,
        "Profile & Icon Cosmetics",
        Some("Upload a croppable photo or animated GIF and choose an avatar frame — synced across Desktop and Android."),
        &pal,
        |ui| {
            ui.horizontal(|ui| {
                draw_avatar_styled(
                    ui,
                    &app.username,
                    app.my_accent,
                    app.my_avatar_b64.as_deref(),
                    app.my_avatar_cosmetic,
                    32.0,
                    false,
                    Some(app.effective_presence),
                    pal.panel,
                    &pal,
                );
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(&app.username)
                            .font(font_semibold(15.0))
                            .color(pal.text),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Active frame: {}",
                            app.my_avatar_cosmetic.label()
                        ))
                        .size(11.5)
                        .color(pal.text_dim),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Upload Picture")
                                        .font(font_semibold(11.5))
                                        .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
                                )
                                .fill(pal.accent)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            pick_my_pfp = true;
                        }
                        if app.my_avatar_b64.is_some()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Remove")
                                            .size(11.5)
                                            .color(pal.text_dim),
                                    )
                                    .fill(pal.card)
                                    .stroke(Stroke::new(1.0, pal.border))
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .clicked()
                        {
                            clear_my_pfp = true;
                        }
                        ui.label(RichText::new("Badge color").size(11.0).color(pal.text_dim));
                        pfp_color_changed |= ui
                            .color_edit_button_srgb(&mut app.ui_custom.avatar_rgb)
                            .changed();
                    });
                });
            });

            ui.add_space(10.0);
            ui.label(
                RichText::new("Icon Frame")
                    .font(font_semibold(11.0))
                    .color(pal.text_dim),
            );
            ui.add_space(4.0);
            let cols = ((ui.available_width() / 140.0).floor() as usize).clamp(2, 5);
            let card_w = ((ui.available_width() - (cols.saturating_sub(1) as f32) * 8.0) / cols as f32)
                .clamp(112.0, 152.0);
            let all_cos = AvatarCosmetic::all();
            for row in all_cos.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    for &cos in row {
                        let selected = app.my_avatar_cosmetic == cos;
                        let (card_rect, card_resp) =
                            ui.allocate_exact_size(Vec2::new(card_w, 84.0), Sense::click());
                        let p = ui.painter();
                        p.rect_filled(
                            card_rect,
                            CornerRadius::same(8),
                            if selected {
                                pal.card_hover
                            } else if card_resp.hovered() {
                                pal.card_hover
                            } else {
                                pal.card
                            },
                        );
                        p.rect_stroke(
                            card_rect,
                            CornerRadius::same(8),
                            Stroke::new(
                                if selected { 1.5 } else { 1.0 },
                                if selected { pal.accent } else { pal.border },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        let av_rect = egui::Rect::from_center_size(
                            egui::Pos2::new(card_rect.center().x, card_rect.top() + 33.0),
                            Vec2::splat(52.0),
                        );
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(av_rect)
                                .layout(egui::Layout::centered_and_justified(
                                    egui::Direction::TopDown,
                                )),
                        );
                        let av_r = draw_avatar_styled(
                            &mut child,
                            &app.username,
                            app.my_accent,
                            app.my_avatar_b64.as_deref(),
                            cos,
                            17.5,
                            false,
                            None,
                            if selected { pal.card_hover } else { pal.card },
                            &pal,
                        );
                        ui.painter().text(
                            egui::Pos2::new(card_rect.center().x, card_rect.bottom() - 13.0),
                            egui::Align2::CENTER_CENTER,
                            cos.label(),
                            if selected {
                                font_semibold(11.0)
                            } else {
                                egui::FontId::proportional(11.0)
                            },
                            if selected { pal.text } else { pal.text_dim },
                        );
                        if card_resp.clicked() || av_r.clicked() {
                            chosen_cosmetic = Some(cos);
                        }
                    }
                });
                ui.add_space(6.0);
            }
        },
    );
    if pick_my_pfp {
        app.pick_and_upload_my_avatar();
    }
    if clear_my_pfp {
        app.clear_my_avatar();
    }
    if let Some(cos) = chosen_cosmetic {
        app.set_my_cosmetic(cos);
        app.push_toast(format!("Equipped {} cosmetic!", cos.label()));
    }
    if pfp_color_changed {
        app.push_avatar_color();
    }
    ui.add_space(10.0);

    let mut e2ee_changed = false;
    section_card(ui, "End-to-End Encryption", None, &pal, |ui| {
        e2ee_changed |= toggle_row(
            ui,
            "Encrypt Voice, 120 FPS Video & Chat",
            Some("X25519 + HKDF-SHA256 + ChaCha20-Poly1305 — VPS only sees a 24-byte routing header"),
            &mut app.e2ee_enabled,
            &pal,
        );
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(pal.bg)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Safety Key  : {}",
                        app.identity_keys.safety_fingerprint()
                    ))
                    .monospace()
                    .size(11.0)
                    .color(pal.accent),
                );
                if let Some(rc) = &app.room_cipher {
                    ui.label(
                        RichText::new(format!(
                            "Room Epoch  : #{} ({})",
                            rc.epoch(),
                            rc.fingerprint()
                        ))
                        .monospace()
                        .size(11.0)
                        .color(pal.text_dim),
                    );
                }
            });
    });
    if e2ee_changed {
        app.sync_media_runtime();
        app.save_prefs();
    }

    ui.add_space(10.0);
    // 8 Built-in + Custom Theme swatch cards
    section_card(
        ui,
        "Color Themes",
        Some("Choose a calibrated dark or light palette, or customize your own below."),
        &pal,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                for &preset in ThemePreset::all() {
                    let swatch = KillaPalette::for_preset_with_custom(preset, &app.ui_custom);
                    let sel = app.theme == preset;
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(186.0, 56.0), Sense::click());
                    let p = ui.painter();
                    p.rect_filled(
                        rect,
                        CornerRadius::same(8),
                        if sel { pal.card_hover } else { pal.card },
                    );
                    p.rect_stroke(
                        rect,
                        CornerRadius::same(8),
                        Stroke::new(
                            if sel { 1.5 } else { 1.0 },
                            if sel { pal.accent } else { pal.border },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    let dots = [swatch.bg, swatch.panel, swatch.accent, swatch.crimson];
                    for (i, col) in dots.iter().enumerate() {
                        let cx = rect.left() + 18.0 + i as f32 * 17.0;
                        let cy = rect.top() + 19.0;
                        p.circle_filled(egui::Pos2::new(cx, cy), 6.0, *col);
                        p.circle_stroke(
                            egui::Pos2::new(cx, cy),
                            6.0,
                            Stroke::new(0.8, Color32::from_white_alpha(32)),
                        );
                    }
                    p.text(
                        egui::Pos2::new(rect.left() + 12.0, rect.bottom() - 14.0),
                        egui::Align2::LEFT_CENTER,
                        preset_label(preset),
                        if sel { font_semibold(11.5) } else { egui::FontId::proportional(11.5) },
                        if sel { pal.text } else { pal.text_dim },
                    );
                    if resp.clicked() {
                        app.set_theme(preset, ui.ctx());
                    }
                }
            });
        },
    );

    ui.add_space(10.0);
    // Live UI Customization card
    let mut ui_changed = false;
    let mut avatar_changed = false;
    section_card(
        ui,
        "Interface Customization",
        Some("Adjust corner radius, density, sidebar width, and custom colors."),
        &pal,
        |ui| {
            ui_changed |= toggle_row(
                ui,
                "Override Accent Color",
                Some("Use your own accent color on top of any theme preset"),
                &mut app.ui_custom.custom_accent_override,
                &pal,
            );
            ui.horizontal_wrapped(|ui| {
                if app.ui_custom.custom_accent_override || app.theme == ThemePreset::Custom {
                    ui.label(RichText::new("Accent:").size(11.5).color(pal.text_dim));
                    ui_changed |= ui
                        .color_edit_button_srgb(&mut app.ui_custom.custom_accent_rgb)
                        .changed();
                }
                if app.theme == ThemePreset::Custom {
                    ui.label(RichText::new("Background:").size(11.5).color(pal.text_dim));
                    ui_changed |= ui
                        .color_edit_button_srgb(&mut app.ui_custom.custom_bg_rgb)
                        .changed();
                    ui.label(RichText::new("Panel:").size(11.5).color(pal.text_dim));
                    ui_changed |= ui
                        .color_edit_button_srgb(&mut app.ui_custom.custom_panel_rgb)
                        .changed();
                    ui.label(RichText::new("Danger:").size(11.5).color(pal.text_dim));
                    ui_changed |= ui
                        .color_edit_button_srgb(&mut app.ui_custom.custom_crimson_rgb)
                        .changed();
                }
                ui.label(RichText::new("Your Avatar Color:").size(11.5).color(pal.text_dim));
                avatar_changed |= ui
                    .color_edit_button_srgb(&mut app.ui_custom.avatar_rgb)
                    .changed();
            });

            ui.add_space(4.0);
            ui_changed |= ui
                .add(
                    egui::Slider::new(&mut app.ui_custom.corner_radius, 4..=18)
                        .text("Corner Radius (px)"),
                )
                .changed();
            ui_changed |= ui
                .add(
                    egui::Slider::new(&mut app.ui_custom.sidebar_width, 220.0..=300.0)
                        .text("Sidebar Width (px)"),
                )
                .changed();

            ui.horizontal(|ui| {
                ui.label(RichText::new("UI Density").size(12.0).color(pal.text_dim));
                segmented_pill_frame(&pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for d in [
                            UiDensity::Compact,
                            UiDensity::Comfortable,
                            UiDensity::Spacious,
                        ] {
                            if segmented_button(ui, d.label(), app.ui_custom.density == d, &pal)
                                .clicked()
                            {
                                app.ui_custom.density = d;
                                ui_changed = true;
                            }
                        }
                    });
                });
            });

            ui_changed |= toggle_row(
                ui,
                "Ambient Background Glow",
                Some("Soft radial glow behind the Connect screen"),
                &mut app.ui_custom.ambient_glow,
                &pal,
            );

            if ui.small_button("↻ Reset Customization").clicked() {
                app.ui_custom = UiCustomization::default();
                ui_changed = true;
                avatar_changed = true;
            }
        },
    );
    if ui_changed {
        app.apply_appearance(ui.ctx());
        app.save_prefs();
    }
    if avatar_changed {
        app.push_avatar_color();
    }

    ui.add_space(10.0);
    // Presence, Game Rich Presence & Spotify Plugin card
    let mut act_changed = false;
    section_card(
        ui,
        "Presence, Game Activity & Spotify",
        Some("Read-only local Windows game and Spotify detection — anti-cheat safe, no API key needed."),
        &pal,
        |ui| {
            act_changed |= ui
                .add(
                    egui::Slider::new(&mut app.auto_away_minutes, 1..=60)
                        .text("Auto-Away after idle (minutes, when Online)"),
                )
                .changed();
            act_changed |= toggle_row(
                ui,
                "Show Current Game Activity (Discord Rich Presence)",
                Some("Automatically detects running games and shows them to friends"),
                &mut app.share_game_activity,
                &pal,
            );
            let detected_game = app
                .local_activity
                .detected_game
                .as_deref()
                .unwrap_or("None detected");
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Detected Game: {detected_game}"))
                        .size(11.5)
                        .color(if app.local_activity.detected_game.is_some() {
                            pal.accent
                        } else {
                            pal.text_dim
                        }),
                );
                ui.label(RichText::new("Custom Override:").size(11.0).color(pal.text_dim));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.custom_game_override)
                            .desired_width(180.0)
                            .hint_text("Optional game title..."),
                    )
                    .changed()
                {
                    act_changed = true;
                }
            });

            ui.add_space(6.0);
            act_changed |= toggle_row(
                ui,
                "Spotify Plugin (Now Playing + Sidebar Mini-Player)",
                Some("Shows your live Spotify track to friends and adds Prev/Play/Next controls"),
                &mut app.share_spotify_activity,
                &pal,
            );
            ui.horizontal(|ui| {
                let sp_txt = if app.local_activity.spotify_playing {
                    format!(
                        "Spotify: {} — {}",
                        app.local_activity.spotify_track.as_deref().unwrap_or("Playing"),
                        app.local_activity.spotify_artist.as_deref().unwrap_or("")
                    )
                } else if app.local_activity.spotify_running {
                    "Spotify: Running (Paused)".to_string()
                } else {
                    "Spotify: Not running".to_string()
                };
                ui.label(
                    RichText::new(sp_txt)
                        .size(11.5)
                        .color(if app.local_activity.spotify_playing {
                            Color32::from_rgb(29, 185, 84)
                        } else {
                            pal.text_dim
                        }),
                );
                if ui.small_button("⏮").clicked() {
                    send_spotify_media_cmd(SpotifyMediaCmd::Prev);
                }
                if ui.small_button("⏯").clicked() {
                    send_spotify_media_cmd(SpotifyMediaCmd::PlayPause);
                }
                if ui.small_button("⏭").clicked() {
                    send_spotify_media_cmd(SpotifyMediaCmd::Next);
                }
            });
        },
    );
    if act_changed {
        app.save_prefs();
        app.push_presence_if_needed(true);
    }

    ui.add_space(10.0);
    // Display Renderer (Anti-Flicker OpenGL vs DirectX 12)
    let mut renderer_changed = false;
    let mut restart_now = false;
    section_card(
        ui,
        "Display Renderer (Anti-Flicker)",
        Some("OpenGL eliminates Windows 11 / NVIDIA G-Sync & MPO mouse-move screen flickering."),
        &pal,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                segmented_pill_frame(&pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if segmented_button(
                            ui,
                            "OpenGL (Anti-Flicker · Recommended)",
                            !app.use_wgpu_renderer,
                            &pal,
                        )
                        .clicked()
                        {
                            app.use_wgpu_renderer = false;
                            renderer_changed = true;
                        }
                        if segmented_button(
                            ui,
                            "DirectX 12 (wgpu)",
                            app.use_wgpu_renderer,
                            &pal,
                        )
                        .clicked()
                        {
                            app.use_wgpu_renderer = true;
                            renderer_changed = true;
                        }
                    });
                });
                if ui.small_button("Restart App to Apply").clicked() {
                    restart_now = true;
                }
            });
        },
    );
    if renderer_changed {
        app.save_prefs();
        app.push_toast("Renderer preference saved — click Restart App to Apply.");
    }
    if restart_now {
        app.restart_app();
    }

    ui.add_space(10.0);
    // Auto-updater & debug log
    section_card(ui, "Updates & Diagnostics", None, &pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Installed: v{}", crate::updater::CURRENT_VERSION))
                    .monospace()
                    .size(11.5)
                    .color(pal.text),
            );
            ui.label(RichText::new("Repo:").size(11.5).color(pal.text_dim));
            if ui
                .add(
                    egui::TextEdit::singleline(&mut app.update_repo)
                        .desired_width(210.0)
                        .hint_text("owner/repo"),
                )
                .changed()
            {
                app.save_prefs();
            }
            let chk_btn = egui::Button::new(
                RichText::new("↻ Check for Updates")
                    .size(11.5)
                    .strong()
                    .color(if pal.is_light { Color32::WHITE } else { pal.bg }),
            )
            .fill(pal.accent)
            .corner_radius(CornerRadius::same(8));
            if ui.add(chk_btn).clicked() {
                app.trigger_manual_update_check();
            }
        });

        match app.updater.state() {
            crate::updater::UpdateState::Checking => {
                ui.label(
                    RichText::new("Checking GitHub Releases...")
                        .size(11.0)
                        .color(pal.text_dim),
                );
            }
            crate::updater::UpdateState::UpToDate(v) => {
                ui.label(
                    RichText::new(format!("✓ Up to date (v{v})"))
                        .size(11.0)
                        .color(pal.accent),
                );
            }
            crate::updater::UpdateState::Available(rel) => {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Update v{} ready!", rel.version))
                            .size(11.5)
                            .strong()
                            .color(pal.accent),
                    );
                    if ui.button("Download & Restart").clicked() {
                        app.install_update_and_restart(rel);
                    }
                });
            }
            crate::updater::UpdateState::Error(e) => {
                ui.label(
                    RichText::new(format!("Update check error: {e}"))
                        .size(11.0)
                        .color(pal.crimson),
                );
                let releases_url = format!(
                    "https://github.com/{}/releases/latest",
                    app.effective_update_repo()
                );
                ui.hyperlink_to(
                    RichText::new("Open GitHub Releases")
                        .size(11.0)
                        .color(pal.accent),
                    releases_url,
                );
            }
            _ => {}
        }

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let log_str = app.log_file_path.display().to_string();
            ui.label(
                RichText::new(format!("Log: {log_str}"))
                    .monospace()
                    .size(10.0)
                    .color(pal.text_dim),
            );
            if ui.small_button("Copy Path").clicked() {
                ui.ctx().copy_text(log_str);
                app.push_toast("Copied debug log path!");
            }
        });
    });

    ui.add_space(12.0);
    if !app.auth_email.is_empty() {
        ui.label(
            RichText::new(format!(
                "Signed in as {} ({})",
                app.username, app.auth_email
            ))
            .size(12.0)
            .color(pal.text_dim),
        );
        ui.add_space(6.0);
    }
    ui.horizontal(|ui| {
        if ui
            .add(
                egui::Button::new(
                    RichText::new("Disconnect")
                        .strong()
                        .color(pal.text),
                )
                .fill(pal.card)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(CornerRadius::same(10))
                .min_size(Vec2::new(140.0, 36.0)),
            )
            .clicked()
        {
            app.disconnect();
        }
        if ui
            .add(
                egui::Button::new(
                    RichText::new("Sign Out")
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(pal.crimson)
                .corner_radius(CornerRadius::same(10))
                .min_size(Vec2::new(140.0, 36.0)),
            )
            .clicked()
        {
            app.sign_out();
        }
    });
}
