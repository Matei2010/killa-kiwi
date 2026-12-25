use anyhow::Result;
use killa_protocol::{HardwareCapabilities, VideoCodec};

use crate::killa_raw::{KillaRawDecoder, KillaRawEncoder};

pub struct EncodedVideoFrame {
    pub codec: VideoCodec,
    pub data: Vec<u8>,
    pub is_keyframe: bool,
    pub backend_name: String,
}

pub struct DecodedVideoFrame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub backend_name: String,
}

pub trait VideoEncoder: Send {
    fn codec(&self) -> VideoCodec;
    fn backend_name(&self) -> &str;
    fn encode(&mut self, rgba: &[u8], width: u32, height: u32, force_keyframe: bool) -> Result<Vec<EncodedVideoFrame>>;
    fn set_bitrate_kbps(&mut self, bitrate_kbps: u32);
    fn set_lossy_quality(&mut self, _lossy: bool, _quality: u8) {}
}

pub trait VideoDecoder: Send {
    fn codec(&self) -> VideoCodec;
    fn backend_name(&self) -> &str;
    fn decode(&mut self, packet: &[u8]) -> Result<Option<DecodedVideoFrame>>;
}

/// Build the best available video encoder for the user's requested codec & GPU.
/// Tries Hardware MFT (NVENC/AMF/QSV) -> Software MFT -> Pure-Rust KillaRaw fallback.
pub fn create_encoder(
    requested: VideoCodec,
    caps: &HardwareCapabilities,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
) -> Box<dyn VideoEncoder> {
    let w = (width & !1).max(64);
    let h = (height & !1).max(64);
    let resolved = if requested == VideoCodec::Auto {
        caps.best_encode_codec()
    } else {
        requested
    };

    #[cfg(windows)]
    if resolved != VideoCodec::KillaRaw {
        // Try HW first, then SW MFT for the chosen codec.
        for hw in [true, false] {
            if let Ok(enc) = mf::MfEncoder::new(resolved, w, h, fps, bitrate_kbps, hw) {
                tracing::info!("initialized video encoder: {}", enc.backend_name());
                return Box::new(enc);
            }
        }
        // If user chose Auto and best failed, try remaining codecs before KillaRaw.
        if requested == VideoCodec::Auto {
            for alt in [VideoCodec::Hevc, VideoCodec::H264] {
                if alt == resolved {
                    continue;
                }
                for hw in [true, false] {
                    if let Ok(enc) = mf::MfEncoder::new(alt, w, h, fps, bitrate_kbps, hw) {
                        tracing::info!("initialized fallback video encoder: {}", enc.backend_name());
                        return Box::new(enc);
                    }
                }
            }
        }
    }

    let _ = (fps, bitrate_kbps);
    Box::new(RawEncoderAdapter {
        inner: KillaRawEncoder::new(w as usize, h as usize),
    })
}

/// Probe whether a real Media Foundation decoder can actually activate and negotiate
/// NV12/I420 output for `codec` on this machine (avoids false positives from uninstalled
/// Windows Store HEVC/AV1 extensions or stub MFTs).
pub fn can_decode_codec(codec: VideoCodec, hw: bool) -> bool {
    if codec == VideoCodec::KillaRaw {
        return !hw;
    }
    #[cfg(windows)]
    {
        mf::MfDecoder::new(codec, hw).is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = (codec, hw);
        false
    }
}

/// Build the best available video decoder for an incoming stream's codec.
/// NEVER silently falls back a compressed H.264/HEVC/AV1 stream into KillaRawDecoder!
pub fn create_decoder(codec: VideoCodec, prefer_hw: bool) -> Box<dyn VideoDecoder> {
    if codec == VideoCodec::KillaRaw {
        return Box::new(RawDecoderAdapter {
            inner: KillaRawDecoder::default(),
        });
    }

    #[cfg(windows)]
    {
        // For H.264 & HEVC, Windows' built-in sync MFT (Microsoft H264/HEVC Video Decoder MFT)
        // is D3D11/DXVA-accelerated, works with CPU IMFSample buffers without requiring an
        // IMFDXGIDeviceManager, and never deadlocks on async event queues. Try sync first when
        // prefer_hw is false, or try requested order while falling back cleanly between HW and SW.
        let order = if prefer_hw && codec == VideoCodec::Av1 {
            [true, false]
        } else if prefer_hw {
            // Sync MFT first for H.264/HEVC because Microsoft's sync decoder MFT handles
            // arbitrary CPU samples reliably (vendor async HW decoders often stall without D3D manager).
            [false, true]
        } else {
            [false, true]
        };
        let mut last_err = String::new();
        for hw in order {
            match mf::MfDecoder::new(codec, hw) {
                Ok(dec) => {
                    tracing::info!("initialized video decoder: {}", dec.backend_name());
                    return Box::new(dec);
                }
                Err(e) => {
                    last_err = e.to_string();
                    tracing::warn!("MfDecoder::new({codec:?}, hw={hw}) failed: {e}");
                }
            }
        }
        return Box::new(UnsupportedDecoderAdapter {
            codec,
            reason: format!(
                "No Windows {} decoder installed ({last_err}). Ask streamer to use Auto/H.264 or install Windows {} Video Extension.",
                codec.short_name(),
                codec.short_name()
            ),
        });
    }
    #[cfg(not(windows))]
    {
        let _ = prefer_hw;
        Box::new(UnsupportedDecoderAdapter {
            codec,
            reason: format!("{} decoding is not supported on this platform.", codec.short_name()),
        })
    }
}

