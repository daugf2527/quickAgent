//! Low-level GPU canvas drawing primitives for Design Studio (node rendering,
//! Bezier control handles, and Krita/Illustrator pixel rulers).

use crate::state::CachedRasterTexture;
use crate::views::{bold_font, mono_font, ui_font};
use iced::widget::canvas;
use iced::{Color, Pixels, Point, Rectangle, Size, alignment};
use rust_design::{BezierPoint, DesignNode, NodeKind, Paint, Rgba8, StrokeStyle, TextAlign};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

/// Compute resized rectangle `[x, y, w, h]` with optional `Shift` aspect-ratio preservation
/// and `Alt` center-symmetric scaling (matching Photoshop / Illustrator Free Transform).
pub(super) fn compute_resized_bounds(
    orig: [f32; 4],
    handle: ResizeHandle,
    dx: f32,
    dy: f32,
    keep_aspect: bool,
    from_center: bool,
) -> [f32; 4] {
    let [ox, oy, ow, oh] = orig;
    let ow = ow.max(4.0);
    let oh = oh.max(4.0);
    let aspect = ow / oh;
    let mult = if from_center { 2.0 } else { 1.0 };

    let (mut w, mut h) = match handle {
        ResizeHandle::TopLeft => (ow - dx * mult, oh - dy * mult),
        ResizeHandle::Top => (ow, oh - dy * mult),
        ResizeHandle::TopRight => (ow + dx * mult, oh - dy * mult),
        ResizeHandle::Right => (ow + dx * mult, oh),
        ResizeHandle::BottomRight => (ow + dx * mult, oh + dy * mult),
        ResizeHandle::Bottom => (ow, oh + dy * mult),
        ResizeHandle::BottomLeft => (ow - dx * mult, oh + dy * mult),
        ResizeHandle::Left => (ow - dx * mult, oh),
    };
    w = w.max(8.0);
    h = h.max(8.0);

    if keep_aspect {
        match handle {
            ResizeHandle::TopLeft
            | ResizeHandle::TopRight
            | ResizeHandle::BottomRight
            | ResizeHandle::BottomLeft => {
                let rw = w / ow;
                let rh = h / oh;
                if (rw - 1.0).abs() >= (rh - 1.0).abs() {
                    h = (w / aspect).max(8.0);
                    w = h * aspect;
                } else {
                    w = (h * aspect).max(8.0);
                    h = w / aspect;
                }
            }
            ResizeHandle::Left | ResizeHandle::Right => {
                h = (w / aspect).max(8.0);
            }
            ResizeHandle::Top | ResizeHandle::Bottom => {
                w = (h * aspect).max(8.0);
            }
        }
    }

    let (x, y) = if from_center {
        (ox + (ow - w) * 0.5, oy + (oh - h) * 0.5)
    } else {
        let x = match handle {
            ResizeHandle::TopLeft | ResizeHandle::Left | ResizeHandle::BottomLeft => ox + ow - w,
            ResizeHandle::Top | ResizeHandle::Bottom if keep_aspect => ox + (ow - w) * 0.5,
            _ => ox,
        };
        let y = match handle {
            ResizeHandle::TopLeft | ResizeHandle::Top | ResizeHandle::TopRight => oy + oh - h,
            ResizeHandle::Left | ResizeHandle::Right if keep_aspect => oy + (oh - h) * 0.5,
            _ => oy,
        };
        (x, y)
    };
    [x, y, w, h]
}

pub(super) fn constrain_shape_end(
    tool: crate::state::DesignTool,
    start: [f32; 2],
    cur: [f32; 2],
    shift: bool,
) -> [f32; 2] {
    if !shift {
        return cur;
    }
    let dx = cur[0] - start[0];
    let dy = cur[1] - start[1];
    match tool {
        crate::state::DesignTool::Line => {
            let len = dx.hypot(dy);
            if len < 1.0 {
                return cur;
            }
            let step = std::f32::consts::FRAC_PI_4;
            let angle = (dy.atan2(dx) / step).round() * step;
            [start[0] + angle.cos() * len, start[1] + angle.sin() * len]
        }
        crate::state::DesignTool::Rect | crate::state::DesignTool::Ellipse => {
            let side = dx.abs().max(dy.abs());
            [
                start[0] + if dx >= 0.0 { side } else { -side },
                start[1] + if dy >= 0.0 { side } else { -side },
            ]
        }
        _ => cur,
    }
}

pub(super) fn to_color(c: Rgba8, opacity: f32) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, (c.alpha_f32() * opacity).clamp(0.0, 1.0))
}

