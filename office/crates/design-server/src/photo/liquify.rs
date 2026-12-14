//! Photoshop-grade Liquify engine (`液化`):
//! Backward-mapped smooth displacement field supporting:
//! - Forward Warp (`push`): drag pixels along a polyline stroke (jawline slimming, contour shaping)
//! - Pucker (`pucker`): pull pixels smoothly inward toward center
//! - Bloat (`bloat`): push pixels smoothly outward from center
//! - Twirl (`twirl`): smooth rotational swirl around center
//!
//! Supports an optional `freeze_mask` (`0..=255`, 255 = completely frozen) so editing a face
//! or body contour never warps straight doorframes, walls, or eyes.

use super::RgbaImageBuf;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LiquifyOp {
    /// Forward Warp tool: push pixels along a 2+ point stroke.
    Push {
        points: Vec<[f32; 2]>,
        #[serde(default = "default_radius")]
        radius: f32,
        /// `0.0..=1.0`, default `0.55`.
        #[serde(default = "default_strength")]
        strength: f32,
    },
    /// Pucker tool: smoothly pinch pixels toward `center`.
    Pucker {
        center: [f32; 2],
        #[serde(default = "default_radius")]
        radius: f32,
        /// `0.0..=1.0`, default `0.4`.
        #[serde(default = "default_strength")]
        strength: f32,
    },
    /// Bloat tool: smoothly expand pixels outward from `center`.
    Bloat {
        center: [f32; 2],
        #[serde(default = "default_radius")]
        radius: f32,
        /// `0.0..=1.0`, default `0.4`.
        #[serde(default = "default_strength")]
        strength: f32,
    },
    /// Twirl tool: rotate pixels smoothly around `center` by `angle_deg` (+CW / -CCW).
    Twirl {
        center: [f32; 2],
        #[serde(default = "default_radius")]
        radius: f32,
        #[serde(default = "default_twirl_deg")]
        angle_deg: f32,
    },
}

fn default_radius() -> f32 {
    48.0
}
fn default_strength() -> f32 {
    0.5
}
fn default_twirl_deg() -> f32 {
    25.0
}

