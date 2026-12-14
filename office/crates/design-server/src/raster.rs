//! Krita-inspired sparse `64x64` tiled RGBA8 bitmap engine.
//! Blank regions allocate zero memory; brush & eraser strokes only touch affected tiles.

use crate::brush::BrushSettings;
use crate::model::{BlendMode, Rgba8};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

pub const TILE_SIZE: i32 = 64;
const TILE_BYTES: usize = (TILE_SIZE as usize) * (TILE_SIZE as usize) * 4;

#[derive(Debug, Clone, PartialEq)]
pub struct TiledBitmap {
    pub offset: [f32; 2],
    /// Sparse map of `(tile_x, tile_y)` -> straight RGBA8 `64*64*4` bytes.
    pub tiles: BTreeMap<(i32, i32), Vec<u8>>,
}

impl Default for TiledBitmap {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Serialize, Deserialize)]
struct SerializedTiledBitmap {
    offset: [f32; 2],
    tiles: Vec<(i32, i32, String)>,
}

impl Serialize for TiledBitmap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let tiles = self
            .tiles
            .iter()
            .map(|(&(tx, ty), data)| (tx, ty, STANDARD.encode(data)))
            .collect();
        SerializedTiledBitmap {
            offset: self.offset,
            tiles,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TiledBitmap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = SerializedTiledBitmap::deserialize(deserializer)?;
        let mut tiles = BTreeMap::new();
        for (tx, ty, b64) in raw.tiles {
            if let Ok(bytes) = STANDARD.decode(b64)
                && bytes.len() == TILE_BYTES
            {
                tiles.insert((tx, ty), bytes);
            }
        }
        Ok(Self {
            offset: raw.offset,
            tiles,
        })
    }
}

