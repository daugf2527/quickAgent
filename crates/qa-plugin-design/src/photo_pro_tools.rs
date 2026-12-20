//! Pro Photoshop Photo Retouching Tools for the `design` built-in plugin:
//! - `design__liquify` (Push / Pucker / Bloat / Twirl + Freeze Mask)
//! - `design__color_grade_pro` (RGB/R/G/B Monotone Curves + 8-Band Camera Raw HSL Mixer + Presets)
//! - `design__frequency_separation` (Edge-Preserving Low/High Frequency Skin Retouching)
//! - `design__perspective_warp` (Exact 3×3 Homography Quad Warp & Architectural Keystone Upright)

use super::{
    photo_tools::{find_image_layer_index, parse_polygons, parse_rect_opt, parse_strokes},
    read_doc, relative_or_display, resolve_design_path, write_doc,
};
use codex_workspace_mcp::plugin_host::{Workspace, file_edit::display_path};
use anyhow::{Context, Result, anyhow, ensure};
use rust_design::{
    FrequencySeparationParams, LiquifyOp, NodeKind, PerspectiveParams, ProColorGrade, RgbaImageBuf,
    apply_frequency_separation, apply_liquify, apply_perspective_warp, apply_pro_color_grade,
    rasterize_regions_mask,
};
use serde_json::{Value, json};

pub(super) fn handle_liquify(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let (buf, subj_mask_opt, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image {
            png_base64,
            mask_png_base64,
            ..
        } => {
            let buf = RgbaImageBuf::from_png_base64(png_base64)?;
            let mask = mask_png_base64
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .and_then(|b64| RgbaImageBuf::mask_from_png_base64(b64).ok())
                .filter(|(mw, mh, _)| *mw == buf.width && *mh == buf.height)
                .map(|(_, _, m)| m);
            (buf, mask, doc.layers[idx].id.clone())
        }
        _ => unreachable!(),
    };

    let ops_val = args
        .get("ops")
        .ok_or_else(|| anyhow!("design__liquify requires `ops` array"))?;
    let ops: Vec<LiquifyOp> =
        serde_json::from_value(ops_val.clone()).context("invalid liquify `ops` format")?;
    ensure!(!ops.is_empty(), "design__liquify `ops` must not be empty");

    // Optional freeze mask (freeze selected regions and/or freeze background via subject_mask)
    let f_polys = parse_polygons(args.get("freeze_polygons"));
    let f_strokes = parse_strokes(args.get("freeze_strokes"));
    let mut f_rects: Vec<[f32; 4]> = parse_rect_opt(args.get("freeze_rect")).into_iter().collect();
    if let Some(arr) = args["freeze_rects"].as_array() {
        for v in arr {
            if let Some(r) = parse_rect_opt(Some(v)) {
                f_rects.push(r);
            }
        }
    }
    let freeze_background = args["freeze_background"].as_bool().unwrap_or(false);
    let has_explicit_freeze = !f_polys.is_empty() || !f_strokes.is_empty() || !f_rects.is_empty();
    let mut freeze_mask = if has_explicit_freeze || freeze_background {
        Some(rasterize_regions_mask(
            buf.width, buf.height, &f_polys, &f_strokes, &f_rects,
        ))
    } else {
        None
    };
    if freeze_background
        && let (Some(fm), Some(subj)) = (freeze_mask.as_mut(), subj_mask_opt.as_deref())
    {
        for i in 0..fm.len() {
            let bg = 255u8.saturating_sub(subj[i]);
            fm[i] = fm[i].max(bg);
        }
    }

    let (warped, warped_mask) = apply_liquify(
        &buf,
        &ops,
        freeze_mask.as_deref(),
        subj_mask_opt.as_deref(),
    );

    if let NodeKind::Image {
        png_base64,
        mask_png_base64,
        ..
    } = &mut doc.layers[idx].kind
    {
        *png_base64 = warped.to_png_base64()?;
        if let Some(wm) = warped_mask {
            *mask_png_base64 = Some(RgbaImageBuf::mask_to_png_base64(
                warped.width,
                warped.height,
                &wm,
            )?);
        }
    }
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "ops_applied": ops.len(),
        "freeze_background": freeze_background,
    }))
}

