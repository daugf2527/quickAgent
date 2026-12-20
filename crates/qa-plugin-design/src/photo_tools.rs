//! Deterministic Pure-Rust Photoshop Retouching Tools for the `design` built-in plugin:
//! `import_image`, `crop_artboard`, `build_mask`, `inpaint_remove`, `clone_stamp`,
//! `apply_lens_blur`, and `adjust_photo` — designed for Agent visual-inspection loops!

use super::{find_layer_index, read_doc, relative_or_display, resolve_design_path, write_doc};
use codex_workspace_mcp::plugin_host::{Workspace, file_edit::display_path};
use anyhow::{Context, Result, anyhow, bail, ensure};
use rust_design::{
    Artboard, DesignDocument, DesignNode, LensBlurParams, NodeKind, PhotoAdjustments, RgbaImageBuf,
    SubjectMaskParams, apply_lens_blur, apply_photo_adjustments, build_subject_mask, clone_stamp,
    composite_generative_fill, crop_document, inpaint_exemplar, prepare_generative_fill,
    rasterize_regions_mask, render_mask_overlay, split_subject_layer_in_doc,
};
use serde_json::{Value, json};
use std::fs;

fn parse_pts(val: Option<&Value>) -> Vec<[f32; 2]> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    let a = v.as_array()?;
                    if a.len() >= 2 {
                        Some([a[0].as_f64()? as f32, a[1].as_f64()? as f32])
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn parse_polygons(val: Option<&Value>) -> Vec<Vec<[f32; 2]>> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|p| parse_pts(Some(p)))
                .filter(|p| p.len() >= 3)
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn parse_strokes(val: Option<&Value>) -> Vec<(Vec<[f32; 2]>, f32)> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let pts = parse_pts(s.get("points"));
                    if pts.is_empty() {
                        return None;
                    }
                    let r = s["radius"].as_f64().unwrap_or(14.0).clamp(1.0, 200.0) as f32;
                    Some((pts, r))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn parse_rect_opt(val: Option<&Value>) -> Option<[f32; 4]> {
    let a = val?.as_array()?;
    if a.len() < 4 {
        return None;
    }
    Some([
        a[0].as_f64()? as f32,
        a[1].as_f64()? as f32,
        a[2].as_f64()? as f32,
        a[3].as_f64()? as f32,
    ])
}

pub(super) fn find_image_layer_index(doc: &DesignDocument, args: &Value) -> Result<usize> {
    if args.get("layer_id").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty())
        || args.get("layer_name").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty())
    {
        let idx = find_layer_index(doc, args)?;
        ensure!(doc.layers[idx].is_image(), "target layer is not an image layer");
        return Ok(idx);
    }
    doc.layers
        .iter()
        .rposition(|n| n.is_image())
        .ok_or_else(|| anyhow!("no photo/image layer found in document"))
}

