//! AI-native Dynamic Art Textbook tools:
//! - `design__paint_region`: renders entire tonal/hatching/form/watercolor/glow/eraser blocks
//!   with authentic paper tooth and `alpha_lock` in one call (no stroke-by-stroke coordinate spam).
//! - `design__draw_structure`: draws clean, toggleable textbook structural analysis guides
//!   (axes, proportion ticks, cranial/volume ellipses, plane breakdowns, light arrows) onto
//!   a single `结构辅助层`.
//! - `design__record_step`: captures a numbered step snapshot + art-principle caption into
//!   `doc.steps` so the user can flip through the live art textbook step-by-step.

use super::{
    DesignVisualScope, find_installed_brush, load_installed_brushes, parse_blend_mode, parse_vec2,
    preview, read_doc, relative_or_display, resolve_design_path, write_doc,
};
use codex_workspace_mcp::plugin_host::{Workspace, file_edit::display_path};
use anyhow::{Result, anyhow, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use rust_design::{
    AnalysisDetail, DesignDocument, DesignNode, DesignStepBookmark, DesignTemplate,
    DirectionalFade, NodeKind, ReferenceAnalysisParams, RegionPaintParams, RegionShading,
    RegionShape, RegionStyle, Rgba8, TiledBitmap, analyze_reference_file, export_png, paint_region,
};
use serde_json::{Value, json};

pub(crate) fn parse_points_array(val: Option<&Value>) -> Vec<[f32; 2]> {
    val.and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| parse_vec2(Some(v))).collect())
        .unwrap_or_default()
}

pub(crate) fn parse_color_or(val: Option<&Value>, fallback: Rgba8) -> Rgba8 {
    val.and_then(Value::as_str)
        .and_then(Rgba8::from_hex)
        .unwrap_or(fallback)
}

