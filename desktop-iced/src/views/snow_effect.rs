//! Dynamic winter snow effect: drifting parallax snowflakes, 1D heightfield snowdrift
//! accumulating along the composer top edge, and cached fractal frost crystals tucked
//! into the composer's four rounded corners.
//!
//! All effect layers are strictly non-interactive (100% mouse/keyboard pass-through)
//! and cross-platform (`wgpu` + `tiny-skia` software fallback).

mod surface;

use crate::state::Message;
use crate::theme::{Palette, flat_button, rgba};
use crate::views::ui_font;
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::overlay;
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::widget::canvas::{self, Canvas, Frame, Geometry, LineCap, Path, Stroke};
use iced::widget::{button, container, image, row, text};
use iced::{
    Alignment, Color, Element, Event, Length, Padding, Point, Radians, Rectangle, Renderer, Size,
    Theme, Vector, mouse,
};
use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

const FLAKE_COUNT: usize = 88;
const DRIFT_BUCKETS: usize = 128;
const MAX_DRIFT_HEIGHT: f32 = 16.5;

#[derive(Clone, Debug)]
struct SnowFlake {
    x: f32,
    y: f32,
    size: f32,
    speed_y: f32,
    wind_factor: f32,
    sway_amp: f32,
    sway_freq: f32,
    phase: f32,
    rot: f32,
    rot_speed: f32,
    twinkle_freq: f32,
    alpha: f32,
    sprite_idx: u8,
    layer: u8,
}

#[derive(Debug)]
pub struct SnowState {
    pub enabled: bool,
    pub elapsed: f32,
    pub frost_progress: f32,
    growth_stage: u8,
    active_dark: bool,
    flakes: Vec<SnowFlake>,
    drift: [f32; DRIFT_BUCKETS],
    snowbank_dirty_ticks: u8,
    frost_cache: canvas::Cache,
    snowbank_cache: canvas::Cache,
}

impl Default for SnowState {
    fn default() -> Self {
        Self::new(false)
    }
}

impl SnowState {
    pub fn new(enabled: bool) -> Self {
        let mut rng = Lcg::new(0x0B41_2026_u64);
        let mut flakes = Vec::with_capacity(FLAKE_COUNT);
        for i in 0..FLAKE_COUNT {
            // 4 Ori Baur's Reach depth layers:
            // 0: far mist powder (30), 1: mid drifting tufts (30),
            // 2: near goose-feather flakes & star blossoms (22),
            // 3: foreground out-of-focus bokeh snow tufts (6).
            let layer = if i < 30 {
                0
            } else if i < 60 {
                1
            } else if i < 82 {
                2
            } else {
                3
            };
            let (size, speed_y, wind_factor, sway_amp, alpha, sprite_idx, rot_speed) = match layer {
                0 => (
                    rng.range(3.4, 5.4),
                    rng.range(0.016, 0.028),
                    rng.range(0.45, 0.75),
                    rng.range(0.006, 0.014),
                    rng.range(0.36, 0.58),
                    5, // far soft irregular powder mote
                    rng.range(-0.6, 0.6),
                ),
                1 => {
                    let sp = if i % 4 == 0 { 4 } else if i % 2 == 0 { 0 } else { 1 };
                    (
                        rng.range(6.4, 10.0),
                        rng.range(0.026, 0.044),
                        rng.range(0.75, 1.15),
                        rng.range(0.012, 0.024),
                        rng.range(0.54, 0.78),
                        sp,
                        rng.range(-0.95, 0.95),
                    )
                }
                2 => {
                    // Rich tumbling goose-feather snow clumps + occasional Ori star-blossoms.
                    let sp = if i % 5 == 0 { 4 } else if i % 2 == 0 { 2 } else { 3 };
                    (
                        rng.range(10.5, 16.0),
                        rng.range(0.040, 0.062),
                        rng.range(1.05, 1.45),
                        rng.range(0.018, 0.032),
                        rng.range(0.68, 0.90),
                        sp,
                        rng.range(-1.15, 1.15),
                    )
                }
                _ => (
                    // Ori signature defocused foreground bokeh goose-feather tufts.
                    rng.range(20.0, 30.0),
                    rng.range(0.056, 0.082),
                    rng.range(1.35, 1.85),
                    rng.range(0.022, 0.038),
                    rng.range(0.15, 0.25),
                    6, // wide soft bokeh tuft
                    rng.range(-0.45, 0.45),
                ),
            };
            flakes.push(SnowFlake {
                x: rng.next_f32(),
                y: rng.next_f32(),
                size,
                speed_y,
                wind_factor,
                sway_amp,
                sway_freq: rng.range(0.55, 1.65),
                phase: rng.range(0.0, TAU),
                rot: rng.range(0.0, TAU),
                rot_speed,
                twinkle_freq: rng.range(0.9, 2.4),
                alpha,
                sprite_idx,
                layer,
            });
        }
        let mut state = Self {
            enabled,
            elapsed: 0.0,
            frost_progress: 0.0,
            growth_stage: 0,
            active_dark: false,
            flakes,
            drift: [0.0; DRIFT_BUCKETS],
            snowbank_dirty_ticks: 0,
            frost_cache: canvas::Cache::default(),
            snowbank_cache: canvas::Cache::default(),
        };
        if enabled {
            state.prewarm(60);
        }
        state
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        self.frost_cache.clear();
        self.snowbank_cache.clear();
        if enabled {
            // Prewarm snowdrift slightly if brand-new, then let frost bloom smoothly from 0 -> 1.
            if self.drift.iter().copied().fold(0.0_f32, f32::max) < 1.5 {
                self.prewarm(50);
            }
            self.restart_composer_frost();
        }
    }

    /// Reset composer frost to 0 so it blooms outward from the 4 corners after sending a message.
    pub fn restart_composer_frost(&mut self) {
        self.frost_progress = 0.0;
        self.growth_stage = 0;
        self.frost_cache.clear();
    }

    /// Snap directly to a specific growth fraction (`0.0..=1.0`) for deterministic preview/tests.
    pub fn set_frost_growth_snapshot(&mut self, progress: f32, dark: bool) {
        let p = progress.clamp(0.0, 1.0);
        self.frost_progress = p;
        self.active_dark = dark;
        let eased = p * p * (3.0 - 2.0 * p);
        self.growth_stage = (eased * 28.0).round().clamp(0.0, 28.0) as u8;
        self.frost_cache.clear();
    }

    pub fn clear_cache(&mut self, dark: bool) {
        self.active_dark = dark;
        self.frost_cache.clear();
        self.snowbank_cache.clear();
    }

