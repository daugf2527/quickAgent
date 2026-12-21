//! AI-native art-block / tonal-region / procedural-hatching rendering primitives.
//!
//! Instead of forcing an AI agent to burn attention plotting thousands of individual
//! low-level brush coordinates, `paint_region` renders an entire semantic art block
//! (shadow map, Notan mass, directional charcoal hatching, 3D sphere form shading,
//! watercolor wash, rim light, emissive bloom, or soft kneaded-eraser highlight)
//! directly into a sparse `TiledBitmap` with authentic paper tooth and `alpha_lock`.

use crate::brush_pack::BrushTipMask;
use crate::model::Rgba8;
use crate::raster::{TILE_SIZE, TiledBitmap};

const TILE_BYTES: usize = (TILE_SIZE as usize) * (TILE_SIZE as usize) * 4;

#[derive(Debug, Clone)]
pub enum RegionShape {
    Polygon {
        points: Vec<[f32; 2]>,
        /// Optional interior cutouts (e.g. bright face inside dark hair silhouette,
        /// sclera inside dark lashes, teeth inside lips) with exact SDF anti-aliasing.
        holes: Vec<Vec<[f32; 2]>>,
        /// Chaikin corner-cutting curve smoothing (`0.0` = sharp polygonal facets,
        /// `0.5` = softly rounded corners, `1.0` = smooth organic C¹ B-spline curve).
        smooth: f32,
    },
    Ellipse {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        rotation_deg: f32,
    },
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
    },
    /// Curved ribbon around a polyline — ideal for core shadow bands, rim lights,
    /// cast-shadow rims, table horizons, and anatomical crevice occlusion.
    Band {
        points: Vec<[f32; 2]>,
        width: f32,
        taper_ends: bool,
        /// Open Chaikin curve smoothing (`0.0` = straight segments, `0.0..=1.0` = organic curve).
        smooth: f32,
    },
}

#[derive(Debug, Clone)]
pub enum RegionShading {
    Flat {
        color: Rgba8,
        opacity: f32,
    },
    Linear {
        from: [f32; 2],
        to: [f32; 2],
        color_from: Rgba8,
        color_to: Rgba8,
        opacity_from: f32,
        opacity_to: f32,
    },
    Radial {
        center: [f32; 2],
        radius: f32,
        color_inner: Rgba8,
        color_outer: Rgba8,
        opacity_inner: f32,
        opacity_outer: f32,
        falloff: f32,
    },
    /// Physically-informed 3D ellipsoid form shading with highlight falloff,
    /// midtone graduation, core-shadow terminator peak, and subtle dark-side bounce light.
    SphereForm {
        center: [f32; 2],
        rx: f32,
        ry: f32,
        light_dir: [f32; 3],
        midtone_color: Rgba8,
        core_shadow_color: Rgba8,
        reflected_color: Option<Rgba8>,
        opacity: f32,
        terminator_pos: f32,
        reflected_strength: f32,
    },
}

#[derive(Debug, Clone)]
pub enum RegionStyle {
    /// Smooth grainy charcoal / chamois tonal mass with authentic paper tooth.
    CharcoalTone { grain: f32 },
    /// Value-driven directional charcoal hatching with automatic ~30° cross-hatching
    /// in darker areas (produces an entire hand-hatched shadow/form block in one call).
    CharcoalHatch {
        angle_deg: f32,
        cross_angle_deg: Option<f32>,
        spacing: f32,
        stroke_width: f32,
        cross_threshold: f32,
        grain: f32,
    },
    /// Translucent watercolor glaze with granulation and classic wet-edge pigment pooling.
    WatercolorWash { grain: f32, wet_edge: f32 },
    /// Directional oil/gouache impasto color block with hog-bristle strokes,
    /// warm-cool chromatic variation, and dry-brush broken edges ("一边实一边飞白").
    ImpastoBlock {
        angle_deg: f32,
        bristle_scale: f32,
        hue_jitter: f32,
        dry_edge: f32,
        grain: f32,
    },
    /// Three-layer emissive light: white-hot core -> saturated inner halo -> wide soft bloom.
    GlowBloom { core_boost: f32 },
    /// Feathered kneaded-eraser lift (removes alpha cleanly with subtle paper tooth).
    SoftErase { grain: f32 },
}

#[derive(Debug, Clone)]
pub struct DirectionalFade {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub start_opacity: f32,
    pub end_opacity: f32,
}

