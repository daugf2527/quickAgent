//! High-DPI `tiny-skia` compositor for DesignDocument PNG export and raster previews.

use crate::model::{
    BezierPoint, BlendMode, DesignDocument, DesignNode, NodeKind, Paint, Rgba8, StrokeStyle,
};
use crate::raster::to_skia_blend;
use anyhow::{Context, Result};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint as SkiaPaint,
    PathBuilder, Pixmap, Point, SpreadMode, Stroke, StrokeDash, Transform,
};

fn skia_color(c: Rgba8, layer_opacity: f32) -> Color {
    Color::from_rgba(
        c.r as f32 / 255.0,
        c.g as f32 / 255.0,
        c.b as f32 / 255.0,
        (c.alpha_f32() * layer_opacity).clamp(0.0, 1.0),
    )
    .unwrap_or(Color::TRANSPARENT)
}

fn fill_paint(paint: &Paint, bounds: [f32; 4], opacity: f32, blend: BlendMode) -> Option<SkiaPaint<'static>> {
    let mut sp = SkiaPaint {
        anti_alias: true,
        blend_mode: to_skia_blend(blend),
        ..SkiaPaint::default()
    };
    match paint {
        Paint::None => return None,
        Paint::Solid { color } => {
            sp.set_color(skia_color(*color, opacity));
        }
        Paint::LinearGradient { start, end, from, to } => {
            let [bx, by, bw, bh] = bounds;
            let p0 = Point::from_xy(bx + start[0] * bw, by + start[1] * bh);
            let p1 = Point::from_xy(bx + end[0] * bw, by + end[1] * bh);
            let stops = vec![
                GradientStop::new(0.0, skia_color(*from, opacity)),
                GradientStop::new(1.0, skia_color(*to, opacity)),
            ];
            if let Some(shader) = LinearGradient::new(
                p0,
                p1,
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                sp.shader = shader;
            } else {
                sp.set_color(skia_color(*from, opacity));
            }
        }
    }
    Some(sp)
}

fn stroke_paint(style: &StrokeStyle, opacity: f32, blend: BlendMode) -> (SkiaPaint<'static>, Stroke) {
    let mut sp = SkiaPaint {
        anti_alias: true,
        blend_mode: to_skia_blend(blend),
        ..SkiaPaint::default()
    };
    sp.set_color(skia_color(style.color, opacity));
    let mut stroke = Stroke {
        width: style.width.max(0.5),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    if style.dashed {
        let dash = (style.width * 3.0).max(6.0);
        stroke.dash = StrokeDash::new(vec![dash, dash * 0.7], 0.0);
    }
    (sp, stroke)
}

fn build_rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let mut pb = PathBuilder::new();
    if rad <= 0.5 {
        if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w.max(0.1), h.max(0.1)) {
            pb.push_rect(rect);
            return pb.finish();
        }
        return None;
    }
    let k = 0.552_284_8 * rad;
    let x0 = x;
    let y0 = y;
    let x1 = x + w;
    let y1 = y + h;
    pb.move_to(x0 + rad, y0);
    pb.line_to(x1 - rad, y0);
    pb.cubic_to(x1 - rad + k, y0, x1, y0 + rad - k, x1, y0 + rad);
    pb.line_to(x1, y1 - rad);
    pb.cubic_to(x1, y1 - rad + k, x1 - rad + k, y1, x1 - rad, y1);
    pb.line_to(x0 + rad, y1);
    pb.cubic_to(x0 + rad - k, y1, x0, y1 - rad + k, x0, y1 - rad);
    pb.line_to(x0, y0 + rad);
    pb.cubic_to(x0, y0 + rad - k, x0 + rad - k, y0, x0 + rad, y0);
    pb.close();
    pb.finish()
}

fn build_ellipse(x: f32, y: f32, w: f32, h: f32) -> Option<tiny_skia::Path> {
    let rect = tiny_skia::Rect::from_xywh(x, y, w.max(0.1), h.max(0.1))?;
    PathBuilder::from_oval(rect)
}

