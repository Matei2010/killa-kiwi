use anyhow::{anyhow, Result};
use parking_lot::RwLock;
use serde::Deserialize;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;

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

/// Remove any leftover `*.old.exe` from a previous self-update.
pub fn cleanup_old_binary() {
    if let Ok(cur) = std::env::current_exe() {
        let old = old_exe_path(&cur);
        if old.exists() {
            let _ = std::fs::remove_file(old);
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

fn normalize_repo(repo: &str) -> Option<String> {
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

fn fetch_latest_release(repo: &str) -> Result<Option<ReleaseInfo>> {
    let slug = normalize_repo(repo)
        .ok_or_else(|| anyhow!("Invalid GitHub repo format (expected owner/repo)"))?;
    let url = format!("https://api.github.com/repos/{slug}/releases/latest");
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(8))
        .timeout_read(std::time::Duration::from_secs(15))
        .build();
    let resp = agent
        .get(&url)
        .set("User-Agent", &format!("killa-kiwi-client/{CURRENT_VERSION}"))
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| anyhow!("GitHub check failed: {e}"))?;
    let rel: GhRelease = resp.into_json()?;
    if !is_newer_version(&rel.tag_name, CURRENT_VERSION) {
        return Ok(None);
    }
    let asset = pick_windows_exe_asset(&rel.assets)
        .ok_or_else(|| anyhow!("Release {} has no Windows .exe asset", rel.tag_name))?;
    Ok(Some(ReleaseInfo {
        version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
        tag: rel.tag_name,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        size_bytes: asset.size,
        notes: rel.body.unwrap_or_default(),
        html_url: rel.html_url,
    }))
}

fn download_replace_and_restart(rel: &ReleaseInfo, state: &Arc<RwLock<UpdateState>>) -> Result<()> {
    let cur_exe = std::env::current_exe()?;
    let tmp_path = tmp_exe_path(&cur_exe);
    let old_path = old_exe_path(&cur_exe);

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(60))
        .build();
    let resp = agent
        .get(&rel.download_url)
        .set("User-Agent", &format!("killa-kiwi-client/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| anyhow!("Download failed: {e}"))?;

    let total = resp
        .header("content-length")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(rel.size_bytes);

    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(&tmp_path)?;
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

    // Sanity check PE header ("MZ") & reasonable binary size.
    if got_magic < 2 || &first_two != b"MZ" || downloaded < 512_000 {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(anyhow!(
            "Downloaded file failed integrity check ({downloaded} bytes)"
        ));
    }

    if old_path.exists() {
        let _ = std::fs::remove_file(&old_path);
    }
    std::fs::rename(&cur_exe, &old_path)?;
    if let Err(e) = std::fs::rename(&tmp_path, &cur_exe) {
        let _ = std::fs::rename(&old_path, &cur_exe);
        return Err(anyhow!("Failed installing update binary: {e}"));
    }

    // Spawn the updated binary cleanly and exit this process.
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::Command::new(&cur_exe).args(args).spawn()?;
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

    pub fn check_now(&self, repo: String) {
        let repo_trim = repo.trim().to_string();
        if repo_trim.is_empty() {
            return;
        }
        if matches!(
            *self.state.read(),
            UpdateState::Checking | UpdateState::Downloading { .. }
        ) {
            return;
        }
        *self.state.write() = UpdateState::Checking;
        let st = self.state.clone();
        let _ = std::thread::Builder::new()
            .name("killa-update-check".into())
            .spawn(move || match fetch_latest_release(&repo_trim) {
                Ok(Some(rel)) => *st.write() = UpdateState::Available(rel),
                Ok(None) => *st.write() = UpdateState::UpToDate(CURRENT_VERSION.to_string()),
                Err(e) => *st.write() = UpdateState::Error(e.to_string()),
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
}
