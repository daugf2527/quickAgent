//! Small-region probes use the same white background and mapping as compare_reference.
use super::{
    geometry::{Point, count, mix, number},
    metrics::luma,
    *,
};

fn profile(img: &RgbImage, rect: [u32; 4], args: &Value) -> Result<Value> {
    let a: Point = serde_json::from_value(args["from"].clone())?;
    let b: Point = serde_json::from_value(args["to"].clone())?;
    let n = count(args, "samples", 64, 2, 256)?;
    for p in [a, b] {
        for i in 0..2 {
            ensure!(
                p[i] >= rect[i] as f64 && p[i] < (rect[i] + rect[i + 2]) as f64,
                "profile outside rect"
            );
        }
    }
    ensure!(a != b, "profile endpoints must differ");
    let mut last = None;
    let mut samples = Vec::with_capacity(n);
    for j in 0..n {
        let q = mix(a, b, j as f64 / (n - 1) as f64);
        // The centre of the top-left pixel is (0.5,0.5), in drawing coordinates.
        let axis = |k: usize| (q[k] - rect[k] as f64 - 0.5).clamp(0., (rect[k + 2] - 1) as f64);
        let (x, y) = (axis(0), axis(1));
        let (x0, y0) = (x as u32, y as u32);
        let (x1, y1) = ((x0 + 1).min(img.width() - 1), (y0 + 1).min(img.height() - 1));
        let rgb: [u8; 3] = std::array::from_fn(|k| {
            let row = |r| {
                img.get_pixel(x0, r)[k] as f64 * (1. - x.fract()) + img.get_pixel(x1, r)[k] as f64 * x.fract()
            };
            (row(y0) * (1. - y.fract()) + row(y1) * y.fract()).round() as u8
        });
        let value = luma(rgb);
        let delta = last.map(|v: f64| value - v);
        last = Some(value);
        samples.push(json!({"point":q,"rgb":rgb,"luminance":value,"delta":delta}));
    }
    Ok(json!({"samples":samples}))
}

fn edges(img: &RgbImage, [x, y, w, h]: [u32; 4], args: &Value) -> Result<Value> {
    let vertical = match args["axis"].as_str().unwrap_or("y") {
        "x" => false,
        "y" => true,
        _ => anyhow::bail!("axis must be x or y"),
    };
    let (span, depth) = if vertical { (w, h) } else { (h, w) };
    ensure!(depth >= 2, "scan needs at least two pixels along axis");
    let scans = count(args, "scans", span.min(24) as u64, 1, 128.min(span as u64))?;
    let threshold = number(args, "threshold", 0.06, 0.001, 1.)?;
    let polarity = args["polarity"].as_str().unwrap_or("either");
    ensure!(
        matches!(polarity, "either" | "rising" | "falling"),
        "unknown polarity"
    );
    let mut rows = vec![];
    let mut runs: Vec<Vec<Point>> = vec![];
    let mut run = vec![];
    let mut ambiguous = 0;
    let mut missing = 0;
    for j in 0..scans {
        let col = if scans == 1 {
            span / 2
        } else {
            (j as u32 * (span - 1) + (scans as u32 - 1) / 2) / (scans as u32 - 1)
        };
        let pixel = |i| {
            if vertical {
                img.get_pixel(col, i).0
            } else {
                img.get_pixel(i, col).0
            }
        };
        let pos = |i: f64| {
            if vertical {
                [x as f64 + col as f64 + 0.5, y as f64 + i]
            } else {
                [x as f64 + i, y as f64 + col as f64 + 0.5]
            }
        };
        let mut peaks = Vec::new();
        let mut prev = pixel(0);
        for i in 1..depth {
            let next = pixel(i);
            let delta = luma(next) - luma(prev);
            let chroma = prev
                .iter()
                .zip(next)
                .map(|(a, b)| a.abs_diff(b) as f64)
                .sum::<f64>()
                / 765.;
            prev = next;
            let strength = match polarity {
                "rising" => delta,
                "falling" => -delta,
                _ => delta.abs().max(chroma),
            };
            if strength >= threshold {
                peaks.push((i, strength, delta));
            }
        }
        peaks.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut selected: Vec<(u32, f64, f64)> = vec![];
        for peak in peaks {
            if selected.iter().all(|p| p.0.abs_diff(peak.0) >= 2) {
                selected.push(peak);
            }
            if selected.len() >= 3 {
                break;
            }
        }
        let uncertain = selected.len() > 1 && selected[1].1 >= 0.85 * selected[0].1;
        if selected.is_empty() {
            missing += 1;
        }
        if uncertain {
            ambiguous += 1;
        }
        if let Some(best) = selected.first().filter(|_| !uncertain) {
            run.push(pos(best.0 as f64));
        } else if !run.is_empty() {
            runs.push(std::mem::take(&mut run));
        }
        let candidates: Vec<_> = selected
            .iter()
            .map(|&(i, s, delta)| json!({"point":pos(i as f64),"strength":s,"luma_delta":delta}))
            .collect();
        rows.push(json!({"scan_start":pos(0.5),"ambiguous":uncertain,"candidates":candidates}));
    }
    if !run.is_empty() {
        runs.push(run);
    }
    Ok(json!({"scans":rows,"runs":runs,"missing":missing,"ambiguous":ambiguous}))
}

pub(super) fn run(p: &Project, name: &str, args: &Value, scope: Option<&DesignVisualScope>) -> Result<Value> {
    let size = dimensions(&p.doc)?;
    let rect = region(args, size)?;
    let mut result = json!({"path":p.name,"version":p.version,"artboard_size":size,"rect":rect});
    let img = if args.get("reference_path").is_some() {
        let (image, info) = reference(p.ws, args, size, rect)?;
        result["reference"] = info;
        result["source"] = json!("reference");
        image
    } else {
        ensure!(name != "design__overlay_reference", "reference_path required");
        result["source"] = json!("canvas");
        render(&p.doc, rect)?
    };
    let data = match name {
        "design__sample_profile" => profile(&img, rect, args)?,
        "design__find_edges" => edges(&img, rect, args)?,
        "design__overlay_reference" => {
            let alpha = number(args, "opacity", 0.5, 0., 1.)?;
            let mut canvas = render(&p.doc, rect)?;
            for (dst, src) in canvas.pixels_mut().zip(img.pixels()) {
                for k in 0..3 {
                    dst[k] = (src[k] as f64 * alpha + dst[k] as f64 * (1. - alpha)).round() as u8;
                }
            }
            let mut out = Cursor::new(Vec::new());
            canvas.write_to(&mut out, image::ImageFormat::Png)?;
            let png = out.into_inner();
            let file = storage::put(p.ws, &format!("overlays/{}.png", storage::digest(&png)), &png)?;
            if let Some(scope) = scope.filter(|s| !s.visual.task_id().is_empty()) {
                let meta = json!({"source":name,"path":p.name,"rect":rect});
                let saved = visual_artifacts::save(&scope.state_root, &scope.visual, meta, &png)?;
                result["artifact_id"] = saved["artifact_id"].clone();
                result["inline_visual"] = json!(true);
            }
            json!({"source":"overlay","opacity":alpha,"overlay_path":relative_or_display(p.ws,&file)})
        }
        _ => anyhow::bail!("unknown image probe"),
    };
    result
        .as_object_mut()
        .unwrap()
        .extend(data.as_object().unwrap().clone());
    Ok(result)
}
