//! High-level realistic charcoal/graphite sketch tool handlers:
//! - `design__lift_tone`   (P0: kneaded soft eraser with single-pass lift cap & multi-layer lifting)
//! - `design__hatch_block` (P0: region-driven directional hatch block, 3-120 strokes)
//! - `design__hatch_groups`(P0: multi-direction / multi-scale overlapping hatch composition)
//! - `design__sketch_guide`(P1: dedicated soft mid-grey construction pencil + region fade)
//! - `design__shadow_band` (P1: asymmetric sharp-to-soft 3-5 stroke shadow ribbon)
//! - `design__blend_tone`  (P1: directional blending stump / tortillon with grain & boundary lock)

use crate::{
    DesignVisualScope, parse_blend_mode, parse_vec2, preview, read_doc,
    region_tools::{parse_color_or, parse_points_array, parse_region_shape},
    relative_or_display, resolve_design_path, write_doc,
};
use anyhow::{Result, anyhow, bail, ensure};
use codex_workspace_mcp::plugin_host::{Workspace, file_edit::display_path};
use rust_design::{
    BlendToneParams, DesignDocument, DesignNode, HatchBlockParams, HatchGradient,
    LiftToneParams, NodeKind, RegionShape, Rgba8, ShadowBandParams, ShadowSharpSide,
    SketchGuideParams, TiledBitmap, blend_tone, lift_tone, paint_hatch_block, paint_shadow_band,
    paint_sketch_guide,
};
use serde_json::{Value, json};

fn prepare_preview(
    doc: &DesignDocument,
    args: &Value,
    bounds: Option<[f32; 4]>,
) -> Result<Option<preview::PreparedPreview>> {
    match preview::PreviewOptions::parse(args.get("preview"))? {
        Some(opts) => Ok(Some(preview::prepare_before_bounds(doc, bounds, opts)?)),
        None => Ok(None),
    }
}

fn region_bounds(shape: &RegionShape) -> Option<[f32; 4]> {
    match shape {
        RegionShape::Polygon { points, .. } => {
            if points.is_empty() {
                return None;
            }
            strokes_bounds(std::slice::from_ref(points), 4.0)
        }
        RegionShape::Ellipse { cx, cy, rx, ry, .. } => {
            let r = rx.abs().max(ry.abs());
            Some([cx - r, cy - r, (r * 2.0).max(1.0), (r * 2.0).max(1.0)])
        }
        RegionShape::Rect {
            x,
            y,
            width,
            height,
            ..
        } => Some([*x, *y, width.max(1.0), height.max(1.0)]),
        RegionShape::Band { points, width, .. } => {
            strokes_bounds(std::slice::from_ref(points), width.abs() * 0.6 + 4.0)
        }
    }
}

