//! Dynamic winter snow effect: drifting parallax snowflakes, 1D heightfield snowdrift
//! accumulating along the composer top edge, and cached fractal frost crystals tucked
//! into the composer's four rounded corners.
//!
//! All canvas layers are strictly non-interactive (100% mouse/keyboard pass-through)
//! and cross-platform (`wgpu` + `tiny-skia` software fallback).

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
    growing_handles: Option<FrostThemeHandles>,
    flakes: Vec<SnowFlake>,
    drift: [f32; DRIFT_BUCKETS],
    frost_cache: canvas::Cache,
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
                    rng.range(3.2, 5.4),
                    rng.range(0.016, 0.028),
                    rng.range(0.45, 0.75),
                    rng.range(0.006, 0.014),
                    rng.range(0.32, 0.54),
                    3, // soft irregular powder mote
                    rng.range(-0.6, 0.6),
                ),
                1 => {
                    let sp = if i % 4 == 0 { 2 } else if i % 2 == 0 { 0 } else { 1 };
                    (
                        rng.range(6.0, 9.6),
                        rng.range(0.026, 0.044),
                        rng.range(0.75, 1.15),
                        rng.range(0.012, 0.024),
                        rng.range(0.50, 0.74),
                        sp,
                        rng.range(-0.95, 0.95),
                    )
                }
                2 => {
                    // Rich tumbling goose-feather snow clumps + occasional Ori star-blossoms.
                    let sp = if i % 5 == 0 { 2 } else if i % 2 == 0 { 0 } else { 1 };
                    (
                        rng.range(10.0, 15.8),
                        rng.range(0.040, 0.062),
                        rng.range(1.05, 1.45),
                        rng.range(0.018, 0.032),
                        rng.range(0.64, 0.88),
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
                    rng.range(0.14, 0.24),
                    4, // wide soft bokeh tuft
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
            growing_handles: None,
            flakes,
            drift: [0.0; DRIFT_BUCKETS],
            frost_cache: canvas::Cache::default(),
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
        if enabled {
            // Prewarm snowdrift slightly if brand-new, then let frost bloom smoothly from 0 -> 1.
            if self.drift.iter().copied().fold(0.0_f32, f32::max) < 1.5 {
                self.prewarm(50);
            }
            self.restart_composer_frost();
        } else {
            self.growing_handles = None;
        }
    }

    /// Reset composer frost to 0 so it blooms outward from the 4 corners after sending a message.
    pub fn restart_composer_frost(&mut self) {
        self.frost_progress = 0.0;
        self.growth_stage = 0;
        self.growing_handles = None;
        self.frost_cache.clear();
    }

    /// Snap directly to a specific growth fraction (`0.0..=1.0`) for deterministic preview/tests.
    pub fn set_frost_growth_snapshot(&mut self, progress: f32, dark: bool) {
        let p = progress.clamp(0.0, 1.0);
        self.frost_progress = p;
        self.active_dark = dark;
        let eased = p * p * (3.0 - 2.0 * p);
        let stage = (eased * 28.0).round().clamp(0.0, 28.0) as u8;
        self.growth_stage = stage;
        self.growing_handles = if stage == 0 || stage >= 28 {
            None
        } else {
            build_theme_frost_handles(dark, eased)
        };
        self.frost_cache.clear();
    }

    pub fn clear_cache(&mut self, dark: bool) {
        if self.active_dark != dark && self.growth_stage > 0 && self.growth_stage < 28 {
            let p = self.frost_progress.clamp(0.0, 1.0);
            let eased = p * p * (3.0 - 2.0 * p);
            self.active_dark = dark;
            self.growing_handles = build_theme_frost_handles(dark, eased);
        }
        self.frost_cache.clear();
    }

    /// Advance simulation deterministically so toggling on (or headless preview)
    /// immediately exhibits natural undulating snowdrifts and frosted corners.
    pub fn prewarm(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.tick(1.0 / 30.0, false, self.active_dark);
        }
        self.frost_cache.clear();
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
                self.growing_handles = None;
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
                self.growing_handles = if next_stage == 0 || next_stage >= 28 {
                    None
                } else {
                    build_theme_frost_handles(dark, eased)
                };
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

        let rgba = build_tinted_corner_rgba(
            &tr,
            false,
            false,
            FrostCorner::TopRight,
            true,
            1.0,
            46.0,
            46.0,
            1.0,
        );
        // Extreme outer top-right corner pixel must be fully clipped to alpha=0 by the rounded SDF.
        let outer_idx = ((tr.width - 1) as usize) * 4 + 3;
        assert_eq!(rgba[outer_idx], 0, "outer corner must not overhang rounded rect");
        // Ensure visible crystal pixels exist inside the frost cluster.
        assert!(rgba.chunks_exact(4).any(|px| px[3] > 180));

        // Verify progressive radial crystal growth increases visible frost pixels monotonically.
        let early = build_tinted_corner_rgba(&tr, false, false, FrostCorner::TopRight, true, 1.0, 46.0, 46.0, 0.25);
        let mid = build_tinted_corner_rgba(&tr, false, false, FrostCorner::TopRight, true, 1.0, 46.0, 46.0, 0.60);
        let early_px = early.chunks_exact(4).filter(|px| px[3] > 20).count();
        let mid_px = mid.chunks_exact(4).filter(|px| px[3] > 20).count();
        let full_px = rgba.chunks_exact(4).filter(|px| px[3] > 20).count();
        assert!(early_px > 0 && early_px < mid_px && mid_px < full_px, "expected monotonic growth: {early_px} < {mid_px} < {full_px}");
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
    handles: [image::Handle; 5],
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

fn rasterize_fluffy_clump(
    dim: u32,
    lobes: &[(f32, f32, f32, f32)],
    noise_seed: u32,
    softness: f32,
    dark: bool,
) -> image::Handle {
    let w = dim as usize;
    let mut buf = vec![0u8; w * w * 4];
    for y in 0..w {
        let ny = ((y as f32 + 0.5) / (w as f32)) * 2.0 - 1.0;
        for x in 0..w {
            let nx = ((x as f32 + 0.5) / (w as f32)) * 2.0 - 1.0;
            let mut field = 0.0_f32;
            for &(cx, cy, rx, ry) in lobes {
                let dx = (nx - cx) / rx;
                let dy = (ny - cy) / ry;
                let d2 = dx * dx + dy * dy;
                // Smooth Gaussian puff accumulation so lobes fuse like real fluffy cotton/goose-feather snow.
                field += (-d2 * softness).exp();
            }
            // Organic wispy perimeter modulation via 2-octave fBm noise (eliminates geometric circle look).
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
                // Ori Baur's Reach moonlight snow tuft: luminous warm-cool white core, ice-cyan halo.
                let core = soft.powf(0.70);
                let r = 0.72 + (0.98 - 0.72) * core;
                let g = 0.88 + (0.99 - 0.88) * core;
                let b = 1.00;
                (r, g, b, soft * 0.94)
            } else {
                // Crisp alpine glacier-blue tuft on white paper with airy bright powdery center.
                let core = ((soft - 0.45) / 0.55).clamp(0.0, 1.0);
                let r = 0.50 + (0.82 - 0.50) * core;
                let g = 0.72 + (0.91 - 0.72) * core;
                let b = 0.94 + (0.99 - 0.94) * core;
                (r, g, b, soft * 0.86)
            };
            let idx = (y * w + x) * 4;
            buf[idx] = (r * 255.0).round() as u8;
            buf[idx + 1] = (g * 255.0).round() as u8;
            buf[idx + 2] = (b * 255.0).round() as u8;
            buf[idx + 3] = (a * 255.0).round() as u8;
        }
    }
    image::Handle::from_rgba(dim, dim, buf)
}

