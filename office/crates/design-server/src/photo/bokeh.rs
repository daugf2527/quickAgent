//! Pure-Rust Foreground-Bleed-Free Depth-of-Field Lens Bokeh Blur.
//! Blurs only background pixels with subject pixels excluded (zero halo/bleeding!)
//! and modulates blur circle-of-confusion smoothly along a vertical depth ramp
//! (floor near feet stays sharp, far doorway/objects melt into creamy f/1.4 bokeh).

use super::RgbaImageBuf;

#[derive(Debug, Clone, Copy)]
pub struct LensBlurParams {
    /// Maximum bokeh blur radius in pixels (`2.0..=36.0`).
    pub max_radius: f32,
    /// Normalized Y (`0.0` top .. `1.0` bottom) where background is in sharp focus plane (e.g. `0.86` at paws).
    pub focal_y: f32,
    /// Normalized Y where background reaches maximum bokeh blur (e.g. `0.18` near top/far wall).
    pub far_y: f32,
    /// Minimum background blur fraction even near the focal plane (`0.0..=1.0`, e.g. `0.15`).
    pub min_bg_fraction: f32,
    /// Specular bokeh highlight bloom boost (`0.0..=0.5`, e.g. `0.18`).
    pub highlight_boost: f32,
}

impl Default for LensBlurParams {
    fn default() -> Self {
        Self {
            max_radius: 14.0,
            focal_y: 0.88,
            far_y: 0.16,
            min_bg_fraction: 0.12,
            highlight_boost: 0.18,
        }
    }
}