fn strokes_bounds(strokes: &[Vec<[f32; 2]>], pad: f32) -> Option<[f32; 4]> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for s in strokes {
        for &[x, y] in s {
            if x.is_finite() && y.is_finite() {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if min_x <= max_x && min_y <= max_y {
        Some([
            min_x - pad,
            min_y - pad,
            (max_x - min_x + pad * 2.0).max(1.0),
            (max_y - min_y + pad * 2.0).max(1.0),
        ])
    } else {
        None
    }
}

fn parse_strokes_list(args: &Value) -> Vec<Vec<[f32; 2]>> {
    let mut out = Vec::new();
    if let Some(arr) = args["strokes"].as_array() {
        for item in arr {
            let pts = if item.is_object() {
                parse_points_array(item.get("points"))
            } else {
                parse_points_array(Some(item))
            };
            if !pts.is_empty() {
                out.push(pts);
            }
        }
    } else if let Some(pts) = args.get("points") {
        let parsed = parse_points_array(Some(pts));
        if !parsed.is_empty() {
            out.push(parsed);
        }
    }
    out
}

fn ensure_raster_layer(doc: &mut DesignDocument, args: &Value, default_name: &str) -> Result<usize> {
    if let Some(id) = args["layer_id"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let idx = doc
            .layers
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| anyhow!("layer_id not found: {id}"))?;
        ensure!(doc.layers[idx].is_raster(), "layer `{id}` is not a raster layer");
        return Ok(idx);
    }
    let layer_name = args["layer_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_name);
    if let Some(idx) = doc
        .layers
        .iter()
        .rposition(|n| n.is_raster() && n.name == layer_name)
    {
        return Ok(idx);
    }
    let mut node = DesignNode::new(
        layer_name,
        NodeKind::Raster {
            bitmap: TiledBitmap::new(),
        },
    );
    if let Some(bm) = args["blend_mode"].as_str() {
        node.blend_mode = parse_blend_mode(bm)?;
    }
    if let Some(op) = args["layer_opacity"].as_f64() {
        node.opacity = (op as f32).clamp(0.0, 1.0);
    }
    if let Some(clip) = args["clip_to_below"].as_bool() {
        node.clip_to_below = clip;
    }
    doc.layers.push(node);
    Ok(doc.layers.len() - 1)
}

fn apply_layer_props(node: &mut DesignNode, args: &Value) -> Result<()> {
    if let Some(bm) = args["blend_mode"].as_str() {
        node.blend_mode = parse_blend_mode(bm)?;
    }
    if let Some(op) = args["layer_opacity"].as_f64() {
        node.opacity = (op as f32).clamp(0.0, 1.0);
    }
    if let Some(clip) = args["clip_to_below"].as_bool() {
        node.clip_to_below = clip;
    }
    Ok(())
}

fn parse_hatch_block(obj: &Value, fallback_color: Rgba8, seed_offset: u32) -> Result<HatchBlockParams> {
    let region_val = obj.get("region").or_else(|| obj.get("shape")).unwrap_or(obj);
    let region = parse_region_shape(region_val)?;
    let color = parse_color_or(obj.get("color"), fallback_color);
    let angle_deg = obj["angle_deg"]
        .as_f64()
        .or_else(|| obj["angle"].as_f64())
        .unwrap_or(-45.0) as f32;
    let count = obj["count"].as_u64().unwrap_or(20).clamp(1, 160) as usize;
    let stroke_width = obj["stroke_width"]
        .as_f64()
        .or_else(|| obj["width"].as_f64())
        .unwrap_or(8.0) as f32;
    let overlap = obj["overlap"].as_f64().unwrap_or(0.55) as f32;
    let opacity = obj["opacity"].as_f64().unwrap_or(0.16) as f32;
    let hardness = obj["hardness"].as_f64().unwrap_or(0.42) as f32;
    let grain = obj["grain"].as_f64().unwrap_or(0.42) as f32;
    let edge_softness = obj["edge_softness"].as_f64().unwrap_or(0.35) as f32;
    let passes = obj["passes"].as_u64().unwrap_or(1).clamp(1, 5) as usize;
    let alpha_lock = obj["alpha_lock"].as_bool().unwrap_or(false);
    let seed = obj["seed"]
        .as_u64()
        .map(|s| s as u32)
        .unwrap_or(7u32.wrapping_add(seed_offset));
    let gradient = if let Some(g) = obj.get("gradient").and_then(Value::as_object) {
        let from = parse_vec2(g.get("from")).ok_or_else(|| anyhow!("gradient.from required"))?;
        let to = parse_vec2(g.get("to")).ok_or_else(|| anyhow!("gradient.to required"))?;
        Some(HatchGradient {
            from,
            to,
            opacity_from: g.get("opacity_from").and_then(Value::as_f64).unwrap_or(1.0) as f32,
            opacity_to: g.get("opacity_to").and_then(Value::as_f64).unwrap_or(0.15) as f32,
        })
    } else {
        None
    };
    Ok(HatchBlockParams {
        region,
        color,
        angle_deg,
        count,
        stroke_width,
        overlap,
        opacity,
        hardness,
        grain,
        edge_softness,
        passes,
        gradient,
        alpha_lock,
        seed,
    })
}

fn resolve_target_raster_indices(doc: &DesignDocument, args: &Value) -> Result<Vec<usize>> {
    let mut indices = Vec::new();
    if let Some(arr) = args["layer_ids"].as_array() {
        for v in arr {
            if let Some(id) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(idx) = doc.layers.iter().position(|n| n.id == id && n.is_raster())
                    && !indices.contains(&idx)
                {
                    indices.push(idx);
                }
            }
        }
    }
    if let Some(arr) = args["layer_names"].as_array() {
        for v in arr {
            if let Some(name) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                for (idx, n) in doc.layers.iter().enumerate() {
                    if n.is_raster() && n.name == name && !indices.contains(&idx) {
                        indices.push(idx);
                    }
                }
            }
        }
    }
    if indices.is_empty() {
        if let Some(id) = args["layer_id"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            let idx = doc
                .layers
                .iter()
                .position(|n| n.id == id && n.is_raster())
                .ok_or_else(|| anyhow!("raster layer_id not found: {id}"))?;
            indices.push(idx);
        } else if let Some(name) = args["layer_name"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            let idx = doc
                .layers
                .iter()
                .rposition(|n| n.is_raster() && n.name == name)
                .ok_or_else(|| anyhow!("raster layer_name not found: {name}"))?;
            indices.push(idx);
        } else if let Some(idx) = doc.layers.iter().rposition(|n| n.is_raster()) {
            indices.push(idx);
        }
    }
    ensure!(
        !indices.is_empty(),
        "lift_tone found no matching raster layers"
    );
    Ok(indices)
}

