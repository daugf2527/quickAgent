//! Razor-sharp, 2x HiDPI analytic-antialiased cubic Bézier edge connectors & port sockets
//! for `FlowView`, rasterized via `tiny-skia` + cached `iced::widget::image::Handle`.
//!
//! Why `tiny-skia` instead of `iced::widget::canvas::Canvas`?
//! `iced_wgpu`'s `Canvas` tessellates curves via `lyon` with 1x MSAA, which causes visible
//! stair-stepping on shallow diagonal S-curves at 100% DPI. Analytic 2x supersampled
//! `tiny-skia` rasterization with straight-RGBA transparent neighbor bleeding produces
//! Figma/Blueprint-grade smooth curves at 1.0x, 1.25x, and 2.0x DPI with zero blur or fringe.

use crate::state::Message;
use crate::theme::{Palette, rgba};
use iced::widget::image::Handle as ImageHandle;
use iced::{Color, ContentFit, Element, Length};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug)]
pub(super) struct FlowEdgeSpec {
    /// Normalized horizontal anchor `[0.0..=1.0]` along the top edge.
    pub from_x: f32,
    /// Normalized horizontal anchor `[0.0..=1.0]` along the bottom edge.
    pub to_x: f32,
    pub color: Color,
    pub dashed: bool,
    pub emphasized: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct EdgeKeyEntry {
    from_x_milli: u16,
    to_x_milli: u16,
    rgba: [u8; 4],
    dashed: bool,
    emphasized: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct EdgeBandCacheKey {
    width_px: u16,
    height_px: u16,
    paper_rgba: [u8; 4],
    edges: Vec<EdgeKeyEntry>,
}

fn color_to_rgba8(c: Color) -> [u8; 4] {
    [
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn rasterize_edge_band_rgba(
    logical_w: u32,
    logical_h: u32,
    paper_rgba: [u8; 4],
    edges: &[FlowEdgeSpec],
) -> Option<(u32, u32, Vec<u8>)> {
    let w_log = logical_w.clamp(16, 1400);
    let h_log = logical_h.clamp(12, 160);
    // 2x HiDPI analytic-antialiased pixmap -> crisp on 1.0x, 1.25x, 1.5x, and 2.0x displays
    let scale = 2.0_f32;
    let dst_w = w_log * 2;
    let dst_h = h_log * 2;

    let mut pixmap = tiny_skia::Pixmap::new(dst_w, dst_h)?;
    let wf = dst_w as f32;
    let hf = dst_h as f32;

    let top_y = 0.0_f32;
    let bot_y = hf;
    let dy = ((bot_y - top_y) * 0.55).max(14.0 * scale);

    // Pass 1: crisp analytic-antialiased cubic Bézier curves (non-emphasized first, emphasized on top)
    for pass_emph in [false, true] {
        for e in edges.iter().filter(|e| e.emphasized == pass_emph) {
            let x0 = wf * e.from_x.clamp(0.02, 0.98);
            let x1 = wf * e.to_x.clamp(0.02, 0.98);

            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(x0, top_y);
            pb.cubic_to(x0, top_y + dy, x1, bot_y - dy, x1, bot_y);
            let Some(path) = pb.finish() else {
                continue;
            };

            let c = color_to_rgba8(e.color);
            let alpha = if e.emphasized { 248 } else { 218 };
            let mut paint = tiny_skia::Paint::default();
            paint.anti_alias = true;
            paint.set_color(tiny_skia::Color::from_rgba8(c[0], c[1], c[2], alpha));

            let stroke_w = if e.emphasized { 2.05 * scale } else { 1.55 * scale };
            let dash = e
                .dashed
                .then(|| tiny_skia::StrokeDash::new(vec![5.0 * scale, 3.8 * scale], 0.0))
                .flatten();
            let stroke = tiny_skia::Stroke {
                width: stroke_w,
                line_cap: tiny_skia::LineCap::Round,
                line_join: tiny_skia::LineJoin::Round,
                dash,
                ..tiny_skia::Stroke::default()
            };
            pixmap.stroke_path(
                &path,
                &paint,
                &stroke,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }

    // Pass 2: outer half of each port socket welded flush at y = 0 (upper card border) and y = hf (lower card border).
    // Paired with `with_card_ports` inner half-sockets on the cards, they form one seamless full circle straddling the card edge.
    let mut ports: Vec<(f32, f32, [u8; 4], bool)> = Vec::new();
    for e in edges {
        let x0 = wf * e.from_x.clamp(0.02, 0.98);
        let x1 = wf * e.to_x.clamp(0.02, 0.98);
        let c = color_to_rgba8(e.color);
        for (px, py) in [(x0, top_y), (x1, bot_y)] {
            if let Some(existing) = ports
                .iter_mut()
                .find(|(ex, ey, _, _)| (*ex - px).abs() < 3.0 && (*ey - py).abs() < 3.0)
            {
                if e.emphasized {
                    existing.2 = c;
                    existing.3 = true;
                }
            } else {
                ports.push((px, py, c, e.emphasized));
            }
        }
    }

    for (px, py, c, emph) in ports {
        let outer_r = if emph { 4.1 * scale } else { 3.6 * scale };
        let inner_r = if emph { 1.55 * scale } else { 1.35 * scale };

        if let Some(disc) = tiny_skia::PathBuilder::from_circle(px, py, outer_r) {
            let mut p_fill = tiny_skia::Paint::default();
            p_fill.anti_alias = true;
            p_fill.set_color(tiny_skia::Color::from_rgba8(c[0], c[1], c[2], 255));
            pixmap.fill_path(
                &disc,
                &p_fill,
                tiny_skia::FillRule::Winding,
                tiny_skia::Transform::identity(),
                None,
            );
        }
        if let Some(pin) = tiny_skia::PathBuilder::from_circle(px, py, inner_r) {
            let mut p_pin = tiny_skia::Paint::default();
            p_pin.anti_alias = true;
            p_pin.set_color(tiny_skia::Color::from_rgba8(
                paper_rgba[0],
                paper_rgba[1],
                paper_rgba[2],
                255,
            ));
            pixmap.fill_path(
                &pin,
                &p_pin,
                tiny_skia::FillRule::Winding,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }

    // Convert tiny-skia premultiplied RGBA -> straight RGBA
    let src = pixmap.data();
    let total_px = (dst_w * dst_h) as usize;
    let mut out = vec![0u8; total_px * 4];
    for i in 0..total_px {
        let off = i * 4;
        let a = src[off + 3] as u32;
        if a == 0 {
            continue;
        }
        if a == 255 {
            out[off] = src[off];
            out[off + 1] = src[off + 1];
            out[off + 2] = src[off + 2];
            out[off + 3] = 255;
        } else {
            out[off] = ((src[off] as u32 * 255 + a / 2) / a).min(255) as u8;
            out[off + 1] = ((src[off + 1] as u32 * 255 + a / 2) / a).min(255) as u8;
            out[off + 2] = ((src[off + 2] as u32 * 255 + a / 2) / a).min(255) as u8;
            out[off + 3] = a as u8;
        }
    }

    // Bleed neighbor RGB into transparent pixels (2 passes) so `iced_wgpu` linear downsampling
    // never blends black `(0,0,0,0)` into curved edges (zero dark fringe in light or dark mode).
    let w = dst_w as usize;
    let h = dst_h as usize;
    let mut has_color: Vec<bool> = (0..total_px).map(|i| out[i * 4 + 3] > 0).collect();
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
                    let ny = y as isize + dy;
                    if ny < 0 || ny >= h as isize {
                        continue;
                    }
                    let row_off = ny as usize * w;
                    for dx in -1isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as isize + dx;
                        if nx >= 0 && nx < w as isize {
                            let ni = row_off + nx as usize;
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

    Some((dst_w, dst_h, out))
}

fn cached_edge_band_handle(
    logical_w: f32,
    logical_h: f32,
    paper: Color,
    edges: &[FlowEdgeSpec],
) -> Option<ImageHandle> {
    static CACHE: OnceLock<Mutex<HashMap<EdgeBandCacheKey, ImageHandle>>> = OnceLock::new();
    let w_px = logical_w.round().clamp(16.0, 1400.0) as u16;
    let h_px = logical_h.round().clamp(12.0, 160.0) as u16;
    let paper_rgba = color_to_rgba8(paper);
    let key = EdgeBandCacheKey {
        width_px: w_px,
        height_px: h_px,
        paper_rgba,
        edges: edges
            .iter()
            .map(|e| EdgeKeyEntry {
                from_x_milli: (e.from_x.clamp(0.0, 1.0) * 1000.0).round() as u16,
                to_x_milli: (e.to_x.clamp(0.0, 1.0) * 1000.0).round() as u16,
                rgba: color_to_rgba8(e.color),
                dashed: e.dashed,
                emphasized: e.emphasized,
            })
            .collect(),
    };
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = map.lock()
        && let Some(hit) = guard.get(&key)
    {
        return Some(hit.clone());
    }
    let (rw, rh, rgba_bytes) =
        rasterize_edge_band_rgba(w_px as u32, h_px as u32, paper_rgba, edges)?;
    let handle = ImageHandle::from_rgba(rw, rh, rgba_bytes);
    if let Ok(mut guard) = map.lock() {
        if guard.len() >= 96 {
            guard.clear();
        }
        guard.insert(key, handle.clone());
    }
    Some(handle)
}

/// Compute exact normalized horizontal center `[0.0..=1.0]` for column `col_idx`
/// inside a row of `row_len` cards arranged across `grid_cols` columns with `spacing`.
/// Handles centered partial rows (1 card in 2/3-col grid, or 2 cards centered in 3-col grid).
pub(super) fn branch_col_center_ratio(
    col_idx: usize,
    row_len: usize,
    grid_cols: usize,
    grid_w: f32,
    spacing: f32,
) -> f32 {
    if row_len <= 1 {
        return 0.5;
    }
    // Centered 2-card row inside a 3-column grid: FillPortion(1) + FillPortion(2) + FillPortion(2) + FillPortion(1)
    if row_len == 2 && grid_cols == 3 {
        let total_gap = spacing * 3.0;
        let unit = ((grid_w - total_gap) / 6.0).max(1.0);
        let card_w = unit * 2.0;
        let left_start = unit + spacing;
        let x = if col_idx == 0 {
            left_start + card_w * 0.5
        } else {
            left_start + card_w + spacing + card_w * 0.5
        };
        return (x / grid_w.max(1.0)).clamp(0.05, 0.95);
    }
    let cols = grid_cols.max(row_len).max(1) as f32;
    let total_gap = spacing * (cols - 1.0);
    let card_w = ((grid_w - total_gap) / cols).max(1.0);
    let x = col_idx as f32 * (card_w + spacing) + card_w * 0.5;
    (x / grid_w.max(1.0)).clamp(0.05, 0.95)
}

/// Semantic edge color & dash style matching the node's status/kind.
pub(super) fn edge_style_for_status(status: &str, kind: &str, p: Palette) -> (Color, bool) {
    if kind == "subagent" {
        let is_dark = p.bg_paper.r < 0.5;
        let accent = if is_dark {
            Color::from_rgb8(0x6B, 0xA3, 0xFF)
        } else {
            Color::from_rgb8(0x3B, 0x82, 0xF6)
        };
        return (accent, matches!(status, "running" | "pending"));
    }
    match status {
        "running" => (rgba(p.ochre), true),
        "failed" | "interrupted" => (rgba(p.coral), true),
        "pending" => (rgba(p.ink_4), true),
        _ => (rgba(p.brand), false),
    }
}

/// Render a razor-sharp 2x HiDPI anti-aliased Bézier edge connector band.
pub(super) fn view_bezier_band<'a>(
    edges: Vec<FlowEdgeSpec>,
    width: f32,
    height: f32,
    p: Palette,
) -> Element<'a, Message> {
    if let Some(handle) = cached_edge_band_handle(width, height, p.bg_paper, &edges) {
        iced::widget::image(handle)
            .width(Length::Fixed(width))
            .height(Length::Fixed(height))
            .content_fit(ContentFit::Fill)
            .into()
    } else {
        iced::widget::space()
            .width(Length::Fixed(width))
            .height(Length::Fixed(height))
            .into()
    }
}

/// Render a crisp centered connector with endpoint port sockets between two linear nodes.
pub(super) fn view_linear_connector<'a>(
    status: &str,
    emphasized: bool,
    width: f32,
    height: f32,
    p: Palette,
) -> Element<'a, Message> {
    let (color, dashed) = edge_style_for_status(status, "step", p);
    view_bezier_band(
        vec![FlowEdgeSpec {
            from_x: 0.5,
            to_x: 0.5,
            color,
            dashed,
            emphasized,
        }],
        width,
        height,
        p,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PortCapCacheKey {
    rgba: [u8; 4],
    paper_rgba: [u8; 4],
    top_edge: bool,
    emphasized: bool,
}

fn cached_port_cap_handle(
    color: Color,
    paper: Color,
    top_edge: bool,
    emphasized: bool,
) -> Option<ImageHandle> {
    static CACHE: OnceLock<Mutex<HashMap<PortCapCacheKey, ImageHandle>>> = OnceLock::new();
    let rgba = color_to_rgba8(color);
    let paper_rgba = color_to_rgba8(paper);
    let key = PortCapCacheKey {
        rgba,
        paper_rgba,
        top_edge,
        emphasized,
    };
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = map.lock()
        && let Some(hit) = guard.get(&key)
    {
        return Some(hit.clone());
    }

    // 12x5 logical px -> 24x10 at 2x HiDPI; circle centered right on y=0 (top_edge) or y=10 (bottom_edge).
    let scale = 2.0_f32;
    let dst_w = 24u32;
    let dst_h = 10u32;
    let mut pixmap = tiny_skia::Pixmap::new(dst_w, dst_h)?;
    let cx = dst_w as f32 * 0.5;
    let cy = if top_edge { 0.0 } else { dst_h as f32 };
    let outer_r = if emphasized { 4.1 * scale } else { 3.6 * scale };
    let inner_r = if emphasized { 1.55 * scale } else { 1.35 * scale };

    if let Some(disc) = tiny_skia::PathBuilder::from_circle(cx, cy, outer_r) {
        let mut p_fill = tiny_skia::Paint::default();
        p_fill.anti_alias = true;
        p_fill.set_color(tiny_skia::Color::from_rgba8(rgba[0], rgba[1], rgba[2], 255));
        pixmap.fill_path(
            &disc,
            &p_fill,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }
    if let Some(pin) = tiny_skia::PathBuilder::from_circle(cx, cy, inner_r) {
        let mut p_pin = tiny_skia::Paint::default();
        p_pin.anti_alias = true;
        p_pin.set_color(tiny_skia::Color::from_rgba8(
            paper_rgba[0],
            paper_rgba[1],
            paper_rgba[2],
            255,
        ));
        pixmap.fill_path(
            &pin,
            &p_pin,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }

    // Convert premultiplied -> straight RGBA with neighbor bleed
    let src = pixmap.data();
    let total = (dst_w * dst_h) as usize;
    let mut out = vec![0u8; total * 4];
    for i in 0..total {
        let off = i * 4;
        let a = src[off + 3] as u32;
        if a == 0 {
            continue;
        }
        if a == 255 {
            out[off..off + 4].copy_from_slice(&src[off..off + 4]);
        } else {
            out[off] = ((src[off] as u32 * 255 + a / 2) / a).min(255) as u8;
            out[off + 1] = ((src[off + 1] as u32 * 255 + a / 2) / a).min(255) as u8;
            out[off + 2] = ((src[off + 2] as u32 * 255 + a / 2) / a).min(255) as u8;
            out[off + 3] = a as u8;
        }
    }
    let w = dst_w as usize;
    let h = dst_h as usize;
    let mut has_color: Vec<bool> = (0..total).map(|i| out[i * 4 + 3] > 0).collect();
    for _ in 0..2 {
        let prev = out.clone();
        let prev_has = has_color.clone();
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if prev_has[idx] {
                    continue;
                }
                let (mut sr, mut sg, mut sb, mut cnt) = (0u32, 0u32, 0u32, 0u32);
                for dy in -1isize..=1 {
                    let ny = y as isize + dy;
                    if ny < 0 || ny >= h as isize {
                        continue;
                    }
                    for dx in -1isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as isize + dx;
                        if nx >= 0 && nx < w as isize {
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

    let handle = ImageHandle::from_rgba(dst_w, dst_h, out);
    if let Ok(mut guard) = map.lock() {
        if guard.len() >= 64 {
            guard.clear();
        }
        guard.insert(key, handle.clone());
    }
    Some(handle)
}

/// Overlay flush top/bottom border port sockets directly onto a FlowView node card
/// so each port dot straddles the card's exact edge (50% embedded in the card, 50%
/// welded seamlessly to the incoming/outgoing Bézier curve with zero gap).
pub(super) fn with_card_ports<'a>(
    card: Element<'a, Message>,
    top_port: Option<(Color, bool)>,
    bottom_port: Option<(Color, bool)>,
    p: Palette,
) -> Element<'a, Message> {
    if top_port.is_none() && bottom_port.is_none() {
        return card;
    }
    let mut layers = iced::widget::stack![card];
    if let Some((color, emph)) = top_port
        && let Some(handle) = cached_port_cap_handle(color, p.bg_paper, true, emph)
    {
        layers = layers.push(
            iced::widget::container(
                iced::widget::image(handle)
                    .width(Length::Fixed(12.0))
                    .height(Length::Fixed(5.0))
                    .content_fit(ContentFit::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::Alignment::Center)
            .align_y(iced::Alignment::Start),
        );
    }
    if let Some((color, emph)) = bottom_port
        && let Some(handle) = cached_port_cap_handle(color, p.bg_paper, false, emph)
    {
        layers = layers.push(
            iced::widget::container(
                iced::widget::image(handle)
                    .width(Length::Fixed(12.0))
                    .height(Length::Fixed(5.0))
                    .content_fit(ContentFit::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::Alignment::Center)
            .align_y(iced::Alignment::End),
        );
    }
    layers.into()
}

/// Outgoing edge leaving a specific card `from_col` in a natural-height branch row
/// and landing at normalized X `to_x` along the top edge of the next layer.
#[derive(Clone, Debug)]
pub(super) struct RowOutgoingEdge {
    pub from_col: usize,
    pub to_x: f32,
    pub color: Color,
    pub dashed: bool,
    pub emphasized: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct AnchoredEdgeKey {
    x0_half: u16,
    y0_half: u16,
    x1_half: u16,
    y1_half: u16,
    rgba: [u8; 4],
    dashed: bool,
    emphasized: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct AnchoredOverlayCacheKey {
    width_px: u16,
    height_px: u16,
    paper_rgba: [u8; 4],
    edges: Vec<AnchoredEdgeKey>,
}

struct AnchoredEdgePx {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    color: Color,
    dashed: bool,
    emphasized: bool,
}

fn rasterize_anchored_overlay_rgba(
    logical_w: u32,
    logical_h: u32,
    paper_rgba: [u8; 4],
    edges: &[AnchoredEdgePx],
) -> Option<(u32, u32, Vec<u8>)> {
    let w_log = logical_w.clamp(16, 1400);
    let h_log = logical_h.clamp(12, 900);
    let scale = 2.0_f32;
    let dst_w = w_log * 2;
    let dst_h = h_log * 2;
    let mut pixmap = tiny_skia::Pixmap::new(dst_w, dst_h)?;

    // Pass 1: smooth 2x analytic-AA cubic Bézier curves from each card's exact bottom border to target top border
    for pass_emph in [false, true] {
        for e in edges.iter().filter(|e| e.emphasized == pass_emph) {
            let x0 = e.x0 * scale;
            let y0 = e.y0 * scale;
            let x1 = e.x1 * scale;
            let y1 = e.y1 * scale;
            let dy = ((y1 - y0).max(0.0) * 0.55).max(14.0 * scale);

            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(x0, y0);
            pb.cubic_to(x0, y0 + dy, x1, y1 - dy, x1, y1);
            let Some(path) = pb.finish() else {
                continue;
            };

            let c = color_to_rgba8(e.color);
            let alpha = if e.emphasized { 248 } else { 218 };
            let mut paint = tiny_skia::Paint::default();
            paint.anti_alias = true;
            paint.set_color(tiny_skia::Color::from_rgba8(c[0], c[1], c[2], alpha));

            let stroke_w = if e.emphasized { 2.05 * scale } else { 1.55 * scale };
            let dash = e
                .dashed
                .then(|| tiny_skia::StrokeDash::new(vec![5.0 * scale, 3.8 * scale], 0.0))
                .flatten();
            let stroke = tiny_skia::Stroke {
                width: stroke_w,
                line_cap: tiny_skia::LineCap::Round,
                line_join: tiny_skia::LineJoin::Round,
                dash,
                ..tiny_skia::Stroke::default()
            };
            pixmap.stroke_path(
                &path,
                &paint,
                &stroke,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }

    // Pass 2: crisp port sockets — full circle straddling each card's exact bottom border (x0, y0),
    // plus outer half-socket at target top border (x1, y1 = dst_h) paired with next card's top cap.
    let mut ports: Vec<(f32, f32, [u8; 4], bool)> = Vec::new();
    for e in edges {
        let c = color_to_rgba8(e.color);
        for (px, py) in [(e.x0 * scale, e.y0 * scale), (e.x1 * scale, e.y1 * scale)] {
            if let Some(existing) = ports
                .iter_mut()
                .find(|(ex, ey, _, _)| (*ex - px).abs() < 3.0 && (*ey - py).abs() < 3.0)
            {
                if e.emphasized {
                    existing.2 = c;
                    existing.3 = true;
                }
            } else {
                ports.push((px, py, c, e.emphasized));
            }
        }
    }

    for (px, py, c, emph) in ports {
        let outer_r = if emph { 4.1 * scale } else { 3.6 * scale };
        let inner_r = if emph { 1.55 * scale } else { 1.35 * scale };
        if let Some(disc) = tiny_skia::PathBuilder::from_circle(px, py, outer_r) {
            let mut p_fill = tiny_skia::Paint::default();
            p_fill.anti_alias = true;
            p_fill.set_color(tiny_skia::Color::from_rgba8(c[0], c[1], c[2], 255));
            pixmap.fill_path(
                &disc,
                &p_fill,
                tiny_skia::FillRule::Winding,
                tiny_skia::Transform::identity(),
                None,
            );
        }
        if let Some(pin) = tiny_skia::PathBuilder::from_circle(px, py, inner_r) {
            let mut p_pin = tiny_skia::Paint::default();
            p_pin.anti_alias = true;
            p_pin.set_color(tiny_skia::Color::from_rgba8(
                paper_rgba[0],
                paper_rgba[1],
                paper_rgba[2],
                255,
            ));
            pixmap.fill_path(
                &pin,
                &p_pin,
                tiny_skia::FillRule::Winding,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }

    let src = pixmap.data();
    let total_px = (dst_w * dst_h) as usize;
    let mut out = vec![0u8; total_px * 4];
    for i in 0..total_px {
        let off = i * 4;
        let a = src[off + 3] as u32;
        if a == 0 {
            continue;
        }
        if a == 255 {
            out[off..off + 4].copy_from_slice(&src[off..off + 4]);
        } else {
            out[off] = ((src[off] as u32 * 255 + a / 2) / a).min(255) as u8;
            out[off + 1] = ((src[off + 1] as u32 * 255 + a / 2) / a).min(255) as u8;
            out[off + 2] = ((src[off + 2] as u32 * 255 + a / 2) / a).min(255) as u8;
            out[off + 3] = a as u8;
        }
    }

    let w = dst_w as usize;
    let h = dst_h as usize;
    let mut has_color: Vec<bool> = (0..total_px).map(|i| out[i * 4 + 3] > 0).collect();
    for _ in 0..2 {
        let prev = out.clone();
        let prev_has = has_color.clone();
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if prev_has[idx] {
                    continue;
                }
                let (mut sr, mut sg, mut sb, mut cnt) = (0u32, 0u32, 0u32, 0u32);
                for dy in -1isize..=1 {
                    let ny = y as isize + dy;
                    if ny < 0 || ny >= h as isize {
                        continue;
                    }
                    let row_off = ny as usize * w;
                    for dx in -1isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = x as isize + dx;
                        if nx >= 0 && nx < w as isize {
                            let ni = row_off + nx as usize;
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

    Some((dst_w, dst_h, out))
}

fn cached_anchored_overlay_handle(
    logical_w: f32,
    logical_h: f32,
    paper: Color,
    edges: &[AnchoredEdgePx],
) -> Option<ImageHandle> {
    static CACHE: OnceLock<Mutex<HashMap<AnchoredOverlayCacheKey, ImageHandle>>> = OnceLock::new();
    let w_px = logical_w.round().clamp(16.0, 1400.0) as u16;
    let h_px = logical_h.round().clamp(12.0, 900.0) as u16;
    let paper_rgba = color_to_rgba8(paper);
    let key = AnchoredOverlayCacheKey {
        width_px: w_px,
        height_px: h_px,
        paper_rgba,
        edges: edges
            .iter()
            .map(|e| AnchoredEdgeKey {
                x0_half: (e.x0.max(0.0) * 2.0).round() as u16,
                y0_half: (e.y0.max(0.0) * 2.0).round() as u16,
                x1_half: (e.x1.max(0.0) * 2.0).round() as u16,
                y1_half: (e.y1.max(0.0) * 2.0).round() as u16,
                rgba: color_to_rgba8(e.color),
                dashed: e.dashed,
                emphasized: e.emphasized,
            })
            .collect(),
    };
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = map.lock()
        && let Some(hit) = guard.get(&key)
    {
        return Some(hit.clone());
    }
    let (rw, rh, bytes) =
        rasterize_anchored_overlay_rgba(w_px as u32, h_px as u32, paper_rgba, edges)?;
    let handle = ImageHandle::from_rgba(rw, rh, bytes);
    if let Ok(mut guard) = map.lock() {
        if guard.len() >= 96 {
            guard.clear();
        }
        guard.insert(key, handle.clone());
    }
    Some(handle)
}

/// Horizontal slots `(x_offset, slot_width)` for a branch row, sharing the exact same
/// geometry as `branch_col_center_ratio` so cards and Bézier port sockets align to 0.0px.
pub(super) fn branch_row_slots(
    row_len: usize,
    grid_cols: usize,
    grid_w: f32,
    spacing: f32,
) -> Vec<(f32, f32)> {
    if row_len == 0 {
        return Vec::new();
    }
    if row_len == 1 {
        let card_w = if grid_cols >= 2 {
            (grid_w * 0.56).min(grid_w)
        } else {
            grid_w
        };
        return vec![((grid_w - card_w) * 0.5, card_w)];
    }
    if row_len == 2 && grid_cols == 3 {
        let total_gap = spacing * 3.0;
        let unit = ((grid_w - total_gap) / 6.0).max(1.0);
        let card_w = unit * 2.0;
        let x0 = unit + spacing;
        let x1 = x0 + card_w + spacing;
        return vec![(x0, card_w), (x1, card_w)];
    }
    let cols = grid_cols.max(row_len).max(1);
    let total_gap = spacing * (cols.saturating_sub(1) as f32);
    let card_w = ((grid_w - total_gap) / cols as f32).max(1.0);
    (0..row_len)
        .map(|i| (i as f32 * (card_w + spacing), card_w))
        .collect()
}

struct BranchRowWithEdges<'a> {
    width: f32,
    gap_h: f32,
    paper_bg: Color,
    slots: Vec<(f32, f32)>,
    outgoing: Vec<RowOutgoingEdge>,
    children: Vec<Element<'a, Message>>,
}

impl iced::advanced::Widget<Message, iced::Theme, iced::Renderer> for BranchRowWithEdges<'_> {
    fn size(&self) -> iced::Size<Length> {
        iced::Size::new(Length::Fixed(self.width), Length::Shrink)
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        self.children
            .iter()
            .map(|c| iced::advanced::widget::Tree::new(c.as_widget()))
            .collect()
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        tree.diff_children(&self.children);
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        use iced::advanced::layout::{Limits, Node};
        let max_h = limits.max().height;
        let mut max_card_h = 0.0_f32;
        let mut nodes = Vec::with_capacity(self.children.len());
        for ((child, child_tree), &(x, slot_w)) in self
            .children
            .iter_mut()
            .zip(tree.children.iter_mut())
            .zip(self.slots.iter())
        {
            // Let every card keep its own natural compact height (no forced stretching!).
            let child_limits = Limits::new(
                iced::Size::new(slot_w, 0.0),
                iced::Size::new(slot_w, max_h),
            );
            let mut node = child.as_widget_mut().layout(child_tree, renderer, &child_limits);
            max_card_h = max_card_h.max(node.size().height);
            node.move_to_mut(iced::Point::new(x, 0.0));
            nodes.push(node);
        }
        let total_h = if self.outgoing.is_empty() {
            max_card_h
        } else {
            max_card_h + self.gap_h
        };
        Node::with_children(iced::Size::new(self.width, total_h), nodes)
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        op: &mut dyn iced::advanced::widget::Operation,
    ) {
        op.container(None, layout.bounds());
        op.traverse(&mut |op| {
            for ((child, child_tree), child_layout) in self
                .children
                .iter_mut()
                .zip(tree.children.iter_mut())
                .zip(layout.children())
            {
                child
                    .as_widget_mut()
                    .operate(child_tree, child_layout, renderer, op);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
        viewport: &iced::Rectangle,
    ) {
        for ((child, child_tree), child_layout) in self
            .children
            .iter_mut()
            .zip(tree.children.iter_mut())
            .zip(layout.children())
        {
            child.as_widget_mut().update(
                child_tree,
                event,
                child_layout,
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
        tree: &iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        self.children
            .iter()
            .zip(tree.children.iter())
            .zip(layout.children())
            .map(|((child, child_tree), child_layout)| {
                child.as_widget().mouse_interaction(
                    child_tree,
                    child_layout,
                    cursor,
                    viewport,
                    renderer,
                )
            })
            .max()
            .unwrap_or_default()
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'a>,
        renderer: &iced::Renderer,
        viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'a, Message, iced::Theme, iced::Renderer>> {
        let children: Vec<_> = self
            .children
            .iter_mut()
            .zip(tree.children.iter_mut())
            .zip(layout.children())
            .filter_map(|((child, child_tree), child_layout)| {
                child
                    .as_widget_mut()
                    .overlay(child_tree, child_layout, renderer, viewport, translation)
            })
            .collect();
        (!children.is_empty())
            .then(|| iced::advanced::overlay::Group::with_children(children).overlay())
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        use iced::advanced::image as adv_image;

        let bounds = layout.bounds();
        let child_bounds: Vec<iced::Rectangle> = layout.children().map(|l| l.bounds()).collect();

        // 1. Draw all natural-height cards first
        for ((child, child_tree), child_layout) in self
            .children
            .iter()
            .zip(tree.children.iter())
            .zip(layout.children())
        {
            child.as_widget().draw(
                child_tree,
                renderer,
                theme,
                style,
                child_layout,
                cursor,
                viewport,
            );
        }

        // 2. Draw outgoing Bézier curves + welded bottom port sockets anchored directly
        //    to EVERY card's actual measured bottom border `(cb.center_x, cb.y + cb.height)`.
        if self.outgoing.is_empty() || child_bounds.is_empty() {
            return;
        }
        let mut min_y0 = bounds.height;
        for e in &self.outgoing {
            if let Some(cb) = child_bounds.get(e.from_col) {
                min_y0 = min_y0.min((cb.y - bounds.y) + cb.height);
            }
        }
        // Start overlay 6px above the shortest card's bottom border so its full circular port socket isn't clipped.
        let overlay_top = (min_y0 - 6.0).max(0.0);
        let overlay_h = (bounds.height - overlay_top).max(12.0);
        let overlay_bounds = iced::Rectangle {
            x: bounds.x,
            y: bounds.y + overlay_top,
            width: bounds.width,
            height: overlay_h,
        };

        let anchored: Vec<AnchoredEdgePx> = self
            .outgoing
            .iter()
            .filter_map(|e| {
                let cb = child_bounds.get(e.from_col)?;
                let x0 = (cb.x - bounds.x) + cb.width * 0.5;
                let y0 = ((cb.y - bounds.y) + cb.height) - overlay_top;
                let x1 = bounds.width * e.to_x.clamp(0.02, 0.98);
                let y1 = overlay_h;
                Some(AnchoredEdgePx {
                    x0,
                    y0,
                    x1,
                    y1,
                    color: e.color,
                    dashed: e.dashed,
                    emphasized: e.emphasized,
                })
            })
            .collect();

        if let Some(handle) =
            cached_anchored_overlay_handle(bounds.width, overlay_h, self.paper_bg, &anchored)
        {
            renderer.with_layer(overlay_bounds, |renderer| {
                adv_image::Renderer::draw_image(
                    renderer,
                    adv_image::Image::new(handle)
                        .filter_method(iced::widget::image::FilterMethod::Linear),
                    overlay_bounds,
                    *viewport,
                );
            });
        }
    }
}

/// Lay out a natural-height branch row together with its outgoing Bézier curves,
/// anchoring every curve & port socket directly onto each card's own actual bottom edge.
pub(super) fn view_branch_row_with_edges<'a>(
    children: Vec<Element<'a, Message>>,
    outgoing: Vec<RowOutgoingEdge>,
    gap_h: f32,
    grid_cols: usize,
    grid_w: f32,
    spacing: f32,
    p: Palette,
) -> Element<'a, Message> {
    let slots = branch_row_slots(children.len(), grid_cols, grid_w, spacing);
    Element::new(BranchRowWithEdges {
        width: grid_w,
        gap_h,
        paper_bg: p.bg_paper,
        slots,
        outgoing,
        children,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bezier_edge_rasterizer_produces_smooth_antialiased_straight_rgba_without_black_fringe() {
        let edges = vec![
            FlowEdgeSpec {
                from_x: 0.5,
                to_x: 0.17,
                color: Color::from_rgb8(0x16, 0xA3, 0x6A),
                dashed: false,
                emphasized: false,
            },
            FlowEdgeSpec {
                from_x: 0.5,
                to_x: 0.83,
                color: Color::from_rgb8(0x16, 0xA3, 0x6A),
                dashed: true,
                emphasized: true,
            },
        ];
        let (w, h, rgba) =
            rasterize_edge_band_rgba(860, 54, [255, 255, 255, 255], &edges).expect("rasterized");
        assert_eq!((w, h), (1720, 108));
        let mut opaque_cnt = 0usize;
        let mut aa_mid_cnt = 0usize;
        let mut bled_transparent_cnt = 0usize;
        for px in rgba.chunks_exact(4) {
            let a = px[3];
            if a >= 220 {
                opaque_cnt += 1;
            } else if a > 0 {
                aa_mid_cnt += 1;
            } else if px[0] > 0 || px[1] > 0 || px[2] > 0 {
                bled_transparent_cnt += 1;
            }
        }
        assert!(opaque_cnt > 1000, "curve strokes & ports must have solid core pixels");
        assert!(aa_mid_cnt > 500, "curve must have smooth analytic AA edge pixels");
        assert!(
            bled_transparent_cnt > 500,
            "transparent neighbor pixels must have bled RGB to avoid dark fringes"
        );
    }
}
