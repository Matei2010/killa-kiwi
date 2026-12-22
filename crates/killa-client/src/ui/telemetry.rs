use egui::{CornerRadius, Margin, Pos2, RichText, Sense, Stroke, Vec2};

use crate::app::KillaApp;
use crate::theme::{card_shadow, pill_badge};

/// Floating glassy tactical telemetry HUD showing real-time ping, filled-area FPS sparkline,
/// active HW encode/decode backends, SFU bandwidth, and E2EE status.
pub fn show_overlay(app: &KillaApp, ctx: &egui::Context) {
    if !app.show_telemetry_hud {
        return;
    }
    let pal = app.palette();
    egui::Window::new("Killa Telemetry HUD")
        .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-16.0, 16.0))
        .title_bar(false)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(pal.panel.gamma_multiply(0.92))
                .stroke(Stroke::new(1.0, pal.border_strong))
                .corner_radius(CornerRadius::same(12))
                .shadow(card_shadow(&pal))
                .inner_margin(Margin::same(12)),
        )
        .show(ctx, |ui| {
            ui.set_width(256.0);
            let (tx_backend, tx_fps, tx_kbps, replay_secs, _) = app.media.stream_stats();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("TELEMETRY")
                        .size(10.5)
                        .strong()
                        .color(pal.accent),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    pill_badge(
                        ui,
                        if app.e2ee_enabled { "E2EE" } else { "PLAIN" },
                        if app.e2ee_enabled {
                            pal.accent_soft
                        } else {
                            pal.warn_soft
                        },
                        if app.e2ee_enabled {
                            pal.accent
                        } else {
                            pal.warn
                        },
                    );
                });
            });
            ui.add_space(4.0);

            let row = |ui: &mut egui::Ui, label: &str, val: String, col: egui::Color32| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).size(10.5).color(pal.text_dim));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(val).monospace().size(10.5).color(col));
                    });
                });
            };

            let ping_col = if app.rtt_ms < 35.0 {
                pal.accent
            } else if app.rtt_ms < 85.0 {
                pal.warn
            } else {
                pal.crimson
            };
            row(ui, "RTT Ping", format!("{:.1} ms", app.rtt_ms), ping_col);
            row(
                ui,
                "SFU Traffic",
                format!(
                    "↓{} / ↑{} kbps",
                    app.server_stats.ingress_kbps, app.server_stats.egress_kbps
                ),
                pal.text,
            );
            row(
                ui,
                "Temporal Saved",
                format!("{} pps", app.server_stats.dropped_temporal_packets_per_sec),
                pal.accent,
            );

            let q_max = app.server_stats.month_quota_bytes.max(200 * 1024 * 1024 * 1024);
            let q_pct = (app.server_stats.month_egress_bytes as f64 / q_max as f64) * 100.0;
            let q_col = if q_pct >= 85.0 {
                pal.crimson
            } else if q_pct >= 60.0 {
                pal.warn
            } else {
                pal.accent
            };
            row(
                ui,
                "200 GB Quota",
                format!(
                    "{} ({q_pct:.2}%)",
                    crate::theme::format_quota_bytes(app.server_stats.month_egress_bytes)
                ),
                q_col,
            );
            row(
                ui,
                "TX Video",
                format!("{tx_fps:.0} fps · {tx_kbps} kbps"),
                pal.text,
            );
            ui.label(
                RichText::new(tx_backend)
                    .monospace()
                    .size(9.5)
                    .color(pal.text_dim),
            );
            row(
                ui,
                "Replay Buffer",
                format!("{replay_secs:.1}s / 30.0s"),
                pal.text_dim,
            );

            if let Some(net) = &app.net {
                let p = net.p2p.summary_snapshot();
                ui.add_space(4.0);
                let mode_col = if p.emergency_active {
                    pal.warn
                } else {
                    pal.accent
                };
                row(
                    ui,
                    "P2P Mesh",
                    format!(
                        "{}/{} direct{}",
                        p.direct_connected,
                        p.total_other_voice_peers,
                        if p.emergency_active { " (RELAY)" } else { "" }
                    ),
                    mode_col,
                );
                if let Some(d) = p.my_hop_depth {
                    let kids = if p.my_relay_children.is_empty() {
                        "leaf".to_string()
                    } else {
                        format!("{}x relay", p.my_relay_children.len())
                    };
                    row(
                        ui,
                        "Tree Hop",
                        format!("hop {d} · {kids} ({} fwd)", p.forwarded_pkts),
                        pal.text_dim,
                    );
                }
            }

            ui.add_space(6.0);
            // Filled-area FPS sparkline
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(8), pal.bg);
            painter.rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, pal.border),
                egui::StrokeKind::Inside,
            );
            if app.fps_history.len() >= 2 {
                let n = app.fps_history.len();
                let mut pts = Vec::with_capacity(n);
                for (i, &fps) in app.fps_history.iter().enumerate() {
                    let x = rect.left() + 4.0 + (i as f32 / (n - 1) as f32) * (rect.width() - 8.0);
                    let norm = (fps / 144.0).clamp(0.0, 1.0);
                    let y = rect.bottom() - norm * (rect.height() - 8.0) - 4.0;
                    pts.push(Pos2::new(x, y));
                }
                let fill_col = pal.accent.gamma_multiply(0.16);
                let base_y = rect.bottom() - 2.0;
                for pair in pts.windows(2) {
                    let p0 = pair[0];
                    let p1 = pair[1];
                    let quad = vec![
                        Pos2::new(p0.x, base_y),
                        p0,
                        p1,
                        Pos2::new(p1.x, base_y),
                    ];
                    painter.add(egui::Shape::convex_polygon(quad, fill_col, Stroke::NONE));
                }
                painter.add(egui::Shape::line(pts, Stroke::new(1.6, pal.accent)));
            }
        });
}
