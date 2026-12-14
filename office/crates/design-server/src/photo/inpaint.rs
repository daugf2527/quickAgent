//! Pure-Rust Deterministic Object Removal & Retouching Engine:
//! 1. Criminisi Priority-Driven Exemplar Inpainting (Photoshop Content-Aware Fill):
//!    propagates edges (baseboards, doorframes, bin rims) cleanly across holes.
//! 2. Clone Stamp + Iterative SOR Poisson Gradient-Domain Seamless Cloning (Photoshop Healing Brush):
//!    transfers clean texture from an explicit source while smoothly matching target lighting!

use super::RgbaImageBuf;

/// Criminisi Priority-Driven Exemplar Content-Aware Fill (`hole_mask > 127` pixels are replaced).
/// - `patch_radius`: half-width of exemplar patch (`4..=12`, default `6`, i.e. 13x13 patch).
/// - `search_region`: optional `[x, y, w, h]` restricting where source patches are sampled from
///   (gives the Agent surgical control when cleaning edges near different materials!).
pub fn inpaint_exemplar(
    src: &RgbaImageBuf,
    hole_mask: &[u8],
    patch_radius: usize,
    search_region: Option<[f32; 4]>,
) -> RgbaImageBuf {
    let w = src.width as usize;
    let h = src.height as usize;
    let n = w * h;
    if n == 0 || hole_mask.len() != n {
        return src.clone();
    }

    let mut out = src.clone();
    let pr = patch_radius.clamp(3, 14) as isize;
    let mut filled = vec![true; n];
    let mut conf = vec![1.0f32; n];
    let mut hole_count = 0usize;
    let mut hx0 = w;
    let mut hy0 = h;
    let mut hx1 = 0usize;
    let mut hy1 = 0usize;

    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if hole_mask[i] > 127 {
                filled[i] = false;
                conf[i] = 0.0;
                hole_count += 1;
                hx0 = hx0.min(x);
                hy0 = hy0.min(y);
                hx1 = hx1.max(x);
                hy1 = hy1.max(y);
            }
        }
    }
    if hole_count == 0 {
        return out;
    }

    // Build candidate clean source patch centers (stride adapts to keep synthesis blazing fast!)
    let (sx0, sy0, sx1, sy1) = if let Some([rx, ry, rw, rh]) = search_region {
        (
            (rx.floor().max(pr as f32) as usize).min(w.saturating_sub(1)),
            (ry.floor().max(pr as f32) as usize).min(h.saturating_sub(1)),
            ((rx + rw).ceil() as usize).min(w.saturating_sub(pr as usize + 1)),
            ((ry + rh).ceil() as usize).min(h.saturating_sub(pr as usize + 1)),
        )
    } else {
        let pad = (pr as usize * 12).max(96);
        (
            hx0.saturating_sub(pad).max(pr as usize),
            hy0.saturating_sub(pad).max(pr as usize),
            (hx1 + pad).min(w.saturating_sub(pr as usize + 1)),
            (hy1 + pad).min(h.saturating_sub(pr as usize + 1)),
        )
    };

    // Precompute integral image of original hole mask so we test if a candidate patch is 100% clean in O(1)!
    let mut hole_ii = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row_sum = 0u32;
        for x in 0..w {
            if !filled[y * w + x] {
                row_sum += 1;
            }
            hole_ii[(y + 1) * (w + 1) + (x + 1)] = hole_ii[y * (w + 1) + (x + 1)] + row_sum;
        }
    }
    let patch_has_hole = |cx: usize, cy: usize| -> bool {
        let x0 = cx - pr as usize;
        let y0 = cy - pr as usize;
        let x1 = cx + pr as usize + 1;
        let y1 = cy + pr as usize + 1;
        let s = hole_ii[y1 * (w + 1) + x1] + hole_ii[y0 * (w + 1) + x0]
            - hole_ii[y0 * (w + 1) + x1]
            - hole_ii[y1 * (w + 1) + x0];
        s > 0
    };

    let area = sx1.saturating_sub(sx0) * sy1.saturating_sub(sy0);
    let stride = if area > 90_000 {
        5
    } else if area > 35_000 {
        3
    } else {
        2
    };
    let mut candidates: Vec<(usize, usize)> = Vec::new();
    let mut cy = sy0;
    while cy < sy1 {
        let mut cx = sx0;
        while cx < sx1 {
            if !patch_has_hole(cx, cy) {
                candidates.push((cx, cy));
            }
            cx += stride;
        }
        cy += stride;
    }
    if candidates.is_empty() {
        // Fallback: harmonic diffusion fill if entire search region was masked
        return harmonic_fill(&out, &filled);
    }

    // Track boundary pixels in a compact working window
    let max_iters = (hole_count / (pr as usize).max(2)).max(64).min(4500);
    let bx0 = hx0.saturating_sub(2);
    let by0 = hy0.saturating_sub(2);
    let bx1 = (hx1 + 2).min(w - 1);
    let by1 = (hy1 + 2).min(h - 1);

    for _ in 0..max_iters {
        // 1. Find fill-front pixel with highest Criminisi priority P(p) = C(p) * D(p)
        let mut best_p: Option<(usize, usize, f32)> = None;
        for y in by0..=by1 {
            let row = y * w;
            for x in bx0..=bx1 {
                let idx = row + x;
                if filled[idx] {
                    continue;
                }
                let on_front = (x > 0 && filled[idx - 1])
                    || (x + 1 < w && filled[idx + 1])
                    || (y > 0 && filled[idx - w])
                    || (y + 1 < h && filled[idx + w]);
                if !on_front {
                    continue;
                }
                let c_val = patch_confidence(&conf, w, h, x as isize, y as isize, pr);
                let d_val = isophote_data_term(&out, &filled, w, h, x as isize, y as isize);
                let priority = c_val * (0.15 + d_val);
                if best_p.is_none_or(|(_, _, bp)| priority > bp) {
                    best_p = Some((x, y, priority));
                }
            }
        }
        let Some((px, py, _)) = best_p else {
            break;
        };

        // 2. Find best matching clean source patch by SSD over already-filled pixels
        let mut best_src = candidates[0];
        let mut best_err = f32::MAX;
        let p_c = patch_confidence(&conf, w, h, px as isize, py as isize, pr);
        let sample_step = if pr >= 6 { 2 } else { 1 };

        for &(cx, cy) in &candidates {
            let mut ssd = 0.0f32;
            let mut count = 0u32;
            let mut dy = -pr;
            while dy <= pr {
                let ty = py as isize + dy;
                if ty >= 0 && ty < h as isize {
                    let sy = cy as isize + dy;
                    let mut dx = -pr;
                    while dx <= pr {
                        let tx = px as isize + dx;
                        if tx >= 0 && tx < w as isize {
                            let ti = (ty as usize) * w + (tx as usize);
                            if filled[ti] {
                                let si = (sy as usize) * w + ((cx as isize + dx) as usize);
                                let tp = ti * 4;
                                let sp = si * 4;
                                let dr = out.data[tp] as f32 - out.data[sp] as f32;
                                let dg = out.data[tp + 1] as f32 - out.data[sp + 1] as f32;
                                let db = out.data[tp + 2] as f32 - out.data[sp + 2] as f32;
                                ssd += dr * dr + dg * dg + db * db;
                                count += 1;
                            }
                        }
                        dx += sample_step;
                    }
                }
                dy += sample_step;
            }
            if count > 0 {
                // Mild spatial proximity preference prevents distant unrelated color jumps
                let dist_pen = ((cx as f32 - px as f32).powi(2) + (cy as f32 - py as f32).powi(2))
                    .sqrt()
                    * 1.4;
                let err = ssd / count as f32 + dist_pen;
                if err < best_err {
                    best_err = err;
                    best_src = (cx, cy);
                }
            }
        }

        // 3. Copy source patch pixels into unfilled locations inside target patch
        let (scx, scy) = best_src;
        for dy in -pr..=pr {
            let ty = py as isize + dy;
            if ty < 0 || ty >= h as isize {
                continue;
            }
            let sy = scy as isize + dy;
            for dx in -pr..=pr {
                let tx = px as isize + dx;
                if tx < 0 || tx >= w as isize {
                    continue;
                }
                let ti = (ty as usize) * w + (tx as usize);
                if !filled[ti] {
                    let si = (sy as usize) * w + ((scx as isize + dx) as usize);
                    let tp = ti * 4;
                    let sp = si * 4;
                    let px = [
                        out.data[sp],
                        out.data[sp + 1],
                        out.data[sp + 2],
                        out.data[sp + 3],
                    ];
                    out.data[tp..tp + 4].copy_from_slice(&px);
                    filled[ti] = true;
                    conf[ti] = p_c.max(0.05);
                }
            }
        }
    }

    // 4. Subtle Poisson/boundary polish on the hole seam so illumination blends smoothly
    let mut seam_mask = vec![0u8; n];
    for i in 0..n {
        if hole_mask[i] > 127 {
            seam_mask[i] = 255;
        }
    }
    poisson_seamless_blend(src, &out, &seam_mask, 48)
}

