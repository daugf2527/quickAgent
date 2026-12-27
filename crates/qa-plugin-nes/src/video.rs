//! Pure-Rust MP4 screen+audio recorder (`H.264` + `AAC-LC` + `MP4`, zero external `ffmpeg`).
//!
//! Uses:
//! - `rusty_h264_encoder` (Constrained Baseline, CAVLC, `Preset::Fast`, zero lookahead / zero B-frames)
//! - `rusty_aac` (`AacEncoder` streaming mono AAC-LC @ 44.1 kHz, wrapped in 7-byte ADTS headers)
//! - `muxide` (standard MP4 muxer with `fast_start = true`, `moov` before `mdat`)
//!
//! Encoding runs on a dedicated background thread fed by a bounded `mpsc::SyncSender` so the
//! 60 FPS console simulation loop never blocks on compression or disk I/O.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use muxide::api::{AudioCodec, AacProfile, Metadata, MuxerBuilder, VideoCodec};
use rusty_aac::encode::{AacEncoder, AacEncoderConfig};
use rusty_aac::{AdtsHeader, write_adts_header};
use rusty_h264_common::types::YuvFrame;
use rusty_h264_encoder::{Encoder as H264Encoder, EncoderConfig as H264Config, Preset};
use serde::{Deserialize, Serialize};

use crate::audio::AUDIO_SAMPLE_RATE;

const CHANNEL_CAPACITY: usize = 120;
const DEFAULT_FPS: f64 = 60.0;
const DEFAULT_AAC_BITRATE_BPS: u32 = 96_000;
const DEFAULT_GOP_FRAMES: u32 = 60;
const AAC_FRAME_SAMPLES: f64 = 1024.0;
const MAX_VIDEO_DIM: u32 = 1920;

/// Live or final status of a pure-Rust MP4 video recording session.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VideoRecordingStatus {
    pub active: bool,
    pub path: Option<String>,
    pub file_name: Option<String>,
    pub download_url: Option<String>,
    pub system: String,
    pub rom_name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub audio_enabled: bool,
    pub frames_written: u64,
    pub audio_frames_written: u64,
    pub dropped_frames: u64,
    pub bytes_written: u64,
    pub duration_secs: f64,
    pub error: Option<String>,
}

/// One finalized MP4 recording available on disk and over `/agent/nes/recordings/:name`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoRecordingEntry {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub modified_unix: u64,
    pub download_url: String,
}

enum VideoMsg {
    Frame {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        audio_samples: Vec<f32>,
    },
    Stop,
}

/// Background pure-Rust MP4 recorder owned by `ConsoleInner`.
pub struct VideoRecorder {
    tx: Option<SyncSender<VideoMsg>>,
    status: Arc<Mutex<VideoRecordingStatus>>,
    worker: Option<JoinHandle<()>>,
}

