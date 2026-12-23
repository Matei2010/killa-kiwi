use anyhow::Result;
use killa_protocol::VideoCodec;
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ReplayVideoFrame {
    pub timestamp_ms: u64,
    pub codec: VideoCodec,
    pub is_keyframe: bool,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct ReplayAudioFrame {
    pub timestamp_ms: u64,
    pub opus_data: Vec<u8>,
}

/// Adjustable rolling ring buffer storing encoded video frames + independent Opus audio tracks
/// (Track 2 = Desktop / Application stereo audio, Track 3 = optional Microphone audio).
/// Exports directly to a valid multi-cluster Matroska (`.mkv`) file playable in VLC/MPV & uploadable to chat!
pub struct ReplayBuffer {
    max_duration_ms: u64,
    width: u32,
    height: u32,
    mic_stereo: bool,
    video: VecDeque<ReplayVideoFrame>,
    system_audio: VecDeque<ReplayAudioFrame>,
    mic_audio: VecDeque<ReplayAudioFrame>,
}

impl ReplayBuffer {
    pub fn new(max_duration_secs: u64) -> Self {
        Self {
            max_duration_ms: max_duration_secs.clamp(5, 300) * 1000,
            width: 1920,
            height: 1080,
            mic_stereo: false,
            video: VecDeque::new(),
            system_audio: VecDeque::new(),
            mic_audio: VecDeque::new(),
        }
    }

    pub fn set_max_duration_secs(&mut self, secs: u64) {
        self.max_duration_ms = secs.clamp(5, 300) * 1000;
        if let Some(last) = self.video.back() {
            let cutoff = last.timestamp_ms.saturating_sub(self.max_duration_ms);
            while self.video.len() > 2
                && self.video.front().is_some_and(|f| f.timestamp_ms < cutoff)
            {
                self.video.pop_front();
            }
        }
        if let Some(last) = self.system_audio.back() {
            let cutoff = last.timestamp_ms.saturating_sub(self.max_duration_ms);
            while self.system_audio.len() > 2
                && self.system_audio.front().is_some_and(|f| f.timestamp_ms < cutoff)
            {
                self.system_audio.pop_front();
            }
        }
        if let Some(last) = self.mic_audio.back() {
            let cutoff = last.timestamp_ms.saturating_sub(self.max_duration_ms);
            while self.mic_audio.len() > 2
                && self.mic_audio.front().is_some_and(|f| f.timestamp_ms < cutoff)
            {
                self.mic_audio.pop_front();
            }
        }
    }

    pub fn max_duration_secs(&self) -> u64 {
        self.max_duration_ms / 1000
    }

    pub fn set_dimensions(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
    }

    pub fn clear(&mut self) {
        self.video.clear();
        self.system_audio.clear();
        self.mic_audio.clear();
    }

    pub fn push_video(&mut self, frame: ReplayVideoFrame) {
        let cutoff = frame.timestamp_ms.saturating_sub(self.max_duration_ms);
        self.video.push_back(frame);
        while self.video.len() > 2 && self.video.front().is_some_and(|f| f.timestamp_ms < cutoff) {
            self.video.pop_front();
        }
    }

    pub fn push_audio(&mut self, frame: ReplayAudioFrame) {
        self.push_system_audio(frame);
    }

    pub fn push_system_audio(&mut self, frame: ReplayAudioFrame) {
        let cutoff = frame.timestamp_ms.saturating_sub(self.max_duration_ms);
        self.system_audio.push_back(frame);
        while self.system_audio.len() > 2
            && self.system_audio.front().is_some_and(|f| f.timestamp_ms < cutoff)
        {
            self.system_audio.pop_front();
        }
    }

    pub fn push_mic_audio(&mut self, frame: ReplayAudioFrame, stereo: bool) {
        self.mic_stereo = stereo;
        let cutoff = frame.timestamp_ms.saturating_sub(self.max_duration_ms);
        self.mic_audio.push_back(frame);
        while self.mic_audio.len() > 2
            && self.mic_audio.front().is_some_and(|f| f.timestamp_ms < cutoff)
        {
            self.mic_audio.pop_front();
        }
    }

    pub fn duration_secs(&self) -> f32 {
        match (self.video.front(), self.video.back()) {
            (Some(a), Some(b)) => b.timestamp_ms.saturating_sub(a.timestamp_ms) as f32 / 1000.0,
            _ => 0.0,
        }
    }

    pub fn frame_count(&self) -> usize {
        self.video.len()
    }

    /// Export buffered replay starting at the earliest keyframe into a Matroska `.mkv` file.
    pub fn export_mkv(&self, path: &Path) -> Result<usize> {
        let start_idx = self
            .video
            .iter()
            .position(|f| f.is_keyframe)
            .unwrap_or(0);
        let vid_slice: Vec<&ReplayVideoFrame> = self.video.iter().skip(start_idx).collect();
        if vid_slice.is_empty() {
            anyhow::bail!("replay buffer is empty");
        }
        let t0 = vid_slice[0].timestamp_ms;
        let codec = vid_slice[0].codec;
        let sys_slice: Vec<&ReplayAudioFrame> = self
            .system_audio
            .iter()
            .filter(|a| a.timestamp_ms >= t0)
            .collect();
        let mic_slice: Vec<&ReplayAudioFrame> = self
            .mic_audio
            .iter()
            .filter(|a| a.timestamp_ms >= t0)
            .collect();

        let bytes = build_mkv_bytes(
            self.width,
            self.height,
            codec,
            self.mic_stereo,
            t0,
            &vid_slice,
            &sys_slice,
            &mic_slice,
        );
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut f = File::create(path)?;
        f.write_all(&bytes)?;
        f.flush()?;
        Ok(bytes.len())
    }
}

// --- Minimal clean EBML / Matroska muxer (zero external deps) ---

fn ebml_vint_size(len: u64) -> Vec<u8> {
    if len < 0x7F {
        vec![0x80 | (len as u8)]
    } else if len < 0x3FFF {
        let v = len | 0x4000;
        v.to_be_bytes()[6..8].to_vec()
    } else if len < 0x1F_FFFF {
        let v = len | 0x20_0000;
        v.to_be_bytes()[5..8].to_vec()
    } else if len < 0x0FFF_FFFF {
        let v = len | 0x1000_0000;
        v.to_be_bytes()[4..8].to_vec()
    } else {
        let v = len | 0x0100_0000_0000_0000;
        v.to_be_bytes().to_vec()
    }
}

fn ebml_elem(id: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(id.len() + 8 + payload.len());
    out.extend_from_slice(id);
    out.extend_from_slice(&ebml_vint_size(payload.len() as u64));
    out.extend_from_slice(payload);
    out
}

fn ebml_uint(id: &[u8], val: u64) -> Vec<u8> {
    let be = val.to_be_bytes();
    let start = be.iter().position(|&b| b != 0).unwrap_or(7);
    ebml_elem(id, &be[start..])
}

fn ebml_str(id: &[u8], s: &str) -> Vec<u8> {
    ebml_elem(id, s.as_bytes())
}

fn ebml_f64(id: &[u8], val: f64) -> Vec<u8> {
    ebml_elem(id, &val.to_be_bytes())
}

fn simple_block(track_num: u8, rel_ms: i16, keyframe: bool, data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(4 + data.len());
    payload.push(0x80 | track_num);
    payload.extend_from_slice(&rel_ms.to_be_bytes());
    payload.push(if keyframe { 0x80 } else { 0x00 });
    payload.extend_from_slice(data);
    ebml_elem(&[0xA3], &payload)
}

fn opus_track_entry(track_num: u64, name: &str, stereo: bool) -> Vec<u8> {
    let mut a_aud = Vec::new();
    a_aud.extend(ebml_f64(&[0xB5], 48_000.0));
    a_aud.extend(ebml_uint(&[0x9F], if stereo { 2 } else { 1 }));
    let mut a_entry = Vec::new();
    a_entry.extend(ebml_uint(&[0xD7], track_num));
    a_entry.extend(ebml_uint(&[0x73, 0xC5], track_num));
    a_entry.extend(ebml_uint(&[0x83], 2)); // TrackType = audio
    a_entry.extend(ebml_str(&[0x53, 0x6E], name)); // Track Name
    a_entry.extend(ebml_str(&[0x86], "A_OPUS"));
    let mut opus_head = Vec::with_capacity(19);
    opus_head.extend_from_slice(b"OpusHead");
    opus_head.push(1); // version
    opus_head.push(if stereo { 2 } else { 1 });
    opus_head.extend_from_slice(&312u16.to_le_bytes()); // pre-skip
    opus_head.extend_from_slice(&48_000u32.to_le_bytes());
    opus_head.extend_from_slice(&0i16.to_le_bytes()); // gain
    opus_head.push(0); // channel mapping family
    a_entry.extend(ebml_elem(&[0x63, 0xA2], &opus_head));
    a_entry.extend(ebml_elem(&[0xE1], &a_aud));
    ebml_elem(&[0xAE], &a_entry)
}

#[allow(clippy::too_many_arguments)]
fn build_mkv_bytes(
    width: u32,
    height: u32,
    codec: VideoCodec,
    mic_stereo: bool,
    t0_ms: u64,
    videos: &[&ReplayVideoFrame],
    sys_audios: &[&ReplayAudioFrame],
    mic_audios: &[&ReplayAudioFrame],
) -> Vec<u8> {
    // EBML Header
    let mut header_body = Vec::new();
    header_body.extend(ebml_uint(&[0x42, 0x86], 1)); // EBMLVersion
    header_body.extend(ebml_uint(&[0x42, 0xF7], 1)); // EBMLReadVersion
    header_body.extend(ebml_uint(&[0x42, 0xF2], 4)); // EBMLMaxIDLength
    header_body.extend(ebml_uint(&[0x42, 0xF3], 8)); // EBMLMaxSizeLength
    header_body.extend(ebml_str(&[0x42, 0x82], "matroska"));
    header_body.extend(ebml_uint(&[0x42, 0x87], 4)); // DocTypeVersion
    header_body.extend(ebml_uint(&[0x42, 0x85], 2)); // DocTypeReadVersion
    let header = ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &header_body);

    // Segment Info
    let mut info_body = Vec::new();
    info_body.extend(ebml_uint(&[0x2A, 0xD7, 0xB1], 1_000_000)); // TimecodeScale = 1ms
    info_body.extend(ebml_str(&[0x4D, 0x80], "Killa Kiwi 120fps Recorder"));
    info_body.extend(ebml_str(&[0x57, 0x41], "killa-media/0.1"));
    let dur_ms = videos.last().map(|v| v.timestamp_ms.saturating_sub(t0_ms)).unwrap_or(0);
    info_body.extend(ebml_f64(&[0x44, 0x89], dur_ms as f64));
    let info = ebml_elem(&[0x15, 0x49, 0xA9, 0x66], &info_body);

    // Tracks
    let mut tracks_body = Vec::new();

    // Track 1: Video
    let vid_codec_id = match codec {
        VideoCodec::Av1 => "V_AV1",
        VideoCodec::Hevc => "V_MPEGH/ISO/HEVC",
        VideoCodec::H264 | VideoCodec::Auto => "V_MPEG4/ISO/AVC",
        VideoCodec::KillaRaw => "V_UNCOMPRESSED",
    };
    let mut v_vid = Vec::new();
    v_vid.extend(ebml_uint(&[0xB0], width as u64));
    v_vid.extend(ebml_uint(&[0xBA], height as u64));
    let mut v_entry = Vec::new();
    v_entry.extend(ebml_uint(&[0xD7], 1)); // TrackNumber
    v_entry.extend(ebml_uint(&[0x73, 0xC5], 1)); // TrackUID
    v_entry.extend(ebml_uint(&[0x83], 1)); // TrackType = video
    v_entry.extend(ebml_str(&[0x86], vid_codec_id));
    v_entry.extend(ebml_elem(&[0xE0], &v_vid));
    tracks_body.extend(ebml_elem(&[0xAE], &v_entry));

    // Track 2: Desktop / App Stereo Audio (Opus)
    let sys_track_num: Option<u8> = if !sys_audios.is_empty() {
        tracks_body.extend(opus_track_entry(2, "Desktop / App Audio", true));
        Some(2)
    } else {
        None
    };

    // Track 3 (or 2 if no system audio): Microphone Audio (Opus)
    let mic_track_num: Option<u8> = if !mic_audios.is_empty() {
        let tn = if sys_track_num.is_some() { 3 } else { 2 };
        tracks_body.extend(opus_track_entry(tn as u64, "Microphone", mic_stereo));
        Some(tn)
    } else {
        None
    };
    let tracks = ebml_elem(&[0x16, 0x54, 0xAE, 0x6B], &tracks_body);

    // Multi-Cluster muxing so clips longer than 32.7s (60s, 120s, 180s+) never overflow i16 relative timestamps!
    let mut clusters: Vec<u8> = Vec::new();
    let mut cluster_start_ms: u64 = t0_ms;
    let mut cluster_body = Vec::new();
    cluster_body.extend(ebml_uint(&[0xE7], 0)); // First Cluster Timecode = 0

    let mut vi = 0usize;
    let mut si = 0usize;
    let mut mi = 0usize;
    loop {
        let tv = videos.get(vi).map(|f| f.timestamp_ms).unwrap_or(u64::MAX);
        let ts = if sys_track_num.is_some() {
            sys_audios.get(si).map(|f| f.timestamp_ms).unwrap_or(u64::MAX)
        } else {
            u64::MAX
        };
        let tm = if mic_track_num.is_some() {
            mic_audios.get(mi).map(|f| f.timestamp_ms).unwrap_or(u64::MAX)
        } else {
            u64::MAX
        };
        let min_t = tv.min(ts).min(tm);
        if min_t == u64::MAX {
            break;
        }
        let is_video_key = tv == min_t && videos[vi].is_keyframe;
        let elapsed_in_cluster = min_t.saturating_sub(cluster_start_ms);
        if (elapsed_in_cluster >= 20_000 && is_video_key) || elapsed_in_cluster >= 28_000 {
            clusters.extend(ebml_elem(&[0x1F, 0x43, 0xB6, 0x75], &cluster_body));
            cluster_start_ms = min_t;
            cluster_body.clear();
            cluster_body.extend(ebml_uint(&[0xE7], cluster_start_ms.saturating_sub(t0_ms)));
        }
        let rel = (min_t.saturating_sub(cluster_start_ms)).min(i16::MAX as u64) as i16;
        if tv == min_t {
            let v = videos[vi];
            cluster_body.extend(simple_block(1, rel, v.is_keyframe, &v.data));
            vi += 1;
        } else if ts == min_t {
            let a = sys_audios[si];
            cluster_body.extend(simple_block(sys_track_num.unwrap(), rel, true, &a.opus_data));
            si += 1;
        } else {
            let a = mic_audios[mi];
            cluster_body.extend(simple_block(mic_track_num.unwrap(), rel, true, &a.opus_data));
            mi += 1;
        }
    }
    clusters.extend(ebml_elem(&[0x1F, 0x43, 0xB6, 0x75], &cluster_body));

    let mut seg_body = Vec::with_capacity(info.len() + tracks.len() + clusters.len());
    seg_body.extend(info);
    seg_body.extend(tracks);
    seg_body.extend(clusters);
    let segment = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &seg_body);

    let mut out = Vec::with_capacity(header.len() + segment.len());
    out.extend(header);
    out.extend(segment);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mkv_replay_export_valid_ebml_header() {
        let mut rb = ReplayBuffer::new(30);
        rb.set_dimensions(1280, 720);
        rb.push_video(ReplayVideoFrame {
            timestamp_ms: 1000,
            codec: VideoCodec::H264,
            is_keyframe: true,
            data: vec![0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1F],
        });
        rb.push_audio(ReplayAudioFrame {
            timestamp_ms: 1010,
            opus_data: vec![0xFC, 0xFF, 0xFE],
        });
        let tmp = std::env::temp_dir().join("killa_replay_test.mkv");
        let n = rb.export_mkv(&tmp).unwrap();
        assert!(n > 64);
        let bytes = std::fs::read(&tmp).unwrap();
        // EBML magic
        assert_eq!(&bytes[0..4], &[0x1A, 0x45, 0xDF, 0xA3]);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn mkv_multi_cluster_long_clip_and_duration_resize() {
        let mut rb = ReplayBuffer::new(120);
        rb.set_dimensions(1920, 1080);
        // Feed 90 seconds of video (1 keyframe every 2s) + system audio + mic audio.
        for sec in 0u64..90 {
            let t_ms = 10_000 + sec * 1000;
            rb.push_video(ReplayVideoFrame {
                timestamp_ms: t_ms,
                codec: VideoCodec::Hevc,
                is_keyframe: sec % 2 == 0,
                data: vec![0, 0, 0, 1, 0x26, 0x01, (sec & 0xFF) as u8],
            });
            rb.push_audio(ReplayAudioFrame {
                timestamp_ms: t_ms + 5,
                opus_data: vec![0xFC, 0x11, 0x22],
            });
            rb.push_mic_audio(
                ReplayAudioFrame {
                    timestamp_ms: t_ms + 10,
                    opus_data: vec![0xFC, 0x33, 0x44],
                },
                true,
            );
        }
        assert!(rb.duration_secs() >= 88.0);
        let tmp = std::env::temp_dir().join("killa_replay_90s_test.mkv");
        let n = rb.export_mkv(&tmp).unwrap();
        let bytes = std::fs::read(&tmp).unwrap();
        assert_eq!(bytes.len(), n);
        assert_eq!(&bytes[0..4], &[0x1A, 0x45, 0xDF, 0xA3]);
        // Must contain multiple Matroska Cluster element IDs (0x1F 0x43 0xB6 0x75) for a 90s clip!
        let cluster_count = bytes
            .windows(4)
            .filter(|w| *w == [0x1F, 0x43, 0xB6, 0x75])
            .count();
        assert!(
            cluster_count >= 4,
            "expected >=4 clusters for 90s clip, got {cluster_count}"
        );
        let _ = std::fs::remove_file(&tmp);

        // Shrinking duration to 15s should prune older frames immediately.
        rb.set_max_duration_secs(15);
        assert_eq!(rb.max_duration_secs(), 15);
        assert!(
            rb.duration_secs() <= 16.0,
            "expected pruned buffer <=16s, got {}",
            rb.duration_secs()
        );
    }
}