pub(crate) fn parse_region_shape(obj: &Value) -> Result<RegionShape> {
    let shape_val = obj.get("shape").unwrap_or(obj);
    let kind = shape_val
        .as_str()
        .or_else(|| shape_val["kind"].as_str())
        .or_else(|| shape_val["type"].as_str())
        .unwrap_or_else(|| {
            if obj.get("points").is_some() && obj.get("width").is_some() {
                "band"
            } else if obj.get("points").is_some() {
                "polygon"
            } else if obj.get("cx").is_some() || obj.get("rx").is_some() {
                "ellipse"
            } else {
                "rect"
            }
        })
        .trim()
        .to_ascii_lowercase();
    let src = if shape_val.is_object() { shape_val } else { obj };
    match kind.as_str() {
        "polygon" | "poly" => {
            let points = parse_points_array(src.get("points").or_else(|| obj.get("points")));
            ensure!(
                points.len() >= 3,
                "polygon region requires at least 3 points"
            );
            let holes = src
                .get("holes")
                .or_else(|| obj.get("holes"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|h| parse_points_array(Some(h)))
                        .filter(|pts| pts.len() >= 3)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let smooth = src["smooth"]
                .as_f64()
                .or_else(|| obj["smooth"].as_f64())
                .unwrap_or(0.0) as f32;
            Ok(RegionShape::Polygon {
                points,
                holes,
                smooth: smooth.clamp(0.0, 1.0),
            })
        }
        "ellipse" | "circle" => {
            let cx = src["cx"]
                .as_f64()
                .or_else(|| obj["cx"].as_f64())
                .or_else(|| src["center"].as_array().and_then(|a| a.first()?.as_f64()))
                .ok_or_else(|| anyhow!("ellipse region requires `cx` (or `center`)"))?
                as f32;
            let cy = src["cy"]
                .as_f64()
                .or_else(|| obj["cy"].as_f64())
                .or_else(|| src["center"].as_array().and_then(|a| a.get(1)?.as_f64()))
                .ok_or_else(|| anyhow!("ellipse region requires `cy` (or `center`)"))?
                as f32;
            let rx = src["rx"]
                .as_f64()
                .or_else(|| src["r"].as_f64())
                .or_else(|| obj["rx"].as_f64())
                .or_else(|| obj["radius"].as_f64())
                .ok_or_else(|| anyhow!("ellipse region requires `rx` (or `r`)"))?
                as f32;
            let ry = src["ry"]
                .as_f64()
                .or_else(|| obj["ry"].as_f64())
                .unwrap_or(rx as f64) as f32;
            let rotation_deg = src["rotation_deg"]
                .as_f64()
                .or_else(|| obj["rotation_deg"].as_f64())
                .unwrap_or(0.0) as f32;
            Ok(RegionShape::Ellipse {
                cx,
                cy,
                rx: rx.abs().max(0.5),
                ry: ry.abs().max(0.5),
                rotation_deg,
            })
        }
        "rect" | "rectangle" | "box" => {
            let x = src["x"].as_f64().or_else(|| obj["x"].as_f64()).unwrap_or(0.0) as f32;
            let y = src["y"].as_f64().or_else(|| obj["y"].as_f64()).unwrap_or(0.0) as f32;
            let width = src["width"]
                .as_f64()
                .or_else(|| obj["width"].as_f64())
                .ok_or_else(|| anyhow!("rect region requires `width`"))?
                as f32;
            let height = src["height"]
                .as_f64()
                .or_else(|| obj["height"].as_f64())
                .ok_or_else(|| anyhow!("rect region requires `height`"))?
                as f32;
            let radius = src["radius"]
                .as_f64()
                .or_else(|| obj["corner_radius"].as_f64())
                .unwrap_or(0.0) as f32;
            ensure!(width > 0.0 && height > 0.0, "rect width and height must be positive");
            Ok(RegionShape::Rect {
                x,
                y,
                width,
                height,
                radius,
            })
        }
        "band" | "ribbon" | "strip" => {
            let points = parse_points_array(src.get("points").or_else(|| obj.get("points")));
            ensure!(points.len() >= 2, "band region requires at least 2 points");
            let width = src["width"]
                .as_f64()
                .or_else(|| obj["band_width"].as_f64())
                .or_else(|| obj["width"].as_f64())
                .unwrap_or(18.0) as f32;
            let taper_ends = src["taper_ends"]
                .as_bool()
                .or_else(|| obj["taper_ends"].as_bool())
                .unwrap_or(true);
            let smooth = src["smooth"]
                .as_f64()
                .or_else(|| obj["smooth"].as_f64())
                .unwrap_or(0.0) as f32;
            Ok(RegionShape::Band {
                points,
                width: width.clamp(1.0, 240.0),
                taper_ends,
                smooth: smooth.clamp(0.0, 1.0),
            })
        }
        other => bail!("unsupported region shape `{other}` (expected polygon|ellipse|rect|band)"),
    }
}

fn parse_region_shading(obj: &Value, shape: &RegionShape) -> Result<RegionShading> {
    let sh = obj.get("shading");
    let kind = sh
        .and_then(|v| v.as_str().or_else(|| v["kind"].as_str()).or_else(|| v["type"].as_str()))
        .unwrap_or("flat")
        .trim()
        .to_ascii_lowercase();
    let src = sh.filter(|v| v.is_object()).unwrap_or(obj);

    let default_col = parse_color_or(
        src.get("color").or_else(|| obj.get("color")),
        Rgba8::rgb(46, 44, 42),
    );
    let default_op = src["opacity"]
        .as_f64()
        .or_else(|| obj["opacity"].as_f64())
        .unwrap_or(0.72) as f32;

    match kind.as_str() {
        "" | "flat" | "solid" => Ok(RegionShading::Flat {
            color: default_col,
            opacity: default_op.clamp(0.0, 1.0),
        }),
        "linear" => {
            let from = parse_vec2(src.get("from").or_else(|| obj.get("from")))
                .ok_or_else(|| anyhow!("linear shading requires `from: [x, y]`"))?;
            let to = parse_vec2(src.get("to").or_else(|| obj.get("to")))
                .ok_or_else(|| anyhow!("linear shading requires `to: [x, y]`"))?;
            let color_from = parse_color_or(src.get("color_from"), default_col);
            let color_to = parse_color_or(src.get("color_to"), color_from);
            let opacity_from = src["opacity_from"].as_f64().unwrap_or(default_op as f64) as f32;
            let opacity_to = src["opacity_to"].as_f64().unwrap_or(0.05) as f32;
            Ok(RegionShading::Linear {
                from,
                to,
                color_from,
                color_to,
                opacity_from: opacity_from.clamp(0.0, 1.0),
                opacity_to: opacity_to.clamp(0.0, 1.0),
            })
        }
        "radial" => {
            let fallback_center = match shape {
                RegionShape::Ellipse { cx, cy, .. } => Some([*cx, *cy]),
                RegionShape::Rect { x, y, width, height, .. } => {
                    Some([x + width * 0.5, y + height * 0.5])
                }
                _ => None,
            };
            let center = parse_vec2(src.get("center").or_else(|| obj.get("center")))
                .or(fallback_center)
                .ok_or_else(|| anyhow!("radial shading requires `center: [x, y]`"))?;
            let fallback_r = match shape {
                RegionShape::Ellipse { rx, ry, .. } => rx.max(*ry),
                RegionShape::Rect { width, height, .. } => width.max(*height) * 0.5,
                _ => 120.0,
            };
            let radius = src["radius"]
                .as_f64()
                .or_else(|| obj["radius"].as_f64())
                .unwrap_or(fallback_r as f64) as f32;
            let color_inner = parse_color_or(src.get("color_inner"), default_col);
            let color_outer = parse_color_or(src.get("color_outer"), color_inner);
            let opacity_inner = src["opacity_inner"].as_f64().unwrap_or(default_op as f64) as f32;
            let opacity_outer = src["opacity_outer"].as_f64().unwrap_or(0.0) as f32;
            let falloff = src["falloff"].as_f64().unwrap_or(1.4) as f32;
            Ok(RegionShading::Radial {
                center,
                radius: radius.max(1.0),
                color_inner,
                color_outer,
                opacity_inner: opacity_inner.clamp(0.0, 1.0),
                opacity_outer: opacity_outer.clamp(0.0, 1.0),
                falloff,
            })
        }
        "sphere_form" | "form" | "3d" => {
            let (def_c, def_rx, def_ry) = match shape {
                RegionShape::Ellipse { cx, cy, rx, ry, .. } => (Some([*cx, *cy]), *rx, *ry),
                RegionShape::Rect { x, y, width, height, .. } => {
                    (Some([x + width * 0.5, y + height * 0.5]), width * 0.5, height * 0.5)
                }
                _ => (None, 120.0, 120.0),
            };
            let center = parse_vec2(src.get("center"))
                .or(def_c)
                .ok_or_else(|| anyhow!("sphere_form shading requires `center: [x, y]`"))?;
            let rx = src["rx"].as_f64().unwrap_or(def_rx as f64) as f32;
            let ry = src["ry"].as_f64().unwrap_or(def_ry as f64) as f32;
            let light_dir = src["light_dir"]
                .as_array()
                .filter(|a| a.len() >= 2)
                .map(|a| {
                    [
                        a[0].as_f64().unwrap_or(-0.62) as f32,
                        a[1].as_f64().unwrap_or(-0.62) as f32,
                        a.get(2).and_then(Value::as_f64).unwrap_or(0.48) as f32,
                    ]
                })
                .unwrap_or([-0.62, -0.62, 0.48]);
            let midtone_color =
                parse_color_or(src.get("midtone_color"), Rgba8::rgb(112, 108, 102));
            let core_shadow_color =
                parse_color_or(src.get("core_shadow_color"), Rgba8::rgb(34, 33, 32));
            let reflected_color = src
                .get("reflected_color")
                .and_then(Value::as_str)
                .and_then(Rgba8::from_hex);
            let terminator_pos = src["terminator_pos"].as_f64().unwrap_or(0.06) as f32;
            let reflected_strength = src["reflected_strength"].as_f64().unwrap_or(0.24) as f32;
            Ok(RegionShading::SphereForm {
                center,
                rx: rx.abs().max(1.0),
                ry: ry.abs().max(1.0),
                light_dir,
                midtone_color,
                core_shadow_color,
                reflected_color,
                opacity: default_op.clamp(0.0, 1.0),
                terminator_pos,
                reflected_strength,
            })
        }
        other => bail!(
            "unsupported shading `{other}` (expected flat|linear|radial|sphere_form)"
        ),
    }
}

fn parse_region_style(obj: &Value) -> Result<RegionStyle> {
    let raw = obj["style"]
        .as_str()
        .unwrap_or("charcoal_tone")
        .trim()
        .to_ascii_lowercase();
    let grain = obj["grain"].as_f64().unwrap_or(0.45) as f32;
    match raw.as_str() {
        "" | "charcoal_tone" | "tone" | "charcoal" => Ok(RegionStyle::CharcoalTone { grain }),
        "charcoal_hatch" | "hatch" | "hatching" => {
            let angle_deg = obj["hatch_angle_deg"]
                .as_f64()
                .or_else(|| obj["angle_deg"].as_f64())
                .unwrap_or(-45.0) as f32;
            let cross_angle_deg = obj["cross_angle_deg"].as_f64().map(|v| v as f32);
            let spacing = obj["spacing"].as_f64().unwrap_or(5.0) as f32;
            let stroke_width = obj["stroke_width"].as_f64().unwrap_or(2.2) as f32;
            let cross_threshold = obj["cross_threshold"].as_f64().unwrap_or(0.42) as f32;
            Ok(RegionStyle::CharcoalHatch {
                angle_deg,
                cross_angle_deg,
                spacing,
                stroke_width,
                cross_threshold,
                grain,
            })
        }
        "watercolor_wash" | "watercolor" | "wash" => {
            let wet_edge = obj["wet_edge"].as_f64().unwrap_or(0.55) as f32;
            Ok(RegionStyle::WatercolorWash { grain, wet_edge })
        }
        "impasto_block" | "impasto" | "oil_block" | "painterly" => {
            let angle_deg = obj["angle_deg"]
                .as_f64()
                .or_else(|| obj["hatch_angle_deg"].as_f64())
                .unwrap_or(-28.0) as f32;
            let bristle_scale = obj["bristle_scale"].as_f64().unwrap_or(12.0) as f32;
            let hue_jitter = obj["hue_jitter"].as_f64().unwrap_or(4.5) as f32;
            let dry_edge = obj["dry_edge"].as_f64().unwrap_or(0.45) as f32;
            Ok(RegionStyle::ImpastoBlock {
                angle_deg,
                bristle_scale,
                hue_jitter,
                dry_edge,
                grain,
            })
        }
        "glow_bloom" | "glow" | "bloom" | "rim_light" => {
            let core_boost = obj["core_boost"].as_f64().unwrap_or(0.65) as f32;
            Ok(RegionStyle::GlowBloom { core_boost })
        }
        "soft_erase" | "erase" | "eraser" => Ok(RegionStyle::SoftErase { grain }),
        other => bail!(
            "unsupported style `{other}` (expected charcoal_tone|charcoal_hatch|watercolor_wash|impasto_block|glow_bloom|soft_erase)"
        ),
    }
}

fn parse_directional_fade(obj: &Value) -> Option<DirectionalFade> {
    let f = obj.get("fade")?.as_object()?;
    let from = parse_vec2(f.get("from"))?;
    let to = parse_vec2(f.get("to"))?;
    let start_opacity = f.get("start_opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
    let end_opacity = f.get("end_opacity").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    Some(DirectionalFade {
        from,
        to,
        start_opacity,
        end_opacity,
    })
}

fn ensure_raster_layer(doc: &mut DesignDocument, args: &Value, default_name: &str) -> Result<usize> {
    let idx = if let Some(id) = args["layer_id"].as_str().filter(|s| !s.trim().is_empty()) {
        doc.layers
            .iter()
            .position(|n| n.id == id && n.is_raster())
            .ok_or_else(|| anyhow!("raster layer `{id}` not found"))?
    } else if let Some(name) = args["layer_name"].as_str().filter(|s| !s.trim().is_empty()) {
        if let Some(i) = doc.layers.iter().rposition(|n| n.name == name && n.is_raster()) {
            i
        } else {
            doc.layers
                .push(DesignNode::new(name, NodeKind::Raster { bitmap: TiledBitmap::new() }));
            doc.layers.len() - 1
        }
    } else if let Some(i) = doc
        .layers
        .iter()
        .rposition(|n| n.name == default_name && n.is_raster())
    {
        i
    } else {
        doc.layers.push(DesignNode::new(
            default_name,
            NodeKind::Raster { bitmap: TiledBitmap::new() },
        ));
        doc.layers.len() - 1
    };

    if let Some(bm_str) = args["blend_mode"].as_str().filter(|s| !s.trim().is_empty()) {
        doc.layers[idx].blend_mode = parse_blend_mode(bm_str)?;
    }
    if let Some(op) = args["layer_opacity"].as_f64() {
        doc.layers[idx].opacity = (op as f32).clamp(0.0, 1.0);
    }
    Ok(idx)
}

fn union_bounds(a: Option<[f32; 4]>, b: [f32; 4]) -> Option<[f32; 4]> {
    if b[2] <= 0.0 || b[3] <= 0.0 {
        return a;
    }
    match a {
        None => Some(b),
        Some([ax, ay, aw, ah]) => {
            let x0 = ax.min(b[0]);
            let y0 = ay.min(b[1]);
            let x1 = (ax + aw).max(b[0] + b[2]);
            let y1 = (ay + ah).max(b[1] + b[3]);
            Some([x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)])
        }
    }
}

pub(super) fn handle_paint_region(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let existed = path.is_file();
    let mut doc = if existed {
        read_doc(&path)?
    } else {
        DesignDocument::from_template(DesignTemplate::BlankSvg512)
    };

    let region_items: Vec<&Value> = if let Some(arr) = args["regions"].as_array() {
        ensure!(!arr.is_empty(), "regions must be a non-empty array");
        arr.iter().collect()
    } else {
        vec![args]
    };

    let default_alpha_lock = args["alpha_lock"].as_bool().unwrap_or(false);
    let mut parsed_regions = Vec::with_capacity(region_items.len());
    let mut combined_bounds: Option<[f32; 4]> = None;
    for (idx, item) in region_items.iter().enumerate() {
        let shape = parse_region_shape(item)?;
        let shading = parse_region_shading(item, &shape)?;
        let style = parse_region_style(item)?;
        let feather_px = item["feather_px"]
            .as_f64()
            .or_else(|| args["feather_px"].as_f64())
            .unwrap_or(4.0) as f32;
        let fade = parse_directional_fade(item);
        let alpha_lock = item["alpha_lock"].as_bool().unwrap_or(default_alpha_lock);
        let seed = item["seed"]
            .as_u64()
            .unwrap_or((idx as u64).wrapping_mul(131) ^ 0x5EED) as u32;
        // Track approximate bounds for local preview before mutating.
        let approx = match &shape {
            RegionShape::Polygon { points, .. } => {
                let mut x0 = f32::INFINITY;
                let mut y0 = f32::INFINITY;
                let mut x1 = f32::NEG_INFINITY;
                let mut y1 = f32::NEG_INFINITY;
                for p in points {
                    x0 = x0.min(p[0]);
                    y0 = y0.min(p[1]);
                    x1 = x1.max(p[0]);
                    y1 = y1.max(p[1]);
                }
                [x0 - feather_px, y0 - feather_px, (x1 - x0) + feather_px * 2.0, (y1 - y0) + feather_px * 2.0]
            }
            RegionShape::Ellipse { cx, cy, rx, ry, .. } => {
                let r = rx.max(*ry) + feather_px;
                [cx - r, cy - r, r * 2.0, r * 2.0]
            }
            RegionShape::Rect { x, y, width, height, .. } => {
                [x - feather_px, y - feather_px, width + feather_px * 2.0, height + feather_px * 2.0]
            }
            RegionShape::Band { points, width, .. } => {
                let pad = width * 0.5 + feather_px;
                let mut x0 = f32::INFINITY;
                let mut y0 = f32::INFINITY;
                let mut x1 = f32::NEG_INFINITY;
                let mut y1 = f32::NEG_INFINITY;
                for p in points {
                    x0 = x0.min(p[0] - pad);
                    y0 = y0.min(p[1] - pad);
                    x1 = x1.max(p[0] + pad);
                    y1 = y1.max(p[1] + pad);
                }
                [x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)]
            }
        };
        combined_bounds = union_bounds(combined_bounds, approx);
        parsed_regions.push(RegionPaintParams {
            shape,
            shading,
            style,
            feather_px,
            fade,
            alpha_lock,
            seed,
        });
    }

    let prepared_preview = match preview::PreviewOptions::parse(args.get("preview"))? {
        Some(opts) => Some(preview::prepare_before_bounds(&doc, combined_bounds, opts)?),
        None => None,
    };

    let raster_idx = ensure_raster_layer(&mut doc, args, "素描块面层")?;
    let layer_id = doc.layers[raster_idx].id.clone();
    let aw = doc.artboard.width;
    let ah = doc.artboard.height;

    let installed_brushes = load_installed_brushes();
    let paper_tex = args["brush"]
        .as_str()
        .and_then(|name| find_installed_brush(&installed_brushes, name))
        .and_then(|b| b.paper_texture.as_ref())
        .or_else(|| {
            installed_brushes
                .iter()
                .find_map(|b| b.paper_texture.as_ref())
        });

    let mut total_pixels = 0usize;
    if let NodeKind::Raster { bitmap } = &mut doc.layers[raster_idx].kind {
        for params in &parsed_regions {
            let report = paint_region(bitmap, aw, ah, params, paper_tex);
            total_pixels += report.pixels_touched;
        }
    }

    let tiles_count = match &doc.layers[raster_idx].kind {
        NodeKind::Raster { bitmap } => bitmap.tiles.len(),
        _ => 0,
    };
    let layer_name = doc.layers[raster_idx].name.clone();
    write_doc(&path, &doc)?;

    let mut out = json!({
        "created": !existed,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "layer_name": layer_name,
        "regions_painted": parsed_regions.len(),
        "pixels_touched": total_pixels,
        "tiles_allocated": tiles_count,
    });
    if let Some(note) = args["note"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        out["note"] = json!(note);
    }
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}

