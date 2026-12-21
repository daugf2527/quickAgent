//! Realistic charcoal/graphite sketch painting primitives shared by both AI tools
//! and interactive Design Studio workflows:
//! - `lift_tone`: Kneaded soft eraser with single-pass lift cap (`max_lift`),
//!   paper-grain preservation, and single-layer or multi-layer group lifting.
//! - `hatch_block`: Region-driven directional pencil/charcoal hatching with variable
//!   stroke count (from 3-4 stroke accents to 60+ stroke tone masses), width, overlap,
//!   organic end staggering, edge softness, multi-pass buildup, and tonal gradients.
//! - `hatch_groups`: Multi-direction, multi-scale overlapping hatch block composition.
//! - `sketch_guide`: Dedicated soft mid-grey construction line tool with region fading.
//! - `shadow_band`: Asymmetric shadow ribbon (crisp terminator on one side, soft
//!   multi-stroke diffusion into midtone on the other) with variable width & breakup.
//! - `blend_tone`: Directional blending stump (tortillon) that redistributes graphite
//!   along stroke direction while preserving paper grain and respecting form boundaries.

use crate::brush::{BrushPresetId, BrushSettings};
use crate::model::Rgba8;
use crate::raster::{TILE_SIZE, TiledBitmap};
use crate::region::RegionShape;
use std::collections::HashMap;

const TILE_BYTES: usize = (TILE_SIZE as usize) * (TILE_SIZE as usize) * 4;

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    x
}