fn lift_tone_on_indices(
    doc: &mut DesignDocument,
    indices: &[usize],
    params: &LiftToneParams,
) -> rust_design::LiftToneReport {
    // Borrow disjoint mutable `&mut TiledBitmap` slices safely across multiple layers.
    let mut total_pixels = 0usize;
    let mut layers_touched = 0usize;
    let mut max_lift = 0.0f32;
    for &idx in indices {
        if let Some(node) = doc.layers.get_mut(idx)
            && let NodeKind::Raster { bitmap } = &mut node.kind
        {
            let mut single = [bitmap];
            let rep = lift_tone(&mut single, params);
            total_pixels += rep.pixels_lifted;
            layers_touched += rep.layers_touched;
            max_lift = max_lift.max(rep.max_applied_lift);
        }
    }
    rust_design::LiftToneReport {
        pixels_lifted: total_pixels,
        layers_touched,
        max_applied_lift: max_lift,
    }
}

pub(crate) fn handle_lift_tone(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;

    let strokes = parse_strokes_list(args);
    let region = args
        .get("region")
        .or_else(|| args.get("shape"))
        .map(parse_region_shape)
        .transpose()?;
    ensure!(
        !strokes.is_empty() || region.is_some(),
        "design__lift_tone requires `strokes`/`points` or `region`"
    );

    let indices = resolve_target_raster_indices(&doc, args)?;
    let strength = args["strength"].as_f64().unwrap_or(0.18) as f32;
    let max_lift = args["max_lift"].as_f64().unwrap_or(strength.max(0.28) as f64) as f32;
    let radius = args["radius"].as_f64().unwrap_or(28.0) as f32;
    let preview_bounds = region
        .as_ref()
        .and_then(region_bounds)
        .or_else(|| strokes_bounds(&strokes, radius));
    let prepared_preview = prepare_preview(&doc, args, preview_bounds)?;
    let params = LiftToneParams {
        strokes,
        region,
        radius,
        softness: args["softness"].as_f64().unwrap_or(0.85) as f32,
        strength,
        max_lift,
        angle_deg: args["angle_deg"].as_f64().unwrap_or(0.0) as f32,
        roundness: args["roundness"].as_f64().unwrap_or(0.80) as f32,
        preserve_grain: args["preserve_grain"].as_f64().unwrap_or(0.55) as f32,
        taper_ends: args["taper_ends"].as_bool().unwrap_or(true),
        seed: args["seed"].as_u64().unwrap_or(101) as u32,
    };

    let rep = lift_tone_on_indices(&mut doc, &indices, &params);
    write_doc(&path, &doc)?;

    let touched_ids: Vec<String> = indices.iter().map(|&i| doc.layers[i].id.clone()).collect();
    let mut out = json!({
        "ok": true,
        "path": relative_or_display(workspace, &path),
        "absolute_path": display_path(&path),
        "layer_id": touched_ids.first().cloned().unwrap_or_default(),
        "layer_ids": touched_ids,
        "layers_touched": rep.layers_touched,
        "pixels_lifted": rep.pixels_lifted,
        "max_applied_lift": rep.max_applied_lift,
    });
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}

pub(crate) fn handle_hatch_block(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;
    let params = parse_hatch_block(args, Rgba8::rgb(0x2B, 0x29, 0x27), 0)?;
    let prepared_preview = prepare_preview(&doc, args, region_bounds(&params.region))?;

    let idx = ensure_raster_layer(&mut doc, args, "排线块图层")?;
    apply_layer_props(&mut doc.layers[idx], args)?;

    let rep = match &mut doc.layers[idx].kind {
        NodeKind::Raster { bitmap } => paint_hatch_block(bitmap, &params),
        _ => unreachable!(),
    };
    write_doc(&path, &doc)?;

    let mut out = json!({
        "ok": true,
        "path": relative_or_display(workspace, &path),
        "absolute_path": display_path(&path),
        "layer_id": doc.layers[idx].id,
        "layer_name": doc.layers[idx].name,
        "strokes_drawn": rep.strokes_drawn,
        "pixels_touched": rep.pixels_touched,
        "bounds": rep.bounds,
    });
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}