#[derive(Debug, Clone)]
pub struct RegionPaintParams {
    pub shape: RegionShape,
    pub shading: RegionShading,
    pub style: RegionStyle,
    /// Boundary feathering radius in pixels (`0` = crisp cut, `12..48` = soft atmospheric edge).
    pub feather_px: f32,
    /// Optional directional fade (e.g., `近实远虚` cast shadow or `中段实两端虚` transition).
    pub fade: Option<DirectionalFade>,
    pub alpha_lock: bool,
    pub seed: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct RegionPaintReport {
    pub pixels_touched: usize,
    pub bounds: [f32; 4],
}

/// Chaikin corner-cutting curve smoothing for closed polygons ("方中求圆").
/// Strictly convex-hull preserving — never overshoots or self-intersects at sharp corners.
pub fn smooth_closed_polygon(pts: &[[f32; 2]], smooth: f32) -> Vec<[f32; 2]> {
    let s = smooth.clamp(0.0, 1.0);
    if s <= 0.01 || pts.len() < 3 {
        return pts.to_vec();
    }
    let passes = if s > 0.72 {
        3
    } else if s > 0.35 {
        2
    } else {
        1
    };
    let mut cur = pts.to_vec();
    for pass in 0..passes {
        if cur.len() >= 240 {
            break;
        }
        let ratio = if pass == 0 { 0.25 * s } else { 0.25 };
        let inv = 1.0 - ratio;
        let n = cur.len();
        let mut next = Vec::with_capacity(n * 2);
        for i in 0..n {
            let a = cur[i];
            let b = cur[(i + 1) % n];
            next.push([a[0] * inv + b[0] * ratio, a[1] * inv + b[1] * ratio]);
            next.push([a[0] * ratio + b[0] * inv, a[1] * ratio + b[1] * inv]);
        }
        cur = next;
    }
    cur
}

/// Open Chaikin corner-cutting for polylines (pins start & end points).
pub fn smooth_open_polyline(pts: &[[f32; 2]], smooth: f32) -> Vec<[f32; 2]> {
    let s = smooth.clamp(0.0, 1.0);
    if s <= 0.01 || pts.len() < 3 {
        return pts.to_vec();
    }
    let passes = if s > 0.72 {
        3
    } else if s > 0.35 {
        2
    } else {
        1
    };
    let mut cur = pts.to_vec();
    for pass in 0..passes {
        if cur.len() >= 180 {
            break;
        }
        let ratio = if pass == 0 { 0.25 * s } else { 0.25 };
        let inv = 1.0 - ratio;
        let mut next = Vec::with_capacity(cur.len() * 2);
        next.push(cur[0]);
        for w in cur.windows(2) {
            let a = w[0];
            let b = w[1];
            next.push([a[0] * inv + b[0] * ratio, a[1] * inv + b[1] * ratio]);
            next.push([a[0] * ratio + b[0] * inv, a[1] * ratio + b[1] * inv]);
        }
        next.push(*cur.last().unwrap());
        cur = next;
    }
    cur
}

fn points_bounds(pts: &[[f32; 2]]) -> Option<[f32; 4]> {
    if pts.is_empty() {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in pts {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    Some([min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0)])
}

enum PreparedShape {
    Polygon {
        outer: Vec<[f32; 2]>,
        holes: Vec<(Vec<[f32; 2]>, [f32; 4])>,
    },
    Ellipse {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        rotation_deg: f32,
    },
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
    },
    Band {
        points: Vec<[f32; 2]>,
        width: f32,
        taper_ends: bool,
    },
}

impl RegionShape {
    fn prepare(&self) -> PreparedShape {
        match self {
            Self::Polygon {
                points,
                holes,
                smooth,
            } => {
                let outer = smooth_closed_polygon(points, *smooth);
                let resolved_holes = holes
                    .iter()
                    .filter(|h| h.len() >= 3)
                    .filter_map(|h| {
                        let sh = smooth_closed_polygon(h, *smooth);
                        let b = points_bounds(&sh)?;
                        Some((sh, b))
                    })
                    .collect();
                PreparedShape::Polygon {
                    outer,
                    holes: resolved_holes,
                }
            }
            Self::Ellipse {
                cx,
                cy,
                rx,
                ry,
                rotation_deg,
            } => PreparedShape::Ellipse {
                cx: *cx,
                cy: *cy,
                rx: *rx,
                ry: *ry,
                rotation_deg: *rotation_deg,
            },
            Self::Rect {
                x,
                y,
                width,
                height,
                radius,
            } => PreparedShape::Rect {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
                radius: *radius,
            },
            Self::Band {
                points,
                width,
                taper_ends,
                smooth,
            } => PreparedShape::Band {
                points: smooth_open_polyline(points, *smooth),
                width: *width,
                taper_ends: *taper_ends,
            },
        }
    }
}

impl PreparedShape {
    fn bounds(&self) -> Option<[f32; 4]> {
        match self {
            Self::Polygon { outer, .. } => {
                if outer.len() < 3 {
                    return None;
                }
                points_bounds(outer)
            }
            Self::Ellipse {
                cx,
                cy,
                rx,
                ry,
                rotation_deg,
            } => {
                let rx = rx.abs().max(0.5);
                let ry = ry.abs().max(0.5);
                let rad = rotation_deg.to_radians();
                let c = rad.cos();
                let s = rad.sin();
                let ex = (rx * c).hypot(ry * s);
                let ey = (rx * s).hypot(ry * c);
                Some([cx - ex, cy - ey, ex * 2.0, ey * 2.0])
            }
            Self::Rect {
                x,
                y,
                width,
                height,
                ..
            } => {
                if *width <= 0.0 || *height <= 0.0 {
                    return None;
                }
                Some([*x, *y, *width, *height])
            }
            Self::Band { points, width, .. } => {
                if points.len() < 2 {
                    return None;
                }
                let half = (width.abs() * 0.5).max(1.0);
                let mut min_x = f32::INFINITY;
                let mut min_y = f32::INFINITY;
                let mut max_x = f32::NEG_INFINITY;
                let mut max_y = f32::NEG_INFINITY;
                for p in points {
                    min_x = min_x.min(p[0] - half);
                    min_y = min_y.min(p[1] - half);
                    max_x = max_x.max(p[0] + half);
                    max_y = max_y.max(p[1] + half);
                }
                Some([min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0)])
            }
        }
    }

