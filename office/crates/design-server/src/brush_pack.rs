//! Pure-Rust brush pack importer for Krita (`.bundle` / `.kpp` / `.gbr` / `.gih`)
//! and Photoshop (`.abr` v1/v2/v6/v10) brush tips & paper grain textures.
//! Zero external process dependencies; works identically across Linux, macOS, and Windows.

use crate::brush::{BrushPresetId, BrushSettings};
use anyhow::{Context, Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use flate2::read::{DeflateDecoder, ZlibDecoder};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

const MAX_TIP_EDGE: u32 = 256;
const MAX_PAPER_EDGE: u32 = 256;

#[derive(Debug, Clone)]
pub struct BrushTipMask {
    pub width: u32,
    pub height: u32,
    /// Row-major alpha mask (`0..=255`, where `255` = full stamp ink).
    pub alpha: Vec<u8>,
}

impl BrushTipMask {
    /// Bilinear alpha sample at normalized UV `(u, v)` in `0.0..=1.0`.
    #[inline]
    pub fn sample_uv(&self, u: f32, v: f32) -> f32 {
        if self.width == 0 || self.height == 0 || self.alpha.is_empty() {
            return 0.0;
        }
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return 0.0;
        }
        let fx = (u * (self.width - 1) as f32).clamp(0.0, (self.width - 1) as f32);
        let fy = (v * (self.height - 1) as f32).clamp(0.0, (self.height - 1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(self.width as usize - 1);
        let y1 = (y0 + 1).min(self.height as usize - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let w = self.width as usize;
        let a00 = self.alpha[y0 * w + x0] as f32 / 255.0;
        let a10 = self.alpha[y0 * w + x1] as f32 / 255.0;
        let a01 = self.alpha[y1 * w + x0] as f32 / 255.0;
        let a11 = self.alpha[y1 * w + x1] as f32 / 255.0;
        let top = a00 + (a10 - a00) * tx;
        let bot = a01 + (a11 - a01) * tx;
        top + (bot - top) * ty
    }

    /// Tiled world-space paper texture sample anchored to canvas pixel coordinates.
    #[inline]
    pub fn sample_tiled(&self, gx: i32, gy: i32) -> f32 {
        if self.width == 0 || self.height == 0 || self.alpha.is_empty() {
            return 1.0;
        }
        let x = gx.rem_euclid(self.width as i32) as usize;
        let y = gy.rem_euclid(self.height as i32) as usize;
        self.alpha[y * self.width as usize + x] as f32 / 255.0
    }
}

#[derive(Debug, Clone)]
pub struct ImportedBrush {
    pub id: String,
    pub name: String,
    pub pack_name: String,
    pub source_kind: String,
    pub settings: BrushSettings,
    pub is_smudge: bool,
    pub is_eraser: bool,
    pub is_watercolor: bool,
    pub tips: Vec<BrushTipMask>,
    pub paper_texture: Option<BrushTipMask>,
}

/// Load all supported brush files (`.bundle`, `.kpp`, `.gbr`, `.gih`, `.abr`) from a directory.
pub fn load_brushes_from_dir(dir: &Path) -> Vec<ImportedBrush> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    paths.sort();

    let mut out = Vec::new();
    for path in paths {
        if let Ok(mut list) = load_brush_file(&path) {
            out.append(&mut list);
        }
    }
    out
}

/// Parse a single Krita (`.bundle` / `.kpp` / `.gbr` / `.gih`) or Photoshop (`.abr`) brush file.
pub fn load_brush_file(path: &Path) -> Result<Vec<ImportedBrush>> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("failed to read brush file {}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported")
        .to_owned();
    match ext.as_str() {
        "bundle" | "zip" => parse_krita_bundle(&bytes, &stem),
        "kpp" => {
            let b = parse_krita_kpp(&bytes, &stem, &stem, &BTreeMap::new(), &BTreeMap::new())?;
            Ok(vec![b])
        }
        "gbr" => {
            let tip = parse_gbr(&bytes)?;
            Ok(vec![make_tip_brush(&stem, &stem, "gimp", vec![tip], None)])
        }
        "gih" => {
            let tips = parse_gih(&bytes)?;
            Ok(vec![make_tip_brush(&stem, &stem, "gimp", tips, None)])
        }
        "abr" => parse_photoshop_abr(&bytes, &stem),
        other => bail!("unsupported brush format `.{other}` (supported: .bundle, .kpp, .gbr, .gih, .abr)"),
    }
}

fn clean_display_name(raw: &str) -> String {
    let s = raw
        .trim()
        .trim_end_matches(".kpp")
        .trim_end_matches(".gbr")
        .trim_end_matches(".gih")
        .trim_end_matches(".png");
    let stripped = s
        .split_once(")_")
        .map(|(_, rest)| rest)
        .unwrap_or(s);
    stripped.replace('_', " ").trim().to_owned()
}

fn make_tip_brush(
    pack_name: &str,
    raw_name: &str,
    source_kind: &str,
    tips: Vec<BrushTipMask>,
    paper_texture: Option<BrushTipMask>,
) -> ImportedBrush {
    let name = clean_display_name(raw_name);
    let mut settings = BrushPresetId::CharcoalPencil.default_settings();
    settings.radius = 12.0;
    settings.opacity = 0.78;
    settings.spacing = 0.14;
    settings.grain = if paper_texture.is_some() { 0.55 } else { 0.18 };
    ImportedBrush {
        id: format!("{pack_name}::{raw_name}"),
        name,
        pack_name: pack_name.to_owned(),
        source_kind: source_kind.to_owned(),
        settings,
        is_smudge: false,
        is_eraser: false,
        is_watercolor: false,
        tips,
        paper_texture,
    }
}

/// Minimal pure-Rust ZIP archive reader (Stored + Deflate via `flate2`) for Krita `.bundle` files.
pub fn read_zip_entries(data: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    if data.len() < 22 {
        bail!("file too short to be a ZIP/.bundle archive");
    }
    let search_start = data.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    for i in (search_start..=data.len() - 22).rev() {
        if &data[i..i + 4] == b"PK\x05\x06" {
            eocd_pos = Some(i);
            break;
        }
    }
    let eocd = eocd_pos.ok_or_else(|| anyhow!("missing ZIP EOCD signature"))?;
    let total_entries = u16::from_le_bytes([data[eocd + 10], data[eocd + 11]]) as usize;
    let cd_offset = u32::from_le_bytes([
        data[eocd + 16],
        data[eocd + 17],
        data[eocd + 18],
        data[eocd + 19],
    ]) as usize;

    let mut out = BTreeMap::new();
    let mut pos = cd_offset;
    for _ in 0..total_entries {
        if pos + 46 > data.len() || &data[pos..pos + 4] != b"PK\x01\x02" {
            break;
        }
        let method = u16::from_le_bytes([data[pos + 10], data[pos + 11]]);
        let comp_size = u32::from_le_bytes([
            data[pos + 20],
            data[pos + 21],
            data[pos + 22],
            data[pos + 23],
        ]) as usize;
        let name_len = u16::from_le_bytes([data[pos + 28], data[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([data[pos + 30], data[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([data[pos + 32], data[pos + 33]]) as usize;
        let local_offset = u32::from_le_bytes([
            data[pos + 42],
            data[pos + 43],
            data[pos + 44],
            data[pos + 45],
        ]) as usize;
        if pos + 46 + name_len > data.len() {
            break;
        }
        let name = String::from_utf8_lossy(&data[pos + 46..pos + 46 + name_len])
            .replace('\\', "/");
        pos += 46 + name_len + extra_len + comment_len;

        if name.ends_with('/') || local_offset + 30 > data.len() {
            continue;
        }
        if &data[local_offset..local_offset + 4] != b"PK\x03\x04" {
            continue;
        }
        let l_name_len =
            u16::from_le_bytes([data[local_offset + 26], data[local_offset + 27]]) as usize;
        let l_extra_len =
            u16::from_le_bytes([data[local_offset + 28], data[local_offset + 29]]) as usize;
        let data_start = local_offset + 30 + l_name_len + l_extra_len;
        let Some(comp_slice) = data.get(data_start..data_start.saturating_add(comp_size)) else {
            continue;
        };
        let decoded = match method {
            0 => comp_slice.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(comp_slice);
                let mut buf = Vec::new();
                if dec.read_to_end(&mut buf).is_err() {
                    continue;
                }
                buf
            }
            _ => continue,
        };
        out.insert(name, decoded);
    }
    Ok(out)
}

fn decode_image_mask(bytes: &[u8], max_edge: u32, for_paper: bool) -> Result<BrushTipMask> {
    let img = image::load_from_memory(bytes).context("failed to decode brush PNG")?;
    let resized = if img.width().max(img.height()) > max_edge {
        img.thumbnail(max_edge, max_edge)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    let (w, h) = rgba.dimensions();
    let has_alpha_variation = rgba.pixels().any(|p| p[3] < 245);
    let mut alpha = Vec::with_capacity((w * h) as usize);
    for px in rgba.pixels() {
        let luma = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32)
            .clamp(0.0, 255.0);
        let val = if for_paper {
            // Paper texture: bright = paper peak (more charcoal), dark = valley
            luma.round() as u8
        } else if has_alpha_variation {
            // Respect alpha; if dark pixels are also opaque, modulate by ink darkness
            let a = px[3] as f32 / 255.0;
            let ink = 1.0 - (luma / 255.0) * 0.25;
            (a * ink * 255.0).clamp(0.0, 255.0).round() as u8
        } else {
            // Krita ColorAsMask grayscale brush: black = full stamp, white = transparent
            (255.0 - luma).clamp(0.0, 255.0).round() as u8
        };
        alpha.push(val);
    }
    Ok(BrushTipMask {
        width: w,
        height: h,
        alpha,
    })
}

/// Parse GIMP `.gbr` v1/v2 grayscale or RGBA brush tip.
pub fn parse_gbr(data: &[u8]) -> Result<BrushTipMask> {
    parse_gbr_with_consumed(data).map(|(tip, _)| tip)
}

fn parse_gbr_with_consumed(data: &[u8]) -> Result<(BrushTipMask, usize)> {
    if data.len() < 28 {
        bail!("gbr header too short");
    }
    let header_size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let version = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
    let width = u32::from_be_bytes([data[8], data[9], data[10], data[11]]);
    let height = u32::from_be_bytes([data[12], data[13], data[14], data[15]]);
    let bpp = u32::from_be_bytes([data[16], data[17], data[18], data[19]]) as usize;
    if version == 2 && &data[20..24] != b"GIMP" {
        bail!("invalid gbr v2 magic");
    }
    if width == 0 || height == 0 || width > 4096 || height > 4096 || !matches!(bpp, 1 | 4) {
        bail!("unsupported gbr dimensions {width}x{height} bpp={bpp}");
    }
    let pixel_bytes = (width as usize) * (height as usize) * bpp;
    if header_size + pixel_bytes > data.len() {
        bail!("truncated gbr pixel data");
    }
    let raw = &data[header_size..header_size + pixel_bytes];
    let mut alpha = Vec::with_capacity((width * height) as usize);
    if bpp == 1 {
        alpha.extend_from_slice(raw);
    } else {
        for px in raw.chunks_exact(4) {
            alpha.push(px[3]);
        }
    }
    let tip = downsample_tip(BrushTipMask { width, height, alpha }, MAX_TIP_EDGE);
    Ok((tip, header_size + pixel_bytes))
}

/// Parse GIMP `.gih` multi-frame image hose brush.
pub fn parse_gih(data: &[u8]) -> Result<Vec<BrushTipMask>> {
    let nl1 = data
        .iter()
        .position(|&b| b == b'\n')
        .ok_or_else(|| anyhow!("invalid gih header line 1"))?;
    let rest1 = &data[nl1 + 1..];
    let nl2 = rest1
        .iter()
        .position(|&b| b == b'\n')
        .ok_or_else(|| anyhow!("invalid gih header line 2"))?;
    let line2 = String::from_utf8_lossy(&rest1[..nl2]);
    let ncells: usize = line2
        .split_whitespace()
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .clamp(1, 32);
    let mut offset = nl1 + 1 + nl2 + 1;
    let mut tips = Vec::new();
    for _ in 0..ncells {
        if offset >= data.len() {
            break;
        }
        match parse_gbr_with_consumed(&data[offset..]) {
            Ok((tip, consumed)) => {
                tips.push(tip);
                offset += consumed;
            }
            Err(_) => break,
        }
    }
    if tips.is_empty() {
        bail!("gih contained zero readable gbr frames");
    }
    Ok(tips)
}

fn downsample_tip(tip: BrushTipMask, max_edge: u32) -> BrushTipMask {
    if tip.width.max(tip.height) <= max_edge {
        return tip;
    }
    let scale = max_edge as f32 / tip.width.max(tip.height) as f32;
    let nw = ((tip.width as f32 * scale).round() as u32).max(1);
    let nh = ((tip.height as f32 * scale).round() as u32).max(1);
    let mut out = Vec::with_capacity((nw * nh) as usize);
    for y in 0..nh {
        let v = if nh > 1 { y as f32 / (nh - 1) as f32 } else { 0.5 };
        for x in 0..nw {
            let u = if nw > 1 { x as f32 / (nw - 1) as f32 } else { 0.5 };
            out.push((tip.sample_uv(u, v) * 255.0).round() as u8);
        }
    }
    BrushTipMask {
        width: nw,
        height: nh,
        alpha: out,
    }
}

fn extract_kpp_preset_xml(png_bytes: &[u8]) -> Option<String> {
    if png_bytes.len() < 8 || &png_bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut pos = 8usize;
    while pos + 12 <= png_bytes.len() {
        let len = u32::from_be_bytes([
            png_bytes[pos],
            png_bytes[pos + 1],
            png_bytes[pos + 2],
            png_bytes[pos + 3],
        ]) as usize;
        let ctype = &png_bytes[pos + 4..pos + 8];
        let Some(chunk) = png_bytes.get(pos + 8..pos + 8 + len) else {
            break;
        };
        pos += 12 + len;
        if ctype == b"zTXt" {
            if let Some(nul) = chunk.iter().position(|&b| b == 0)
                && &chunk[..nul] == b"preset"
                && chunk.len() > nul + 2
            {
                let mut dec = ZlibDecoder::new(&chunk[nul + 2..]);
                let mut s = String::new();
                if dec.read_to_string(&mut s).is_ok() {
                    return Some(s);
                }
            }
        } else if ctype == b"tEXt" {
            if let Some(nul) = chunk.iter().position(|&b| b == 0)
                && &chunk[..nul] == b"preset"
            {
                return Some(String::from_utf8_lossy(&chunk[nul + 1..]).into_owned());
            }
        }
    }
    None
}

fn basename_lower(path: &str) -> String {
    path.replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase()
}

fn parse_krita_kpp(
    kpp_bytes: &[u8],
    pack_name: &str,
    raw_name: &str,
    tip_library: &BTreeMap<String, Vec<BrushTipMask>>,
    paper_library: &BTreeMap<String, BrushTipMask>,
) -> Result<ImportedBrush> {
    let xml = extract_kpp_preset_xml(kpp_bytes)
        .ok_or_else(|| anyhow!("missing Krita preset XML in {raw_name}"))?;
    let doc = roxmltree::Document::parse(&xml).context("invalid Krita preset XML")?;
    let root = doc.root_element();
    let paintop = root.attribute("paintopid").unwrap_or("paintbrush");
    let preset_name = root.attribute("name").unwrap_or(raw_name);

    let mut is_eraser = false;
    let lower_name = preset_name.to_ascii_lowercase();
    let is_watercolor = lower_name.contains("water")
        || lower_name.contains("wash")
        || lower_name.contains("wet")
        || lower_name.contains("fringe")
        || lower_name.contains("aquarelle")
        || lower_name.contains("splat")
        || lower_name.contains("blob");
    let is_smudge = paintop.contains("smudge")
        || lower_name.contains("blend")
        || lower_name.contains("chamois")
        || lower_name.contains("finger")
        || lower_name.contains("spread");
    let mut opacity = 0.80f32;
    let mut flow = 1.0f32;
    let mut scatter = 0.0f32;
    let mut spacing = 0.14f32;
    let mut scale = 0.35f32;
    let mut angle_deg = 0.0f32;
    let mut tip_filename = String::new();
    let mut pattern_enabled = false;
    let mut pattern_name = String::new();
    let mut embedded_pattern_b64 = String::new();

    for node in root.children().filter(|n| n.has_tag_name("param")) {
        let pname = node.attribute("name").unwrap_or("");
        let val = node.text().unwrap_or("").trim();
        match pname {
            "EraserMode" => is_eraser = val.eq_ignore_ascii_case("true"),
            "OpacityValue" => {
                if let Ok(v) = val.parse::<f32>() {
                    opacity = v.clamp(0.08, 1.0);
                }
            }
            "FlowValue" => {
                if let Ok(v) = val.parse::<f32>() {
                    flow = v.clamp(0.08, 1.0);
                }
            }
            "ScatterValue" => {
                if let Ok(v) = val.parse::<f32>() {
                    scatter = (v * 0.25).clamp(0.0, 1.2);
                }
            }
            "Texture/Pattern/Enabled" => {
                pattern_enabled = val.eq_ignore_ascii_case("true");
            }
            "Texture/Pattern/Name" | "Texture/Pattern/PatternFileName" => {
                if pattern_name.is_empty() && !val.is_empty() {
                    pattern_name = basename_lower(val);
                }
            }
            "Texture/Pattern/Pattern" => {
                if !val.is_empty() {
                    embedded_pattern_b64 = val.to_owned();
                }
            }
            "brush_definition" => {
                if let Ok(bdoc) = roxmltree::Document::parse(val) {
                    let b = bdoc.root_element();
                    if let Some(f) = b.attribute("filename") {
                        tip_filename = basename_lower(f);
                    }
                    if let Some(sp) = b.attribute("spacing").and_then(|s| s.parse::<f32>().ok()) {
                        spacing = sp.clamp(0.06, 1.2);
                    }
                    if let Some(sc) = b.attribute("scale").and_then(|s| s.parse::<f32>().ok()) {
                        scale = sc.clamp(0.05, 3.0);
                    }
                    if let Some(a) = b.attribute("angle").and_then(|s| s.parse::<f32>().ok()) {
                        angle_deg = a.to_degrees().rem_euclid(180.0) - 90.0;
                    }
                }
            }
            _ => {}
        }
    }

    if lower_name.contains("eraser") {
        is_eraser = true;
    }

    let tips = if !tip_filename.is_empty() {
        tip_library.get(&tip_filename).cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut paper_texture = if pattern_enabled && !pattern_name.is_empty() {
        paper_library.get(&pattern_name).cloned()
    } else if pattern_enabled {
        paper_library.values().next().cloned()
    } else {
        None
    };
    if paper_texture.is_none() && !embedded_pattern_b64.is_empty() {
        paper_texture = decode_embedded_krita_pattern(&embedded_pattern_b64);
    }

    let base_preset = if is_eraser {
        BrushPresetId::SoftEraser
    } else if is_smudge {
        BrushPresetId::SmudgeBlender
    } else if is_watercolor {
        BrushPresetId::Watercolor
    } else {
        BrushPresetId::CharcoalPencil
    };
    let mut settings = base_preset.default_settings();
    let tip_ref_px = tips
        .first()
        .map(|t| t.width.max(t.height) as f32)
        .unwrap_or(if is_watercolor { 44.0 } else { 64.0 });
    settings.radius = (tip_ref_px * scale * 0.42).clamp(3.0, 44.0);
    settings.opacity = if is_watercolor {
        (opacity * flow.sqrt() * 0.42).clamp(0.14, 0.55)
    } else {
        (opacity * flow.sqrt()).clamp(0.12, 1.0)
    };
    settings.spacing = spacing.max(0.08);
    settings.angle_deg = angle_deg;
    settings.scatter = if lower_name.contains("splat") || lower_name.contains("blob") {
        scatter.max(0.95)
    } else {
        scatter
    };
    settings.grain = if paper_texture.is_some() {
        0.58
    } else if is_watercolor {
        0.42
    } else {
        0.28
    };

    Ok(ImportedBrush {
        id: format!("{pack_name}::{preset_name}"),
        name: clean_display_name(preset_name),
        pack_name: pack_name.to_owned(),
        source_kind: "krita".to_owned(),
        settings,
        is_smudge,
        is_eraser,
        is_watercolor,
        tips,
        paper_texture,
    })
}

fn decode_embedded_krita_pattern(raw: &str) -> Option<BrushTipMask> {
    let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let first = B64.decode(compact.as_bytes()).ok()?;
    // Krita stores Texture/Pattern/Pattern as base64-encoded base64 PNG text (`aVZCT1J3...`)
    if first.starts_with(b"\x89PNG\r\n\x1a\n") {
        return decode_image_mask(&first, MAX_PAPER_EDGE, true).ok();
    }
    let inner_str = std::str::from_utf8(&first).ok()?;
    let inner_clean: String = inner_str.chars().filter(|c| !c.is_whitespace()).collect();
    let png_bytes = B64.decode(inner_clean.as_bytes()).ok()?;
    decode_image_mask(&png_bytes, MAX_PAPER_EDGE, true).ok()
}

/// Parse an entire Krita `.bundle` (ZIP archive containing `brushes/`, `patterns/`, `paintoppresets/`).
pub fn parse_krita_bundle(data: &[u8], pack_name: &str) -> Result<Vec<ImportedBrush>> {
    let entries = read_zip_entries(data)?;
    let mut tip_library: BTreeMap<String, Vec<BrushTipMask>> = BTreeMap::new();
    let mut paper_library: BTreeMap<String, BrushTipMask> = BTreeMap::new();

    for (name, bytes) in &entries {
        let lower = name.to_ascii_lowercase();
        let base = basename_lower(name);
        if lower.starts_with("brushes/") {
            if lower.ends_with(".png") {
                if let Ok(tip) = decode_image_mask(bytes, MAX_TIP_EDGE, false) {
                    tip_library.insert(base, vec![tip]);
                }
            } else if lower.ends_with(".gbr") {
                if let Ok(tip) = parse_gbr(bytes) {
                    tip_library.insert(base, vec![tip]);
                }
            } else if lower.ends_with(".gih") {
                if let Ok(tips) = parse_gih(bytes) {
                    tip_library.insert(base, tips);
                }
            }
        } else if lower.starts_with("patterns/") && lower.ends_with(".png") {
            if let Ok(pat) = decode_image_mask(bytes, MAX_PAPER_EDGE, true) {
                paper_library.insert(base, pat);
            }
        }
    }

    let mut out = Vec::new();
    for (name, bytes) in &entries {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".kpp") {
            let base = name.rsplit('/').next().unwrap_or(name);
            if let Ok(brush) =
                parse_krita_kpp(bytes, pack_name, base, &tip_library, &paper_library)
            {
                out.push(brush);
            }
        }
    }

    // If the bundle only contained raw brush tips (no .kpp presets), expose each tip directly.
    if out.is_empty() {
        for (base, tips) in tip_library {
            out.push(make_tip_brush(
                pack_name,
                &base,
                "krita",
                tips,
                paper_library.values().next().cloned(),
            ));
        }
    }
    Ok(out)
}

/// Decode Apple PackBits RLE (used by Photoshop `.abr` compressed brush samples).
fn decode_packbits(src: &[u8], expected_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(expected_len);
    let mut i = 0usize;
    while i < src.len() && out.len() < expected_len {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let count = (n as usize) + 1;
            let end = (i + count).min(src.len());
            out.extend_from_slice(&src[i..end]);
            i = end;
        } else if n != -128 {
            let count = ((-n) as usize) + 1;
            if i < src.len() {
                let val = src[i];
                i += 1;
                out.resize((out.len() + count).min(expected_len), val);
            }
        }
    }
    out.resize(expected_len, 0);
    out
}

/// Parse Photoshop `.abr` brush packs (supports modern v6/v10 `8BIM` `samp` blocks).
pub fn parse_photoshop_abr(data: &[u8], pack_name: &str) -> Result<Vec<ImportedBrush>> {
    if data.len() < 4 {
        bail!("abr file too short");
    }
    let version = u16::from_be_bytes([data[0], data[1]]);
    let subversion = u16::from_be_bytes([data[2], data[3]]);
    if !matches!(version, 6 | 7 | 8 | 9 | 10) {
        bail!("unsupported Photoshop .abr version {version}.{subversion} (expected modern v6–v10)");
    }
    let mut pos = 4usize;
    let mut out = Vec::new();
    let mut idx = 0usize;
    while pos + 12 <= data.len() {
        if &data[pos..pos + 4] != b"8BIM" {
            pos += 1;
            continue;
        }
        let tag = &data[pos + 4..pos + 8];
        let section_len = u32::from_be_bytes([
            data[pos + 8],
            data[pos + 9],
            data[pos + 10],
            data[pos + 11],
        ]) as usize;
        let sec_start = pos + 12;
        let sec_end = (sec_start + section_len).min(data.len());
        pos = sec_end + (section_len % 2);
        if tag != b"samp" {
            continue;
        }
        let mut s = sec_start;
        while s + 4 <= sec_end {
            let sample_len =
                u32::from_be_bytes([data[s], data[s + 1], data[s + 2], data[s + 3]]) as usize;
            s += 4;
            if sample_len == 0 || s + sample_len > sec_end {
                break;
            }
            let sample = &data[s..s + sample_len];
            // Pad to 4-byte boundary inside samp block
            let padded = (sample_len + 3) & !3;
            s += padded;

            let header_skip = if subversion == 1 { 47 } else { 301 };
            if sample.len() <= header_skip + 19 {
                continue;
            }
            let b = &sample[header_skip..];
            let top = i32::from_be_bytes([b[0], b[1], b[2], b[3]]);
            let left = i32::from_be_bytes([b[4], b[5], b[6], b[7]]);
            let bottom = i32::from_be_bytes([b[8], b[9], b[10], b[11]]);
            let right = i32::from_be_bytes([b[12], b[13], b[14], b[15]]);
            let depth = u16::from_be_bytes([b[16], b[17]]);
            let compression = b[18];
            let w = (right - left).max(0) as usize;
            let h = (bottom - top).max(0) as usize;
            if w == 0 || h == 0 || w > 4096 || h > 4096 || depth != 8 {
                continue;
            }
            let payload = &b[19..];
            let pixels = if compression == 0 {
                if payload.len() < w * h {
                    continue;
                }
                payload[..w * h].to_vec()
            } else if compression == 1 {
                if payload.len() < h * 2 {
                    continue;
                }
                let mut row_pos = h * 2;
                let mut flat = Vec::with_capacity(w * h);
                for r in 0..h {
                    let rlen = u16::from_be_bytes([payload[r * 2], payload[r * 2 + 1]]) as usize;
                    if row_pos + rlen > payload.len() {
                        break;
                    }
                    flat.extend_from_slice(&decode_packbits(&payload[row_pos..row_pos + rlen], w));
                    row_pos += rlen;
                }
                if flat.len() != w * h {
                    continue;
                }
                flat
            } else {
                continue;
            };
            let tip = downsample_tip(
                BrushTipMask {
                    width: w as u32,
                    height: h as u32,
                    alpha: pixels,
                },
                MAX_TIP_EDGE,
            );
            idx += 1;
            out.push(make_tip_brush(
                pack_name,
                &format!("PS Brush {idx:02}"),
                "photoshop",
                vec![tip],
                None,
            ));
        }
    }
    if out.is_empty() {
        bail!("no readable brush tips found in Photoshop .abr file");
    }
    Ok(out)
}
