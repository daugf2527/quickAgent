//! Krita-inspired sparse `64x64` tiled RGBA8 bitmap engine.
//! Blank regions allocate zero memory; brush & eraser strokes only touch affected tiles.

pub(crate) mod media;
mod pressure;

pub use pressure::{AngleProfile, PressureProfile};
use pressure::StrokePath;
use crate::brush::{BrushPresetId, BrushSettings};
use crate::model::{BlendMode, Rgba8};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const TILE_SIZE: i32 = 64;
const TILE_BYTES: usize = (TILE_SIZE as usize) * (TILE_SIZE as usize) * 4;
type StrokeCoverage = BTreeMap<(i32, i32), Vec<u8>>;

#[derive(Debug, Clone, PartialEq)]
pub struct TiledBitmap {
    pub offset: [f32; 2],
    /// Sparse map of `(tile_x, tile_y)` -> Copy-on-Write straight RGBA8 `64*64*4` bytes.
    /// Sharing immutable tile buffers via `Arc` avoids duplicating megabytes of untouched
    /// pixels across undo snapshots and AI reloads.
    pub tiles: BTreeMap<(i32, i32), Arc<Vec<u8>>>,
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
            .map(|(&(tx, ty), data)| (tx, ty, STANDARD.encode(data.as_slice())))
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
                tiles.insert((tx, ty), Arc::new(bytes));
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

    /// Approximate raw pixel buffer size in bytes (excluding sharing across clones).
    pub fn estimated_bytes(&self) -> usize {
        self.tiles.len() * TILE_BYTES
    }

    /// Borrow an existing tile mutably using Copy-on-Write (`Arc::make_mut`).
    pub fn tile_mut(&mut self, tx: i32, ty: i32) -> Option<&mut Vec<u8>> {
        self.tiles.get_mut(&(tx, ty)).map(Arc::make_mut)
    }

    /// Get or allocate a tile mutably using Copy-on-Write (`Arc::make_mut`).
    pub fn tile_or_insert_mut(&mut self, tx: i32, ty: i32) -> &mut Vec<u8> {
        Arc::make_mut(
            self.tiles
                .entry((tx, ty))
                .or_insert_with(|| Arc::new(vec![0u8; TILE_BYTES])),
        )
    }

    /// Insert a freshly constructed tile buffer.
    pub fn insert_tile(&mut self, tx: i32, ty: i32, data: Vec<u8>) {
        self.tiles.insert((tx, ty), Arc::new(data));
    }