    /// Advance simulation deterministically so toggling on (or headless preview)
    /// immediately exhibits natural undulating snowdrifts and frosted corners.
    pub fn prewarm(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.tick(1.0 / 30.0, false, self.active_dark);
        }
        self.frost_cache.clear();
        self.snowbank_cache.clear();
    }

    pub fn tick(&mut self, dt: f32, composer_has_content: bool, dark: bool) {
        let dt = dt.clamp(0.005, 0.10);
        self.elapsed += dt;

        // Melt composer frost immediately while user has draft/attachments;
        // bloom organically from 0 -> 1 over ~2.2s once sent or cleared.
        if composer_has_content {
            if self.frost_progress > 0.0 || self.growth_stage > 0 {
                self.frost_progress = 0.0;
                self.growth_stage = 0;
                self.frost_cache.clear();
            }
        } else if self.frost_progress < 1.0 || (self.active_dark != dark && self.growth_stage < 28) {
            self.frost_progress = (self.frost_progress + dt * 0.45).min(1.0);
            let p = self.frost_progress;
            let eased = p * p * (3.0 - 2.0 * p);
            let next_stage = (eased * 28.0).round().clamp(0.0, 28.0) as u8;
            if next_stage != self.growth_stage || self.active_dark != dark {
                self.growth_stage = next_stage;
                self.active_dark = dark;
                self.frost_cache.clear();
            }
        }

        let mut deposited = false;
        // Ori Baur's Reach gentle valley breeze: subtle persistent drift + slow billowing gusts.
        let wind = 0.011 + 0.009 * (self.elapsed * 0.28).sin() + 0.005 * (self.elapsed * 0.73).cos();

        for (idx, f) in self.flakes.iter_mut().enumerate() {
            f.y += f.speed_y * dt;
            let sway = (self.elapsed * f.sway_freq + f.phase).cos() * f.sway_amp * 0.65;
            f.x = (f.x + (wind * f.wind_factor + sway) * dt).rem_euclid(1.0);
            f.rot = (f.rot + f.rot_speed * dt).rem_euclid(TAU);

            if f.y >= 1.0 {
                f.y -= 1.0;
                // Deposit snow onto the composer top-edge heightfield (skip pure foreground bokeh).
                if f.layer < 3 {
                    let composer_u = ((f.x - 0.06) / 0.88).clamp(0.0, 0.9999);
                    let bucket = (composer_u * DRIFT_BUCKETS as f32) as usize;
                    let mass = 0.34 + (f.size * 0.085);
                    self.drift[bucket] = (self.drift[bucket] + mass).min(MAX_DRIFT_HEIGHT);
                    for offset in 1..=2usize {
                        let falloff = if offset == 1 { 0.68 } else { 0.34 };
                        if bucket >= offset {
                            self.drift[bucket - offset] =
                                (self.drift[bucket - offset] + mass * falloff).min(MAX_DRIFT_HEIGHT);
                        }
                        if bucket + offset < DRIFT_BUCKETS {
                            self.drift[bucket + offset] =
                                (self.drift[bucket + offset] + mass * falloff).min(MAX_DRIFT_HEIGHT);
                        }
                    }
                    deposited = true;
                }
                // Gently re-scatter x so flakes never form repeating vertical streaks.
                f.x = (f.x + 0.173 + (idx as f32) * 0.0117).rem_euclid(1.0);
            }
        }

        // Gentle sandpile relaxation so accumulated mounds remain sculpted & billowing.
        if deposited {
            let mut next = self.drift;
            for i in 0..DRIFT_BUCKETS {
                let left = if i > 0 { self.drift[i - 1] } else { self.drift[i] * 0.65 };
                let right = if i + 1 < DRIFT_BUCKETS {
                    self.drift[i + 1]
                } else {
                    self.drift[i] * 0.65
                };
                let avg = left * 0.22 + self.drift[i] * 0.56 + right * 0.22;
                next[i] = (avg * 0.9995).min(MAX_DRIFT_HEIGHT);
            }
            self.drift = next;
            self.snowbank_dirty_ticks = self.snowbank_dirty_ticks.saturating_add(1);
            if self.snowbank_dirty_ticks >= 8 {
                self.snowbank_dirty_ticks = 0;
                self.snowbank_cache.clear();
            }
        }
    }

    #[cfg(test)]
    pub fn drift_profile(&self) -> &[f32; DRIFT_BUCKETS] {
        &self.drift
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_cadence_preserves_motion_and_frost_duration() {
        let mut full = SnowState::new(false);
        let mut light = SnowState::new(false);
        assert!(frame_period(true) > frame_period(false));
        for (snow, software) in [(&mut full, false), (&mut light, true)] {
            let step = frame_period(software).as_secs_f32();
            while snow.elapsed < 1.0 {
                snow.tick(step, false, false);
            }
        }
        assert!((full.elapsed - light.elapsed).abs() < 0.081);
        assert!((full.frost_progress - light.frost_progress).abs() < 0.04);
        assert!((full.flakes[0].y - light.flakes[0].y).abs() < 0.03);
    }

    #[test]
    fn snow_tick_accumulates_and_bounds_drift() {
        let mut snow = SnowState::new(true);
        snow.prewarm(180);
        let max_h = snow.drift_profile().iter().copied().fold(0.0_f32, f32::max);
        assert!(max_h > 0.5, "expected snow accumulation, got {max_h}");
        assert!(max_h <= MAX_DRIFT_HEIGHT + 1e-4);
        assert!(snow.frost_progress > 0.5);
    }

    #[test]
    fn frost_corner_masks_decode_and_clip_corners() {
        let tr = decode_gray_mask(FROST_TR_MASK_PNG).expect("decode frost_tr_mask.png");
        let bl = decode_gray_mask(FROST_BL_MASK_PNG).expect("decode frost_bl_mask.png");
        assert!(tr.width >= 300 && tr.height >= 180);
        assert!(bl.width >= 300 && bl.height >= 180);

        let ds = downsample_gray_mask_area(&tr, 148, 86);
        assert_eq!(ds.width, 148);
        assert_eq!(ds.height, 86);
        assert!(ds.data.iter().any(|&v| v > 180));

        let rgba = build_tinted_corner_rgba(
            &ds,
            false,
            false,
            FrostCorner::TopRight,
            true,
            1.0,
            16.0,
            16.0,
            1.0,
        );
        // Extreme outer top-right corner pixel must be fully clipped to alpha=0 by the rounded SDF.
        let outer_idx = ((ds.width - 1) as usize) * 4 + 3;
        assert_eq!(rgba[outer_idx], 0, "outer corner must not overhang rounded rect");
        // Ensure visible crystal pixels exist inside the frost cluster.
        assert!(rgba.chunks_exact(4).any(|px| px[3] > 180));

        // Verify progressive radial crystal growth increases visible frost pixels monotonically.
        let early = build_tinted_corner_rgba(&ds, false, false, FrostCorner::TopRight, true, 1.0, 16.0, 16.0, 0.25);
        let mid = build_tinted_corner_rgba(&ds, false, false, FrostCorner::TopRight, true, 1.0, 16.0, 16.0, 0.60);
        let early_px = early.chunks_exact(4).filter(|px| px[3] > 20).count();
        let mid_px = mid.chunks_exact(4).filter(|px| px[3] > 20).count();
        let full_px = rgba.chunks_exact(4).filter(|px| px[3] > 20).count();
        assert!(early_px > 0 && early_px < mid_px && mid_px < full_px, "expected monotonic growth: {early_px} < {mid_px} < {full_px}");

        // Verify analytical snowbank rasterizer produces non-empty alpha and zero corner overhang.
        let drift = [4.0; DRIFT_BUCKETS];
        let bank = rasterize_snowbank_rgba(640, 22, 1.0, &drift, false);
        assert_eq!(bank.len(), 640 * 22 * 4);
        assert_eq!(bank[3], 0, "top-left corner above snowbank must be transparent");
        assert_eq!(bank[((21 * 640) + 2) * 4 + 3], 0, "outer left rounded corner inset must stay transparent");
        assert!(bank.chunks_exact(4).any(|px| px[3] > 160), "snowbank body must have visible alpha");
    }
}