struct RawEncoderAdapter {
    inner: KillaRawEncoder,
}

impl VideoEncoder for RawEncoderAdapter {
    fn codec(&self) -> VideoCodec {
        VideoCodec::KillaRaw
    }

    fn backend_name(&self) -> &str {
        "KillaRaw [LZ4 Delta]"
    }

    fn encode(&mut self, rgba: &[u8], width: u32, height: u32, force_keyframe: bool) -> Result<Vec<EncodedVideoFrame>> {
        let (data, is_keyframe) = self.inner.encode(rgba, width as usize, height as usize, force_keyframe)?;
        Ok(vec![EncodedVideoFrame {
            codec: VideoCodec::KillaRaw,
            data,
            is_keyframe,
            backend_name: self.backend_name().to_string(),
        }])
    }

    fn set_bitrate_kbps(&mut self, _bitrate_kbps: u32) {}

    fn set_lossy_quality(&mut self, lossy: bool, quality: u8) {
        self.inner.set_lossy_quality(lossy, quality);
    }
}

struct UnsupportedDecoderAdapter {
    codec: VideoCodec,
    reason: String,
}

impl VideoDecoder for UnsupportedDecoderAdapter {
    fn codec(&self) -> VideoCodec {
        self.codec
    }

    fn backend_name(&self) -> &str {
        "Missing Codec Decoder"
    }

    fn decode(&mut self, _packet: &[u8]) -> Result<Option<DecodedVideoFrame>> {
        anyhow::bail!("{}", self.reason)
    }
}

struct RawDecoderAdapter {
    inner: KillaRawDecoder,
}

impl VideoDecoder for RawDecoderAdapter {
    fn codec(&self) -> VideoCodec {
        VideoCodec::KillaRaw
    }

    fn backend_name(&self) -> &str {
        "KillaRaw [LZ4 Delta]"
    }

    fn decode(&mut self, packet: &[u8]) -> Result<Option<DecodedVideoFrame>> {
        let (rgba, width, height) = self.inner.decode(packet)?;
        Ok(Some(DecodedVideoFrame {
            rgba,
            width,
            height,
            backend_name: self.backend_name().to_string(),
        }))
    }
}

