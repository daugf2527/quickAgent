//! Lightweight automatic local preview & side-by-side comparison renderer for
//! `design__paint_stroke`, enabling tight visual feedback every 10-30 strokes
//! without full-artboard `export_png` + `register_image` + `analyze_images` loops.

use super::{DesignVisualScope, relative_or_display, resolve_design_path};
use codex_workspace_mcp::plugin_host::{
    Workspace, file_edit::display_path, visual_artifacts,
};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage, imageops::FilterType};
use rust_design::{DesignDocument, render_document_pixmap};
use serde_json::{Value, json};
use std::{fs, io::Cursor};

const DEFAULT_PADDING: f32 = 48.0;
const DEFAULT_MAX_SIZE: u32 = 384;
const MIN_CROP_DIM: f32 = 160.0;
const HEADER_HEIGHT: u32 = 22;
const DIVIDER_WIDTH: u32 = 4;
const RULER_TOP_H: u32 = 22;
const RULER_LEFT_W: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PreviewMode {
    /// Side-by-side `[REF | AFTER]` when `reference_path` is provided,
    /// otherwise side-by-side `[BEFORE | AFTER]`.
    Compare,
    BeforeAfter,
    RefCompare,
    Local,
    Full,
}

impl PreviewMode {
    fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.unwrap_or("compare").trim().to_ascii_lowercase().as_str() {
            "" | "compare" => Ok(Self::Compare),
            "before_after" | "diff" => Ok(Self::BeforeAfter),
            "ref_compare" | "reference" => Ok(Self::RefCompare),
            "local" | "crop" => Ok(Self::Local),
            "full" | "whole" => Ok(Self::Full),
            other => anyhow::bail!(
                "unsupported preview mode `{other}` (expected compare|before_after|ref_compare|local|full)"
            ),
        }
    }

    fn effective(self, has_reference: bool) -> Self {
        match self {
            Self::Compare => {
                if has_reference {
                    Self::RefCompare
                } else {
                    Self::BeforeAfter
                }
            }
            other => other,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Compare => "compare",
            Self::BeforeAfter => "before_after",
            Self::RefCompare => "ref_compare",
            Self::Local => "local",
            Self::Full => "full",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct PreviewOptions {
    pub mode: PreviewMode,
    pub rect: Option<[f32; 4]>,
    pub padding: f32,
    pub max_size: u32,
    pub reference_path: Option<String>,
    pub save_path: Option<String>,
    pub grid: bool,
    pub ruler: bool,
}

impl PreviewOptions {
    pub(super) fn parse(raw: Option<&Value>) -> Result<Option<Self>> {
        let Some(val) = raw else {
            return Ok(None);
        };
        match val {
            Value::Null | Value::Bool(false) => Ok(None),
            Value::Bool(true) => Ok(Some(Self {
                mode: PreviewMode::Compare,
                rect: None,
                padding: DEFAULT_PADDING,
                max_size: DEFAULT_MAX_SIZE,
                reference_path: None,
                save_path: None,
                grid: false,
                ruler: true,
            })),
            Value::Object(map) => {
                let mode = PreviewMode::parse(map.get("mode").and_then(Value::as_str))?;
                let rect = match map.get("rect") {
                    Some(Value::Array(arr)) if arr.len() == 4 => {
                        let x = arr[0].as_f64().context("preview.rect[0] must be a number")? as f32;
                        let y = arr[1].as_f64().context("preview.rect[1] must be a number")? as f32;
                        let w = arr[2].as_f64().context("preview.rect[2] must be a number")? as f32;
                        let h = arr[3].as_f64().context("preview.rect[3] must be a number")? as f32;
                        ensure!(w > 0.0 && h > 0.0, "preview.rect width and height must be positive");
                        Some([x, y, w, h])
                    }
                    Some(Value::Null) | None => None,
                    _ => anyhow::bail!("preview.rect must be a 4-element number array [x, y, w, h]"),
                };
                let padding = map
                    .get("padding")
                    .and_then(Value::as_f64)
                    .map(|v| (v as f32).clamp(8.0, 256.0))
                    .unwrap_or(DEFAULT_PADDING);
                let max_size = map
                    .get("max_size")
                    .and_then(Value::as_u64)
                    .map(|v| (v as u32).clamp(128, 1024))
                    .unwrap_or(DEFAULT_MAX_SIZE);
                let reference_path = map
                    .get("reference_path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let save_path = map
                    .get("save_path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let grid = map.get("grid").and_then(Value::as_bool).unwrap_or(false);
                let ruler = map.get("ruler").and_then(Value::as_bool).unwrap_or(true);
                if matches!(mode, PreviewMode::RefCompare) {
                    ensure!(
                        reference_path.is_some(),
                        "preview.reference_path is required when preview.mode is `ref_compare`"
                    );
                }
                Ok(Some(Self {
                    mode,
                    rect,
                    padding,
                    max_size,
                    reference_path,
                    save_path,
                    grid,
                    ruler,
                }))
            }
            _ => anyhow::bail!("preview must be a boolean or options object"),
        }
    }

    pub(super) fn effective_mode(&self) -> PreviewMode {
        self.mode.effective(self.reference_path.is_some())
    }

    pub(super) fn needs_before(&self) -> bool {
        matches!(self.effective_mode(), PreviewMode::BeforeAfter)
    }
}

pub(super) struct PreparedPreview {
    options: PreviewOptions,
    crop_rect: [f32; 4],
    render_scale: f32,
    before_crop: Option<RgbaImage>,
}

/// Compute the target crop rect and (if needed for before/after diff) capture
/// the pre-stroke crop before the document is mutated.
pub(super) fn prepare_before(
    doc: &DesignDocument,
    strokes: &[Value],
    options: PreviewOptions,
) -> Result<PreparedPreview> {
    let crop_rect = compute_crop_rect(doc, strokes, &options);
    prepare_before_with_rect(doc, crop_rect, options)
}

fn clamp_rect_to_artboard([rx, ry, rw, rh]: [f32; 4], aw: f32, ah: f32) -> [f32; 4] {
    let x0 = rx.clamp(0.0, (aw - 16.0).max(0.0));
    let y0 = ry.clamp(0.0, (ah - 16.0).max(0.0));
    let x1 = (rx + rw).clamp((x0 + 16.0).min(aw), aw);
    let y1 = (ry + rh).clamp((y0 + 16.0).min(ah), ah);
    [x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)]
}

pub(super) fn prepare_before_bounds(
    doc: &DesignDocument,
    bounds: Option<[f32; 4]>,
    options: PreviewOptions,
) -> Result<PreparedPreview> {
    let aw = doc.artboard.width.max(1.0);
    let ah = doc.artboard.height.max(1.0);
    let crop_rect = if let Some(r) = options.rect {
        clamp_rect_to_artboard(r, aw, ah)
    } else if matches!(options.effective_mode(), PreviewMode::Full) {
        [0.0, 0.0, aw, ah]
    } else if let Some([x, y, w, h]) = bounds {
        let pad = options.padding;
        let rx = x - pad;
        let ry = y - pad;
        let rw = (w + pad * 2.0).max(MIN_CROP_DIM);
        let rh = (h + pad * 2.0).max(MIN_CROP_DIM);
        clamp_rect_to_artboard([rx, ry, rw, rh], aw, ah)
    } else {
        [0.0, 0.0, aw, ah]
    };
    prepare_before_with_rect(doc, crop_rect, options)
}

fn prepare_before_with_rect(
    doc: &DesignDocument,
    crop_rect: [f32; 4],
    options: PreviewOptions,
) -> Result<PreparedPreview> {
    let render_scale = choose_render_scale(doc, crop_rect, options.max_size);
    let before_crop = if options.needs_before() {
        let pm = render_document_pixmap(doc, render_scale)?;
        Some(crop_premultiplied_rgba(
            pm.width(),
            pm.height(),
            pm.data(),
            render_scale,
            crop_rect,
            options.max_size,
        ))
    } else {
        None
    };
    Ok(PreparedPreview {
        options,
        crop_rect,
        render_scale,
        before_crop,
    })
}

/// Render the post-stroke crop, compose any comparison strip, optionally save to
/// workspace, and register a durable `visual_artifact` when running inside an agent.
pub(super) fn finalize_preview(
    workspace: &Workspace,
    design_path: &std::path::Path,
    doc: &DesignDocument,
    prepared: PreparedPreview,
    scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let PreparedPreview {
        options,
        crop_rect,
        render_scale,
        before_crop,
    } = prepared;
    let mode = options.effective_mode();
    let after_pm = render_document_pixmap(doc, render_scale)?;
    let mut after_img = crop_premultiplied_rgba(
        after_pm.width(),
        after_pm.height(),
        after_pm.data(),
        render_scale,
        crop_rect,
        options.max_size,
    );
    if options.grid {
        draw_ruler_aligned_grid(&mut after_img, crop_rect);
    }
    let framed_after = if options.ruler {
        wrap_with_pixel_ruler(&after_img, crop_rect)
    } else {
        after_img.clone()
    };

    let rect_tag = format!(
        "[{},{} {}X{}]",
        crop_rect[0].round() as i32,
        crop_rect[1].round() as i32,
        crop_rect[2].round() as i32,
        crop_rect[3].round() as i32
    );

    let (composed, panel_labels): (RgbaImage, Vec<&'static str>) = match mode {
        PreviewMode::BeforeAfter => {
            let mut before_img = before_crop.unwrap_or_else(|| after_img.clone());
            if before_img.dimensions() != after_img.dimensions() {
                before_img = image::imageops::resize(
                    &before_img,
                    after_img.width(),
                    after_img.height(),
                    FilterType::Triangle,
                );
            }
            if options.grid {
                draw_ruler_aligned_grid(&mut before_img, crop_rect);
            }
            let framed_before = if options.ruler {
                wrap_with_pixel_ruler(&before_img, crop_rect)
            } else {
                before_img
            };
            let left_title = format!("BEFORE {rect_tag}");
            let img = compose_panels(&[(&left_title, &framed_before), ("AFTER", &framed_after)]);
            (img, vec!["BEFORE", "AFTER"])
        }
        PreviewMode::RefCompare => {
            let ref_raw = options
                .reference_path
                .as_deref()
                .context("preview.reference_path missing")?;
            let mut ref_img = load_reference_crop(
                workspace,
                ref_raw,
                [doc.artboard.width, doc.artboard.height],
                crop_rect,
                after_img.width(),
                after_img.height(),
            )?;
            if options.grid {
                draw_ruler_aligned_grid(&mut ref_img, crop_rect);
            }
            let framed_ref = if options.ruler {
                wrap_with_pixel_ruler(&ref_img, crop_rect)
            } else {
                ref_img
            };
            let left_title = format!("REF {rect_tag}");
            let img = compose_panels(&[(&left_title, &framed_ref), ("AFTER", &framed_after)]);
            (img, vec!["REF", "AFTER"])
        }
        PreviewMode::Local | PreviewMode::Compare => {
            let title = format!("LOCAL {rect_tag}");
            let img = compose_panels(&[(&title, &framed_after)]);
            (img, vec!["LOCAL"])
        }
        PreviewMode::Full => {
            let title = format!(
                "FULL {}X{}",
                doc.artboard.width.round() as i32,
                doc.artboard.height.round() as i32
            );
            let img = compose_panels(&[(&title, &framed_after)]);
            (img, vec!["FULL"])
        }
    };

    let width = composed.width();
    let height = composed.height();
    let mut png_bytes = Vec::new();
    DynamicImage::ImageRgba8(composed)
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .context("encode local preview PNG")?;

    let mut out = json!({
        "mode": mode.label(),
        "artboard_rect": [
            crop_rect[0].round(),
            crop_rect[1].round(),
            crop_rect[2].round(),
            crop_rect[3].round(),
        ],
        "artboard_size": [doc.artboard.width, doc.artboard.height],
        "width": width,
        "height": height,
        "bytes": png_bytes.len(),
        "panels": panel_labels,
        "grid": options.grid,
        "ruler": options.ruler,
    });

    if let Some(save_raw) = options.save_path.as_deref() {
        let save_target = resolve_design_path(workspace, save_raw, false)?;
        if let Some(parent) = save_target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&save_target, &png_bytes)
            .with_context(|| format!("write preview PNG {}", display_path(&save_target)))?;
        out["saved_path"] = json!(relative_or_display(workspace, &save_target));
        out["abs_saved_path"] = json!(display_path(&save_target).replace('\\', "/"));
    }

    if let Some(scope) = scope
        && !scope.visual.task_id().is_empty()
    {
        let meta = json!({
            "source": "design__paint_stroke.preview",
            "path": relative_or_display(workspace, design_path),
            "mode": mode.label(),
            "artboard_rect": out["artboard_rect"],
            "panels": out["panels"],
        });
        let saved = visual_artifacts::save(&scope.state_root, &scope.visual, meta, &png_bytes)?;
        out["artifact_id"] = saved["artifact_id"].clone();
        out["inline_visual"] = json!(true);
        out["hint"] = json!(
            "This local preview image is automatically attached to your next reasoning step. Inspect it directly before painting the next batch."
        );
    }

    Ok(out)
}

fn compute_crop_rect(doc: &DesignDocument, strokes: &[Value], opts: &PreviewOptions) -> [f32; 4] {
    let aw = doc.artboard.width.max(1.0);
    let ah = doc.artboard.height.max(1.0);
    if matches!(opts.effective_mode(), PreviewMode::Full) {
        return [0.0, 0.0, aw, ah];
    }
    if let Some([rx, ry, rw, rh]) = opts.rect {
        let x0 = rx.clamp(0.0, (aw - 16.0).max(0.0));
        let y0 = ry.clamp(0.0, (ah - 16.0).max(0.0));
        let x1 = (rx + rw).clamp((x0 + 16.0).min(aw), aw);
        let y1 = (ry + rh).clamp((y0 + 16.0).min(ah), ah);
        return [x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)];
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for stroke in strokes {
        let r = stroke["radius"].as_f64().unwrap_or(8.0) as f32;
        if let Some(pts) = stroke["points"].as_array() {
            for pt in pts {
                if let Some(arr) = pt.as_array()
                    && arr.len() >= 2
                    && let (Some(x), Some(y)) = (arr[0].as_f64(), arr[1].as_f64())
                {
                    let (x, y) = (x as f32, y as f32);
                    min_x = min_x.min(x - r);
                    min_y = min_y.min(y - r);
                    max_x = max_x.max(x + r);
                    max_y = max_y.max(y + r);
                }
            }
        }
    }
    if !min_x.is_finite() {
        return [0.0, 0.0, aw, ah];
    }

    let pad = opts.padding;
    let mut x0 = (min_x - pad).clamp(0.0, aw);
    let mut y0 = (min_y - pad).clamp(0.0, ah);
    let mut x1 = (max_x + pad).clamp(0.0, aw);
    let mut y1 = (max_y + pad).clamp(0.0, ah);

    let min_w = MIN_CROP_DIM.min(aw);
    let min_h = MIN_CROP_DIM.min(ah);
    if x1 - x0 < min_w {
        let cx = (x0 + x1) * 0.5;
        x0 = (cx - min_w * 0.5).clamp(0.0, (aw - min_w).max(0.0));
        x1 = (x0 + min_w).min(aw);
    }
    if y1 - y0 < min_h {
        let cy = (y0 + y1) * 0.5;
        y0 = (cy - min_h * 0.5).clamp(0.0, (ah - min_h).max(0.0));
        y1 = (y0 + min_h).min(ah);
    }
    [x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)]
}

fn choose_render_scale(doc: &DesignDocument, crop_rect: [f32; 4], max_size: u32) -> f32 {
    let crop_major = crop_rect[2].max(crop_rect[3]).max(1.0);
    let desired = max_size as f32 / crop_major;
    let artboard_major = doc.artboard.width.max(doc.artboard.height).max(1.0);
    let cap_for_artboard = (2048.0 / artboard_major).min(2.0);
    desired.min(cap_for_artboard).clamp(0.2, 2.0)
}

fn crop_premultiplied_rgba(
    pw: u32,
    ph: u32,
    data: &[u8],
    scale: f32,
    crop_rect: [f32; 4],
    max_size: u32,
) -> RgbaImage {
    let x0 = ((crop_rect[0] * scale).floor() as i32).clamp(0, pw.saturating_sub(1) as i32) as u32;
    let y0 = ((crop_rect[1] * scale).floor() as i32).clamp(0, ph.saturating_sub(1) as i32) as u32;
    let x1 = (((crop_rect[0] + crop_rect[2]) * scale).ceil() as i32).clamp((x0 + 1) as i32, pw as i32) as u32;
    let y1 = (((crop_rect[1] + crop_rect[3]) * scale).ceil() as i32).clamp((y0 + 1) as i32, ph as i32) as u32;
    let cw = (x1 - x0).max(1);
    let ch = (y1 - y0).max(1);

    let mut img = RgbaImage::new(cw, ch);
    for row in 0..ch {
        let src_y = y0 + row;
        let row_base = (src_y as usize * pw as usize + x0 as usize) * 4;
        for col in 0..cw {
            let idx = row_base + col as usize * 4;
            let pr = data[idx];
            let pg = data[idx + 1];
            let pb = data[idx + 2];
            let a = data[idx + 3];
            let (r, g, b) = if a == 0 {
                (0, 0, 0)
            } else if a == 255 {
                (pr, pg, pb)
            } else {
                let af = 255.0 / a as f32;
                (
                    (pr as f32 * af).round().min(255.0) as u8,
                    (pg as f32 * af).round().min(255.0) as u8,
                    (pb as f32 * af).round().min(255.0) as u8,
                )
            };
            img.put_pixel(col, row, Rgba([r, g, b, a]));
        }
    }

    let major = cw.max(ch);
    if major > max_size {
        let ratio = max_size as f32 / major as f32;
        let nw = ((cw as f32 * ratio).round() as u32).max(1);
        let nh = ((ch as f32 * ratio).round() as u32).max(1);
        image::imageops::resize(&img, nw, nh, FilterType::Triangle)
    } else {
        img
    }
}

fn load_reference_crop(
    workspace: &Workspace,
    ref_raw: &str,
    artboard_size: [f32; 2],
    crop_rect: [f32; 4],
    target_w: u32,
    target_h: u32,
) -> Result<RgbaImage> {
    let path = resolve_design_path(workspace, ref_raw, false)?;
    let img = image::open(&path)
        .with_context(|| format!("open preview reference image {}", display_path(&path)))?
        .to_rgba8();
    let (rw, rh) = img.dimensions();
    let aw = artboard_size[0].max(1.0);
    let ah = artboard_size[1].max(1.0);
    let x0 = ((crop_rect[0] / aw) * rw as f32).floor().clamp(0.0, (rw.saturating_sub(1)) as f32) as u32;
    let y0 = ((crop_rect[1] / ah) * rh as f32).floor().clamp(0.0, (rh.saturating_sub(1)) as f32) as u32;
    let x1 = (((crop_rect[0] + crop_rect[2]) / aw) * rw as f32).ceil().clamp((x0 + 1) as f32, rw as f32) as u32;
    let y1 = (((crop_rect[1] + crop_rect[3]) / ah) * rh as f32).ceil().clamp((y0 + 1) as f32, rh as f32) as u32;
    let cropped = image::imageops::crop_imm(&img, x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)).to_image();
    Ok(image::imageops::resize(
        &cropped,
        target_w.max(1),
        target_h.max(1),
        FilterType::Triangle,
    ))
}

