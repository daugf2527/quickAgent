//! Multi-brush concurrent AI reveal & timelapse animation engine for Design Studio.
//!
//! Supports two unified, zero-backlog reveal modes inside a fixed short time window (~0.8-1.5s):
//! 1. **Bitmap Multi-Brush Pixel Reveal**: partitions incoming AI brush strokes spatially across
//!    3-6 concurrent virtual brushes, progressively revealing the true backend-rendered pixels
//!    from the previous canvas snapshot (`old_rgba`) to the new snapshot (`new_rgba`) using
//!    premultiplied-safe radial feathering + a gentle tail-settle pass (zero instant pop, zero
//!    backlog when rapid updates arrive).
//! 2. **Vector Multi-Layer Concurrent Reveal**: schedules newly added vector layers across 2-6
//!    concurrent pen lanes so multiple paths/shapes grow simultaneously with live pen tips.

use super::CachedRasterTexture;
use iced::widget::image;
use rust_design::{DesignDocument, NodeKind, Rgba8, TiledBitmap};
use std::collections::{HashMap, HashSet};

const MAX_REVEAL_PIXELS: u64 = 4096 * 4096;
const TAIL_SETTLE_START: f32 = 0.85;

/// Append incoming AI bitmap strokes into a bounded replay history, uniformly thinning
/// if total exceeds `cap` so every spatial phase of the painting stays represented.
pub fn append_recent_bitmap_strokes(
    buf: &mut Vec<AnimatedBitmapStroke>,
    incoming: &[AnimatedBitmapStroke],
    cap: usize,
) {
    if incoming.is_empty() || cap < 2 {
        return;
    }
    buf.extend(incoming.iter().cloned());
    if buf.len() <= cap {
        return;
    }
    let n = buf.len();
    let last = n - 1;
    let mut keep = vec![false; n];
    for i in 0..cap {
        let idx = (i * last + (cap - 1) / 2) / (cap - 1);
        keep[idx.min(last)] = true;
    }
    let mut idx = 0usize;
    buf.retain(|_| {
        let k = keep[idx];
        idx += 1;
        k
    });
}

#[derive(Debug, Clone)]
pub struct AnimatedBitmapStroke {
    pub layer_id: Option<String>,
    pub points: Vec<[f32; 2]>,
    pub color: Rgba8,
    pub radius: f32,
    pub opacity: f32,
    pub smudge: bool,
    pub erase: bool,
}

#[derive(Debug, Clone)]
pub struct ActiveBrushTip {
    pub lane_idx: usize,
    pub tip: [f32; 2],
    /// Short trailing shimmer behind the live brush tip (in artboard coordinates).
    pub wake: Vec<[f32; 2]>,
    pub color: Rgba8,
    pub radius: f32,
    pub opacity: f32,
    pub smudge: bool,
    pub erase: bool,
}

#[derive(Debug, Clone)]
pub struct PixelRevealLayer {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub old_rgba: Vec<u8>,
    pub new_rgba: Vec<u8>,
    pub display_rgba: Vec<u8>,
    /// Per-pixel reveal factor (`0` = `old_rgba`, `255` = `new_rgba`).
    pub mask: Vec<u8>,
    pub texture: CachedRasterTexture,
    pub dirty: bool,
}

impl PixelRevealLayer {
    /// Build a pixel-reveal buffer spanning the union of `old_bm`, `new_bm`, and any
    /// in-progress `prev_display` (so interrupting an active reveal starts seamlessly
    /// from what is currently visible on screen with zero visual pop).
    pub fn from_bitmaps(
        old_bm: Option<&TiledBitmap>,
        new_bm: Option<&TiledBitmap>,
        prev_display: Option<&PixelRevealLayer>,
    ) -> Option<Self> {
        let old_flat = old_bm.and_then(|b| b.flatten_tight());
        let new_flat = new_bm.and_then(|b| b.flatten_tight());

        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;

        let mut include = |x: i32, y: i32, w: u32, h: u32| {
            if w == 0 || h == 0 {
                return;
            }
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x.saturating_add(w as i32));
            max_y = max_y.max(y.saturating_add(h as i32));
        };

        if let Some((x, y, w, h, _)) = &old_flat {
            include(x.floor() as i32, y.floor() as i32, *w, *h);
        }
        if let Some((x, y, w, h, _)) = &new_flat {
            include(x.floor() as i32, y.floor() as i32, *w, *h);
        }
        if let Some(pd) = prev_display {
            include(pd.origin_x, pd.origin_y, pd.width, pd.height);
        }

        if min_x >= max_x || min_y >= max_y {
            return None;
        }
        let width = (max_x - min_x) as u32;
        let height = (max_y - min_y) as u32;
        if (width as u64) * (height as u64) > MAX_REVEAL_PIXELS {
            return None;
        }

        let byte_len = (width as usize) * (height as usize) * 4;
        let mut old_rgba = vec![0u8; byte_len];
        let mut new_rgba = vec![0u8; byte_len];

        if let Some((x, y, w, h, rgba)) = &old_flat {
            blit_rgba(
                &mut old_rgba,
                min_x,
                min_y,
                width,
                height,
                rgba,
                x.floor() as i32,
                y.floor() as i32,
                *w,
                *h,
            );
        }
        // Preserve whatever was already visible on screen when interrupting an active reveal.
        if let Some(pd) = prev_display {
            blit_rgba(
                &mut old_rgba,
                min_x,
                min_y,
                width,
                height,
                &pd.display_rgba,
                pd.origin_x,
                pd.origin_y,
                pd.width,
                pd.height,
            );
        }
        if let Some((x, y, w, h, rgba)) = &new_flat {
            blit_rgba(
                &mut new_rgba,
                min_x,
                min_y,
                width,
                height,
                rgba,
                x.floor() as i32,
                y.floor() as i32,
                *w,
                *h,
            );
        }

