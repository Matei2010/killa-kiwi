//! Read-only Windows Rich Presence detector:
//! - Detects currently running games (strictly read-only window & process-name inspection — anti-cheat safe!)
//! - Live Spotify plugin: detects currently playing track & artist from Spotify.exe + sends media key controls
//! - System-wide idle timer (`GetLastInputInfo`) for automatic Online -> Away switching

use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalActivitySnapshot {
    pub detected_game: Option<String>,
    pub detected_game_started_unix_ms: Option<i64>,
    pub spotify_running: bool,
    pub spotify_playing: bool,
    pub spotify_track: Option<String>,
    pub spotify_artist: Option<String>,
    pub idle_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpotifyMediaCmd {
    Prev,
    PlayPause,
    Next,
}

pub struct ActivityMonitor {
    snapshot: Arc<RwLock<LocalActivitySnapshot>>,
    stop: Arc<AtomicBool>,
}

impl ActivityMonitor {
    pub fn start() -> Self {
        let snapshot = Arc::new(RwLock::new(LocalActivitySnapshot::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let snap_bg = snapshot.clone();
        let stop_bg = stop.clone();

        let _ = std::thread::Builder::new()
            .name("killa-activity-monitor".into())
            .spawn(move || {
                let mut current_game: Option<String> = None;
                let mut current_game_start: Option<i64> = None;

                while !stop_bg.load(Ordering::Relaxed) {
                    let probe = probe_once();
                    if probe.detected_game != current_game {
                        current_game = probe.detected_game.clone();
                        current_game_start = current_game
                            .as_ref()
                            .map(|_| chrono::Utc::now().timestamp_millis());
                    }
                    let mut out = probe;
                    out.detected_game_started_unix_ms = current_game_start;
                    *snap_bg.write() = out;

                    // Sleep in short slices so Drop exits promptly.
                    for _ in 0..25 {
                        if stop_bg.load(Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            });

        Self { snapshot, stop }
    }

    pub fn snapshot(&self) -> LocalActivitySnapshot {
        self.snapshot.read().clone()
    }
}

impl Drop for ActivityMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Format elapsed duration since `started_unix_ms` as compact `"42m"` or `"1h 12m"`.
pub fn format_elapsed_since(started_unix_ms: i64) -> String {
    let now = chrono::Utc::now().timestamp_millis();
    let secs = ((now - started_unix_ms).max(0) / 1000) as u64;
    let mins = secs / 60;
    let hrs = mins / 60;
    if hrs > 0 {
        format!("{hrs}h {}m", mins % 60)
    } else if mins > 0 {
        format!("{mins}m")
    } else {
        "<1m".to_string()
    }
}

/// Curated read-only game & app matcher (`exe_lower`, `title_substr_lower` -> friendly display name).
fn match_game(exe_lower: &str, title: &str) -> Option<&'static str> {
    let exact: &[(&str, &str)] = &[
        ("valorant-win64-shipping.exe", "VALORANT"),
        ("valorant.exe", "VALORANT"),
        ("cs2.exe", "Counter-Strike 2"),
        ("league of legends.exe", "League of Legends"),
        ("fortniteclient-win64-shipping.exe", "Fortnite"),
        ("r5apex.exe", "Apex Legends"),
        ("overwatch.exe", "Overwatch 2"),
        ("rocketleague.exe", "Rocket League"),
        ("gta5.exe", "Grand Theft Auto V"),
        ("gta5_enhanced.exe", "Grand Theft Auto V"),
        ("fivem.exe", "FiveM"),
        ("eldenring.exe", "Elden Ring"),
        ("cyberpunk2077.exe", "Cyberpunk 2077"),
        ("rustclient.exe", "Rust"),
        ("cod.exe", "Call of Duty"),
        ("rainbowsix.exe", "Rainbow Six Siege"),
        ("rainbowsix_vulkan.exe", "Rainbow Six Siege"),
        ("bg3.exe", "Baldur's Gate 3"),
        ("bg3_dx11.exe", "Baldur's Gate 3"),
        ("project8.exe", "Deadlock"),
        ("marvel-win64-shipping.exe", "Marvel Rivals"),
        ("helldivers2.exe", "Helldivers 2"),
        ("pathofexilesteam.exe", "Path of Exile 2"),
        ("pathofexile_x64steam.exe", "Path of Exile"),
        ("dota2.exe", "Dota 2"),
        ("wow.exe", "World of Warcraft"),
        ("robloxplayerbeta.exe", "Roblox"),
        ("terraria.exe", "Terraria"),
        ("stardew valley.exe", "Stardew Valley"),
        ("escapefromtarkov.exe", "Escape from Tarkov"),
        ("tslgame.exe", "PUBG: BATTLEGROUNDS"),
        ("deadbydaylight-win64-shipping.exe", "Dead by Daylight"),
        ("phasmophobia.exe", "Phasmophobia"),
        ("lethal company.exe", "Lethal Company"),
        ("repo.exe", "R.E.P.O."),
        ("minecraft.windows.exe", "Minecraft"),
        ("osu!.exe", "osu!"),
        ("geometrydash.exe", "Geometry Dash"),
        ("palworld-win64-shipping.exe", "Palworld"),
        ("destiny2.exe", "Destiny 2"),
        ("warframe.x64.exe", "Warframe"),
        ("genshinimpact.exe", "Genshin Impact"),
        ("starrail.exe", "Honkai: Star Rail"),
        ("zenlesszonezero.exe", "Zenless Zone Zero"),
        ("blender.exe", "Blender"),
    ];
    for &(exe, name) in exact {
        if exe_lower == exe {
            return Some(name);
        }
    }
    let tl = title.to_ascii_lowercase();
    if (exe_lower == "javaw.exe" || exe_lower == "java.exe") && tl.contains("minecraft") {
        return Some("Minecraft");
    }
    if exe_lower == "code.exe" {
        return Some("Visual Studio Code");
    }
    if tl.starts_with("valorant") {
        return Some("VALORANT");
    }
    None
}

/// Parse Spotify's Windows title (`"Artist - Track Title"` when playing, `"Spotify*"` when paused).
fn parse_spotify_title(title: &str) -> Option<(String, String)> {
    let t = title.trim();
    if t.is_empty()
        || t.eq_ignore_ascii_case("Spotify")
        || t.eq_ignore_ascii_case("Spotify Free")
        || t.eq_ignore_ascii_case("Spotify Premium")
        || t.eq_ignore_ascii_case("Advertisement")
    {
        return None;
    }
    if let Some((artist, track)) = t.split_once(" - ") {
        let a = artist.trim();
        let tr = track.trim();
        if !a.is_empty() && !tr.is_empty() {
            return Some((a.to_string(), tr.to_string()));
        }
    }
    None
}

#[cfg(windows)]
pub fn send_spotify_media_cmd(cmd: SpotifyMediaCmd) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
        VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
    };
    let vk: VIRTUAL_KEY = match cmd {
        SpotifyMediaCmd::Prev => VK_MEDIA_PREV_TRACK,
        SpotifyMediaCmd::PlayPause => VK_MEDIA_PLAY_PAUSE,
        SpotifyMediaCmd::Next => VK_MEDIA_NEXT_TRACK,
    };
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(not(windows))]
pub fn send_spotify_media_cmd(_cmd: SpotifyMediaCmd) {}

#[cfg(windows)]
fn system_idle_seconds() -> u64 {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii).as_bool() {
            let now = GetTickCount();
            let diff_ms = now.wrapping_sub(lii.dwTime) as u64;
            diff_ms / 1000
        } else {
            0
        }
    }
}

#[cfg(windows)]
fn process_exe_name_readonly(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        std::path::Path::new(&full)
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
    }
}