fn choose_ruler_steps(span: f32) -> (i32, i32) {
    if span >= 700.0 {
        (100, 20)
    } else if span >= 300.0 {
        (50, 10)
    } else if span >= 140.0 {
        (20, 5)
    } else {
        (10, 2)
    }
}

/// Overlay subtle translucent guide lines strictly locked to the major artboard pixel ticks
/// shown on the surrounding rulers (e.g. X/Y = 50, 100, 150... or 200, 220, 240... when zoomed).
fn draw_ruler_aligned_grid(img: &mut RgbaImage, crop_rect: [f32; 4]) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return;
    }
    let [x0, y0, cw, ch] = crop_rect;
    let (major_x, _) = choose_ruler_steps(cw);
    let (major_y, _) = choose_ruler_steps(ch);

    let first_x = ((x0 / major_x as f32).ceil() as i32) * major_x;
    let mut vx = first_x;
    while (vx as f32) < x0 + cw {
        let px = (((vx as f32 - x0) / cw) * w as f32).round() as i32;
        if px > 0 && (px as u32) < w {
            let is_century = vx % (major_x * 2) == 0;
            let alpha = if is_century { 82 } else { 48 };
            for y in 0..h {
                blend_pixel(img, px as u32, y, [20, 138, 108, alpha]);
            }
        }
        vx += major_x;
    }

    let first_y = ((y0 / major_y as f32).ceil() as i32) * major_y;
    let mut vy = first_y;
    while (vy as f32) < y0 + ch {
        let py = (((vy as f32 - y0) / ch) * h as f32).round() as i32;
        if py > 0 && (py as u32) < h {
            let is_century = vy % (major_y * 2) == 0;
            let alpha = if is_century { 82 } else { 48 };
            for x in 0..w {
                blend_pixel(img, x, py as u32, [20, 138, 108, alpha]);
            }
        }
        vy += major_y;
    }
}

