use anyhow::Result;
use clap::Parser;
use killa_protocol::DEFAULT_PORT;
use killa_server::{start_server, ServerConfigOpts};
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "killa-server",
    about = "Killa Kiwi — Zero-Transcode 120fps QUIC SFU + E2EE Chat Server"
)]
struct Args {
    /// UDP bind address (single port for QUIC voice, 120fps video, chat & files).
    #[arg(long, default_value_t = format!("0.0.0.0:{DEFAULT_PORT}"))]
    bind: String,

    /// Public IP or hostname advertised inside the invite URL.
    #[arg(long, default_value = "127.0.0.1")]
    public_host: String,

    /// Display name for this server.
    #[arg(long, default_value = "Killa Kiwi HQ")]
    name: String,

    /// Directory for SQLite database, TLS cert, invite token, and uploaded blobs.
    #[arg(long, default_value = "./killa-data")]
    data_dir: PathBuf,

    /// Optional explicit invite token (auto-generated and persisted if omitted).
    #[arg(long)]
    invite_token: Option<String>,

    /// Maximum file/clip upload size in MiB.
    #[arg(long, default_value_t = 100)]
    max_upload_mb: u64,

    /// Monthly egress quota limit tracked persistently in SQLite (GiB).
    #[arg(long, default_value_t = 10240)]
    egress_quota_gb: u64,

    /// Optional GitHub `owner/repo` advertised to clients for GitHub Releases auto-updates.
    #[arg(long, default_value = "")]
    update_repo: String,

    /// Allow unauthenticated guest Hello logins (only for local testing; disabled on VPS).
    #[arg(long, default_value_t = false)]
    allow_guest: bool,

    /// Allow already-logged-in Killa Kiwi users to switch onto this server using their existing identity.
    #[arg(long, default_value_t = false)]
    allow_federated: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "killa_server=info".into()),
        )
        .init();

    let args = Args::parse();
    let bind_addr: SocketAddr = args.bind.parse()?;

    let running = start_server(ServerConfigOpts {
        bind_addr,
        public_host: args.public_host,
        server_name: args.name,
        data_dir: args.data_dir,
        invite_token: args.invite_token,
        max_upload_mb: args.max_upload_mb,
        egress_quota_gb: args.egress_quota_gb,
        update_repo: args.update_repo.clone(),
        require_auth: !args.allow_guest,
        allow_federated: args.allow_federated,
    })
    .await?;

    println!();
    println!("==============================================================");
    println!("  KILLA KIWI SERVER ONLINE  (Zero-Transcode 120fps QUIC SFU)");
    println!("  Listening UDP : {}", running.local_addr);
    println!("  Max Upload    : {} MiB", args.max_upload_mb);
    println!("  Egress Quota  : {} GiB / month (persistent SQLite)", args.egress_quota_gb);
    println!("  Video Relay   : UNLIMITED (Full Native Resolution & FPS)");
    println!("  Invite Link   : {}", running.invite.format_url());
    println!("==============================================================");
    println!("Share the Invite Link above with up to 6+ friends. Press Ctrl+C to stop.");
    println!();

    tokio::signal::ctrl_c().await?;
    let _ = running.shutdown_tx.send(());
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    Ok(())
}