fn fill_canvas_path(
    frame: &mut canvas::Frame,
    path: &canvas::Path,
    paint: &Paint,
    screen_bounds: Rectangle,
    opacity: f32,
) {
    match paint {
        Paint::None => {}
        Paint::Solid { color } => {
            frame.fill(path, to_color(*color, opacity));
        }
        Paint::LinearGradient { start, end, from, to } => {
            let p0 = Point::new(
                screen_bounds.x + start[0] * screen_bounds.width,
                screen_bounds.y + start[1] * screen_bounds.height,
            );
            let p1 = Point::new(
                screen_bounds.x + end[0] * screen_bounds.width,
                screen_bounds.y + end[1] * screen_bounds.height,
            );
            let grad = canvas::gradient::Linear::new(p0, p1)
                .add_stop(0.0, to_color(*from, opacity))
                .add_stop(1.0, to_color(*to, opacity));
            frame.fill(path, grad);
        }
        Paint::MultiLinearGradient { start, end, stops } => {
            if stops.is_empty() {
                return;
            }
            let p0 = Point::new(
                screen_bounds.x + start[0] * screen_bounds.width,
                screen_bounds.y + start[1] * screen_bounds.height,
            );
            let p1 = Point::new(
                screen_bounds.x + end[0] * screen_bounds.width,
                screen_bounds.y + end[1] * screen_bounds.height,
            );
            let mut grad = canvas::gradient::Linear::new(p0, p1);
            for s in stops {
                grad = grad.add_stop(s.offset.clamp(0.0, 1.0), to_color(s.color, opacity));
            }
            frame.fill(path, grad);
        }
        Paint::RadialGradient { center, radius, stops, .. } => {
            if stops.is_empty() {
                return;
            }
            if let Some(last) = stops.last()
                && last.color.a > 0
            {
                frame.fill(path, to_color(last.color, opacity));
            }
            // Layered soft concentric elliptical falloff approximation for GPU live preview
            let cx = screen_bounds.x + center[0] * screen_bounds.width;
            let cy = screen_bounds.y + center[1] * screen_bounds.height;
            let rx = (screen_bounds.width * radius.max(0.05)).max(1.0);
            let ry = (screen_bounds.height * radius.max(0.05)).max(1.0);
            let rings = 6usize;
            for i in (0..rings).rev() {
                let t = (i as f32 + 0.5) / rings as f32;
                let col = sample_gradient_stop(stops, t);
                if col.a == 0 {
                    continue;
                }
                let r_rect = Rectangle::new(
                    Point::new(cx - rx * t, cy - ry * t),
                    Size::new(rx * t * 2.0, ry * t * 2.0),
                );
                let ring_path = ellipse_canvas_path(r_rect);
                frame.fill(&ring_path, to_color(col, opacity * (1.0 / (rings as f32 * 0.45)).min(1.0)));
            }
        }
    }
}

fn sample_gradient_stop(stops: &[rust_design::GradientStop], t: f32) -> Rgba8 {
    let t = t.clamp(0.0, 1.0);
    if stops.len() == 1 || t <= stops[0].offset {
        return stops[0].color;
    }
    for win in stops.windows(2) {
        let (a, b) = (win[0], win[1]);
        if t <= b.offset {
            let span = (b.offset - a.offset).max(1e-4);
            let u = ((t - a.offset) / span).clamp(0.0, 1.0);
            let lerp = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * u).round() as u8 };
            return Rgba8::new(
                lerp(a.color.r, b.color.r),
                lerp(a.color.g, b.color.g),
                lerp(a.color.b, b.color.b),
                lerp(a.color.a, b.color.a),
            );
        }
    }
    stops.last().map(|s| s.color).unwrap_or(Rgba8::TRANSPARENT)
}

fn stroke_canvas_path(
    frame: &mut canvas::Frame,
    path: &canvas::Path,
    style: Option<&StrokeStyle>,
    scale: f32,
    opacity: f32,
) {
    let Some(st) = style else { return };
    let mut stroke = canvas::Stroke::default()
        .with_color(to_color(st.color, opacity))
        .with_width((st.width * scale).max(0.75))
        .with_line_cap(canvas::LineCap::Round)
        .with_line_join(canvas::LineJoin::Round);
    if st.dashed {
        stroke.line_dash = canvas::LineDash {
            segments: &[8.0, 5.0],
            offset: 0,
        };
    }
    frame.stroke(path, stroke);
}

pub(super) fn rounded_rect_canvas_path(r: Rectangle, radius: f32) -> canvas::Path {
    let rad = radius.min(r.width * 0.5).min(r.height * 0.5).max(0.0);
    canvas::Path::new(|p| {
        if rad <= 0.5 {
            p.rectangle(r.position(), r.size());
            return;
        }
        let x0 = r.x;
        let y0 = r.y;
        let x1 = r.x + r.width;
        let y1 = r.y + r.height;
        p.move_to(Point::new(x0 + rad, y0));
        p.line_to(Point::new(x1 - rad, y0));
        p.quadratic_curve_to(Point::new(x1, y0), Point::new(x1, y0 + rad));
        p.line_to(Point::new(x1, y1 - rad));
        p.quadratic_curve_to(Point::new(x1, y1), Point::new(x1 - rad, y1));
        p.line_to(Point::new(x0 + rad, y1));
        p.quadratic_curve_to(Point::new(x0, y1), Point::new(x0, y1 - rad));
        p.line_to(Point::new(x0, y0 + rad));
        p.quadratic_curve_to(Point::new(x0, y0), Point::new(x0 + rad, y0));
        p.close();
    })
}

