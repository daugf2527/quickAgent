//! Reference measurements, recoverable document snapshots and workspace-local trials.
//! Stage decisions belong to the design skill, not the image metric implementation.
mod geometry;
mod metrics;
mod probes;
mod proportions;
mod schema;
pub(crate) mod storage;
#[cfg(test)]
mod tests;

use super::{DesignVisualScope, is_qdesign, relative_or_display};
use codex_workspace_mcp::plugin_host::{
    Workspace,
    file_edit::{self, display_path, workspace_path},
    visual_artifacts,
};
use anyhow::{Context, Result, ensure};
use image::{
    RgbImage, RgbaImage,
    imageops::{FilterType, resize},
};
use rust_design::{DesignDocument, load_qdesign, render_document_pixmap};
pub(super) use schema::definitions;
use serde_json::{Value, json};
use std::{fs, io::Cursor, path::PathBuf};

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .with_context(|| format!("{key} required"))
}

struct Project<'a> {
    ws: &'a Workspace,
    path: PathBuf,
    name: String,
    raw: Vec<u8>,
    version: String,
    doc: DesignDocument,
}

impl<'a> Project<'a> {
    fn open(ws: &'a Workspace, args: &Value) -> Result<Self> {
        let path = workspace_path(ws.root(), text(args, "path")?)?;
        ensure!(is_qdesign(&path), "review requires an editable .qdesign project");
        let name = relative_or_display(ws, &path);
        let raw = fs::read(&path)?;
        let doc = load_qdesign(std::str::from_utf8(&raw)?)?;
        let version = storage::digest(&raw);
        Ok(Self {
            ws,
            path,
            name,
            raw,
            version,
            doc,
        })
    }
}

pub(super) fn run(
    ws: &Workspace,
    name: &str,
    args: &Value,
    scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    match name {
        "design__analyze_proportions" | "design__compare_proportions" | "design__transform_proportions" => {
            return proportions::run(name, args);
        }
        "design__measure_landmarks"
        | "design__measure_contour"
        | "design__fit_curve"
        | "design__compare_contour" => {
            return geometry::run(name, args);
        }
        "design__recall_strategies" => return storage::recall(ws, args),
        "design__review_strategy" => return storage::feedback(ws, args),
        _ => {}
    }
    let p = Project::open(ws, args)?;
    match name {
        "design__sample_profile" | "design__find_edges" | "design__overlay_reference" => {
            probes::run(&p, name, args, scope)
        }
        "design__create_checkpoint" => p.checkpoint(),
        "design__restore_checkpoint" => p.restore(args),
        "design__list_checkpoints" => p.list(),
        "design__compare_reference" | "design__compare_versions" | "design__analyze_region" => {
            compare(&p, name, args, scope)
        }
        _ => anyhow::bail!("unknown review tool {name}"),
    }
}

fn dimensions(doc: &DesignDocument) -> Result<[u32; 2]> {
    let d = [doc.artboard.width, doc.artboard.height];
    ensure!(
        d.iter().all(|x| (1.0..=8192.0).contains(x)),
        "unsupported artboard size"
    );
    let [w, h] = d.map(|x| x.round() as u32);
    ensure!(w * h <= 16_777_216, "review supports up to 16 megapixels");
    Ok([w, h])
}

fn region(args: &Value, [w, h]: [u32; 2]) -> Result<[u32; 4]> {
    let Some(v) = args.get("rect") else {
        return Ok([0, 0, w, h]);
    };
    let r: [u32; 4] = serde_json::from_value(v.clone()).context("expected integer rect [x,y,w,h]")?;
    let [x, y, rw, rh] = r;
    ensure!(
        x < w && y < h && rw > 0 && rh > 0 && rw <= w - x && rh <= h - y,
        "rect outside artboard"
    );
    Ok(r)
}

// Composite both operands onto white. tiny-skia already stores premultiplied pixels.
fn render(doc: &DesignDocument, [left, top, w, h]: [u32; 4]) -> Result<RgbImage> {
    let pm = render_document_pixmap(doc, 1.)?;
    Ok(RgbImage::from_fn(w, h, |x, y| {
        let i = (((top + y) * pm.width() + left + x) * 4) as usize;
        let px = &pm.data()[i..i + 4];
        image::Rgb(std::array::from_fn(|k| px[k].saturating_add(255 - px[3])))
    }))
}