fn rand01(seed: u32) -> f32 {
    (hash_u32(seed) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn paper_tooth(gx: i32, gy: i32, seed: u32) -> f32 {
    // Organic fine cold-press paper grain in [0.0, 1.0] (1.0 = paper peak, 0.0 = valley).
    let h1 = hash_u32((gx as u32).wrapping_mul(374_761_393) ^ (gy as u32).wrapping_mul(668_265_263) ^ seed);
    let h2 = hash_u32(
        ((gx >> 1) as u32).wrapping_mul(2_246_822_519)
            ^ ((gy >> 1) as u32).wrapping_mul(3_266_489_917)
            ^ seed.wrapping_add(17),
    );
    let fine = (h1 & 0xFFFF) as f32 / 65535.0;
    let coarse = (h2 & 0xFFFF) as f32 / 65535.0;
    (fine * 0.55 + coarse * 0.45).clamp(0.0, 1.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn point_in_polygon(px: f32, py: f32, poly: &[[f32; 2]]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let [xi, yi] = poly[i];
        let [xj, yj] = poly[j];
        let intersects = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-9) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn dist_point_to_segment(px: f32, py: f32, a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-6 {
        return (px - a[0]).hypot(py - a[1]);
    }
    let t = (((px - a[0]) * dx + (py - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
    let cx = a[0] + dx * t;
    let cy = a[1] + dy * t;
    (px - cx).hypot(py - cy)
}

fn signed_distance_shape(px: f32, py: f32, shape: &RegionShape) -> f32 {
    match shape {
        RegionShape::Rect {
            x,
            y,
            width,
            height,
            ..
        } => {
            let cx = x + width * 0.5;
            let cy = y + height * 0.5;
            let qx = (px - cx).abs() - width * 0.5;
            let qy = (py - cy).abs() - height * 0.5;
            let out = qx.max(0.0).hypot(qy.max(0.0));
            let inside = qx.max(qy).min(0.0);
            out + inside
        }
        RegionShape::Ellipse {
            cx,
            cy,
            rx,
            ry,
            rotation_deg,
        } => {
            let rad = rotation_deg.to_radians();
            let (s, c) = rad.sin_cos();
            let dx = px - cx;
            let dy = py - cy;
            let lx = dx * c + dy * s;
            let ly = -dx * s + dy * c;
            let rx = rx.max(1.0);
            let ry = ry.max(1.0);
            let k = (lx / rx).hypot(ly / ry);
            (k - 1.0) * rx.min(ry)
        }
        RegionShape::Polygon { points, holes, .. } => {
            let mut min_d = f32::INFINITY;
            for i in 0..points.len() {
                let a = points[i];
                let b = points[(i + 1) % points.len()];
                min_d = min_d.min(dist_point_to_segment(px, py, a, b));
            }
            let mut inside = point_in_polygon(px, py, points);
            for hole in holes {
                for i in 0..hole.len() {
                    let a = hole[i];
                    let b = hole[(i + 1) % hole.len()];
                    min_d = min_d.min(dist_point_to_segment(px, py, a, b));
                }
                if point_in_polygon(px, py, hole) {
                    inside = false;
                }
            }
            if inside { -min_d } else { min_d }
        }
        RegionShape::Band { points, width, .. } => {
            if points.len() < 2 {
                return f32::INFINITY;
            }
            let mut min_d = f32::INFINITY;
            for seg in points.windows(2) {
                min_d = min_d.min(dist_point_to_segment(px, py, seg[0], seg[1]));
            }
            min_d - (width.max(1.0) * 0.5)
        }
    }
}

fn shape_bounds(shape: &RegionShape) -> Option<[f32; 4]> {
    match shape {
        RegionShape::Rect {
            x,
            y,
            width,
            height,
            ..
        } => Some([*x, *y, width.max(1.0), height.max(1.0)]),
        RegionShape::Ellipse {
            cx,
            cy,
            rx,
            ry,
            rotation_deg,
        } => {
            let rad = rotation_deg.to_radians();
            let (s, c) = rad.sin_cos();
            let ex = (rx * c).hypot(ry * s);
            let ey = (rx * s).hypot(ry * c);
            Some([cx - ex, cy - ey, (ex * 2.0).max(1.0), (ey * 2.0).max(1.0)])
        }
        RegionShape::Polygon { points, .. } => {
            if points.len() < 3 {
                return None;
            }
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for &[x, y] in points {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
            Some([min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0)])
        }
        RegionShape::Band { points, width, .. } => {
            if points.len() < 2 {
                return None;
            }
            let r = width.max(1.0) * 0.5;
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for &[x, y] in points {
                min_x = min_x.min(x - r);
                min_y = min_y.min(y - r);
                max_x = max_x.max(x + r);
                max_y = max_y.max(y + r);
            }
            Some([min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0)])
        }
    }
}

fn shape_coverage(px: f32, py: f32, shape: &RegionShape, feather_px: f32) -> f32 {
    let sd = signed_distance_shape(px, py, shape);
    if feather_px <= 0.5 {
        return if sd <= 0.0 { 1.0 } else { 0.0 };
    }
    1.0 - smoothstep(-feather_px * 0.5, feather_px * 0.5, sd)
}

fn resample_polyline(points: &[[f32; 2]], step_px: f32) -> Vec<([f32; 2], f32, [f32; 2])> {
    if points.is_empty() {
        return Vec::new();
    }
    if points.len() == 1 {
        return vec![(points[0], 0.0, [1.0, 0.0])];
    }
    let mut cum = vec![0.0f32; points.len()];
    for i in 1..points.len() {
        cum[i] = cum[i - 1] + (points[i][0] - points[i - 1][0]).hypot(points[i][1] - points[i - 1][1]);
    }
    let total = *cum.last().unwrap_or(&0.0);
    if total < 1e-4 {
        return vec![(points[0], 0.0, [1.0, 0.0])];
    }
    let step = step_px.max(1.0);
    let count = ((total / step).ceil() as usize).max(2).min(4096);
    let mut out = Vec::with_capacity(count);
    let mut seg = 0usize;
    for i in 0..count {
        let t_global = i as f32 / (count - 1) as f32;
        let dist = t_global * total;
        while seg + 1 < points.len() && cum[seg + 1] < dist {
            seg += 1;
        }
        let s0 = seg.min(points.len() - 2);
        let seg_len = (cum[s0 + 1] - cum[s0]).max(1e-5);
        let local_t = ((dist - cum[s0]) / seg_len).clamp(0.0, 1.0);
        let a = points[s0];
        let b = points[s0 + 1];
        let pos = [a[0] + (b[0] - a[0]) * local_t, a[1] + (b[1] - a[1]) * local_t];
        let tx = (b[0] - a[0]) / seg_len;
        let ty = (b[1] - a[1]) / seg_len;
        out.push((pos, t_global, [tx, ty]));
    }
    out
}

// =========================================================================
// 1. KNEADED SOFT ERASER (`lift_tone`)
// =========================================================================

#[derive(Debug, Clone)]
pub struct LiftToneParams {
    /// Polyline paths to lift tone along (empty when lifting a `region`).
    pub strokes: Vec<Vec<[f32; 2]>>,
    /// Optional region to gently lift tone across instead of (or in addition to) strokes.
    pub region: Option<RegionShape>,
    /// Eraser radius in artboard pixels.
    pub radius: f32,
    /// Edge softness `0.0..=1.0` (`1.0` = ultra-feathered kneaded eraser).
    pub softness: f32,
    /// Tone reduction strength per pass `0.01..=0.95` (e.g. `0.15` lifts 15% of graphite).
    pub strength: f32,
    /// Hard single-pass cap `0.02..=0.95`: hovering or slow movement within one stroke
    /// can NEVER lift more than `max_lift` fraction of existing alpha, preventing white holes.
    pub max_lift: f32,
    /// Eraser orientation in degrees (matters when `roundness < 1.0`).
    pub angle_deg: f32,
    /// Nib aspect ratio `0.15..=1.0` (`0.4` = sculpted chisel edge of a kneaded eraser).
    pub roundness: f32,
    /// Paper-tooth preservation `0.0..=1.0` (`0.6` lifts peaks first while keeping valley grain).
    pub preserve_grain: f32,
    /// Taper lift strength at stroke start/end.
    pub taper_ends: bool,
    pub seed: u32,
}

impl Default for LiftToneParams {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            region: None,
            radius: 28.0,
            softness: 0.85,
            strength: 0.18,
            max_lift: 0.30,
            angle_deg: 0.0,
            roundness: 0.80,
            preserve_grain: 0.55,
            taper_ends: true,
            seed: 101,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LiftToneReport {
    pub pixels_lifted: usize,
    pub layers_touched: usize,
    pub max_applied_lift: f32,
}

/// Apply a single kneaded-eraser tone-lift pass across one or more target bitmap layers.
/// Because lift coverage is accumulated per-pixel via `max` across dabs and capped by
/// `max_lift`, a single pass smoothly brightens graphite without punching harsh paper-white holes.
pub fn lift_tone(targets: &mut [&mut TiledBitmap], params: &LiftToneParams) -> LiftToneReport {
    let radius = params.radius.clamp(2.0, 240.0);
    let softness = params.softness.clamp(0.05, 1.0);
    let strength = params.strength.clamp(0.01, 0.95);
    let max_lift = params.max_lift.clamp(strength, 0.95);
    let roundness = params.roundness.clamp(0.15, 1.0);
    let preserve_grain = params.preserve_grain.clamp(0.0, 1.0);
    let rad = params.angle_deg.to_radians();
    let (sin_a, cos_a) = rad.sin_cos();

    // Build sparse tile map of maximum lift intensity in [0.0, 1.0] (1 byte per pixel).
    let mut lift_tiles: HashMap<(i32, i32), Vec<u8>> = HashMap::new();
    let tile_pixels = (TILE_SIZE as usize) * (TILE_SIZE as usize);

    // 1. Rasterize stroke paths into `lift_tiles` using MAX blending so slow overlap stays capped.
    let step = (radius * 0.28).clamp(1.5, 16.0);
    let inner_r = radius * (1.0 - softness).clamp(0.0, 0.92);
    for stroke in &params.strokes {
        let samples = resample_polyline(stroke, step);
        for (pos, t, _) in samples {
            let taper = if params.taper_ends && stroke.len() >= 2 {
                let head = smoothstep(0.0, 0.16, t);
                let tail = smoothstep(0.0, 0.16, 1.0 - t);
                (head * tail).max(0.15)
            } else {
                1.0
            };
            let eff_r = radius * (0.72 + 0.28 * taper);
            let min_x = (pos[0] - eff_r).floor() as i32;
            let max_x = (pos[0] + eff_r).ceil() as i32;
            let min_y = (pos[1] - eff_r).floor() as i32;
            let max_y = (pos[1] + eff_r).ceil() as i32;
            let min_tx = min_x.div_euclid(TILE_SIZE);
            let max_tx = max_x.div_euclid(TILE_SIZE);
            let min_ty = min_y.div_euclid(TILE_SIZE);
            let max_ty = max_y.div_euclid(TILE_SIZE);
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    let tile = lift_tiles
                        .entry((tx, ty))
                        .or_insert_with(|| vec![0u8; tile_pixels]);
                    let tx0 = tx * TILE_SIZE;
                    let ty0 = ty * TILE_SIZE;
                    let lx0 = (min_x - tx0).max(0);
                    let lx1 = (max_x - tx0).min(TILE_SIZE - 1);
                    let ly0 = (min_y - ty0).max(0);
                    let ly1 = (max_y - ty0).min(TILE_SIZE - 1);
                    for ly in ly0..=ly1 {
                        let py = (ty0 + ly) as f32 + 0.5;
                        let dy = py - pos[1];
                        let row = (ly as usize) * (TILE_SIZE as usize);
                        for lx in lx0..=lx1 {
                            let px = (tx0 + lx) as f32 + 0.5;
                            let dx = px - pos[0];
                            let rx = dx * cos_a + dy * sin_a;
                            let ry = (-dx * sin_a + dy * cos_a) / roundness;
                            let d = rx.hypot(ry);
                            if d >= eff_r {
                                continue;
                            }
                            let falloff = 1.0 - smoothstep(inner_r * (eff_r / radius), eff_r, d);
                            let val = (falloff * taper * 255.0).round().clamp(0.0, 255.0) as u8;
                            let idx = row + lx as usize;
                            if val > tile[idx] {
                                tile[idx] = val;
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Rasterize optional region into `lift_tiles`.
    if let Some(shape) = &params.region
        && let Some([bx, by, bw, bh]) = shape_bounds(shape)
    {
        let feather = (radius * softness).clamp(2.0, 96.0);
        let min_x = (bx - feather).floor() as i32;
        let max_x = (bx + bw + feather).ceil() as i32;
        let min_y = (by - feather).floor() as i32;
        let max_y = (by + bh + feather).ceil() as i32;
        let min_tx = min_x.div_euclid(TILE_SIZE);
        let max_tx = max_x.div_euclid(TILE_SIZE);
        let min_ty = min_y.div_euclid(TILE_SIZE);
        let max_ty = max_y.div_euclid(TILE_SIZE);
        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                let tx0 = tx * TILE_SIZE;
                let ty0 = ty * TILE_SIZE;
                let lx0 = (min_x - tx0).max(0);
                let lx1 = (max_x - tx0).min(TILE_SIZE - 1);
                let ly0 = (min_y - ty0).max(0);
                let ly1 = (max_y - ty0).min(TILE_SIZE - 1);
                let mut local: Option<Vec<u8>> = None;
                for ly in ly0..=ly1 {
                    let py = (ty0 + ly) as f32 + 0.5;
                    let row = (ly as usize) * (TILE_SIZE as usize);
                    for lx in lx0..=lx1 {
                        let px = (tx0 + lx) as f32 + 0.5;
                        let cov = shape_coverage(px, py, shape, feather);
                        if cov <= 0.002 {
                            continue;
                        }
                        let val = (cov * 255.0).round().clamp(0.0, 255.0) as u8;
                        let tile = local.get_or_insert_with(|| vec![0u8; tile_pixels]);
                        let idx = row + lx as usize;
                        if val > tile[idx] {
                            tile[idx] = val;
                        }
                    }
                }
                if let Some(src) = local {
                    let dst = lift_tiles
                        .entry((tx, ty))
                        .or_insert_with(|| vec![0u8; tile_pixels]);
                    for (d, s) in dst.iter_mut().zip(src.into_iter()) {
                        if s > *d {
                            *d = s;
                        }
                    }
                }
            }
        }
    }

    if lift_tiles.is_empty() {
        return LiftToneReport::default();
    }

    // 3. Apply the capped lift mask cleanly across all target layers.
    let mut report = LiftToneReport::default();
    for bm in targets.iter_mut() {
        if bm.is_empty() {
            continue;
        }
        let off_x = bm.offset[0].round() as i32;
        let off_y = bm.offset[1].round() as i32;
        let mut layer_changed = false;
        let keys: Vec<(i32, i32)> = bm.tiles.keys().copied().collect();
        for (tx, ty) in keys {
            let local_x0 = tx * TILE_SIZE;
            let local_y0 = ty * TILE_SIZE;
            let doc_x0 = local_x0 + off_x;
            let doc_y0 = local_y0 + off_y;

            // Quick overlap test against `lift_tiles`
            let min_ltx = doc_x0.div_euclid(TILE_SIZE);
            let max_ltx = (doc_x0 + TILE_SIZE - 1).div_euclid(TILE_SIZE);
            let min_lty = doc_y0.div_euclid(TILE_SIZE);
            let max_lty = (doc_y0 + TILE_SIZE - 1).div_euclid(TILE_SIZE);
            let mut overlaps = false;
            'probe: for lty in min_lty..=max_lty {
                for ltx in min_ltx..=max_ltx {
                    if lift_tiles.contains_key(&(ltx, lty)) {
                        overlaps = true;
                        break 'probe;
                    }
                }
            }
            if !overlaps {
                continue;
            }

            let Some(tile) = bm.tile_mut(tx, ty) else {
                continue;
            };
            for ly in 0..TILE_SIZE {
                let doc_y = doc_y0 + ly;
                let lty = doc_y.div_euclid(TILE_SIZE);
                let lly = doc_y.rem_euclid(TILE_SIZE) as usize;
                for lx in 0..TILE_SIZE {
                    let idx = ((ly * TILE_SIZE + lx) * 4) as usize;
                    let a = tile[idx + 3];
                    if a == 0 {
                        continue;
                    }
                    let doc_x = doc_x0 + lx;
                    let ltx = doc_x.div_euclid(TILE_SIZE);
                    let Some(ltile) = lift_tiles.get(&(ltx, lty)) else {
                        continue;
                    };
                    let llx = doc_x.rem_euclid(TILE_SIZE) as usize;
                    let mask_v = ltile[lly * (TILE_SIZE as usize) + llx];
                    if mask_v == 0 {
                        continue;
                    }
                    let tooth = if preserve_grain > 0.001 {
                        let g = paper_tooth(doc_x, doc_y, params.seed);
                        // Paper peaks lift readily; valleys retain graphite texture.
                        1.0 - preserve_grain * 0.65 * (1.0 - g)
                    } else {
                        1.0
                    };
                    let frac = ((mask_v as f32 / 255.0) * strength * tooth).min(max_lift);
                    if frac <= 0.001 {
                        continue;
                    }
                    let new_a = ((a as f32) * (1.0 - frac)).round().clamp(0.0, 255.0) as u8;
                    if new_a != a {
                        tile[idx + 3] = new_a;
                        if new_a == 0 {
                            tile[idx] = 0;
                            tile[idx + 1] = 0;
                            tile[idx + 2] = 0;
                        }
                        report.pixels_lifted += 1;
                        report.max_applied_lift = report.max_applied_lift.max(frac);
                        layer_changed = true;
                    }
                }
            }
        }
        if layer_changed {
            bm.prune_empty_tiles();
            report.layers_touched += 1;
        }
    }

    report
}

// =========================================================================
// 2. HATCH BLOCK (`hatch_block`) & MULTI-DIRECTION GROUPS (`hatch_groups`)
// =========================================================================

#[derive(Debug, Clone)]
pub struct HatchGradient {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub opacity_from: f32,
    pub opacity_to: f32,
}

#[derive(Debug, Clone)]
pub struct HatchBlockParams {
    pub region: RegionShape,
    pub color: Rgba8,
    /// Primary hatch direction in degrees.
    pub angle_deg: f32,
    /// Number of strokes across the block (`2..=120`). Supports both 3-4 stroke accents and 40-stroke tones.
    pub count: usize,
    /// Individual stroke width in pixels (`1.5..=48.0`).
    pub stroke_width: f32,
    /// Neighboring stroke overlap fraction `0.0..=0.92` (`0.65` fuses strokes into a continuous tonal plane).
    pub overlap: f32,
    /// Per-stroke base opacity `0.02..=1.0`.
    pub opacity: f32,
    /// Stroke edge hardness `0.08..=0.95`.
    pub hardness: f32,
    /// Paper grain `0.0..=1.0`.
    pub grain: f32,
    /// Organic boundary softness & staggered start/end jitter `0.0..=1.0`.
    pub edge_softness: f32,
    /// Number of subtle passes (`1..=5`) for layered tonal depth.
    pub passes: usize,
    /// Optional dark-to-light directional opacity ramp across the block.
    pub gradient: Option<HatchGradient>,
    pub alpha_lock: bool,
    pub seed: u32,
}

impl Default for HatchBlockParams {
    fn default() -> Self {
        Self {
            region: RegionShape::Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                radius: 0.0,
            },
            color: Rgba8::rgb(0x2B, 0x29, 0x27),
            angle_deg: -45.0,
            count: 20,
            stroke_width: 8.0,
            overlap: 0.55,
            opacity: 0.16,
            hardness: 0.42,
            grain: 0.42,
            edge_softness: 0.35,
            passes: 1,
            gradient: None,
            alpha_lock: false,
            seed: 7,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct HatchBlockReport {
    pub strokes_drawn: usize,
    pub pixels_touched: usize,
    pub bounds: [f32; 4],
}

/// Paint a directional block of individual overlapping charcoal/graphite strokes clipped smoothly
/// inside `params.region` (with organic end staggering and optional directional tone ramp).
pub fn paint_hatch_block(bitmap: &mut TiledBitmap, params: &HatchBlockParams) -> HatchBlockReport {
    let Some(bounds) = shape_bounds(&params.region) else {
        return HatchBlockReport::default();
    };
    let [bx, by, bw, bh] = bounds;
    let cx = bx + bw * 0.5;
    let cy = by + bh * 0.5;
    let diag = bw.hypot(bh).max(4.0);

    let count = params.count.clamp(1, 160);
    let stroke_width = params.stroke_width.clamp(1.2, 64.0);
    let overlap = params.overlap.clamp(0.0, 0.92);
    let base_opacity = params.opacity.clamp(0.01, 1.0);
    let hardness = params.hardness.clamp(0.08, 0.95);
    let grain = params.grain.clamp(0.0, 1.0);
    let edge_softness = params.edge_softness.clamp(0.0, 1.0);
    let passes = params.passes.clamp(1, 5);
    let feather_px = (stroke_width * 0.8 + edge_softness * 22.0).clamp(1.0, 48.0);

    // Paint strokes into a temporary local bitmap, then composite clipped against the feathered
    // region mask + gradient onto `bitmap` so edges stay crisp/soft exactly as requested.
    let mut temp = TiledBitmap {
        offset: bitmap.offset,
        tiles: Default::default(),
    };
    let mut strokes_drawn = 0usize;

    for pass in 0..passes {
        let pass_angle = params.angle_deg
            + if pass == 0 {
                0.0
            } else {
                (rand01(params.seed.wrapping_add(pass as u32 * 97)) - 0.5) * 9.0
            };
        let rad = pass_angle.to_radians();
        let dir = [rad.cos(), rad.sin()];
        let perp = [-dir[1], dir[0]];

        // Project region corners onto `perp` to find the true cross-sectional span.
        let corners = [
            [bx - cx, by - cy],
            [bx + bw - cx, by - cy],
            [bx - cx, by + bh - cy],
            [bx + bw - cx, by + bh - cy],
        ];
        let mut min_p = f32::INFINITY;
        let mut max_p = f32::NEG_INFINITY;
        for c in corners {
            let proj = c[0] * perp[0] + c[1] * perp[1];
            min_p = min_p.min(proj);
            max_p = max_p.max(proj);
        }
        let span = (max_p - min_p).max(stroke_width);
        let desired_step = (stroke_width * (1.0 - overlap)).max(0.8);
        let fitted_step = if count > 1 {
            (span / (count as f32)).min(desired_step * 1.45).max(desired_step * 0.45)
        } else {
            0.0
        };
        let total_block_span = fitted_step * (count.saturating_sub(1) as f32);
        let start_p = (min_p + max_p) * 0.5 - total_block_span * 0.5;

        let brush = BrushSettings {
            preset: BrushPresetId::CharcoalPencil,
            radius: (stroke_width * 0.5).max(0.8),
            hardness,
            opacity: (base_opacity / (passes as f32).sqrt()).clamp(0.02, 1.0),
            spacing: 0.16,
            roundness: 0.62,
            angle_deg: pass_angle + 18.0,
            grain,
            scatter: 0.04 + edge_softness * 0.05,
            taper: true,
            wet_mix: 0.0,
            hue_jitter: 0.0,
            value_jitter: 0.03,
            dry_edge: 0.25 + grain * 0.25,
            water_load: 0.0,
            pigment_depletion: 0.0,
            turn_deg: 0.0,
            watercolor: Default::default(),
            flow: Default::default(),
        };

        for i in 0..count {
            let s_id = params
                .seed
                .wrapping_mul(1_664_525)
                .wrapping_add((pass as u32) * 1013 + (i as u32) * 37 + 1);
            let jitter_p = (rand01(s_id) - 0.5) * fitted_step * (0.28 + edge_softness * 0.45);
            let p_off = start_p + (i as f32) * fitted_step + jitter_p;

            // Scan along `dir` to find actual intersection segment inside the region.
            let sample_step = (diag / 64.0).clamp(1.5, 8.0);
            let half_scan = diag * 0.55;
            let n_samples = ((half_scan * 2.0 / sample_step).ceil() as usize).clamp(8, 256);
            let mut seg_start: Option<f32> = None;
            let mut seg_end: f32 = 0.0;
            for k in 0..=n_samples {
                let along = -half_scan + (k as f32) * (half_scan * 2.0 / n_samples as f32);
                let px = cx + perp[0] * p_off + dir[0] * along;
                let py = cy + perp[1] * p_off + dir[1] * along;
                if signed_distance_shape(px, py, &params.region) <= feather_px * 0.45 {
                    if seg_start.is_none() {
                        seg_start = Some(along);
                    }
                    seg_end = along;
                }
            }
            let Some(mut a0) = seg_start else {
                continue;
            };
            let mut a1 = seg_end;
            if a1 - a0 < 1.5 {
                continue;
            }
            // Organic staggered entry/exit so ends don't line up artificially.
            let stagger = edge_softness * stroke_width * 1.15;
            a0 += (rand01(s_id.wrapping_add(11)) - 0.45) * stagger;
            a1 += (rand01(s_id.wrapping_add(23)) - 0.55) * stagger;
            if a1 - a0 < 1.5 {
                continue;
            }

            let p0 = [cx + perp[0] * p_off + dir[0] * a0, cy + perp[1] * p_off + dir[1] * a0];
            let mid_along = (a0 + a1) * 0.5;
            let bow = (rand01(s_id.wrapping_add(31)) - 0.5) * stroke_width * 0.25;
            let pm = [
                cx + perp[0] * (p_off + bow) + dir[0] * mid_along,
                cy + perp[1] * (p_off + bow) + dir[1] * mid_along,
            ];
            let p1 = [cx + perp[0] * p_off + dir[0] * a1, cy + perp[1] * p_off + dir[1] * a1];

            let mut local_brush = brush;
            local_brush.opacity = (brush.opacity
                * (0.85 + 0.30 * rand01(s_id.wrapping_add(47))))
            .clamp(0.02, 1.0);
            temp.stroke_path_with_brush(&[p0, pm, p1], &local_brush, params.color, false);
            strokes_drawn += 1;
        }
    }

    // Composite `temp` onto `bitmap` modulated by feathered region coverage & optional gradient.
    let pixels_touched = composite_masked_bitmap(
        bitmap,
        &temp,
        &params.region,
        feather_px,
        params.gradient.as_ref(),
        params.alpha_lock,
    );

    HatchBlockReport {
        strokes_drawn,
        pixels_touched,
        bounds,
    }
}

fn composite_masked_bitmap(
    dst: &mut TiledBitmap,
    src: &TiledBitmap,
    shape: &RegionShape,
    feather_px: f32,
    gradient: Option<&HatchGradient>,
    alpha_lock: bool,
) -> usize {
    let off_x = dst.offset[0];
    let off_y = dst.offset[1];
    let mut touched = 0usize;
    for (&(tx, ty), src_tile) in &src.tiles {
        if alpha_lock && !dst.tiles.contains_key(&(tx, ty)) {
            continue;
        }
        let tile_x0 = (tx * TILE_SIZE) as f32 + off_x;
        let tile_y0 = (ty * TILE_SIZE) as f32 + off_y;
        let mut scratch: Option<Vec<u8>> = None;
        let has_existing = dst.tiles.contains_key(&(tx, ty));
        let mut modified = false;
        for ly in 0..(TILE_SIZE as usize) {
            let py = tile_y0 + ly as f32 + 0.5;
            for lx in 0..(TILE_SIZE as usize) {
                let idx = (ly * (TILE_SIZE as usize) + lx) * 4;
                let sa_raw = src_tile[idx + 3];
                if sa_raw == 0 {
                    continue;
                }
                let px = tile_x0 + lx as f32 + 0.5;
                let cov = shape_coverage(px, py, shape, feather_px);
                if cov <= 0.002 {
                    continue;
                }
                let grad_mult = if let Some(g) = gradient {
                    let vx = g.to[0] - g.from[0];
                    let vy = g.to[1] - g.from[1];
                    let len_sq = (vx * vx + vy * vy).max(1e-4);
                    let t = (((px - g.from[0]) * vx + (py - g.from[1]) * vy) / len_sq).clamp(0.0, 1.0);
                    (g.opacity_from + (g.opacity_to - g.opacity_from) * t).clamp(0.0, 2.0)
                } else {
                    1.0
                };
                let sa = ((sa_raw as f32 / 255.0) * cov * grad_mult).clamp(0.0, 1.0);
                if sa <= 0.002 {
                    continue;
                }
                let dst_tile = if has_existing {
                    dst.tile_mut(tx, ty).unwrap()
                } else {
                    scratch.get_or_insert_with(|| vec![0u8; TILE_BYTES])
                };
                let da = dst_tile[idx + 3] as f32 / 255.0;
                if alpha_lock && da <= 0.004 {
                    continue;
                }
                let sr = src_tile[idx] as f32 / 255.0;
                let sg = src_tile[idx + 1] as f32 / 255.0;
                let sb = src_tile[idx + 2] as f32 / 255.0;
                let dr = dst_tile[idx] as f32 / 255.0;
                let dg = dst_tile[idx + 1] as f32 / 255.0;
                let db = dst_tile[idx + 2] as f32 / 255.0;
                if alpha_lock {
                    let eff = (sa * da).clamp(0.0, 1.0);
                    let inv = 1.0 - eff;
                    dst_tile[idx] = ((sr * eff + dr * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
                    dst_tile[idx + 1] = ((sg * eff + dg * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
                    dst_tile[idx + 2] = ((sb * eff + db * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
                } else {
                    let out_a = sa + da * (1.0 - sa);
                    if out_a > 1e-5 {
                        let inv = 1.0 / out_a;
                        dst_tile[idx] =
                            (((sr * sa + dr * da * (1.0 - sa)) * inv).clamp(0.0, 1.0) * 255.0)
                                .round() as u8;
                        dst_tile[idx + 1] =
                            (((sg * sa + dg * da * (1.0 - sa)) * inv).clamp(0.0, 1.0) * 255.0)
                                .round() as u8;
                        dst_tile[idx + 2] =
                            (((sb * sa + db * da * (1.0 - sa)) * inv).clamp(0.0, 1.0) * 255.0)
                                .round() as u8;
                        dst_tile[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
                touched += 1;
                modified = true;
            }
        }
        if !has_existing
            && modified
            && let Some(new_tile) = scratch
        {
            dst.insert_tile(tx, ty, new_tile);
        }
    }
    touched
}

// =========================================================================
// 3. SOFT SKETCH GUIDE (`sketch_guide`)
// =========================================================================

#[derive(Debug, Clone)]
pub struct SketchGuideParams {
    pub strokes: Vec<Vec<[f32; 2]>>,
    pub color: Rgba8,
    pub width: f32,
    pub softness: f32,
    pub opacity: f32,
    pub grain: f32,
    pub edge_falloff: f32,
    pub entry_pressure: f32,
    pub mid_pressure: f32,
    pub exit_pressure: f32,
}

impl Default for SketchGuideParams {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            color: Rgba8::rgb(0x6E, 0x6C, 0x68),
            width: 3.2,
            softness: 0.72,
            opacity: 0.18,
            grain: 0.35,
            edge_falloff: 0.75,
            entry_pressure: 0.25,
            mid_pressure: 0.85,
            exit_pressure: 0.20,
        }
    }
}

/// Paint soft, unobtrusive graphite construction lines that blend naturally under later shading.
pub fn paint_sketch_guide(bitmap: &mut TiledBitmap, params: &SketchGuideParams) -> usize {
    let radius = (params.width.clamp(1.0, 24.0) * 0.5).max(0.6);
    let hardness = ((1.0 - params.softness.clamp(0.1, 0.95)) * (1.0 - params.edge_falloff.clamp(0.0, 0.8) * 0.35))
        .clamp(0.08, 0.55);
    let opacity = params.opacity.clamp(0.03, 0.45);
    let grain = params.grain.clamp(0.0, 0.85);

    let brush = BrushSettings {
        preset: BrushPresetId::CharcoalPencil,
        radius,
        hardness,
        opacity,
        spacing: 0.18,
        roundness: 0.88,
        angle_deg: 20.0,
        grain,
        scatter: 0.04,
        taper: true,
        wet_mix: 0.0,
        hue_jitter: 0.0,
        value_jitter: 0.02,
        dry_edge: 0.22 + grain * 0.2,
        water_load: 0.0,
        pigment_depletion: 0.0,
        turn_deg: 0.0,
        watercolor: Default::default(),
        flow: Default::default(),
    };

    let pressure = crate::raster::PressureProfile::new(vec![
        [0.0, params.entry_pressure.clamp(0.05, 1.0) as f64],
        [0.5, params.mid_pressure.clamp(0.1, 1.0) as f64],
        [1.0, params.exit_pressure.clamp(0.05, 1.0) as f64],
    ])
    .ok();

    let mut drawn = 0usize;
    for stroke in &params.strokes {
        if stroke.len() < 2 {
            continue;
        }
        bitmap.stroke_path_with_dynamics(
            stroke,
            &brush,
            None,
            params.color,
            false,
            false,
            pressure.as_ref(),
        );
        drawn += 1;
    }
    drawn
}

// =========================================================================
// 4. ASYMMETRIC SHADOW BAND (`shadow_band`)
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowSharpSide {
    Left,
    Right,
}

#[derive(Debug, Clone)]
pub struct ShadowBandParams {
    pub points: Vec<[f32; 2]>,
    /// Base band width in pixels.
    pub width: f32,
    /// Optional per-point width overrides (interpolated along path).
    pub widths: Vec<f32>,
    /// Which side of the path is the crisp terminator edge vs. the soft fading shadow plane.
    pub sharp_side: ShadowSharpSide,
    /// Number of progressively lighter/softer parallel strokes forming the shadow band (`2..=10`).
    pub stroke_count: usize,
    pub color: Rgba8,
    pub opacity: f32,
    pub grain: f32,
    pub taper_ends: bool,
    /// Natural local disconnect strength `0.0..=0.8` along hair/eyelid seams.
    pub breakup: f32,
    pub alpha_lock: bool,
    pub seed: u32,
}

impl Default for ShadowBandParams {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            width: 14.0,
            widths: Vec::new(),
            sharp_side: ShadowSharpSide::Left,
            stroke_count: 4,
            color: Rgba8::rgb(0x28, 0x26, 0x24),
            opacity: 0.34,
            grain: 0.42,
            taper_ends: true,
            breakup: 0.12,
            alpha_lock: false,
            seed: 29,
        }
    }
}

/// Paint an asymmetric shadow plane along `params.points`: crisp terminator on `sharp_side`,
/// stepping out into 3-5 progressively softer, lighter charcoal strokes on the opposite side.
pub fn paint_shadow_band(bitmap: &mut TiledBitmap, params: &ShadowBandParams) -> usize {
    if params.points.len() < 2 {
        return 0;
    }
    let samples = resample_polyline(&params.points, 3.0);
    if samples.len() < 2 {
        return 0;
    }
    let base_w = params.width.clamp(2.0, 96.0);
    let n_strokes = params.stroke_count.clamp(2, 10);
    let base_opacity = params.opacity.clamp(0.03, 0.95);
    let grain = params.grain.clamp(0.0, 1.0);
    let breakup = params.breakup.clamp(0.0, 0.8);
    // Outward normal pointing from sharp side toward the soft diffusing side.
    let side_sign = match params.sharp_side {
        ShadowSharpSide::Left => 1.0f32,
        ShadowSharpSide::Right => -1.0f32,
    };

    let mut strokes_drawn = 0usize;
    for s in 0..n_strokes {
        let frac = s as f32 / (n_strokes - 1) as f32; // 0.0 = sharp edge, 1.0 = soft outer edge
        // Progressive drop in hardness & opacity as strokes step into the soft side.
        let hardness = (0.72 - frac * 0.56).clamp(0.10, 0.78);
        let stroke_op = (base_opacity * (1.0 - frac * 0.68)).clamp(0.02, 0.90);
        let radius_scale = 0.24 + frac * 0.28;

        let mut offset_pts: Vec<[f32; 2]> = Vec::with_capacity(samples.len());
        let mut pressures: Vec<f64> = Vec::with_capacity(samples.len());
        for (i, (pos, t, tang)) in samples.iter().enumerate() {
            let w_here = if params.widths.len() >= 2 {
                let fidx = t * (params.widths.len() - 1) as f32;
                let lo = (fidx.floor() as usize).min(params.widths.len() - 2);
                let lt = fidx - lo as f32;
                (params.widths[lo] + (params.widths[lo + 1] - params.widths[lo]) * lt).clamp(1.5, 120.0)
            } else {
                base_w
            };
            let taper = if params.taper_ends {
                smoothstep(0.0, 0.14, *t) * smoothstep(0.0, 0.14, 1.0 - *t)
            } else {
                1.0
            };
            // Normal pointing toward soft side (`[-tang.y, tang.x]` is left; flip by `side_sign`).
            let nx = tang[1] * side_sign;
            let ny = -tang[0] * side_sign;
            let shift = (frac * 0.82) * w_here * (0.45 + 0.55 * taper);
            let jitter = (rand01(params.seed.wrapping_add((s * 997 + i * 13) as u32)) - 0.5) * 0.9;
            offset_pts.push([pos[0] + nx * (shift + jitter), pos[1] + ny * (shift + jitter)]);

            let mut p = (0.25 + 0.75 * taper) * (1.0 - frac * 0.25);
            if breakup > 0.01 {
                let wave = (t * 17.0 + s as f32 * 2.3).sin() * 0.5 + 0.5;
                if wave < breakup * 0.55 {
                    p *= 0.12;
                }
            }
            pressures.push(p.clamp(0.04, 1.0) as f64);
        }

        let brush = BrushSettings {
            preset: BrushPresetId::CharcoalPencil,
            radius: (base_w * radius_scale).clamp(1.0, 36.0),
            hardness,
            opacity: stroke_op,
            spacing: 0.16,
            roundness: 0.65,
            angle_deg: 0.0,
            grain,
            scatter: 0.03 + frac * 0.05,
            taper: params.taper_ends,
            wet_mix: 0.0,
            hue_jitter: 0.0,
            value_jitter: 0.02,
            dry_edge: 0.22 + frac * 0.25,
            water_load: 0.0,
            pigment_depletion: 0.0,
            turn_deg: 0.0,
            watercolor: Default::default(),
            flow: Default::default(),
        };
        let profile = crate::raster::PressureProfile::from_points(&offset_pts, &pressures).ok();
        bitmap.stroke_path_with_dynamics(
            &offset_pts,
            &brush,
            None,
            params.color,
            false,
            params.alpha_lock,
            profile.as_ref(),
        );
        strokes_drawn += 1;
    }
    strokes_drawn
}

// =========================================================================
// 5. BLENDING STUMP / TORTILLON (`blend_tone`)
// =========================================================================

#[derive(Debug, Clone)]
pub struct BlendToneParams {
    pub strokes: Vec<Vec<[f32; 2]>>,
    pub radius: f32,
    /// Blending strength `0.05..=0.90` (how strongly graphite redistributes).
    pub strength: f32,
    /// Pigment carry `0.10..=0.90` (how far dark graphite drags along stroke direction).
    pub carry: f32,
    /// Paper grain & partial hatch preservation `0.0..=1.0`.
    pub preserve_grain: f32,
    /// Optional boundary polygon that blending refuses to cross.
    pub clip_polygon: Option<Vec<[f32; 2]>>,
    pub alpha_lock: bool,
    pub seed: u32,
}

impl Default for BlendToneParams {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            radius: 16.0,
            strength: 0.42,
            carry: 0.55,
            preserve_grain: 0.45,
            clip_polygon: None,
            alpha_lock: false,
            seed: 53,
        }
    }
}

/// Redistribute existing graphite along stroke paths (tortillon / 纸擦笔) while preserving
/// paper tooth and refusing to cross optional form boundaries (`clip_polygon` / `alpha_lock`).
pub fn blend_tone(bitmap: &mut TiledBitmap, params: &BlendToneParams) -> usize {
    if bitmap.is_empty() || params.strokes.is_empty() {
        return 0;
    }
    let radius = params.radius.clamp(3.0, 96.0);
    let strength = params.strength.clamp(0.05, 0.90);
    let carry = params.carry.clamp(0.10, 0.90);
    let preserve_grain = params.preserve_grain.clamp(0.0, 1.0);
    let step = (radius * 0.30).clamp(2.0, 12.0);
    let off_x = bitmap.offset[0];
    let off_y = bitmap.offset[1];
    let mut pixels_blended = 0usize;

    for stroke in &params.strokes {
        let samples = resample_polyline(stroke, step);
        if samples.len() < 2 {
            continue;
        }
        // Running pigment reservoir carried by the paper stump tip `[r, g, b, a]` in 0..1.
        let mut tip = sample_disc_avg(bitmap, samples[0].0, radius * 0.65, params.clip_polygon.as_deref());
        for (pos, t, _) in samples.into_iter().skip(1) {
            let local_avg = sample_disc_avg(bitmap, pos, radius * 0.65, params.clip_polygon.as_deref());
            // Mix carried graphite with local graphite underneath the stump.
            tip[0] = tip[0] * carry + local_avg[0] * (1.0 - carry);
            tip[1] = tip[1] * carry + local_avg[1] * (1.0 - carry);
            tip[2] = tip[2] * carry + local_avg[2] * (1.0 - carry);
            tip[3] = tip[3] * carry + local_avg[3] * (1.0 - carry);
            if tip[3] <= 0.004 && local_avg[3] <= 0.004 {
                continue;
            }
            let taper = smoothstep(0.0, 0.12, t) * smoothstep(0.0, 0.12, 1.0 - t);
            let min_x = (pos[0] - off_x - radius).floor() as i32;
            let max_x = (pos[0] - off_x + radius).ceil() as i32;
            let min_y = (pos[1] - off_y - radius).floor() as i32;
            let max_y = (pos[1] - off_y + radius).ceil() as i32;
            let min_tx = min_x.div_euclid(TILE_SIZE);
            let max_tx = max_x.div_euclid(TILE_SIZE);
            let min_ty = min_y.div_euclid(TILE_SIZE);
            let max_ty = max_y.div_euclid(TILE_SIZE);
            for ty in min_ty..=max_ty {
                for tx in min_tx..=max_tx {
                    if params.alpha_lock && !bitmap.tiles.contains_key(&(tx, ty)) {
                        continue;
                    }
                    let tile = if params.alpha_lock {
                        let Some(t) = bitmap.tile_mut(tx, ty) else {
                            continue;
                        };
                        t
                    } else {
                        bitmap.tile_or_insert_mut(tx, ty)
                    };
                    let tx0 = tx * TILE_SIZE;
                    let ty0 = ty * TILE_SIZE;
                    let lx0 = (min_x - tx0).max(0);
                    let lx1 = (max_x - tx0).min(TILE_SIZE - 1);
                    let ly0 = (min_y - ty0).max(0);
                    let ly1 = (max_y - ty0).min(TILE_SIZE - 1);
                    for ly in ly0..=ly1 {
                        let gy = ty0 + ly;
                        let py = gy as f32 + off_y + 0.5;
                        for lx in lx0..=lx1 {
                            let gx = tx0 + lx;
                            let px = gx as f32 + off_x + 0.5;
                            let d = (px - pos[0]).hypot(py - pos[1]);
                            if d >= radius {
                                continue;
                            }
                            if let Some(poly) = &params.clip_polygon
                                && !point_in_polygon(px, py, poly)
                            {
                                continue;
                            }
                            let idx = ((ly * TILE_SIZE + lx) * 4) as usize;
                            let da = tile[idx + 3] as f32 / 255.0;
                            if params.alpha_lock && da <= 0.004 {
                                continue;
                            }
                            let falloff = 1.0 - smoothstep(radius * 0.15, radius, d);
                            let grain_mod = if preserve_grain > 0.001 {
                                let tooth = paper_tooth(gx, gy, params.seed);
                                1.0 - preserve_grain * 0.55 * (1.0 - tooth)
                            } else {
                                1.0
                            };
                            let blend = (falloff * strength * (0.35 + 0.65 * taper) * grain_mod)
                                .clamp(0.0, 0.75);
                            if blend <= 0.002 {
                                continue;
                            }
                            let dr = tile[idx] as f32 / 255.0;
                            let dg = tile[idx + 1] as f32 / 255.0;
                            let db = tile[idx + 2] as f32 / 255.0;
                            let new_a = if params.alpha_lock {
                                da
                            } else {
                                da * (1.0 - blend) + tip[3] * blend
                            };
                            if new_a > 1e-4 {
                                let w_old = da * (1.0 - blend);
                                let w_new = tip[3] * blend;
                                let denom = (w_old + w_new).max(1e-5);
                                tile[idx] = (((dr * w_old + tip[0] * w_new) / denom)
                                    .clamp(0.0, 1.0)
                                    * 255.0)
                                    .round() as u8;
                                tile[idx + 1] = (((dg * w_old + tip[1] * w_new) / denom)
                                    .clamp(0.0, 1.0)
                                    * 255.0)
                                    .round() as u8;
                                tile[idx + 2] = (((db * w_old + tip[2] * w_new) / denom)
                                    .clamp(0.0, 1.0)
                                    * 255.0)
                                    .round() as u8;
                                tile[idx + 3] = (new_a.clamp(0.0, 1.0) * 255.0).round() as u8;
                                pixels_blended += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    bitmap.prune_empty_tiles();
    pixels_blended
}

fn sample_disc_avg(
    bitmap: &TiledBitmap,
    pos: [f32; 2],
    radius: f32,
    clip_polygon: Option<&[[f32; 2]]>,
) -> [f32; 4] {
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;
    let mut sum_a = 0.0f32;
    let mut count = 0.0f32;
    let step = (radius * 0.45).clamp(2.0, 8.0);
    let r_i = (radius / step).ceil() as i32;
    let off_x = bitmap.offset[0];
    let off_y = bitmap.offset[1];
    for dy in -r_i..=r_i {
        for dx in -r_i..=r_i {
            let px = pos[0] + dx as f32 * step;
            let py = pos[1] + dy as f32 * step;
            if (px - pos[0]).hypot(py - pos[1]) > radius {
                continue;
            }
            if let Some(poly) = clip_polygon
                && !point_in_polygon(px, py, poly)
            {
                continue;
            }
            let gx = (px - off_x).floor() as i32;
            let gy = (py - off_y).floor() as i32;
            let tx = gx.div_euclid(TILE_SIZE);
            let ty = gy.div_euclid(TILE_SIZE);
            count += 1.0;
            if let Some(tile) = bitmap.tiles.get(&(tx, ty)) {
                let lx = gx.rem_euclid(TILE_SIZE) as usize;
                let ly = gy.rem_euclid(TILE_SIZE) as usize;
                let idx = (ly * (TILE_SIZE as usize) + lx) * 4;
                let a = tile[idx + 3] as f32 / 255.0;
                sum_r += (tile[idx] as f32 / 255.0) * a;
                sum_g += (tile[idx + 1] as f32 / 255.0) * a;
                sum_b += (tile[idx + 2] as f32 / 255.0) * a;
                sum_a += a;
            }
        }
    }
    if count < 1.0 || sum_a <= 1e-4 {
        return [0.0; 4];
    }
    [
        (sum_r / sum_a).clamp(0.0, 1.0),
        (sum_g / sum_a).clamp(0.0, 1.0),
        (sum_b / sum_a).clamp(0.0, 1.0),
        (sum_a / count).clamp(0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lift_tone_caps_single_pass_reduction_and_supports_multi_layer_groups() {
        let mut layer_a = TiledBitmap::new();
        let mut layer_b = TiledBitmap::new();
        let solid = HatchBlockParams {
            region: RegionShape::Rect {
                x: 20.0,
                y: 20.0,
                width: 80.0,
                height: 80.0,
                radius: 0.0,
            },
            color: Rgba8::rgb(35, 33, 32),
            angle_deg: 60.0,
            count: 28,
            stroke_width: 10.0,
            overlap: 0.72,
            opacity: 0.65,
            hardness: 0.6,
            grain: 0.2,
            edge_softness: 0.1,
            passes: 2,
            ..Default::default()
        };
        paint_hatch_block(&mut layer_a, &solid);
        paint_hatch_block(&mut layer_b, &solid);
        let before_a = layer_a.alpha_at(60.0, 60.0);
        let before_b = layer_b.alpha_at(60.0, 60.0);
        assert!(before_a > 120 && before_b > 120);

        // Hover back-and-forth 5 times inside ONE stroke — max_lift must prevent punching a white hole!
        let mut targets = [&mut layer_a, &mut layer_b];
        let rep = lift_tone(
            &mut targets,
            &LiftToneParams {
                strokes: vec![vec![
                    [40.0, 60.0],
                    [80.0, 60.0],
                    [40.0, 60.0],
                    [80.0, 60.0],
                    [60.0, 60.0],
                ]],
                radius: 22.0,
                softness: 0.85,
                strength: 0.25,
                max_lift: 0.25,
                preserve_grain: 0.3,
                taper_ends: false,
                ..Default::default()
            },
        );
        assert_eq!(rep.layers_touched, 2);
        assert!(rep.max_applied_lift <= 0.251);
        let after_a = layer_a.alpha_at(60.0, 60.0);
        let after_b = layer_b.alpha_at(60.0, 60.0);
        assert!(after_a < before_a && after_a >= (before_a as f32 * 0.70) as u8);
        assert!(after_b < before_b && after_b >= (before_b as f32 * 0.70) as u8);
    }

    #[test]
    fn sketch_guide_shadow_band_and_blend_tone_work_cleanly() {
        let mut guide = TiledBitmap::new();
        let n = paint_sketch_guide(
            &mut guide,
            &SketchGuideParams {
                strokes: vec![vec![[10.0, 20.0], [90.0, 24.0]]],
                ..Default::default()
            },
        );
        assert_eq!(n, 1);
        let guide_a = guide.alpha_at(50.0, 22.0);
        assert!(guide_a > 0 && guide_a < 130, "guide line should stay subtle, got {guide_a}");

        let mut shadow = TiledBitmap::new();
        let sn = paint_shadow_band(
            &mut shadow,
            &ShadowBandParams {
                points: vec![[20.0, 60.0], [120.0, 60.0]],
                width: 18.0,
                sharp_side: ShadowSharpSide::Left,
                stroke_count: 4,
                opacity: 0.45,
                ..Default::default()
            },
        );
        assert_eq!(sn, 4);
        assert!(!shadow.is_empty());

        // Blend dark shadow downward while clipping strictly inside a box.
        let blended = blend_tone(
            &mut shadow,
            &BlendToneParams {
                strokes: vec![vec![[70.0, 58.0], [70.0, 86.0]]],
                radius: 14.0,
                strength: 0.55,
                carry: 0.70,
                clip_polygon: Some(vec![[10.0, 40.0], [130.0, 40.0], [130.0, 90.0], [10.0, 90.0]]),
                ..Default::default()
            },
        );
        assert!(blended > 20);
        assert_eq!(shadow.alpha_at(70.0, 96.0), 0, "blend must not cross clip_polygon");
    }
}
