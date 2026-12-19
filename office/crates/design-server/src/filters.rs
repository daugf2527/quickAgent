//! Non-destructive per-layer painterly post-processing filters on `tiny_skia::Pixmap`:
//! - Fast $O(W \cdot H)$ 3-pass separable Gaussian blur
//! - Directional motion blur (for hair flow, depth-of-field, and streaked sunlight)
//! - Soft luminous bloom / warm halation (for dappled sunlight & glowing eyes/jewelry)
//! - Subtle RGB chromatic aberration fringe
//! - Per-layer Hue / Saturation / Lightness color grading

use crate::model::{GradientMapPreset, LayerFilters};
use tiny_skia::Pixmap;

/// Apply all active filters in `LayerFilters` to a premultiplied RGBA8 `Pixmap`.
pub fn apply_layer_filters(pixmap: &mut Pixmap, filters: LayerFilters, scale: f32) {
    if filters.is_default() {
        return;
    }
    let scale = scale.max(0.25);

    if filters.brightness.abs() > 0.002 || filters.contrast.abs() > 0.002 {
        apply_brightness_contrast(pixmap, filters.brightness, filters.contrast);
    }

    if filters.hue_shift_deg.abs() > 0.05
        || filters.saturation.abs() > 0.002
        || filters.lightness.abs() > 0.002
    {
        apply_hsl_adjust(
            pixmap,
            filters.hue_shift_deg,
            filters.saturation,
            filters.lightness,
        );
    }

    if filters.gradient_map != GradientMapPreset::None && filters.gradient_map_strength > 0.005 {
        apply_gradient_map(
            pixmap,
            filters.gradient_map,
            filters.gradient_map_strength.clamp(0.0, 1.0),
        );
    }

    if filters.blur_px > 0.1 {
        let radius = (filters.blur_px * scale).clamp(0.5, 96.0);
        gaussian_blur_premul(pixmap, radius);
    }

    if filters.motion_blur_px > 0.25 {
        let len = (filters.motion_blur_px * scale).clamp(1.0, 96.0);
        apply_motion_blur_premul(pixmap, len, filters.motion_blur_angle_deg);
    }

    if filters.bloom_strength > 0.005 {
        let radius = (filters.bloom_radius.max(2.0) * scale).clamp(2.0, 96.0);
        apply_bloom_premul(pixmap, filters.bloom_strength.clamp(0.0, 2.0), radius);
    }

    if filters.chromatic_aberration_px > 0.1 {
        let shift = (filters.chromatic_aberration_px * scale).clamp(0.25, 24.0);
        apply_chromatic_aberration_premul(pixmap, shift);
    }
}

/// 3-pass separable box blur approximating a true Gaussian kernel in $O(W \cdot H)$ time.
/// Operates directly on premultiplied RGBA8 to prevent dark fringing around transparent borders.
pub fn gaussian_blur_premul(pixmap: &mut Pixmap, sigma: f32) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    if w < 2 || h < 2 || sigma <= 0.25 {
        return;
    }
    let boxes = boxes_for_gauss(sigma, 3);
    let data = pixmap.data_mut();
    let mut tmp = vec![0u8; data.len()];

    for r in boxes {
        if r == 0 {
            continue;
        }
        box_blur_h(data, &mut tmp, w, h, r);
        box_blur_v(&tmp, data, w, h, r);
    }
}

