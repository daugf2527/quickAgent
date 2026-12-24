#![allow(dead_code)]
//! Shared pure-Rust Sinohydro Bureau 14 CAD primitives, frame loaders, and authentic symbol library.
//!
//! Single source of truth for A3 (`a3_blank_1to75.spec.json`) and A2 (`a2_blank_1to100.spec.json`)
//! frames, PowerChina dual-color emblem (`LOGO_BLUE=152`, `LOGO_RED=242`), and standardized Bureau 14
//! drafting symbols derived from real Fumin, Meizhou P2, and Xulong DWG drawings.

use std::{collections::BTreeMap, f64::consts::PI, path::Path};

use serde_json::{Value, json};

pub(crate) const A3_SPEC_FILE: &str = "a3_blank_1to75.spec.json";
pub(crate) const A2_SPEC_FILE: &str = "a2_blank_1to100.spec.json";
pub(crate) const DEFAULT_DRAWER: &str = "CAD直出";

const PROTECTED_BASE_LAYERS: &[&str] = &[
    "z外框",
    "z内框",
    "图框及标题栏",
    "LOGO_BLUE",
    "LOGO_RED",
    "图签填写",
];
pub(crate) const TITLE_BLOCK_KEYS: &[&str] = &[
    "project",
    "subproject",
    "contract",
    "phase",
    "title1",
    "title2",
    "scaleLabel",
    "date",
    "drawingNo",
    "drawer",
];

#[derive(Clone, Copy)]
pub(crate) struct PaperFrame {
    pub scale: f64,
    pub ix0: f64,
    pub iy0: f64,
    pub iw: f64,
    pub ih: f64,
}

impl PaperFrame {
    pub const A3: Self = Self {
        scale: 75.0,
        ix0: 1875.0,
        iy0: 375.0,
        iw: 29250.0,
        ih: 21525.0,
    };
    pub const A2: Self = Self {
        scale: 100.0,
        ix0: 2500.0,
        iy0: 1000.0,
        iw: 55900.0,
        ih: 40000.0,
    };

    #[inline]
    pub fn mm(&self, v: f64) -> f64 {
        v * self.scale
    }
}

#[inline]
pub(crate) fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[inline]
pub(crate) fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub(crate) fn sanitize_short(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

pub(crate) fn check_range(name: &str, val: f64, lo: f64, hi: f64) -> Result<f64, String> {
    if !val.is_finite() || val < lo || val > hi {
        return Err(format!("{name} 须在 {lo} ~ {hi} 范围内（收到 {val}）"));
    }
    Ok(val)
}

pub(crate) fn load_base_spec(
    tpl_dir: &Path,
    spec_file: &str,
    defaults: &[(&str, String)],
    fields: &BTreeMap<String, String>,
    today_cn: &str,
) -> Result<(Value, Vec<Value>), String> {
    let base_path = tpl_dir.join(spec_file);
    let raw = std::fs::read(&base_path)
        .map_err(|e| format!("cannot read base frame {}: {e}", base_path.display()))?;
    let mut base: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("invalid base frame json: {e}"))?;
    let mut kept = Vec::new();
    let mut slot_idx = 0usize;
    if let Some(ents) = base.get("entities").and_then(Value::as_array) {
        for ent in ents {
            let lyr = ent.get("layer").and_then(Value::as_str).unwrap_or("");
            if !PROTECTED_BASE_LAYERS.contains(&lyr) {
                continue;
            }
            let mut e = ent.clone();
            if lyr == "图签填写" && e.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(key) = TITLE_BLOCK_KEYS.get(slot_idx) {
                    let user_val = fields
                        .get(*key)
                        .map(|v| sanitize_short(v, 80))
                        .filter(|v| !v.is_empty());
                    let default_val = defaults
                        .iter()
                        .find(|(k, _)| k == key)
                        .map(|(_, v)| v.clone());
                    let chosen = user_val.or(default_val).unwrap_or_else(|| {
                        if *key == "date" {
                            today_cn.to_owned()
                        } else {
                            String::new()
                        }
                    });
                    e["value"] = Value::String(chosen);
                }
                slot_idx += 1;
            }
            kept.push(e);
        }
    }
    if slot_idx != TITLE_BLOCK_KEYS.len() {
        return Err(format!(
            "base frame {} expected {} title_block slots, found {}",
            spec_file,
            TITLE_BLOCK_KEYS.len(),
            slot_idx
        ));
    }
    base["entities"] = Value::Array(Vec::new());
    Ok((base, kept))
}

