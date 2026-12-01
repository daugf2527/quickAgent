use crate::font_engine::RasterizedText;
use crate::theme::{flat_surface, leaf_dual_radius};
use iced::widget::image::{FilterMethod, Handle as ImageHandle};
use iced::widget::{container, image, stack, text};
use iced::{Alignment, Color, Element, Length};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Cached Mac-2x rasterized text bitmap ready for zero-cost frame rendering.
#[derive(Debug, Clone)]
pub struct CachedMacText {
    pub handle: ImageHandle,
    pub logical_width: f32,
    pub logical_height: f32,
}

impl From<RasterizedText> for CachedMacText {
    fn from(r: RasterizedText) -> Self {
        Self {
            handle: ImageHandle::from_rgba(r.pixel_width, r.pixel_height, r.pixels),
            logical_width: r.logical_width,
            logical_height: r.logical_height,
        }
    }
}

impl CachedMacText {
    pub fn view<'a, M: 'a>(&self) -> Element<'a, M> {
        image(self.handle.clone())
            .width(Length::Fixed(self.logical_width))
            .height(Length::Fixed(self.logical_height))
            .content_fit(iced::ContentFit::Contain)
            .filter_method(FilterMethod::Linear)
            .into()
    }
}

/// Tiny brand dual-leaf dot (`8x8` or `9x9`) replacing generic round bullets.
pub fn leaf_dot<'a, M: 'a>(size: f32, color: Color) -> Element<'a, M> {
    container(iced::widget::space())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_| flat_surface(color, leaf_dual_radius()))
        .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct RingCacheKey {
    size_px: u16,
    stroke_tenths: u16,
    /// Quantized sweep in 0..=200 (0.5% steps) so arcs stay visually exact with tiny cache size.
    step_200: u16,
    track_rgba: [u8; 4],
    accent_rgba: [u8; 4],
}