fn boxes_for_gauss(sigma: f32, n: usize) -> Vec<usize> {
    let w_ideal = ((12.0 * sigma * sigma / n as f32) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as usize;
    if wl % 2 == 0 {
        wl = wl.saturating_sub(1);
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let m_ideal = (12.0 * sigma * sigma
        - (n * wl * wl) as f32
        - (4 * n * wl) as f32
        - (3 * n) as f32)
        / (-4.0 * wl as f32 - 4.0);
    let m = m_ideal.round().clamp(0.0, n as f32) as usize;
    (0..n)
        .map(|i| {
            let width = if i < m { wl } else { wu };
            (width.saturating_sub(1)) / 2
        })
        .collect()
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let div = (2 * r + 1) as f32;
    let inv = 1.0 / div;
    for y in 0..h {
        let row = y * w;
        let first = row * 4;
        let mut acc = [
            src[first] as i32 * (r + 1) as i32,
            src[first + 1] as i32 * (r + 1) as i32,
            src[first + 2] as i32 * (r + 1) as i32,
            src[first + 3] as i32 * (r + 1) as i32,
        ];
        for j in 1..=r {
            let idx = (row + j.min(w - 1)) * 4;
            for c in 0..4 {
                acc[c] += src[idx + c] as i32;
            }
        }
        for x in 0..w {
            let add_idx = (row + (x + r).min(w - 1)) * 4;
            let sub_idx = if x > r { (row + x - r - 1) * 4 } else { first };
            let out_idx = (row + x) * 4;
            if x > 0 {
                for c in 0..4 {
                    acc[c] += src[add_idx + c] as i32 - src[sub_idx + c] as i32;
                }
            }
            for c in 0..4 {
                dst[out_idx + c] = (acc[c] as f32 * inv).clamp(0.0, 255.0).round() as u8;
            }
        }
    }
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let div = (2 * r + 1) as f32;
    let inv = 1.0 / div;
    for x in 0..w {
        let first = x * 4;
        let mut acc = [
            src[first] as i32 * (r + 1) as i32,
            src[first + 1] as i32 * (r + 1) as i32,
            src[first + 2] as i32 * (r + 1) as i32,
            src[first + 3] as i32 * (r + 1) as i32,
        ];
        for j in 1..=r {
            let idx = (j.min(h - 1) * w + x) * 4;
            for c in 0..4 {
                acc[c] += src[idx + c] as i32;
            }
        }
        for y in 0..h {
            let add_idx = ((y + r).min(h - 1) * w + x) * 4;
            let sub_idx = if y > r {
                ((y - r - 1) * w + x) * 4
            } else {
                first
            };
            let out_idx = (y * w + x) * 4;
            if y > 0 {
                for c in 0..4 {
                    acc[c] += src[add_idx + c] as i32 - src[sub_idx + c] as i32;
                }
            }
            for c in 0..4 {
                dst[out_idx + c] = (acc[c] as f32 * inv).clamp(0.0, 255.0).round() as u8;
            }
        }
    }
}

fn sample_premul_bilinear(src: &[u8], w: usize, h: usize, fx: f32, fy: f32) -> [f32; 4] {
    if fx < -0.5 || fy < -0.5 || fx > (w as f32 - 0.5) || fy > (h as f32 - 0.5) {
        return [0.0; 4];
    }
    let cx = fx.clamp(0.0, (w - 1) as f32);
    let cy = fy.clamp(0.0, (h - 1) as f32);
    let x0 = cx.floor() as usize;
    let y0 = cy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = cx - x0 as f32;
    let ty = cy - y0 as f32;

    let i00 = (y0 * w + x0) * 4;
    let i10 = (y0 * w + x1) * 4;
    let i01 = (y1 * w + x0) * 4;
    let i11 = (y1 * w + x1) * 4;

    let mut out = [0.0f32; 4];
    for c in 0..4 {
        let top = src[i00 + c] as f32 + (src[i10 + c] as f32 - src[i00 + c] as f32) * tx;
        let bot = src[i01 + c] as f32 + (src[i11 + c] as f32 - src[i01 + c] as f32) * tx;
        out[c] = top + (bot - top) * ty;
    }
    out
}

fn apply_motion_blur_premul(pixmap: &mut Pixmap, length: f32, angle_deg: f32) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    if w < 2 || h < 2 {
        return;
    }
    let rad = angle_deg.to_radians();
    let dx = rad.cos();
    let dy = rad.sin();
    let samples = ((length * 1.5).ceil() as i32).clamp(5, 33) | 1;
    let half = samples / 2;
    let step = length / samples as f32;
    let src = pixmap.data().to_vec();
    let dst = pixmap.data_mut();

    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            let mut w_sum = 0.0f32;
            for k in -half..=half {
                // Soft triangular weight so directional streak tapers gracefully
                let weight = 1.0 - (k.abs() as f32 / (half as f32 + 1.0)) * 0.55;
                let s = sample_premul_bilinear(
                    &src,
                    w,
                    h,
                    x as f32 + dx * (k as f32 * step),
                    y as f32 + dy * (k as f32 * step),
                );
                for c in 0..4 {
                    acc[c] += s[c] * weight;
                }
                w_sum += weight;
            }
            let out_idx = (y * w + x) * 4;
            let inv = 1.0 / w_sum.max(1e-4);
            for c in 0..4 {
                dst[out_idx + c] = (acc[c] * inv).clamp(0.0, 255.0).round() as u8;
            }
        }
    }
}

