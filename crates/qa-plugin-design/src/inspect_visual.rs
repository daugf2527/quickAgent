//! One-stop native Rust visual QA & coordinate-probing tool (`design__inspect_visual`).
//!
//! Replaces ad-hoc `python` / `PIL` / `numpy` scripts that models otherwise write
//! repeatedly to stitch side-by-side `[ref | before | current]` zoomed crops,
//! compute `ImageChops.difference().getbbox()` & guard-region assertions, sample
//! luminance profiles, or print coordinate-labeled ASCII tone maps.

use crate::{
    DesignVisualScope, read_doc, relative_or_display, resolve_design_path,
    review::storage::load_checkpoint_document,
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use codex_workspace_mcp::plugin_host::{
    Workspace,
    file_edit::{display_path, workspace_path},
    visual_artifacts,
};
use image::{
    DynamicImage, GrayImage, ImageFormat, Luma, Rgba, RgbaImage,
    imageops::{self, FilterType},
};
use rust_design::{DesignDocument, render_document_pixmap};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, io::Cursor};

const MAX_PANEL_DIM: u32 = 2400;
const ASCII_RAMP: &[u8; 10] = b" .:-=+*#%@";

fn premul_pixmap_to_rgba(w: u32, h: u32, data: &[u8]) -> RgbaImage {
    let mut img = RgbaImage::new(w, h);
    for (dst, src) in img
        .as_flat_samples_mut()
        .samples
        .chunks_exact_mut(4)
        .zip(data.chunks_exact(4))
    {
        let a = src[3];
        if a == 0 {
            dst.copy_from_slice(&[255, 255, 255, 255]);
        } else if a == 255 {
            dst.copy_from_slice(src);
        } else {
            let af = a as f32 / 255.0;
            // Composite over white paper so transparent artboard pixels compare cleanly.
            let r = (src[0] as f32 + 255.0 * (1.0 - af)).clamp(0.0, 255.0).round() as u8;
            let g = (src[1] as f32 + 255.0 * (1.0 - af)).clamp(0.0, 255.0).round() as u8;
            let b = (src[2] as f32 + 255.0 * (1.0 - af)).clamp(0.0, 255.0).round() as u8;
            dst.copy_from_slice(&[r, g, b, 255]);
        }
    }
    img
}

fn render_doc_rgba(doc: &DesignDocument) -> Result<RgbaImage> {
    let pm = render_document_pixmap(doc, 1.0)?;
    Ok(premul_pixmap_to_rgba(pm.width(), pm.height(), pm.data()))
}

fn is_checkpoint_id(raw: &str) -> bool {
    let s = raw.trim();
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn load_image_or_design(
    workspace: &Workspace,
    rel_doc_path: &str,
    raw: &str,
    target_size: (u32, u32),
) -> Result<RgbaImage> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "empty image/checkpoint source");
    if is_checkpoint_id(trimmed) {
        let doc = load_checkpoint_document(workspace, rel_doc_path, trimmed)?;
        return render_doc_rgba(&doc);
    }
    let resolved = workspace_path(workspace.root(), trimmed)?;
    ensure!(
        resolved.is_file(),
        "image/design source does not exist: {}",
        display_path(&resolved)
    );
    let ext = resolved
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "qdesign" || ext == "svg" {
        let doc = read_doc(&resolved)?;
        return render_doc_rgba(&doc);
    }
    let img = image::open(&resolved)
        .with_context(|| format!("failed to open image `{}`", display_path(&resolved)))?
        .to_rgba8();
    if img.dimensions() == target_size {
        Ok(img)
    } else {
        Ok(imageops::resize(
            &img,
            target_size.0,
            target_size.1,
            FilterType::Lanczos3,
        ))
    }
}