/// Apply authentic bleed-free lens bokeh blur to `src` using `subject_mask` (`255` = sharp subject, `0` = bg).
pub fn apply_lens_blur(
    src: &RgbaImageBuf,
    subject_mask: &[u8],
    params: &LensBlurParams,
) -> RgbaImageBuf {
    let w = src.width as usize;
    let h = src.height as usize;
    let n = w * h;
    if n == 0 || subject_mask.len() != n || params.max_radius < 0.5 {
        return src.clone();
    }

    // 1. Build clean background-only weight map (`bg_w = 0` inside subject so cat fur NEVER bleeds!)
    let mut bg_weight = vec![0.0f32; n];
    let mut bg_rgb = vec![[0.0f32; 3]; n];
    let boost = params.highlight_boost.clamp(0.0, 0.8);
    for i in 0..n {
        let alpha_fg = subject_mask[i] as f32 / 255.0;
        // Strict exclusion inside subject core to prevent haloing
        let w_bg = ((1.0 - alpha_fg) * 1.15 - 0.15).clamp(0.0, 1.0);
        let p = i * 4;
        let r = src.data[p] as f32 / 255.0;
        let g = src.data[p + 1] as f32 / 255.0;
        let b = src.data[p + 2] as f32 / 255.0;
        // Subtle bokeh specular highlight weight (creamy circular bokeh disks on bright spots)
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let spec_w = 1.0 + boost * ((lum - 0.72).max(0.0) / 0.28).powi(2) * 2.5;
        let eff_w = w_bg * spec_w;
        bg_weight[i] = eff_w;
        bg_rgb[i] = [r * eff_w, g * eff_w, b * eff_w];
    }

    // 2. Precompute a 4-level bokeh blur pyramid (25%, 50%, 75%, 100% of max_radius)
    //    using normalized 2-pass disc/Gaussian approximation — O(N) & buttery smooth!
    let max_r = params.max_radius.clamp(1.0, 42.0);
    let levels = [0.25f32, 0.50, 0.75, 1.00];
    let pyramid: Vec<Vec<[f32; 3]>> = levels
        .iter()
        .map(|&frac| {
            let rad = ((max_r * frac).round() as usize).max(1);
            normalized_bg_blur(&bg_rgb, &bg_weight, w, h, rad)
        })
        .collect();

    // 3. Composite sharp subject over depth-ramped bokeh background
    let mut out = src.clone();
    let focal_y = params.focal_y.clamp(0.0, 1.0);
    let far_y = params.far_y.clamp(0.0, 1.0);
    let min_frac = params.min_bg_fraction.clamp(0.0, 1.0);
    let span = (focal_y - far_y).abs().max(0.05);

    for y in 0..h {
        let ny = (y as f32 + 0.5) / h as f32;
        // Depth blur fraction ramps smoothly from focal plane (`focal_y`) toward `far_y`
        let raw_depth = if focal_y > far_y {
            ((focal_y - ny) / span).clamp(0.0, 1.0)
        } else {
            ((ny - focal_y) / span).clamp(0.0, 1.0)
        };
        let depth_smooth = raw_depth * raw_depth * (3.0 - 2.0 * raw_depth);
        let blur_frac = (min_frac + (1.0 - min_frac) * depth_smooth).clamp(0.0, 1.0);

        // Interpolate between adjacent pyramid levels
        let scaled = blur_frac * 4.0;
        for x in 0..w {
            let i = y * w + x;
            let fg_a = subject_mask[i] as f32 / 255.0;
            if fg_a >= 0.996 {
                continue;
            }
            let p = i * 4;
            let orig = [
                src.data[p] as f32 / 255.0,
                src.data[p + 1] as f32 / 255.0,
                src.data[p + 2] as f32 / 255.0,
            ];
            let blurred = if scaled <= 1.0 {
                lerp_rgb(orig, pyramid[0][i], scaled)
            } else if scaled <= 2.0 {
                lerp_rgb(pyramid[0][i], pyramid[1][i], scaled - 1.0)
            } else if scaled <= 3.0 {
                lerp_rgb(pyramid[1][i], pyramid[2][i], scaled - 2.0)
            } else {
                lerp_rgb(pyramid[2][i], pyramid[3][i], (scaled - 3.0).clamp(0.0, 1.0))
            };
            let blended = lerp_rgb(blurred, orig, fg_a);
            out.data[p] = (blended[0] * 255.0).round().clamp(0.0, 255.0) as u8;
            out.data[p + 1] = (blended[1] * 255.0).round().clamp(0.0, 255.0) as u8;
            out.data[p + 2] = (blended[2] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[inline]
fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let inv = 1.0 - t;
    [
        a[0] * inv + b[0] * t,
        a[1] * inv + b[1] * t,
        a[2] * inv + b[2] * t,
    ]
}

/// 3-pass normalized separable box blur (converges cleanly to circular Gaussian/disc bokeh)
/// with per-pixel weight normalization so masked foreground pixels contribute ZERO bleed!
fn normalized_bg_blur(
    premul_rgb: &[[f32; 3]],
    weights: &[f32],
    w: usize,
    h: usize,
    radius: usize,
) -> Vec<[f32; 3]> {
    // 2 cascaded box passes with radius ~ 0.72*r give creamy circular bokeh without boxy corners
    let r1 = ((radius as f32 * 0.72).round() as usize).max(1);
    let (mut cur_rgb, mut cur_w) = blur_weighted_pass(premul_rgb, weights, w, h, r1);
    let (next_rgb, next_w) = blur_weighted_pass(&cur_rgb, &cur_w, w, h, r1);
    cur_rgb = next_rgb;
    cur_w = next_w;

    let mut out = vec![[0.0f32; 3]; w * h];
    for i in 0..(w * h) {
        if cur_w[i] > 1e-4 {
            let inv = 1.0 / cur_w[i];
            out[i] = [
                (cur_rgb[i][0] * inv).clamp(0.0, 1.0),
                (cur_rgb[i][1] * inv).clamp(0.0, 1.0),
                (cur_rgb[i][2] * inv).clamp(0.0, 1.0),
            ];
        } else {
            out[i] = [0.0, 0.0, 0.0];
        }
    }
    out
}

fn blur_weighted_pass(
    rgb: &[[f32; 3]],
    weights: &[f32],
    w: usize,
    h: usize,
    r: usize,
) -> (Vec<[f32; 3]>, Vec<f32>) {
    let n = w * h;
    let mut tmp_rgb = vec![[0.0f32; 3]; n];
    let mut tmp_w = vec![0.0f32; n];
    let mut dst_rgb = vec![[0.0f32; 3]; n];
    let mut dst_w = vec![0.0f32; n];
    let win = (r * 2 + 1) as f32;

    for y in 0..h {
        let row = y * w;
        let mut acc = [0.0f32; 3];
        let mut aw = 0.0f32;
        for dx in -(r as isize)..=(r as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            let p = rgb[row + sx];
            acc[0] += p[0];
            acc[1] += p[1];
            acc[2] += p[2];
            aw += weights[row + sx];
        }
        for x in 0..w {
            tmp_rgb[row + x] = [acc[0] / win, acc[1] / win, acc[2] / win];
            tmp_w[row + x] = aw / win;
            let sub_x = (x as isize - r as isize).clamp(0, (w - 1) as isize) as usize;
            let add_x = (x as isize + r as isize + 1).clamp(0, (w - 1) as isize) as usize;
            let sp = rgb[row + sub_x];
            let ap = rgb[row + add_x];
            acc[0] += ap[0] - sp[0];
            acc[1] += ap[1] - sp[1];
            acc[2] += ap[2] - sp[2];
            aw += weights[row + add_x] - weights[row + sub_x];
        }
    }
    for x in 0..w {
        let mut acc = [0.0f32; 3];
        let mut aw = 0.0f32;
        for dy in -(r as isize)..=(r as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            let p = tmp_rgb[sy * w + x];
            acc[0] += p[0];
            acc[1] += p[1];
            acc[2] += p[2];
            aw += tmp_w[sy * w + x];
        }
        for y in 0..h {
            dst_rgb[y * w + x] = [acc[0] / win, acc[1] / win, acc[2] / win];
            dst_w[y * w + x] = aw / win;
            let sub_y = (y as isize - r as isize).clamp(0, (h - 1) as isize) as usize;
            let add_y = (y as isize + r as isize + 1).clamp(0, (h - 1) as isize) as usize;
            let sp = tmp_rgb[sub_y * w + x];
            let ap = tmp_rgb[add_y * w + x];
            acc[0] += ap[0] - sp[0];
            acc[1] += ap[1] - sp[1];
            acc[2] += ap[2] - sp[2];
            aw += tmp_w[add_y * w + x] - tmp_w[sub_y * w + x];
        }
    }
    (dst_rgb, dst_w)
}
