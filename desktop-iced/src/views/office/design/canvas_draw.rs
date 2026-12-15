//! Low-level GPU canvas drawing primitives for Design Studio (node rendering,
//! Bezier control handles, and Krita/Illustrator pixel rulers).

use crate::state::CachedRasterTexture;
use crate::views::{bold_font, mono_font, ui_font};
use iced::widget::canvas;
use iced::{Color, Pixels, Point, Rectangle, Size, alignment};
use rust_design::{BezierPoint, DesignNode, NodeKind, Paint, Rgba8, StrokeStyle, TextAlign};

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
    }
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

pub(super) fn build_canvas_bezier(
    points: &[BezierPoint],
    closed: bool,
    ab: Rectangle,
    scale: f32,
) -> canvas::Path {
    canvas::Path::new(|p| {
        if points.is_empty() {
            return;
        }
        let map = |d: [f32; 2]| Point::new(ab.x + d[0] * scale, ab.y + d[1] * scale);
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
    accent: Color,
    hovered: Option<(usize, crate::state::BezierHandleKind)>,
) {
    use crate::state::BezierHandleKind;
    let map = |d: [f32; 2]| Point::new(ab.x + d[0] * scale, ab.y + d[1] * scale);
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
        if is_anchor_hov {
            frame.fill(&canvas::Path::circle(sa, 9.5), accent.scale_alpha(0.22));
        }
        let half = if is_anchor_hov { 5.2 } else { 4.2 };
        let box_r = Rectangle::new(Point::new(sa.x - half, sa.y - half), Size::new(half * 2.0, half * 2.0));
        frame.fill_rectangle(box_r.position(), box_r.size(), accent);
        frame.stroke(
            &canvas::Path::rectangle(box_r.position(), box_r.size()),
            canvas::Stroke::default().with_color(Color::WHITE).with_width(1.4),
        );
    }
}

pub(super) fn draw_design_node(
    frame: &mut canvas::Frame,
    node: &DesignNode,
    ab: Rectangle,
    scale: f32,
    raster_tex: Option<&CachedRasterTexture>,
) {
    let [bx, by, bw, bh] = node.bounds();
    let sr = Rectangle {
        x: ab.x + bx * scale,
        y: ab.y + by * scale,
        width: bw * scale,
        height: bh * scale,
    };
    match &node.kind {
        NodeKind::Rect { radius, fill, stroke, .. } => {
            let path = rounded_rect_canvas_path(sr, *radius * scale);
            fill_canvas_path(frame, &path, fill, sr, node.opacity);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity);
        }
        NodeKind::Ellipse { fill, stroke, .. } => {
            let path = ellipse_canvas_path(sr);
            fill_canvas_path(frame, &path, fill, sr, node.opacity);
            stroke_canvas_path(frame, &path, stroke.as_ref(), scale, node.opacity);
        }
        NodeKind::Line { x1, y1, x2, y2, stroke } => {
            let p0 = Point::new(ab.x + *x1 * scale, ab.y + *y1 * scale);
            let p1 = Point::new(ab.x + *x2 * scale, ab.y + *y2 * scale);
            let path = canvas::Path::line(p0, p1);
            stroke_canvas_path(frame, &path, Some(stroke), scale, node.opacity);
        }
        NodeKind::Path { points, closed, fill, stroke } => {
            let path = build_canvas_bezier(points, *closed, ab, scale);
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
                let dst = Rectangle {
                    x: ab.x + tex.x * scale,
                    y: ab.y + tex.y * scale,
                    width: tex.width * scale,
                    height: tex.height * scale,
                };
                frame.draw_image(
                    dst,
                    iced::advanced::image::Image::new(tex.handle.clone()).opacity(node.opacity),
                );
            }
        }
        NodeKind::Image { x, y, width, height, .. } => {
            if let Some(tex) = raster_tex {
                let dst = Rectangle {
                    x: ab.x + *x * scale,
                    y: ab.y + *y * scale,
                    width: *width * scale,
                    height: *height * scale,
                };
                frame.draw_image(
                    dst,
                    iced::advanced::image::Image::new(tex.handle.clone()).opacity(node.opacity),
                );
            }
        }
    }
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