fn load_reference_aligned(
    workspace: &Workspace,
    spec: &Value,
    target_size: (u32, u32),
) -> Result<RgbaImage> {
    let (raw_path, fit, explicit_resize, explicit_crop) = match spec {
        Value::String(s) => (s.as_str(), "cover_top", None, None),
        Value::Object(map) => {
            let p = map
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("reference.path is required"))?;
            let fit = map
                .get("fit")
                .and_then(Value::as_str)
                .unwrap_or("cover_top");
            let resize = map.get("resize").and_then(parse_u32_pair);
            let crop = map.get("crop").and_then(parse_u32_quad);
            (p, fit, resize, crop)
        }
        _ => bail!("`reference` must be a path string or alignment object"),
    };
    let resolved = workspace_path(workspace.root(), raw_path)?;
    ensure!(
        resolved.is_file(),
        "reference image does not exist: {}",
        display_path(&resolved)
    );
    let src = image::open(&resolved)
        .with_context(|| format!("failed to open reference `{}`", display_path(&resolved)))?
        .to_rgba8();
    let (tw, th) = target_size;

    if let Some((rw, rh)) = explicit_resize {
        let resized = imageops::resize(&src, rw.max(1), rh.max(1), FilterType::Lanczos3);
        let cropped = if let Some([x1, y1, x2, y2]) = explicit_crop {
            let x1 = x1.min(resized.width().saturating_sub(1));
            let y1 = y1.min(resized.height().saturating_sub(1));
            let w = x2.saturating_sub(x1).max(1).min(resized.width() - x1);
            let h = y2.saturating_sub(y1).max(1).min(resized.height() - y1);
            imageops::crop_imm(&resized, x1, y1, w, h).to_image()
        } else {
            resized
        };
        return Ok(if cropped.dimensions() == (tw, th) {
            cropped
        } else {
            imageops::resize(&cropped, tw, th, FilterType::Lanczos3)
        });
    }

    let (sw, sh) = src.dimensions();
    if sw == tw && sh == th {
        return Ok(src);
    }
    match fit.trim().to_ascii_lowercase().as_str() {
        "stretch" => Ok(imageops::resize(&src, tw, th, FilterType::Lanczos3)),
        "contain" => {
            let scale = (tw as f32 / sw as f32).min(th as f32 / sh as f32);
            let nw = ((sw as f32 * scale).round() as u32).clamp(1, tw);
            let nh = ((sh as f32 * scale).round() as u32).clamp(1, th);
            let resized = imageops::resize(&src, nw, nh, FilterType::Lanczos3);
            let mut canvas = RgbaImage::from_pixel(tw, th, Rgba([255, 255, 255, 255]));
            imageops::overlay(&mut canvas, &resized, ((tw - nw) / 2) as i64, ((th - nh) / 2) as i64);
            Ok(canvas)
        }
        "cover_center" => {
            let scale = (tw as f32 / sw as f32).max(th as f32 / sh as f32);
            let nw = ((sw as f32 * scale).round() as u32).max(tw);
            let nh = ((sh as f32 * scale).round() as u32).max(th);
            let resized = imageops::resize(&src, nw, nh, FilterType::Lanczos3);
            let ox = (nw - tw) / 2;
            let oy = (nh - th) / 2;
            Ok(imageops::crop_imm(&resized, ox, oy, tw, th).to_image())
        }
        _ => {
            // Default `cover_top`: scale proportionally to cover target, align top-center
            // (matches portrait photo cropping where head/eyes sit near top).
            let scale = (tw as f32 / sw as f32).max(th as f32 / sh as f32);
            let nw = ((sw as f32 * scale).round() as u32).max(tw);
            let nh = ((sh as f32 * scale).round() as u32).max(th);
            let resized = imageops::resize(&src, nw, nh, FilterType::Lanczos3);
            let ox = (nw - tw) / 2;
            Ok(imageops::crop_imm(&resized, ox, 0, tw, th).to_image())
        }
    }
}

fn parse_u32_pair(v: &Value) -> Option<(u32, u32)> {
    let arr = v.as_array()?;
    if arr.len() != 2 {
        return None;
    }
    Some((arr[0].as_f64()?.round().max(1.0) as u32, arr[1].as_f64()?.round().max(1.0) as u32))
}

