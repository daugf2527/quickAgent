//! Material response is anchored to bitmap coordinates, not the moving brush dab.
use super::{TILE_SIZE, TiledBitmap, organic_canvas_tooth, paper_grain_noise};

/// High paper fibres catch graphite first; greater load reaches into the valleys.
/// Combines coherent cold-press Canson paper hills with a soft velvety graphite-dust
/// undertone so strokes look smoky and tactile rather than harsh 1px salt-and-pepper noise.
/// Modulates deposition, not the final image: a clean area stays completely clean.
#[inline]
pub(super) fn graphite_contact(x: i32, y: i32, tooth: f32, grain: f32, load: f32) -> f32 {
    let fx = x as f32;
    let fy = y as f32;
    // Slight 22° cotton-paper weave anisotropy for authentic drawing-paper feel
    let wx = fx * 0.927 + fy * 0.375;
    let wy = -fx * 0.375 + fy * 0.927;
    // Coherent multi-scale cold-press paper elevation (no raw 1px binary TV static):
    // broad paper hills (~5.6px) + fine cotton tooth (~2.4px) + subtle micro-sparkle
    let hills = smooth_value_noise(wx, wy * 1.18, 5.6, 0x4752_4150);
    let fibers = smooth_value_noise(fx + 11.3, fy - 7.9, 2.35, 0x6361_6E73);
    let micro = paper_grain_noise(x, y, 0x4752_4150);
    let height = 0.44 * hills + 0.34 * fibers + 0.14 * tooth + 0.08 * micro;

    let load_c = load.clamp(0.0, 1.0);
    // Wide, velvety contact ramp so light strokes leave a soft powdery mist on paper peaks
    // while heavier strokes press smoothly into valleys without harsh binary speckles.
    let t = ((height - 0.34 + 0.38 * load_c) / 0.54).clamp(0.0, 1.0);
    let ridge_catch = t * t * (3.0 - 2.0 * t);

    // Velvety graphite powder undertone (softens stark white gaps in valleys, grows with pressure)
    let dust_floor = 0.14 + 0.28 * load_c;
    let contact = (dust_floor + (1.0 - dust_floor) * ridge_catch).clamp(0.0, 1.0);

    let strength = grain.clamp(0.0, 1.0) * 0.92;
    1.0 - strength * (1.0 - contact)
}