pub(crate) fn line(
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    layer: &str,
    color: Option<u32>,
    lt: Option<&str>,
) -> Value {
    let mut obj = json!({
        "type": "line",
        "from": [r2(x1), r2(y1)],
        "to": [r2(x2), r2(y2)],
        "layer": layer,
    });
    if let Some(c) = color {
        obj["color"] = json!(c);
    }
    if let Some(l) = lt {
        obj["linetype"] = json!(l);
    }
    obj
}

pub(crate) fn poly(
    pts: &[[f64; 2]],
    closed: bool,
    layer: &str,
    color: Option<u32>,
    lt: Option<&str>,
) -> Value {
    let arr: Vec<[f64; 2]> = pts.iter().map(|p| [r2(p[0]), r2(p[1])]).collect();
    let mut obj = json!({
        "type": "polyline",
        "points": arr,
        "closed": closed,
        "layer": layer,
    });
    if let Some(c) = color {
        obj["color"] = json!(c);
    }
    if let Some(l) = lt {
        obj["linetype"] = json!(l);
    }
    obj
}

pub(crate) fn rect(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    layer: &str,
    color: Option<u32>,
    lt: Option<&str>,
) -> Value {
    poly(
        &[[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
        true,
        layer,
        color,
        lt,
    )
}

pub(crate) fn circle(cx: f64, cy: f64, r: f64, layer: &str, color: Option<u32>) -> Value {
    let mut obj = json!({
        "type": "circle",
        "center": [r2(cx), r2(cy)],
        "radius": r2(r),
        "layer": layer,
    });
    if let Some(c) = color {
        obj["color"] = json!(c);
    }
    obj
}

pub(crate) fn circle_pts(cx: f64, cy: f64, r: f64, n: usize) -> Vec<[f64; 2]> {
    (0..n)
        .map(|i| {
            let a = (i as f64) * 2.0 * PI / (n as f64);
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

pub(crate) fn push_solid_dot(
    ents: &mut Vec<Value>,
    cx: f64,
    cy: f64,
    r: f64,
    layer: &str,
    color: u32,
) {
    let pts = circle_pts(cx, cy, r, 14);
    ents.push(json!({
        "type": "hatch",
        "points": pts.iter().map(|p| [r2(p[0]), r2(p[1])]).collect::<Vec<_>>(),
        "pattern": "SOLID",
        "layer": layer,
        "color": color,
    }));
    ents.push(circle(cx, cy, r, layer, Some(color)));
}

pub(crate) fn arc(
    cx: f64,
    cy: f64,
    r: f64,
    start_deg: f64,
    end_deg: f64,
    layer: &str,
    color: u32,
) -> Value {
    json!({
        "type": "arc",
        "center": [r2(cx), r2(cy)],
        "radius": r2(r),
        "start_deg": r2(start_deg),
        "end_deg": r2(end_deg),
        "layer": layer,
        "color": color,
    })
}

pub(crate) fn text_f(
    frame: PaperFrame,
    cx: f64,
    cy: f64,
    value: &str,
    h_mm_paper: f64,
    justify: &str,
    layer: &str,
    color: u32,
) -> Value {
    json!({
        "type": "text",
        "at": [r2(cx), r2(cy)],
        "value": value,
        "height": r2(frame.mm(h_mm_paper)),
        "rotation_deg": 0,
        "justify": justify,
        "layer": layer,
        "color": color,
    })
}

pub(crate) fn hatch_pattern(
    pts: &[[f64; 2]],
    holes: Option<&[Vec<[f64; 2]>]>,
    pattern: &str,
    scale: f64,
    angle_deg: f64,
    layer: &str,
    color: u32,
) -> Value {
    let mut obj = json!({
        "type": "hatch",
        "points": pts.iter().map(|p| [r2(p[0]), r2(p[1])]).collect::<Vec<_>>(),
        "pattern": pattern,
        "pattern_scale": scale,
        "pattern_angle": angle_deg,
        "layer": layer,
        "color": color,
    });
    if let Some(hs) = holes {
        let converted: Vec<Vec<[f64; 2]>> = hs
            .iter()
            .map(|h| h.iter().map(|p| [r2(p[0]), r2(p[1])]).collect())
            .collect();
        obj["holes"] = json!(converted);
    }
    obj
}

pub(crate) fn dim_x(x1: f64, y1: f64, x2: f64, y2: f64, offset: f64) -> Value {
    json!({
        "type": "dimension",
        "mode": "linear",
        "axis": "x",
        "from": [r2(x1), r2(y1)],
        "to": [r2(x2), r2(y2)],
        "offset": r2(offset),
        "style": "DIM_14JU",
        "layer": "标注",
        "color": 5,
    })
}

pub(crate) fn dim_y(x1: f64, y1: f64, x2: f64, y2: f64, offset: f64) -> Value {
    json!({
        "type": "dimension",
        "mode": "linear",
        "axis": "y",
        "from": [r2(x1), r2(y1)],
        "to": [r2(x2), r2(y2)],
        "offset": r2(offset),
        "style": "DIM_14JU",
        "layer": "标注",
        "color": 5,
    })
}

pub(crate) fn dim_aligned(p1: [f64; 2], p2: [f64; 2], offset: f64) -> Value {
    json!({
        "type": "dimension",
        "mode": "aligned",
        "from": [r2(p1[0]), r2(p1[1])],
        "to": [r2(p2[0]), r2(p2[1])],
        "offset": r2(offset),
        "style": "DIM_14JU",
        "layer": "标注",
        "color": 5,
    })
}

pub(crate) fn dim_radius(center: [f64; 2], edge: [f64; 2], offset: f64) -> Value {
    json!({
        "type": "dimension",
        "mode": "radius",
        "from": [r2(center[0]), r2(center[1])],
        "to": [r2(edge[0]), r2(edge[1])],
        "offset": r2(offset.max(0.0)),
        "style": "DIM_14JU",
        "layer": "标注",
        "color": 5,
    })
}

pub(crate) fn dim_diameter(center: [f64; 2], edge: [f64; 2], offset: f64) -> Value {
    json!({
        "type": "dimension",
        "mode": "diameter",
        "from": [r2(center[0]), r2(center[1])],
        "to": [r2(edge[0]), r2(edge[1])],
        "offset": r2(offset.max(0.0)),
        "style": "DIM_14JU",
        "layer": "标注",
        "color": 5,
    })
}

pub(crate) fn dim_angular(vertex: [f64; 2], p1: [f64; 2], p2: [f64; 2], offset: f64) -> Value {
    json!({
        "type": "dimension",
        "mode": "angular",
        "vertex": [r2(vertex[0]), r2(vertex[1])],
        "from": [r2(p1[0]), r2(p1[1])],
        "to": [r2(p2[0]), r2(p2[1])],
        "offset": r2(offset.max(1.0)),
        "style": "DIM_14JU",
        "layer": "标注",
        "color": 5,
    })
}

pub(crate) fn arch_poly(cx: f64, by: f64, sy: f64, r: f64, n_seg: usize) -> Vec<[f64; 2]> {
    let mut pts = Vec::with_capacity(n_seg + 3);
    pts.push([cx - r, by]);
    pts.push([cx + r, by]);
    pts.push([cx + r, sy]);
    for i in 1..n_seg {
        let a = (i as f64) * PI / (n_seg as f64);
        pts.push([cx + r * a.cos(), sy + r * a.sin()]);
    }
    pts.push([cx - r, sy]);
    pts
}

/// Open U-shaped arch+sidewall concrete ring strictly ABOVE floor `y = by` (zero bottom-slab
/// shotcrete, matching real Bureau 14 support drawings `S44-01-84` / `S44-01-18_x`).
pub(crate) fn arch_open_ring_poly(
    cx: f64,
    by: f64,
    sy: f64,
    r_in: f64,
    r_out: f64,
    n_seg: usize,
) -> Vec<[f64; 2]> {
    let mut pts = Vec::with_capacity(n_seg * 2 + 4);
    // Outer contour: left foot -> springline -> crown -> right springline -> right foot
    pts.push([cx - r_out, by]);
    pts.push([cx - r_out, sy]);
    for i in 1..n_seg {
        let a = PI - (i as f64) * PI / (n_seg as f64);
        pts.push([cx + r_out * a.cos(), sy + r_out * a.sin()]);
    }
    pts.push([cx + r_out, sy]);
    pts.push([cx + r_out, by]);
    // Inner contour back: right foot -> right springline -> crown -> left springline -> left foot
    pts.push([cx + r_in, by]);
    pts.push([cx + r_in, sy]);
    for i in 1..n_seg {
        let a = (i as f64) * PI / (n_seg as f64);
        pts.push([cx + r_in * a.cos(), sy + r_in * a.sin()]);
    }
    pts.push([cx - r_in, sy]);
    pts.push([cx - r_in, by]);
    pts
}

/// Open U-shaped path (no bottom closing segment) for steel arch / excavation profile.
pub(crate) fn arch_open_path(cx: f64, by: f64, sy: f64, r: f64, n_seg: usize) -> Vec<[f64; 2]> {
    let mut pts = Vec::with_capacity(n_seg + 3);
    pts.push([cx - r, by]);
    pts.push([cx - r, sy]);
    for i in 1..n_seg {
        let a = PI - (i as f64) * PI / (n_seg as f64);
        pts.push([cx + r * a.cos(), sy + r * a.sin()]);
    }
    pts.push([cx + r, sy]);
    pts.push([cx + r, by]);
    pts
}

/// Load a pre-sanitized Bureau 14 gold master Drawing JSON (`gold/<filename>`) and dynamically
/// override its 10 `图签填写` slots while preserving 100% of the real vector geometry and emblem.
pub(crate) fn load_gold_master(
    tpl_dir: &Path,
    filename: &str,
    defaults: &[(&str, String)],
    fields: &BTreeMap<String, String>,
    today_cn: &str,
) -> Result<(Value, Vec<Value>), String> {
    let path = tpl_dir.join("gold").join(filename);
    let raw = std::fs::read(&path)
        .map_err(|e| format!("cannot read gold master {}: {e}", path.display()))?;
    let mut spec: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("invalid gold master json {}: {e}", path.display()))?;
    let mut slot_idx = 0usize;
    let ents = spec
        .get_mut("entities")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| format!("gold master {} missing entities array", path.display()))?;
    let mut out = std::mem::take(ents);
    for e in &mut out {
        if e.get("layer").and_then(Value::as_str) == Some("图签填写")
            && e.get("type").and_then(Value::as_str) == Some("text")
        {
            if let Some(key) = TITLE_BLOCK_KEYS.get(slot_idx) {
                let user_val = fields
                    .get(*key)
                    .map(|v| sanitize_short(v, 80))
                    .filter(|v| !v.is_empty());
                let default_val = defaults
                    .iter()
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| v.clone());
                let chosen = user_val.or(default_val).unwrap_or_else(|| {
                    if *key == "date" {
                        today_cn.to_owned()
                    } else {
                        String::new()
                    }
                });
                e["value"] = Value::String(chosen);
            }
            slot_idx += 1;
        }
    }
    if slot_idx != TITLE_BLOCK_KEYS.len() {
        return Err(format!(
            "gold master {} expected {} title_block slots, found {}",
            filename,
            TITLE_BLOCK_KEYS.len(),
            slot_idx
        ));
    }
    Ok((spec, out))
}

/// Load a single sanitized real Bureau 14 CAD block from `gold/gold_blocks.json`.
pub(crate) fn load_gold_block(tpl_dir: &Path, block_name: &str) -> Result<(Value, f64, f64), String> {
    let path = tpl_dir.join("gold").join("gold_blocks.json");
    let raw = std::fs::read(&path)
        .map_err(|e| format!("cannot read gold block library {}: {e}", path.display()))?;
    let lib: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("invalid gold_blocks.json: {e}"))?;
    let arr = lib
        .get("blocks")
        .and_then(Value::as_array)
        .ok_or_else(|| "gold_blocks.json missing blocks array".to_owned())?;
    let found = arr
        .iter()
        .find(|b| b.get("name").and_then(Value::as_str) == Some(block_name))
        .ok_or_else(|| format!("gold block '{block_name}' not found in gold_blocks.json"))?;
    let w = found.get("width").and_then(Value::as_f64).unwrap_or(1000.0).max(1.0);
    let h = found.get("height").and_then(Value::as_f64).unwrap_or(1000.0).max(1.0);
    let def = json!({
        "name": block_name,
        "entities": found.get("entities").cloned().unwrap_or_else(|| json!([])),
    });
    Ok((def, w, h))
}

pub(crate) fn polygon_area_mm2(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut s = 0.0;
    for i in 0..n {
        let j = (i + 1) % n;
        s += pts[i][0] * pts[j][1] - pts[j][0] * pts[i][1];
    }
    (s * 0.5).abs()
}

pub(crate) fn polyline_len_mm(pts: &[[f64; 2]]) -> f64 {
    pts.windows(2)
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .sum()
}

pub(crate) fn sample_arc_length(path: &[[f64; 2]], count: usize) -> Vec<[f64; 2]> {
    if count == 0 || path.len() < 2 {
        return Vec::new();
    }
    if count == 1 {
        return vec![path[0]];
    }
    let mut cum = vec![0.0_f64];
    for w in path.windows(2) {
        cum.push(cum.last().copied().unwrap_or(0.0) + (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]));
    }
    let total = *cum.last().unwrap_or(&0.0);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let tg = total * (i as f64) / ((count - 1) as f64);
        for s in 0..(path.len() - 1) {
            if cum[s] <= tg && tg <= cum[s + 1] + 1e-6 {
                let seg = (cum[s + 1] - cum[s]).max(1e-6);
                let u = ((tg - cum[s]) / seg).clamp(0.0, 1.0);
                out.push([
                    path[s][0] + u * (path[s + 1][0] - path[s][0]),
                    path[s][1] + u * (path[s + 1][1] - path[s][1]),
                ]);
                break;
            }
        }
    }
    out
}