pub(crate) fn handle_hatch_groups(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;
    let prepared_preview = prepare_preview(&doc, args, None)?;

    let groups = args["groups"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| anyhow!("design__hatch_groups requires a non-empty `groups` array"))?;
    let default_color = parse_color_or(args.get("color"), Rgba8::rgb(0x2B, 0x29, 0x27));
    let default_idx = ensure_raster_layer(&mut doc, args, "多向排线图层")?;
    apply_layer_props(&mut doc.layers[default_idx], args)?;

    let mut total_strokes = 0usize;
    let mut total_pixels = 0usize;
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for (gi, g) in groups.iter().enumerate() {
        let target_idx = if g.get("layer_id").is_some() || g.get("layer_name").is_some() {
            let idx = ensure_raster_layer(&mut doc, g, "多向排线图层")?;
            apply_layer_props(&mut doc.layers[idx], g)?;
            idx
        } else {
            default_idx
        };
        let params = parse_hatch_block(g, default_color, (gi as u32 + 1) * 131)?;
        let rep = match &mut doc.layers[target_idx].kind {
            NodeKind::Raster { bitmap } => paint_hatch_block(bitmap, &params),
            _ => unreachable!(),
        };
        total_strokes += rep.strokes_drawn;
        total_pixels += rep.pixels_touched;
        if rep.bounds[2] > 0.0 && rep.bounds[3] > 0.0 {
            min_x = min_x.min(rep.bounds[0]);
            min_y = min_y.min(rep.bounds[1]);
            max_x = max_x.max(rep.bounds[0] + rep.bounds[2]);
            max_y = max_y.max(rep.bounds[1] + rep.bounds[3]);
        }
    }
    write_doc(&path, &doc)?;

    let union_bounds = if min_x < max_x && min_y < max_y {
        [min_x, min_y, max_x - min_x, max_y - min_y]
    } else {
        [0.0, 0.0, doc.artboard.width, doc.artboard.height]
    };

    let mut out = json!({
        "ok": true,
        "path": relative_or_display(workspace, &path),
        "absolute_path": display_path(&path),
        "layer_id": doc.layers[default_idx].id,
        "layer_name": doc.layers[default_idx].name,
        "group_count": groups.len(),
        "strokes_drawn": total_strokes,
        "pixels_touched": total_pixels,
        "bounds": union_bounds,
    });
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}

pub(crate) fn handle_sketch_guide(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;
    let prepared_preview = prepare_preview(&doc, args, None)?;

    let mode = args["mode"]
        .as_str()
        .unwrap_or("draw")
        .trim()
        .to_ascii_lowercase();
    let idx = ensure_raster_layer(&mut doc, args, "00 柔边起形辅助层")?;
    apply_layer_props(&mut doc.layers[idx], args)?;

    let mut out = match mode.as_str() {
        "draw" => {
            let strokes = parse_strokes_list(args);
            ensure!(
                !strokes.is_empty(),
                "design__sketch_guide(mode='draw') requires `strokes` or `points`"
            );
            let params = SketchGuideParams {
                strokes,
                color: parse_color_or(args.get("color"), Rgba8::rgb(0x6E, 0x6C, 0x68)),
                width: args["width"].as_f64().unwrap_or(3.2) as f32,
                softness: args["softness"].as_f64().unwrap_or(0.72) as f32,
                opacity: args["opacity"].as_f64().unwrap_or(0.18) as f32,
                grain: args["grain"].as_f64().unwrap_or(0.35) as f32,
                edge_falloff: args["edge_falloff"].as_f64().unwrap_or(0.75) as f32,
                entry_pressure: args["entry_pressure"].as_f64().unwrap_or(0.25) as f32,
                mid_pressure: args["mid_pressure"].as_f64().unwrap_or(0.85) as f32,
                exit_pressure: args["exit_pressure"].as_f64().unwrap_or(0.20) as f32,
            };
            let drawn = match &mut doc.layers[idx].kind {
                NodeKind::Raster { bitmap } => paint_sketch_guide(bitmap, &params),
                _ => unreachable!(),
            };
            json!({
                "ok": true,
                "mode": "draw",
                "strokes_drawn": drawn,
            })
        }
        "fade" => {
            let strength = args["fade_strength"]
                .as_f64()
                .or_else(|| args["strength"].as_f64())
                .unwrap_or(0.45) as f32;
            if let Some(region_val) = args.get("region").or_else(|| args.get("shape")) {
                let region = parse_region_shape(region_val)?;
                let rep = lift_tone_on_indices(
                    &mut doc,
                    &[idx],
                    &LiftToneParams {
                        region: Some(region),
                        radius: args["feather_px"].as_f64().unwrap_or(24.0) as f32,
                        softness: 0.9,
                        strength,
                        max_lift: strength.clamp(0.05, 0.95),
                        preserve_grain: 0.4,
                        ..Default::default()
                    },
                );
                json!({
                    "ok": true,
                    "mode": "fade",
                    "pixels_faded": rep.pixels_lifted,
                })
            } else {
                // Fade the whole guide layer smoothly via layer opacity reduction.
                let next_op = (doc.layers[idx].opacity * (1.0 - strength.clamp(0.05, 0.95))).clamp(0.0, 1.0);
                doc.layers[idx].opacity = next_op;
                json!({
                    "ok": true,
                    "mode": "fade",
                    "layer_opacity": next_op,
                })
            }
        }
        other => bail!("unsupported sketch_guide mode `{other}` (use `draw` or `fade`)"),
    };

    write_doc(&path, &doc)?;
    if let Some(obj) = out.as_object_mut() {
        obj.insert("path".into(), json!(relative_or_display(workspace, &path)));
        obj.insert("absolute_path".into(), json!(display_path(&path)));
        obj.insert("layer_id".into(), json!(doc.layers[idx].id));
        obj.insert("layer_name".into(), json!(doc.layers[idx].name));
    }
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}