        let display_rgba = old_rgba.clone();
        let mask = vec![0u8; (width as usize) * (height as usize)];
        let texture = CachedRasterTexture {
            x: min_x as f32,
            y: min_y as f32,
            width: width as f32,
            height: height as f32,
            handle: image::Handle::from_rgba(width, height, display_rgba.clone()),
        };

        Some(Self {
            origin_x: min_x,
            origin_y: min_y,
            width,
            height,
            old_rgba,
            new_rgba,
            display_rgba,
            mask,
            texture,
            dirty: false,
        })
    }

    /// Reveal true pixels along the segment `from -> to` using a soft feathered radial stamp.
    pub fn stamp_segment(&mut self, from: [f32; 2], to: [f32; 2], radius: f32) {
        let reveal_r = (radius * 1.45 + 5.0).clamp(6.0, 140.0);
        let dx = to[0] - from[0];
        let dy = to[1] - from[1];
        let dist = dx.hypot(dy);
        let step = (reveal_r * 0.42).max(2.0);
        let steps = ((dist / step).ceil() as usize).max(1);
        for s in 0..=steps {
            let t = if steps == 0 {
                1.0
            } else {
                s as f32 / steps as f32
            };
            let cx = from[0] + dx * t;
            let cy = from[1] + dy * t;
            self.stamp_disc(cx, cy, reveal_r);
        }
    }

    fn stamp_disc(&mut self, cx: f32, cy: f32, radius: f32) {
        let lx = cx - self.origin_x as f32;
        let ly = cy - self.origin_y as f32;
        let x0 = (lx - radius).floor().max(0.0) as i32;
        let y0 = (ly - radius).floor().max(0.0) as i32;
        let x1 = (lx + radius).ceil().min((self.width as i32 - 1) as f32) as i32;
        let y1 = (ly + radius).ceil().min((self.height as i32 - 1) as f32) as i32;
        if x0 > x1 || y0 > y1 {
            return;
        }
        let inner = radius * 0.52;
        let feather = (radius - inner).max(1.0);
        let r_sq = radius * radius;
        let inner_sq = inner * inner;
        let w = self.width as usize;

        for py in y0..=y1 {
            let dy = (py as f32 + 0.5) - ly;
            let dy_sq = dy * dy;
            let row_off = (py as usize) * w;
            for px in x0..=x1 {
                let dx = (px as f32 + 0.5) - lx;
                let d_sq = dx * dx + dy_sq;
                if d_sq >= r_sq {
                    continue;
                }
                let alpha = if d_sq <= inner_sq {
                    255u8
                } else {
                    let u = ((radius - d_sq.sqrt()) / feather).clamp(0.0, 1.0);
                    let smooth = u * u * (3.0 - 2.0 * u);
                    (smooth * 255.0).round() as u8
                };
                let idx = row_off + (px as usize);
                if alpha > self.mask[idx] {
                    self.mask[idx] = alpha;
                    let off = idx * 4;
                    let blended = blend_straight_rgba(
                        [
                            self.old_rgba[off],
                            self.old_rgba[off + 1],
                            self.old_rgba[off + 2],
                            self.old_rgba[off + 3],
                        ],
                        [
                            self.new_rgba[off],
                            self.new_rgba[off + 1],
                            self.new_rgba[off + 2],
                            self.new_rgba[off + 3],
                        ],
                        alpha,
                    );
                    self.display_rgba[off..off + 4].copy_from_slice(&blended);
                    self.dirty = true;
                }
            }
        }
    }

    /// Smoothly lift any remaining unrevealed diff pixels to at least `min_mask` during the
    /// final tail-settle phase so 100% of pixels converge cleanly with zero pop on completion.
    pub fn apply_tail_settle(&mut self, min_mask: u8) {
        if min_mask == 0 {
            return;
        }
        for idx in 0..self.mask.len() {
            if self.mask[idx] >= min_mask {
                continue;
            }
            let off = idx * 4;
            if self.old_rgba[off..off + 4] == self.new_rgba[off..off + 4] {
                self.mask[idx] = 255;
                continue;
            }
            self.mask[idx] = min_mask;
            let blended = blend_straight_rgba(
                [
                    self.old_rgba[off],
                    self.old_rgba[off + 1],
                    self.old_rgba[off + 2],
                    self.old_rgba[off + 3],
                ],
                [
                    self.new_rgba[off],
                    self.new_rgba[off + 1],
                    self.new_rgba[off + 2],
                    self.new_rgba[off + 3],
                ],
                min_mask,
            );
            self.display_rgba[off..off + 4].copy_from_slice(&blended);
            self.dirty = true;
        }
    }

    pub fn flush_texture(&mut self) {
        if self.dirty {
            self.texture.handle =
                image::Handle::from_rgba(self.width, self.height, self.display_rgba.clone());
            self.dirty = false;
        }
    }
}

#[derive(Debug, Clone)]
struct ScheduledBitmapStroke {
    stroke: AnimatedBitmapStroke,
    target_layer_id: String,
    cum_lengths: Vec<f32>,
    total_len: f32,
    start_t: f32,
    end_t: f32,
    stamped_t: f32,
}

impl ScheduledBitmapStroke {
    fn sample_point(&self, t: f32) -> [f32; 2] {
        let pts = &self.stroke.points;
        if pts.is_empty() {
            return [0.0, 0.0];
        }
        if pts.len() == 1 || self.total_len <= 1e-4 {
            return pts[0];
        }
        let target_d = t.clamp(0.0, 1.0) * self.total_len;
        let idx = self
            .cum_lengths
            .partition_point(|&d| d < target_d)
            .clamp(1, pts.len() - 1);
        let d0 = self.cum_lengths[idx - 1];
        let d1 = self.cum_lengths[idx];
        let frac = if (d1 - d0).abs() <= 1e-4 {
            1.0
        } else {
            ((target_d - d0) / (d1 - d0)).clamp(0.0, 1.0)
        };
        let a = pts[idx - 1];
        let b = pts[idx];
        [a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac]
    }