fn rasterize_ori_crystal_blossom(dim: u32, dark: bool) -> image::Handle {
    let w = dim as usize;
    let mut buf = vec![0u8; w * w * 4];
    for y in 0..w {
        let ny = ((y as f32 + 0.5) / (w as f32)) * 2.0 - 1.0;
        for x in 0..w {
            let nx = ((x as f32 + 0.5) / (w as f32)) * 2.0 - 1.0;
            let r = nx.hypot(ny);
            if r >= 0.98 {
                continue;
            }
            // Fold into 6-fold snow-crystal symmetry sector (-PI/6 .. +PI/6).
            let theta = ny.atan2(nx);
            let sector = (theta.rem_euclid(PI / 3.0) - PI / 6.0).abs();
            let px = r * sector.cos();
            let py = r * sector.sin();

            // Main feathered crystal arm along +X + 2 pairs of diagonal side plumes.
            let arm_d = py.abs() / (0.11 * (1.0 - px * 0.45).max(0.25));
            let arm = (-arm_d * arm_d * 2.6).exp() * ((0.86 - px) / 0.22).clamp(0.0, 1.0);

            // Side feather barb at px = 0.34 and px = 0.58 (angled 52 deg).
            let barb = |origin_x: f32, len: f32| -> f32 {
                let lx = px - origin_x;
                let ly = py;
                let ca = 0.62_f32;
                let sa = 0.78_f32;
                let along = lx * ca + ly * sa;
                let perp = (-lx * sa + ly * ca).abs();
                if along < -0.05 || along > len + 0.1 {
                    return 0.0;
                }
                let t = (along / len).clamp(0.0, 1.0);
                let width = 0.085 * (1.0 - t * 0.55);
                let along_mask = ((along + 0.04) / 0.06).clamp(0.0, 1.0)
                    * ((len + 0.06 - along) / 0.08).clamp(0.0, 1.0);
                (-(perp / width).powi(2) * 2.2).exp() * along_mask
            };

            let core_glow = (-r * r * 5.2).exp() * 0.72;
            let outer_aura = (-r * r * 2.4).exp() * 0.22;
            let crystal = (arm + barb(0.30, 0.30) * 0.78 + barb(0.54, 0.22) * 0.64)
                .clamp(0.0, 1.0);
            let density = (crystal * 0.88 + core_glow + outer_aura).clamp(0.0, 1.0)
                * ((0.96 - r) / 0.16).clamp(0.0, 1.0);
            if density <= 0.008 {
                continue;
            }
            let (cr, cg, cb, ca) = if dark {
                let hi = density.powf(0.68);
                (0.70 + 0.29 * hi, 0.89 + 0.11 * hi, 1.00, density * 0.92)
            } else {
                let hi = ((density - 0.5) / 0.5).clamp(0.0, 1.0);
                (0.46 + 0.38 * hi, 0.69 + 0.24 * hi, 0.93 + 0.06 * hi, density * 0.84)
            };
            let idx = (y * w + x) * 4;
            buf[idx] = (cr * 255.0).round() as u8;
            buf[idx + 1] = (cg * 255.0).round() as u8;
            buf[idx + 2] = (cb * 255.0).round() as u8;
            buf[idx + 3] = (ca * 255.0).round() as u8;
        }
    }
    image::Handle::from_rgba(dim, dim, buf)
}

