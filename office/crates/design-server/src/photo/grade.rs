//! Pure-Rust Camera Raw / Lightroom-grade photo color & detail engine:
//! exposure, filmic highlights/shadows, S-curve contrast, white-balance temperature/tint,
//! smart vibrance/saturation, clarity local contrast, fine fur unsharp mask, vignette,
//! and optional masked/regional application.

use super::{PhotoAdjustments, RgbaImageBuf};

/// Apply Camera Raw adjustments to a photo buffer, returning a new graded RGBA8 buffer.
/// If `mask` is `Some` (`width * height`, `0..=255`), adjustments blend smoothly by mask alpha.
pub fn apply_photo_adjustments(
    src: &RgbaImageBuf,
    adj: &PhotoAdjustments,
    mask: Option<&[u8]>,
) -> RgbaImageBuf {
    if adj.is_identity() {
        return src.clone();
    }
    let w = src.width as usize;
    let h = src.height as usize;
    let n = w * h;

    // 1. Work in floating-point RGB 0..1 for precision
    let mut rgb = vec![[0.0f32; 3]; n];
    for i in 0..n {
        let p = i * 4;
        rgb[i] = [
            src.data[p] as f32 / 255.0,
            src.data[p + 1] as f32 / 255.0,
            src.data[p + 2] as f32 / 255.0,
        ];
    }

    let exp_mul = 2.0f32.powf(adj.exposure.clamp(-2.5, 2.5));
    let contrast = adj.contrast.clamp(-1.0, 1.0);
    let highlights = adj.highlights.clamp(-1.0, 1.0);
    let shadows = adj.shadows.clamp(-1.0, 1.0);
    let temp = adj.temperature.clamp(-1.0, 1.0);
    let tint = adj.tint.clamp(-1.0, 1.0);
    let sat = adj.saturation.clamp(-1.0, 1.0);
    let vig = adj.vignette.clamp(0.0, 1.0);

    // 2. Per-pixel tone & color pipeline
    let inv_w = 1.0 / (w.max(1) as f32);
    let inv_h = 1.0 / (h.max(1) as f32);
    for y in 0..h {
        let ny = (y as f32 + 0.5) * inv_h * 2.0 - 1.0;
        for x in 0..w {
            let idx = y * w + x;
            let [mut r, mut g, mut b] = rgb[idx];

            // Exposure with gentle filmic shoulder above 0.85 so highlights stay creamy
            if adj.exposure.abs() > 1e-4 {
                r = soft_clip(r * exp_mul);
                g = soft_clip(g * exp_mul);
                b = soft_clip(b * exp_mul);
            }

            // Luminance-weighted Shadows & Highlights recovery
            if shadows.abs() > 1e-4 || highlights.abs() > 1e-4 {
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let shadow_w = (1.0 - lum).powi(2);
                let high_w = lum.powi(2);
                let delta = shadows * 0.34 * shadow_w + highlights * 0.28 * high_w;
                let gain = if lum > 1e-4 {
                    ((lum + delta).clamp(0.0, 1.0) / lum).clamp(0.35, 2.4)
                } else {
                    1.0
                };
                r = (r * gain).clamp(0.0, 1.0);
                g = (g * gain).clamp(0.0, 1.0);
                b = (b * gain).clamp(0.0, 1.0);
            }

            // Smooth S-curve contrast
            if contrast.abs() > 1e-4 {
                let k = 1.0 + contrast * 0.75;
                r = s_curve(r, k);
                g = s_curve(g, k);
                b = s_curve(b, k);
            }

            // White balance Temperature (warm amber vs cool blue) + Tint
            if temp.abs() > 1e-4 || tint.abs() > 1e-4 {
                let r_mul = 1.0 + temp * 0.14 + tint * 0.05;
                let g_mul = 1.0 + temp * 0.025 - tint * 0.08;
                let b_mul = 1.0 - temp * 0.15 + tint * 0.05;
                r = soft_clip(r * r_mul);
                g = soft_clip(g * g_mul);
                b = soft_clip(b * b_mul);
            }

            // Saturation & gentle vibrance
            if sat.abs() > 1e-4 {
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                let cur_s = if max_c > 1e-4 { (max_c - min_c) / max_c } else { 0.0 };
                // Vibrance protection: avoid oversaturating already vivid colors
                let eff_sat = if sat > 0.0 {
                    sat * (1.0 - 0.35 * cur_s)
                } else {
                    sat
                };
                let factor = 1.0 + eff_sat;
                r = (lum + (r - lum) * factor).clamp(0.0, 1.0);
                g = (lum + (g - lum) * factor).clamp(0.0, 1.0);
                b = (lum + (b - lum) * factor).clamp(0.0, 1.0);
            }

            // Elliptical edge vignette
            if vig > 1e-4 {
                let nx = (x as f32 + 0.5) * inv_w * 2.0 - 1.0;
                let dist2 = (nx * nx + ny * ny) * 0.5;
                let falloff = ((dist2 - 0.28).max(0.0) / 0.72).clamp(0.0, 1.0);
                let atten = 1.0 - vig * 0.48 * falloff * falloff;
                r *= atten;
                g *= atten;
                b *= atten;
            }

            rgb[idx] = [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)];
        }
    }

    // 3. Clarity (mid-scale local contrast) & Fine Fur Sharpen (micro unsharp mask)
    if adj.clarity > 1e-3 {
        let blurred = box_blur_rgb(&rgb, w, h, 10);
        let amt = adj.clarity.clamp(0.0, 1.0) * 0.55;
        for i in 0..n {
            let lum = 0.2126 * rgb[i][0] + 0.7152 * rgb[i][1] + 0.0722 * rgb[i][2];
            // Midtone bell weight so deep blacks and specular whites stay clean
            let mid_w = 1.0 - (2.0 * lum - 1.0).powi(2);
            for c in 0..3 {
                let detail = rgb[i][c] - blurred[i][c];
                rgb[i][c] = (rgb[i][c] + detail * amt * (0.4 + 0.6 * mid_w)).clamp(0.0, 1.0);
            }
        }
    }
    if adj.sharpen > 1e-3 {
        let blurred = box_blur_rgb(&rgb, w, h, 1);
        let amt = adj.sharpen.clamp(0.0, 1.5) * 0.85;
        for i in 0..n {
            for c in 0..3 {
                let detail = rgb[i][c] - blurred[i][c];
                if detail.abs() > 0.008 {
                    rgb[i][c] = (rgb[i][c] + detail * amt).clamp(0.0, 1.0);
                }
            }
        }
    }

    // 4. Write back with optional soft mask blend
    let mut out = src.clone();
    for i in 0..n {
        let p = i * 4;
        let alpha = mask.map(|m| m[i] as f32 / 255.0).unwrap_or(1.0);
        if alpha <= 0.001 {
            continue;
        }
        let nr = (rgb[i][0] * 255.0).round().clamp(0.0, 255.0);
        let ng = (rgb[i][1] * 255.0).round().clamp(0.0, 255.0);
        let nb = (rgb[i][2] * 255.0).round().clamp(0.0, 255.0);
        if alpha >= 0.999 {
            out.data[p] = nr as u8;
            out.data[p + 1] = ng as u8;
            out.data[p + 2] = nb as u8;
        } else {
            let inv = 1.0 - alpha;
            out.data[p] = (src.data[p] as f32 * inv + nr * alpha).round() as u8;
            out.data[p + 1] = (src.data[p + 1] as f32 * inv + ng * alpha).round() as u8;
            out.data[p + 2] = (src.data[p + 2] as f32 * inv + nb * alpha).round() as u8;
        }
    }
    out
}

