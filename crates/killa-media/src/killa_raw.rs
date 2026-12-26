use anyhow::{anyhow, Result};

/// Fast pure-Rust tiled delta + LZ4 codec (`VideoCodec::KillaRaw`).
/// Guarantees zero-crash video streaming even if a machine lacks a specific HW/SW MFT.
/// Wire format:
/// - `[0..4]`  magic `KRAW`
/// - `[4]`     flags (bit0 = keyframe)
/// - `[5]`     stride scale (reserved = 0)
/// - `[6..8]`  width u16 LE
/// - `[8..10]` height u16 LE
/// - `[10..]`  LZ4-compressed RGBA (keyframe) or XOR-delta RGBA (interframe)
pub struct KillaRawEncoder {
    prev_rgba: Vec<u8>,
    quant_buf: Vec<u8>,
    width: usize,
    height: usize,
    /// 0 = lossless, 1..=4 = lossy bit-shift color quantization for huge LZ4 compression gains.
    lossy_shift: u8,
}

impl KillaRawEncoder {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            prev_rgba: Vec::new(),
            quant_buf: Vec::new(),
            width,
            height,
            lossy_shift: 0,
        }
    }

    pub fn set_lossy_quality(&mut self, lossy: bool, quality: u8) {
        if !lossy {
            self.lossy_shift = 0;
        } else {
            // quality 15..100 -> shift 4 (heavy lossy) down to 1 (light lossy)
            self.lossy_shift = match quality {
                0..=35 => 4,
                36..=55 => 3,
                56..=75 => 2,
                _ => 1,
            };
        }
    }

    pub fn encode(&mut self, rgba: &[u8], width: usize, height: usize, force_key: bool) -> Result<(Vec<u8>, bool)> {
        if width == 0 || height == 0 || rgba.len() < width * height * 4 {
            return Err(anyhow!("invalid RGBA frame dimensions {width}x{height}"));
        }
        let len = width * height * 4;
        let is_key = force_key || self.prev_rgba.len() != len || self.width != width || self.height != height;

        let src: &[u8] = if self.lossy_shift > 0 {
            let mask = !((1u8 << self.lossy_shift) - 1);
            self.quant_buf.resize(len, 255);
            for (d, &s) in self.quant_buf.iter_mut().zip(&rgba[..len]) {
                *d = s & mask;
            }
            &self.quant_buf
        } else {
            &rgba[..len]
        };

        let compressed = if is_key {
            lz4_flex::compress_prepend_size(src)
        } else {
            let mut delta = vec![0u8; len];
            for i in 0..len {
                delta[i] = src[i].wrapping_sub(self.prev_rgba[i]);
            }
            lz4_flex::compress_prepend_size(&delta)
        };

        self.prev_rgba.resize(len, 0);
        self.prev_rgba.copy_from_slice(src);
        self.width = width;
        self.height = height;

        let mut out = Vec::with_capacity(10 + compressed.len());
        out.extend_from_slice(b"KRAW");
        out.push(if is_key { 1 } else { 0 });
        out.push(0);
        out.extend_from_slice(&(width as u16).to_le_bytes());
        out.extend_from_slice(&(height as u16).to_le_bytes());
        out.extend_from_slice(&compressed);
        Ok((out, is_key))
    }
}

pub struct KillaRawDecoder {
    prev_rgba: Vec<u8>,
    width: usize,
    height: usize,
}

impl Default for KillaRawDecoder {
    fn default() -> Self {
        Self {
            prev_rgba: Vec::new(),
            width: 0,
            height: 0,
        }
    }
}

