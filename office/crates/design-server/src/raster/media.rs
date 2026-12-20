//! Material response is anchored to bitmap coordinates, not the moving brush dab.
use super::{TILE_SIZE, TiledBitmap, organic_canvas_tooth, paper_grain_noise};

/// High paper fibres catch graphite first; greater load reaches into the valleys.
/// Modulate deposition, not the final image: a clean area stays completely clean.
#[inline]
pub(super) fn graphite_contact(x: i32, y: i32, tooth: f32, grain: f32, load: f32) -> f32 {
    let height = 0.39 * tooth + 0.61 * paper_grain_noise(x, y, 0x4752_4150);
    let t = ((height - 0.40 + 0.29 * load) / 0.34).clamp(0.0, 1.0);
    let contact = t * t * (3.0 - 2.0 * t);
    // A small residue lets another pass darken a valley without losing the tooth.
    let strength = grain * 0.94;
    1.0 - strength * (1.0 - contact)
}

/// Vary the drying front without moving the outline outside the brush footprint.
pub(super) fn wet_front(x: i32, y: i32, coverage: f32, wet: f32) -> f32 {
    let relief = organic_canvas_tooth(x, y, 0x5741_5348) - 0.5;
    let edge = (1.0 - coverage * 1.6).max(0.0);
    (coverage + wet * edge * (0.42 * relief - 0.05)).clamp(0.0, 1.0)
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
    /// Redistribute premultiplied pigment only inside this wash. No persistent wet state:
    /// the next stroke explicitly chooses whether to reactivate the underlying colour.
    pub(super) fn diffuse_wash(&mut self, origin: [i32; 2], width: usize, field: &[(f32, f32)],
        radius: f32, wet: f32, alpha_lock: bool) {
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
        let keep = 1.0 / (1.0 + radius * wet * 0.125);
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
                let amount = wet * flow * (cov * 3.0).min(1.0) * 0.82;
                let out = a + amount * (p[3] - a);
                for c in 0..3 {
                    let v = tile[k+c] as f32 * a;
                    tile[k+c] = ((v + amount * (p[c] - v)) / out).round() as u8;
                }
                if !alpha_lock {
                    tile[k+3] = (255.0 * out).round() as u8;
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