pub(super) fn handle_import_image(workspace: &Workspace, args: &Value) -> Result<Value> {
    let doc_path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let img_path =
        resolve_design_path(workspace, args["image_path"].as_str().unwrap_or(""), false)?;
    let raw_bytes = fs::read(&img_path)
        .with_context(|| format!("failed to read image {}", display_path(&img_path)))?;
    let mut buf = RgbaImageBuf::from_encoded_bytes(&raw_bytes)?;
    if let Some(max_edge) = args["max_edge"].as_u64().filter(|&v| v >= 64) {
        buf = buf.resize_max_edge((max_edge as u32).min(4096));
    }

    let fit_artboard = args["fit_artboard"].as_bool().unwrap_or(true);
    let existed = doc_path.is_file();
    let mut doc = if existed && !args["overwrite"].as_bool().unwrap_or(false) {
        read_doc(&doc_path)?
    } else {
        DesignDocument {
            version: 1,
            artboard: Artboard {
                name: img_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("照片精修")
                    .to_owned(),
                width: buf.width as f32,
                height: buf.height as f32,
                background: rust_design::Rgba8::WHITE,
            },
            layers: Vec::new(),
            swatches: rust_design::default_swatches(),
            steps: Vec::new(),
            screens: Vec::new(),
            links: Vec::new(),
            annotations: Vec::new(),
            paper_grain: 0.0,
            post_grade: rust_design::LayerFilters::default(),
            source_script: None,
        }
    };
    if fit_artboard {
        doc.artboard.width = buf.width as f32;
        doc.artboard.height = buf.height as f32;
    }

    let x = args["x"].as_f64().unwrap_or(0.0) as f32;
    let y = args["y"].as_f64().unwrap_or(0.0) as f32;
    let width = args["width"].as_f64().map(|v| v as f32).unwrap_or(buf.width as f32);
    let height = args["height"].as_f64().map(|v| v as f32).unwrap_or(buf.height as f32);
    let name = args["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("原始照片");

    let node = DesignNode::new(
        name,
        NodeKind::Image {
            x,
            y,
            width,
            height,
            png_base64: buf.to_png_base64()?,
            img_width: buf.width,
            img_height: buf.height,
            mask_png_base64: None,
            adjustments: PhotoAdjustments::default(),
        },
    );
    let layer_id = node.id.clone();
    doc.layers.push(node);
    write_doc(&doc_path, &doc)?;

    Ok(json!({
        "created": !existed,
        "path": relative_or_display(workspace, &doc_path),
        "abs_path": display_path(&doc_path).replace('\\', "/"),
        "layer_id": layer_id,
        "image_width": buf.width,
        "image_height": buf.height,
        "artboard": { "width": doc.artboard.width, "height": doc.artboard.height },
    }))
}

pub(super) fn handle_crop_artboard(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let aw = doc.artboard.width;
    let ah = doc.artboard.height;

    let (cx, cy, cw, ch) = if let (Some(w), Some(h)) = (args["width"].as_f64(), args["height"].as_f64())
    {
        let cw = (w as f32).clamp(16.0, aw.max(8192.0));
        let ch = (h as f32).clamp(16.0, ah.max(8192.0));
        let cx = args["x"].as_f64().map(|v| v as f32).unwrap_or((aw - cw) * 0.5);
        let cy = args["y"].as_f64().map(|v| v as f32).unwrap_or((ah - ch) * 0.5);
        (cx, cy, cw, ch)
    } else if let Some(aspect) = args["aspect"].as_str() {
        let ratio = match aspect.trim() {
            "1:1" => 1.0f32,
            "4:3" => 4.0 / 3.0,
            "3:4" => 3.0 / 4.0,
            "16:9" => 16.0 / 9.0,
            "9:16" => 9.0 / 16.0,
            other => bail!("unsupported aspect `{other}` (expected 1:1|4:3|3:4|16:9|9:16)"),
        };
        let scale = args["scale"].as_f64().unwrap_or(1.0).clamp(0.15, 1.0) as f32;
        let (max_w, max_h) = if aw / ah > ratio {
            (ah * ratio, ah)
        } else {
            (aw, aw / ratio)
        };
        let cw = (max_w * scale).round();
        let ch = (max_h * scale).round();
        let center_x = args["center_x"].as_f64().map(|v| v as f32).unwrap_or(aw * 0.5);
        let center_y = args["center_y"].as_f64().map(|v| v as f32).unwrap_or(ah * 0.5);
        let cx = (center_x - cw * 0.5).clamp(0.0, (aw - cw).max(0.0));
        let cy = (center_y - ch * 0.5).clamp(0.0, (ah - ch).max(0.0));
        (cx, cy, cw, ch)
    } else {
        bail!("crop_artboard requires either (width, height) or aspect");
    };

    crop_document(&mut doc, cx, cy, cw, ch)?;
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "crop": [cx, cy, cw, ch],
        "artboard": { "width": doc.artboard.width, "height": doc.artboard.height },
    }))
}

pub(super) fn handle_build_mask(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;

    let (buf, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image { png_base64, .. } => {
            (RgbaImageBuf::from_png_base64(png_base64)?, doc.layers[idx].id.clone())
        }
        _ => unreachable!(),
    };

    let params = SubjectMaskParams {
        fg_rect: parse_rect_opt(args.get("fg_rect")),
        fg_polygons: parse_polygons(args.get("fg_polygons")),
        fg_strokes: parse_strokes(args.get("fg_strokes")),
        bg_strokes: parse_strokes(args.get("bg_strokes")),
        refine_radius: args["refine_radius"].as_u64().unwrap_or(10) as usize,
        iterations: args["iterations"].as_u64().unwrap_or(4) as usize,
    };

    let mask = build_subject_mask(&buf, &params);
    let fg_pixels = mask.iter().filter(|&&v| v >= 128).count();
    let fg_ratio = fg_pixels as f32 / (mask.len().max(1) as f32);
    let mask_b64 = RgbaImageBuf::mask_to_png_base64(buf.width, buf.height, &mask)?;

    if let NodeKind::Image { mask_png_base64, .. } = &mut doc.layers[idx].kind {
        *mask_png_base64 = Some(mask_b64);
    }
    write_doc(&path, &doc)?;

    let mut preview_out = None;
    if let Some(prev_raw) = args["preview_path"].as_str().filter(|s| !s.trim().is_empty()) {
        let prev_path = resolve_design_path(workspace, prev_raw, false)?;
        if let Some(parent) = prev_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let overlay = render_mask_overlay(&buf, &mask);
        fs::write(&prev_path, overlay.to_png_bytes()?)?;
        preview_out = Some(relative_or_display(workspace, &prev_path));
    }

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "width": buf.width,
        "height": buf.height,
        "subject_coverage_pct": (fg_ratio * 1000.0).round() / 10.0,
        "preview_path": preview_out,
    }))
}

