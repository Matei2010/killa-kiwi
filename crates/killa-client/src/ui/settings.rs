use egui::{CornerRadius, RichText, ScrollArea, Stroke, Vec2};
use killa_protocol::{DenoiseMode, ThemePreset, VideoCodec};

use crate::app::KillaApp;
use crate::theme::{pill_badge, preset_label};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    AudioSender,
    VideoSender,
    Participants,
    Hardware,
    SecurityAndTheme,
}

pub fn show(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.horizontal(|ui| {
        for (tab, label) in [
            (SettingsTab::AudioSender, "🎙 Audio (Sender)"),
            (SettingsTab::VideoSender, "🖥 Video (120fps)"),
            (SettingsTab::Participants, "👥 Participants (Receiver)"),
            (SettingsTab::Hardware, "🧩 GPU & Codecs"),
            (SettingsTab::SecurityAndTheme, "🔒 E2EE & Theme"),
        ] {
            let sel = app.settings_tab == tab;
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(label)
                            .strong()
                            .color(if sel { pal.bg } else { pal.text }),
                    )
                    .fill(if sel { pal.accent } else { pal.card }),
                )
                .clicked()
            {
                app.settings_tab = tab;
            }
        }
    });
    ui.separator();

    ScrollArea::vertical().show(ui, |ui| {
        match app.settings_tab {
            SettingsTab::AudioSender => show_audio_sender(app, ui),
            SettingsTab::VideoSender => show_video_sender(app, ui),
            SettingsTab::Participants => show_participants_receiver(app, ui),
            SettingsTab::Hardware => show_hardware(app, ui),
            SettingsTab::SecurityAndTheme => show_security_theme(app, ui),
        }
    });
}