impl KillaRawDecoder {
    pub fn decode(&mut self, packet: &[u8]) -> Result<(Vec<u8>, u32, u32)> {
        if packet.len() < 10 || &packet[0..4] != b"KRAW" {
            return Err(anyhow!("invalid KRAW packet header"));
        }
        let is_key = (packet[4] & 1) != 0;
        let width = u16::from_le_bytes([packet[6], packet[7]]) as usize;
        let height = u16::from_le_bytes([packet[8], packet[9]]) as usize;
        let expected = width * height * 4;
        let decompressed = lz4_flex::decompress_size_prepended(&packet[10..])
            .map_err(|e| anyhow!("KRAW lz4 decompress failed: {e}"))?;
        if decompressed.len() != expected {
            return Err(anyhow!("KRAW size mismatch"));
        }

        if is_key || self.prev_rgba.len() != expected || self.width != width || self.height != height {
            self.prev_rgba = decompressed;
            self.width = width;
            self.height = height;
        } else {
            for i in 0..expected {
                self.prev_rgba[i] = self.prev_rgba[i].wrapping_add(decompressed[i]);
            }
        }
        Ok((self.prev_rgba.clone(), width as u32, height as u32))
    }
}

/// Fast BGRA -> RGBA byte swap (parallelizable, used for capture/render textures).
pub fn bgra_to_rgba(src: &[u8], dst: &mut Vec<u8>) {
    dst.resize(src.len(), 255);
    for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = 255;
    }
}