fn ori_snow_sprites(dark: bool) -> &'static OriSnowSprites {
    static LIGHT: OnceLock<OriSnowSprites> = OnceLock::new();
    static DARK: OnceLock<OriSnowSprites> = OnceLock::new();
    let slot = if dark { &DARK } else { &LIGHT };
    slot.get_or_init(|| {
        // 0: Fluffy irregular goose-feather snow clump A
        let clump_a = rasterize_fluffy_clump(
            40,
            &[
                (-0.18, -0.06, 0.42, 0.34),
                (0.22, -0.10, 0.38, 0.30),
                (0.04, 0.18, 0.40, 0.32),
                (-0.32, 0.16, 0.28, 0.26),
                (0.36, 0.12, 0.26, 0.24),
                (0.02, -0.26, 0.28, 0.22),
            ],
            101,
            2.15,
            dark,
        );
        // 1: Elongated wind-swept goose-feather tuft B
        let clump_b = rasterize_fluffy_clump(
            40,
            &[
                (-0.34, 0.08, 0.36, 0.24),
                (-0.04, -0.06, 0.42, 0.28),
                (0.28, -0.10, 0.36, 0.24),
                (0.14, 0.18, 0.30, 0.22),
                (-0.18, -0.22, 0.24, 0.20),
            ],
            211,
            2.25,
            dark,
        );
        // 2: Soft Ori glowing 6-fold snow blossom
        let blossom = rasterize_ori_crystal_blossom(44, dark);
        // 3: Irregular small powder snow mote (far mist layer)
        let mote = rasterize_fluffy_clump(
            28,
            &[
                (-0.14, -0.08, 0.42, 0.36),
                (0.20, 0.10, 0.38, 0.34),
                (-0.06, 0.22, 0.32, 0.28),
            ],
            307,
            2.35,
            dark,
        );
        // 4: Wide out-of-focus foreground Baur's Reach bokeh snow tuft
        let bokeh = rasterize_fluffy_clump(
            56,
            &[
                (-0.20, -0.06, 0.52, 0.42),
                (0.22, 0.06, 0.50, 0.40),
                (0.02, 0.18, 0.46, 0.38),
                (-0.08, -0.20, 0.40, 0.34),
            ],
            409,
            1.45,
            dark,
        );
        OriSnowSprites {
            handles: [clump_a, clump_b, blossom, mote, bokeh],
        }
    })
}

