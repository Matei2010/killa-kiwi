use anyhow::{anyhow, Result};
use parking_lot::RwLock;
use serde::Deserialize;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_UPDATE_REPO: &str = "Matei2010/killa-kiwi";

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub asset_name: String,
    pub download_url: String,
    pub size_bytes: u64,
    pub notes: String,
    pub html_url: String,
}

#[derive(Debug, Clone, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate(String),
    Available(ReleaseInfo),
    Downloading {
        version: String,
        downloaded: u64,
        total: u64,
    },
    Error(String),
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Build a `ureq::Agent` explicitly configured with OS native TLS (Windows Schannel).
///
/// NOTE: In `ureq 2.x`, enabling the `"native-tls"` feature without `"tls"` (rustls)
/// does NOT install a default TLS connector — without `.tls_connector(...)`, every
/// `https://` call fails with `NoTlsConfig` ("cannot make HTTPS request").
fn build_https_agent(connect_secs: u64, read_secs: u64) -> Result<ureq::Agent> {
    let tls = ureq::native_tls::TlsConnector::new()
        .map_err(|e| anyhow!("Failed to initialize OS TLS: {e}"))?;
    Ok(ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .redirects(10)
        .timeout_connect(Duration::from_secs(connect_secs))
        .timeout_read(Duration::from_secs(read_secs))
        .build())
}

/// Remove leftover `*.old*.exe` or `*.update.tmp` files from previous self-updates.
pub fn cleanup_old_binary() {
    if let Ok(cur) = std::env::current_exe() {
        let stem = cur
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("killa-client")
            .to_string();
        let old_prefix = format!("{stem}.old");
        let tmp_name = format!("{stem}.update.tmp");
        if let Some(dir) = cur.parent() {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                        let is_old = name.starts_with(&old_prefix)
                            && name.to_ascii_lowercase().ends_with(".exe");
                        let is_tmp = name.eq_ignore_ascii_case(&tmp_name);
                        if (is_old || is_tmp) && path != cur {
                            let _ = std::fs::remove_file(&path);
                        }
                    }
                }
            }
        }
    }
}

fn old_exe_path(cur: &std::path::Path) -> PathBuf {
    let mut name = cur
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("killa-client")
        .to_string();
    name.push_str(".old.exe");
    cur.with_file_name(name)
}

fn old_exe_fallback_path(cur: &std::path::Path) -> PathBuf {
    let mut name = cur
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("killa-client")
        .to_string();
    name.push_str(&format!(".old-{}.exe", std::process::id()));
    cur.with_file_name(name)
}

fn tmp_exe_path(cur: &std::path::Path) -> PathBuf {
    let mut name = cur
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("killa-client")
        .to_string();
    name.push_str(".update.tmp");
    cur.with_file_name(name)
}

pub fn parse_semver(tag: &str) -> Option<(u32, u32, u32)> {
    let cleaned = tag.trim().trim_start_matches(['v', 'V']);
    let core = cleaned.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(remote_tag: &str, current_version: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current_version)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub fn normalize_repo(repo: &str) -> Option<String> {
    let r = repo
        .trim()
        .trim_start_matches("https://github.com/")
        .trim_start_matches("http://github.com/")
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let parts: Vec<&str> = r.split('/').collect();
    if parts.len() == 2 && !parts[0].is_empty() && !parts[1].is_empty() {
        Some(format!("{}/{}", parts[0], parts[1]))
    } else {
        None
    }
}

pub fn parse_tag_from_release_url(url: &str) -> Option<String> {
    let marker = "/releases/tag/";
    let idx = url.find(marker)?;
    let rest = &url[idx + marker.len()..];
    let tag = rest.split(['?', '#', '/']).next()?.trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

fn pick_windows_exe_asset(assets: &[GhAsset]) -> Option<&GhAsset> {
    assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("killa-client.exe"))
        .or_else(|| {
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe")
                    && a.name.to_ascii_lowercase().contains("client"))
        })
        .or_else(|| {
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        })
}