fn color_to_rgba8(c: Color) -> [u8; 4] {
    [
        (c.r * 255.0).round().clamp(0.0, 255.0) as u8,
        (c.g * 255.0).round().clamp(0.0, 255.0) as u8,
        (c.b * 255.0).round().clamp(0.0, 255.0) as u8,
        (c.a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Build an exact cubic-Bezier clockwise circular arc starting at `start_rad` sweeping `sweep_rad`
/// (with `<= PI/2` per segment so radial error stays < 0.0003 * radius).
fn build_clockwise_arc(
    cx: f32,
    cy: f32,
    radius: f32,
    start_rad: f32,
    sweep_rad: f32,
) -> Option<tiny_skia::Path> {
    if sweep_rad <= 0.0001 {
        return None;
    }
    if sweep_rad >= std::f32::consts::TAU - 0.01 {
        return tiny_skia::PathBuilder::from_circle(cx, cy, radius);
    }

    let segments = ((sweep_rad / std::f32::consts::FRAC_PI_2).ceil() as usize).clamp(1, 4);
    let seg_angle = sweep_rad / segments as f32;
    let k = (4.0 / 3.0) * (seg_angle * 0.25).tan() * radius;

    let mut pb = tiny_skia::PathBuilder::new();
    let mut a0 = start_rad;
    let (s0, c0) = a0.sin_cos();
    pb.move_to(cx + radius * c0, cy + radius * s0);

    for _ in 0..segments {
        let a1 = a0 + seg_angle;
        let (sa0, ca0) = a0.sin_cos();
        let (sa1, ca1) = a1.sin_cos();

        let p0x = cx + radius * ca0;
        let p0y = cy + radius * sa0;
        let p3x = cx + radius * ca1;
        let p3y = cy + radius * sa1;

        let c1x = p0x - k * sa0;
        let c1y = p0y + k * ca0;
        let c2x = p3x + k * sa1;
        let c2y = p3y - k * ca1;

        pb.cubic_to(c1x, c1y, c2x, c2y, p3x, p3y);
        a0 = a1;
    }
    pb.finish()
}

/// Rasterize an anti-aliased circular progress ring at 4x logical supersampling via `tiny-skia`,
/// box-downsample to 2x target pixels in premultiplied space, un-premultiply to straight RGBA8,
/// and bleed transparent neighbor RGB so `iced_wgpu` renders razor-sharp rings with zero dark halo.
fn rasterize_progress_ring_straight_rgba(
    size_px: u32,
    stroke_w: f32,
    ratio: f32,
    track_rgba: [u8; 4],
    accent_rgba: [u8; 4],
) -> Option<(u32, Vec<u8>)> {
    let dst_px = (size_px.saturating_mul(2)).clamp(24, 96);
    let hi_px = dst_px.saturating_mul(2); // 4x logical resolution
    let scale = hi_px as f32 / size_px.max(1) as f32;

    let mut pixmap = tiny_skia::Pixmap::new(hi_px, hi_px)?;
    let cx = hi_px as f32 * 0.5;
    let cy = hi_px as f32 * 0.5;
    let stroke_hi = (stroke_w * scale).max(1.5);
    // Leave 0.65 logical px outer safety margin so AA fringe never touches pixmap border
    let radius = ((size_px as f32 * 0.5 - stroke_w * 0.5 - 0.65) * scale).max(2.0);

    let mut track_paint = tiny_skia::Paint::default();
    track_paint.anti_alias = true;
    track_paint.set_color(tiny_skia::Color::from_rgba8(
        track_rgba[0],
        track_rgba[1],
        track_rgba[2],
        track_rgba[3],
    ));
    let track_stroke = tiny_skia::Stroke {
        width: stroke_hi,
        line_cap: tiny_skia::LineCap::Round,
        ..tiny_skia::Stroke::default()
    };
    if let Some(full) = tiny_skia::PathBuilder::from_circle(cx, cy, radius) {
        pixmap.stroke_path(
            &full,
            &track_paint,
            &track_stroke,
            tiny_skia::Transform::identity(),
            None,
        );
    }

    let clamped = ratio.clamp(0.0, 1.0);
    if clamped > 0.001 {
        let effective = clamped.max(0.03);
        let sweep = effective * std::f32::consts::TAU;
        if let Some(arc) = build_clockwise_arc(cx, cy, radius, -std::f32::consts::FRAC_PI_2, sweep)
        {
            let mut accent_paint = tiny_skia::Paint::default();
            accent_paint.anti_alias = true;
            accent_paint.set_color(tiny_skia::Color::from_rgba8(
                accent_rgba[0],
                accent_rgba[1],
                accent_rgba[2],
                accent_rgba[3],
            ));
            let accent_stroke = tiny_skia::Stroke {
                width: stroke_hi,
                line_cap: tiny_skia::LineCap::Round,
                ..tiny_skia::Stroke::default()
            };
            pixmap.stroke_path(
                &arc,
                &accent_paint,
                &accent_stroke,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }

    // 1. Box-filter 2x2 from 4x supersampled premultiplied RGBA -> 2x target straight RGBA
    let src = pixmap.data();
    let mut out = vec![0u8; (dst_px * dst_px * 4) as usize];
    for y in 0..dst_px {
        for x in 0..dst_px {
            let mut pr = 0u32;
            let mut pg = 0u32;
            let mut pb = 0u32;
            let mut pa = 0u32;
            for oy in 0..2u32 {
                let sy = y * 2 + oy;
                for ox in 0..2u32 {
                    let sx = x * 2 + ox;
                    let i = ((sy * hi_px + sx) * 4) as usize;
                    pr += src[i] as u32;
                    pg += src[i + 1] as u32;
                    pb += src[i + 2] as u32;
                    pa += src[i + 3] as u32;
                }
            }
            let a = (pa + 2) / 4;
            let di = ((y * dst_px + x) * 4) as usize;
            if a == 0 {
                out[di..di + 4].fill(0);
            } else {
                out[di] = ((pr * 255 + pa / 2) / pa).min(255) as u8;
                out[di + 1] = ((pg * 255 + pa / 2) / pa).min(255) as u8;
                out[di + 2] = ((pb * 255 + pa / 2) / pa).min(255) as u8;
                out[di + 3] = a.min(255) as u8;
            }
        }
    }

    // 2. Bleed neighbor RGB into transparent pixels (2 passes) to prevent dark bilinear fringes
    let w = dst_px as usize;
    let h = dst_px as usize;
    let mut has_color: Vec<bool> = (0..w * h).map(|i| out[i * 4 + 3] > 0).collect();
    for _ in 0..2 {
        let prev = out.clone();
        let prev_has = has_color.clone();
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if prev_has[idx] {
                    continue;
                }
                let mut sr = 0u32;
                let mut sg = 0u32;
                let mut sb = 0u32;
                let mut cnt = 0u32;
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as isize + dx;
                        let ny = y as isize + dy;
                        if nx >= 0 && nx < w as isize && ny >= 0 && ny < h as isize {
                            let ni = ny as usize * w + nx as usize;
                            if prev_has[ni] {
                                sr += prev[ni * 4] as u32;
                                sg += prev[ni * 4 + 1] as u32;
                                sb += prev[ni * 4 + 2] as u32;
                                cnt += 1;
                            }
                        }
                    }
                }
                if cnt > 0 {
                    out[idx * 4] = (sr / cnt) as u8;
                    out[idx * 4 + 1] = (sg / cnt) as u8;
                    out[idx * 4 + 2] = (sb / cnt) as u8;
                    has_color[idx] = true;
                }
            }
        }
    }

    Some((dst_px, out))
}

fn cached_ring_handle(
    size_px: u16,
    stroke_w: f32,
    ratio: f32,
    track: Color,
    accent: Color,
) -> ImageHandle {
    let clamped = ratio.clamp(0.0, 1.0);
    let step_200 = (clamped * 200.0).round().clamp(0.0, 200.0) as u16;
    let stroke_tenths = (stroke_w * 10.0).round().clamp(10.0, 80.0) as u16;
    let track_rgba = color_to_rgba8(track);
    let accent_rgba = color_to_rgba8(accent);
    let key = RingCacheKey {
        size_px,
        stroke_tenths,
        step_200,
        track_rgba,
        accent_rgba,
    };

    static CACHE: OnceLock<Mutex<HashMap<RingCacheKey, ImageHandle>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(h) = guard.get(&key)
    {
        return h.clone();
    }

    let handle = match rasterize_progress_ring_straight_rgba(
        size_px as u32,
        stroke_tenths as f32 / 10.0,
        step_200 as f32 / 200.0,
        track_rgba,
        accent_rgba,
    ) {
        Some((px, rgba)) => ImageHandle::from_rgba(px, px, rgba),
        None => ImageHandle::from_rgba(1, 1, vec![0, 0, 0, 0]),
    };

    if let Ok(mut guard) = cache.lock() {
        // Bound cache growth defensively if themes/colors cycle heavily
        if guard.len() > 512 {
            guard.clear();
        }
        guard.insert(key, handle.clone());
    }
    handle
}

fn crisp_ring_widget<'a, M: 'a>(
    size_px: u16,
    stroke_w: f32,
    ratio: f32,
    track: Color,
    accent: Color,
) -> Element<'a, M> {
    let handle = cached_ring_handle(size_px, stroke_w, ratio, track, accent);
    image(handle)
        .width(Length::Fixed(size_px as f32))
        .height(Length::Fixed(size_px as f32))
        .filter_method(FilterMethod::Linear)
        .into()
}