fn draw_guide_polyline(
    bm: &mut TiledBitmap,
    aw: f32,
    ah: f32,
    pts: &[[f32; 2]],
    color: Rgba8,
    width: f32,
    dashed: bool,
) {
    if pts.len() < 2 {
        return;
    }
    let band_w = width.clamp(1.1, 4.0);
    let paint_seg = |bm: &mut TiledBitmap, seg_pts: Vec<[f32; 2]>| {
        let _ = paint_region(
            bm,
            aw,
            ah,
            &RegionPaintParams {
                shape: RegionShape::Band {
                    points: seg_pts,
                    width: band_w,
                    taper_ends: false,
                    smooth: 0.0,
                },
                shading: RegionShading::Flat {
                    color,
                    opacity: 0.88,
                },
                style: RegionStyle::CharcoalTone { grain: 0.18 },
                feather_px: 0.95,
                fade: None,
                alpha_lock: false,
                seed: 31,
            },
            None,
        );
    };

    if !dashed {
        paint_seg(bm, pts.to_vec());
        return;
    }
    let dash_on = (band_w * 5.0).max(7.0);
    let dash_off = (band_w * 3.5).max(5.0);
    let period = dash_on + dash_off;
    for w in pts.windows(2) {
        let dx = w[1][0] - w[0][0];
        let dy = w[1][1] - w[0][1];
        let len = dx.hypot(dy);
        if len < 0.5 {
            continue;
        }
        let mut d = 0.0f32;
        while d < len {
            let d1 = (d + dash_on).min(len);
            let t0 = d / len;
            let t1 = d1 / len;
            paint_seg(
                bm,
                vec![
                    [w[0][0] + dx * t0, w[0][1] + dy * t0],
                    [w[0][0] + dx * t1, w[0][1] + dy * t1],
                ],
            );
            d += period;
        }
    }
}