pub(super) fn ellipse_canvas_path(r: Rectangle) -> canvas::Path {
    canvas::Path::new(|p| {
        let cx = r.center_x();
        let cy = r.center_y();
        let rx = r.width * 0.5;
        let ry = r.height * 0.5;
        for i in 0..48 {
            let a = i as f32 * std::f32::consts::TAU / 48.0;
            let pt = Point::new(cx + a.cos() * rx, cy + a.sin() * ry);
            if i == 0 {
                p.move_to(pt);
            } else {
                p.line_to(pt);
            }
        }
        p.close();
    })
}

fn map_doc_pt(d: [f32; 2], ab: Rectangle, scale: f32, mirror_w: Option<f32>) -> Point {
    let x = match mirror_w {
        Some(aw) => aw - d[0],
        None => d[0],
    };
    Point::new(ab.x + x * scale, ab.y + d[1] * scale)
}

fn map_doc_rect(bounds: [f32; 4], ab: Rectangle, scale: f32, mirror_w: Option<f32>) -> Rectangle {
    let [bx, by, bw, bh] = bounds;
    let sx = match mirror_w {
        Some(aw) => ab.x + (aw - (bx + bw)) * scale,
        None => ab.x + bx * scale,
    };
    Rectangle {
        x: sx,
        y: ab.y + by * scale,
        width: bw * scale,
        height: bh * scale,
    }
}

pub(super) fn build_canvas_bezier(
    points: &[BezierPoint],
    closed: bool,
    ab: Rectangle,
    scale: f32,
    mirror_w: Option<f32>,
) -> canvas::Path {
    canvas::Path::new(|p| {
        if points.is_empty() {
            return;
        }
        let map = |d: [f32; 2]| map_doc_pt(d, ab, scale, mirror_w);
        p.move_to(map(points[0].anchor));
        let segs = if closed {
            points.len()
        } else {
            points.len().saturating_sub(1)
        };
        for i in 0..segs {
            let a = points[i];
            let b = points[(i + 1) % points.len()];
            if a.handle_out.is_some() || b.handle_in.is_some() {
                let c1 = map(a.handle_out.unwrap_or(a.anchor));
                let c2 = map(b.handle_in.unwrap_or(b.anchor));
                p.bezier_curve_to(c1, c2, map(b.anchor));
            } else {
                p.line_to(map(b.anchor));
            }
        }
        if closed {
            p.close();
        }
    })
}

pub(super) fn draw_bezier_handles(
    frame: &mut canvas::Frame,
    points: &[BezierPoint],
    closed: bool,
    ab: Rectangle,
    scale: f32,
    mirror_w: Option<f32>,
    accent: Color,
    hovered: Option<(usize, crate::state::BezierHandleKind)>,
    selected_anchor: Option<usize>,
) {
    use crate::state::BezierHandleKind;
    let map = |d: [f32; 2]| map_doc_pt(d, ab, scale, mirror_w);
    let last_idx = points.len().saturating_sub(1);
    for (idx, pt) in points.iter().enumerate() {
        let sa = map(pt.anchor);
        let handles = [
            (BezierHandleKind::In, pt.handle_in.filter(|_| closed || idx > 0)),
            (BezierHandleKind::Out, pt.handle_out.filter(|_| closed || idx < last_idx)),
        ];
        for (kind, maybe_h) in handles {
            let Some(h) = maybe_h else { continue };
            let sh = map(h);
            let is_hov = hovered == Some((idx, kind));
            frame.stroke(
                &canvas::Path::line(sa, sh),
                canvas::Stroke::default()
                    .with_color(if is_hov { accent } else { accent.scale_alpha(0.75) })
                    .with_width(if is_hov { 1.8 } else { 1.2 }),
            );
            if is_hov {
                frame.fill(&canvas::Path::circle(sh, 9.0), accent.scale_alpha(0.22));
            }
            let r = if is_hov { 5.8 } else { 4.5 };
            frame.fill(&canvas::Path::circle(sh, r), if is_hov { accent } else { Color::WHITE });
            frame.stroke(
                &canvas::Path::circle(sh, r),
                canvas::Stroke::default()
                    .with_color(if is_hov { Color::WHITE } else { accent })
                    .with_width(1.6),
            );
        }
        let is_anchor_hov = hovered == Some((idx, BezierHandleKind::Anchor));
        let is_anchor_sel = selected_anchor == Some(idx);
        if is_anchor_hov || is_anchor_sel {
            frame.fill(
                &canvas::Path::circle(sa, if is_anchor_hov { 9.5 } else { 8.5 }),
                accent.scale_alpha(if is_anchor_sel { 0.28 } else { 0.20 }),
            );
        }
        let half = if is_anchor_hov || is_anchor_sel { 5.2 } else { 4.2 };
        let box_r = Rectangle::new(Point::new(sa.x - half, sa.y - half), Size::new(half * 2.0, half * 2.0));
        frame.fill_rectangle(box_r.position(), box_r.size(), if is_anchor_sel { Color::WHITE } else { accent });
        frame.stroke(
            &canvas::Path::rectangle(box_r.position(), box_r.size()),
            canvas::Stroke::default()
                .with_color(if is_anchor_sel { accent } else { Color::WHITE })
                .with_width(if is_anchor_sel { 2.0 } else { 1.4 }),
        );
    }
}

