use anyhow::Result;
use crossbeam_channel::Sender;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Selectable game/app window for video + WASAPI per-process audio loopback.
#[derive(Debug, Clone)]
pub struct WindowTarget {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub width: u32,
    pub height: u32,
}

/// Enumerate visible top-level windows with titles for window streaming & per-app audio.
pub fn list_capture_windows() -> Vec<WindowTarget> {
    #[cfg(windows)]
    {
        win::list_windows()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Loopback capture target mode for Windows WASAPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackMode {
    /// Capture ONLY this specific process ID and its child processes (game/app window).
    IncludeProcess(u32),
    /// Capture ALL Windows desktop/game/music audio EXCEPT Killa Kiwi's own process tree
    /// (Windows 10 20H2+ / Win11 `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`).
    /// Prevents friends from hearing themselves echoed back in full-monitor streams!
    ExcludeSelf,
    /// Capture the entire Windows default render loopback (includes Killa Kiwi audio — for clips).
    WholeDesktop,
}

/// Handle to stop a running WASAPI Process Loopback (or default render loopback) capture thread.
pub struct AppAudioCapture {
    stop: Arc<AtomicBool>,
}

impl AppAudioCapture {
    /// Start capturing stereo 48 kHz f32 PCM audio from a specific PID (Windows 10 20H2+ / Win11),
    /// or full system render loopback if `pid == 0`.
    pub fn start(pid: u32, pcm_tx: Sender<Vec<f32>>) -> Result<Self> {
        let mode = if pid > 0 {
            LoopbackMode::IncludeProcess(pid)
        } else {
            LoopbackMode::WholeDesktop
        };
        Self::start_with_mode(mode, pcm_tx)
    }

    /// Start capturing stereo 48 kHz f32 PCM audio with an explicit `LoopbackMode`.
    pub fn start_with_mode(mode: LoopbackMode, pcm_tx: Sender<Vec<f32>>) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        {
            let stop_flag = stop.clone();
            std::thread::Builder::new()
                .name("killa-app-audio".into())
                .spawn(move || {
                    if let Err(e) = win::run_loopback(mode, stop_flag, pcm_tx) {
                        tracing::warn!("app audio loopback ({mode:?}) stopped: {e}");
                    }
                })?;
        }
        #[cfg(not(windows))]
        {
            let _ = (mode, pcm_tx);
        }
        Ok(Self { stop })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for AppAudioCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::collections::VecDeque;
    use wasapi::{AudioClient, Direction, SampleType, ShareMode, StreamMode, WaveFormat};
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };

    pub fn list_windows() -> Vec<WindowTarget> {
        let mut results: Vec<WindowTarget> = Vec::new();
        let ptr = &mut results as *mut Vec<WindowTarget>;
        unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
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
            let title = String::from_utf16_lossy(&buf[..got as usize]).trim().to_string();
            if title.is_empty() || title == "Program Manager" || title == "Windows Input Experience" {
                return BOOL(1);
            }
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return BOOL(1);
            }
            let w = (rect.right - rect.left).max(0) as u32;
            let h = (rect.bottom - rect.top).max(0) as u32;
            if w < 120 || h < 80 {
                return BOOL(1);
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let vec = &mut *(lparam.0 as *mut Vec<WindowTarget>);
            vec.push(WindowTarget {
                hwnd: hwnd.0 as isize,
                pid,
                title,
                width: w,
                height: h,
            });
            BOOL(1)
        }
        unsafe {
            let _ = EnumWindows(Some(callback), LPARAM(ptr as isize));
        }
        results
    }

    fn open_default_render_client() -> Result<AudioClient> {
        let enumerator = wasapi::DeviceEnumerator::new()
            .map_err(|e| anyhow::anyhow!("device enumerator failed: {e}"))?;
        let device = enumerator
            .get_default_device(Direction::Render)
            .map_err(|e| anyhow::anyhow!("default render device failed: {e}"))?;
        device
            .get_iaudioclient()
            .map_err(|e| anyhow::anyhow!("get_iaudioclient failed: {e}"))
    }

    pub fn run_loopback(
        mode: LoopbackMode,
        stop: Arc<AtomicBool>,
        pcm_tx: Sender<Vec<f32>>,
    ) -> Result<()> {
        let _ = wasapi::initialize_mta();

        // Explicit 48 kHz stereo f32 format (NEVER call get_mixformat on process loopback!).
        let desired = WaveFormat::new(32, 32, SampleType::Float, 48_000, 2, None);

        let mut audio_client = match mode {
            LoopbackMode::IncludeProcess(pid) => {
                tracing::info!("WASAPI loopback: capturing ONLY process tree PID={pid}");
                AudioClient::new_application_loopback_client(pid, true)
                    .map_err(|e| anyhow::anyhow!("process loopback init failed for PID {pid}: {e}"))?
            }
            LoopbackMode::ExcludeSelf => {
                let self_pid = std::process::id();
                match AudioClient::new_application_loopback_client(self_pid, false) {
                    Ok(client) => {
                        tracing::info!(
                            "WASAPI loopback: capturing ALL desktop audio EXCLUDING Killa Kiwi PID={self_pid} (zero voice echo!)"
                        );
                        client
                    }
                    Err(e) => {
                        tracing::warn!(
                            "WASAPI ExcludeSelf loopback unavailable ({e}); falling back to default render loopback"
                        );
                        open_default_render_client()?
                    }
                }
            }
            LoopbackMode::WholeDesktop => open_default_render_client()?,
        };

        let stream_mode = StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: 100_000, // 10ms — aligns 1:1 with 10ms Opus frames for minimal jitter!
        };
        audio_client
            .initialize_client(&desired, Direction::Capture, stream_mode, None)
            .map_err(|e| anyhow::anyhow!("initialize loopback client failed: {e}"))?;

        let h_event = audio_client
            .set_get_eventhandle()
            .map_err(|e| anyhow::anyhow!("loopback event handle failed: {e}"))?;
        let capture = audio_client
            .get_audiocaptureclient()
            .map_err(|e| anyhow::anyhow!("get_audiocaptureclient failed: {e}"))?;

        audio_client
            .start_stream()
            .map_err(|e| anyhow::anyhow!("start loopback stream failed: {e}"))?;

        let mut sample_queue = VecDeque::<u8>::with_capacity(64 * 1024);
        let mut chunk_f32 = Vec::<f32>::with_capacity(1920);
        let bytes_per_frame = 8; // 2 ch * 4 bytes f32

        while !stop.load(Ordering::Relaxed) {
            let _ = h_event.wait_for_event(20);
            sample_queue.clear();
            if capture.read_from_device_to_deque(&mut sample_queue).is_err() {
                continue;
            }
            if sample_queue.len() < bytes_per_frame {
                continue;
            }
            chunk_f32.clear();
            let usable = (sample_queue.len() / bytes_per_frame) * bytes_per_frame;
            let raw: Vec<u8> = sample_queue.drain(..usable).collect();
            for bytes in raw.chunks_exact(4) {
                chunk_f32.push(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
            }
            if !chunk_f32.is_empty() {
                let _ = pcm_tx.try_send(chunk_f32.clone());
            }
        }

        let _ = audio_client.stop_stream();
        let _ = ShareMode::Shared; // silence unused import if needed
        Ok(())
    }
}