/// Fallback release discovery using the public HTML redirect at
/// `https://github.com/{slug}/releases/latest` (zero API rate limit).
pub fn fetch_latest_release_via_redirect(repo: &str) -> Result<ReleaseInfo> {
    let slug = normalize_repo(repo)
        .ok_or_else(|| anyhow!("Invalid GitHub repo format (expected owner/repo)"))?;
    let url = format!("https://github.com/{slug}/releases/latest");
    tracing::info!("UPDATER redirect fallback: GET {url}");
    let agent = build_https_agent(8, 15)?;
    let resp = agent
        .get(&url)
        .set("User-Agent", &format!("killa-kiwi-client/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| anyhow!("GitHub redirect check failed: {e}"))?;
    let status = resp.status();
    let final_url = resp.get_url().to_string();
    tracing::info!("UPDATER redirect fallback: HTTP {status} -> {final_url}");
    let tag = parse_tag_from_release_url(&final_url).ok_or_else(|| {
        anyhow!("Could not determine latest release tag from redirect URL: {final_url}")
    })?;
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let download_url = format!("https://github.com/{slug}/releases/download/{tag}/killa-client.exe");
    Ok(ReleaseInfo {
        version,
        tag,
        asset_name: "killa-client.exe".to_string(),
        download_url,
        size_bytes: 0,
        notes: String::new(),
        html_url: final_url,
    })
}

/// Fetch the latest remote GitHub Release metadata (independent of `CURRENT_VERSION`).
/// Tries the GitHub REST API first, then falls back to the rate-limit-free HTML redirect.
pub fn fetch_latest_release_info(repo: &str) -> Result<ReleaseInfo> {
    let slug = normalize_repo(repo)
        .ok_or_else(|| anyhow!("Invalid GitHub repo format (expected owner/repo)"))?;
    let api_url = format!("https://api.github.com/repos/{slug}/releases/latest");
    tracing::info!("UPDATER checking {slug} (current=v{CURRENT_VERSION}) via {api_url}");

    let api_result: Result<ReleaseInfo> = (|| {
        let agent = build_https_agent(8, 15)?;
        let resp = agent
            .get(&api_url)
            .set("User-Agent", &format!("killa-kiwi-client/{CURRENT_VERSION}"))
            .set("Accept", "application/vnd.github+json")
            .call()
            .map_err(|e| anyhow!("GitHub API check failed: {e}"))?;
        let status = resp.status();
        let rel: GhRelease = resp
            .into_json()
            .map_err(|e| anyhow!("GitHub API JSON parse failed: {e}"))?;
        tracing::info!(
            "UPDATER API response: HTTP {status} tag={} assets={}",
            rel.tag_name,
            rel.assets.len()
        );
        let asset = pick_windows_exe_asset(&rel.assets)
            .ok_or_else(|| anyhow!("Release {} has no Windows .exe asset", rel.tag_name))?;
        Ok(ReleaseInfo {
            version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
            tag: rel.tag_name,
            asset_name: asset.name.clone(),
            download_url: asset.browser_download_url.clone(),
            size_bytes: asset.size,
            notes: rel.body.unwrap_or_default(),
            html_url: rel.html_url,
        })
    })();

    match api_result {
        Ok(info) => Ok(info),
        Err(api_err) => {
            tracing::warn!("UPDATER API failed ({api_err}); trying HTML redirect fallback");
            match fetch_latest_release_via_redirect(&slug) {
                Ok(info) => Ok(info),
                Err(redir_err) => {
                    tracing::warn!("UPDATER redirect fallback also failed: {redir_err}");
                    Err(anyhow!("{api_err} (fallback: {redir_err})"))
                }
            }
        }
    }
}

fn fetch_latest_release(repo: &str) -> Result<Option<ReleaseInfo>> {
    let rel = fetch_latest_release_info(repo)?;
    let newer = is_newer_version(&rel.tag, CURRENT_VERSION);
    tracing::info!(
        "UPDATER compare: remote={} current=v{CURRENT_VERSION} newer={newer} asset={} ({} bytes) url={}",
        rel.tag,
        rel.asset_name,
        rel.size_bytes,
        rel.download_url
    );
    if newer {
        Ok(Some(rel))
    } else {
        Ok(None)
    }
}

/// Probe a release asset download URL using `Range: bytes=0-63` and verify HTTP 200/206 + PE `MZ`.
pub fn verify_download_reachable(download_url: &str) -> Result<(u16, bool)> {
    tracing::info!("UPDATER probing download reachability: {download_url}");
    let agent = build_https_agent(10, 15)?;
    let resp = agent
        .get(download_url)
        .set("User-Agent", &format!("killa-kiwi-client/{CURRENT_VERSION}"))
        .set("Range", "bytes=0-63")
        .call()
        .map_err(|e| anyhow!("Download probe failed: {e}"))?;
    let status = resp.status();
    let final_url = resp.get_url().to_string();
    let mut header = [0u8; 64];
    let mut reader = resp.into_reader();
    let n = reader.read(&mut header)?;
    let is_mz = n >= 2 && &header[..2] == b"MZ";
    tracing::info!(
        "UPDATER download probe: HTTP {status} bytes_read={n} is_mz={is_mz} final_url={final_url}"
    );
    if status != 200 && status != 206 {
        return Err(anyhow!("Unexpected HTTP status {status} from {final_url}"));
    }
    Ok((status, is_mz))
}

fn format_io_perm_hint(op: &str, path: &std::path::Path, e: &std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::PermissionDenied {
        anyhow!(
            "{op} denied for '{}' ({e}). Move killa-client.exe to Desktop/Downloads or run as Administrator.",
            path.display()
        )
    } else {
        anyhow!("{op} failed for '{}': {e}", path.display())
    }
}

fn download_replace_and_restart(rel: &ReleaseInfo, state: &Arc<RwLock<UpdateState>>) -> Result<()> {
    let cur_exe = std::env::current_exe()?;
    let tmp_path = tmp_exe_path(&cur_exe);
    let mut old_path = old_exe_path(&cur_exe);

    tracing::info!(
        "UPDATER download start: v{} url={} -> {}",
        rel.version,
        rel.download_url,
        tmp_path.display()
    );

    let agent = build_https_agent(10, 60)?;
    let resp = agent
        .get(&rel.download_url)
        .set("User-Agent", &format!("killa-kiwi-client/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| anyhow!("Download failed: {e}"))?;

    let status = resp.status();
    let total = resp
        .header("content-length")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(rel.size_bytes);
    tracing::info!(
        "UPDATER download connected: HTTP {status} content_length={total} final_url={}",
        resp.get_url()
    );

    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(&tmp_path)
        .map_err(|e| format_io_perm_hint("Creating temp update file", &tmp_path, &e))?;
    let mut buf = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut first_two = [0u8; 2];
    let mut got_magic = 0usize;

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if got_magic < 2 {
            let take = (2 - got_magic).min(n);
            first_two[got_magic..got_magic + take].copy_from_slice(&buf[..take]);
            got_magic += take;
        }
        file.write_all(&buf[..n])?;
        downloaded += n as u64;
        *state.write() = UpdateState::Downloading {
            version: rel.version.clone(),
            downloaded,
            total,
        };
    }
    file.flush()?;
    drop(file);

    let is_mz = got_magic == 2 && &first_two == b"MZ";
    tracing::info!(
        "UPDATER download complete: {downloaded} bytes, is_mz={is_mz}"
    );

    // Sanity check PE header ("MZ") & reasonable binary size.
    if !is_mz || downloaded < 512_000 {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(anyhow!(
            "Downloaded file failed integrity check ({downloaded} bytes, PE MZ={is_mz})"
        ));
    }

    if old_path.exists() {
        if let Err(e) = std::fs::remove_file(&old_path) {
            tracing::warn!(
                "UPDATER could not remove existing '{}' ({e}); using fallback old path",
                old_path.display()
            );
            old_path = old_exe_fallback_path(&cur_exe);
        }
    }

    tracing::info!(
        "UPDATER swapping '{}' -> '{}' and '{}' -> '{}'",
        cur_exe.display(),
        old_path.display(),
        tmp_path.display(),
        cur_exe.display()
    );
    std::fs::rename(&cur_exe, &old_path)
        .map_err(|e| format_io_perm_hint("Moving current executable aside", &cur_exe, &e))?;
    if let Err(e) = std::fs::rename(&tmp_path, &cur_exe) {
        let _ = std::fs::rename(&old_path, &cur_exe);
        return Err(format_io_perm_hint(
            "Installing updated executable",
            &cur_exe,
            &e,
        ));
    }

    // Spawn the updated binary cleanly and exit this process.
    let args: Vec<String> = std::env::args().skip(1).collect();
    tracing::info!(
        "UPDATER respawning '{}' with {} args",
        cur_exe.display(),
        args.len()
    );
    std::process::Command::new(&cur_exe)
        .args(args)
        .spawn()
        .map_err(|e| anyhow!("Update installed, but failed to restart: {e}"))?;
    std::process::exit(0);
}

#[derive(Clone, Default)]
pub struct UpdaterHandle {
    state: Arc<RwLock<UpdateState>>,
}

impl UpdaterHandle {
    pub fn state(&self) -> UpdateState {
        self.state.read().clone()
    }

    pub fn clear_error(&self) {
        let mut st = self.state.write();
        if matches!(*st, UpdateState::Error(_)) {
            *st = UpdateState::Idle;
        }
    }

    pub fn check_now(&self, repo: String) {
        let repo_trim = repo.trim().to_string();
        if repo_trim.is_empty() {
            tracing::warn!("UPDATER check_now skipped: empty repo");
            return;
        }
        if matches!(
            *self.state.read(),
            UpdateState::Checking | UpdateState::Downloading { .. }
        ) {
            tracing::info!("UPDATER check_now skipped: already busy");
            return;
        }
        *self.state.write() = UpdateState::Checking;
        let st = self.state.clone();
        let _ = std::thread::Builder::new()
            .name("killa-update-check".into())
            .spawn(move || match fetch_latest_release(&repo_trim) {
                Ok(Some(rel)) => {
                    tracing::info!("UPDATER update available: v{}", rel.version);
                    *st.write() = UpdateState::Available(rel);
                }
                Ok(None) => {
                    tracing::info!("UPDATER up to date (v{CURRENT_VERSION})");
                    *st.write() = UpdateState::UpToDate(CURRENT_VERSION.to_string());
                }
                Err(e) => {
                    tracing::error!("UPDATER check failed: {e}");
                    *st.write() = UpdateState::Error(e.to_string());
                }
            });
    }

    pub fn install_and_restart(&self, rel: ReleaseInfo) {
        if matches!(*self.state.read(), UpdateState::Downloading { .. }) {
            return;
        }
        *self.state.write() = UpdateState::Downloading {
            version: rel.version.clone(),
            downloaded: 0,
            total: rel.size_bytes,
        };
        let st = self.state.clone();
        let _ = std::thread::Builder::new()
            .name("killa-update-install".into())
            .spawn(move || {
                if let Err(e) = download_replace_and_restart(&rel, &st) {
                    tracing::error!("UPDATER install failed: {e}");
                    *st.write() = UpdateState::Error(e.to_string());
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_comparison() {
        assert_eq!(parse_semver("v0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_semver("1.4.2-beta.1"), Some((1, 4, 2)));
        assert!(is_newer_version("v0.2.1", "0.2.0"));
        assert!(is_newer_version("v1.0.0", "0.9.9"));
        assert!(!is_newer_version("v0.2.0", "0.2.0"));
        assert!(!is_newer_version("v0.1.9", "0.2.0"));
        assert_eq!(
            normalize_repo("https://github.com/matei/killa-kiwi.git"),
            Some("matei/killa-kiwi".into())
        );
    }

    #[test]
    fn parse_redirect_release_tag() {
        assert_eq!(
            parse_tag_from_release_url(
                "https://github.com/Matei2010/killa-kiwi/releases/tag/v0.2.1"
            ),
            Some("v0.2.1".into())
        );
        assert_eq!(
            parse_tag_from_release_url(
                "https://github.com/Matei2010/killa-kiwi/releases/tag/v0.2.2?foo=bar#top"
            ),
            Some("v0.2.2".into())
        );
        assert_eq!(
            parse_tag_from_release_url("https://github.com/Matei2010/killa-kiwi/releases"),
            None
        );
    }
}