pub(crate) fn push_title_header_f(
    ents: &mut Vec<Value>,
    frame: PaperFrame,
    title: &str,
    subtitle: &str,
    scale_bar_m: Option<u32>,
) {
    let cx = frame.ix0 + frame.iw * 0.5;
    let ty = frame.iy0 + frame.ih - frame.mm(17.5);
    let h_title = if frame.scale > 90.0 { 6.6 } else { 5.4 };
    let h_sub = if frame.scale > 90.0 { 2.8 } else { 2.35 };
    ents.push(text_f(frame, cx, ty, title, h_title, "MC", "文字说明", 7));
    let half = frame.mm((title.chars().count() as f64 * (h_title * 0.57)).max(46.0));
    ents.push(line(cx - half, ty - frame.mm(4.7), cx + half, ty - frame.mm(4.7), "文字说明", Some(7), None));
    ents.push(line(cx - half, ty - frame.mm(5.6), cx + half, ty - frame.mm(5.6), "文字说明", Some(7), None));
    ents.push(text_f(frame, cx, ty - frame.mm(9.4), subtitle, h_sub, "MC", "文字说明", 8));
    if let Some(bar_m) = scale_bar_m {
        let total = (bar_m as f64) * 1000.0;
        let segs = bar_m.max(3) as usize;
        let seg_len = total / (segs as f64);
        let bx0 = cx - total * 0.5;
        let by0 = ty - frame.mm(15.6);
        let bh = frame.mm(1.3);
        ents.push(text_f(frame, bx0 - frame.mm(6.2), by0 + bh * 0.5, "比例尺", 1.85, "MR", "文字说明", 7));
        for i in 0..segs {
            let bx = bx0 + (i as f64) * seg_len;
            ents.push(rect(bx, by0, seg_len, bh, "文字说明", Some(7), None));
            if i % 2 == 0 {
                ents.push(json!({
                    "type": "hatch",
                    "points": [[r2(bx), r2(by0)], [r2(bx + seg_len), r2(by0)], [r2(bx + seg_len), r2(by0 + bh)], [r2(bx), r2(by0 + bh)]],
                    "pattern": "SOLID",
                    "layer": "文字说明",
                    "color": 7,
                }));
            }
            ents.push(text_f(frame, bx, by0 - frame.mm(1.8), &format!("{:.1}", (i as f64) * (bar_m as f64) / (segs as f64)), 1.65, "MC", "文字说明", 7));
        }
        ents.push(text_f(frame, bx0 + total, by0 - frame.mm(1.8), &format!("{:.1}(m)", bar_m as f64), 1.65, "MC", "文字说明", 7));
    }
}