pub(super) fn handle_color_grade_pro(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let (buf, subj_mask_opt, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image {
            png_base64,
            mask_png_base64,
            ..
        } => {
            let buf = RgbaImageBuf::from_png_base64(png_base64)?;
            let mask = mask_png_base64
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .and_then(|b64| RgbaImageBuf::mask_from_png_base64(b64).ok())
                .filter(|(mw, mh, _)| *mw == buf.width && *mh == buf.height)
                .map(|(_, _, m)| m);
            (buf, mask, doc.layers[idx].id.clone())
        }
        _ => unreachable!(),
    };

    let mut grade = if let Some(preset_name) = args["preset"].as_str().filter(|s| !s.trim().is_empty()) {
        ProColorGrade::preset(preset_name).ok_or_else(|| {
            anyhow!(
                "unknown preset `{preset_name}`; supported: film_warm, teal_orange, japanese_fresh, portrait_skin"
            )
        })?
    } else {
        ProColorGrade::default()
    };

    if let Some(curves_val) = args.get("curves")
        && curves_val.is_object()
    {
        grade.curves =
            serde_json::from_value(curves_val.clone()).context("invalid `curves` parameter")?;
    }
    if let Some(hsl_val) = args.get("hsl")
        && hsl_val.is_object()
    {
        grade.hsl = serde_json::from_value(hsl_val.clone()).context("invalid `hsl` parameter")?;
    }

    let scope = args["scope"].as_str().unwrap_or("all");
    let scope_mask: Option<Vec<u8>> = match scope {
        "subject" => Some(subj_mask_opt.ok_or_else(|| {
            anyhow!("scope `subject` requires a subject mask; call design__build_mask first")
        })?),
        "background" => Some(
            subj_mask_opt
                .ok_or_else(|| {
                    anyhow!("scope `background` requires a subject mask; call design__build_mask first")
                })?
                .into_iter()
                .map(|v| 255 - v)
                .collect(),
        ),
        _ => None,
    };

    let graded = apply_pro_color_grade(&buf, &grade, scope_mask.as_deref());
    if let NodeKind::Image { png_base64, .. } = &mut doc.layers[idx].kind {
        *png_base64 = graded.to_png_base64()?;
    }
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "scope": scope,
        "preset": args["preset"].as_str(),
        "applied_curves": !grade.curves.is_identity(),
        "applied_hsl": !grade.hsl.is_identity(),
    }))
}

pub(super) fn handle_frequency_separation(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let (buf, subj_mask_opt, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image {
            png_base64,
            mask_png_base64,
            ..
        } => {
            let buf = RgbaImageBuf::from_png_base64(png_base64)?;
            let mask = mask_png_base64
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .and_then(|b64| RgbaImageBuf::mask_from_png_base64(b64).ok())
                .filter(|(mw, mh, _)| *mw == buf.width && *mh == buf.height)
                .map(|(_, _, m)| m);
            (buf, mask, doc.layers[idx].id.clone())
        }
        _ => unreachable!(),
    };

    let mut params = FrequencySeparationParams::default();
    if let Some(v) = args["radius"].as_u64() {
        params.radius = (v as u32).clamp(2, 28);
    }
    if let Some(v) = args["smooth_strength"].as_f64() {
        params.smooth_strength = (v as f32).clamp(0.0, 1.0);
    }
    if let Some(v) = args["texture_preserve"].as_f64() {
        params.texture_preserve = (v as f32).clamp(0.0, 1.25);
    }
    if let Some(v) = args["blemish_soften"].as_f64() {
        params.blemish_soften = (v as f32).clamp(0.0, 1.0);
    }
    if let Some(v) = args["auto_skin_mask"].as_bool() {
        params.auto_skin_mask = v;
    }

    // Optional explicit region mask or `scope: "subject"`
    let polys = parse_polygons(args.get("polygons"));
    let strokes = parse_strokes(args.get("strokes"));
    let rects: Vec<[f32; 4]> = parse_rect_opt(args.get("rect")).into_iter().collect();
    let has_region = !polys.is_empty() || !strokes.is_empty() || !rects.is_empty();

    let region_mask: Option<Vec<u8>> = if has_region {
        Some(rasterize_regions_mask(
            buf.width, buf.height, &polys, &strokes, &rects,
        ))
    } else if args["scope"].as_str() == Some("subject") {
        subj_mask_opt
    } else {
        None
    };

    let retouched = apply_frequency_separation(&buf, &params, region_mask.as_deref());
    if let NodeKind::Image { png_base64, .. } = &mut doc.layers[idx].kind {
        *png_base64 = retouched.to_png_base64()?;
    }
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "radius": params.radius,
        "smooth_strength": params.smooth_strength,
        "texture_preserve": params.texture_preserve,
        "blemish_soften": params.blemish_soften,
        "auto_skin_mask": params.auto_skin_mask,
    }))
}

