//! Photoshop-grade Frequency Separation Skin Retouching (`磨皮频率分离`):
//!
//! Splits the image into:
//! - **Low Frequency** (color tone, blotches, uneven shadows) smoothed via an edge-preserving
//!   O(N) Guided Filter so facial contours, eyebrows, eyes, and lips stay razor sharp;
//! - **High Frequency** (fine pores, skin grain, eyelashes) reconstructed with controllable
//!   `texture_preserve` and soft-threshold blemish damping (`blemish_soften`), eliminating the
//!   "plastic blur" look of naive Gaussian smoothing.
//! - Optional **YCbCr soft skin-tone detector** (`auto_skin_mask`) so retouching automatically
//!   targets skin pixels while protecting hair, eyes, clothing, and background.

use super::RgbaImageBuf;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrequencySeparationParams {
    /// Separation radius in pixels (`3..=24`, default `9`). Larger radius evens out broader shadows.
    #[serde(default = "default_radius")]
    pub radius: u32,
    /// Low-frequency tone evening strength (`0.0..=1.0`, default `0.65`).
    #[serde(default = "default_smooth")]
    pub smooth_strength: f32,
    /// High-frequency real pore/texture retention (`0.0..=1.2`, default `0.85`).
    /// `1.0` keeps 100% of fine skin pores; `0.7..0.9` gives magazine-grade natural skin.
    #[serde(default = "default_texture")]
    pub texture_preserve: f32,
    /// Softly damp high-frequency blemish spikes (acne/spots) above threshold (`0.0..=1.0`, default `0.35`).
    #[serde(default = "default_blemish")]
    pub blemish_soften: f32,
    /// Automatically restrict smoothing to skin-tone pixels (YCbCr soft probability mask).
    #[serde(default = "default_true")]
    pub auto_skin_mask: bool,
}

fn default_radius() -> u32 {
    9
}
fn default_smooth() -> f32 {
    0.65
}
fn default_texture() -> f32 {
    0.85
}
fn default_blemish() -> f32 {
    0.35
}
fn default_true() -> bool {
    true
}

impl Default for FrequencySeparationParams {
    fn default() -> Self {
        Self {
            radius: default_radius(),
            smooth_strength: default_smooth(),
            texture_preserve: default_texture(),
            blemish_soften: default_blemish(),
            auto_skin_mask: true,
        }
    }
}

