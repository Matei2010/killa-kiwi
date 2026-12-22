use anyhow::Result;
use crossbeam_channel::Sender;
use killa_protocol::compute_temporal_id;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct MonitorTarget {
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
}

#[derive(Debug, Clone)]
pub enum CaptureSource {
    Monitor(usize),
    Window { hwnd: isize, title: String },
}

/// Raw captured RGBA frame ready for encoding.
pub struct CapturedFrame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub frame_idx: u64,
    pub temporal_id: u8,
    pub timestamp_us: u64,
}

pub fn list_monitors() -> Vec<MonitorTarget> {
    #[cfg(windows)]
    {
        win::list_monitors()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub struct ScreenCapturer {
    stop: Arc<AtomicBool>,
}

impl ScreenCapturer {
    /// Start capturing frames at exact `target_fps` (up to 144/240fps on Windows DXGI).
    pub fn start(
        source: CaptureSource,
        target_fps: u32,
        out_w: u32,
        out_h: u32,
        temporal_layers: bool,
        tx: Sender<CapturedFrame>,
    ) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        std::thread::Builder::new()
            .name("killa-video-capture".into())
            .spawn(move || {
                #[cfg(windows)]
                {
                    if let Err(e) =
                        win::capture_loop(source, target_fps, out_w, out_h, temporal_layers, stop_flag, tx)
                    {
                        tracing::warn!("screen capture loop ended: {e}");
                    }
                }
                #[cfg(not(windows))]
                {
                    let _ = (source, target_fps, out_w, out_h, temporal_layers, stop_flag, tx);
                }
            })?;
        Ok(Self { stop })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for ScreenCapturer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::killa_raw::{bgra_to_rgba, scale_rgba};
    use windows::core::Interface;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
        DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsWindow};

    struct TimerPeriodGuard;
    impl TimerPeriodGuard {
        fn acquire() -> Self {
            unsafe {
                let _ = timeBeginPeriod(1);
            }
            Self
        }
    }
    impl Drop for TimerPeriodGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }

    pub fn list_monitors() -> Vec<MonitorTarget> {
        let mut monitors = Vec::new();
        unsafe {
            let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
                return monitors;
            };
            let mut global_idx = 0usize;
            for adapter_idx in 0..8 {
                let Ok(adapter) = factory.EnumAdapters1(adapter_idx) else {
                    break;
                };
                for output_idx in 0..8 {
                    let Ok(output) = adapter.EnumOutputs(output_idx) else {
                        break;
                    };
                    if let Ok(desc) = output.GetDesc() {
                        let w = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left).max(0) as u32;
                        let h = (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top).max(0) as u32;
                        let end = desc
                            .DeviceName
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(desc.DeviceName.len());
                        let name = String::from_utf16_lossy(&desc.DeviceName[..end]);
                        monitors.push(MonitorTarget {
                            index: global_idx,
                            name: format!("Display {} ({}x{}) [{}]", global_idx + 1, w, h, name),
                            width: w,
                            height: h,
                            is_primary: desc.DesktopCoordinates.left == 0 && desc.DesktopCoordinates.top == 0,
                        });
                        global_idx += 1;
                    }
                }
            }
        }
        monitors
    }

    pub fn capture_loop(
        source: CaptureSource,
        target_fps: u32,
        out_w: u32,
        out_h: u32,
        temporal_layers: bool,
        stop: Arc<AtomicBool>,
        tx: Sender<CapturedFrame>,
    ) -> Result<()> {
        let _timer = TimerPeriodGuard::acquire();
        let fps = target_fps.clamp(15, 240);
        let frame_interval = Duration::from_nanos(1_000_000_000 / fps as u64);
        let start = Instant::now();
        let mut next_deadline = start;
        let mut frame_idx: u64 = 0;

        match source {
            CaptureSource::Monitor(mon_idx) => {
                let mut dxgi = DxgiMonitorCapturer::new(mon_idx)?;
                let mut last_rgba = vec![0u8; (out_w * out_h * 4) as usize];
                let mut raw_rgba = Vec::new();

                while !stop.load(Ordering::Relaxed) {
                    let wait_ms = (frame_interval.as_millis() as u32).clamp(1, 16);
                    match dxgi.grab_frame_bgra(wait_ms) {
                        Ok(Some((bgra, w, h))) => {
                            bgra_to_rgba(&bgra, &mut raw_rgba);
                            last_rgba = scale_rgba(&raw_rgba, w as usize, h as usize, out_w as usize, out_h as usize);
                        }
                        Ok(None) => {
                            // Static screen: repeat last frame cleanly at target FPS.
                        }
                        Err(e) => {
                            tracing::debug!("DXGI re-initializing after error: {e}");
                            std::thread::sleep(Duration::from_millis(50));
                            if let Ok(new_dxgi) = DxgiMonitorCapturer::new(mon_idx) {
                                dxgi = new_dxgi;
                            }
                        }
                    }

                    let tid = compute_temporal_id(frame_idx, fps, false, temporal_layers);
                    let frame = CapturedFrame {
                        rgba: last_rgba.clone(),
                        width: out_w,
                        height: out_h,
                        frame_idx,
                        temporal_id: tid,
                        timestamp_us: start.elapsed().as_micros() as u64,
                    };
                    // Drop oldest if encoder falls behind (prevents latency buildup!).
                    let _ = tx.try_send(frame);
                    frame_idx += 1;

                    next_deadline += frame_interval;
                    let now = Instant::now();
                    if next_deadline > now {
                        let rem = next_deadline - now;
                        if rem > Duration::from_millis(2) {
                            std::thread::sleep(rem - Duration::from_millis(1));
                        }
                        while Instant::now() < next_deadline {
                            std::hint::spin_loop();
                        }
                    } else if now - next_deadline > frame_interval * 4 {
                        next_deadline = now;
                    }
                }
            }
            CaptureSource::Window { hwnd, .. } => {
                let target = HWND(hwnd as *mut _);
                let mut raw_rgba = Vec::new();
                let mut bgra_buf = Vec::new();

                while !stop.load(Ordering::Relaxed) {
                    unsafe {
                        if !IsWindow(Some(target)).as_bool() {
                            break;
                        }
                    }
                    if let Some((w, h)) = grab_window_bgra(target, &mut bgra_buf) {
                        bgra_to_rgba(&bgra_buf, &mut raw_rgba);
                        let scaled = scale_rgba(&raw_rgba, w as usize, h as usize, out_w as usize, out_h as usize);
                        let tid = compute_temporal_id(frame_idx, fps, false, temporal_layers);
                        let _ = tx.try_send(CapturedFrame {
                            rgba: scaled,
                            width: out_w,
                            height: out_h,
                            frame_idx,
                            temporal_id: tid,
                            timestamp_us: start.elapsed().as_micros() as u64,
                        });
                        frame_idx += 1;
                    }

                    next_deadline += frame_interval;
                    let now = Instant::now();
                    if next_deadline > now {
                        std::thread::sleep(next_deadline - now);
                    } else {
                        next_deadline = now;
                    }
                }
            }
        }
        Ok(())
    }

    struct DxgiMonitorCapturer {
        _device: ID3D11Device,
        context: ID3D11DeviceContext,
        dupl: IDXGIOutputDuplication,
        staging: Option<ID3D11Texture2D>,
        staging_w: u32,
        staging_h: u32,
        bgra_buf: Vec<u8>,
    }

    impl DxgiMonitorCapturer {
        fn new(target_mon_idx: usize) -> Result<Self> {
            unsafe {
                let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
                let mut cur = 0usize;
                for adapter_idx in 0..8 {
                    let Ok(adapter) = factory.EnumAdapters1(adapter_idx) else {
                        break;
                    };
                    for output_idx in 0..8 {
                        let Ok(output) = adapter.EnumOutputs(output_idx) else {
                            break;
                        };
                        if cur == target_mon_idx {
                            let mut device: Option<ID3D11Device> = None;
                            let mut context: Option<ID3D11DeviceContext> = None;
                            let levels = [D3D_FEATURE_LEVEL_11_0];
                            D3D11CreateDevice(
                                &adapter,
                                D3D_DRIVER_TYPE_HARDWARE,
                                windows::Win32::Foundation::HMODULE::default(),
                                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                                Some(&levels),
                                D3D11_SDK_VERSION,
                                Some(&mut device),
                                None,
                                Some(&mut context),
                            )?;
                            let device = device.ok_or_else(|| anyhow::anyhow!("D3D11 device missing"))?;
                            let context = context.ok_or_else(|| anyhow::anyhow!("D3D11 context missing"))?;
                            let output1: IDXGIOutput1 = output.cast()?;
                            let dupl = output1.DuplicateOutput(&device)?;
                            return Ok(Self {
                                _device: device,
                                context,
                                dupl,
                                staging: None,
                                staging_w: 0,
                                staging_h: 0,
                                bgra_buf: Vec::new(),
                            });
                        }
                        cur += 1;
                    }
                }
                anyhow::bail!("monitor index {target_mon_idx} not found")
            }
        }

        fn grab_frame_bgra(&mut self, timeout_ms: u32) -> Result<Option<(Vec<u8>, u32, u32)>> {
            unsafe {
                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut resource: Option<IDXGIResource> = None;
                let hr = self.dupl.AcquireNextFrame(timeout_ms, &mut info, &mut resource);
                if let Err(e) = hr {
                    if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                        return Ok(None);
                    }
                    if e.code() == DXGI_ERROR_ACCESS_LOST {
                        anyhow::bail!("DXGI_ERROR_ACCESS_LOST");
                    }
                    return Err(e.into());
                }

                let res = resource.ok_or_else(|| anyhow::anyhow!("null DXGI resource"))?;
                let tex: ID3D11Texture2D = match res.cast() {
                    Ok(t) => t,
                    Err(e) => {
                        let _ = self.dupl.ReleaseFrame();
                        return Err(e.into());
                    }
                };
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);

                if self.staging.is_none() || self.staging_w != desc.Width || self.staging_h != desc.Height {
                    let mut sdesc = desc;
                    sdesc.Usage = D3D11_USAGE_STAGING;
                    sdesc.BindFlags = 0;
                    sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                    sdesc.MiscFlags = 0;
                    sdesc.MipLevels = 1;
                    sdesc.ArraySize = 1;
                    let mut staging_tex: Option<ID3D11Texture2D> = None;
                    self._device.CreateTexture2D(&sdesc, None, Some(&mut staging_tex))?;
                    self.staging = staging_tex;
                    self.staging_w = desc.Width;
                    self.staging_h = desc.Height;
                }

                let staging = self.staging.as_ref().unwrap();
                self.context.CopyResource(staging, &tex);

                let mut mapped = std::mem::zeroed();
                if let Err(e) = self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) {
                    let _ = self.dupl.ReleaseFrame();
                    return Err(e.into());
                }

                let w = desc.Width as usize;
                let h = desc.Height as usize;
                let row_pitch = mapped.RowPitch as usize;
                self.bgra_buf.resize(w * h * 4, 0);
                let src_base = mapped.pData as *const u8;
                for y in 0..h {
                    let src_row = std::slice::from_raw_parts(src_base.add(y * row_pitch), w * 4);
                    let dst_row = &mut self.bgra_buf[y * w * 4..(y + 1) * w * 4];
                    dst_row.copy_from_slice(src_row);
                }
                self.context.Unmap(staging, 0);
                let _ = self.dupl.ReleaseFrame();
                Ok(Some((self.bgra_buf.clone(), desc.Width, desc.Height)))
            }
        }
    }

    fn grab_window_bgra(hwnd: HWND, out: &mut Vec<u8>) -> Option<(u32, u32)> {
        unsafe {
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect).ok()?;
            let w = (rect.right - rect.left).max(0) as u32;
            let h = (rect.bottom - rect.top).max(0) as u32;
            if w < 16 || h < 16 {
                return None;
            }
            let hdc_win = windows::Win32::Graphics::Gdi::GetDC(Some(hwnd));
            let hdc_mem = CreateCompatibleDC(Some(hdc_win));
            let hbm = CreateCompatibleBitmap(hdc_win, w as i32, h as i32);
            let old = SelectObject(hdc_mem, hbm.into());
            // PW_RENDERFULLCONTENT = 2 (captures DWM/DirectX/Chromium/games cleanly on Win10/11)
            let ok = PrintWindow(hwnd, hdc_mem, PRINT_WINDOW_FLAGS(2)).as_bool();
            if ok {
                let mut bi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w as i32,
                        biHeight: -(h as i32), // top-down
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                out.resize((w * h * 4) as usize, 0);
                let lines = GetDIBits(
                    hdc_mem,
                    hbm,
                    0,
                    h,
                    Some(out.as_mut_ptr() as *mut _),
                    &mut bi,
                    DIB_RGB_COLORS,
                );
                SelectObject(hdc_mem, old);
                let _ = DeleteObject(hbm.into());
                let _ = DeleteDC(hdc_mem);
                windows::Win32::Graphics::Gdi::ReleaseDC(Some(hwnd), hdc_win);
                if lines > 0 {
                    return Some((w, h));
                }
                return None;
            }
            SelectObject(hdc_mem, old);
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(hdc_mem);
            windows::Win32::Graphics::Gdi::ReleaseDC(Some(hwnd), hdc_win);
            None
        }
    }
}