/// Smooth C² value noise in world coordinates for low-frequency fluid pooling and
/// surface-tension watercolor shorelines (no high-frequency serrated fuzz).
#[inline]
fn hash_lattice(ix: i32, iy: i32, seed: u32) -> f32 {
    let mut h = (ix as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((iy as u32).wrapping_mul(668_265_263))
        ^ seed.wrapping_mul(1_442_695_041);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_215.0
}

#[inline]
fn smooth_value_noise(x: f32, y: f32, cell: f32, seed: u32) -> f32 {
    let fx = x / cell;
    let fy = y / cell;
    let ix = fx.floor() as i32;
    let iy = fy.floor() as i32;
    let tx = fx - ix as f32;
    let ty = fy - iy as f32;
    let u = tx * tx * tx * (tx * (tx * 6.0 - 15.0) + 10.0);
    let v = ty * ty * ty * (ty * (ty * 6.0 - 15.0) + 10.0);
    let n00 = hash_lattice(ix, iy, seed);
    let n10 = hash_lattice(ix + 1, iy, seed);
    let n01 = hash_lattice(ix, iy + 1, seed);
    let n11 = hash_lattice(ix + 1, iy + 1, seed);
    let nx0 = n00 + (n10 - n00) * u;
    let nx1 = n01 + (n11 - n01) * u;
    nx0 + (nx1 - nx0) * v
}

/// Low-frequency organic water pooling field (`0.0..=1.0`) anchored to paper space.
#[inline]
pub(super) fn water_pool_field(x: i32, y: i32, seed: u32) -> f32 {
    let fx = x as f32;
    let fy = y as f32;
    let broad = smooth_value_noise(fx, fy, 46.0, seed);
    let medium = smooth_value_noise(fx + 19.3, fy - 11.7, 21.0, seed ^ 0x51A7_2319);
    (0.68 * broad + 0.32 * medium).clamp(0.0, 1.0)
}

/// Vary the drying front with smooth surface-tension undulation rather than serrated
/// high-frequency fuzz, staying strictly inside the brush footprint.
pub(super) fn wet_front(x: i32, y: i32, coverage: f32, wet: f32) -> f32 {
    let fx = x as f32;
    let fy = y as f32;
    // Broad surface-tension shoreline waves + gentle medium ripple + whisper of paper tooth
    let broad = smooth_value_noise(fx, fy, 38.0, 0x5741_5348) - 0.5;
    let mid = smooth_value_noise(fx - 7.1, fy + 13.4, 15.0, 0x2F91_C417) - 0.5;
    let micro = organic_canvas_tooth(x, y, 0x5741_5348) - 0.5;
    let relief = 0.62 * broad + 0.28 * mid + 0.10 * micro;
    let edge = (1.0 - coverage * 1.45).max(0.0);
    // Keep deformation inside the footprint: pull shoreline inward slightly so curves
    // stay smooth and never clip against the brush bounding circle.
    let shaped = coverage + (0.35 + 0.65 * wet) * edge * (0.48 * relief - 0.11);
    shaped.clamp(0.0, 1.0)
}

type Pigment = [f32; 4];

// Average in both directions to avoid dragging colour toward a particular endpoint.
// Zero-alpha samples delimit separate runs of wetted paper. Never filter across a gap.
fn diffuse_line(line: &mut [Pigment], scratch: &mut [Pigment], weights: &mut [f32], keep: f32) {
    // Normalize at run ends: repeating the outermost (dark rim) pixel would draw
    // vertical streaks into the interior on each column pass.
    let decay = 1.0 - keep;
    let mut sum = [0.0; 4];
    let mut weight = 0.0;
    for (i, sample) in line.iter().enumerate() {
        if sample[3] == 0.0 {
            sum = [0.0; 4];
            weight = 0.0;
            continue;
        }
        for c in 0..4 {
            sum[c] = sample[c] + decay * sum[c];
        }
        weight = 1.0 + decay * weight;
        scratch[i] = sum;
        weights[i] = weight;
    }
    sum = [0.0; 4];
    weight = 0.0;
    for (i, sample) in line.iter_mut().enumerate().rev() {
        if sample[3] == 0.0 {
            sum = [0.0; 4];
            weight = 0.0;
            continue;
        }
        let norm = (weights[i] + decay * weight).recip();
        for c in 0..4 {
            let right = decay * sum[c];
            sum[c] = sample[c] + right;
            sample[c] = (scratch[i][c] + right) * norm;
        }
        weight = 1.0 + decay * weight;
    }
}

impl TiledBitmap {
    /// Redistribute premultiplied pigment only inside this wash, then settle delicate
    /// capillary backrun darkening along the pinned drying shoreline and cold-press
    /// granulation inside paper valleys.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn diffuse_wash(
        &mut self,
        origin: [i32; 2],
        width: usize,
        field: &[(f32, f32)],
        radius: f32,
        wet: f32,
        grain: f32,
        alpha_lock: bool,
    ) {
        let height = field.len() / width;
        let mut pigment = vec![[0.0; 4]; field.len()];
        let address = |i: usize| {
            let x = origin[0] + (i % width) as i32;
            let y = origin[1] + (i / width) as i32;
            let offset = 4 * (y.rem_euclid(TILE_SIZE) * TILE_SIZE + x.rem_euclid(TILE_SIZE));
            ((x.div_euclid(TILE_SIZE), y.div_euclid(TILE_SIZE)), offset as usize)
        };
        for (i, &(coverage, _)) in field.iter().enumerate() {
            if coverage <= 0.015 { continue; }
            let (key, k) = address(i);
            let Some(tile) = self.tiles.get(&key) else { continue };
            let alpha = tile[k+3] as f32 / 255.0;
            pigment[i] = [tile[k] as f32 * alpha, tile[k+1] as f32 * alpha,
                tile[k+2] as f32 * alpha, alpha];
        }
        let keep = 1.0 / (1.0 + radius * wet * 0.14);
        let mut weights = vec![0.0; width.max(height)];
        let mut scratch = vec![[0.0; 4]; width.max(height)];
        for row in pigment.chunks_exact_mut(width) {
            diffuse_line(row, &mut scratch, &mut weights, keep);
        }
        let mut column = vec![[0.0; 4]; height];
        for x in 0..width {
            for (y, p) in column.iter_mut().enumerate() {
                *p = pigment[y * width + x];
            }
            diffuse_line(&mut column, &mut scratch, &mut weights, keep);
            for (y, p) in column.iter().enumerate() {
                let i = y * width + x;
                if p[3] <= 0.0 { continue; }
                let (key, k) = address(i);
                let Some(tile) = self.tile_mut(key.0, key.1) else { continue };
                let a = tile[k+3] as f32 / 255.0;
                let (cov, flow) = field[i];
                if cov <= 0.015 { continue; }
                let gx = origin[0] + x as i32;
                let gy = origin[1] + y as i32;

                // Blend RGB smoothly inside the wet pool so overlapping wet colors bloom
                // organically, while keeping alpha crisp along the outer meniscus!
                let interior = ((cov - 0.03) / 0.22).clamp(0.0, 1.0);
                let color_mix = wet * flow * (0.28 + 0.56 * interior);
                let alpha_mix = wet * flow * interior * 0.42;

                let mut out_a = (a + alpha_mix * (p[3] - a)).clamp(0.0, 1.0);
                let mut rgb = [0.0f32; 3];
                let denom = (a + color_mix * (p[3] - a)).max(1e-5);
                for c in 0..3 {
                    let v = tile[k+c] as f32 * a;
                    rgb[c] = ((v + color_mix * (p[c] - v)) / denom).clamp(0.0, 255.0);
                }

                // Post-diffusion evaporative drying: narrow organic pigment rim along the
                // meniscus (cov in 0.03..0.24) whose richness ebbs and flows naturally along
                // the shoreline so it never reads as a uniform vector outline.
                let pool = water_pool_field(gx, gy, 0x319A_77E1);
                let rim_var = water_pool_field(gx + 37, gy - 29, 0x7A4B_221D);
                let rim_band = if cov > 0.03 && cov < 0.25 {
                    let t = 1.0 - ((cov - 0.105).abs() / 0.115).clamp(0.0, 1.0);
                    t * t * (0.20 + 1.05 * rim_var * rim_var)
                } else {
                    0.0
                };
                if rim_band > 0.005 {
                    let rim_boost = rim_band * flow * (0.24 + 0.20 * wet);
                    // Concentrate pigment & subtly deepen chroma at pooling pockets
                    let shade = (1.0 - rim_boost * 0.28).clamp(0.74, 1.0);
                    for c in 0..3 {
                        rgb[c] = (rgb[c] * shade).clamp(0.0, 255.0);
                    }
                    if !alpha_lock {
                        out_a = (out_a * (1.0 + rim_boost * 0.56)).clamp(0.0, 0.94);
                    }
                }

                // Cold-press valley settling (granulation) preserved after diffusion
                if grain > 0.05 && !alpha_lock {
                    let tooth = organic_canvas_tooth(gx, gy, 0x5741_5452);
                    let valley = (0.5 - tooth) * grain * 0.26 * (0.45 + 0.55 * pool);
                    out_a = (out_a * (1.0 + valley)).clamp(0.0, 0.94);
                }

                for c in 0..3 {
                    tile[k+c] = rgb[c].round() as u8;
                }
                if !alpha_lock {
                    tile[k+3] = (255.0 * out_a).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushPresetId, Rgba8};

    #[test]
    fn graphite_reaches_valleys_under_pressure_and_repeats_on_the_same_fibres() {
        let mut light = 0.0;
        let mut heavy = 0.0;
        for x in -64..64 {
            let tooth = organic_canvas_tooth(x, 7, 0x4341_4E56);
            let contact = |p| graphite_contact(x, 7, tooth, 0.8, p);
            assert!(contact(0.85) >= contact(0.15));
            light += contact(0.15);
            heavy += contact(0.85);
        }
        assert!(heavy > light * 1.2);
        let mut b = BrushPresetId::CharcoalPencil.default_settings();
        b.taper = false;
        b.scatter = 0.;
        b.radius = 18.;
        b.grain = 0.82;
        b.opacity = 0.3;
        let draw = |p: &mut TiledBitmap| p.stroke_path_with_brush(&[[-30., 7.], [180., 7.]], &b, Rgba8::BLACK, false);
        let mut first = TiledBitmap::new();
        draw(&mut first);
        let mut copy = TiledBitmap::new();
        draw(&mut copy);
        assert_eq!(first, copy);
        let a = |x| first.alpha_at(x as f32, 7.);
        let values: Vec<_> = (0..128).map(a).collect();
        assert!(values.iter().max().unwrap() - values.iter().min().unwrap() > 40);
        draw(&mut copy);
        assert!((0..128).all(|x| copy.alpha_at(x as f32, 7.) >= a(x)));
    }

    #[test]
    fn diffusion_preserves_uniform_colour_and_never_bridges_dry_paper() {
        let mut row = [[80., 0., 0., 0.5], [80., 0., 0., 0.5], [0.; 4], [0., 0., 90., 1.]];
        let original = row;
        diffuse_line(&mut row, &mut [[0.; 4];4], &mut [0.;4], 0.125);
        for (actual, expected) in row.iter().flatten().zip(original.iter().flatten()) {
            assert!((actual - expected).abs() < 1e-4);
        }
        assert_eq!(row[2], [0.; 4]);
        assert_eq!(row[3][0], 0.0);
    }

    #[test]
    fn wet_wash_carries_blue_across_tile_boundary_without_bleeding_outside_stroke() {
        let paint = |wet, locked| {
            let mut sheet = TiledBitmap::new();
            let mut b = BrushPresetId::Watercolor.default_settings();
            b.radius = 26.;
            b.scatter = 0.;
            b.opacity = 0.72;
            b.wet_mix = 0.;
            sheet.stroke_path_with_brush(&[[38., 1.], [38., 100.]], &b, Rgba8::new(0, 0, 255, 255), false);
            let old = sheet.clone();
            b.wet_mix = wet;
            sheet.stroke_path_with_brush_opts(&[[10., 55.], [112., 55.]], &b, Rgba8::new(255, 0, 0, 255), false, locked);
            for y in -20..130 {
                for x in -20..146 {
                    if locked || !(29..=81).contains(&y) {
                        assert_eq!(sheet.alpha_at(x as f32, y as f32), old.alpha_at(x as f32, y as f32));
                    }
                }
            }
            sheet
        };
        let dry = paint(0., false);
        let wet = paint(0.9, false);
        let blue = |p: &TiledBitmap| p.tiles[&(1,0)][(55*64 + 1)*4 + 2];
        assert_eq!(blue(&dry), 0);
        assert!(blue(&wet) > 5);
        assert_eq!(paint(0.9, false), wet);
        paint(0., true);
        paint(0.9, true);
    }
}