/// Crisp Illustrator-style circular `+` (add anchor) / `-` (delete anchor) / `^` (cut corner) badge.
pub(super) fn draw_pen_action_badge(
    frame: &mut canvas::Frame,
    pos: Point,
    kind: u8, // 0 = add (+), 1 = delete (-), 2 = cut corner (^)
    accent: Color,
) {
    let badge_pos = Point::new(pos.x + 11.0, pos.y - 11.0);
    let fill = match kind {
        1 => Color::from_rgb8(0xEF, 0x44, 0x44),
        2 => Color::from_rgb8(0xF5, 0x9E, 0x0B),
        _ => accent,
    };
    frame.fill(&canvas::Path::circle(pos, 5.2), fill.scale_alpha(0.28));
    frame.stroke(
        &canvas::Path::circle(pos, 5.2),
        canvas::Stroke::default().with_color(fill).with_width(1.6),
    );
    frame.fill(&canvas::Path::circle(badge_pos, 7.2), fill);
    frame.stroke(
        &canvas::Path::circle(badge_pos, 7.2),
        canvas::Stroke::default().with_color(Color::WHITE).with_width(1.2),
    );
    let st = canvas::Stroke::default()
        .with_color(Color::WHITE)
        .with_width(1.6)
        .with_line_cap(canvas::LineCap::Round);
    match kind {
        0 => {
            frame.stroke(
                &canvas::Path::line(
                    Point::new(badge_pos.x - 3.2, badge_pos.y),
                    Point::new(badge_pos.x + 3.2, badge_pos.y),
                ),
                st,
            );
            frame.stroke(
                &canvas::Path::line(
                    Point::new(badge_pos.x, badge_pos.y - 3.2),
                    Point::new(badge_pos.x, badge_pos.y + 3.2),
                ),
                st,
            );
        }
        1 => {
            frame.stroke(
                &canvas::Path::line(
                    Point::new(badge_pos.x - 3.4, badge_pos.y),
                    Point::new(badge_pos.x + 3.4, badge_pos.y),
                ),
                st,
            );
        }
        _ => {
            let v = canvas::Path::new(|b| {
                b.move_to(Point::new(badge_pos.x - 3.0, badge_pos.y + 2.2));
                b.line_to(Point::new(badge_pos.x, badge_pos.y - 2.4));
                b.line_to(Point::new(badge_pos.x + 3.0, badge_pos.y + 2.2));
            });
            frame.stroke(&v, st);
        }
    }
}

fn draw_canvas_shadow(
    frame: &mut canvas::Frame,
    rect: Rectangle,
    radius: f32,
    is_ellipse: bool,
    shadow: rust_design::DropShadow,
    opacity: f32,
    scale: f32,
) {
    let base_a = shadow.color.alpha_f32() * opacity;
    if base_a <= 0.002 {
        return;
    }
    let blur = shadow.blur.clamp(0.0, 48.0) * scale;
    let layers = if blur <= 1.0 { 1usize } else { 3usize };
    for i in (0..layers).rev() {
        let frac = (i as f32 + 1.0) / layers as f32;
        let pad = blur * 0.36 * frac;
        let sr = Rectangle::new(
            Point::new(
                rect.x + shadow.dx * scale - pad * 0.5,
                rect.y + shadow.dy * scale - pad * 0.25,
            ),
            Size::new(rect.width + pad, rect.height + pad),
        );
        let p = if is_ellipse {
            ellipse_canvas_path(sr)
        } else {
            rounded_rect_canvas_path(sr, radius + pad * 0.35)
        };
        let alpha = (base_a / (layers as f32 * 0.95)).clamp(0.0, 0.75);
        frame.fill(
            &p,
            Color::from_rgba8(shadow.color.r, shadow.color.g, shadow.color.b, alpha),
        );
    }
}