pub(crate) fn push_section_caption_f(
    ents: &mut Vec<Value>,
    frame: PaperFrame,
    cx: f64,
    y: f64,
    title: &str,
    subtitle: Option<&str>,
    half_w: f64,
) {
    ents.push(text_f(frame, cx, y, title, 2.95, "MC", "文字说明", 7));
    ents.push(line(cx - half_w, y - frame.mm(2.6), cx + half_w, y - frame.mm(2.6), "文字说明", Some(7), None));
    ents.push(line(cx - half_w, y - frame.mm(3.25), cx + half_w, y - frame.mm(3.25), "文字说明", Some(7), None));
    if let Some(sub) = subtitle {
        ents.push(text_f(frame, cx, y - frame.mm(5.8), sub, 2.0, "MC", "文字说明", 8));
    }
}

pub(crate) fn push_elev_mark_f(ents: &mut Vec<Value>, frame: PaperFrame, ex: f64, ey: f64, label: &str) {
    let s = frame.mm(2.9);
    ents.push(line(ex - s * 1.1, ey, ex + s * 1.1, ey, "标注", Some(7), None));
    ents.push(poly(
        &[[ex, ey], [ex - s * 0.62, ey + s * 0.88], [ex + s * 0.62, ey + s * 0.88]],
        true,
        "标注",
        Some(7),
        None,
    ));
    ents.push(text_f(frame, ex - s * 1.3, ey + s * 0.45, label, 1.9, "MR", "标注", 7));
}