    /// Returns `(signed_distance, along_t)`:
    /// `signed_distance < 0` is inside the shape, `> 0` is outside.
    /// For `Band`, `along_t` is `Some(0..=1)` along the polyline length for end-tapering.
    fn sdf_and_t(&self, px: f32, py: f32, feather: f32) -> (f32, Option<f32>) {
        match self {
            Self::Polygon { outer, holes } => {
                let mut d = signed_dist_polygon(px, py, outer);
                if d <= feather + 1.0 && !holes.is_empty() {
                    let pad = feather + 2.0;
                    for (hole_pts, hb) in holes {
                        if px >= hb[0] - pad
                            && px <= hb[0] + hb[2] + pad
                            && py >= hb[1] - pad
                            && py <= hb[1] + hb[3] + pad
                        {
                            let dh = signed_dist_polygon(px, py, hole_pts);
                            d = d.max(-dh);
                        }
                    }
                }
                (d, None)
            }
            Self::Ellipse {
                cx,
                cy,
                rx,
                ry,
                rotation_deg,
            } => {
                let rx = rx.abs().max(0.5);
                let ry = ry.abs().max(0.5);
                let rad = (-rotation_deg).to_radians();
                let dx = px - *cx;
                let dy = py - *cy;
                let lx = dx * rad.cos() - dy * rad.sin();
                let ly = dx * rad.sin() + dy * rad.cos();
                let nx = lx / rx;
                let ny = ly / ry;
                let norm = nx.hypot(ny);
                // Gradient-normalized elliptical distance (accurate near boundary even for eccentric ellipses).
                let d = if norm < 1e-5 {
                    -rx.min(ry)
                } else {
                    let gx = lx / (rx * rx);
                    let gy = ly / (ry * ry);
                    let g_len = gx.hypot(gy).max(1e-5);
                    (norm - 1.0) * norm / g_len
                };
                (d, None)
            }
            Self::Rect {
                x,
                y,
                width,
                height,
                radius,
            } => {
                let hx = width * 0.5;
                let hy = height * 0.5;
                let r = radius.clamp(0.0, hx.min(hy));
                let cx = x + hx;
                let cy = y + hy;
                let qx = (px - cx).abs() - (hx - r);
                let qy = (py - cy).abs() - (hy - r);
                let outside = qx.max(0.0).hypot(qy.max(0.0));
                let inside = qx.max(qy).min(0.0);
                (outside + inside - r, None)
            }
            Self::Band { points, width, .. } => {
                let half = (width.abs() * 0.5).max(0.75);
                let (dist, t) = polyline_dist_and_t(px, py, points);
                (dist - half, Some(t))
            }
        }
    }
}

