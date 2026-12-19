//! Fast SIMD-friendly vector template matching, edge-gradient cosine similarity,
//! multi-scale DPI adaptation, edge-anchor prediction, and region diffing.
//!
//! Pure Rust (zero external ML/OpenCV dependencies):
//! - Pre-normalizes every pinned patch into contiguous `f32` unit vectors (RGB, subsampled Luma,
//!   and Sobel `(gx, gy)` edge gradients) so inner loops auto-vectorize cleanly via 8-lane unrolling.
//! - Runs a 3-stage search (exact predicted point -> ±24px tight neighborhood -> wide coarse-to-fine).
//! - Automatically falls back to cross-DPI multi-scale search (`1.25x`, `0.8x`, `1.5x`, `0.667x`)
//!   when native `1.0x` misses (e.g., dragging a window across monitors with different DPI scaling).
use anyhow::{Result, ensure};
use image::RgbaImage;
use serde::Serialize;

pub(super) const DEFAULT_PATCH_W: u32 = 64;
pub(super) const DEFAULT_PATCH_H: u32 = 36;
pub(super) const MIN_PATCH_DIM: u32 = 12;
pub(super) const MAX_PATCH_DIM: u32 = 192;
pub(super) const DEFAULT_MIN_SCORE: f32 = 0.82;
pub(super) const DEFAULT_SEARCH_RADIUS: u32 = 240;

