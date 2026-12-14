//! Pure-Rust GrabCut-inspired iterative color-model segmentation +
//! He et al. Edge-Aware RGB Guided Filter for fur/hair-preserving Alpha Matting.

use super::{RgbaImageBuf, rasterize_regions_mask};

#[derive(Debug, Clone)]
pub struct SubjectMaskParams {
    /// Coarse foreground bounding box `[x, y, w, h]` in image pixel coordinates.
    pub fg_rect: Option<[f32; 4]>,
    /// Optional explicit foreground polygon(s) (definite / strong foreground).
    pub fg_polygons: Vec<Vec<[f32; 2]>>,
    /// Optional explicit foreground brush strokes `(points, radius)`.
    pub fg_strokes: Vec<(Vec<[f32; 2]>, f32)>,
    /// Optional explicit background brush strokes `(points, radius)` to carve away background.
    pub bg_strokes: Vec<(Vec<[f32; 2]>, f32)>,
    /// Guided-filter matting radius for fur/whisker feathering (default `12`).
    pub refine_radius: usize,
    /// Number of GrabCut color-model + spatial smoothness iterations (default `4`).
    pub iterations: usize,
}

impl Default for SubjectMaskParams {
    fn default() -> Self {
        Self {
            fg_rect: None,
            fg_polygons: Vec::new(),
            fg_strokes: Vec::new(),
            bg_strokes: Vec::new(),
            refine_radius: 12,
            iterations: 4,
        }
    }
}