fn apply_bloom_premul(pixmap: &mut Pixmap, strength: f32, radius: f32) {
    let w = pixmap.width();
    let h = pixmap.height();
    let Some(mut glow) = Pixmap::new(w, h) else {
        return;
    };
    // Soft luminous shoulder extraction: highlights bloom strongly while dark shadows stay clean
    let src = pixmap.data();
    let gdata = glow.data_mut();
    for (sp, gp) in src.chunks_exact(4).zip(gdata.chunks_exact_mut(4)) {
        let a = sp[3] as f32 / 255.0;
        if a <= 0.004 {
            continue;
        }
        let r = sp[0] as f32 / 255.0;
        let g = sp[1] as f32 / 255.0;
        let b = sp[2] as f32 / 255.0;
        let lum = (0.299 * r + 0.587 * g + 0.114 * b) / a.max(1e-4);
        let boost = ((lum - 0.35) / 0.65).clamp(0.0, 1.0);
        let factor = 0.25 + 0.75 * boost * boost;
        // Pure neutral luminous bloom so white, cool-cyan, and pink highlights glow cleanly without orange tinting
        gp[0] = ((r * factor).min(a) * 255.0).round() as u8;
        gp[1] = ((g * factor).min(a) * 255.0).round() as u8;
        gp[2] = ((b * factor).min(a) * 255.0).round() as u8;
        gp[3] = ((a * factor) * 255.0).round() as u8;
    }

    gaussian_blur_premul(&mut glow, radius);

    let dst = pixmap.data_mut();
    let gsrc = glow.data();
    for (dp, gp) in dst.chunks_exact_mut(4).zip(gsrc.chunks_exact(4)) {
        let ga = (gp[3] as f32 / 255.0) * strength;
        if ga <= 0.001 {
            continue;
        }
        let da = dp[3] as f32 / 255.0;
        let out_a = (da + ga * (1.0 - da)).clamp(0.0, 1.0);
        let r = (dp[0] as f32 + gp[0] as f32 * strength).clamp(0.0, out_a * 255.0);
        let g = (dp[1] as f32 + gp[1] as f32 * strength).clamp(0.0, out_a * 255.0);
        let b = (dp[2] as f32 + gp[2] as f32 * strength).clamp(0.0, out_a * 255.0);
        dp[0] = r.round() as u8;
        dp[1] = g.round() as u8;
        dp[2] = b.round() as u8;
        dp[3] = (out_a * 255.0).round() as u8;
    }
}