pub(crate) fn handle_shadow_band(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;
    let prepared_preview = prepare_preview(&doc, args, None)?;

    let idx = ensure_raster_layer(&mut doc, args, "阴影面图层")?;
    apply_layer_props(&mut doc.layers[idx], args)?;

    let bands: Vec<&Value> = if let Some(arr) = args["bands"].as_array() {
        arr.iter().collect()
    } else {
        vec![args]
    };
    ensure!(!bands.is_empty(), "design__shadow_band requires `points` or `bands`");

    let default_color = parse_color_or(args.get("color"), Rgba8::rgb(0x28, 0x26, 0x24));
    let mut total_strokes = 0usize;
    for (bi, b) in bands.iter().enumerate() {
        let points = parse_points_array(b.get("points"));
        ensure!(points.len() >= 2, "shadow_band requires at least 2 points");
        let widths = b["widths"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_f64).map(|v| v as f32).collect())
            .unwrap_or_default();
        let sharp_side = match b["sharp_side"]
            .as_str()
            .unwrap_or("left")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "right" => ShadowSharpSide::Right,
            _ => ShadowSharpSide::Left,
        };
        let params = ShadowBandParams {
            points,
            width: b["width"].as_f64().unwrap_or(14.0) as f32,
            widths,
            sharp_side,
            stroke_count: b["stroke_count"].as_u64().unwrap_or(4).clamp(2, 10) as usize,
            color: parse_color_or(b.get("color"), default_color),
            opacity: b["opacity"].as_f64().unwrap_or(0.34) as f32,
            grain: b["grain"].as_f64().unwrap_or(0.42) as f32,
            taper_ends: b["taper_ends"].as_bool().unwrap_or(true),
            breakup: b["breakup"].as_f64().unwrap_or(0.12) as f32,
            alpha_lock: b["alpha_lock"].as_bool().unwrap_or(false),
            seed: b["seed"].as_u64().map(|s| s as u32).unwrap_or(29 + bi as u32 * 59),
        };
        if let NodeKind::Raster { bitmap } = &mut doc.layers[idx].kind {
            total_strokes += paint_shadow_band(bitmap, &params);
        }
    }
    write_doc(&path, &doc)?;

    let mut out = json!({
        "ok": true,
        "path": relative_or_display(workspace, &path),
        "absolute_path": display_path(&path),
        "layer_id": doc.layers[idx].id,
        "layer_name": doc.layers[idx].name,
        "band_count": bands.len(),
        "strokes_drawn": total_strokes,
    });
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}

pub(crate) fn handle_blend_tone(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;

    let strokes = parse_strokes_list(args);
    ensure!(
        !strokes.is_empty(),
        "design__blend_tone requires `strokes` or `points`"
    );
    let indices = resolve_target_raster_indices(&doc, args)?;
    let clip_polygon = args
        .get("clip_polygon")
        .map(|v| parse_points_array(Some(v)))
        .filter(|pts| pts.len() >= 3);
    let radius = args["radius"].as_f64().unwrap_or(16.0) as f32;
    let prepared_preview = prepare_preview(&doc, args, strokes_bounds(&strokes, radius))?;
    let params = BlendToneParams {
        strokes,
        radius,
        strength: args["strength"].as_f64().unwrap_or(0.42) as f32,
        carry: args["carry"].as_f64().unwrap_or(0.55) as f32,
        preserve_grain: args["preserve_grain"].as_f64().unwrap_or(0.45) as f32,
        clip_polygon,
        alpha_lock: args["alpha_lock"].as_bool().unwrap_or(false),
        seed: args["seed"].as_u64().unwrap_or(53) as u32,
    };

    let mut total_blended = 0usize;
    for &idx in &indices {
        if let NodeKind::Raster { bitmap } = &mut doc.layers[idx].kind {
            total_blended += blend_tone(bitmap, &params);
        }
    }
    write_doc(&path, &doc)?;

    let mut out = json!({
        "ok": true,
        "path": relative_or_display(workspace, &path),
        "absolute_path": display_path(&path),
        "layer_id": doc.layers[indices[0]].id,
        "pixels_blended": total_blended,
    });
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}