    fn sample_subpath(&self, from_t: f32, to_t: f32) -> Vec<[f32; 2]> {
        let pts = &self.stroke.points;
        if pts.is_empty() {
            return Vec::new();
        }
        let f = from_t.clamp(0.0, 1.0);
        let t = to_t.clamp(f, 1.0);
        if pts.len() == 1 || self.total_len <= 1e-4 {
            return vec![pts[0]];
        }
        let d_start = f * self.total_len;
        let d_end = t * self.total_len;
        let mut out = vec![self.sample_point(f)];
        for i in 1..pts.len() {
            let d = self.cum_lengths[i];
            if d > d_start + 1e-3 && d < d_end - 1e-3 {
                out.push(pts[i]);
            }
        }
        out.push(self.sample_point(t));
        out
    }
}

#[derive(Debug, Clone)]
struct BrushLane {
    lane_idx: usize,
    strokes: Vec<ScheduledBitmapStroke>,
}

#[derive(Debug, Clone)]
pub struct BitmapRevealState {
    pub layers: HashMap<String, PixelRevealLayer>,
    lanes: Vec<BrushLane>,
    pub elapsed: f32,
    pub total_duration: f32,
    pub total_strokes: usize,
}

impl BitmapRevealState {
    pub fn lane_count(&self) -> usize {
        self.lanes.len()
    }

    pub fn progress_fraction(&self) -> f32 {
        if self.total_duration <= 1e-4 {
            1.0
        } else {
            (self.elapsed / self.total_duration).clamp(0.0, 1.0)
        }
    }

    pub fn advance(&mut self, dt: f32) -> bool {
        self.elapsed += dt;
        let elapsed = self.elapsed;
        for lane in &mut self.lanes {
            for st in &mut lane.strokes {
                if elapsed < st.start_t || st.stamped_t >= 1.0 {
                    continue;
                }
                let span = (st.end_t - st.start_t).max(0.005);
                let raw_u = ((elapsed - st.start_t) / span).clamp(0.0, 1.0);
                // Mostly constant hand speed with gentle ease at endpoints.
                let smooth_u = raw_u * raw_u * (3.0 - 2.0 * raw_u);
                let target_t = (0.72 * raw_u + 0.28 * smooth_u).clamp(st.stamped_t, 1.0);
                if let Some(layer) = self.layers.get_mut(&st.target_layer_id) {
                    let seg_pts = st.sample_subpath(st.stamped_t, target_t);
                    if seg_pts.len() == 1 {
                        layer.stamp_segment(seg_pts[0], seg_pts[0], st.stroke.radius);
                    } else {
                        for pair in seg_pts.windows(2) {
                            layer.stamp_segment(pair[0], pair[1], st.stroke.radius);
                        }
                    }
                }
                st.stamped_t = target_t;
            }
        }

        let settle_start = self.total_duration * TAIL_SETTLE_START;
        if elapsed >= settle_start {
            let settle_span = (self.total_duration - settle_start).max(0.01);
            let tail_u = ((elapsed - settle_start) / settle_span).clamp(0.0, 1.0);
            let min_mask = (tail_u * 255.0).round() as u8;
            for layer in self.layers.values_mut() {
                layer.apply_tail_settle(min_mask);
            }
        }

        for layer in self.layers.values_mut() {
            layer.flush_texture();
        }
        elapsed >= self.total_duration
    }

    pub fn active_brush_tips(&self) -> Vec<ActiveBrushTip> {
        let mut tips = Vec::with_capacity(self.lanes.len());
        let elapsed = self.elapsed;
        for lane in &self.lanes {
            let active = lane.strokes.iter().find(|st| {
                elapsed >= st.start_t && elapsed <= st.end_t + 0.045
            });
            let Some(st) = active else {
                continue;
            };
            let t = st.stamped_t.clamp(0.0, 1.0);
            let wake_from = (t - 0.28).max(0.0);
            let wake = st.sample_subpath(wake_from, t);
            let tip = wake
                .last()
                .copied()
                .unwrap_or_else(|| st.sample_point(t));
            tips.push(ActiveBrushTip {
                lane_idx: lane.lane_idx,
                tip,
                wake,
                color: st.stroke.color,
                radius: st.stroke.radius,
                opacity: st.stroke.opacity,
                smudge: st.stroke.smudge,
                erase: st.stroke.erase,
            });
        }
        tips
    }
}

#[derive(Debug, Clone, Copy)]
struct LayerSchedule {
    layer_idx: usize,
    start_t: f32,
    end_t: f32,
}

#[derive(Debug, Clone)]
pub struct DesignRevealAnim {
    /// Count of layers fully revealed so far (kept public for compatibility & status badges).
    pub visible_layers: usize,
    /// Overall reveal progress in `0.0..=1.0`.
    pub layer_progress: f32,
    pub target_layers: usize,
    pub is_replay: bool,
    pub last_tick: std::time::Instant,
    elapsed: f32,
    total_duration: f32,
    concurrent_lanes: usize,
    layer_schedules: Vec<LayerSchedule>,
    pub bitmap: Option<BitmapRevealState>,
}

impl DesignRevealAnim {
    /// Start a concurrent multi-layer vector reveal over `from_layer..target_layers`.
    pub fn start(from_layer: usize, target_layers: usize, is_replay: bool) -> Option<Self> {
        let clamped_from = from_layer.min(target_layers);
        let delta = target_layers.saturating_sub(clamped_from);
        if delta == 0 {
            return None;
        }
        let concurrent_lanes = vector_lane_count(delta);
        let total_duration = vector_window_duration(delta, is_replay);
        let layer_schedules =
            schedule_layer_range(clamped_from, target_layers, 0.0, total_duration, concurrent_lanes);
        Some(Self {
            visible_layers: clamped_from,
            layer_progress: 0.0,
            target_layers,
            is_replay,
            last_tick: std::time::Instant::now(),
            elapsed: 0.0,
            total_duration,
            concurrent_lanes,
            layer_schedules,
            bitmap: None,
        })
    }