fn apply_chromatic_aberration_premul(pixmap: &mut Pixmap, shift: f32) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    if w < 3 || h < 3 {
        return;
    }
    let src = pixmap.data().to_vec();
    let dst = pixmap.data_mut();
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let inv_diag = 1.0 / (cx * cx + cy * cy).sqrt().max(1.0);

    for y in 0..h {
        for x in 0..w {
            // Subtle radial-weighted shift (stronger near frame edges, gentle in center)
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist_w = 0.35 + 0.65 * (dx * dx + dy * dy).sqrt() * inv_diag;
            let sx = shift * dist_w;
            let sr = sample_premul_bilinear(&src, w, h, x as f32 + sx, y as f32);
            let sg_idx = (y * w + x) * 4;
            let sb = sample_premul_bilinear(&src, w, h, x as f32 - sx, y as f32);
            let out_a = (src[sg_idx + 3] as f32)
                .max(sr[3])
                .max(sb[3])
                .clamp(0.0, 255.0);
            dst[sg_idx] = sr[0].clamp(0.0, out_a).round() as u8;
            dst[sg_idx + 1] = (src[sg_idx + 1] as f32).clamp(0.0, out_a).round() as u8;
            dst[sg_idx + 2] = sb[2].clamp(0.0, out_a).round() as u8;
            dst[sg_idx + 3] = out_a.round() as u8;
        }
    }
}

fn apply_hsl_adjust(pixmap: &mut Pixmap, hue_deg: f32, sat_delta: f32, light_delta: f32) {
    let data = pixmap.data_mut();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as f32 / 255.0;
        if a <= 0.002 {
            continue;
        }
        let inv_a = 1.0 / a;
        let r = (px[0] as f32 / 255.0 * inv_a).clamp(0.0, 1.0);
        let g = (px[1] as f32 / 255.0 * inv_a).clamp(0.0, 1.0);
        let b = (px[2] as f32 / 255.0 * inv_a).clamp(0.0, 1.0);
        let (mut h, mut s, mut l) = rgb_to_hsl(r, g, b);
        h = (h + hue_deg / 360.0).rem_euclid(1.0);
        s = (s + sat_delta).clamp(0.0, 1.0);
        l = (l + light_delta).clamp(0.0, 1.0);
        let (nr, ng, nb) = hsl_to_rgb(h, s, l);
        px[0] = (nr * a * 255.0).clamp(0.0, 255.0).round() as u8;
        px[1] = (ng * a * 255.0).clamp(0.0, 255.0).round() as u8;
        px[2] = (nb * a * 255.0).clamp(0.0, 255.0).round() as u8;
    }
}

pub(crate) fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min).max(1e-6)
    } else {
        d / (max + min).max(1e-6)
    };
    let mut h = if (max - r).abs() <= 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

pub(crate) fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s <= 1e-6 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| -> f32 {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (hue2rgb(h + 1.0 / 3.0), hue2rgb(h), hue2rgb(h - 1.0 / 3.0))
}

fn apply_brightness_contrast(pixmap: &mut Pixmap, brightness: f32, contrast: f32) {
    let b_off = brightness.clamp(-0.5, 0.5);
    let c_fac = (1.0 + contrast.clamp(-0.5, 0.5) * 1.4).max(0.25);
    let data = pixmap.data_mut();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as f32 / 255.0;
        if a <= 0.002 {
            continue;
        }
        let inv_a = 1.0 / a;
        for ch in 0..3 {
            let v = (px[ch] as f32 / 255.0 * inv_a).clamp(0.0, 1.0);
            let out = ((v - 0.5) * c_fac + 0.5 + b_off).clamp(0.0, 1.0);
            px[ch] = (out * a * 255.0).clamp(0.0, 255.0).round() as u8;
        }
    }
}