fn signed_dist_polygon(px: f32, py: f32, pts: &[[f32; 2]]) -> f32 {
    let n = pts.len();
    if n < 3 {
        return f32::INFINITY;
    }
    let mut min_d2 = f32::INFINITY;
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let ax = pts[j][0];
        let ay = pts[j][1];
        let bx = pts[i][0];
        let by = pts[i][1];
        let ex = bx - ax;
        let ey = by - ay;
        let len2 = ex * ex + ey * ey;
        let t = if len2 > 1e-6 {
            (((px - ax) * ex + (py - ay) * ey) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dx = px - (ax + ex * t);
        let dy = py - (ay + ey * t);
        let d2 = dx * dx + dy * dy;
        if d2 < min_d2 {
            min_d2 = d2;
        }
        let cond = (ay > py) != (by > py);
        if cond {
            let x_int = ax + (py - ay) * (bx - ax) / (by - ay);
            if px < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    let d = min_d2.sqrt();
    if inside { -d } else { d }
}

fn polyline_dist_and_t(px: f32, py: f32, pts: &[[f32; 2]]) -> (f32, f32) {
    let mut total_len = 0.0f32;
    for w in pts.windows(2) {
        total_len += (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
    }
    let total_len = total_len.max(1e-4);
    let mut best_d2 = f32::INFINITY;
    let mut best_along = 0.0f32;
    let mut acc = 0.0f32;
    for w in pts.windows(2) {
        let ax = w[0][0];
        let ay = w[0][1];
        let bx = w[1][0];
        let by = w[1][1];
        let ex = bx - ax;
        let ey = by - ay;
        let len = ex.hypot(ey);
        let len2 = len * len;
        let local_t = if len2 > 1e-6 {
            (((px - ax) * ex + (py - ay) * ey) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dx = px - (ax + ex * local_t);
        let dy = py - (ay + ey * local_t);
        let d2 = dx * dx + dy * dy;
        if d2 < best_d2 {
            best_d2 = d2;
            best_along = (acc + len * local_t) / total_len;
        }
        acc += len;
    }
    (best_d2.sqrt(), best_along.clamp(0.0, 1.0))
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp_color(a: Rgba8, b: Rgba8, t: f32) -> Rgba8 {
    let t = t.clamp(0.0, 1.0);
    Rgba8::new(
        (a.r as f32 + (b.r as f32 - a.r as f32) * t).round().clamp(0.0, 255.0) as u8,
        (a.g as f32 + (b.g as f32 - a.g as f32) * t).round().clamp(0.0, 255.0) as u8,
        (a.b as f32 + (b.b as f32 - a.b as f32) * t).round().clamp(0.0, 255.0) as u8,
        (a.a as f32 + (b.a as f32 - a.a as f32) * t).round().clamp(0.0, 255.0) as u8,
    )
}

#[inline]
fn hash2d(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393)
        ^ (y as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xFFFF) as f32 / 65535.0
}

#[inline]
fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash2d(ix, iy, seed);
    let b = hash2d(ix + 1, iy, seed);
    let c = hash2d(ix, iy + 1, seed);
    let d = hash2d(ix + 1, iy + 1, seed);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uy
}

/// Multi-octave cold-press sketch paper tooth (`0.0..=1.0`).
#[inline]
fn paper_tooth(x: f32, y: f32, seed: u32, paper: Option<&BrushTipMask>) -> f32 {
    if let Some(tex) = paper
        && tex.width > 0
        && tex.height > 0
    {
        let u = (x * 0.45).rem_euclid(tex.width as f32) / tex.width as f32;
        let v = (y * 0.45).rem_euclid(tex.height as f32) / tex.height as f32;
        let sampled = tex.sample_uv(u, v);
        let fine = value_noise(x * 0.55, y * 0.55, seed ^ 0xA511);
        return (sampled * 0.72 + fine * 0.28).clamp(0.0, 1.0);
    }
    let coarse = value_noise(x * 0.14, y * 0.14, seed);
    let mid = value_noise(x * 0.42, y * 0.42, seed ^ 0x51F3);
    let fine = hash2d(x.floor() as i32, y.floor() as i32, seed ^ 0x9E37);
    (coarse * 0.45 + mid * 0.35 + fine * 0.20).clamp(0.0, 1.0)
}

/// Evaluate directional charcoal hatch density at `(px, py)` for a given `angle_deg`.
#[inline]
fn charcoal_hatch_pass(
    px: f32,
    py: f32,
    angle_deg: f32,
    spacing: f32,
    stroke_width: f32,
    intensity: f32,
    seed: u32,
) -> f32 {
    let rad = angle_deg.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    // `u` runs along the pencil stroke; `v` runs perpendicular across parallel strokes.
    let u = px * cos_a + py * sin_a;
    let v = -px * sin_a + py * cos_a;
    let spacing = spacing.clamp(1.6, 28.0);
    // Subtle organic hand-wobble perpendicular to stroke direction.
    let wobble = (value_noise(u * 0.025, v * 0.04, seed) - 0.5) * spacing * 0.42;
    let v_shifted = v + wobble;
    let line_id = (v_shifted / spacing).floor() as i32;
    let local_v = (v_shifted / spacing - line_id as f32 - 0.5).abs() * spacing;
    // Slight per-line thickness & pressure variation so hatching feels hand-drawn, never mechanical.
    let line_var = hash2d(line_id, 17, seed ^ 0x3C6E);
    let half_w = (stroke_width * 0.5 * (0.68 + 0.55 * line_var)).clamp(0.35, spacing * 0.65);
    let stroke_profile = smoothstep(half_w + 0.65, (half_w - 0.45).max(0.0), local_v);
    if stroke_profile <= 0.001 {
        return 0.0;
    }
    // Natural start/stop stroke rhythm along `u` (long flowing strokes, not infinite laser lines).
    let seg_len = 52.0 + line_var * 76.0;
    let seg_phase = (u + line_var * 97.0).rem_euclid(seg_len) / seg_len;
    let seg_taper = (smoothstep(0.0, 0.14, seg_phase) * smoothstep(1.0, 0.86, seg_phase)).max(0.35);
    let along_grain = 0.55 + 0.45 * value_noise(u * 0.18, line_id as f32 * 1.7, seed ^ 0x7711);
    // Sparse lines drop out cleanly in very light areas so tonal density scales organically.
    let line_threshold = (1.0 - intensity).clamp(0.0, 0.92) * 0.65;
    let visibility = smoothstep(line_threshold - 0.12, line_threshold + 0.18, line_var);
    (stroke_profile * seg_taper * along_grain * visibility).clamp(0.0, 1.0)
}

fn eval_shading(shading: &RegionShading, px: f32, py: f32) -> (Rgba8, f32) {
    match shading {
        RegionShading::Flat { color, opacity } => (*color, opacity.clamp(0.0, 1.0)),
        RegionShading::Linear {
            from,
            to,
            color_from,
            color_to,
            opacity_from,
            opacity_to,
        } => {
            let dx = to[0] - from[0];
            let dy = to[1] - from[1];
            let len2 = (dx * dx + dy * dy).max(1e-4);
            let t = (((px - from[0]) * dx + (py - from[1]) * dy) / len2).clamp(0.0, 1.0);
            let col = lerp_color(*color_from, *color_to, t);
            let op = (*opacity_from + (*opacity_to - *opacity_from) * t).clamp(0.0, 1.0);
            (col, op)
        }
        RegionShading::Radial {
            center,
            radius,
            color_inner,
            color_outer,
            opacity_inner,
            opacity_outer,
            falloff,
        } => {
            let d = (px - center[0]).hypot(py - center[1]);
            let t_lin = (d / radius.max(1.0)).clamp(0.0, 1.0);
            let t = t_lin.powf(falloff.clamp(0.25, 4.0));
            let col = lerp_color(*color_inner, *color_outer, t);
            let op = (*opacity_inner + (*opacity_outer - *opacity_inner) * t).clamp(0.0, 1.0);
            (col, op)
        }
        RegionShading::SphereForm {
            center,
            rx,
            ry,
            light_dir,
            midtone_color,
            core_shadow_color,
            reflected_color,
            opacity,
            terminator_pos,
            reflected_strength,
        } => {
            let nx = (px - center[0]) / rx.abs().max(1.0);
            let ny = (py - center[1]) / ry.abs().max(1.0);
            let r2 = nx * nx + ny * ny;
            let nz = (1.0 - r2.min(1.0)).max(0.0).sqrt();
            let l_len = (light_dir[0] * light_dir[0]
                + light_dir[1] * light_dir[1]
                + light_dir[2] * light_dir[2])
                .sqrt()
                .max(1e-4);
            let lx = light_dir[0] / l_len;
            let ly = light_dir[1] / l_len;
            let lz = light_dir[2] / l_len;
            let ndotl = (nx * lx + ny * ly + nz * lz).clamp(-1.0, 1.0);

            // Academy 5-value curve:
            // 1. Highlight side (`ndotl` near 1.0): near-zero shading so warm paper glows.
            // 2. Midtone ramp (`ndotl` from 0.85 down to `terminator_pos`): gradual halftone buildup.
            // 3. Core shadow band (`ndotl` near `terminator_pos`): peak density.
            // 4. Shadow-side reflected light (`ndotl < terminator_pos`): subtle lift, never brighter than midtone.
            let term = terminator_pos.clamp(-0.35, 0.35);
            let base_dark = smoothstep(0.88, term - 0.12, ndotl);
            let core_peak = (-((ndotl - term) / 0.24).powi(2)).exp() * 0.28;
            let rim_bounce = smoothstep(term - 0.08, -0.78, ndotl)
                * (1.0 - nz).powf(0.65)
                * reflected_strength.clamp(0.0, 0.45);
            let val = (base_dark + core_peak - rim_bounce).clamp(0.0, 1.0);

            let col = if let Some(refl) = reflected_color
                && rim_bounce > 0.02
            {
                let base_c = lerp_color(*midtone_color, *core_shadow_color, val);
                lerp_color(base_c, *refl, (rim_bounce * 1.4).clamp(0.0, 0.45))
            } else {
                lerp_color(*midtone_color, *core_shadow_color, val)
            };
            (col, (val * opacity.clamp(0.0, 1.0)).clamp(0.0, 1.0))
        }
    }
}

/// Render a semantic art region/block into `bitmap`, bounded cleanly to the artboard.
pub fn paint_region(
    bitmap: &mut TiledBitmap,
    artboard_w: f32,
    artboard_h: f32,
    params: &RegionPaintParams,
    paper_texture: Option<&BrushTipMask>,
) -> RegionPaintReport {
    let prepared = params.shape.prepare();
    let Some([bx, by, bw, bh]) = prepared.bounds() else {
        return RegionPaintReport {
            pixels_touched: 0,
            bounds: [0.0, 0.0, 0.0, 0.0],
        };
    };
    let feather = params.feather_px.clamp(0.0, 180.0);
    let pad = (feather + 4.0).ceil();
    // Clamp strictly near artboard bounds so oversized regions never allocate runaway tiles.
    let min_x = ((bx - pad).floor() as i32).max(-64);
    let min_y = ((by - pad).floor() as i32).max(-64);
    let max_x = ((bx + bw + pad).ceil() as i32).min(artboard_w.ceil() as i32 + 64);
    let max_y = ((by + bh + pad).ceil() as i32).min(artboard_h.ceil() as i32 + 64);
    if min_x >= max_x || min_y >= max_y {
        return RegionPaintReport {
            pixels_touched: 0,
            bounds: [bx, by, bw, bh],
        };
    }

    let off_x = bitmap.offset[0];
    let off_y = bitmap.offset[1];
    let local_min_x = (min_x as f32 - off_x).floor() as i32;
    let local_max_x = (max_x as f32 - off_x).ceil() as i32;
    let local_min_y = (min_y as f32 - off_y).floor() as i32;
    let local_max_y = (max_y as f32 - off_y).ceil() as i32;

    let min_tx = local_min_x.div_euclid(TILE_SIZE);
    let max_tx = local_max_x.div_euclid(TILE_SIZE);
    let min_ty = local_min_y.div_euclid(TILE_SIZE);
    let max_ty = local_max_y.div_euclid(TILE_SIZE);

    let is_erase = matches!(params.style, RegionStyle::SoftErase { .. });
    let mut pixels_touched = 0usize;

    for ty in min_ty..=max_ty {
        for tx in min_tx..=max_tx {
            if (is_erase || params.alpha_lock) && !bitmap.tiles.contains_key(&(tx, ty)) {
                continue;
            }
            let tile_x0 = tx * TILE_SIZE;
            let tile_y0 = ty * TILE_SIZE;
            let lx0 = (local_min_x - tile_x0).max(0);
            let lx1 = (local_max_x - tile_x0).min(TILE_SIZE - 1);
            let ly0 = (local_min_y - tile_y0).max(0);
            let ly1 = (local_max_y - tile_y0).min(TILE_SIZE - 1);

            let mut tile_modified = false;
            let mut scratch_tile: Option<Vec<u8>> = None;
            let has_existing = bitmap.tiles.contains_key(&(tx, ty));

            for ly in ly0..=ly1 {
                let py = (tile_y0 + ly) as f32 + 0.5 + off_y;
                for lx in lx0..=lx1 {
                    let px = (tile_x0 + lx) as f32 + 0.5 + off_x;
                    let (sdf, band_t) = prepared.sdf_and_t(px, py, feather);
                    if sdf > feather + 1.0 {
                        continue;
                    }
                    let mut mask = if feather <= 0.5 {
                        smoothstep(0.75, -0.75, sdf)
                    } else {
                        smoothstep(feather, -feather * 0.45, sdf)
                    };
                    if let (PreparedShape::Band { taper_ends: true, .. }, Some(bt)) =
                        (&prepared, band_t)
                    {
                        mask *= smoothstep(0.0, 0.22, bt) * smoothstep(1.0, 0.78, bt);
                    }
                    if let Some(fade) = &params.fade {
                        let fdx = fade.to[0] - fade.from[0];
                        let fdy = fade.to[1] - fade.from[1];
                        let flen2 = (fdx * fdx + fdy * fdy).max(1e-4);
                        let ft = (((px - fade.from[0]) * fdx + (py - fade.from[1]) * fdy) / flen2)
                            .clamp(0.0, 1.0);
                        let f_op =
                            fade.start_opacity + (fade.end_opacity - fade.start_opacity) * ft;
                        mask *= f_op.clamp(0.0, 1.0);
                    }
                    if mask <= 0.002 {
                        continue;
                    }

                    let (mut color, shade_op) = eval_shading(&params.shading, px, py);
                    let intensity = (mask * shade_op * (color.a as f32 / 255.0)).clamp(0.0, 1.0);
                    if intensity <= 0.002 {
                        continue;
                    }

                    let final_alpha = match &params.style {
                        RegionStyle::CharcoalTone { grain } => {
                            let g = grain.clamp(0.0, 1.0);
                            let tooth = paper_tooth(px, py, params.seed, paper_texture);
                            let tex = (1.0 - g * 0.52) + g * 0.52 * smoothstep(0.18, 0.88, tooth);
                            (intensity * tex).clamp(0.0, 1.0)
                        }
                        RegionStyle::CharcoalHatch {
                            angle_deg,
                            cross_angle_deg,
                            spacing,
                            stroke_width,
                            cross_threshold,
                            grain,
                        } => {
                            let tooth = paper_tooth(px, py, params.seed, paper_texture);
                            let g = grain.clamp(0.0, 1.0);
                            let p1 = charcoal_hatch_pass(
                                px,
                                py,
                                *angle_deg,
                                *spacing,
                                *stroke_width,
                                intensity,
                                params.seed,
                            );
                            let p2 = if intensity >= *cross_threshold {
                                let ca = cross_angle_deg.unwrap_or(*angle_deg + 30.0);
                                let cross_strength = smoothstep(
                                    *cross_threshold,
                                    (*cross_threshold + 0.35).min(1.0),
                                    intensity,
                                );
                                charcoal_hatch_pass(
                                    px,
                                    py,
                                    ca,
                                    *spacing * 1.08,
                                    *stroke_width * 0.92,
                                    intensity,
                                    params.seed ^ 0x4F2A,
                                ) * cross_strength
                                    * 0.82
                            } else {
                                0.0
                            };
                            let hatch = (p1 + p2 * (1.0 - p1 * 0.45)).clamp(0.0, 1.0);
                            // Subtle charcoal dust undertone + crisp hatch ridges + cold-press paper tooth.
                            let body = (0.24 + 0.76 * hatch) * intensity;
                            let tooth_mod =
                                (1.0 - g * 0.55) + g * 0.55 * smoothstep(0.16, 0.86, tooth);
                            (body * tooth_mod).clamp(0.0, 1.0)
                        }
                        RegionStyle::WatercolorWash { grain, wet_edge } => {
                            let g = grain.clamp(0.0, 1.0);
                            let we = wet_edge.clamp(0.0, 1.0);
                            let paper_h = if let Some(pat) = paper_texture {
                                pat.sample_tiled(px.floor() as i32, py.floor() as i32)
                            } else {
                                crate::raster::media::cold_press_paper_height(px, py, params.seed ^ 0x5743_5247)
                            };
                            // Capillary irregular shoreline: break straight polygon edges along paper valleys
                            let cap_wave = (paper_h - 0.5) * (2.6 + we * 4.2);
                            let eff_sdf = sdf + cap_wave;
                            if eff_sdf > 0.6 {
                                0.0
                            } else {
                                let edge_soft = smoothstep(0.6, -1.8, eff_sdf);
                                // Cold-press valley granulation
                                let gran = (1.0 - g * 0.42) + g * 0.42 * (1.0 - paper_h * 0.85);
                                // Interior cauliflower backrun blooms & uneven pooling
                                let (b_lift, b_ring) =
                                    crate::raster::media::cauliflower_bloom_field(px, py, params.seed ^ 0x5743_424C);
                                let bloom_mod = 1.0 + we * (-0.20 * b_lift + 0.30 * b_ring);
                                // Intermittent meniscus dark water-mark (only pools where water gathers)
                                let rim_band = (1.0 - (eff_sdf + 2.4).abs() / 4.2).clamp(0.0, 1.0);
                                let rim_pocket = ((1.0 - paper_h) * 0.55 + b_ring * 0.65).clamp(0.0, 1.0);
                                let rim_boost = 1.0 + rim_band * rim_band * we * (0.14 + 0.72 * rim_pocket);
                                if rim_band * rim_pocket * we > 0.16 {
                                    let shade = (1.0 - rim_band * rim_pocket * we * 0.16).clamp(0.82, 1.0);
                                    color = Rgba8::new(
                                        (color.r as f32 * shade).round() as u8,
                                        (color.g as f32 * shade).round() as u8,
                                        (color.b as f32 * shade).round() as u8,
                                        color.a,
                                    );
                                }
                                (intensity * edge_soft * gran * bloom_mod * rim_boost).clamp(0.0, 0.94)
                            }
                        }
                        RegionStyle::ImpastoBlock {
                            angle_deg,
                            bristle_scale,
                            hue_jitter,
                            dry_edge,
                            grain,
                        } => {
                            let ang = angle_deg.to_radians();
                            let (sa, ca) = ang.sin_cos();
                            let u = px * ca + py * sa;
                            let v = -px * sa + py * ca;
                            let bs = bristle_scale.clamp(4.0, 48.0);
                            // Gentle hand-brush arc wobble + broad paint-stroke band id
                            let wobble = (u * 0.018).sin() * (bs * 0.35)
                                + (u * 0.047 + v * 0.012).cos() * (bs * 0.14);
                            let band_pos = (v + wobble) / bs;
                            let band_id = band_pos.floor() as i32;
                            let stroke_seg = ((u + (band_id as f32 * 31.7)) / (bs * 4.5)).floor() as i32;
                            let stroke_seed = (band_id as u32)
                                .wrapping_mul(0x9E37_79B1)
                                ^ (stroke_seg as u32).wrapping_mul(0x85EB_CA6B)
                                ^ params.seed;
                            // Per-stroke warm-cool Color Dynamics (subtle oil/impasto chromatic life)
                            let hj = hue_jitter.clamp(0.0, 28.0);
                            if hj > 0.05 {
                                color = crate::raster::jitter_brush_color(
                                    color,
                                    hj,
                                    (hj * 0.0085).clamp(0.015, 0.09),
                                    stroke_seed,
                                );
                            }
                            // Organic non-periodic bristle modulation (avoids barcode-like sine striping on smooth skin)
                            let band_frac = band_pos - band_pos.floor();
                            let h_br = ((stroke_seed.wrapping_mul(2_246_822_519) ^ (stroke_seed >> 13))
                                & 0xFFFF) as f32
                                / 65535.0;
                            let h_ph = (((stroke_seed.wrapping_mul(3_266_489_917)) >> 16) & 0xFFFF)
                                as f32
                                / 65535.0;
                            let edge_soft = 1.0 - ((band_frac - 0.5).abs() * 2.0).powi(3) * 0.14;
                            let bristle_wave = 0.92
                                + 0.08 * ((band_frac * (2.6 + h_br * 2.8) + h_ph * 6.283).sin()
                                    * (0.60 + 0.40 * (u * 0.045 + h_ph * 3.14).cos()));
                            let sub_bristle = (edge_soft * bristle_wave).clamp(0.76, 1.0);
                            let tooth = if let Some(pat) = paper_texture {
                                pat.sample_tiled(px.floor() as i32, py.floor() as i32)
                            } else {
                                crate::raster::organic_canvas_tooth(
                                    px.floor() as i32,
                                    py.floor() as i32,
                                    params.seed ^ 0x494D_5041,
                                )
                            };
                            let g = grain.clamp(0.0, 1.0);
                            let tex = (1.0 - g * 0.45) + g * 0.45 * tooth;
                            let mut a = (intensity * sub_bristle * tex).clamp(0.0, 1.0);
                            let de = dry_edge.clamp(0.0, 1.0);
                            if de > 0.01 {
                                a = crate::raster::apply_dry_edge_breakup(a, tooth, de);
                            }
                            a.clamp(0.0, 1.0)
                        }
                        RegionStyle::GlowBloom { core_boost } => {
                            // Emissive 3-layer glow: push bright core smoothly toward luminous white.
                            let boost = (intensity.powf(1.6) * core_boost.clamp(0.0, 1.0))
                                .clamp(0.0, 0.92);
                            color = lerp_color(color, Rgba8::WHITE, boost);
                            intensity
                        }
                        RegionStyle::SoftErase { grain } => {
                            let tooth = paper_tooth(px, py, params.seed, paper_texture);
                            let g = grain.clamp(0.0, 1.0);
                            let tex = (1.0 - g * 0.35) + g * 0.35 * tooth;
                            (intensity * tex).clamp(0.0, 1.0)
                        }
                    };
                    if final_alpha <= 0.002 {
                        continue;
                    }

                    let idx = ((ly * TILE_SIZE + lx) * 4) as usize;
                    let tile = if has_existing {
                        bitmap.tile_mut(tx, ty).unwrap()
                    } else {
                        scratch_tile.get_or_insert_with(|| vec![0u8; TILE_BYTES])
                    };

                    if is_erase {
                        let dst_a = tile[idx + 3] as f32 / 255.0;
                        if dst_a > 0.0 {
                            let keep = (1.0 - final_alpha).clamp(0.0, 1.0);
                            tile[idx + 3] = (dst_a * keep * 255.0).round().clamp(0.0, 255.0) as u8;
                            if tile[idx + 3] == 0 {
                                tile[idx] = 0;
                                tile[idx + 1] = 0;
                                tile[idx + 2] = 0;
                            }
                            tile_modified = true;
                            pixels_touched += 1;
                        }
                        continue;
                    }

                    let dst_a = tile[idx + 3] as f32 / 255.0;
                    if params.alpha_lock {
                        if dst_a <= 0.001 {
                            continue;
                        }
                        let dst_r = tile[idx] as f32 / 255.0;
                        let dst_g = tile[idx + 1] as f32 / 255.0;
                        let dst_b = tile[idx + 2] as f32 / 255.0;
                        let sr = color.r as f32 / 255.0;
                        let sg = color.g as f32 / 255.0;
                        let sb = color.b as f32 / 255.0;
                        let eff = (final_alpha * dst_a).clamp(0.0, 1.0);
                        let inv = 1.0 - eff;
                        tile[idx] = ((sr * eff + dst_r * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
                        tile[idx + 1] =
                            ((sg * eff + dst_g * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
                        tile[idx + 2] =
                            ((sb * eff + dst_b * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
                        tile_modified = true;
                        pixels_touched += 1;
                    } else {
                        let out_a = final_alpha + dst_a * (1.0 - final_alpha);
                        if out_a <= 1e-5 {
                            continue;
                        }
                        let sr = color.r as f32 / 255.0;
                        let sg = color.g as f32 / 255.0;
                        let sb = color.b as f32 / 255.0;
                        let dr = tile[idx] as f32 / 255.0;
                        let dg = tile[idx + 1] as f32 / 255.0;
                        let db = tile[idx + 2] as f32 / 255.0;
                        let out_r = (sr * final_alpha + dr * dst_a * (1.0 - final_alpha)) / out_a;
                        let out_g = (sg * final_alpha + dg * dst_a * (1.0 - final_alpha)) / out_a;
                        let out_b = (sb * final_alpha + db * dst_a * (1.0 - final_alpha)) / out_a;
                        tile[idx] = (out_r * 255.0).round().clamp(0.0, 255.0) as u8;
                        tile[idx + 1] = (out_g * 255.0).round().clamp(0.0, 255.0) as u8;
                        tile[idx + 2] = (out_b * 255.0).round().clamp(0.0, 255.0) as u8;
                        tile[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                        tile_modified = true;
                        pixels_touched += 1;
                    }
                }
            }

            if !has_existing
                && tile_modified
                && let Some(new_tile) = scratch_tile
            {
                bitmap.insert_tile(tx, ty, new_tile);
            }
        }
    }

    if is_erase {
        bitmap.prune_empty_tiles();
    }

    RegionPaintReport {
        pixels_touched,
        bounds: [
            min_x as f32,
            min_y as f32,
            (max_x - min_x).max(1) as f32,
            (max_y - min_y).max(1) as f32,
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charcoal_hatch_sphere_form_respects_alpha_lock_and_builds_core_shadow() {
        let mut bm = TiledBitmap::new();
        // 1. Lay clean circular base silhouette on raster layer.
        let base = paint_region(
            &mut bm,
            256.0,
            256.0,
            &RegionPaintParams {
                shape: RegionShape::Ellipse {
                    cx: 128.0,
                    cy: 128.0,
                    rx: 64.0,
                    ry: 64.0,
                    rotation_deg: 0.0,
                },
                shading: RegionShading::Flat {
                    color: Rgba8::rgb(245, 242, 235),
                    opacity: 1.0,
                },
                style: RegionStyle::CharcoalTone { grain: 0.0 },
                feather_px: 1.0,
                fade: None,
                alpha_lock: false,
                seed: 1,
            },
            None,
        );
        assert!(base.pixels_touched > 10_000);

        // 2. Shade with SphereForm + CharcoalHatch and alpha_lock=true across a wider rect.
        let shaded = paint_region(
            &mut bm,
            256.0,
            256.0,
            &RegionPaintParams {
                shape: RegionShape::Rect {
                    x: 40.0,
                    y: 40.0,
                    width: 176.0,
                    height: 176.0,
                    radius: 0.0,
                },
                shading: RegionShading::SphereForm {
                    center: [128.0, 128.0],
                    rx: 64.0,
                    ry: 64.0,
                    light_dir: [-0.65, -0.65, 0.4],
                    midtone_color: Rgba8::rgb(110, 108, 104),
                    core_shadow_color: Rgba8::rgb(32, 31, 30),
                    reflected_color: Some(Rgba8::rgb(135, 132, 126)),
                    opacity: 0.92,
                    terminator_pos: 0.08,
                    reflected_strength: 0.25,
                },
                style: RegionStyle::CharcoalHatch {
                    angle_deg: -45.0,
                    cross_angle_deg: Some(-15.0),
                    spacing: 4.5,
                    stroke_width: 2.2,
                    cross_threshold: 0.42,
                    grain: 0.45,
                },
                feather_px: 0.0,
                fade: None,
                alpha_lock: true,
                seed: 42,
            },
            None,
        );
        assert!(shaded.pixels_touched > 5_000);

        // Outside the sphere must remain completely transparent thanks to alpha_lock!
        let (ox, oy, w, h, rgba) = bm.flatten_tight().expect("flatten shaded sphere");
        let sample = |gx: i32, gy: i32| -> [u8; 4] {
            let lx = gx - ox as i32;
            let ly = gy - oy as i32;
            if lx < 0 || ly < 0 || lx >= w as i32 || ly >= h as i32 {
                return [0, 0, 0, 0];
            }
            let i = ((ly as u32 * w + lx as u32) * 4) as usize;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        };
        assert_eq!(sample(50, 50)[3], 0, "alpha_lock must prevent spillover outside sphere");
        // Highlight area (upper-left) must be significantly lighter than core-shadow band (lower-right).
        let hi = sample(96, 96);
        let core = sample(156, 156);
        assert!(
            hi[0] > core[0] + 40,
            "highlight ({:?}) should be much brighter than core shadow ({:?})",
            hi,
            core
        );
    }

    #[test]
    fn band_watercolor_glow_and_soft_erase_work_cleanly() {
        let mut bm = TiledBitmap::new();
        let res = paint_region(
            &mut bm,
            200.0,
            200.0,
            &RegionPaintParams {
                shape: RegionShape::Band {
                    points: vec![[30.0, 100.0], [100.0, 80.0], [170.0, 100.0]],
                    width: 24.0,
                    taper_ends: true,
                    smooth: 0.7,
                },
                shading: RegionShading::Flat {
                    color: Rgba8::rgb(40, 120, 190),
                    opacity: 0.85,
                },
                style: RegionStyle::WatercolorWash {
                    grain: 0.3,
                    wet_edge: 0.5,
                },
                feather_px: 3.0,
                fade: None,
                alpha_lock: false,
                seed: 7,
            },
            None,
        );
        assert!(res.pixels_touched > 500);

        let erased = paint_region(
            &mut bm,
            200.0,
            200.0,
            &RegionPaintParams {
                shape: RegionShape::Ellipse {
                    cx: 100.0,
                    cy: 80.0,
                    rx: 18.0,
                    ry: 18.0,
                    rotation_deg: 0.0,
                },
                shading: RegionShading::Flat {
                    color: Rgba8::WHITE,
                    opacity: 1.0,
                },
                style: RegionStyle::SoftErase { grain: 0.2 },
                feather_px: 4.0,
                fade: None,
                alpha_lock: false,
                seed: 9,
            },
            None,
        );
        assert!(erased.pixels_touched > 100);
    }

    #[test]
    fn polygon_curve_smoothing_and_holes_work_cleanly() {
        let mut bm = TiledBitmap::new();
        let report = paint_region(
            &mut bm,
            200.0,
            200.0,
            &RegionPaintParams {
                shape: RegionShape::Polygon {
                    points: vec![
                        [20.0, 20.0],
                        [180.0, 20.0],
                        [180.0, 180.0],
                        [20.0, 180.0],
                    ],
                    holes: vec![vec![
                        [70.0, 70.0],
                        [130.0, 70.0],
                        [130.0, 130.0],
                        [70.0, 130.0],
                    ]],
                    smooth: 1.0,
                },
                shading: RegionShading::Flat {
                    color: Rgba8::rgb(35, 35, 35),
                    opacity: 1.0,
                },
                style: RegionStyle::CharcoalTone { grain: 0.0 },
                feather_px: 0.5,
                fade: None,
                alpha_lock: false,
                seed: 3,
            },
            None,
        );
        assert!(report.pixels_touched > 5_000);
        let (ox, oy, w, h, rgba) = bm.flatten_tight().expect("flatten smoothed ring");
        let alpha_at = |gx: i32, gy: i32| -> u8 {
            let lx = gx - ox as i32;
            let ly = gy - oy as i32;
            if lx < 0 || ly < 0 || lx >= w as i32 || ly >= h as i32 {
                return 0;
            }
            rgba[((ly as u32 * w + lx as u32) * 4 + 3) as usize]
        };
        // Sharp original corner (22, 22) must be rounded off (transparent) by smooth=1.0!
        assert_eq!(alpha_at(22, 22), 0, "corner should be smoothed away");
        // Center (100, 100) lies inside the interior hole and must remain completely clear!
        assert_eq!(alpha_at(100, 100), 0, "hole cutout must stay transparent");
        // Ring body (45, 100) must be solidly painted!
        assert!(alpha_at(45, 100) > 200, "ring body should be opaque");
    }
}
