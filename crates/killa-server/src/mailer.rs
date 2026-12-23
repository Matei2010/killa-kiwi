use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rustls::pki_types::ServerName;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

/// SMTP configuration loaded from environment variables (e.g. `/etc/killa-kiwi/smtp.env`).
/// Designed for Gmail SMTPS (`smtp.gmail.com:465`) with a 16-char Google App Password.
#[derive(Debug, Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub from_header: String,
}

impl SmtpConfig {
    pub fn from_env() -> Option<Self> {
        let user = std::env::var("KILLA_SMTP_USER").ok()?.trim().to_string();
        let pass_raw = std::env::var("KILLA_SMTP_PASS").ok()?;
        // Strip spaces from Google's 4x4 App Password display format ("abcd efgh ijkl mnop")
        let password: String = pass_raw.chars().filter(|c| !c.is_whitespace()).collect();
        if user.is_empty() || password.is_empty() {
            return None;
        }
        let host = std::env::var("KILLA_SMTP_HOST")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "smtp.gmail.com".to_string());
        let port = std::env::var("KILLA_SMTP_PORT")
            .ok()
            .and_then(|s| s.trim().parse::<u16>().ok())
            .unwrap_or(465);
        let from_header = std::env::var("KILLA_SMTP_FROM")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Killa Kiwi <{user}>"));
        Some(Self {
            host,
            port,
            username: user,
            password,
            from_header,
        })
    }
}

/// Send a 6-digit verification or password-reset code over implicit TLS SMTPS (port 465).
pub async fn send_code_email(
    cfg: &SmtpConfig,
    to_email: &str,
    username: &str,
    code: &str,
    is_reset: bool,
) -> Result<()> {
    let subject = if is_reset {
        format!("Killa Kiwi Password Reset Code: {code}")
    } else {
        format!("Your Killa Kiwi Verification Code: {code}")
    };
    let headline = if is_reset {
        "Reset your Killa Kiwi password"
    } else {
        "Verify your Killa Kiwi account"
    };
    let body_text = format!(
        "Hi {username},\r\n\r\n{headline}\r\n\r\nYour 6-digit code is: {code}\r\n\r\nThis code expires in 15 minutes. If you didn't request this, you can safely ignore this email.\r\n\r\n— Killa Kiwi HQ"
    );

    let addr = format!("{}:{}", cfg.host, cfg.port);
    let tcp = tokio::time::timeout(std::time::Duration::from_secs(12), TcpStream::connect(&addr))
        .await
        .map_err(|_| anyhow!("SMTP connect to {addr} timed out"))?
        .with_context(|| format!("SMTP TCP connect failed to {addr}"))?;

    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls_cfg = rustls::ClientConfig::builder_with_provider(provider)
    .with_safe_default_protocol_versions()?
    .with_root_certificates(root_store)
    .with_no_client_auth();

    let server_name = ServerName::try_from(cfg.host.clone())
        .map_err(|_| anyhow!("invalid SMTP host name: {}", cfg.host))?;
    let connector = TlsConnector::from(Arc::new(tls_cfg));
    let tls_stream = tokio::time::timeout(
        std::time::Duration::from_secs(12),
        connector.connect(server_name, tcp),
    )
    .await
    .map_err(|_| anyhow!("SMTP TLS handshake timed out"))??;

    let mut io = BufReader::new(tls_stream);

    expect_code(&mut io, 220).await?;
    send_cmd(&mut io, "EHLO killa-kiwi.local").await?;
    expect_code(&mut io, 250).await?;

    send_cmd(&mut io, "AUTH LOGIN").await?;
    expect_code(&mut io, 334).await?;
    send_cmd(&mut io, &B64.encode(cfg.username.as_bytes())).await?;
    expect_code(&mut io, 334).await?;
    send_cmd(&mut io, &B64.encode(cfg.password.as_bytes())).await?;
    expect_code(&mut io, 235).await?;

    send_cmd(&mut io, &format!("MAIL FROM:<{}>", cfg.username)).await?;
    expect_code(&mut io, 250).await?;
    send_cmd(&mut io, &format!("RCPT TO:<{to_email}>")).await?;
    expect_code(&mut io, 250).await?;
    send_cmd(&mut io, "DATA").await?;
    expect_code(&mut io, 354).await?;

    let msg_id = format!(
        "<killa-{}-{}@killa-kiwi.local>",
        chrono::Utc::now().timestamp_millis(),
        code
    );
    let raw_msg = format!(
        "From: {}\r\nTo: <{to_email}>\r\nSubject: {subject}\r\nMessage-ID: {msg_id}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body_text}\r\n.\r\n",
        cfg.from_header
    );
    io.get_mut().write_all(raw_msg.as_bytes()).await?;
    io.get_mut().flush().await?;
    expect_code(&mut io, 250).await?;

    let _ = send_cmd(&mut io, "QUIT").await;
    Ok(())
}

async fn send_cmd<S: tokio::io::AsyncRead + AsyncWriteExt + Unpin>(
    io: &mut BufReader<S>,
    cmd: &str,
) -> Result<()> {
    io.get_mut().write_all(cmd.as_bytes()).await?;
    io.get_mut().write_all(b"\r\n").await?;
    io.get_mut().flush().await?;
    Ok(())
}

async fn expect_code<S: tokio::io::AsyncRead + Unpin>(
    io: &mut BufReader<S>,
    want: u16,
) -> Result<()> {
    let last_line: String;
    loop {
        let mut line = String::new();
        let n = tokio::time::timeout(std::time::Duration::from_secs(12), io.read_line(&mut line))
            .await
            .map_err(|_| anyhow!("SMTP server timed out waiting for {want}"))??;
        if n == 0 {
            return Err(anyhow!("SMTP server closed connection unexpectedly"));
        }
        let trimmed = line.trim().to_string();
        // Multi-line SMTP responses have '-' at index 3 (e.g. "250-SIZE ..."), final line has ' '
        if trimmed.len() < 4 || trimmed.as_bytes()[3] != b'-' {
            last_line = trimmed;
            break;
        }
    }
    let got = last_line
        .get(0..3)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if got != want {
        return Err(anyhow!("SMTP error (expected {want}): {last_line}"));
    }
    Ok(())
}