struct SnowfallProgram<'a> {
    snow: &'a SnowState,
    dark: bool,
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
        let sprites = ori_snow_sprites(self.dark);

        for f in &self.snow.flakes {
            let sway_px =
                (self.snow.elapsed * f.sway_freq + f.phase).sin() * (f.sway_amp * w * 0.42);
            let x = (f.x * w + sway_px).rem_euclid(w);
            let y = f.y * h;

            // Fade smoothly near top and bottom edges so flakes never pop abruptly.
            let edge_fade = (y / 30.0).min(1.0) * ((h - y) / 40.0).clamp(0.0, 1.0);
            // Subtle Ori moonlight luminescence breathing shimmer.
            let shimmer = 0.86 + 0.14 * (self.snow.elapsed * f.twinkle_freq + f.phase).sin();
            let a = (f.alpha * edge_fade * shimmer).clamp(0.0, 1.0);
            if a <= 0.02 {
                continue;
            }

            let handle = &sprites.handles[(f.sprite_idx as usize).min(4)];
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

pub fn view_snowfall_overlay<'a>(snow: &'a SnowState, dark: bool) -> Element<'a, Message> {
    Canvas::new(SnowfallProgram { snow, dark })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

// =========================================================================
// 2. SCULPTED FLUFFY COMPOSER TOP-EDGE SNOWBANK (MULTI-OCTAVE + REAL DRIFT)
// =========================================================================

