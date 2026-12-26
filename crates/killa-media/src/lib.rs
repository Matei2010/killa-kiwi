pub mod app_audio;
pub mod audio_codec;
pub mod audio_dsp;
pub mod audio_engine;
pub mod hw_probe;
pub mod killa_raw;
pub mod packetizer;
pub mod replay;
pub mod soundboard;
pub mod video_capture;
pub mod video_codec;

pub use app_audio::{list_capture_windows, AppAudioCapture, LoopbackMode, WindowTarget};
pub use audio_codec::{KillaOpusDecoder, KillaOpusEncoder, OPUS_SAMPLE_RATE};
pub use audio_dsp::{AcousticEchoCanceller, AudioMeter, VoiceDsp};
pub use audio_engine::{list_audio_devices, AudioEngine, IncomingAudioPacket, OutgoingAudioPacket};
pub use hw_probe::probe_hardware_capabilities;
pub use packetizer::{fragment_video_frame, FrameReassembler, ReassembledFrame};
pub use replay::{ReplayAudioFrame, ReplayBuffer, ReplayVideoFrame};
pub use soundboard::{load_wav_48k_stereo, BuiltinSfx};
pub use video_capture::{list_monitors, CaptureSource, CapturedFrame, MonitorTarget, ScreenCapturer};
pub use video_codec::{create_decoder, create_encoder, DecodedVideoFrame, EncodedVideoFrame, VideoDecoder, VideoEncoder};

#[cfg(test)]
mod tests {
    use super::*;
    use killa_protocol::{DenoiseMode, VideoCodec};

    #[test]
    fn gpu_hardware_probe_runs_and_reports_codecs() {
        let caps = probe_hardware_capabilities();
        println!("Detected GPU: {} ({})", caps.gpu_name, caps.adapter_vendor);
        println!("Summary: {}", caps.summary_badge());
        for c in &caps.codecs {
            println!(
                "  {:?}: hw_enc={} hw_dec={} sw_enc={} sw_dec={} enc={:?} dec={:?}",
                c.codec, c.hw_encode, c.hw_decode, c.sw_encode, c.sw_decode, c.encoder_name, c.decoder_name
            );
        }
        assert!(!caps.codecs.is_empty());
        assert_ne!(caps.best_encode_codec(), VideoCodec::Auto);
    }

    #[test]
    fn audio_dsp_and_510kbps_stereo_opus_roundtrip() {
        let mut dsp = VoiceDsp::new(48_000.0);
        let mut mono = audio_dsp::make_sine_test_tone(48_000.0, 440.0, 960, 0.35);
        // Prime RNNoise + test Killa Ultra
        let _ = dsp.process_mono(&mut mono, DenoiseMode::KillaUltra, 75.0, -50.0, true, 1.0);
        let mut mono2 = audio_dsp::make_sine_test_tone(48_000.0, 440.0, 480, 0.35);
        let meter = dsp.process_mono(&mut mono2, DenoiseMode::Rnnoise, 75.0, -50.0, true, 1.0);
        assert!(meter.peak_db <= 0.1);

        // 510 kbps stereo 10ms Opus encode -> decode roundtrip!
        let mut enc = KillaOpusEncoder::new(true, 10, 510).unwrap();
        let mut dec = KillaOpusDecoder::new(true).unwrap();
        let sine = audio_dsp::make_sine_test_tone(48_000.0, 440.0, 480, 0.4);
        let stereo: Vec<f32> = sine.into_iter().flat_map(|s| [s, s * 0.8]).collect();
        let mut last_energy = 0.0f32;
        for _ in 0..4 {
            let pkt = enc.encode(&stereo).unwrap();
            assert!(!pkt.is_empty());
            let decoded = dec.decode(&pkt).unwrap();
            assert_eq!(decoded.len(), 960);
            last_energy = decoded.iter().map(|v| v * v).sum::<f32>();
        }
        assert!(last_energy > 1.0, "decoded Opus audio energy should be strong, got {last_energy}");
    }