pub(crate) fn push_shelf_leader_f(
    ents: &mut Vec<Value>,
    frame: PaperFrame,
    target: [f64; 2],
    elbow: [f64; 2],
    shelf_end_x: f64,
    line1: &str,
    line2: Option<&str>,
) {
    ents.push(circle(target[0], target[1], frame.mm(0.85), "引线", Some(7)));
    ents.push(poly(&[target, elbow, [shelf_end_x, elbow[1]]], false, "引线", Some(7), None));
    let go_left = shelf_end_x < elbow[0];
    let tx = if go_left { shelf_end_x + frame.mm(0.9) } else { elbow[0] + frame.mm(0.9) };
    ents.push(text_f(frame, tx, elbow[1] + frame.mm(2.4), line1, 1.95, "ML", "文字说明", 7));
    if let Some(l2) = line2 {
        ents.push(text_f(frame, tx, elbow[1] - frame.mm(2.4), l2, 1.65, "ML", "文字说明", 8));
    }
}

pub(crate) fn push_notes_f(
    ents: &mut Vec<Value>,
    frame: PaperFrame,
    x: f64,
    y_top: f64,
    lines: &[String],
    h_mm: f64,
    step_mm: f64,
) {
    ents.push(text_f(frame, x, y_top, "说明：", h_mm * 1.25, "ML", "文字说明", 7));
    for (i, ln) in lines.iter().enumerate() {
        ents.push(text_f(frame, x, y_top - frame.mm(step_mm * 1.1) - (i as f64) * frame.mm(step_mm), ln, h_mm, "ML", "文字说明", 7));
    }
}