    /// Start a multi-brush concurrent pixel-reveal animation from `prev_doc` to `new_doc`,
    /// seamlessly carrying over any in-progress `prev_anim` display pixels so rapid AI updates
    /// never pop or accumulate backlog.
    pub fn start_bitmap_reveal(
        prev_doc: Option<&DesignDocument>,
        new_doc: &DesignDocument,
        prev_anim: Option<&DesignRevealAnim>,
        strokes: Vec<AnimatedBitmapStroke>,
        default_layer_id: Option<&str>,
        is_replay: bool,
    ) -> Option<Self> {
        let strokes: Vec<AnimatedBitmapStroke> = strokes
            .into_iter()
            .filter(|s| !s.points.is_empty())
            .collect();
        if strokes.is_empty() {
            return None;
        }

        let fallback_layer_id = default_layer_id
            .map(str::to_owned)
            .or_else(|| {
                new_doc
                    .layers
                    .iter()
                    .rev()
                    .find(|n| n.is_raster())
                    .map(|n| n.id.clone())
            })
            .unwrap_or_default();

        // Collect all raster layer IDs referenced by strokes or changed between docs.
        let mut target_layer_ids: HashSet<String> = HashSet::new();
        for st in &strokes {
            let lid = st
                .layer_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&fallback_layer_id);
            if !lid.is_empty() {
                target_layer_ids.insert(lid.to_owned());
            }
        }
        for node in &new_doc.layers {
            if !node.is_raster() {
                continue;
            }
            let prev_changed = match prev_doc.and_then(|d| d.find_node(&node.id)) {
                Some(old_node) => old_node.kind != node.kind,
                None => true,
            };
            if prev_changed {
                target_layer_ids.insert(node.id.clone());
            }
        }

        let prev_bitmap_layers = prev_anim.and_then(|a| a.bitmap.as_ref()).map(|b| &b.layers);
        let mut layers: HashMap<String, PixelRevealLayer> = HashMap::new();
        for lid in &target_layer_ids {
            let old_bm = prev_doc
                .and_then(|d| d.find_node(lid))
                .and_then(|n| match &n.kind {
                    NodeKind::Raster { bitmap } => Some(bitmap),
                    _ => None,
                });
            let new_bm = new_doc.find_node(lid).and_then(|n| match &n.kind {
                NodeKind::Raster { bitmap } => Some(bitmap),
                _ => None,
            });
            let prev_disp = prev_bitmap_layers.and_then(|m| m.get(lid));
            if let Some(layer) = PixelRevealLayer::from_bitmaps(old_bm, new_bm, prev_disp) {
                layers.insert(lid.clone(), layer);
            }
        }

        let total_strokes = strokes.len();
        let lane_count = bitmap_lane_count(total_strokes);
        let total_duration = bitmap_window_duration(total_strokes, is_replay);
        let lanes = partition_and_schedule_strokes(
            strokes,
            &fallback_layer_id,
            lane_count,
            total_duration,
        );

        let total_layers = new_doc.layers.len();
        // If new non-raster vector layers were also added in the same sync (or during replay),
        // animate them concurrently within the same fixed short window.
        let prev_layers = prev_doc.map(|d| d.layers.len()).unwrap_or(0);
        let mut layer_schedules = Vec::new();
        if is_replay && total_layers > 1 {
            let vec_indices: Vec<usize> = new_doc
                .layers
                .iter()
                .enumerate()
                .filter(|(_, n)| !layers.contains_key(&n.id))
                .map(|(i, _)| i)
                .collect();
            layer_schedules = schedule_specific_layers(
                &vec_indices,
                0.0,
                total_duration * 0.9,
                vector_lane_count(vec_indices.len().max(1)),
            );
        } else if total_layers > prev_layers {
            let vec_indices: Vec<usize> = (prev_layers..total_layers)
                .filter(|&i| !layers.contains_key(&new_doc.layers[i].id))
                .collect();
            if !vec_indices.is_empty() {
                layer_schedules = schedule_specific_layers(
                    &vec_indices,
                    0.0,
                    total_duration * 0.9,
                    vector_lane_count(vec_indices.len()),
                );
            }
        }

        let visible_layers = if layer_schedules.is_empty() {
            total_layers
        } else {
            total_layers.saturating_sub(layer_schedules.len())
        };