pub(crate) fn definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "design__lift_tone",
            "description": "素描可塑软橡皮降色工具（柔边提亮/塑造发束与体积层次）：内置单次行程降色上限（max_lift），同一笔反复擦过也不会突然擦出白洞；支持保留纸纹颗粒（preserve_grain）、扁平方向与跨多个指定图层（layer_ids/layer_names）同步柔和提亮。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "目标 .qdesign 路径" },
                    "layer_id": { "type": "string" },
                    "layer_name": { "type": "string" },
                    "layer_ids": { "type": "array", "items": { "type": "string" }, "description": "跨层降色：同时对多个图层 ID 均匀提亮" },
                    "layer_names": { "type": "array", "items": { "type": "string" }, "description": "跨层降色：同时对多个图层名称均匀提亮" },
                    "strokes": { "type": "array", "description": "软橡皮擦拭轨迹数组（每项为点数组 [[x,y],...] 或 {points}）" },
                    "points": { "type": "array", "description": "单条擦拭轨迹 [[x,y],...]" },
                    "region": { "type": "object", "description": "可选区域降色（polygon/ellipse/rect/band）" },
                    "radius": { "type": "number", "description": "软橡皮半径 px（默认 28）" },
                    "softness": { "type": "number", "description": "柔边程度 0.05..1（默认 0.85）" },
                    "strength": { "type": "number", "description": "单次降色力度 0.01..0.95（默认 0.18）" },
                    "max_lift": { "type": "number", "description": "单次行程最大降色上限 0.02..0.95（防止慢速重复盖印擦穿成白洞）" },
                    "angle_deg": { "type": "number", "description": "橡皮方向角（配合 roundness 塑造棱角提亮）" },
                    "roundness": { "type": "number", "description": "扁平度 0.15..1（默认 0.80）" },
                    "preserve_grain": { "type": "number", "description": "纸纹颗粒保留 0..1（默认 0.55）" },
                    "taper_ends": { "type": "boolean" },
                    "preview": { "oneOf": [{ "type": "boolean" }, { "type": "object" }] }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "design__hatch_block",
            "description": "素描排色块工具：按区域几何直接组织一组自然错落的直线排线叠成灰面（既支持 3～4 笔局部细节阴影块，也支持 30～60 笔大面积灰面铺调），支持方向、笔数、笔宽、重叠率、边界柔和度、多遍叠压与内部深浅渐变。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "layer_id": { "type": "string" },
                    "layer_name": { "type": "string" },
                    "region": { "type": "object", "description": "目标排色区域（polygon/ellipse/rect/band）" },
                    "color": { "type": "string", "description": "石墨/炭笔颜色（默认 #2B2927）" },
                    "angle_deg": { "type": "number", "description": "排线方向角（默认 -45°）" },
                    "count": { "type": "integer", "description": "排线笔数 1..160（3~4 笔可做局部阴影块，20~60 笔做大灰面）" },
                    "stroke_width": { "type": "number", "description": "单根笔触宽度 px（默认 8）" },
                    "overlap": { "type": "number", "description": "相邻笔触重叠率 0..0.92（默认 0.55，越大越连成整片灰面）" },
                    "opacity": { "type": "number", "description": "单笔不透明度 0.01..1（默认 0.16）" },
                    "hardness": { "type": "number", "description": "边缘硬度 0.08..0.95（默认 0.42）" },
                    "grain": { "type": "number", "description": "纸纹颗粒 0..1（默认 0.42）" },
                    "edge_softness": { "type": "number", "description": "边缘柔和与起止错落度 0..1（默认 0.35）" },
                    "passes": { "type": "integer", "description": "叠压遍数 1..5（默认 1）" },
                    "gradient": { "type": "object", "description": "可选区域内部深浅过渡 {from, to, opacity_from, opacity_to}" },
                    "alpha_lock": { "type": "boolean" },
                    "blend_mode": { "type": "string" },
                    "layer_opacity": { "type": "number" },
                    "clip_to_below": { "type": "boolean" },
                    "seed": { "type": "integer" },
                    "preview": { "oneOf": [{ "type": "boolean" }, { "type": "object" }] }
                },
                "required": ["path", "region"]
            }
        }),
        json!({
            "name": "design__hatch_groups",
            "description": "多方向、多尺度排色块组合工具：一次按顺序叠加多个不同角度、不同笔宽与不同笔数的排线块（例如 75°×35 大灰面 + 55°×20 转折 + 20°×4 局部阴影），自然表现弧形转折与局部叠压。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "layer_id": { "type": "string" },
                    "layer_name": { "type": "string" },
                    "color": { "type": "string" },
                    "blend_mode": { "type": "string" },
                    "layer_opacity": { "type": "number" },
                    "clip_to_below": { "type": "boolean" },
                    "groups": {
                        "type": "array",
                        "description": "排色块数组，每项同 design__hatch_block 参数（region/angle_deg/count/stroke_width/overlap/opacity/edge_softness/gradient 等）",
                        "items": { "type": "object" }
                    },
                    "preview": { "oneOf": [{ "type": "boolean" }, { "type": "object" }] }
                },
                "required": ["path", "groups"]
            }
        }),
        json!({
            "name": "design__sketch_guide",
            "description": "素描专用柔边起形笔：中灰低不透明度、轻入轻出软边石墨颗粒，默认落在独立起形辅助层（不抢后续明暗空间）；铺调后可调用 mode='fade' 按区域或整层柔化减淡，让起形线自然融入灰面。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "mode": { "type": "string", "enum": ["draw", "fade"], "description": "draw=绘制柔边起形线；fade=铺调后按区域或整层减淡起形线" },
                    "layer_id": { "type": "string" },
                    "layer_name": { "type": "string", "description": "默认「00 柔边起形辅助层」" },
                    "strokes": { "type": "array" },
                    "points": { "type": "array" },
                    "region": { "type": "object", "description": "mode='fade' 时可选的局部减淡区域" },
                    "color": { "type": "string", "description": "默认中灰 #6E6C68" },
                    "width": { "type": "number", "description": "线宽 px（默认 3.2）" },
                    "softness": { "type": "number", "description": "柔边度 0.1..0.95（默认 0.72）" },
                    "opacity": { "type": "number", "description": "不透明度 0.03..0.45（默认 0.18）" },
                    "grain": { "type": "number" },
                    "edge_falloff": { "type": "number" },
                    "entry_pressure": { "type": "number" },
                    "mid_pressure": { "type": "number" },
                    "exit_pressure": { "type": "number" },
                    "fade_strength": { "type": "number", "description": "mode='fade' 时的减淡幅度 0.05..0.95（默认 0.45）" },
                    "preview": { "oneOf": [{ "type": "boolean" }, { "type": "object" }] }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "design__shadow_band",
            "description": "非对称阴影面/阴影线工具（一侧清晰交界、另一侧由 3～5 笔渐淡排线柔和融入灰面）：专用于替代生硬黑勾线，刻画发束叠压、双眼皮褶皱、鼻翼转折、唇缝与指缝遮挡，支持沿路径变宽、两头渐隐与自然局部断开。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "layer_id": { "type": "string" },
                    "layer_name": { "type": "string" },
                    "points": { "type": "array", "description": "阴影交界路径 [[x,y],...]" },
                    "bands": { "type": "array", "description": "批量绘制多条阴影面", "items": { "type": "object" } },
                    "width": { "type": "number", "description": "阴影面基础宽度 px（默认 14）" },
                    "widths": { "type": "array", "items": { "type": "number" }, "description": "可选沿路径变化宽度数组" },
                    "sharp_side": { "type": "string", "enum": ["left", "right"], "description": "清晰明暗交界位于路径哪一侧（另一侧自动柔和扩散）" },
                    "stroke_count": { "type": "integer", "description": "构成阴影面的实际排线笔数 2..10（默认 4）" },
                    "color": { "type": "string" },
                    "opacity": { "type": "number" },
                    "grain": { "type": "number" },
                    "taper_ends": { "type": "boolean" },
                    "breakup": { "type": "number", "description": "自然局部断开感 0..0.8（默认 0.12）" },
                    "alpha_lock": { "type": "boolean" },
                    "blend_mode": { "type": "string" },
                    "layer_opacity": { "type": "number" },
                    "preview": { "oneOf": [{ "type": "boolean" }, { "type": "object" }] }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "design__blend_tone",
            "description": "纸擦笔局部匀色工具（Tortillon）：顺着擦拭方向将深色石墨自然带入相邻浅灰面，同时保留纸纹颗粒与部分排线肌理，不变成油腻高斯模糊；支持 clip_polygon 严格禁止跨越形体边界。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "layer_id": { "type": "string" },
                    "layer_name": { "type": "string" },
                    "strokes": { "type": "array", "description": "擦笔过渡路径数组" },
                    "points": { "type": "array", "description": "单条擦笔路径 [[x,y],...]" },
                    "radius": { "type": "number", "description": "纸擦笔半径 px（默认 16）" },
                    "strength": { "type": "number", "description": "匀色力度 0.05..0.90（默认 0.42）" },
                    "carry": { "type": "number", "description": "深色石墨顺方向带色距离 0.10..0.90（默认 0.55）" },
                    "preserve_grain": { "type": "number", "description": "纸纹与排线肌理保留度 0..1（默认 0.45）" },
                    "clip_polygon": { "type": "array", "description": "可选形体边界多边形 [[x,y],...]，严禁匀色越界" },
                    "alpha_lock": { "type": "boolean" },
                    "preview": { "oneOf": [{ "type": "boolean" }, { "type": "object" }] }
                },
                "required": ["path"]
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch;
    use tempfile::tempdir;

    #[test]
    fn all_six_sketch_tools_validate_and_execute_end_to_end() {
        for def in definitions() {
            let name = def["name"].as_str().unwrap();
            jsonschema::validator_for(&def["inputSchema"])
                .unwrap_or_else(|e| panic!("invalid schema for {name}: {e}"));
        }

        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path().to_path_buf()).unwrap();
        dispatch(
            &ws,
            "design__create_document",
            &json!({ "path": "portrait.qdesign", "width": 512, "height": 512 }),
        )
        .unwrap();

        // 1. Soft guide line + fade
        let g = dispatch(
            &ws,
            "design__sketch_guide",
            &json!({
                "path": "portrait.qdesign",
                "mode": "draw",
                "points": [[80, 120], [260, 140], [420, 130]]
            }),
        )
        .unwrap();
        assert_eq!(g["strokes_drawn"], 1);

        // 2. Hatch block + multi-direction hatch groups
        let hb = dispatch(
            &ws,
            "design__hatch_block",
            &json!({
                "path": "portrait.qdesign",
                "layer_name": "头发灰面",
                "region": { "kind": "ellipse", "cx": 256, "cy": 256, "rx": 120, "ry": 100 },
                "angle_deg": 65,
                "count": 24,
                "stroke_width": 12,
                "overlap": 0.65,
                "opacity": 0.25,
                "passes": 2
            }),
        )
        .unwrap();
        assert!(hb["pixels_touched"].as_u64().unwrap() > 1000);

        let hg = dispatch(
            &ws,
            "design__hatch_groups",
            &json!({
                "path": "portrait.qdesign",
                "layer_name": "头发转折",
                "groups": [
                    { "region": { "kind": "rect", "x": 160, "y": 180, "width": 160, "height": 120 }, "angle_deg": 55, "count": 16, "stroke_width": 10 },
                    { "region": { "kind": "rect", "x": 200, "y": 210, "width": 80, "height": 60 }, "angle_deg": 20, "count": 4, "stroke_width": 6 }
                ]
            }),
        )
        .unwrap();
        assert_eq!(hg["group_count"], 2);
        assert!(hg["strokes_drawn"].as_u64().unwrap() >= 10);

        // 3. Multi-layer kneaded soft eraser lift_tone
        let lt = dispatch(
            &ws,
            "design__lift_tone",
            &json!({
                "path": "portrait.qdesign",
                "layer_names": ["头发灰面", "头发转折"],
                "points": [[210, 240], [290, 240]],
                "radius": 26,
                "strength": 0.22,
                "max_lift": 0.28
            }),
        )
        .unwrap();
        assert_eq!(lt["layers_touched"], 2);
        assert!(lt["pixels_lifted"].as_u64().unwrap() > 200);

        // 4. Asymmetric shadow band + tortillon blend_tone
        let sb = dispatch(
            &ws,
            "design__shadow_band",
            &json!({
                "path": "portrait.qdesign",
                "layer_name": "头发灰面",
                "points": [[180, 260], [260, 275], [330, 265]],
                "width": 14,
                "sharp_side": "left",
                "stroke_count": 4
            }),
        )
        .unwrap();
        assert_eq!(sb["strokes_drawn"], 4);

        let bt = dispatch(
            &ws,
            "design__blend_tone",
            &json!({
                "path": "portrait.qdesign",
                "layer_name": "头发灰面",
                "points": [[220, 250], [220, 300]],
                "radius": 16,
                "strength": 0.45,
                "carry": 0.6
            }),
        )
        .unwrap();
        assert!(bt["pixels_blended"].as_u64().unwrap() > 50);

        // 5. Fade the soft guide layer
        let gf = dispatch(
            &ws,
            "design__sketch_guide",
            &json!({ "path": "portrait.qdesign", "mode": "fade", "fade_strength": 0.5 }),
        )
        .unwrap();
        assert_eq!(gf["mode"], "fade");
    }
}