fn reference(ws: &Workspace, args: &Value, [aw, ah]: [u32; 2], rect: [u32; 4]) -> Result<(RgbImage, Value)> {
    let path = workspace_path(ws.root(), text(args, "reference_path")?)?;
    ensure!(
        fs::metadata(&path)?.len() <= 128 * 1024 * 1024,
        "reference file too large"
    );
    let bytes = fs::read(&path)?;
    let version = storage::digest(&bytes);
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let img: RgbaImage = reader.decode()?.into_rgba8();
    let (w, h) = img.dimensions();
    let rgb = RgbImage::from_fn(w, h, |x, y| {
        let px = img.get_pixel(x, y).0;
        let alpha = px[3] as u32;
        image::Rgb(std::array::from_fn(|k| {
            ((px[k] as u32 * alpha + 127) / 255 + 255 - alpha) as u8
        }))
    });
    // Fit once before cropping: measuring a tile must not change the alignment.
    let aligned = if [w, h] == [aw, ah] {
        rgb
    } else {
        resize(&rgb, aw, ah, FilterType::Triangle)
    };
    let [x, y, rw, rh] = rect;
    let crop = image::imageops::crop_imm(&aligned, x, y, rw, rh).to_image();
    let info = json!({"path":relative_or_display(ws,&path),"version":version,"size":[w,h],
        "mapping":"stretch_to_artboard","aspect_mismatch":w*ah!=h*aw});
    Ok((crop, info))
}

fn compare(p: &Project, name: &str, args: &Value, scope: Option<&DesignVisualScope>) -> Result<Value> {
    let opts = metrics::Options::parse(args)?;
    let size = dimensions(&p.doc)?;
    let rect = region(args, size)?;
    let mut result =
        json!({"path":p.name,"version":p.version,"artboard_size":size,"rect":rect,"metrics_version":1});
    let canvas = render(&p.doc, rect)?;
    if name == "design__analyze_region" {
        let (mut levels, _) = metrics::measure(&canvas, &canvas, rect, &opts, false);
        for level in &mut levels {
            level.as_object_mut().unwrap().remove("worst_regions");
            for v in level["metrics"].as_object_mut().unwrap().values_mut() {
                *v = v["canvas"].take();
            }
        }
        result["levels"] = json!(levels);
        return Ok(result);
    }
    let (target, info) = reference(p.ws, args, size, rect)?;
    result["reference"] = info;
    let (mut levels, heat) = metrics::measure(&target, &canvas, rect, &opts, opts.heatmap);
    if name == "design__compare_versions" {
        let id = text(args, "checkpoint_id")?;
        let raw = p.snapshot(id)?;
        let doc = load_qdesign(std::str::from_utf8(&raw)?)?;
        ensure!(
            dimensions(&doc)? == size,
            "checkpoint artboard dimensions changed"
        );
        let before = render(&doc, rect)?;
        let (old, _) = metrics::measure(&target, &before, rect, &opts, false);
        metrics::add_changes(&mut levels, old, &opts);
        result["checkpoint_id"] = json!(id);
    }
    result["levels"] = json!(levels);
    if let Some(img) = heat {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png)?;
        let png = out.into_inner();
        let file = storage::put(p.ws, &format!("heatmaps/{}.png", storage::digest(&png)), &png)?;
        result["heatmap"] = json!({"path":relative_or_display(p.ws,&file),"scale":opts.scales[0],
            "metric":args["heatmap_metric"].as_str().unwrap_or("mean_error"),"palette":"black -> red -> yellow (sqrt error)"});
        if let Some(scope) = scope.filter(|s| !s.visual.task_id().is_empty()) {
            let meta = json!({"source":name,"path":p.name,"rect":rect});
            let saved = visual_artifacts::save(&scope.state_root, &scope.visual, meta, &png)?;
            result["artifact_id"] = saved["artifact_id"].clone();
            result["inline_visual"] = json!(true);
        }
    }
    if name == "design__compare_versions"
        && let Some(trial) = args.get("trial")
    {
        result["case_id"] = json!(storage::record(p, trial, &result)?);
    }
    Ok(result)
}