        Some(Self {
            visible_layers,
            layer_progress: 0.0,
            target_layers: total_layers,
            is_replay,
            last_tick: std::time::Instant::now(),
            elapsed: 0.0,
            total_duration,
            concurrent_lanes: lanes.len(),
            layer_schedules,
            bitmap: Some(BitmapRevealState {
                layers,
                lanes,
                elapsed: 0.0,
                total_duration,
                total_strokes,
            }),
        })
    }

    /// Seamlessly extend an active vector reveal when AI adds more layers mid-animation,
    /// preserving in-progress layers and capping the remaining time inside a short window.
    pub fn extend_to(&mut self, new_target: usize) {
        let old_target = self.target_layers;
        self.target_layers = new_target;
        self.layer_schedules.retain(|s| s.layer_idx < new_target);
        if new_target > old_target {
            let added = new_target - old_target;
            let k = vector_lane_count(added);
            let fresh_window = vector_window_duration(added, self.is_replay);
            let start = self.elapsed;
            let end = (start + fresh_window).max(self.total_duration);
            let extra = schedule_layer_range(old_target, new_target, start, end, k);
            self.layer_schedules.extend(extra);
            self.total_duration = self.total_duration.max(end);
            self.concurrent_lanes = self.concurrent_lanes.max(k);
        }
        self.recompute_visible_layers();
    }

    /// Advance the animation by `dt_secs` wall-clock seconds. Returns `true` when finished.
    pub fn advance(&mut self, dt_secs: f32) -> bool {
        let dt = dt_secs.clamp(0.001, 0.085);
        self.elapsed += dt;
        let bitmap_done = match &mut self.bitmap {
            Some(bm) => bm.advance(dt),
            None => true,
        };
        let vector_done = self.layer_schedules.is_empty() || self.elapsed >= self.total_duration;
        self.recompute_visible_layers();
        self.layer_progress = if self.total_duration <= 1e-4 {
            1.0
        } else {
            (self.elapsed / self.total_duration).clamp(0.0, 1.0)
        };
        if bitmap_done && vector_done {
            self.visible_layers = self.target_layers;
            self.layer_progress = 1.0;
            true
        } else {
            false
        }
    }

    fn recompute_visible_layers(&mut self) {
        if self.layer_schedules.is_empty() {
            self.visible_layers = self.target_layers;
            return;
        }
        let not_done = self
            .layer_schedules
            .iter()
            .filter(|s| self.elapsed < s.end_t)
            .count();
        self.visible_layers = self.target_layers.saturating_sub(not_done);
    }

    /// Query vector reveal progress for layer `idx`:
    /// - `None`: layer is fully visible (not part of pending reveal or already completed).
    /// - `Some(0.0)`: layer has not started yet (caller should skip drawing it).
    /// - `Some(p)` (`0.0 < p < 1.0`): layer is actively being drawn at progress `p`.
    pub fn layer_reveal_progress(&self, idx: usize) -> Option<f32> {
        if self.layer_schedules.is_empty() {
            return None;
        }
        let sched = self.layer_schedules.iter().find(|s| s.layer_idx == idx)?;
        if self.elapsed < sched.start_t {
            Some(0.0)
        } else if self.elapsed >= sched.end_t {
            None
        } else {
            let span = (sched.end_t - sched.start_t).max(0.001);
            Some(((self.elapsed - sched.start_t) / span).clamp(0.001, 0.999))
        }
    }

    /// If a raster layer is currently undergoing pixel-reveal, return its live reveal texture.
    pub fn raster_texture_override(&self, layer_id: &str) -> Option<&CachedRasterTexture> {
        self.bitmap
            .as_ref()
            .and_then(|bm| bm.layers.get(layer_id))
            .map(|l| &l.texture)
    }

    pub fn active_brush_tips(&self) -> Vec<ActiveBrushTip> {
        self.bitmap
            .as_ref()
            .map(|bm| bm.active_brush_tips())
            .unwrap_or_default()
    }

    pub fn active_brush_count(&self) -> usize {
        if let Some(bm) = &self.bitmap {
            bm.lane_count().max(1)
        } else {
            self.concurrent_lanes.max(1)
        }
    }

    /// Concise Chinese status badge for the Design Studio toolbar.
    pub fn status_label(&self, doc: &DesignDocument) -> String {
        let brushes = self.active_brush_count();
        if let Some(bm) = &self.bitmap {
            let pct = (bm.progress_fraction() * 100.0).round() as u32;
            if self.is_replay {
                format!("▶ 多笔回放 · {brushes} 支画笔 · {pct}%")
            } else if brushes > 1 {
                format!("✦ AI {brushes} 支画笔并发绘制 · {pct}%")
            } else {
                format!("✦ AI 正在落笔 · {pct}%")
            }
        } else {
            let cur = self.visible_layers.min(self.target_layers);
            let active_name = self
                .layer_schedules
                .iter()
                .find(|s| self.elapsed >= s.start_t && self.elapsed < s.end_t)
                .and_then(|s| doc.layers.get(s.layer_idx))
                .map(|n| n.name.as_str())
                .unwrap_or("");
            if self.is_replay {
                if brushes > 1 {
                    format!("▶ {brushes} 笔并发回放 · {cur}/{} 层", self.target_layers)
                } else if active_name.is_empty() {
                    format!("▶ 正在回放绘制 · {cur}/{} 层", self.target_layers)
                } else {
                    format!("▶ 正在回放 · {cur}/{} · {active_name}", self.target_layers)
                }
            } else if brushes > 1 {
                format!("✦ AI {brushes} 支画笔并发构图 · {cur}/{} 层", self.target_layers)
            } else if active_name.is_empty() {
                format!("✦ AI 正在绘制 · {cur}/{} 层", self.target_layers)
            } else {
                format!("✦ AI 绘制 · {cur}/{} · {active_name}", self.target_layers)
            }
        }
    }
}

fn bitmap_lane_count(stroke_count: usize) -> usize {
    match stroke_count {
        0 | 1 => 1,
        2..=4 => stroke_count.min(3),
        5..=14 => 3,
        15..=35 => 4,
        36..=80 => 5,
        _ => 6,
    }
}

fn bitmap_window_duration(stroke_count: usize, is_replay: bool) -> f32 {
    let live = match stroke_count {
        0 | 1 => 0.45,
        2..=6 => 0.80,
        7..=30 => 0.85 + ((stroke_count - 6) as f32 / 24.0) * 0.30,
        31..=120 => 1.15 + ((stroke_count - 30) as f32 / 90.0) * 0.25,
        _ => 1.45,
    };
    if is_replay {
        (live * 1.65).clamp(1.20, 2.80)
    } else {
        live
    }
}

fn vector_lane_count(delta: usize) -> usize {
    match delta {
        0..=2 => 1,
        3 => 2,
        4..=8 => 3,
        9..=20 => 4,
        21..=45 => 5,
        _ => 6,
    }
}