#[cfg(windows)]
fn probe_once() -> LocalActivitySnapshot {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible,
    };

    struct Collect {
        game: Option<String>,
        spotify_running: bool,
        spotify_playing: bool,
        spotify_artist: Option<String>,
        spotify_track: Option<String>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam.0 as *mut Collect);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return BOOL(1);
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let got = GetWindowTextW(hwnd, &mut buf);
        if got <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&buf[..got as usize]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return BOOL(1);
        }
        let Some(exe) = process_exe_name_readonly(pid) else {
            return BOOL(1);
        };

        if exe == "spotify.exe" {
            state.spotify_running = true;
            if let Some((artist, track)) = parse_spotify_title(&title) {
                state.spotify_playing = true;
                state.spotify_artist = Some(artist);
                state.spotify_track = Some(track);
            }
        } else if state.game.is_none() {
            if let Some(g) = match_game(&exe, &title) {
                state.game = Some(g.to_string());
            }
        }
        BOOL(1)
    }

    let mut col = Collect {
        game: None,
        spotify_running: false,
        spotify_playing: false,
        spotify_artist: None,
        spotify_track: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut col as *mut Collect as isize));
    }

    LocalActivitySnapshot {
        detected_game: col.game,
        detected_game_started_unix_ms: None,
        spotify_running: col.spotify_running,
        spotify_playing: col.spotify_playing,
        spotify_track: col.spotify_track,
        spotify_artist: col.spotify_artist,
        idle_secs: system_idle_seconds(),
    }
}

#[cfg(not(windows))]
fn probe_once() -> LocalActivitySnapshot {
    LocalActivitySnapshot::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_title_parsing() {
        assert_eq!(
            parse_spotify_title("Daft Punk - Harder, Better, Faster, Stronger"),
            Some((
                "Daft Punk".into(),
                "Harder, Better, Faster, Stronger".into()
            ))
        );
        assert_eq!(parse_spotify_title("Spotify Premium"), None);
        assert_eq!(parse_spotify_title("Spotify Free"), None);
    }

    #[test]
    fn game_matching() {
        assert_eq!(
            match_game("valorant-win64-shipping.exe", "VALORANT  "),
            Some("VALORANT")
        );
        assert_eq!(
            match_game("javaw.exe", "Minecraft 1.21.4 - Multiplayer"),
            Some("Minecraft")
        );
        assert_eq!(match_game("notepad.exe", "Untitled"), None);
    }
}