fn gradient_map_stops(preset: GradientMapPreset) -> [(f32, [f32; 3]); 4] {
    match preset {
        GradientMapPreset::None => [
            (0.0, [0.0, 0.0, 0.0]),
            (0.35, [0.35, 0.35, 0.35]),
            (0.7, [0.7, 0.7, 0.7]),
            (1.0, [1.0, 1.0, 1.0]),
        ],
        GradientMapPreset::TealOrange => [
            (0.0, [0.04, 0.11, 0.19]),
            (0.35, [0.09, 0.36, 0.44]),
            (0.72, [0.92, 0.56, 0.32]),
            (1.0, [1.00, 0.94, 0.84]),
        ],
        GradientMapPreset::WarmSunset => [
            (0.0, [0.13, 0.06, 0.18]),
            (0.38, [0.64, 0.22, 0.34]),
            (0.74, [0.96, 0.62, 0.28]),
            (1.0, [1.00, 0.95, 0.82]),
        ],
        GradientMapPreset::CyberNeon => [
            (0.0, [0.05, 0.04, 0.16]),
            (0.36, [0.36, 0.12, 0.62]),
            (0.72, [0.96, 0.26, 0.62]),
            (1.0, [0.56, 0.98, 1.00]),
        ],
        GradientMapPreset::InkMonochrome => [
            (0.0, [0.06, 0.07, 0.09]),
            (0.38, [0.28, 0.31, 0.34]),
            (0.74, [0.72, 0.73, 0.71]),
            (1.0, [0.97, 0.96, 0.93]),
        ],
        GradientMapPreset::SakuraPastel => [
            (0.0, [0.18, 0.14, 0.28]),
            (0.38, [0.62, 0.44, 0.64]),
            (0.74, [0.96, 0.72, 0.78]),
            (1.0, [1.00, 0.96, 0.97]),
        ],
        GradientMapPreset::EmeraldNoir => [
            (0.0, [0.03, 0.08, 0.09]),
            (0.38, [0.06, 0.32, 0.28]),
            (0.74, [0.24, 0.72, 0.56]),
            (1.0, [0.90, 0.98, 0.94]),
        ],
    }
}

fn sample_gradient_map(preset: GradientMapPreset, lum: f32) -> [f32; 3] {
    let stops = gradient_map_stops(preset);
    let t = lum.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        if t <= w[1].0 {
            let span = (w[1].0 - w[0].0).max(1e-4);
            let f = ((t - w[0].0) / span).clamp(0.0, 1.0);
            return crate::raster::mix_oklab_srgb(w[0].1, w[1].1, f);
        }
    }
    stops[3].1
}

/// Photoshop-style cinematic Gradient Map (`渐变映射`): maps perceptual Rec.709 luminance
/// through a 4-stop Oklab-interpolated color ramp and blends cleanly by `strength`.
pub fn apply_gradient_map(pixmap: &mut Pixmap, preset: GradientMapPreset, strength: f32) {
    let s = strength.clamp(0.0, 1.0);
    if preset == GradientMapPreset::None || s <= 0.004 {
        return;
    }
    let data = pixmap.data_mut();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as f32 / 255.0;
        if a <= 0.002 {
            continue;
        }
        let inv_a = 1.0 / a;
        let r = (px[0] as f32 / 255.0 * inv_a).clamp(0.0, 1.0);
        let g = (px[1] as f32 / 255.0 * inv_a).clamp(0.0, 1.0);
        let b = (px[2] as f32 / 255.0 * inv_a).clamp(0.0, 1.0);
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let mapped = sample_gradient_map(preset, lum);
        let out_r = r + (mapped[0] - r) * s;
        let out_g = g + (mapped[1] - g) * s;
        let out_b = b + (mapped[2] - b) * s;
        px[0] = (out_r * a * 255.0).clamp(0.0, 255.0).round() as u8;
        px[1] = (out_g * a * 255.0).clamp(0.0, 255.0).round() as u8;
        px[2] = (out_b * a * 255.0).clamp(0.0, 255.0).round() as u8;
    }
}