pub(super) fn draw_design_node(
    frame: &mut canvas::Frame,
    node: &DesignNode,
    ab: Rectangle,
    scale: f32,
    mirror_w: Option<f32>,
    raster_tex: Option<&CachedRasterTexture>,
) {
    let sr = map_doc_rect(node.bounds(), ab, scale, mirror_w);
    match &node.kind {
        NodeKind::Rect { radius, fill, stroke, .. } => {
            if let Some(sh) = node.shadow {
                draw_canvas_shadow(frame, sr, *radius * scale, false, sh, node.opacity, scale);
            }
            let path = rounded_rect_canvas_path(sr, *radius * scale);
            fill_canvas_path(frame, &path, fill, sr, node.opacity);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity);
        }
        NodeKind::Ellipse { fill, stroke, .. } => {
            if let Some(sh) = node.shadow {
                draw_canvas_shadow(frame, sr, 0.0, true, sh, node.opacity, scale);
            }
            let path = ellipse_canvas_path(sr);
            fill_canvas_path(frame, &path, fill, sr, node.opacity);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity);
        }
        NodeKind::Line { x1, y1, x2, y2, stroke } => {
            let p0 = map_doc_pt([*x1, *y1], ab, scale, mirror_w);
            let p1 = map_doc_pt([*x2, *y2], ab, scale, mirror_w);
            let path = canvas::Path::line(p0, p1);
            stroke_canvas_path(frame, &path, Some(stroke), scale, node.opacity);
        }
        NodeKind::Path { points, closed, fill, stroke } => {
            let path = build_canvas_bezier(points, *closed, ab, scale, mirror_w);
            fill_canvas_path(frame, &path, fill, sr, node.opacity);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity);
        }
        NodeKind::Text { content, font_size, bold, color, align, .. } => {
            let (tx, align_x) = match align {
                TextAlign::Left => (sr.x, iced::widget::text::Alignment::Left),
                TextAlign::Center => (sr.center_x(), iced::widget::text::Alignment::Center),
                TextAlign::Right => (sr.x + sr.width, iced::widget::text::Alignment::Right),
            };
            frame.fill_text(canvas::Text {
                content: content.clone(),
                position: Point::new(tx, sr.y),
                color: to_color(*color, node.opacity),
                size: Pixels((*font_size * scale).clamp(4.0, 240.0)),
                font: if *bold { bold_font() } else { ui_font() },
                align_x,
                align_y: alignment::Vertical::Top,
                ..canvas::Text::default()
            });
        }
        NodeKind::Raster { .. } => {
            if let Some(tex) = raster_tex {
                let dst = map_doc_rect([tex.x, tex.y, tex.width, tex.height], ab, scale, mirror_w);
                frame.draw_image(
                    dst,
                    iced::advanced::image::Image::new(tex.handle.clone()).opacity(node.opacity),
                );
            }
        }
        NodeKind::Image { x, y, width, height, .. } => {
            if let Some(tex) = raster_tex {
                let dst = map_doc_rect([*x, *y, *width, *height], ab, scale, mirror_w);
                frame.draw_image(
                    dst,
                    iced::advanced::image::Image::new(tex.handle.clone()).opacity(node.opacity),
                );
            }
        }
    }
}

fn draw_pen_tip_glow(frame: &mut canvas::Frame, tip: Point) {
    let accent = Color::from_rgb8(0x1D, 0x9E, 0x75);
    frame.fill(&canvas::Path::circle(tip, 11.0), accent.scale_alpha(0.20));
    frame.fill(&canvas::Path::circle(tip, 6.2), accent.scale_alpha(0.45));
    frame.fill(&canvas::Path::circle(tip, 3.2), Color::WHITE);
    frame.stroke(
        &canvas::Path::circle(tip, 3.6),
        canvas::Stroke::default().with_color(accent).with_width(1.6),
    );
}