fn vector_window_duration(delta: usize, is_replay: bool) -> f32 {
    if is_replay {
        match delta {
            0..=2 => 0.70,
            3..=6 => 1.25,
            7..=18 => 1.90,
            19..=45 => 2.60,
            _ => 3.40,
        }
    } else {
        match delta {
            0 | 1 => 0.32,
            2..=4 => 0.65,
            5..=14 => 0.92,
            15..=35 => 1.18,
            _ => 1.42,
        }
    }
}

fn schedule_layer_range(
    from_layer: usize,
    target_layers: usize,
    start_time: f32,
    end_time: f32,
    lanes: usize,
) -> Vec<LayerSchedule> {
    let indices: Vec<usize> = (from_layer..target_layers).collect();
    schedule_specific_layers(&indices, start_time, end_time, lanes)
}

fn schedule_specific_layers(
    indices: &[usize],
    start_time: f32,
    end_time: f32,
    lanes: usize,
) -> Vec<LayerSchedule> {
    if indices.is_empty() {
        return Vec::new();
    }
    let k = lanes.clamp(1, indices.len());
    let span = (end_time - start_time).max(0.08);
    let mut lane_buckets: Vec<Vec<usize>> = vec![Vec::new(); k];
    for (pos, &layer_idx) in indices.iter().enumerate() {
        lane_buckets[pos % k].push(layer_idx);
    }

    let mut out = Vec::with_capacity(indices.len());
    for (lane_i, bucket) in lane_buckets.into_iter().enumerate() {
        if bucket.is_empty() {
            continue;
        }
        let stagger = if k > 1 {
            (lane_i as f32 / k as f32) * (span * 0.16)
        } else {
            0.0
        };
        let lane_start = start_time + stagger;
        let lane_span = (end_time - lane_start).max(0.05);
        let count = bucket.len() as f32;
        let per = lane_span / count;
        for (slot, layer_idx) in bucket.into_iter().enumerate() {
            let s = lane_start + slot as f32 * per;
            // Subtle overlap inside a lane keeps continuous flow without gaps.
            let e = (s + per * 1.12).min(end_time);
            out.push(LayerSchedule {
                layer_idx,
                start_t: s,
                end_t: e.max(s + 0.02),
            });
        }
    }
    out.sort_by_key(|s| s.layer_idx);
    out
}

fn partition_and_schedule_strokes(
    strokes: Vec<AnimatedBitmapStroke>,
    fallback_layer_id: &str,
    lane_count: usize,
    total_duration: f32,
) -> Vec<BrushLane> {
    let n = strokes.len();
    let k = lane_count.clamp(1, n.max(1));

    // Compute per-stroke centroid & cumulative arc length.
    struct Meta {
        orig_idx: usize,
        stroke: AnimatedBitmapStroke,
        target_layer_id: String,
        cx: f32,
        cy: f32,
        cum_lengths: Vec<f32>,
        total_len: f32,
    }

    let mut metas: Vec<Meta> = Vec::with_capacity(n);
    let mut sum_x = 0.0f32;
    let mut sum_y = 0.0f32;
    for (orig_idx, stroke) in strokes.into_iter().enumerate() {
        let target_layer_id = stroke
            .layer_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_layer_id)
            .to_owned();
        let (cum_lengths, total_len) = compute_cum_lengths(&stroke.points);
        let (cx, cy) = stroke_centroid(&stroke.points);
        sum_x += cx;
        sum_y += cy;
        metas.push(Meta {
            orig_idx,
            stroke,
            target_layer_id,
            cx,
            cy,
            cum_lengths,
            total_len,
        });
    }

    let mean_x = if n > 0 { sum_x / n as f32 } else { 0.0 };
    let mean_y = if n > 0 { sum_y / n as f32 } else { 0.0 };

    // Sort spatially by (layer_id, polar angle around overall centroid) so each virtual brush
    // owns a coherent region of the canvas (e.g. top-right background vs. bottom shadow).
    metas.sort_by(|a, b| {
        a.target_layer_id.cmp(&b.target_layer_id).then_with(|| {
            let ang_a = (a.cy - mean_y).atan2(a.cx - mean_x);
            let ang_b = (b.cy - mean_y).atan2(b.cx - mean_x);
            ang_a.total_cmp(&ang_b).then_with(|| a.orig_idx.cmp(&b.orig_idx))
        })
    });

    // Slice into `k` balanced spatial buckets, then restore original painting order per bucket.
    let active_window = (total_duration * TAIL_SETTLE_START).max(0.15);
    let mut lanes = Vec::with_capacity(k);
    let mut iter = metas.into_iter();
    for lane_idx in 0..k {
        let base = n / k;
        let rem = n % k;
        let take_n = base + usize::from(lane_idx < rem);
        let mut bucket: Vec<Meta> = iter.by_ref().take(take_n).collect();
        if bucket.is_empty() {
            continue;
        }
        bucket.sort_by_key(|m| m.orig_idx);

        // Stagger lane starts slightly so brushes feel organic rather than robotic.
        let lane_start = if k > 1 {
            ((lane_idx as f32 * 0.042).min(0.16)) * active_window
        } else {
            0.0
        };
        let lane_end = active_window;
        let lane_span = (lane_end - lane_start).max(0.08);
        let total_weight: f32 = bucket.iter().map(|m| m.total_len.max(28.0)).sum();

        let mut cursor_t = lane_start;
        let mut scheduled = Vec::with_capacity(bucket.len());
        for m in bucket {
            let weight = m.total_len.max(28.0);
            let dur = (lane_span * (weight / total_weight.max(1.0))).max(0.015);
            let end_t = (cursor_t + dur).min(lane_end);
            scheduled.push(ScheduledBitmapStroke {
                stroke: m.stroke,
                target_layer_id: m.target_layer_id,
                cum_lengths: m.cum_lengths,
                total_len: m.total_len,
                start_t: cursor_t,
                end_t: end_t.max(cursor_t + 0.008),
                stamped_t: 0.0,
            });
            cursor_t = end_t;
        }
        lanes.push(BrushLane {
            lane_idx,
            strokes: scheduled,
        });
    }
    lanes
}