fn show_audio_sender(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    let mut changed = false;

    ui.heading("Studio Audio & Noise Cancellation (Sender)");
    ui.label(
        RichText::new("48 kHz pure-Rust Opus up to 510 kbps stereo + RNNoise / Killa Ultra AI denoiser.")
            .color(pal.text_dim),
    );
    ui.add_space(10.0);

    // Live mic meter + loopback test
    let meter = app.media.mic_meter();
    egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("LIVE MIC METER").strong().size(11.0));
                pill_badge(
                    ui,
                    if meter.gate_open { "GATE OPEN" } else { "GATE CLOSED" },
                    if meter.gate_open { pal.accent_dim } else { pal.panel },
                    if meter.gate_open { pal.accent } else { pal.text_dim },
                );
                ui.label(
                    RichText::new(format!(
                        "RMS {:.1} dB · Peak {:.1} dB · VAD {:.0}%",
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
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(4), pal.bg);
            let mut fill = rect;
            fill.set_width(rect.width() * norm);
            ui.painter().rect_filled(fill, CornerRadius::same(4), pal.accent);

            ui.add_space(6.0);
            if ui
                .checkbox(&mut app.mic_loopback_test, "🎧 Live Mic Loopback Test (hear your own post-DSP / post-Opus voice)")
                .changed()
            {
                app.media.set_loopback_test(app.mic_loopback_test);
            }
        });

    ui.add_space(12.0);
    // Input / Output device pickers
    ui.horizontal(|ui| {
        ui.label("Input Mic:");
        egui::ComboBox::from_id_salt("in_dev")
            .selected_text(app.selected_input_dev.as_deref().unwrap_or("System Default"))
            .show_ui(ui, |ui| {
                if ui.selectable_label(app.selected_input_dev.is_none(), "System Default").clicked() {
                    app.selected_input_dev = None;
                    app.media.restart_audio(None, app.selected_output_dev.as_deref(), app.audio_sender.clone());
                }
                for d in app.media.input_devices.clone() {
                    if ui.selectable_label(app.selected_input_dev.as_deref() == Some(&d), &d).clicked() {
                        app.selected_input_dev = Some(d.clone());
                        app.media.restart_audio(Some(&d), app.selected_output_dev.as_deref(), app.audio_sender.clone());
                    }
                }
            });
        if ui.small_button("↻ Refresh").clicked() {
            app.media.refresh_sources();
        }
    });
    ui.horizontal(|ui| {
        ui.label("Output Speakers:");
        egui::ComboBox::from_id_salt("out_dev")
            .selected_text(app.selected_output_dev.as_deref().unwrap_or("System Default"))
            .show_ui(ui, |ui| {
                if ui.selectable_label(app.selected_output_dev.is_none(), "System Default").clicked() {
                    app.selected_output_dev = None;
                    app.media.restart_audio(app.selected_input_dev.as_deref(), None, app.audio_sender.clone());
                }
                for d in app.media.output_devices.clone() {
                    if ui.selectable_label(app.selected_output_dev.as_deref() == Some(&d), &d).clicked() {
                        app.selected_output_dev = Some(d.clone());
                        app.media.restart_audio(app.selected_input_dev.as_deref(), Some(&d), app.audio_sender.clone());
                    }
                }
            });
    });

    ui.add_space(10.0);
    changed |= ui
        .add(
            egui::Slider::new(&mut app.audio_sender.bitrate_kbps, 32..=510)
                .text("Opus Bitrate (kbps) — 510 = Studio Max"),
        )
        .changed();

    ui.horizontal(|ui| {
        ui.label("Frame Size (Latency):");
        for ms in [5u32, 10, 20] {
            if ui
                .selectable_label(app.audio_sender.frame_ms == ms, format!("{ms} ms"))
                .clicked()
            {
                app.audio_sender.frame_ms = ms;
                changed = true;
            }
        }
    });

    ui.horizontal(|ui| {
        ui.label("Noise Cancellation:");
        for mode in [DenoiseMode::Off, DenoiseMode::Rnnoise, DenoiseMode::KillaUltra] {
            if ui
                .selectable_label(app.audio_sender.denoise == mode, mode.label())
                .clicked()
            {
                app.audio_sender.denoise = mode;
                changed = true;
            }
        }
    });

    changed |= ui.checkbox(&mut app.audio_sender.stereo, "Stereo Audio").changed();
    changed |= ui.checkbox(&mut app.audio_sender.compressor_agc, "Voice Compressor / AGC + Brickwall Limiter").changed();
    changed |= ui.checkbox(&mut app.audio_sender.dtx, "DTX (Suppress packets during silence)").changed();
    changed |= ui.checkbox(&mut app.audio_sender.fec, "In-Band FEC (Packet Loss Resilience)").changed();
    changed |= ui
        .checkbox(&mut app.audio_sender.dual_saver_layer, "Publish Dual Saver Audio Layer (48 kbps for friends on slow Wi-Fi)")
        .changed();
    changed |= ui.checkbox(&mut app.audio_sender.push_to_talk, "Push-to-Talk Mode (Right Alt / V)").changed();

    changed |= ui
        .add(egui::Slider::new(&mut app.audio_sender.noise_gate_db, -80.0..=-15.0).text("Noise Gate (dB)"))
        .changed();
    changed |= ui
        .add(egui::Slider::new(&mut app.audio_sender.high_pass_hz, 0.0..=180.0).text("High-Pass Rumble Filter (Hz)"))
        .changed();
    changed |= ui
        .add(egui::Slider::new(&mut app.audio_sender.vad_threshold, 0.05..=0.95).text("VAD Trigger Threshold"))
        .changed();
    changed |= ui
        .add(egui::Slider::new(&mut app.audio_sender.input_gain, 0.2..=3.0).text("Input Gain"))
        .changed();

    if changed {
        app.media.update_audio_sender(app.audio_sender.clone());
        app.push_voice_state();
    }
}