pub(super) fn handle_perspective_warp(workspace: &Workspace, args: &Value) -> Result<Value> {
    let path = resolve_design_path(workspace, args["path"].as_str().unwrap_or(""), true)?;
    let mut doc = read_doc(&path)?;
    let idx = find_image_layer_index(&doc, args)?;
    let (buf, subj_mask_opt, layer_id) = match &doc.layers[idx].kind {
        NodeKind::Image {
            png_base64,
            mask_png_base64,
            ..
        } => {
            let buf = RgbaImageBuf::from_png_base64(png_base64)?;
            let mask = mask_png_base64
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .and_then(|b64| RgbaImageBuf::mask_from_png_base64(b64).ok())
                .filter(|(mw, mh, _)| *mw == buf.width && *mh == buf.height)
                .map(|(_, _, m)| m);
            (buf, mask, doc.layers[idx].id.clone())
        }
        _ => unreachable!(),
    };

    let mode = args["mode"].as_str().unwrap_or_else(|| {
        if args.get("dst_quad").is_some() {
            "quad"
        } else {
            "keystone"
        }
    });

    let params = match mode {
        "quad" => {
            let dst_quad: [[f32; 2]; 4] = serde_json::from_value(
                args.get("dst_quad")
                    .cloned()
                    .ok_or_else(|| anyhow!("quad mode requires `dst_quad`: [[tl],[tr],[br],[bl]]"))?,
            )
            .context("invalid `dst_quad`")?;
            let src_quad: Option<[[f32; 2]; 4]> = match args.get("src_quad") {
                Some(v) if !v.is_null() => Some(serde_json::from_value(v.clone()).context("invalid `src_quad`")?),
                _ => None,
            };
            let output_size: Option<[u32; 2]> = match args.get("output_size") {
                Some(v) if !v.is_null() => Some(serde_json::from_value(v.clone()).context("invalid `output_size`")?),
                _ => None,
            };
            let transparent_outside = args["transparent_outside"].as_bool().unwrap_or(true);
            PerspectiveParams::Quad {
                src_quad,
                dst_quad,
                output_size,
                transparent_outside,
            }
        }
        _ => PerspectiveParams::Keystone {
            vertical: args["vertical"].as_f64().unwrap_or(0.0) as f32,
            horizontal: args["horizontal"].as_f64().unwrap_or(0.0) as f32,
            rotate_deg: args["rotate_deg"].as_f64().unwrap_or(0.0) as f32,
            auto_crop: args["auto_crop"].as_bool().unwrap_or(true),
        },
    };

    let (warped, warped_mask) =
        apply_perspective_warp(&buf, &params, subj_mask_opt.as_deref())?;
    let new_w = warped.width;
    let new_h = warped.height;

    if let NodeKind::Image {
        png_base64,
        img_width,
        img_height,
        mask_png_base64,
        ..
    } = &mut doc.layers[idx].kind
    {
        *png_base64 = warped.to_png_base64()?;
        *img_width = new_w;
        *img_height = new_h;
        if let Some(wm) = warped_mask {
            *mask_png_base64 = Some(RgbaImageBuf::mask_to_png_base64(new_w, new_h, &wm)?);
        }
    }
    write_doc(&path, &doc)?;

    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "mode": mode,
        "width": new_w,
        "height": new_h,
    }))
}