pub(super) fn handle_inpaint_remove(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let (buf, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image { png_base64, .. } => {
            (RgbaImageBuf::from_png_base64(png_base64)?, doc.layers[idx].id.clone())
        }
        _ => unreachable!(),
    };

    let polygons = parse_polygons(args.get("polygons"));
    let strokes = parse_strokes(args.get("strokes"));
    let rects: Vec<[f32; 4]> = parse_rect_opt(args.get("rect")).into_iter().collect();
    let hole_mask = rasterize_regions_mask(buf.width, buf.height, &polygons, &strokes, &rects);
    let masked_px = hole_mask.iter().filter(|&&v| v > 127).count();
    ensure!(
        masked_px > 0,
        "inpaint_remove requires at least one non-empty polygon, stroke, or rect"
    );

    let patch_radius = args["patch_radius"].as_u64().unwrap_or(6) as usize;
    let search_region = parse_rect_opt(args.get("search_region"));
    let cleaned = inpaint_exemplar(&buf, &hole_mask, patch_radius, search_region);

    if let NodeKind::Image { png_base64, .. } = &mut doc.layers[idx].kind {
        *png_base64 = cleaned.to_png_base64()?;
    }
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "pixels_repaired": masked_px,
    }))
}

pub(super) fn handle_clone_stamp(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let (buf, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image { png_base64, .. } => {
            (RgbaImageBuf::from_png_base64(png_base64)?, doc.layers[idx].id.clone())
        }
        _ => unreachable!(),
    };

    let src_pt = parse_pts(args.get("source").map(|v| v)).into_iter().next().or_else(|| {
        let a = args["source"].as_array()?;
        Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
    }).ok_or_else(|| anyhow!("clone_stamp requires source: [x, y]"))?;
    let dst_pt = {
        let a = args["dest"]
            .as_array()
            .ok_or_else(|| anyhow!("clone_stamp requires dest: [x, y]"))?;
        ensure!(a.len() >= 2, "dest must be [x, y]");
        [a[0].as_f64().unwrap_or(0.0) as f32, a[1].as_f64().unwrap_or(0.0) as f32]
    };

    let polygons = parse_polygons(args.get("polygons"));
    let strokes = parse_strokes(args.get("strokes"));
    let rects: Vec<[f32; 4]> = parse_rect_opt(args.get("rect")).into_iter().collect();
    let dest_mask = rasterize_regions_mask(buf.width, buf.height, &polygons, &strokes, &rects);
    let pixels = dest_mask.iter().filter(|&&v| v > 0).count();
    ensure!(
        pixels > 0,
        "clone_stamp requires destination mask via polygons, strokes, or rect"
    );

    let seamless = args["seamless"].as_bool().unwrap_or(true);
    let stamped = clone_stamp(&buf, &dest_mask, src_pt, dst_pt, seamless);
    if let NodeKind::Image { png_base64, .. } = &mut doc.layers[idx].kind {
        *png_base64 = stamped.to_png_base64()?;
    }
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "pixels_cloned": pixels,
        "seamless_poisson": seamless,
    }))
}