fn show_video_sender(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.heading("120fps Hardware Streaming (Sender)");
    ui.label(
        RichText::new("Zero-transcode direct GPU capture + Media Foundation NVENC/AMF/QSV + Per-App Game Audio.")
            .color(pal.text_dim),
    );
    ui.add_space(10.0);

    // Capture source picker (Monitor vs Game Window)
    ui.horizontal(|ui| {
        ui.selectable_value(&mut app.capture_mode_window, false, "🖥 Full Monitor (DXGI 120Hz)");
        ui.selectable_value(&mut app.capture_mode_window, true, "🎮 Game / App Window (+ App Audio)");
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
                    if ui.selectable_label(app.selected_window_hwnd == Some(w.hwnd), lbl).clicked() {
                        app.selected_window_hwnd = Some(w.hwnd);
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
                    if ui.selectable_label(app.selected_monitor_idx == m.index, &m.name).clicked() {
                        app.selected_monitor_idx = m.index;
                    }
                }
            });
    }

    ui.add_space(10.0);
    // Codec selection
    ui.horizontal(|ui| {
        ui.label("Video Codec:");
        for codec in [
            VideoCodec::Auto,
            VideoCodec::Av1,
            VideoCodec::Hevc,
            VideoCodec::H264,
            VideoCodec::KillaRaw,
        ] {
            if ui
                .selectable_label(app.video_sender.codec == codec, codec.display_name())
                .clicked()
            {
                app.video_sender.codec = codec;
            }
        }
    });

    ui.horizontal(|ui| {
        ui.label("Resolution:");
        for (w, h, lbl) in [
            (1280u32, 720u32, "720p"),
            (1920, 1080, "1080p"),
            (2560, 1440, "1440p"),
            (3840, 2160, "4K"),
        ] {
            if ui
                .selectable_label(app.video_sender.width == w && app.video_sender.height == h, lbl)
                .clicked()
            {
                app.video_sender.width = w;
                app.video_sender.height = h;
            }
        }
    });

    ui.horizontal(|ui| {
        ui.label("Frame Rate:");
        for fps in [30u32, 60, 90, 120, 144] {
            if ui
                .selectable_label(app.video_sender.fps == fps, format!("{fps} FPS"))
                .clicked()
            {
                app.video_sender.fps = fps;
            }
        }
    });

    ui.add(
        egui::Slider::new(&mut app.video_sender.bitrate_kbps, 2_000..=50_000)
            .text("Video Bitrate (kbps) — HEVC/AV1 hardware compressed"),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Home Upload Presets:").size(11.0).color(pal.text_dim));
        for (br, lbl) in [
            (4_000u32, "4 Mbps (5M UL)"),
            (6_000, "6 Mbps (10M UL)"),
            (10_000, "10 Mbps (15M UL)"),
            (20_000, "20 Mbps (Fiber)"),
        ] {
            if ui
                .selectable_label(app.video_sender.bitrate_kbps == br, lbl)
                .clicked()
            {
                app.video_sender.bitrate_kbps = br;
            }
        }
    });
    ui.checkbox(&mut app.video_sender.temporal_layers, "Temporal Layering (lets viewers cap 120→60→30fps with ZERO transcode)");
    ui.checkbox(&mut app.video_sender.simulcast_low, "Publish 480p Low Simulcast Layer for Direct P2P Viewers");
    ui.checkbox(&mut app.video_sender.capture_app_audio, "Capture Per-App Game Audio (WASAPI Process Loopback — zero friend echo!)");
    if app.video_sender.capture_app_audio {
        ui.add(
            egui::Slider::new(&mut app.video_sender.app_audio_bitrate_kbps, 64..=510)
                .text("Game Audio Opus Bitrate (kbps)"),
        );
    }

    ui.add_space(10.0);
    ui.separator();
    ui.add_space(6.0);
    ui.label(RichText::new("P2P MESH & ADAPTIVE 1x RELAY TREE (ZERO PORT FORWARDING)").strong().size(11.5).color(pal.accent));
    let mut net_changed = false;
    net_changed |= ui
        .checkbox(&mut app.network_cfg.p2p_enabled, "Enable Direct P2P + 1x Streamer Relay Tree (saves VPS egress)")
        .changed();
    let mut mbps = (app.network_cfg.upload_budget_kbps / 1000).clamp(2, 200);
    if ui
        .add(egui::Slider::new(&mut mbps, 2..=200).text("My Upload Budget (Mbps)"))
        .changed()
    {
        app.network_cfg.upload_budget_kbps = mbps * 1000;
        net_changed = true;
    }
    net_changed |= ui
        .checkbox(&mut app.network_cfg.allow_p2p_relay, "Allow Relaying Video for Friends (uncheck = Leaf Only / 0 Mbps relay)")
        .changed();
    ui.add_space(4.0);
    ui.label(
        RichText::new("Server-Relayed Streams: ALWAYS ENABLED — limited to 480p (848x480) & 15–30 FPS (~850 kbps)")
            .size(11.0)
            .color(pal.warn),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Server Relay FPS:").size(11.0).color(pal.text_dim));
        for fps in [15u32, 20, 24, 30] {
            if ui
                .selectable_label(app.video_sender.server_relay_fps == fps, format!("{fps} FPS"))
                .clicked()
            {
                app.video_sender.server_relay_fps = fps;
                if app.is_streaming {
                    if let Some(net) = &app.net {
                        net.send_ctrl(killa_protocol::ClientMsg::StartStream {
                            config: app.video_sender.clone(),
                        });
                    }
                }
            }
        }
    });
    if ui
        .add(
            egui::Slider::new(&mut app.video_sender.server_relay_fps, 15..=30)
                .text("Server Relay FPS Cap (applies cleanly when starting/updating stream)"),
        )
        .changed()
        && app.is_streaming
    {
        if let Some(net) = &app.net {
            net.send_ctrl(killa_protocol::ClientMsg::StartStream {
                config: app.video_sender.clone(),
            });
        }
    }
    if net_changed {
        app.network_cfg.clamp();
        if let Some(net) = &app.net {
            *net.p2p.network.write() = app.network_cfg.clone();
            let my_id = app.my_user_id.unwrap_or(0);
            let local = net
                .p2p
                .known_endpoints
                .get(&my_id)
                .map(|e| e.local_addrs.clone())
                .unwrap_or_default();
            let pin = net
                .p2p
                .known_endpoints
                .get(&my_id)
                .map(|e| e.cert_pin)
                .unwrap_or([0u8; 32]);
            net.send_ctrl(killa_protocol::ClientMsg::AnnounceP2p {
                local_addrs: local,
                p2p_cert_pin: pin,
                network: app.network_cfg.clone(),
            });
        }
    }

    ui.add_space(12.0);
    let btn = egui::Button::new(
        RichText::new(if app.is_streaming { "⏹  STOP STREAM" } else { "🖥  START / APPLY STREAM" })
            .strong()
            .color(if app.is_streaming { egui::Color32::WHITE } else { pal.bg }),
    )
    .fill(if app.is_streaming { pal.crimson } else { pal.accent })
    .min_size(Vec2::new(220.0, 34.0));
    if ui.add(btn).clicked() {
        app.toggle_streaming();
    }
}