/// Apply an ordered sequence of Photoshop Liquify brush operations to `src` and an optional
/// aligned single-channel `subject_mask` using composed backward displacement mapping +
/// Catmull-Rom bicubic resampling.
pub fn apply_liquify(
    src: &RgbaImageBuf,
    ops: &[LiquifyOp],
    freeze_mask: Option<&[u8]>,
    subject_mask: Option<&[u8]>,
) -> (RgbaImageBuf, Option<Vec<u8>>) {
    let w = src.width as usize;
    let h = src.height as usize;
    if ops.is_empty() || w == 0 || h == 0 {
        return (src.clone(), subject_mask.map(|m| m.to_vec()));
    }

    // `map_x[i], map_y[i]` stores the source coordinate that lands at output pixel `i`.
    let mut map_x = vec![0.0f32; w * h];
    let mut map_y = vec![0.0f32; w * h];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            map_x[row + x] = x as f32;
            map_y[row + x] = y as f32;
        }
    }

    // Apply operations in chronological order by composing inverse step warps onto the coordinate field.
    for op in ops {
        match op {
            LiquifyOp::Push {
                points,
                radius,
                strength,
            } => {
                if points.len() < 2 {
                    continue;
                }
                let r = radius.clamp(4.0, 600.0);
                let s = strength.clamp(0.0, 1.0);
                for seg in points.windows(2) {
                    let p0 = seg[0];
                    let p1 = seg[1];
                    let dx = p1[0] - p0[0];
                    let dy = p1[1] - p0[1];
                    let dist = (dx * dx + dy * dy).sqrt();
                    if dist < 0.25 {
                        continue;
                    }
                    // Subdivide long pushes so displacement stays smooth and diffeomorphic.
                    let step_len = (r * 0.22).max(2.0);
                    let steps = ((dist / step_len).ceil() as usize).clamp(1, 200);
                    let sdx = dx / steps as f32;
                    let sdy = dy / steps as f32;
                    for k in 0..steps {
                        let t = (k as f32 + 0.5) / steps as f32;
                        let cx = p0[0] + dx * t;
                        let cy = p0[1] + dy * t;
                        compose_push_step(
                            &mut map_x,
                            &mut map_y,
                            w,
                            h,
                            cx,
                            cy,
                            sdx * s,
                            sdy * s,
                            r,
                            freeze_mask,
                        );
                    }
                }
            }
            LiquifyOp::Pucker {
                center,
                radius,
                strength,
            } => {
                compose_radial_step(
                    &mut map_x,
                    &mut map_y,
                    w,
                    h,
                    center[0],
                    center[1],
                    radius.clamp(4.0, 600.0),
                    strength.clamp(0.0, 0.95),
                    true,
                    freeze_mask,
                );
            }
            LiquifyOp::Bloat {
                center,
                radius,
                strength,
            } => {
                compose_radial_step(
                    &mut map_x,
                    &mut map_y,
                    w,
                    h,
                    center[0],
                    center[1],
                    radius.clamp(4.0, 600.0),
                    strength.clamp(0.0, 0.95),
                    false,
                    freeze_mask,
                );
            }
            LiquifyOp::Twirl {
                center,
                radius,
                angle_deg,
            } => {
                compose_twirl_step(
                    &mut map_x,
                    &mut map_y,
                    w,
                    h,
                    center[0],
                    center[1],
                    radius.clamp(4.0, 600.0),
                    angle_deg.clamp(-180.0, 180.0).to_radians(),
                    freeze_mask,
                );
            }
        }
    }

    let mut out = RgbaImageBuf::new(src.width, src.height);
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let sx = map_x[row + x];
            let sy = map_y[row + x];
            let px = sample_bicubic_rgba(src, sx, sy);
            let p = (row + x) * 4;
            out.data[p..p + 4].copy_from_slice(&px);
        }
    }

    let warped_mask = subject_mask.and_then(|m| {
        if m.len() != w * h {
            return None;
        }
        let mut out_m = vec![0u8; w * h];
        for i in 0..(w * h) {
            out_m[i] = sample_bilinear_u8(m, w, h, map_x[i], map_y[i]);
        }
        Some(out_m)
    });

    (out, warped_mask)
}

#[inline]
fn freeze_weight(freeze_mask: Option<&[u8]>, idx: usize) -> f32 {
    match freeze_mask {
        Some(m) if idx < m.len() => 1.0 - (m[idx] as f32 / 255.0),
        _ => 1.0,
    }
}

/// Smooth C2 falloff kernel: `1` at `d = 0`, `0` at `d >= 1`.
#[inline]
fn smooth_falloff(norm_dist_sq: f32) -> f32 {
    if norm_dist_sq >= 1.0 {
        return 0.0;
    }
    let u = 1.0 - norm_dist_sq;
    u * u
}