    #[test]
    fn killa_raw_and_hw_video_encoder_smoke() {
        let w = 640u32;
        let h = 360u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = ((x * 255) / w) as u8;
                rgba[i + 1] = ((y * 255) / h) as u8;
                rgba[i + 2] = 160;
                rgba[i + 3] = 255;
            }
        }

        // KillaRaw exact lossless roundtrip.
        let mut raw_enc = killa_raw::KillaRawEncoder::new(w as usize, h as usize);
        let mut raw_dec = killa_raw::KillaRawDecoder::default();
        let (pkt, is_key) = raw_enc.encode(&rgba, w as usize, h as usize, true).unwrap();
        assert!(is_key);
        let (dec_rgba, dw, dh) = raw_dec.decode(&pkt).unwrap();
        assert_eq!((dw, dh), (w, h));
        assert_eq!(dec_rgba, rgba);

        // Hardware/MFT encoder -> decoder end-to-end roundtrip on this machine (RTX 3060 Ti).
        let caps = probe_hardware_capabilities();
        let mut enc = create_encoder(VideoCodec::Auto, &caps, w, h, 120, 12_000);
        let enc_codec = enc.codec();
        println!("Active encoder backend: {}", enc.backend_name());
        let mut encoded_packets = Vec::new();
        let mut total_bytes = 0usize;
        for f in 0..12 {
            let pkts = enc.encode(&rgba, w, h, f == 0).unwrap();
            for p in pkts {
                total_bytes += p.data.len();
                encoded_packets.push(p.data);
            }
        }
        println!(
            "Encoded 12 frames -> {} packets, total bytes: {total_bytes}",
            encoded_packets.len()
        );
        assert!(total_bytes > 0);

        let mut dec = create_decoder(enc_codec, true);
        println!("Active decoder backend: {}", dec.backend_name());
        let mut decoded_count = 0usize;
        let mut last_dims = (0u32, 0u32);
        for pkt in &encoded_packets {
            if let Ok(Some(frame)) = dec.decode(pkt) {
                last_dims = (frame.width, frame.height);
                assert_eq!(frame.rgba.len(), (frame.width * frame.height * 4) as usize);
                decoded_count += 1;
            }
        }
        println!(
            "Decoded {decoded_count} frame(s) from {:?} stream, dims={last_dims:?}",
            enc_codec
        );
        assert!(
            decoded_count >= 1,
            "expected at least 1 decoded frame from {} -> {}",
            enc.backend_name(),
            dec.backend_name()
        );
        assert_eq!(last_dims, (w, h));
    }

    #[test]
    fn h264_and_hevc_480p_and_1080p_fragment_reassemble_decode_roundtrip() {
        let caps = probe_hardware_capabilities();
        let e2ee = killa_protocol::RoomCipher::derive_from_secret(b"vid-test", b"media", 1).unwrap();

        for (codec, w, h, fps, br) in [
            (VideoCodec::Hevc, 848u32, 480u32, 30u32, 850u32),
            (VideoCodec::H264, 848u32, 480u32, 30u32, 850u32),
            (VideoCodec::Hevc, 1920u32, 1080u32, 60u32, 6_000u32),
        ] {
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    rgba[i] = ((x * 255) / w) as u8;
                    rgba[i + 1] = ((y * 255) / h) as u8;
                    rgba[i + 2] = 140;
                    rgba[i + 3] = 255;
                }
            }
            let mut enc = create_encoder(codec, &caps, w, h, fps, br);
            let mut dec = create_decoder(enc.codec(), true);
            let mut reasm = FrameReassembler::default();
            let mut decoded_frames = 0usize;
            let mut encoded_frames = 0usize;
            let mut reasm_frames = 0usize;
            let mut dec_errors = 0usize;
            let mut last_dims = (0u32, 0u32);
            let mut fid = 1u32;

            for f in 0..30 {
                let pkts = enc.encode(&rgba, w, h, f == 0).unwrap();
                for ep in pkts {
                    encoded_frames += 1;
                    let frags = fragment_video_frame(
                        7,
                        fid,
                        ep.codec,
                        0,
                        ep.is_keyframe,
                        h <= 480,
                        f as u64 * 33_333,
                        &ep.data,
                        Some(&e2ee),
                    )
                    .unwrap();
                    fid += 1;
                    for dg in frags {
                        assert!(
                            dg.len() <= 1004,
                            "QUIC datagram too large: {} bytes (>1004)",
                            dg.len()
                        );
                        let (hdr, body) = killa_protocol::decode_datagram(dg).unwrap();
                        let plain = e2ee.decrypt_media(&hdr, &body).unwrap();
                        if let Some(frame) = reasm.push(&hdr, &plain) {
                            reasm_frames += 1;
                            match dec.decode(&frame.data) {
                                Ok(Some(img)) => {
                                    last_dims = (img.width, img.height);
                                    decoded_frames += 1;
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    dec_errors += 1;
                                    println!("  dec error #{dec_errors}: {e}");
                                }
                            }
                        }
                    }
                }
            }
            println!(
                "Roundtrip {codec:?} {w}x{h} -> enc={} dec={} encoded={encoded_frames} reasm={reasm_frames} decoded={decoded_frames} dec_errs={dec_errors} dims={last_dims:?}",
                enc.backend_name(),
                dec.backend_name()
            );
            assert!(
                decoded_frames >= 1,
                "no decoded frames for {codec:?} {w}x{h} ({} -> {})",
                enc.backend_name(),
                dec.backend_name()
            );
            assert_eq!(last_dims, (w, h));
        }
    }

    #[test]
    fn aec_cancels_delayed_far_end_echo_and_preserves_near_end_speech() {
        let mut aec = AcousticEchoCanceller::new();
        let sr = 48_000usize;
        let frame = 480usize; // 10 ms
        let delay_samples = 48 * 65; // 65 ms speaker -> mic acoustic delay

        // 1. Transparent bypass when far-end is silent (bit-exact near-end preservation).
        let orig_voice: Vec<f32> = (0..frame)
            .map(|i| (2.0 * std::f32::consts::PI * 330.0 * i as f32 / sr as f32).sin() * 0.35)
            .collect();
        let mut mic_silent_far = orig_voice.clone();
        let zeros = vec![0.0f32; frame];
        aec.process_frame(&mut mic_silent_far, &zeros);
        assert_eq!(mic_silent_far, orig_voice, "AEC must be bit-exact when far-end is silent");

        // 2. Generate broadband speech-like far-end signal (sum of modulated tones + filtered noise).
        let total_frames = 120usize; // 1.2 seconds
        let total_samples = total_frames * frame;
        let mut far_sig = vec![0.0f32; total_samples];
        let mut rng = 0x51A7_9C23u32;
        let mut lp = 0.0f32;
        for i in 0..total_samples {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let white = (rng as f32 / u32::MAX as f32) * 2.0 - 1.0;
            lp = lp * 0.85 + white * 0.15;
            let t = i as f32 / sr as f32;
            let tone = (2.0 * std::f32::consts::PI * 420.0 * t).sin() * 0.25
                + (2.0 * std::f32::consts::PI * 910.0 * t).sin() * 0.15;
            far_sig[i] = (lp * 0.6 + tone) * 0.7;
        }

        // Simulate room acoustic path: 65ms primary reflection (0.55) + 67ms secondary reflection (0.18).
        let mut in_energy_tail = 0.0f64;
        let mut out_energy_tail = 0.0f64;
        for f in 0..total_frames {
            let base = f * frame;
            let far_chunk = &far_sig[base..base + frame];
            let mut mic_chunk = vec![0.0f32; frame];
            for k in 0..frame {
                let idx = base + k;
                let e1 = if idx >= delay_samples {
                    far_sig[idx - delay_samples] * 0.55
                } else {
                    0.0
                };
                let e2 = if idx >= delay_samples + 96 {
                    far_sig[idx - delay_samples - 96] * 0.18
                } else {
                    0.0
                };
                mic_chunk[k] = e1 + e2;
            }
            let pre_sq: f64 = mic_chunk.iter().map(|&v| (v as f64) * (v as f64)).sum();
            aec.process_frame(&mut mic_chunk, far_chunk);
            let post_sq: f64 = mic_chunk.iter().map(|&v| (v as f64) * (v as f64)).sum();
            // Measure steady-state suppression in the last 500 ms (after convergence).
            if f >= 70 {
                in_energy_tail += pre_sq;
                out_energy_tail += post_sq;
            }
        }
        let atten_db = 10.0 * (in_energy_tail / out_energy_tail.max(1e-12)).log10();
        println!("AEC steady-state 65ms delayed echo attenuation: {atten_db:.1} dB");
        assert!(
            atten_db >= 15.0,
            "expected >= 15 dB echo cancellation on 65ms delayed echo, got {atten_db:.1} dB"
        );
    }

    #[test]
    fn aspect_ratio_fit_and_letterbox_never_stretches() {
        // 21:9 ultrawide fitted inside 1920x1080 -> 1920x804 (true 21:9, even dims!)
        assert_eq!(killa_raw::fit_dimensions_even(3440, 1440, 1920, 1080), (1920, 804));
        // 16:10 laptop fitted inside 1920x1080 -> 1728x1080
        assert_eq!(killa_raw::fit_dimensions_even(2560, 1600, 1920, 1080), (1728, 1080));
        // Portrait monitor fitted inside 1920x1080 -> 608x1080
        assert_eq!(killa_raw::fit_dimensions_even(1080, 1920, 1920, 1080), (608, 1080));
        // Standard 16:9 stays exact 1920x1080
        assert_eq!(killa_raw::fit_dimensions_even(1920, 1080, 1920, 1080), (1920, 1080));

        // Letterboxing a 400x400 square window into 160x90 (16:9) -> centered 90x90 with 35px black bars!
        let src = vec![200u8; 400 * 400 * 4];
        let (out, ox, oy, fw, fh) = killa_raw::scale_rgba_fit_letterbox(&src, 400, 400, 160, 90);
        assert_eq!((ox, oy, fw, fh), (35, 0, 90, 90));
        // Left pillarbox pixel (x=5, y=45) must be opaque black (0,0,0,255)
        let bar_idx = (45 * 160 + 5) * 4;
        assert_eq!(&out[bar_idx..bar_idx + 4], &[0, 0, 0, 255]);
        // Center content pixel (x=80, y=45) must be bright content (200,200,200,200)
        let mid_idx = (45 * 160 + 80) * 4;
        assert_eq!(out[mid_idx], 200);
    }
}