impl TiledBitmap {
    pub fn new() -> Self {
        Self {
            offset: [0.0, 0.0],
            tiles: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    pub fn bounds(&self) -> Option<[f32; 4]> {
        if self.tiles.is_empty() {
            return None;
        }
        let mut min_tx = i32::MAX;
        let mut min_ty = i32::MAX;
        let mut max_tx = i32::MIN;
        let mut max_ty = i32::MIN;
        for &(tx, ty) in self.tiles.keys() {
            min_tx = min_tx.min(tx);
            min_ty = min_ty.min(ty);
            max_tx = max_tx.max(tx);
            max_ty = max_ty.max(ty);
        }
        Some([
            self.offset[0] + (min_tx * TILE_SIZE) as f32,
            self.offset[1] + (min_ty * TILE_SIZE) as f32,
            ((max_tx - min_tx + 1) * TILE_SIZE) as f32,
            ((max_ty - min_ty + 1) * TILE_SIZE) as f32,
        ])
    }

    /// Interpolated round soft/hard brush or eraser stroke between two artboard points.
    pub fn stroke_segment(
        &mut self,
        from: [f32; 2],
        to: [f32; 2],
        radius: f32,
        hardness: f32,
        color: Rgba8,
        erase: bool,
    ) {
        let radius = radius.clamp(1.0, 128.0);
        let hardness = hardness.clamp(0.0, 1.0);
        let fx = from[0] - self.offset[0];
        let fy = from[1] - self.offset[1];
        let tx = to[0] - self.offset[0];
        let ty = to[1] - self.offset[1];
        let dist = ((tx - fx).powi(2) + (ty - fy).powi(2)).sqrt();
        let step = (radius * 0.28).max(1.0);
        let steps = ((dist / step).ceil() as usize).max(1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let cx = fx + (tx - fx) * t;
            let cy = fy + (ty - fy) * t;
            self.dab(cx, cy, radius, hardness, color, erase);
        }
        if erase {
            self.prune_empty_tiles();
        }
    }

    /// Paint an entire polyline stroke using Krita-style `BrushSettings`
    /// (elliptical/calligraphic nib, paper grain, scatter jitter, flow & endpoint taper).
    pub fn stroke_path_with_brush(
        &mut self,
        points: &[[f32; 2]],
        brush: &BrushSettings,
        color: Rgba8,
        erase: bool,
    ) {
        if points.is_empty() {
            return;
        }
        let base_r = brush.radius.clamp(1.0, 128.0);
        let spacing = (base_r * brush.spacing.clamp(0.08, 2.5)).max(0.9);
        let mut total_len = 0.0f32;
        for w in points.windows(2) {
            total_len += ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
        }
        let mut walked = 0.0f32;
        let mut dab_idx: u32 = 0;

        if points.len() == 1 {
            let cx = points[0][0] - self.offset[0];
            let cy = points[0][1] - self.offset[1];
            self.dab_advanced(cx, cy, base_r, brush, color, erase, 0);
        } else {
            for w in points.windows(2) {
                let fx = w[0][0] - self.offset[0];
                let fy = w[0][1] - self.offset[1];
                let tx = w[1][0] - self.offset[0];
                let ty = w[1][1] - self.offset[1];
                let seg_len = ((tx - fx).powi(2) + (ty - fy).powi(2)).sqrt();
                let steps = ((seg_len / spacing).ceil() as usize).max(1);
                for i in 0..=steps {
                    let frac = i as f32 / steps as f32;
                    let cx = fx + (tx - fx) * frac;
                    let cy = fy + (ty - fy) * frac;
                    let prog = if total_len > 1e-3 {
                        ((walked + seg_len * frac) / total_len).clamp(0.0, 1.0)
                    } else {
                        0.5
                    };
                    let taper_mul = if brush.taper {
                        let edge = (prog.min(1.0 - prog) / 0.16).clamp(0.28, 1.0);
                        edge
                    } else {
                        1.0
                    };
                    let mut sx = cx;
                    let mut sy = cy;
                    if brush.scatter > 0.01 {
                        let h1 = hash_u32(dab_idx.wrapping_mul(73856093) ^ 0x9E3779B9);
                        let h2 = hash_u32(dab_idx.wrapping_mul(19349663) ^ 0x85EBCA6B);
                        let jx = (h1 as f32 / u32::MAX as f32) * 2.0 - 1.0;
                        let jy = (h2 as f32 / u32::MAX as f32) * 2.0 - 1.0;
                        let spread = base_r * brush.scatter.clamp(0.0, 2.5);
                        sx += jx * spread;
                        sy += jy * spread;
                    }
                    let dab_r = if brush.scatter > 0.8 {
                        let hs = hash_u32(dab_idx.wrapping_mul(83492791) ^ 0xC2B2AE35);
                        base_r * (0.45 + 0.75 * (hs as f32 / u32::MAX as f32))
                    } else {
                        base_r * taper_mul
                    };
                    self.dab_advanced(sx, sy, dab_r.max(0.8), brush, color, erase, dab_idx);
                    dab_idx = dab_idx.wrapping_add(1);
                }
                walked += seg_len;
            }
        }
        if erase {
            self.prune_empty_tiles();
        }
    }

    fn dab_advanced(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        brush: &BrushSettings,
        color: Rgba8,
        erase: bool,
        seed: u32,
    ) {
        let min_x = (cx - radius - 1.0).floor() as i32;
        let max_x = (cx + radius + 1.0).ceil() as i32;
        let min_y = (cy - radius - 1.0).floor() as i32;
        let max_y = (cy + radius + 1.0).ceil() as i32;
        let min_tx = min_x.div_euclid(TILE_SIZE);
        let max_tx = max_x.div_euclid(TILE_SIZE);
        let min_ty = min_y.div_euclid(TILE_SIZE);
        let max_ty = max_y.div_euclid(TILE_SIZE);

        let src_a = (color.a as f32 / 255.0) * brush.opacity.clamp(0.05, 1.0);
        let hardness = brush.hardness.clamp(0.0, 1.0);
        let roundness = brush.roundness.clamp(0.15, 1.0);
        let rad_ang = brush.angle_deg.to_radians();
        let cos_a = rad_ang.cos();
        let sin_a = rad_ang.sin();
        let grain = brush.grain.clamp(0.0, 1.0);
        let inner = radius * hardness;
        let feather = (radius - inner).max(0.75);

        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                let tile = if erase {
                    let Some(t) = self.tiles.get_mut(&(tx, ty)) else {
                        continue;
                    };
                    t
                } else {
                    self.tiles
                        .entry((tx, ty))
                        .or_insert_with(|| vec![0u8; TILE_BYTES])
                };
                let tile_x0 = tx * TILE_SIZE;
                let tile_y0 = ty * TILE_SIZE;
                let lx0 = (min_x - tile_x0).max(0);
                let lx1 = (max_x - tile_x0).min(TILE_SIZE - 1);
                let ly0 = (min_y - tile_y0).max(0);
                let ly1 = (max_y - tile_y0).min(TILE_SIZE - 1);

                for ly in ly0..=ly1 {
                    let py = (tile_y0 + ly) as f32 + 0.5;
                    let dy = py - cy;
                    let gy_i = tile_y0 + ly;
                    for lx in lx0..=lx1 {
                        let px = (tile_x0 + lx) as f32 + 0.5;
                        let dx = px - cx;
                        // Rotate into nib-local space for calligraphic / chisel brush tips
                        let rx = dx * cos_a + dy * sin_a;
                        let ry = (-dx * sin_a + dy * cos_a) / roundness;
                        let d = (rx * rx + ry * ry).sqrt();
                        if d >= radius {
                            continue;
                        }
                        let mut falloff = if d <= inner {
                            1.0
                        } else {
                            let u = ((d - inner) / feather).clamp(0.0, 1.0);
                            1.0 - (u * u * (3.0 - 2.0 * u))
                        };
                        if grain > 0.01 {
                            let gx_i = tile_x0 + lx;
                            let n = paper_grain_noise(gx_i, gy_i, seed);
                            falloff *= (1.0 - grain) + grain * n;
                        }
                        let alpha = (falloff * src_a).clamp(0.0, 1.0);
                        if alpha <= 0.001 {
                            continue;
                        }
                        let idx = ((ly as usize) * (TILE_SIZE as usize) + (lx as usize)) * 4;
                        if erase {
                            let da = tile[idx + 3] as f32 / 255.0;
                            let out_a = (da * (1.0 - alpha)).clamp(0.0, 1.0);
                            tile[idx + 3] = (out_a * 255.0).round() as u8;
                            if tile[idx + 3] == 0 {
                                tile[idx] = 0;
                                tile[idx + 1] = 0;
                                tile[idx + 2] = 0;
                            }
                        } else {
                            let dr = tile[idx] as f32 / 255.0;
                            let dg = tile[idx + 1] as f32 / 255.0;
                            let db = tile[idx + 2] as f32 / 255.0;
                            let da = tile[idx + 3] as f32 / 255.0;
                            let sr = color.r as f32 / 255.0;
                            let sg = color.g as f32 / 255.0;
                            let sb = color.b as f32 / 255.0;
                            let out_a = alpha + da * (1.0 - alpha);
                            if out_a > 1e-5 {
                                let inv = 1.0 / out_a;
                                tile[idx] = (((sr * alpha + dr * da * (1.0 - alpha)) * inv)
                                    .clamp(0.0, 1.0)
                                    * 255.0)
                                    .round() as u8;
                                tile[idx + 1] = (((sg * alpha + dg * da * (1.0 - alpha)) * inv)
                                    .clamp(0.0, 1.0)
                                    * 255.0)
                                    .round() as u8;
                                tile[idx + 2] = (((sb * alpha + db * da * (1.0 - alpha)) * inv)
                                    .clamp(0.0, 1.0)
                                    * 255.0)
                                    .round() as u8;
                                tile[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
                            }
                        }
                    }
                }
            }
        }
    }

    fn dab(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        hardness: f32,
        color: Rgba8,
        erase: bool,
    ) {
        let min_x = (cx - radius - 1.0).floor() as i32;
        let max_x = (cx + radius + 1.0).ceil() as i32;
        let min_y = (cy - radius - 1.0).floor() as i32;
        let max_y = (cy + radius + 1.0).ceil() as i32;
        let min_tx = min_x.div_euclid(TILE_SIZE);
        let max_tx = max_x.div_euclid(TILE_SIZE);
        let min_ty = min_y.div_euclid(TILE_SIZE);
        let max_ty = max_y.div_euclid(TILE_SIZE);

        let src_a = color.a as f32 / 255.0;
        let inner = radius * hardness;
        let feather = (radius - inner).max(1.0);

        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                let tile = if erase {
                    let Some(t) = self.tiles.get_mut(&(tx, ty)) else {
                        continue;
                    };
                    t
                } else {
                    self.tiles
                        .entry((tx, ty))
                        .or_insert_with(|| vec![0u8; TILE_BYTES])
                };
                let tile_x0 = tx * TILE_SIZE;
                let tile_y0 = ty * TILE_SIZE;
                let lx0 = (min_x - tile_x0).max(0);
                let lx1 = (max_x - tile_x0).min(TILE_SIZE - 1);
                let ly0 = (min_y - tile_y0).max(0);
                let ly1 = (max_y - tile_y0).min(TILE_SIZE - 1);

                for ly in ly0..=ly1 {
                    let py = (tile_y0 + ly) as f32 + 0.5;
                    let dy = py - cy;
                    for lx in lx0..=lx1 {
                        let px = (tile_x0 + lx) as f32 + 0.5;
                        let dx = px - cx;
                        let d = (dx * dx + dy * dy).sqrt();
                        if d >= radius {
                            continue;
                        }
                        let falloff = if d <= inner {
                            1.0
                        } else {
                            let u = ((d - inner) / feather).clamp(0.0, 1.0);
                            // Smoothstep falloff for soft Krita-like round brush edge
                            1.0 - (u * u * (3.0 - 2.0 * u))
                        };
                        let alpha = (falloff * src_a).clamp(0.0, 1.0);
                        if alpha <= 0.001 {
                            continue;
                        }
                        let idx = ((ly as usize) * (TILE_SIZE as usize) + (lx as usize)) * 4;
                        if erase {
                            let da = tile[idx + 3] as f32 / 255.0;
                            let out_a = (da * (1.0 - alpha)).clamp(0.0, 1.0);
                            tile[idx + 3] = (out_a * 255.0).round() as u8;
                            if tile[idx + 3] == 0 {
                                tile[idx] = 0;
                                tile[idx + 1] = 0;
                                tile[idx + 2] = 0;
                            }
                        } else {
                            let dr = tile[idx] as f32 / 255.0;
                            let dg = tile[idx + 1] as f32 / 255.0;
                            let db = tile[idx + 2] as f32 / 255.0;
                            let da = tile[idx + 3] as f32 / 255.0;
                            let sr = color.r as f32 / 255.0;
                            let sg = color.g as f32 / 255.0;
                            let sb = color.b as f32 / 255.0;
                            let out_a = alpha + da * (1.0 - alpha);
                            if out_a > 1e-5 {
                                let inv = 1.0 / out_a;
                                let r = (sr * alpha + dr * da * (1.0 - alpha)) * inv;
                                let g = (sg * alpha + dg * da * (1.0 - alpha)) * inv;
                                let b = (sb * alpha + db * da * (1.0 - alpha)) * inv;
                                tile[idx] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
                                tile[idx + 1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
                                tile[idx + 2] = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
                                tile[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn prune_empty_tiles(&mut self) {
        self.tiles
            .retain(|_, data| data.chunks_exact(4).any(|px| px[3] > 0));
    }

    /// Render the sparse tiled bitmap into a single tight straight-RGBA8 buffer `(x, y, w, h, rgba)`.
    pub fn flatten_tight(&self) -> Option<(f32, f32, u32, u32, Vec<u8>)> {
        let [bx, by, bw, bh] = self.bounds()?;
        let w = bw.ceil() as u32;
        let h = bh.ceil() as u32;
        if w == 0 || h == 0 {
            return None;
        }
        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
        let min_tx = ((bx - self.offset[0]) / TILE_SIZE as f32).round() as i32;
        let min_ty = ((by - self.offset[1]) / TILE_SIZE as f32).round() as i32;
        for (&(tx, ty), tile) in &self.tiles {
            let ox = ((tx - min_tx) * TILE_SIZE) as usize;
            let oy = ((ty - min_ty) * TILE_SIZE) as usize;
            for row in 0..(TILE_SIZE as usize) {
                let dst_y = oy + row;
                if dst_y >= h as usize {
                    break;
                }
                let src_start = row * (TILE_SIZE as usize) * 4;
                let dst_start = (dst_y * (w as usize) + ox) * 4;
                let copy_px = (TILE_SIZE as usize).min((w as usize).saturating_sub(ox));
                out[dst_start..dst_start + copy_px * 4]
                    .copy_from_slice(&tile[src_start..src_start + copy_px * 4]);
            }
        }
        Some((bx, by, w, h, out))
    }

    /// Composite sparse tiles onto a `tiny-skia::Pixmap` scaled by `scale`.
    pub fn composite_onto(
        &self,
        pixmap: &mut tiny_skia::Pixmap,
        scale: f32,
        opacity: f32,
        blend: BlendMode,
    ) {
        let Some((bx, by, w, h, rgba)) = self.flatten_tight() else {
            return;
        };
        let Some(mut layer_pm) = tiny_skia::Pixmap::new(w, h) else {
            return;
        };
        let dst = layer_pm.data_mut();
        for (src_px, dst_px) in rgba.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let a = src_px[3] as u16;
            dst_px[0] = ((src_px[0] as u16 * a + 127) / 255) as u8;
            dst_px[1] = ((src_px[1] as u16 * a + 127) / 255) as u8;
            dst_px[2] = ((src_px[2] as u16 * a + 127) / 255) as u8;
            dst_px[3] = src_px[3];
        }
        let paint = tiny_skia::PixmapPaint {
            opacity: opacity.clamp(0.0, 1.0),
            blend_mode: to_skia_blend(blend),
            quality: tiny_skia::FilterQuality::Bilinear,
        };
        let transform = tiny_skia::Transform::from_scale(scale, scale)
            .pre_translate(bx, by);
        pixmap.draw_pixmap(0, 0, layer_pm.as_ref(), &paint, transform, None);
    }

    pub fn encode_png(&self) -> anyhow::Result<Option<(f32, f32, u32, u32, Vec<u8>)>> {
        let Some((bx, by, w, h, rgba)) = self.flatten_tight() else {
            return Ok(None);
        };
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header()?;
            writer.write_image_data(&rgba)?;
        }
        Ok(Some((bx, by, w, h, buf)))
    }
}

pub(crate) fn to_skia_blend(mode: BlendMode) -> tiny_skia::BlendMode {
    match mode {
        BlendMode::Normal => tiny_skia::BlendMode::SourceOver,
        BlendMode::Multiply => tiny_skia::BlendMode::Multiply,
        BlendMode::Screen => tiny_skia::BlendMode::Screen,
        BlendMode::Overlay => tiny_skia::BlendMode::Overlay,
    }
}

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

#[inline]
fn paper_grain_noise(x: i32, y: i32, seed: u32) -> f32 {
    // Two-scale paper tooth texture: crisp micro-grain + coarse canvas weave
    let h1 = hash_u32((x as u32).wrapping_mul(374761393) ^ (y as u32).wrapping_mul(668265263) ^ seed);
    let h2 = hash_u32(((x >> 1) as u32).wrapping_mul(2246822519) ^ ((y >> 1) as u32).wrapping_mul(3266489917));
    let n1 = (h1 & 0xFFFF) as f32 / 65535.0;
    let n2 = (h2 & 0xFFFF) as f32 / 65535.0;
    (n1 * 0.55 + n2 * 0.45).clamp(0.0, 1.0)
}