fn build_partial_bezier_with_tip(
    points: &[BezierPoint],
    closed: bool,
    ab: Rectangle,
    scale: f32,
    mirror_w: Option<f32>,
    t_total: f32,
) -> (canvas::Path, Option<Point>) {
    let mut tip = None;
    let map = |d: [f32; 2]| map_doc_pt(d, ab, scale, mirror_w);
    let path = canvas::Path::new(|p| {
        if points.is_empty() {
            return;
        }
        let segs = if closed {
            points.len()
        } else {
            points.len().saturating_sub(1)
        };
        let p0 = map(points[0].anchor);
        p.move_to(p0);
        tip = Some(p0);
        if segs == 0 {
            return;
        }
        let progress_segs = (t_total.clamp(0.0, 1.0) * segs as f32).min(segs as f32);
        let full_segs = (progress_segs.floor() as usize).min(segs);
        let frac = progress_segs - full_segs as f32;
        for i in 0..full_segs {
            let a = points[i];
            let b = points[(i + 1) % points.len()];
            if a.handle_out.is_some() || b.handle_in.is_some() {
                p.bezier_curve_to(
                    map(a.handle_out.unwrap_or(a.anchor)),
                    map(b.handle_in.unwrap_or(b.anchor)),
                    map(b.anchor),
                );
            } else {
                p.line_to(map(b.anchor));
            }
            tip = Some(map(b.anchor));
        }
        if full_segs < segs && frac > 0.001 {
            let a = points[full_segs];
            let b = points[(full_segs + 1) % points.len()];
            let p_a = a.anchor;
            let c1 = a.handle_out.unwrap_or(p_a);
            let c2 = b.handle_in.unwrap_or(b.anchor);
            let steps = 10usize;
            for k in 1..=steps {
                let u = frac * (k as f32 / steps as f32);
                let pt = map(rust_design::eval_cubic(p_a, c1, c2, b.anchor, u));
                p.line_to(pt);
                tip = Some(pt);
            }
        }
    });
    (path, tip)
}

/// Draw a single entering layer during AI stroke-by-stroke reveal / timelapse playback.
/// Returns the screen-space pen-tip position so the overlay can render the live pen cursor cleanly.
pub(super) fn draw_design_node_animated(
    frame: &mut canvas::Frame,
    node: &DesignNode,
    ab: Rectangle,
    scale: f32,
    mirror_w: Option<f32>,
    raster_tex: Option<&CachedRasterTexture>,
    progress: f32,
) -> Option<Point> {
    let t = progress.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    let fill_alpha = ((t - 0.35) / 0.65).clamp(0.0, 1.0);
    let stroke_t = (t / 0.80).clamp(0.0, 1.0);
    let stroke_ease = 1.0 - (1.0 - stroke_t).powi(2);

    let sr = map_doc_rect(node.bounds(), ab, scale, mirror_w);

    let pen_tip = match &node.kind {
        NodeKind::Path { points, closed, fill, stroke } => {
            if fill_alpha > 0.01 {
                let full_path = build_canvas_bezier(points, *closed, ab, scale, mirror_w);
                fill_canvas_path(frame, &full_path, fill, sr, node.opacity * fill_alpha);
            }
            let (partial, tip) =
                build_partial_bezier_with_tip(points, *closed, ab, scale, mirror_w, stroke_ease);
            if let Some(st) = stroke {
                stroke_canvas_path(frame, &partial, Some(st), scale, node.opacity);
            } else {
                let sketch_color = match fill {
                    Paint::Solid { color } => *color,
                    Paint::LinearGradient { from, .. } => *from,
                    Paint::MultiLinearGradient { stops, .. } | Paint::RadialGradient { stops, .. } => {
                        stops.first().map(|s| s.color).unwrap_or(Rgba8::rgb(29, 158, 117))
                    }
                    Paint::None => Rgba8::rgb(29, 158, 117),
                };
                let sketch = StrokeStyle::new(sketch_color, 2.0);
                stroke_canvas_path(
                    frame,
                    &partial,
                    Some(&sketch),
                    scale,
                    (1.0 - fill_alpha * 0.65) * 0.85,
                );
            }
            tip
        }
        NodeKind::Line { x1, y1, x2, y2, stroke } => {
            let p0 = map_doc_pt([*x1, *y1], ab, scale, mirror_w);
            let p1 = map_doc_pt(
                [*x1 + (*x2 - *x1) * ease, *y1 + (*y2 - *y1) * ease],
                ab,
                scale,
                mirror_w,
            );
            let path = canvas::Path::line(p0, p1);
            stroke_canvas_path(frame, &path, Some(stroke), scale, node.opacity);
            Some(p1)
        }
        NodeKind::Ellipse { fill, stroke, .. } => {
            let s = 0.88 + 0.12 * ease;
            let er = Rectangle {
                x: sr.center_x() - sr.width * 0.5 * s,
                y: sr.center_y() - sr.height * 0.5 * s,
                width: sr.width * s,
                height: sr.height * s,
            };
            let path = ellipse_canvas_path(er);
            fill_canvas_path(frame, &path, fill, er, node.opacity * ease);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity * ease);
            let angle = -std::f32::consts::FRAC_PI_2 + ease * std::f32::consts::TAU;
            Some(Point::new(
                er.center_x() + angle.cos() * er.width * 0.5,
                er.center_y() + angle.sin() * er.height * 0.5,
            ))
        }
        NodeKind::Rect { radius, fill, stroke, .. } => {
            let s = 0.90 + 0.10 * ease;
            let rr = Rectangle {
                x: sr.center_x() - sr.width * 0.5 * s,
                y: sr.center_y() - sr.height * 0.5 * s,
                width: sr.width * s,
                height: sr.height * s,
            };
            let path = rounded_rect_canvas_path(rr, *radius * scale);
            fill_canvas_path(frame, &path, fill, rr, node.opacity * ease);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity * ease);
            Some(Point::new(rr.x + rr.width * ease, rr.y))
        }
        NodeKind::Text { .. } | NodeKind::Raster { .. } | NodeKind::Image { .. } => {
            let mut faded = node.clone();
            faded.opacity *= ease;
            draw_design_node(frame, &faded, ab, scale, mirror_w, raster_tex);
            Some(Point::new(sr.x + sr.width * ease, sr.center_y()))
        }
    };
    if let Some(tip) = pen_tip {
        draw_pen_tip_glow(frame, tip);
    }
    pen_tip
}