fn show_participants_receiver(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.heading("Per-Participant Receiver Settings");
    ui.label(
        RichText::new("Customize EVERY friend independently: receiver-side AI noise cancellation, volume up to 300%, jitter buffer, FPS cap & decoder.")
            .color(pal.text_dim),
    );
    ui.add_space(10.0);

    let my_id = app.my_user_id.unwrap_or(0);
    let peers: Vec<_> = app.users.iter().filter(|u| u.id != my_id).cloned().collect();
    if peers.is_empty() {
        ui.label(RichText::new("No other participants connected right now.").color(pal.text_dim));
        return;
    }

    ui.horizontal_wrapped(|ui| {
        for p in &peers {
            let sel = app.selected_peer_for_settings == Some(p.id);
            if ui
                .selectable_label(sel, format!("{} (#{})", p.name, p.id))
                .clicked()
            {
                app.selected_peer_for_settings = Some(p.id);
            }
        }
    });
    ui.separator();

    let target_id = app.selected_peer_for_settings.unwrap_or(peers[0].id);
    app.selected_peer_for_settings = Some(target_id);
    let Some(peer) = peers.iter().find(|p| p.id == target_id) else {
        return;
    };

    ui.label(
        RichText::new(format!(
            "{} — Sender sends {} kbps {} · GPU: {}",
            peer.name,
            peer.audio_config.bitrate_kbps,
            if peer.audio_config.stereo { "Stereo" } else { "Mono" },
            peer.hw_caps.gpu_name
        ))
        .size(11.5)
        .color(pal.accent),
    );
    ui.add_space(8.0);

    let mut acfg = app.audio_rx_cfgs.get(&target_id).cloned().unwrap_or_default();
    let mut a_changed = false;
    ui.label(RichText::new("AUDIO (RECEIVER-SIDE DSP)").strong().size(11.5));
    a_changed |= ui.add(egui::Slider::new(&mut acfg.volume, 0.0..=3.0).text("Volume (0–300%)")).changed();
    a_changed |= ui.checkbox(&mut acfg.muted, "Mute Participant Locally").changed();
    ui.horizontal(|ui| {
        ui.label("Local Noise Cancellation:");
        for mode in [DenoiseMode::Off, DenoiseMode::Rnnoise, DenoiseMode::KillaUltra] {
            if ui.selectable_label(acfg.denoise == mode, mode.label()).clicked() {
                acfg.denoise = mode;
                a_changed = true;
            }
        }
    });
    a_changed |= ui.add(egui::Slider::new(&mut acfg.noise_gate_db, -80.0..=-15.0).text("Receiver Noise Gate (dB)")).changed();
    a_changed |= ui.add(egui::Slider::new(&mut acfg.high_pass_hz, 0.0..=180.0).text("Receiver High-Pass (Hz)")).changed();
    a_changed |= ui.checkbox(&mut acfg.compressor, "Receiver Voice Compressor / Leveler").changed();
    a_changed |= ui.checkbox(&mut acfg.mono_downmix, "Mono Downmix").changed();
    a_changed |= ui.add(egui::Slider::new(&mut acfg.pan, -1.0..=1.0).text("Stereo Pan (L ↔ R)")).changed();
    a_changed |= ui.add(egui::Slider::new(&mut acfg.jitter_ms, 5..=120).text("Audio Jitter Buffer (ms)")).changed();
    a_changed |= ui.checkbox(&mut acfg.request_saver_layer, "Request 48 kbps Saver Layer (if sender publishes dual)").changed();
    if a_changed {
        app.update_audio_rx(target_id, acfg);
    }

    ui.add_space(12.0);
    ui.separator();
    let mut vcfg = app.video_rx_cfgs.get(&target_id).cloned().unwrap_or_default();
    let mut v_changed = false;
    ui.label(RichText::new("VIDEO STREAM (RECEIVER-SIDE)").strong().size(11.5));
    ui.horizontal(|ui| {
        ui.label("Max FPS (SFU Temporal Cap):");
        for fps in [30u32, 60, 90, 120, 144] {
            if ui.selectable_label(vcfg.max_fps == fps, format!("{fps} fps")).clicked() {
                vcfg.max_fps = fps;
                v_changed = true;
            }
        }
    });
    v_changed |= ui.checkbox(&mut vcfg.prefer_low_layer, "Prefer Low Simulcast Layer (720p30 Saver)").changed();
    v_changed |= ui.checkbox(&mut vcfg.prefer_hw_decode, "Prefer Hardware Decoder (NVDEC/AMF/QSV)").changed();
    v_changed |= ui.add(egui::Slider::new(&mut vcfg.volume, 0.0..=3.0).text("Stream Game Audio Volume")).changed();
    v_changed |= ui.checkbox(&mut vcfg.muted, "Mute Stream Game Audio").changed();
    v_changed |= ui.checkbox(&mut vcfg.paused, "Pause Stream Video (saves VPS egress)").changed();
    if v_changed {
        app.update_video_rx(target_id, vcfg);
    }
}