/// Photoshop Clone Stamp + optional Poisson Gradient-Domain Seamless Healing!
/// Copies from `src` shifted by `(source_origin - dest_origin)` into `dest_mask > 0`.
pub fn clone_stamp(
    src: &RgbaImageBuf,
    dest_mask: &[u8],
    source_origin: [f32; 2],
    dest_origin: [f32; 2],
    seamless_poisson: bool,
) -> RgbaImageBuf {
    let w = src.width as usize;
    let h = src.height as usize;
    let n = w * h;
    if n == 0 || dest_mask.len() != n {
        return src.clone();
    }

    let shift_x = (source_origin[0] - dest_origin[0]).round() as isize;
    let shift_y = (source_origin[1] - dest_origin[1]).round() as isize;

    let mut pasted = src.clone();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if dest_mask[i] == 0 {
                continue;
            }
            let sx = (x as isize + shift_x).clamp(0, (w - 1) as isize) as usize;
            let sy = (y as isize + shift_y).clamp(0, (h - 1) as isize) as usize;
            let si = (sy * w + sx) * 4;
            let di = i * 4;
            let a = dest_mask[i] as f32 / 255.0;
            if seamless_poisson || a >= 0.996 {
                pasted.data[di..di + 3].copy_from_slice(&src.data[si..si + 3]);
            } else {
                let inv = 1.0 - a;
                for c in 0..3 {
                    pasted.data[di + c] =
                        (src.data[di + c] as f32 * inv + src.data[si + c] as f32 * a).round() as u8;
                }
            }
        }
    }

    if seamless_poisson {
        poisson_seamless_blend(src, &pasted, dest_mask, 90)
    } else {
        pasted
    }
}

