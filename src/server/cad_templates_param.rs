//! Pure-Rust 1:1 Sinohydro Bureau 14 parametric CAD spec builders.
//!
//! Zero JS VM, zero Python, zero hardcoded emblem geometry: loads the exact GB/T 14689 A3
//! frame, title block grid, and 4-polygon PowerChina emblem (`LOGO_BLUE`/`LOGO_RED`) from
//! `<workspace>/cad_templates/14ju/a3_blank_1to75.spec.json` at render time.
//!
//! References inspected 1:1 from real Bureau 14 drawings:
//! - `tunnel_blast_design`: aligned with `图11-10：施工支洞典型断面开挖爆破设计示意图.dwg`
//!   and `图11-3：进厂交通洞Ⅱ、Ⅲ类围岩开挖爆破设计示意图.dwg` (solid filled dots, ring
//!   polylines with Ms labels, `掏槽孔大样图 1:20`, 2-tier 13-col `爆破设计参数表` with
//!   explicit per-delay `段药量(kg)`, and `爆破设计主要技术参数`).
//! - `tunnel_arch_support`: aligned with `KM-A4891E-S44-01-84 尾闸运输洞开挖支护图`
//!   (graphic scale bar, radial arch bolts with angle dim, chained `t | span | t` dims,
//!   weep holes, zoomed anchor-head detail, per-meter BOQ table, legend & notes).