struct SnowdriftProgram<'a> {
    snow: &'a SnowState,
    dark: bool,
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
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        if w < 48.0 || h < 4.0 {
            return vec![frame.into_geometry()];
        }

        // Hug the composer's 16px rounded top corners smoothly.
        let inset = 11.0_f32.min(w * 0.06);
        let span = (w - inset * 2.0).max(1.0);
        let n = DRIFT_BUCKETS;
        let mut pts = Vec::with_capacity(n + 2);

        pts.push(Point::new(inset, h));
        for i in 0..n {
            let t = i as f32 / (n - 1) as f32;
            let x = inset + t * span;
            // Smooth rounded-shoulder snowbank taper over outer 4.5% of width.
            let edge_taper = {
                let d = t.min(1.0 - t);
                let ramp = (d / 0.048).clamp(0.0, 1.0);
                let s = ramp * ramp * (3.0 - 2.0 * ramp);
                s.powf(0.75)
            };
            // Multi-octave non-periodic alpine snow hills + fine powder crinkles (never a flat bar).
            let macro_hills = 8.4
                + 2.8 * (t * PI * 2.1 + 0.35).sin()
                + 2.1 * (t * PI * 4.7 + 1.85).cos()
                + 1.55 * (t * PI * 8.9 + 0.90).sin()
                + 1.05 * (t * PI * 15.3 + 2.40).cos()
                + 0.65 * (t * PI * 27.1 + 0.50).sin()
                + 0.42 * (t * PI * 43.0 + 1.20).cos();
            let acc = self.snow.drift[i] * 0.42;
            let raw_h = ((macro_hills * 0.78 + acc) * edge_taper).clamp(0.0, h - 2.2);
            pts.push(Point::new(x, h - raw_h));
        }
        pts.push(Point::new(w - inset, h));

        let build_ridge_poly = |y_offset: f32, extra_inset: f32| -> Path {
            Path::new(|b| {
                let left_x = inset + extra_inset;
                let right_x = w - inset - extra_inset;
                b.move_to(Point::new(left_x, h));
                if pts.len() >= 3 {
                    let first = Point::new(pts[1].x.max(left_x), (pts[1].y + y_offset).min(h));
                    b.line_to(first);
                    for i in 1..(pts.len() - 2) {
                        let p0 = Point::new(pts[i].x.clamp(left_x, right_x), (pts[i].y + y_offset).min(h));
                        let p1 = Point::new(
                            pts[i + 1].x.clamp(left_x, right_x),
                            (pts[i + 1].y + y_offset).min(h),
                        );
                        let mid = Point::new((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
                        b.quadratic_curve_to(p0, mid);
                    }
                    let last = Point::new(
                        pts[pts.len() - 2].x.min(right_x),
                        (pts[pts.len() - 2].y + y_offset).min(h),
                    );
                    b.line_to(last);
                }
                b.line_to(Point::new(right_x, h));
                b.close();
            })
        };

        // Pass 1: Whisper-soft powder mist halo just above the snow ridge for fluffy airiness.
        let powder_halo = build_ridge_poly(-1.8, 0.0);
        frame.fill(
            &powder_halo,
            if self.dark {
                Color::from_rgba(0.76, 0.90, 1.0, 0.14)
            } else {
                Color::from_rgba(0.74, 0.87, 0.99, 0.24)
            },
        );

        // Pass 2: Main sculpted snowbank with true vertical powdery volume gradient.
        let snow_fill = build_ridge_poly(0.0, 0.0);
        let grad = if self.dark {
            canvas::gradient::Linear::new(Point::new(0.0, 2.0), Point::new(0.0, h))
                .add_stop(0.00, Color::from_rgba(0.90, 0.96, 1.00, 0.82))
                .add_stop(0.32, Color::from_rgba(0.72, 0.85, 0.98, 0.66))
                .add_stop(0.76, Color::from_rgba(0.46, 0.64, 0.84, 0.48))
                .add_stop(1.00, Color::from_rgba(0.30, 0.47, 0.68, 0.36))
        } else {
            canvas::gradient::Linear::new(Point::new(0.0, 2.0), Point::new(0.0, h))
                .add_stop(0.00, Color::from_rgba(0.68, 0.81, 0.95, 0.78))
                .add_stop(0.34, Color::from_rgba(0.84, 0.91, 0.99, 0.88))
                .add_stop(0.78, Color::from_rgba(0.72, 0.84, 0.97, 0.76))
                .add_stop(1.00, Color::from_rgba(0.58, 0.75, 0.93, 0.68))
        };
        frame.fill(&snow_fill, grad);

        // Pass 3: Soft sunlit upper snow-crest belly + delicate top powder highlight contour.
        let inner_crest = build_ridge_poly(2.2, 5.0);
        frame.fill(
            &inner_crest,
            if self.dark {
                Color::from_rgba(0.92, 0.97, 1.0, 0.16)
            } else {
                Color::from_rgba(0.96, 0.985, 1.0, 0.56)
            },
        );

        let crest_line = Path::new(|b| {
            if pts.len() >= 3 {
                b.move_to(pts[0]);
                b.line_to(pts[1]);
                for i in 1..(pts.len() - 2) {
                    let mid = Point::new(
                        (pts[i].x + pts[i + 1].x) * 0.5,
                        (pts[i].y + pts[i + 1].y) * 0.5,
                    );
                    b.quadratic_curve_to(pts[i], mid);
                }
                b.line_to(pts[pts.len() - 2]);
                b.line_to(pts[pts.len() - 1]);
            }
        });
        frame.stroke(
            &crest_line,
            Stroke::default()
                .with_width(1.05)
                .with_color(if self.dark {
                    Color::from_rgba(0.92, 0.97, 1.0, 0.58)
                } else {
                    Color::from_rgba(0.56, 0.73, 0.92, 0.56)
                })
                .with_line_cap(LineCap::Round),
        );

        vec![frame.into_geometry()]
    }
}

pub fn view_composer_snowdrift<'a>(snow: &'a SnowState, dark: bool) -> Element<'a, Message> {
    Canvas::new(SnowdriftProgram { snow, dark })
        .width(Length::Fill)
        .height(Length::Fixed(22.0))
        .into()
}