/// Build a continuous `0..=255` fur-preserving subject alpha matte for `img`.
/// - `255` = definite sharp foreground subject
/// - `0` = definite background
/// - `1..254` = edge-aware guided-filter soft alpha (fur / whiskers / fine edges)
pub fn build_subject_mask(img: &RgbaImageBuf, params: &SubjectMaskParams) -> Vec<u8> {
    let w = img.width as usize;
    let h = img.height as usize;
    let n = w * h;
    if n == 0 {
        return Vec::new();
    }

    // 1. Rasterize explicit user/Agent definite foreground & background cues
    let def_fg = rasterize_regions_mask(
        img.width,
        img.height,
        &params.fg_polygons,
        &params.fg_strokes,
        &[],
    );
    let def_bg = rasterize_regions_mask(img.width, img.height, &[], &params.bg_strokes, &[]);

    // 2. Initialize trimap probability `prob[i] in 0.0..=1.0`
    //    State: 0 = definite BG, 1 = probable BG, 2 = probable FG, 3 = definite FG
    let mut state = vec![1u8; n];
    if let Some([rx, ry, rw, rh]) = params.fg_rect {
        let x0 = rx.floor().max(0.0) as usize;
        let y0 = ry.floor().max(0.0) as usize;
        let x1 = (rx + rw).ceil().min(w as f32) as usize;
        let y1 = (ry + rh).ceil().min(h as f32) as usize;
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                if x >= x0 && x < x1 && y >= y0 && y < y1 {
                    state[row + x] = 2; // probable FG
                } else {
                    state[row + x] = 0; // definite BG outside rect
                }
            }
        }
    } else if !params.fg_polygons.is_empty() || !params.fg_strokes.is_empty() {
        for i in 0..n {
            state[i] = if def_fg[i] > 127 { 3 } else { 1 };
        }
    } else {
        // Fallback: centered oval prior
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.5;
        let rx = w as f32 * 0.35;
        let ry = h as f32 * 0.40;
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f32 - cx) / rx).powi(2) + ((y as f32 - cy) / ry).powi(2);
                state[y * w + x] = if d <= 1.0 { 2 } else { 0 };
            }
        }
    }
    for i in 0..n {
        if def_fg[i] > 127 {
            state[i] = 3;
        }
        if def_bg[i] > 127 {
            state[i] = 0;
        }
    }

    // 3. Downsample working grid for super-fast GrabCut EM + CRF (~256px max edge)
    let work_scale = (280.0 / (w.max(h) as f32)).min(1.0);
    let ww = ((w as f32 * work_scale).round() as usize).max(16);
    let wh = ((h as f32 * work_scale).round() as usize).max(16);
    let wn = ww * wh;

    let mut w_rgb = vec![[0.0f32; 3]; wn];
    let mut w_state = vec![1u8; wn];
    for wy in 0..wh {
        let sy = ((wy as f32 + 0.5) / work_scale).floor().min((h - 1) as f32) as usize;
        for wx in 0..ww {
            let sx = ((wx as f32 + 0.5) / work_scale).floor().min((w - 1) as f32) as usize;
            let si = sy * w + sx;
            let p = si * 4;
            w_rgb[wy * ww + wx] = [
                img.data[p] as f32 / 255.0,
                img.data[p + 1] as f32 / 255.0,
                img.data[p + 2] as f32 / 255.0,
            ];
            w_state[wy * ww + wx] = state[si];
        }
    }

    // Initial soft probability map
    let mut prob = vec![0.0f32; wn];
    for i in 0..wn {
        prob[i] = match w_state[i] {
            3 => 1.0,
            2 => 0.72,
            1 => 0.28,
            _ => 0.0,
        };
    }

    // 4. Iterative GrabCut-style K-cluster RGB Color Models + Edge-Preserving Spatial Relaxation
    let iters = params.iterations.clamp(1, 8);
    let has_polygon_only =
        params.fg_rect.is_none() && !params.fg_polygons.is_empty() && params.fg_strokes.is_empty();

    if !has_polygon_only {
        for _ in 0..iters {
            let fg_clusters = fit_color_clusters(&w_rgb, &prob, true, 5);
            let bg_clusters = fit_color_clusters(&w_rgb, &prob, false, 6);

            // Data term: color log-likelihood ratio
            let mut next = vec![0.0f32; wn];
            for i in 0..wn {
                match w_state[i] {
                    3 => next[i] = 1.0,
                    0 => next[i] = 0.0,
                    _ => {
                        let c = w_rgb[i];
                        let df = min_cluster_dist2(&fg_clusters, c);
                        let db = min_cluster_dist2(&bg_clusters, c);
                        // Softmax likelihood in RGB space
                        let inv_sigma2 = 42.0;
                        let logit = ((db - df) * inv_sigma2).clamp(-8.0, 8.0);
                        let p_color = 1.0 / (1.0 + (-logit).exp());
                        next[i] = 0.65 * p_color + 0.35 * prob[i];
                    }
                }
            }

            // Spatial smoothness (bilateral edge-preserving MRF relaxation, 6 passes)
            for _ in 0..6 {
                let prev = next.clone();
                for y in 1..wh.saturating_sub(1) {
                    let row = y * ww;
                    for x in 1..ww.saturating_sub(1) {
                        let idx = row + x;
                        if w_state[idx] == 3 || w_state[idx] == 0 {
                            continue;
                        }
                        let c0 = w_rgb[idx];
                        let mut sum_w = 0.45f32;
                        let mut sum_p = prev[idx] * 0.45;
                        for nb in [idx - 1, idx + 1, idx - ww, idx + ww] {
                            let cn = w_rgb[nb];
                            let d2 = (c0[0] - cn[0]).powi(2)
                                + (c0[1] - cn[1]).powi(2)
                                + (c0[2] - cn[2]).powi(2);
                            let w_edge = (-d2 * 65.0).exp();
                            sum_w += w_edge;
                            sum_p += prev[nb] * w_edge;
                        }
                        next[idx] = (sum_p / sum_w).clamp(0.0, 1.0);
                    }
                }
            }
            prob = next;
        }
    }

    // 5. Keep largest connected foreground component (eliminates stray background flecks)
    if !has_polygon_only {
        keep_dominant_foreground_regions(&mut prob, &w_state, ww, wh);
    }

    // 6. Bilinearly upsample coarse probability back to full image resolution
    let mut full_alpha = vec![0.0f32; n];
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * work_scale - 0.5).clamp(0.0, (wh - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(wh - 1);
        let ty = fy - y0 as f32;
        for x in 0..w {
            let fx = ((x as f32 + 0.5) * work_scale - 0.5).clamp(0.0, (ww - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(ww - 1);
            let tx = fx - x0 as f32;
            let v00 = prob[y0 * ww + x0];
            let v10 = prob[y0 * ww + x1];
            let v01 = prob[y1 * ww + x0];
            let v11 = prob[y1 * ww + x1];
            let top = v00 + (v10 - v00) * tx;
            let bot = v01 + (v11 - v01) * tx;
            let mut a = top + (bot - top) * ty;
            let i = y * w + x;
            if def_fg[i] > 127 {
                a = 1.0;
            }
            if def_bg[i] > 127 {
                a = 0.0;
            }
            full_alpha[i] = a;
        }
    }

    // 7. Edge-Aware Guided Filter (He et al.) using the full-res photo luminance/RGB as guide:
    //    Snaps the coarse mask razor-tight to real fur / whisker / ear edges!
    let r = params.refine_radius.clamp(3, 28);
    let refined = guided_filter_alpha(img, &full_alpha, r, 0.0025);

    // Gentle S-curve contrast on alpha so core subject is solid 255 and far background is clean 0,
    // while keeping a natural feathered edge along fur contours.
    refined
        .into_iter()
        .enumerate()
        .map(|(i, a)| {
            if def_bg[i] > 127 {
                return 0;
            }
            if def_fg[i] > 127 {
                return 255;
            }
            let sharpened = ((a - 0.5) * 1.45 + 0.5).clamp(0.0, 1.0);
            (sharpened * 255.0).round() as u8
        })
        .collect()
}

/// Render a Photoshop Quick-Mask (`Q`) RubyLith red overlay PNG so the Agent or user can
/// visually verify which pixels are protected (clear) vs background (red tint).
pub fn render_mask_overlay(img: &RgbaImageBuf, mask: &[u8]) -> RgbaImageBuf {
    let mut out = img.clone();
    let n = (img.width as usize) * (img.height as usize);
    for i in 0..n.min(mask.len()) {
        let p = i * 4;
        let bg_w = 1.0 - (mask[i] as f32 / 255.0);
        let tint = bg_w * 0.52;
        if tint > 0.01 {
            out.data[p] = (img.data[p] as f32 * (1.0 - tint) + 235.0 * tint).round() as u8;
            out.data[p + 1] = (img.data[p + 1] as f32 * (1.0 - tint) + 42.0 * tint).round() as u8;
            out.data[p + 2] = (img.data[p + 2] as f32 * (1.0 - tint) + 75.0 * tint).round() as u8;
        }
    }
    out
}

fn fit_color_clusters(rgb: &[[f32; 3]], prob: &[f32], foreground: bool, k: usize) -> Vec<[f32; 3]> {
    let mut samples: Vec<[f32; 3]> = Vec::new();
    let step = (rgb.len() / 2400).max(1);
    for i in (0..rgb.len()).step_by(step) {
        let ok = if foreground { prob[i] > 0.55 } else { prob[i] < 0.45 };
        if ok {
            samples.push(rgb[i]);
        }
    }
    if samples.is_empty() {
        return vec![[0.5, 0.5, 0.5]];
    }
    let k = k.min(samples.len()).max(1);
    let mut centers: Vec<[f32; 3]> = (0..k)
        .map(|ci| samples[(ci * samples.len()) / k])
        .collect();
    for _ in 0..6 {
        let mut sums = vec![[0.0f32; 3]; k];
        let mut counts = vec![0u32; k];
        for &s in &samples {
            let mut best_i = 0;
            let mut best_d = f32::MAX;
            for (ci, c) in centers.iter().enumerate() {
                let d = (s[0] - c[0]).powi(2) + (s[1] - c[1]).powi(2) + (s[2] - c[2]).powi(2);
                if d < best_d {
                    best_d = d;
                    best_i = ci;
                }
            }
            sums[best_i][0] += s[0];
            sums[best_i][1] += s[1];
            sums[best_i][2] += s[2];
            counts[best_i] += 1;
        }
        for ci in 0..k {
            if counts[ci] > 0 {
                let inv = 1.0 / counts[ci] as f32;
                centers[ci] = [sums[ci][0] * inv, sums[ci][1] * inv, sums[ci][2] * inv];
            }
        }
    }
    centers
}

#[inline]
fn min_cluster_dist2(centers: &[[f32; 3]], c: [f32; 3]) -> f32 {
    let mut best = f32::MAX;
    for k in centers {
        let d = (c[0] - k[0]).powi(2) + (c[1] - k[1]).powi(2) + (c[2] - k[2]).powi(2);
        if d < best {
            best = d;
        }
    }
    best
}

fn keep_dominant_foreground_regions(prob: &mut [f32], w_state: &[u8], w: usize, h: usize) {
    let n = w * h;
    let mut visited = vec![false; n];
    let mut components: Vec<(Vec<usize>, bool)> = Vec::new();
    let mut stack = Vec::new();
    for i in 0..n {
        if visited[i] || prob[i] < 0.5 {
            continue;
        }
        visited[i] = true;
        stack.push(i);
        let mut comp = Vec::new();
        let mut has_def_fg = false;
        while let Some(cur) = stack.pop() {
            if w_state[cur] == 3 {
                has_def_fg = true;
            }
            comp.push(cur);
            let x = cur % w;
            let y = cur / w;
            if x > 0 && !visited[cur - 1] && prob[cur - 1] >= 0.5 {
                visited[cur - 1] = true;
                stack.push(cur - 1);
            }
            if x + 1 < w && !visited[cur + 1] && prob[cur + 1] >= 0.5 {
                visited[cur + 1] = true;
                stack.push(cur + 1);
            }
            if y > 0 && !visited[cur - w] && prob[cur - w] >= 0.5 {
                visited[cur - w] = true;
                stack.push(cur - w);
            }
            if y + 1 < h && !visited[cur + w] && prob[cur + w] >= 0.5 {
                visited[cur + w] = true;
                stack.push(cur + w);
            }
        }
        components.push((comp, has_def_fg));
    }
    let max_len = components.iter().map(|(c, _)| c.len()).max().unwrap_or(0);
    for (comp, has_def_fg) in components {
        if !has_def_fg && comp.len() < (max_len / 8).max(12) {
            for idx in comp {
                prob[idx] = 0.0;
            }
        }
    }
}

/// Fast O(N) Guided Image Filter (He et al., ECCV 2010) using photo luminance as guide.
fn guided_filter_alpha(img: &RgbaImageBuf, p_in: &[f32], radius: usize, eps: f32) -> Vec<f32> {
    let w = img.width as usize;
    let h = img.height as usize;
    let n = w * h;
    let mut guide = vec![0.0f32; n];
    for i in 0..n {
        let o = i * 4;
        guide[i] = (0.299 * img.data[o] as f32
            + 0.587 * img.data[o + 1] as f32
            + 0.114 * img.data[o + 2] as f32)
            / 255.0;
    }

    let mean_i = box_blur_f32(&guide, w, h, radius);
    let mean_p = box_blur_f32(p_in, w, h, radius);

    let mut ii = vec![0.0f32; n];
    let mut ip = vec![0.0f32; n];
    for k in 0..n {
        ii[k] = guide[k] * guide[k];
        ip[k] = guide[k] * p_in[k];
    }
    let corr_i = box_blur_f32(&ii, w, h, radius);
    let corr_ip = box_blur_f32(&ip, w, h, radius);

    let mut a = vec![0.0f32; n];
    let mut b = vec![0.0f32; n];
    for k in 0..n {
        let var_i = (corr_i[k] - mean_i[k] * mean_i[k]).max(0.0);
        let cov_ip = corr_ip[k] - mean_i[k] * mean_p[k];
        a[k] = cov_ip / (var_i + eps);
        b[k] = mean_p[k] - a[k] * mean_i[k];
    }
    let mean_a = box_blur_f32(&a, w, h, radius);
    let mean_b = box_blur_f32(&b, w, h, radius);

    let mut out = vec![0.0f32; n];
    for k in 0..n {
        out[k] = (mean_a[k] * guide[k] + mean_b[k]).clamp(0.0, 1.0);
    }
    out
}

pub(crate) fn box_blur_f32(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut tmp = vec![0.0f32; w * h];
    let mut dst = vec![0.0f32; w * h];
    let win = (radius * 2 + 1) as f32;

    for y in 0..h {
        let row = y * w;
        let mut acc = 0.0f32;
        for dx in -(radius as isize)..=(radius as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            acc += src[row + sx];
        }
        for x in 0..w {
            tmp[row + x] = acc / win;
            let sub_x = (x as isize - radius as isize).clamp(0, (w - 1) as isize) as usize;
            let add_x = (x as isize + radius as isize + 1).clamp(0, (w - 1) as isize) as usize;
            acc += src[row + add_x] - src[row + sub_x];
        }
    }
    for x in 0..w {
        let mut acc = 0.0f32;
        for dy in -(radius as isize)..=(radius as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            acc += tmp[sy * w + x];
        }
        for y in 0..h {
            dst[y * w + x] = acc / win;
            let sub_y = (y as isize - radius as isize).clamp(0, (h - 1) as isize) as usize;
            let add_y = (y as isize + radius as isize + 1).clamp(0, (h - 1) as isize) as usize;
            acc += tmp[add_y * w + x] - tmp[sub_y * w + x];
        }
    }
    dst
}