/// Iterative Red-Black SOR Poisson Gradient-Domain Seamless Cloning (Pérez et al., SIGGRAPH 2003).
/// Preserves the exact fine texture gradients of `source_patch` while smoothly matching the
/// surrounding color and illumination of `target_bg` along the boundary of `mask > 127`!
pub fn poisson_seamless_blend(
    target_bg: &RgbaImageBuf,
    source_patch: &RgbaImageBuf,
    mask: &[u8],
    iterations: usize,
) -> RgbaImageBuf {
    let w = target_bg.width as usize;
    let h = target_bg.height as usize;
    let n = w * h;
    if n == 0 || mask.len() != n {
        return source_patch.clone();
    }

    // Collect interior mask pixels & tight bounding box so solver runs ONLY over the hole!
    let mut interior = Vec::new();
    let mut in_mask = vec![false; n];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let i = y * w + x;
            if mask[i] > 127 {
                in_mask[i] = true;
                interior.push(i);
            }
        }
    }
    if interior.is_empty() {
        return source_patch.clone();
    }

    let mut cur = vec![[0.0f32; 3]; n];
    for i in 0..n {
        let p = i * 4;
        // Outside mask = fixed Dirichlet boundary from target_bg; inside = initial guess from source_patch
        let buf = if in_mask[i] { &source_patch.data } else { &target_bg.data };
        cur[i] = [buf[p] as f32, buf[p + 1] as f32, buf[p + 2] as f32];
    }

    // Precompute source Laplacian div(v) for each interior pixel
    let mut div = vec![[0.0f32; 3]; interior.len()];
    for (k, &i) in interior.iter().enumerate() {
        let p = i * 4;
        let pl = (i - 1) * 4;
        let pr = (i + 1) * 4;
        let pu = (i - w) * 4;
        let pd = (i + w) * 4;
        for c in 0..3 {
            let sc = source_patch.data[p + c] as f32;
            div[k][c] = 4.0 * sc
                - source_patch.data[pl + c] as f32
                - source_patch.data[pr + c] as f32
                - source_patch.data[pu + c] as f32
                - source_patch.data[pd + c] as f32;
        }
    }

    // Successive Over-Relaxation (omega = 1.65) converges ~5x faster than plain Jacobi
    let omega = 1.65f32;
    for _ in 0..iterations {
        for (k, &i) in interior.iter().enumerate() {
            for c in 0..3 {
                let nb_sum = cur[i - 1][c] + cur[i + 1][c] + cur[i - w][c] + cur[i + w][c];
                let gs = 0.25 * (nb_sum + div[k][c]);
                cur[i][c] = (cur[i][c] + omega * (gs - cur[i][c])).clamp(0.0, 255.0);
            }
        }
    }

    let mut out = target_bg.clone();
    for &i in &interior {
        let p = i * 4;
        out.data[p] = cur[i][0].round().clamp(0.0, 255.0) as u8;
        out.data[p + 1] = cur[i][1].round().clamp(0.0, 255.0) as u8;
        out.data[p + 2] = cur[i][2].round().clamp(0.0, 255.0) as u8;
    }
    out
}