pub(super) fn draw_pixel_rulers(
    frame: &mut canvas::Frame,
    size: Size,
    ab: Rectangle,
    scale: f32,
    dark: bool,
    accent: Color,
    cursor_screen: Option<Point>,
) {
    let r = 20.0f32;
    let bg = if dark {
        Color::from_rgb8(0x16, 0x1C, 0x1B)
    } else {
        Color::from_rgb8(0xF6, 0xF9, 0xF7)
    };
    let line_c = if dark {
        Color::from_rgba8(255, 255, 255, 0.14)
    } else {
        Color::from_rgba8(15, 23, 42, 0.14)
    };
    let tick_c = if dark {
        Color::from_rgba8(203, 213, 225, 0.42)
    } else {
        Color::from_rgba8(71, 85, 105, 0.45)
    };
    let label_c = if dark {
        Color::from_rgba8(203, 213, 225, 0.72)
    } else {
        Color::from_rgba8(71, 85, 105, 0.78)
    };

    frame.fill_rectangle(Point::new(r, 0.0), Size::new((size.width - r).max(0.0), r), bg);
    frame.fill_rectangle(Point::new(0.0, r), Size::new(r, (size.height - r).max(0.0)), bg);
    frame.fill_rectangle(Point::ORIGIN, Size::new(r, r), bg);

    let major_step: f32 = if scale >= 1.5 {
        50.0
    } else if scale >= 0.65 {
        100.0
    } else {
        200.0
    };
    let minor_step = major_step / 5.0;

    let start_doc_x = (((r - ab.x) / scale) / minor_step).floor() * minor_step;
    let end_doc_x = ((size.width - ab.x) / scale) + minor_step;
    let mut dx = start_doc_x;
    while dx <= end_doc_x {
        let sx = ab.x + dx * scale;
        if sx >= r && sx <= size.width {
            let is_major = (dx / major_step).round() * major_step == dx;
            let tick_h = if is_major { 8.0 } else { 4.0 };
            frame.stroke(
                &canvas::Path::line(Point::new(sx, r - tick_h), Point::new(sx, r)),
                canvas::Stroke::default().with_color(tick_c).with_width(1.0),
            );
            if is_major {
                frame.fill_text(canvas::Text {
                    content: format!("{}", dx.round() as i32),
                    position: Point::new(sx + 3.0, 2.5),
                    color: label_c,
                    size: Pixels(9.0),
                    font: mono_font(),
                    ..canvas::Text::default()
                });
            }
        }
        dx += minor_step;
    }

    let start_doc_y = (((r - ab.y) / scale) / minor_step).floor() * minor_step;
    let end_doc_y = ((size.height - ab.y) / scale) + minor_step;
    let mut dy = start_doc_y;
    while dy <= end_doc_y {
        let sy = ab.y + dy * scale;
        if sy >= r && sy <= size.height {
            let is_major = (dy / major_step).round() * major_step == dy;
            let tick_w = if is_major { 8.0 } else { 4.0 };
            frame.stroke(
                &canvas::Path::line(Point::new(r - tick_w, sy), Point::new(r, sy)),
                canvas::Stroke::default().with_color(tick_c).with_width(1.0),
            );
            if is_major {
                frame.fill_text(canvas::Text {
                    content: format!("{}", dy.round() as i32),
                    position: Point::new(2.0, sy + 2.0),
                    color: label_c,
                    size: Pixels(8.5),
                    font: mono_font(),
                    ..canvas::Text::default()
                });
            }
        }
        dy += minor_step;
    }

    if let Some(cur) = cursor_screen {
        if cur.x >= r {
            frame.stroke(
                &canvas::Path::line(Point::new(cur.x, 0.0), Point::new(cur.x, r)),
                canvas::Stroke::default().with_color(accent).with_width(1.5),
            );
        }
        if cur.y >= r {
            frame.stroke(
                &canvas::Path::line(Point::new(0.0, cur.y), Point::new(r, cur.y)),
                canvas::Stroke::default().with_color(accent).with_width(1.5),
            );
        }
    }

    frame.stroke(
        &canvas::Path::line(Point::new(0.0, r), Point::new(size.width, r)),
        canvas::Stroke::default().with_color(line_c).with_width(1.0),
    );
    frame.stroke(
        &canvas::Path::line(Point::new(r, 0.0), Point::new(r, size.height)),
        canvas::Stroke::default().with_color(line_c).with_width(1.0),
    );
    frame.fill_text(canvas::Text {
        content: "px".into(),
        position: Point::new(4.0, 4.0),
        color: label_c,
        size: Pixels(9.0),
        font: mono_font(),
        ..canvas::Text::default()
    });
}

