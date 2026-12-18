//! Thin CLI driver for `rust-design`'s pure-Rust deterministic Photoshop engine.
//! Executes a JSON sequence of deterministic PS operations on a `.qdesign` project
//! so an AI Agent (or script) can run visual inspection loops step by step.

use anyhow::{Context, Result, anyhow};
use rust_design::{
    Artboard, DesignDocument, DesignNode, LensBlurParams, NodeKind, PhotoAdjustments, Rgba8,
    RgbaImageBuf, SubjectMaskParams, apply_lens_blur, apply_photo_adjustments, build_subject_mask,
    clone_stamp, crop_document, default_swatches, export_png, inpaint_exemplar, load_qdesign,
    rasterize_regions_mask, render_mask_overlay, save_qdesign,
};
use serde_json::Value;
use std::{env, fs, path::Path};

fn parse_pts(val: Option<&Value>) -> Vec<[f32; 2]> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    let a = v.as_array()?;
                    Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32])
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_polygons(val: Option<&Value>) -> Vec<Vec<[f32; 2]>> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|p| parse_pts(Some(p)))
                .filter(|p| p.len() >= 3)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_strokes(val: Option<&Value>) -> Vec<(Vec<[f32; 2]>, f32)> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let pts = parse_pts(s.get("points"));
                    if pts.is_empty() {
                        return None;
                    }
                    Some((pts, s["radius"].as_f64().unwrap_or(14.0) as f32))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_rect(val: Option<&Value>) -> Option<[f32; 4]> {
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

fn main() -> Result<()> {
    let script_path = env::args()
        .nth(1)
        .ok_or_else(|| anyhow!("usage: ps_cli <steps.json>"))?;
    let raw = fs::read_to_string(&script_path)?;
    let steps: Vec<Value> = serde_json::from_str(&raw)?;
    let mut doc: Option<DesignDocument> = None;

    for (idx, step) in steps.iter().enumerate() {
        let op = step["op"].as_str().unwrap_or("");
        match op {
            "import" => {
                let src = step["image"].as_str().context("import missing image")?;
                let mut buf = RgbaImageBuf::from_encoded_bytes(&fs::read(src)?)?;
                if let Some(m) = step["max_edge"].as_u64() {
                    buf = buf.resize_max_edge(m as u32);
                }
                let w = buf.width as f32;
                let h = buf.height as f32;
                let node = DesignNode::new(
                    "照片图层",
                    NodeKind::Image {
                        x: 0.0,
                        y: 0.0,
                        width: w,
                        height: h,
                        png_base64: buf.to_png_base64()?,
                        img_width: buf.width,
                        img_height: buf.height,
                        mask_png_base64: None,
                        adjustments: PhotoAdjustments::default(),
                    },
                );
                doc = Some(DesignDocument {
                    version: 1,
                    artboard: Artboard {
                        name: "照片精修".into(),
                        width: w,
                        height: h,
                        background: Rgba8::WHITE,
                    },
                    layers: vec![node],
                    swatches: default_swatches(),
                    steps: Vec::new(),
                    screens: Vec::new(),
                    links: Vec::new(),
                    annotations: Vec::new(),
                    paper_grain: 0.0,
                    post_grade: rust_design::LayerFilters::default(),
                    source_script: None,
                });
                println!("[{idx}] imported {}x{}", buf.width, buf.height);
            }
            "load" => {
                let p = step["path"].as_str().context("load missing path")?;
                doc = Some(load_qdesign(&fs::read_to_string(p)?)?);
                println!("[{idx}] loaded {p}");
            }
            "load_svg" => {
                let p = step["path"].as_str().context("load_svg missing path")?;
                let mut d = rust_design::import_svg(&fs::read_to_string(p)?)?;
                if let Some(g) = step["paper_grain"].as_f64() {
                    d.paper_grain = g as f32;
                }
                println!(
                    "[{idx}] imported SVG {p} ({}x{}, {} layers, grain={})",
                    d.artboard.width,
                    d.artboard.height,
                    d.layers.len(),
                    d.paper_grain
                );
                doc = Some(d);
            }
            "save" => {
                let p = step["path"].as_str().context("save missing path")?;
                if let Some(parent) = Path::new(p).parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(p, save_qdesign(doc.as_ref().context("no doc")?)?)?;
                println!("[{idx}] saved {p}");
            }
            "crop" => {
                let d = doc.as_mut().context("no doc")?;
                let r = parse_rect(step.get("rect")).context("crop missing rect")?;
                crop_document(d, r[0], r[1], r[2], r[3])?;
                println!("[{idx}] cropped to {}x{}", d.artboard.width, d.artboard.height);
            }
            "inpaint" => {
                let d = doc.as_mut().context("no doc")?;
                if let Some(NodeKind::Image { png_base64, .. }) =
                    d.layers.last_mut().map(|n| &mut n.kind)
                {
                    let buf = RgbaImageBuf::from_png_base64(png_base64)?;
                    let mask = rasterize_regions_mask(
                        buf.width,
                        buf.height,
                        &parse_polygons(step.get("polygons")),
                        &parse_strokes(step.get("strokes")),
                        &parse_rect(step.get("rect")).into_iter().collect::<Vec<_>>(),
                    );
                    let pr = step["patch_radius"].as_u64().unwrap_or(6) as usize;
                    let res = inpaint_exemplar(&buf, &mask, pr, parse_rect(step.get("search_region")));
                    *png_base64 = res.to_png_base64()?;
                    println!("[{idx}] inpaint done (patch_radius={pr})");
                }
            }
            "clone" => {
                let d = doc.as_mut().context("no doc")?;
                if let Some(NodeKind::Image { png_base64, .. }) =
                    d.layers.last_mut().map(|n| &mut n.kind)
                {
                    let buf = RgbaImageBuf::from_png_base64(png_base64)?;
                    let mask = rasterize_regions_mask(
                        buf.width,
                        buf.height,
                        &parse_polygons(step.get("polygons")),
                        &parse_strokes(step.get("strokes")),
                        &parse_rect(step.get("rect")).into_iter().collect::<Vec<_>>(),
                    );
                    let src_pt = {
                        let a = step["source"].as_array().context("clone source")?;
                        [a[0].as_f64().unwrap() as f32, a[1].as_f64().unwrap() as f32]
                    };
                    let dst_pt = {
                        let a = step["dest"].as_array().context("clone dest")?;
                        [a[0].as_f64().unwrap() as f32, a[1].as_f64().unwrap() as f32]
                    };
                    let seamless = step["seamless"].as_bool().unwrap_or(true);
                    let res = clone_stamp(&buf, &mask, src_pt, dst_pt, seamless);
                    *png_base64 = res.to_png_base64()?;
                    println!("[{idx}] clone_stamp seamless={seamless}");
                }
            }
            "mask" => {
                let d = doc.as_mut().context("no doc")?;
                if let Some(NodeKind::Image {
                    png_base64,
                    mask_png_base64,
                    ..
                }) = d.layers.last_mut().map(|n| &mut n.kind)
                {
                    let buf = RgbaImageBuf::from_png_base64(png_base64)?;
                    let params = SubjectMaskParams {
                        fg_rect: parse_rect(step.get("fg_rect")),
                        fg_polygons: parse_polygons(step.get("fg_polygons")),
                        fg_strokes: parse_strokes(step.get("fg_strokes")),
                        bg_strokes: parse_strokes(step.get("bg_strokes")),
                        refine_radius: step["refine_radius"].as_u64().unwrap_or(10) as usize,
                        iterations: step["iterations"].as_u64().unwrap_or(4) as usize,
                    };
                    let m = build_subject_mask(&buf, &params);
                    *mask_png_base64 = Some(RgbaImageBuf::mask_to_png_base64(buf.width, buf.height, &m)?);
                    if let Some(prev) = step["preview"].as_str() {
                        let ov = render_mask_overlay(&buf, &m);
                        fs::write(prev, ov.to_png_bytes()?)?;
                    }
                    println!("[{idx}] subject mask built");
                }
            }
            "bokeh" => {
                let d = doc.as_mut().context("no doc")?;
                if let Some(NodeKind::Image {
                    png_base64,
                    mask_png_base64,
                    ..
                }) = d.layers.last_mut().map(|n| &mut n.kind)
                {
                    let buf = RgbaImageBuf::from_png_base64(png_base64)?;
                    let (_, _, m) = RgbaImageBuf::mask_from_png_base64(
                        mask_png_base64.as_deref().context("no mask")?,
                    )?;
                    let params = LensBlurParams {
                        max_radius: step["radius"].as_f64().unwrap_or(14.0) as f32,
                        focal_y: step["focal_y"].as_f64().unwrap_or(0.88) as f32,
                        far_y: step["far_y"].as_f64().unwrap_or(0.16) as f32,
                        min_bg_fraction: step["min_bg_fraction"].as_f64().unwrap_or(0.12) as f32,
                        highlight_boost: step["highlight_boost"].as_f64().unwrap_or(0.18) as f32,
                    };
                    let res = apply_lens_blur(&buf, &m, &params);
                    *png_base64 = res.to_png_base64()?;
                    println!("[{idx}] bokeh applied r={}", params.max_radius);
                }
            }
            "grade" => {
                let d = doc.as_mut().context("no doc")?;
                if let Some(NodeKind::Image {
                    png_base64,
                    mask_png_base64,
                    ..
                }) = d.layers.last_mut().map(|n| &mut n.kind)
                {
                    let buf = RgbaImageBuf::from_png_base64(png_base64)?;
                    let adj: PhotoAdjustments = serde_json::from_value(step["adjustments"].clone())?;
                    let scope = step["scope"].as_str().unwrap_or("all");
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
                    let res = apply_photo_adjustments(&buf, &adj, mask_vec.as_deref());
                    *png_base64 = res.to_png_base64()?;
                    println!("[{idx}] graded scope={scope}");
                }
            }
            "grid_preview" => {
                // Draw a 100px coordinate ruler grid onto a preview copy so Agent reads exact pixel coords!
                let d = doc.as_ref().context("no doc")?;
                if let Some(NodeKind::Image { png_base64, .. }) = d.layers.last().map(|n| &n.kind) {
                    let mut buf = RgbaImageBuf::from_png_base64(png_base64)?;
                    for x in (0..buf.width).step_by(100) {
                        for y in 0..buf.height {
                            buf.set_pixel(x, y, [0, 220, 180, 255]);
                        }
                    }
                    for y in (0..buf.height).step_by(100) {
                        for x in 0..buf.width {
                            buf.set_pixel(x, y, [0, 220, 180, 255]);
                        }
                    }
                    let out = step["out"].as_str().context("grid_preview out")?;
                    fs::write(out, buf.to_png_bytes()?)?;
                    println!("[{idx}] grid preview saved {out}");
                }
            }
            "export" => {
                let out = step["out"].as_str().context("export out")?;
                let bytes = export_png(doc.as_ref().context("no doc")?, 1.0)?;
                fs::write(out, bytes)?;
                println!("[{idx}] exported {out}");
            }
            other => anyhow::bail!("unknown op {other}"),
        }
    }
    Ok(())
}