fn compute_cum_lengths(pts: &[[f32; 2]]) -> (Vec<f32>, f32) {
    let mut cum = Vec::with_capacity(pts.len());
    let mut total = 0.0f32;
    for (i, pt) in pts.iter().enumerate() {
        if i > 0 {
            let prev = pts[i - 1];
            total += (pt[0] - prev[0]).hypot(pt[1] - prev[1]);
        }
        cum.push(total);
    }
    (cum, total)
}

fn stroke_centroid(pts: &[[f32; 2]]) -> (f32, f32) {
    if pts.is_empty() {
        return (0.0, 0.0);
    }
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;
    for p in pts {
        sx += p[0];
        sy += p[1];
    }
    let inv = 1.0 / pts.len() as f32;
    (sx * inv, sy * inv)
}

#[allow(clippy::too_many_arguments)]
fn blit_rgba(
    dst: &mut [u8],
    dst_ox: i32,
    dst_oy: i32,
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    src_ox: i32,
    src_oy: i32,
    src_w: u32,
    src_h: u32,
) {
    let x_start = dst_ox.max(src_ox);
    let y_start = dst_oy.max(src_oy);
    let x_end = (dst_ox + dst_w as i32).min(src_ox + src_w as i32);
    let y_end = (dst_oy + dst_h as i32).min(src_oy + src_h as i32);
    if x_start >= x_end || y_start >= y_end {
        return;
    }
    let copy_px = (x_end - x_start) as usize;
    let copy_bytes = copy_px * 4;
    for y in y_start..y_end {
        let sy = (y - src_oy) as usize;
        let sx = (x_start - src_ox) as usize;
        let dy = (y - dst_oy) as usize;
        let dx = (x_start - dst_ox) as usize;
        let src_off = (sy * src_w as usize + sx) * 4;
        let dst_off = (dy * dst_w as usize + dx) * 4;
        dst[dst_off..dst_off + copy_bytes].copy_from_slice(&src[src_off..src_off + copy_bytes]);
    }
}