fn parse_u32_quad(v: &Value) -> Option<[u32; 4]> {
    let arr = v.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    Some([
        arr[0].as_f64()?.round().max(0.0) as u32,
        arr[1].as_f64()?.round().max(0.0) as u32,
        arr[2].as_f64()?.round().max(0.0) as u32,
        arr[3].as_f64()?.round().max(0.0) as u32,
    ])
}

/// Parses either PIL-style `box: [x1, y1, x2, y2]` or `rect: [x, y, w, h]`, clamped to canvas bounds.
fn parse_crop_box(obj: &Value, canvas_w: u32, canvas_h: u32) -> [u32; 4] {
    if let Some([x1, y1, x2, y2]) = obj.get("box").and_then(parse_u32_quad) {
        let x1 = x1.min(canvas_w.saturating_sub(1));
        let y1 = y1.min(canvas_h.saturating_sub(1));
        let x2 = x2.clamp(x1 + 1, canvas_w);
        let y2 = y2.clamp(y1 + 1, canvas_h);
        return [x1, y1, x2, y2];
    }
    if let Some([x, y, w, h]) = obj.get("rect").and_then(parse_u32_quad) {
        let x1 = x.min(canvas_w.saturating_sub(1));
        let y1 = y.min(canvas_h.saturating_sub(1));
        let x2 = (x1 + w.max(1)).min(canvas_w);
        let y2 = (y1 + h.max(1)).min(canvas_h);
        return [x1, y1, x2, y2];
    }
    [0, 0, canvas_w, canvas_h]
}

fn canonical_source_key(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ref" | "reference" | "orig" => "reference".into(),
        "before" | "prev" | "old" => "before".into(),
        "current" | "cur" | "now" | "after" | "" => "current".into(),
        other => other.to_owned(),
    }
}

fn to_luma_u8(img: &RgbaImage, blur_sigma: f32) -> GrayImage {
    let mut gray = GrayImage::new(img.width(), img.height());
    for (dst, px) in gray.pixels_mut().zip(img.pixels()) {
        let l = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32)
            .clamp(0.0, 255.0)
            .round() as u8;
        *dst = Luma([l]);
    }
    if blur_sigma > 0.05 {
        imageops::blur(&gray, blur_sigma.clamp(0.1, 12.0))
    } else {
        gray
    }
}

