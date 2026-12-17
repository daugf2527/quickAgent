//! Smooth block-by-block dissolve & layer reveal animation for Design Studio.
//!
//! Instead of distracting fake flying brush cursors, newly rendered art blocks
//! (regions, hatching, shadow masses, lighting layers) smoothly cross-fade from
//! the previous canvas snapshot (`old_rgba`) to the new snapshot (`new_rgba`)
//! over a brief ~0.45s ease-out window — zero violent pop, zero backlog.

use super::CachedRasterTexture;
use iced::widget::image;
use rust_design::{DesignDocument, NodeKind, TiledBitmap};
use std::collections::HashMap;

const MAX_REVEAL_PIXELS: u64 = 4096 * 4096;

#[derive(Debug, Clone)]
pub struct PixelRevealLayer {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub old_rgba: Vec<u8>,
    pub new_rgba: Vec<u8>,
    pub display_rgba: Vec<u8>,
    pub changed_bounds: Option<[f32; 4]>,
    pub texture: CachedRasterTexture,
}

impl PixelRevealLayer {
    /// Build a cross-fade buffer spanning the union of `old_bm`, `new_bm`, and any
    /// in-progress `prev_display` so interrupting an active dissolve starts seamlessly
    /// from the currently displayed pixels with zero pop.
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

        let mut ch_min_x = u32::MAX;
        let mut ch_min_y = u32::MAX;
        let mut ch_max_x = 0u32;
        let mut ch_max_y = 0u32;
        for y in 0..height {
            let row_off = (y as usize) * (width as usize) * 4;
            for x in 0..width {
                let i = row_off + (x as usize) * 4;
                if old_rgba[i..i + 4] != new_rgba[i..i + 4] {
                    ch_min_x = ch_min_x.min(x);
                    ch_min_y = ch_min_y.min(y);
                    ch_max_x = ch_max_x.max(x);
                    ch_max_y = ch_max_y.max(y);
                }
            }
        }
        if ch_min_x > ch_max_x || ch_min_y > ch_max_y {
            return None;
        }
        let changed_bounds = Some([
            (min_x + ch_min_x as i32) as f32,
            (min_y + ch_min_y as i32) as f32,
            (ch_max_x - ch_min_x + 1) as f32,
            (ch_max_y - ch_min_y + 1) as f32,
        ]);

