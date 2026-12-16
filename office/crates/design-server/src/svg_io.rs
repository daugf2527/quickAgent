//! Bidirectional native `.svg` import/export and `.qdesign` JSON project serialization.

use crate::bezier::{format_svg_path_d, parse_svg_path_d};
use crate::model::{
    Artboard, BezierPoint, BlendMode, DesignDocument, DesignNode, NodeKind, Paint, Rgba8,
    StrokeStyle, TextAlign, default_swatches,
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
        for cid in &clip_wrappers {
            let _ = writeln!(body, r#"  <g clip-path="url(#{cid})">"#);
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

fn parse_stroke(node: roxmltree::Node<'_, '_>) -> Option<StrokeStyle> {
    let stroke_raw = node.attribute("stroke")?;
    let stroke_op = node
        .attribute("stroke-opacity")
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(1.0);
    let color = parse_color_attr(stroke_raw, stroke_op)?;
    let width = parse_len(node.attribute("stroke-width")).unwrap_or(1.5).max(0.5);
    let dashed = node
        .attribute("stroke-dasharray")
        .is_some_and(|v| !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("none"));
    Some(StrokeStyle { color, width, dashed })
}

fn parse_translate(raw: Option<&str>) -> (f32, f32) {
    let Some(s) = raw else { return (0.0, 0.0) };
    let Some(rest) = s.split("translate(").nth(1) else {
        return (0.0, 0.0);
    };
    let Some(inner) = rest.split(')').next() else {
        return (0.0, 0.0);
    };
    let nums: Vec<f32> = inner
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|t| !t.is_empty())
        .filter_map(|t| t.parse::<f32>().ok())
        .collect();
    match nums.as_slice() {
        [x, y, ..] => (*x, *y),
        [x] => (*x, 0.0),
        _ => (0.0, 0.0),
    }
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
    if let Some(vb) = root.attribute("viewBox") {
        let nums: Vec<f32> = vb
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();
        if nums.len() >= 4 && nums[2] > 0.0 && nums[3] > 0.0 {
            width = nums[2];
            height = nums[3];
        }
    }
    if let Some(w) = parse_len(root.attribute("width")).filter(|&v| v > 0.0) {
        width = w;
    }
    if let Some(h) = parse_len(root.attribute("height")).filter(|&v| v > 0.0) {
        height = h;
    }

    // Collect `<linearGradient>` definitions.
    let mut grads: HashMap<String, Paint> = HashMap::new();
    for node in xml.descendants() {
        if node.tag_name().name() == "linearGradient"
            && let Some(id) = node.attribute("id")
        {
            let x1 = parse_pct_or_num(node.attribute("x1"), 0.0);
            let y1 = parse_pct_or_num(node.attribute("y1"), 0.0);
            let x2 = parse_pct_or_num(node.attribute("x2"), 1.0);
            let y2 = parse_pct_or_num(node.attribute("y2"), 0.0);
            let stops: Vec<Rgba8> = node
                .children()
                .filter(|c| c.tag_name().name() == "stop")
                .filter_map(|c| {
                    let op = c
                        .attribute("stop-opacity")
                        .and_then(|v| v.parse::<f32>().ok())
                        .unwrap_or(1.0);
                    c.attribute("stop-color")
                        .and_then(|col| parse_color_attr(col, op))
                })
                .collect();
            if stops.len() >= 2 {
                grads.insert(
                    id.to_owned(),
                    Paint::LinearGradient {
                        start: [x1, y1],
                        end: [x2, y2],
                        from: stops[0],
                        to: *stops.last().unwrap(),
                    },
                );
            }
        }
    }

    let mut background = Rgba8::WHITE;
    let mut layers = Vec::new();
    let mut counter = 0usize;
    collect_svg_children(
        root,
        (0.0, 0.0),
        1.0,
        &grads,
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
    })
}

fn collect_svg_children(
    parent: roxmltree::Node<'_, '_>,
    offset: (f32, f32),
    parent_opacity: f32,
    grads: &HashMap<String, Paint>,
    background: &mut Rgba8,
    layers: &mut Vec<DesignNode>,
    counter: &mut usize,
) {
    for child in parent.children().filter(|c| c.is_element()) {
        let tag = child.tag_name().name();
        if matches!(tag, "defs" | "title" | "desc" | "metadata" | "style") {
            continue;
        }
        let (tx, ty) = parse_translate(child.attribute("transform"));
        let cur_offset = (offset.0 + tx, offset.1 + ty);
        let op = parent_opacity
            * child
                .attribute("opacity")
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
        if tag == "g" {
            collect_svg_children(child, cur_offset, op, grads, background, layers, counter);
            continue;
        }
        let fill_op = child
            .attribute("fill-opacity")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(1.0);
        let fill = parse_paint(child.attribute("fill"), fill_op, grads, Some(Rgba8::BLACK));
        let stroke = parse_stroke(child);
        let custom_name = child.attribute("data-qa-name").or_else(|| child.attribute("id"));

        if tag == "rect" && child.attribute("data-qa-bg") == Some("1") {
            if let Paint::Solid { color } = fill {
                *background = color;
            }
            continue;
        }

        let maybe_node = match tag {
            "rect" => {
                let x = parse_len(child.attribute("x")).unwrap_or(0.0) + cur_offset.0;
                let y = parse_len(child.attribute("y")).unwrap_or(0.0) + cur_offset.1;
                let width = parse_len(child.attribute("width")).unwrap_or(100.0).max(1.0);
                let height = parse_len(child.attribute("height")).unwrap_or(100.0).max(1.0);
                let radius = parse_len(child.attribute("rx"))
                    .or_else(|| parse_len(child.attribute("ry")))
                    .unwrap_or(0.0);
                *counter += 1;
                Some(DesignNode::new(
                    custom_name.map(str::to_owned).unwrap_or_else(|| format!("矩形 {}", *counter)),
                    NodeKind::Rect { x, y, width, height, radius, fill, stroke },
                ))
            }
            "circle" => {
                let cx = parse_len(child.attribute("cx")).unwrap_or(0.0) + cur_offset.0;
                let cy = parse_len(child.attribute("cy")).unwrap_or(0.0) + cur_offset.1;
                let r = parse_len(child.attribute("r")).unwrap_or(24.0).max(1.0);
                *counter += 1;
                Some(DesignNode::new(
                    custom_name.map(str::to_owned).unwrap_or_else(|| format!("圆形 {}", *counter)),
                    NodeKind::Ellipse {
                        x: cx - r,
                        y: cy - r,
                        width: r * 2.0,
                        height: r * 2.0,
                        fill,
                        stroke,
                    },
                ))
            }
            "ellipse" => {
                let cx = parse_len(child.attribute("cx")).unwrap_or(0.0) + cur_offset.0;
                let cy = parse_len(child.attribute("cy")).unwrap_or(0.0) + cur_offset.1;
                let rx = parse_len(child.attribute("rx")).unwrap_or(32.0).max(1.0);
                let ry = parse_len(child.attribute("ry")).unwrap_or(24.0).max(1.0);
                *counter += 1;
                Some(DesignNode::new(
                    custom_name.map(str::to_owned).unwrap_or_else(|| format!("椭圆 {}", *counter)),
                    NodeKind::Ellipse {
                        x: cx - rx,
                        y: cy - ry,
                        width: rx * 2.0,
                        height: ry * 2.0,
                        fill,
                        stroke,
                    },
                ))
            }
            "line" => {
                let x1 = parse_len(child.attribute("x1")).unwrap_or(0.0) + cur_offset.0;
                let y1 = parse_len(child.attribute("y1")).unwrap_or(0.0) + cur_offset.1;
                let x2 = parse_len(child.attribute("x2")).unwrap_or(100.0) + cur_offset.0;
                let y2 = parse_len(child.attribute("y2")).unwrap_or(0.0) + cur_offset.1;
                *counter += 1;
                Some(DesignNode::new(
                    custom_name.map(str::to_owned).unwrap_or_else(|| format!("直线 {}", *counter)),
                    NodeKind::Line {
                        x1,
                        y1,
                        x2,
                        y2,
                        stroke: stroke.unwrap_or_else(|| StrokeStyle::new(Rgba8::BLACK, 2.0)),
                    },
                ))
            }
            "polyline" | "polygon" => {
                let raw = child.attribute("points").unwrap_or("");
                let nums: Vec<f32> = raw
                    .split(|c: char| c == ',' || c.is_ascii_whitespace())
                    .filter(|t| !t.is_empty())
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                let points: Vec<BezierPoint> = nums
                    .chunks_exact(2)
                    .map(|p| BezierPoint::corner(p[0] + cur_offset.0, p[1] + cur_offset.1))
                    .collect();
                if points.len() >= 2 {
                    *counter += 1;
                    Some(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("路径 {}", *counter)),
                        NodeKind::Path {
                            points,
                            closed: tag == "polygon",
                            fill: if tag == "polygon" { fill } else { Paint::None },
                            stroke,
                        },
                    ))
                } else {
                    None
                }
            }
            "path" => {
                let d = child.attribute("d").unwrap_or("");
                let (mut points, closed) = parse_svg_path_d(d);
                if !points.is_empty() {
                    if cur_offset.0 != 0.0 || cur_offset.1 != 0.0 {
                        for pt in &mut points {
                            pt.anchor[0] += cur_offset.0;
                            pt.anchor[1] += cur_offset.1;
                            if let Some(h) = &mut pt.handle_in {
                                h[0] += cur_offset.0;
                                h[1] += cur_offset.1;
                            }
                            if let Some(h) = &mut pt.handle_out {
                                h[0] += cur_offset.0;
                                h[1] += cur_offset.1;
                            }
                        }
                    }
                    *counter += 1;
                    Some(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("路径 {}", *counter)),
                        NodeKind::Path { points, closed, fill, stroke },
                    ))
                } else {
                    None
                }
            }
            "text" => {
                // `roxmltree::Node::descendants()` yields both the `<text>` / `<tspan>`
                // element nodes AND their child text nodes. Calling `.text()` on element
                // nodes returns their first child text too, which previously duplicated
                // every string on each `import_svg` round-trip. Only collect actual text nodes.
                let content: String = child
                    .descendants()
                    .filter(|n| n.is_text())
                    .filter_map(|n| n.text())
                    .collect::<Vec<_>>()
                    .join("")
                    .trim()
                    .to_owned();
                if !content.is_empty() {
                    let font_size = parse_len(child.attribute("font-size")).unwrap_or(18.0);
                    let x = parse_len(child.attribute("x")).unwrap_or(0.0) + cur_offset.0;
                    let y = (parse_len(child.attribute("y")).unwrap_or(font_size) - font_size)
                        + cur_offset.1;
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
                        TextAlign::Left => x,
                        TextAlign::Center => x - est_w * 0.5,
                        TextAlign::Right => x - est_w,
                    };
                    let color = fill.solid_color().unwrap_or(Rgba8::BLACK);
                    *counter += 1;
                    Some(DesignNode::new(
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
                    ))
                } else {
                    None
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
                    let x = parse_len(child.attribute("x")).unwrap_or(0.0) + cur_offset.0;
                    let y = parse_len(child.attribute("y")).unwrap_or(0.0) + cur_offset.1;
                    let width = parse_len(child.attribute("width")).unwrap_or(buf.width as f32);
                    let height = parse_len(child.attribute("height")).unwrap_or(buf.height as f32);
                    *counter += 1;
                    Some(DesignNode::new(
                        custom_name
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("照片 {}", *counter)),
                        NodeKind::Image {
                            x,
                            y,
                            width,
                            height,
                            png_base64: buf.to_png_base64().unwrap_or_else(|_| b64.trim().to_owned()),
                            img_width: buf.width,
                            img_height: buf.height,
                            mask_png_base64: None,
                            adjustments: crate::photo::PhotoAdjustments::default(),
                        },
                    ))
                } else {
                    None
                }
            }
            _ => None,
        };

        if let Some(mut node) = maybe_node {
            node.opacity = op;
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