#[cfg(windows)]
mod mf {
    use super::*;
    use crate::killa_raw::{i420_to_rgba, nv12_to_rgba, rgba_to_nv12};
    use windows::core::{Interface, GUID, PWSTR};
    use windows::Win32::Media::MediaFoundation::{
        ICodecAPI, IMFActivate, IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform,
        METransformHaveOutput, METransformNeedInput, MFCreateMediaType, MFCreateMemoryBuffer,
        MFCreateSample, MFMediaType_Video, MFStartup, MFTEnumEx, MFVideoFormat_AV1,
        MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_I420, MFVideoFormat_NV12,
        MFT_CATEGORY_VIDEO_DECODER, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT,
        MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SORTANDFILTER,
        MFT_ENUM_FLAG_SYNCMFT,
        MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_COMMAND_FLUSH,
        MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
        MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_INFO, MFT_REGISTER_TYPE_INFO,
        MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
        MF_MT_AVG_BITRATE,
        MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
        MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_TRANSFORM_ASYNC_UNLOCK,
        MF_VERSION, MFSTARTUP_LITE, MF_MT_DEFAULT_STRIDE, MF_MT_MINIMUM_DISPLAY_APERTURE,
        MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VARIANT;

    // Standard Windows CodecAPI GUIDs
    const CODECAPI_AV_LOW_LATENCY_MODE: GUID = GUID::from_u128(0x9c27891a_ed7a_40e1_88e8_b22727a024ee);
    const CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME: GUID = GUID::from_u128(0x398c1b98_8353_475a_9ef2_8f265d260345);
    const CODECAPI_AV_ENC_COMMON_MEAN_BITRATE: GUID = GUID::from_u128(0xf7222374_2144_4815_b550_a37f8e12ee52);
    const CODECAPI_AV_ENC_COMMON_MAX_BITRATE: GUID = GUID::from_u128(0x9651eae4_39b9_4ebf_85ef_d7f444ec7465);
    const CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE: GUID = GUID::from_u128(0x1c0608e9_370c_4710_8a58_cb6181c4d423);
    const CODECAPI_AV_ENC_COMMON_QUALITY: GUID = GUID::from_u128(0xfcbf57a3_7ea5_4b0c_9644_69b40c39c391);
    const CODECAPI_AV_ENC_COMMON_QUALITY_VS_SPEED: GUID = GUID::from_u128(0x98332df8_03cd_476b_89fa_3f9e442dec9f);
    const CODECAPI_AV_ENC_VIDEO_MAX_QP: GUID = GUID::from_u128(0xaa2f4a79_f100_44d8_8f0f_5b3f8f3c6a3d);
    const CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT: GUID = GUID::from_u128(0x8d390aac_dc5c_4200_b57f_814d04babab2);
    const CODECAPI_AV_ENC_MPV_GOP_SIZE: GUID = GUID::from_u128(0x95f31b26_95a4_41aa_9303_246a7fc6eef1);

    fn subtype_for(codec: VideoCodec) -> Option<GUID> {
        match codec {
            VideoCodec::Av1 => Some(MFVideoFormat_AV1),
            VideoCodec::Hevc => Some(MFVideoFormat_HEVC),
            VideoCodec::H264 => Some(MFVideoFormat_H264),
            _ => None,
        }
    }

    fn pack_u64(hi: u32, lo: u32) -> u64 {
        ((hi as u64) << 32) | (lo as u64)
    }

    /// Scan Annex-B start codes (`00 00 01` / `00 00 00 01`) or AV1 OBU headers to detect keyframes
    /// even when a Media Foundation MFT forgets to set `MFSampleExtension_CleanPoint`.
    fn is_annexb_keyframe(codec: VideoCodec, data: &[u8]) -> bool {
        if codec == VideoCodec::Av1 {
            // Scan AV1 OBU stream for OBU_SEQUENCE_HEADER (type 1), which precedes every keyframe.
            let mut pos = 0usize;
            while pos < data.len() {
                let hdr = data[pos];
                pos += 1;
                if (hdr & 0x80) != 0 {
                    break; // forbidden bit set
                }
                let obu_type = (hdr >> 3) & 0x0F;
                let has_ext = (hdr & 0x04) != 0;
                let has_size = (hdr & 0x02) != 0;
                if obu_type == 1 {
                    return true;
                }
                if has_ext {
                    if pos >= data.len() {
                        break;
                    }
                    pos += 1;
                }
                if has_size {
                    let mut size = 0usize;
                    let mut shift = 0u32;
                    while pos < data.len() && shift < 56 {
                        let b = data[pos];
                        pos += 1;
                        size |= ((b & 0x7F) as usize) << shift;
                        if (b & 0x80) == 0 {
                            break;
                        }
                        shift += 7;
                    }
                    pos = pos.saturating_add(size);
                } else {
                    break;
                }
            }
            return false;
        }
        let len = data.len();
        let mut i = 0usize;
        while i + 4 <= len {
            let nal_pos = if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
                Some(i + 3)
            } else if i + 5 <= len
                && data[i] == 0
                && data[i + 1] == 0
                && data[i + 2] == 0
                && data[i + 3] == 1
            {
                Some(i + 4)
            } else {
                None
            };
            if let Some(pos) = nal_pos {
                if pos < len {
                    let hdr = data[pos];
                    match codec {
                        VideoCodec::H264 => {
                            let nal_type = hdr & 0x1F;
                            if nal_type == 5 || nal_type == 7 {
                                return true; // IDR or SPS
                            }
                        }
                        VideoCodec::Hevc => {
                            let nal_type = (hdr >> 1) & 0x3F;
                            if matches!(nal_type, 19 | 20 | 21 | 32) {
                                return true; // IDR_W_RADL / IDR_N_LP / CRA / VPS
                            }
                        }
                        _ => {}
                    }
                }
                i = pos;
            } else {
                i += 1;
            }
        }
        false
    }

    unsafe fn enumerate_mfts(
        category: GUID,
        subtype: GUID,
        is_encoder: bool,
        hw: bool,
    ) -> Result<Vec<(IMFActivate, String)>> {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);

