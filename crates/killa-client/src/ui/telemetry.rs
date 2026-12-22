use egui::{CornerRadius, Pos2, Rect, RichText, Stroke, Vec2};

use crate::app::KillaApp;

/// Floating semi-transparent tactical telemetry HUD showing real-time ping, FPS sparkline,
/// active HW encode/decode backends, SFU bandwidth, and E2EE status.
pub fn show_overlay(app: &KillaApp, ctx: &egui::Context) {
    if !app.show_telemetry_hud {
        return;
    }
    let pal = app.palette();
    egui::Window::new("Killa Telemetry HUD")
        .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-14.0, 14.0))
        .title_bar(false)
        .resizable(false)
        .frame(
            egui::Frame::new()
                .fill(pal.bg.gamma_multiply(0.88))
                .stroke(Stroke::new(1.2, pal.accent))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(10)),
        )
        .show(ctx, |ui| {
            ui.set_width(250.0);
            let (tx_backend, tx_fps, tx_kbps, replay_secs, _) = app.media.stream_stats();
            ui.horizontal(|ui| {
                ui.label(RichText::new("KILLA TELEMETRY").size(10.5).strong().color(pal.accent));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(if app.e2ee_enabled { "E2EE ON" } else { "PLAIN" })
                            .size(9.5)
                            .color(if app.e2ee_enabled { pal.accent } else { pal.warn }),
                    );
                });
            });
            ui.separator();
            ui.label(
                RichText::new(format!("RTT Ping : {:.1} ms", app.rtt_ms))
                    .monospace()
                    .size(11.0),
            );
            ui.label(
                RichText::new(format!(
                    "SFU      : ↓{} / ↑{} kbps ({} pps)",
                    app.server_stats.ingress_kbps,
                    app.server_stats.egress_kbps,
                    app.server_stats.forwarded_packets_per_sec
                ))
                .monospace()
                .size(10.5)
                .color(pal.text_dim),
            );
            ui.label(
                RichText::new(format!(
                    "Filtered : {} temporal pps saved",
                    app.server_stats.dropped_temporal_packets_per_sec
                ))
                .monospace()
                .size(10.0)
                .color(pal.accent),
            );
            let q_max = app.server_stats.month_quota_bytes.max(200 * 1024 * 1024 * 1024);
            let q_pct = (app.server_stats.month_egress_bytes as f64 / q_max as f64) * 100.0;
            let q_col = if q_pct >= 85.0 { pal.crimson } else if q_pct >= 60.0 { pal.warn } else { pal.accent };
            ui.label(
                RichText::new(format!(
                    "200GB    : {} / {:.0} GB ({q_pct:.2}%)",
                    crate::theme::format_quota_bytes(app.server_stats.month_egress_bytes),
                    q_max as f64 / (1024.0 * 1024.0 * 1024.0),
                ))
                .monospace()
                .size(10.0)
                .color(q_col),
            );
            ui.label(
                RichText::new(format!("TX Video : {tx_fps:.0} fps · {tx_kbps} kbps"))
                    .monospace()
                    .size(10.5),
            );
            ui.label(
                RichText::new(format!("TX Codec : {tx_backend}"))
                    .monospace()
                    .size(9.5)
                    .color(pal.text_dim),
            );
            ui.label(
                RichText::new(format!("Replay   : {replay_secs:.1}s / 30.0s buffered"))
                    .monospace()
                    .size(10.0)
                    .color(pal.text_dim),
            );
            if let Some(net) = &app.net {
                let p = net.p2p.summary_snapshot();
                ui.separator();
                let mode_col = if p.emergency_active { pal.warn } else { pal.accent };
                ui.label(
                    RichText::new(format!(
                        "P2P Mesh : {}/{} direct peers{}",
                        p.direct_connected,
                        p.total_other_voice_peers,
                        if p.emergency_active { " [EMERGENCY RELAY]" } else { "" }
                    ))
                    .monospace()
                    .size(10.0)
                    .color(mode_col),
                );
                if let Some(d) = p.my_hop_depth {
                    let kids = if p.my_relay_children.is_empty() {
                        "leaf (0x)".to_string()
                    } else {
                        format!("relaying {}x -> {:?}", p.my_relay_children.len(), p.my_relay_children)
                    };
                    ui.label(
                        RichText::new(format!("Tree     : hop {d} · {kids} ({} fwd)", p.forwarded_pkts))
                            .monospace()
                            .size(9.5)
                            .color(pal.text_dim),
                    );
                }
                if !p.active_tree_summary.is_empty() {
                    ui.label(
                        RichText::new(p.active_tree_summary)
                            .monospace()
                            .size(9.5)
                            .color(pal.accent),
                    );
                }
            }

            // Sparkline of recent FPS history
            let (rect, _) = ui.allocate_exact_size(Vec2::new(230.0, 28.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(4), pal.card);
            if app.fps_history.len() >= 2 {
                let n = app.fps_history.len();
                let mut pts = Vec::with_capacity(n);
                for (i, &fps) in app.fps_history.iter().enumerate() {
                    let x = rect.left() + (i as f32 / (n - 1) as f32) * rect.width();
                    let norm = (fps / 144.0).clamp(0.0, 1.0);
                    let y = rect.bottom() - norm * (rect.height() - 4.0) - 2.0;
                    pts.push(Pos2::new(x, y));
                }
                ui.painter().add(egui::Shape::line(pts, Stroke::new(1.5, pal.accent)));
            }
            let _ = Rect::NOTHING;
        });
}