/// Procedural crisp gravel-triangle + sand-dot concrete texture (matches real Bureau 14
/// `9.2.3-5` / `11.2-9` concrete hatching deterministically across AutoCAD, PDF, and tiny-skia).
pub(crate) fn push_concrete_stipple_rect(
    ents: &mut Vec<Value>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    cell: f64,
    layer: &str,
    tri_color: u32,
    dot_color: u32,
) {
    let cols = ((w / cell).floor() as usize).clamp(1, 24);
    let rows = ((h / cell).floor() as usize).clamp(1, 16);
    let dx = w / (cols as f64);
    let dy = h / (rows as f64);
    let tri = cell.min(dx.min(dy)) * 0.14;
    for r in 0..rows {
        for c in 0..cols {
            let seed = ((r * 31 + c * 17) % 11) as f64;
            let cx = x + (c as f64 + 0.30 + (seed % 4.0) * 0.11) * dx;
            let cy = y + (r as f64 + 0.34 + ((seed * 3.0) % 4.0) * 0.10) * dy;
            if (r + c) % 2 == 0 {
                let ang = seed * 0.55;
                let pts = [
                    [cx + tri * ang.cos(), cy + tri * ang.sin()],
                    [cx + tri * (ang + 2.1).cos(), cy + tri * (ang + 2.1).sin()],
                    [cx + tri * (ang + 4.2).cos(), cy + tri * (ang + 4.2).sin()],
                ];
                ents.push(poly(&pts, true, layer, Some(tri_color), None));
            }
            let dot_x = x + (c as f64 + 0.72) * dx;
            let dot_y = y + (r as f64 + 0.25 + ((r * 7 + c * 3) % 5) as f64 * 0.12) * dy;
            if dot_x < x + w - 20.0 && dot_y < y + h - 20.0 {
                ents.push(circle(dot_x, dot_y, (tri * 0.18).max(16.0), layer, Some(dot_color)));
            }
        }
    }
}

