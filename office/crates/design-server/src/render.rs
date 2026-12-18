//! High-DPI `tiny-skia` compositor for DesignDocument PNG export and raster previews.

use crate::model::{
    BezierPoint, BlendMode, DesignDocument, DesignNode, NodeKind, Paint, Rgba8, StrokeStyle,
};
use crate::raster::to_skia_blend;
use anyhow::{Context, Result};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint as SkiaPaint,
    PathBuilder, Pixmap, Point, RadialGradient, SpreadMode, Stroke, StrokeDash, Transform,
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
        Paint::MultiLinearGradient { start, end, stops } => {
            if stops.is_empty() {
                return None;
            }
            let [bx, by, bw, bh] = bounds;
            let p0 = Point::from_xy(bx + start[0] * bw, by + start[1] * bh);
            let p1 = Point::from_xy(bx + end[0] * bw, by + end[1] * bh);
            let sk_stops: Vec<GradientStop> = stops
                .iter()
                .map(|s| GradientStop::new(s.offset.clamp(0.0, 1.0), skia_color(s.color, opacity)))
                .collect();
            if sk_stops.len() >= 2
                && let Some(shader) =
                    LinearGradient::new(p0, p1, sk_stops, SpreadMode::Pad, Transform::identity())
            {
                sp.shader = shader;
            } else {
                sp.set_color(skia_color(stops[0].color, opacity));
            }
        }
        Paint::RadialGradient { center, focal, radius, stops } => {
            if stops.is_empty() {
                return None;
            }
            let [bx, by, bw, bh] = bounds;
            let f = focal.unwrap_or(*center);
            let sk_stops: Vec<GradientStop> = stops
                .iter()
                .map(|s| GradientStop::new(s.offset.clamp(0.0, 1.0), skia_color(s.color, opacity)))
                .collect();
            let unit_to_bbox = Transform::from_row(bw.max(0.5), 0.0, 0.0, bh.max(0.5), bx, by);
            if sk_stops.len() >= 2
                && let Some(shader) = RadialGradient::new(
                    Point::from_xy(f[0], f[1]),
                    Point::from_xy(center[0], center[1]),
                    radius.max(0.01),
                    sk_stops,
                    SpreadMode::Pad,
                    unit_to_bbox,
                )
            {
                sp.shader = shader;
            } else {
                sp.set_color(skia_color(stops[0].color, opacity));
            }
        }
    }
    Some(sp)
}

fn stroke_paint(
    style: &StrokeStyle,
    bounds: [f32; 4],
    opacity: f32,
    blend: BlendMode,
) -> (SkiaPaint<'static>, Stroke) {
    let mut sp = style
        .paint
        .as_ref()
        .and_then(|p| fill_paint(p, bounds, opacity, blend))
        .unwrap_or_else(|| {
            let mut fallback = SkiaPaint {
                anti_alias: true,
                blend_mode: to_skia_blend(blend),
                ..SkiaPaint::default()
            };
            fallback.set_color(skia_color(style.color, opacity));
            fallback
        });
    sp.anti_alias = true;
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
    if node.clip_rect.is_none()
        && node.clip_path.is_none()
        && base_idx.is_none()
        && node.layer_mask.is_none()
    {
        return None;
    }
    let transform = Transform::from_scale(scale, scale);
    let mut mask: Option<tiny_skia::Mask> = None;

    if let Some(bi) = base_idx
        && let Some(base_node) = doc.layers.get(bi)
    {
        match &base_node.kind {
            NodeKind::Raster { .. } | NodeKind::Image { .. } | NodeKind::Text { .. } => {
                // True Photoshop pixel-alpha clipping mask for Raster / Image / Text base layers!
                if let Some(mut base_pm) = Pixmap::new(pix_w, pix_h) {
                    let mut mask_node = base_node.clone();
                    mask_node.visible = true;
                    mask_node.opacity = 1.0;
                    mask_node.blend_mode = BlendMode::Normal;
                    draw_node_with_filters(&mut base_pm, &mask_node, scale, None);
                    let alpha_data: Vec<u8> = base_pm
                        .data()
                        .chunks_exact(4)
                        .map(|px| px[3])
                        .collect();
                    if let Some(size) = tiny_skia::IntSize::from_wh(pix_w, pix_h)
                        && let Some(m) = tiny_skia::Mask::from_vec(alpha_data, size)
                    {
                        mask = Some(m);
                    }
                }
            }
            _ => {
                if let Some(path) = node_clip_path(base_node)
                    && let Some(mut m) = tiny_skia::Mask::new(pix_w, pix_h)
                {
                    m.fill_path(&path, FillRule::Winding, true, transform);
                    mask = Some(m);
                }
            }
        }
    }
    if let Some(pts) = node.clip_path.as_deref()
        && let Some(path) = build_bezier_path(pts, true)
    {
        if let Some(m) = mask.as_mut() {
            m.intersect_path(&path, FillRule::Winding, true, transform);
        } else if let Some(mut m) = tiny_skia::Mask::new(pix_w, pix_h) {
            m.fill_path(&path, FillRule::Winding, true, transform);
            mask = Some(m);
        }
    }
    if let Some([cx, cy, cw, ch]) = node.clip_rect
        && let Some(path) = build_rounded_rect(cx, cy, cw, ch, 0.0)
    {
        if let Some(m) = mask.as_mut() {
            m.intersect_path(&path, FillRule::Winding, true, transform);
        } else if let Some(mut m) = tiny_skia::Mask::new(pix_w, pix_h) {
            m.fill_path(&path, FillRule::Winding, true, transform);
            mask = Some(m);
        }
    }
    if let Some(lm) = &node.layer_mask {
        let inv_scale = 1.0 / scale.max(0.01);
        let mut lm_data = vec![0u8; (pix_w as usize) * (pix_h as usize)];
        for py in 0..pix_h {
            let doc_y = (py as f32 + 0.5) * inv_scale;
            let row = (py as usize) * (pix_w as usize);
            for px in 0..pix_w {
                let doc_x = (px as f32 + 0.5) * inv_scale;
                lm_data[row + px as usize] = lm.visibility_at(doc_x, doc_y);
            }
        }
        if let Some(existing) = mask.as_mut() {
            for (dst, src) in existing.data_mut().iter_mut().zip(lm_data.iter()) {
                *dst = ((*dst as u16 * *src as u16 + 127) / 255) as u8;
            }
        } else if let Some(size) = tiny_skia::IntSize::from_wh(pix_w, pix_h)
            && let Some(m) = tiny_skia::Mask::from_vec(lm_data, size)
        {
            mask = Some(m);
        }
    }
    mask
}

