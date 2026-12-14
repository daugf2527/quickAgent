//! Photoshop-grade Perspective Warp & Architectural Keystone Correction (`透视变形`):
//!
//! Solves exact 3×3 projective homography matrices via pivoted 8×8 Gaussian elimination (DLT)
//! and resamples with Catmull-Rom bicubic filtering:
//! - **4-Corner Quad Warp**: map any `src_quad` (`[tl, tr, br, bl]`) to any `dst_quad`
//!   (rectify tilted documents/signs/walls, or project artwork onto screens/billboards).
//! - **Keystone Upright Correction**: intuitive Lightroom/ACR sliders (`vertical`, `horizontal`,
//!   `rotate_deg`) with automatic inscribed zoom (`auto_crop`) to eliminate empty corners.

use super::{
    RgbaImageBuf,
    liquify::{sample_bicubic_rgba, sample_bilinear_u8},
};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PerspectiveParams {
    /// Exact 4-point projective warp (`[top_left, top_right, bottom_right, bottom_left]`).
    Quad {
        /// Source quad in pixel coordinates (omitted = full image corners).
        #[serde(default)]
        src_quad: Option<[[f32; 2]; 4]>,
        /// Destination quad in pixel coordinates.
        dst_quad: [[f32; 2]; 4],
        /// Output pixel dimensions `[w, h]` (omitted = preserve input dimensions).
        #[serde(default)]
        output_size: Option<[u32; 2]>,
        /// Transparent background outside transformed bounds (default `true`; false fills black).
        #[serde(default = "default_true")]
        transparent_outside: bool,
    },
    /// Architectural / horizon keystone correction (Lightroom Upright style).
    Keystone {
        /// Vertical perspective tilt (`-0.45..=0.45`): positive straightens buildings leaning inward at top.
        #[serde(default)]
        vertical: f32,
        /// Horizontal perspective tilt (`-0.45..=0.45`): positive widens right side / compresses left.
        #[serde(default)]
        horizontal: f32,
        /// Horizon leveling rotation in degrees (`-30.0..=30.0`).
        #[serde(default)]
        rotate_deg: f32,
        /// Automatically zoom in to keep a full frame with zero transparent wedges (default `true`).
        #[serde(default = "default_true")]
        auto_crop: bool,
    },
}

fn default_true() -> bool {
    true
}