fn build_bezier_path(points: &[BezierPoint], closed: bool) -> Option<tiny_skia::Path> {
    if points.is_empty() {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(points[0].anchor[0], points[0].anchor[1]);
    let seg_count = if closed {
        points.len()
    } else {
        points.len().saturating_sub(1)
    };
    for i in 0..seg_count {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        if a.handle_out.is_some() || b.handle_in.is_some() {
            let c1 = a.handle_out.unwrap_or(a.anchor);
            let c2 = b.handle_in.unwrap_or(b.anchor);
            pb.cubic_to(c1[0], c1[1], c2[0], c2[1], b.anchor[0], b.anchor[1]);
        } else {
            pb.line_to(b.anchor[0], b.anchor[1]);
        }
    }
    if closed {
        pb.close();
    }
    pb.finish()
}

fn node_clip_path(node: &DesignNode) -> Option<tiny_skia::Path> {
    match &node.kind {
        NodeKind::Rect { x, y, width, height, radius, .. } => {
            build_rounded_rect(*x, *y, *width, *height, *radius)
        }
        NodeKind::Ellipse { x, y, width, height, .. } => build_ellipse(*x, *y, *width, *height),
        NodeKind::Path { points, closed, .. } => build_bezier_path(points, *closed),
        _ => {
            let [x, y, w, h] = node.bounds();
            build_rounded_rect(x, y, w, h, 0.0)
        }
    }
}

fn build_layer_clip_mask(
    doc: &DesignDocument,
    layer_idx: usize,
    pix_w: u32,
    pix_h: u32,
    scale: f32,
) -> Option<tiny_skia::Mask> {
    let node = doc.layers.get(layer_idx)?;
    let base_idx = doc.clip_base_index(layer_idx);
    if node.clip_rect.is_none() && base_idx.is_none() {
        return None;
    }
    let transform = Transform::from_scale(scale, scale);
    let mut mask = tiny_skia::Mask::new(pix_w, pix_h)?;

    if let Some(bi) = base_idx
        && let Some(base_node) = doc.layers.get(bi)
        && let Some(path) = node_clip_path(base_node)
    {
        mask.fill_path(&path, FillRule::Winding, true, transform);
    } else if let Some([cx, cy, cw, ch]) = node.clip_rect
        && let Some(path) = build_rounded_rect(cx, cy, cw, ch, 0.0)
    {
        mask.fill_path(&path, FillRule::Winding, true, transform);
        return Some(mask);
    }

    if let Some([cx, cy, cw, ch]) = node.clip_rect
        && let Some(path) = build_rounded_rect(cx, cy, cw, ch, 0.0)
    {
        mask.intersect_path(&path, FillRule::Winding, true, transform);
    }
    Some(mask)
}

fn draw_node(
    pixmap: &mut Pixmap,
    node: &DesignNode,
    scale: f32,
    clip_mask: Option<&tiny_skia::Mask>,
) {
    if !node.visible || node.opacity <= 0.001 {
        return;
    }
    let transform = Transform::from_scale(scale, scale);
    let bounds = node.bounds();
    match &node.kind {
        NodeKind::Rect { x, y, width, height, radius, fill, stroke } => {
            if let Some(path) = build_rounded_rect(*x, *y, *width, *height, *radius) {
                if let Some(sp) = fill_paint(fill, bounds, node.opacity, node.blend_mode) {
                    pixmap.fill_path(&path, &sp, FillRule::Winding, transform, clip_mask);
                }
                if let Some(st) = stroke {
                    let (sp, sk) = stroke_paint(st, node.opacity, node.blend_mode);
                    pixmap.stroke_path(&path, &sp, &sk, transform, clip_mask);
                }
            }
        }
        NodeKind::Ellipse { x, y, width, height, fill, stroke } => {
            if let Some(path) = build_ellipse(*x, *y, *width, *height) {
                if let Some(sp) = fill_paint(fill, bounds, node.opacity, node.blend_mode) {
                    pixmap.fill_path(&path, &sp, FillRule::Winding, transform, clip_mask);
                }
                if let Some(st) = stroke {
                    let (sp, sk) = stroke_paint(st, node.opacity, node.blend_mode);
                    pixmap.stroke_path(&path, &sp, &sk, transform, clip_mask);
                }
            }
        }
        NodeKind::Line { x1, y1, x2, y2, stroke } => {
            let mut pb = PathBuilder::new();
            pb.move_to(*x1, *y1);
            pb.line_to(*x2, *y2);
            if let Some(path) = pb.finish() {
                let (sp, sk) = stroke_paint(stroke, node.opacity, node.blend_mode);
                pixmap.stroke_path(&path, &sp, &sk, transform, clip_mask);
            }
        }
        NodeKind::Path { points, closed, fill, stroke } => {
            if let Some(path) = build_bezier_path(points, *closed) {
                if let Some(sp) = fill_paint(fill, bounds, node.opacity, node.blend_mode) {
                    pixmap.fill_path(&path, &sp, FillRule::Winding, transform, clip_mask);
                }
                if let Some(st) = stroke {
                    let (sp, sk) = stroke_paint(st, node.opacity, node.blend_mode);
                    pixmap.stroke_path(&path, &sp, &sk, transform, clip_mask);
                }
            }
        }
        NodeKind::Text {
            x,
            y,
            width,
            content,
            font_size,
            bold,
            color,
            align,
            ..
        } => {
            crate::text_render::draw_text_node(
                pixmap,
                *x,
                *y,
                *width,
                content,
                *font_size,
                *bold,
                *color,
                *align,
                node.opacity,
                node.blend_mode,
                scale,
                clip_mask,
            );
        }
        NodeKind::Raster { bitmap } => {
            bitmap.composite_onto(pixmap, scale, node.opacity, node.blend_mode);
        }
        NodeKind::Image { x, y, width, height, png_base64, adjustments, .. } => {
            if let Ok(raw) = crate::photo::RgbaImageBuf::from_png_base64(png_base64) {
                let graded = crate::photo::grade::apply_photo_adjustments(&raw, adjustments, None);
                if let Some(mut img_pm) = Pixmap::new(graded.width, graded.height) {
                    let dst = img_pm.data_mut();
                    for (sp, dp) in graded.data.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                        let a = sp[3] as u16;
                        dp[0] = ((sp[0] as u16 * a) / 255) as u8;
                        dp[1] = ((sp[1] as u16 * a) / 255) as u8;
                        dp[2] = ((sp[2] as u16 * a) / 255) as u8;
                        dp[3] = sp[3];
                    }
                    let sx = (*width * scale) / graded.width.max(1) as f32;
                    let sy = (*height * scale) / graded.height.max(1) as f32;
                    let img_transform = Transform::from_row(sx, 0.0, 0.0, sy, *x * scale, *y * scale);
                    let mut paint = tiny_skia::PixmapPaint::default();
                    paint.opacity = node.opacity.clamp(0.0, 1.0);
                    paint.blend_mode = to_skia_blend(node.blend_mode);
                    paint.quality = tiny_skia::FilterQuality::Bilinear;
                    pixmap.draw_pixmap(0, 0, img_pm.as_ref(), &paint, img_transform, clip_mask);
                }
            }
        }
    }
}

/// Composite the document artboard into a `tiny-skia::Pixmap` at the given scale factor.
pub fn render_document_pixmap(doc: &DesignDocument, scale: f32) -> Result<Pixmap> {
    let scale = scale.clamp(0.25, 4.0);
    let w = ((doc.artboard.width * scale).round() as u32).clamp(1, 8192);
    let h = ((doc.artboard.height * scale).round() as u32).clamp(1, 8192);
    let mut pixmap = Pixmap::new(w, h).context("allocate artboard pixmap")?;
    pixmap.fill(skia_color(doc.artboard.background, 1.0));
    for (idx, node) in doc.layers.iter().enumerate() {
        let clip_mask = build_layer_clip_mask(doc, idx, w, h, scale);
        draw_node(&mut pixmap, node, scale, clip_mask.as_ref());
    }
    Ok(pixmap)
}

/// Encode the composited document as PNG bytes.
pub fn export_png(doc: &DesignDocument, scale: f32) -> Result<Vec<u8>> {
    let pixmap = render_document_pixmap(doc, scale)?;
    pixmap.encode_png().context("encode design PNG")
}