/// Authentic Bureau 14 rock-surface `v` / `λ` tick marks along a boundary segment.
pub(crate) fn push_rock_face_ticks(
    ents: &mut Vec<Value>,
    p1: [f64; 2],
    p2: [f64; 2],
    tick_len: f64,
    spacing: f64,
    side: f64,
) {
    let dx = p2[0] - p1[0];
    let dy = p2[1] - p1[1];
    let len = dx.hypot(dy);
    if len < spacing {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let (nx, ny) = (-uy * side, ux * side);
    let n = ((len / spacing).floor() as usize).clamp(1, 30);
    for i in 0..n {
        let t = ((i as f64) + 0.5) / (n as f64);
        let bx = p1[0] + dx * t;
        let by = p1[1] + dy * t;
        let tip = [bx + nx * tick_len, by + ny * tick_len];
        let wing_l = [bx - ux * tick_len * 0.55, by - uy * tick_len * 0.55];
        let wing_r = [bx + ux * tick_len * 0.55, by + uy * tick_len * 0.55];
        ents.push(poly(&[wing_l, tip, wing_r], false, "围岩", Some(8), None));
    }
}

/// Authentic Bureau 14 red-blue split direction arrow (`施工方向` / `浇筑方向`).
pub(crate) fn push_direction_arrow(
    ents: &mut Vec<Value>,
    x: f64,
    y: f64,
    len: f64,
    h: f64,
    go_right: bool,
) {
    let dir = if go_right { 1.0 } else { -1.0 };
    let tip = x + dir * len;
    let neck = x + dir * (len * 0.62);
    ents.push(line(x, y, neck, y, "标注", Some(5), None));
    let upper = [[neck, y], [neck, y + h], [tip, y]];
    let lower = [[neck, y], [neck, y - h], [tip, y]];
    ents.push(json!({
        "type": "hatch",
        "points": upper.iter().map(|p| [r2(p[0]), r2(p[1])]).collect::<Vec<_>>(),
        "pattern": "SOLID",
        "layer": "锚杆支护",
        "color": 1,
    }));
    ents.push(json!({
        "type": "hatch",
        "points": lower.iter().map(|p| [r2(p[0]), r2(p[1])]).collect::<Vec<_>>(),
        "pattern": "SOLID",
        "layer": "标注",
        "color": 5,
    }));
}

#[derive(Clone, Copy)]
pub(crate) enum LegendKind {
    Line(&'static str, u32, Option<&'static str>),
    Concrete,
    Shotcrete,
    ProtectionGrid,
    RockFace,
    Bolt,
    SteelArch,
    BlastCharged,
    BlastRelief,
    ConstJoint,
    DirArrow,
    StepCircle(&'static str),
}

/// Standardized Bureau 14 legend box supporting 12 authentic hydropower drafting symbols.
pub(crate) fn push_legend_v2(
    ents: &mut Vec<Value>,
    frame: PaperFrame,
    x: f64,
    y_bottom: f64,
    w: f64,
    rows: &[(LegendKind, String)],
) {
    let row_h = frame.mm(5.8);
    let head_h = frame.mm(7.2);
    let h = head_h + (rows.len() as f64) * row_h + frame.mm(2.6);
    ents.push(rect(x, y_bottom, w, h, "图例", Some(7), None));
    ents.push(line(x, y_bottom + h - head_h, x + w, y_bottom + h - head_h, "图例", Some(7), None));
    ents.push(text_f(frame, x + w * 0.5, y_bottom + h - head_h * 0.5, "图  例", 2.55, "MC", "图例", 7));
    for (i, (kind, label)) in rows.iter().enumerate() {
        let yy = y_bottom + h - head_h - frame.mm(3.6) - (i as f64) * row_h;
        let x1 = x + frame.mm(5.5);
        let x2 = x + frame.mm(24.0);
        let xm = (x1 + x2) * 0.5;
        let hh = frame.mm(1.65);
        match *kind {
            LegendKind::Line(lyr, color, lt) => {
                ents.push(line(x1, yy, x2, yy, lyr, Some(color), lt));
            }
            LegendKind::Concrete => {
                ents.push(rect(x1, yy - hh, x2 - x1, hh * 2.0, "二衬混凝土", Some(7), None));
                push_concrete_stipple_rect(ents, x1, yy - hh, x2 - x1, hh * 2.0, frame.mm(3.1), "二衬混凝土", 1, 8);
            }
            LegendKind::Shotcrete => {
                ents.push(rect(x1, yy - hh, x2 - x1, hh * 2.0, "喷射混凝土", Some(3), None));
                ents.push(hatch_pattern(
                    &[[x1, yy - hh], [x2, yy - hh], [x2, yy + hh], [x1, yy + hh]],
                    None,
                    "ANSI31",
                    5.5,
                    45.0,
                    "喷射混凝土",
                    3,
                ));
            }
            LegendKind::ProtectionGrid => {
                ents.push(rect(x1, yy - hh, x2 - x1, hh * 2.0, "开挖分区", Some(6), None));
                ents.push(hatch_pattern(
                    &[[x1, yy - hh], [x2, yy - hh], [x2, yy + hh], [x1, yy + hh]],
                    None,
                    "ANSI37",
                    8.0,
                    0.0,
                    "开挖分区",
                    6,
                ));
            }
            LegendKind::RockFace => {
                ents.push(line(x1, yy, x2, yy, "围岩", Some(7), None));
                push_rock_face_ticks(ents, [x1, yy], [x2, yy], frame.mm(1.7), frame.mm(6.0), -1.0);
            }
            LegendKind::Bolt => {
                ents.push(line(x1, yy, x2, yy, "锚杆支护", Some(1), None));
                ents.push(line(x1, yy - frame.mm(1.5), x1, yy + frame.mm(1.5), "锚杆支护", Some(1), None));
                ents.push(circle(x2, yy, frame.mm(0.95), "锚杆支护", Some(1)));
            }
            LegendKind::SteelArch => {
                ents.push(line(x1, yy + frame.mm(1.2), x2, yy + frame.mm(1.2), "锚杆支护", Some(1), None));
                ents.push(line(x1, yy, x2, yy, "锚杆支护", Some(1), None));
                ents.push(line(x1, yy - frame.mm(1.2), x2, yy - frame.mm(1.2), "锚杆支护", Some(1), None));
            }
            LegendKind::BlastCharged => {
                push_solid_dot(ents, xm, yy, frame.mm(1.45), "结构线-已开挖", 7);
            }
            LegendKind::BlastRelief => {
                ents.push(circle(xm, yy, frame.mm(1.45), "结构线-已开挖", Some(7)));
            }
            LegendKind::ConstJoint => {
                // Explicit dash-dot segments so it never renders solid at legend width.
                let span = x2 - x1;
                let segs: [(f64, f64); 5] = [
                    (0.00, 0.24),
                    (0.32, 0.36),
                    (0.44, 0.68),
                    (0.76, 0.80),
                    (0.88, 1.00),
                ];
                for (u0, u1) in segs {
                    ents.push(line(x1 + span * u0, yy, x1 + span * u1, yy, "中心线", Some(6), None));
                }
            }
            LegendKind::DirArrow => {
                push_direction_arrow(ents, x1 + frame.mm(1.0), yy, x2 - x1 - frame.mm(2.0), frame.mm(1.5), true);
            }
            LegendKind::StepCircle(mark) => {
                ents.push(circle(xm, yy, frame.mm(2.1), "标注", Some(5)));
                ents.push(text_f(frame, xm, yy, mark, 1.9, "MC", "标注", 5));
            }
        }
        ents.push(text_f(frame, x2 + frame.mm(4.5), yy, label, 1.95, "ML", "图例", 7));
    }
}

/// Real Bureau 14 hot-rolled I-beam catalog (`GB/T 706-2016` standard nominal dimensions & kg/m).
#[derive(Clone, Copy)]
pub(crate) struct SteelArchSpec {
    pub label: &'static str,
    pub h_mm: f64,
    pub b_mm: f64,
    pub tw_mm: f64,
    pub tf_mm: f64,
    pub kg_per_m: f64,
}

pub(crate) fn resolve_steel_arch(raw: Option<&str>) -> SteelArchSpec {
    match raw.unwrap_or("I18").trim().to_ascii_uppercase().as_str() {
        "I20B" | "I20" => SteelArchSpec { label: "I20b", h_mm: 200.0, b_mm: 102.0, tw_mm: 9.0, tf_mm: 11.4, kg_per_m: 31.07 },
        "I22B" | "I22" => SteelArchSpec { label: "I22b", h_mm: 220.0, b_mm: 112.0, tw_mm: 9.5, tf_mm: 12.3, kg_per_m: 36.52 },
        "I25B" | "I25" => SteelArchSpec { label: "I25b", h_mm: 250.0, b_mm: 118.0, tw_mm: 10.0, tf_mm: 13.0, kg_per_m: 42.03 },
        _ => SteelArchSpec { label: "I18", h_mm: 180.0, b_mm: 94.0, tw_mm: 6.5, tf_mm: 10.7, kg_per_m: 24.14 },
    }
}

/// Draws a crisp enlarged I-beam cross-section profile detail.
pub(crate) fn push_steel_beam_section(
    ents: &mut Vec<Value>,
    cx: f64,
    cy: f64,
    draw_h: f64,
    spec: SteelArchSpec,
) {
    let sc = draw_h / spec.h_mm;
    let hw = spec.b_mm * 0.5 * sc;
    let hh = spec.h_mm * 0.5 * sc;
    let tw = spec.tw_mm * 0.5 * sc;
    let tf = spec.tf_mm * sc;
    let pts = [
        [cx - hw, cy - hh],
        [cx + hw, cy - hh],
        [cx + hw, cy - hh + tf],
        [cx + tw, cy - hh + tf],
        [cx + tw, cy + hh - tf],
        [cx + hw, cy + hh - tf],
        [cx + hw, cy + hh],
        [cx - hw, cy + hh],
        [cx - hw, cy + hh - tf],
        [cx - tw, cy + hh - tf],
        [cx - tw, cy - hh + tf],
        [cx - hw, cy - hh + tf],
    ];
    ents.push(poly(&pts, true, "锚杆支护", Some(1), None));
}