fn show_hardware(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.heading("Hardware GPU & Codec Auto-Discovery");
    ui.label(
        RichText::new(format!(
            "Detected GPU: {} ({}) · Best HW Encode: {}",
            app.media.hw_caps.gpu_name,
            app.media.hw_caps.adapter_vendor,
            app.media.hw_caps.best_encode_codec().display_name()
        ))
        .color(pal.accent),
    );
    ui.add_space(10.0);

    egui::Grid::new("hw_table")
        .striped(true)
        .spacing(Vec2::new(18.0, 8.0))
        .show(ui, |ui| {
            ui.label(RichText::new("CODEC").strong());
            ui.label(RichText::new("HW ENC").strong());
            ui.label(RichText::new("HW DEC").strong());
            ui.label(RichText::new("ENCODER").strong());
            ui.label(RichText::new("DECODER").strong());
            ui.end_row();

            for c in &app.media.hw_caps.codecs {
                ui.label(RichText::new(c.codec.display_name()).strong());
                ui.label(
                    RichText::new(if c.hw_encode { "YES" } else { "NO" })
                        .color(if c.hw_encode { pal.accent } else { pal.text_dim }),
                );
                ui.label(
                    RichText::new(if c.hw_decode { "YES" } else { "NO" })
                        .color(if c.hw_decode { pal.accent } else { pal.text_dim }),
                );
                ui.label(c.encoder_name.as_deref().unwrap_or("—"));
                ui.label(c.decoder_name.as_deref().unwrap_or("—"));
                ui.end_row();
            }
        });
}

