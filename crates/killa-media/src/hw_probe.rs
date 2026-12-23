use killa_protocol::{CodecCapability, HardwareCapabilities, VideoCodec};

/// Probe the local GPU and OS hardware video encoders/decoders (NVENC, AMF, QSV, AV1/HEVC/H.264).
pub fn probe_hardware_capabilities() -> HardwareCapabilities {
    #[cfg(windows)]
    {
        windows_probe()
    }
    #[cfg(not(windows))]
    {
        HardwareCapabilities {
            gpu_name: "Non-Windows Host".to_string(),
            adapter_vendor: "Software".to_string(),
            codecs: vec![CodecCapability {
                codec: VideoCodec::KillaRaw,
                hw_encode: false,
                hw_decode: false,
                sw_encode: true,
                sw_decode: true,
                encoder_name: Some("KillaRaw LZ4".into()),
                decoder_name: Some("KillaRaw LZ4".into()),
            }],
        }
    }
}

#[cfg(windows)]
fn windows_probe() -> HardwareCapabilities {
    use windows::core::{GUID, PWSTR};
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    use windows::Win32::Media::MediaFoundation::{
        IMFActivate, IMFTransform, MFMediaType_Video, MFStartup, MFTEnumEx, MFVideoFormat_AV1,
        MFVideoFormat_H264, MFVideoFormat_HEVC, MFT_CATEGORY_VIDEO_DECODER,
        MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
        MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
        MFT_FRIENDLY_NAME_Attribute, MFT_REGISTER_TYPE_INFO, MFSTARTUP_LITE, MF_SA_D3D11_AWARE,
        MF_VERSION,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

    let mut gpu_name = "Unknown GPU".to_string();
    let mut vendor = "Unknown".to_string();

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);

        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            if let Ok(adapter) = factory.EnumAdapters1(0) {
                if let Ok(desc) = adapter.GetDesc1() {
                    let end = desc
                        .Description
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(desc.Description.len());
                    gpu_name = String::from_utf16_lossy(&desc.Description[..end]);
                    vendor = match desc.VendorId {
                        0x10DE => "NVIDIA".to_string(),
                        0x1002 => "AMD".to_string(),
                        0x8086 => "Intel".to_string(),
                        _ => format!("Vendor 0x{:04X}", desc.VendorId),
                    };
                }
            }
        }

        let probe_one = |category: GUID, subtype: GUID, is_encoder: bool, hw_only: bool| -> Option<(String, bool)> {
            let type_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: subtype,
            };
            let flags = if hw_only {
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER
            } else {
                MFT_ENUM_FLAG_SYNCMFT
                    | MFT_ENUM_FLAG_ASYNCMFT
                    | MFT_ENUM_FLAG_LOCALMFT
                    | MFT_ENUM_FLAG_SORTANDFILTER
            };

            let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count: u32 = 0;
            let (in_t, out_t) = if is_encoder {
                (None, Some(&type_info as *const _))
            } else {
                (Some(&type_info as *const _), None)
            };

            if MFTEnumEx(category, flags, in_t, out_t, &mut activates, &mut count).is_err()
                || count == 0
                || activates.is_null()
            {
                return None;
            }

            let slice = std::slice::from_raw_parts_mut(activates, count as usize);
            let mut found = None;
            for act_opt in slice.iter() {
                if let Some(act) = act_opt {
                    let mut pwsz: PWSTR = PWSTR::null();
                    let mut len: u32 = 0;
                    let name = if act
                        .GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut pwsz, &mut len)
                        .is_ok()
                        && !pwsz.is_null()
                    {
                        let s = pwsz.to_string().unwrap_or_else(|_| "MFT".to_string());
                        CoTaskMemFree(Some(pwsz.0 as *const _));
                        s
                    } else {
                        "Hardware MFT".to_string()
                    };
                    let mut d3d11_hw = hw_only;
                    if !is_encoder && !d3d11_hw {
                        if let Ok(transform) = act.ActivateObject::<IMFTransform>() {
                            if let Ok(attrs) = transform.GetAttributes() {
                                if attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0 {
                                    d3d11_hw = true;
                                }
                            }
                            let _ = act.ShutdownObject();
                        }
                    }
                    found = Some((name, d3d11_hw));
                    break;
                }
            }
            // Drop every COM pointer in the array before freeing the outer CoTaskMem block.
            for act_opt in slice.iter_mut() {
                *act_opt = None;
            }
            CoTaskMemFree(Some(activates as *const _));
            found
        };

        let mut codecs = Vec::new();
        for (codec, subtype) in [
            (VideoCodec::Av1, MFVideoFormat_AV1),
            (VideoCodec::Hevc, MFVideoFormat_HEVC),
            (VideoCodec::H264, MFVideoFormat_H264),
        ] {
            let hw_enc = probe_one(MFT_CATEGORY_VIDEO_ENCODER, subtype, true, true);
            let sw_enc = probe_one(MFT_CATEGORY_VIDEO_ENCODER, subtype, true, false);
            let hw_dec = probe_one(MFT_CATEGORY_VIDEO_DECODER, subtype, false, true);
            let sw_dec = probe_one(MFT_CATEGORY_VIDEO_DECODER, subtype, false, false);
            // Verify decoder MFTs actually initialize & negotiate NV12/I420 output so we never
            // advertise uninstalled Windows Store HEVC/AV1 stubs as decodable!
            let sw_dec_ok = sw_dec.is_some() && crate::video_codec::can_decode_codec(codec, false);
            let hw_dec_ok = hw_dec.is_some() && crate::video_codec::can_decode_codec(codec, true);
            let dec_is_hw = hw_dec_ok || (sw_dec_ok && sw_dec.as_ref().is_some_and(|(_, d3d)| *d3d));
            codecs.push(CodecCapability {
                codec,
                hw_encode: hw_enc.is_some(),
                hw_decode: dec_is_hw,
                sw_encode: sw_enc.is_some(),
                sw_decode: sw_dec_ok,
                encoder_name: hw_enc.or(sw_enc).map(|(n, _)| n),
                decoder_name: if hw_dec_ok {
                    hw_dec.map(|(n, _)| n)
                } else if sw_dec_ok {
                    sw_dec.map(|(n, _)| n)
                } else {
                    None
                },
            });
        }

        codecs.push(CodecCapability {
            codec: VideoCodec::KillaRaw,
            hw_encode: false,
            hw_decode: false,
            sw_encode: true,
            sw_decode: true,
            encoder_name: Some("KillaRaw LZ4 (Pure Rust)".into()),
            decoder_name: Some("KillaRaw LZ4 (Pure Rust)".into()),
        });

        HardwareCapabilities {
            gpu_name,
            adapter_vendor: vendor,
            codecs,
        }
    }
}
