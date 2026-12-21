//! Material response is anchored to bitmap coordinates, not the moving brush dab.
use super::{TILE_SIZE, TiledBitmap, paper_grain_noise};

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

/// World-anchored cold-press cotton watercolor paper heightfield (`0.0..=1.0`).
/// Valleys (`< 0.5`) trap granulating pigment; peaks (`> 0.5`) resist dry-brush paint.
#[inline]
pub fn cold_press_paper_height(x: f32, y: f32, seed: u32) -> f32 {
    let wx = x * 0.927 + y * 0.375;
    let wy = -x * 0.375 + y * 0.927;
    let broad = smooth_value_noise(wx, wy * 1.12, 16.5, seed ^ 0x5743_3101);
    let hills = smooth_value_noise(wx + 7.3, wy - 5.1, 6.2, seed ^ 0x5743_3102);
    let fibers = smooth_value_noise(x - 13.7, y + 9.4, 2.5, seed ^ 0x5743_3103);
    (0.30 * broad + 0.42 * hills + 0.28 * fibers).clamp(0.0, 1.0)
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

#[inline]
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A few broad, lobed backruns rather than a contour around every paper fibre.
/// Keep fine granulation out of the level set: it would split one rim into many cracks.
#[inline]
pub fn cauliflower_bloom_field(x: f32, y: f32, seed: u32) -> (f32, f32) {
    let warp = smooth_value_noise(x, y, 25.0, seed ^ 0x4649_4252) - 0.5;
    let u = 0.86 * x + 0.51 * y + 17.0 * warp;
    let v = 0.86 * y - 0.51 * x - 12.0 * warp;
    let base = smooth_value_noise(u + 23.1, v - 17.4, 52.0, seed ^ 0x424C_4F4D);
    let lobe = smooth_value_noise(u - 9.7, v + 31.2, 19.0, seed ^ 0x4341_554C);
    let pocket = 0.78 * base + 0.22 * lobe;
    let lift = ease((pocket - 0.65) / 0.25);
    let ring = ease(1.0 - (pocket - 0.67).abs() / 0.135);
    (lift, ring * ease((base - 0.54) / 0.30) * 0.54)
}

/// Mix fibre-scale cracks back into small blooms. At neutral scale use exactly
/// the broad field shared with region washes, with no extra fibre sampling.
fn brush_backrun(x: f32, y: f32, frequency: f32, cracks: f32) -> (f32, f32) {
    let seed = 0x5743_424C;
    let (x, y) = (x * frequency, y * frequency);
    let (lift, ring) = cauliflower_bloom_field(x, y, seed);
    if cracks == 0.0 {
        return (lift, ring);
    }
    let base = smooth_value_noise(x + 23.1, y - 17.4, 34.0, seed ^ 0x424C_4F4D);
    let lobe = smooth_value_noise(x - 9.7, y + 31.2, 14.5, seed ^ 0x4341_554C);
    let valley = 1.0 - cold_press_paper_height(x, y, seed ^ 0x4649_4252);
    let pocket = 0.58 * base + 0.28 * lobe + 0.14 * valley;
    let inner = ((pocket - 0.66) / 0.24).clamp(0.0, 1.0);
    let line = (1.0 - (pocket - 0.61).abs() / 0.095).max(0.0);
    let rim = line * line * (0.45 + 0.55 * valley);
    (lift + cracks * (inner * inner - lift), ring + cracks * (rim - ring))
}

/// Maximum fractional extension of a wet dab. Scale down with pressure at the tip,
/// and limit the extra working area of even the largest brush to six pixels per side.
pub(super) fn capillary_spread(radius: f32, wet: f32, water: f32) -> f32 {
    // Preserve the default 0.65 glaze footprint; extra water opens the fringe.
    (6.0 / radius).min(0.16) * wet * ease((water - 0.65) / 0.35)
}

/// Coverage is measured in the expanded search disc. Only valleys and water-rich
/// patches reach its edge; peaks hold the pigment back inside the original dab.
pub(super) fn wet_front(x: i32, y: i32, coverage: f32, wet: f32, spread: f32) -> f32 {
    if coverage <= 0.0 || coverage >= 1.0 / 1.12 {
        return coverage;
    }
    let fx = x as f32;
    let fy = y as f32;
    let broad = smooth_value_noise(fx, fy, 30.0, 0x5741_5348) - 0.5;
    let mid = smooth_value_noise(fx - 7.1, fy + 13.4, 11.0, 0x2F91_C417) - 0.5;
    let paper = cold_press_paper_height(fx, fy, 0x5741_5348) - 0.5;
    let edge = 1.0 - coverage * 1.12;
    let relief = 0.44 * broad + 0.32 * mid + 0.24 * paper;
    let dry = (0.54 + 0.78 * wet) * (0.92 * relief - 0.16);
    if spread <= 0.0 {
        return (coverage + edge * dry).clamp(0.0, 1.0);
    }
    let wick = ease(0.52 + 0.65 * broad + 0.62 * mid - 0.85 * paper);
    let retreat = (0.12 + 1.55 * spread) * (1.0 - wick);
    let mix = ease(spread / 0.07);
    (coverage + edge * (dry * (1.0 - mix) - retreat * mix)).clamp(0.0, 1.0)
}

/// Vary both location and width of the evaporating rim. Dry stretches interrupt
/// the band instead of drawing a dark parallel outline for each overlapping stroke.
fn rim_deposit(coverage: f32, pool: f32, pocket: f32, paper: f32) -> f32 {
    let center = 0.08 + 0.12 * pool + 0.05 * (paper - 0.5);
    let width = 0.08 + 0.10 * pocket;
    let band = ease(1.0 - (coverage - center).abs() / width);
    band * ease((pocket - 0.36) / 0.49) * (0.82 - 0.46 * paper)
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
    /// Redistribute premultiplied pigment only inside this wash, then settle organic
    /// capillary backrun darkening along pooling pockets, cauliflower blooms, and
    /// cold-press granulation inside paper valleys.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn diffuse_wash(
        &mut self,
        origin: [i32; 2],
        width: usize,
        field: &[(f32, f32)],
        radius: f32,
        wet: f32,
        water_load: f32,
        grain: f32,
        texture: crate::WatercolorTexture,
        alpha_lock: bool,
        clean_water_lift: f32,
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
        let eff_wet = (wet * (0.72 + 0.48 * water_load.clamp(0.0, 1.0))).clamp(0.0, 1.0);
        let reach = if clean_water_lift > 0.0 { 0.34 } else { 0.24 };
        let keep = 1.0 / (1.0 + radius * eff_wet * reach);
        let mut weights = vec![0.0; width.max(height)];
        let mut scratch = vec![[0.0; 4]; width.max(height)];
        let mut column = vec![[0.0; 4]; height];
        let passes = if eff_wet >= 0.42 || clean_water_lift > 0.0 { 2 } else { 1 };
        for _ in 0..passes {
            for row in pigment.chunks_exact_mut(width) {
                diffuse_line(row, &mut scratch, &mut weights, keep);
            }
            for x in 0..width {
                for (y, p) in column.iter_mut().enumerate() {
                    *p = pigment[y * width + x];
                }
                diffuse_line(&mut column, &mut scratch, &mut weights, keep);
                for (y, p) in column.iter().enumerate() {
                    pigment[y * width + x] = *p;
                }
            }
        }
        let bloom_strength = ((eff_wet - 0.30).max(0.0) * (0.45 + 0.55 * water_load.clamp(0.0, 1.0))).clamp(0.0, 1.0);
        let frequency = (1.0 - 2.0 * texture.backrun_scale).exp2();
        let cracks = ease(1.0 - 2.0 * texture.backrun_scale);
        let fine_contrast = cracks * (texture.backrun_strength - 0.5).max(0.0) * 1.6;
        let bloom_strength = bloom_strength * (2.0 * texture.backrun_strength);
        for y in 0..height {
            for x in 0..width {
                let i = y * width + x;
                let p = pigment[i];
                if p[3] <= 0.0 { continue; }
                let (key, k) = address(i);
                let Some(tile) = self.tile_mut(key.0, key.1) else { continue };
                let a = tile[k+3] as f32 / 255.0;
                // Clean water must never deposit pigment onto completely dry unpainted paper
                if clean_water_lift > 0.0 && a <= 0.004 && p[3] <= 0.015 {
                    continue;
                }
                let (cov, flow) = field[i];
                if cov <= 0.015 { continue; }
                let gx = origin[0] + x as i32;
                let gy = origin[1] + y as i32;
                let paper_h = texture.relief(cold_press_paper_height(gx as f32, gy as f32, 0x5741_5452));

                // Blend RGB smoothly inside the wet pool so overlapping wet colors bloom
                // organically across their shared wet zone.
                let interior = ((cov - 0.03) / 0.20).clamp(0.0, 1.0);
                let color_mix = (eff_wet * flow * (0.40 + 0.54 * interior)).clamp(0.0, 0.94);
                let alpha_mix = (eff_wet * flow * interior * if clean_water_lift > 0.0 { 0.65 } else { 0.48 }).clamp(0.0, 0.85);

                let mut out_a = (a + alpha_mix * (p[3] - a)).clamp(0.0, 1.0);
                let mut rgb = [0.0f32; 3];
                let denom = (a + color_mix * (p[3] - a)).max(1e-5);
                for c in 0..3 {
                    let v = tile[k+c] as f32 * a;
                    rgb[c] = ((v + color_mix * (p[c] - v)) / denom).clamp(0.0, 255.0);
                }

                // Clean-water highlight lifting in the brush belly + pigment push toward the rim
                if clean_water_lift > 0.0 && !alpha_lock && out_a > 0.008 {
                    let belly = ((cov - 0.24) / 0.52).clamp(0.0, 1.0);
                    let lift_factor = clean_water_lift * flow * belly * (0.42 + 0.34 * paper_h);
                    out_a = (out_a * (1.0 - lift_factor.clamp(0.0, 0.62))).clamp(0.0, 0.96);
                }

                // Intermittent organic pooling along the evaporating meniscus (breaks uniform outline!)
                let pool = water_pool_field(gx, gy, 0x319A_77E1);
                // Dense washes already carry the previous stroke's paper pattern.
                // Re-stamping the full backrun on each pass produces dark fissures.
                let settling = 1.0 - 0.86 * ease((out_a - 0.28) / 0.48);
                let rim_band = if cov < 0.42 {
                    let pocket = water_pool_field(gx + 37, gy - 29, 0x7A4B_221D);
                    rim_deposit(cov, pool, pocket, paper_h)
                } else {
                    0.0
                };
                if rim_band > 0.005 && out_a > 0.01 {
                    let rim_boost = rim_band * (2.0 * texture.wet_edge) * flow * settling * (0.20 + 0.28 * eff_wet + clean_water_lift * 0.26);
                    let shade = (1.0 - rim_boost * 0.26).clamp(0.72, 1.0);
                    for c in 0..3 {
                        rgb[c] = (rgb[c] * shade).clamp(0.0, 255.0);
                    }
                    if !alpha_lock {
                        out_a = (out_a * (1.0 + rim_boost * 0.52)).clamp(0.0, 0.95);
                    }
                }

                // Organic interior cauliflower backrun blooms when water load & wet_mix are high
                if bloom_strength > 0.04 && cov > 0.14 && out_a > 0.015 {
                    let (b_lift, b_ring) = brush_backrun(gx as f32, gy as f32, frequency, cracks);
                    let mask = ease((cov - 0.14) / 0.22) * bloom_strength * flow * settling;
                    // Restore the old dark, fine contours only at high strength and small scale.
                    let b_ring = b_ring * (1.0 + fine_contrast);
                    if !alpha_lock {
                        let delta = (-0.22 * b_lift + 0.28 * b_ring) * mask;
                        out_a = (out_a * (1.0 + delta)).clamp(0.0, 0.95);
                    }
                    if b_ring > 0.0 {
                        let ring_shade = (1.0 - 0.14 * b_ring * mask).clamp(0.84, 1.0);
                        for c in 0..3 {
                            rgb[c] = (rgb[c] * ring_shade).clamp(0.0, 255.0);
                        }
                    }
                }

                // Cold-press valley settling (granulation) preserved after diffusion
                if grain > 0.05 && !alpha_lock && out_a > 0.005 {
                    let valley = (0.5 - paper_h) * grain * 0.34 * (0.45 + 0.55 * pool) * flow;
                    out_a = (out_a * (1.0 + valley)).clamp(0.0, 0.95);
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
    use crate::raster::organic_canvas_tooth;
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

    #[test]
    fn watercolor_recipes_render_distinctly_and_preserve_nib() {
        let mut brush = BrushPresetId::Watercolor.default_settings();
        brush.radius = 34.;
        brush.opacity = 0.74;
        let mut saved = serde_json::to_value(brush).unwrap();
        saved.as_object_mut().unwrap().remove("watercolor");
        let restored: crate::BrushSettings = serde_json::from_value(saved).unwrap();
        assert_eq!(restored, brush);
        let render = |b: &crate::BrushSettings| {
            let mut sheet = TiledBitmap::new();
            sheet.stroke_path_with_brush(
                &[[12., 53.], [268., 53.]], b, Rgba8::rgb(26, 82, 139), false,
            );
            sheet
        };
        let mut samples = Vec::new();
        for style in crate::WatercolorStyle::ALL {
            style.apply(&mut brush);
            assert_eq!((brush.radius, brush.opacity), (34., 0.74));
            let image = render(&brush);
            assert!(!image.tiles.is_empty() && !samples.contains(&image));
            samples.push(image);
        }
        crate::WatercolorStyle::WetOnWet.apply(&mut brush);
        let reference = render(&brush);
        let mut controls = [brush; 6];
        controls[0].watercolor.backrun_strength = 0.0;
        controls[1].watercolor.backrun_scale = 0.05;
        controls[2].watercolor.sediment = 0.0;
        controls[3].watercolor.wet_edge = 0.0;
        controls[4].watercolor.capillary = 0.0;
        controls[5].watercolor.paper_roughness = 0.0;
        for (i, b) in controls.iter().enumerate() {
            assert!(render(b) != reference, "inactive material control {i}");
        }
        let mut no_blooms = controls[0];
        no_blooms.watercolor.backrun_scale = 0.0;
        assert_eq!(render(&no_blooms), render(&controls[0]));
        let contained = render(&controls[4]);
        for x in 12..268 {
            assert_eq!(contained.alpha_at(x as f32, 18.), 0);
        }
    }

    #[test]
    fn capillary_fringe_is_local_variable_and_only_on_wet_paint() {
        let paint = |wet, water, locked| {
            let mut sheet = TiledBitmap::new();
            let mut b = BrushPresetId::Watercolor.default_settings();
            b.radius = 46.;
            b.scatter = 0.;
            b.opacity = 0.78;
            b.pigment_depletion = 0.;
            b.wet_mix = wet;
            b.water_load = water;
            sheet.stroke_path_with_brush_opts(
                &[[-96., 46.], [288., 46.]],
                &b,
                Rgba8::rgb(12, 81, 122),
                false,
                locked,
            );
            sheet
        };
        let wet = paint(1., 1., false);
        assert_eq!(wet, paint(1., 1., false));
        assert!(paint(1., 1., true).tiles.is_empty());
        assert_eq!(capillary_spread(46., 1., 0.65), 0.0);
        let dry = paint(0., 1., false);
        let low = paint(1., 0.2, false);
        let mut depths = Vec::new();
        for x in -96..288 {
            let at = |sheet: &TiledBitmap, y: i32| sheet.alpha_at(x as f32, y as f32);
            assert_eq!(at(&dry, -1), 0);
            assert_eq!(at(&low, -1), 0);
            assert_eq!(at(&wet, -7), 0);
            assert_eq!(at(&wet, 98), 0);
            depths.push((1..=6).filter(|d| at(&wet, -*d) > 3).count());
        }
        assert!(depths.iter().any(|&d| d >= 3));
        assert!(depths.contains(&0));
        assert!(capillary_spread(128., 1., 1.) * 128. <= 6.);
    }

    #[test]
    fn watercolor_backruns_are_sparse_and_rims_follow_local_pooling() {
        let mut strong = 0;
        let mut variation = 0.;
        for y in 0..256 {
            let mut last = 0.;
            for x in 0..256 {
                let (_, ring) = cauliflower_bloom_field(x as f32, y as f32, 0x5743_424C);
                strong += usize::from(ring > 0.25);
                if x > 0 {
                    variation += (ring - last).abs();
                }
                last = ring;
            }
        }
        // Retain visible blooms, but avoid dense, high-frequency contour lines.
        let area = 256 * 256;
        let density = strong as f32 / area as f32;
        let roughness = variation / area as f32;
        assert!((0.01..0.25).contains(&density), "strong backrun fraction: {density}");
        assert!(roughness < 0.025, "mean adjacent change: {roughness}");
        assert_eq!(rim_deposit(0.1, 0.5, 0.1, 0.5), 0.0);
        let rim = |cov, pool| rim_deposit(cov, pool, 0.9, 0.5);
        assert!(rim(0.1, 0.1) > rim(0.2, 0.1));
        assert!(rim(0.1, 0.9) < rim(0.2, 0.9));
    }

    #[test]
    fn clean_water_lifts_and_softens_without_painting_empty_paper() {
        let mut sheet = TiledBitmap::new();
        let mut wc = BrushPresetId::Watercolor.default_settings();
        wc.radius = 22.;
        wc.opacity = 0.65;
        wc.scatter = 0.;
        wc.wet_mix = 0.2;
        wc.water_load = 0.5;
        wc.pigment_depletion = 0.0;
        sheet.stroke_path_with_brush(
            &[[40., 60.], [160., 60.]],
            &wc,
            Rgba8::new(35, 110, 185, 255),
            false,
        );
        let before_mid_a = sheet.alpha_at(100., 60.);
        assert!(before_mid_a > 80);

        let mut cw = BrushPresetId::CleanWater.default_settings();
        cw.radius = 20.;
        cw.opacity = 0.72;
        cw.scatter = 0.;
        cw.wet_mix = 0.9;
        cw.water_load = 0.92;
        // Pass across painted region AND onto dry empty paper (x=210..260)
        sheet.stroke_path_with_brush(
            &[[80., 60.], [120., 60.]],
            &cw,
            Rgba8::new(220, 40, 40, 255), // must be ignored (0 pigment)
            false,
        );
        sheet.stroke_path_with_brush(
            &[[210., 60.], [260., 60.]],
            &cw,
            Rgba8::new(220, 40, 40, 255),
            false,
        );
        let after_mid_a = sheet.alpha_at(100., 60.);
        // Clean water lifts pigment from the center belly and leaves empty paper completely untouched.
        assert!(
            after_mid_a < before_mid_a,
            "clean water should lift highlight: before={before_mid_a} after={after_mid_a}"
        );
        assert_eq!(
            sheet.alpha_at(235., 60.),
            0,
            "clean water must never deposit pigment on empty paper"
        );
    }

    #[test]
    fn watercolor_pigment_depletion_fades_along_stroke() {
        let mut sheet = TiledBitmap::new();
        let mut wc = BrushPresetId::Watercolor.default_settings();
        wc.radius = 16.;
        wc.opacity = 0.65;
        wc.scatter = 0.;
        wc.taper = false;
        wc.wet_mix = 0.15;
        wc.water_load = 0.45;
        wc.pigment_depletion = 0.85;
        sheet.stroke_path_with_brush(
            &[[20., 50.], [260., 50.]],
            &wc,
            Rgba8::new(190, 55, 65, 255),
            false,
        );
        let start_avg: f32 = (35..75).map(|x| sheet.alpha_at(x as f32, 50.) as f32).sum::<f32>() / 40.0;
        let end_avg: f32 = (205..245).map(|x| sheet.alpha_at(x as f32, 50.) as f32).sum::<f32>() / 40.0;
        assert!(
            start_avg > end_avg * 1.35,
            "expected pigment depletion fade: start={start_avg:.1} end={end_avg:.1}"
        );
    }

    #[test]
    fn watercolor_sparse_pressure_taper_stays_smooth() {
        use crate::raster::PressureProfile;
        let mut sheet = TiledBitmap::new();
        let mut wc = BrushPresetId::Watercolor.default_settings();
        wc.radius = 22.;
        wc.opacity = 0.55;
        wc.scatter = 0.;
        wc.taper = false;
        wc.wet_mix = 0.55;
        wc.water_load = 0.68;
        wc.pigment_depletion = 0.25;
        let pts = [[30., 80.], [90., 76.], [150., 80.], [210., 78.], [270., 80.]];
        let profile = PressureProfile::new(vec![
            [0.0, 0.15],
            [0.25, 0.95],
            [0.5, 0.72],
            [0.75, 0.38],
            [1.0, 0.04],
        ])
        .unwrap();
        sheet.stroke_path_with_profiles(
            &pts,
            &wc,
            None,
            Rgba8::new(40, 125, 168, 255),
            false,
            false,
            Some(&profile),
            None,
        );
        // Measure vertical stroke thickness at belly vs tapered tail.
        let height_at = |x: i32| -> i32 {
            (40..120).filter(|&y| sheet.alpha_at(x as f32, y as f32) > 8).count() as i32
        };
        let belly = height_at(92);
        let mid_tail = height_at(208);
        let tip = height_at(260);
        assert!(
            belly > mid_tail && mid_tail >= tip && tip > 0,
            "expected smooth monotonic taper: belly={belly} mid_tail={mid_tail} tip={tip}"
        );
    }

    #[test]
    fn watercolor_wash_region_has_irregular_edge_and_granulation() {
        use crate::region::{
            RegionPaintParams, RegionShading, RegionShape, RegionStyle, paint_region,
        };
        let mut sheet = TiledBitmap::new();
        let params = RegionPaintParams {
            shape: RegionShape::Polygon {
                points: vec![[30., 30.], [190., 30.], [190., 150.], [30., 150.]],
                holes: vec![],
                smooth: 0.4,
            },
            shading: RegionShading::Flat {
                color: Rgba8::new(42, 118, 172, 255),
                opacity: 0.52,
            },
            style: RegionStyle::WatercolorWash {
                grain: 0.75,
                wet_edge: 0.75,
            },
            feather_px: 10.0,
            fade: None,
            alpha_lock: false,
            seed: 42,
        };
        paint_region(&mut sheet, 240.0, 200.0, &params, None);
        // Edge should have organic variation (not constant alpha along the same y=34 scanline).
        let edge_vals: Vec<u8> = (45..175).map(|x| sheet.alpha_at(x as f32, 34.)).collect();
        let min_e = *edge_vals.iter().min().unwrap();
        let max_e = *edge_vals.iter().max().unwrap();
        assert!(
            max_e - min_e >= 8,
            "expected organic irregular watercolor shoreline variation, got min={min_e} max={max_e}"
        );
        // Interior should have pigment painted and subtle paper granulation variance.
        let inner_vals: Vec<u8> = (60..160).map(|x| sheet.alpha_at(x as f32, 90.)).collect();
        let inner_max = *inner_vals.iter().max().unwrap();
        let inner_min = *inner_vals.iter().min().unwrap();
        assert!(inner_max > 60 && inner_max > inner_min + 4);
    }

    #[test]
    #[ignore = "visual verification swatch generator; set WATERCOLOR_SWATCH_OUT_DIR"]
    fn render_watercolor_v3_verification_swatches() {
        use crate::model::{ArtboardPreset, DesignDocument, DesignNode, NodeKind};
        use crate::raster::PressureProfile;
        use crate::region::{
            RegionPaintParams, RegionShading, RegionShape, RegionStyle, paint_region,
        };
        let out_dir = std::env::var("WATERCOLOR_SWATCH_OUT_DIR")
            .unwrap_or_else(|_| "/tmp/watercolor_v3_verify".to_string());
        std::fs::create_dir_all(&out_dir).unwrap();

        let save = |name: &str, w: f32, h: f32, bm: TiledBitmap| {
            let mut doc = DesignDocument::blank(ArtboardPreset::Icon512);
            doc.artboard.name = name.to_string();
            doc.artboard.width = w;
            doc.artboard.height = h;
            doc.artboard.background = Rgba8::rgb(252, 249, 243);
            doc.paper_grain = 0.28;
            doc.layers.push(DesignNode::new("wc", NodeKind::Raster { bitmap: bm }));
            let png = crate::render::export_png(&doc, 2.0).unwrap();
            std::fs::write(format!("{out_dir}/{name}.png"), png).unwrap();
        };

        // 1. Sparse-point pressure taper smoothness (reproduces 收尖测试)
        {
            let mut bm = TiledBitmap::new();
            let mut wc = BrushPresetId::Watercolor.default_settings();
            wc.radius = 24.0;
            wc.opacity = 0.52;
            wc.scatter = 0.04;
            wc.taper = false;
            wc.wet_mix = 0.58;
            wc.water_load = 0.72;
            wc.pigment_depletion = 0.22;
            let p_taper = PressureProfile::new(vec![
                [0.0, 0.14],
                [0.24, 0.96],
                [0.52, 0.70],
                [0.78, 0.34],
                [1.0, 0.04],
            ])
            .unwrap();
            let p_petal = PressureProfile::new(vec![
                [0.0, 0.06],
                [0.35, 1.0],
                [0.72, 0.55],
                [1.0, 0.05],
            ])
            .unwrap();
            // Sparse 5-point wave (blue)
            bm.stroke_path_with_profiles(
                &[[40., 80.], [130., 56.], [230., 86.], [340., 62.], [450., 82.]],
                &wc,
                None,
                Rgba8::rgb(46, 128, 168),
                false,
                false,
                Some(&p_taper),
                None,
            );
            // Sparse 5-point wave (coral)
            bm.stroke_path_with_profiles(
                &[[40., 175.], [130., 152.], [230., 182.], [340., 158.], [450., 176.]],
                &wc,
                None,
                Rgba8::rgb(222, 92, 74),
                false,
                false,
                Some(&p_taper),
                None,
            );
            // Curved petal-tip taper (3 strokes radiating)
            wc.radius = 28.0;
            wc.opacity = 0.44;
            for (pts, col) in [
                (vec![[85., 325.], [155., 265.], [245., 250.], [340., 265.]], Rgba8::rgb(214, 62, 54)),
                (vec![[115., 335.], [210., 305.], [310., 302.], [410., 320.]], Rgba8::rgb(235, 124, 64)),
                (vec![[100., 348.], [185., 345.], [285., 352.], [375., 338.]], Rgba8::rgb(72, 134, 88)),
            ] {
                bm.stroke_path_with_profiles(&pts, &wc, None, col, false, false, Some(&p_petal), None);
            }
            save("01_taper_smoothness", 500.0, 400.0, bm);
        }

        // 2. Wet-in-wet comparison (dry wet_mix=0 vs medium wet_mix=0.6 vs juicy wet_mix=0.92)
        {
            let mut bm = TiledBitmap::new();
            let configs = [
                (75.0f32, 0.0f32, 0.50f32),
                (195.0, 0.62, 0.72),
                (315.0, 0.92, 0.88),
            ];
            for (cy, wm, wl) in configs {
                let mut wc = BrushPresetId::Watercolor.default_settings();
                wc.radius = 28.0;
                wc.opacity = 0.56;
                wc.scatter = 0.04;
                wc.wet_mix = wm;
                wc.water_load = wl;
                wc.pigment_depletion = 0.12;
                bm.stroke_path_with_brush(
                    &[[45., cy - 10.], [160., cy + 12.], [280., cy - 8.], [420., cy + 6.]],
                    &wc,
                    Rgba8::rgb(42, 118, 174),
                    false,
                );
                bm.stroke_path_with_brush(
                    &[[95., cy + 28.], [210., cy - 22.], [340., cy + 24.], [445., cy - 14.]],
                    &wc,
                    Rgba8::rgb(226, 86, 72),
                    false,
                );
            }
            save("02_wet_in_wet_compare", 500.0, 390.0, bm);
        }

        // 3. Water load, dry-brush flying-white, pigment depletion, and Clean Water lifting
        {
            let mut bm = TiledBitmap::new();
            // Row 1: low water_load + dry_edge (飞白)
            let mut wc = BrushPresetId::Watercolor.default_settings();
            wc.radius = 22.0;
            wc.opacity = 0.62;
            wc.wet_mix = 0.15;
            wc.water_load = 0.18;
            wc.dry_edge = 0.58;
            wc.pigment_depletion = 0.35;
            wc.grain = 0.65;
            bm.stroke_path_with_brush(
                &[[45., 70.], [180., 62.], [320., 76.], [455., 66.]],
                &wc,
                Rgba8::rgb(44, 108, 152),
                false,
            );

            // Row 2: high water_load + strong pigment depletion
            wc.wet_mix = 0.68;
            wc.water_load = 0.85;
            wc.dry_edge = 0.15;
            wc.pigment_depletion = 0.88;
            wc.grain = 0.45;
            bm.stroke_path_with_brush(
                &[[45., 160.], [180., 152.], [320., 166.], [455., 158.]],
                &wc,
                Rgba8::rgb(208, 66, 62),
                false,
            );

            // Row 3: Clean Water lifting & softening across painted band + blank right side
            wc.radius = 28.0;
            wc.opacity = 0.64;
            wc.wet_mix = 0.35;
            wc.water_load = 0.65;
            wc.pigment_depletion = 0.0;
            bm.stroke_path_with_brush(
                &[[45., 265.], [210., 265.], [340., 265.]],
                &wc,
                Rgba8::rgb(42, 118, 174),
                false,
            );
            bm.stroke_path_with_brush(
                &[[45., 295.], [210., 295.], [340., 295.]],
                &wc,
                Rgba8::rgb(228, 134, 52),
                false,
            );
            let mut cw = BrushPresetId::CleanWater.default_settings();
            cw.radius = 26.0;
            cw.opacity = 0.78;
            cw.wet_mix = 0.92;
            cw.water_load = 0.95;
            // Sweep through center of painted band to lift highlight & blend seam, then into blank paper (x=380..465)
            bm.stroke_path_with_brush(
                &[[145., 235.], [195., 280.], [250., 325.]],
                &cw,
                Rgba8::rgb(0, 200, 0),
                false,
            );
            bm.stroke_path_with_brush(
                &[[385., 265.], [465., 295.]],
                &cw,
                Rgba8::rgb(0, 200, 0),
                false,
            );
            save("03_water_load_depletion_clean_water", 500.0, 360.0, bm);
        }

        // 4. RegionStyle::WatercolorWash organic irregular shorelines + cauliflower blooms
        {
            let mut bm = TiledBitmap::new();
            let washes = [
                (
                    vec![[45., 55.], [260., 45.], [290., 210.], [60., 230.]],
                    Rgba8::rgb(52, 136, 178),
                    0.50,
                    12.0,
                    0.75,
                    0.82,
                    11u32,
                ),
                (
                    vec![[185., 95.], [445., 75.], [455., 265.], [195., 285.]],
                    Rgba8::rgb(228, 108, 86),
                    0.46,
                    14.0,
                    0.68,
                    0.86,
                    29u32,
                ),
                (
                    vec![[115., 185.], [355., 175.], [335., 345.], [95., 330.]],
                    Rgba8::rgb(232, 178, 68),
                    0.44,
                    10.0,
                    0.72,
                    0.78,
                    53u32,
                ),
            ];
            for (pts, color, opacity, feather_px, grain, wet_edge, seed) in washes {
                let params = RegionPaintParams {
                    shape: RegionShape::Polygon {
                        points: pts,
                        holes: vec![],
                        smooth: 0.75,
                    },
                    shading: RegionShading::Flat { color, opacity },
                    style: RegionStyle::WatercolorWash { grain, wet_edge },
                    feather_px,
                    fade: None,
                    alpha_lock: false,
                    seed,
                };
                paint_region(&mut bm, 500.0, 390.0, &params, None);
            }
            save("04_region_watercolor_wash", 500.0, 390.0, bm);
        }

        // Same paper coordinates, pigment, radius and opacity for every recipe.
        for style in crate::WatercolorStyle::ALL {
            let mut bm = TiledBitmap::new();
            let mut wc = BrushPresetId::Watercolor.default_settings();
            style.apply(&mut wc);
            wc.radius = 34.;
            wc.opacity = 0.72;
            bm.stroke_path_with_brush(
                &[[52., 57.], [154., 74.], [292., 48.], [430., 68.]],
                &wc, Rgba8::rgb(15, 87, 135), false,
            );
            wc.radius = 27.;
            bm.stroke_path_with_brush(
                &[[165., 36.], [231., 76.], [335., 95.], [440., 73.]],
                &wc, Rgba8::rgb(213, 64, 38), false,
            );
            save(style.label(), 490.0, 136.0, bm);
        }

        // Single saturated wash, then overlapping parallel strokes at the same load.
        {
            let mut bm = TiledBitmap::new();
            let mut wc = BrushPresetId::Watercolor.default_settings();
            wc.radius = 46.0;
            wc.opacity = 0.78;
            wc.wet_mix = 1.0;
            wc.water_load = 1.0;
            wc.pigment_depletion = 0.0;
            wc.scatter = 0.0;
            let ink = Rgba8::rgb(12, 81, 122);
            for y in [70., 197., 221., 245.] {
                bm.stroke_path_with_brush(&[[65., y], [435., y]], &wc, ink, false);
            }
            save("05_capillary_edges", 500.0, 320.0, bm);
        }
    }
}