        let display_rgba = old_rgba.clone();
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
            changed_bounds,
            texture,
        })
    }

    /// Blend `old_rgba` -> `new_rgba` in premultiplied alpha space at `t` (`0.0..=1.0`).
    pub fn apply_blend(&mut self, t: f32) {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        for i in (0..self.display_rgba.len()).step_by(4) {
            let or = self.old_rgba[i];
            let og = self.old_rgba[i + 1];
            let ob = self.old_rgba[i + 2];
            let oa = self.old_rgba[i + 3];
            let nr = self.new_rgba[i];
            let ng = self.new_rgba[i + 1];
            let nb = self.new_rgba[i + 2];
            let na = self.new_rgba[i + 3];
            if or == nr && og == ng && ob == nb && oa == na {
                continue;
            }
            let oa_f = oa as f32 / 255.0;
            let na_f = na as f32 / 255.0;
            let out_a = oa_f * inv + na_f * t;
            if out_a <= 1e-4 {
                self.display_rgba[i] = 0;
                self.display_rgba[i + 1] = 0;
                self.display_rgba[i + 2] = 0;
                self.display_rgba[i + 3] = 0;
            } else {
                let pr = (or as f32 * oa_f) * inv + (nr as f32 * na_f) * t;
                let pg = (og as f32 * oa_f) * inv + (ng as f32 * na_f) * t;
                let pb = (ob as f32 * oa_f) * inv + (nb as f32 * na_f) * t;
                self.display_rgba[i] = (pr / out_a).round().clamp(0.0, 255.0) as u8;
                self.display_rgba[i + 1] = (pg / out_a).round().clamp(0.0, 255.0) as u8;
                self.display_rgba[i + 2] = (pb / out_a).round().clamp(0.0, 255.0) as u8;
                self.display_rgba[i + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        self.texture.handle =
            image::Handle::from_rgba(self.width, self.height, self.display_rgba.clone());
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_rgba(
    dst: &mut [u8],
    dst_x: i32,
    dst_y: i32,
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    src_x: i32,
    src_y: i32,
    src_w: u32,
    src_h: u32,
) {
    let x0 = dst_x.max(src_x);
    let y0 = dst_y.max(src_y);
    let x1 = (dst_x + dst_w as i32).min(src_x + src_w as i32);
    let y1 = (dst_y + dst_h as i32).min(src_y + src_h as i32);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let copy_cols = (x1 - x0) as usize * 4;
    for y in y0..y1 {
        let dy = (y - dst_y) as usize;
        let dx = (x0 - dst_x) as usize;
        let sy = (y - src_y) as usize;
        let sx = (x0 - src_x) as usize;
        let dst_off = (dy * dst_w as usize + dx) * 4;
        let src_off = (sy * src_w as usize + sx) * 4;
        dst[dst_off..dst_off + copy_cols].copy_from_slice(&src[src_off..src_off + copy_cols]);
    }
}

#[derive(Debug, Clone)]
pub struct BlockDissolveState {
    pub layers: HashMap<String, PixelRevealLayer>,
    pub changed_bounds: Option<[f32; 4]>,
    pub note: Option<String>,
    pub elapsed_s: f32,
    pub duration_s: f32,
}

impl BlockDissolveState {
    pub fn tick(&mut self, dt_s: f32) -> bool {
        self.elapsed_s = (self.elapsed_s + dt_s.max(0.008)).min(self.duration_s);
        let lin = (self.elapsed_s / self.duration_s.max(0.05)).clamp(0.0, 1.0);
        // Smooth cubic ease-out so newly painted blocks emerge gently like pigment settling on paper.
        let eased = 1.0 - (1.0 - lin).powi(3);
        for layer in self.layers.values_mut() {
            layer.apply_blend(eased);
        }
        lin >= 1.0
    }
}

/// Smooth block-dissolve & layer-by-layer reveal animation state.
#[derive(Debug, Clone)]
pub struct DesignRevealAnim {
    pub visible_layers: usize,
    pub target_layers: usize,
    pub elapsed_s: f32,
    pub duration_s: f32,
    pub is_replay: bool,
    pub dissolve: Option<BlockDissolveState>,
}

impl DesignRevealAnim {
    /// Start a smooth dissolve for any raster layer(s) that changed between `prev_doc` and `new_doc`.
    pub fn start_block_dissolve(
        prev_doc: Option<&DesignDocument>,
        new_doc: &DesignDocument,
        prev_anim: Option<&DesignRevealAnim>,
        is_replay: bool,
        note: Option<String>,
    ) -> Option<Self> {
        let mut layers = HashMap::new();
        let mut union_changed: Option<[f32; 4]> = None;
        for node in &new_doc.layers {
            let NodeKind::Raster { bitmap: new_bm } = &node.kind else {
                continue;
            };
            let old_bm = if is_replay {
                None
            } else {
                prev_doc.and_then(|d| {
                    d.find_node(&node.id).and_then(|n| match &n.kind {
                        NodeKind::Raster { bitmap } => Some(bitmap),
                        _ => None,
                    })
                })
            };
            let prev_display = if is_replay {
                None
            } else {
                prev_anim
                    .and_then(|a| a.dissolve.as_ref())
                    .and_then(|d| d.layers.get(&node.id))
            };
            if let Some(layer) = PixelRevealLayer::from_bitmaps(old_bm, Some(new_bm), prev_display) {
                if let Some(cb) = layer.changed_bounds {
                    union_changed = match union_changed {
                        None => Some(cb),
                        Some([ax, ay, aw, ah]) => {
                            let x0 = ax.min(cb[0]);
                            let y0 = ay.min(cb[1]);
                            let x1 = (ax + aw).max(cb[0] + cb[2]);
                            let y1 = (ay + ah).max(cb[1] + cb[3]);
                            Some([x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)])
                        }
                    };
                }
                layers.insert(node.id.clone(), layer);
            }
        }
        if layers.is_empty() {
            return None;
        }
        let clean_note = note
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let duration_s = if is_replay {
            0.72
        } else if clean_note.is_some() {
            0.75
        } else {
            0.48
        };
        let total = new_doc.layers.len();
        Some(Self {
            visible_layers: total,
            target_layers: total,
            elapsed_s: 0.0,
            duration_s,
            is_replay,
            dissolve: Some(BlockDissolveState {
                layers,
                changed_bounds: union_changed,
                note: clean_note,
                elapsed_s: 0.0,
                duration_s,
            }),
        })
    }

    /// Start a smooth staggered fade-in for newly added vector/mixed layers.
    pub fn start(start_layers: usize, target_layers: usize, is_replay: bool) -> Option<Self> {
        if target_layers == 0 || start_layers >= target_layers {
            return None;
        }
        let count = target_layers - start_layers;
        let duration_s = if is_replay {
            (count as f32 * 0.22).clamp(0.55, 2.2)
        } else {
            (count as f32 * 0.16).clamp(0.38, 1.1)
        };
        Some(Self {
            visible_layers: start_layers,
            target_layers,
            elapsed_s: 0.0,
            duration_s,
            is_replay,
            dissolve: None,
        })
    }

    pub fn extend_to(&mut self, new_target: usize) {
        if new_target > self.target_layers {
            self.target_layers = new_target;
            self.duration_s = (self.elapsed_s + 0.45).min(1.6);
        }
    }

    /// Advance animation by ~33ms (30fps); returns `true` when finished.
    pub fn tick(&mut self) -> bool {
        let dt_s = 1.0 / 30.0;
        if let Some(dissolve) = &mut self.dissolve {
            return dissolve.tick(dt_s);
        }
        self.elapsed_s = (self.elapsed_s + dt_s).min(self.duration_s);
        let frac = (self.elapsed_s / self.duration_s.max(0.05)).clamp(0.0, 1.0);
        frac >= 1.0
    }

    /// Returns `Some(progress)` (`0.0` = hidden, `0.0..1.0` = smoothly fading in) or `None` (fully visible).
    pub fn layer_reveal_progress(&self, idx: usize) -> Option<f32> {
        if self.dissolve.is_some() || idx < self.visible_layers {
            return None;
        }
        if idx >= self.target_layers {
            return Some(0.0);
        }
        let count = (self.target_layers - self.visible_layers).max(1) as f32;
        let rel = (idx - self.visible_layers) as f32;
        let global = (self.elapsed_s / self.duration_s.max(0.05)).clamp(0.0, 1.0);
        let span = 1.0 / (count * 0.65 + 0.35);
        let start = (rel / count) * (1.0 - span);
        let local = ((global - start) / span.max(0.1)).clamp(0.0, 1.0);
        if local >= 1.0 {
            None
        } else {
            Some(1.0 - (1.0 - local).powi(2))
        }
    }

    pub fn raster_texture_override(&self, layer_id: &str) -> Option<&CachedRasterTexture> {
        self.dissolve
            .as_ref()
            .and_then(|d| d.layers.get(layer_id))
            .map(|l| &l.texture)
    }

    /// Returns `(changed_bounds, narration_label, fade_alpha)` while a block is dissolving in,
    /// so the canvas can highlight the exact block being painted and display its art explanation.
    pub fn active_block_callout(&self) -> Option<([f32; 4], Option<&str>, f32)> {
        let d = self.dissolve.as_ref()?;
        if self.is_replay {
            return None;
        }
        let bounds = d.changed_bounds?;
        let t = (d.elapsed_s / d.duration_s.max(0.05)).clamp(0.0, 1.0);
        // Stay clearly readable through 70% of the dissolve, then gently fade out.
        let alpha = if t < 0.7 {
            1.0
        } else {
            (1.0 - (t - 0.7) / 0.3).clamp(0.0, 1.0)
        };
        if alpha <= 0.02 {
            return None;
        }
        Some((bounds, d.note.as_deref(), alpha))
    }

    pub fn status_label(&self, doc: &DesignDocument) -> String {
        if let Some(d) = &self.dissolve {
            let pct = ((d.elapsed_s / d.duration_s.max(0.05)) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u32;
            if self.is_replay {
                format!("正在柔和显影图层… {pct}%")
            } else if let Some(note) = &d.note {
                format!("正在显影：{note} ({pct}%)")
            } else {
                format!("正在显影新块面… {pct}%")
            }
        } else {
            let total = doc.layers.len().max(self.target_layers).max(1);
            let done = (self.visible_layers
                + ((self.target_layers - self.visible_layers) as f32
                    * (self.elapsed_s / self.duration_s.max(0.05)).clamp(0.0, 1.0))
                    .round() as usize)
                .min(total);
            if self.is_replay {
                format!("正在回放图层 · {done}/{total} 层")
            } else {
                format!("AI 正在更新画布 · {done}/{total} 层")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_design::{DesignNode, DesignTemplate, Rgba8};

    #[test]
    fn block_dissolve_crossfades_changed_raster_pixels_and_preserves_mid_frame_on_interrupt() {
        let mut doc1 = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        let mut bm1 = TiledBitmap::new();
        bm1.stroke_segment([40.0, 40.0], [120.0, 40.0], 14.0, 0.9, Rgba8::rgb(40, 40, 40), false);
        let mut node1 = DesignNode::new("块面层", NodeKind::Raster { bitmap: bm1 });
        node1.id = "r1".into();
        doc1.layers.push(node1);

        let mut anim1 = DesignRevealAnim::start_block_dissolve(
            None,
            &doc1,
            None,
            false,
            Some("铺测试暗部块面".into()),
        )
        .expect("initial block dissolve should start");
        assert!(anim1.dissolve.is_some());
        assert!(anim1.raster_texture_override("r1").is_some());
        // Advance halfway
        for _ in 0..7 {
            let _ = anim1.tick();
        }
        let mid_alpha_max = anim1.dissolve.as_ref().unwrap().layers["r1"]
            .display_rgba
            .chunks_exact(4)
            .map(|p| p[3])
            .max()
            .unwrap_or(0);
        assert!(mid_alpha_max > 20 && mid_alpha_max < 255, "mid-dissolve should be partially revealed: {mid_alpha_max}");

        // Interrupt with a second block update -> starts from visible mid-frame with zero pop
        let mut doc2 = doc1.clone();
        if let NodeKind::Raster { bitmap } = &mut doc2.layers[0].kind {
            bitmap.stroke_segment([200.0, 200.0], [280.0, 200.0], 14.0, 0.9, Rgba8::rgb(20, 20, 20), false);
        }
        let mut anim2 = DesignRevealAnim::start_block_dissolve(
            Some(&doc1),
            &doc2,
            Some(&anim1),
            false,
            None,
        )
        .expect("second block dissolve should start");
        let start_alpha_max = anim2.dissolve.as_ref().unwrap().layers["r1"]
            .display_rgba
            .chunks_exact(4)
            .map(|p| p[3])
            .max()
            .unwrap_or(0);
        assert_eq!(start_alpha_max, mid_alpha_max, "interrupting dissolve must preserve current visible frame");

        // Tick to completion
        let mut finished = false;
        for _ in 0..30 {
            if anim2.tick() {
                finished = true;
                break;
            }
        }
        assert!(finished, "block dissolve must complete cleanly within 1s");
    }
}