/// Interactive Photoshop-style Crop Tool overlay (darkened scrim + Rule-of-Thirds + 8 handles).
pub(super) fn draw_crop_overlay(
    frame: &mut canvas::Frame,
    ab: Rectangle,
    cr: Rectangle,
    cw: f32,
    ch: f32,
    accent: Color,
) {
    let scrim = Color::from_rgba8(10, 15, 22, 0.48);
    let top_h = (cr.y - ab.y).max(0.0);
    if top_h > 0.5 {
        frame.fill_rectangle(ab.position(), Size::new(ab.width, top_h), scrim);
    }
    let bot_y = (cr.y + cr.height).max(ab.y);
    let bot_h = (ab.y + ab.height - bot_y).max(0.0);
    if bot_h > 0.5 {
        frame.fill_rectangle(Point::new(ab.x, bot_y), Size::new(ab.width, bot_h), scrim);
    }
    let mid_y = cr.y.max(ab.y);
    let mid_h = ((cr.y + cr.height).min(ab.y + ab.height) - mid_y).max(0.0);
    let left_w = (cr.x - ab.x).max(0.0);
    if left_w > 0.5 && mid_h > 0.5 {
        frame.fill_rectangle(Point::new(ab.x, mid_y), Size::new(left_w, mid_h), scrim);
    }
    let right_x = (cr.x + cr.width).max(ab.x);
    let right_w = (ab.x + ab.width - right_x).max(0.0);
    if right_w > 0.5 && mid_h > 0.5 {
        frame.fill_rectangle(Point::new(right_x, mid_y), Size::new(right_w, mid_h), scrim);
    }

    let grid_c = Color::from_rgba8(255, 255, 255, 0.48);
    for k in [1.0 / 3.0, 2.0 / 3.0] {
        frame.stroke(
            &canvas::Path::line(
                Point::new(cr.x + cr.width * k, cr.y),
                Point::new(cr.x + cr.width * k, cr.y + cr.height),
            ),
            canvas::Stroke::default().with_color(grid_c).with_width(0.9),
        );
        frame.stroke(
            &canvas::Path::line(
                Point::new(cr.x, cr.y + cr.height * k),
                Point::new(cr.x + cr.width, cr.y + cr.height * k),
            ),
            canvas::Stroke::default().with_color(grid_c).with_width(0.9),
        );
    }
    frame.stroke(
        &canvas::Path::rectangle(cr.position(), cr.size()),
        canvas::Stroke::default().with_color(Color::WHITE).with_width(2.0),
    );
    for pt in [
        Point::new(cr.x, cr.y),
        Point::new(cr.center_x(), cr.y),
        Point::new(cr.x + cr.width, cr.y),
        Point::new(cr.x + cr.width, cr.center_y()),
        Point::new(cr.x + cr.width, cr.y + cr.height),
        Point::new(cr.center_x(), cr.y + cr.height),
        Point::new(cr.x, cr.y + cr.height),
        Point::new(cr.x, cr.center_y()),
    ] {
        let hr = Rectangle::new(Point::new(pt.x - 4.5, pt.y - 4.5), Size::new(9.0, 9.0));
        frame.fill_rectangle(hr.position(), hr.size(), accent);
        frame.stroke(
            &canvas::Path::rectangle(hr.position(), hr.size()),
            canvas::Stroke::default().with_color(Color::WHITE).with_width(1.6),
        );
    }
    let crop_label = format!("裁剪 {:.0}×{:.0} px · Enter 确认 / Esc 取消", cw, ch);
    let ly = (cr.y - 24.0).max(24.0);
    frame.fill_rectangle(
        Point::new(cr.x, ly),
        Size::new(220.0, 20.0),
        Color::from_rgba8(15, 23, 42, 0.88),
    );
    frame.fill_text(canvas::Text {
        content: crop_label,
        position: Point::new(cr.x + 8.0, ly + 4.0),
        color: Color::WHITE,
        size: Pixels(10.5),
        font: ui_font(),
        ..canvas::Text::default()
    });
}