#[inline]
fn soft_clip(v: f32) -> f32 {
    if v <= 0.86 {
        v.max(0.0)
    } else {
        let over = v - 0.86;
        (0.86 + 0.14 * (over / (over + 0.14))).min(1.0)
    }
}

#[inline]
fn s_curve(v: f32, k: f32) -> f32 {
    ((v - 0.5) * k + 0.5).clamp(0.0, 1.0)
}

/// Fast O(N) separable 2-pass box blur on an RGB f32 image.
pub(crate) fn box_blur_rgb(src: &[[f32; 3]], w: usize, h: usize, radius: usize) -> Vec<[f32; 3]> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut tmp = vec![[0.0f32; 3]; w * h];
    let mut dst = vec![[0.0f32; 3]; w * h];
    let win = (radius * 2 + 1) as f32;

    // Horizontal pass
    for y in 0..h {
        let row = y * w;
        let mut acc = [0.0f32; 3];
        for dx in -(radius as isize)..=(radius as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            let px = src[row + sx];
            acc[0] += px[0];
            acc[1] += px[1];
            acc[2] += px[2];
        }
        for x in 0..w {
            tmp[row + x] = [acc[0] / win, acc[1] / win, acc[2] / win];
            let sub_x = (x as isize - radius as isize).clamp(0, (w - 1) as isize) as usize;
            let add_x = (x as isize + radius as isize + 1).clamp(0, (w - 1) as isize) as usize;
            let s_px = src[row + sub_x];
            let a_px = src[row + add_x];
            acc[0] += a_px[0] - s_px[0];
            acc[1] += a_px[1] - s_px[1];
            acc[2] += a_px[2] - s_px[2];
        }
    }

    // Vertical pass
    for x in 0..w {
        let mut acc = [0.0f32; 3];
        for dy in -(radius as isize)..=(radius as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            let px = tmp[sy * w + x];
            acc[0] += px[0];
            acc[1] += px[1];
            acc[2] += px[2];
        }
        for y in 0..h {
            dst[y * w + x] = [acc[0] / win, acc[1] / win, acc[2] / win];
            let sub_y = (y as isize - radius as isize).clamp(0, (h - 1) as isize) as usize;
            let add_y = (y as isize + radius as isize + 1).clamp(0, (h - 1) as isize) as usize;
            let s_px = tmp[sub_y * w + x];
            let a_px = tmp[add_y * w + x];
            acc[0] += a_px[0] - s_px[0];
            acc[1] += a_px[1] - s_px[1];
            acc[2] += a_px[2] - s_px[2];
        }
    }
    dst
}