#[derive(Clone, Copy)]
struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(6364136223846793005).wrapping_add(1))
    }

    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as u32
    }

    fn next_f32(&mut self) -> f32 {
        (self.next_u32() as f32) / (u32::MAX as f32)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

// =========================================================================
// 1. ORI BAUR'S REACH GOOSE-FEATHER SNOWFLAKES OVERLAY (100% mouse pass-through)
// =========================================================================

struct OriSnowSprites {
    handles: [image::Handle; 7],
}

fn scale_tier_index(scale_factor: f32) -> (usize, f32) {
    if scale_factor < 1.12 {
        (0, 1.0)
    } else if scale_factor < 1.38 {
        (1, 1.25)
    } else if scale_factor < 1.75 {
        (2, 1.5)
    } else {
        (3, 2.0)
    }
}

fn value_noise_2d(x: f32, y: f32, seed: u32) -> f32 {
    let hash = |ix: i32, iy: i32| -> f32 {
        let mut h = (ix as u32)
            .wrapping_mul(374761393)
            .wrapping_add((iy as u32).wrapping_mul(668265263))
            .wrapping_add(seed.wrapping_mul(1442695041));
        h = (h ^ (h >> 13)).wrapping_mul(1274126177);
        ((h ^ (h >> 16)) & 0xFFFF) as f32 / 65535.0
    };
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash(ix, iy);
    let b = hash(ix + 1, iy);
    let c = hash(ix, iy + 1);
    let d = hash(ix + 1, iy + 1);
    (a + (b - a) * ux) + ((c + (d - c) * ux) - (a + (b - a) * ux)) * uy
}

/// 4×4 supersampled premultiplied rasterizer so every physical-pixel snow tuft stays silky
/// and alias-free under single-level bilinear sampling in `wgpu` (no mipmaps required).
fn rasterize_fluffy_clump(
    dim: u32,
    lobes: &[(f32, f32, f32, f32)],
    noise_seed: u32,
    softness: f32,
    dark: bool,
) -> image::Handle {
    let dim = dim.max(4);
    let w = dim as usize;
    let mut buf = vec![0u8; w * w * 4];
    const SUB: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
    for y in 0..w {
        for x in 0..w {
            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;
            for &sy in &SUB {
                let ny = ((y as f32 + sy) / (w as f32)) * 2.0 - 1.0;
                for &sx in &SUB {
                    let nx = ((x as f32 + sx) / (w as f32)) * 2.0 - 1.0;
                    let mut field = 0.0_f32;
                    for &(cx, cy, rx, ry) in lobes {
                        let dx = (nx - cx) / rx;
                        let dy = (ny - cy) / ry;
                        field += (-(dx * dx + dy * dy) * softness).exp();
                    }
                    let n1 = value_noise_2d(nx * 4.2 + 3.1, ny * 4.2 + 1.7, noise_seed);
                    let n2 = value_noise_2d(nx * 8.5 + 7.4, ny * 8.5 + 5.2, noise_seed + 17);
                    let fbm = n1 * 0.65 + n2 * 0.35;
                    let edge_r = nx.hypot(ny);
                    let radial_guard = ((1.0 - edge_r) / 0.18).clamp(0.0, 1.0);
                    let density = ((field * (0.68 + 0.56 * fbm) - 0.36) / 0.92).clamp(0.0, 1.0)
                        * radial_guard;
                    if density <= 0.005 {
                        continue;
                    }
                    let soft = density * density * (3.0 - 2.0 * density);
                    let (r, g, b, a) = if dark {
                        let core = soft.powf(0.70);
                        (
                            0.72 + (0.98 - 0.72) * core,
                            0.88 + (0.99 - 0.88) * core,
                            1.00,
                            soft * 0.94,
                        )
                    } else {
                        // Crisp alpine glacier-blue tuft on white paper with airy powdery center.
                        let core = ((soft - 0.42) / 0.58).clamp(0.0, 1.0);
                        (
                            0.44 + (0.78 - 0.44) * core,
                            0.67 + (0.89 - 0.67) * core,
                            0.93 + (0.99 - 0.93) * core,
                            soft * 0.90,
                        )
                    };
                    acc_r += r * a;
                    acc_g += g * a;
                    acc_b += b * a;
                    acc_a += a;
                }
            }
            let a = acc_a / 16.0;
            let idx = (y * w + x) * 4;
            if a <= 0.004 {
                // Pre-fill transparent RGB with edge snow tint so `iced_wgpu` linear filtering
                // never blends black `(0,0,0,0)` into soft snow edges.
                let (er, eg, eb) = if dark { (184, 224, 255) } else { (112, 171, 237) };
                buf[idx] = er;
                buf[idx + 1] = eg;
                buf[idx + 2] = eb;
                buf[idx + 3] = 0;
                continue;
            }
            let inv = 1.0 / acc_a;
            buf[idx] = ((acc_r * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[idx + 1] = ((acc_g * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[idx + 2] = ((acc_b * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[idx + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    image::Handle::from_rgba(dim, dim, buf)
}

fn rasterize_ori_crystal_blossom(dim: u32, dark: bool) -> image::Handle {
    let dim = dim.max(8);
    let w = dim as usize;
    let mut buf = vec![0u8; w * w * 4];
    const SUB: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
    for y in 0..w {
        for x in 0..w {
            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;
            for &sy in &SUB {
                let ny = ((y as f32 + sy) / (w as f32)) * 2.0 - 1.0;
                for &sx in &SUB {
                    let nx = ((x as f32 + sx) / (w as f32)) * 2.0 - 1.0;
                    let r = nx.hypot(ny);
                    if r >= 0.98 {
                        continue;
                    }
                    let theta = ny.atan2(nx);
                    let sector = (theta.rem_euclid(PI / 3.0) - PI / 6.0).abs();
                    let px = r * sector.cos();
                    let py = r * sector.sin();

                    let arm_d = py.abs() / (0.12 * (1.0 - px * 0.42).max(0.28));
                    let arm = (-arm_d * arm_d * 2.4).exp() * ((0.86 - px) / 0.22).clamp(0.0, 1.0);
                    let barb = |origin_x: f32, len: f32| -> f32 {
                        let lx = px - origin_x;
                        let ly = py;
                        let along = lx * 0.62 + ly * 0.78;
                        let perp = (-lx * 0.78 + ly * 0.62).abs();
                        if along < -0.05 || along > len + 0.1 {
                            return 0.0;
                        }
                        let t = (along / len).clamp(0.0, 1.0);
                        let width = 0.095 * (1.0 - t * 0.50);
                        let along_mask = ((along + 0.04) / 0.06).clamp(0.0, 1.0)
                            * ((len + 0.06 - along) / 0.08).clamp(0.0, 1.0);
                        (-(perp / width).powi(2) * 2.1).exp() * along_mask
                    };

                    let core_glow = (-r * r * 5.0).exp() * 0.74;
                    let outer_aura = (-r * r * 2.4).exp() * 0.22;
                    let crystal = (arm + barb(0.30, 0.30) * 0.80 + barb(0.54, 0.22) * 0.66)
                        .clamp(0.0, 1.0);
                    let density = (crystal * 0.88 + core_glow + outer_aura).clamp(0.0, 1.0)
                        * ((0.96 - r) / 0.16).clamp(0.0, 1.0);
                    if density <= 0.008 {
                        continue;
                    }
                    let (cr, cg, cb, ca) = if dark {
                        let hi = density.powf(0.68);
                        (0.70 + 0.29 * hi, 0.89 + 0.11 * hi, 1.00, density * 0.94)
                    } else {
                        let hi = ((density - 0.48) / 0.52).clamp(0.0, 1.0);
                        (
                            0.42 + 0.38 * hi,
                            0.65 + 0.25 * hi,
                            0.92 + 0.07 * hi,
                            density * 0.88,
                        )
                    };
                    acc_r += cr * ca;
                    acc_g += cg * ca;
                    acc_b += cb * ca;
                    acc_a += ca;
                }
            }
            let a = acc_a / 16.0;
            let idx = (y * w + x) * 4;
            if a <= 0.004 {
                let (er, eg, eb) = if dark { (179, 227, 255) } else { (107, 166, 235) };
                buf[idx] = er;
                buf[idx + 1] = eg;
                buf[idx + 2] = eb;
                buf[idx + 3] = 0;
                continue;
            }
            let inv = 1.0 / acc_a;
            buf[idx] = ((acc_r * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[idx + 1] = ((acc_g * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[idx + 2] = ((acc_b * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[idx + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    image::Handle::from_rgba(dim, dim, buf)
}

fn ori_snow_sprites(dark: bool, scale_factor: f32) -> &'static OriSnowSprites {
    static CACHE: [OnceLock<OriSnowSprites>; 8] = [const { OnceLock::new() }; 8];
    let (tier_idx, tier_scale) = scale_tier_index(scale_factor);
    let slot = &CACHE[(if dark { 4 } else { 0 }) + tier_idx];
    slot.get_or_init(|| {
        const LOBES_A: &[(f32, f32, f32, f32)] = &[
            (-0.18, -0.06, 0.42, 0.34),
            (0.22, -0.10, 0.38, 0.30),
            (0.04, 0.18, 0.40, 0.32),
            (-0.32, 0.16, 0.28, 0.26),
            (0.36, 0.12, 0.26, 0.24),
            (0.02, -0.26, 0.28, 0.22),
        ];
        const LOBES_B: &[(f32, f32, f32, f32)] = &[
            (-0.34, 0.08, 0.36, 0.24),
            (-0.04, -0.06, 0.42, 0.28),
            (0.28, -0.10, 0.36, 0.24),
            (0.14, 0.18, 0.30, 0.22),
            (-0.18, -0.22, 0.24, 0.20),
        ];
        const LOBES_MOTE: &[(f32, f32, f32, f32)] = &[
            (-0.14, -0.08, 0.42, 0.36),
            (0.20, 0.10, 0.38, 0.34),
            (-0.06, 0.22, 0.32, 0.28),
        ];
        const LOBES_BOKEH: &[(f32, f32, f32, f32)] = &[
            (-0.20, -0.06, 0.52, 0.42),
            (0.22, 0.06, 0.50, 0.40),
            (0.02, 0.18, 0.46, 0.38),
            (-0.08, -0.20, 0.40, 0.34),
        ];
        // 2x physical supersampling (2x SSAA): each screen pixel's wgpu 2x2 bilinear tap
        // integrates 4 unique supersampled sub-texels -> razor-sharp under fractional DPI & rotation.
        let ss = tier_scale * 2.0;
        let mid_dim = ((9.5 * ss).round() as u32).clamp(16, 48);
        let near_dim = ((14.5 * ss).round() as u32).clamp(24, 64);
        let blossom_dim = ((14.0 * ss).round() as u32).clamp(24, 64);
        let mote_dim = ((5.5 * ss).round() as u32).clamp(10, 28);
        let bokeh_dim = ((26.0 * ss).round() as u32).clamp(40, 88);
        OriSnowSprites {
            handles: [
                rasterize_fluffy_clump(mid_dim, LOBES_A, 101, 2.15, dark),
                rasterize_fluffy_clump(mid_dim, LOBES_B, 211, 2.25, dark),
                rasterize_fluffy_clump(near_dim, LOBES_A, 101, 2.15, dark),
                rasterize_fluffy_clump(near_dim, LOBES_B, 211, 2.25, dark),
                rasterize_ori_crystal_blossom(blossom_dim, dark),
                rasterize_fluffy_clump(mote_dim, LOBES_MOTE, 307, 2.35, dark),
                rasterize_fluffy_clump(bokeh_dim, LOBES_BOKEH, 409, 1.45, dark),
            ],
        }
    })
}

// Keep wall-clock motion independent of the renderer's animation budget.
pub(crate) fn frame_period(software: bool) -> std::time::Duration {
    std::time::Duration::from_millis(if software { 80 } else { 33 })
}

// tiny-skia computes damage per image and visits intersecting layers for each
// region. Batch the silhouettes in two paths instead of rotating 88 bitmaps.
fn software_flakes(snow: &SnowState, dark: bool, w: f32, h: f32, frame: &mut Frame) {
    use iced::widget::canvas::path::Builder;
    let mut powder = Builder::new();
    let mut near = Builder::new();
    for f in snow.flakes.iter().step_by(3) {
        let (x, y) = flake_position(snow.elapsed, f, w, h);
        let fade = (y.min(h - y) / 24.0).clamp(0.0, 1.0);
        if fade <= 0.0 { continue; }
        let radius = (f.size * 0.23).clamp(0.8, 3.2) * fade;
        let path = if f.layer < 2 { &mut powder } else { &mut near };
        path.circle(Point::new(x, y), radius);
    }
    let color = |alpha| if dark {
        Color::from_rgba(0.88, 0.95, 1.0, alpha)
    } else {
        Color::from_rgba(0.60, 0.77, 0.90, alpha)
    };
    frame.fill(&powder.build(), color(0.36));
    frame.fill(&near.build(), color(0.68));
}

fn flake_position(elapsed: f32, f: &SnowFlake, w: f32, h: f32) -> (f32, f32) {
    let sway = (elapsed * f.sway_freq + f.phase).sin() * (f.sway_amp * w * 0.42);
    ((f.x * w + sway).rem_euclid(w), f.y * h)
}

struct SnowfallProgram<'a> {
    snow: &'a SnowState,
    dark: bool,
    scale_factor: f32,
}

impl<'a> canvas::Program<Message> for SnowfallProgram<'a> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width.max(1.0);
        let h = bounds.height.max(1.0);
        if matches!(renderer, Renderer::Secondary(_)) {
            software_flakes(self.snow, self.dark, w, h, &mut frame);
            return vec![frame.into_geometry()];
        }
        let sprites = ori_snow_sprites(self.dark, self.scale_factor);
        for f in &self.snow.flakes {
            let (x, y) = flake_position(self.snow.elapsed, f, w, h);

            // Fade smoothly near top and bottom edges so flakes never pop abruptly.
            let edge_fade = (y / 30.0).min(1.0) * ((h - y) / 40.0).clamp(0.0, 1.0);
            // Subtle Ori moonlight luminescence breathing shimmer.
            let shimmer = 0.86 + 0.14 * (self.snow.elapsed * f.twinkle_freq + f.phase).sin();
            let a = (f.alpha * edge_fade * shimmer).clamp(0.0, 1.0);
            if a <= 0.02 {
                continue;
            }

            let handle = &sprites.handles[(f.sprite_idx as usize).min(6)];
            let sz = f.size;
            let rect = Rectangle::new(Point::new(x - sz * 0.5, y - sz * 0.5), Size::new(sz, sz));
            frame.draw_image(
                rect,
                canvas::Image {
                    handle: handle.clone(),
                    filter_method: image::FilterMethod::Linear,
                    rotation: Radians(f.rot),
                    opacity: a,
                    ..canvas::Image::new(handle.clone())
                },
            );
        }

        vec![frame.into_geometry()]
    }
}

pub fn view_snowfall_overlay<'a>(
    snow: &'a SnowState,
    dark: bool,
    scale_factor: f32,
) -> Element<'a, Message> {
    Canvas::new(SnowfallProgram {
        snow,
        dark,
        scale_factor,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

// =========================================================================
// 2. ANALYTICAL 1:1 PHYSICAL-PIXEL SCULPTED SNOWBANK (ZERO JAGGIES AT ANY DPI)
// =========================================================================

fn sample_drift_smooth(drift: &[f32; DRIFT_BUCKETS], t: f32) -> f32 {
    let f = t.clamp(0.0, 1.0) * (DRIFT_BUCKETS - 1) as f32;
    let i0 = (f.floor() as usize).min(DRIFT_BUCKETS - 1);
    let i1 = (i0 + 1).min(DRIFT_BUCKETS - 1);
    let u = f - i0 as f32;
    let s = u * u * (3.0 - 2.0 * u);
    drift[i0] + (drift[i1] - drift[i0]) * s
}

fn snowbank_ridge_height(
    x_logical: f32,
    w_logical: f32,
    h_logical: f32,
    drift: &[f32; DRIFT_BUCKETS],
) -> f32 {
    // Sit neatly inside the 16px rounded composer top corners so zero snow overhangs.
    let inset = 15.0_f32.min(w_logical * 0.08);
    let span = (w_logical - inset * 2.0).max(1.0);
    let t = (x_logical - inset) / span;
    if t <= 0.0 || t >= 1.0 {
        return 0.0;
    }
    let d = t.min(1.0 - t);
    let ramp = (d / 0.055).clamp(0.0, 1.0);
    let edge_taper = (ramp * ramp * (3.0 - 2.0 * ramp)).powf(0.72);
    let macro_hills = 8.0
        + 2.6 * (t * PI * 2.1 + 0.35).sin()
        + 2.0 * (t * PI * 4.7 + 1.85).cos()
        + 1.45 * (t * PI * 8.9 + 0.90).sin()
        + 0.95 * (t * PI * 15.3 + 2.40).cos()
        + 0.55 * (t * PI * 27.1 + 0.50).sin()
        + 0.32 * (t * PI * 43.0 + 1.20).cos();
    let acc = sample_drift_smooth(drift, t) * 0.42;
    ((macro_hills * 0.78 + acc) * edge_taper).clamp(0.0, (h_logical - 2.8).max(0.0))
}

fn rasterize_snowbank_rgba(
    w_px: u32,
    h_px: u32,
    scale: f32,
    drift: &[f32; DRIFT_BUCKETS],
    dark: bool,
) -> Vec<u8> {
    let w = w_px as usize;
    let h = h_px as usize;
    let mut buf = vec![0u8; w * h * 4];
    if w < 16 || h < 4 {
        return buf;
    }
    let scale = scale.clamp(1.0, 6.0);
    let w_logical = w as f32 / scale;
    let h_logical = h as f32 / scale;
    const SUB_X: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
    let (empty_r, empty_g, empty_b) = if dark {
        (224u8, 242u8, 255u8)
    } else {
        (152u8, 194u8, 240u8)
    };

    // Precompute 4 horizontal sub-sample ridge heights per pixel column (zero trig in inner loop).
    let mut col_ridge = Vec::with_capacity(w);
    for px in 0..w {
        let mut hs = [0.0_f32; 4];
        for (k, &sx) in SUB_X.iter().enumerate() {
            let x_log = (px as f32 + sx) / scale;
            hs[k] = snowbank_ridge_height(x_log, w_logical, h_logical, drift);
        }
        col_ridge.push(hs);
    }

    for py in 0..h {
        let py_log = (py as f32 + 0.5) / scale;
        let row_base = py * w;
        for (px, hs) in col_ridge.iter().enumerate() {
            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;
            for &rh in hs {
                if rh <= 0.05 {
                    continue;
                }
                let weight = (rh / 0.85).clamp(0.0, 1.0);
                let sd_px = (py_log - (h_logical - rh)) * scale;
                if sd_px < -3.6 {
                    continue;
                }
                // Analytical sub-pixel surface coverage (smooth across 2x SSAA texels -> zero jaggies).
                let cov_raw = ((sd_px + 0.85) / 1.70).clamp(0.0, 1.0);
                let cov = cov_raw * cov_raw * (3.0 - 2.0 * cov_raw) * weight;

                // Soft airy powder mist glow floating just above the snow crest.
                let halo_t = ((-sd_px).max(0.0) / 2.2).min(3.0);
                let halo = (-halo_t * halo_t).exp() * (1.0 - cov_raw) * weight;

                let d_top = (sd_px / (rh * scale).max(1.5)).clamp(0.0, 1.0);
                let crest_band = (-((sd_px - 0.85) / (1.8 * scale.sqrt())).powi(2)).exp();

                let (r, g, b, a) = if dark {
                    let body_a = (0.84 - 0.38 * d_top) * cov;
                    let halo_a = halo * 0.16;
                    let total_a = (body_a + halo_a).min(1.0);
                    let r = 0.88 - 0.50 * d_top + crest_band * 0.08;
                    let g = 0.95 - 0.39 * d_top + crest_band * 0.04;
                    let b = 1.00 - 0.24 * d_top;
                    (r.min(1.0), g.min(1.0), b.min(1.0), total_a)
                } else {
                    // Daylight fallback: soft white crest, cool shadow inside the snow.
                    let side = d_top * d_top * (3.0 - 2.0 * d_top);
                    let r = 0.96 - 0.18 * side;
                    let g = 0.98 - 0.11 * side;
                    let b = 0.99 - 0.05 * side;
                    let a = (0.90 * cov + halo * 0.10).min(1.0);
                    (r, g, b, a)
                };
                acc_r += r * a;
                acc_g += g * a;
                acc_b += b * a;
                acc_a += a;
            }
            let a = acc_a * 0.25;
            let idx = (row_base + px) * 4;
            if a <= 0.004 {
                buf[idx] = empty_r;
                buf[idx + 1] = empty_g;
                buf[idx + 2] = empty_b;
                buf[idx + 3] = 0;
                continue;
            }
            let inv = 1.0 / acc_a;
            buf[idx] = ((acc_r * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[idx + 1] = ((acc_g * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[idx + 2] = ((acc_b * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            buf[idx + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    buf
}

struct SnowdriftProgram<'a> {
    snow: &'a SnowState,
    dark: bool,
    scale_factor: f32,
}

impl<'a> canvas::Program<Message> for SnowdriftProgram<'a> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let geom = self
            .snow
            .snowbank_cache
            .draw(renderer, bounds.size(), |frame| {
                let w = bounds.width;
                let h = bounds.height;
                if w < 48.0 || h < 4.0 {
                    return;
                }
                // Software only: rasterize at display resolution, not twice the physical DPI.
                let ss_scale = self.scale_factor.clamp(1.0, 2.0);
                let w_px = (w * ss_scale).round().clamp(32.0, 3840.0) as u32;
                let h_px = (h * ss_scale).round().clamp(8.0, 120.0) as u32;
                let rgba =
                    rasterize_snowbank_rgba(w_px, h_px, ss_scale, &self.snow.drift, self.dark);
                let handle = image::Handle::from_rgba(w_px, h_px, rgba);
                frame.draw_image(
                    Rectangle::new(Point::ORIGIN, Size::new(w, h)),
                    canvas::Image {
                        handle: handle.clone(),
                        filter_method: image::FilterMethod::Linear,
                        ..canvas::Image::new(handle)
                    },
                );
            });
        vec![geom]
    }
}

// iced's fallback renderer ignores custom primitives. Pick the matching layer
// before drawing, so GPU frames never run the CPU rasterizer (and vice versa).
struct SnowLayer<'a> {
    layers: [Element<'a, Message>; 2],
}

impl SnowLayer<'_> {
    fn index(renderer: &Renderer) -> usize {
        match renderer {
            Renderer::Primary(_) => 0,
            Renderer::Secondary(_) => 1,
        }
    }
}

impl Widget<Message, Theme, Renderer> for SnowLayer<'_> {
    fn children(&self) -> Vec<Tree> {
        self.layers.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.layers);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(surface::HEIGHT))
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let i = Self::index(renderer);
        self.layers[i]
            .as_widget_mut()
            .layout(&mut tree.children[i], renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width < 48.0 || bounds.height < surface::RIM || !bounds.intersects(viewport) {
            return;
        }
        let i = Self::index(renderer);
        self.layers[i].as_widget().draw(
            &tree.children[i], renderer, theme, style, layout, cursor, viewport,
        );
    }
}

pub fn snow_capped<'a>(
    card: Element<'a, Message>,
    snow: &'a SnowState,
    moonlight: f32,
    dark: bool,
    scale_factor: f32,
) -> Element<'a, Message> {
    let gpu = iced::widget::Shader::new(surface::Surface { snow, dark, moonlight })
        .width(Length::Fill)
        .height(surface::HEIGHT);
    let software = Canvas::new(SnowdriftProgram {
        snow,
        dark,
        scale_factor,
    })
    .width(Length::Fill)
    .height(surface::RIM);
    let cap = Element::new(SnowLayer {
        layers: [gpu.into(), software.into()],
    });
    // The card determines layout. The non-interactive top layer may extend
    // into its padding without moving the editor or intercepting input.
    iced::widget::stack![
        container(card)
            .width(Length::Fill)
            .padding(Padding::default().top(surface::RIM)),
        cap,
    ]
    .into()
}

// =========================================================================
// 3. PHOTOREALISTIC WINDOW-FROST FERN CORNERS (1:1 AREA-PREFILTERED TEXTURES)
// =========================================================================

const FROST_TR_MASK_PNG: &[u8] = include_bytes!("../../assets/frost_tr_mask.png");
const FROST_BL_MASK_PNG: &[u8] = include_bytes!("../../assets/frost_bl_mask.png");

struct GrayMask {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

fn decode_gray_mask(bytes: &[u8]) -> Option<GrayMask> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let raw = &buf[..info.buffer_size()];
    let px_count = (info.width as usize) * (info.height as usize);
    let data = match info.color_type {
        png::ColorType::Grayscale => raw[..px_count].to_vec(),
        png::ColorType::GrayscaleAlpha => raw.chunks_exact(2).map(|c| c[0]).collect(),
        png::ColorType::Rgb => raw.chunks_exact(3).map(|c| c[0]).collect(),
        png::ColorType::Rgba => raw.chunks_exact(4).map(|c| c[0]).collect(),
        _ => return None,
    };
    Some(GrayMask {
        width: info.width,
        height: info.height,
        data,
    })
}

fn base_frost_masks() -> Option<(&'static GrayMask, &'static GrayMask)> {
    static MASKS: OnceLock<Option<(GrayMask, GrayMask)>> = OnceLock::new();
    MASKS
        .get_or_init(|| {
            let tr = decode_gray_mask(FROST_TR_MASK_PNG)?;
            let bl = decode_gray_mask(FROST_BL_MASK_PNG)?;
            Some((tr, bl))
        })
        .as_ref()
        .map(|(tr, bl)| (tr, bl))
}

/// Exact 2D area-box downsampler with gentle zero-preserving micro-sharpening so fine fern
/// ice needles stay silky and crystal-sharp at 1:1 physical pixels without `wgpu` mipmap mosaic.
fn downsample_gray_mask_area(src: &GrayMask, dst_w: u32, dst_h: u32) -> GrayMask {
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let sw = src.width as usize;
    let sh = src.height as usize;
    if dw == sw && dh == sh {
        return GrayMask {
            width: src.width,
            height: src.height,
            data: src.data.clone(),
        };
    }

    let scale_x = sw as f32 / dw as f32;
    let scale_y = sh as f32 / dh as f32;
    let mut area = vec![0.0_f32; dw * dh];

    for dy in 0..dh {
        let y0 = dy as f32 * scale_y;
        let y1 = (dy + 1) as f32 * scale_y;
        let iy0 = (y0.floor() as usize).min(sh - 1);
        let iy1 = ((y1.ceil() as usize).max(iy0 + 1)).min(sh);
        for dx in 0..dw {
            let x0 = dx as f32 * scale_x;
            let x1 = (dx + 1) as f32 * scale_x;
            let ix0 = (x0.floor() as usize).min(sw - 1);
            let ix1 = ((x1.ceil() as usize).max(ix0 + 1)).min(sw);

            let mut sum = 0.0_f32;
            let mut w_sum = 0.0_f32;
            for iy in iy0..iy1 {
                let wy = (y1.min((iy + 1) as f32) - y0.max(iy as f32)).max(0.0);
                if wy <= 0.0 {
                    continue;
                }
                let row = iy * sw;
                for ix in ix0..ix1 {
                    let wx = (x1.min((ix + 1) as f32) - x0.max(ix as f32)).max(0.0);
                    let w = wx * wy;
                    sum += (src.data[row + ix] as f32) * w;
                    w_sum += w;
                }
            }
            area[dy * dw + dx] = if w_sum > 0.0 { sum / w_sum } else { 0.0 };
        }
    }

    // Gentle 3×3 unsharp mask when downscaling preserves crisp fern veins without haloing empty glass.
    let sharpen = dw < sw || dh < sh;
    let mut data = vec![0u8; dw * dh];
    for y in 0..dh {
        for x in 0..dw {
            let c = area[y * dw + x];
            if c <= 0.8 {
                data[y * dw + x] = 0;
                continue;
            }
            let out = if sharpen {
                let y_up = y.saturating_sub(1);
                let y_dn = (y + 1).min(dh - 1);
                let x_lt = x.saturating_sub(1);
                let x_rt = (x + 1).min(dw - 1);
                let blur = (area[y_up * dw + x_lt]
                    + 2.0 * area[y_up * dw + x]
                    + area[y_up * dw + x_rt]
                    + 2.0 * area[y * dw + x_lt]
                    + 4.0 * c
                    + 2.0 * area[y * dw + x_rt]
                    + area[y_dn * dw + x_lt]
                    + 2.0 * area[y_dn * dw + x]
                    + area[y_dn * dw + x_rt])
                    / 16.0;
                (c + 0.36 * (c - blur)).clamp(0.0, 255.0)
            } else {
                c.clamp(0.0, 255.0)
            };
            data[y * dw + x] = out.round() as u8;
        }
    }

    GrayMask {
        width: dw as u32,
        height: dh as u32,
        data,
    }
}

#[derive(Clone, Copy)]
enum FrostCorner {
    TopRight,
    BottomLeft,
    BottomRight,
    TopLeft,
}

#[allow(clippy::too_many_arguments)]
fn build_tinted_corner_rgba(
    mask: &GrayMask,
    flip_x: bool,
    flip_y: bool,
    corner: FrostCorner,
    dark: bool,
    opacity: f32,
    corner_rx: f32,
    corner_ry: f32,
    growth: f32,
) -> Vec<u8> {
    let w = mask.width as usize;
    let h = mask.height as usize;
    let mut rgba_out = vec![0u8; w * h * 4];
    // Pre-fill transparent pixels with the frost edge tint (alpha = 0) so `iced_wgpu`
    // single-level bilinear sampling never bleeds `(0,0,0,0)` black into fine ice needles.
    let (er, eg, eb) = if dark {
        (148u8, 204u8, 255u8)
    } else {
        (97u8, 161u8, 227u8)
    };
    for px in rgba_out.chunks_exact_mut(4) {
        px[0] = er;
        px[1] = eg;
        px[2] = eb;
        px[3] = 0;
    }
    let growth = growth.clamp(0.0, 1.0);
    if growth <= 0.001 {
        return rgba_out;
    }
    let full_grown = growth >= 0.999;

    for y in 0..h {
        let sy = if flip_y { h - 1 - y } else { y };
        for x in 0..w {
            let sx = if flip_x { w - 1 - x } else { x };
            let m_u8 = mask.data[sy * w + sx];
            if m_u8 == 0 {
                continue;
            }

            // Sub-pixel anti-aliased rounded-corner SDF clipping in exact physical pixels.
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let wf = w as f32;
            let hf = h as f32;
            let aa_band = (1.15 / corner_rx.max(1.0)).clamp(0.03, 0.14);
            let sdf_cov = match corner {
                FrostCorner::TopRight if fx > wf - corner_rx && fy < corner_ry => {
                    let dx = (fx - (wf - corner_rx)) / corner_rx;
                    let dy = (corner_ry - fy) / corner_ry;
                    ((1.0 - dx.hypot(dy)) / aa_band).clamp(0.0, 1.0)
                }
                FrostCorner::TopLeft if fx < corner_rx && fy < corner_ry => {
                    let dx = (corner_rx - fx) / corner_rx;
                    let dy = (corner_ry - fy) / corner_ry;
                    ((1.0 - dx.hypot(dy)) / aa_band).clamp(0.0, 1.0)
                }
                FrostCorner::BottomLeft if fx < corner_rx && fy > hf - corner_ry => {
                    let dx = (corner_rx - fx) / corner_rx;
                    let dy = (fy - (hf - corner_ry)) / corner_ry;
                    ((1.0 - dx.hypot(dy)) / aa_band).clamp(0.0, 1.0)
                }
                FrostCorner::BottomRight if fx > wf - corner_rx && fy > hf - corner_ry => {
                    let dx = (fx - (wf - corner_rx)) / corner_rx;
                    let dy = (fy - (hf - corner_ry)) / corner_ry;
                    ((1.0 - dx.hypot(dy)) / aa_band).clamp(0.0, 1.0)
                }
                _ => 1.0,
            };
            if sdf_cov <= 0.0 {
                continue;
            }

            let m = (m_u8 as f32) / 255.0;

            // Vein-first crystalline nucleation front: bright main fern spines shoot out first
            // from each outer corner while delicate side needles & icy mist crystallize behind.
            let (grow_cov, tip_sparkle) = if full_grown {
                (1.0_f32, 0.0_f32)
            } else {
                let (cdx, cdy) = match corner {
                    FrostCorner::TopRight => ((wf - fx) / wf, fy / hf),
                    FrostCorner::BottomLeft => (fx / wf, (hf - fy) / hf),
                    FrostCorner::BottomRight => ((wf - fx) / wf, (hf - fy) / hf),
                    FrostCorner::TopLeft => (fx / wf, fy / hf),
                };
                let d_corner = (cdx * 0.94).hypot(cdy * 0.94);
                let front = -0.22 + growth * 1.48;
                let threshold = d_corner - m * 0.22;
                let raw = ((front - threshold) / 0.14).clamp(0.0, 1.0);
                let smooth = raw * raw * (3.0 - 2.0 * raw);
                if smooth <= 0.001 {
                    continue;
                }
                let sparkle = (1.0 - ((raw - 0.5) * 2.0).abs()).clamp(0.0, 1.0)
                    * (1.0 - growth)
                    * 0.26;
                (smooth, sparkle)
            };

            let (r, g, b, a) = if dark {
                // Dark night-window look: shimmering pure white fern spines fading into glacier blue.
                let hi = m.powf(0.76);
                let r = (0.58 + (0.97 - 0.58) * hi + tip_sparkle).min(1.0);
                let g = (0.80 + (0.99 - 0.80) * hi + tip_sparkle).min(1.0);
                let b = 1.00;
                let a = (m.powf(0.84) * 0.94 * opacity * sdf_cov * grow_cov).clamp(0.0, 1.0);
                (r, g, b, a)
            } else {
                // Crisp winter window frost on pale paper: delicate glacier-blue needles with bright icy cores.
                let core = ((m - 0.52) / 0.48).clamp(0.0, 1.0);
                let r = (0.38 + (0.76 - 0.38) * core + tip_sparkle * 0.6).min(1.0);
                let g = (0.63 + (0.87 - 0.63) * core + tip_sparkle * 0.5).min(1.0);
                let b = (0.89 + (0.98 - 0.89) * core + tip_sparkle * 0.2).min(1.0);
                let a = (m.powf(0.85) * 0.84 * opacity * sdf_cov * grow_cov).clamp(0.0, 1.0);
                (r, g, b, a)
            };

            let idx = (y * w + x) * 4;
            rgba_out[idx] = (r * 255.0).round() as u8;
            rgba_out[idx + 1] = (g * 255.0).round() as u8;
            rgba_out[idx + 2] = (b * 255.0).round() as u8;
            rgba_out[idx + 3] = (a * 255.0).round() as u8;
        }
    }
    rgba_out
}

struct ComposerFrostProgram<'a> {
    snow: &'a SnowState,
    dark: bool,
    radius: f32,
    scale_factor: f32,
}

impl<'a> canvas::Program<Message> for ComposerFrostProgram<'a> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let frost = self.snow.frost_progress.clamp(0.0, 1.0);
        let eased = frost * frost * (3.0 - 2.0 * frost);
        let geom = self.snow.frost_cache.draw(renderer, bounds.size(), |frame| {
            let w = bounds.width;
            let h = bounds.height;
            if w < 64.0 || h < 36.0 || eased <= 0.01 {
                return;
            }
            let scale = self.scale_factor.clamp(1.0, 3.0);
            let r = self.radius.min(h * 0.45).min(w * 0.25);

            // 2x physical supersampling (clamped to native source resolution so we never upscale
            // or exceed the 2x bilinear Nyquist ceiling). Together with transparent RGB pre-fill,
            // `wgpu` integrates 2x2 sub-texels per screen pixel with zero mosaic and zero dark halo.
            if let Some((tr_src, bl_src)) = base_frost_masks() {
                let mut draw_corner = |src: &GrayMask,
                                       logical_w: f32,
                                       logical_h: f32,
                                       flip_x: bool,
                                       corner: FrostCorner,
                                       opacity: f32| {
                    let target_w = ((logical_w * scale * 2.0).round() as u32).clamp(24, src.width);
                    let target_h =
                        ((logical_h * scale * 2.0).round() as u32).clamp(16, src.height);
                    let ds = downsample_gray_mask_area(src, target_w, target_h);
                    let corner_rx = (r * (target_w as f32 / logical_w.max(1.0))).max(4.0);
                    let corner_ry = (r * (target_h as f32 / logical_h.max(1.0))).max(4.0);
                    let rgba = build_tinted_corner_rgba(
                        &ds,
                        flip_x,
                        false,
                        corner,
                        self.dark,
                        opacity,
                        corner_rx,
                        corner_ry,
                        eased,
                    );
                    let handle = image::Handle::from_rgba(target_w, target_h, rgba);
                    let origin = match corner {
                        FrostCorner::TopRight => Point::new(w - logical_w, 0.0),
                        FrostCorner::BottomLeft => Point::new(0.0, h - logical_h),
                        FrostCorner::BottomRight => Point::new(w - logical_w, h - logical_h),
                        FrostCorner::TopLeft => Point::new(0.0, 0.0),
                    };
                    frame.draw_image(
                        Rectangle::new(origin, Size::new(logical_w, logical_h)),
                        canvas::Image {
                            handle: handle.clone(),
                            filter_method: image::FilterMethod::Linear,
                            ..canvas::Image::new(handle)
                        },
                    );
                };

                // Top-right hero fern cluster.
                let tr_h = (h * 0.70).clamp(44.0, 82.0);
                let tr_w = (tr_h * (380.0 / 220.0)).min(w * 0.21);
                draw_corner(
                    tr_src,
                    tr_w,
                    tr_h,
                    false,
                    FrostCorner::TopRight,
                    if self.dark { 0.84 } else { 0.80 },
                );

                // Bottom-left restrained frost wisp tucked neatly behind `+`.
                let bl_h = (h * 0.54).clamp(36.0, 62.0);
                let bl_w = (bl_h * (360.0 / 210.0)).min(w * 0.16);
                draw_corner(
                    bl_src,
                    bl_w,
                    bl_h,
                    false,
                    FrostCorner::BottomLeft,
                    if self.dark { 0.56 } else { 0.60 },
                );

                // Bottom-right restrained frost wisp tucked neatly behind send button.
                let br_h = (h * 0.48).clamp(34.0, 56.0);
                let br_w = (br_h * (360.0 / 210.0)).min(w * 0.14);
                draw_corner(
                    bl_src,
                    br_w,
                    br_h,
                    true,
                    FrostCorner::BottomRight,
                    if self.dark { 0.50 } else { 0.54 },
                );

                // Top-left whisper-light frost accent.
                let tl_h = (h * 0.42).clamp(30.0, 48.0);
                let tl_w = (tl_h * (380.0 / 220.0)).min(w * 0.12);
                draw_corner(
                    tr_src,
                    tl_w,
                    tl_h,
                    true,
                    FrostCorner::TopLeft,
                    if self.dark { 0.34 } else { 0.38 },
                );
            }
        });

        vec![geom]
    }
}

pub fn view_composer_frost_overlay<'a>(
    snow: &'a SnowState,
    dark: bool,
    radius: f32,
    scale_factor: f32,
) -> Element<'a, Message> {
    Canvas::new(ComposerFrostProgram {
        snow,
        dark,
        radius,
        scale_factor,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Paints a decorative frost underlay strictly BEHIND `foreground` while letting `foreground`
/// determine intrinsic height and keeping widget tree identity stable across `show_frost` flips
/// (so typing the first character auto-hides the frost without ever dropping `text_editor` focus).
struct FrostBackdrop<'a> {
    show_frost: bool,
    underlay: Element<'a, Message>,
    foreground: Element<'a, Message>,
}

impl<'a> Widget<Message, Theme, Renderer> for FrostBackdrop<'a> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.underlay), Tree::new(&self.foreground)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.underlay, &self.foreground]);
    }

    fn size(&self) -> Size<Length> {
        self.foreground.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let fg_node = self
            .foreground
            .as_widget_mut()
            .layout(&mut tree.children[1], renderer, limits);
        let fg_size = fg_node.size();
        let bg_limits = Limits::new(fg_size, fg_size);
        let bg_node = self
            .underlay
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &bg_limits);
        Node::with_children(fg_size, vec![bg_node, fg_node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(fg_layout) = layout.children().nth(1) {
            self.foreground
                .as_widget_mut()
                .operate(&mut tree.children[1], fg_layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Some(fg_layout) = layout.children().nth(1) {
            self.foreground.as_widget_mut().update(
                &mut tree.children[1],
                event,
                fg_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if let Some(fg_layout) = layout.children().nth(1) {
            self.foreground.as_widget().mouse_interaction(
                &tree.children[1],
                fg_layout,
                cursor,
                viewport,
                renderer,
            )
        } else {
            mouse::Interaction::None
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let fg_layout = layout.children().nth(1)?;
        self.foreground.as_widget_mut().overlay(
            &mut tree.children[1],
            fg_layout,
            renderer,
            viewport,
            translation,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let mut children = layout.children();
        let bg_layout = children.next();
        let fg_layout = children.next();

        if self.show_frost
            && let Some(bg_layout) = bg_layout
        {
            self.underlay.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                bg_layout,
                cursor,
                viewport,
            );
        }

        if let Some(fg_layout) = fg_layout {
            // Dedicated layer guarantees `+`, `↑`, pills, and text always composite ABOVE the frost textures.
            renderer.with_layer(layout.bounds(), |renderer| {
                self.foreground.as_widget().draw(
                    &tree.children[1],
                    renderer,
                    theme,
                    style,
                    fg_layout,
                    cursor,
                    viewport,
                );
            });
        }
    }
}

pub fn frost_backdrop<'a>(
    show_frost: bool,
    underlay: Element<'a, Message>,
    foreground: Element<'a, Message>,
) -> Element<'a, Message> {
    Element::new(FrostBackdrop {
        show_frost,
        underlay,
        foreground,
    })
}

// =========================================================================
// 4. SUBTLE `隐藏飘雪 ×` PILL & CRISP VECTOR SNOWFLAKE RAIL ICON
// =========================================================================

pub fn view_snow_hide_pill<'a>(p: Palette, dark: bool) -> Element<'a, Message> {
    let fg = Color::from_rgba(
        rgba(p.ink_3).r,
        rgba(p.ink_3).g,
        rgba(p.ink_3).b,
        if dark { 0.78 } else { 0.72 },
    );
    let bg = if dark {
        Color::from_rgba(0.18, 0.22, 0.28, 0.72)
    } else {
        Color::from_rgba(0.96, 0.98, 1.0, 0.84)
    };
    let hover = if dark {
        Color::from_rgba(0.24, 0.30, 0.38, 0.90)
    } else {
        Color::from_rgba(0.90, 0.95, 1.0, 0.95)
    };

    button(
        row![
            text("隐藏飘雪")
                .size(11.5)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(fg),
            text("×")
                .size(13.0)
                .font(ui_font())
                .color(fg),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([4, 11]))
    .style(flat_button(bg, hover, rgba(p.ink_1), 999.0.into()))
    .on_press(Message::ToggleSnowEffect)
    .into()
}

struct SnowflakeIconProgram {
    color: Color,
}

impl canvas::Program<Message> for SnowflakeIconProgram {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let cx = bounds.width * 0.5;
        let cy = bounds.height * 0.5;
        let r = bounds.width.min(bounds.height) * 0.42;

        let stroke = Stroke::default()
            .with_width(1.35)
            .with_color(self.color)
            .with_line_cap(LineCap::Round);

        for i in 0..6 {
            let a = (i as f32) * (PI / 3.0) - PI * 0.5;
            let tip = Point::new(cx + a.cos() * r, cy + a.sin() * r);
            frame.stroke(&Path::line(Point::new(cx, cy), tip), stroke);

            let barb_origin = Point::new(cx + a.cos() * (r * 0.58), cy + a.sin() * (r * 0.58));
            let barb_len = r * 0.30;
            for sign in [-1.0_f32, 1.0_f32] {
                let ba = a + sign * 0.72;
                let btip = Point::new(
                    barb_origin.x + ba.cos() * barb_len,
                    barb_origin.y + ba.sin() * barb_len,
                );
                frame.stroke(&Path::line(barb_origin, btip), stroke);
            }
        }
        vec![frame.into_geometry()]
    }
}

pub fn snowflake_rail_icon<'a>(size: f32, color: Color) -> Element<'a, Message> {
    container(
        Canvas::new(SnowflakeIconProgram { color })
            .width(Length::Fixed(size))
            .height(Length::Fixed(size)),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .into()
}