#[allow(clippy::too_many_arguments)]
fn compose_push_step(
    map_x: &mut [f32],
    map_y: &mut [f32],
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    dx: f32,
    dy: f32,
    radius: f32,
    freeze_mask: Option<&[u8]>,
) {
    let r2 = radius * radius;
    let x0 = ((cx - radius).floor() as isize).clamp(0, w as isize - 1) as usize;
    let x1 = ((cx + radius).ceil() as isize).clamp(0, w as isize - 1) as usize;
    let y0 = ((cy - radius).floor() as isize).clamp(0, h as isize - 1) as usize;
    let y1 = ((cy + radius).ceil() as isize).clamp(0, h as isize - 1) as usize;

    // Sample from the current coordinate map at backward-displaced positions inside the bounding box.
    let bw = x1 - x0 + 1;
    let bh = y1 - y0 + 1;
    let mut next_x = vec![0.0f32; bw * bh];
    let mut next_y = vec![0.0f32; bw * bh];

    for y in y0..=y1 {
        let by = y - y0;
        for x in x0..=x1 {
            let bx = x - x0;
            let rx = x as f32 - cx;
            let ry = y as f32 - cy;
            let d2 = (rx * rx + ry * ry) / r2;
            let idx = y * w + x;
            let fw = freeze_weight(freeze_mask, idx);
            let k = smooth_falloff(d2) * fw;
            if k <= 1e-5 {
                next_x[by * bw + bx] = map_x[idx];
                next_y[by * bw + bx] = map_y[idx];
            } else {
                // Backward map: output (x, y) pulls from (x - dx*k, y - dy*k).
                let qx = (x as f32 - dx * k).clamp(0.0, (w - 1) as f32);
                let qy = (y as f32 - dy * k).clamp(0.0, (h - 1) as f32);
                next_x[by * bw + bx] = sample_bilinear_f32(map_x, w, h, qx, qy);
                next_y[by * bw + bx] = sample_bilinear_f32(map_y, w, h, qx, qy);
            }
        }
    }

    for y in y0..=y1 {
        let by = y - y0;
        for x in x0..=x1 {
            let bx = x - x0;
            map_x[y * w + x] = next_x[by * bw + bx];
            map_y[y * w + x] = next_y[by * bw + bx];
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_radial_step(
    map_x: &mut [f32],
    map_y: &mut [f32],
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    radius: f32,
    strength: f32,
    pucker: bool,
    freeze_mask: Option<&[u8]>,
) {
    let r2 = radius * radius;
    let x0 = ((cx - radius).floor() as isize).clamp(0, w as isize - 1) as usize;
    let x1 = ((cx + radius).ceil() as isize).clamp(0, w as isize - 1) as usize;
    let y0 = ((cy - radius).floor() as isize).clamp(0, h as isize - 1) as usize;
    let y1 = ((cy + radius).ceil() as isize).clamp(0, h as isize - 1) as usize;
    let bw = x1 - x0 + 1;
    let bh = y1 - y0 + 1;
    let mut next_x = vec![0.0f32; bw * bh];
    let mut next_y = vec![0.0f32; bw * bh];

    for y in y0..=y1 {
        let by = y - y0;
        for x in x0..=x1 {
            let bx = x - x0;
            let rx = x as f32 - cx;
            let ry = y as f32 - cy;
            let d2 = (rx * rx + ry * ry) / r2;
            let idx = y * w + x;
            let fw = freeze_weight(freeze_mask, idx);
            let k = smooth_falloff(d2) * strength * fw;
            if k <= 1e-5 {
                next_x[by * bw + bx] = map_x[idx];
                next_y[by * bw + bx] = map_y[idx];
            } else {
                // Pucker pulls outer pixels inward => backward lookup samples further out (+k).
                // Bloat pushes inner pixels outward => backward lookup samples closer in (-k).
                let scale = if pucker { 1.0 + k * 0.65 } else { (1.0 - k * 0.55).max(0.15) };
                let qx = (cx + rx * scale).clamp(0.0, (w - 1) as f32);
                let qy = (cy + ry * scale).clamp(0.0, (h - 1) as f32);
                next_x[by * bw + bx] = sample_bilinear_f32(map_x, w, h, qx, qy);
                next_y[by * bw + bx] = sample_bilinear_f32(map_y, w, h, qx, qy);
            }
        }
    }

    for y in y0..=y1 {
        let by = y - y0;
        for x in x0..=x1 {
            let bx = x - x0;
            map_x[y * w + x] = next_x[by * bw + bx];
            map_y[y * w + x] = next_y[by * bw + bx];
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_twirl_step(
    map_x: &mut [f32],
    map_y: &mut [f32],
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    radius: f32,
    angle_rad: f32,
    freeze_mask: Option<&[u8]>,
) {
    let r2 = radius * radius;
    let x0 = ((cx - radius).floor() as isize).clamp(0, w as isize - 1) as usize;
    let x1 = ((cx + radius).ceil() as isize).clamp(0, w as isize - 1) as usize;
    let y0 = ((cy - radius).floor() as isize).clamp(0, h as isize - 1) as usize;
    let y1 = ((cy + radius).ceil() as isize).clamp(0, h as isize - 1) as usize;
    let bw = x1 - x0 + 1;
    let bh = y1 - y0 + 1;
    let mut next_x = vec![0.0f32; bw * bh];
    let mut next_y = vec![0.0f32; bw * bh];

    for y in y0..=y1 {
        let by = y - y0;
        for x in x0..=x1 {
            let bx = x - x0;
            let rx = x as f32 - cx;
            let ry = y as f32 - cy;
            let d2 = (rx * rx + ry * ry) / r2;
            let idx = y * w + x;
            let fw = freeze_weight(freeze_mask, idx);
            let k = smooth_falloff(d2) * fw;
            if k <= 1e-5 {
                next_x[by * bw + bx] = map_x[idx];
                next_y[by * bw + bx] = map_y[idx];
            } else {
                let theta = -angle_rad * k;
                let (sin_t, cos_t) = theta.sin_cos();
                let qx = (cx + rx * cos_t - ry * sin_t).clamp(0.0, (w - 1) as f32);
                let qy = (cy + rx * sin_t + ry * cos_t).clamp(0.0, (h - 1) as f32);
                next_x[by * bw + bx] = sample_bilinear_f32(map_x, w, h, qx, qy);
                next_y[by * bw + bx] = sample_bilinear_f32(map_y, w, h, qx, qy);
            }
        }
    }

    for y in y0..=y1 {
        let by = y - y0;
        for x in x0..=x1 {
            let bx = x - x0;
            map_x[y * w + x] = next_x[by * bw + bx];
            map_y[y * w + x] = next_y[by * bw + bx];
        }
    }
}

pub(crate) fn sample_bilinear_f32(grid: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let v00 = grid[y0 * w + x0];
    let v10 = grid[y0 * w + x1];
    let v01 = grid[y1 * w + x0];
    let v11 = grid[y1 * w + x1];
    (v00 * (1.0 - fx) + v10 * fx) * (1.0 - fy) + (v01 * (1.0 - fx) + v11 * fx) * fy
}

pub(crate) fn sample_bilinear_u8(grid: &[u8], w: usize, h: usize, x: f32, y: f32) -> u8 {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let v00 = grid[y0 * w + x0] as f32;
    let v10 = grid[y0 * w + x1] as f32;
    let v01 = grid[y1 * w + x0] as f32;
    let v11 = grid[y1 * w + x1] as f32;
    let v = (v00 * (1.0 - fx) + v10 * fx) * (1.0 - fy) + (v01 * (1.0 - fx) + v11 * fx) * fy;
    v.round().clamp(0.0, 255.0) as u8
}

/// Catmull-Rom bicubic kernel (`a = -0.5`) for crisp, artifact-free resampling.
#[inline]
fn catmull_rom(t: f32) -> f32 {
    let x = t.abs();
    if x <= 1.0 {
        1.5 * x * x * x - 2.5 * x * x + 1.0
    } else if x < 2.0 {
        -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
    } else {
        0.0
    }
}

pub(crate) fn sample_bicubic_rgba(src: &RgbaImageBuf, x: f32, y: f32) -> [u8; 4] {
    let w = src.width as isize;
    let h = src.height as isize;
    let ix = x.floor() as isize;
    let iy = y.floor() as isize;
    let fx = x - ix as f32;
    let fy = y - iy as f32;

    let wx = [
        catmull_rom(-1.0 - fx),
        catmull_rom(-fx),
        catmull_rom(1.0 - fx),
        catmull_rom(2.0 - fx),
    ];
    let wy = [
        catmull_rom(-1.0 - fy),
        catmull_rom(-fy),
        catmull_rom(1.0 - fy),
        catmull_rom(2.0 - fy),
    ];

    let mut acc = [0.0f32; 4];
    let mut wsum = 0.0f32;
    for (j, &ky) in wy.iter().enumerate() {
        let sy = (iy + j as isize - 1).clamp(0, h - 1) as u32;
        for (i, &kx) in wx.iter().enumerate() {
            let sx = (ix + i as isize - 1).clamp(0, w - 1) as u32;
            let weight = kx * ky;
            let px = src.pixel(sx, sy);
            for c in 0..4 {
                acc[c] += px[c] as f32 * weight;
            }
            wsum += weight;
        }
    }
    let inv = if wsum.abs() > 1e-6 { 1.0 / wsum } else { 1.0 };
    [
        (acc[0] * inv).round().clamp(0.0, 255.0) as u8,
        (acc[1] * inv).round().clamp(0.0, 255.0) as u8,
        (acc[2] * inv).round().clamp(0.0, 255.0) as u8,
        (acc[3] * inv).round().clamp(0.0, 255.0) as u8,
    ]
}
