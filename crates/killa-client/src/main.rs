mod activity;
mod app;
mod hotkeys;
mod media_bridge;
mod net;
mod theme;
mod ui;
mod updater;

use clap::Parser;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt::MakeWriter;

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
    screenshot: Option<PathBuf>,

    /// Preview the connected Stage & Sidebar layout for UI verification.
    #[arg(long)]
    preview_stage: bool,

    /// Optional tab to open in preview mode (`stage`, `chat`, `soundboard`, `settings`).
    #[arg(long)]
    preview_tab: Option<String>,

    /// Optional theme override for UI verification (`dark`, `light`, `energy`).
    #[arg(long)]
    preview_theme: Option<String>,

    /// Explicit debug log file path (defaults to `%APPDATA%/KillaKiwi/Client/logs/killa-client-<pid>.log`).
    #[arg(long)]
    log_file: Option<PathBuf>,

    /// Automatically join the first voice channel after connecting (used for live tests).
    #[arg(long)]
    auto_join_voice: bool,

    /// Automatically start streaming Monitor 1 after joining voice (used for live tests).
    #[arg(long)]
    auto_stream: bool,

    /// Switch to Stage, wait until a remote peer decodes >=5 frames into a GPU texture (max 15s), capture PNG, and exit.
    #[arg(long)]
    wait_for_video_screenshot: Option<PathBuf>,

    /// Cleanly exit after this many seconds (for automated test runs).
    #[arg(long)]
    exit_after_secs: Option<u64>,

    /// Probe GitHub Releases API, redirect fallback, and asset download header (PE MZ), then exit.
    #[arg(long)]
    check_update: bool,

    /// Force DirectX 12 / wgpu UI renderer instead of the default OpenGL anti-flicker renderer.
    #[arg(long)]
    dx12: bool,

    /// Force OpenGL (Glow) anti-flicker UI renderer.
    #[arg(long)]
    gl: bool,
}

struct TeeWriter {
    file: Arc<Mutex<std::fs::File>>,
}

impl Write for TeeWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        if let Ok(mut f) = self.file.lock() {
            let _ = f.write_all(buf);
            let _ = f.flush();
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let _ = std::io::stderr().flush();
        if let Ok(mut f) = self.file.lock() {
            let _ = f.flush();
        }
        Ok(())
    }
}

#[derive(Clone)]
struct TeeMakeWriter {
    file: Arc<Mutex<std::fs::File>>,
}

impl<'a> MakeWriter<'a> for TeeMakeWriter {
    type Writer = TeeWriter;
    fn make_writer(&'a self) -> Self::Writer {
        TeeWriter {
            file: self.file.clone(),
        }
    }
}

fn default_log_file() -> PathBuf {
    let dir = directories::ProjectDirs::from("com", "KillaKiwi", "Client")
        .map(|p| p.config_dir().join("logs"))
        .unwrap_or_else(|| PathBuf::from("./logs"));
    dir.join(format!("killa-client-{}.log", std::process::id()))
}

fn init_logging(explicit: Option<PathBuf>) -> PathBuf {
    let path = explicit.unwrap_or_else(default_log_file);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "killa_client=debug,killa_media=debug,killa_server=debug".into());

    if let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)
    {
        let writer = TeeMakeWriter {
            file: Arc::new(Mutex::new(file)),
        };
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_target(true)
            .with_thread_names(true)
            .with_writer(writer)
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_thread_names(true)
            .try_init();
    }
    path
}

fn main() -> eframe::Result<()> {
    updater::cleanup_old_binary();
    let args = Args::parse();
    let log_path = init_logging(args.log_file.clone());
    tracing::info!(
        "=== KILLA KIWI v{} START (pid={}, log={}) ===",
        updater::CURRENT_VERSION,
        std::process::id(),
        log_path.display()
    );

    if args.check_update {
        let repo = updater::DEFAULT_UPDATE_REPO;
        println!(
            "Killa Kiwi v{} — live updater self-check against {repo}",
            updater::CURRENT_VERSION
        );
        let api_res = updater::fetch_latest_release_info(repo);
        let rel = match api_res {
            Ok(info) => {
                println!(
                    "OK [primary]: tag={} version={} asset={} size={} url={}",
                    info.tag, info.version, info.asset_name, info.size_bytes, info.download_url
                );
                info
            }
            Err(e) => {
                eprintln!("FAIL [primary]: {e}");
                std::process::exit(1);
            }
        };
        match updater::fetch_latest_release_via_redirect(repo) {
            Ok(redir) => {
                println!(
                    "OK [redirect]: tag={} url={}",
                    redir.tag, redir.download_url
                );
            }
            Err(e) => {
                eprintln!("FAIL [redirect]: {e}");
                std::process::exit(1);
            }
        }
        match updater::verify_download_reachable(&rel.download_url) {
            Ok((status, is_mz)) => {
                println!("OK [download]: HTTP {status}, PE_MZ={is_mz}");
                if !is_mz {
                    eprintln!("FAIL [download]: missing PE MZ header");
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("FAIL [download]: {e}");
                std::process::exit(1);
            }
        }
        println!(
            "RESULT: newer_available={}",
            updater::is_newer_version(&rel.tag, updater::CURRENT_VERSION)
        );
        std::process::exit(0);
    }

    let preview_theme = match args.preview_theme.as_deref() {
        Some("light") => Some(killa_protocol::ThemePreset::KillaDryLight),
        Some("energy") => Some(killa_protocol::ThemePreset::KillaEnergy),
        Some("midnight") => Some(killa_protocol::ThemePreset::MidnightCyan),
        Some("crimson") => Some(killa_protocol::ThemePreset::CyberCrimson),
        Some("nordic") => Some(killa_protocol::ThemePreset::NordicFrost),
        Some("vapor") => Some(killa_protocol::ThemePreset::VaporMint),
        Some("custom") => Some(killa_protocol::ThemePreset::Custom),
        Some("dark") => Some(killa_protocol::ThemePreset::KillaKiwiDark),
        _ => None,
    };

    let launch_cfg = app::LaunchOptions {
        auto_invite: args.invite.clone(),
        auto_name: args.name.clone(),
        smoke_test: args.smoke_test,
        screenshot_path: args.screenshot.clone(),
        preview_stage: args.preview_stage,
        preview_tab: args.preview_tab.clone(),
        preview_theme,
        log_file_path: log_path,
        auto_join_voice: args.auto_join_voice,
        auto_stream: args.auto_stream,
        wait_for_video_screenshot: args.wait_for_video_screenshot.clone(),
        exit_after_secs: args.exit_after_secs,
    };

    let use_wgpu = if args.gl {
        false
    } else if args.dx12 {
        true
    } else {
        app::read_saved_use_wgpu_pref()
    };
    let renderer = if use_wgpu {
        tracing::info!("UI renderer: DirectX 12 / wgpu");
        eframe::Renderer::Wgpu
    } else {
        tracing::info!("UI renderer: OpenGL (Glow Anti-Flicker Mode)");
        eframe::Renderer::Glow
    };

    let native_opts = eframe::NativeOptions {
        renderer,
        viewport: egui::ViewportBuilder::default()
            .with_title("KILLA KIWI — 120fps Voice, Stream & Chat")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "KILLA KIWI",
        native_opts,
        Box::new(move |cc| Ok(Box::new(app::KillaApp::new(cc, launch_cfg.clone())))),
    )
}