fn draw_soft_shadow(
    pixmap: &mut Pixmap,
    path: &tiny_skia::Path,
    shadow: crate::model::DropShadow,
    opacity: f32,
    scale: f32,
    clip_mask: Option<&tiny_skia::Mask>,
) {
    let blur = shadow.blur.clamp(0.0, 64.0);
    let layers = if blur <= 1.0 { 1usize } else { 4usize };
    let base_a = shadow.color.alpha_f32() * opacity;
    if base_a <= 0.002 {
        return;
    }
    for i in (0..layers).rev() {
        let frac = (i as f32 + 1.0) / layers as f32;
        let spread = blur * 0.45 * frac;
        let step_a = base_a / (layers as f32 * 0.72);
        let mut sp = SkiaPaint {
            anti_alias: true,
            ..SkiaPaint::default()
        };
        sp.set_color(
            Color::from_rgba(
                shadow.color.r as f32 / 255.0,
                shadow.color.g as f32 / 255.0,
                shadow.color.b as f32 / 255.0,
                step_a.clamp(0.0, 0.9),
            )
            .unwrap_or(Color::TRANSPARENT),
        );
        let tr = Transform::from_translate(shadow.dx * scale, (shadow.dy + spread * 0.25) * scale)
            .pre_scale(scale, scale);
        pixmap.fill_path(path, &sp, FillRule::Winding, tr, clip_mask);
        if spread > 0.5 {
            let st = Stroke {
                width: (spread * 1.1).max(0.5),
                line_join: LineJoin::Round,
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(path, &sp, &st, tr, clip_mask);
        }
    }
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
                if let Some(sh) = node.shadow {
                    draw_soft_shadow(pixmap, &path, sh, node.opacity, scale, clip_mask);
                }
                if let Some(sp) = fill_paint(fill, bounds, node.opacity, node.blend_mode) {
                    pixmap.fill_path(&path, &sp, FillRule::Winding, transform, clip_mask);
                }
                if let Some(st) = stroke {
                    let (sp, sk) = stroke_paint(st, bounds, node.opacity, node.blend_mode);
                    pixmap.stroke_path(&path, &sp, &sk, transform, clip_mask);
                }
            }
        }
        NodeKind::Ellipse { x, y, width, height, fill, stroke } => {
            if let Some(path) = build_ellipse(*x, *y, *width, *height) {
                if let Some(sh) = node.shadow {
                    draw_soft_shadow(pixmap, &path, sh, node.opacity, scale, clip_mask);
                }
                if let Some(sp) = fill_paint(fill, bounds, node.opacity, node.blend_mode) {
                    pixmap.fill_path(&path, &sp, FillRule::Winding, transform, clip_mask);
                }
                if let Some(st) = stroke {
                    let (sp, sk) = stroke_paint(st, bounds, node.opacity, node.blend_mode);
                    pixmap.stroke_path(&path, &sp, &sk, transform, clip_mask);
                }
            }
        }
        NodeKind::Line { x1, y1, x2, y2, stroke } => {
            let mut pb = PathBuilder::new();
            pb.move_to(*x1, *y1);
            pb.line_to(*x2, *y2);
            if let Some(path) = pb.finish() {
                let (sp, sk) = stroke_paint(stroke, bounds, node.opacity, node.blend_mode);
                pixmap.stroke_path(&path, &sp, &sk, transform, clip_mask);
            }
        }
        NodeKind::Path { points, closed, fill, stroke } => {
            if let Some(path) = build_bezier_path(points, *closed) {
                if let Some(sp) = fill_paint(fill, bounds, node.opacity, node.blend_mode) {
                    pixmap.fill_path(&path, &sp, FillRule::Winding, transform, clip_mask);
                }
                if let Some(st) = stroke {
                    let (sp, sk) = stroke_paint(st, bounds, node.opacity, node.blend_mode);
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
            crate::text_render::draw_text_node_styled(
                pixmap,
                *x,
                *y,
                *width,
                content,
                *font_size,
                *bold,
                *color,
                *align,
                node.text_style,
                node.opacity,
                node.blend_mode,
                scale,
                clip_mask,
            );
        }
        NodeKind::Raster { bitmap } => {
            bitmap.composite_onto_clipped(pixmap, scale, node.opacity, node.blend_mode, clip_mask);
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

fn draw_node_with_filters(
    pixmap: &mut Pixmap,
    node: &DesignNode,
    scale: f32,
    clip_mask: Option<&tiny_skia::Mask>,
) {
    if !node.visible || node.opacity <= 0.001 {
        return;
    }
    if node.filters.is_default() {
        draw_node(pixmap, node, scale, clip_mask);
        return;
    }
    let Some(mut scratch) = Pixmap::new(pixmap.width(), pixmap.height()) else {
        draw_node(pixmap, node, scale, clip_mask);
        return;
    };
    let mut raw_node = node.clone();
    raw_node.opacity = 1.0;
    raw_node.blend_mode = BlendMode::Normal;
    draw_node(&mut scratch, &raw_node, scale, None);
    crate::filters::apply_layer_filters(&mut scratch, node.filters, scale);
    let paint = tiny_skia::PixmapPaint {
        opacity: node.opacity.clamp(0.0, 1.0),
        blend_mode: to_skia_blend(node.blend_mode),
        quality: tiny_skia::FilterQuality::Nearest,
    };
    pixmap.draw_pixmap(0, 0, scratch.as_ref(), &paint, Transform::identity(), clip_mask);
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
        draw_node_with_filters(&mut pixmap, node, scale, clip_mask.as_ref());
    }
    if !doc.post_grade.is_default() {
        crate::filters::apply_layer_filters(&mut pixmap, doc.post_grade, scale);
    }
    if doc.paper_grain > 0.001 {
        apply_paper_grain(&mut pixmap, doc.paper_grain.clamp(0.0, 1.0));
    }
    Ok(pixmap)
}

/// Apply deterministic 3-scale organic print paper grain (fine 1× + mid 1/3× + coarse 1/8×)
/// so crisp vector art gains warm art-book print tactile texture.
fn apply_paper_grain(pixmap: &mut Pixmap, strength: f32) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    if w == 0 || h == 0 {
        return;
    }
    let hash_n = |x: u32, y: u32, salt: u32| -> f32 {
        let mut v = x.wrapping_mul(374_761_393)
            ^ y.wrapping_mul(668_265_263)
            ^ salt.wrapping_mul(2_246_822_519);
        v = (v ^ (v >> 13)).wrapping_mul(1_274_126_177);
        let u = (v ^ (v >> 16)) & 0xFFFF;
        (u as f32 / 32767.5) - 1.0
    };
    let sample_smooth = |fx: f32, fy: f32, salt: u32| -> f32 {
        let x0 = fx.floor() as u32;
        let y0 = fy.floor() as u32;
        let tx = fx - fx.floor();
        let ty = fy - fy.floor();
        let a = hash_n(x0, y0, salt);
        let b = hash_n(x0 + 1, y0, salt);
        let c = hash_n(x0, y0 + 1, salt);
        let d = hash_n(x0 + 1, y0 + 1, salt);
        let top = a + (b - a) * tx;
        let bot = c + (d - c) * tx;
        top + (bot - top) * ty
    };

    let fine_amp = 9.0 * strength;
    let mid_amp = 6.0 * strength;
    let coarse_amp = 4.0 * strength;
    let data = pixmap.data_mut();
    for y in 0..h {
        let fy_mid = y as f32 * 0.32;
        let fy_coarse = y as f32 * 0.14;
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let a = data[idx + 3];
            if a == 0 {
                continue;
            }
            let n_fine = hash_n(x as u32, y as u32, 7799) * fine_amp;
            let n_mid = sample_smooth(x as f32 * 0.32, fy_mid, 9137) * mid_amp;
            let n_coarse = sample_smooth(x as f32 * 0.14, fy_coarse, 14231) * coarse_amp;
            let delta = (n_fine + n_mid + n_coarse) * (a as f32 / 255.0);
            for ch in 0..3 {
                let v = (data[idx + ch] as f32 + delta).clamp(0.0, a as f32);
                data[idx + ch] = v.round() as u8;
            }
        }
    }
}

/// Encode the composited document as PNG bytes.
pub fn export_png(doc: &DesignDocument, scale: f32) -> Result<Vec<u8>> {
    let pixmap = render_document_pixmap(doc, scale)?;
    pixmap.encode_png().context("encode design PNG")
}