fn compute_diff_stats(before: &RgbaImage, current: &RgbaImage, region: [u32; 4], threshold: u8) -> Value {
    let [x1, y1, x2, y2] = region;
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut changed_pixels = 0u64;
    let mut max_diff = 0u8;
    let mut sum_diff = 0u64;
    let mut total_pixels = 0u64;

    for y in y1..y2 {
        for x in x1..x2 {
            let a = before.get_pixel(x, y);
            let b = current.get_pixel(x, y);
            let d = a[0]
                .abs_diff(b[0])
                .max(a[1].abs_diff(b[1]))
                .max(a[2].abs_diff(b[2]));
            total_pixels += 1;
            sum_diff += d as u64;
            if d > max_diff {
                max_diff = d;
            }
            if d > threshold {
                changed_pixels += 1;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }

    let mean_diff = if total_pixels > 0 {
        ((sum_diff as f64 / total_pixels as f64) * 100.0).round() / 100.0
    } else {
        0.0
    };
    let (bbox, rect) = if changed_pixels > 0 {
        (
            json!([min_x, min_y, max_x + 1, max_y + 1]),
            json!([min_x, min_y, max_x + 1 - min_x, max_y + 1 - min_y]),
        )
    } else {
        (Value::Null, Value::Null)
    };
    json!({
        "clean": changed_pixels == 0,
        "changed_pixels": changed_pixels,
        "max_diff": max_diff,
        "mean_diff": mean_diff,
        "changed_bbox": bbox,
        "changed_rect": rect,
    })
}

fn build_ascii_map(img: &RgbaImage, box_coords: [u32; 4], cols: u32, rows: u32, blur: f32) -> Value {
    let [x1, y1, x2, y2] = box_coords;
    let cw = (x2 - x1).max(1);
    let ch = (y2 - y1).max(1);
    let cols = cols.clamp(16, 120);
    let rows = rows.clamp(10, 96);
    let cropped = imageops::crop_imm(img, x1, y1, cw, ch).to_image();
    let gray = to_luma_u8(&cropped, blur);
    let small = imageops::resize(&gray, cols, rows, FilterType::Triangle);

    let mut lines = Vec::with_capacity(rows as usize + 1);
    // Build X coordinate header every ~10 columns
    let mut header = String::from("      ");
    let mut c = 0u32;
    while c < cols {
        let canvas_x = x1 + ((c as f32 + 0.5) / cols as f32 * cw as f32).round() as u32;
        let tick = format!("{canvas_x:<10}");
        let remain = (cols - c) as usize;
        header.push_str(&tick[..tick.len().min(remain)]);
        c += 10;
    }
    lines.push(header);

    for r in 0..rows {
        let canvas_y = y1 + ((r as f32 + 0.5) / rows as f32 * ch as f32).round() as u32;
        let mut row_str = format!("{canvas_y:>4}  ");
        for col in 0..cols {
            let v = small.get_pixel(col, r)[0] as i32;
            let idx = ((225 - v) / 18).clamp(0, 9) as usize;
            row_str.push(ASCII_RAMP[idx] as char);
        }
        lines.push(row_str);
    }

    json!({
        "box": [x1, y1, x2, y2],
        "cols": cols,
        "rows": rows,
        "legend": "light->dark: ' .:-=+*#%@'",
        "map": lines.join("\n"),
    })
}

fn stitch_panel(
    images: &[&RgbaImage],
    box_coords: [u32; 4],
    scale: f32,
    gap: u32,
) -> RgbaImage {
    let [x1, y1, x2, y2] = box_coords;
    let cw = (x2 - x1).max(1);
    let ch = (y2 - y1).max(1);
    let mut pw = ((cw as f32 * scale).round() as u32).max(16);
    let mut ph = ((ch as f32 * scale).round() as u32).max(16);
    let n = images.len().max(1) as u32;
    let total_gap = gap.saturating_mul(n.saturating_sub(1));
    let max_total_w = MAX_PANEL_DIM;
    if pw.saturating_mul(n).saturating_add(total_gap) > max_total_w || ph > MAX_PANEL_DIM {
        let shrink_w = (max_total_w.saturating_sub(total_gap) as f32) / (pw.saturating_mul(n) as f32);
        let shrink_h = MAX_PANEL_DIM as f32 / ph as f32;
        let s = shrink_w.min(shrink_h).min(1.0);
        pw = ((pw as f32 * s).round() as u32).max(16);
        ph = ((ph as f32 * s).round() as u32).max(16);
    }
    let out_w = pw * n + total_gap;
    let mut out = RgbaImage::from_pixel(out_w, ph, Rgba([206, 203, 198, 255]));
    for (i, img) in images.iter().enumerate() {
        let crop = imageops::crop_imm(*img, x1, y1, cw, ch).to_image();
        let resized = if crop.dimensions() == (pw, ph) {
            crop
        } else {
            imageops::resize(&crop, pw, ph, FilterType::Lanczos3)
        };
        let ox = (i as u32) * (pw + gap);
        imageops::overlay(&mut out, &resized, ox as i64, 0);
    }
    out
}

pub(crate) fn handle_inspect_visual(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let rel_doc = relative_or_display(workspace, &path);
    let doc = read_doc(&path)?;
    let current = render_doc_rgba(&doc)?;
    let (cw, ch) = current.dimensions();

    let mut sources: HashMap<String, RgbaImage> = HashMap::new();
    sources.insert("current".into(), current);

    if let Some(before_raw) = args["before"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let before_img = load_image_or_design(workspace, &rel_doc, before_raw, (cw, ch))?;
        sources.insert("before".into(), before_img);
    }
    if let Some(ref_val) = args.get("reference").filter(|v| !v.is_null()) {
        let ref_img = load_reference_aligned(workspace, ref_val, (cw, ch))?;
        sources.insert("reference".into(), ref_img);
    }
    if let Some(extra_map) = args.get("extra_images").and_then(Value::as_object) {
        for (key, val) in extra_map {
            if let Some(p) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                let k = canonical_source_key(key);
                let img = load_image_or_design(workspace, &rel_doc, p, (cw, ch))?;
                sources.insert(k, img);
            }
        }
    }

    let mut default_order: Vec<String> = Vec::new();
    if sources.contains_key("reference") {
        default_order.push("reference".into());
    }
    if sources.contains_key("before") {
        default_order.push("before".into());
    }
    default_order.push("current".into());

    // 1. Side-by-side cropped/zoomed comparison panels + automatic artifact registration
    let mut panel_outputs = Vec::new();
    let mut registered_ids = Vec::new();
    if let Some(panels_arr) = args["panels"].as_array() {
        for (idx, p) in panels_arr.iter().enumerate() {
            let label = p["label"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("panel_{}", idx + 1));
            let order: Vec<String> = if let Some(arr) = p["sources"].as_array() {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(canonical_source_key)
                    .collect()
            } else {
                default_order.clone()
            };
            ensure!(!order.is_empty(), "panel `{label}` has no sources");
            let mut imgs = Vec::with_capacity(order.len());
            for key in &order {
                let img = sources
                    .get(key)
                    .ok_or_else(|| anyhow!("panel `{label}` references unloaded source `{key}`"))?;
                imgs.push(img);
            }
            let box_coords = parse_crop_box(p, cw, ch);
            let scale = p["scale"]
                .as_f64()
                .or_else(|| p["ratio"].as_f64())
                .unwrap_or(1.0)
                .clamp(0.1, 4.0) as f32;
            let gap = p["gap"].as_u64().unwrap_or(10).min(48) as u32;
            let composed = stitch_panel(&imgs, box_coords, scale, gap);

            let mut png_bytes = Vec::new();
            DynamicImage::ImageRgba8(composed.clone())
                .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
                .context("encode inspect_visual panel PNG")?;

            let mut entry = json!({
                "label": label,
                "sources": order,
                "box": box_coords,
                "width": composed.width(),
                "height": composed.height(),
                "bytes": png_bytes.len(),
            });

            if let Some(save_raw) = p["save_path"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                let save_target = workspace_path(workspace.root(), save_raw)?;
                if let Some(parent) = save_target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&save_target, &png_bytes)?;
                entry["saved_path"] = json!(relative_or_display(workspace, &save_target));
            }
            if let Some(scope) = visual_scope
                && !scope.visual.task_id().is_empty()
            {
                let meta = json!({
                    "source": "design__inspect_visual.panel",
                    "path": rel_doc,
                    "label": entry["label"],
                    "sources": entry["sources"],
                    "box": box_coords,
                });
                let saved = visual_artifacts::save(&scope.state_root, &scope.visual, meta, &png_bytes)?;
                if let Some(aid) = saved["artifact_id"].as_str() {
                    registered_ids.push(aid.to_owned());
                }
                entry["artifact_id"] = saved["artifact_id"].clone();
            }
            panel_outputs.push(entry);
        }
    }

    // 2. Pixel diff bbox & guard-box cleanliness checks
    let diff_out = if let Some(before_img) = sources.get("before") {
        let diff_val = args.get("diff");
        let disabled = diff_val == Some(&Value::Bool(false));
        if disabled {
            Value::Null
        } else {
            let threshold = diff_val
                .and_then(|v| v.get("threshold"))
                .and_then(Value::as_u64)
                .unwrap_or(4)
                .min(255) as u8;
            let mut overall = compute_diff_stats(before_img, &sources["current"], [0, 0, cw, ch], threshold);
            if let Some(guards) = diff_val.and_then(|v| v.get("guard_boxes")).and_then(Value::as_array) {
                let mut guard_results = Vec::new();
                for (gi, g) in guards.iter().enumerate() {
                    let gname = g["name"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("guard_{}", gi + 1));
                    let gbox = parse_crop_box(g, cw, ch);
                    let mut stats = compute_diff_stats(before_img, &sources["current"], gbox, threshold);
                    if let Some(obj) = stats.as_object_mut() {
                        obj.insert("name".into(), json!(gname));
                        obj.insert("box".into(), json!(gbox));
                    }
                    guard_results.push(stats);
                }
                overall["guards"] = Value::Array(guard_results);
            }
            overall
        }
    } else {
        Value::Null
    };

    // 3. Multi-row / multi-column luminance profiles (replaces NumPy `a[y, x1:x2:step]`)
    let mut profile_outputs = Vec::new();
    if let Some(prof_arr) = args["profiles"].as_array() {
        for prof in prof_arr {
            let src_key = canonical_source_key(prof["source"].as_str().unwrap_or("current"));
            let img = sources
                .get(&src_key)
                .ok_or_else(|| anyhow!("profile references unloaded source `{src_key}`"))?;
            let blur = prof["blur"].as_f64().unwrap_or(0.0) as f32;
            let gray = to_luma_u8(img, blur);
            let axis = prof["axis"]
                .as_str()
                .unwrap_or("row")
                .trim()
                .to_ascii_lowercase();
            let step = prof["step"].as_u64().unwrap_or(8).clamp(1, 256) as u32;
            let at_coords: Vec<u32> = prof["at"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_f64)
                        .map(|v| v.round().max(0.0) as u32)
                        .collect()
                })
                .unwrap_or_default();
            let (r_start, r_end) = prof
                .get("range")
                .and_then(parse_u32_pair)
                .unwrap_or(if axis == "col" { (0, ch) } else { (0, cw) });
            let mut lines = Map::new();
            let mut sample_coords = Vec::new();
            if axis == "col" {
                let y0 = r_start.min(ch.saturating_sub(1));
                let y1 = r_end.clamp(y0 + 1, ch);
                let mut y = y0;
                while y < y1 {
                    sample_coords.push(y);
                    y += step;
                }
                for x in at_coords {
                    if x >= cw {
                        continue;
                    }
                    let vals: Vec<u8> = sample_coords.iter().map(|&yy| gray.get_pixel(x, yy)[0]).collect();
                    lines.insert(x.to_string(), json!(vals));
                }
            } else {
                let x0 = r_start.min(cw.saturating_sub(1));
                let x1 = r_end.clamp(x0 + 1, cw);
                let mut x = x0;
                while x < x1 {
                    sample_coords.push(x);
                    x += step;
                }
                for y in at_coords {
                    if y >= ch {
                        continue;
                    }
                    let vals: Vec<u8> = sample_coords.iter().map(|&xx| gray.get_pixel(xx, y)[0]).collect();
                    lines.insert(y.to_string(), json!(vals));
                }
            }
            profile_outputs.push(json!({
                "source": src_key,
                "axis": if axis == "col" { "col" } else { "row" },
                "blur": blur,
                "step": step,
                "coords": sample_coords,
                "samples": lines,
            }));
        }
    }

    // 4. Coordinate-labeled ASCII tone map(s)
    let mut ascii_outputs = Vec::new();
    if let Some(am) = args.get("ascii_map").filter(|v| !v.is_null()) {
        let specs: Vec<&Value> = if let Some(arr) = am.as_array() {
            arr.iter().collect()
        } else {
            vec![am]
        };
        for spec in specs {
            let src_key = canonical_source_key(spec["source"].as_str().unwrap_or("current"));
            let img = sources
                .get(&src_key)
                .ok_or_else(|| anyhow!("ascii_map references unloaded source `{src_key}`"))?;
            let box_coords = parse_crop_box(spec, cw, ch);
            let cols = spec["cols"].as_u64().unwrap_or(72) as u32;
            let rows = spec["rows"].as_u64().unwrap_or(44) as u32;
            let blur = spec["blur"].as_f64().unwrap_or(0.0) as f32;
            let mut m = build_ascii_map(img, box_coords, cols, rows, blur);
            m["source"] = json!(src_key);
            ascii_outputs.push(m);
        }
    }

    let mut out = json!({
        "ok": true,
        "path": rel_doc,
        "artboard_size": [cw, ch],
        "loaded_sources": sources.keys().cloned().collect::<Vec<_>>(),
    });
    if !panel_outputs.is_empty() {
        out["panels"] = Value::Array(panel_outputs);
    }
    if !registered_ids.is_empty() {
        out["artifact_ids"] = json!(registered_ids);
    }
    if !diff_out.is_null() {
        out["diff"] = diff_out;
    }
    if !profile_outputs.is_empty() {
        out["profiles"] = Value::Array(profile_outputs);
    }
    if !ascii_outputs.is_empty() {
        out["ascii_maps"] = Value::Array(ascii_outputs);
    }
    Ok(out)
}

