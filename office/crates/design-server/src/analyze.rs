//! Pure-Rust, cross-platform visual spatial & planar reference analyzer.
//!
//! Decomposes any reference image (portrait, still life, sculpture, landscape) into
//! **pure geometric structures** mapped to a target artboard coordinate system:
//! 1. **Spatial coordinate frame**: foreground subject bounding box, PCA principal
//!    axis & tilt angle, perpendicular cross-axis, and proportion ticks.
//! 2. **Hierarchical tonal planes**: edge-preserving bilateral planarization +
//!    sub-pixel Marching Squares iso-contours (with proper outer/hole nesting) +
//!    Douglas-Peucker geometric simplification.
//! 3. **Art-teaching metadata** per plane: tier (`silhouette` → `core_occlusion` +
//!    `highlight`), measured mean luminance & RGB hex, dominant contour/hatch angle,
//!    edge softness → suggested `feather_px`, and suggested curve smoothing.
//!
//! Zero source pixels are ever copied to the canvas; the AI uses these accurate
//! geometric coordinates to teach and paint step-by-step via `draw_structure` and
//! `paint_region`.

use crate::model::Rgba8;
use anyhow::{Result, ensure};
use image::{ImageBuffer, Rgba, imageops};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisDetail {
    Coarse,
    Medium,
    Fine,
}

impl Default for AnalysisDetail {
    fn default() -> Self {
        Self::Medium
    }
}

#[derive(Debug, Clone)]
pub struct ReferenceAnalysisParams {
    pub target_width: f32,
    pub target_height: f32,
    /// Optional crop on the source image: if all components `<= 1.01`, interpreted as
    /// normalized `[x, y, w, h]` in `0..=1`; otherwise source pixel coordinates.
    pub crop: Option<[f32; 4]>,
    /// Breathing margin fraction around the fitted image on the target artboard (`0.0..=0.25`).
    pub padding: f32,
    /// Number of cumulative dark tonal tiers (`3..=7`, default `5`).
    pub levels: usize,
    pub detail: AnalysisDetail,
    /// Hard cap on total returned planes (`12..=140`, default `56`).
    pub max_planes: usize,
    /// Whether to extract bright specular/highlight polygons for Stage 05 `soft_erase`.
    pub include_highlights: bool,
    /// Optional normalized `[x, y, w, h]` region inside the cropped reference where
    /// tighter simplification tolerance and smaller features (e.g. eyes/lips) are preserved.
    pub focus_box: Option<[f32; 4]>,
}