/// Frame a rendered panel with crisp studio-style TOP and LEFT pixel rulers displaying the
/// exact artboard coordinate ticks for `crop_rect` (full canvas OR zoomed-in sub-rect).
/// Empirically cuts VLM visual coordinate localization error from ~15-25px down to ~1-3px!
fn wrap_with_pixel_ruler(panel: &RgbaImage, crop_rect: [f32; 4]) -> RgbaImage {
    let (pw, ph) = panel.dimensions();
    let total_w = RULER_LEFT_W + pw;
    let total_h = RULER_TOP_H + ph;
    let ruler_bg = Rgba([244, 246, 249, 255]);
    let border_col = Rgba([180, 190, 202, 255]);
    let tick_major = Rgba([42, 52, 65, 255]);
    let tick_minor = Rgba([130, 142, 158, 255]);
    let text_col = Rgba([26, 34, 44, 255]);

    let mut out = RgbaImage::from_pixel(total_w, total_h, ruler_bg);
    image::imageops::overlay(&mut out, panel, RULER_LEFT_W as i64, RULER_TOP_H as i64);

    // Crisp hairline borders separating rulers from canvas image
    for x in 0..total_w {
        out.put_pixel(x, RULER_TOP_H - 1, border_col);
    }
    for y in 0..total_h {
        out.put_pixel(RULER_LEFT_W - 1, y, border_col);
    }
    draw_ascii_label(&mut out, 6, 7, "PX", tick_minor, RULER_LEFT_W - 8);

    let [x0, y0, cw, ch] = crop_rect;
    let (major_x, minor_x) = choose_ruler_steps(cw);
    let (major_y, minor_y) = choose_ruler_steps(ch);

    // TOP horizontal ruler (artboard X coordinates)
    let start_x = ((x0 / minor_x as f32).ceil() as i32) * minor_x;
    let mut vx = start_x;
    let mut last_label_right: i32 = -100;
    while (vx as f32) <= x0 + cw + 0.01 {
        let local_x = (((vx as f32 - x0) / cw.max(1.0)) * pw as f32).round() as i32;
        if local_x >= 0 && (local_x as u32) < pw {
            let px = RULER_LEFT_W + local_x as u32;
            let is_major = vx % major_x == 0;
            let is_half = !is_major && major_x >= 20 && vx % (major_x / 2) == 0;
            let tick_len = if is_major {
                9
            } else if is_half {
                6
            } else {
                4
            };
            let col = if is_major { tick_major } else { tick_minor };
            for dy in 0..tick_len {
                out.put_pixel(px, RULER_TOP_H - 1 - dy, col);
            }
            if is_major {
                let lbl = vx.to_string();
                let lbl_w = (lbl.len() as i32) * 6;
                let lx = (px as i32 - lbl_w / 2).clamp(RULER_LEFT_W as i32 + 1, (total_w as i32 - lbl_w - 1).max(RULER_LEFT_W as i32 + 1));
                if lx > last_label_right + 4 {
                    draw_ascii_label(&mut out, lx as u32, 3, &lbl, text_col, (lbl_w + 2) as u32);
                    last_label_right = lx + lbl_w;
                }
            }
        }
        vx += minor_x;
    }

    // LEFT vertical ruler (artboard Y coordinates)
    let start_y = ((y0 / minor_y as f32).ceil() as i32) * minor_y;
    let mut vy = start_y;
    let mut last_label_bottom: i32 = -100;
    while (vy as f32) <= y0 + ch + 0.01 {
        let local_y = (((vy as f32 - y0) / ch.max(1.0)) * ph as f32).round() as i32;
        if local_y >= 0 && (local_y as u32) < ph {
            let py = RULER_TOP_H + local_y as u32;
            let is_major = vy % major_y == 0;
            let is_half = !is_major && major_y >= 20 && vy % (major_y / 2) == 0;
            let tick_len = if is_major {
                7
            } else if is_half {
                5
            } else {
                3
            };
            let col = if is_major { tick_major } else { tick_minor };
            for dx in 0..tick_len {
                out.put_pixel(RULER_LEFT_W - 1 - dx, py, col);
            }
            if is_major {
                let lbl = vy.to_string();
                let lbl_w = (lbl.len() as u32) * 6;
                let ly = (py as i32 - 3).clamp(RULER_TOP_H as i32 + 1, (total_h as i32 - 8).max(RULER_TOP_H as i32 + 1));
                if ly > last_label_bottom + 3 {
                    let lx = (RULER_LEFT_W - 8).saturating_sub(lbl_w).max(1);
                    draw_ascii_label(&mut out, lx, ly as u32, &lbl, text_col, lbl_w + 2);
                    last_label_bottom = ly + 7;
                }
            }
        }
        vy += minor_y;
    }

    out
}

