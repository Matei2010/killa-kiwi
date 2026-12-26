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
    /// Start capturing frames at exact `target_fps` (up to 144/240fps on Windows DXGI,
    /// with automatic GDI `BitBlt` seed & fallback so frame 0 always contains real pixels).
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
        tracing::info!(
            "ScreenCapturer::start source={source:?} out={out_w}x{out_h} fps={target_fps} temporal={temporal_layers}"
        );
        std::thread::Builder::new()
            .name("killa-video-capture".into())
            .spawn(move || {
                #[cfg(windows)]
                {
                    if let Err(e) = win::capture_loop(
                        source,
                        target_fps,
                        out_w,
                        out_h,
                        temporal_layers,
                        stop_flag,
                        tx,
                    ) {
                        tracing::error!("screen capture loop FATAL exit: {e:?}");
                    } else {
                        tracing::info!("screen capture loop exited cleanly");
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
    use crate::killa_raw::{bgra_to_rgba, scale_rgba_fit_letterbox};
    use windows::core::Interface;
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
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
        BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
        GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, SRCCOPY,
    };
    use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::{
        DrawIconEx, GetClientRect, GetCursorInfo, GetIconInfo, GetSystemMetrics, IsWindow,
        CURSORINFO, CURSOR_SHOWING, DI_NORMAL, HCURSOR, HICON, ICONINFO, SM_CXCURSOR, SM_CXSCREEN,
        SM_CYCURSOR, SM_CYSCREEN,
    };

    /// Cached rasterized Windows cursor (keyed by `HCURSOR` handle in a bounded map so hovering
    /// across Arrow / I-Beam / Hand cursors never re-opens the desktop GDI DC and never stalls DWM!).
    struct RasterizedCursor {
        hotspot_x: i32,
        hotspot_y: i32,
        w: usize,
        h: usize,
        rgba: Vec<u8>,
        xor_mask: Vec<u8>,
    }

    struct CursorCache {
        entries: std::collections::HashMap<isize, RasterizedCursor>,
    }

    impl CursorCache {
        fn new() -> Self {
            Self {
                entries: std::collections::HashMap::new(),
            }
        }

        fn rasterize_entry(hcur: HCURSOR) -> Option<RasterizedCursor> {
            unsafe {
                let mut ii = ICONINFO::default();
                if GetIconInfo(HICON(hcur.0), &mut ii).is_err() {
                    return None;
                }
                let hotspot_x = ii.xHotspot as i32;
                let hotspot_y = ii.yHotspot as i32;
                if !ii.hbmMask.is_invalid() {
                    let _ = DeleteObject(ii.hbmMask.into());
                }
                if !ii.hbmColor.is_invalid() {
                    let _ = DeleteObject(ii.hbmColor.into());
                }

                let cw = GetSystemMetrics(SM_CXCURSOR).clamp(16, 128) as usize;
                let ch = GetSystemMetrics(SM_CYCURSOR).clamp(16, 128) as usize;

                let render_on_bg = |bg_byte: u8| -> Option<Vec<u8>> {
                    let hdc_screen = GetDC(None);
                    if hdc_screen.is_invalid() {
                        return None;
                    }
                    let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
                    if hdc_mem.is_invalid() {
                        ReleaseDC(None, hdc_screen);
                        return None;
                    }
                    let hbm = CreateCompatibleBitmap(hdc_screen, cw as i32, ch as i32);
                    if hbm.is_invalid() {
                        let _ = DeleteDC(hdc_mem);
                        ReleaseDC(None, hdc_screen);
                        return None;
                    }
                    let old = SelectObject(hdc_mem, hbm.into());

                    let rop = if bg_byte == 0 {
                        windows::Win32::Graphics::Gdi::BLACKNESS
                    } else {
                        windows::Win32::Graphics::Gdi::WHITENESS
                    };
                    let _ = windows::Win32::Graphics::Gdi::PatBlt(
                        hdc_mem, 0, 0, cw as i32, ch as i32, rop,
                    );
                    let _ = DrawIconEx(
                        hdc_mem,
                        0,
                        0,
                        HICON(hcur.0),
                        cw as i32,
                        ch as i32,
                        0,
                        None,
                        DI_NORMAL,
                    );

                    let mut bi = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: cw as i32,
                            biHeight: -(ch as i32),
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let mut buf = vec![0u8; cw * ch * 4];
                    let lines = GetDIBits(
                        hdc_mem,
                        hbm,
                        0,
                        ch as u32,
                        Some(buf.as_mut_ptr() as *mut _),
                        &mut bi,
                        DIB_RGB_COLORS,
                    );

                    SelectObject(hdc_mem, old);
                    let _ = DeleteObject(hbm.into());
                    let _ = DeleteDC(hdc_mem);
                    ReleaseDC(None, hdc_screen);

                    if lines > 0 { Some(buf) } else { None }
                };

                let (Some(on_black), Some(on_white)) = (render_on_bg(0), render_on_bg(255)) else {
                    return None;
                };

                let mut rgba = vec![0u8; cw * ch * 4];
                let mut xor_mask = vec![0u8; cw * ch];

                for i in 0..(cw * ch) {
                    let o = i * 4;
                    let (bb, bg, br) = (on_black[o] as i32, on_black[o + 1] as i32, on_black[o + 2] as i32);
                    let (wb, wg, wr) = (on_white[o] as i32, on_white[o + 1] as i32, on_white[o + 2] as i32);

                    if br > wr + 64 || bg > wg + 64 || bb > wb + 64 {
                        xor_mask[i] = 1;
                    } else {
                        let a_r = (255 - (wr - br)).clamp(0, 255);
                        let a_g = (255 - (wg - bg)).clamp(0, 255);
                        let a_b = (255 - (wb - bb)).clamp(0, 255);
                        let a = a_r.max(a_g).max(a_b) as u8;
                        rgba[o] = br.clamp(0, 255) as u8;
                        rgba[o + 1] = bg.clamp(0, 255) as u8;
                        rgba[o + 2] = bb.clamp(0, 255) as u8;
                        rgba[o + 3] = a;
                    }
                }
                Some(RasterizedCursor {
                    hotspot_x,
                    hotspot_y,
                    w: cw,
                    h: ch,
                    rgba,
                    xor_mask,
                })
            }
        }

        /// Composite the live Windows mouse cursor onto `frame_rgba` (`out_w` x `out_h`)
        /// within the aspect-preserved sub-rect `(dst_off_x, dst_off_y, dst_fit_w, dst_fit_h)`.
        #[allow(clippy::too_many_arguments)]
        fn composite_onto_rgba(
            &mut self,
            frame_rgba: &mut [u8],
            out_w: u32,
            out_h: u32,
            dst_off_x: u32,
            dst_off_y: u32,
            dst_fit_w: u32,
            dst_fit_h: u32,
            src_left: i32,
            src_top: i32,
            src_w: u32,
            src_h: u32,
        ) {
            if src_w == 0 || src_h == 0 || out_w == 0 || out_h == 0 || dst_fit_w == 0 || dst_fit_h == 0 {
                return;
            }
            unsafe {
                let mut ci = CURSORINFO {
                    cbSize: std::mem::size_of::<CURSORINFO>() as u32,
                    ..Default::default()
                };
                if GetCursorInfo(&mut ci).is_err() {
                    return;
                }
                if (ci.flags.0 & CURSOR_SHOWING.0) == 0 || ci.hCursor.is_invalid() {
                    return;
                }

                let rel_x = ci.ptScreenPos.x - src_left;
                let rel_y = ci.ptScreenPos.y - src_top;
                if rel_x < -64
                    || rel_y < -64
                    || rel_x > src_w as i32 + 64
                    || rel_y > src_h as i32 + 64
                {
                    return;
                }

                let cur_id = ci.hCursor.0 as isize;
                if !self.entries.contains_key(&cur_id) {
                    if self.entries.len() >= 32 {
                        self.entries.clear();
                    }
                    if let Some(rc) = Self::rasterize_entry(ci.hCursor) {
                        self.entries.insert(cur_id, rc);
                    }
                }
                let Some(entry) = self.entries.get(&cur_id) else {
                    return;
                };
                if entry.w == 0 || entry.h == 0 {
                    return;
                }

                let sx = dst_fit_w as f32 / src_w as f32;
                let sy = dst_fit_h as f32 / src_h as f32;
                let draw_x = dst_off_x as i32 + ((rel_x - entry.hotspot_x) as f32 * sx).round() as i32;
                let draw_y = dst_off_y as i32 + ((rel_y - entry.hotspot_y) as f32 * sy).round() as i32;
                let dst_cw = ((entry.w as f32 * sx).round() as i32).max(1);
                let dst_ch = ((entry.h as f32 * sy).round() as i32).max(1);

                let ow = out_w as i32;
                let oh = out_h as i32;
                for dy in 0..dst_ch {
                    let py = draw_y + dy;
                    if py < 0 || py >= oh {
                        continue;
                    }
                    let cy = ((dy as usize) * entry.h / (dst_ch as usize)).min(entry.h - 1);
                    for dx in 0..dst_cw {
                        let px = draw_x + dx;
                        if px < 0 || px >= ow {
                            continue;
                        }
                        let cx = ((dx as usize) * entry.w / (dst_cw as usize)).min(entry.w - 1);
                        let ci_idx = cy * entry.w + cx;
                        let dst_off = ((py as usize) * (out_w as usize) + (px as usize)) * 4;
                        if entry.xor_mask[ci_idx] != 0 {
                            frame_rgba[dst_off] = 255 - frame_rgba[dst_off];
                            frame_rgba[dst_off + 1] = 255 - frame_rgba[dst_off + 1];
                            frame_rgba[dst_off + 2] = 255 - frame_rgba[dst_off + 2];
                            frame_rgba[dst_off + 3] = 255;
                            continue;
                        }
                        let src_off = ci_idx * 4;
                        let a = entry.rgba[src_off + 3] as u32;
                        if a == 0 {
                            continue;
                        }
                        if a == 255 {
                            frame_rgba[dst_off] = entry.rgba[src_off];
                            frame_rgba[dst_off + 1] = entry.rgba[src_off + 1];
                            frame_rgba[dst_off + 2] = entry.rgba[src_off + 2];
                            frame_rgba[dst_off + 3] = 255;
                        } else {
                            let inv = 255 - a;
                            let r = (entry.rgba[src_off] as u32
                                + (frame_rgba[dst_off] as u32 * inv + 127) / 255)
                                .min(255);
                            let g = (entry.rgba[src_off + 1] as u32
                                + (frame_rgba[dst_off + 1] as u32 * inv + 127) / 255)
                                .min(255);
                            let b = (entry.rgba[src_off + 2] as u32
                                + (frame_rgba[dst_off + 2] as u32 * inv + 127) / 255)
                                .min(255);
                            frame_rgba[dst_off] = r as u8;
                            frame_rgba[dst_off + 1] = g as u8;
                            frame_rgba[dst_off + 2] = b as u8;
                            frame_rgba[dst_off + 3] = 255;
                        }
                    }
                }
            }
        }
    }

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

    fn sample_avg_luma(rgba: &[u8]) -> u32 {
        let px_count = rgba.len() / 4;
        if px_count == 0 {
            return 0;
        }
        let step = (px_count / 256).max(1);
        let mut sum = 0u64;
        let mut n = 0u64;
        let mut i = 0usize;
        while i < px_count {
            let off = i * 4;
            let r = rgba[off] as u64;
            let g = rgba[off + 1] as u64;
            let b = rgba[off + 2] as u64;
            sum += (r * 3 + g * 6 + b) / 10;
            n += 1;
            i += step;
        }
        if n == 0 { 0 } else { (sum / n) as u32 }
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

    fn resolve_monitor_rect(target_mon_idx: usize) -> RECT {
        unsafe {
            if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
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
                            if let Ok(desc) = output.GetDesc() {
                                return desc.DesktopCoordinates;
                            }
                        }
                        cur += 1;
                    }
                }
            }
            let w = GetSystemMetrics(SM_CXSCREEN).max(1280);
            let h = GetSystemMetrics(SM_CYSCREEN).max(720);
            RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            }
        }
    }

    fn grab_monitor_gdi_bgra(rect: RECT, out: &mut Vec<u8>) -> Option<(u32, u32)> {
        unsafe {
            let w = (rect.right - rect.left).max(0) as u32;
            let h = (rect.bottom - rect.top).max(0) as u32;
            if w < 16 || h < 16 {
                return None;
            }
            let hdc_screen = GetDC(None);
            if hdc_screen.is_invalid() {
                return None;
            }
            let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
            if hdc_mem.is_invalid() {
                ReleaseDC(None, hdc_screen);
                return None;
            }
            let hbm = CreateCompatibleBitmap(hdc_screen, w as i32, h as i32);
            if hbm.is_invalid() {
                let _ = DeleteDC(hdc_mem);
                ReleaseDC(None, hdc_screen);
                return None;
            }
            let old = SelectObject(hdc_mem, hbm.into());
            let blit_ok = BitBlt(
                hdc_mem,
                0,
                0,
                w as i32,
                h as i32,
                Some(hdc_screen),
                rect.left,
                rect.top,
                SRCCOPY,
            )
            .is_ok();
            let mut got = None;
            if blit_ok {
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
                if lines > 0 {
                    got = Some((w, h));
                }
            }
            SelectObject(hdc_mem, old);
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(None, hdc_screen);
            got
        }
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
                let mon_rect = resolve_monitor_rect(mon_idx);
                tracing::info!(
                    "Monitor #{mon_idx} desktop rect: ({}, {}) -> ({}, {})",
                    mon_rect.left,
                    mon_rect.top,
                    mon_rect.right,
                    mon_rect.bottom
                );
                let mut last_rgba = vec![0u8; (out_w * out_h * 4) as usize];
                let mut last_fit = (0usize, 0usize, out_w as usize, out_h as usize);
                let mut raw_rgba = Vec::new();
                let mut gdi_bgra = Vec::new();

                // Seed frame 0 via GDI BitBlt so even a completely static screen has real pixels immediately!
                if let Some((gw, gh)) = grab_monitor_gdi_bgra(mon_rect, &mut gdi_bgra) {
                    bgra_to_rgba(&gdi_bgra, &mut raw_rgba);
                    let (scaled, ox, oy, fw, fh) = scale_rgba_fit_letterbox(
                        &raw_rgba,
                        gw as usize,
                        gh as usize,
                        out_w as usize,
                        out_h as usize,
                    );
                    last_rgba = scaled;
                    last_fit = (ox, oy, fw, fh);
                    tracing::info!(
                        "GDI seed frame captured: {gw}x{gh} -> {out_w}x{out_h} (fit {fw}x{fh}@{ox},{oy}), avg_luma={}",
                        sample_avg_luma(&last_rgba)
                    );
                } else {
                    tracing::warn!("GDI seed capture returned None for monitor #{mon_idx}");
                }

                // Initialize DXGI Desktop Duplication (uses D3D_DRIVER_TYPE_UNKNOWN with explicit adapter!).
                let mut dxgi = match DxgiMonitorCapturer::new(mon_idx) {
                    Ok(d) => {
                        tracing::info!("DXGI Desktop Duplication active on monitor #{mon_idx}");
                        Some(d)
                    }
                    Err(e) => {
                        tracing::warn!(
                            "DXGI Desktop Duplication unavailable on monitor #{mon_idx} ({e:?}); falling back to GDI BitBlt!"
                        );
                        None
                    }
                };

                let mut dxgi_updates: u64 = 0;
                let mut dxgi_timeouts: u64 = 0;
                let mut dxgi_errors: u64 = 0;
                let mut gdi_grabs: u64 = 0;
                let mut dropped_queue: u64 = 0;
                let mut last_log = Instant::now();
                let mut last_dxgi_retry = Instant::now();
                let mut cursor_cache = CursorCache::new();
                let mon_w = (mon_rect.right - mon_rect.left).max(1) as u32;
                let mon_h = (mon_rect.bottom - mon_rect.top).max(1) as u32;

                while !stop.load(Ordering::Relaxed) {
                    if let Some(cap) = dxgi.as_mut() {
                        let wait_ms = (frame_interval.as_millis() as u32).clamp(1, 16);
                        match cap.grab_frame_bgra(wait_ms) {
                            Ok(Some((bgra, w, h))) => {
                                dxgi_updates += 1;
                                bgra_to_rgba(&bgra, &mut raw_rgba);
                                let (scaled, ox, oy, fw, fh) = scale_rgba_fit_letterbox(
                                    &raw_rgba,
                                    w as usize,
                                    h as usize,
                                    out_w as usize,
                                    out_h as usize,
                                );
                                last_rgba = scaled;
                                last_fit = (ox, oy, fw, fh);
                            }
                            Ok(None) => {
                                dxgi_timeouts += 1;
                            }
                            Err(e) => {
                                dxgi_errors += 1;
                                tracing::warn!("DXGI grab error (#{dxgi_errors}): {e:?}; dropping to GDI fallback");
                                dxgi = None;
                                last_dxgi_retry = Instant::now();
                            }
                        }
                    } else {
                        // Fallback GDI BitBlt capture loop (also retries DXGI every 5 seconds).
                        if let Some((gw, gh)) = grab_monitor_gdi_bgra(mon_rect, &mut gdi_bgra) {
                            gdi_grabs += 1;
                            bgra_to_rgba(&gdi_bgra, &mut raw_rgba);
                            let (scaled, ox, oy, fw, fh) = scale_rgba_fit_letterbox(
                                &raw_rgba,
                                gw as usize,
                                gh as usize,
                                out_w as usize,
                                out_h as usize,
                            );
                            last_rgba = scaled;
                            last_fit = (ox, oy, fw, fh);
                        }
                        if last_dxgi_retry.elapsed() >= Duration::from_secs(5) {
                            last_dxgi_retry = Instant::now();
                            if let Ok(new_dxgi) = DxgiMonitorCapturer::new(mon_idx) {
                                tracing::info!("DXGI Desktop Duplication recovered on monitor #{mon_idx}");
                                dxgi = Some(new_dxgi);
                            }
                        }
                    }

                    let tid = compute_temporal_id(frame_idx, fps, false, temporal_layers);
                    let mut frame_rgba = last_rgba.clone();
                    cursor_cache.composite_onto_rgba(
                        &mut frame_rgba,
                        out_w,
                        out_h,
                        last_fit.0 as u32,
                        last_fit.1 as u32,
                        last_fit.2 as u32,
                        last_fit.3 as u32,
                        mon_rect.left,
                        mon_rect.top,
                        mon_w,
                        mon_h,
                    );
                    let frame = CapturedFrame {
                        rgba: frame_rgba,
                        width: out_w,
                        height: out_h,
                        frame_idx,
                        temporal_id: tid,
                        timestamp_us: start.elapsed().as_micros() as u64,
                    };
                    if tx.try_send(frame).is_err() {
                        dropped_queue += 1;
                    }
                    frame_idx += 1;

                    if last_log.elapsed() >= Duration::from_secs(2) {
                        tracing::info!(
                            "CAPTURE stats: mode={} frames={frame_idx} dxgi_updates={dxgi_updates} dxgi_timeouts={dxgi_timeouts} dxgi_errors={dxgi_errors} gdi_grabs={gdi_grabs} queue_drops={dropped_queue} out={out_w}x{out_h} sample_luma={}",
                            if dxgi.is_some() { "DXGI" } else { "GDI" },
                            sample_avg_luma(&last_rgba)
                        );
                        last_log = Instant::now();
                    }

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
            CaptureSource::Window { hwnd, title } => {
                let target = HWND(hwnd as *mut _);
                let mut raw_rgba = Vec::new();
                let mut bgra_buf = Vec::new();
                let mut last_log = Instant::now();
                let mut ok_grabs: u64 = 0;
                let mut miss_grabs: u64 = 0;
                let mut last_luma: u32 = 0;
                let mut cursor_cache = CursorCache::new();
                tracing::info!("Window capture started: hwnd={hwnd:#x} title='{title}' out={out_w}x{out_h}");

                while !stop.load(Ordering::Relaxed) {
                    unsafe {
                        if !IsWindow(Some(target)).as_bool() {
                            tracing::warn!("Captured window closed: hwnd={hwnd:#x} title='{title}'");
                            break;
                        }
                    }
                    if let Some((w, h)) = grab_window_bgra(target, &mut bgra_buf) {
                        ok_grabs += 1;
                        bgra_to_rgba(&bgra_buf, &mut raw_rgba);
                        let (mut scaled, ox, oy, fw, fh) = scale_rgba_fit_letterbox(
                            &raw_rgba,
                            w as usize,
                            h as usize,
                            out_w as usize,
                            out_h as usize,
                        );
                        let mut origin = POINT { x: 0, y: 0 };
                        let mapped_origin = unsafe { ClientToScreen(target, &mut origin).as_bool() };
                        if mapped_origin {
                            cursor_cache.composite_onto_rgba(
                                &mut scaled,
                                out_w,
                                out_h,
                                ox as u32,
                                oy as u32,
                                fw as u32,
                                fh as u32,
                                origin.x,
                                origin.y,
                                w,
                                h,
                            );
                        }
                        last_luma = sample_avg_luma(&scaled);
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
                    } else {
                        miss_grabs += 1;
                    }

                    if last_log.elapsed() >= Duration::from_secs(2) {
                        tracing::info!(
                            "WINDOW CAPTURE stats: title='{title}' ok={ok_grabs} miss={miss_grabs} out={out_w}x{out_h} sample_luma={last_luma}"
                        );
                        last_log = Instant::now();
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
                            // CRITICAL: Win32 D3D11 REQUIRES D3D_DRIVER_TYPE_UNKNOWN when passing a non-null adapter!
                            // Passing D3D_DRIVER_TYPE_HARDWARE with &adapter always fails with E_INVALIDARG (0x80070057).
                            D3D11CreateDevice(
                                &adapter,
                                D3D_DRIVER_TYPE_UNKNOWN,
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
                // Pointer-only update (LastPresentTime == 0): desktop pixels did NOT change!
                // Skipping GPU CopyResource + Map here prevents GPU/MPO flicker when moving the mouse.
                if info.LastPresentTime == 0 {
                    let _ = self.dupl.ReleaseFrame();
                    return Ok(None);
                }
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
            let hdc_win = GetDC(Some(hwnd));
            let hdc_mem = CreateCompatibleDC(Some(hdc_win));
            let hbm = CreateCompatibleBitmap(hdc_win, w as i32, h as i32);
            let old = SelectObject(hdc_mem, hbm.into());
            // PW_RENDERFULLCONTENT = 2 (captures DWM/DirectX/Chromium/games cleanly on Win10/11)
            let ok = PrintWindow(hwnd, hdc_mem, PRINT_WINDOW_FLAGS(2)).as_bool();
            let mut got = None;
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
                if lines > 0 {
                    got = Some((w, h));
                }
            }
            SelectObject(hdc_mem, old);
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(Some(hwnd), hdc_win);
            got
        }
    }
}