/// Non-destructive artist value-study / proof viewing mode (`明度观察` / `黑白二分`).
/// Used both in the Desktop Design Studio viewport and in AI `design__ruler_view` comparisons
/// so humans and agents inspect exact light/shadow value shapes without mutating the artwork.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValueCheckMode {
    /// Original full color (`原彩`).
    #[default]
    Color,
    /// Rec.709 perceptual grayscale (`黑白灰`, Photoshop Ctrl+Shift+U value check).
    Grayscale,
    /// Classic 2-value Notan light/shadow split (`黑白二分`).
    Value2Band,
    /// 4-value academy posterization (`四阶二分`: deep / shadow / mid-light / highlight).
    Value4Band,
}

impl ValueCheckMode {
    pub const ALL: [Self; 4] = [
        Self::Color,
        Self::Grayscale,
        Self::Value2Band,
        Self::Value4Band,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Color => "原彩",
            Self::Grayscale => "黑白",
            Self::Value2Band => "二分",
            Self::Value4Band => "四阶",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Color => "",
            Self::Grayscale => "GRAY",
            Self::Value2Band => "2-VAL",
            Self::Value4Band => "4-VAL",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Grayscale => "grayscale",
            Self::Value2Band => "value_2band",
            Self::Value4Band => "value_4band",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Color => Self::Grayscale,
            Self::Grayscale => Self::Value2Band,
            Self::Value2Band => Self::Value4Band,
            Self::Value4Band => Self::Color,
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "color" | "rgb" | "normal" => Some(Self::Color),
            "grayscale" | "gray" | "grey" | "bw" | "value" => Some(Self::Grayscale),
            "value_2band" | "notan" | "2band" | "binary" | "two_value" => Some(Self::Value2Band),
            "value_4band" | "4band" | "posterize" | "four_value" => Some(Self::Value4Band),
            _ => None,
        }
    }
}