        let info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: subtype,
        };
        let flags = if hw {
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER
        } else {
            MFT_ENUM_FLAG_SYNCMFT
                | MFT_ENUM_FLAG_ASYNCMFT
                | MFT_ENUM_FLAG_LOCALMFT
                | MFT_ENUM_FLAG_SORTANDFILTER
        };
        let (in_t, out_t) = if is_encoder {
            (None, Some(&info as *const _))
        } else {
            (Some(&info as *const _), None)
        };

        let mut acts: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count: u32 = 0;
        MFTEnumEx(category, flags, in_t, out_t, &mut acts, &mut count)?;
        if count == 0 || acts.is_null() {
            anyhow::bail!("no MFT found");
        }
        let slice = std::slice::from_raw_parts_mut(acts, count as usize);
        let mut candidates = Vec::with_capacity(count as usize);
        for slot in slice.iter_mut() {
            if let Some(act) = slot.take() {
                let mut pwsz = PWSTR::null();
                let mut len = 0u32;
                let name = if act
                    .GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut pwsz, &mut len)
                    .is_ok()
                    && !pwsz.is_null()
                {
                    let s = pwsz.to_string().unwrap_or_else(|_| "MFT".into());
                    CoTaskMemFree(Some(pwsz.0 as *const _));
                    s
                } else {
                    "MFT".into()
                };
                candidates.push((act, name));
            }
        }
        CoTaskMemFree(Some(acts as *const _));
        if candidates.is_empty() {
            anyhow::bail!("MFT activate empty");
        }
        // On dual-GPU systems (e.g. AMD Ryzen iGPU + NVIDIA RTX dGPU), prefer discrete NVIDIA/AMD/Intel
        // MFTs in priority order, while still trying every candidate if the first fails!
        if hw && is_encoder && candidates.len() > 1 {
            candidates.sort_by_key(|(_, name)| {
                let l = name.to_ascii_lowercase();
                if l.contains("nvidia") {
                    0u8
                } else if l.contains("amd") {
                    1u8
                } else if l.contains("intel") {
                    2u8
                } else {
                    3u8
                }
            });
        }
        Ok(candidates)
    }

    unsafe fn unlock_mft(act: &IMFActivate, hw: bool) -> Result<(IMFTransform, bool)> {
        let transform: IMFTransform = act.ActivateObject()?;
        let mut is_async = false;
        if let Ok(attrs) = transform.GetAttributes() {
            if attrs.GetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK).is_ok() || hw {
                if attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1).is_ok() {
                    is_async = true;
                }
            }
        }
        Ok((transform, is_async))
    }

    pub struct MfEncoder {
        codec: VideoCodec,
        backend_name: String,
        transform: IMFTransform,
        event_gen: Option<IMFMediaEventGenerator>,
        codec_api: Option<ICodecAPI>,
        width: u32,
        height: u32,
        fps: u32,
        nv12_buf: Vec<u8>,
        frame_count: u64,
        provides_samples: bool,
        out_buf_size: u32,
    }

    unsafe impl Send for MfEncoder {}

    impl MfEncoder {
        pub fn new(codec: VideoCodec, width: u32, height: u32, fps: u32, bitrate_kbps: u32, hw: bool) -> Result<Self> {
            let subtype = subtype_for(codec).ok_or_else(|| anyhow::anyhow!("unsupported MF codec"))?;
            unsafe {
                let candidates = enumerate_mfts(MFT_CATEGORY_VIDEO_ENCODER, subtype, true, hw)?;
                let mut last_err = anyhow::anyhow!("no working encoder MFT");
                for (act, friendly) in candidates {
                    match Self::try_init_candidate(&act, friendly.clone(), codec, subtype, width, height, fps, bitrate_kbps, hw) {
                        Ok(enc) => return Ok(enc),
                        Err(e) => {
                            tracing::debug!("MfEncoder candidate '{friendly}' ({codec:?}, hw={hw}) failed: {e}");
                            let _ = act.ShutdownObject();
                            last_err = e;
                        }
                    }
                }
                Err(last_err)
            }
        }

        unsafe fn try_init_candidate(
            act: &IMFActivate,
            friendly: String,
            codec: VideoCodec,
            subtype: GUID,
            width: u32,
            height: u32,
            fps: u32,
            bitrate_kbps: u32,
            hw: bool,
        ) -> Result<Self> {
            let (transform, is_async) = unlock_mft(act, hw)?;

            // Set OUTPUT type first (compressed bitstream).
            let out_type: IMFMediaType = MFCreateMediaType()?;
            out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out_type.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
            out_type.SetUINT32(&MF_MT_AVG_BITRATE, bitrate_kbps.saturating_mul(1000))?;
            out_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))?;
            out_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))?;
            out_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
            out_type.SetUINT32(&MF_MT_INTERLACE_MODE, 2)?; // progressive
            if codec == VideoCodec::H264 {
                let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, 100);
            }
            if transform.SetOutputType(0, &out_type, 0).is_err() && codec == VideoCodec::H264 {
                // Retry without explicit profile if the vendor MFT prefers default profile negotiation.
                let alt_out: IMFMediaType = MFCreateMediaType()?;
                alt_out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                alt_out.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
                alt_out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate_kbps.saturating_mul(1000))?;
                alt_out.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))?;
                alt_out.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))?;
                alt_out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
                alt_out.SetUINT32(&MF_MT_INTERLACE_MODE, 2)?;
                transform.SetOutputType(0, &alt_out, 0)?;
            }

            // Set INPUT type (NV12).
            let in_type: IMFMediaType = MFCreateMediaType()?;
            in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))?;
            in_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))?;
            in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
            in_type.SetUINT32(&MF_MT_INTERLACE_MODE, 2)?;
            transform.SetInputType(0, &in_type, 0)?;

            // Configure ultra-low latency via BOTH IMFAttributes (MF_LOW_LATENCY) and ICodecAPI.
            if let Ok(attrs) = transform.GetAttributes() {
                let _ = attrs.SetUINT32(&CODECAPI_AV_LOW_LATENCY_MODE, 1);
            }
            let codec_api = transform.cast::<ICodecAPI>().ok();
            if let Some(api) = &codec_api {
                let _ = api.SetValue(&CODECAPI_AV_LOW_LATENCY_MODE, &VARIANT::from(true));
                let _ = api.SetValue(&CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT, &VARIANT::from(0u32));
                let _ = api.SetValue(&CODECAPI_AV_ENC_MPV_GOP_SIZE, &VARIANT::from(fps.clamp(15, 60)));
                let _ = api.SetValue(
                    &CODECAPI_AV_ENC_COMMON_MEAN_BITRATE,
                    &VARIANT::from(bitrate_kbps.saturating_mul(1000)),
                );
            }

            let event_gen = if is_async {
                transform.cast::<IMFMediaEventGenerator>().ok()
            } else {
                None
            };

            let out_info: MFT_OUTPUT_STREAM_INFO = transform.GetOutputStreamInfo(0).unwrap_or_default();
            let provides_samples = (out_info.dwFlags & 0x100) != 0; // MFT_OUTPUT_STREAM_PROVIDES_SAMPLES
            let out_buf_size = out_info.cbSize.max(512 * 1024);

            let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

            let tag = if hw { "HW" } else { "SW" };
            let backend_name = format!("{} [{tag}: {friendly}]", codec.short_name());

            Ok(Self {
                codec,
                backend_name,
                transform,
                event_gen,
                codec_api,
                width,
                height,
                fps,
                nv12_buf: Vec::with_capacity((width * height * 3 / 2) as usize),
                frame_count: 0,
                provides_samples,
                out_buf_size,
            })
        }

        unsafe fn drain_output(&self) -> Option<(Vec<u8>, bool)> {
            let mut out_sample: Option<IMFSample> = None;
            if !self.provides_samples {
                let sample = MFCreateSample().ok()?;
                let buf = MFCreateMemoryBuffer(self.out_buf_size).ok()?;
                sample.AddBuffer(&buf).ok()?;
                out_sample = Some(sample);
            }
            let mut out_buf = MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: std::mem::ManuallyDrop::new(out_sample.clone()),
                dwStatus: 0,
                pEvents: std::mem::ManuallyDrop::new(None),
            };
            let mut status = 0u32;
            let res = self.transform.ProcessOutput(0, std::slice::from_mut(&mut out_buf), &mut status);
            let used_sample = std::mem::ManuallyDrop::take(&mut out_buf.pSample);
            let _ = std::mem::ManuallyDrop::take(&mut out_buf.pEvents);
            if res.is_err() {
                return None;
            }
            let sample = used_sample.or(out_sample)?;
            let buf = sample.ConvertToContiguousBuffer().ok()?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len = 0u32;
            let mut cur_len = 0u32;
            buf.Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len)).ok()?;
            let data = std::slice::from_raw_parts(ptr, cur_len as usize).to_vec();
            let _ = buf.Unlock();
            // MFSampleExtension_CleanPoint = {9cdf01d8-a0f0-43ba-b077-eaa06cbd728a}
            const CLEAN_POINT: GUID = GUID::from_u128(0x9cdf01d8_a0f0_43ba_b077_eaa06cbd728a);
            let is_key = sample.GetUINT32(&CLEAN_POINT).unwrap_or(0) != 0
                || is_annexb_keyframe(self.codec, &data)
                || self.frame_count <= 2;
            Some((data, is_key))
        }
    }

    impl VideoEncoder for MfEncoder {
        fn codec(&self) -> VideoCodec {
            self.codec
        }

        fn backend_name(&self) -> &str {
            &self.backend_name
        }

        fn set_bitrate_kbps(&mut self, bitrate_kbps: u32) {
            if let Some(api) = &self.codec_api {
                let bps = bitrate_kbps.clamp(400, 80_000).saturating_mul(1000);
                let max_bps = bps.saturating_mul(13) / 10;
                unsafe {
                    let _ = api.SetValue(
                        &CODECAPI_AV_ENC_COMMON_MEAN_BITRATE,
                        &VARIANT::from(bps),
                    );
                    let _ = api.SetValue(
                        &CODECAPI_AV_ENC_COMMON_MAX_BITRATE,
                        &VARIANT::from(max_bps),
                    );
                }
            }
        }

        fn set_lossy_quality(&mut self, lossy: bool, quality: u8) {
            let q = quality.clamp(15, 100) as u32;
            if let Some(api) = &self.codec_api {
                unsafe {
                    if lossy {
                        // eAVEncCommonRateControlMode_LowDelayVBR (4) / Quality-biased fast lossy encoding.
                        let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE, &VARIANT::from(4u32));
                        let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_QUALITY, &VARIANT::from(q));
                        // Bias toward speed & tighter lossy compression (lower = faster/lossier).
                        let qvs = ((q as u32) / 2).clamp(10, 50);
                        let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_QUALITY_VS_SPEED, &VARIANT::from(qvs));
                        // Higher MaxQP lets the encoder drop fine detail instead of stalling FPS under motion.
                        let max_qp = (51u32).saturating_sub((q.saturating_sub(15)) * 18 / 85).clamp(28, 51);
                        let _ = api.SetValue(&CODECAPI_AV_ENC_VIDEO_MAX_QP, &VARIANT::from(max_qp));
                    } else {
                        let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE, &VARIANT::from(0u32)); // CBR/balanced
                        let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_QUALITY, &VARIANT::from(q.max(70)));
                        let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_QUALITY_VS_SPEED, &VARIANT::from(65u32));
                    }
                }
            }
        }

        fn encode(&mut self, rgba: &[u8], width: u32, height: u32, force_keyframe: bool) -> Result<Vec<EncodedVideoFrame>> {
            let mut packets = Vec::new();
            rgba_to_nv12(rgba, width as usize, height as usize, &mut self.nv12_buf);

            unsafe {
                if force_keyframe || self.frame_count == 0 {
                    if let Some(api) = &self.codec_api {
                        let _ = api.SetValue(&CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME, &VARIANT::from(1u32));
                    }
                }

                let sample: IMFSample = MFCreateSample()?;
                let buf = MFCreateMemoryBuffer(self.nv12_buf.len() as u32)?;
                let mut dst: *mut u8 = std::ptr::null_mut();
                buf.Lock(&mut dst, None, None)?;
                std::ptr::copy_nonoverlapping(self.nv12_buf.as_ptr(), dst, self.nv12_buf.len());
                buf.Unlock()?;
                buf.SetCurrentLength(self.nv12_buf.len() as u32)?;
                sample.AddBuffer(&buf)?;
                let dur_hns = (10_000_000u64 / self.fps.max(1) as u64) as i64;
                sample.SetSampleTime(self.frame_count as i64 * dur_hns)?;
                sample.SetSampleDuration(dur_hns)?;

                if let Some(ev_gen) = self.event_gen.clone() {
                    // Async MFT loop: wait briefly for NeedInput, then drain HaveOutput without hanging.
                    let mut sent = false;
                    for _ in 0..8 {
                        let ev_flags = if sent {
                            MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(1) // MF_EVENT_FLAG_NO_WAIT
                        } else {
                            MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0)
                        };
                        let Ok(ev) = ev_gen.GetEvent(ev_flags) else {
                            break;
                        };
                        let Ok(ev_type) = ev.GetType() else {
                            break;
                        };
                        if ev_type == METransformNeedInput.0 as u32 && !sent {
                            self.transform.ProcessInput(0, &sample, 0)?;
                            sent = true;
                            self.frame_count += 1;
                            continue;
                        } else if ev_type == METransformHaveOutput.0 as u32 {
                            if let Some((data, is_key)) = self.drain_output() {
                                if !data.is_empty() {
                                    packets.push(EncodedVideoFrame {
                                        codec: self.codec,
                                        data,
                                        is_keyframe: is_key,
                                        backend_name: self.backend_name.clone(),
                                    });
                                }
                            }
                            if sent {
                                break;
                            }
                        }
                    }
                    if !sent {
                        let _ = self.transform.ProcessInput(0, &sample, 0);
                        self.frame_count += 1;
                    }
                } else {
                    self.transform.ProcessInput(0, &sample, 0)?;
                    self.frame_count += 1;
                    while let Some((data, is_key)) = self.drain_output() {
                        if !data.is_empty() {
                            packets.push(EncodedVideoFrame {
                                codec: self.codec,
                                data,
                                is_keyframe: is_key,
                                backend_name: self.backend_name.clone(),
                            });
                        }
                    }
                }
            }
            let _ = (self.width, self.height);
            Ok(packets)
        }
    }

    pub struct MfDecoder {
        codec: VideoCodec,
        backend_name: String,
        transform: IMFTransform,
        event_gen: Option<IMFMediaEventGenerator>,
        width: u32,
        height: u32,
        visible_w: u32,
        visible_h: u32,
        stride: u32,
        is_i420: bool,
        provides_samples: bool,
        out_buf_size: u32,
        frame_count: u64,
    }

    unsafe impl Send for MfDecoder {}

    impl MfDecoder {
        pub fn new(codec: VideoCodec, hw: bool) -> Result<Self> {
            let subtype = subtype_for(codec).ok_or_else(|| anyhow::anyhow!("unsupported MF decoder codec"))?;
            unsafe {
                let candidates = enumerate_mfts(MFT_CATEGORY_VIDEO_DECODER, subtype, false, hw)?;
                let mut last_err = anyhow::anyhow!("no working decoder MFT");
                for (act, friendly) in candidates {
                    match Self::try_init_candidate(&act, friendly.clone(), codec, subtype, hw) {
                        Ok(dec) => return Ok(dec),
                        Err(e) => {
                            tracing::debug!("MfDecoder candidate '{friendly}' ({codec:?}, hw={hw}) failed: {e}");
                            let _ = act.ShutdownObject();
                            last_err = e;
                        }
                    }
                }
                Err(last_err)
            }
        }

        unsafe fn try_init_candidate(
            act: &IMFActivate,
            friendly: String,
            codec: VideoCodec,
            subtype: GUID,
            hw: bool,
        ) -> Result<Self> {
            let (transform, is_async) = unlock_mft(act, hw)?;

            let in_type: IMFMediaType = MFCreateMediaType()?;
            in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            in_type.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
            in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(1920, 1080))?;
            in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
            in_type.SetUINT32(&MF_MT_INTERLACE_MODE, 2)?;
            if let Err(first_err) = transform.SetInputType(0, &in_type, 0) {
                let minimal: IMFMediaType = MFCreateMediaType()?;
                minimal.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                minimal.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
                transform
                    .SetInputType(0, &minimal, 0)
                    .map_err(|_| anyhow::anyhow!("SetInputType({codec:?}) failed: {first_err}"))?;
            }

            let (is_i420, stride, width, height, visible_w, visible_h) = Self::negotiate_output(&transform)
                .map_err(|e| anyhow::anyhow!("negotiate_output({codec:?}) failed: {e}"))?;

            if let Ok(attrs) = transform.GetAttributes() {
                let _ = attrs.SetUINT32(&CODECAPI_AV_LOW_LATENCY_MODE, 1);
            }
            if let Ok(api) = transform.cast::<ICodecAPI>() {
                let _ = api.SetValue(&CODECAPI_AV_LOW_LATENCY_MODE, &VARIANT::from(true));
            }

            let event_gen = if is_async {
                transform.cast::<IMFMediaEventGenerator>().ok()
            } else {
                None
            };

            let out_info = transform.GetOutputStreamInfo(0).unwrap_or_default();
            let provides_samples = (out_info.dwFlags & 0x100) != 0;
            let out_buf_size = out_info.cbSize.max(width * height * 2).max(4 * 1024 * 1024);

            let _ = transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

            let tag = if hw { "HW" } else { "SW" };
            let backend_name = format!("{} [{tag}: {friendly}]", codec.short_name());

            Ok(Self {
                codec,
                backend_name,
                transform,
                event_gen,
                width,
                height,
                visible_w,
                visible_h,
                stride,
                is_i420,
                provides_samples,
                out_buf_size,
                frame_count: 0,
            })
        }

        unsafe fn negotiate_output(transform: &IMFTransform) -> Result<(bool, u32, u32, u32, u32, u32)> {
            let mut chosen: Option<(IMFMediaType, bool)> = None;
            for i in 0..32 {
                let Ok(mt) = transform.GetOutputAvailableType(0, i) else {
                    break;
                };
                if let Ok(sub) = mt.GetGUID(&MF_MT_SUBTYPE) {
                    if sub == MFVideoFormat_NV12 {
                        chosen = Some((mt, false));
                        break;
                    }
                    if sub == MFVideoFormat_I420 && chosen.is_none() {
                        chosen = Some((mt, true));
                    }
                }
            }
            let (mt, is_i420) = chosen.ok_or_else(|| anyhow::anyhow!("no NV12/I420 decoder output"))?;
            transform.SetOutputType(0, &mt, 0)?;
            let sz = mt.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(pack_u64(1280, 720));
            let w = (sz >> 32) as u32;
            let h = (sz & 0xFFFF_FFFF) as u32;
            let stride = mt.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(w).max(w);

            // HEVC/H.264 pad coded frame dims to 16/32px CTU boundaries; crop to visible display aperture!
            let (mut vis_w, mut vis_h) = (w, h);
            let mut blob = [0u8; 16];
            if mt
                .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut blob, None)
                .is_ok()
            {
                let cx = i32::from_le_bytes([blob[8], blob[9], blob[10], blob[11]]);
                let cy = i32::from_le_bytes([blob[12], blob[13], blob[14], blob[15]]);
                if cx > 0 && cy > 0 && (cx as u32) <= w && (cy as u32) <= h {
                    vis_w = cx as u32;
                    vis_h = cy as u32;
                }
            }
            Ok((is_i420, stride, w, h, vis_w, vis_h))
        }

        unsafe fn drain_frame(&mut self) -> Option<DecodedVideoFrame> {
            for _attempt in 0..4 {
                let mut out_sample: Option<IMFSample> = None;
                if !self.provides_samples {
                    let sample = MFCreateSample().ok()?;
                    let buf = MFCreateMemoryBuffer(self.out_buf_size).ok()?;
                    sample.AddBuffer(&buf).ok()?;
                    out_sample = Some(sample);
                }
                let mut out_buf = MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: std::mem::ManuallyDrop::new(out_sample.clone()),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                };
                let mut status = 0u32;
                let res = self.transform.ProcessOutput(0, std::slice::from_mut(&mut out_buf), &mut status);
                let used = std::mem::ManuallyDrop::take(&mut out_buf.pSample);
                let _ = std::mem::ManuallyDrop::take(&mut out_buf.pEvents);

                if let Err(e) = res {
                    if e.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                        if let Ok((i420, stride, w, h, vw, vh)) = Self::negotiate_output(&self.transform) {
                            self.is_i420 = i420;
                            self.stride = stride;
                            self.width = w;
                            self.height = h;
                            self.visible_w = vw;
                            self.visible_h = vh;
                            let out_info = self.transform.GetOutputStreamInfo(0).unwrap_or_default();
                            self.provides_samples = (out_info.dwFlags & 0x100) != 0;
                            self.out_buf_size = out_info
                                .cbSize
                                .max(stride.saturating_mul(h).saturating_mul(2))
                                .max(4 * 1024 * 1024);
                            continue;
                        }
                    } else if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
                        return None;
                    }
                    tracing::debug!("MfDecoder({:?}) ProcessOutput error: {e:?}", self.codec);
                    return None;
                }

                let sample = used.or(out_sample)?;
                let buf = sample.ConvertToContiguousBuffer().ok()?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut cur_len = 0u32;
                buf.Lock(&mut ptr, None, Some(&mut cur_len)).ok()?;
                let slice = std::slice::from_raw_parts(ptr, cur_len as usize);
                let full_rgba = if self.is_i420 {
                    i420_to_rgba(slice, self.width as usize, self.height as usize, self.stride as usize)
                } else {
                    nv12_to_rgba(slice, self.width as usize, self.height as usize, self.stride as usize)
                };
                let _ = buf.Unlock();
                let (out_rgba, out_w, out_h) = if self.visible_w != self.width || self.visible_h != self.height {
                    let vw = self.visible_w as usize;
                    let vh = self.visible_h as usize;
                    let cw = self.width as usize;
                    let mut cropped = Vec::with_capacity(vw * vh * 4);
                    for y in 0..vh {
                        let start = y * cw * 4;
                        cropped.extend_from_slice(&full_rgba[start..start + vw * 4]);
                    }
                    (cropped, self.visible_w, self.visible_h)
                } else {
                    (full_rgba, self.width, self.height)
                };
                return Some(DecodedVideoFrame {
                    rgba: out_rgba,
                    width: out_w,
                    height: out_h,
                    backend_name: self.backend_name.clone(),
                });
            }
            None
        }
    }

    impl VideoDecoder for MfDecoder {
        fn codec(&self) -> VideoCodec {
            self.codec
        }

        fn backend_name(&self) -> &str {
            &self.backend_name
        }

        fn decode(&mut self, packet: &[u8]) -> Result<Option<DecodedVideoFrame>> {
            unsafe {
                let sample: IMFSample = MFCreateSample()?;
                let buf = MFCreateMemoryBuffer(packet.len() as u32)?;
                let mut dst: *mut u8 = std::ptr::null_mut();
                buf.Lock(&mut dst, None, None)?;
                std::ptr::copy_nonoverlapping(packet.as_ptr(), dst, packet.len());
                buf.Unlock()?;
                buf.SetCurrentLength(packet.len() as u32)?;
                sample.AddBuffer(&buf)?;
                sample.SetSampleTime(self.frame_count as i64 * 83_333)?;
                self.frame_count += 1;

                if let Some(ev_gen) = self.event_gen.clone() {
                    // Never block indefinitely on GetEvent(0) inside the shared media RX thread!
                    let mut sent = false;
                    let mut last_frame = None;
                    for attempt in 0..10 {
                        match ev_gen.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(1)) {
                            Ok(ev) => {
                                if let Ok(ev_type) = ev.GetType() {
                                    if ev_type == METransformNeedInput.0 as u32 && !sent {
                                        let _ = self.transform.ProcessInput(0, &sample, 0);
                                        sent = true;
                                    } else if ev_type == METransformHaveOutput.0 as u32 {
                                        if let Some(f) = self.drain_frame() {
                                            last_frame = Some(f);
                                        }
                                    }
                                }
                            }
                            Err(_) => {
                                if sent {
                                    break;
                                }
                                if attempt < 4 {
                                    std::thread::sleep(std::time::Duration::from_millis(1));
                                } else {
                                    break;
                                }
                            }
                        }
                    }
                    if !sent {
                        let _ = self.transform.ProcessInput(0, &sample, 0);
                    }
                    // Also drain any immediately ready output after input.
                    while let Ok(ev) = ev_gen.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(1)) {
                        if let Ok(ev_type) = ev.GetType() {
                            if ev_type == METransformHaveOutput.0 as u32 {
                                if let Some(f) = self.drain_frame() {
                                    last_frame = Some(f);
                                }
                            }
                        }
                    }
                    Ok(last_frame)
                } else {
                    let mut last_frame = None;
                    if let Err(e) = self.transform.ProcessInput(0, &sample, 0) {
                        if e.code() == MF_E_NOTACCEPTING {
                            // Drain buffered frames first, then feed this packet!
                            for _ in 0..8 {
                                match self.drain_frame() {
                                    Some(f) => last_frame = Some(f),
                                    None => break,
                                }
                            }
                            self.transform.ProcessInput(0, &sample, 0)?;
                        } else {
                            return Err(e.into());
                        }
                    }
                    for _ in 0..4 {
                        match self.drain_frame() {
                            Some(f) => last_frame = Some(f),
                            None => break,
                        }
                    }
                    Ok(last_frame)
                }
            }
        }
    }
}
