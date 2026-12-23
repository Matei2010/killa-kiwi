pub mod auth;
pub mod db;
pub mod handler;
pub mod mailer;
pub mod sfu;
pub mod state;
pub mod sysmon;
pub mod tls;

use anyhow::Result;
use killa_protocol::{InviteLink, ServerMsg};
use rand::RngExt;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
use tracing::info;

use db::Database;
use handler::handle_connection;
use state::ServerState;
use tls::{bind_quic_endpoint, load_or_generate_tls};

#[derive(Debug, Clone)]
pub struct ServerConfigOpts {
    pub bind_addr: SocketAddr,
    pub public_host: String,
    pub server_name: String,
    pub data_dir: PathBuf,
    pub invite_token: Option<String>,
    pub max_upload_mb: u64,
    pub egress_quota_gb: u64,
    /// Optional GitHub `owner/repo` advertised to clients for auto-updates.
    pub update_repo: String,
    /// Require verified email + password accounts (true on VPS; false on 1-click local test server).
    pub require_auth: bool,
    /// Allow already-logged-in Killa Kiwi users to join with their same identity via invite link.
    pub allow_federated: bool,
}

pub struct RunningServer {
    pub local_addr: SocketAddr,
    pub invite: InviteLink,
    pub shutdown_tx: oneshot::Sender<()>,
    pub state: Arc<ServerState>,
}

/// Start the Killa Kiwi QUIC SFU + Chat server and return a handle with the invite link.
/// Used by both the standalone Linux VPS binary and the client's 1-click local test button.
pub async fn start_server(opts: ServerConfigOpts) -> Result<RunningServer> {
    let tls = load_or_generate_tls(&opts.data_dir)?;
    let endpoint = bind_quic_endpoint(opts.bind_addr, tls.server_config)?;
    let local_addr = endpoint.local_addr()?;

    let token_path = opts.data_dir.join("invite_token.txt");
    let token = if let Some(explicit) = opts.invite_token {
        explicit
    } else if let Ok(saved) = std::fs::read_to_string(&token_path) {
        let t = saved.trim().to_string();
        if t.is_empty() {
            generate_and_save_token(&token_path)
        } else {
            t
        }
    } else {
        generate_and_save_token(&token_path)
    };

    let db = Arc::new(Database::open(&opts.data_dir)?);
    let quota_bytes = opts.egress_quota_gb.max(1).saturating_mul(1024 * 1024 * 1024);
    let smtp = mailer::SmtpConfig::from_env();
    if let Some(s) = &smtp {
        info!(
            "SMTP verification mailer ACTIVE via {}:{} as {}",
            s.host, s.port, s.username
        );
    } else if opts.require_auth {
        tracing::warn!(
            "SMTP mailer NOT configured (set KILLA_SMTP_USER & KILLA_SMTP_PASS in /etc/killa-kiwi/smtp.env)"
        );
    }
    let state = ServerState::new(
        opts.server_name,
        token.clone(),
        opts.max_upload_mb,
        quota_bytes,
        opts.update_repo,
        opts.require_auth,
        opts.allow_federated,
        smtp,
        db,
    );

    let invite = InviteLink::from_cert_der(&opts.public_host, local_addr.port(), &token, &tls.cert_der);

    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    // Stats broadcaster + SQLite monthly egress flush task (every 2 seconds).
    let stats_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            stats_state.flush_monthly_egress();
            let stats = stats_state.snapshot_stats(2.0);
            stats_state.broadcast_ctrl(ServerMsg::Stats(stats), None);
        }
    });

    let accept_state = state.clone();
    let accept_endpoint = endpoint.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    info!("killa-server shutting down");
                    accept_state.flush_monthly_egress();
                    accept_endpoint.close(0u32.into(), b"server shutdown");
                    break;
                }
                incoming = accept_endpoint.accept() => {
                    let Some(incoming) = incoming else { break; };
                    let st = accept_state.clone();
                    tokio::spawn(async move {
                        match incoming.await {
                            Ok(conn) => handle_connection(st, conn).await,
                            Err(e) => tracing::debug!("incoming QUIC handshake failed: {e}"),
                        }
                    });
                }
            }
        }
    });

    Ok(RunningServer {
        local_addr,
        invite,
        shutdown_tx,
        state,
    })
}

fn generate_and_save_token(path: &std::path::Path) -> String {
    let mut bytes = [0u8; 12];
    rand::rng().fill(&mut bytes);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let tok = format!("killa-{hex}");
    let _ = std::fs::write(path, &tok);
    tok
}
