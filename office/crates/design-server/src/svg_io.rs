//! Bidirectional native `.svg` import/export and `.qdesign` JSON project serialization.

use crate::bezier::{
    ellipse_to_bezier, format_svg_path_d, parse_svg_subpaths, rounded_rect_to_bezier,
};
use crate::model::{
    Artboard, BezierPoint, BlendMode, DesignDocument, DesignNode, GradientStop, NodeKind, Paint,
    Rgba8, StrokeStyle, TextAlign, default_swatches,
};
use anyhow::{Context, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::HashMap;
use std::fmt::Write as _;

fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn fmt_f(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if (r - r.round()).abs() < 1e-4 {
        format!("{}", r.round() as i64)
    } else {
        let s = format!("{r:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn svg_color(c: Rgba8) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

fn push_paint_attrs(
    out: &mut String,
    defs: &mut String,
    grad_counter: &mut usize,
    paint: &Paint,
) {
    match paint {
        Paint::None => out.push_str(r#" fill="none""#),
        Paint::Solid { color } => {
            let _ = write!(out, r#" fill="{}""#, svg_color(*color));
            if color.a < 255 {
                let _ = write!(out, r#" fill-opacity="{}""#, fmt_f(color.alpha_f32()));
            }
        }
        Paint::LinearGradient { start, end, from, to } => {
            *grad_counter += 1;
            let id = format!("grad_{}", *grad_counter);
            let _ = writeln!(
                defs,
                r#"    <linearGradient id="{id}" x1="{}%" y1="{}%" x2="{}%" y2="{}%">"#,
                fmt_f(start[0] * 100.0),
                fmt_f(start[1] * 100.0),
                fmt_f(end[0] * 100.0),
                fmt_f(end[1] * 100.0),
            );
            let _ = writeln!(
                defs,
                r#"      <stop offset="0%" stop-color="{}" stop-opacity="{}"/>"#,
                svg_color(*from),
                fmt_f(from.alpha_f32())
            );
            let _ = writeln!(
                defs,
                r#"      <stop offset="100%" stop-color="{}" stop-opacity="{}"/>"#,
                svg_color(*to),
                fmt_f(to.alpha_f32())
            );
            defs.push_str("    </linearGradient>\n");
            let _ = write!(out, r#" fill="url(#{id})""#);
        }
        Paint::MultiLinearGradient { start, end, stops } => {
            *grad_counter += 1;
            let id = format!("grad_{}", *grad_counter);
            let _ = writeln!(
                defs,
                r#"    <linearGradient id="{id}" x1="{}%" y1="{}%" x2="{}%" y2="{}%">"#,
                fmt_f(start[0] * 100.0),
                fmt_f(start[1] * 100.0),
                fmt_f(end[0] * 100.0),
                fmt_f(end[1] * 100.0),
            );
            for s in stops {
                let _ = writeln!(
                    defs,
                    r#"      <stop offset="{}%" stop-color="{}" stop-opacity="{}"/>"#,
                    fmt_f(s.offset * 100.0),
                    svg_color(s.color),
                    fmt_f(s.color.alpha_f32())
                );
            }
            defs.push_str("    </linearGradient>\n");
            let _ = write!(out, r#" fill="url(#{id})""#);
        }
        Paint::RadialGradient { center, focal, radius, stops } => {
            *grad_counter += 1;
            let id = format!("grad_{}", *grad_counter);
            let _ = write!(
                defs,
                r#"    <radialGradient id="{id}" cx="{}%" cy="{}%" r="{}%""#,
                fmt_f(center[0] * 100.0),
                fmt_f(center[1] * 100.0),
                fmt_f(radius * 100.0),
            );
            if let Some(f) = focal {
                let _ = write!(
                    defs,
                    r#" fx="{}%" fy="{}%""#,
                    fmt_f(f[0] * 100.0),
                    fmt_f(f[1] * 100.0)
                );
            }
            defs.push_str(">\n");
            for s in stops {
                let _ = writeln!(
                    defs,
                    r#"      <stop offset="{}%" stop-color="{}" stop-opacity="{}"/>"#,
                    fmt_f(s.offset * 100.0),
                    svg_color(s.color),
                    fmt_f(s.color.alpha_f32())
                );
            }
            defs.push_str("    </radialGradient>\n");
            let _ = write!(out, r#" fill="url(#{id})""#);
        }
    }
}

fn push_stroke_attrs(out: &mut String, stroke: Option<&StrokeStyle>) {
    let Some(st) = stroke else {
        return;
    };
    let _ = write!(
        out,
        r#" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round""#,
        svg_color(st.color),
        fmt_f(st.width),
    );
    if st.color.a < 255 {
        let _ = write!(out, r#" stroke-opacity="{}""#, fmt_f(st.color.alpha_f32()));
    }
    if st.dashed {
        let dash = (st.width * 3.0).max(6.0);
        let _ = write!(
            out,
            r#" stroke-dasharray="{} {}""#,
            fmt_f(dash),
            fmt_f(dash * 0.7)
        );
    }
}

fn push_common_attrs(out: &mut String, node: &DesignNode) {
    let _ = write!(out, r#" data-qa-name="{}""#, xml_escape(&node.name));
    if (node.opacity - 1.0).abs() > 0.005 {
        let _ = write!(out, r#" opacity="{}""#, fmt_f(node.opacity));
    }
    if node.blend_mode != BlendMode::Normal {
        let _ = write!(out, r#" style="mix-blend-mode:{}""#, node.blend_mode.svg_css());
    }
}

/// Export a `DesignDocument` as clean, human-readable, standards-compliant SVG.
pub fn export_svg(doc: &DesignDocument) -> String {
    let w = fmt_f(doc.artboard.width);
    let h = fmt_f(doc.artboard.height);
    let mut defs = String::new();
    let mut body = String::new();
    let mut grad_counter = 0usize;
    let mut clip_counter = 0usize;

    if doc.artboard.background.a > 0 {
        let _ = write!(
            body,
            r#"  <rect width="{w}" height="{h}" fill="{}" data-qa-bg="1""#,
            svg_color(doc.artboard.background)
        );
        if doc.artboard.background.a < 255 {
            let _ = write!(
                body,
                r#" fill-opacity="{}""#,
                fmt_f(doc.artboard.background.alpha_f32())
            );
        }
        body.push_str("/>\n");
    }

    for (layer_idx, node) in doc.layers.iter().enumerate() {
        if !node.visible {
            continue;
        }
        let mut clip_wrappers: Vec<String> = Vec::new();
        if let Some(bi) = doc.clip_base_index(layer_idx)
            && let Some(base) = doc.layers.get(bi)
        {
            clip_counter += 1;
            let cid = format!("clip_{clip_counter}");
            let _ = writeln!(defs, r#"    <clipPath id="{cid}">"#);
            match &base.kind {
                NodeKind::Rect { x, y, width, height, radius, .. } => {
                    let _ = write!(
                        defs,
                        r#"      <rect x="{}" y="{}" width="{}" height="{}""#,
                        fmt_f(*x),
                        fmt_f(*y),
                        fmt_f(*width),
                        fmt_f(*height)
                    );
                    if *radius > 0.1 {
                        let _ = write!(defs, r#" rx="{}" ry="{}""#, fmt_f(*radius), fmt_f(*radius));
                    }
                    defs.push_str("/>\n");
                }
                NodeKind::Ellipse { x, y, width, height, .. } => {
                    let _ = writeln!(
                        defs,
                        r#"      <ellipse cx="{}" cy="{}" rx="{}" ry="{}"/>"#,
                        fmt_f(x + width * 0.5),
                        fmt_f(y + height * 0.5),
                        fmt_f(width * 0.5),
                        fmt_f(height * 0.5)
                    );
                }
                NodeKind::Path { points, closed, .. } => {
                    let d = format_svg_path_d(points, *closed);
                    let _ = writeln!(defs, r#"      <path d="{d}"/>"#);
                }
                _ => {
                    let [bx, by, bw, bh] = base.bounds();
                    let _ = writeln!(
                        defs,
                        r#"      <rect x="{}" y="{}" width="{}" height="{}"/>"#,
                        fmt_f(bx),
                        fmt_f(by),
                        fmt_f(bw),
                        fmt_f(bh)
                    );
                }
            }
            defs.push_str("    </clipPath>\n");
            clip_wrappers.push(cid);
        }
        if let Some(pts) = node.clip_path.as_deref()
            && !pts.is_empty()
        {
            clip_counter += 1;
            let cid = format!("clip_{clip_counter}");
            let d = format_svg_path_d(pts, true);
            let _ = writeln!(defs, r#"    <clipPath id="{cid}"><path d="{d}"/></clipPath>"#);
            clip_wrappers.push(cid);
        }
        if let Some([cx, cy, cw, ch]) = node.clip_rect {
            clip_counter += 1;
            let cid = format!("clip_{clip_counter}");
            let _ = writeln!(
                defs,
                r#"    <clipPath id="{cid}"><rect x="{}" y="{}" width="{}" height="{}"/></clipPath>"#,
                fmt_f(cx),
                fmt_f(cy),
                fmt_f(cw),
                fmt_f(ch)
            );
            clip_wrappers.push(cid);
        }
        let mut shadow_filter_attr = String::new();
        if let Some(sh) = node.shadow {
            clip_counter += 1;
            let fid = format!("shadow_{clip_counter}");
            let _ = writeln!(
                defs,
                r#"    <filter id="{fid}" x="-30%" y="-30%" width="160%" height="160%"><feDropShadow dx="{}" dy="{}" stdDeviation="{}" flood-color="{}" flood-opacity="{}"/></filter>"#,
                fmt_f(sh.dx),
                fmt_f(sh.dy),
                fmt_f((sh.blur * 0.5).max(0.5)),
                svg_color(sh.color),
                fmt_f(sh.color.alpha_f32()),
            );
            shadow_filter_attr = format!(r#" filter="url(#{fid})""#);
        }
        for cid in &clip_wrappers {
            let _ = writeln!(body, r#"  <g clip-path="url(#{cid})">"#);
        }
        if !shadow_filter_attr.is_empty() {
            let _ = writeln!(body, r#"  <g{shadow_filter_attr}>"#);
        }
        match &node.kind {
            NodeKind::Rect { x, y, width, height, radius, fill, stroke } => {
                let _ = write!(
                    body,
                    r#"  <rect x="{}" y="{}" width="{}" height="{}""#,
                    fmt_f(*x),
                    fmt_f(*y),
                    fmt_f(*width),
                    fmt_f(*height)
                );
                if *radius > 0.1 {
                    let _ = write!(body, r#" rx="{}" ry="{}""#, fmt_f(*radius), fmt_f(*radius));
                }
                push_paint_attrs(&mut body, &mut defs, &mut grad_counter, fill);
                push_stroke_attrs(&mut body, stroke.as_ref());
                push_common_attrs(&mut body, node);
                body.push_str("/>\n");
            }
            NodeKind::Ellipse { x, y, width, height, fill, stroke } => {
                let cx = x + width * 0.5;
                let cy = y + height * 0.5;
                let rx = width * 0.5;
                let ry = height * 0.5;
                let _ = write!(
                    body,
                    r#"  <ellipse cx="{}" cy="{}" rx="{}" ry="{}""#,
                    fmt_f(cx),
                    fmt_f(cy),
                    fmt_f(rx),
                    fmt_f(ry)
                );
                push_paint_attrs(&mut body, &mut defs, &mut grad_counter, fill);
                push_stroke_attrs(&mut body, stroke.as_ref());
                push_common_attrs(&mut body, node);
                body.push_str("/>\n");
            }
            NodeKind::Line { x1, y1, x2, y2, stroke } => {
                let _ = write!(
                    body,
                    r#"  <line x1="{}" y1="{}" x2="{}" y2="{}""#,
                    fmt_f(*x1),
                    fmt_f(*y1),
                    fmt_f(*x2),
                    fmt_f(*y2)
                );
                push_stroke_attrs(&mut body, Some(stroke));
                push_common_attrs(&mut body, node);
                body.push_str("/>\n");
            }
            NodeKind::Path { points, closed, fill, stroke } => {
                let d = format_svg_path_d(points, *closed);
                if d.is_empty() {
                    continue;
                }
                let _ = write!(body, r#"  <path d="{d}""#);
                push_paint_attrs(&mut body, &mut defs, &mut grad_counter, fill);
                push_stroke_attrs(&mut body, stroke.as_ref());
                push_common_attrs(&mut body, node);
                body.push_str("/>\n");
            }
            NodeKind::Text { x, y, width, height: _, content, font_size, bold, color, align } => {
                let (tx, anchor) = match align {
                    TextAlign::Left => (*x, "start"),
                    TextAlign::Center => (*x + width * 0.5, "middle"),
                    TextAlign::Right => (*x + *width, "end"),
                };
                let ty = *y + *font_size;
                let weight = if *bold { "700" } else { "400" };
                let _ = write!(
                    body,
                    r#"  <text x="{}" y="{}" font-size="{}" font-weight="{weight}" text-anchor="{anchor}" font-family="Microsoft YaHei, PingFang SC, Noto Sans CJK SC, sans-serif" fill="{}""#,
                    fmt_f(tx),
                    fmt_f(ty),
                    fmt_f(*font_size),
                    svg_color(*color),
                );
                if color.a < 255 {
                    let _ = write!(body, r#" fill-opacity="{}""#, fmt_f(color.alpha_f32()));
                }
                push_common_attrs(&mut body, node);
                let _ = writeln!(body, ">{}</text>", xml_escape(content));
            }
            NodeKind::Raster { bitmap } => {
                if let Ok(Some((bx, by, bw, bh, png_bytes))) = bitmap.encode_png() {
                    let b64 = STANDARD.encode(&png_bytes);
                    let _ = write!(
                        body,
                        r#"  <image x="{}" y="{}" width="{bw}" height="{bh}" href="data:image/png;base64,{b64}""#,
                        fmt_f(bx),
                        fmt_f(by)
                    );
                    push_common_attrs(&mut body, node);
                    body.push_str("/>\n");
                }
            }
            NodeKind::Image { x, y, width, height, png_base64, adjustments, .. } => {
                let encoded = if adjustments.is_identity() {
                    png_base64.clone()
                } else if let Ok(raw) = crate::photo::RgbaImageBuf::from_png_base64(png_base64) {
                    let graded = crate::photo::grade::apply_photo_adjustments(&raw, adjustments, None);
                    graded.to_png_base64().unwrap_or_else(|_| png_base64.clone())
                } else {
                    png_base64.clone()
                };
                let _ = write!(
                    body,
                    r#"  <image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" href="data:image/png;base64,{encoded}""#,
                    fmt_f(*x),
                    fmt_f(*y),
                    fmt_f(*width),
                    fmt_f(*height),
                );
                push_common_attrs(&mut body, node);
                body.push_str("/>\n");
            }
        }
        if !shadow_filter_attr.is_empty() {
            body.push_str("  </g>\n");
        }
        for _ in &clip_wrappers {
            body.push_str("  </g>\n");
        }
    }

    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#
    );
    svg.push('\n');
    if !defs.is_empty() {
        svg.push_str("  <defs>\n");
        svg.push_str(&defs);
        svg.push_str("  </defs>\n");
    }
    svg.push_str(&body);
    svg.push_str("</svg>\n");
    svg
}

fn parse_len(raw: Option<&str>) -> Option<f32> {
    let s = raw?.trim();
    let num = s.trim_end_matches("px").trim_end_matches("pt").trim();
    num.parse::<f32>().ok()
}

fn parse_color_attr(raw: &str, opacity_mul: f32) -> Option<Rgba8> {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("transparent") {
        return None;
    }
    let mut c = match s.to_ascii_lowercase().as_str() {
        "white" => Rgba8::WHITE,
        "black" => Rgba8::BLACK,
        "red" => Rgba8::rgb(239, 68, 68),
        "green" => Rgba8::rgb(29, 158, 117),
        "blue" => Rgba8::rgb(59, 130, 246),
        "gray" | "grey" => Rgba8::rgb(107, 114, 128),
        _ => Rgba8::from_hex(s)?,
    };
    c.a = ((c.a as f32 * opacity_mul).round() as u8).min(255);
    Some(c)
}

fn parse_paint(
    raw: Option<&str>,
    fill_opacity: f32,
    grads: &HashMap<String, Paint>,
    default_solid: Option<Rgba8>,
) -> Paint {
    let Some(s) = raw.map(str::trim) else {
        return default_solid.map_or(Paint::None, Paint::solid);
    };
    if s.eq_ignore_ascii_case("none") {
        return Paint::None;
    }
    if let Some(id) = s
        .strip_prefix("url(#")
        .and_then(|r| r.strip_suffix(')'))
        && let Some(g) = grads.get(id)
    {
        return g.clone();
    }
    parse_color_attr(s, fill_opacity).map_or(Paint::None, Paint::solid)
}

fn parse_stroke(
    node: roxmltree::Node<'_, '_>,
    scale: f32,
    grads: &HashMap<String, Paint>,
) -> Option<StrokeStyle> {
    let stroke_raw = node.attribute("stroke")?.trim();
    if stroke_raw.is_empty() || stroke_raw.eq_ignore_ascii_case("none") {
        return None;
    }
    let stroke_op = node
        .attribute("stroke-opacity")
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(1.0);
    let (color, paint) = if let Some(id) = stroke_raw
        .strip_prefix("url(#")
        .and_then(|r| r.strip_suffix(')'))
        && let Some(g) = grads.get(id)
    {
        let fallback = g.solid_color().unwrap_or(Rgba8::BLACK);
        (fallback, Some(g.clone()))
    } else {
        (parse_color_attr(stroke_raw, stroke_op)?, None)
    };
    let raw_w = parse_len(node.attribute("stroke-width")).unwrap_or(1.5);
    if raw_w <= 0.001 {
        return None;
    }
    let width = (raw_w * scale.max(0.05)).max(0.2);
    let dashed = node
        .attribute("stroke-dasharray")
        .is_some_and(|v| !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("none"));
    Some(StrokeStyle { color, width, dashed, paint })
}

/// Standard 2D SVG affine transform matrix `[a, b, c, d, e, f]` where:
/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
#[derive(Debug, Clone, Copy)]
struct Mat2D {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Mat2D {
    const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    fn mul(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            e: self.a * rhs.e + self.c * rhs.f + self.e,
            f: self.b * rhs.e + self.d * rhs.f + self.f,
        }
    }

    fn translate(tx: f32, ty: f32) -> Self {
        Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: tx, f: ty }
    }

    fn scale(sx: f32, sy: f32) -> Self {
        Self { a: sx, b: 0.0, c: 0.0, d: sy, e: 0.0, f: 0.0 }
    }

    fn rotate_deg(deg: f32, cx: f32, cy: f32) -> Self {
        let rad = deg.to_radians();
        let (s, c) = rad.sin_cos();
        let r = Self { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 };
        if cx.abs() > 1e-4 || cy.abs() > 1e-4 {
            Self::translate(cx, cy).mul(r).mul(Self::translate(-cx, -cy))
        } else {
            r
        }
    }

    fn apply_pt(self, p: [f32; 2]) -> [f32; 2] {
        [
            self.a * p[0] + self.c * p[1] + self.e,
            self.b * p[0] + self.d * p[1] + self.f,
        ]
    }

    fn apply_bezier(self, pts: &mut [BezierPoint]) {
        for pt in pts.iter_mut() {
            pt.anchor = self.apply_pt(pt.anchor);
            if let Some(h) = &mut pt.handle_in {
                *h = self.apply_pt(*h);
            }
            if let Some(h) = &mut pt.handle_out {
                *h = self.apply_pt(*h);
            }
        }
    }

    fn is_axis_aligned_positive(self) -> bool {
        self.b.abs() < 1e-4 && self.c.abs() < 1e-4 && self.a > 0.0 && self.d > 0.0
    }

    fn stroke_scale(self) -> f32 {
        let sx = self.a.hypot(self.b);
        let sy = self.c.hypot(self.d);
        ((sx + sy) * 0.5).max(0.05)
    }
}

fn parse_transform_attr(raw: Option<&str>) -> Mat2D {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Mat2D::IDENTITY;
    };
    let mut cur = Mat2D::IDENTITY;
    let mut rest = s;
    while let Some(open) = rest.find('(') {
        let op = rest[..open].trim().trim_start_matches(',').trim();
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find(')') else { break };
        let args_str = &after_open[..close];
        let nums: Vec<f32> = args_str
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();
        let m = match op {
            "translate" => match nums.as_slice() {
                [tx, ty, ..] => Mat2D::translate(*tx, *ty),
                [tx] => Mat2D::translate(*tx, 0.0),
                _ => Mat2D::IDENTITY,
            },
            "scale" => match nums.as_slice() {
                [sx, sy, ..] => Mat2D::scale(*sx, *sy),
                [s] => Mat2D::scale(*s, *s),
                _ => Mat2D::IDENTITY,
            },
            "rotate" => match nums.as_slice() {
                [deg, cx, cy, ..] => Mat2D::rotate_deg(*deg, *cx, *cy),
                [deg] => Mat2D::rotate_deg(*deg, 0.0, 0.0),
                _ => Mat2D::IDENTITY,
            },
            "matrix" => match nums.as_slice() {
                [a, b, c, d, e, f, ..] => Mat2D { a: *a, b: *b, c: *c, d: *d, e: *e, f: *f },
                _ => Mat2D::IDENTITY,
            },
            "skewX" => nums.first().map_or(Mat2D::IDENTITY, |deg| Mat2D {
                a: 1.0,
                b: 0.0,
                c: deg.to_radians().tan(),
                d: 1.0,
                e: 0.0,
                f: 0.0,
            }),
            "skewY" => nums.first().map_or(Mat2D::IDENTITY, |deg| Mat2D {
                a: 1.0,
                b: deg.to_radians().tan(),
                c: 0.0,
                d: 1.0,
                e: 0.0,
                f: 0.0,
            }),
            _ => Mat2D::IDENTITY,
        };
        cur = cur.mul(m);
        rest = &after_open[close + 1..];
    }
    cur
}

fn parse_clip_url(raw: Option<&str>) -> Option<&str> {
    let s = raw?.trim();
    s.strip_prefix("url(#")?.strip_suffix(')')
}

fn parse_gradient_stops(node: roxmltree::Node<'_, '_>) -> Vec<GradientStop> {
    let stop_nodes: Vec<_> = node
        .children()
        .filter(|c| c.tag_name().name() == "stop")
        .collect();
    let count = stop_nodes.len();
    stop_nodes
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let op = c
                .attribute("stop-opacity")
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(1.0);
            let color = c
                .attribute("stop-color")
                .and_then(|col| parse_color_attr(col, op))?;
            let default_off = if count <= 1 {
                0.0
            } else {
                i as f32 / (count - 1) as f32
            };
            let offset = parse_pct_or_num(c.attribute("offset"), default_off);
            Some(GradientStop { offset, color })
        })
        .collect()
}

fn parse_pct_or_num(raw: Option<&str>, default: f32) -> f32 {
    let Some(s) = raw.map(str::trim) else {
        return default;
    };
    if let Some(p) = s.strip_suffix('%') {
        p.parse::<f32>().map_or(default, |v| (v / 100.0).clamp(0.0, 1.0))
    } else {
        s.parse::<f32>().map_or(default, |v| v.clamp(0.0, 1.0))
    }
}

/// Import a standard `.svg` string into an editable `DesignDocument`.
pub fn import_svg(svg_text: &str) -> Result<DesignDocument> {
    let xml = roxmltree::Document::parse(svg_text).context("parse SVG XML")?;
    let root = xml.root_element();
    anyhow::ensure!(root.tag_name().name() == "svg", "root element is not <svg>");

    let (mut width, mut height) = (512.0f32, 512.0f32);
    let mut vb_rect: Option<[f32; 4]> = None;
    if let Some(vb) = root.attribute("viewBox") {
        let nums: Vec<f32> = vb
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();
        if nums.len() >= 4 && nums[2] > 0.0 && nums[3] > 0.0 {
            width = nums[2];
            height = nums[3];
            vb_rect = Some([nums[0], nums[1], nums[2], nums[3]]);
        }
    }
    if let Some(w) = parse_len(root.attribute("width")).filter(|&v| v > 0.0) {
        width = w;
    }
    if let Some(h) = parse_len(root.attribute("height")).filter(|&v| v > 0.0) {
        height = h;
    }
    let root_mat = if let Some([vx, vy, vw, vh]) = vb_rect {
        let sx = width / vw;
        let sy = height / vh;
        Mat2D::scale(sx, sy).mul(Mat2D::translate(-vx, -vy))
    } else {
        Mat2D::IDENTITY
    };

    // Collect `<linearGradient>`, `<radialGradient>`, and `<clipPath>` definitions.
    let mut grads: HashMap<String, Paint> = HashMap::new();
    let mut clips: HashMap<String, Vec<BezierPoint>> = HashMap::new();
    for node in xml.descendants() {
        match node.tag_name().name() {
            "linearGradient" => {
                if let Some(id) = node.attribute("id") {
                    let x1 = parse_pct_or_num(node.attribute("x1"), 0.0);
                    let y1 = parse_pct_or_num(node.attribute("y1"), 0.0);
                    let x2 = parse_pct_or_num(node.attribute("x2"), 1.0);
                    let y2 = parse_pct_or_num(node.attribute("y2"), 0.0);
                    let stops = parse_gradient_stops(node);
                    if stops.len() == 2
                        && stops[0].offset.abs() < 0.01
                        && (stops[1].offset - 1.0).abs() < 0.01
                    {
                        grads.insert(
                            id.to_owned(),
                            Paint::LinearGradient {
                                start: [x1, y1],
                                end: [x2, y2],
                                from: stops[0].color,
                                to: stops[1].color,
                            },
                        );
                    } else if stops.len() >= 2 {
                        grads.insert(
                            id.to_owned(),
                            Paint::MultiLinearGradient { start: [x1, y1], end: [x2, y2], stops },
                        );
                    }
                }
            }
            "radialGradient" => {
                if let Some(id) = node.attribute("id") {
                    let cx = parse_pct_or_num(node.attribute("cx"), 0.5);
                    let cy = parse_pct_or_num(node.attribute("cy"), 0.5);
                    let r = parse_pct_or_num(node.attribute("r"), 0.5);
                    let focal = match (node.attribute("fx"), node.attribute("fy")) {
                        (Some(fx), Some(fy)) => {
                            Some([parse_pct_or_num(Some(fx), cx), parse_pct_or_num(Some(fy), cy)])
                        }
                        _ => None,
                    };
                    let stops = parse_gradient_stops(node);
                    if stops.len() >= 2 {
                        grads.insert(
                            id.to_owned(),
                            Paint::RadialGradient {
                                center: [cx, cy],
                                focal,
                                radius: r.max(0.01),
                                stops,
                            },
                        );
                    }
                }
            }
            "clipPath" => {
                if let Some(id) = node.attribute("id") {
                    for shape in node.children().filter(|c| c.is_element()) {
                        let local_m = parse_transform_attr(shape.attribute("transform"));
                        let mut pts = match shape.tag_name().name() {
                            "path" => {
                                let subs = parse_svg_subpaths(shape.attribute("d").unwrap_or(""));
                                subs.into_iter().next().map(|(p, _)| p).unwrap_or_default()
                            }
                            "rect" => {
                                let x = parse_len(shape.attribute("x")).unwrap_or(0.0);
                                let y = parse_len(shape.attribute("y")).unwrap_or(0.0);
                                let w = parse_len(shape.attribute("width")).unwrap_or(0.0);
                                let h = parse_len(shape.attribute("height")).unwrap_or(0.0);
                                let r = parse_len(shape.attribute("rx"))
                                    .or_else(|| parse_len(shape.attribute("ry")))
                                    .unwrap_or(0.0);
                                rounded_rect_to_bezier(x, y, w, h, r)
                            }
                            "ellipse" => {
                                let cx = parse_len(shape.attribute("cx")).unwrap_or(0.0);
                                let cy = parse_len(shape.attribute("cy")).unwrap_or(0.0);
                                let rx = parse_len(shape.attribute("rx")).unwrap_or(0.0);
                                let ry = parse_len(shape.attribute("ry")).unwrap_or(0.0);
                                ellipse_to_bezier(cx, cy, rx, ry)
                            }
                            "circle" => {
                                let cx = parse_len(shape.attribute("cx")).unwrap_or(0.0);
                                let cy = parse_len(shape.attribute("cy")).unwrap_or(0.0);
                                let r = parse_len(shape.attribute("r")).unwrap_or(0.0);
                                ellipse_to_bezier(cx, cy, r, r)
                            }
                            _ => Vec::new(),
                        };
                        if !pts.is_empty() {
                            local_m.apply_bezier(&mut pts);
                            clips.insert(id.to_owned(), pts);
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut background = Rgba8::WHITE;
    let mut layers = Vec::new();
    let mut counter = 0usize;
    collect_svg_children(
        root,
        root_mat,
        1.0,
        None,
        &grads,
        &clips,
        &mut background,
        &mut layers,
        &mut counter,
    );

    Ok(DesignDocument {
        version: 1,
        artboard: Artboard {
            name: "导入的 SVG".into(),
            width,
            height,
            background,
        },
        layers,
        swatches: default_swatches(),
        steps: Vec::new(),
        screens: Vec::new(),
        links: Vec::new(),
        annotations: Vec::new(),
        paper_grain: 0.0,
        post_grade: crate::model::LayerFilters::default(),
        source_script: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn collect_svg_children(
    parent: roxmltree::Node<'_, '_>,
    parent_mat: Mat2D,
    parent_opacity: f32,
    inherited_clip: Option<&[BezierPoint]>,
    grads: &HashMap<String, Paint>,
    clips: &HashMap<String, Vec<BezierPoint>>,
    background: &mut Rgba8,
    layers: &mut Vec<DesignNode>,
    counter: &mut usize,
) {
    for child in parent.children().filter(|c| c.is_element()) {
        let tag = child.tag_name().name();
        if matches!(tag, "defs" | "title" | "desc" | "metadata" | "style" | "clipPath") {
            continue;
        }
        let local_mat = parse_transform_attr(child.attribute("transform"));
        let cur_mat = parent_mat.mul(local_mat);
        let op = parent_opacity
            * child
                .attribute("opacity")
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
        let local_clip: Option<Vec<BezierPoint>> = parse_clip_url(child.attribute("clip-path"))
            .and_then(|cid| clips.get(cid))
            .map(|pts| {
                let mut t = pts.clone();
                cur_mat.apply_bezier(&mut t);
                t
            });
        let eff_clip: Option<&[BezierPoint]> = local_clip.as_deref().or(inherited_clip);

        if tag == "g" {
            collect_svg_children(
                child,
                cur_mat,
                op,
                eff_clip,
                grads,
                clips,
                background,
                layers,
                counter,
            );
            continue;
        }
        let fill_op = child
            .attribute("fill-opacity")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(1.0);
        let fill = parse_paint(child.attribute("fill"), fill_op, grads, Some(Rgba8::BLACK));
        let stroke = parse_stroke(child, cur_mat.stroke_scale(), grads);
        let custom_name = child.attribute("data-qa-name").or_else(|| child.attribute("id"));

        if tag == "rect" && child.attribute("data-qa-bg") == Some("1") {
            if let Paint::Solid { color } = fill {
                *background = color;
            }
            continue;
        }

        let mut created_nodes: Vec<DesignNode> = Vec::new();
        match tag {
            "rect" => {
                let x = parse_len(child.attribute("x")).unwrap_or(0.0);
                let y = parse_len(child.attribute("y")).unwrap_or(0.0);
                let width = parse_len(child.attribute("width")).unwrap_or(100.0).max(1.0);
                let height = parse_len(child.attribute("height")).unwrap_or(100.0).max(1.0);
                let radius = parse_len(child.attribute("rx"))
                    .or_else(|| parse_len(child.attribute("ry")))
                    .unwrap_or(0.0);
                *counter += 1;
                if cur_mat.is_axis_aligned_positive() {
                    let p0 = cur_mat.apply_pt([x, y]);
                    let p1 = cur_mat.apply_pt([x + width, y + height]);
                    created_nodes.push(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("矩形 {}", *counter)),
                        NodeKind::Rect {
                            x: p0[0],
                            y: p0[1],
                            width: (p1[0] - p0[0]).max(1.0),
                            height: (p1[1] - p0[1]).max(1.0),
                            radius: radius * cur_mat.stroke_scale(),
                            fill,
                            stroke,
                        },
                    ));
                } else {
                    let mut points = rounded_rect_to_bezier(x, y, width, height, radius);
                    cur_mat.apply_bezier(&mut points);
                    created_nodes.push(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("矩形 {}", *counter)),
                        NodeKind::Path { points, closed: true, fill, stroke },
                    ));
                }
            }
            "circle" => {
                let cx = parse_len(child.attribute("cx")).unwrap_or(0.0);
                let cy = parse_len(child.attribute("cy")).unwrap_or(0.0);
                let r = parse_len(child.attribute("r")).unwrap_or(24.0).max(0.2);
                *counter += 1;
                if cur_mat.is_axis_aligned_positive() {
                    let p0 = cur_mat.apply_pt([cx - r, cy - r]);
                    let p1 = cur_mat.apply_pt([cx + r, cy + r]);
                    created_nodes.push(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("圆形 {}", *counter)),
                        NodeKind::Ellipse {
                            x: p0[0],
                            y: p0[1],
                            width: (p1[0] - p0[0]).max(0.5),
                            height: (p1[1] - p0[1]).max(0.5),
                            fill,
                            stroke,
                        },
                    ));
                } else {
                    let mut points = ellipse_to_bezier(cx, cy, r, r);
                    cur_mat.apply_bezier(&mut points);
                    created_nodes.push(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("圆形 {}", *counter)),
                        NodeKind::Path { points, closed: true, fill, stroke },
                    ));
                }
            }
            "ellipse" => {
                let cx = parse_len(child.attribute("cx")).unwrap_or(0.0);
                let cy = parse_len(child.attribute("cy")).unwrap_or(0.0);
                let rx = parse_len(child.attribute("rx")).unwrap_or(32.0).max(0.2);
                let ry = parse_len(child.attribute("ry")).unwrap_or(24.0).max(0.2);
                *counter += 1;
                if cur_mat.is_axis_aligned_positive() {
                    let p0 = cur_mat.apply_pt([cx - rx, cy - ry]);
                    let p1 = cur_mat.apply_pt([cx + rx, cy + ry]);
                    created_nodes.push(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("椭圆 {}", *counter)),
                        NodeKind::Ellipse {
                            x: p0[0],
                            y: p0[1],
                            width: (p1[0] - p0[0]).max(0.5),
                            height: (p1[1] - p0[1]).max(0.5),
                            fill,
                            stroke,
                        },
                    ));
                } else {
                    let mut points = ellipse_to_bezier(cx, cy, rx, ry);
                    cur_mat.apply_bezier(&mut points);
                    created_nodes.push(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("椭圆 {}", *counter)),
                        NodeKind::Path { points, closed: true, fill, stroke },
                    ));
                }
            }
            "line" => {
                let p1 = cur_mat.apply_pt([
                    parse_len(child.attribute("x1")).unwrap_or(0.0),
                    parse_len(child.attribute("y1")).unwrap_or(0.0),
                ]);
                let p2 = cur_mat.apply_pt([
                    parse_len(child.attribute("x2")).unwrap_or(100.0),
                    parse_len(child.attribute("y2")).unwrap_or(0.0),
                ]);
                *counter += 1;
                created_nodes.push(DesignNode::new(
                    custom_name
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("直线 {}", *counter)),
                    NodeKind::Line {
                        x1: p1[0],
                        y1: p1[1],
                        x2: p2[0],
                        y2: p2[1],
                        stroke: stroke.unwrap_or_else(|| StrokeStyle::new(Rgba8::BLACK, 2.0)),
                    },
                ));
            }
            "polyline" | "polygon" => {
                let raw = child.attribute("points").unwrap_or("");
                let nums: Vec<f32> = raw
                    .split(|c: char| c == ',' || c.is_ascii_whitespace())
                    .filter(|t| !t.is_empty())
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                let mut points: Vec<BezierPoint> = nums
                    .chunks_exact(2)
                    .map(|p| BezierPoint::corner(p[0], p[1]))
                    .collect();
                if points.len() >= 2 {
                    cur_mat.apply_bezier(&mut points);
                    *counter += 1;
                    created_nodes.push(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("路径 {}", *counter)),
                        NodeKind::Path {
                            points,
                            closed: tag == "polygon",
                            fill: if tag == "polygon" { fill } else { Paint::None },
                            stroke,
                        },
                    ));
                }
            }
            "path" => {
                let d = child.attribute("d").unwrap_or("");
                let subpaths = parse_svg_subpaths(d);
                for (sub_idx, (mut points, closed)) in subpaths.into_iter().enumerate() {
                    if points.is_empty() {
                        continue;
                    }
                    cur_mat.apply_bezier(&mut points);
                    *counter += 1;
                    let name = match custom_name {
                        Some(n) if sub_idx == 0 => n.to_owned(),
                        Some(n) => format!("{n} #{}", sub_idx + 1),
                        None => format!("路径 {}", *counter),
                    };
                    created_nodes.push(DesignNode::new(
                        name,
                        NodeKind::Path {
                            points,
                            closed,
                            fill: fill.clone(),
                            stroke: stroke.clone(),
                        },
                    ));
                }
            }
            "text" => {
                let content: String = child
                    .descendants()
                    .filter(|n| n.is_text())
                    .filter_map(|n| n.text())
                    .collect::<Vec<_>>()
                    .join("")
                    .trim()
                    .to_owned();
                if !content.is_empty() {
                    let s_scale = cur_mat.stroke_scale();
                    let font_size = parse_len(child.attribute("font-size")).unwrap_or(18.0) * s_scale;
                    let raw_x = parse_len(child.attribute("x")).unwrap_or(0.0);
                    let raw_y = parse_len(child.attribute("y")).unwrap_or(font_size / s_scale);
                    let pos = cur_mat.apply_pt([raw_x, raw_y]);
                    let y = pos[1] - font_size;
                    let bold = child
                        .attribute("font-weight")
                        .is_some_and(|w| w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600));
                    let align = match child.attribute("text-anchor") {
                        Some("middle") => TextAlign::Center,
                        Some("end") => TextAlign::Right,
                        _ => TextAlign::Left,
                    };
                    let est_w = (content.chars().count() as f32 * font_size * 0.85).max(80.0);
                    let x_adj = match align {
                        TextAlign::Left => pos[0],
                        TextAlign::Center => pos[0] - est_w * 0.5,
                        TextAlign::Right => pos[0] - est_w,
                    };
                    let color = fill.solid_color().unwrap_or(Rgba8::BLACK);
                    *counter += 1;
                    created_nodes.push(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("文本 {}", *counter)),
                        NodeKind::Text {
                            x: x_adj,
                            y,
                            width: est_w,
                            height: font_size * 1.4,
                            content,
                            font_size,
                            bold,
                            color,
                            align,
                        },
                    ));
                }
            }
            "image" => {
                let href = child
                    .attribute("href")
                    .or_else(|| child.attribute(("http://www.w3.org/1999/xlink", "href")))
                    .unwrap_or("");
                if let Some((_, b64)) = href.split_once("base64,")
                    && let Ok(buf) = crate::photo::RgbaImageBuf::from_png_base64(b64)
                {
                    let x = parse_len(child.attribute("x")).unwrap_or(0.0);
                    let y = parse_len(child.attribute("y")).unwrap_or(0.0);
                    let w = parse_len(child.attribute("width")).unwrap_or(buf.width as f32);
                    let h = parse_len(child.attribute("height")).unwrap_or(buf.height as f32);
                    let p0 = cur_mat.apply_pt([x, y]);
                    let p1 = cur_mat.apply_pt([x + w, y + h]);
                    *counter += 1;
                    created_nodes.push(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("照片 {}", *counter)),
                        NodeKind::Image {
                            x: p0[0].min(p1[0]),
                            y: p0[1].min(p1[1]),
                            width: (p1[0] - p0[0]).abs().max(1.0),
                            height: (p1[1] - p0[1]).abs().max(1.0),
                            png_base64: buf.to_png_base64().unwrap_or_else(|_| b64.trim().to_owned()),
                            img_width: buf.width,
                            img_height: buf.height,
                            mask_png_base64: None,
                            adjustments: crate::photo::PhotoAdjustments::default(),
                        },
                    ));
                }
            }
            _ => {}
        }

        for mut node in created_nodes {
            node.opacity = op;
            if let Some(cp) = eff_clip {
                node.clip_path = Some(cp.to_vec());
            }
            layers.push(node);
        }
    }
}

pub fn save_qdesign(doc: &DesignDocument) -> Result<String> {
    serde_json::to_string_pretty(doc).context("serialize .qdesign document")
}

pub fn load_qdesign(raw: &str) -> Result<DesignDocument> {
    serde_json::from_str(raw).context("parse .qdesign document")
}