pub(crate) fn definition() -> Value {
    json!({
        "name": "design__inspect_visual",
        "description": "一站式原生视觉质检与坐标探测工具（彻底替代手写 python/PIL/numpy 脚本）：直接内存渲染 .qdesign 与可选 checkpoint/PNG `before` 及等比对齐参考图 `reference`，一次调用完成：(1) 生成多组局部裁切放大并排对比图 `panels` 并自动注册 `artifact_ids` 供 `vision.analyze_images` 直接查看；(2) 计算像素差分 `diff` 包围盒与多个命名保护区 `guard_boxes` 防越界断言；(3) 多行/多列灰度剖面 `profiles`（0..255）；(4) 带画布坐标刻度的 ASCII 灰度地图 `ascii_map`。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "当前 .qdesign / .svg 路径" },
                "before": { "type": "string", "description": "可选 64 位 hex `checkpoint_id` 或工作区 PNG/.qdesign 路径（用于前后对比与像素差分）" },
                "reference": {
                    "description": "可选参考图路径字符串，或对齐对象 `{ path, fit: 'cover_top'|'cover_center'|'contain'|'stretch', resize?: [w,h], crop?: [x1,y1,x2,y2] }`"
                },
                "extra_images": {
                    "type": "object",
                    "description": "可选额外命名图片映射（如 `{ guide: 'artwork/guide.png' }`），可在 `panels`/`profiles` 中引用"
                },
                "panels": {
                    "type": "array",
                    "description": "要拼接并自动注册为 `artifact_ids` 的局部并排对比图列表",
                    "items": {
                        "type": "object",
                        "properties": {
                            "label": { "type": "string" },
                            "sources": { "type": "array", "items": { "type": "string" }, "description": "按顺序排列的源名，如 ['reference','before','current']" },
                            "box": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4, "description": "PIL 风格 [x1, y1, x2, y2]" },
                            "rect": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4, "description": "[x, y, width, height]" },
                            "scale": { "type": "number", "description": "缩放倍率（别名 ratio），如 1.5" },
                            "ratio": { "type": "number" },
                            "gap": { "type": "integer", "description": "拼图分隔条宽度 px（默认 10）" },
                            "save_path": { "type": "string", "description": "可选：同时把拼图落盘到该路径" }
                        }
                    }
                },
                "diff": {
                    "description": "像素差分配置（传入 `before` 时默认开启，设 false 关闭）：`{ threshold?: 4, guard_boxes?: [{ name, box: [x1,y1,x2,y2] }] }`"
                },
                "profiles": {
                    "type": "array",
                    "description": "多行/多列灰度剖面扫描（0..255）",
                    "items": {
                        "type": "object",
                        "properties": {
                            "source": { "type": "string", "default": "current" },
                            "axis": { "type": "string", "enum": ["row", "col"], "default": "row" },
                            "blur": { "type": "number", "default": 0.0 },
                            "at": { "type": "array", "items": { "type": "number" }, "description": "要扫描的行 Y（或列 X）坐标列表" },
                            "range": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "沿扫描轴的 [start, end]" },
                            "step": { "type": "integer", "default": 8 }
                        },
                        "required": ["at"]
                    }
                },
                "ascii_map": {
                    "description": "单个对象或数组 `{ source?: 'current', box?: [x1,y1,x2,y2], cols?: 72, rows?: 44, blur?: 0 }`，输出带坐标轴的 ASCII 明暗地图"
                }
            },
            "required": ["path"]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch_with_scope;
    use tempfile::tempdir;

    #[test]
    fn inspect_visual_stitches_panels_verifies_guards_and_samples_profiles_and_ascii() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let qpath = "portrait.qdesign";

        // 1. Create document & checkpoint before painting
        dispatch_with_scope(
            &ws,
            "design__create_document",
            &json!({ "path": qpath, "width": 200, "height": 200, "background": "#FFFFFF" }),
            None,
        )
        .unwrap();
        let cp = dispatch_with_scope(
            &ws,
            "design__create_checkpoint",
            &json!({ "path": qpath }),
            None,
        )
        .unwrap();
        let cp_id = cp["checkpoint_id"].as_str().unwrap().to_owned();

        // Save a dummy reference image with taller aspect ratio to exercise cover_top + resize/crop
        let ref_img = RgbaImage::from_pixel(100, 140, Rgba([180, 175, 170, 255]));
        ref_img.save(dir.path().join("ref.png")).unwrap();

        // 2. Paint a dark charcoal hatch block in [20..80, 30..90], leaving [120..180, 120..180] untouched
        dispatch_with_scope(
            &ws,
            "design__hatch_block",
            &json!({
                "path": qpath,
                "layer_name": "shade",
                "region": { "type": "rect", "x": 20, "y": 30, "width": 60, "height": 60 },
                "color": "#202020",
                "count": 16,
                "stroke_width": 6.0,
                "opacity": 0.45
            }),
            None,
        )
        .unwrap();

        // 3. Call design__inspect_visual in ONE shot: panels + checkpoint diff + guards + profiles + ascii_map
        let out = dispatch_with_scope(
            &ws,
            "design__inspect_visual",
            &json!({
                "path": qpath,
                "before": cp_id,
                "reference": { "path": "ref.png", "fit": "cover_top" },
                "panels": [
                    {
                        "label": "detail",
                        "sources": ["reference", "before", "current"],
                        "box": [10, 20, 100, 110],
                        "scale": 1.5,
                        "save_path": "out_detail.png"
                    }
                ],
                "diff": {
                    "threshold": 4,
                    "guard_boxes": [
                        { "name": "untouched_highlight", "box": [120, 120, 190, 190] },
                        { "name": "painted_zone", "box": [20, 30, 80, 90] }
                    ]
                },
                "profiles": [
                    { "source": "current", "axis": "row", "blur": 1.0, "at": [60], "range": [10, 100], "step": 10 }
                ],
                "ascii_map": { "source": "current", "box": [10, 20, 100, 110], "cols": 24, "rows": 14 }
            }),
            None,
        )
        .unwrap();

        assert_eq!(out["ok"], true);
        assert!(dir.path().join("out_detail.png").is_file());
        assert_eq!(out["panels"][0]["sources"], json!(["reference", "before", "current"]));
        assert!(out["diff"]["changed_pixels"].as_u64().unwrap() > 100);
        let guards = out["diff"]["guards"].as_array().unwrap();
        assert_eq!(guards[0]["name"], "untouched_highlight");
        assert_eq!(guards[0]["clean"], true);
        assert_eq!(guards[1]["name"], "painted_zone");
        assert_eq!(guards[1]["clean"], false);
        let row60 = out["profiles"][0]["samples"]["60"].as_array().unwrap();
        assert!(row60.iter().any(|v| v.as_u64().unwrap() < 200));
        let ascii = out["ascii_maps"][0]["map"].as_str().unwrap();
        assert_eq!(ascii.lines().count(), 15);
        assert!(ascii.chars().any(|c| matches!(c, '+' | '*' | '#' | '%' | '@')));
    }
}