// =========================================================================
// 3. PHOTOREALISTIC WINDOW-FROST FERN CORNERS (CACHED ALPHA MASK TEXTURES)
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

            // Sub-pixel anti-aliased rounded-corner SDF clipping so zero frost pixels
            // ever overhang outside the composer's 16px rounded corners.
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let wf = w as f32;
            let hf = h as f32;
            let sdf_cov = match corner {
                FrostCorner::TopRight if fx > wf - corner_rx && fy < corner_ry => {
                    let dx = (fx - (wf - corner_rx)) / corner_rx;
                    let dy = (corner_ry - fy) / corner_ry;
                    let d = dx.hypot(dy);
                    ((1.0 - d) / 0.045).clamp(0.0, 1.0)
                }
                FrostCorner::TopLeft if fx < corner_rx && fy < corner_ry => {
                    let dx = (corner_rx - fx) / corner_rx;
                    let dy = (corner_ry - fy) / corner_ry;
                    let d = dx.hypot(dy);
                    ((1.0 - d) / 0.045).clamp(0.0, 1.0)
                }
                FrostCorner::BottomLeft if fx < corner_rx && fy > hf - corner_ry => {
                    let dx = (corner_rx - fx) / corner_rx;
                    let dy = (fy - (hf - corner_ry)) / corner_ry;
                    let d = dx.hypot(dy);
                    ((1.0 - d) / 0.045).clamp(0.0, 1.0)
                }
                FrostCorner::BottomRight if fx > wf - corner_rx && fy > hf - corner_ry => {
                    let dx = (fx - (wf - corner_rx)) / corner_rx;
                    let dy = (fy - (hf - corner_ry)) / corner_ry;
                    let d = dx.hypot(dy);
                    ((1.0 - d) / 0.045).clamp(0.0, 1.0)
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
                let core = ((m - 0.55) / 0.45).clamp(0.0, 1.0);
                let r = (0.40 + (0.76 - 0.40) * core + tip_sparkle * 0.6).min(1.0);
                let g = (0.64 + (0.87 - 0.64) * core + tip_sparkle * 0.5).min(1.0);
                let b = (0.89 + (0.98 - 0.89) * core + tip_sparkle * 0.2).min(1.0);
                let a = (m.powf(0.86) * 0.82 * opacity * sdf_cov * grow_cov).clamp(0.0, 1.0);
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

#[derive(Debug)]
struct FrostThemeHandles {
    tr: image::Handle,
    bl: image::Handle,
    br: image::Handle,
    tl: image::Handle,
}

fn build_theme_frost_handles(dark: bool, growth: f32) -> Option<FrostThemeHandles> {
    let tr_mask = decode_gray_mask(FROST_TR_MASK_PNG)?;
    let bl_mask = decode_gray_mask(FROST_BL_MASK_PNG)?;

    // Restrained corner opacities & SDF radii calibrated to the 16px rounded composer corners.
    let tr_rgba = build_tinted_corner_rgba(
        &tr_mask,
        false,
        false,
        FrostCorner::TopRight,
        dark,
        if dark { 0.84 } else { 0.78 },
        46.0,
        46.0,
        growth,
    );
    let bl_rgba = build_tinted_corner_rgba(
        &bl_mask,
        false,
        false,
        FrostCorner::BottomLeft,
        dark,
        if dark { 0.56 } else { 0.58 },
        56.0,
        56.0,
        growth,
    );
    let br_rgba = build_tinted_corner_rgba(
        &bl_mask,
        true,
        false,
        FrostCorner::BottomRight,
        dark,
        if dark { 0.50 } else { 0.52 },
        64.0,
        64.0,
        growth,
    );
    let tl_rgba = build_tinted_corner_rgba(
        &tr_mask,
        true,
        false,
        FrostCorner::TopLeft,
        dark,
        if dark { 0.34 } else { 0.36 },
        74.0,
        74.0,
        growth,
    );

    Some(FrostThemeHandles {
        tr: image::Handle::from_rgba(tr_mask.width, tr_mask.height, tr_rgba),
        bl: image::Handle::from_rgba(bl_mask.width, bl_mask.height, bl_rgba),
        br: image::Handle::from_rgba(bl_mask.width, bl_mask.height, br_rgba),
        tl: image::Handle::from_rgba(tr_mask.width, tr_mask.height, tl_rgba),
    })
}

fn frost_handles(dark: bool) -> Option<&'static FrostThemeHandles> {
    static LIGHT_HANDLES: OnceLock<Option<FrostThemeHandles>> = OnceLock::new();
    static DARK_HANDLES: OnceLock<Option<FrostThemeHandles>> = OnceLock::new();
    let slot = if dark { &DARK_HANDLES } else { &LIGHT_HANDLES };
    slot.get_or_init(|| build_theme_frost_handles(dark, 1.0)).as_ref()
}

struct ComposerFrostProgram<'a> {
    snow: &'a SnowState,
    dark: bool,
    radius: f32,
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
            let r = self.radius.min(h * 0.45).min(w * 0.25);

            let (fr, fg, fb) = if self.dark {
                (0.76_f32, 0.90_f32, 1.00_f32)
            } else {
                (0.46_f32, 0.68_f32, 0.92_f32)
            };
            let (mr, mg, mb) = if self.dark {
                (0.64_f32, 0.82_f32, 0.99_f32)
            } else {
                (0.70_f32, 0.84_f32, 0.98_f32)
            };

            // 1. Restrained photorealistic fern window-frost textures crystallizing in place from the 4 corners.
            let handles = if frost >= 0.999 {
                frost_handles(self.dark)
            } else {
                self.snow
                    .growing_handles
                    .as_ref()
                    .or_else(|| frost_handles(self.dark))
            };
            if let Some(handles) = handles {
                // Top-right hero fern cluster (compact, keeps center & bottom controls clear).
                let tr_h = (h * 0.70).clamp(44.0, 82.0);
                let tr_w = (tr_h * (380.0 / 220.0)).min(w * 0.21);
                frame.draw_image(
                    Rectangle::new(Point::new(w - tr_w, 0.0), Size::new(tr_w, tr_h)),
                    &handles.tr,
                );

                // Bottom-left restrained frost wisp tucked neatly behind `+`.
                let bl_h = (h * 0.54).clamp(36.0, 62.0);
                let bl_w = (bl_h * (360.0 / 210.0)).min(w * 0.16);
                frame.draw_image(
                    Rectangle::new(Point::new(0.0, h - bl_h), Size::new(bl_w, bl_h)),
                    &handles.bl,
                );

                // Bottom-right restrained frost wisp tucked neatly behind send button.
                let br_h = (h * 0.48).clamp(34.0, 56.0);
                let br_w = (br_h * (360.0 / 210.0)).min(w * 0.14);
                frame.draw_image(
                    Rectangle::new(Point::new(w - br_w, h - br_h), Size::new(br_w, br_h)),
                    &handles.br,
                );

                // Top-left whisper-light frost accent.
                let tl_h = (h * 0.42).clamp(30.0, 48.0);
                let tl_w = (tl_h * (380.0 / 220.0)).min(w * 0.12);
                frame.draw_image(
                    Rectangle::new(Point::new(0.0, 0.0), Size::new(tl_w, tl_h)),
                    &handles.tl,
                );
            }

            // 2. Delicate frosted glass double rim settling around the rounded composer pill.
            let inner_rim = Path::rounded_rectangle(
                Point::new(0.75, 0.75),
                Size::new((w - 1.5).max(1.0), (h - 1.5).max(1.0)),
                r.into(),
            );
            frame.stroke(
                &inner_rim,
                Stroke::default()
                    .with_width(1.2)
                    .with_color(Color::from_rgba(
                        fr,
                        fg,
                        fb,
                        (if self.dark { 0.40 } else { 0.48 }) * eased,
                    )),
            );
            let soft_glow = Path::rounded_rectangle(
                Point::new(2.0, 2.0),
                Size::new((w - 4.0).max(1.0), (h - 4.0).max(1.0)),
                (r - 1.5).max(4.0).into(),
            );
            frame.stroke(
                &soft_glow,
                Stroke::default()
                    .with_width(2.2)
                    .with_color(Color::from_rgba(
                        mr,
                        mg,
                        mb,
                        (if self.dark { 0.16 } else { 0.20 }) * eased,
                    )),
            );
        });

        vec![geom]
    }
}

pub fn view_composer_frost_overlay<'a>(
    snow: &'a SnowState,
    dark: bool,
    radius: f32,
) -> Element<'a, Message> {
    Canvas::new(ComposerFrostProgram { snow, dark, radius })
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