/// Apply Photoshop Frequency Separation retouching to `src`, optionally bounded by `region_mask`.
pub fn apply_frequency_separation(
    src: &RgbaImageBuf,
    params: &FrequencySeparationParams,
    region_mask: Option<&[u8]>,
) -> RgbaImageBuf {
    let w = src.width as usize;
    let h = src.height as usize;
    let n = w * h;
    if n == 0 || params.smooth_strength <= 1e-4 {
        return src.clone();
    }

    let r = params.radius.clamp(2, 28) as usize;
    let smooth = params.smooth_strength.clamp(0.0, 1.0);
    let tex_keep = params.texture_preserve.clamp(0.0, 1.25);
    let blemish = params.blemish_soften.clamp(0.0, 1.0);

    // Extract normalized RGB planes + luminance guide
    let mut ch_r = vec![0.0f32; n];
    let mut ch_g = vec![0.0f32; n];
    let mut ch_b = vec![0.0f32; n];
    let mut luma = vec![0.0f32; n];
    for i in 0..n {
        let p = i * 4;
        let rf = src.data[p] as f32 / 255.0;
        let gf = src.data[p + 1] as f32 / 255.0;
        let bf = src.data[p + 2] as f32 / 255.0;
        ch_r[i] = rf;
        ch_g[i] = gf;
        ch_b[i] = bf;
        luma[i] = 0.299 * rf + 0.587 * gf + 0.114 * bf;
    }

    // 1. Edge-preserving base separation (smaller radius + moderate epsilon preserves fine edges)
    let sep_r = (r / 2).max(2);
    let low_r = guided_filter_gray(&luma, &ch_r, w, h, sep_r, 0.008);
    let low_g = guided_filter_gray(&luma, &ch_g, w, h, sep_r, 0.008);
    let low_b = guided_filter_gray(&luma, &ch_b, w, h, sep_r, 0.008);

    // 2. Smooth the LOW-frequency layer more strongly to even out skin tone blotches & harsh shadows
    //    while still respecting strong structural boundaries (eyebrows/nostrils/jawline).
    let eps_low = 0.015 + 0.045 * smooth;
    let even_r = guided_filter_gray(&luma, &low_r, w, h, r, eps_low);
    let even_g = guided_filter_gray(&luma, &low_g, w, h, r, eps_low);
    let even_b = guided_filter_gray(&luma, &low_b, w, h, r, eps_low);

    // 3. Optional YCbCr soft skin mask (smoothed slightly so transitions never show hard lines)
    let skin_weights = if params.auto_skin_mask {
        let raw_skin = compute_soft_skin_mask(src);
        box_mean(&raw_skin, w, h, 3)
    } else {
        vec![1.0f32; n]
    };

    // 4. Reconstruct: Out = lerp(Low, EvenLow, smooth) + damped(High) * tex_keep
    let mut out = src.clone();
    for i in 0..n {
        let rm = match region_mask {
            Some(m) if i < m.len() => m[i] as f32 / 255.0,
            _ => 1.0,
        };
        let eff = (rm * skin_weights[i]).clamp(0.0, 1.0);
        if eff <= 1e-4 {
            continue;
        }

        let hr = ch_r[i] - low_r[i];
        let hg = ch_g[i] - low_g[i];
        let hb = ch_b[i] - low_b[i];

        // Soft-compress isolated large high-frequency blemish spikes (> 0.035) while keeping micro-pores (< 0.025)
        let damp = |h_val: f32| -> f32 {
            let mag = h_val.abs();
            if blemish <= 1e-4 || mag <= 0.025 {
                h_val * tex_keep
            } else {
                let excess = mag - 0.025;
                let damped_mag = 0.025 + excess * (1.0 - blemish * 0.72);
                h_val.signum() * damped_mag * tex_keep
            }
        };

        let lr_out = low_r[i] * (1.0 - smooth) + even_r[i] * smooth;
        let lg_out = low_g[i] * (1.0 - smooth) + even_g[i] * smooth;
        let lb_out = low_b[i] * (1.0 - smooth) + even_b[i] * smooth;

        let rr = (lr_out + damp(hr)).clamp(0.0, 1.0);
        let rg = (lg_out + damp(hg)).clamp(0.0, 1.0);
        let rb = (lb_out + damp(hb)).clamp(0.0, 1.0);

        let inv = 1.0 - eff;
        let p = i * 4;
        out.data[p] = ((ch_r[i] * inv + rr * eff) * 255.0).round().clamp(0.0, 255.0) as u8;
        out.data[p + 1] = ((ch_g[i] * inv + rg * eff) * 255.0).round().clamp(0.0, 255.0) as u8;
        out.data[p + 2] = ((ch_b[i] * inv + rb * eff) * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    out
}

/// Soft YCbCr skin probability (`0.0..=1.0`) covering light, medium, and deeper skin tones,
/// tapering smoothly near boundaries to avoid hard mask transitions.
fn compute_soft_skin_mask(src: &RgbaImageBuf) -> Vec<f32> {
    let n = (src.width as usize) * (src.height as usize);
    let mut out = vec![0.0f32; n];
    for i in 0..n {
        let p = i * 4;
        let r = src.data[p] as f32;
        let g = src.data[p + 1] as f32;
        let b = src.data[p + 2] as f32;
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
        let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;

        // Soft Gaussian-like window centered on classic skin YCbCr gamut (Cb in 77..127, Cr in 133..175)
        let w_cb = soft_range(cb, 77.0, 127.0, 12.0);
        let w_cr = soft_range(cr, 133.0, 175.0, 10.0);
        let w_y = soft_range(y, 45.0, 245.0, 20.0);
        // Protect dark eyes/eyebrows/lashes and very saturated red lips
        let w_not_lip = 1.0 - soft_range(cr, 178.0, 255.0, 8.0);
        out[i] = (w_cb * w_cr * w_y * w_not_lip).clamp(0.0, 1.0);
    }
    out
}

#[inline]
fn soft_range(v: f32, lo: f32, hi: f32, feather: f32) -> f32 {
    if v < lo - feather || v > hi + feather {
        0.0
    } else if v < lo {
        (v - (lo - feather)) / feather
    } else if v > hi {
        ((hi + feather) - v) / feather
    } else {
        1.0
    }
}

/// Fast O(N) Gray-Guided Filter (He et al. 2013) using separable box means.
fn guided_filter_gray(
    guide: &[f32],
    src: &[f32],
    w: usize,
    h: usize,
    radius: usize,
    eps: f32,
) -> Vec<f32> {
    let n = w * h;
    let mean_i = box_mean(guide, w, h, radius);
    let mean_p = box_mean(src, w, h, radius);

    let mut ip = vec![0.0f32; n];
    let mut ii = vec![0.0f32; n];
    for idx in 0..n {
        ip[idx] = guide[idx] * src[idx];
        ii[idx] = guide[idx] * guide[idx];
    }
    let mean_ip = box_mean(&ip, w, h, radius);
    let mean_ii = box_mean(&ii, w, h, radius);

    let mut a = vec![0.0f32; n];
    let mut b = vec![0.0f32; n];
    for idx in 0..n {
        let cov_ip = mean_ip[idx] - mean_i[idx] * mean_p[idx];
        let var_i = (mean_ii[idx] - mean_i[idx] * mean_i[idx]).max(0.0);
        let ai = cov_ip / (var_i + eps);
        a[idx] = ai;
        b[idx] = mean_p[idx] - ai * mean_i[idx];
    }
    let mean_a = box_mean(&a, w, h, radius);
    let mean_b = box_mean(&b, w, h, radius);

    let mut q = vec![0.0f32; n];
    for idx in 0..n {
        q[idx] = (mean_a[idx] * guide[idx] + mean_b[idx]).clamp(0.0, 1.0);
    }
    q
}

fn box_mean(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut tmp = vec![0.0f32; w * h];
    let mut out = vec![0.0f32; w * h];
    let r = radius as isize;

    // Horizontal running prefix sum
    let mut prefix = vec![0.0f64; w + 1];
    for y in 0..h {
        let row = y * w;
        prefix[0] = 0.0;
        for x in 0..w {
            prefix[x + 1] = prefix[x] + src[row + x] as f64;
        }
        for x in 0..w {
            let x0 = (x as isize - r).max(0) as usize;
            let x1 = ((x as isize + r).min(w as isize - 1)) as usize;
            tmp[row + x] = ((prefix[x1 + 1] - prefix[x0]) / (x1 - x0 + 1) as f64) as f32;
        }
    }

    // Vertical running prefix sum
    let mut vprefix = vec![0.0f64; h + 1];
    for x in 0..w {
        vprefix[0] = 0.0;
        for y in 0..h {
            vprefix[y + 1] = vprefix[y] + tmp[y * w + x] as f64;
        }
        for y in 0..h {
            let y0 = (y as isize - r).max(0) as usize;
            let y1 = ((y as isize + r).min(h as isize - 1)) as usize;
            out[y * w + x] = ((vprefix[y1 + 1] - vprefix[y0]) / (y1 - y0 + 1) as f64) as f32;
        }
    }
    out
}