/// Common cross-monitor DPI ratios relative to 1.0x (100% <-> 125% <-> 150%).
const FALLBACK_DPI_SCALES: &[f32] = &[1.25, 0.8, 1.5, 0.667];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AnchorEdge {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl AnchorEdge {
    pub(super) fn parse(s: &str) -> Option<Self> {
        match s {
            "top_left" => Some(Self::TopLeft),
            "top_right" => Some(Self::TopRight),
            "bottom_left" => Some(Self::BottomLeft),
            "bottom_right" => Some(Self::BottomRight),
            _ => None,
        }
    }

    pub(super) fn auto_for(cx: u32, cy: u32, win_w: u32, win_h: u32) -> Self {
        let right = cx.saturating_mul(2) >= win_w;
        let bottom = cy.saturating_mul(2) >= win_h;
        match (right, bottom) {
            (false, false) => Self::TopLeft,
            (true, false) => Self::TopRight,
            (false, true) => Self::BottomLeft,
            (true, true) => Self::BottomRight,
        }
    }

    /// Compute edge-relative offsets `(ex, ey)` from `(cx, cy)` inside `(win_w, win_h)`.
    pub(super) fn edge_offset(self, cx: u32, cy: u32, win_w: u32, win_h: u32) -> (i32, i32) {
        let dx = match self {
            Self::TopLeft | Self::BottomLeft => cx as i32,
            Self::TopRight | Self::BottomRight => (win_w as i32) - (cx as i32),
        };
        let dy = match self {
            Self::TopLeft | Self::TopRight => cy as i32,
            Self::BottomLeft | Self::BottomRight => (win_h as i32) - (cy as i32),
        };
        (dx, dy)
    }

    /// Predict the button's expected center `(cx, cy)` inside a resized window `(live_w, live_h)`.
    pub(super) fn predict(self, edge_offset: (i32, i32), live_w: u32, live_h: u32) -> (u32, u32) {
        let px = match self {
            Self::TopLeft | Self::BottomLeft => edge_offset.0,
            Self::TopRight | Self::BottomRight => (live_w as i32) - edge_offset.0,
        };
        let py = match self {
            Self::TopLeft | Self::TopRight => edge_offset.1,
            Self::BottomLeft | Self::BottomRight => (live_h as i32) - edge_offset.1,
        };
        (
            px.clamp(0, live_w.saturating_sub(1) as i32) as u32,
            py.clamp(0, live_h.saturating_sub(1) as i32) as u32,
        )
    }
}

/// Decoded raw (ruler-free) window capture kept in contiguous RGB + Luma buffers.
#[derive(Clone)]
pub(super) struct RawCapture {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    pub luma: Vec<u8>,
}

impl RawCapture {
    pub(super) fn from_rgba(img: &RgbaImage) -> Self {
        let (width, height) = img.dimensions();
        let n = (width as usize) * (height as usize);
        let mut rgb = Vec::with_capacity(n * 3);
        let mut luma = Vec::with_capacity(n);
        for px in img.pixels() {
            let [r, g, b, _] = px.0;
            rgb.push(r);
            rgb.push(g);
            rgb.push(b);
            luma.push(
                ((77u32 * u32::from(r) + 150u32 * u32::from(g) + 29u32 * u32::from(b)) >> 8) as u8,
            );
        }
        Self {
            width,
            height,
            rgb,
            luma,
        }
    }

    pub(super) fn to_rgba(&self) -> RgbaImage {
        let mut out = RgbaImage::new(self.width, self.height);
        for (i, px) in out.pixels_mut().enumerate() {
            let base = i * 3;
            *px = image::Rgba([self.rgb[base], self.rgb[base + 1], self.rgb[base + 2], 255]);
        }
        out
    }
}

/// Clean ruler-free patch pre-encoded into contiguous `f32` unit vectors for SIMD dot products.
#[derive(Clone)]
pub(super) struct Patch {
    pub width: u32,
    pub height: u32,
    /// Offset from the patch's top-left corner to the exact target center point.
    pub center_offset_x: u32,
    pub center_offset_y: u32,
    pub rgb: Vec<u8>,
    /// Zero-mean unit-length RGB vector (`3 * width * height` floats) for SIMD cosine similarity.
    pub rgb_unit: Vec<f32>,
    pub rgb_mean: [f32; 3],
    pub has_rgb_energy: bool,
    /// Subsampled zero-mean unit-length luma vector for fast coarse scanning.
    pub coarse_step: usize,
    pub coarse_unit: Vec<f32>,
    pub coarse_luma_mean: f32,
    pub has_coarse_energy: bool,
    /// Normalized Sobel edge-gradient vector `(gx, gy)` interleaved (`2 * (w-2) * (h-2)` floats).
    pub grad_unit: Vec<f32>,
    pub has_grad_energy: bool,
    pub std_dev: f32,
}

impl Patch {
    pub(super) fn contrast_score(&self) -> f32 {
        (self.std_dev / 64.0).clamp(0.0, 1.0)
    }

    pub(super) fn is_low_contrast(&self) -> bool {
        self.std_dev < 6.0
    }

    fn from_buffers(
        width: u32,
        height: u32,
        center_offset_x: u32,
        center_offset_y: u32,
        rgb: Vec<u8>,
        luma: Vec<u8>,
    ) -> Self {
        let pw = width as usize;
        let ph = height as usize;
        let n = pw * ph;
        let nf = n as f64;

        let mut sum_l = 0.0f64;
        for &v in &luma {
            sum_l += f64::from(v);
        }
        let luma_mean = (sum_l / nf) as f32;

        let mut sq_l = 0.0f64;
        for &v in &luma {
            let d = f64::from(v) - f64::from(luma_mean);
            sq_l += d * d;
        }
        let std_dev = (sq_l / nf).sqrt() as f32;

        // 1. Pre-compute zero-mean unit-length RGB vector (`rgb_unit`)
        let mut sum_rgb = [0.0f64; 3];
        for px in rgb.chunks_exact(3) {
            sum_rgb[0] += f64::from(px[0]);
            sum_rgb[1] += f64::from(px[1]);
            sum_rgb[2] += f64::from(px[2]);
        }
        let rgb_mean = [
            (sum_rgb[0] / nf) as f32,
            (sum_rgb[1] / nf) as f32,
            (sum_rgb[2] / nf) as f32,
        ];
        let mut rgb_unit = Vec::with_capacity(n * 3);
        let mut sq_rgb = 0.0f64;
        for px in rgb.chunks_exact(3) {
            for c in 0..3 {
                let d = f32::from(px[c]) - rgb_mean[c];
                rgb_unit.push(d);
                sq_rgb += f64::from(d) * f64::from(d);
            }
        }
        let rgb_norm = sq_rgb.sqrt() as f32;
        let has_rgb_energy = rgb_norm >= 1e-3 && std_dev >= 6.0;
        if has_rgb_energy {
            let inv = 1.0 / rgb_norm;
            for v in &mut rgb_unit {
                *v *= inv;
            }
        }

        // 2. Pre-compute subsampled zero-mean unit-length luma vector for fast coarse scans
        let coarse_step = if pw >= 32 && ph >= 24 { 2usize } else { 1usize };
        let mut coarse_raw = Vec::with_capacity((pw / coarse_step + 1) * (ph / coarse_step + 1));
        let mut sum_c = 0.0f64;
        let mut row = 0usize;
        while row < ph {
            let r_off = row * pw;
            let mut col = 0usize;
            while col < pw {
                let v = f32::from(luma[r_off + col]);
                coarse_raw.push(v);
                sum_c += f64::from(v);
                col += coarse_step;
            }
            row += coarse_step;
        }
        let coarse_luma_mean = if coarse_raw.is_empty() {
            0.0
        } else {
            (sum_c / coarse_raw.len() as f64) as f32
        };
        let mut sq_c = 0.0f64;
        for v in &mut coarse_raw {
            *v -= coarse_luma_mean;
            sq_c += f64::from(*v) * f64::from(*v);
        }
        let coarse_norm = sq_c.sqrt() as f32;
        let has_coarse_energy = coarse_norm >= 1e-3 && std_dev >= 6.0;
        if has_coarse_energy {
            let inv = 1.0 / coarse_norm;
            for v in &mut coarse_raw {
                *v *= inv;
            }
        }

        // 3. Pre-compute Sobel edge-gradient unit vector `(gx, gy)` interleaved
        let (grad_unit, has_grad_energy) = compute_patch_gradient_unit(&luma, pw, ph);

        Self {
            width,
            height,
            center_offset_x,
            center_offset_y,
            rgb,
            rgb_unit,
            rgb_mean,
            has_rgb_energy,
            coarse_step,
            coarse_unit: coarse_raw,
            coarse_luma_mean,
            has_coarse_energy,
            grad_unit,
            has_grad_energy,
            std_dev,
        }
    }
}

fn compute_patch_gradient_unit(luma: &[u8], pw: usize, ph: usize) -> (Vec<f32>, bool) {
    if pw < 4 || ph < 4 {
        return (Vec::new(), false);
    }
    let gw = pw - 2;
    let gh = ph - 2;
    let mut grad = Vec::with_capacity(gw * gh * 2);
    let mut sq = 0.0f64;
    for y in 1..(ph - 1) {
        let r0 = (y - 1) * pw;
        let r1 = y * pw;
        let r2 = (y + 1) * pw;
        for x in 1..(pw - 1) {
            let tl = i32::from(luma[r0 + x - 1]);
            let tc = i32::from(luma[r0 + x]);
            let tr = i32::from(luma[r0 + x + 1]);
            let ml = i32::from(luma[r1 + x - 1]);
            let mr = i32::from(luma[r1 + x + 1]);
            let bl = i32::from(luma[r2 + x - 1]);
            let bc = i32::from(luma[r2 + x]);
            let br = i32::from(luma[r2 + x + 1]);

            let gx = ((tr + 2 * mr + br) - (tl + 2 * ml + bl)) as f32;
            let gy = ((bl + 2 * bc + br) - (tl + 2 * tc + tr)) as f32;
            grad.push(gx);
            grad.push(gy);
            sq += f64::from(gx) * f64::from(gx) + f64::from(gy) * f64::from(gy);
        }
    }
    let norm = sq.sqrt() as f32;
    if norm < 20.0 {
        return (grad, false);
    }
    let inv = 1.0 / norm;
    for v in &mut grad {
        *v *= inv;
    }
    (grad, true)
}

/// Bilinearly rescale a tiny template patch for cross-DPI monitor adaptation.
pub(super) fn rescale_patch(patch: &Patch, scale: f32) -> Option<Patch> {
    let new_w = ((patch.width as f32) * scale).round() as u32;
    let new_h = ((patch.height as f32) * scale).round() as u32;
    if new_w < MIN_PATCH_DIM || new_h < MIN_PATCH_DIM || new_w > MAX_PATCH_DIM * 2 || new_h > MAX_PATCH_DIM * 2 {
        return None;
    }
    let sw = patch.width as usize;
    let sh = patch.height as usize;
    let dw = new_w as usize;
    let dh = new_h as usize;
    let mut rgb = Vec::with_capacity(dw * dh * 3);
    let mut luma = Vec::with_capacity(dw * dh);

    let x_ratio = if dw > 1 { (sw - 1) as f32 / (dw - 1) as f32 } else { 0.0 };
    let y_ratio = if dh > 1 { (sh - 1) as f32 / (dh - 1) as f32 } else { 0.0 };

    for dy in 0..dh {
        let fy = dy as f32 * y_ratio;
        let y0 = (fy.floor() as usize).min(sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let wy = fy - y0 as f32;
        let wy0 = 1.0 - wy;
        for dx in 0..dw {
            let fx = dx as f32 * x_ratio;
            let x0 = (fx.floor() as usize).min(sw - 1);
            let x1 = (x0 + 1).min(sw - 1);
            let wx = fx - x0 as f32;
            let wx0 = 1.0 - wx;

            let i00 = (y0 * sw + x0) * 3;
            let i10 = (y0 * sw + x1) * 3;
            let i01 = (y1 * sw + x0) * 3;
            let i11 = (y1 * sw + x1) * 3;

            let mut c_out = [0u8; 3];
            for c in 0..3 {
                let top = f32::from(patch.rgb[i00 + c]) * wx0 + f32::from(patch.rgb[i10 + c]) * wx;
                let bot = f32::from(patch.rgb[i01 + c]) * wx0 + f32::from(patch.rgb[i11 + c]) * wx;
                c_out[c] = (top * wy0 + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
            rgb.extend_from_slice(&c_out);
            luma.push(
                ((77u32 * u32::from(c_out[0])
                    + 150u32 * u32::from(c_out[1])
                    + 29u32 * u32::from(c_out[2]))
                    >> 8) as u8,
            );
        }
    }

    let cx = ((patch.center_offset_x as f32) * scale)
        .round()
        .clamp(0.0, (new_w - 1) as f32) as u32;
    let cy = ((patch.center_offset_y as f32) * scale)
        .round()
        .clamp(0.0, (new_h - 1) as f32) as u32;
    Some(Patch::from_buffers(new_w, new_h, cx, cy, rgb, luma))
}

/// Slice a clean patch centered at `(cx, cy)` inside `capture`, clamped safely to window bounds.
pub(super) fn extract_patch(
    capture: &RawCapture,
    cx: u32,
    cy: u32,
    req_w: u32,
    req_h: u32,
) -> Result<Patch> {
    ensure!(
        capture.width >= MIN_PATCH_DIM && capture.height >= MIN_PATCH_DIM,
        "capture too small for patch"
    );
    ensure!(
        cx < capture.width && cy < capture.height,
        "anchor center falls outside capture"
    );

    let w = req_w.clamp(MIN_PATCH_DIM, MAX_PATCH_DIM).min(capture.width);
    let h = req_h.clamp(MIN_PATCH_DIM, MAX_PATCH_DIM).min(capture.height);

    let x0 = cx.saturating_sub(w / 2).min(capture.width - w);
    let y0 = cy.saturating_sub(h / 2).min(capture.height - h);

    let n = (w as usize) * (h as usize);
    let mut rgb = Vec::with_capacity(n * 3);
    let mut luma = Vec::with_capacity(n);

    let cw = capture.width as usize;
    for row in 0..h as usize {
        let sy = y0 as usize + row;
        let row_luma_start = sy * cw + x0 as usize;
        luma.extend_from_slice(&capture.luma[row_luma_start..row_luma_start + w as usize]);
        let row_rgb_start = row_luma_start * 3;
        rgb.extend_from_slice(&capture.rgb[row_rgb_start..row_rgb_start + (w as usize) * 3]);
    }

    Ok(Patch::from_buffers(w, h, cx - x0, cy - y0, rgb, luma))
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MatchOptions {
    pub search_radius: u32,
    pub full_window: bool,
    pub min_score: f32,
    /// When native `1.0x` misses, try standard cross-DPI scale ratios (`1.25x`, `0.8x`, `1.5x`, `0.667x`).
    pub multi_scale: bool,
    /// Allow dark/light theme polarity inversion via unsigned Sobel edge-gradient cosine similarity.
    pub allow_theme_shift: bool,
}

impl Default for MatchOptions {
    fn default() -> Self {
        Self {
            search_radius: DEFAULT_SEARCH_RADIUS,
            full_window: false,
            min_score: DEFAULT_MIN_SCORE,
            multi_scale: true,
            allow_theme_shift: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MatchResult {
    pub found: bool,
    pub score: f32,
    pub rgb_cosine: f32,
    pub grad_cosine: f32,
    pub scale: f32,
    pub x: u32,
    pub y: u32,
}

/// Fast multi-stage SIMD vector template matcher with edge-gradient fusion and cross-DPI fallback.
pub(super) fn locate_patch(
    live: &RawCapture,
    patch: &Patch,
    expected_cx: u32,
    expected_cy: u32,
    opts: MatchOptions,
) -> MatchResult {
    let mut best = locate_single_scale(live, patch, expected_cx, expected_cy, 1.0, opts);
    if best.found || !opts.multi_scale {
        return best;
    }

    // Native 1.0x missed -> try standard cross-DPI ratios (100% <-> 125% <-> 150%).
    for &scale in FALLBACK_DPI_SCALES {
        let Some(scaled) = rescale_patch(patch, scale) else {
            continue;
        };
        let scaled_exp_x = ((expected_cx as f32) * scale)
            .round()
            .clamp(0.0, live.width.saturating_sub(1) as f32) as u32;
        let scaled_exp_y = ((expected_cy as f32) * scale)
            .round()
            .clamp(0.0, live.height.saturating_sub(1) as f32) as u32;
        let cand = locate_single_scale(live, &scaled, scaled_exp_x, scaled_exp_y, scale, opts);
        if cand.score > best.score {
            best = cand;
        }
        if best.found {
            break;
        }
    }
    best
}

fn locate_single_scale(
    live: &RawCapture,
    patch: &Patch,
    expected_cx: u32,
    expected_cy: u32,
    scale: f32,
    opts: MatchOptions,
) -> MatchResult {
    if live.width < patch.width || live.height < patch.height {
        return MatchResult {
            found: false,
            score: 0.0,
            rgb_cosine: 0.0,
            grad_cosine: 0.0,
            scale,
            x: expected_cx.min(live.width.saturating_sub(1)),
            y: expected_cy.min(live.height.saturating_sub(1)),
        };
    }

    let max_x0 = live.width - patch.width;
    let max_y0 = live.height - patch.height;
    let exp_x0 = expected_cx.saturating_sub(patch.center_offset_x).min(max_x0);
    let exp_y0 = expected_cy.saturating_sub(patch.center_offset_y).min(max_y0);

    // Stage 0: Exact predicted spot check (~0.05ms)
    let exact = score_candidate_at(live, patch, exp_x0, exp_y0, opts.allow_theme_shift);
    if exact.score >= opts.min_score.max(0.94) {
        return MatchResult {
            found: true,
            score: exact.score,
            rgb_cosine: exact.rgb_cos,
            grad_cosine: exact.grad_cos,
            scale,
            x: exp_x0 + patch.center_offset_x,
            y: exp_y0 + patch.center_offset_y,
        };
    }

    // Stage 1: Tight ±24px neighborhood (<2ms)
    let tight = search_box(
        live,
        patch,
        exp_x0.saturating_sub(24),
        exp_y0.saturating_sub(24),
        (exp_x0 + 24).min(max_x0),
        (exp_y0 + 24).min(max_y0),
        2,
        opts.allow_theme_shift,
    );
    let mut best = if exact.score >= tight.score {
        (exact, exp_x0, exp_y0)
    } else {
        (tight.metrics, tight.x0, tight.y0)
    };
    if best.0.score >= opts.min_score.max(0.90) {
        return MatchResult {
            found: true,
            score: best.0.score,
            rgb_cosine: best.0.rgb_cos,
            grad_cosine: best.0.grad_cos,
            scale,
            x: best.1 + patch.center_offset_x,
            y: best.2 + patch.center_offset_y,
        };
    }

    // Stage 2: Wider local or full-window coarse-to-fine search
    let (bx0, by0, bx1, by1) = if opts.full_window {
        (0, 0, max_x0, max_y0)
    } else {
        let r = ((opts.search_radius.max(24) as f32) * scale.max(1.0)).round() as u32;
        (
            exp_x0.saturating_sub(r),
            exp_y0.saturating_sub(r),
            exp_x0.saturating_add(r).min(max_x0),
            exp_y0.saturating_add(r).min(max_y0),
        )
    };

    let area = (bx1 - bx0 + 1) as u64 * (by1 - by0 + 1) as u64;
    let coarse_stride = if area > 400_000 {
        4
    } else if area > 120_000 {
        3
    } else {
        2
    };
    let wide = search_box(
        live,
        patch,
        bx0,
        by0,
        bx1,
        by1,
        coarse_stride,
        opts.allow_theme_shift,
    );
    if wide.score > best.0.score {
        best = (wide.metrics, wide.x0, wide.y0);
    }

    MatchResult {
        found: best.0.score >= opts.min_score,
        score: best.0.score,
        rgb_cosine: best.0.rgb_cos,
        grad_cosine: best.0.grad_cos,
        scale,
        x: best.1 + patch.center_offset_x,
        y: best.2 + patch.center_offset_y,
    }
}

#[derive(Clone, Copy)]
struct CandidateScore {
    score: f32,
    rgb_cos: f32,
    grad_cos: f32,
}

struct SearchBest {
    score: f32,
    metrics: CandidateScore,
    x0: u32,
    y0: u32,
}

fn search_box(
    live: &RawCapture,
    patch: &Patch,
    x_min: u32,
    y_min: u32,
    x_max: u32,
    y_max: u32,
    stride: u32,
    allow_theme_shift: bool,
) -> SearchBest {
    let mut peaks: [(f32, u32, u32); 4] = [(-1.0, x_min, y_min); 4];
    let step = stride.max(1);
    let mut y = y_min;
    while y <= y_max {
        let mut x = x_min;
        while x <= x_max {
            let s = score_coarse_vector_at(live, patch, x, y, allow_theme_shift);
            if s > peaks[3].0 {
                peaks[3] = (s, x, y);
                for i in (1..4).rev() {
                    if peaks[i].0 > peaks[i - 1].0 {
                        peaks.swap(i, i - 1);
                    }
                }
            }
            x += step;
        }
        y += step;
    }

    let mut best = SearchBest {
        score: -1.0,
        metrics: CandidateScore {
            score: 0.0,
            rgb_cos: 0.0,
            grad_cos: 0.0,
        },
        x0: x_min,
        y0: y_min,
    };
    let refine_r = step;
    for &(_, px, py) in &peaks {
        let rx0 = px.saturating_sub(refine_r).max(x_min);
        let ry0 = py.saturating_sub(refine_r).max(y_min);
        let rx1 = (px + refine_r).min(x_max);
        let ry1 = (py + refine_r).min(y_max);
        for ry in ry0..=ry1 {
            for rx in rx0..=rx1 {
                let c = score_candidate_at(live, patch, rx, ry, allow_theme_shift);
                if c.score > best.score {
                    best = SearchBest {
                        score: c.score,
                        metrics: c,
                        x0: rx,
                        y0: ry,
                    };
                }
            }
        }
    }
    best
}

/// Fast coarse scan using the pre-normalized subsampled luma unit vector.
/// Because `patch.coarse_unit` is zero-mean and unit-norm, `dot(I, u_p) = dot(I - mean_I, u_p)`
/// algebraically — eliminating the first pass over `I` completely!
fn score_coarse_vector_at(
    live: &RawCapture,
    patch: &Patch,
    x0: u32,
    y0: u32,
    allow_theme_shift: bool,
) -> f32 {
    let pw = patch.width as usize;
    let ph = patch.height as usize;
    let lw = live.width as usize;
    let step = patch.coarse_step;
    let unit = &patch.coarse_unit;

    let mut sum_i = 0.0f32;
    let mut sum_ii = 0.0f32;
    let mut dot = 0.0f32;
    let mut idx = 0usize;

    let mut row = 0usize;
    while row < ph {
        let l_row = (y0 as usize + row) * lw + x0 as usize;
        let mut col = 0usize;
        while col < pw {
            let iv = f32::from(live.luma[l_row + col]);
            sum_i += iv;
            sum_ii += iv * iv;
            dot += iv * unit[idx];
            idx += 1;
            col += step;
        }
        row += step;
    }

    let n = idx as f32;
    if !patch.has_coarse_energy {
        let mean_i = sum_i / n;
        return (1.0 - (mean_i - patch.coarse_luma_mean).abs() / 255.0).clamp(0.0, 1.0);
    }

    let var_i = (sum_ii - (sum_i * sum_i) / n).max(0.0);
    let norm_i = var_i.sqrt();
    if norm_i < 1e-3 {
        return 0.0;
    }
    let cos = (dot / norm_i).clamp(-1.0, 1.0);
    if allow_theme_shift {
        return cos.abs();
    }
    let mean_diff = ((sum_i / n - patch.coarse_luma_mean).abs() / 255.0).clamp(0.0, 1.0);
    (cos * (1.0 - 0.5 * mean_diff)).clamp(0.0, 1.0)
}

/// 8-lane unrolled SIMD-friendly row dot product + energy accumulation for contiguous RGB bytes
/// against a pre-normalized `f32` unit vector slice.
#[inline(always)]
fn accumulate_rgb_row_simd(
    live_row: &[u8],
    unit_row: &[f32],
    dot: &mut f32,
    sq_i: &mut f32,
    sum_r: &mut f32,
    sum_g: &mut f32,
    sum_b: &mut f32,
) {
    // Process 8 bytes at a time for dot & sq_i (auto-vectorizes to AVX2 / NEON)
    let mut l_chunks = live_row.chunks_exact(8);
    let mut u_chunks = unit_row.chunks_exact(8);
    let mut d0 = 0.0f32;
    let mut d1 = 0.0f32;
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;

    for (lc, uc) in (&mut l_chunks).zip(&mut u_chunks) {
        let f0 = f32::from(lc[0]);
        let f1 = f32::from(lc[1]);
        let f2 = f32::from(lc[2]);
        let f3 = f32::from(lc[3]);
        let f4 = f32::from(lc[4]);
        let f5 = f32::from(lc[5]);
        let f6 = f32::from(lc[6]);
        let f7 = f32::from(lc[7]);

        d0 += f0 * uc[0] + f1 * uc[1] + f2 * uc[2] + f3 * uc[3];
        d1 += f4 * uc[4] + f5 * uc[5] + f6 * uc[6] + f7 * uc[7];
        s0 += f0 * f0 + f1 * f1 + f2 * f2 + f3 * f3;
        s1 += f4 * f4 + f5 * f5 + f6 * f6 + f7 * f7;
    }
    for (&lb, &uf) in l_chunks.remainder().iter().zip(u_chunks.remainder()) {
        let f = f32::from(lb);
        d0 += f * uf;
        s0 += f * f;
    }
    *dot += d0 + d1;
    *sq_i += s0 + s1;

    // Channel sums for exact zero-mean variance & mean-color consistency
    for px in live_row.chunks_exact(3) {
        *sum_r += f32::from(px[0]);
        *sum_g += f32::from(px[1]);
        *sum_b += f32::from(px[2]);
    }
}

/// Exact RGB unit-vector cosine similarity + mean-color consistency factor.
fn score_rgb_vector_at(live: &RawCapture, patch: &Patch, x0: u32, y0: u32) -> (f32, f32) {
    let pw = patch.width as usize;
    let ph = patch.height as usize;
    let lw = live.width as usize;
    let row_bytes = pw * 3;
    let n = (pw * ph) as f32;

    if !patch.has_rgb_energy {
        // Low-contrast flat patch: fall back to direct mean absolute pixel similarity
        let mut sum_abs = 0.0f32;
        for row in 0..ph {
            let l_start = ((y0 as usize + row) * lw + x0 as usize) * 3;
            let p_start = row * row_bytes;
            let l_slice = &live.rgb[l_start..l_start + row_bytes];
            let p_slice = &patch.rgb[p_start..p_start + row_bytes];
            for (&lb, &pb) in l_slice.iter().zip(p_slice) {
                sum_abs += (f32::from(lb) - f32::from(pb)).abs();
            }
        }
        let mad = (1.0 - sum_abs / (n * 3.0 * 255.0)).clamp(0.0, 1.0);
        return (mad, 1.0);
    }

    let mut dot = 0.0f32;
    let mut sq_i = 0.0f32;
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;

    for row in 0..ph {
        let l_start = ((y0 as usize + row) * lw + x0 as usize) * 3;
        let p_start = row * row_bytes;
        accumulate_rgb_row_simd(
            &live.rgb[l_start..l_start + row_bytes],
            &patch.rgb_unit[p_start..p_start + row_bytes],
            &mut dot,
            &mut sq_i,
            &mut sum_r,
            &mut sum_g,
            &mut sum_b,
        );
    }

    let mean_r = sum_r / n;
    let mean_g = sum_g / n;
    let mean_b = sum_b / n;
    // Algebraic identity: sum((I_c - mean_c)^2) = sum(I_c^2) - n * mean_c^2
    // And since patch.rgb_unit is per-channel zero-mean & globally unit-norm:
    // dot(I - mean_I, u_p) == dot(I, u_p)!
    let var_i = (sq_i - n * (mean_r * mean_r + mean_g * mean_g + mean_b * mean_b)).max(0.0);
    let norm_i = var_i.sqrt();
    if norm_i < 1e-3 {
        return (0.0, 0.0);
    }
    let rgb_cos = (dot / norm_i).clamp(-1.0, 1.0);
    let color_shift = ((mean_r - patch.rgb_mean[0]).abs()
        + (mean_g - patch.rgb_mean[1]).abs()
        + (mean_b - patch.rgb_mean[2]).abs())
        / (3.0 * 255.0);
    let color_factor = (1.0 - 0.85 * color_shift).clamp(0.0, 1.0);
    (rgb_cos, color_factor)
}

/// Edge-gradient orientation vector cosine similarity via Sobel `(gx, gy)` dot product.
/// Highly resilient to brightness/gamma shifts and (via `abs()`) dark/light theme inversions.
fn score_grad_vector_at(live: &RawCapture, patch: &Patch, x0: u32, y0: u32) -> f32 {
    if !patch.has_grad_energy {
        return 0.0;
    }
    let pw = patch.width as usize;
    let ph = patch.height as usize;
    let lw = live.width as usize;
    let mut dot = 0.0f32;
    let mut sq_i = 0.0f32;
    let mut idx = 0usize;

    for py in 1..(ph - 1) {
        let r0 = (y0 as usize + py - 1) * lw + x0 as usize;
        let r1 = (y0 as usize + py) * lw + x0 as usize;
        let r2 = (y0 as usize + py + 1) * lw + x0 as usize;
        for px in 1..(pw - 1) {
            let tl = i32::from(live.luma[r0 + px - 1]);
            let tc = i32::from(live.luma[r0 + px]);
            let tr = i32::from(live.luma[r0 + px + 1]);
            let ml = i32::from(live.luma[r1 + px - 1]);
            let mr = i32::from(live.luma[r1 + px + 1]);
            let bl = i32::from(live.luma[r2 + px - 1]);
            let bc = i32::from(live.luma[r2 + px]);
            let br = i32::from(live.luma[r2 + px + 1]);

            let gx = ((tr + 2 * mr + br) - (tl + 2 * ml + bl)) as f32;
            let gy = ((bl + 2 * bc + br) - (tl + 2 * tc + tr)) as f32;
            dot += gx * patch.grad_unit[idx] + gy * patch.grad_unit[idx + 1];
            sq_i += gx * gx + gy * gy;
            idx += 2;
        }
    }
    let norm_i = sq_i.sqrt();
    if norm_i < 20.0 {
        return 0.0;
    }
    (dot / norm_i).clamp(-1.0, 1.0)
}

/// Fused candidate score combining SIMD RGB cosine similarity + Sobel edge-gradient cosine.
fn score_candidate_at(
    live: &RawCapture,
    patch: &Patch,
    x0: u32,
    y0: u32,
    allow_theme_shift: bool,
) -> CandidateScore {
    let (rgb_cos, color_factor) = score_rgb_vector_at(live, patch, x0, y0);
    let grad_cos = score_grad_vector_at(live, patch, x0, y0);

    let score = if allow_theme_shift && patch.has_grad_energy {
        // Under dark/light theme shift, both RGB polarity and gradient direction invert cleanly.
        let grad_abs = grad_cos.abs();
        let rgb_abs = rgb_cos.abs();
        (0.65 * grad_abs + 0.35 * rgb_abs).clamp(0.0, 1.0)
    } else if patch.has_grad_energy && patch.has_rgb_energy {
        // Normal mode: color-guarded RGB cosine + directional edge-gradient cosine
        let rgb_guarded = (rgb_cos.max(0.0) * color_factor).clamp(0.0, 1.0);
        let grad_pos = grad_cos.max(0.0);
        // Guard against structural match with completely wrong color (e.g. active green vs disabled gray)
        (0.72 * rgb_guarded + 0.28 * grad_pos * (0.4 + 0.6 * color_factor)).clamp(0.0, 1.0)
    } else {
        (rgb_cos.max(0.0) * color_factor).clamp(0.0, 1.0)
    };

    CandidateScore {
        score,
        rgb_cos,
        grad_cos,
    }
}

/// Fraction of pixels (`0.0..=1.0`) in `rect` (or full overlap) whose max RGB delta > 16.
pub(super) fn region_diff_ratio(
    before: &RawCapture,
    after: &RawCapture,
    rect: Option<[u32; 4]>,
) -> f32 {
    if before.width != after.width || before.height != after.height {
        return 1.0;
    }
    let (x0, y0, w, h) = match rect {
        Some([rx, ry, rw, rh]) => {
            if before.width == 0 || before.height == 0 || rw == 0 || rh == 0 {
                return 0.0;
            }
            let x0 = rx.min(before.width - 1);
            let y0 = ry.min(before.height - 1);
            let w = rw.min(before.width - x0);
            let h = rh.min(before.height - y0);
            (x0, y0, w, h)
        }
        None => (0, 0, before.width, before.height),
    };
    let total = (w as usize) * (h as usize);
    if total == 0 {
        return 0.0;
    }
    let bw = before.width as usize;
    let mut changed = 0usize;
    for row in 0..h as usize {
        let start = ((y0 as usize + row) * bw + x0 as usize) * 3;
        let b_slice = &before.rgb[start..start + (w as usize) * 3];
        let a_slice = &after.rgb[start..start + (w as usize) * 3];
        for (bp, ap) in b_slice.chunks_exact(3).zip(a_slice.chunks_exact(3)) {
            let dr = bp[0].abs_diff(ap[0]);
            let dg = bp[1].abs_diff(ap[1]);
            let db = bp[2].abs_diff(ap[2]);
            if dr.max(dg).max(db) > 16 {
                changed += 1;
            }
        }
    }
    changed as f32 / total as f32
}
