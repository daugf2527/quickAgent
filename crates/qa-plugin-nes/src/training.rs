//! Training & observation helpers for HermitCrab ("寄居蟹") game agents:
//! - Compact frame downsampling (e.g. 256×240 RGBA → 64×60 grayscale/RGBA)
//! - Self-contained binary frame-aligned recording (`.qarec`: frames + 1P..4P masks + RAM)
//! - Read-only RAM snapshot & headless batch stepping DTOs

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub const QAREC_MAGIC: &[u8; 8] = b"QAREC001";
pub const QAREC_VERSION: u32 = 1;

/// Read-only snapshot of emulator work/system RAM.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RamSnapshot {
    pub system: String,
    pub offset: usize,
    pub total_len: usize,
    pub data: Vec<u8>,
}

/// Public status of the in-process frame-aligned recorder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct RecordingStatus {
    pub active: bool,
    pub path: Option<String>,
    pub system: String,
    pub rom_name: String,
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub ram_len: usize,
    pub frames_recorded: u64,
    pub bytes_written: u64,
}

/// Result returned by a synchronous headless stepping batch.
#[derive(Debug, Clone)]
pub struct HeadlessStepResult {
    pub system: String,
    pub frame_count: u64,
    pub width: u32,
    pub height: u32,
    pub p1_mask: u16,
    pub p2_mask: u16,
    pub p3_mask: u16,
    pub p4_mask: u16,
    pub paused: bool,
    pub notice: Option<String>,
    pub rgba: Vec<u8>,
    pub ram: Vec<u8>,
}

/// Fast nearest-neighbor RGBA downsampler supporting 4-channel RGBA or 1-channel luma grayscale.
///
/// For the typical NES training shape (256×240 → 64×60 grayscale), each frame is 3,840 bytes.
pub fn downsample_rgba(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    grayscale: bool,
) -> Result<Vec<u8>> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        bail!("invalid frame dimensions: {src_w}x{src_h} -> {dst_w}x{dst_h}");
    }
    let expected = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| anyhow::anyhow!("source frame dimension overflow"))?;
    if src.len() < expected {
        bail!(
            "source RGBA buffer too small: got {}, need at least {}",
            src.len(),
            expected
        );
    }

    let channels = if grayscale { 1usize } else { 4usize };
    let out_len = (dst_w as usize)
        .checked_mul(dst_h as usize)
        .and_then(|n| n.checked_mul(channels))
        .ok_or_else(|| anyhow::anyhow!("destination frame dimension overflow"))?;
    let mut out = Vec::with_capacity(out_len);

    // Fast path: exact dimensions with RGBA output
    if !grayscale && src_w == dst_w && src_h == dst_h {
        out.extend_from_slice(&src[..expected]);
        return Ok(out);
    }

    for dy in 0..dst_h {
        let sy = ((dy as u64) * (src_h as u64) / (dst_h as u64)).min((src_h - 1) as u64) as usize;
        let row_off = sy * (src_w as usize) * 4;
        for dx in 0..dst_w {
            let sx =
                ((dx as u64) * (src_w as u64) / (dst_w as u64)).min((src_w - 1) as u64) as usize;
            let px = row_off + sx * 4;
            if grayscale {
                // Integer BT.601 luma approximation: (77*R + 150*G + 29*B) >> 8
                let r = src[px] as u32;
                let g = src[px + 1] as u32;
                let b = src[px + 2] as u32;
                out.push(((77 * r + 150 * g + 29 * b) >> 8) as u8);
            } else {
                out.extend_from_slice(&src[px..px + 4]);
            }
        }
    }
    Ok(out)
}

/// In-process synchronous writer for `.qarec` frame-aligned training demonstrations.
///
/// Binary layout (little-endian):
/// - Header:
///   - `magic: [u8; 8]` = `b"QAREC001"`
///   - `version: u32` = `1`
///   - `system_len: u32`, `system: [u8; system_len]` (UTF-8)
///   - `rom_name_len: u32`, `rom_name: [u8; rom_name_len]` (UTF-8)
///   - `frame_width: u32`, `frame_height: u32`
///   - `channels: u8` (`1` = grayscale, `4` = RGBA)
///   - `ram_len: u32` (`0` when RAM recording is disabled)
/// - Repeated per-frame records:
///   - `frame_count: u64`
///   - `p1_mask: u16`, `p2_mask: u16`, `p3_mask: u16`, `p4_mask: u16`
///   - `pixels: [u8; frame_width * frame_height * channels]`
///   - `ram: [u8; ram_len]`
pub struct FrameRecorder {
    writer: BufWriter<File>,
    path: PathBuf,
    system: String,
    rom_name: String,
    width: u32,
    height: u32,
    channels: u8,
    ram_len: usize,
    frames_recorded: u64,
    bytes_written: u64,
}