/// Downscale RGBA frame using fast nearest-box sampling to target dimensions (even width/height).
pub fn scale_rgba(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src[..(sw * sh * 4)].to_vec();
    }
    let mut out = vec![255u8; dw * dh * 4];
    for y in 0..dh {
        let sy = (y * sh) / dh;
        let src_row = sy * sw * 4;
        let dst_row = y * dw * 4;
        for x in 0..dw {
            let sx = (x * sw) / dw;
            let si = src_row + sx * 4;
            let di = dst_row + x * 4;
            out[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    out
}

/// Compute aspect-ratio-preserving even encoder dimensions `(w, h)` fitted inside `(max_w, max_h)`.
/// Prevents stretching on 21:9 ultrawide, 16:10 laptops, 4:3, portrait monitors, or arbitrary windows!
pub fn fit_dimensions_even(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return ((max_w.max(16)) & !1, (max_h.max(16)) & !1);
    }
    let mw = max_w.max(16) as f64;
    let mh = max_h.max(16) as f64;
    let scale = (mw / src_w as f64).min(mh / src_h as f64);
    let w = ((src_w as f64 * scale).round() as u32).clamp(16, max_w.max(16)) & !1;
    let h = ((src_h as f64 * scale).round() as u32).clamp(16, max_h.max(16)) & !1;
    (w.max(16), h.max(16))
}

/// Scale RGBA frame into `(dw, dh)` while STRICTLY preserving the source aspect ratio,
/// centering the image with crisp black letterbox/pillarbox bars when ratios differ.
/// Returns `(rgba, offset_x, offset_y, fit_w, fit_h)` so cursor compositing aligns pixel-perfectly.
pub fn scale_rgba_fit_letterbox(
    src: &[u8],
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
) -> (Vec<u8>, usize, usize, usize, usize) {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return (vec![0u8; dw * dh * 4], 0, 0, dw, dh);
    }
    if sw == dw && sh == dh {
        return (src[..(sw * sh * 4)].to_vec(), 0, 0, dw, dh);
    }
    // Check if aspect ratios already match within 0.8% -> direct fast full-frame scale.
    let src_ar = sw as f64 / sh as f64;
    let dst_ar = dw as f64 / dh as f64;
    if ((src_ar - dst_ar).abs() / dst_ar) < 0.008 {
        return (scale_rgba(src, sw, sh, dw, dh), 0, 0, dw, dh);
    }

    let scale = (dw as f64 / sw as f64).min(dh as f64 / sh as f64);
    let fit_w = ((sw as f64 * scale).round() as usize).clamp(1, dw);
    let fit_h = ((sh as f64 * scale).round() as usize).clamp(1, dh);
    let off_x = (dw - fit_w) / 2;
    let off_y = (dh - fit_h) / 2;

    // Fill black opaque background (RGBA = 0,0,0,255).
    let mut out = vec![0u8; dw * dh * 4];
    for px in out.chunks_exact_mut(4) {
        px[3] = 255;
    }

    for y in 0..fit_h {
        let sy = (y * sh) / fit_h;
        let src_row = sy * sw * 4;
        let dst_row = (off_y + y) * dw * 4;
        for x in 0..fit_w {
            let sx = (x * sw) / fit_w;
            let si = src_row + sx * 4;
            let di = dst_row + (off_x + x) * 4;
            out[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    (out, off_x, off_y, fit_w, fit_h)
}

/// Fast RGBA -> NV12 conversion (BT.601 studio range) for Media Foundation encoders.
pub fn rgba_to_nv12(rgba: &[u8], width: usize, height: usize, out: &mut Vec<u8>) {
    let y_len = width * height;
    let uv_len = y_len / 2;
    out.resize(y_len + uv_len, 0);

    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let i = (row + x) * 4;
            let r = rgba[i] as i32;
            let g = rgba[i + 1] as i32;
            let b = rgba[i + 2] as i32;
            let yv = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            out[row + x] = yv.clamp(16, 235) as u8;
        }
    }

    let uv_base = y_len;
    for y in (0..height).step_by(2) {
        let uv_row = uv_base + (y / 2) * width;
        for x in (0..width).step_by(2) {
            let i = (y * width + x) * 4;
            let r = rgba[i] as i32;
            let g = rgba[i + 1] as i32;
            let b = rgba[i + 2] as i32;
            let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            out[uv_row + x] = u.clamp(16, 240) as u8;
            out[uv_row + x + 1] = v.clamp(16, 240) as u8;
        }
    }
}

/// Fast NV12 -> RGBA conversion (BT.601 studio range) for Media Foundation decoders.
pub fn nv12_to_rgba(nv12: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let mut out = vec![255u8; width * height * 4];
    let uv_start = stride * height;
    for y in 0..height {
        let y_row = y * stride;
        let uv_row = uv_start + (y / 2) * stride;
        let dst_row = y * width * 4;
        for x in 0..width {
            let y_idx = y_row + x;
            let uv_idx = uv_row + (x & !1);
            if y_idx >= nv12.len() || uv_idx + 1 >= nv12.len() {
                break;
            }
            let c = (nv12[y_idx] as i32 - 16).max(0);
            let d = nv12[uv_idx] as i32 - 128;
            let e = nv12[uv_idx + 1] as i32 - 128;
            let r = (298 * c + 409 * e + 128) >> 8;
            let g = (298 * c - 100 * d - 208 * e + 128) >> 8;
            let b = (298 * c + 516 * d + 128) >> 8;
            let di = dst_row + x * 4;
            out[di] = r.clamp(0, 255) as u8;
            out[di + 1] = g.clamp(0, 255) as u8;
            out[di + 2] = b.clamp(0, 255) as u8;
            out[di + 3] = 255;
        }
    }
    out
}

/// Fast I420 -> RGBA conversion (if an MFT outputs YV12/I420).
pub fn i420_to_rgba(buf: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let mut out = vec![255u8; width * height * 4];
    let u_start = stride * height;
    let u_stride = stride / 2;
    let v_start = u_start + u_stride * (height / 2);
    for y in 0..height {
        for x in 0..width {
            let yi = y * stride + x;
            let ui = u_start + (y / 2) * u_stride + (x / 2);
            let vi = v_start + (y / 2) * u_stride + (x / 2);
            if yi >= buf.len() || ui >= buf.len() || vi >= buf.len() {
                break;
            }
            let c = (buf[yi] as i32 - 16).max(0);
            let d = buf[ui] as i32 - 128;
            let e = buf[vi] as i32 - 128;
            let r = (298 * c + 409 * e + 128) >> 8;
            let g = (298 * c - 100 * d - 208 * e + 128) >> 8;
            let b = (298 * c + 516 * d + 128) >> 8;
            let di = (y * width + x) * 4;
            out[di] = r.clamp(0, 255) as u8;
            out[di + 1] = g.clamp(0, 255) as u8;
            out[di + 2] = b.clamp(0, 255) as u8;
            out[di + 3] = 255;
        }
    }
    out
}