fn show_security_theme(app: &mut KillaApp, ui: &mut egui::Ui) {
    let pal = app.palette();
    ui.heading("End-to-End Encryption (E2EE) & Killa Theme");
    ui.add_space(8.0);
    ui.checkbox(
        &mut app.e2ee_enabled,
        "🔒 Enable E2EE for Voice, 120fps Video & Chat (X25519 + HKDF-SHA256 + ChaCha20-Poly1305)",
    );
    ui.label(
        RichText::new("Your VPS SFU only sees the 24-byte routing header — zero plaintext media or chat!")
            .size(11.5)
            .color(pal.text_dim),
    );
    ui.add_space(6.0);
    ui.label(
        RichText::new(format!("Your Safety Key   : {}", app.identity_keys.safety_fingerprint()))
            .monospace()
            .color(pal.accent),
    );
    if let Some(rc) = &app.room_cipher {
        ui.label(
            RichText::new(format!(
                "Room Cipher Epoch : #{} ({})",
                rc.epoch(),
                rc.fingerprint()
            ))
            .monospace(),
        );
    }

    ui.add_space(16.0);
    ui.separator();
    ui.add_space(10.0);
    ui.label(RichText::new("KILLA THEME PRESET").strong().size(11.5));
    ui.horizontal(|ui| {
        for preset in [
            ThemePreset::KillaKiwiDark,
            ThemePreset::KillaDryLight,
            ThemePreset::KillaEnergy,
        ] {
            let sel = app.theme == preset;
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(preset_label(preset))
                            .strong()
                            .color(if sel { pal.bg } else { pal.text }),
                    )
                    .fill(if sel { pal.accent } else { pal.card }),
                )
                .clicked()
            {
                app.set_theme(preset, ui.ctx());
            }
        }
    });
    ui.add_space(12.0);
    ui.label(
        RichText::new("Global Hotkeys: Ctrl+Shift+M (Mute) · Ctrl+Shift+D (Deafen) · Ctrl+Shift+C (Save 30s Clip)")
            .size(11.0)
            .color(pal.text_dim),
    );
    ui.add_space(16.0);
    ui.separator();
    ui.add_space(10.0);
    ui.label(RichText::new("AUTO-UPDATER (GITHUB RELEASES)").strong().size(11.5).color(pal.accent));
    ui.label(
        RichText::new(format!("Installed version: v{}", crate::updater::CURRENT_VERSION))
            .size(11.5)
            .color(pal.text_dim),
    );
    ui.horizontal(|ui| {
        ui.label("GitHub Repo:");
        if ui
            .add(
                egui::TextEdit::singleline(&mut app.update_repo)
                    .desired_width(240.0)
                    .hint_text("owner/repo"),
            )
            .changed()
        {
            app.save_prefs();
        }
        if ui.button("↻ Check for Updates").clicked() {
            app.trigger_manual_update_check();
        }
    });
    match app.updater.state() {
        crate::updater::UpdateState::Checking => {
            ui.label(RichText::new("Checking GitHub Releases...").size(11.0).color(pal.text_dim));
        }
        crate::updater::UpdateState::UpToDate(v) => {
            ui.label(RichText::new(format!("✓ Up to date (v{v})")).size(11.0).color(pal.accent));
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
                    app.updater.install_and_restart(rel);
                }
            });
        }
        crate::updater::UpdateState::Error(e) => {
            ui.label(RichText::new(format!("Update check error: {e}")).size(11.0).color(pal.crimson));
            let releases_url = format!(
                "https://github.com/{}/releases/latest",
                app.effective_update_repo()
            );
            ui.hyperlink_to(
                RichText::new("🌐 Open GitHub Releases").size(11.0).color(pal.accent),
                releases_url,
            );
        }
        _ => {}
    }

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        let log_str = app.log_file_path.display().to_string();
        ui.label(RichText::new(format!("Debug Log: {log_str}")).monospace().size(10.0).color(pal.text_dim));
        if ui.small_button("Copy Path").clicked() {
            ui.ctx().copy_text(log_str);
            app.push_toast("Copied debug log path!");
        }
    });

    ui.add_space(14.0);
    if ui
        .add(
            egui::Button::new(RichText::new("Disconnect from Server").color(egui::Color32::WHITE))
                .fill(pal.crimson),
        )
        .clicked()
    {
        app.disconnect();
    }
}