impl Default for ReferenceAnalysisParams {
    fn default() -> Self {
        Self {
            target_width: 640.0,
            target_height: 760.0,
            crop: None,
            padding: 0.0,
            levels: 5,
            detail: AnalysisDetail::Medium,
            max_planes: 56,
            include_highlights: true,
            focus_box: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrincipalAxisInfo {
    pub center: [f32; 2],
    /// Angle of the major axis relative to vertical (`+` tilts right at top, `-` tilts left at top).
    pub tilt_deg: f32,
    pub axis_line: [[f32; 2]; 2],
    pub cross_line: [[f32; 2]; 2],
    pub proportion_ticks: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceAnchor {
    pub label: String,
    pub center: [f32; 2],
    pub bbox: [f32; 4],
    pub mean_luma: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedPlane {
    pub id: String,
    pub tier: String,
    pub suggested_stage: u8,
    pub threshold: f32,
    pub mean_luma: f32,
    pub mean_rgb_hex: String,
    pub area_ratio: f32,
    pub bbox: [f32; 4],
    pub centroid: [f32; 2],
    pub edge_softness: f32,
    pub suggested_feather_px: f32,
    pub suggested_hatch_angle_deg: f32,
    pub suggested_smooth: f32,
    pub points: Vec<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Vec<[f32; 2]>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceAnalysis {
    pub source_size: [u32; 2],
    pub crop_pixels: [u32; 4],
    pub target_size: [f32; 2],
    pub fit_rect: [f32; 4],
    pub subject_bbox: [f32; 4],
    pub principal_axis: PrincipalAxisInfo,
    pub background_hex: String,
    pub key_dark_anchors: Vec<ReferenceAnchor>,
    pub key_highlight_anchors: Vec<ReferenceAnchor>,
    pub tier_counts: HashMap<String, usize>,
    pub planes: Vec<ExtractedPlane>,
}

fn round1(v: f32) -> f32 {
    (v * 10.0).round() * 0.1
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() * 0.01
}

fn round3(v: f32) -> f32 {
    (v * 1000.0).round() * 0.001
}

fn resolve_crop_rect(src_w: u32, src_h: u32, crop: Option<[f32; 4]>) -> [u32; 4] {
    let Some([cx, cy, cw, ch]) = crop else {
        return [0, 0, src_w, src_h];
    };
    let is_norm = cx >= -0.01
        && cy >= -0.01
        && cw > 0.0
        && ch > 0.0
        && cx <= 1.01
        && cy <= 1.01
        && cw <= 1.01
        && ch <= 1.01;
    let (px, py, pw, ph) = if is_norm {
        (
            (cx.clamp(0.0, 1.0) * src_w as f32).round() as i32,
            (cy.clamp(0.0, 1.0) * src_h as f32).round() as i32,
            (cw.clamp(0.01, 1.0) * src_w as f32).round() as i32,
            (ch.clamp(0.01, 1.0) * src_h as f32).round() as i32,
        )
    } else {
        (
            cx.round() as i32,
            cy.round() as i32,
            cw.round() as i32,
            ch.round() as i32,
        )
    };
    let x0 = px.clamp(0, (src_w as i32 - 2).max(0)) as u32;
    let y0 = py.clamp(0, (src_h as i32 - 2).max(0)) as u32;
    let w = (pw.max(4) as u32).min(src_w.saturating_sub(x0)).max(1);
    let h = (ph.max(4) as u32).min(src_h.saturating_sub(y0)).max(1);
    [x0, y0, w, h]
}

fn bilateral_smooth(src: &[f32], w: usize, h: usize, radius: i32, sigma_s: f32, sigma_r: f32) -> Vec<f32> {
    let mut dst = vec![0.0f32; w * h];
    let inv_2s2 = 1.0 / (2.0 * sigma_s * sigma_s);
    let inv_2r2 = 1.0 / (2.0 * sigma_r * sigma_r);
    let side = (radius * 2 + 1) as usize;
    let mut spatial = vec![0.0f32; side * side];
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let d2 = (dx * dx + dy * dy) as f32;
            spatial[((dy + radius) as usize) * side + (dx + radius) as usize] = (-d2 * inv_2s2).exp();
        }
    }
    for y in 0..h {
        for x in 0..w {
            let c = src[y * w + x];
            let mut sum = 0.0f32;
            let mut wsum = 0.0f32;
            for dy in -radius..=radius {
                let ny = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                let srow = ((dy + radius) as usize) * side;
                for dx in -radius..=radius {
                    let nx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                    let v = src[ny * w + nx];
                    let diff = v - c;
                    let weight = spatial[srow + (dx + radius) as usize] * (-diff * diff * inv_2r2).exp();
                    sum += v * weight;
                    wsum += weight;
                }
            }
            dst[y * w + x] = if wsum > 1e-6 { sum / wsum } else { c };
        }
    }
    dst
}

fn sobel_gradients(luma: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    let mut mag = vec![0.0f32; w * h];
    let mut tangent = vec![0.0f32; w * h];
    for y in 0..h {
        let ym = y.saturating_sub(1);
        let yp = (y + 1).min(h - 1);
        for x in 0..w {
            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(w - 1);
            let tl = luma[ym * w + xm];
            let tc = luma[ym * w + x];
            let tr = luma[ym * w + xp];
            let ml = luma[y * w + xm];
            let mr = luma[y * w + xp];
            let bl = luma[yp * w + xm];
            let bc = luma[yp * w + x];
            let br = luma[yp * w + xp];
            let gx = (tr + 2.0 * mr + br) - (tl + 2.0 * ml + bl);
            let gy = (bl + 2.0 * bc + br) - (tl + 2.0 * tc + tr);
            let m = gx.hypot(gy) * 0.25;
            mag[y * w + x] = m;
            // Tangent runs perpendicular to the luminance gradient (along iso-contours / form).
            tangent[y * w + x] = (-gx).atan2(gy);
        }
    }
    (mag, tangent)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct EdgeKey {
    x: u32,
    y: u32,
    /// `0` = horizontal edge along top of cell `(x, y)`, `1` = vertical edge along left of cell `(x, y)`.
    orient: u8,
}

/// Sub-pixel Marching Squares contour extraction over a padded `(gw+2) × (gh+2)` field
/// so every extracted contour loop is guaranteed closed.
///
/// Positive shoelace area (`> 0`) = outer clockwise contour (inside on right in screen coords);
/// negative shoelace area (`< 0`) = interior counter-clockwise hole.
fn marching_squares_loops(
    field: &[f32],
    gw: usize,
    gh: usize,
    threshold: f32,
    select_darker: bool,
) -> Vec<Vec<[f32; 2]>> {
    let pw = gw + 2;
    let ph = gh + 2;
    let outside_val = if select_darker { 1.0f32 } else { 0.0f32 };
    let mut padded = vec![outside_val; pw * ph];
    for y in 0..gh {
        for x in 0..gw {
            padded[(y + 1) * pw + (x + 1)] = field[y * gw + x];
        }
    }

    let is_in = |v: f32| -> bool {
        if select_darker {
            v <= threshold
        } else {
            v >= threshold
        }
    };
    let interp = |v0: f32, v1: f32| -> f32 {
        let denom = v1 - v0;
        if denom.abs() < 1e-6 {
            0.5
        } else {
            ((threshold - v0) / denom).clamp(0.05, 0.95)
        }
    };

    // Map directed segments: start EdgeKey -> (end EdgeKey, start_pt, end_pt).
    // (In a valid Marching Squares grid each crossed edge has at most one outgoing segment.)
    let mut segs: HashMap<EdgeKey, Vec<(EdgeKey, [f32; 2], [f32; 2])>> = HashMap::new();

    for y in 0..(ph - 1) {
        for x in 0..(pw - 1) {
            let v_tl = padded[y * pw + x];
            let v_tr = padded[y * pw + (x + 1)];
            let v_br = padded[(y + 1) * pw + (x + 1)];
            let v_bl = padded[(y + 1) * pw + x];
            let b0 = if is_in(v_tl) { 1u8 } else { 0 };
            let b1 = if is_in(v_tr) { 2u8 } else { 0 };
            let b2 = if is_in(v_br) { 4u8 } else { 0 };
            let b3 = if is_in(v_bl) { 8u8 } else { 0 };
            let mask = b0 | b1 | b2 | b3;
            if mask == 0 || mask == 15 {
                continue;
            }

            // Convert padded grid index back to unpadded pixel-center coordinates:
            // padded (1, 1) corresponds to pixel center (0.5, 0.5).
            let fx = x as f32 - 0.5;
            let fy = y as f32 - 0.5;
            let edge_pt = |edge: u8| -> (EdgeKey, [f32; 2]) {
                match edge {
                    0 => {
                        let t = interp(v_tl, v_tr);
                        (EdgeKey { x: x as u32, y: y as u32, orient: 0 }, [fx + t, fy])
                    }
                    1 => {
                        let t = interp(v_tr, v_br);
                        (EdgeKey { x: (x + 1) as u32, y: y as u32, orient: 1 }, [fx + 1.0, fy + t])
                    }
                    2 => {
                        let t = interp(v_bl, v_br);
                        (EdgeKey { x: x as u32, y: (y + 1) as u32, orient: 0 }, [fx + t, fy + 1.0])
                    }
                    _ => {
                        let t = interp(v_tl, v_bl);
                        (EdgeKey { x: x as u32, y: y as u32, orient: 1 }, [fx, fy + t])
                    }
                }
            };

            let mut add = |e_from: u8, e_to: u8| {
                let (k0, p0) = edge_pt(e_from);
                let (k1, p1) = edge_pt(e_to);
                segs.entry(k0).or_default().push((k1, p0, p1));
            };

            match mask {
                1 => add(0, 3),
                2 => add(1, 0),
                3 => add(1, 3),
                4 => add(2, 1),
                5 => {
                    let center = 0.25 * (v_tl + v_tr + v_br + v_bl);
                    if is_in(center) {
                        add(0, 1);
                        add(2, 3);
                    } else {
                        add(0, 3);
                        add(2, 1);
                    }
                }
                6 => add(2, 0),
                7 => add(2, 3),
                8 => add(3, 2),
                9 => add(0, 2),
                10 => {
                    let center = 0.25 * (v_tl + v_tr + v_br + v_bl);
                    if is_in(center) {
                        add(1, 2);
                        add(3, 0);
                    } else {
                        add(1, 0);
                        add(3, 2);
                    }
                }
                11 => add(1, 2),
                12 => add(3, 1),
                13 => add(0, 1),
                14 => add(3, 0),
                _ => {}
            }
        }
    }

    let mut loops = Vec::new();
    let keys: Vec<EdgeKey> = segs.keys().copied().collect();
    for start_key in keys {
        while let Some((mut next_key, first_pt, mut cur_pt)) =
            segs.get_mut(&start_key).and_then(|v| v.pop())
        {
            let mut poly = vec![first_pt, cur_pt];
            let mut steps = 0usize;
            while next_key != start_key && steps < 20_000 {
                steps += 1;
                let Some((nk, _p0, p1)) = segs.get_mut(&next_key).and_then(|v| v.pop()) else {
                    break;
                };
                if (p1[0] - cur_pt[0]).hypot(p1[1] - cur_pt[1]) > 1e-4 {
                    poly.push(p1);
                    cur_pt = p1;
                }
                next_key = nk;
            }
            if poly.len() >= 4 {
                // Drop duplicate closing point if identical to first.
                if let (Some(first), Some(last)) = (poly.first(), poly.last())
                    && (first[0] - last[0]).hypot(first[1] - last[1]) < 1e-3
                {
                    poly.pop();
                }
                if poly.len() >= 3 {
                    loops.push(poly);
                }
            }
        }
    }
    loops
}

fn signed_area(pts: &[[f32; 2]]) -> f32 {
    if pts.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    let n = pts.len();
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum * 0.5
}

fn point_in_polygon(px: f32, py: f32, pts: &[[f32; 2]]) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let ax = pts[j][0];
        let ay = pts[j][1];
        let bx = pts[i][0];
        let by = pts[i][1];
        if (ay > py) != (by > py) {
            let x_int = ax + (py - ay) * (bx - ax) / (by - ay);
            if px < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn perp_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy);
    if len < 1e-6 {
        return (p[0] - a[0]).hypot(p[1] - a[1]);
    }
    ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / len
}

fn rdp_open(pts: &[[f32; 2]], eps: f32, out: &mut Vec<[f32; 2]>) {
    if pts.len() <= 2 {
        out.extend_from_slice(pts);
        return;
    }
    let a = pts[0];
    let b = pts[pts.len() - 1];
    let mut max_d = -1.0f32;
    let mut idx = 0usize;
    for (i, &p) in pts.iter().enumerate().skip(1).take(pts.len() - 2) {
        let d = perp_dist(p, a, b);
        if d > max_d {
            max_d = d;
            idx = i;
        }
    }
    if max_d > eps {
        let mut left = Vec::new();
        rdp_open(&pts[..=idx], eps, &mut left);
        let mut right = Vec::new();
        rdp_open(&pts[idx..], eps, &mut right);
        out.extend_from_slice(&left[..left.len().saturating_sub(1)]);
        out.extend_from_slice(&right);
    } else {
        out.push(a);
        out.push(b);
    }
}

fn simplify_closed_polygon(pts: &[[f32; 2]], eps: f32, max_verts: usize) -> Vec<[f32; 2]> {
    if pts.len() <= 4 {
        return pts.to_vec();
    }
    // Split at the pair of farthest vertices for rotation-invariant closed RDP simplification.
    let mut best_i = 0usize;
    let mut best_j = pts.len() / 2;
    let mut best_d2 = -1.0f32;
    let step = (pts.len() / 48).max(1);
    for i in (0..pts.len()).step_by(step) {
        for j in (i + 1..pts.len()).step_by(step) {
            let dx = pts[i][0] - pts[j][0];
            let dy = pts[i][1] - pts[j][1];
            let d2 = dx * dx + dy * dy;
            if d2 > best_d2 {
                best_d2 = d2;
                best_i = i;
                best_j = j;
            }
        }
    }
    let mut chain_a = Vec::with_capacity(pts.len());
    chain_a.extend_from_slice(&pts[best_i..=best_j]);
    let mut chain_b = Vec::with_capacity(pts.len());
    chain_b.extend_from_slice(&pts[best_j..]);
    chain_b.extend_from_slice(&pts[..=best_i]);

    let mut cur_eps = eps.max(0.25);
    loop {
        let mut out_a = Vec::new();
        rdp_open(&chain_a, cur_eps, &mut out_a);
        let mut out_b = Vec::new();
        rdp_open(&chain_b, cur_eps, &mut out_b);
        let mut merged = Vec::with_capacity(out_a.len() + out_b.len());
        merged.extend_from_slice(&out_a[..out_a.len().saturating_sub(1)]);
        merged.extend_from_slice(&out_b[..out_b.len().saturating_sub(1)]);
        if merged.len() <= max_verts || cur_eps > 18.0 {
            return merged;
        }
        cur_eps *= 1.32;
    }
}

fn poly_bbox(pts: &[[f32; 2]]) -> [f32; 4] {
    let mut x0 = f32::INFINITY;
    let mut y0 = f32::INFINITY;
    let mut x1 = f32::NEG_INFINITY;
    let mut y1 = f32::NEG_INFINITY;
    for p in pts {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    [x0, y0, (x1 - x0).max(0.5), (y1 - y0).max(0.5)]
}

fn poly_centroid(pts: &[[f32; 2]]) -> [f32; 2] {
    if pts.is_empty() {
        return [0.0, 0.0];
    }
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;
    for p in pts {
        sx += p[0];
        sy += p[1];
    }
    [sx / pts.len() as f32, sy / pts.len() as f32]
}

fn border_background_color(rgb: &[[f32; 3]], gw: usize, gh: usize) -> [f32; 3] {
    let mut rs = Vec::new();
    let mut gs = Vec::new();
    let mut bs = Vec::new();
    for x in 0..gw {
        for &y in &[0, 1.min(gh - 1), gh.saturating_sub(2), gh - 1] {
            let c = rgb[y * gw + x];
            rs.push(c[0]);
            gs.push(c[1]);
            bs.push(c[2]);
        }
    }
    for y in 0..gh {
        for &x in &[0, 1.min(gw - 1), gw.saturating_sub(2), gw - 1] {
            let c = rgb[y * gw + x];
            rs.push(c[0]);
            gs.push(c[1]);
            bs.push(c[2]);
        }
    }
    let median = |mut v: Vec<f32>| -> f32 {
        if v.is_empty() {
            return 0.9;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    [median(rs), median(gs), median(bs)]
}

fn tier_thresholds(levels: usize) -> Vec<(f32, &'static str, u8)> {
    match levels.clamp(3, 7) {
        3 => vec![
            (0.68, "light_mid", 2),
            (0.40, "mid_shadow", 3),
            (0.18, "core_occlusion", 4),
        ],
        4 => vec![
            (0.75, "silhouette", 2),
            (0.54, "light_mid", 3),
            (0.32, "deep_shadow", 3),
            (0.15, "core_occlusion", 4),
        ],
        5 => vec![
            (0.78, "silhouette", 2),
            (0.62, "light_mid", 3),
            (0.45, "mid_shadow", 3),
            (0.26, "deep_shadow", 2),
            (0.13, "core_occlusion", 4),
        ],
        6 => vec![
            (0.82, "silhouette", 2),
            (0.68, "light_mid", 3),
            (0.54, "mid_tone", 3),
            (0.38, "mid_shadow", 3),
            (0.23, "deep_shadow", 2),
            (0.12, "core_occlusion", 4),
        ],
        _ => vec![
            (0.84, "silhouette", 2),
            (0.72, "light_mid", 3),
            (0.60, "mid_tone", 3),
            (0.47, "mid_shadow", 3),
            (0.34, "dark_shadow", 2),
            (0.21, "deep_shadow", 2),
            (0.11, "core_occlusion", 4),
        ],
    }
}

/// Analyze a reference RGBA buffer into pure geometric coordinates & hierarchical art planes
/// mapped directly onto `params.target_width × params.target_height`.
pub fn analyze_reference_rgba(
    rgba: &[u8],
    src_w: u32,
    src_h: u32,
    params: &ReferenceAnalysisParams,
) -> Result<ReferenceAnalysis> {
    ensure!(src_w >= 4 && src_h >= 4, "reference image too small ({src_w}x{src_h})");
    ensure!(
        rgba.len() >= (src_w as usize) * (src_h as usize) * 4,
        "reference RGBA buffer length mismatch"
    );
    ensure!(
        params.target_width >= 32.0 && params.target_height >= 32.0,
        "target artboard dimensions must be >= 32px"
    );

    let crop_px = resolve_crop_rect(src_w, src_h, params.crop);
    let [cx, cy, cw, ch] = crop_px;

    let src_img: ImageBuffer<Rgba<u8>, _> =
        ImageBuffer::from_raw(src_w, src_h, rgba[..(src_w as usize * src_h as usize * 4)].to_vec())
            .ok_or_else(|| anyhow::anyhow!("failed to construct RGBA image buffer"))?;
    let cropped = imageops::crop_imm(&src_img, cx, cy, cw, ch).to_image();

    // Aspect-fit cropped reference onto target artboard with optional breathing margin.
    let pad = params.padding.clamp(0.0, 0.25);
    let avail_w = params.target_width * (1.0 - 2.0 * pad);
    let avail_h = params.target_height * (1.0 - 2.0 * pad);
    let scale = (avail_w / cw as f32).min(avail_h / ch as f32);
    let fit_w = cw as f32 * scale;
    let fit_h = ch as f32 * scale;
    let fit_x = (params.target_width - fit_w) * 0.5;
    let fit_y = (params.target_height - fit_h) * 0.5;
    let fit_rect = [round1(fit_x), round1(fit_y), round1(fit_w), round1(fit_h)];

    // Working analysis grid (small enough for ~15ms pure-Rust bilateral + Marching Squares,
    // large enough to capture crisp eyelids, lips, nostrils, and geometric edges).
    let max_dim: u32 = match params.detail {
        AnalysisDetail::Coarse => 112,
        AnalysisDetail::Medium => 152,
        AnalysisDetail::Fine => 196,
    };
    let (gw, gh) = if cw >= ch {
        let gw = cw.min(max_dim).max(24);
        let gh = ((ch as f32 * gw as f32 / cw as f32).round() as u32).max(24);
        (gw as usize, gh as usize)
    } else {
        let gh = ch.min(max_dim).max(24);
        let gw = ((cw as f32 * gh as f32 / ch as f32).round() as u32).max(24);
        (gw as usize, gh as usize)
    };
    let work = imageops::resize(&cropped, gw as u32, gh as u32, imageops::FilterType::Triangle);

    let mut rgb = Vec::with_capacity(gw * gh);
    let mut luma_raw = Vec::with_capacity(gw * gh);
    for p in work.pixels() {
        let r = p[0] as f32 / 255.0;
        let g = p[1] as f32 / 255.0;
        let b = p[2] as f32 / 255.0;
        rgb.push([r, g, b]);
        luma_raw.push(0.299 * r + 0.587 * g + 0.114 * b);
    }

    let bg_rgb = border_background_color(&rgb, gw, gh);
    let bg_hex = Rgba8::rgb(
        (bg_rgb[0] * 255.0).round().clamp(0.0, 255.0) as u8,
        (bg_rgb[1] * 255.0).round().clamp(0.0, 255.0) as u8,
        (bg_rgb[2] * 255.0).round().clamp(0.0, 255.0) as u8,
    )
    .to_hex();

    // Two-pass edge-preserving bilateral planarization: flattens photographic noise into
    // clean sculptural planes while keeping anatomical boundaries razor sharp.
    let (bilat_r, sigma_s, sigma_r) = match params.detail {
        AnalysisDetail::Coarse => (4, 3.0, 0.10),
        AnalysisDetail::Medium => (3, 2.3, 0.085),
        AnalysisDetail::Fine => (2, 1.8, 0.070),
    };
    let pass1 = bilateral_smooth(&luma_raw, gw, gh, bilat_r, sigma_s, sigma_r);
    let smooth_luma = bilateral_smooth(&pass1, gw, gh, bilat_r.max(2), sigma_s * 0.85, sigma_r * 0.9);

    // Gentle p2..p98 contrast stretch so soft-lit photos still separate cleanly into tonal planes.
    let mut sorted = smooth_luma.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let p2 = sorted[(sorted.len() * 2) / 100];
    let p98 = sorted[((sorted.len() * 98) / 100).min(sorted.len() - 1)];
    let span = (p98 - p2).max(0.18);
    let luma: Vec<f32> = smooth_luma
        .iter()
        .map(|&v| ((v - p2) / span).clamp(0.0, 1.0))
        .collect();

    let (grad_mag, tangent_rad) = sobel_gradients(&luma, gw, gh);

    let map_pt = |gx: f32, gy: f32| -> [f32; 2] {
        let tx = fit_x + (gx / gw as f32).clamp(0.0, 1.0) * fit_w;
        let ty = fit_y + (gy / gh as f32).clamp(0.0, 1.0) * fit_h;
        [round1(tx), round1(ty)]
    };

    // Estimate foreground subject mask vs border color for subject_bbox & principal_axis.
    let mut fg_sum_w = 0.0f32;
    let mut fg_mx = 0.0f32;
    let mut fg_my = 0.0f32;
    let mut fg_min_x = gw as f32;
    let mut fg_min_y = gh as f32;
    let mut fg_max_x = 0.0f32;
    let mut fg_max_y = 0.0f32;
    let mut fg_weights = vec![0.0f32; gw * gh];
    for y in 0..gh {
        for x in 0..gw {
            let c = rgb[y * gw + x];
            let d = ((c[0] - bg_rgb[0]).powi(2)
                + (c[1] - bg_rgb[1]).powi(2)
                + (c[2] - bg_rgb[2]).powi(2))
            .sqrt();
            // Soft threshold above border background variation.
            let w = ((d - 0.11) / 0.14).clamp(0.0, 1.0);
            if w > 0.15 {
                let fx = x as f32 + 0.5;
                let fy = y as f32 + 0.5;
                fg_weights[y * gw + x] = w;
                fg_sum_w += w;
                fg_mx += fx * w;
                fg_my += fy * w;
                fg_min_x = fg_min_x.min(fx);
                fg_min_y = fg_min_y.min(fy);
                fg_max_x = fg_max_x.max(fx);
                fg_max_y = fg_max_y.max(fy);
            }
        }
    }
    let (subj_cx, subj_cy, subj_bbox_g, tilt_rad, major_half, minor_half) =
        if fg_sum_w > (gw * gh) as f32 * 0.03 {
            let mx = fg_mx / fg_sum_w;
            let my = fg_my / fg_sum_w;
            let mut sxx = 0.0f32;
            let mut syy = 0.0f32;
            let mut sxy = 0.0f32;
            for y in 0..gh {
                for x in 0..gw {
                    let w = fg_weights[y * gw + x];
                    if w > 0.0 {
                        let dx = (x as f32 + 0.5) - mx;
                        let dy = (y as f32 + 0.5) - my;
                        sxx += w * dx * dx;
                        syy += w * dy * dy;
                        sxy += w * dx * dy;
                    }
                }
            }
            sxx /= fg_sum_w;
            syy /= fg_sum_w;
            sxy /= fg_sum_w;
            // Major eigenvector angle in screen coords (`x` right, `y` down).
            let theta = 0.5 * (2.0 * sxy).atan2(sxx - syy);
            let mut vx = theta.cos();
            let mut vy = theta.sin();
            // Orient vector downward (`vy >= 0`) so tilt relative to vertical is intuitive.
            if vy < 0.0 {
                vx = -vx;
                vy = -vy;
            }
            // Tilt of the top of the spine relative to vertical:
            // top vector is (-vx, -vy); angle from straight-up (0, -1) is atan2(-vx, vy).
            let tilt = (-vx).atan2(vy);
            let sb = [
                fg_min_x,
                fg_min_y,
                (fg_max_x - fg_min_x).max(4.0),
                (fg_max_y - fg_min_y).max(4.0),
            ];
            let mh = (sb[2].max(sb[3]) * 0.48).max(8.0);
            let nh = (sb[2].min(sb[3]) * 0.42).max(6.0);
            (mx, my, sb, tilt, mh, nh)
        } else {
            (
                gw as f32 * 0.5,
                gh as f32 * 0.5,
                [0.0, 0.0, gw as f32, gh as f32],
                0.0,
                gh as f32 * 0.42,
                gw as f32 * 0.36,
            )
        };

    let subj_p0 = map_pt(subj_bbox_g[0], subj_bbox_g[1]);
    let subj_p1 = map_pt(
        subj_bbox_g[0] + subj_bbox_g[2],
        subj_bbox_g[1] + subj_bbox_g[3],
    );
    let subject_bbox = [
        subj_p0[0],
        subj_p0[1],
        round1((subj_p1[0] - subj_p0[0]).max(4.0)),
        round1((subj_p1[1] - subj_p0[1]).max(4.0)),
    ];

    // Spine vector pointing from top to bottom in grid space:
    let up_x = tilt_rad.sin();
    let up_y = -tilt_rad.cos();
    let right_x = tilt_rad.cos();
    let right_y = tilt_rad.sin();
    let axis_top = map_pt(subj_cx + up_x * major_half, subj_cy + up_y * major_half);
    let axis_bot = map_pt(subj_cx - up_x * major_half, subj_cy - up_y * major_half);
    let cross_l = map_pt(subj_cx - right_x * minor_half, subj_cy - right_y * minor_half);
    let cross_r = map_pt(subj_cx + right_x * minor_half, subj_cy + right_y * minor_half);
    let proportion_ticks: Vec<[f32; 2]> = [0.20f32, 0.38, 0.50, 0.66, 0.80]
        .iter()
        .map(|&t| {
            [
                round1(axis_top[0] + (axis_bot[0] - axis_top[0]) * t),
                round1(axis_top[1] + (axis_bot[1] - axis_top[1]) * t),
            ]
        })
        .collect();
    let principal_axis = PrincipalAxisInfo {
        center: map_pt(subj_cx, subj_cy),
        tilt_deg: round1(tilt_rad.to_degrees()),
        axis_line: [axis_top, axis_bot],
        cross_line: [cross_l, cross_r],
        proportion_ticks,
    };

    // Focus box in grid coordinates (optional higher-detail region such as face/eyes).
    let focus_grid = params.focus_box.map(|[fx, fy, fw, fh]| {
        [
            fx.clamp(0.0, 1.0) * gw as f32,
            fy.clamp(0.0, 1.0) * gh as f32,
            fw.clamp(0.05, 1.0) * gw as f32,
            fh.clamp(0.05, 1.0) * gh as f32,
        ]
    });
    let in_focus = |gx: f32, gy: f32| -> bool {
        if let Some([fx, fy, fw, fh]) = focus_grid {
            gx >= fx && gx <= fx + fw && gy >= fy && gy <= fy + fh
        } else {
            false
        }
    };

    let base_eps = match params.detail {
        AnalysisDetail::Coarse => 2.1,
        AnalysisDetail::Medium => 1.25,
        AnalysisDetail::Fine => 0.85,
    };
    let max_verts = match params.detail {
        AnalysisDetail::Coarse => 18,
        AnalysisDetail::Medium => 28,
        AnalysisDetail::Fine => 38,
    };
    let grid_area = (gw * gh) as f32;
    let max_planes = params.max_planes.clamp(12, 140);

    let mut tiers = tier_thresholds(params.levels);
    // Optional bright specular/highlight extraction (`select_darker = false`).
    let mut tier_specs: Vec<(f32, &'static str, u8, bool)> = tiers
        .drain(..)
        .map(|(t, name, stg)| (t, name, stg, true))
        .collect();
    if params.include_highlights {
        tier_specs.push((0.91, "highlight", 5, false));
    }

    let per_tier_budget = (max_planes / tier_specs.len().max(1)).max(4);
    let mut all_planes: Vec<ExtractedPlane> = Vec::new();
    let mut key_dark_anchors: Vec<ReferenceAnchor> = Vec::new();
    let mut key_highlight_anchors: Vec<ReferenceAnchor> = Vec::new();

    for (thresh, tier_name, suggested_stage, select_darker) in tier_specs {
        let loops = marching_squares_loops(&luma, gw, gh, thresh, select_darker);
        let mut outers: Vec<(Vec<[f32; 2]>, f32)> = Vec::new();
        let mut holes: Vec<(Vec<[f32; 2]>, f32)> = Vec::new();

        for lp in loops {
            let area = signed_area(&lp);
            let abs_a = area.abs();
            let c = poly_centroid(&lp);
            let focused = in_focus(c[0], c[1]);
            let min_ratio = if !select_darker || tier_name == "core_occlusion" {
                if focused { 0.00035 } else { 0.00065 }
            } else if focused {
                0.0012
            } else {
                0.0024
            };
            if abs_a < grid_area * min_ratio {
                continue;
            }
            if area > 0.0 {
                // Skip trivial full-frame wrapper polygons (> 94% of canvas).
                if abs_a > grid_area * 0.94 {
                    continue;
                }
                outers.push((lp, abs_a));
            } else {
                holes.push((lp, abs_a));
            }
        }

        // Largest outers first so we prioritize primary sculptural planes.
        outers.sort_by(|a, b| b.1.total_cmp(&a.1));

        // Attach each hole to its smallest enclosing outer polygon.
        let mut outer_holes: Vec<Vec<Vec<[f32; 2]>>> = vec![Vec::new(); outers.len()];
        for (h_pts, h_area) in holes {
            let probe = h_pts[0];
            let mut best_owner: Option<(usize, f32)> = None;
            for (oi, (o_pts, o_area)) in outers.iter().enumerate() {
                if *o_area > h_area * 1.15 && point_in_polygon(probe[0], probe[1], o_pts) {
                    if best_owner.map_or(true, |(_, ba)| *o_area < ba) {
                        best_owner = Some((oi, *o_area));
                    }
                }
            }
            if let Some((oi, _)) = best_owner {
                outer_holes[oi].push(h_pts);
            }
        }

        let mut tier_planes = Vec::new();
        for ((outer_raw, area_g), raw_holes) in outers.into_iter().zip(outer_holes.into_iter()) {
            if tier_planes.len() >= per_tier_budget {
                break;
            }
            let c_g = poly_centroid(&outer_raw);
            let focused = in_focus(c_g[0], c_g[1]);
            let eps = if !select_darker || tier_name == "core_occlusion" {
                base_eps * 0.65
            } else if focused {
                base_eps * 0.72
            } else {
                base_eps
            };
            let outer_simp = simplify_closed_polygon(&outer_raw, eps, max_verts);
            if outer_simp.len() < 3 {
                continue;
            }
            let holes_simp: Vec<Vec<[f32; 2]>> = raw_holes
                .into_iter()
                .map(|h| simplify_closed_polygon(&h, eps * 1.1, max_verts.min(22)))
                .filter(|h| h.len() >= 3)
                .collect();

            // Sample actual mean luminance, mean RGB, and dominant form/hatching angle inside plane.
            let bb_g = poly_bbox(&outer_simp);
            let x0 = (bb_g[0].floor() as i32).clamp(0, gw as i32 - 1) as usize;
            let y0 = (bb_g[1].floor() as i32).clamp(0, gh as i32 - 1) as usize;
            let x1 = ((bb_g[0] + bb_g[2]).ceil() as i32).clamp(0, gw as i32 - 1) as usize;
            let y1 = ((bb_g[1] + bb_g[3]).ceil() as i32).clamp(0, gh as i32 - 1) as usize;
            let stride = (((x1 - x0 + 1) * (y1 - y0 + 1)) / 320).max(1).isqrt().max(1);

            let mut sum_l = 0.0f32;
            let mut sum_r = 0.0f32;
            let mut sum_g = 0.0f32;
            let mut sum_b = 0.0f32;
            let mut cos2 = 0.0f32;
            let mut sin2 = 0.0f32;
            let mut count = 0usize;

            let mut gy = y0;
            while gy <= y1 {
                let py = gy as f32 + 0.5;
                let mut gx = x0;
                while gx <= x1 {
                    let px = gx as f32 + 0.5;
                    if point_in_polygon(px, py, &outer_simp)
                        && !holes_simp.iter().any(|h| point_in_polygon(px, py, h))
                    {
                        let idx = gy * gw + gx;
                        sum_l += luma_raw[idx];
                        sum_r += rgb[idx][0];
                        sum_g += rgb[idx][1];
                        sum_b += rgb[idx][2];
                        let w = grad_mag[idx] + 0.01;
                        let a2 = tangent_rad[idx] * 2.0;
                        cos2 += w * a2.cos();
                        sin2 += w * a2.sin();
                        count += 1;
                    }
                    gx += stride;
                }
                gy += stride;
            }

            let mean_luma = if count > 0 {
                sum_l / count as f32
            } else {
                thresh
            };
            let mean_rgb_hex = if count > 0 {
                Rgba8::rgb(
                    (sum_r / count as f32 * 255.0).round().clamp(0.0, 255.0) as u8,
                    (sum_g / count as f32 * 255.0).round().clamp(0.0, 255.0) as u8,
                    (sum_b / count as f32 * 255.0).round().clamp(0.0, 255.0) as u8,
                )
                .to_hex()
            } else {
                let v = (mean_luma * 255.0).round().clamp(0.0, 255.0) as u8;
                Rgba8::rgb(v, v, v).to_hex()
            };
            let hatch_angle = if cos2.hypot(sin2) > 1e-4 {
                0.5 * sin2.atan2(cos2).to_degrees()
            } else {
                -45.0
            };

            // Measure average edge gradient magnitude along outer perimeter -> edge softness & feather_px.
            let mut edge_g_sum = 0.0f32;
            let mut edge_n = 0usize;
            for p in &outer_raw {
                let ix = (p[0].round() as i32).clamp(0, gw as i32 - 1) as usize;
                let iy = (p[1].round() as i32).clamp(0, gh as i32 - 1) as usize;
                edge_g_sum += grad_mag[iy * gw + ix];
                edge_n += 1;
            }
            let mean_edge_g = if edge_n > 0 {
                edge_g_sum / edge_n as f32
            } else {
                0.1
            };
            // High gradient (>= 0.20) => crisp edge (`softness -> 0`); low gradient (<= 0.05) => soft turn (`softness -> 1`).
            let edge_softness = ((0.20 - mean_edge_g) / 0.16).clamp(0.0, 1.0);
            let suggested_feather_px = if !select_darker || tier_name == "core_occlusion" {
                round1(1.2 + edge_softness * 4.5)
            } else {
                round1(2.0 + edge_softness * 16.0)
            };
            let suggested_smooth = round2(0.42 + edge_softness * 0.45);

            let mapped_outer: Vec<[f32; 2]> =
                outer_simp.iter().map(|p| map_pt(p[0], p[1])).collect();
            let mapped_holes: Vec<Vec<[f32; 2]>> = holes_simp
                .iter()
                .map(|h| h.iter().map(|p| map_pt(p[0], p[1])).collect())
                .collect();
            let mapped_bb = poly_bbox(&mapped_outer);
            let mapped_c = poly_centroid(&mapped_outer);
            let area_ratio = round3((area_g / grid_area).clamp(0.0, 1.0));

            if tier_name == "core_occlusion" && key_dark_anchors.len() < 12 {
                key_dark_anchors.push(ReferenceAnchor {
                    label: format!("dark_{:02}", key_dark_anchors.len() + 1),
                    center: [round1(mapped_c[0]), round1(mapped_c[1])],
                    bbox: [
                        round1(mapped_bb[0]),
                        round1(mapped_bb[1]),
                        round1(mapped_bb[2]),
                        round1(mapped_bb[3]),
                    ],
                    mean_luma: round3(mean_luma),
                });
            } else if tier_name == "highlight" && key_highlight_anchors.len() < 10 {
                key_highlight_anchors.push(ReferenceAnchor {
                    label: format!("hi_{:02}", key_highlight_anchors.len() + 1),
                    center: [round1(mapped_c[0]), round1(mapped_c[1])],
                    bbox: [
                        round1(mapped_bb[0]),
                        round1(mapped_bb[1]),
                        round1(mapped_bb[2]),
                        round1(mapped_bb[3]),
                    ],
                    mean_luma: round3(mean_luma),
                });
            }

            tier_planes.push(ExtractedPlane {
                id: String::new(),
                tier: tier_name.to_owned(),
                suggested_stage,
                threshold: round2(thresh),
                mean_luma: round3(mean_luma),
                mean_rgb_hex,
                area_ratio,
                bbox: [
                    round1(mapped_bb[0]),
                    round1(mapped_bb[1]),
                    round1(mapped_bb[2]),
                    round1(mapped_bb[3]),
                ],
                centroid: [round1(mapped_c[0]), round1(mapped_c[1])],
                edge_softness: round2(edge_softness),
                suggested_feather_px,
                suggested_hatch_angle_deg: round1(hatch_angle),
                suggested_smooth,
                points: mapped_outer,
                holes: mapped_holes,
            });
        }
        all_planes.extend(tier_planes);
    }

    if all_planes.len() > max_planes {
        all_planes.truncate(max_planes);
    }

    let mut tier_counts: HashMap<String, usize> = HashMap::new();
    for (idx, p) in all_planes.iter_mut().enumerate() {
        p.id = format!("P{:02}", idx + 1);
        *tier_counts.entry(p.tier.clone()).or_insert(0) += 1;
    }

    Ok(ReferenceAnalysis {
        source_size: [src_w, src_h],
        crop_pixels: crop_px,
        target_size: [round1(params.target_width), round1(params.target_height)],
        fit_rect,
        subject_bbox,
        principal_axis,
        background_hex: bg_hex,
        key_dark_anchors,
        key_highlight_anchors,
        tier_counts,
        planes: all_planes,
    })
}

/// Convenience helper: decode any PNG/JPEG/WebP/GIF file on disk and analyze it into
/// pure geometric coordinates & hierarchical tonal planes.
pub fn analyze_reference_file(
    path: &std::path::Path,
    params: &ReferenceAnalysisParams,
) -> Result<ReferenceAnalysis> {
    let img = image::open(path)
        .map_err(|e| anyhow::anyhow!("failed to open reference image `{}`: {e}", path.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    analyze_reference_rgba(img.as_raw(), w, h, params)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzes_tilted_head_like_oval_with_hair_ring_and_eye_occlusions() {
        // Synthesize a clean portrait-like test image (200x240) on warm paper background:
        // - Dark hair ring encircling a bright oval face (tests outer+hole extraction!)
        // - Tilted ~18 deg left
        // - Two crisp dark eye dots + one bright catchlight
        let w = 200u32;
        let h = 240u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        // Tilt head ~18 deg to the left (top moves toward -x, -y in screen coordinates).
        let tilt = (18.0f32).to_radians();
        let ct = tilt.cos();
        let st = tilt.sin();
        for y in 0..h {
            for x in 0..w {
                let dx = x as f32 - 100.0;
                let dy = y as f32 - 120.0;
                let lx = dx * ct - dy * st;
                let ly = dx * st + dy * ct;
                // Background warm beige
                let mut v = 235u8;
                // Hair outer oval
                if (lx / 62.0).powi(2) + (ly / 82.0).powi(2) <= 1.0 {
                    v = 36;
                }
                // Bright face oval inside hair
                if (lx / 38.0).powi(2) + ((ly - 6.0) / 52.0).powi(2) <= 1.0 {
                    // Subtle right-side cheek shadow
                    let cheek = if lx > 14.0 { 168.0 } else { 218.0 };
                    v = cheek as u8;
                }
                // Two dark eyes
                let e1 = (lx + 14.0).hypot(ly + 6.0);
                let e2 = (lx - 14.0).hypot(ly + 6.0);
                if e1 < 5.5 || e2 < 5.5 {
                    v = 18;
                }
                // Bright forehead highlight
                if lx.hypot(ly + 24.0) < 9.0 {
                    v = 252;
                }
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = v;
                rgba[i + 1] = v;
                rgba[i + 2] = v;
                rgba[i + 3] = 255;
            }
        }

        let res = analyze_reference_rgba(
            &rgba,
            w,
            h,
            &ReferenceAnalysisParams {
                target_width: 640.0,
                target_height: 760.0,
                crop: None,
                padding: 0.05,
                levels: 5,
                detail: AnalysisDetail::Medium,
                max_planes: 60,
                include_highlights: true,
                focus_box: Some([0.25, 0.2, 0.5, 0.55]),
            },
        )
        .expect("analyze synthetic portrait");

        // Tilt should be detected accurately near -18 deg (tilted left)
        assert!(
            (res.principal_axis.tilt_deg + 18.0).abs() < 6.0,
            "expected tilt near -18 deg, got {}",
            res.principal_axis.tilt_deg
        );
        // Should detect dark hair outer polygon WITH the bright face carved out as an interior hole!
        let hair_with_hole = res
            .planes
            .iter()
            .any(|p| p.tier == "deep_shadow" && !p.holes.is_empty());
        assert!(
            hair_with_hole,
            "dark hair encircling bright face should produce a deep_shadow plane with an interior hole"
        );
        // Should extract both dark eye anchors and highlight anchors
        assert!(
            res.key_dark_anchors.len() >= 2,
            "expected >= 2 dark eye anchors, got {:?}",
            res.key_dark_anchors
        );
        assert!(
            !res.key_highlight_anchors.is_empty(),
            "expected highlight anchor on forehead"
        );
    }
}