impl FrameRecorder {
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        path: &Path,
        system: &str,
        rom_name: &str,
        width: u32,
        height: u32,
        grayscale: bool,
        ram_len: usize,
    ) -> Result<Self> {
        if width == 0 || height == 0 {
            bail!("recording dimensions must be positive: {width}x{height}");
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("failed to create recording dir {}", parent.display())
            })?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(path)
            .with_context(|| format!("failed to open recording file {}", path.display()))?;
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        let channels = if grayscale { 1u8 } else { 4u8 };
        let sys_bytes = system.as_bytes();
        let rom_bytes = rom_name.as_bytes();

        let mut header = Vec::with_capacity(32 + sys_bytes.len() + rom_bytes.len());
        header.extend_from_slice(QAREC_MAGIC);
        header.extend_from_slice(&QAREC_VERSION.to_le_bytes());
        header.extend_from_slice(&(sys_bytes.len() as u32).to_le_bytes());
        header.extend_from_slice(sys_bytes);
        header.extend_from_slice(&(rom_bytes.len() as u32).to_le_bytes());
        header.extend_from_slice(rom_bytes);
        header.extend_from_slice(&width.to_le_bytes());
        header.extend_from_slice(&height.to_le_bytes());
        header.push(channels);
        header.extend_from_slice(&(ram_len as u32).to_le_bytes());

        writer
            .write_all(&header)
            .context("failed to write recording header")?;
        writer.flush().context("failed to flush recording header")?;

        Ok(Self {
            writer,
            path: path.to_path_buf(),
            system: system.to_owned(),
            rom_name: rom_name.to_owned(),
            width,
            height,
            channels,
            ram_len,
            frames_recorded: 0,
            bytes_written: header.len() as u64,
        })
    }

    pub fn record_frame(
        &mut self,
        frame_count: u64,
        masks: [u16; 4],
        src_w: u32,
        src_h: u32,
        src_rgba: &[u8],
        ram: &[u8],
    ) -> Result<()> {
        let pixels = downsample_rgba(
            src_rgba,
            src_w,
            src_h,
            self.width,
            self.height,
            self.channels == 1,
        )?;
        self.writer.write_all(&frame_count.to_le_bytes())?;
        for m in masks {
            self.writer.write_all(&m.to_le_bytes())?;
        }
        self.writer.write_all(&pixels)?;
        let mut ram_bytes = 0usize;
        if self.ram_len > 0 {
            let copy_len = ram.len().min(self.ram_len);
            self.writer.write_all(&ram[..copy_len])?;
            if copy_len < self.ram_len {
                // Zero-pad if the RAM buffer is ever shorter than the header size.
                let pad = vec![0u8; self.ram_len - copy_len];
                self.writer.write_all(&pad)?;
            }
            ram_bytes = self.ram_len;
        }
        self.frames_recorded = self.frames_recorded.saturating_add(1);
        self.bytes_written = self
            .bytes_written
            .saturating_add((8 + 8 + pixels.len() + ram_bytes) as u64);
        // Periodic flush so crashes lose at most ~1 second of data.
        if self.frames_recorded % 60 == 0 {
            self.writer.flush()?;
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<()> {
        self.writer.flush().context("failed to flush recording file")
    }

    pub fn status(&self) -> RecordingStatus {
        RecordingStatus {
            active: true,
            path: Some(self.path.to_string_lossy().into_owned()),
            system: self.system.clone(),
            rom_name: self.rom_name.clone(),
            width: self.width,
            height: self.height,
            channels: self.channels,
            ram_len: self.ram_len,
            frames_recorded: self.frames_recorded,
            bytes_written: self.bytes_written,
        }
    }

    pub fn finish(mut self) -> Result<RecordingStatus> {
        self.flush()?;
        let mut st = self.status();
        st.active = false;
        Ok(st)
    }
}

impl Drop for FrameRecorder {
    fn drop(&mut self) {
        let _ = self.writer.flush();
    }
}