pub(super) fn handle_apply_lens_blur(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let (buf, mask_opt, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image {
            png_base64,
            mask_png_base64,
            ..
        } => (
            RgbaImageBuf::from_png_base64(png_base64)?,
            mask_png_base64.clone(),
            doc.layers[idx].id.clone(),
        ),
        _ => unreachable!(),
    };

    let mask = if let Some(mb64) = mask_opt {
        let (mw, mh, m) = RgbaImageBuf::mask_from_png_base64(&mb64)?;
        ensure!(mw == buf.width && mh == buf.height, "subject mask dimensions do not match photo");
        m
    } else {
        bail!("image layer has no subject mask yet; call design__build_mask first");
    };

    let params = LensBlurParams {
        max_radius: args["radius"].as_f64().unwrap_or(14.0).clamp(1.0, 42.0) as f32,
        focal_y: args["focal_y"].as_f64().unwrap_or(0.88).clamp(0.0, 1.0) as f32,
        far_y: args["far_y"].as_f64().unwrap_or(0.16).clamp(0.0, 1.0) as f32,
        min_bg_fraction: args["min_bg_fraction"].as_f64().unwrap_or(0.12).clamp(0.0, 1.0) as f32,
        highlight_boost: args["highlight_boost"].as_f64().unwrap_or(0.18).clamp(0.0, 0.8) as f32,
    };

    let blurred = apply_lens_blur(&buf, &mask, &params);
    if let NodeKind::Image { png_base64, .. } = &mut doc.layers[idx].kind {
        *png_base64 = blurred.to_png_base64()?;
    }
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "radius": params.max_radius,
        "focal_y": params.focal_y,
        "far_y": params.far_y,
    }))
}

pub(super) fn handle_adjust_photo(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;

    let mut adj = PhotoAdjustments::default();
    if let Some(v) = args["exposure"].as_f64() { adj.exposure = v as f32; }
    if let Some(v) = args["contrast"].as_f64() { adj.contrast = v as f32; }
    if let Some(v) = args["highlights"].as_f64() { adj.highlights = v as f32; }
    if let Some(v) = args["shadows"].as_f64() { adj.shadows = v as f32; }
    if let Some(v) = args["temperature"].as_f64() { adj.temperature = v as f32; }
    if let Some(v) = args["tint"].as_f64() { adj.tint = v as f32; }
    if let Some(v) = args["saturation"].as_f64() { adj.saturation = v as f32; }
    if let Some(v) = args["clarity"].as_f64() { adj.clarity = v as f32; }
    if let Some(v) = args["sharpen"].as_f64() { adj.sharpen = v as f32; }
    if let Some(v) = args["vignette"].as_f64() { adj.vignette = v as f32; }

    let scope = args["scope"].as_str().unwrap_or("all");
    let bake = args["bake"].as_bool().unwrap_or(scope != "all");
    let layer_id = doc.layers[idx].id.clone();

    if let NodeKind::Image {
        png_base64,
        mask_png_base64,
        adjustments,
        ..
    } = &mut doc.layers[idx].kind
    {
        if bake {
            let buf = RgbaImageBuf::from_png_base64(png_base64)?;
            let mask_vec: Option<Vec<u8>> = match scope {
                "subject" => mask_png_base64
                    .as_deref()
                    .and_then(|b| RgbaImageBuf::mask_from_png_base64(b).ok())
                    .map(|(_, _, m)| m),
                "background" => mask_png_base64
                    .as_deref()
                    .and_then(|b| RgbaImageBuf::mask_from_png_base64(b).ok())
                    .map(|(_, _, m)| m.into_iter().map(|v| 255 - v).collect()),
                _ => None,
            };
            let graded = apply_photo_adjustments(&buf, &adj, mask_vec.as_deref());
            *png_base64 = graded.to_png_base64()?;
        } else {
            *adjustments = adj.clone();
        }
    }
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "scope": scope,
        "baked": bake,
        "adjustments": adj,
    }))
}

/// Split a masked photo layer into an independent transparent RGBA foreground subject layer
/// above the editable background layer (Photoshop `Ctrl+J` from subject selection).
pub(super) fn handle_extract_subject(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let bg_layer_id = doc.layers[idx].id.clone();
    let subject_name = args["subject_name"].as_str();
    let decontaminate_fringe = args["decontaminate_fringe"].as_bool().unwrap_or(true);

    let (subject_layer_id, background_layer_id) =
        split_subject_layer_in_doc(&mut doc, &bg_layer_id, subject_name, decontaminate_fringe)?;
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": subject_layer_id,
        "subject_layer_id": subject_layer_id,
        "background_layer_id": background_layer_id,
        "decontaminate_fringe": decontaminate_fringe,
        "total_layers": doc.layers.len(),
        "note": "Subject extracted to an independent transparent foreground layer above the background layer; you can now run `design__generative_fill`, `design__inpaint_remove`, or `design__apply_lens_blur` on `background_layer_id` while keeping 100% original subject pixels crisp on top."
    }))
}

