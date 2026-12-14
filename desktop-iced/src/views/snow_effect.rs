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
    Alignment, Color, Element, Event, Length, Padding, Point, Rectangle, Renderer, Size, Theme,
    Vector, mouse,
};
use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

const FLAKE_COUNT: usize = 84;
const DRIFT_BUCKETS: usize = 96;
const MAX_DRIFT_HEIGHT: f32 = 9.8;

#[derive(Clone, Debug)]
struct SnowFlake {
    x: f32,
    y: f32,
    radius: f32,
    speed_y: f32,
    sway_amp: f32,
    sway_freq: f32,
    phase: f32,
    alpha: f32,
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
        let mut rng = Lcg::new(0x5A0B_2026_u64);
        let mut flakes = Vec::with_capacity(FLAKE_COUNT);
        for i in 0..FLAKE_COUNT {
            let layer = if i < 34 {
                0
            } else if i < 66 {
                1
            } else {
                2
            };
            let (radius, speed_y, sway_amp, alpha) = match layer {
                0 => (
                    rng.range(1.0, 1.55),
                    rng.range(0.018, 0.030),
                    rng.range(0.006, 0.014),
                    rng.range(0.28, 0.44),
                ),
                1 => (
                    rng.range(1.65, 2.35),
                    rng.range(0.030, 0.048),
                    rng.range(0.012, 0.022),
                    rng.range(0.46, 0.68),
                ),
                _ => (
                    rng.range(2.45, 3.35),
                    rng.range(0.046, 0.068),
                    rng.range(0.018, 0.030),
                    rng.range(0.60, 0.84),
                ),
            };
            flakes.push(SnowFlake {
                x: rng.next_f32(),
                y: rng.next_f32(),
                radius,
                speed_y,
                sway_amp,
                sway_freq: rng.range(0.65, 1.85),
                phase: rng.range(0.0, TAU),
                alpha,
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
        let wind = 0.0065 * (self.elapsed * 0.35).sin();

        for (idx, f) in self.flakes.iter_mut().enumerate() {
            f.y += f.speed_y * dt;
            let sway = (self.elapsed * f.sway_freq + f.phase).cos() * f.sway_amp * 0.55;
            f.x = (f.x + (wind + sway) * dt).rem_euclid(1.0);

            if f.y >= 1.0 {
                f.y -= 1.0;
                // Deposit snow onto the composer top-edge heightfield.
                let composer_u = ((f.x - 0.08) / 0.84).clamp(0.0, 0.9999);
                let bucket = (composer_u * DRIFT_BUCKETS as f32) as usize;
                let mass = 0.24 + f.radius * 0.14;
                self.drift[bucket] = (self.drift[bucket] + mass).min(MAX_DRIFT_HEIGHT);
                if bucket > 0 {
                    self.drift[bucket - 1] =
                        (self.drift[bucket - 1] + mass * 0.55).min(MAX_DRIFT_HEIGHT);
                }
                if bucket + 1 < DRIFT_BUCKETS {
                    self.drift[bucket + 1] =
                        (self.drift[bucket + 1] + mass * 0.55).min(MAX_DRIFT_HEIGHT);
                }
                deposited = true;
                // Gently re-scatter x so flakes never form repeating vertical streaks.
                f.x = (f.x + 0.173 + (idx as f32) * 0.0117).rem_euclid(1.0);
            }
        }

        // Gentle baseline organic wave + sandpile relaxation so the ridge stays soft and natural.
        if deposited {
            let mut next = self.drift;
            for i in 0..DRIFT_BUCKETS {
                let left = if i > 0 { self.drift[i - 1] } else { self.drift[i] * 0.7 };
                let right = if i + 1 < DRIFT_BUCKETS {
                    self.drift[i + 1]
                } else {
                    self.drift[i] * 0.7
                };
                let avg = left * 0.23 + self.drift[i] * 0.54 + right * 0.23;
                next[i] = (avg * 0.9994).min(MAX_DRIFT_HEIGHT);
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
// 1. FALLING SNOWFLAKES OVERLAY (100% mouse pass-through)
// =========================================================================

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

        // Soft winter ice-blue on light paper, luminous frost-white on dark ink.
        let (cr, cg, cb) = if self.dark {
            (0.80_f32, 0.90_f32, 1.00_f32)
        } else {
            (0.45_f32, 0.69_f32, 0.93_f32)
        };
        let (hr, hg, hb) = if self.dark {
            (0.95_f32, 0.98_f32, 1.00_f32)
        } else {
            (0.68_f32, 0.84_f32, 0.98_f32)
        };

        for f in &self.snow.flakes {
            let sway_px = (self.snow.elapsed * f.sway_freq + f.phase).sin() * (f.sway_amp * w * 0.45);
            let x = (f.x * w + sway_px).rem_euclid(w);
            let y = f.y * h;

            // Fade smoothly near top and bottom edges so flakes never pop abruptly.
            let edge_fade = (y / 28.0).min(1.0) * ((h - y) / 36.0).clamp(0.0, 1.0);
            let a = f.alpha * edge_fade;
            if a <= 0.02 {
                continue;
            }

            if f.layer == 2 {
                let halo = Path::circle(Point::new(x, y), f.radius * 1.85);
                frame.fill(&halo, Color::from_rgba(hr, hg, hb, a * 0.24));
            }
            let dot = Path::circle(Point::new(x, y), f.radius);
            frame.fill(&dot, Color::from_rgba(cr, cg, cb, a));

            if f.radius >= 2.0 {
                let core = Path::circle(
                    Point::new(x - f.radius * 0.22, y - f.radius * 0.22),
                    f.radius * 0.42,
                );
                frame.fill(&core, Color::from_rgba(1.0, 1.0, 1.0, a * 0.55));
            }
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
// 2. COMPOSER TOP-EDGE ACCUMULATING SNOWDRIFT RIDGE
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
        if w < 48.0 || h < 2.0 {
            return vec![frame.into_geometry()];
        }

        // Inset horizontally to sit cleanly atop the composer's 20px rounded corners.
        let inset = 14.0_f32.min(w * 0.08);
        let span = (w - inset * 2.0).max(1.0);
        let n = DRIFT_BUCKETS;
        let mut pts = Vec::with_capacity(n + 2);

        pts.push(Point::new(inset, h));
        for i in 0..n {
            let t = i as f32 / (n - 1) as f32;
            let x = inset + t * span;
            // Smooth cosine taper at both ends so the snowbank hugs the rounded border organically.
            let edge_taper = {
                let d = t.min(1.0 - t);
                let ramp = (d / 0.065).clamp(0.0, 1.0);
                0.5 - 0.5 * (ramp * PI).cos()
            };
            // Gentle natural mound contour blended with real accumulated snow buckets.
            let organic = 3.8
                + 1.85 * (t * PI * 3.0 + 0.5).sin().abs()
                + 1.15 * (t * PI * 7.0 + 1.3).cos().abs()
                + 0.65 * (t * PI * 13.0 + 0.2).sin().abs();
            let raw_h = ((self.snow.drift[i] * 0.7 + organic * 0.58) * edge_taper).min(h - 1.2);
            pts.push(Point::new(x, h - raw_h));
        }
        pts.push(Point::new(w - inset, h));

        // Build smooth closed snowbank polygon using quadratic curve midpoints.
        let snow_fill = Path::new(|b| {
            b.move_to(Point::new(inset, h));
            if pts.len() >= 3 {
                b.line_to(pts[1]);
                for i in 1..(pts.len() - 2) {
                    let mid = Point::new(
                        (pts[i].x + pts[i + 1].x) * 0.5,
                        (pts[i].y + pts[i + 1].y) * 0.5,
                    );
                    b.quadratic_curve_to(pts[i], mid);
                }
                b.line_to(pts[pts.len() - 2]);
            }
            b.line_to(Point::new(w - inset, h));
            b.close();
        });

        let body_color = if self.dark {
            Color::from_rgba(0.68, 0.83, 0.99, 0.30)
        } else {
            Color::from_rgba(0.58, 0.76, 0.95, 0.44)
        };
        frame.fill(&snow_fill, body_color);

        // Soft luminous inner snow highlight band.
        let crest_fill = Path::new(|b| {
            b.move_to(Point::new(inset + 4.0, h));
            for i in 1..(pts.len() - 2) {
                let p0 = Point::new(pts[i].x, (pts[i].y + 1.5).min(h));
                let p1 = Point::new(pts[i + 1].x, (pts[i + 1].y + 1.5).min(h));
                let mid = Point::new((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
                if i == 1 {
                    b.line_to(p0);
                }
                b.quadratic_curve_to(p0, mid);
            }
            b.line_to(Point::new(w - inset - 4.0, h));
            b.close();
        });
        let highlight_color = if self.dark {
            Color::from_rgba(0.86, 0.93, 1.0, 0.24)
        } else {
            Color::from_rgba(0.88, 0.94, 1.0, 0.68)
        };
        frame.fill(&crest_fill, highlight_color);

        // Crisp upper contour stroke along the snow crest.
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
        let rim_color = if self.dark {
            Color::from_rgba(0.76, 0.89, 1.0, 0.52)
        } else {
            Color::from_rgba(0.49, 0.69, 0.91, 0.58)
        };
        frame.stroke(
            &crest_line,
            Stroke::default()
                .with_width(1.15)
                .with_color(rim_color)
                .with_line_cap(LineCap::Round),
        );

        vec![frame.into_geometry()]
    }
}

pub fn view_composer_snowdrift<'a>(snow: &'a SnowState, dark: bool) -> Element<'a, Message> {
    Canvas::new(SnowdriftProgram { snow, dark })
        .width(Length::Fill)
        .height(Length::Fixed(12.0))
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