    /// Deduplicate unchanged tile buffers against `other` (e.g. after deserializing a
    /// freshly reloaded `.qdesign` from disk) so undo snapshots share unchanged `Arc`s.
    pub fn share_identical_tiles_from(&mut self, other: &Self) {
        if self.tiles.is_empty() || other.tiles.is_empty() {
            return;
        }
        for (key, tile) in &mut self.tiles {
            if let Some(prev) = other.tiles.get(key)
                && !Arc::ptr_eq(tile, prev)
                && tile.as_slice() == prev.as_slice()
            {
                *tile = Arc::clone(prev);
            }
        }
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

    /// O(1) sparse pixel alpha lookup in artboard document coordinates.
    pub fn alpha_at(&self, doc_x: f32, doc_y: f32) -> u8 {
        if self.tiles.is_empty() {
            return 0;
        }
        let gx = (doc_x - self.offset[0]).floor() as i32;
        let gy = (doc_y - self.offset[1]).floor() as i32;
        let tx = gx.div_euclid(TILE_SIZE);
        let ty = gy.div_euclid(TILE_SIZE);
        let Some(tile) = self.tiles.get(&(tx, ty)) else {
            return 0;
        };
        let lx = gx.rem_euclid(TILE_SIZE) as usize;
        let ly = gy.rem_euclid(TILE_SIZE) as usize;
        tile[(ly * (TILE_SIZE as usize) + lx) * 4 + 3]
    }

    /// Pixel-accurate hit test for the Select tool: returns true if any pixel within
    /// `radius` px around `(doc_x, doc_y)` has alpha >= `min_alpha`.
    /// Transparent pixels fall straight through to layers below (Photoshop/Procreate behavior).
    pub fn has_opaque_near(&self, doc_x: f32, doc_y: f32, radius: i32, min_alpha: u8) -> bool {
        let Some([bx, by, bw, bh]) = self.bounds() else {
            return false;
        };
        let r_f = radius.max(0) as f32;
        if doc_x < bx - r_f || doc_x > bx + bw + r_f || doc_y < by - r_f || doc_y > by + bh + r_f {
            return false;
        }
        let cx = (doc_x - self.offset[0]).floor() as i32;
        let cy = (doc_y - self.offset[1]).floor() as i32;
        for dy in -radius..=radius {
            let gy = cy + dy;
            let ty = gy.div_euclid(TILE_SIZE);
            let ly = gy.rem_euclid(TILE_SIZE) as usize;
            for dx in -radius..=radius {
                let gx = cx + dx;
                let tx = gx.div_euclid(TILE_SIZE);
                if let Some(tile) = self.tiles.get(&(tx, ty)) {
                    let lx = gx.rem_euclid(TILE_SIZE) as usize;
                    if tile[(ly * (TILE_SIZE as usize) + lx) * 4 + 3] >= min_alpha {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Marquee hit test: returns true if any painted pixel (alpha >= `min_alpha`) lies
    /// inside document rectangle `[rx, ry, rw, rh]`.
    pub fn intersects_opaque_rect(
        &self,
        rx: f32,
        ry: f32,
        rw: f32,
        rh: f32,
        min_alpha: u8,
    ) -> bool {
        let Some([bx, by, bw, bh]) = self.bounds() else {
            return false;
        };
        let rx1 = rx + rw;
        let ry1 = ry + rh;
        if bx > rx1 || bx + bw < rx || by > ry1 || by + bh < ry {
            return false;
        }
        let x0 = (rx.max(bx) - self.offset[0]).floor() as i32;
        let y0 = (ry.max(by) - self.offset[1]).floor() as i32;
        let x1 = (rx1.min(bx + bw) - self.offset[0]).ceil() as i32;
        let y1 = (ry1.min(by + bh) - self.offset[1]).ceil() as i32;
        if x1 < x0 || y1 < y0 {
            return false;
        }
        let tx0 = x0.div_euclid(TILE_SIZE);
        let tx1 = x1.div_euclid(TILE_SIZE);
        let ty0 = y0.div_euclid(TILE_SIZE);
        let ty1 = y1.div_euclid(TILE_SIZE);
        for ty in ty0..=ty1 {
            let tile_y0 = ty * TILE_SIZE;
            let ly_start = (y0 - tile_y0).clamp(0, TILE_SIZE - 1) as usize;
            let ly_end = (y1 - tile_y0).clamp(0, TILE_SIZE - 1) as usize;
            for tx in tx0..=tx1 {
                let Some(tile) = self.tiles.get(&(tx, ty)) else {
                    continue;
                };
                let tile_x0 = tx * TILE_SIZE;
                let lx_start = (x0 - tile_x0).clamp(0, TILE_SIZE - 1) as usize;
                let lx_end = (x1 - tile_x0).clamp(0, TILE_SIZE - 1) as usize;
                let mut ly = ly_start;
                while ly <= ly_end {
                    let row = ly * (TILE_SIZE as usize);
                    let mut lx = lx_start;
                    while lx <= lx_end {
                        if tile[(row + lx) * 4 + 3] >= min_alpha {
                            return true;
                        }
                        lx += 2;
                    }
                    ly += 2;
                }
            }
        }
        false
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

    /// Paint an entire polyline stroke using an imported Krita / Photoshop brush
    /// (real multi-frame alpha stamp tips + world-space tiled paper grain texture + smudge/eraser support).
    pub fn stroke_path_with_imported(
        &mut self,
        points: &[[f32; 2]],
        imported: &crate::brush_pack::ImportedBrush,
        override_settings: &BrushSettings,
        color: Rgba8,
        force_erase: bool,
    ) {
        self.stroke_path_with_imported_opts(points, imported, override_settings, color, force_erase, false);
    }

    /// Paint an imported brush stroke with optional `alpha_lock` (locks transparent pixels).
    pub fn stroke_path_with_imported_opts(
        &mut self,
        points: &[[f32; 2]],
        imported: &crate::brush_pack::ImportedBrush,
        override_settings: &BrushSettings,
        color: Rgba8,
        force_erase: bool,
        alpha_lock: bool,
    ) {
        self.stroke_path_with_dynamics(
            points, override_settings, Some(imported), color, force_erase, alpha_lock, None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn dab_tip_stamp(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        opacity_mul: f32,
        brush: &BrushSettings,
        tip: &crate::brush_pack::BrushTipMask,
        paper: Option<&crate::brush_pack::BrushTipMask>,
        color: Rgba8,
        erase: bool,
        alpha_lock: bool,
        stroke_angle_rad: f32,
    ) {
        let min_x = (cx - radius - 1.0).floor() as i32;
        let max_x = (cx + radius + 1.0).ceil() as i32;
        let min_y = (cy - radius - 1.0).floor() as i32;
        let max_y = (cy + radius + 1.0).ceil() as i32;
        let min_tx = min_x.div_euclid(TILE_SIZE);
        let max_tx = max_x.div_euclid(TILE_SIZE);
        let min_ty = min_y.div_euclid(TILE_SIZE);
        let max_ty = max_y.div_euclid(TILE_SIZE);

        let src_a = (color.a as f32 / 255.0) * brush.opacity.clamp(0.05, 1.0) * opacity_mul.clamp(0.0, 1.0);
        if src_a <= 0.001 {
            return;
        }
        let angle = brush.angle_deg.to_radians() + stroke_angle_rad * 0.25;
        let cos_a = angle.cos();
        let sin_a = angle.sin();
        let inv_2r = 1.0 / (radius * 2.0).max(1.0);
        let grain = brush.grain.clamp(0.0, 1.0);

        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                let tile = if erase || alpha_lock {
                    let Some(t) = self.tile_mut(tx, ty) else {
                        continue;
                    };
                    t
                } else {
                    self.tile_or_insert_mut(tx, ty)
                };
                let tile_x0 = tx * TILE_SIZE;
                let tile_y0 = ty * TILE_SIZE;
                let lx0 = (min_x - tile_x0).max(0);
                let lx1 = (max_x - tile_x0).min(TILE_SIZE - 1);
                let ly0 = (min_y - tile_y0).max(0);
                let ly1 = (max_y - tile_y0).min(TILE_SIZE - 1);

                for ly in ly0..=ly1 {
                    let gy_i = tile_y0 + ly;
                    let dy = gy_i as f32 + 0.5 - cy;
                    for lx in lx0..=lx1 {
                        let gx_i = tile_x0 + lx;
                        let dx = gx_i as f32 + 0.5 - cx;
                        let rx = dx * cos_a + dy * sin_a;
                        let ry = -dx * sin_a + dy * cos_a;
                        let u = rx * inv_2r + 0.5;
                        let v = ry * inv_2r + 0.5;
                        let mut mask = tip.sample_uv(u, v);
                        if mask <= 0.004 {
                            continue;
                        }
                        if let Some(pat) = paper
                            && grain > 0.01
                        {
                            let pv = pat.sample_tiled(gx_i, gy_i);
                            mask *= (1.0 - grain) + grain * pv;
                        } else if grain > 0.01 {
                            let pv = organic_canvas_tooth(gx_i, gy_i, 0x4341_4E56);
                            mask *= (1.0 - grain * 0.62) + grain * 0.62 * pv;
                        }
                        let dry_edge = brush.dry_edge.clamp(0.0, 1.0);
                        if !erase && dry_edge > 0.01 {
                            let tooth = paper
                                .map(|p| p.sample_tiled(gx_i, gy_i))
                                .unwrap_or_else(|| organic_canvas_tooth(gx_i, gy_i, 0x4452_5945));
                            mask = apply_dry_edge_breakup(mask, tooth, dry_edge);
                        }
                        let alpha = (mask * src_a).clamp(0.0, 1.0);
                        if alpha <= 0.002 {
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
                        } else if alpha_lock {
                            if tile[idx + 3] == 0 {
                                continue;
                            }
                            let dr = tile[idx] as f32 / 255.0;
                            let dg = tile[idx + 1] as f32 / 255.0;
                            let db = tile[idx + 2] as f32 / 255.0;
                            let sr = color.r as f32 / 255.0;
                            let sg = color.g as f32 / 255.0;
                            let sb = color.b as f32 / 255.0;
                            tile[idx] = ((sr * alpha + dr * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
                            tile[idx + 1] = ((sg * alpha + dg * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
                            tile[idx + 2] = ((sb * alpha + db * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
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

    /// Paint an entire polyline stroke using Krita-style `BrushSettings`
    /// (elliptical/calligraphic nib, paper grain, scatter jitter, flow & endpoint taper).
    pub fn stroke_path_with_brush(
        &mut self,
        points: &[[f32; 2]],
        brush: &BrushSettings,
        color: Rgba8,
        erase: bool,
    ) {
        self.stroke_path_with_brush_opts(points, brush, color, erase, false);
    }

    /// Paint a procedural brush stroke with optional `alpha_lock` (locks transparent pixels).
    pub fn stroke_path_with_brush_opts(
        &mut self,
        points: &[[f32; 2]],
        brush: &BrushSettings,
        color: Rgba8,
        erase: bool,
        alpha_lock: bool,
    ) {
        self.stroke_path_with_dynamics(points, brush, None, color, erase, alpha_lock, None);
    }

    /// Apply pressure to both tip size and pigment flow, without restarting the brush
    /// (wet pickup, tip sequence, scatter seeds and wash coverage span the whole path).
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_path_with_dynamics(
        &mut self,
        points: &[[f32; 2]],
        brush: &BrushSettings,
        imported: Option<&crate::brush_pack::ImportedBrush>,
        color: Rgba8,
        erase: bool,
        alpha_lock: bool,
        pressure: Option<&PressureProfile>,
    ) {
        self.stroke_path_with_profiles(points, brush, imported, color, erase, alpha_lock, pressure, None);
    }

    /// An explicit angle curve overrides the automatic return swing. Rotation happens
    /// inside one dab stream so pigment pickup, taper and random seeds stay continuous.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_path_with_profiles(
        &mut self,
        points: &[[f32; 2]],
        brush: &BrushSettings,
        imported: Option<&crate::brush_pack::ImportedBrush>,
        color: Rgba8,
        erase: bool,
        alpha_lock: bool,
        pressure: Option<&PressureProfile>,
        angles: Option<&AngleProfile>,
    ) {
        if points.is_empty() {
            return;
        }
        let can_turn = imported.is_none() && brush.preset.supports_nib_turn();
        let angles = angles.filter(|_| can_turn);
        let turning = can_turn && (angles.is_some() || brush.turn_deg != 0.0);
        let path = StrokePath { points, pressure };
        let flow_profile = (brush.preset == BrushPresetId::FlowLine && imported.is_none())
            .then_some(brush.flow);
        let mut coverage = flow_profile.map(|_| StrokeCoverage::new());
        let erase = erase || imported.is_some_and(|b| b.is_eraser);
        let tip = imported.filter(|b| !b.tips.is_empty());
        if !erase && imported.is_some_and(|b| b.is_smudge) {
            self.stroke_path_smudge(path, brush, alpha_lock);
            return;
        }
        if !erase && tip.is_none() {
            if let Some(wash) = imported.filter(|b| b.is_watercolor) {
                self.stroke_path_watercolor(path, brush, color, wash.paper_texture.as_ref(), alpha_lock, 0.0, false);
                return;
            }
            if brush.preset == BrushPresetId::SmudgeBlender {
                self.stroke_path_smudge(path, brush, alpha_lock);
                return;
            }
            if brush.preset == BrushPresetId::Watercolor {
                let wet = brush.wet_mix.clamp(0.0, 1.0);
                self.stroke_path_watercolor(path, brush, color, None, alpha_lock, wet, false);
                return;
            }
            if brush.preset == BrushPresetId::CleanWater {
                let wet = brush.wet_mix.clamp(0.25, 1.0);
                self.stroke_path_watercolor(path, brush, color, None, alpha_lock, wet, true);
                return;
            }
            if brush.preset.is_hatch() {
                self.stroke_path_pencil_hatch(path, brush, color, alpha_lock, brush.preset == BrushPresetId::CrossHatch);
                return;
            }
        }
        let base_r = brush.radius.clamp(1.0, 128.0);
        let min_step = if tip.is_some() { 1.0 } else { 0.9 };
        let spacing = (base_r * brush.spacing.clamp(0.08, 2.5)).max(min_step);
        let mut dab_idx: u32 = 0;
        let wet_mix = if erase { 0.0 } else { brush.wet_mix.clamp(0.0, 1.0) };
        let base_rgb = [color.r as f32 / 255.0, color.g as f32 / 255.0, color.b as f32 / 255.0];
        let mut bristle_rgb = base_rgb;
        let single = points.len() == 1;
        // A turned chisel can present its narrow axis to the path. Avoid gaps, and
        // sample by distance even without pressure so input point density is irrelevant.
        let spacing = if turning || flow_profile.is_some() {
            spacing.min((base_r * brush.roundness.clamp(0.15, 1.0) * 0.7).max(min_step))
        } else {
            spacing
        };
        let mut rotated = *brush;
        path.sample_nib(self.offset, spacing, turning, angles, flow_profile, |dab| {
            if dab.pressure == 0.0 {
                return;
            }
            let (tr, ta) = if single { (1.0, 1.0) } else {
                stroke_taper_factors(dab.progress, brush, tip.is_some())
            };
            let (width, density) = match flow_profile {
                Some(profile) if !single && dab.segment_length > 0.0 => {
                    let width = profile.width_at(dab.progress);
                    if width <= 0.0 {
                        return;
                    }
                    (width, profile.ink_at_width(width))
                }
                _ => (1.0, 1.0),
            };
            let [mut sx, mut sy] = dab.center;
            if !single && brush.scatter > 0.01 {
                let h1 = hash_u32(dab_idx.wrapping_mul(73856093) ^ 0x9E3779B9);
                let h2 = hash_u32(dab_idx.wrapping_mul(19349663) ^ 0x85EBCA6B);
                let max_scatter = if tip.is_some() { 2.0 } else { 2.5 };
                let spread = base_r * brush.scatter.clamp(0.0, max_scatter);
                sx += ((h1 as f32 / u32::MAX as f32) * 2.0 - 1.0) * spread;
                sy += ((h2 as f32 / u32::MAX as f32) * 2.0 - 1.0) * spread;
            }
            let size = if !single && tip.is_none() && brush.scatter > 0.8 {
                let hs = hash_u32(dab_idx.wrapping_mul(83492791) ^ 0xC2B2AE35);
                0.45 + 0.75 * (hs as f32 / u32::MAX as f32)
            } else { tr };
            let radius = if flow_profile.is_some() {
                base_r * size * dab.pressure * width
            } else {
                (base_r * size * dab.pressure).max(if tip.is_some() { 1.0 } else { 0.8 })
            };
            let flow = ta * dab.pressure * density;
            let pigment = self.resolve_wet_jitter_color(
                sx, sy, radius, dab.progress, color, base_rgb, &mut bristle_rgb, wet_mix, brush, dab_idx, erase,
            );
            if let Some(pack) = tip {
                let mask = &pack.tips[dab_idx as usize % pack.tips.len()];
                let jitter = ((hash_u32(dab_idx.wrapping_mul(2654435761)) & 0xFF) as f32 / 255.0 - 0.5) * 0.35;
                let angle = if single { 0.0 } else { dab.angle + jitter };
                self.dab_tip_stamp(sx, sy, radius, flow, brush, mask, pack.paper_texture.as_ref(),
                    pigment, erase, alpha_lock, angle);
            } else {
                let brush = if turning {
                    rotated.angle_deg = angles.map_or_else(
                        || brush.nib_angle_at(dab.progress),
                        |curve| curve.at(dab.progress as f64),
                    );
                    &rotated
                } else {
                    brush
                };
                let angle = (dab.segment_length > 0.5).then_some(dab.angle);
                self.dab_advanced(sx, sy, radius, flow, brush, pigment, erase, alpha_lock, dab_idx, angle, coverage.as_mut());
            }
            dab_idx = dab_idx.wrapping_add(1);
        });
        if erase {
            self.prune_empty_tiles();
        }
    }

    /// Authentic physical watercolor wash & 0-pigment clean-water engine:
    /// 1) Smooth Catmull-Rom + pressure-eased brush footprint (eliminates polygonal taper kinks)
    /// 2) Dual-zone belly water (`water_load`) vs tip pigment depletion (`pigment_depletion`)
    /// 3) Dry-brush bristle split & cold-press paper-peak flying-white (`飞白`)
    /// 4) Translucent multiply-glazing + wet capillary diffusion + cauliflower backrun blooms
    /// 5) 0-pigment Clean Water brush (`clean_water = true`) for softening seams & lifting highlights
    #[allow(clippy::too_many_arguments)]
    fn stroke_path_watercolor(
        &mut self,
        path: StrokePath<'_>,
        brush: &BrushSettings,
        color: Rgba8,
        paper: Option<&crate::brush_pack::BrushTipMask>,
        alpha_lock: bool,
        wet: f32,
        clean_water: bool,
    ) {
        let base_r = brush.radius.clamp(2.0, 128.0);
        let spacing = (base_r * brush.spacing.clamp(0.10, 1.5)).max(1.0);
        let texture = brush.watercolor.normalized();
        let grain = brush.grain.clamp(0.15, 0.95) * (2.0 * texture.sediment);
        let water_load = if brush.water_load > 0.001 {
            brush.water_load.clamp(0.0, 1.0)
        } else if clean_water {
            0.92
        } else {
            (0.45 + 0.45 * wet).clamp(0.35, 0.95)
        };
        let depletion = if clean_water {
            0.0
        } else {
            brush.pigment_depletion.clamp(0.0, 1.0)
        };
        let src_a = (color.a as f32 / 255.0) * (brush.opacity.clamp(0.08, 0.80) * 0.66);

        // Smooth sparse multi-point watercolor paths with Catmull-Rom subdivision so curved
        // strokes and tapered tails never show ruler-straight polygonal corners.
        // 1-point dots and 2-point lines stay verbatim to preserve exact bounding envelopes.
        let smooth_pts: Vec<[f32; 2]>;
        let sampled_path = if path.points.len() >= 3 {
            let mut out = Vec::with_capacity(path.points.len() * 4);
            let n = path.points.len();
            for i in 0..n - 1 {
                let p0 = path.points[i.saturating_sub(1)];
                let p1 = path.points[i];
                let p2 = path.points[i + 1];
                let p3 = path.points[(i + 2).min(n - 1)];
                let seg_len = (p2[0] - p1[0]).hypot(p2[1] - p1[1]);
                let subdivs = ((seg_len / (base_r * 0.35).max(4.0)).ceil() as usize).clamp(1, 10);
                for s in 0..subdivs {
                    let t = s as f32 / subdivs as f32;
                    let t2 = t * t;
                    let t3 = t2 * t;
                    let x = 0.5
                        * ((2.0 * p1[0])
                            + (-p0[0] + p2[0]) * t
                            + (2.0 * p0[0] - 5.0 * p1[0] + 4.0 * p2[0] - p3[0]) * t2
                            + (-p0[0] + 3.0 * p1[0] - 3.0 * p2[0] + p3[0]) * t3);
                    let y = 0.5
                        * ((2.0 * p1[1])
                            + (-p0[1] + p2[1]) * t
                            + (2.0 * p0[1] - 5.0 * p1[1] + 4.0 * p2[1] - p3[1]) * t2
                            + (-p0[1] + 3.0 * p1[1] - 3.0 * p2[1] + p3[1]) * t3);
                    out.push([x, y]);
                }
            }
            out.push(*path.points.last().unwrap());
            smooth_pts = out;
            StrokePath {
                points: &smooth_pts,
                pressure: path.pressure,
            }
        } else {
            path
        };

        // Sample dabs: (center, radius, flow, progress, angle)
        let mut stroke_pts: Vec<([f32; 2], f32, f32, f32, f32)> = Vec::new();
        sampled_path.sample(self.offset, spacing, true, |dab| {
            if dab.pressure > 0.0 {
                let (tr, ta) = if sampled_path.pressure.is_some() && sampled_path.points.len() > 1 {
                    stroke_taper_factors(dab.progress, brush, false)
                } else if brush.taper && sampled_path.points.len() > 1 {
                    stroke_taper_factors(dab.progress, brush, false)
                } else {
                    (1.0, 1.0)
                };
                // Smooth perceptual radius & flow response to pressure: a sable watercolor tip
                // narrows to a fine delicate point while keeping translucent pigment readability
                // (avoiding both hard polygonal wedges and prematurely vanished tips).
                let (p_smooth, p_flow) = if sampled_path.pressure.is_some() {
                    let p = dab.pressure.clamp(0.0, 1.0);
                    (
                        (0.55 * p + 0.45 * p.powf(0.72)).clamp(0.04, 1.0),
                        (0.35 * p + 0.65 * p.powf(0.55)).clamp(0.06, 1.0),
                    )
                } else {
                    (1.0, 1.0)
                };
                let r = (base_r * tr * p_smooth).max(1.2);
                let flow = (ta * p_flow).clamp(0.06, 1.0);
                stroke_pts.push((dab.center, r, flow, dab.progress, dab.angle));
            }
        });
        if stroke_pts.is_empty() {
            return;
        }

        // Smooth radius & flow along arc length (2 passes of cosine kernel) so piecewise-linear
        // pressure knots turn into silky curved watercolor brush silhouettes.
        if stroke_pts.len() >= 5 && sampled_path.pressure.is_some() {
            let len = stroke_pts.len();
            let mut r_buf = vec![0.0f32; len];
            let mut f_buf = vec![0.0f32; len];
            for _ in 0..2 {
                for i in 0..len {
                    if i == 0 || i + 1 == len {
                        r_buf[i] = stroke_pts[i].1;
                        f_buf[i] = stroke_pts[i].2;
                        continue;
                    }
                    let mut rw = 0.0;
                    let mut fw = 0.0;
                    let mut wsum = 0.0;
                    for d in -2isize..=2 {
                        let j = (i as isize + d).clamp(0, (len - 1) as isize) as usize;
                        let w = match d.abs() {
                            0 => 0.38,
                            1 => 0.24,
                            _ => 0.07,
                        };
                        rw += stroke_pts[j].1 * w;
                        fw += stroke_pts[j].2 * w;
                        wsum += w;
                    }
                    r_buf[i] = rw / wsum;
                    f_buf[i] = fw / wsum;
                }
                for i in 0..len {
                    stroke_pts[i].1 = r_buf[i];
                    stroke_pts[i].2 = f_buf[i];
                }
            }
        }

        // Accumulate a per-stroke wash coverage field over touched bounding box so wet-edge
        // pooling forms cleanly around the WHOLE stroke perimeter.
        let mut min_x = i32::MAX;
        let mut max_x = i32::MIN;
        let mut min_y = i32::MAX;
        let mut max_y = i32::MIN;
        for &([cx, cy], r, _, _, _) in &stroke_pts {
            min_x = min_x.min((cx - r - 2.0).floor() as i32);
            max_x = max_x.max((cx + r + 2.0).ceil() as i32);
            min_y = min_y.min((cy - r - 2.0).floor() as i32);
            max_y = max_y.max((cy + r + 2.0).ceil() as i32);
        }
        // Do not let the optional fringe push a large wash over the allocation
        // limit and switch the whole stroke to the simple-dab fallback.
        const MAX_WASH_PIXELS: usize = 2_097_152;
        let mut spread = if clean_water || alpha_lock {
            0.0
        } else {
            let amount = texture.capillary * 2.0;
            let load = (brush.water_load + (amount - 1.0).max(0.0) * 0.18).min(1.0);
            let spread = media::capillary_spread(base_r, wet, load) * amount;
            spread.min(6.0 / base_r).min(0.24)
        };
        let mut bw = (max_x - min_x + 1).max(0) as usize;
        let mut bh = (max_y - min_y + 1).max(0) as usize;
        if spread > 0.0 {
            let pad = (base_r * spread).ceil() as usize;
            let expanded = (bw + 2 * pad, bh + 2 * pad);
            if expanded.0.saturating_mul(expanded.1) <= MAX_WASH_PIXELS {
                min_x -= pad as i32;
                max_x += pad as i32;
                min_y -= pad as i32;
                max_y += pad as i32;
                (bw, bh) = expanded;
            } else {
                spread = 0.0;
            }
        }
        if bw == 0 || bh == 0 || bw.saturating_mul(bh) > MAX_WASH_PIXELS {
            if !clean_water {
                for (idx, &([cx, cy], r, flow, _, _)) in stroke_pts.iter().enumerate() {
                    self.dab_advanced(cx, cy, r, flow, brush, color, false, alpha_lock, idx as u32, None, None);
                }
            }
            return;
        }
        // `field`: (coverage, flow) passed into `diffuse_wash`; `meta`: (progress, bristle_factor)
        let mut field = vec![(0.0f32, 0.0f32); bw * bh];
        let mut meta = vec![(0.0f32, 1.0f32); bw * bh];
        let dry_bristle = (brush.dry_edge.clamp(0.0, 1.0)
            + (0.45 - water_load).max(0.0) * 1.15)
            .clamp(0.0, 1.0);

        for (idx, &([cx, cy], r, flow, progress, angle)) in stroke_pts.iter().enumerate() {
            let mut sx = cx;
            let mut sy = cy;
            if brush.scatter > 0.05 {
                let h1 = hash_u32((idx as u32).wrapping_mul(73856093) ^ 0x9E3779B9);
                let h2 = hash_u32((idx as u32).wrapping_mul(19349663) ^ 0x85EBCA6B);
                let jx = (h1 as f32 / u32::MAX as f32) * 2.0 - 1.0;
                let jy = (h2 as f32 / u32::MAX as f32) * 2.0 - 1.0;
                sx += jx * r * brush.scatter.clamp(0.0, 1.5);
                sy += jy * r * brush.scatter.clamp(0.0, 1.5);
            }
            let (sa, ca) = angle.sin_cos();
            let r = r * (1.0 + spread);
            let x0 = ((sx - r).floor() as i32).max(min_x);
            let x1 = ((sx + r).ceil() as i32).min(max_x);
            let y0 = ((sy - r).floor() as i32).max(min_y);
            let y1 = ((sy + r).ceil() as i32).min(max_y);
            for gy in y0..=y1 {
                let dy = gy as f32 + 0.5 - sy;
                let row = (gy - min_y) as usize * bw;
                for gx in x0..=x1 {
                    let dx = gx as f32 + 0.5 - sx;
                    let d = (dx * dx + dy * dy).sqrt() / r;
                    if d < 1.0 {
                        let cov = (1.0 - d * d).clamp(0.0, 1.0);
                        let k = row + (gx - min_x) as usize;
                        // Decouple geometric coverage from low-pressure flow so tapered tips stay
                        // smooth rather than hard-clipped polygons.
                        if cov > field[k].0 {
                            let bristle = if dry_bristle > 0.04 && !clean_water {
                                // Irregular multi-harmonic bristle tufts anchored to paper grain
                                // (avoids uniform parallel stripes while preserving dry-brush split hairs).
                                let v_perp = (-dx * sa + dy * ca) / r.max(2.0);
                                let grain_warp =
                                    media::cold_press_paper_height(gx as f32, gy as f32, 0x4252_5354);
                                let h1 = (v_perp * 7.8 + grain_warp * 4.2 + progress * 1.7).sin();
                                let h2 = (v_perp * 19.3 - grain_warp * 6.5 - progress * 2.9).cos();
                                let h3 = (v_perp * 31.7 + progress * 5.3).sin();
                                let strand = (0.50 + 0.26 * h1 + 0.16 * h2 + 0.08 * h3).clamp(0.0, 1.0);
                                let edge_emphasis = 0.55 + 0.45 * (1.0 - cov);
                                (1.0 - dry_bristle * edge_emphasis * 0.48 * (1.0 - strand)).clamp(0.28, 1.0)
                            } else {
                                1.0
                            };
                            field[k] = (cov, flow.max(field[k].1 * 0.85));
                            meta[k] = (progress, bristle);
                        } else if flow > field[k].1 && cov > field[k].0 * 0.72 {
                            field[k].1 = flow;
                        }
                    }
                }
            }
        }

        // Clean Water Brush: 0 pigment added — only re-wets, diffuses seams, lifts belly highlights,
        // and pushes existing pigment into subtle water-marks at the wetted perimeter!
        if clean_water {
            for gy in min_y..=max_y {
                let row = (gy - min_y) as usize * bw;
                for gx in min_x..=max_x {
                    let cell = &mut field[row + (gx - min_x) as usize];
                    if cell.0 <= 0.015 { continue; }
                    cell.0 = media::wet_front(gx, gy, cell.0, wet, 0.0);
                }
            }
            let lift = (brush.opacity.clamp(0.15, 1.0) * water_load).clamp(0.15, 1.0);
            self.diffuse_wash([min_x, min_y], bw, &field, base_r, wet, water_load, grain, texture, alpha_lock, lift);
            return;
        }

        let wet_overlap = (spread / 0.13).min(1.0) * 0.92;
        let sr = color.r as f32 / 255.0;
        let sg = color.g as f32 / 255.0;
        let sb = color.b as f32 / 255.0;

        for gy in min_y..=max_y {
            let row = (gy - min_y) as usize * bw;
            let ty = gy.div_euclid(TILE_SIZE);
            let ly = gy.rem_euclid(TILE_SIZE) as usize;
            for gx in min_x..=max_x {
                let k = row + (gx - min_x) as usize;
                let cell = &mut field[k];
                let (mut cov, flow) = *cell;
                if cov <= 0.015 { continue; }
                cov = media::wet_front(gx, gy, cov, wet, spread);
                cell.0 = cov;
                if cov <= 0.015 { continue; }

                let (progress, bristle_fac) = meta[k];
                // Per-stroke tip pigment depletion (rich start -> luminous airy tail)
                let pigment_remain = (1.0 - depletion * 0.58 * progress.powf(0.85)).clamp(0.28, 1.0);
                // Belly carries slightly more water than tip; subtle internal value shift
                let pool = media::water_pool_field(gx, gy, 0x5741_5452);
                let pool_mul = 0.78 + 0.40 * pool;

                // Fade the new fringe before glazing. Scale the subsequent wet pickup
                // too, so a faint tendril cannot drag a full-strength underlying wash.
                let feather = ((cov - 0.015) / (0.055 + 1.70 * spread)).clamp(0.0, 1.0);
                let edge_feather = feather * feather * (3.0 - 2.0 * feather);
                if spread > 0.0 {
                    cell.1 *= edge_feather;
                }

                let paper_h = if let Some(pat) = paper {
                    pat.sample_tiled(gx, gy)
                } else {
                    media::cold_press_paper_height(gx as f32, gy as f32, 0x5741_5452)
                };

                let paper_h = texture.relief(paper_h);
                // Dry-brush flying-white (`飞白`) on high paper peaks when water_load is low,
                // dry_edge > 0, or near a depleted tail.
                let tail_dry = (depletion * progress * progress * 0.65).clamp(0.0, 0.55);
                let local_dry = (dry_bristle + tail_dry).clamp(0.0, 1.0);
                let dry_keep = if local_dry > 0.06 {
                    let thresh = 0.92 - local_dry * 0.48;
                    let peak_break = ((paper_h - thresh) / 0.16).clamp(0.0, 1.0);
                    let edge_boost = 0.45 + 0.55 * (1.0 - cov);
                    (1.0 - peak_break * local_dry * edge_boost * 0.92).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if dry_keep <= 0.02 {
                    cell.0 = 0.0;
                    continue;
                }

                // Intermittent dry-glaze rim (breaks uniform closed outline even when wet == 0)
                let fringe = if wet <= 0.01 {
                    let rim_var = media::water_pool_field(gx + 37, gy - 29, 0x7A4B_221D);
                    let pocket = ((rim_var - 0.30) / 0.70).clamp(0.0, 1.0);
                    if cov < 0.28 {
                        let peak = 1.0 - ((cov - 0.12).abs() / 0.14).clamp(0.0, 1.0);
                        0.86 + peak * peak * (0.08 + 0.56 * pocket * pocket) * (2.0 * texture.wet_edge)
                    } else {
                        0.82 + (1.0 - cov) * 0.14
                    }
                } else {
                    0.82 + (1.0 - cov) * 0.16
                };

                // Granulation: pigment settles into cold-press paper valleys
                let grain_mul = (1.0 - grain * 0.38) + grain * 0.38 * (1.0 - paper_h * 0.85);
                let alpha = (src_a * flow * pigment_remain * bristle_fac * dry_keep * edge_feather * fringe * pool_mul * grain_mul).clamp(0.0, 0.90);
                if alpha <= 0.003 {
                    cell.0 = 0.0;
                    continue;
                }
                let rim_dark = if wet <= 0.01 && fringe > 1.06 { 0.88 } else { 1.0 };
                let pr = (sr * rim_dark).clamp(0.0, 1.0);
                let pg = (sg * rim_dark).clamp(0.0, 1.0);
                let pb = (sb * rim_dark).clamp(0.0, 1.0);

                let tx = gx.div_euclid(TILE_SIZE);
                let lx = gx.rem_euclid(TILE_SIZE) as usize;
                let tile = if alpha_lock {
                    let Some(tile) = self.tile_mut(tx, ty) else { continue };
                    tile
                } else {
                    self.tile_or_insert_mut(tx, ty)
                };
                let idx = (ly * TILE_SIZE as usize + lx) * 4;
                if alpha_lock && tile[idx + 3] == 0 { continue; }
                let dr = tile[idx] as f32 / 255.0;
                let dg = tile[idx + 1] as f32 / 255.0;
                let db = tile[idx + 2] as f32 / 255.0;
                let da = tile[idx + 3] as f32 / 255.0;

                // A water-rich overlap builds density more gradually than dry glazing.
                // Preserve the first wash and let fresh pigment reach the opaque core.
                let alpha = alpha * (1.0 - wet_overlap * da * (1.0 - cov));
                // Translucent watercolor multiply-glazing where washes overlap
                let glaze_strength = if wet > 0.01 { 0.34 } else { 0.56 };
                let glaze_r = if da > 0.02 { pr * (1.0 - da * glaze_strength) + (pr * dr) * (da * glaze_strength) } else { pr };
                let glaze_g = if da > 0.02 { pg * (1.0 - da * glaze_strength) + (pg * dg) * (da * glaze_strength) } else { pg };
                let glaze_b = if da > 0.02 { pb * (1.0 - da * glaze_strength) + (pb * db) * (da * glaze_strength) } else { pb };

                let da = if alpha_lock { 1.0 } else { da };
                let out_a = (alpha + da * (1.0 - alpha)).clamp(0.0, 1.0);
                if out_a > 1e-5 {
                    let inv = 1.0 / out_a;
                    tile[idx] = (((glaze_r * alpha + dr * da * (1.0 - alpha)) * inv)
                        .clamp(0.0, 1.0)
                        * 255.0)
                        .round() as u8;
                    tile[idx + 1] = (((glaze_g * alpha + dg * da * (1.0 - alpha)) * inv)
                        .clamp(0.0, 1.0)
                        * 255.0)
                        .round() as u8;
                    tile[idx + 2] = (((glaze_b * alpha + db * da * (1.0 - alpha)) * inv)
                        .clamp(0.0, 1.0)
                        * 255.0)
                        .round() as u8;
                    if !alpha_lock {
                        tile[idx + 3] = (out_a * 255.0).round() as u8;
                    }
                }
            }
        }
        if wet > 0.0 {
            self.diffuse_wash([min_x, min_y], bw, &field, base_r, wet, water_load, grain, texture, alpha_lock, 0.0);
        }
    }

    /// World-space organic pencil hatching & 60° diamond cross-hatching brush:
    /// Because line coordinates are anchored in canvas world space, sweeping over the
    /// same shadow region repeatedly aligns seamlessly without turning into flat grey mud;
    /// switching `angle_deg` (or using `CrossHatch`) layers crisp cross-hatched dark tones.
    fn stroke_path_pencil_hatch(
        &mut self,
        path: StrokePath<'_>,
        brush: &BrushSettings,
        color: Rgba8,
        alpha_lock: bool,
        cross_hatch: bool,
    ) {
        let base_r = brush.radius.clamp(2.0, 128.0);
        let step_dist = (base_r * 0.22).clamp(1.2, 10.0);
        let hardness = brush.hardness.clamp(0.05, 0.95);
        let grain = brush.grain.clamp(0.0, 1.0);
        let wobble_amp = 0.42 + brush.scatter.clamp(0.0, 2.0) * 0.48;
        let pitch = (2.8 + brush.spacing.clamp(0.08, 1.8) * 11.0).clamp(3.2, 22.0);
        let src_a = (color.a as f32 / 255.0) * brush.opacity.clamp(0.05, 1.0);

        let mut dabs = Vec::new();
        path.sample(self.offset, step_dist, false, |dab| {
            if dab.pressure > 0.0 {
                let (tr, ta) = if path.points.len() == 1 { (1.0, 1.0) } else {
                    stroke_taper_factors(dab.progress, brush, false)
                };
                let r = (base_r * (0.45 + 0.55 * tr) * dab.pressure).max(1.5);
                dabs.push((dab.center, r, ta * dab.pressure));
            }
        });
        if dabs.is_empty() {
            return;
        }

        let mut min_x = i32::MAX;
        let mut max_x = i32::MIN;
        let mut min_y = i32::MAX;
        let mut max_y = i32::MIN;
        for &([cx, cy], r, _) in &dabs {
            min_x = min_x.min((cx - r - 2.0).floor() as i32);
            max_x = max_x.max((cx + r + 2.0).ceil() as i32);
            min_y = min_y.min((cy - r - 2.0).floor() as i32);
            max_y = max_y.max((cy + r + 2.0).ceil() as i32);
        }
        let bw = (max_x - min_x + 1).max(0) as usize;
        let bh = (max_y - min_y + 1).max(0) as usize;
        if bw == 0 || bh == 0 || bw * bh > 4_194_304 {
            return;
        }

        let mut field = vec![0.0f32; bw * bh];
        for &([cx, cy], r, ta) in &dabs {
            let x0 = ((cx - r).floor() as i32).max(min_x);
            let x1 = ((cx + r).ceil() as i32).min(max_x);
            let y0 = ((cy - r).floor() as i32).max(min_y);
            let y1 = ((cy + r).ceil() as i32).min(max_y);
            let inv_r = 1.0 / r.max(1.0);
            for gy in y0..=y1 {
                let dy = gy as f32 + 0.5 - cy;
                let row = (gy - min_y) as usize * bw;
                for gx in x0..=x1 {
                    let dx = gx as f32 + 0.5 - cx;
                    let d = (dx * dx + dy * dy).sqrt() * inv_r;
                    if d < 1.0 {
                        let falloff = if d <= hardness {
                            1.0
                        } else {
                            let t = ((d - hardness) / (1.0 - hardness).max(0.05)).clamp(0.0, 1.0);
                            1.0 - t * t * (3.0 - 2.0 * t)
                        };
                        let cov = falloff * ta;
                        let cell = &mut field[row + (gx - min_x) as usize];
                        if cov > *cell {
                            *cell = cov;
                        }
                    }
                }
            }
        }

        let ang1 = brush.angle_deg.to_radians();
        let (sin1, cos1) = ang1.sin_cos();
        // Classic fine-arts 58° diamond cross-hatching (avoids sterile 90° plaid)
        let ang2 = (brush.angle_deg + 58.0).to_radians();
        let (sin2, cos2) = ang2.sin_cos();
        let sr = color.r as f32 / 255.0;
        let sg = color.g as f32 / 255.0;
        let sb = color.b as f32 / 255.0;

        for gy in min_y..=max_y {
            let row = (gy - min_y) as usize * bw;
            let ty = gy.div_euclid(TILE_SIZE);
            let ly = gy.rem_euclid(TILE_SIZE) as usize;
            let wy = gy as f32 + 0.5 + self.offset[1];
            for gx in min_x..=max_x {
                let cov = field[row + (gx - min_x) as usize];
                if cov <= 0.012 {
                    continue;
                }
                let wx = gx as f32 + 0.5 + self.offset[0];
                let tooth = paper_grain_noise(gx, gy, 0x4841_5443);
                let grain_mul = (1.0 - grain * 0.56) + grain * 0.56 * tooth;

                let primary = eval_world_pencil_hatch(
                    wx,
                    wy,
                    cos1,
                    sin1,
                    pitch,
                    wobble_amp,
                    cov,
                    0x5048_4131,
                );
                let hatch = if cross_hatch {
                    let secondary = eval_world_pencil_hatch(
                        wx,
                        wy,
                        cos2,
                        sin2,
                        pitch * 1.12,
                        wobble_amp,
                        cov,
                        0x4352_4F53,
                    ) * 0.80;
                    1.0 - (1.0 - primary) * (1.0 - secondary)
                } else {
                    primary
                };

                // Soft graphite smudge bed underneath crisp lines so shadow regions feel cohesive
                let smudge_bed = cov * if cross_hatch { 0.16 } else { 0.10 } * tooth;
                let signal = (hatch * cov + smudge_bed * (1.0 - hatch)).clamp(0.0, 1.0);
                let alpha = (src_a * signal * grain_mul).clamp(0.0, 0.96);
                if alpha <= 0.004 {
                    continue;
                }

                let tx = gx.div_euclid(TILE_SIZE);
                let lx = gx.rem_euclid(TILE_SIZE) as usize;
                let idx = (ly * (TILE_SIZE as usize) + lx) * 4;
                if alpha_lock {
                    let Some(tile) = self.tile_mut(tx, ty) else {
                        continue;
                    };
                    let da = tile[idx + 3] as f32 / 255.0;
                    if da <= 0.004 {
                        continue;
                    }
                    let dr = tile[idx] as f32 / 255.0;
                    let dg = tile[idx + 1] as f32 / 255.0;
                    let db = tile[idx + 2] as f32 / 255.0;
                    tile[idx] = ((sr * alpha + dr * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
                    tile[idx + 1] = ((sg * alpha + dg * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
                    tile[idx + 2] = ((sb * alpha + db * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
                    continue;
                }

                let tile = self.tile_or_insert_mut(tx, ty);
                let dr = tile[idx] as f32 / 255.0;
                let dg = tile[idx + 1] as f32 / 255.0;
                let db = tile[idx + 2] as f32 / 255.0;
                let da = tile[idx + 3] as f32 / 255.0;
                let out_a = (alpha + da * (1.0 - alpha)).clamp(0.0, 1.0);
                if out_a > 1e-5 {
                    let inv = 1.0 / out_a;
                    tile[idx] = (((sr * alpha + dr * da * (1.0 - alpha)) * inv).clamp(0.0, 1.0) * 255.0)
                        .round() as u8;
                    tile[idx + 1] = (((sg * alpha + dg * da * (1.0 - alpha)) * inv).clamp(0.0, 1.0) * 255.0)
                        .round() as u8;
                    tile[idx + 2] = (((sb * alpha + db * da * (1.0 - alpha)) * inv).clamp(0.0, 1.0) * 255.0)
                        .round() as u8;
                    tile[idx + 3] = (out_a * 255.0).round() as u8;
                }
            }
        }
    }

    /// Paper-stump / charcoal smudge brush: samples underlying RGBA around the brush
    /// and drags/blends pigment along the stroke path for smooth terminator shading.
    fn stroke_path_smudge(&mut self, path: StrokePath<'_>, brush: &BrushSettings, alpha_lock: bool) {
        if path.points.len() < 2 || self.tiles.is_empty() {
            return;
        }
        let base_r = brush.radius.clamp(2.0, 128.0);
        let spacing = (base_r * brush.spacing.clamp(0.10, 0.65)).max(1.2);
        let base_strength = (brush.opacity.clamp(0.1, 1.0) * 0.72).clamp(0.08, 0.85);
        let hardness = brush.hardness.clamp(0.0, 0.95);
        let grain = brush.grain.clamp(0.0, 1.0);

        let mut pickup = None;
        let mut dab_idx: u32 = 0;
        path.sample(self.offset, spacing, false, |dab| {
            if dab.pressure == 0.0 {
                pickup = None;
                return;
            }
            let [cx, cy] = dab.center;
            let (tr, ta) = stroke_taper_factors(dab.progress, brush, false);
            let radius = (base_r * tr * dab.pressure).max(1.5);
            let sample_r = if pickup.is_none() { base_r * dab.pressure } else { radius };
            let under = self.sample_disc_premul(cx, cy, (sample_r * 0.65).max(1.5));
            let Some(mut pigment) = pickup else {
                pickup = Some(under);
                return;
            };
            self.dab_smudge(
                cx, cy, radius, hardness, grain, base_strength * ta * dab.pressure,
                pigment, alpha_lock, dab_idx,
            );
            for c in 0..4 {
                pigment[c] = pigment[c] * 0.64 + under[c] * 0.36;
            }
            pickup = Some(pigment);
            dab_idx = dab_idx.wrapping_add(1);
        });
    }

    fn sample_disc_premul(&self, cx: f32, cy: f32, radius: f32) -> [f32; 4] {
        let min_x = (cx - radius).floor() as i32;
        let max_x = (cx + radius).ceil() as i32;
        let min_y = (cy - radius).floor() as i32;
        let max_y = (cy + radius).ceil() as i32;
        let step = ((radius / 6.0).floor() as i32).max(1);
        let mut acc = [0.0f32; 4];
        let mut wsum = 0.0f32;
        let mut y = min_y;
        while y <= max_y {
            let dy = (y as f32 + 0.5) - cy;
            let ty = y.div_euclid(TILE_SIZE);
            let ly = y.rem_euclid(TILE_SIZE) as usize;
            let mut x = min_x;
            while x <= max_x {
                let dx = (x as f32 + 0.5) - cx;
                let d2 = dx * dx + dy * dy;
                if d2 <= radius * radius {
                    let w = (1.0 - (d2.sqrt() / radius)).max(0.05);
                    wsum += w;
                    let tx = x.div_euclid(TILE_SIZE);
                    if let Some(tile) = self.tiles.get(&(tx, ty)) {
                        let lx = x.rem_euclid(TILE_SIZE) as usize;
                        let idx = (ly * (TILE_SIZE as usize) + lx) * 4;
                        let a = tile[idx + 3] as f32 / 255.0;
                        acc[0] += (tile[idx] as f32 / 255.0) * a * w;
                        acc[1] += (tile[idx + 1] as f32 / 255.0) * a * w;
                        acc[2] += (tile[idx + 2] as f32 / 255.0) * a * w;
                        acc[3] += a * w;
                    }
                }
                x += step;
            }
            y += step;
        }
        if wsum > 1e-5 {
            [acc[0] / wsum, acc[1] / wsum, acc[2] / wsum, acc[3] / wsum]
        } else {
            [0.0; 4]
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn dab_smudge(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        hardness: f32,
        grain: f32,
        strength: f32,
        pickup: [f32; 4],
        alpha_lock: bool,
        seed: u32,
    ) {
        if pickup[3] <= 0.002 {
            return;
        }
        let min_x = (cx - radius - 1.0).floor() as i32;
        let max_x = (cx + radius + 1.0).ceil() as i32;
        let min_y = (cy - radius - 1.0).floor() as i32;
        let max_y = (cy + radius + 1.0).ceil() as i32;
        let min_tx = min_x.div_euclid(TILE_SIZE);
        let max_tx = max_x.div_euclid(TILE_SIZE);
        let min_ty = min_y.div_euclid(TILE_SIZE);
        let max_ty = max_y.div_euclid(TILE_SIZE);
        let inner = radius * hardness;
        let feather = (radius - inner).max(0.75);

        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                let tile = if alpha_lock {
                    let Some(t) = self.tile_mut(tx, ty) else {
                        continue;
                    };
                    t
                } else {
                    self.tile_or_insert_mut(tx, ty)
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
                        let d = (dx * dx + dy * dy).sqrt();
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
                            let n = paper_grain_noise(tile_x0 + lx, gy_i, seed);
                            falloff *= (1.0 - grain) + grain * n;
                        }
                        let m = (falloff * strength).clamp(0.0, 0.88);
                        if m <= 0.002 {
                            continue;
                        }
                        let idx = ((ly as usize) * (TILE_SIZE as usize) + (lx as usize)) * 4;
                        if alpha_lock && tile[idx + 3] == 0 {
                            continue;
                        }
                        let da = tile[idx + 3] as f32 / 255.0;
                        let dr = (tile[idx] as f32 / 255.0) * da;
                        let dg = (tile[idx + 1] as f32 / 255.0) * da;
                        let db = (tile[idx + 2] as f32 / 255.0) * da;

                        let out_a = if alpha_lock {
                            da
                        } else {
                            (da * (1.0 - m) + pickup[3] * m).clamp(0.0, 1.0)
                        };
                        let out_r = (dr * (1.0 - m) + pickup[0] * m).clamp(0.0, 1.0);
                        let out_g = (dg * (1.0 - m) + pickup[1] * m).clamp(0.0, 1.0);
                        let out_b = (db * (1.0 - m) + pickup[2] * m).clamp(0.0, 1.0);
                        if out_a > 1e-4 {
                            let inv = 1.0 / out_a;
                            tile[idx] = ((out_r * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
                            tile[idx + 1] = ((out_g * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
                            tile[idx + 2] = ((out_b * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
                            if !alpha_lock {
                                tile[idx + 3] = (out_a * 255.0).round() as u8;
                            }
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dab_advanced(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        opacity_mul: f32,
        brush: &BrushSettings,
        color: Rgba8,
        erase: bool,
        alpha_lock: bool,
        seed: u32,
        tangent_rad: Option<f32>,
        mut mask: Option<&mut StrokeCoverage>,
    ) {
        let src_a = (color.a as f32 / 255.0) * brush.opacity.clamp(0.05, 1.0) * opacity_mul.clamp(0.0, 1.0);
        if src_a <= 0.001 {
            return;
        }
        let hardness = brush.hardness.clamp(0.0, 1.0);
        let roundness = brush.roundness.clamp(0.15, 1.0);
        // Always reserve at least 1.1px smoothstep AA ramp so crisp hard strokes
        // (`hardness >= 0.9`, small `radius`) never cliff-drop from 0.96 -> 0.0 at `d == radius`.
        let feather = (radius * (1.0 - hardness)).max(1.1);
        let outer = radius + 0.5;
        let inner = (outer - feather).max(0.0);
        let min_x = (cx - outer - 1.0).floor() as i32;
        let max_x = (cx + outer + 1.0).ceil() as i32;
        let min_y = (cy - outer - 1.0).floor() as i32;
        let max_y = (cy + outer + 1.0).ceil() as i32;
        let min_tx = min_x.div_euclid(TILE_SIZE);
        let max_tx = max_x.div_euclid(TILE_SIZE);
        let min_ty = min_y.div_euclid(TILE_SIZE);
        let max_ty = max_y.div_euclid(TILE_SIZE);

        let rad_ang = match brush.preset {
            BrushPresetId::BristleRake | BrushPresetId::ImpastoMix => {
                tangent_rad.unwrap_or_else(|| brush.angle_deg.to_radians())
            }
            BrushPresetId::PaletteKnife => {
                tangent_rad
                    .map(|t| t + brush.angle_deg.to_radians() * 0.35)
                    .unwrap_or_else(|| brush.angle_deg.to_radians())
            }
            BrushPresetId::FoliageScatter => {
                let hr = hash_u32(seed.wrapping_mul(0x9E37_79B9) ^ 0x517C_C1B7);
                (hr as f32 / u32::MAX as f32) * std::f32::consts::TAU
            }
            _ => brush.angle_deg.to_radians(),
        };
        let cos_a = rad_ang.cos();
        let sin_a = rad_ang.sin();
        let grain = brush.grain.clamp(0.0, 1.0);
        let dry_edge = if erase { 0.0 } else { brush.dry_edge.clamp(0.0, 1.0) };
        let foliage_phase_a = ((hash_u32(seed ^ 0xA24B_AED4) & 0xFFFF) as f32 / 65535.0) * std::f32::consts::TAU;
        let foliage_phase_b = ((hash_u32(seed ^ 0x2F6E_2B11) & 0xFFFF) as f32 / 65535.0) * std::f32::consts::TAU;

        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                let tile = if erase || alpha_lock {
                    let Some(t) = self.tile_mut(tx, ty) else {
                        continue;
                    };
                    t
                } else {
                    self.tile_or_insert_mut(tx, ty)
                };
                // Limit each stroke to its strongest coverage. Repeated stamps on a
                // broad shoulder must not turn a uniform translucent line opaque.
                let mut coverage = mask.as_deref_mut().map(|tiles| {
                    tiles.entry((tx, ty)).or_insert_with(|| vec![0; TILE_BYTES / 4])
                });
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
                        // Rotate into nib-local space for calligraphic / chisel / painter tips
                        let rx = dx * cos_a + dy * sin_a;
                        let ry = (-dx * sin_a + dy * cos_a) / roundness;
                        let (d, mut preset_mul) = match brush.preset {
                            BrushPresetId::ImpastoMix => {
                                // Thick paint loaded flat-chisel with organic non-periodic hog-bristle tracks & crisp leading edge
                                let nx = (rx / radius).abs();
                                let ny = (ry / radius).abs();
                                let sd = (nx.powf(3.6) + ny.powf(3.6)).powf(1.0 / 3.6) * radius;
                                let lead = (0.78 + 0.22 * (rx / radius).clamp(-1.0, 1.0)).clamp(0.56, 1.0);
                                let b_slot = ((ry / radius + 1.0) * 6.5).floor().max(0.0) as u32;
                                let b_hash = (hash_u32(b_slot.wrapping_mul(0x9E37_79B1) ^ 0x517C_C1B7) & 0xFF) as f32 / 255.0;
                                let bristle = 0.84 + 0.16 * b_hash;
                                (sd, (lead * bristle).clamp(0.36, 1.0))
                            }
                            BrushPresetId::PaletteKnife => {
                                // Razor-sharp angled oil palette knife: crisp paint ridge on leading edge, scraped dry tail
                                let nx = (rx / radius).abs();
                                let ny = (ry / radius).abs();
                                let sd = (nx.powi(6) + ny.powi(6)).powf(1.0 / 6.0) * radius;
                                let u_lead = (rx / radius).clamp(-1.0, 1.0);
                                let ridge = if u_lead > 0.35 {
                                    1.0
                                } else {
                                    (0.52 + 0.48 * ((u_lead + 1.0) / 1.35)).clamp(0.32, 1.0)
                                };
                                let scrape = 0.84 + 0.16 * ((ry / radius) * 14.0).cos();
                                (sd, (ridge * scrape).clamp(0.24, 1.0))
                            }
                            BrushPresetId::FlatPainter => {
                                // Crisp square/chisel superellipse (p=4) with subtle hard-leading / soft-trailing edge
                                let nx = (rx / radius).abs();
                                let ny = (ry / radius).abs();
                                let sd = (nx.powi(4) + ny.powi(4)).powf(0.25) * radius;
                                let lead = (0.86 + 0.14 * (rx / radius).clamp(-1.0, 1.0)).clamp(0.72, 1.0);
                                (sd, lead)
                            }
                            BrushPresetId::BristleRake => {
                                // Multi-filament dry bristle rake aligned along stroke direction
                                let nx = (rx / radius).abs();
                                let ny = (ry / radius).abs();
                                let sd = (nx * nx + ny * ny).sqrt() * radius;
                                let strand = (ry / radius) * 7.5 * std::f32::consts::PI;
                                let rake = 0.52 + 0.48 * strand.sin();
                                let bristle_id = ((ry / radius + 1.0) * 8.0).floor().max(0.0) as u32;
                                let b_var = 0.65
                                    + 0.35
                                        * ((hash_u32(bristle_id.wrapping_mul(2654435761)) & 0xFF) as f32
                                            / 255.0);
                                (sd, (rake * b_var).clamp(0.08, 1.0))
                            }
                            BrushPresetId::FoliageScatter => {
                                // Irregular 3/5-lobe organic gouache leaf-dapple silhouette
                                let theta = ry.atan2(rx);
                                let mod_r = (0.76
                                    + 0.19 * (3.0 * theta + foliage_phase_a).sin()
                                    + 0.13 * (5.0 * theta + foliage_phase_b).cos())
                                    .clamp(0.45, 1.05);
                                let sd = (rx * rx + ry * ry).sqrt() / mod_r;
                                (sd, 1.0)
                            }
                            _ => ((rx * rx + ry * ry).sqrt(), 1.0),
                        };
                        if d >= outer {
                            continue;
                        }
                        let mut falloff = if d <= inner {
                            1.0
                        } else {
                            let u = ((d - inner) / feather).clamp(0.0, 1.0);
                            1.0 - (u * u * (3.0 - 2.0 * u))
                        };
                        falloff *= preset_mul;
                        if grain > 0.01 || dry_edge > 0.01 {
                            let gx_i = tile_x0 + lx;
                            let tooth = organic_canvas_tooth(gx_i, gy_i, 0x4341_4E56);
                            if grain > 0.01 {
                                if !erase && brush.preset == BrushPresetId::CharcoalPencil {
                                    // Soft velvety graphite edge + coherent cold-press paper contact
                                    // (single-stage modulation avoids double-squaring grain into harsh static).
                                    let load = (src_a * falloff).clamp(0.0, 1.0);
                                    falloff = falloff.powf(0.88);
                                    falloff *= media::graphite_contact(gx_i, gy_i, tooth, grain, load);
                                } else {
                                    falloff *= (1.0 - grain * 0.62) + grain * 0.62 * tooth;
                                }
                            }
                            if dry_edge > 0.01 {
                                falloff = apply_dry_edge_breakup(falloff, tooth, dry_edge);
                            }
                        }
                        let _ = &mut preset_mul;
                        let alpha = (falloff * src_a).clamp(0.0, 1.0);
                        if alpha <= 0.001 {
                            continue;
                        }
                        let idx = ((ly as usize) * (TILE_SIZE as usize) + (lx as usize)) * 4;
                        let alpha = if let Some(coverage) = coverage.as_deref_mut() {
                            let prev = &mut coverage[idx / 4];
                            let next = (alpha * 255.0).round() as u8;
                            if next <= *prev {
                                continue;
                            }
                            // Source-over increment: prev + (1 - prev) * delta = next.
                            let delta = (next - *prev) as f32 / (255 - *prev) as f32;
                            *prev = next;
                            delta
                        } else {
                            alpha
                        };
                        if erase {
                            let da = tile[idx + 3] as f32 / 255.0;
                            let out_a = (da * (1.0 - alpha)).clamp(0.0, 1.0);
                            tile[idx + 3] = (out_a * 255.0).round() as u8;
                            if tile[idx + 3] == 0 {
                                tile[idx] = 0;
                                tile[idx + 1] = 0;
                                tile[idx + 2] = 0;
                            }
                        } else if alpha_lock {
                            if tile[idx + 3] == 0 {
                                continue;
                            }
                            let dr = tile[idx] as f32 / 255.0;
                            let dg = tile[idx + 1] as f32 / 255.0;
                            let db = tile[idx + 2] as f32 / 255.0;
                            let sr = color.r as f32 / 255.0;
                            let sg = color.g as f32 / 255.0;
                            let sb = color.b as f32 / 255.0;
                            tile[idx] = ((sr * alpha + dr * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
                            tile[idx + 1] = ((sg * alpha + dg * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
                            tile[idx + 2] = ((sb * alpha + db * (1.0 - alpha)).clamp(0.0, 1.0) * 255.0).round() as u8;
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
                    let Some(t) = self.tile_mut(tx, ty) else {
                        continue;
                    };
                    t
                } else {
                    self.tile_or_insert_mut(tx, ty)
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
        self.composite_onto_clipped(pixmap, scale, opacity, blend, None);
    }

    /// Composite sparse tiles onto a `tiny-skia::Pixmap` scaled by `scale` with optional `clip_mask`.
    pub fn composite_onto_clipped(
        &self,
        pixmap: &mut tiny_skia::Pixmap,
        scale: f32,
        opacity: f32,
        blend: BlendMode,
        clip_mask: Option<&tiny_skia::Mask>,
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
        pixmap.draw_pixmap(0, 0, layer_pm.as_ref(), &paint, transform, clip_mask);
    }

    /// Sample average straight RGB + alpha under `(cx, cy)` across a 5-point cross for wet-paint bristle pickup.
    fn sample_under_straight(&self, cx: f32, cy: f32, radius: f32) -> Option<([f32; 3], f32)> {
        if self.tiles.is_empty() {
            return None;
        }
        let r = (radius * 0.42).clamp(1.0, 28.0);
        let probes = [
            (cx, cy, 2.0f32),
            (cx - r, cy, 1.0),
            (cx + r, cy, 1.0),
            (cx, cy - r, 1.0),
            (cx, cy + r, 1.0),
        ];
        let mut pr = 0.0f32;
        let mut pg = 0.0f32;
        let mut pb = 0.0f32;
        let mut pa = 0.0f32;
        let mut w_sum = 0.0f32;
        for (px, py, w) in probes {
            let gx = px.floor() as i32;
            let gy = py.floor() as i32;
            let tx = gx.div_euclid(TILE_SIZE);
            let ty = gy.div_euclid(TILE_SIZE);
            w_sum += w;
            let Some(tile) = self.tiles.get(&(tx, ty)) else {
                continue;
            };
            let lx = gx.rem_euclid(TILE_SIZE) as usize;
            let ly = gy.rem_euclid(TILE_SIZE) as usize;
            let idx = (ly * (TILE_SIZE as usize) + lx) * 4;
            let a = tile[idx + 3] as f32 / 255.0;
            if a <= 0.002 {
                continue;
            }
            pr += (tile[idx] as f32 / 255.0) * a * w;
            pg += (tile[idx + 1] as f32 / 255.0) * a * w;
            pb += (tile[idx + 2] as f32 / 255.0) * a * w;
            pa += a * w;
        }
        if pa <= 0.01 {
            return None;
        }
        let inv_a = 1.0 / pa;
        Some((
            [
                (pr * inv_a).clamp(0.0, 1.0),
                (pg * inv_a).clamp(0.0, 1.0),
                (pb * inv_a).clamp(0.0, 1.0),
            ],
            (pa / w_sum).clamp(0.0, 1.0),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_wet_jitter_color(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        prog: f32,
        base_color: Rgba8,
        base_rgb: [f32; 3],
        bristle_rgb: &mut [f32; 3],
        wet_mix: f32,
        brush: &BrushSettings,
        dab_idx: u32,
        erase: bool,
    ) -> Rgba8 {
        if erase {
            return base_color;
        }
        let mut rgb = base_rgb;
        if wet_mix > 0.01 {
            if let Some((under_rgb, under_a)) = self.sample_under_straight(cx, cy, radius)
                && under_a > 0.03
            {
                let pull = (wet_mix * 0.44 * under_a).clamp(0.0, 0.74);
                *bristle_rgb = mix_oklab_srgb(*bristle_rgb, under_rgb, pull);
            }
            let reload = ((1.0 - wet_mix * 0.72) * 0.48 * (1.0 - prog * 0.30)).clamp(0.06, 0.78);
            *bristle_rgb = mix_oklab_srgb(*bristle_rgb, base_rgb, reload);
            rgb = *bristle_rgb;
        }
        let mixed = Rgba8::new(
            (rgb[0] * 255.0).clamp(0.0, 255.0).round() as u8,
            (rgb[1] * 255.0).clamp(0.0, 255.0).round() as u8,
            (rgb[2] * 255.0).clamp(0.0, 255.0).round() as u8,
            base_color.a,
        );
        if brush.hue_jitter > 0.05 || brush.value_jitter > 0.002 {
            jitter_brush_color(mixed, brush.hue_jitter, brush.value_jitter, dab_idx)
        } else {
            mixed
        }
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
        BlendMode::ColorDodge => tiny_skia::BlendMode::ColorDodge,
        BlendMode::LinearDodge => tiny_skia::BlendMode::Plus,
        BlendMode::SoftLight => tiny_skia::BlendMode::SoftLight,
        BlendMode::HardLight => tiny_skia::BlendMode::HardLight,
        BlendMode::ColorBurn => tiny_skia::BlendMode::ColorBurn,
        BlendMode::Darken => tiny_skia::BlendMode::Darken,
        BlendMode::Color => tiny_skia::BlendMode::Color,
        BlendMode::Luminosity => tiny_skia::BlendMode::Luminosity,
    }
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[inline]
fn srgb_to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let r = srgb_to_linear(rgb[0]);
    let g = srgb_to_linear(rgb[1]);
    let b = srgb_to_linear(rgb[2]);
    let l = (0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_99 * b).max(0.0).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_55 * g + 0.107_396_96 * b).max(0.0).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_84 * g + 0.629_978_7 * b).max(0.0).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_05 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_04 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

#[inline]
fn oklab_to_srgb(lab: [f32; 3]) -> [f32; 3] {
    let l_ = lab[0] + 0.396_337_78 * lab[1] + 0.215_803_76 * lab[2];
    let m_ = lab[0] - 0.105_561_35 * lab[1] - 0.063_854_17 * lab[2];
    let s_ = lab[0] - 0.089_484_18 * lab[1] - 1.291_485_5 * lab[2];
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_93 * s;
    let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s;
    let b = -0.004_196_09 * l - 0.703_418_6 * m + 1.707_614_7 * s;
    [linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b)]
}

/// Perceptually uniform Oklab paint mixing: avoids muddy sRGB grey when mixing
/// cool shadows (indigo/cobalt) with warm highlights (gold/peach).
#[inline]
pub(crate) fn mix_oklab_srgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    let la = srgb_to_oklab(a);
    let lb = srgb_to_oklab(b);
    oklab_to_srgb([
        la[0] + (lb[0] - la[0]) * t,
        la[1] + (lb[1] - la[1]) * t,
        la[2] + (lb[2] - la[2]) * t,
    ])
}

/// Per-dab Color Dynamics: triangular-distributed hue/value/saturation micro-shift
/// so impasto strokes have organic warm-cool vibration instead of flat digital RGB.
#[inline]
pub(crate) fn jitter_brush_color(base: Rgba8, hue_deg: f32, val_amp: f32, seed: u32) -> Rgba8 {
    let h1 = hash_u32(seed.wrapping_mul(0x9E37_79B9) ^ 0xA3C5_9AC3);
    let h2 = hash_u32(h1 ^ 0x517C_C1B7);
    let u1 = (h1 & 0xFFFF) as f32 / 65535.0;
    let u2 = ((h1 >> 16) & 0xFFFF) as f32 / 65535.0;
    let v1 = (h2 & 0xFFFF) as f32 / 65535.0;
    let v2 = ((h2 >> 16) & 0xFFFF) as f32 / 65535.0;
    let tri_h = (u1 + u2) - 1.0; // -1..1 triangular centered at 0
    let tri_v = (v1 + v2) - 1.0;

    let r = base.r as f32 / 255.0;
    let g = base.g as f32 / 255.0;
    let b = base.b as f32 / 255.0;
    let (mut h, mut s, mut l) = crate::filters::rgb_to_hsl(r, g, b);
    h = (h + (tri_h * hue_deg.clamp(0.0, 35.0)) / 360.0).rem_euclid(1.0);
    l = (l + tri_v * val_amp.clamp(0.0, 0.35)).clamp(0.02, 0.98);
    s = (s + tri_h * val_amp.clamp(0.0, 0.35) * 0.45).clamp(0.0, 1.0);
    let (nr, ng, nb) = crate::filters::hsl_to_rgb(h, s, l);
    Rgba8::new(
        (nr * 255.0).clamp(0.0, 255.0).round() as u8,
        (ng * 255.0).clamp(0.0, 255.0).round() as u8,
        (nb * 255.0).clamp(0.0, 255.0).round() as u8,
        base.a,
    )
}

/// Multi-octave organic canvas tooth (coarse linen + medium weave + subtle warp/weft)
/// anchored in world pixel coordinates so consecutive dabs respect the same canvas peaks.
#[inline]
pub(crate) fn organic_canvas_tooth(x: i32, y: i32, seed: u32) -> f32 {
    let smooth_v = |fx: f32, fy: f32, salt: u32| -> f32 {
        let x0 = fx.floor() as i32;
        let y0 = fy.floor() as i32;
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let sx = tx * tx * (3.0 - 2.0 * tx);
        let sy = ty * ty * (3.0 - 2.0 * ty);
        let sample = |ix: i32, iy: i32| -> f32 {
            let h = hash_u32(
                (ix as u32).wrapping_mul(374_761_393)
                    ^ (iy as u32).wrapping_mul(668_265_263)
                    ^ salt,
            );
            (h & 0xFFFF) as f32 / 65535.0
        };
        let a = sample(x0, y0);
        let b = sample(x0 + 1, y0);
        let c = sample(x0, y0 + 1);
        let d = sample(x0 + 1, y0 + 1);
        let top = a + (b - a) * sx;
        let bot = c + (d - c) * sx;
        top + (bot - top) * sy
    };
    let coarse = smooth_v(x as f32 * 0.14, y as f32 * 0.14, seed ^ 0x1B87_3593);
    let mid = smooth_v(x as f32 * 0.34, y as f32 * 0.34, seed ^ 0x85EB_CA6B);
    let fine = (hash_u32(
        (x as u32).wrapping_mul(2_246_822_519) ^ (y as u32).wrapping_mul(3_266_489_917) ^ seed,
    ) & 0xFFFF) as f32
        / 65535.0;
    let weave = 0.5 + 0.5 * ((x as f32 * 0.85).sin() * (y as f32 * 0.85).sin());
    (coarse * 0.40 + mid * 0.32 + weave * 0.12 + fine * 0.16).clamp(0.0, 1.0)
}

/// Erodes low-coverage brush edges against canvas tooth to produce organic dry-brush "飞白" breakup.
#[inline]
pub(crate) fn apply_dry_edge_breakup(falloff: f32, tooth: f32, dry_edge: f32) -> f32 {
    let thresh = dry_edge * (1.0 - falloff * 0.72) * 0.78;
    let u = ((tooth - (thresh - 0.14)) / 0.32).clamp(0.0, 1.0);
    let dry_mask = u * u * (3.0 - 2.0 * u);
    falloff * ((1.0 - dry_edge * 0.72) + dry_edge * 0.72 * dry_mask)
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
fn stroke_taper_factors(prog: f32, brush: &BrushSettings, is_imported: bool) -> (f32, f32) {
    if !brush.taper {
        return (1.0, 1.0);
    }
    // Natural fine-arts wrist entry/exit ("轻起—重行—轻收"): smoothstep fade across
    // the first & last 22% of stroke length so hatching strokes interlock seamlessly
    // without comb-tooth or blunt-cut endpoints.
    let end_frac = 0.22;
    let u = (prog.min(1.0 - prog) / end_frac).clamp(0.0, 1.0);
    let smooth = u * u * (3.0 - 2.0 * u);
    let radius_mul = 0.28 + 0.72 * smooth;
    let soft_pencil = is_imported
        || brush.grain > 0.05
        || matches!(
            brush.preset,
            BrushPresetId::CharcoalPencil
                | BrushPresetId::PencilHatch
                | BrushPresetId::CrossHatch
                | BrushPresetId::SmudgeBlender
        );
    let min_alpha = if soft_pencil { 0.05 } else { 0.18 };
    let opacity_mul = min_alpha + (1.0 - min_alpha) * smooth;
    (radius_mul, opacity_mul)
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

/// Evaluate an organic hand-drawn parallel graphite line field anchored in world space.
/// Checks adjacent cells `(line_id - 1..=line_id + 1)` so per-line jitter never clips,
/// adds gentle wrist wobble + per-line thickness/pressure variation + tapered longitudinal rhythm.
#[inline]
fn eval_world_pencil_hatch(
    wx: f32,
    wy: f32,
    cos_a: f32,
    sin_a: f32,
    pitch: f32,
    wobble_amp: f32,
    cov: f32,
    seed: u32,
) -> f32 {
    let u = wx * cos_a + wy * sin_a;
    let v = -wx * sin_a + wy * cos_a;
    let wobble = (u * 0.028 + v * 0.015).sin() * wobble_amp
        + (u * 0.073 - v * 0.037).sin() * (wobble_amp * 0.35);
    let vf = (v + wobble) / pitch;
    let base_id = vf.floor() as i32;
    let mut best = 0.0f32;
    for offset in -1..=1 {
        let line_id = base_id + offset;
        let h1 = hash_u32((line_id as u32).wrapping_mul(0x9E37_79B1) ^ seed);
        let h2 = hash_u32(h1 ^ 0x85EB_CA77);
        let f1 = (h1 & 0xFFFF) as f32 / 65535.0;
        let f2 = ((h1 >> 16) & 0xFFFF) as f32 / 65535.0;
        let f3 = (h2 & 0xFFFF) as f32 / 65535.0;
        let f4 = ((h2 >> 16) & 0xFFFF) as f32 / 65535.0;

        // Per-line slight center jitter & gentle micro-drift along `u`
        let drift = (u * (0.014 + f2 * 0.010) + f3 * 6.283).sin() * 0.14;
        let center = line_id as f32 + 0.5 + (f1 - 0.5) * 0.28 + drift;
        let dist = (vf - center).abs();

        // Pencil stroke half-width responds to brush envelope (lighter at outer stroke edge)
        let half_w = 0.13 + 0.09 * f2 + cov * 0.08;
        let feather = 0.12;
        if dist >= half_w + feather {
            continue;
        }
        let cross_profile = if dist <= half_w {
            1.0
        } else {
            let t = ((dist - half_w) / feather).clamp(0.0, 1.0);
            1.0 - t * t * (3.0 - 2.0 * t)
        };

        // Hand-drawn longitudinal pencil rhythm: natural ~44..88px pencil lift/re-entry
        let seg_len = 44.0 + f3 * 44.0;
        let seg_pos = ((u + f4 * 256.0) / seg_len).rem_euclid(1.0);
        let end_t = (seg_pos.min(1.0 - seg_pos) / 0.16).clamp(0.0, 1.0);
        let rhythm = 0.36 + 0.64 * (end_t * end_t * (3.0 - 2.0 * end_t));
        let pressure = 0.68 + 0.32 * f4;
        let v_hit = cross_profile * rhythm * pressure;
        if v_hit > best {
            best = v_hit;
        }
    }
    best
}