/// Apply exact projective homography warp to `src` and optional aligned `subject_mask`.
pub fn apply_perspective_warp(
    src: &RgbaImageBuf,
    params: &PerspectiveParams,
    subject_mask: Option<&[u8]>,
) -> Result<(RgbaImageBuf, Option<Vec<u8>>)> {
    let sw = src.width as f32;
    let sh = src.height as f32;
    ensure!(src.width > 1 && src.height > 1, "image too small for perspective warp");

    let (out_w, out_h, h_dst_to_src, transparent_outside) = match params {
        PerspectiveParams::Quad {
            src_quad,
            dst_quad,
            output_size,
            transparent_outside,
        } => {
            let s_quad = src_quad.unwrap_or([
                [0.0, 0.0],
                [sw - 1.0, 0.0],
                [sw - 1.0, sh - 1.0],
                [0.0, sh - 1.0],
            ]);
            let [ow, oh] = output_size.unwrap_or([src.width, src.height]);
            ensure!(ow >= 8 && oh >= 8 && ow <= 8192 && oh <= 8192, "invalid output_size");
            let h_inv = solve_homography(*dst_quad, s_quad)?;
            (ow, oh, h_inv, *transparent_outside)
        }
        PerspectiveParams::Keystone {
            vertical,
            horizontal,
            rotate_deg,
            auto_crop,
        } => {
            let v = vertical.clamp(-0.45, 0.45);
            let h_tilt = horizontal.clamp(-0.45, 0.45);
            let angle = rotate_deg.clamp(-30.0, 30.0).to_radians();

            // Build source corners rotated around image center, then shifted into keystone trapezoid.
            let cx = 0.5 * (sw - 1.0);
            let cy = 0.5 * (sh - 1.0);
            let (sin_a, cos_a) = angle.sin_cos();

            // Base trapezoid in destination space (forward warp of source rectangle)
            let dx_top = v.max(0.0) * sw * 0.5;
            let dx_bot = (-v).max(0.0) * sw * 0.5;
            let dy_left = (-h_tilt).max(0.0) * sh * 0.5;
            let dy_right = h_tilt.max(0.0) * sh * 0.5;

            let raw_src = [
                [0.0, 0.0],
                [sw - 1.0, 0.0],
                [sw - 1.0, sh - 1.0],
                [0.0, sh - 1.0],
            ];
            let mut dst = [
                [-dx_top, -dy_left],
                [sw - 1.0 + dx_top, -dy_right],
                [sw - 1.0 + dx_bot, sh - 1.0 + dy_right],
                [-dx_bot, sh - 1.0 + dy_left],
            ];
            // Apply rotation in destination space around center
            for pt in &mut dst {
                let rx = pt[0] - cx;
                let ry = pt[1] - cy;
                pt[0] = cx + rx * cos_a - ry * sin_a;
                pt[1] = cy + rx * sin_a + ry * cos_a;
            }

            let mut h_inv = solve_homography(dst, raw_src)?;

            // Auto-crop: binary search uniform zoom around center so all 4 output corners land inside source.
            if *auto_crop {
                let mut lo = 1.0f64;
                let mut hi = 2.6f64;
                for _ in 0..18 {
                    let mid = 0.5 * (lo + hi);
                    if zoomed_corners_inside(&h_inv, sw as f64, sh as f64, mid) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let zoom = hi;
                // Pre-multiply H_inv with zoom-in around center: q = c + (p - c) / zoom
                let inv_z = 1.0 / zoom;
                let cx64 = cx as f64;
                let cy64 = cy as f64;
                let z_mat = [
                    [inv_z, 0.0, cx64 * (1.0 - inv_z)],
                    [0.0, inv_z, cy64 * (1.0 - inv_z)],
                    [0.0, 0.0, 1.0],
                ];
                h_inv = mat3_mul(&h_inv, &z_mat);
            }

            (src.width, src.height, h_inv, true)
        }
    };

    let ow_usize = out_w as usize;
    let oh_usize = out_h as usize;
    let mut out = RgbaImageBuf::new(out_w, out_h);
    let mut out_mask = subject_mask
        .filter(|m| m.len() == (src.width as usize) * (src.height as usize))
        .map(|_| vec![0u8; ow_usize * oh_usize]);

    for y in 0..out_h {
        for x in 0..out_w {
            let (sx, sy) = project_point(&h_dst_to_src, x as f64, y as f64);
            let idx = (y as usize) * ow_usize + (x as usize);
            let p = idx * 4;
            if sx >= 0.0 && sx <= (sw - 1.0) as f64 && sy >= 0.0 && sy <= (sh - 1.0) as f64 {
                let px = sample_bicubic_rgba(src, sx as f32, sy as f32);
                out.data[p..p + 4].copy_from_slice(&px);
                if let (Some(dst_m), Some(src_m)) = (out_mask.as_mut(), subject_mask) {
                    dst_m[idx] = sample_bilinear_u8(
                        src_m,
                        src.width as usize,
                        src.height as usize,
                        sx as f32,
                        sy as f32,
                    );
                }
            } else if !transparent_outside {
                out.data[p..p + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }

    Ok((out, out_mask))
}

fn zoomed_corners_inside(h_inv: &[[f64; 3]; 3], sw: f64, sh: f64, zoom: f64) -> bool {
    let cx = 0.5 * (sw - 1.0);
    let cy = 0.5 * (sh - 1.0);
    let inv_z = 1.0 / zoom;
    let corners = [
        (0.0, 0.0),
        (sw - 1.0, 0.0),
        (sw - 1.0, sh - 1.0),
        (0.0, sh - 1.0),
    ];
    for (x, y) in corners {
        let qx = cx + (x - cx) * inv_z;
        let qy = cy + (y - cy) * inv_z;
        let (sx, sy) = project_point(h_inv, qx, qy);
        if sx < 0.0 || sx > sw - 1.0 || sy < 0.0 || sy > sh - 1.0 {
            return false;
        }
    }
    true
}

#[inline]
fn project_point(h: &[[f64; 3]; 3], x: f64, y: f64) -> (f64, f64) {
    let w = h[2][0] * x + h[2][1] * y + h[2][2];
    if w.abs() < 1e-12 {
        return (-1.0, -1.0);
    }
    let sx = (h[0][0] * x + h[0][1] * y + h[0][2]) / w;
    let sy = (h[1][0] * x + h[1][1] * y + h[1][2]) / w;
    (sx, sy)
}

fn mat3_mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut c = [[0.0f64; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            c[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    c
}

/// Solve 3×3 homography `H` mapping `from[i] -> to[i]` for `i in 0..4` with `H[2][2] = 1`.
fn solve_homography(from: [[f32; 2]; 4], to: [[f32; 2]; 4]) -> Result<[[f64; 3]; 3]> {
    let mut a = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let x = from[i][0] as f64;
        let y = from[i][1] as f64;
        let u = to[i][0] as f64;
        let v = to[i][1] as f64;

        let r0 = i * 2;
        a[r0] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        let r1 = r0 + 1;
        a[r1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }

    // Partial-pivot Gaussian elimination on 8×8 augmented matrix
    for col in 0..8 {
        let mut pivot_row = col;
        let mut pivot_val = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            if row[col].abs() > pivot_val {
                pivot_val = row[col].abs();
                pivot_row = r;
            }
        }
        if pivot_val < 1e-10 {
            bail!("degenerate perspective quad: points must form a non-collinear quadrilateral");
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
        }
        let diag = a[col][col];
        for c in col..9 {
            a[col][c] /= diag;
        }
        for r in 0..8 {
            if r == col {
                continue;
            }
            let factor = a[r][col];
            if factor.abs() > 1e-15 {
                for c in col..9 {
                    a[r][c] -= factor * a[col][c];
                }
            }
        }
    }

    Ok([
        [a[0][8], a[1][8], a[2][8]],
        [a[3][8], a[4][8], a[5][8]],
        [a[6][8], a[7][8], 1.0],
    ])
}