use std::{collections::BTreeMap, f64::consts::PI, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const SCALE: f64 = 75.0;
const BASE_SPEC_FILE: &str = "a3_blank_1to75.spec.json";
const DEFAULT_DRAWER: &str = "CAD直出";
const PROTECTED_BASE_LAYERS: &[&str] = &[
    "z外框",
    "z内框",
    "图框及标题栏",
    "LOGO_BLUE",
    "LOGO_RED",
    "图签填写",
];
const TITLE_BLOCK_KEYS: &[&str] = &[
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

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub(crate) struct RenderParams {
    pub span_mm: Option<f64>,
    pub wall_h_mm: Option<f64>,
    pub shotcrete_mm: Option<f64>,
    pub bolt_count: Option<u32>,
    pub bolt_len_m: Option<f64>,
    pub bolt_spacing_m: Option<f64>,
    pub bolt_dia_mm: Option<u32>,
    pub advance_m: Option<f64>,
    pub perim_spacing_mm: Option<f64>,
    pub rock_class: Option<String>,
    pub rock_preset: Option<String>,
    pub split_ms11: Option<bool>,
    // Wave-1 steel arch + pipe shed
    pub steel_model: Option<String>,
    pub arch_spacing_m: Option<f64>,
    pub pipe_count: Option<u32>,
    pub pipe_len_m: Option<f64>,
    pub pipe_dip_deg: Option<f64>,
    // Wave-1 vertical shaft blast
    pub pilot_dia_m: Option<f64>,
    // Wave-1 cavern bench blast
    pub bench_h_m: Option<f64>,
    pub hole_sp_m: Option<f64>,
    pub row_sp_m: Option<f64>,
    // Wave-1 concrete lining jumbo
    pub lining_t_mm: Option<f64>,
    pub seg_len_m: Option<f64>,
    pub tunnel_len_m: Option<f64>,
    // Wave-1 plug blocks
    pub plug_len_m: Option<f64>,
    pub plug_blocks: Option<u32>,
    pub plug_lifts: Option<u32>,
    // Wave-1 process flowchart
    pub flow_preset: Option<String>,
    pub flow_steps: Option<String>,
    // Wave-2 circular lining / shaft support / grouting ring / monitoring / MEP
    pub grout_hole_count: Option<u32>,
    pub grout_depth_m: Option<f64>,
    pub grout_ring_spacing_m: Option<f64>,
    pub backfill_deg: Option<f64>,
    pub ext_depth_m: Option<f64>,
    pub conv_lines: Option<u32>,
    pub vent_dia_mm: Option<f64>,
    pub ditch_w_mm: Option<f64>,
    pub ditch_h_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ParamSummary {
    pub metrics: BTreeMap<String, Value>,
}

#[inline]
fn mm(v: f64) -> f64 {
    v * SCALE
}

#[inline]
fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[inline]
fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn sanitize_short(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

pub(crate) fn has_parametric_builder(id: &str) -> bool {
    matches!(
        id,
        "tunnel_arch_support"
            | "tunnel_blast_design"
            | "tunnel_steel_arch_pipe_shed"
            | "vertical_shaft_blast"
            | "cavern_bench_blast"
            | "tunnel_concrete_lining_stage"
            | "tunnel_plug_blocks"
            | "grouting_pid_diagram"
            | "process_flowchart"
            | "tunnel_circular_lining"
            | "vertical_shaft_support"
            | "grouting_ring_layout"
            | "cavern_monitoring_layout"
            | "tunnel_mep_utilities"
    )
}

pub(crate) fn has_any_param(p: &RenderParams) -> bool {
    p.span_mm.is_some()
        || p.wall_h_mm.is_some()
        || p.shotcrete_mm.is_some()
        || p.bolt_count.is_some()
        || p.bolt_len_m.is_some()
        || p.bolt_spacing_m.is_some()
        || p.bolt_dia_mm.is_some()
        || p.advance_m.is_some()
        || p.perim_spacing_mm.is_some()
        || p.split_ms11.is_some()
        || p.steel_model.is_some()
        || p.arch_spacing_m.is_some()
        || p.pipe_count.is_some()
        || p.pilot_dia_m.is_some()
        || p.bench_h_m.is_some()
        || p.lining_t_mm.is_some()
        || p.plug_len_m.is_some()
        || p.flow_preset.is_some()
        || p.flow_steps.is_some()
        || p.rock_preset.is_some()
        || p.grout_hole_count.is_some()
        || p.grout_depth_m.is_some()
        || p.grout_ring_spacing_m.is_some()
        || p.backfill_deg.is_some()
        || p.ext_depth_m.is_some()
        || p.conv_lines.is_some()
        || p.vent_dia_mm.is_some()
        || p.ditch_w_mm.is_some()
        || p.ditch_h_mm.is_some()
        || p.rock_class.as_ref().is_some_and(|s| !s.trim().is_empty())
}

fn check_range(name: &str, val: f64, lo: f64, hi: f64) -> Result<f64, String> {
    if !val.is_finite() || val < lo || val > hi {
        return Err(format!("{name} 须在 {lo} ~ {hi} 范围内（收到 {val}）"));
    }
    Ok(val)
}

fn line(x1: f64, y1: f64, x2: f64, y2: f64, layer: &str, color: Option<u32>, lt: Option<&str>) -> Value {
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

fn poly(pts: &[[f64; 2]], closed: bool, layer: &str, color: Option<u32>, lt: Option<&str>) -> Value {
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

fn rect(x: f64, y: f64, w: f64, h: f64, layer: &str, color: Option<u32>, lt: Option<&str>) -> Value {
    poly(
        &[[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
        true,
        layer,
        color,
        lt,
    )
}

fn circle(cx: f64, cy: f64, r: f64, layer: &str, color: Option<u32>) -> Value {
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

fn circle_pts(cx: f64, cy: f64, r: f64, n: usize) -> Vec<[f64; 2]> {
    (0..n)
        .map(|i| {
            let a = (i as f64) * 2.0 * PI / (n as f64);
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

fn push_solid_dot(ents: &mut Vec<Value>, cx: f64, cy: f64, r: f64, layer: &str, color: u32) {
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

fn arc(cx: f64, cy: f64, r: f64, start_deg: f64, end_deg: f64, layer: &str, color: u32) -> Value {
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

fn text(cx: f64, cy: f64, value: &str, h_mm_paper: f64, justify: &str, layer: &str, color: u32) -> Value {
    json!({
        "type": "text",
        "at": [r2(cx), r2(cy)],
        "value": value,
        "height": r2(mm(h_mm_paper)),
        "rotation_deg": 0,
        "justify": justify,
        "layer": layer,
        "color": color,
    })
}

fn hatch_ansi31(pts: &[[f64; 2]], holes: Option<&[Vec<[f64; 2]>]>, scale: f64, angle_deg: f64, layer: &str, color: u32) -> Value {
    let mut obj = json!({
        "type": "hatch",
        "points": pts.iter().map(|p| [r2(p[0]), r2(p[1])]).collect::<Vec<_>>(),
        "pattern": "ANSI31",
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

fn dim_x(x1: f64, y1: f64, x2: f64, y2: f64, offset: f64) -> Value {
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

fn dim_y(x1: f64, y1: f64, x2: f64, y2: f64, offset: f64) -> Value {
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

fn dim_aligned(p1: [f64; 2], p2: [f64; 2], offset: f64) -> Value {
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

fn arch_poly(cx: f64, by: f64, sy: f64, r: f64, n_seg: usize) -> Vec<[f64; 2]> {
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

fn polygon_area_mm2(pts: &[[f64; 2]]) -> f64 {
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

fn polyline_len_mm(pts: &[[f64; 2]]) -> f64 {
    pts.windows(2)
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .sum()
}

fn sample_arc_length(path: &[[f64; 2]], count: usize) -> Vec<[f64; 2]> {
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

fn push_title_header(ents: &mut Vec<Value>, title: &str, subtitle: &str, scale_bar_m: Option<u32>) {
    let cx = 1875.0 + 29250.0 / 2.0; // 16500
    let ty = 375.0 + 21525.0 - mm(17.5); // 20587.5
    ents.push(text(cx, ty, title, 5.4, "MC", "文字说明", 7));
    let half = mm((title.chars().count() as f64 * 3.1).max(46.0));
    ents.push(line(cx - half, ty - mm(4.7), cx + half, ty - mm(4.7), "文字说明", Some(7), None));
    ents.push(line(cx - half, ty - mm(5.6), cx + half, ty - mm(5.6), "文字说明", Some(7), None));
    ents.push(text(cx, ty - mm(9.4), subtitle, 2.35, "MC", "文字说明", 8));
    if let Some(bar_m) = scale_bar_m {
        let total = (bar_m as f64) * 1000.0;
        let segs = bar_m.max(3) as usize;
        let seg_len = total / (segs as f64);
        let bx0 = cx - total / 2.0;
        let by0 = ty - mm(15.6);
        let bh = mm(1.3);
        ents.push(text(bx0 - mm(6.2), by0 + bh * 0.5, "比例尺", 1.85, "MR", "文字说明", 7));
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
            ents.push(text(bx, by0 - mm(1.8), &format!("{:.1}", (i as f64) * (bar_m as f64) / (segs as f64)), 1.65, "MC", "文字说明", 7));
        }
        ents.push(text(bx0 + total, by0 - mm(1.8), &format!("{:.1}(m)", bar_m as f64), 1.65, "MC", "文字说明", 7));
    }
}

fn push_section_caption(ents: &mut Vec<Value>, cx: f64, y: f64, title: &str, subtitle: Option<&str>, half_w: f64) {
    ents.push(text(cx, y, title, 2.95, "MC", "文字说明", 7));
    ents.push(line(cx - half_w, y - mm(2.6), cx + half_w, y - mm(2.6), "文字说明", Some(7), None));
    ents.push(line(cx - half_w, y - mm(3.25), cx + half_w, y - mm(3.25), "文字说明", Some(7), None));
    if let Some(sub) = subtitle {
        ents.push(text(cx, y - mm(5.8), sub, 2.0, "MC", "文字说明", 8));
    }
}

fn push_elev_mark(ents: &mut Vec<Value>, ex: f64, ey: f64, label: &str) {
    let s = mm(2.9);
    ents.push(line(ex - s * 1.1, ey, ex + s * 1.1, ey, "标注", Some(7), None));
    ents.push(poly(
        &[[ex, ey], [ex - s * 0.62, ey + s * 0.88], [ex + s * 0.62, ey + s * 0.88]],
        true,
        "标注",
        Some(7),
        None,
    ));
    ents.push(text(ex - s * 1.3, ey + s * 0.45, label, 1.9, "MR", "标注", 7));
}

fn push_shelf_leader(
    ents: &mut Vec<Value>,
    target: [f64; 2],
    elbow: [f64; 2],
    shelf_end_x: f64,
    line1: &str,
    line2: Option<&str>,
) {
    ents.push(circle(target[0], target[1], mm(0.85), "引线", Some(7)));
    ents.push(poly(&[target, elbow, [shelf_end_x, elbow[1]]], false, "引线", Some(7), None));
    let go_left = shelf_end_x < elbow[0];
    let tx = if go_left { shelf_end_x + mm(0.9) } else { elbow[0] + mm(0.9) };
    ents.push(text(tx, elbow[1] + mm(2.4), line1, 2.0, "ML", "文字说明", 7));
    if let Some(l2) = line2 {
        ents.push(text(tx, elbow[1] - mm(2.4), l2, 1.7, "ML", "文字说明", 8));
    }
}

fn push_notes(ents: &mut Vec<Value>, x: f64, y_top: f64, lines: &[String], h_mm: f64, step_mm: f64) {
    ents.push(text(x, y_top, "说明：", 2.55, "ML", "文字说明", 7));
    for (i, ln) in lines.iter().enumerate() {
        ents.push(text(x, y_top - mm(5.6) - (i as f64) * mm(step_mm), ln, h_mm, "ML", "文字说明", 7));
    }
}

fn push_legend(ents: &mut Vec<Value>, x: f64, y_bottom: f64, w: f64, rows: &[(&str, &str, u32, Option<&str>, &str)]) {
    let row_h = mm(5.6);
    let head_h = mm(7.0);
    let h = head_h + (rows.len() as f64) * row_h + mm(2.4);
    ents.push(rect(x, y_bottom, w, h, "图例", Some(7), None));
    ents.push(line(x, y_bottom + h - head_h, x + w, y_bottom + h - head_h, "图例", Some(7), None));
    ents.push(text(x + w * 0.5, y_bottom + h - head_h * 0.5, "图  例", 2.55, "MC", "图例", 7));
    for (i, (kind, lyr, color, lt, label)) in rows.iter().enumerate() {
        let yy = y_bottom + h - head_h - mm(3.5) - (i as f64) * row_h;
        let x1 = x + mm(5.5);
        let x2 = x + mm(24.0);
        match *kind {
            "band" => {
                let hh = mm(1.55);
                ents.push(rect(x1, yy - hh, x2 - x1, hh * 2.0, lyr, Some(*color), *lt));
                let ang = if *lyr == "围岩" { -45.0 } else { 45.0 };
                ents.push(hatch_ansi31(
                    &[[x1, yy - hh], [x2, yy - hh], [x2, yy + hh], [x1, yy + hh]],
                    None,
                    5.5,
                    ang,
                    lyr,
                    *color,
                ));
            }
            "bolt" => {
                ents.push(line(x1, yy, x2, yy, "锚杆支护", Some(1), None));
                ents.push(line(x1, yy - mm(1.5), x1, yy + mm(1.5), "锚杆支护", Some(1), None));
                ents.push(circle(x2, yy, mm(0.95), "锚杆支护", Some(1)));
            }
            _ => {
                ents.push(line(x1, yy, x2, yy, lyr, Some(*color), *lt));
            }
        }
        ents.push(text(x2 + mm(4.5), yy, label, 1.95, "ML", "图例", 7));
    }
}

fn load_base_a3_spec(
    tpl_dir: &Path,
    defaults: &[(&str, String)],
    fields: &BTreeMap<String, String>,
    today_cn: &str,
) -> Result<(Value, Vec<Value>), String> {
    let base_path = tpl_dir.join(BASE_SPEC_FILE);
    let raw = std::fs::read(&base_path)
        .map_err(|e| format!("cannot read base frame {}: {e}", base_path.display()))?;
    let mut base: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("invalid base frame json: {e}"))?;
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
                    let chosen = user_val
                        .or(default_val)
                        .unwrap_or_else(|| if *key == "date" { today_cn.to_owned() } else { String::new() });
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
            BASE_SPEC_FILE,
            TITLE_BLOCK_KEYS.len(),
            slot_idx
        ));
    }
    base["entities"] = Value::Array(Vec::new());
    Ok((base, kept))
}

pub(crate) fn build_parametric_spec(
    id: &str,
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    params: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    match id {
        "tunnel_arch_support" => build_arch_support(tpl_dir, fields, params, today_cn),
        "tunnel_blast_design" => build_blast_design(tpl_dir, fields, params, today_cn),
        "tunnel_steel_arch_pipe_shed" => crate::server::cad_templates_wave1::build_steel_arch_pipe_shed(tpl_dir, fields, params, today_cn),
        "vertical_shaft_blast" => crate::server::cad_templates_wave1::build_vertical_shaft_blast(tpl_dir, fields, params, today_cn),
        "cavern_bench_blast" => crate::server::cad_templates_wave1::build_cavern_bench_blast(tpl_dir, fields, params, today_cn),
        "tunnel_concrete_lining_stage" => crate::server::cad_templates_wave1::build_concrete_lining_stage(tpl_dir, fields, params, today_cn),
        "tunnel_plug_blocks" => crate::server::cad_templates_wave1::build_plug_blocks(tpl_dir, fields, params, today_cn),
        "grouting_pid_diagram" => crate::server::cad_templates_wave1::build_grouting_pid(tpl_dir, fields, today_cn),
        "process_flowchart" => crate::server::cad_templates_wave1::build_process_flowchart(tpl_dir, fields, params, today_cn),
        "tunnel_circular_lining" => crate::server::cad_templates_wave2::build_circular_lining(tpl_dir, fields, params, today_cn),
        "vertical_shaft_support" => crate::server::cad_templates_wave2::build_vertical_shaft_support(tpl_dir, fields, params, today_cn),
        "grouting_ring_layout" => crate::server::cad_templates_wave2::build_grouting_ring(tpl_dir, fields, params, today_cn),
        "cavern_monitoring_layout" => crate::server::cad_templates_wave2::build_monitoring_layout(tpl_dir, fields, params, today_cn),
        "tunnel_mep_utilities" => crate::server::cad_templates_wave2::build_mep_utilities(tpl_dir, fields, params, today_cn),
        _ => Err(format!("template '{id}' has no parametric builder")),
    }
}

fn build_arch_support(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let span_mm = check_range("净跨 span_mm", p.span_mm.unwrap_or(6000.0), 4000.0, 9500.0)?;
    let wall_h_mm = check_range("直墙高 wall_h_mm", p.wall_h_mm.unwrap_or(3000.0), 1500.0, 5500.0)?;
    let shot_mm = check_range("喷砼厚 shotcrete_mm", p.shotcrete_mm.unwrap_or(150.0), 50.0, 400.0)?;
    let bolt_count = p.bolt_count.unwrap_or(7);
    if !(3..=21).contains(&bolt_count) {
        return Err(format!("锚杆根数 bolt_count 须在 3 ~ 21 范围内（收到 {bolt_count}）"));
    }
    let bolt_len_m = check_range("锚杆长度 bolt_len_m", p.bolt_len_m.unwrap_or(3.0), 1.5, 6.0)?;
    let bolt_spacing_m = check_range("锚杆排距 bolt_spacing_m", p.bolt_spacing_m.unwrap_or(1.5), 0.5, 3.0)?;
    let bolt_dia_mm = p.bolt_dia_mm.unwrap_or(25);
    if !(18..=36).contains(&bolt_dia_mm) {
        return Err(format!("锚杆直径 bolt_dia_mm 须在 18 ~ 36 范围内（收到 {bolt_dia_mm}）"));
    }
    let r_in = span_mm * 0.5;
    let r_out = r_in + shot_mm;
    let h_total = wall_h_mm + r_in;
    if h_total + shot_mm > 9000.0 {
        return Err("断面总高超过 A3 1:75 图幅净高上限(9000mm)，请减小跨度或直墙高".to_owned());
    }
    let rock_class = p
        .rock_class
        .as_deref()
        .map(|s| sanitize_short(s, 12))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Ⅲ类".to_owned());

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "地下洞室开挖支护专项".to_owned()),
        ("contract", "14JU-TPL-03".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "施工支洞标准断面".to_owned()),
        ("title2", "开挖支护设计图".to_owned()),
        ("scaleLabel", "1:75".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "SZ-01".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_a3_spec(tpl_dir, &defaults, fields, today_cn)?;

    let subtitle = format!(
        "{rock_class}围岩 · 净空 {:.1}×{:.1}m · C25喷砼 {:.0}mm · {bolt_count}Φ{bolt_dia_mm} L={bolt_len_m:.1}m@{bolt_spacing_m:.1}m · 1:75 · 单位:mm",
        span_mm / 1000.0,
        h_total / 1000.0,
        shot_mm
    );
    push_title_header(&mut ents, "施工支洞标准断面开挖支护设计图", &subtitle, Some(3));

    // Geometry placement (top stays below scale bar @ 19000)
    let cx = 10400.0;
    let by = (11800.0 - h_total * 0.5).clamp(7600.0, 9100.0);
    let sy = by + wall_h_mm;
    let net_pts = arch_poly(cx, by, sy, r_in, 120);
    let exc_pts = arch_poly(cx, by, sy, r_out, 120);
    // Open U-shaped rings strictly ABOVE floor `y = by` (ZERO bottom-slab shotcrete!)
    let shot_ring = crate::server::cad_templates_symbols::arch_open_ring_poly(cx, by, sy, r_in, r_out, 120);
    let rock_ring = crate::server::cad_templates_symbols::arch_open_ring_poly(cx, by, sy, r_out, r_out + 850.0, 120);
    let exc_open = crate::server::cad_templates_symbols::arch_open_path(cx, by, sy, r_out, 120);

    // Exact analytical engineering quantities cross-checked vs polygon area (<0.5% error!)
    let net_m2 = (wall_h_mm * span_mm + 0.5 * PI * r_in * r_in) / 1e6;
    let shot_m3_analytic = (2.0 * wall_h_mm * shot_mm + 0.5 * PI * (r_out * r_out - r_in * r_in)) / 1e6;
    let shot_m3_poly = polygon_area_mm2(&shot_ring) / 1e6;
    let shot_err_pct = if shot_m3_analytic > 1e-6 {
        ((shot_m3_poly - shot_m3_analytic).abs() / shot_m3_analytic) * 100.0
    } else {
        0.0
    };
    let shot_m3 = shot_m3_analytic;
    let exc_m2 = net_m2 + shot_m3;
    let inner_perim_m = (wall_h_mm * 2.0 + PI * r_in) / 1000.0;
    // Mesh Φ6.5@200×200 (10m bar per m² × 0.2605 kg/m)
    let mesh_unit_kg_m2 = 10.0 * (PI * 6.5_f64.powi(2) / 4.0 * 7.85 / 1000.0);
    let mesh_kg = inner_perim_m * mesh_unit_kg_m2;
    let bolts_per_m = (bolt_count as f64) / bolt_spacing_m;
    let bolt_m_per_m = bolts_per_m * bolt_len_m;

    // Rock band + arch/wall-only shotcrete ring (floor stays un-shotcreted rock/roadway!)
    ents.push(hatch_ansi31(&rock_ring, None, 12.0, -45.0, "围岩", 8));
    ents.push(poly(&rock_ring, true, "围岩", Some(8), Some("DASHED_14JU")));
    ents.push(hatch_ansi31(&shot_ring, None, 4.5, 45.0, "喷射混凝土", 3));
    ents.push(poly(&exc_open, false, "喷射混凝土", Some(3), None));
    ents.push(poly(&net_pts, true, "结构线-已开挖", Some(7), None));
    // Floor rock line & bilateral side drainage ditches (matching Bureau 14 S44-01-84)
    ents.push(line(cx - r_out - 850.0, by, cx + r_out + 850.0, by, "围岩", Some(8), None));
    for sgn in [-1.0_f64, 1.0_f64] {
        let gx = if sgn < 0.0 { cx - r_in + 180.0 } else { cx + r_in - 540.0 };
        ents.push(rect(gx, by - 260.0, 360.0, 260.0, "结构线-已开挖", Some(4), None));
    }
    ents.push(text(cx, by + 230.0, "底板不喷砼（示意排水沟 360×260）", 1.55, "MC", "文字说明", 8));
    let _ = exc_pts;

    // Centerlines
    ents.push(line(cx, by - shot_mm - 1050.0, cx, sy + r_out + 1850.0, "中心线", Some(6), Some("CENTER_14JU")));
    ents.push(line(cx - r_out - 1300.0, sy, cx + r_out + 1300.0, sy, "中心线", Some(6), Some("CENTER_14JU")));

    // Radial rockbolts across 140° arch umbrella (matching Bureau 14 support drawing 127°~150°)
    let start_deg = 20.0_f64;
    let end_deg = 160.0_f64;
    let bolt_len_mm = bolt_len_m * 1000.0;
    let step_deg = if bolt_count > 1 { (end_deg - start_deg) / ((bolt_count - 1) as f64) } else { 0.0 };
    let mut sample_bolt_mid = [cx, sy + r_out + bolt_len_mm * 0.5];
    for i in 0..bolt_count {
        let deg = if bolt_count == 1 { 90.0 } else { start_deg + (i as f64) * step_deg };
        let rad = deg * PI / 180.0;
        let (ux, uy) = (rad.cos(), rad.sin());
        let (px, py) = (-uy, ux);
        let x1 = cx + r_out * ux;
        let y1 = sy + r_out * uy;
        let x2 = cx + (r_out + bolt_len_mm) * ux;
        let y2 = sy + (r_out + bolt_len_mm) * uy;
        ents.push(line(x1, y1, x2, y2, "锚杆支护", Some(1), None));
        ents.push(line(x1 - px * 165.0, y1 - py * 165.0, x1 + px * 165.0, y1 + py * 165.0, "锚杆支护", Some(1), None));
        ents.push(circle(x2, y2, 115.0, "锚杆支护", Some(1)));
        if i == bolt_count - 2 || (bolt_count == 3 && i == 2) {
            sample_bolt_mid = [cx + (r_out + bolt_len_mm * 0.62) * ux, sy + (r_out + bolt_len_mm * 0.62) * uy];
        }
    }
    // Weep drainage holes (Φ50, L=3m) matching real wz_frames/frame_02
    for deg in [35.0_f64, 145.0_f64] {
        let rad = (deg - 10.0) * PI / 180.0;
        let (ux, uy) = (rad.cos(), rad.sin());
        ents.push(line(
            cx + r_in * ux,
            sy + r_in * uy,
            cx + (r_out + 1600.0) * ux,
            sy + (r_out + 1600.0) * uy,
            "结构线-未开挖",
            Some(4),
            Some("DASHED_14JU"),
        ));
    }

    // Total umbrella angular coverage arc (matching Bureau 14 S44-01-84 `127°11'18"`)
    let arc_r = r_out + 950.0;
    ents.push(arc(cx, sy, arc_r, start_deg, end_deg, "标注", 5));
    ents.push(text(
        cx,
        sy + arc_r + 340.0,
        &format!("总角 {:.0}° ({bolt_count}根 梅花形)", end_deg - start_deg),
        1.75,
        "MC",
        "标注",
        5,
    ));

    // Real Bureau 14 chained exterior dimensions strictly referenced to floor line `by`!
    ents.push(dim_x(cx - r_out, by, cx - r_in, by, -850.0));
    ents.push(dim_x(cx - r_in, by, cx + r_in, by, -850.0));
    ents.push(dim_x(cx + r_in, by, cx + r_out, by, -850.0));
    ents.push(dim_x(cx - r_out, by, cx + r_out, by, -1600.0));
    ents.push(dim_y(cx + r_in, by, cx + r_in, sy, 1250.0));
    ents.push(dim_y(cx + r_in, sy, cx + r_in, sy + r_in, 1250.0));
    ents.push(dim_y(cx + r_out, by, cx + r_out, sy + r_out, 2150.0));

    // Interior radius callout
    let rx = cx + r_in * (PI / 4.0).cos();
    let ry = sy + r_in * (PI / 4.0).sin();
    ents.push(line(cx, sy, rx, ry, "标注", Some(5), None));
    ents.push(text(cx + r_in * 0.44, sy + r_in * 0.34, &format!("R={:.0}", r_in), 2.1, "MC", "标注", 5));

    // Elevation marks (left side)
    let ex = (cx - r_out - 1550.0).max(3750.0);
    push_elev_mark(&mut ents, ex, by, "底板 +0.000");
    push_elev_mark(&mut ents, ex, sy, &format!("起拱 +{:.2}", wall_h_mm / 1000.0));
    push_elev_mark(&mut ents, ex, sy + r_in, &format!("拱顶 +{:.2}", h_total / 1000.0));

    // Non-overlapping horizontal shelf leaders (left & right clear corridors, clamped inside A3 frame!)
    let left_elbow_x = (cx - r_out - 1550.0).max(5200.0);
    let left_shelf_x = (cx - r_out - 5050.0).max(2250.0);
    push_shelf_leader(
        &mut ents,
        sample_bolt_mid,
        [left_elbow_x, sy + r_out + 2150.0],
        left_shelf_x,
        &format!("系统砂浆锚杆 {bolt_count}Φ{bolt_dia_mm}"),
        Some(&format!("L={bolt_len_m:.1}m @{bolt_spacing_m:.1}m")),
    );
    push_shelf_leader(
        &mut ents,
        [cx - r_out, by + wall_h_mm * 0.65],
        [(cx - r_out - 1100.0).max(5000.0), by + wall_h_mm * 0.85],
        (cx - r_out - 4600.0).max(2250.0),
        &format!("C25 喷砼 {:.0}mm", shot_mm),
        Some(&format!("{:.2} m³/m", shot_m3)),
    );
    let right_elbow_x = (cx + r_out + 2650.0).min(17600.0);
    let right_shelf_x = (cx + r_out + 5550.0).min(19450.0);
    let weep_rad = 25.0_f64 * PI / 180.0;
    push_shelf_leader(
        &mut ents,
        [cx + (r_out + 950.0) * weep_rad.cos(), sy + (r_out + 950.0) * weep_rad.sin()],
        [right_elbow_x, sy + r_out + 2250.0],
        right_shelf_x,
        "随机排水孔 Φ50",
        Some("L=3.0m 引至水沟"),
    );

    push_section_caption(&mut ents, cx, by - shot_mm - 2650.0, "开挖支护标准断面 (1:75)", Some("挂钢筋网 Φ6.5@200×200mm"), 2800.0);

    // Bottom-left zoomed detail: 锚杆端头构造大样 (1:15) matching wz_frames/frame_02
    let dx = 7100.0;
    let dy = 2900.0;
    let sw = (shot_mm * 4.5).clamp(420.0, 1250.0);
    let sh = 1750.0;
    ents.push(rect(dx - sw, dy - sh * 0.5, sw, sh, "喷射混凝土", Some(3), None));
    ents.push(hatch_ansi31(
        &[[dx - sw, dy - sh * 0.5], [dx, dy - sh * 0.5], [dx, dy + sh * 0.5], [dx - sw, dy + sh * 0.5]],
        None,
        5.5,
        45.0,
        "喷射混凝土",
        3,
    ));
    ents.push(line(dx - sw - 850.0, dy - sh * 0.5 - 120.0, dx - sw - 850.0, dy + sh * 0.5 + 120.0, "围岩", Some(8), Some("DASHED_14JU")));
    ents.push(rect(dx - sw - 1150.0, dy - 85.0, sw + 1850.0, 170.0, "锚杆支护", Some(1), None));
    ents.push(rect(dx, dy - 460.0, 85.0, 920.0, "锚杆支护", Some(1), None));
    ents.push(rect(dx + 85.0, dy - 210.0, 180.0, 420.0, "标注", Some(5), None));
    ents.push(text(dx - sw * 0.5, dy - sh * 0.5 - 320.0, &format!("喷砼 {:.0}mm", shot_mm), 1.85, "MC", "喷射混凝土", 3));
    ents.push(text(dx + 380.0, dy + 580.0, "外露 100mm", 1.8, "ML", "标注", 5));
    ents.push(text(dx + 380.0, dy - 560.0, "垫板 200×200×10", 1.8, "ML", "文字说明", 7));
    ents.push(text(dx - sw - 1260.0, dy + 240.0, &format!("Φ{bolt_dia_mm} 杆体"), 1.8, "MR", "锚杆支护", 1));
    push_section_caption(&mut ents, dx - 180.0, 1180.0, "锚杆端头构造大样 (1:15)", Some("示意放大，以标注尺寸为准"), 2550.0);

    // Right column: BOQ table + Legend + Notes
    let rx0 = 19750.0;
    let tbl_w = 10750.0;
    ents.push(text(rx0 + tbl_w * 0.5, 17950.0, "断面支护工程量表（每延米）", 2.8, "MC", "表格", 7));
    ents.push(json!({
        "type": "table",
        "at": [rx0, 17450.0],
        "cells": [
            ["项 目", "设 计 参 数", "每延米量"],
            ["围岩类别", format!("{rock_class}围岩"), "—"],
            ["开挖断面", format!("{:.2}×{:.2}m 圆拱直墙", (span_mm + 2.0 * shot_mm) / 1000.0, (h_total + shot_mm) / 1000.0), format!("{exc_m2:.2} m³/m")],
            ["净空面积", format!("{:.1}×{:.1}m 净空", span_mm / 1000.0, h_total / 1000.0), format!("{net_m2:.2} m²")],
            ["喷射混凝土", format!("C25  厚{:.0}mm", shot_mm), format!("{shot_m3:.2} m³/m")],
            ["系统锚杆", format!("{bolt_count}Φ{bolt_dia_mm} L={bolt_len_m:.1}m @{bolt_spacing_m:.1}m"), format!("{bolts_per_m:.2}根/{bolt_m_per_m:.2}m")],
            ["挂钢筋网", "Φ6.5 @200×200mm", format!("{mesh_kg:.2} kg/m")],
            ["随机排水孔", "Φ50 L=3.0m", "按实计"]
        ],
        "row_height": 640,
        "column_widths": [2650, 5050, 3050],
        "layer": "表格",
        "color": 7
    }));

    push_legend(
        &mut ents,
        rx0,
        8250.0,
        tbl_w,
        &[
            ("line", "结构线-已开挖", 7, None, "开挖净断面轮廓"),
            ("band", "喷射混凝土", 3, None, &format!("C25 喷射混凝土 ({:.0}mm)", shot_mm)),
            ("bolt", "锚杆支护", 1, None, &format!("Φ{bolt_dia_mm} 系统砂浆锚杆")),
            ("line", "结构线-未开挖", 4, Some("DASHED_14JU"), "随机排水孔 Φ50"),
            ("band", "围岩", 8, Some("DASHED_14JU"), &format!("{rock_class}围岩示意轮廓")),
        ],
    );

    let notes = vec![
        "1. 图中尺寸单位均以 mm 计，高程以 m 计；".to_owned(),
        format!("2. 全断面喷 C25 砼 {:.0}mm，{bolt_count}Φ{bolt_dia_mm} 锚杆 L={bolt_len_m:.1}m；", shot_mm),
        format!("3. 锚杆纵向排距 {bolt_spacing_m:.1}m，面积/工程量均由 Rust 实算；"),
        "4. 本图为参数化示意模板，须专业工程师签审后执行。".to_owned(),
    ];
    push_notes(&mut ents, rx0, 7420.0, &notes, 2.0, 5.2);

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("net_m2".into(), json!(r2(net_m2)));
    metrics.insert("exc_m2".into(), json!(r2(exc_m2)));
    metrics.insert("shotcrete_m3_per_m".into(), json!(r2(shot_m3)));
    metrics.insert("shotcrete_area_err_pct".into(), json!(r3(shot_err_pct)));
    metrics.insert("bolt_count".into(), json!(bolt_count));
    metrics.insert("bolt_len_m".into(), json!(r2(bolt_len_m)));
    metrics.insert("bolt_spacing_m".into(), json!(r2(bolt_spacing_m)));
    metrics.insert("bolt_m_per_m".into(), json!(r2(bolt_m_per_m)));
    metrics.insert("mesh_kg_per_m".into(), json!(r2(mesh_kg)));
    metrics.insert("shotcrete_mm".into(), json!(r2(shot_mm)));
    Ok((spec, ParamSummary { metrics }))
}

struct BlastRow {
    group: &'static str,
    delay: &'static str,
    hole_dia_mm: u32,
    depth_cm: f64,
    spacing_cm: Option<f64>,
    burden_cm: f64,
    count: u32,
    cart_dia_mm: u32,
    charge_len_cm: f64,
    stem_cm: f64,
    single_kg: f64,
    line_density: Option<f64>,
}

fn build_blast_design(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let (preset_adv, preset_perim, preset_rock) = match p.rock_preset.as_deref().unwrap_or("").trim().to_ascii_uppercase().as_str() {
        "II" | "Ⅱ" => (3.5, 600.0, "Ⅱ类"),
        "IV" | "Ⅳ" => (2.0, 450.0, "Ⅳ类"),
        "III" | "Ⅲ" => (3.0, 550.0, "Ⅲ类"),
        _ => (3.0, 550.0, "Ⅲ类"),
    };
    let span_mm = check_range("净跨 span_mm", p.span_mm.unwrap_or(7700.0), 4000.0, 9500.0)?;
    let wall_h_mm = check_range("直墙高 wall_h_mm", p.wall_h_mm.unwrap_or(3000.0), 1500.0, 5500.0)?;
    let advance_m = check_range("预期进尺 advance_m", p.advance_m.unwrap_or(preset_adv), 1.0, 4.5)?;
    let perim_spacing_mm = check_range("周边孔距 perim_spacing_mm", p.perim_spacing_mm.unwrap_or(preset_perim), 350.0, 850.0)?;
    let split_ms11 = p.split_ms11.unwrap_or(false);
    let rock_class = p
        .rock_class
        .as_deref()
        .map(|s| sanitize_short(s, 12))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| preset_rock.to_owned());

    let r = span_mm * 0.5;
    let h_total = wall_h_mm + r;
    if h_total > 8500.0 {
        return Err("爆破断面总高超过 A3 1:75 图幅上限(8500mm)，请减小跨度或直墙高".to_owned());
    }

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "隧洞钻爆开挖施工".to_owned()),
        ("contract", "14JU-TPL-07".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "施工支洞典型断面".to_owned()),
        ("title2", "开挖爆破设计示意图".to_owned()),
        ("scaleLabel", "1:75".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "BP-01".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_a3_spec(tpl_dir, &defaults, fields, today_cn)?;

    let subtitle = format!(
        "{rock_class}围岩 · {:.1}×{:.1}m · 直孔掏槽+光面爆破 · 进尺 {advance_m:.1}m · 1:75 · 示意模板(待签审)",
        span_mm / 1000.0,
        h_total / 1000.0
    );
    push_title_header(&mut ents, "施工支洞典型断面开挖爆破设计示意图", &subtitle, None);

    // 1) Cross-section placement (top-left zone matching blast_11_10.jpg!)
    let cx = 8550.0;
    let by = (13200.0 - h_total * 0.5).clamp(9100.0, 10800.0);
    let sy = by + wall_h_mm;
    let contour = arch_poly(cx, by, sy, r, 120);
    let exc_area_m2 = polygon_area_mm2(&contour) / 1e6;

    ents.push(poly(&contour, true, "结构线-已开挖", Some(7), None));
    ents.push(line(cx, by - 350.0, cx, sy + r + 520.0, "中心线", Some(1), Some("CENTER_14JU")));
    ents.push(line(cx - r - 380.0, sy, cx + r + 380.0, sy, "中心线", Some(6), Some("CENTER_14JU")));

    // 2) Concentric Bureau 14 blast rings (solid filled black dots + ring polylines + Ms labels)
    let hole_r = mm(0.85);
    // Cut zone center (matches real blast_11_10 lower-center diamond)
    let cut_cy = by + wall_h_mm * 0.52;
    let cut_dx = 380.0;
    let cut_dy = 430.0;
    // Hollow relief holes (2) + Ms1 center (1) + Ms3 outer (6)
    ents.push(poly(
        &[[cx, cut_cy + cut_dy * 1.3], [cx + cut_dx * 1.15, cut_cy], [cx, cut_cy - cut_dy * 1.3], [cx - cut_dx * 1.15, cut_cy]],
        true,
        "开挖分区",
        Some(6),
        None,
    ));
    for hy in [cut_cy + cut_dy * 0.65, cut_cy - cut_dy * 0.65] {
        ents.push(circle(cx, hy, hole_r * 1.15, "结构线-已开挖", Some(7)));
    }
    push_solid_dot(&mut ents, cx, cut_cy, hole_r * 1.05, "结构线-已开挖", 7); // Ms1 (1)
    let cut_ms3 = [
        [cx - cut_dx, cut_cy + cut_dy * 0.55],
        [cx + cut_dx, cut_cy + cut_dy * 0.55],
        [cx - cut_dx, cut_cy - cut_dy * 0.55],
        [cx + cut_dx, cut_cy - cut_dy * 0.55],
        [cx, cut_cy + cut_dy * 1.15],
        [cx, cut_cy - cut_dy * 1.15],
    ];
    for pt in cut_ms3 {
        push_solid_dot(&mut ents, pt[0], pt[1], hole_r * 0.95, "结构线-已开挖", 7);
    }

    // Helper rings Ms5, Ms7, Ms9, Ms11 scaled parametrically inside the tunnel contour
    let ring_specs: [(&str, f64, usize); 4] = [
        ("Ms5", 0.34, 7),
        ("Ms7", 0.53, 11),
        ("Ms9", 0.72, 13),
        ("Ms11", 0.87, 15),
    ];
    let mut ring_counts = [0u32; 4];
    let mut ring_radii = [0.0_f64; 4];
    for (ri, (label, scale_f, n_holes)) in ring_specs.iter().enumerate() {
        let rr = (r * scale_f).max(750.0);
        ring_radii[ri] = rr;
        let y_bot = by + 750.0 + ((1.0 - scale_f) * 380.0).min(520.0);
        let y_sp = (by + wall_h_mm * (0.62 + 0.32 * scale_f)).min(sy - 120.0);
        let mut rpath = vec![[cx + rr, y_bot], [cx + rr, y_sp]];
        for k in 1..20 {
            let a = (k as f64) * PI / 20.0;
            rpath.push([cx + rr * a.cos(), y_sp + rr * a.sin()]);
        }
        rpath.push([cx - rr, y_sp]);
        rpath.push([cx - rr, y_bot]);
        ents.push(poly(&rpath, false, "结构线-已开挖", Some(8), None));
        let pts = sample_arc_length(&rpath, *n_holes);
        ring_counts[ri] = pts.len() as u32;
        for pt in &pts {
            push_solid_dot(&mut ents, pt[0], pt[1], hole_r * 0.9, "结构线-已开挖", 7);
        }
        let lx = cx + rr * 0.56;
        let ly = y_sp + rr * 0.72 + (if ri == 3 { -180.0 } else { 80.0 });
        let ring_lbl = if ri == 3 && split_ms11 { "Ms11a/b" } else { *label };
        ents.push(text(lx + (if ri == 3 { 85.0 } else { 240.0 }), ly, ring_lbl, 1.65, "ML", "标注", 7));
    }

    // Perimeter smooth-blast ring (Ms13) — hole count computed from arc length & perim_spacing_mm!
    let p_off = 90.0;
    let pr = r - p_off;
    let mut perim_path = vec![[cx + pr, by + 350.0], [cx + pr, sy]];
    for k in 1..32 {
        let a = (k as f64) * PI / 32.0;
        perim_path.push([cx + pr * a.cos(), sy + pr * a.sin()]);
    }
    perim_path.push([cx - pr, sy]);
    perim_path.push([cx - pr, by + 350.0]);
    let perim_len = polyline_len_mm(&perim_path);
    let n_perim = ((perim_len / perim_spacing_mm).round() as u32).clamp(15, 45);
    let perim_pts = sample_arc_length(&perim_path, n_perim as usize);
    let actual_perim_sp_cm = (perim_len / ((n_perim.saturating_sub(1)).max(1) as f64)) / 10.0;
    for pt in &perim_pts {
        push_solid_dot(&mut ents, pt[0], pt[1], hole_r * 0.92, "结构线-已开挖", 7);
    }
    ents.push(text(cx + r * 0.62, sy + r * 0.88 + 260.0, "Ms13", 1.75, "ML", "标注", 7));

    // Bottom row (Ms15)
    let bot_span = span_mm - 260.0;
    let n_bot = ((bot_span / 720.0).round() as u32 + 1).clamp(7, 15);
    let bot_sp_cm = (bot_span / ((n_bot.saturating_sub(1)).max(1) as f64)) / 10.0;
    let mut bot_xs = Vec::with_capacity(n_bot as usize);
    for i in 0..n_bot {
        let bx = cx - bot_span * 0.5 + bot_span * (i as f64) / ((n_bot - 1) as f64);
        bot_xs.push(bx);
        push_solid_dot(&mut ents, bx, by + 110.0, hole_r * 0.92, "结构线-已开挖", 7);
    }
    ents.push(line(cx - bot_span * 0.5, by + 110.0, cx + bot_span * 0.5, by + 110.0, "结构线-已开挖", Some(8), None));
    ents.push(text(cx + bot_span * 0.34, by - 580.0, "Ms15", 1.75, "MC", "标注", 7));

    // Real Bureau 14 native DXF DIMENSION entities (1:1 mm true scale, dim_overridden == 0)
    ents.push(dim_x(cx - r, by, cx + r, by, -1240.0));
    ents.push(dim_y(cx - r, by, cx - r, sy, -960.0));
    ents.push(dim_y(cx - r, sy, cx - r, sy + r, -960.0));
    ents.push(dim_y(cx - r, by, cx - r, sy + r, -1880.0));
    // Bottom-row Ms15 native hole spacing
    if bot_xs.len() >= 2 {
        ents.push(dim_x(bot_xs[0], by + 110.0, bot_xs[1], by + 110.0, -520.0));
    }
    // Arch contour native radius dimension (angled upper-left, clear of Ms labels & aligned perim dim)
    let rad_ang = 155.0_f64.to_radians();
    ents.push(crate::server::cad_templates_symbols::dim_radius(
        [cx, sy],
        [cx + r * rad_ang.cos(), sy + r * rad_ang.sin()],
        760.0,
    ));
    // Left-side straight-wall ring-burden native linear chain (Ms5..Ms11..Ms13)
    let wall_dim_y = (by + wall_h_mm * 0.60).min(sy - 320.0);
    let mut chain_r = Vec::with_capacity(5);
    for rr in ring_radii {
        if chain_r.last().is_none_or(|prev| rr > *prev + 260.0) {
            chain_r.push(rr);
        }
    }
    if chain_r.last().is_none_or(|prev| pr > *prev + 220.0) {
        chain_r.push(pr);
    }
    for pair in chain_r.windows(2) {
        ents.push(dim_x(cx - pair[1], wall_dim_y, cx - pair[0], wall_dim_y, -260.0));
    }
    if perim_pts.len() >= 4 {
        let idx = (perim_pts.len() * 2) / 3;
        ents.push(dim_aligned(perim_pts[idx], perim_pts[idx + 1], -680.0));
    }
    push_section_caption(&mut ents, cx, by - 2080.0, "典型断面开挖钻爆图 (1:75)", None, 2900.0);

    // 3) Bottom-left mandatory `掏槽孔大样图 1:20` (matching blast_11_10.jpg & support_11_3.jpg 1:1!)
    let gx = 6950.0;
    let gy = 3950.0;
    let gx_off = 960.0;
    let gy_off = 820.0;
    // Diamond guide outline
    ents.push(poly(
        &[[gx, gy + gy_off * 1.45], [gx + gx_off, gy + gy_off * 0.72], [gx + gx_off, gy - gy_off * 0.72], [gx, gy - gy_off * 1.45], [gx - gx_off, gy - gy_off * 0.72], [gx - gx_off, gy + gy_off * 0.72]],
        true,
        "标注",
        Some(8),
        None,
    ));
    ents.push(line(gx, gy - gy_off * 1.75, gx, gy + gy_off * 1.75, "中心线", Some(8), Some("CENTER_14JU")));
    // Hollow relief holes (空孔)
    for ry in [gy + gy_off * 0.65, gy - gy_off * 0.65] {
        ents.push(circle(gx, ry, 165.0, "结构线-已开挖", Some(7)));
    }
    // Charged Ms1 (center) + Ms3 (6 outer)
    push_solid_dot(&mut ents, gx, gy, 150.0, "结构线-已开挖", 7);
    for pt in [
        [gx, gy + gy_off * 1.45],
        [gx, gy - gy_off * 1.45],
        [gx - gx_off, gy + gy_off * 0.72],
        [gx + gx_off, gy + gy_off * 0.72],
        [gx - gx_off, gy - gy_off * 0.72],
        [gx + gx_off, gy - gy_off * 0.72],
    ] {
        push_solid_dot(&mut ents, pt[0], pt[1], 145.0, "结构线-已开挖", 7);
    }
    // Clean callouts & real-world mm dimension labels (explicitly marked 1:20 detail!)
    ents.push(poly(&[[gx, gy + gy_off * 0.65 + 165.0], [gx + 1350.0, gy + gy_off * 1.45 + 120.0], [gx + 2150.0, gy + gy_off * 1.45 + 120.0]], false, "引线", Some(7), None));
    ents.push(text(gx + 1500.0, gy + gy_off * 1.45 + 310.0, "空孔 (Φ50)", 1.75, "ML", "文字说明", 7));
    ents.push(poly(&[[gx + 150.0, gy], [gx + 1350.0, gy - 260.0], [gx + 2150.0, gy - 260.0]], false, "引线", Some(7), None));
    ents.push(text(gx + 1500.0, gy - 70.0, "Ms1 (1孔)", 1.75, "ML", "文字说明", 7));
    ents.push(poly(&[[gx + gx_off, gy - gy_off * 0.72], [gx + 1350.0, gy - gy_off * 1.38], [gx + 2150.0, gy - gy_off * 1.38]], false, "引线", Some(7), None));
    ents.push(text(gx + 1500.0, gy - gy_off * 1.18, "Ms3 (6孔)", 1.75, "ML", "文字说明", 7));
    // Vertical reference ticks on left (true spacing annotations: 250 / 500 / 250)
    let lx_tick = gx - gx_off - 700.0;
    let ys = [gy + gy_off * 1.45, gy + gy_off * 0.72, gy - gy_off * 0.72, gy - gy_off * 1.45];
    ents.push(line(lx_tick, ys[3], lx_tick, ys[0], "标注", Some(5), None));
    for yy in ys {
        ents.push(line(lx_tick - 140.0, yy, gx - gx_off - 220.0, yy, "标注", Some(5), None));
    }
    ents.push(text(lx_tick - 180.0, (ys[0] + ys[1]) * 0.5, "250", 1.65, "MR", "标注", 5));
    ents.push(text(lx_tick - 180.0, (ys[1] + ys[2]) * 0.5, "500", 1.65, "MR", "标注", 5));
    ents.push(text(lx_tick - 180.0, (ys[2] + ys[3]) * 0.5, "250", 1.65, "MR", "标注", 5));
    let hy_dim = gy - gy_off * 1.92;
    ents.push(line(gx - gx_off, gy - gy_off * 0.85, gx - gx_off, hy_dim - 140.0, "标注", Some(5), None));
    ents.push(line(gx, gy - gy_off * 1.58, gx, hy_dim - 140.0, "标注", Some(5), None));
    ents.push(line(gx - gx_off, hy_dim, gx, hy_dim, "标注", Some(5), None));
    ents.push(text(gx - gx_off * 0.5, hy_dim - 230.0, "水平间距 150", 1.65, "MC", "标注", 5));
    push_section_caption(&mut ents, gx, 6350.0, "掏槽孔大样图（放大示意）", Some("非按比例，孔距以标注数值(mm)为准"), 2100.0);

    // 4) Physics & exact 2-tier 13-col `爆破设计参数表` (matching blast_11_10.jpg!)
    let main_depth_cm = (advance_m * 100.0 / 0.86 / 10.0).round() * 10.0; // e.g. 3.0m -> 350cm
    let cut_depth_cm = main_depth_cm + 20.0; // 370cm
    let stem_cm = 80.0;
    let main_chg_cm = (main_depth_cm - stem_cm).max(40.0);
    let cut_chg_cm = (cut_depth_cm - stem_cm).max(40.0);
    // Exact Bureau 14 Φ32 cartridge charge density: continuous 0.91 kg/m, decoupled smooth-blast 0.25 kg/m
    let cut_single = r3((cut_chg_cm / 100.0) * 0.91);
    let main_single = r3((main_chg_cm / 100.0) * 0.91);
    let perim_single = r3((main_chg_cm / 100.0) * 0.25);

    let mut rows = vec![
        BlastRow { group: "掏槽孔", delay: "Ms1", hole_dia_mm: 50, depth_cm: cut_depth_cm, spacing_cm: None, burden_cm: 15.0, count: 1, cart_dia_mm: 32, charge_len_cm: cut_chg_cm, stem_cm, single_kg: cut_single, line_density: None },
        BlastRow { group: "掏槽孔", delay: "Ms3", hole_dia_mm: 50, depth_cm: cut_depth_cm, spacing_cm: None, burden_cm: 15.0, count: 6, cart_dia_mm: 32, charge_len_cm: cut_chg_cm, stem_cm, single_kg: cut_single, line_density: None },
        BlastRow { group: "主爆孔", delay: "Ms5", hole_dia_mm: 50, depth_cm: main_depth_cm, spacing_cm: Some(75.0), burden_cm: 65.0, count: ring_counts[0], cart_dia_mm: 32, charge_len_cm: main_chg_cm, stem_cm, single_kg: main_single, line_density: None },
        BlastRow { group: "主爆孔", delay: "Ms7", hole_dia_mm: 50, depth_cm: main_depth_cm, spacing_cm: Some(78.0), burden_cm: 85.0, count: ring_counts[1], cart_dia_mm: 32, charge_len_cm: main_chg_cm, stem_cm, single_kg: main_single, line_density: None },
        BlastRow { group: "主爆孔", delay: "Ms9", hole_dia_mm: 50, depth_cm: main_depth_cm, spacing_cm: Some(82.0), burden_cm: 85.0, count: ring_counts[2], cart_dia_mm: 32, charge_len_cm: main_chg_cm, stem_cm, single_kg: main_single, line_density: None },
    ];
    if split_ms11 {
        let half_a = ring_counts[3].div_ceil(2);
        let half_b = ring_counts[3].saturating_sub(half_a);
        rows.push(BlastRow { group: "主爆孔", delay: "Ms11a", hole_dia_mm: 50, depth_cm: main_depth_cm, spacing_cm: Some(80.0), burden_cm: 78.0, count: half_a, cart_dia_mm: 32, charge_len_cm: main_chg_cm, stem_cm, single_kg: main_single, line_density: None });
        rows.push(BlastRow { group: "主爆孔", delay: "Ms11b", hole_dia_mm: 50, depth_cm: main_depth_cm, spacing_cm: Some(80.0), burden_cm: 78.0, count: half_b, cart_dia_mm: 32, charge_len_cm: main_chg_cm, stem_cm, single_kg: main_single, line_density: None });
    } else {
        rows.push(BlastRow { group: "主爆孔", delay: "Ms11", hole_dia_mm: 50, depth_cm: main_depth_cm, spacing_cm: Some(80.0), burden_cm: 78.0, count: ring_counts[3], cart_dia_mm: 32, charge_len_cm: main_chg_cm, stem_cm, single_kg: main_single, line_density: None });
    }
    rows.push(BlastRow { group: "周边孔", delay: "Ms13", hole_dia_mm: 50, depth_cm: main_depth_cm, spacing_cm: Some(actual_perim_sp_cm.round()), burden_cm: 80.0, count: n_perim, cart_dia_mm: 32, charge_len_cm: main_chg_cm, stem_cm, single_kg: perim_single, line_density: Some(0.25) });
    rows.push(BlastRow { group: "底 孔", delay: "Ms15", hole_dia_mm: 50, depth_cm: cut_depth_cm, spacing_cm: Some(bot_sp_cm.round()), burden_cm: 70.0, count: n_bot, cart_dia_mm: 32, charge_len_cm: cut_chg_cm, stem_cm, single_kg: cut_single, line_density: None });

    let total_holes: u32 = rows.iter().map(|row| row.count).sum();
    let mut total_charge_kg = 0.0_f64;
    let mut max_delay_label = "";
    let mut max_delay_kg = 0.0_f64;
    for row in &rows {
        let dq = r3((row.count as f64) * row.single_kg);
        total_charge_kg += dq;
        if dq > max_delay_kg {
            max_delay_kg = dq;
            max_delay_label = row.delay;
        }
    }
    let blast_vol_m3 = exc_area_m2 * advance_m;
    let powder_factor = if blast_vol_m3 > 1e-6 { total_charge_kg / blast_vol_m3 } else { 0.0 };
    let blast_eff_pct = ((advance_m * 100.0 / main_depth_cm) * 100.0).clamp(0.0, 100.0);

    // Draw custom vector 2-tier grouped `爆破设计参数表` (13 cols, merged headers & groups!)
    let tx0 = 14850.0;
    let col_w: [f64; 13] = [1320.0, 960.0, 940.0, 940.0, 960.0, 1280.0, 900.0, 920.0, 1300.0, 1260.0, 1300.0, 1520.0, 1480.0];
    let total_w: f64 = col_w.iter().sum(); // 15080
    let mut col_x = [0.0_f64; 14];
    col_x[0] = tx0;
    for i in 0..13 {
        col_x[i + 1] = col_x[i] + col_w[i];
    }
    let ty_top = 17150.0;
    let h_grp = 620.0;
    let h_sub = 960.0;
    let h_row = 620.0;
    let n_data = rows.len() + 1; // + total row
    let ty_bot = ty_top - h_grp - h_sub - (n_data as f64) * h_row;

    push_section_caption(&mut ents, tx0 + total_w * 0.5, 18050.0, "爆破设计参数表", None, 2900.0);
    ents.push(rect(tx0, ty_bot, total_w, ty_top - ty_bot, "表格", Some(7), None));

    // Vertical grid lines (cols 2..7 start below row 1? Only group spans cover row 1!)
    for i in 1..13 {
        let y_start = if i == 2 || i == 7 || i == 1 { ty_top } else { ty_top - h_grp };
        ents.push(line(col_x[i], y_start, col_x[i], ty_bot, "表格", Some(7), None));
    }
    // Horizontal header lines
    ents.push(line(col_x[2], ty_top - h_grp, col_x[13], ty_top - h_grp, "表格", Some(7), None));
    ents.push(line(tx0, ty_top - h_grp - h_sub, col_x[13], ty_top - h_grp - h_sub, "表格", Some(7), None));

    // Header labels
    ents.push(text((col_x[0] + col_x[1]) * 0.5, ty_top - (h_grp + h_sub) * 0.5, "炮孔名称", 1.75, "MC", "表格", 7));
    ents.push(text((col_x[1] + col_x[2]) * 0.5, ty_top - (h_grp + h_sub) * 0.5, "雷管段别", 1.55, "MC", "表格", 7));
    ents.push(text((col_x[2] + col_x[7]) * 0.5, ty_top - h_grp * 0.5, "钻 孔 参 数", 1.85, "MC", "表格", 7));
    ents.push(text((col_x[7] + col_x[13]) * 0.5, ty_top - h_grp * 0.5, "装 药 参 数", 1.85, "MC", "表格", 7));
    let sub_headers = [
        ("孔径", "(mm)"), ("孔深", "(cm)"), ("孔距", "(cm)"), ("抵抗线", "(cm)"), ("孔数", "(个)"),
        ("药径", "(mm)"), ("装药长", "(cm)"), ("堵塞长", "(cm)"), ("单孔药量", "(kg)"), ("线装药", "(kg/m)"), ("段药量", "(kg)"),
    ];
    for (k, (l1, l2)) in sub_headers.iter().enumerate() {
        let cx_cell = (col_x[k + 2] + col_x[k + 3]) * 0.5;
        let cy_cell = ty_top - h_grp - h_sub * 0.5;
        ents.push(text(cx_cell, cy_cell + 165.0, l1, 1.48, "MC", "表格", 7));
        ents.push(text(cx_cell, cy_cell - 165.0, l2, 1.32, "MC", "表格", 8));
    }

    // Data rows with merged group name dividers
    for (ri, row) in rows.iter().enumerate() {
        let y_hi = ty_top - h_grp - h_sub - (ri as f64) * h_row;
        let y_lo = y_hi - h_row;
        let yc = (y_hi + y_lo) * 0.5;
        let same_next = ri + 1 < rows.len() && rows[ri + 1].group == row.group;
        let line_x0 = if same_next { col_x[1] } else { col_x[0] };
        ents.push(line(line_x0, y_lo, col_x[13], y_lo, "表格", Some(7), None));
        let dq = r3((row.count as f64) * row.single_kg);
        let vals = [
            row.delay.to_owned(),
            row.hole_dia_mm.to_string(),
            format!("{:.0}", row.depth_cm),
            row.spacing_cm.map(|v| format!("{v:.0}")).unwrap_or_default(),
            format!("{:.0}", row.burden_cm),
            row.count.to_string(),
            row.cart_dia_mm.to_string(),
            format!("{:.0}", row.charge_len_cm),
            format!("{:.0}", row.stem_cm),
            format!("{:.3}", row.single_kg),
            row.line_density.map(|v| format!("{v:.2}")).unwrap_or_default(),
            format!("{dq:.3}"),
        ];
        for (ci, val) in vals.iter().enumerate() {
            if !val.is_empty() {
                ents.push(text((col_x[ci + 1] + col_x[ci + 2]) * 0.5, yc, val, 1.45, "MC", "表格", 7));
            }
        }
    }
    // Merged group labels centered vertically (dynamically follows split_ms11!)
    let main_end = if split_ms11 { 7usize } else { 6usize };
    let group_spans: [(&str, usize, usize); 4] = [
        ("掏槽孔", 0, 2),
        ("主爆孔", 2, main_end),
        ("周边孔", main_end, main_end + 1),
        ("底 孔", main_end + 1, main_end + 2),
    ];
    for (name, r0, r1) in group_spans {
        let y_hi = ty_top - h_grp - h_sub - (r0 as f64) * h_row;
        let y_lo = ty_top - h_grp - h_sub - (r1 as f64) * h_row;
        ents.push(text((col_x[0] + col_x[1]) * 0.5, (y_hi + y_lo) * 0.5, name, 1.65, "MC", "表格", 7));
    }
    // Total row
    let tot_y_hi = ty_bot + h_row;
    let tot_yc = ty_bot + h_row * 0.5;
    ents.push(line(tx0, tot_y_hi, col_x[13], tot_y_hi, "表格", Some(7), None));
    ents.push(text((col_x[0] + col_x[1]) * 0.5, tot_yc, "合 计", 1.65, "MC", "表格", 7));
    ents.push(text((col_x[6] + col_x[7]) * 0.5, tot_yc, &total_holes.to_string(), 1.55, "MC", "表格", 7));
    ents.push(text((col_x[12] + col_x[13]) * 0.5, tot_yc, &format!("{total_charge_kg:.3}"), 1.55, "MC", "表格", 7));

    // 5) Right-bottom `爆破设计主要技术参数` (7 columns matching blast_11_10.jpg!)
    let mt_x = 15250.0;
    let mt_y = 7750.0;
    let mt_cw: [f64; 7] = [2250.0, 1850.0, 2100.0, 2150.0, 2400.0, 1650.0, 1850.0];
    let mt_w: f64 = mt_cw.iter().sum(); // 14250
    push_section_caption(&mut ents, mt_x + mt_w * 0.5, mt_y + 820.0, "爆破设计主要技术参数", None, 2900.0);
    ents.push(json!({
        "type": "table",
        "at": [mt_x, mt_y],
        "cells": [
            ["开挖断面(m²)", "钻孔个数(个)", "爆破方量(m³)", "总装药量(kg)", "炸药单耗(kg/m³)", "爆破效率", "预期进尺(m)"],
            [
                format!("{exc_area_m2:.3}"),
                total_holes.to_string(),
                format!("{blast_vol_m3:.2}"),
                format!("{total_charge_kg:.3}"),
                format!("{powder_factor:.3}"),
                format!("{blast_eff_pct:.0}%"),
                format!("{advance_m:.1}")
            ]
        ],
        "row_height": 720,
        "column_widths": mt_cw,
        "layer": "表格",
        "color": 7
    }));

    // 6) Clean concise Bureau 14 `说明：` (between cut detail and title block, zero overlap!)
    let notes = vec![
        "1. 图中尺寸单位均以 mm 计；掏槽及主爆孔连续装药，周边孔间隔装药。".to_owned(),
        format!("2. 本图预期进尺 {advance_m:.1}m，周边孔距约 {:.0}mm，最大单段药量：{max_delay_label} {max_delay_kg:.2}kg。", actual_perim_sp_cm * 10.0),
        "3. 炸药采用乳化炸药(Φ32)，起爆采用非电毫秒或数码电子雷管。".to_owned(),
        "4. 【重要】参数须回链设计图纸并待爆破专业工程师验算签审后执行。".to_owned(),
    ];
    push_notes(&mut ents, 11400.0, 4150.0, &notes, 1.72, 4.9);

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("exc_area_m2".into(), json!(r3(exc_area_m2)));
    metrics.insert("total_holes".into(), json!(total_holes));
    metrics.insert("blast_vol_m3".into(), json!(r2(blast_vol_m3)));
    metrics.insert("total_charge_kg".into(), json!(r3(total_charge_kg)));
    metrics.insert("powder_factor_kg_m3".into(), json!(r3(powder_factor)));
    metrics.insert("advance_m".into(), json!(r2(advance_m)));
    metrics.insert("main_depth_cm".into(), json!(main_depth_cm));
    metrics.insert("max_delay_label".into(), json!(max_delay_label));
    metrics.insert("max_delay_kg".into(), json!(r3(max_delay_kg)));
    metrics.insert("perim_holes".into(), json!(n_perim));
    Ok((spec, ParamSummary { metrics }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_tpl_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cad_param_test_{}_{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ents = vec![
            json!({"type":"polyline","points":[[0,0],[31500,0],[31500,22275],[0,22275]],"closed":true,"layer":"z外框","color":8}),
            json!({"type":"hatch","points":[[0,0],[10,0],[10,10]],"pattern":"SOLID","layer":"LOGO_BLUE","color":152}),
            json!({"type":"hatch","points":[[10,0],[20,0],[20,10]],"pattern":"SOLID","layer":"LOGO_RED","color":242}),
        ];
        for k in TITLE_BLOCK_KEYS {
            ents.push(json!({"type":"text","at":[25000,1000],"value":format!("<<{k}>>"),"height":150,"justify":"MC","layer":"图签填写","color":7}));
        }
        let spec = json!({
            "units":"mm",
            "layers":[],
            "linetypes":[],
            "dimension_styles":[],
            "entities": ents
        });
        std::fs::write(dir.join(BASE_SPEC_FILE), serde_json::to_vec(&spec).unwrap()).unwrap();
        dir
    }

    #[test]
    fn arch_support_recomputes_boq_and_preserves_logos() {
        let dir = test_tpl_dir("arch");
        let mut fields = BTreeMap::new();
        fields.insert("project".into(), "测试电站".into());
        let params = RenderParams {
            bolt_count: Some(9),
            bolt_len_m: Some(3.5),
            shotcrete_mm: Some(200.0),
            ..Default::default()
        };
        let (spec, summary) = build_arch_support(&dir, &fields, &params, "2026年12月24日").unwrap();
        let ents = spec["entities"].as_array().unwrap();
        assert!(ents.iter().any(|e| e["layer"] == "LOGO_BLUE" && e["color"] == 152));
        assert!(ents.iter().any(|e| e["layer"] == "LOGO_RED" && e["color"] == 242));
        assert!(ents.iter().any(|e| e["layer"] == "图签填写" && e["value"] == "测试电站"));
        assert_eq!(summary.metrics["bolt_count"], json!(9));
        assert_eq!(summary.metrics["shotcrete_mm"], json!(200.0));
        // 9 bolts * 3.5m / 1.5m = 21.0 m/m
        assert_eq!(summary.metrics["bolt_m_per_m"], json!(21.0));
        // Exact analytical vs open-ring polygon shotcrete area (zero floor slab!) must agree <0.5%
        assert!(summary.metrics["shotcrete_area_err_pct"].as_f64().unwrap() < 0.5);
        // No main-section shotcrete hatch vertex may drop below floor line (y >= by = 8800 for default 6x3m;
        // exclude bottom-left zoomed anchor-head detail located around dy=2900).
        for e in ents.iter().filter(|e| e["type"] == "hatch" && e["layer"] == "喷射混凝土") {
            let pts = e["points"].as_array().unwrap();
            if pts.iter().any(|pt| pt[1].as_f64().unwrap() < 5000.0) {
                continue;
            }
            for pt in pts {
                assert!(pt[1].as_f64().unwrap() >= 8800.0 - 1e-2, "main shotcrete hatch below floor: {pt}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blast_design_computes_consistent_delay_totals_and_cut_detail() {
        let dir = test_tpl_dir("blast");
        let params = RenderParams {
            advance_m: Some(3.0),
            ..Default::default()
        };
        let (spec, summary) = build_blast_design(&dir, &BTreeMap::new(), &params, "2026年12月24日").unwrap();
        let ents = spec["entities"].as_array().unwrap();
        assert!(ents.iter().any(|e| e["type"] == "text" && e["value"] == "掏槽孔大样图（放大示意）"));
        assert!(ents.iter().any(|e| e["type"] == "text" && e["value"] == "爆破设计参数表"));
        assert!(ents.iter().any(|e| e["type"] == "text" && e["value"] == "爆破设计主要技术参数"));
        let dim_count = ents.iter().filter(|e| e["type"] == "dimension").count();
        assert!(dim_count >= 10, "expected >=10 native dims on tunnel_blast_design, got {dim_count}");
        assert!(ents.iter().any(|e| e["type"] == "dimension" && e["mode"] == "radius"));
        assert!(summary.metrics["total_charge_kg"].as_f64().unwrap() > 100.0);
        let max_unsplit = summary.metrics["max_delay_kg"].as_f64().unwrap();

        let split_p = RenderParams {
            advance_m: Some(3.0),
            split_ms11: Some(true),
            ..Default::default()
        };
        let (spec2, sum2) = build_blast_design(&dir, &BTreeMap::new(), &split_p, "2026年12月24日").unwrap();
        assert!(sum2.metrics["max_delay_kg"].as_f64().unwrap() < max_unsplit);
        let ents2 = spec2["entities"].as_array().unwrap();
        assert!(ents2.iter().any(|e| e["type"] == "text" && e["value"] == "Ms11a/b"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wave1_builders_all_succeed_with_real_metrics() {
        let dir = test_tpl_dir("wave1");
        // Write minimal A2 mock base too
        let mut ents = vec![
            json!({"type":"polyline","points":[[0,0],[59400,0],[59400,42000],[0,42000]],"closed":true,"layer":"z外框","color":8}),
            json!({"type":"hatch","points":[[0,0],[10,0],[10,10]],"pattern":"SOLID","layer":"LOGO_BLUE","color":152}),
            json!({"type":"hatch","points":[[10,0],[20,0],[20,10]],"pattern":"SOLID","layer":"LOGO_RED","color":242}),
        ];
        for k in TITLE_BLOCK_KEYS {
            ents.push(json!({"type":"text","at":[50000,2000],"value":format!("<<{k}>>"),"height":200,"justify":"MC","layer":"图签填写","color":7}));
        }
        std::fs::write(dir.join("a2_blank_1to100.spec.json"), serde_json::to_vec(&json!({"units":"mm","layers":[],"linetypes":[],"dimension_styles":[],"entities":ents})).unwrap()).unwrap();

        // Write minimal gold master & block library fixtures for Wave-1 tests
        let gold_dir = dir.join("gold");
        std::fs::create_dir_all(&gold_dir).unwrap();
        let mut gold_ents = vec![
            json!({"type":"polyline","points":[[0,0],[31500,0],[31500,22275],[0,22275]],"closed":true,"layer":"z外框","color":8}),
            json!({"type":"hatch","points":[[0,0],[10,0],[10,10]],"pattern":"SOLID","layer":"LOGO_BLUE","color":152}),
            json!({"type":"hatch","points":[[10,0],[20,0],[20,10]],"pattern":"SOLID","layer":"LOGO_RED","color":242}),
        ];
        for k in TITLE_BLOCK_KEYS {
            gold_ents.push(json!({"type":"text","at":[25000,1000],"value":format!("<<{k}>>"),"height":150,"justify":"MC","layer":"图签填写","color":7}));
        }
        let gold_spec = serde_json::to_vec(&json!({"units":"mm","layers":[],"entities":gold_ents})).unwrap();
        for fn_name in [
            "gold_lining_jumbo_11_2_9.json",
            "gold_plug_blocks_9_2_3_5.json",
            "gold_grout_pid_15_3.json",
        ] {
            std::fs::write(gold_dir.join(fn_name), &gold_spec).unwrap();
        }
        let mock_blk = |n: &str| json!({"name":n,"width":1000.0,"height":800.0,"entities":[{"type":"line","from":[0,0],"to":[1000,0],"layer":"0","color":1}]});
        std::fs::write(
            gold_dir.join("gold_blocks.json"),
            serde_json::to_vec(&json!({"blocks":[
                mock_blk("s44_lock_foot_detail"),
                mock_blk("s44_conn_plate_detail"),
                mock_blk("s44_tie_bar_detail"),
            ]})).unwrap(),
        ).unwrap();

        for id in [
            "tunnel_steel_arch_pipe_shed",
            "vertical_shaft_blast",
            "cavern_bench_blast",
            "tunnel_concrete_lining_stage",
            "tunnel_plug_blocks",
            "grouting_pid_diagram",
            "process_flowchart",
        ] {
            let (spec, summary) = build_parametric_spec(id, &dir, &BTreeMap::new(), &RenderParams::default(), "2026年12月24日").unwrap();
            assert!(!spec["entities"].as_array().unwrap().is_empty(), "{id} produced empty entities");
            assert!(!summary.metrics.is_empty(), "{id} produced empty metrics");
            if id == "tunnel_steel_arch_pipe_shed" {
                assert_eq!(spec["blocks"].as_array().unwrap().len(), 3);
                assert!(summary.metrics["shotcrete_area_err_pct"].as_f64().unwrap() < 0.5);
            }
            if id == "vertical_shaft_blast" {
                let ents = spec["entities"].as_array().unwrap();
                let dims = ents.iter().filter(|e| e["type"] == "dimension").count();
                assert!(dims >= 12, "expected >=12 native dims on vertical_shaft_blast, got {dims}");
                assert!(ents.iter().any(|e| e["type"] == "dimension" && e["mode"] == "diameter"));
            }
            if id == "cavern_bench_blast" {
                let ents = spec["entities"].as_array().unwrap();
                let dims = ents.iter().filter(|e| e["type"] == "dimension").count();
                assert!(dims >= 8, "expected >=8 native dims on cavern_bench_blast, got {dims}");
            }
        }
        for id in [
            "tunnel_circular_lining",
            "vertical_shaft_support",
            "grouting_ring_layout",
            "cavern_monitoring_layout",
            "tunnel_mep_utilities",
        ] {
            let (spec, summary) = build_parametric_spec(id, &dir, &BTreeMap::new(), &RenderParams::default(), "2026年12月24日").unwrap();
            let ents = spec["entities"].as_array().unwrap();
            assert!(!ents.is_empty(), "{id} empty entities");
            assert!(!summary.metrics.is_empty(), "{id} empty metrics");
            let dims = ents.iter().filter(|e| e["type"] == "dimension").count();
            assert!(dims >= 2, "expected >=2 native dims on {id}, got {dims}");
            if matches!(id, "cavern_monitoring_layout" | "tunnel_mep_utilities") {
                for e in ents.iter().filter(|e| e["type"] == "hatch" && e["layer"] == "喷射混凝土") {
                    for pt in e["points"].as_array().unwrap() {
                        assert!(pt[1].as_f64().unwrap() >= 7300.0 - 1e-2, "{id} floor-slab shotcrete leak: {pt}");
                    }
                }
            }
        }
        let custom_flow = RenderParams {
            flow_preset: Some("excav_3".into()),
            flow_steps: Some("放样|钻孔|爆破|排烟|支护".into()),
            ..Default::default()
        };
        let (fspec, _) = build_parametric_spec("process_flowchart", &dir, &BTreeMap::new(), &custom_flow, "2026年12月24日").unwrap();
        assert!(fspec["entities"].as_array().unwrap().iter().any(|e| e["type"] == "text" && e["value"] == "施工工艺流程图（自定义）"));
        assert!(fspec["entities"].as_array().unwrap().iter().any(|e| e["layer"] == "图签填写" && e["value"] == "施工工艺流程图"));
        assert!(fspec["entities"].as_array().unwrap().iter().any(|e| e["layer"] == "图签填写" && e["value"] == "（自定义）"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