/// Premultiplied-aware linear interpolation between two straight-RGBA8 pixels so revealing
/// over transparent regions or erasing to transparent produces zero dark fringe artifacts.
#[inline]
fn blend_straight_rgba(old: [u8; 4], new: [u8; 4], t_u8: u8) -> [u8; 4] {
    if t_u8 == 0 {
        return old;
    }
    if t_u8 == 255 {
        return new;
    }
    let t = t_u8 as u32;
    let inv = 255 - t;
    let oa = old[3] as u32;
    let na = new[3] as u32;
    let out_a = (oa * inv + na * t + 127) / 255;
    if out_a == 0 {
        return [0, 0, 0, 0];
    }
    let mix_c = |oc: u8, nc: u8| -> u8 {
        let p_old = oc as u32 * oa;
        let p_new = nc as u32 * na;
        let premul = (p_old * inv + p_new * t + 127) / 255;
        ((premul + out_a / 2) / out_a).min(255) as u8
    };
    [
        mix_c(old[0], new[0]),
        mix_c(old[1], new[1]),
        mix_c(old[2], new[2]),
        out_a.min(255) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_design::{BrushPresetId, DesignNode, DesignTemplate};

    fn make_stroke(layer_id: &str, pts: Vec<[f32; 2]>, radius: f32) -> AnimatedBitmapStroke {
        AnimatedBitmapStroke {
            layer_id: Some(layer_id.to_owned()),
            points: pts,
            color: Rgba8::rgb(40, 44, 52),
            radius,
            opacity: 0.9,
            smudge: false,
            erase: false,
        }
    }

    #[test]
    fn spatial_partition_assigns_multiple_lanes_and_preserves_order() {
        let mut doc = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        let mut bm = TiledBitmap::new();
        let settings = BrushPresetId::InkPen.default_settings();
        let mut strokes = Vec::new();
        // Paint 40 strokes distributed across 4 quadrants.
        let coords = [
            [80.0, 80.0],
            [420.0, 80.0],
            [420.0, 420.0],
            [80.0, 420.0],
        ];
        for i in 0..40 {
            let base = coords[i % 4];
            let pts = vec![
                [base[0] + (i as f32) * 0.5, base[1]],
                [base[0] + 40.0, base[1] + 20.0],
            ];
            bm.stroke_path_with_brush(&pts, &settings, Rgba8::rgb(25, 25, 30), false);
            strokes.push(make_stroke("layer-r", pts, 8.0));
        }
        let mut node = DesignNode::new("AI 示范层", NodeKind::Raster { bitmap: bm });
        node.id = "layer-r".into();
        doc.layers.push(node);

        let anim = DesignRevealAnim::start_bitmap_reveal(
            None,
            &doc,
            None,
            strokes,
            Some("layer-r"),
            false,
        )
        .expect("bitmap reveal should start");

        assert!(
            (4..=6).contains(&anim.active_brush_count()),
            "40 strokes should spawn 4..=6 concurrent brushes, got {}",
            anim.active_brush_count()
        );
        let bm_state = anim.bitmap.as_ref().unwrap();
        assert!(
            bm_state.total_duration <= 1.50,
            "live bitmap reveal must fit fixed short window, got {}",
            bm_state.total_duration
        );
    }

    #[test]
    fn pixel_reveal_starts_from_old_grows_incrementally_and_converges() {
        let mut old_doc = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        let mut old_bm = TiledBitmap::new();
        let settings = BrushPresetId::InkPen.default_settings();
        old_bm.stroke_path_with_brush(&[[40.0, 40.0], [80.0, 40.0]], &settings, Rgba8::rgb(20, 120, 200), false);
        let mut old_node = DesignNode::new("Raster", NodeKind::Raster { bitmap: old_bm.clone() });
        old_node.id = "r1".into();
        old_doc.layers.push(old_node);

        let mut new_doc = old_doc.clone();
        if let NodeKind::Raster { bitmap } = &mut new_doc.layers.last_mut().unwrap().kind {
            bitmap.stroke_path_with_brush(
                &[[100.0, 100.0], [220.0, 100.0]],
                &settings,
                Rgba8::rgb(220, 40, 40),
                false,
            );
            bitmap.stroke_path_with_brush(
                &[[100.0, 320.0], [220.0, 320.0]],
                &settings,
                Rgba8::rgb(30, 180, 90),
                false,
            );
        }

        let strokes = vec![
            make_stroke("r1", vec![[100.0, 100.0], [220.0, 100.0]], 8.0),
            make_stroke("r1", vec![[100.0, 320.0], [220.0, 320.0]], 8.0),
        ];

        let mut anim = DesignRevealAnim::start_bitmap_reveal(
            Some(&old_doc),
            &new_doc,
            None,
            strokes,
            Some("r1"),
            false,
        )
        .expect("bitmap reveal should initialize");

        // At t = 0, display_rgba must equal old_rgba (no instant pop!).
        {
            let layer = &anim.bitmap.as_ref().unwrap().layers["r1"];
            assert_eq!(layer.display_rgba, layer.old_rgba);
            assert_ne!(layer.old_rgba, layer.new_rgba);
        }

        // Advance halfway: some new pixels are revealed and active brush tips are present.
        let mut mid_tips = 0usize;
        for _ in 0..10 {
            let done = anim.advance(0.04);
            mid_tips = mid_tips.max(anim.active_brush_tips().len());
            if done {
                break;
            }
        }
        assert!(mid_tips >= 2, "2 strokes should animate with 2 concurrent tips, got {mid_tips}");
        {
            let layer = &anim.bitmap.as_ref().unwrap().layers["r1"];
            assert_ne!(layer.display_rgba, layer.old_rgba, "mid-reveal should reveal pixels");
        }

        // Advance to completion: display_rgba must match new_rgba 100%.
        let mut finished = false;
        for _ in 0..40 {
            if anim.advance(0.05) {
                finished = true;
                break;
            }
        }
        assert!(finished, "reveal must finish within fixed short window");
        let layer = &anim.bitmap.as_ref().unwrap().layers["r1"];
        assert_eq!(layer.display_rgba, layer.new_rgba);
    }

    #[test]
    fn interrupting_bitmap_reveal_preserves_visible_frame_with_zero_pop() {
        let mut doc1 = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        let settings = BrushPresetId::InkPen.default_settings();
        let mut bm1 = TiledBitmap::new();
        bm1.stroke_path_with_brush(&[[40.0, 40.0], [200.0, 40.0]], &settings, Rgba8::rgb(200, 30, 30), false);
        let mut node1 = DesignNode::new("R", NodeKind::Raster { bitmap: bm1 });
        node1.id = "r1".into();
        doc1.layers.push(node1);

        let mut anim1 = DesignRevealAnim::start_bitmap_reveal(
            None,
            &doc1,
            None,
            vec![make_stroke("r1", vec![[40.0, 40.0], [200.0, 40.0]], 8.0)],
            Some("r1"),
            false,
        )
        .unwrap();
        anim1.advance(0.15);
        let snapshot_before_interrupt = anim1.bitmap.as_ref().unwrap().layers["r1"]
            .display_rgba
            .clone();

        let mut doc2 = doc1.clone();
        if let NodeKind::Raster { bitmap } = &mut doc2.layers.last_mut().unwrap().kind {
            bitmap.stroke_path_with_brush(&[[40.0, 200.0], [200.0, 200.0]], &settings, Rgba8::rgb(30, 30, 200), false);
        }
        let mut anim2 = DesignRevealAnim::start_bitmap_reveal(
            Some(&doc1),
            &doc2,
            Some(&anim1),
            vec![make_stroke("r1", vec![[40.0, 200.0], [200.0, 200.0]], 8.0)],
            Some("r1"),
            false,
        )
        .unwrap();
        // Starting frame of batch 2 must include batch 1's visible pixels (not pop to 100% of doc1).
        let layer2 = &anim2.bitmap.as_ref().unwrap().layers["r1"];
        assert_ne!(layer2.old_rgba, layer2.new_rgba);
        // After finishing batch 2, both batch 1's remaining pixels and batch 2's pixels are 100% converged.
        let mut done = false;
        for _ in 0..40 {
            if anim2.advance(0.05) {
                done = true;
                break;
            }
        }
        assert!(done);
        let final_layer2 = &anim2.bitmap.as_ref().unwrap().layers["r1"];
        assert_eq!(final_layer2.display_rgba, final_layer2.new_rgba);
        assert_ne!(snapshot_before_interrupt, final_layer2.new_rgba);
    }

    #[test]
    fn vector_concurrent_reveal_animates_multiple_layers_simultaneously_within_short_window() {
        let mut anim = DesignRevealAnim::start(0, 12, false).expect("vector reveal should start");
        assert!(anim.active_brush_count() >= 3);
        assert!(anim.total_duration <= 1.45);
        anim.advance(0.25);
        let active_now = (0..12)
            .filter(|&i| matches!(anim.layer_reveal_progress(i), Some(p) if p > 0.0 && p < 1.0))
            .count();
        assert!(
            active_now >= 2,
            "multiple vector layers should grow concurrently, got {active_now}"
        );
        // Extending mid-animation keeps target updated and finishes cleanly.
        anim.extend_to(16);
        assert_eq!(anim.target_layers, 16);
        let mut finished = false;
        for _ in 0..60 {
            if anim.advance(0.05) {
                finished = true;
                break;
            }
        }
        assert!(finished);
        assert_eq!(anim.visible_layers, 16);
    }
}