fn build_genfill_selection_mask(
    buf: &RgbaImageBuf,
    subject_mask: Option<&[u8]>,
    args: &Value,
) -> Result<Vec<u8>> {
    let polygons = parse_polygons(args.get("polygons"));
    let strokes = parse_strokes(args.get("strokes"));
    let mut rects: Vec<[f32; 4]> = parse_rect_opt(args.get("rect")).into_iter().collect();
    if let Some(arr) = args["rects"].as_array() {
        for v in arr {
            if let Some(r) = parse_rect_opt(Some(v)) {
                rects.push(r);
            }
        }
    }
    let mut mask = rasterize_regions_mask(buf.width, buf.height, &polygons, &strokes, &rects);

    // Optional shorthand: fill the footprint left behind by an extracted subject on the background layer,
    // or fill the entire background around a subject.
    if let Some(mode) = args["selection_mode"].as_str() {
        let subj = subject_mask.ok_or_else(|| {
            anyhow!("selection_mode `{mode}` requires an existing subject mask; call design__build_mask first")
        })?;
        match mode {
            "subject_footprint" => {
                for i in 0..mask.len() {
                    if subj[i] > 16 {
                        mask[i] = 255;
                    }
                }
            }
            "background" => {
                for i in 0..mask.len() {
                    if subj[i] < 240 {
                        mask[i] = 255u8.saturating_sub(subj[i]);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(mask)
}

/// Photoshop-style Generative Fill (`创成式填充`):
/// 1. Rasterizes the target selection (`polygons` / `strokes` / `rect` / `rects` / `selection_mode`),
/// 2. Optionally subtracts `subject_mask` (`protect_subject: true` by default) so foreground subject
///    pixels are mathematically locked at 100% fidelity,
/// 3. Encodes an OpenAI `/images/edits` RGBA ROI + transparent-hole mask and invokes the host's
///    configured `image_generation` provider (or composites a local `patch_image_path` if given),
/// 4. Composites ONLY pixels inside the selection with edge feathering + Poisson seamless blending.
pub(crate) async fn handle_generative_fill_with_state(
    state: &codex_workspace_mcp::plugin_host::AgentServiceState,
    workspace: &Workspace,
    args: &Value,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let (buf, subject_mask_opt, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image {
            png_base64,
            mask_png_base64,
            ..
        } => {
            let buf = RgbaImageBuf::from_png_base64(png_base64)?;
            let subj = match mask_png_base64.as_deref() {
                Some(b64) if !b64.trim().is_empty() => {
                    let (mw, mh, m) = RgbaImageBuf::mask_from_png_base64(b64)?;
                    if mw == buf.width && mh == buf.height {
                        Some(m)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            (buf, subj, doc.layers[idx].id.clone())
        }
        _ => unreachable!(),
    };

    let raw_sel = build_genfill_selection_mask(&buf, subject_mask_opt.as_deref(), args)?;
    let protect_subject = args["protect_subject"].as_bool().unwrap_or(
        args["selection_mode"].as_str() != Some("subject_footprint"),
    );
    let crop_roi = args["crop_roi"].as_bool().unwrap_or(true);
    let roi_padding = args["roi_padding"].as_u64().unwrap_or(96).clamp(16, 512) as u32;
    let feather_px = args["feather_px"].as_u64().unwrap_or(6).clamp(0, 24) as u32;
    let poisson_blend = args["poisson_blend"].as_bool().unwrap_or(true);

    let prepared = prepare_generative_fill(
        &buf,
        &raw_sel,
        subject_mask_opt.as_deref(),
        protect_subject,
        crop_roi,
        roi_padding,
    )?;

    let (generated_bytes, used_provider, used_model, revised_prompt) =
        if let Some(patch_raw) = args["patch_image_path"].as_str().filter(|s| !s.trim().is_empty()) {
            let patch_path = resolve_design_path(workspace, patch_raw, false)?;
            let bytes = fs::read(&patch_path)
                .with_context(|| format!("failed to read patch_image_path {}", patch_path.display()))?;
            (bytes, "local_patch".to_owned(), "local_patch".to_owned(), None)
        } else {
            let prompt = args["prompt"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    anyhow!(
                        "design__generative_fill requires a non-empty `prompt` describing how to seamlessly complete the selected area"
                    )
                })?;
            let full_prompt = format!(
                "Seamlessly fill ONLY the transparent masked area so it matches the surrounding photo's perspective, lighting, texture, and grain naturally. Do not alter unmasked areas. Instructions: {prompt}"
            );
            let model_override = args["model"].as_str();
            let quality = args["quality"].as_str();
            let out = codex_workspace_mcp::plugin_host::edit_with_mask(
                state,
                prepared.image_png.clone(),
                prepared.mask_png.clone(),
                &full_prompt,
                model_override,
                quality,
                cancel,
            )
            .await?;
            (out.png, out.provider, out.model, out.revised_prompt)
        };

    let composited = composite_generative_fill(
        &buf,
        &generated_bytes,
        &prepared,
        feather_px,
        poisson_blend,
        if protect_subject {
            subject_mask_opt.as_deref()
        } else {
            None
        },
    )?;

    if let NodeKind::Image { png_base64, .. } = &mut doc.layers[idx].kind {
        *png_base64 = composited.to_png_base64()?;
    }
    write_doc(&path, &doc)?;

    let mut res = json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "provider": used_provider,
        "model": used_model,
        "roi": [prepared.roi_x, prepared.roi_y, prepared.roi_w, prepared.roi_h],
        "pixels_filled": prepared.fill_pixel_count,
        "protect_subject": protect_subject,
        "poisson_blend": poisson_blend,
        "feather_px": feather_px,
    });
    if let Some(rp) = revised_prompt {
        res["revised_prompt"] = json!(rp);
    }
    Ok(res)
}

/// Fallback when invoked via the stateless plugin registry (only supports local `patch_image_path`).
pub(super) fn handle_generative_fill_local(workspace: &Workspace, args: &Value) -> Result<Value> {
    let Some(patch_raw) = args["patch_image_path"].as_str().filter(|s| !s.trim().is_empty()) else {
        bail!(
            "design__generative_fill requires host image_generation state (invoke through the agent runtime) or provide `patch_image_path`"
        );
    };
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let (buf, subject_mask_opt, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image {
            png_base64,
            mask_png_base64,
            ..
        } => {
            let buf = RgbaImageBuf::from_png_base64(png_base64)?;
            let subj = mask_png_base64
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .and_then(|b64| RgbaImageBuf::mask_from_png_base64(b64).ok())
                .filter(|(mw, mh, _)| *mw == buf.width && *mh == buf.height)
                .map(|(_, _, m)| m);
            (buf, subj, doc.layers[idx].id.clone())
        }
        _ => unreachable!(),
    };
    let raw_sel = build_genfill_selection_mask(&buf, subject_mask_opt.as_deref(), args)?;
    let protect_subject = args["protect_subject"].as_bool().unwrap_or(
        args["selection_mode"].as_str() != Some("subject_footprint"),
    );
    let crop_roi = args["crop_roi"].as_bool().unwrap_or(true);
    let roi_padding = args["roi_padding"].as_u64().unwrap_or(96).clamp(16, 512) as u32;
    let feather_px = args["feather_px"].as_u64().unwrap_or(6).clamp(0, 24) as u32;
    let poisson_blend = args["poisson_blend"].as_bool().unwrap_or(true);
    let prepared = prepare_generative_fill(
        &buf,
        &raw_sel,
        subject_mask_opt.as_deref(),
        protect_subject,
        crop_roi,
        roi_padding,
    )?;
    let patch_path = resolve_design_path(workspace, patch_raw, false)?;
    let bytes = fs::read(&patch_path)
        .with_context(|| format!("failed to read patch_image_path {}", patch_path.display()))?;
    let composited = composite_generative_fill(
        &buf,
        &bytes,
        &prepared,
        feather_px,
        poisson_blend,
        if protect_subject {
            subject_mask_opt.as_deref()
        } else {
            None
        },
    )?;
    if let NodeKind::Image { png_base64, .. } = &mut doc.layers[idx].kind {
        *png_base64 = composited.to_png_base64()?;
    }
    write_doc(&path, &doc)?;
    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "provider": "local_patch",
        "model": "local_patch",
        "roi": [prepared.roi_x, prepared.roi_y, prepared.roi_w, prepared.roi_h],
        "pixels_filled": prepared.fill_pixel_count,
        "protect_subject": protect_subject,
        "poisson_blend": poisson_blend,
    }))
}
