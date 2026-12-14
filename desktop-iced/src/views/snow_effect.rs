//! Dynamic winter snow effect: drifting parallax snowflakes, 1D heightfield snowdrift
//! accumulating along the composer top edge, and cached fractal frost crystals tucked
//! into the composer's four rounded corners.
//!
//! All canvas layers are strictly non-interactive (100% mouse/keyboard pass-through)
//! and cross-platform (`wgpu` + `tiny-skia` software fallback).

use crate::state::Message;
use crate::theme::{Palette, flat_button, rgba};
use crate::views::ui_font;
use iced::widget::canvas::{self, Canvas, Frame, Geometry, LineCap, Path, Stroke};
use iced::widget::{button, container, row, text};
use iced::{Alignment, Color, Element, Length, Padding, Point, Rectangle, Renderer, Size, Theme};
use std::f32::consts::{PI, TAU};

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
        if enabled && self.drift.iter().copied().fold(0.0_f32, f32::max) < 1.5 {
            self.prewarm(65);
        }
    }

    pub fn clear_cache(&self) {
        self.frost_cache.clear();
    }

    /// Advance simulation deterministically so toggling on (or headless preview)
    /// immediately exhibits natural undulating snowdrifts and frosted corners.
    pub fn prewarm(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.tick(1.0 / 30.0);
        }
        self.frost_cache.clear();
    }

    pub fn tick(&mut self, dt: f32) {
        let dt = dt.clamp(0.005, 0.10);
        self.elapsed += dt;
        let prev_frost = self.frost_progress;
        self.frost_progress = (self.frost_progress + dt * 0.14).min(1.0);
        if (self.frost_progress - prev_frost).abs() > 0.03
            || (self.frost_progress >= 1.0 && prev_frost < 1.0)
        {
            self.frost_cache.clear();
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
// 3. CACHED FRACTAL FROST CRYSTALS INSIDE COMPOSER CORNERS
// =========================================================================

struct ComposerFrostProgram<'a> {
    snow: &'a SnowState,
    dark: bool,
    radius: f32,
}

fn draw_frost_branch(
    frame: &mut Frame<Renderer>,
    origin: Point,
    angle: f32,
    length: f32,
    depth: u8,
    alpha: f32,
    color_rgb: (f32, f32, f32),
    bounds: Size,
    rng: &mut Lcg,
) {
    if depth == 0 || length < 3.0 || alpha < 0.03 {
        return;
    }
    let end = Point::new(
        (origin.x + angle.cos() * length).clamp(1.5, bounds.width - 1.5),
        (origin.y + angle.sin() * length).clamp(1.5, bounds.height - 1.5),
    );
    let seg = Path::line(origin, end);
    let width = match depth {
        3 => 1.05,
        2 => 0.78,
        _ => 0.55,
    };
    frame.stroke(
        &seg,
        Stroke::default()
            .with_width(width)
            .with_color(Color::from_rgba(color_rgb.0, color_rgb.1, color_rgb.2, alpha))
            .with_line_cap(LineCap::Round),
    );

    // Delicate ice crystal tip spark on fine needles.
    if depth == 1 && rng.next_f32() > 0.45 {
        let dot = Path::circle(end, rng.range(0.55, 1.05));
        frame.fill(
            &dot,
            Color::from_rgba(color_rgb.0, color_rgb.1, color_rgb.2, alpha * 0.85),
        );
    }

    // Spawn 2..3 feathery dendritic side shoots along the main needle.
    let twigs = if depth >= 3 { 3 } else { 2 };
    for i in 0..twigs {
        let frac = 0.32 + 0.28 * (i as f32) + rng.range(-0.05, 0.05);
        let pivot = Point::new(
            origin.x + (end.x - origin.x) * frac,
            origin.y + (end.y - origin.y) * frac,
        );
        let spread = rng.range(0.52, 0.88);
        let child_len = length * rng.range(0.42, 0.62);
        let child_alpha = alpha * rng.range(0.62, 0.80);
        draw_frost_branch(
            frame,
            pivot,
            angle + spread,
            child_len,
            depth - 1,
            child_alpha,
            color_rgb,
            bounds,
            rng,
        );
        draw_frost_branch(
            frame,
            pivot,
            angle - spread,
            child_len,
            depth - 1,
            child_alpha,
            color_rgb,
            bounds,
            rng,
        );
    }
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
        let frost = self.snow.frost_progress.clamp(0.15, 1.0);
        let geom = self.snow.frost_cache.draw(renderer, bounds.size(), |frame| {
            let w = bounds.width;
            let h = bounds.height;
            if w < 64.0 || h < 36.0 {
                return;
            }
            let r = self.radius.min(h * 0.45).min(w * 0.25);

            let (fr, fg, fb) = if self.dark {
                (0.72_f32, 0.87_f32, 1.00_f32)
            } else {
                (0.48_f32, 0.70_f32, 0.93_f32)
            };
            let (mr, mg, mb) = if self.dark {
                (0.64_f32, 0.82_f32, 0.99_f32)
            } else {
                (0.72_f32, 0.85_f32, 0.98_f32)
            };

            // Helper: point on the inner rounded-rect corner arc so zero strokes ever poke outside.
            let arc_pt = |cx: f32, cy: f32, ang: f32| -> Point {
                let rad = (r - 1.5).max(4.0);
                Point::new(cx + ang.cos() * rad, cy + ang.sin() * rad)
            };

            // 1. Soft frosty corner mist (kept strictly inside the rounded corners, never muddying center text).
            let mist_zones: [(Point, f32, f32); 4] = [
                (Point::new(w - r - 10.0, r + 4.0), 34.0, 1.00),          // top-right (richest)
                (Point::new(w - r - 10.0, h - r - 4.0), 30.0, 0.85),      // bottom-right
                (Point::new(r + 10.0, r + 4.0), 26.0, 0.52),              // top-left (subtle)
                (Point::new(r + 10.0, h - r - 4.0), 28.0, 0.68),          // bottom-left
            ];
            for (center, max_r, weight) in mist_zones {
                for step in [1.0_f32, 0.70, 0.44] {
                    let rad = max_r * step;
                    let mist_a = 0.055 * weight * frost * (1.2 - step * 0.35);
                    let blob = Path::circle(center, rad);
                    frame.fill(&blob, Color::from_rgba(mr, mg, mb, mist_a));
                }
            }

            // 2. Deterministic dendritic frost fern crystals radiating inward from all 4 corner arcs.
            let mut rng = Lcg::new(0xF805_7C1E_u64);
            let tr = (w - r, r);
            let br = (w - r, h - r);
            let bl = (r, h - r);
            let tl = (r, r);
            let stems: [(Point, f32, f32, u8, f32); 14] = [
                // Top-right cluster (signature frost corner)
                (arc_pt(tr.0, tr.1, -PI * 0.25), PI * 0.78, 56.0, 3, 0.46),
                (arc_pt(tr.0, tr.1, -PI * 0.42), PI * 0.68, 40.0, 3, 0.36),
                (arc_pt(tr.0, tr.1, -PI * 0.08), PI * 0.90, 46.0, 3, 0.38),
                (Point::new(w - r - 18.0, 2.0), PI * 0.62, 26.0, 2, 0.26),
                (Point::new(w - 2.0, r + 16.0), PI * 0.98, 30.0, 2, 0.26),
                // Bottom-right cluster
                (arc_pt(br.0, br.1, PI * 0.25), -PI * 0.78, 46.0, 3, 0.38),
                (arc_pt(br.0, br.1, PI * 0.42), -PI * 0.68, 32.0, 2, 0.30),
                (arc_pt(br.0, br.1, PI * 0.08), -PI * 0.92, 34.0, 2, 0.30),
                // Bottom-left cluster
                (arc_pt(bl.0, bl.1, PI * 0.75), -PI * 0.22, 44.0, 3, 0.36),
                (arc_pt(bl.0, bl.1, PI * 0.58), -PI * 0.32, 30.0, 2, 0.28),
                (arc_pt(bl.0, bl.1, PI * 0.92), -PI * 0.08, 32.0, 2, 0.26),
                // Top-left cluster (lighter so typing cursor stays crisp)
                (arc_pt(tl.0, tl.1, -PI * 0.75), PI * 0.22, 34.0, 2, 0.28),
                (arc_pt(tl.0, tl.1, -PI * 0.58), PI * 0.32, 24.0, 2, 0.22),
                (arc_pt(tl.0, tl.1, -PI * 0.92), PI * 0.08, 24.0, 2, 0.22),
            ];
            for (origin, angle, len, depth, alpha) in stems {
                let scaled_len = len * (0.75 + 0.25 * frost) * (w / 720.0).clamp(0.65, 1.15);
                draw_frost_branch(
                    frame,
                    origin,
                    angle,
                    scaled_len,
                    depth,
                    alpha * frost,
                    (fr, fg, fb),
                    bounds.size(),
                    &mut rng,
                );
            }

            // 3. Delicate frosted glass double rim hugging the rounded composer pill.
            let inner_rim = Path::rounded_rectangle(
                Point::new(0.75, 0.75),
                Size::new((w - 1.5).max(1.0), (h - 1.5).max(1.0)),
                r.into(),
            );
            frame.stroke(
                &inner_rim,
                Stroke::default()
                    .with_width(1.2)
                    .with_color(Color::from_rgba(fr, fg, fb, (if self.dark { 0.36 } else { 0.48 }) * frost)),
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
                    .with_color(Color::from_rgba(mr, mg, mb, (if self.dark { 0.14 } else { 0.20 }) * frost)),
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