fn patch_confidence(conf: &[f32], w: usize, h: usize, cx: isize, cy: isize, pr: isize) -> f32 {
    let mut sum = 0.0f32;
    let mut cnt = 0u32;
    for dy in -pr..=pr {
        let y = cy + dy;
        if y < 0 || y >= h as isize {
            continue;
        }
        let row = (y as usize) * w;
        for dx in -pr..=pr {
            let x = cx + dx;
            if x >= 0 && x < w as isize {
                sum += conf[row + x as usize];
                cnt += 1;
            }
        }
    }
    if cnt > 0 { sum / cnt as f32 } else { 0.0 }
}

fn isophote_data_term(
    img: &RgbaImageBuf,
    filled: &[bool],
    w: usize,
    h: usize,
    x: isize,
    y: isize,
) -> f32 {
    let get_lum = |qx: isize, qy: isize| -> Option<f32> {
        if qx < 0 || qx >= w as isize || qy < 0 || qy >= h as isize {
            return None;
        }
        let i = (qy as usize) * w + (qx as usize);
        if !filled[i] {
            return None;
        }
        let p = i * 4;
        Some(
            (0.299 * img.data[p] as f32
                + 0.587 * img.data[p + 1] as f32
                + 0.114 * img.data[p + 2] as f32)
                / 255.0,
        )
    };
    let mut max_grad = 0.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            if let (Some(l1), Some(l2)) = (get_lum(x + dx - 1, y + dy), get_lum(x + dx + 1, y + dy))
            {
                max_grad = max_grad.max((l2 - l1).abs());
            }
            if let (Some(l1), Some(l2)) = (get_lum(x + dx, y + dy - 1), get_lum(x + dx, y + dy + 1))
            {
                max_grad = max_grad.max((l2 - l1).abs());
            }
        }
    }
    max_grad.clamp(0.0, 1.0)
}

fn harmonic_fill(src: &RgbaImageBuf, filled: &[bool]) -> RgbaImageBuf {
    let w = src.width as usize;
    let h = src.height as usize;
    let mut cur: Vec<[f32; 3]> = (0..w * h)
        .map(|i| {
            let p = i * 4;
            [src.data[p] as f32, src.data[p + 1] as f32, src.data[p + 2] as f32]
        })
        .collect();
    for _ in 0..80 {
        for y in 1..h.saturating_sub(1) {
            for x in 1..w.saturating_sub(1) {
                let i = y * w + x;
                if !filled[i] {
                    for c in 0..3 {
                        cur[i][c] = 0.25
                            * (cur[i - 1][c] + cur[i + 1][c] + cur[i - w][c] + cur[i + w][c]);
                    }
                }
            }
        }
    }
    let mut out = src.clone();
    for i in 0..w * h {
        if !filled[i] {
            let p = i * 4;
            out.data[p] = cur[i][0].round().clamp(0.0, 255.0) as u8;
            out.data[p + 1] = cur[i][1].round().clamp(0.0, 255.0) as u8;
            out.data[p + 2] = cur[i][2].round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}