/// Transform a straight (unpremultiplied) RGBA8 buffer into the requested `ValueCheckMode`,
/// preserving pixel alpha cleanly.
pub fn apply_value_check_rgba(rgba: &mut [u8], mode: ValueCheckMode) {
    if mode == ValueCheckMode::Color {
        return;
    }
    for px in rgba.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let lum = (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32)
            .clamp(0.0, 255.0);
        let out = match mode {
            ValueCheckMode::Color => unreachable!(),
            ValueCheckMode::Grayscale => lum.round() as u8,
            ValueCheckMode::Value2Band => {
                if lum >= 128.0 {
                    242
                } else {
                    26
                }
            }
            ValueCheckMode::Value4Band => {
                if lum < 64.0 {
                    26
                } else if lum < 128.0 {
                    92
                } else if lum < 192.0 {
                    172
                } else {
                    242
                }
            }
        };
        px[0] = out;
        px[1] = out;
        px[2] = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaussian_blur_does_not_smear_border_pixels_across_canvas() {
        let w = 64u32;
        let h = 64u32;
        let mut pm = Pixmap::new(w, h).expect("pixmap");
        let data = pm.data_mut();
        // Bright opaque top-left border (x < 6 or y < 6) against fully transparent interior.
        for y in 0..h as usize {
            for x in 0..w as usize {
                let idx = (y * w as usize + x) * 4;
                if x < 6 && y < 6 {
                    data[idx] = 240;
                    data[idx + 1] = 180;
                    data[idx + 2] = 60;
                    data[idx + 3] = 255;
                }
            }
        }

        gaussian_blur_premul(&mut pm, 3.0);

        // Far interior pixels (well beyond 3-pass blur support) must stay completely clean (0).
        let out = pm.data();
        for y in 30..h as usize {
            for x in 30..w as usize {
                let idx = (y * w as usize + x) * 4;
                assert_eq!(
                    &out[idx..idx + 4],
                    &[0, 0, 0, 0],
                    "border color smeared into interior at ({x}, {y})"
                );
            }
        }
        // Directly below top-left border (x = 2, y = 40) must also stay 0 (no vertical streak).
        let below_idx = (40 * w as usize + 2) * 4;
        assert_eq!(&out[below_idx..below_idx + 4], &[0, 0, 0, 0]);
        // Directly right of top-left border (x = 40, y = 2) must also stay 0 (no horizontal streak).
        let right_idx = (2 * w as usize + 40) * 4;
        assert_eq!(&out[right_idx..right_idx + 4], &[0, 0, 0, 0]);
    }

    #[test]
    fn box_blur_matches_naive_reference_on_edge_cases() {
        for &(w, h, r) in &[(12usize, 9usize, 2usize), (3, 3, 5), (20, 15, 4)] {
            let mut src = vec![0u8; w * h * 4];
            for (i, b) in src.iter_mut().enumerate() {
                *b = ((i * 37 + 13) % 251) as u8;
            }
            let mut dst_h = vec![0u8; src.len()];
            box_blur_h(&src, &mut dst_h, w, h, r);
            let div = (2 * r + 1) as f32;
            for y in 0..h {
                for x in 0..w {
                    let mut sum = [0i32; 4];
                    for d in -(r as isize)..=(r as isize) {
                        let sx = (x as isize + d).clamp(0, w as isize - 1) as usize;
                        let idx = (y * w + sx) * 4;
                        for c in 0..4 {
                            sum[c] += src[idx + c] as i32;
                        }
                    }
                    let out_idx = (y * w + x) * 4;
                    for c in 0..4 {
                        let expected = (sum[c] as f32 / div).clamp(0.0, 255.0).round() as u8;
                        assert_eq!(dst_h[out_idx + c], expected, "box_blur_h mismatch at ({x},{y}) c={c}");
                    }
                }
            }

            let mut dst_v = vec![0u8; src.len()];
            box_blur_v(&src, &mut dst_v, w, h, r);
            for y in 0..h {
                for x in 0..w {
                    let mut sum = [0i32; 4];
                    for d in -(r as isize)..=(r as isize) {
                        let sy = (y as isize + d).clamp(0, h as isize - 1) as usize;
                        let idx = (sy * w + x) * 4;
                        for c in 0..4 {
                            sum[c] += src[idx + c] as i32;
                        }
                    }
                    let out_idx = (y * w + x) * 4;
                    for c in 0..4 {
                        let expected = (sum[c] as f32 / div).clamp(0.0, 255.0).round() as u8;
                        assert_eq!(dst_v[out_idx + c], expected, "box_blur_v mismatch at ({x},{y}) c={c}");
                    }
                }
            }
        }
    }

    #[test]
    fn value_check_modes_transform_luminance_and_preserve_alpha() {
        let mut buf = vec![
            10, 10, 10, 255,    // deep dark
            100, 90, 80, 200,   // dark midtone
            160, 150, 140, 255, // light midtone
            250, 240, 230, 128, // highlight
            200, 10, 10, 0,     // transparent pixel stays untouched
        ];
        let mut gray = buf.clone();
        apply_value_check_rgba(&mut gray, ValueCheckMode::Grayscale);
        assert_eq!(gray[0], gray[1]);
        assert_eq!(gray[1], gray[2]);
        assert_eq!(gray[7], 200);
        assert_eq!(&gray[16..20], &[200, 10, 10, 0]);

        let mut notan = buf.clone();
        apply_value_check_rgba(&mut notan, ValueCheckMode::Value2Band);
        assert_eq!(&notan[0..4], &[26, 26, 26, 255]);
        assert_eq!(&notan[4..8], &[26, 26, 26, 200]);
        assert_eq!(&notan[8..12], &[242, 242, 242, 255]);
        assert_eq!(&notan[12..16], &[242, 242, 242, 128]);

        apply_value_check_rgba(&mut buf, ValueCheckMode::Value4Band);
        assert_eq!(buf[0], 26);
        assert_eq!(buf[4], 92);
        assert_eq!(buf[8], 172);
        assert_eq!(buf[12], 242);
    }
}
