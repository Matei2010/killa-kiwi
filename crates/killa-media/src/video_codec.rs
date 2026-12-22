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

/// Build the best available video decoder for an incoming stream's codec.
pub fn create_decoder(codec: VideoCodec, prefer_hw: bool) -> Box<dyn VideoDecoder> {
    #[cfg(windows)]
    if codec != VideoCodec::KillaRaw {
        let order = if prefer_hw { [true, false] } else { [false, true] };
        for hw in order {
            match mf::MfDecoder::new(codec, hw) {
                Ok(dec) => {
                    tracing::info!("initialized video decoder: {}", dec.backend_name());
                    return Box::new(dec);
                }
                Err(e) => {
                    tracing::debug!("MfDecoder::new({codec:?}, hw={hw}) failed: {e}");
                }
            }
        }
    }
    let _ = prefer_hw;
    Box::new(RawDecoderAdapter {
        inner: KillaRawDecoder::default(),
    })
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
        MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AVG_BITRATE,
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

    /// Scan Annex-B start codes (`00 00 01` / `00 00 00 01`) to detect H.264/HEVC keyframes
    /// even when a Media Foundation MFT forgets to set `MFSampleExtension_CleanPoint`.
    fn is_annexb_keyframe(codec: VideoCodec, data: &[u8]) -> bool {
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

    unsafe fn activate_mft(
        category: GUID,
        subtype: GUID,
        is_encoder: bool,
        hw: bool,
    ) -> Result<(IMFTransform, String, bool)> {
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
        let mut picked = None;
        for slot in slice.iter_mut() {
            if let Some(act) = slot.take() {
                if picked.is_none() {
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
                    picked = Some((act, name));
                }
            }
        }
        CoTaskMemFree(Some(acts as *const _));
        let (act, friendly) = picked.ok_or_else(|| anyhow::anyhow!("MFT activate empty"))?;
        let transform: IMFTransform = act.ActivateObject()?;

        // Unlock async MFTs (required for NVENC/AMF/QSV HW MFTs).
        let mut is_async = false;
        if let Ok(attrs) = transform.GetAttributes() {
            if attrs.GetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK).is_ok() || hw {
                if attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1).is_ok() {
                    is_async = true;
                }
            }
        }
        Ok((transform, friendly, is_async))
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
                let (transform, friendly, is_async) =
                    activate_mft(MFT_CATEGORY_VIDEO_ENCODER, subtype, true, hw)?;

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
                    // Main/High profile works best on NVENC/AMF/QSV
                    let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, 100);
                }
                transform.SetOutputType(0, &out_type, 0)?;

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
                unsafe {
                    let _ = api.SetValue(
                        &CODECAPI_AV_ENC_COMMON_MEAN_BITRATE,
                        &VARIANT::from(bitrate_kbps.saturating_mul(1000)),
                    );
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
                let (transform, friendly, is_async) =
                    activate_mft(MFT_CATEGORY_VIDEO_DECODER, subtype, false, hw)?;

                let in_type: IMFMediaType = MFCreateMediaType()?;
                in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                in_type.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
                in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(640, 360))?;
                in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
                in_type.SetUINT32(&MF_MT_INTERLACE_MODE, 2)?;
                transform
                    .SetInputType(0, &in_type, 0)
                    .map_err(|e| anyhow::anyhow!("SetInputType({codec:?}) failed: {e}"))?;

                let (is_i420, stride, width, height, visible_w, visible_h) = Self::negotiate_output(&transform)
                    .map_err(|e| anyhow::anyhow!("negotiate_output({codec:?}) failed: {e}"))?;

                // Microsoft H.264/HEVC Video Decoder MFT checks MF_LOW_LATENCY on IMFAttributes
                // (without it, H.264 buffers ~16+ frames before outputting the first frame!).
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
                    let mut sent = false;
                    let mut last_frame = None;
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
                            let _ = self.transform.ProcessInput(0, &sample, 0);
                            sent = true;
                        } else if ev_type == METransformHaveOutput.0 as u32 {
                            if let Some(f) = self.drain_frame() {
                                last_frame = Some(f);
                            }
                        }
                    }
                    if !sent {
                        let _ = self.transform.ProcessInput(0, &sample, 0);
                    }
                    Ok(last_frame)
                } else {
                    self.transform.ProcessInput(0, &sample, 0)?;
                    Ok(self.drain_frame())
                }
            }
        }
    }
}
