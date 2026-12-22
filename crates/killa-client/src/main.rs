mod app;
mod media_bridge;
mod net;
mod p2p;
mod theme;
mod ui;
mod updater;

use clap::Parser;

#[derive(Parser, Debug)]
#[command(name = "killa-client", about = "Killa Kiwi — 120fps Pure-Rust Voice, Stream & Chat Client")]
struct Args {
    /// Optional invite link (`killa://host:port/token#cert_pin`) to auto-connect on launch.
    #[arg(long)]
    invite: Option<String>,

    /// Optional display name.
    #[arg(long)]
    name: Option<String>,

    /// Initialize window/wgpu/GPU probe, render a few frames, and exit cleanly.
    #[arg(long)]
    smoke_test: bool,

    /// Render the UI, save a PNG screenshot to this path, and exit cleanly.
    #[arg(long)]
    screenshot: Option<std::path::PathBuf>,

    /// Preview the flashy P2P warning banner without altering saved prefs.
    #[arg(long)]
    preview_warning: bool,

    /// Preview the connected Stage & Sidebar layout for UI verification.
    #[arg(long)]
    preview_stage: bool,
}

fn main() -> eframe::Result<()> {
    updater::cleanup_old_binary();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "killa_client=info,killa_media=info,killa_server=info".into()),
        )
        .init();

    let args = Args::parse();

    let native_opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("KILLA KIWI — 120fps Voice, Stream & Chat")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "KILLA KIWI",
        native_opts,
        Box::new(move |cc| {
            Ok(Box::new(app::KillaApp::new(
                cc,
                args.invite.clone(),
                args.name.clone(),
                args.smoke_test,
                args.screenshot.clone(),
                args.preview_warning,
                args.preview_stage,
            )))
        }),
    )
}