pub(super) fn handle_draw_structure(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let existed = path.is_file();
    let mut doc = if existed {
        read_doc(&path)?
    } else {
        DesignDocument::from_template(DesignTemplate::BlankSvg512)
    };
    let guides = args["guides"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| anyhow!("guides must be a non-empty array"))?;

    let prepared_preview = match preview::PreviewOptions::parse(args.get("preview"))? {
        Some(opts) => Some(preview::prepare_before_bounds(&doc, None, opts)?),
        None => None,
    };

    let layer_name = args["layer_name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("结构辅助层");
    let clear_existing = args["clear_existing"].as_bool().unwrap_or(false);
    let default_color = parse_color_or(args.get("color"), Rgba8::rgb(37, 99, 235));
    let default_width = args["stroke_width"].as_f64().unwrap_or(1.4) as f32;

    let idx = if let Some(i) = doc.layers.iter().rposition(|n| n.name == layer_name && n.is_raster()) {
        i
    } else {
        let mut node = DesignNode::new(layer_name, NodeKind::Raster { bitmap: TiledBitmap::new() });
        node.opacity = args["layer_opacity"].as_f64().unwrap_or(0.75) as f32;
        doc.layers.push(node);
        doc.layers.len() - 1
    };
    doc.layers[idx].visible = args["visible"].as_bool().unwrap_or(true);
    if let Some(op) = args["layer_opacity"].as_f64() {
        doc.layers[idx].opacity = (op as f32).clamp(0.05, 1.0);
    }

    let aw = doc.artboard.width;
    let ah = doc.artboard.height;
    let mut drawn = 0usize;
    if let NodeKind::Raster { bitmap } = &mut doc.layers[idx].kind {
        if clear_existing {
            *bitmap = TiledBitmap::new();
        }
        for g in guides {
            let kind = g["kind"]
                .as_str()
                .or_else(|| g["type"].as_str())
                .unwrap_or("line")
                .trim()
                .to_ascii_lowercase();
            let col = parse_color_or(g.get("color"), default_color);
            // For `rect` / `box`, `width` is box geometry width — only read `stroke_width`!
            let w = g["stroke_width"]
                .as_f64()
                .or_else(|| (!matches!(kind.as_str(), "rect" | "box")).then(|| g["width"].as_f64()).flatten())
                .unwrap_or(default_width as f64) as f32;
            let dashed = g["dashed"].as_bool().unwrap_or(false);

            match kind.as_str() {
                "line" => {
                    if let (Some(a), Some(b)) = (parse_vec2(g.get("from")), parse_vec2(g.get("to"))) {
                        draw_guide_polyline(bitmap, aw, ah, &[a, b], col, w, dashed);
                        drawn += 1;
                    }
                }
                "arrow" => {
                    if let (Some(a), Some(b)) = (parse_vec2(g.get("from")), parse_vec2(g.get("to"))) {
                        draw_guide_polyline(bitmap, aw, ah, &[a, b], col, w.max(1.6), dashed);
                        let dx = b[0] - a[0];
                        let dy = b[1] - a[1];
                        let len = dx.hypot(dy).max(1.0);
                        let ux = dx / len;
                        let uy = dy / len;
                        let head = (len * 0.16).clamp(8.0, 22.0);
                        let left = [
                            b[0] - ux * head - uy * head * 0.45,
                            b[1] - uy * head + ux * head * 0.45,
                        ];
                        let right = [
                            b[0] - ux * head + uy * head * 0.45,
                            b[1] - uy * head - ux * head * 0.45,
                        ];
                        draw_guide_polyline(bitmap, aw, ah, &[left, b, right], col, w.max(1.6), false);
                        drawn += 1;
                    }
                }
                "rect" | "box" => {
                    if let (Some(x), Some(y), Some(rw), Some(rh)) = (
                        g["x"].as_f64(),
                        g["y"].as_f64(),
                        g["width"].as_f64(),
                        g["height"].as_f64(),
                    ) {
                        let (x, y, rw, rh) = (x as f32, y as f32, rw as f32, rh as f32);
                        let pts = [[x, y], [x + rw, y], [x + rw, y + rh], [x, y + rh], [x, y]];
                        draw_guide_polyline(bitmap, aw, ah, &pts, col, w, dashed);
                        drawn += 1;
                    }
                }
                "ellipse" | "circle" => {
                    if let (Some(cx), Some(cy), Some(rx)) = (
                        g["cx"].as_f64(),
                        g["cy"].as_f64(),
                        g["rx"].as_f64().or_else(|| g["r"].as_f64()),
                    ) {
                        let ry = g["ry"].as_f64().unwrap_or(rx) as f32;
                        let (cx, cy, rx) = (cx as f32, cy as f32, rx as f32);
                        let rot = g["rotation_deg"].as_f64().unwrap_or(0.0).to_radians() as f32;
                        let (cr, sr) = (rot.cos(), rot.sin());
                        let steps = 64usize;
                        let pts: Vec<[f32; 2]> = (0..=steps)
                            .map(|i| {
                                let a = i as f32 * std::f32::consts::TAU / steps as f32;
                                let lx = a.cos() * rx;
                                let ly = a.sin() * ry;
                                [cx + lx * cr - ly * sr, cy + lx * sr + ly * cr]
                            })
                            .collect();
                        draw_guide_polyline(bitmap, aw, ah, &pts, col, w, dashed);
                        drawn += 1;
                    }
                }
                "polygon" | "polyline" => {
                    let mut pts = parse_points_array(g.get("points"));
                    if pts.len() >= 2 {
                        let closed = g["closed"].as_bool().unwrap_or(kind == "polygon");
                        if closed && pts.len() >= 3 {
                            pts.push(pts[0]);
                        }
                        draw_guide_polyline(bitmap, aw, ah, &pts, col, w, dashed);
                        drawn += 1;
                    }
                }
                "ticks" | "divisions" => {
                    if let (Some(a), Some(b)) = (parse_vec2(g.get("from")), parse_vec2(g.get("to"))) {
                        draw_guide_polyline(bitmap, aw, ah, &[a, b], col, w, dashed);
                        let divisions = g["divisions"].as_u64().unwrap_or(2).clamp(2, 12) as usize;
                        let tick_len = g["tick_len"].as_f64().unwrap_or(14.0) as f32;
                        let dx = b[0] - a[0];
                        let dy = b[1] - a[1];
                        let len = dx.hypot(dy).max(1.0);
                        let nx = -dy / len * tick_len * 0.5;
                        let ny = dx / len * tick_len * 0.5;
                        for i in 0..=divisions {
                            let t = i as f32 / divisions as f32;
                            let mx = a[0] + dx * t;
                            let my = a[1] + dy * t;
                            draw_guide_polyline(
                                bitmap,
                                aw,
                                ah,
                                &[[mx - nx, my - ny], [mx + nx, my + ny]],
                                col,
                                w,
                                false,
                            );
                        }
                        drawn += 1;
                    }
                }
                _ => {}
            }
        }
    }

    let layer_id = doc.layers[idx].id.clone();
    write_doc(&path, &doc)?;
    let mut out = json!({
        "created": !existed,
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "layer_id": layer_id,
        "layer_name": layer_name,
        "guides_drawn": drawn,
    });
    if let Some(note) = args["note"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        out["note"] = json!(note);
    }
    if let Some(prepared) = prepared_preview {
        out["preview"] = preview::finalize_preview(workspace, &path, &doc, prepared, visual_scope)?;
    }
    Ok(out)
}

pub(super) fn handle_record_step(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_path = args["path"].as_str().unwrap_or("");
    let path = resolve_design_path(workspace, raw_path, true)?;
    let mut doc = read_doc(&path)?;
    let title = args["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("step `title` must not be empty"))?
        .to_owned();
    let principle = args["principle"]
        .as_str()
        .map(str::trim)
        .unwrap_or("")
        .to_owned();

    let max_dim = doc.artboard.width.max(doc.artboard.height).max(1.0);
    let scale = (640.0 / max_dim).clamp(0.25, 1.0);
    let png_bytes = export_png(&doc, scale)?;
    let w = (doc.artboard.width * scale).round().max(1.0) as u32;
    let h = (doc.artboard.height * scale).round().max(1.0) as u32;
    let bookmark = DesignStepBookmark {
        title: title.clone(),
        principle: principle.clone(),
        png_base64: B64.encode(&png_bytes),
        width: w,
        height: h,
    };

    let step_index = if let Some(idx) = args["step_index"].as_u64() {
        let i = idx as usize;
        if i < doc.steps.len() {
            doc.steps[i] = bookmark;
            i
        } else {
            doc.steps.push(bookmark);
            doc.steps.len() - 1
        }
    } else if let Some(pos) = doc.steps.iter().position(|s| s.title == title) {
        doc.steps[pos] = bookmark;
        pos
    } else {
        if doc.steps.len() >= 16 {
            doc.steps.remove(0);
        }
        doc.steps.push(bookmark);
        doc.steps.len() - 1
    };

    write_doc(&path, &doc)?;
    Ok(json!({
        "path": relative_or_display(workspace, &path),
        "abs_path": display_path(&path).replace('\\', "/"),
        "step_index": step_index,
        "step_count": doc.steps.len(),
        "title": title,
        "principle": principle,
    }))
}

fn parse_rect4(val: Option<&Value>) -> Option<[f32; 4]> {
    let arr = val?.as_array()?;
    if arr.len() < 4 {
        return None;
    }
    Some([
        arr[0].as_f64()? as f32,
        arr[1].as_f64()? as f32,
        arr[2].as_f64()? as f32,
        arr[3].as_f64()? as f32,
    ])
}

pub(super) fn handle_analyze_reference(workspace: &Workspace, args: &Value) -> Result<Value> {
    let raw_img = args["image_path"]
        .as_str()
        .or_else(|| args["reference_path"].as_str())
        .unwrap_or("");
    let img_path = resolve_design_path(workspace, raw_img, false)?;
    ensure!(
        img_path.is_file(),
        "reference image not found: {}",
        display_path(&img_path)
    );

    let (default_w, default_h) = if let Some(doc_raw) = args["path"].as_str().filter(|s| !s.trim().is_empty())
        && let Ok(doc_path) = resolve_design_path(workspace, doc_raw, true)
        && let Ok(doc) = read_doc(&doc_path)
    {
        (doc.artboard.width, doc.artboard.height)
    } else {
        (640.0, 760.0)
    };

    let target_width = args["target_width"].as_f64().unwrap_or(default_w as f64) as f32;
    let target_height = args["target_height"].as_f64().unwrap_or(default_h as f64) as f32;
    let padding = args["padding"].as_f64().unwrap_or(0.0) as f32;
    let levels = args["levels"].as_u64().unwrap_or(5).clamp(3, 7) as usize;
    let detail = match args["detail"]
        .as_str()
        .unwrap_or("medium")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "coarse" | "low" => AnalysisDetail::Coarse,
        "fine" | "high" => AnalysisDetail::Fine,
        _ => AnalysisDetail::Medium,
    };
    let max_planes = args["max_planes"].as_u64().unwrap_or(56).clamp(12, 140) as usize;
    let include_highlights = args["include_highlights"].as_bool().unwrap_or(true);
    let crop = parse_rect4(args.get("crop"));
    let focus_box = parse_rect4(args.get("focus_box"));

    let analysis = analyze_reference_file(
        &img_path,
        &ReferenceAnalysisParams {
            target_width,
            target_height,
            crop,
            padding,
            levels,
            detail,
            max_planes,
            include_highlights,
            focus_box,
        },
    )?;

    let mut out = serde_json::to_value(&analysis)?;
    if let Some(obj) = out.as_object_mut() {
        obj.insert(
            "image_path".into(),
            json!(relative_or_display(workspace, &img_path)),
        );
        obj.insert(
            "abs_image_path".into(),
            json!(display_path(&img_path).replace('\\', "/")),
        );
        obj.insert("plane_count".into(), json!(analysis.planes.len()));
    }
    Ok(out)
}