impl VideoRecorder {
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        final_path: PathBuf,
        system: &str,
        rom_name: &str,
        src_width: u32,
        src_height: u32,
        scale: Option<u32>,
        fps: f64,
        include_audio: bool,
    ) -> Result<Self> {
        if src_width < 2 || src_height < 2 {
            bail!("invalid source dimensions for video recording: {src_width}x{src_height}");
        }
        let fps = if fps.is_finite() && (1.0..=120.0).contains(&fps) {
            fps
        } else {
            DEFAULT_FPS
        };
        let scale = choose_scale(src_width, src_height, scale);
        let (out_w, out_h) = compute_even_dimensions(src_width, src_height, scale);

        if let Some(parent) = final_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("create recording directory {}", parent.display()))?;
        }
        let part_path = part_path_for(&final_path);
        let file = File::create(&part_path)
            .with_context(|| format!("create video recording file {}", part_path.display()))?;
        let writer = BufWriter::with_capacity(256 * 1024, file);

        let file_name = final_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("recording.mp4")
            .to_owned();
        let download_url = format!("/agent/nes/recordings/{file_name}");

        let initial_status = VideoRecordingStatus {
            active: true,
            path: Some(clean_path_string(&final_path)),
            file_name: Some(file_name),
            download_url: Some(download_url),
            system: system.to_owned(),
            rom_name: rom_name.to_owned(),
            width: out_w,
            height: out_h,
            fps,
            audio_enabled: include_audio,
            frames_written: 0,
            audio_frames_written: 0,
            dropped_frames: 0,
            bytes_written: 0,
            duration_secs: 0.0,
            error: None,
        };
        let status = Arc::new(Mutex::new(initial_status));
        let status_bg = Arc::clone(&status);

        let sample_rate = AUDIO_SAMPLE_RATE as u32;
        let title = if rom_name.trim().is_empty() {
            format!("QuickAgent {system} Recording")
        } else {
            rom_name.trim().to_owned()
        };

        let (tx, rx) = mpsc::sync_channel::<VideoMsg>(CHANNEL_CAPACITY);
        let final_path_bg = final_path.clone();
        let part_path_bg = part_path.clone();

        // Pre-validate encoder & muxer setup on the caller thread so errors surface synchronously.
        let h264_cfg = build_h264_config(out_w as usize, out_h as usize, fps as f32);
        let h264 = H264Encoder::new(h264_cfg)
            .map_err(|e| anyhow!("init rusty_h264 encoder failed: {e}"))?;

        let mut mux_builder = MuxerBuilder::new(writer)
            .video(VideoCodec::H264, out_w, out_h, fps)
            .with_fast_start(true)
            .with_metadata(Metadata::new().with_title(title).with_current_time());
        if include_audio {
            mux_builder = mux_builder.audio(AudioCodec::Aac(AacProfile::Lc), sample_rate, 1);
        }
        let muxer = mux_builder
            .build()
            .map_err(|e| anyhow!("init MP4 muxer failed: {e}"))?;

        let aac = if include_audio {
            let mut enc = AacEncoder::new(AacEncoderConfig {
                bitrate_bps: DEFAULT_AAC_BITRATE_BPS,
                ..AacEncoderConfig::default()
            });
            enc.set_streaming(true);
            Some(enc)
        } else {
            None
        };

        let worker = thread::Builder::new()
            .name("qa-nes-mp4".into())
            .spawn(move || {
                run_encoder_loop(
                    rx,
                    status_bg,
                    part_path_bg,
                    final_path_bg,
                    out_w,
                    out_h,
                    fps,
                    sample_rate,
                    h264,
                    aac,
                    muxer,
                );
            })
            .context("spawn MP4 encoder thread")?;

        Ok(Self {
            tx: Some(tx),
            status,
            worker: Some(worker),
        })
    }

    /// Enqueue one native frame + mono PCM audio chunk without blocking the emulator thread.
    pub fn push_frame(&self, width: u32, height: u32, rgba: &[u8], audio_samples: &[f32]) {
        let Some(ref tx) = self.tx else {
            return;
        };
        let msg = VideoMsg::Frame {
            rgba: rgba.to_vec(),
            width,
            height,
            audio_samples: audio_samples.to_vec(),
        };
        if let Err(TrySendError::Full(_)) = tx.try_send(msg)
            && let Ok(mut st) = self.status.lock()
        {
            st.dropped_frames = st.dropped_frames.saturating_add(1);
        }
    }

    pub fn status(&self) -> VideoRecordingStatus {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// Stop recording, flush H.264/AAC/MP4 `moov` atom, rename `.part` -> `.mp4`, and return stats.
    pub fn finish(mut self) -> Result<VideoRecordingStatus> {
        self.stop_inner();
        let st = self.status();
        if let Some(err) = st.error.clone() {
            bail!("{err}");
        }
        Ok(st)
    }

    fn stop_inner(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(VideoMsg::Stop);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for VideoRecorder {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

fn build_h264_config(width: usize, height: usize, framerate: f32) -> H264Config {
    let mut cfg = H264Config::baseline(width, height);
    cfg.framerate = framerate;
    cfg.gop_size = DEFAULT_GOP_FRAMES;
    cfg.min_keyint = 15;
    cfg.preset = Preset::Fast;
    // Pixel-art games compress cleanly at constant QP ~22 (crisp edges, small files).
    cfg.bitrate = 0;
    cfg.qp = 22;
    cfg.mbtree = false;
    cfg.lookahead = 0;
    cfg.scenecut = 0;
    cfg.bframes = 0;
    cfg
}

#[allow(clippy::too_many_arguments)]
fn run_encoder_loop(
    rx: mpsc::Receiver<VideoMsg>,
    status: Arc<Mutex<VideoRecordingStatus>>,
    part_path: PathBuf,
    final_path: PathBuf,
    out_w: u32,
    out_h: u32,
    fps: f64,
    sample_rate: u32,
    mut h264: H264Encoder,
    mut aac: Option<AacEncoder>,
    mut muxer: muxide::api::Muxer<BufWriter<File>>,
) {
    let mut yuv = YuvFrame::black(out_w as usize, out_h as usize);
    let mut frames_written = 0u64;
    let mut audio_frames_written = 0u64;
    let mut pending_audio: VecDeque<Vec<u8>> = VecDeque::new();
    let mut first_video_written = false;
    let mut err_msg: Option<String> = None;

    while let Ok(msg) = rx.recv() {
        match msg {
            VideoMsg::Frame {
                rgba,
                width,
                height,
                audio_samples,
            } => {
                rgba_to_yuv420p_nearest(
                    &rgba,
                    width as usize,
                    height as usize,
                    out_w as usize,
                    out_h as usize,
                    &mut yuv,
                );
                let annex_b = match h264.try_encode(&yuv) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        err_msg = Some(format!("H.264 encode failed: {e}"));
                        break;
                    }
                };
                if !annex_b.is_empty() {
                    let is_key = contains_h264_idr(&annex_b);
                    let pts = frames_written as f64 / fps;
                    if let Err(e) = muxer.write_video(pts, &annex_b, is_key) {
                        err_msg = Some(format!("MP4 write_video failed: {e}"));
                        break;
                    }
                    frames_written = frames_written.saturating_add(1);
                    first_video_written = true;
                }

                if let Some(ref mut aac_enc) = aac
                    && !audio_samples.is_empty()
                {
                    if let Err(e) = aac_enc.push_pcm(&audio_samples, 1, sample_rate) {
                        err_msg = Some(format!("AAC push_pcm failed: {e}"));
                        break;
                    }
                    while let Ok(pkt) = aac_enc.next_packet() {
                        pending_audio.push_back(wrap_adts(sample_rate, 1, &pkt.data));
                    }
                }

                if first_video_written {
                    while let Some(adts) = pending_audio.pop_front() {
                        let a_pts = audio_frames_written as f64 * AAC_FRAME_SAMPLES / f64::from(sample_rate);
                        if let Err(e) = muxer.write_audio(a_pts, &adts) {
                            err_msg = Some(format!("MP4 write_audio failed: {e}"));
                            break;
                        }
                        audio_frames_written = audio_frames_written.saturating_add(1);
                    }
                    if err_msg.is_some() {
                        break;
                    }
                }

                if frames_written.is_multiple_of(10)
                    && let Ok(mut st) = status.lock()
                {
                    st.frames_written = frames_written;
                    st.audio_frames_written = audio_frames_written;
                    st.duration_secs = frames_written as f64 / fps;
                }
            }
            VideoMsg::Stop => break,
        }
    }

    if err_msg.is_none() {
        match h264.try_flush() {
            Ok(tail) if !tail.is_empty() => {
                let is_key = contains_h264_idr(&tail);
                let pts = frames_written as f64 / fps;
                if let Err(e) = muxer.write_video(pts, &tail, is_key) {
                    err_msg = Some(format!("MP4 flush write_video failed: {e}"));
                } else {
                    frames_written = frames_written.saturating_add(1);
                    first_video_written = true;
                }
            }
            Ok(_) => {}
            Err(e) => {
                err_msg = Some(format!("H.264 flush failed: {e}"));
            }
        }
    }

    if err_msg.is_none()
        && let Some(ref mut aac_enc) = aac
    {
        aac_enc.finish();
        while let Ok(pkt) = aac_enc.next_packet() {
            pending_audio.push_back(wrap_adts(sample_rate, 1, &pkt.data));
        }
        if first_video_written {
            while let Some(adts) = pending_audio.pop_front() {
                let a_pts = audio_frames_written as f64 * AAC_FRAME_SAMPLES / f64::from(sample_rate);
                if let Err(e) = muxer.write_audio(a_pts, &adts) {
                    err_msg = Some(format!("MP4 flush write_audio failed: {e}"));
                    break;
                }
                audio_frames_written = audio_frames_written.saturating_add(1);
            }
        }
    }

    let mut bytes_written = 0u64;
    let mut duration_secs = frames_written as f64 / fps;
    if err_msg.is_none() {
        if frames_written == 0 {
            err_msg = Some("没有录到任何视频帧".to_owned());
        } else {
            match muxer.finish_in_place_with_stats() {
                Ok(stats) => {
                    bytes_written = stats.bytes_written;
                    duration_secs = stats.duration_secs;
                    let mut writer = muxer.into_writer();
                    if let Err(e) = writer.flush() {
                        err_msg = Some(format!("flush MP4 file failed: {e}"));
                    }
                    drop(writer);
                    if err_msg.is_none() {
                        if final_path.exists() {
                            let _ = fs::remove_file(&final_path);
                        }
                        if let Err(e) = fs::rename(&part_path, &final_path) {
                            err_msg = Some(format!(
                                "finalize MP4 rename {} -> {} failed: {e}",
                                part_path.display(),
                                final_path.display()
                            ));
                        } else if let Ok(meta) = fs::metadata(&final_path) {
                            bytes_written = meta.len();
                        }
                    }
                }
                Err(e) => {
                    err_msg = Some(format!("MP4 finalize failed: {e}"));
                }
            }
        }
    }

    if err_msg.is_some() {
        let _ = fs::remove_file(&part_path);
    }

    if let Ok(mut st) = status.lock() {
        st.active = false;
        st.frames_written = frames_written;
        st.audio_frames_written = audio_frames_written;
        st.bytes_written = bytes_written;
        st.duration_secs = duration_secs;
        st.error = err_msg;
    }
}

fn wrap_adts(sample_rate: u32, channels: u16, raw_aac_payload: &[u8]) -> Vec<u8> {
    let hdr = write_adts_header(&AdtsHeader {
        object_type: 2, // AAC-LC
        sample_rate,
        channels,
        frame_length: 7 + raw_aac_payload.len(),
        header_len: 7,
    });
    let mut out = Vec::with_capacity(hdr.len() + raw_aac_payload.len());
    out.extend_from_slice(&hdr);
    out.extend_from_slice(raw_aac_payload);
    out
}

/// Detect whether an Annex-B H.264 access unit contains an IDR slice (`nal_unit_type == 5`).
pub fn contains_h264_idr(annex_b: &[u8]) -> bool {
    let mut i = 0usize;
    let len = annex_b.len();
    while i + 3 < len {
        let start_code_len = if annex_b[i] == 0 && annex_b[i + 1] == 0 && annex_b[i + 2] == 1 {
            3
        } else if i + 4 < len
            && annex_b[i] == 0
            && annex_b[i + 1] == 0
            && annex_b[i + 2] == 0
            && annex_b[i + 3] == 1
        {
            4
        } else {
            i += 1;
            continue;
        };
        let nal_idx = i + start_code_len;
        if nal_idx < len && (annex_b[nal_idx] & 0x1F) == 5 {
            return true;
        }
        i = nal_idx + 1;
    }
    false
}

fn choose_scale(src_w: u32, src_h: u32, requested: Option<u32>) -> u32 {
    let base = match requested {
        Some(s) => s.clamp(1, 4),
        None if src_w <= 320 && src_h <= 280 => 2,
        None => 1,
    };
    let mut s = base;
    while s > 1 && (src_w * s > MAX_VIDEO_DIM || src_h * s > MAX_VIDEO_DIM) {
        s -= 1;
    }
    s
}

fn compute_even_dimensions(src_w: u32, src_h: u32, scale: u32) -> (u32, u32) {
    let mut w = (src_w * scale).min(MAX_VIDEO_DIM);
    let mut h = (src_h * scale).min(MAX_VIDEO_DIM);
    if w % 2 != 0 {
        w = w.saturating_sub(1).max(2);
    }
    if h % 2 != 0 {
        h = h.saturating_sub(1).max(2);
    }
    (w, h)
}

/// Nearest-neighbor RGBA -> planar BT.601 limited-range YUV420p (`dst.width` & `dst.height` even).
fn rgba_to_yuv420p_nearest(
    rgba: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
    dst: &mut YuvFrame,
) {
    if src_w == 0 || src_h == 0 || rgba.len() < src_w * src_h * 4 {
        dst.y.fill(16);
        dst.u.fill(128);
        dst.v.fill(128);
        return;
    }

    let cw = dst_w / 2;
    for y in 0..dst_h {
        let sy = (y * src_h) / dst_h;
        let src_row = sy * src_w * 4;
        let dst_row = y * dst_w;
        for x in 0..dst_w {
            let sx = (x * src_w) / dst_w;
            let p = src_row + sx * 4;
            let r = i32::from(rgba[p]);
            let g = i32::from(rgba[p + 1]);
            let b = i32::from(rgba[p + 2]);
            let luma = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            dst.y[dst_row + x] = luma.clamp(16, 235) as u8;
        }
    }

    for cy in 0..(dst_h / 2) {
        let y0 = cy * 2;
        let sy0 = (y0 * src_h) / dst_h;
        let sy1 = ((y0 + 1) * src_h) / dst_h;
        for cx in 0..cw {
            let x0 = cx * 2;
            let sx0 = (x0 * src_w) / dst_w;
            let sx1 = ((x0 + 1) * src_w) / dst_w;
            let mut r_sum = 0i32;
            let mut g_sum = 0i32;
            let mut b_sum = 0i32;
            for &(sx, sy) in &[(sx0, sy0), (sx1, sy0), (sx0, sy1), (sx1, sy1)] {
                let p = (sy * src_w + sx) * 4;
                r_sum += i32::from(rgba[p]);
                g_sum += i32::from(rgba[p + 1]);
                b_sum += i32::from(rgba[p + 2]);
            }
            let r = r_sum >> 2;
            let g = g_sum >> 2;
            let b = b_sum >> 2;
            let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            let idx = cy * cw + cx;
            dst.u[idx] = u.clamp(16, 240) as u8;
            dst.v[idx] = v.clamp(16, 240) as u8;
        }
    }
}

fn part_path_for(final_path: &Path) -> PathBuf {
    let mut name = final_path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(".part");
    final_path.with_file_name(name)
}

fn clean_path_string(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
}

/// Sanitize a game ROM name into a safe filename stem for `.mp4` recordings.
pub fn build_default_recording_filename(system: &str, rom_name: &str) -> String {
    let raw_stem = Path::new(rom_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(rom_name);
    let mut slug = String::new();
    for ch in raw_stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            slug.push(ch);
        } else if ch.is_whitespace() && !slug.ends_with('_') && !slug.is_empty() {
            slug.push('_');
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let slug = slug.trim_matches('_');
    let slug = if slug.is_empty() { system } else { slug };
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{slug}-{ts}.mp4")
}

/// Validate a download filename strictly (no path separators, no `..`, must end in `.mp4`).
pub fn sanitize_recording_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || !trimmed.to_ascii_lowercase().ends_with(".mp4")
    {
        return None;
    }
    Some(trimmed.to_owned())
}

/// List finalized `.mp4` recordings inside `dir`, newest first.
pub fn list_video_recordings(dir: &Path) -> Vec<VideoRecordingEntry> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".mp4") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        out.push(VideoRecordingEntry {
            name: name.to_owned(),
            path: clean_path_string(&path),
            size_bytes: meta.len(),
            modified_unix,
            download_url: format!("/agent/nes/recordings/{name}"),
        });
    }
    out.sort_by(|a, b| {
        b.modified_unix
            .cmp(&a.modified_unix)
            .then_with(|| b.name.cmp(&a.name))
    });
    out
}