/// Crisp 4x-supersampled circular progress ring for the composer context-usage indicator.
pub fn context_ring<'a, M: 'a>(ratio: f32, track: Color, accent: Color) -> Element<'a, M> {
    crisp_ring_widget(18, 2.5, ratio, track, accent)
}

/// Editorial 24x24 circular progress ring for the bottom-docked Task Plan panel,
/// showing either a crisp checkmark at 100% completion or centered tabular percent.
pub fn plan_progress_ring<'a, M: 'a>(
    ratio: f32,
    all_done: bool,
    blocked: bool,
    track: Color,
    accent: Color,
    check_hex: &str,
    pct_color: Color,
) -> Element<'a, M> {
    let ring: Element<'a, M> = crisp_ring_widget(
        24,
        2.6,
        if all_done { 1.0 } else { ratio.clamp(0.0, 1.0) },
        track,
        accent,
    );

    let center: Element<'a, M> = if all_done && !blocked {
        container(crate::icons::plan_check_icon(11.0, check_hex))
            .width(Length::Fixed(24.0))
            .height(Length::Fixed(24.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    } else {
        let pct = (ratio.clamp(0.0, 1.0) * 100.0).round() as u32;
        container(text(format!("{pct}")).size(8.5).color(pct_color))
            .width(Length::Fixed(24.0))
            .height(Length::Fixed(24.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    };

    stack![ring, center].into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_ring_rasterizer_produces_crisp_straight_rgba_across_ratios() {
        let track = [0xCE, 0xDF, 0xD7, 0xFF];
        let accent = [0x1D, 0x9E, 0x75, 0xFF];

        for ratio in [0.0_f32, 0.25, 0.5, 0.85, 1.0] {
            let (px, rgba) =
                rasterize_progress_ring_straight_rgba(18, 2.5, ratio, track, accent)
                    .expect("ring rasterizer should succeed");
            assert_eq!(px, 36);
            assert_eq!(rgba.len(), (px * px * 4) as usize);
            // Outer corners and center hole must remain transparent
            assert_eq!(rgba[3], 0, "top-left corner must be transparent");
            let center_idx = (((px / 2) * px + (px / 2)) * 4) as usize;
            assert_eq!(rgba[center_idx + 3], 0, "ring center must be transparent");

            let accent_pixels = rgba
                .chunks_exact(4)
                .filter(|p| p[3] > 180 && p[1] > p[0] + 40 && p[1] > 120)
                .count();
            let track_pixels = rgba
                .chunks_exact(4)
                .filter(|p| p[3] > 180 && p[0] > 170 && p[1] > 180)
                .count();

            if ratio == 0.0 {
                assert_eq!(accent_pixels, 0, "0% ring should draw only track");
                assert!(track_pixels > 100, "0% ring must still render visible track");
            } else if ratio >= 1.0 {
                assert!(accent_pixels > 120, "100% ring must render full emerald ring");
            } else {
                assert!(accent_pixels > 20, "partial ring ({ratio}) must show emerald arc");
                assert!(track_pixels > 10, "partial ring ({ratio}) must show remaining track");
            }
        }
    }
}