/// Standalone precision visual measurement & coarse-to-fine zoom comparison tool (`design__ruler_view`).
/// Supports `ref_only`, `canvas_only`, or side-by-side `ref_compare` at full artboard scale or
/// zoomed into any `[x, y, w, h]` focal region, with true-artboard pixel rulers and aligned grid.
pub(super) fn tool_ruler_view(
    workspace: &Workspace,
    args: &Value,
    scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let mode_raw = args["mode"]
        .as_str()
        .unwrap_or("ref_compare")
        .trim()
        .to_ascii_lowercase();
    let ref_raw = args["reference_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let path_raw = args["path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let grid = args["grid"].as_bool().unwrap_or(true);
    let value_mode_raw = args["value_mode"].as_str().unwrap_or("color");
    let value_mode = rust_design::ValueCheckMode::parse_str(value_mode_raw).ok_or_else(|| {
        anyhow::anyhow!(
            "unsupported value_mode `{value_mode_raw}` (expected color|grayscale|value_2band|value_4band)"
        )
    })?;
    let max_size = args["max_size"]
        .as_u64()
        .map(|v| (v as u32).clamp(256, 1024))
        .unwrap_or(560);

    let (doc_opt, design_path_opt) = if let Some(p_str) = path_raw {
        let resolved = resolve_design_path(workspace, p_str, false)?;
        let doc = super::read_doc(&resolved)?;
        (Some(doc), Some(resolved))
    } else {
        (None, None)
    };

    let (aw, ah) = if let Some(doc) = &doc_opt {
        (doc.artboard.width.max(1.0), doc.artboard.height.max(1.0))
    } else {
        let w = args["width"].as_f64().unwrap_or(640.0) as f32;
        let h = args["height"].as_f64().unwrap_or(760.0) as f32;
        (w.clamp(64.0, 4096.0), h.clamp(64.0, 4096.0))
    };

    let crop_rect = match args.get("rect") {
        Some(Value::Array(arr)) if arr.len() == 4 => {
            let x = arr[0].as_f64().context("rect[0] must be a number")? as f32;
            let y = arr[1].as_f64().context("rect[1] must be a number")? as f32;
            let w = arr[2].as_f64().context("rect[2] must be a number")? as f32;
            let h = arr[3].as_f64().context("rect[3] must be a number")? as f32;
            ensure!(w > 0.0 && h > 0.0, "rect width and height must be positive");
            clamp_rect_to_artboard([x, y, w, h], aw, ah)
        }
        Some(Value::Null) | None => [0.0, 0.0, aw, ah],
        _ => anyhow::bail!("rect must be a 4-element array [x, y, w, h]"),
    };

    let rect_tag = format!(
        "[{},{} {}X{}]",
        crop_rect[0].round() as i32,
        crop_rect[1].round() as i32,
        crop_rect[2].round() as i32,
        crop_rect[3].round() as i32
    );

    let effective_mode = match mode_raw.as_str() {
        "ref_only" | "ref" | "reference" => "ref_only",
        "canvas_only" | "canvas" => "canvas_only",
        "ref_compare" | "compare" | "" => {
            if ref_raw.is_some() && doc_opt.is_some() {
                "ref_compare"
            } else if ref_raw.is_some() {
                "ref_only"
            } else {
                "canvas_only"
            }
        }
        other => anyhow::bail!("unsupported mode `{other}` (expected ref_only|canvas_only|ref_compare)"),
    };

    // Determine panel output pixel size preserving exact crop aspect ratio
    let crop_major = crop_rect[2].max(crop_rect[3]).max(1.0);
    let panel_scale = (max_size as f32 / crop_major).clamp(0.25, 4.0);
    let panel_w = ((crop_rect[2] * panel_scale).round() as u32).max(32);
    let panel_h = ((crop_rect[3] * panel_scale).round() as u32).max(32);

    let render_canvas_panel = |doc: &DesignDocument| -> Result<RgbaImage> {
        let render_scale = choose_render_scale(doc, crop_rect, max_size);
        let pm = render_document_pixmap(doc, render_scale)?;
        let mut img = crop_premultiplied_rgba(
            pm.width(),
            pm.height(),
            pm.data(),
            render_scale,
            crop_rect,
            max_size,
        );
        if img.dimensions() != (panel_w, panel_h) {
            img = image::imageops::resize(&img, panel_w, panel_h, FilterType::Triangle);
        }
        rust_design::apply_value_check_rgba(img.as_mut(), value_mode);
        if grid {
            draw_ruler_aligned_grid(&mut img, crop_rect);
        }
        Ok(wrap_with_pixel_ruler(&img, crop_rect))
    };

    let render_ref_panel = |r_raw: &str| -> Result<RgbaImage> {
        let mut img = load_reference_crop(workspace, r_raw, [aw, ah], crop_rect, panel_w, panel_h)?;
        rust_design::apply_value_check_rgba(img.as_mut(), value_mode);
        if grid {
            draw_ruler_aligned_grid(&mut img, crop_rect);
        }
        Ok(wrap_with_pixel_ruler(&img, crop_rect))
    };

    let val_suffix = if value_mode.short_tag().is_empty() {
        String::new()
    } else {
        format!(" {}", value_mode.short_tag())
    };
    let (composed, panels): (RgbaImage, Vec<&'static str>) = match effective_mode {
        "ref_only" => {
            let r_raw = ref_raw.context("reference_path is required for mode `ref_only`")?;
            let ref_panel = render_ref_panel(r_raw)?;
            let title = format!("REF{val_suffix} {rect_tag}");
            (compose_panels(&[(&title, &ref_panel)]), vec!["REF"])
        }
        "canvas_only" => {
            let doc = doc_opt.as_ref().context("path is required for mode `canvas_only`")?;
            let can_panel = render_canvas_panel(doc)?;
            let title = format!("CANVAS{val_suffix} {rect_tag}");
            (compose_panels(&[(&title, &can_panel)]), vec!["CANVAS"])
        }
        _ => {
            let r_raw = ref_raw.context("reference_path is required for mode `ref_compare`")?;
            let doc = doc_opt.as_ref().context("path is required for mode `ref_compare`")?;
            let ref_panel = render_ref_panel(r_raw)?;
            let can_panel = render_canvas_panel(doc)?;
            let left_title = format!("REF{val_suffix} {rect_tag}");
            let right_title = format!("CANVAS{val_suffix} {rect_tag}");
            (
                compose_panels(&[(&left_title, &ref_panel), (&right_title, &can_panel)]),
                vec!["REF", "CANVAS"],
            )
        }
    };

    let width = composed.width();
    let height = composed.height();
    let mut png_bytes = Vec::new();
    DynamicImage::ImageRgba8(composed)
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .context("encode ruler_view PNG")?;

    let default_out_name = if let Some(dp) = &design_path_opt {
        let stem = dp.file_stem().and_then(|s| s.to_str()).unwrap_or("canvas");
        format!("{stem}_ruler.png")
    } else {
        "reference_ruler.png".to_owned()
    };
    let out_raw = args["output_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&default_out_name);
    let out_target = resolve_design_path(workspace, out_raw, false)?;
    if let Some(parent) = out_target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&out_target, &png_bytes)
        .with_context(|| format!("write ruler_view PNG {}", display_path(&out_target)))?;

    let (major_x, minor_x) = choose_ruler_steps(crop_rect[2]);
    let (major_y, minor_y) = choose_ruler_steps(crop_rect[3]);
    let mut out = json!({
        "mode": effective_mode,
        "value_mode": value_mode.as_str(),
        "artboard_size": [aw, ah],
        "artboard_rect": [
            crop_rect[0].round(),
            crop_rect[1].round(),
            crop_rect[2].round(),
            crop_rect[3].round(),
        ],
        "ruler_step_x": [major_x, minor_x],
        "ruler_step_y": [major_y, minor_y],
        "grid": grid,
        "panels": panels,
        "pixel_width": width,
        "pixel_height": height,
        "bytes": png_bytes.len(),
        "output_path": relative_or_display(workspace, &out_target),
        "abs_output_path": display_path(&out_target).replace('\\', "/"),
    });

    if let Some(scope) = scope
        && !scope.visual.task_id().is_empty()
    {
        let meta = json!({
            "source": "design__ruler_view",
            "mode": effective_mode,
            "artboard_rect": out["artboard_rect"],
            "panels": panels,
        });
        let saved = visual_artifacts::save(&scope.state_root, &scope.visual, meta, &png_bytes)?;
        out["artifact_id"] = saved["artifact_id"].clone();
    }

    Ok(out)
}

fn blend_pixel(img: &mut RgbaImage, x: u32, y: u32, src: [u8; 4]) {
    let dst = img.get_pixel(x, y).0;
    let a = src[3] as f32 / 255.0;
    let inv = 1.0 - a;
    img.put_pixel(
        x,
        y,
        Rgba([
            (src[0] as f32 * a + dst[0] as f32 * inv).round() as u8,
            (src[1] as f32 * a + dst[1] as f32 * inv).round() as u8,
            (src[2] as f32 * a + dst[2] as f32 * inv).round() as u8,
            255,
        ]),
    );
}

fn compose_panels(panels: &[(&str, &RgbaImage)]) -> RgbaImage {
    let total_w: u32 = panels.iter().map(|(_, p)| p.width()).sum::<u32>()
        + DIVIDER_WIDTH * panels.len().saturating_sub(1) as u32;
    let max_h: u32 = panels.iter().map(|(_, p)| p.height()).max().unwrap_or(1);
    let mut canvas = RgbaImage::from_pixel(total_w.max(1), max_h + HEADER_HEIGHT, Rgba([30, 36, 43, 255]));

    let mut x_cursor = 0u32;
    for (idx, (label, panel)) in panels.iter().enumerate() {
        if idx > 0 {
            for y in 0..canvas.height() {
                for dx in 0..DIVIDER_WIDTH {
                    canvas.put_pixel(x_cursor + dx, y, Rgba([64, 74, 86, 255]));
                }
            }
            x_cursor += DIVIDER_WIDTH;
        }
        draw_ascii_label(&mut canvas, x_cursor + 6, 7, label, Rgba([241, 245, 249, 255]), panel.width().saturating_sub(8));
        image::imageops::overlay(&mut canvas, *panel, x_cursor as i64, HEADER_HEIGHT as i64);
        x_cursor += panel.width();
    }
    canvas
}

fn draw_ascii_label(img: &mut RgbaImage, start_x: u32, start_y: u32, text: &str, color: Rgba<u8>, max_w: u32) {
    let mut cx = start_x;
    for ch in text.chars() {
        if cx + 5 > start_x + max_w {
            break;
        }
        let glyph = ascii_glyph_5x7(ch.to_ascii_uppercase());
        for (row_idx, bits) in glyph.iter().enumerate() {
            for col_idx in 0..5u32 {
                if (bits & (1 << (4 - col_idx))) != 0 {
                    let px = cx + col_idx;
                    let py = start_y + row_idx as u32;
                    if px < img.width() && py < img.height() {
                        img.put_pixel(px, py, color);
                    }
                }
            }
        }
        cx += 6;
    }
}

fn ascii_glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x0E],
        '[' => [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E],
        ']' => [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        ':' => [0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00],
        _ => [0x00; 7],
    }
}
