//! Lanhu / Google-Stitch-inspired UI Prototyping & Dev Handoff data model and utilities:
//! - Multi-screen artboard flows (`UiScreen`)
//! - Clickable interaction links (`PrototypeLink`)
//! - Numbered PRD spec annotations (`PrdAnnotation`)
//! - Lanhu redline spacing math (`compute_redlines`)
//! - One-click CSS / Tailwind / Rust `iced` handoff code generation
//! - Per-layer PNG/SVG slice export and standalone offline interactive HTML prototype export

use crate::model::{
    Artboard, DesignDocument, DesignNode, NodeKind, Paint, Rgba8, StrokeStyle, TextAlign,
    default_swatches,
};
use crate::render::render_document_pixmap;
use crate::svg_io::export_svg;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

fn default_link_transition() -> String {
    "push".to_string()
}

/// An individual UI page/screen positioned on the infinite prototype canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiScreen {
    pub id: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub background: Rgba8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl UiScreen {
    pub fn bounds(&self) -> [f32; 4] {
        [self.x, self.y, self.width, self.height]
    }

    pub fn contains_point(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }

    pub fn center(&self) -> [f32; 2] {
        [self.x + self.width * 0.5, self.y + self.height * 0.5]
    }
}

/// A clickable prototype navigation link from a layer to a target screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrototypeLink {
    pub id: String,
    pub source_layer_id: String,
    pub target_screen_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default = "default_link_transition")]
    pub transition: String,
}

/// A numbered Lanhu-style PRD requirement callout pin placed on the canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrdAnnotation {
    pub id: String,
    pub number: u32,
    pub x: f32,
    pub y: f32,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_layer_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_id: Option<String>,
}

/// A single Lanhu-style redline distance guide in document coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct RedlineSegment {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub distance_px: f32,
    pub horizontal: bool,
    /// Optional subtle dashed alignment extension line connecting to the reference edge.
    pub guide_extension: Option<([f32; 2], [f32; 2])>,
}

impl RedlineSegment {
    pub fn label(&self) -> String {
        let rounded = self.distance_px.round();
        if (self.distance_px - rounded).abs() < 0.05 {
            format!("{}px", rounded as i32)
        } else {
            format!("{:.1}px", self.distance_px)
        }
    }
}

/// Compute Lanhu/Figma-style redline distance guides between `selected` (`[x, y, w, h]`)
/// and either a hovered sibling `target` or the enclosing screen/artboard `container`.
pub fn compute_redlines(
    selected: [f32; 4],
    target: Option<[f32; 4]>,
    container: [f32; 4],
) -> Vec<RedlineSegment> {
    let [sx, sy, sw, sh] = selected;
    let sx2 = sx + sw;
    let sy2 = sy + sh;
    let scx = sx + sw * 0.5;
    let scy = sy + sh * 0.5;

    let Some([tx, ty, tw, th]) = target else {
        return container_redlines(selected, container);
    };

    let tx2 = tx + tw;
    let ty2 = ty + th;

    // Check containment (either target wraps selected, or selected wraps target).
    let target_contains_sel =
        sx >= tx - 0.5 && sy >= ty - 0.5 && sx2 <= tx2 + 0.5 && sy2 <= ty2 + 0.5;
    let sel_contains_target =
        tx >= sx - 0.5 && ty >= sy - 0.5 && tx2 <= sx2 + 0.5 && ty2 <= sy2 + 0.5;

    if target_contains_sel {
        return container_redlines(selected, [tx, ty, tw, th]);
    }
    if sel_contains_target {
        return container_redlines([tx, ty, tw, th], selected);
    }

    let mut out = Vec::new();

    // Horizontal gap (separated left/right) or horizontal edge offset.
    let y_overlap_start = sy.max(ty);
    let y_overlap_end = sy2.min(ty2);
    let guide_y = if y_overlap_end > y_overlap_start {
        (y_overlap_start + y_overlap_end) * 0.5
    } else {
        scy
    };

    if sx >= tx2 {
        let dist = sx - tx2;
        if dist >= 0.5 {
            let ext = if y_overlap_end <= y_overlap_start {
                let target_edge_y = if scy < ty { ty } else { ty2 };
                Some(([tx2, target_edge_y], [tx2, guide_y]))
            } else {
                None
            };
            out.push(RedlineSegment {
                start: [tx2, guide_y],
                end: [sx, guide_y],
                distance_px: dist,
                horizontal: true,
                guide_extension: ext,
            });
        }
    } else if tx >= sx2 {
        let dist = tx - sx2;
        if dist >= 0.5 {
            let ext = if y_overlap_end <= y_overlap_start {
                let target_edge_y = if scy < ty { ty } else { ty2 };
                Some(([tx, target_edge_y], [tx, guide_y]))
            } else {
                None
            };
            out.push(RedlineSegment {
                start: [sx2, guide_y],
                end: [tx, guide_y],
                distance_px: dist,
                horizontal: true,
                guide_extension: ext,
            });
        }
    } else {
        // Horizontally overlapping: report left-edge alignment delta if non-zero.
        let left_delta = (sx - tx).abs();
        if left_delta >= 0.5 {
            let y_ref = sy.min(ty) - 8.0;
            out.push(RedlineSegment {
                start: [sx.min(tx), y_ref],
                end: [sx.max(tx), y_ref],
                distance_px: left_delta,
                horizontal: true,
                guide_extension: None,
            });
        }
    }

    // Vertical gap (separated top/bottom) or vertical edge offset.
    let x_overlap_start = sx.max(tx);
    let x_overlap_end = sx2.min(tx2);
    let guide_x = if x_overlap_end > x_overlap_start {
        (x_overlap_start + x_overlap_end) * 0.5
    } else {
        scx
    };

    if sy >= ty2 {
        let dist = sy - ty2;
        if dist >= 0.5 {
            let ext = if x_overlap_end <= x_overlap_start {
                let target_edge_x = if scx < tx { tx } else { tx2 };
                Some(([target_edge_x, ty2], [guide_x, ty2]))
            } else {
                None
            };
            out.push(RedlineSegment {
                start: [guide_x, ty2],
                end: [guide_x, sy],
                distance_px: dist,
                horizontal: false,
                guide_extension: ext,
            });
        }
    } else if ty >= sy2 {
        let dist = ty - sy2;
        if dist >= 0.5 {
            let ext = if x_overlap_end <= x_overlap_start {
                let target_edge_x = if scx < tx { tx } else { tx2 };
                Some(([target_edge_x, ty], [guide_x, ty]))
            } else {
                None
            };
            out.push(RedlineSegment {
                start: [guide_x, sy2],
                end: [guide_x, ty],
                distance_px: dist,
                horizontal: false,
                guide_extension: ext,
            });
        }
    } else {
        let top_delta = (sy - ty).abs();
        if top_delta >= 0.5 {
            let x_ref = sx.min(tx) - 8.0;
            out.push(RedlineSegment {
                start: [x_ref, sy.min(ty)],
                end: [x_ref, sy.max(ty)],
                distance_px: top_delta,
                horizontal: false,
                guide_extension: None,
            });
        }
    }

    out
}

fn container_redlines(inner: [f32; 4], outer: [f32; 4]) -> Vec<RedlineSegment> {
    let [ix, iy, iw, ih] = inner;
    let [ox, oy, ow, oh] = outer;
    let ix2 = ix + iw;
    let iy2 = iy + ih;
    let ox2 = ox + ow;
    let oy2 = oy + oh;
    let icx = ix + iw * 0.5;
    let icy = iy + ih * 0.5;

    let mut out = Vec::with_capacity(4);
    let left = ix - ox;
    if left.abs() >= 0.5 {
        out.push(RedlineSegment {
            start: [ox.min(ix), icy],
            end: [ox.max(ix), icy],
            distance_px: left.abs(),
            horizontal: true,
            guide_extension: None,
        });
    }
    let right = ox2 - ix2;
    if right.abs() >= 0.5 {
        out.push(RedlineSegment {
            start: [ix2.min(ox2), icy],
            end: [ix2.max(ox2), icy],
            distance_px: right.abs(),
            horizontal: true,
            guide_extension: None,
        });
    }
    let top = iy - oy;
    if top.abs() >= 0.5 {
        out.push(RedlineSegment {
            start: [icx, oy.min(iy)],
            end: [icx, oy.max(iy)],
            distance_px: top.abs(),
            horizontal: false,
            guide_extension: None,
        });
    }
    let bottom = oy2 - iy2;
    if bottom.abs() >= 0.5 {
        out.push(RedlineSegment {
            start: [icx, iy2.min(oy2)],
            end: [icx, iy2.max(oy2)],
            distance_px: bottom.abs(),
            horizontal: false,
            guide_extension: None,
        });
    }
    out
}

fn gradient_angle_deg(start: [f32; 2], end: [f32; 2]) -> i32 {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let rad = dx.atan2(-dy);
    (rad.to_degrees().round() as i32).rem_euclid(360)
}

fn css_paint(paint: &Paint) -> Option<String> {
    match paint {
        Paint::None => None,
        Paint::Solid { color } => Some(color.to_hex()),
        Paint::LinearGradient { start, end, from, to } => Some(format!(
            "linear-gradient(\n  {}deg,\n  {},\n  {}\n)",
            gradient_angle_deg(*start, *end),
            from.to_hex(),
            to.to_hex()
        )),
        Paint::MultiLinearGradient { start, end, stops } => {
            let parts: Vec<String> = stops
                .iter()
                .map(|s| {
                    format!(
                        "  {} {}%",
                        s.color.to_hex(),
                        (s.offset * 100.0).round() as i32
                    )
                })
                .collect();
            Some(format!(
                "linear-gradient(\n  {}deg,\n{}\n)",
                gradient_angle_deg(*start, *end),
                parts.join(",\n")
            ))
        }
        Paint::RadialGradient { stops, .. } => {
            let parts: Vec<String> = stops
                .iter()
                .map(|s| {
                    format!(
                        "  {} {}%",
                        s.color.to_hex(),
                        (s.offset * 100.0).round() as i32
                    )
                })
                .collect();
            Some(format!("radial-gradient(\n  circle,\n{}\n)", parts.join(",\n")))
        }
    }
}

/// Generate Lanhu-style copy-ready CSS properties for a layer relative to its screen origin.
pub fn generate_css_snippet(node: &DesignNode, screen_origin: [f32; 2]) -> String {
    generate_css_snippet_with_unit(node, screen_origin, crate::handoff::HandoffUnit::Px, 390.0)
}

/// Generate Lanhu-style CSS properties formatted in the chosen unit (`px` / `rem` / `rpx` / `dp`).
pub fn generate_css_snippet_with_unit(
    node: &DesignNode,
    screen_origin: [f32; 2],
    unit: crate::handoff::HandoffUnit,
    screen_width: f32,
) -> String {
    let [x, y, w, h] = node.bounds();
    let rx = x - screen_origin[0];
    let ry = y - screen_origin[1];
    let u = |v: f32| unit.format_len(v, screen_width);
    let mut lines = vec![
        format!("/* {} */", node.name),
        format!("left: {};", u(rx)),
        format!("top: {};", u(ry)),
        format!("width: {};", u(w)),
        format!("height: {};", u(h)),
    ];

    match &node.kind {
        NodeKind::Rect { radius, fill, stroke, .. } => {
            if *radius > 0.1 {
                lines.push(format!("border-radius: {};", u(*radius)));
            }
            if let Some(bg) = css_paint(fill) {
                lines.push(format!("background: {bg};"));
            }
            if let Some(st) = stroke {
                let kind = if st.dashed { "dashed" } else { "solid" };
                lines.push(format!(
                    "border: {} {kind} {};",
                    u(st.width),
                    st.color.to_hex()
                ));
            }
        }
        NodeKind::Ellipse { fill, stroke, .. } => {
            lines.push("border-radius: 50%;".to_string());
            if let Some(bg) = css_paint(fill) {
                lines.push(format!("background: {bg};"));
            }
            if let Some(st) = stroke {
                let kind = if st.dashed { "dashed" } else { "solid" };
                lines.push(format!(
                    "border: {} {kind} {};",
                    u(st.width),
                    st.color.to_hex()
                ));
            }
        }
        NodeKind::Text { font_size, bold, color, align, .. } => {
            lines.push(format!("font-size: {};", u(*font_size)));
            lines.push(format!("font-weight: {};", if *bold { 600 } else { 400 }));
            let ta = match align {
                TextAlign::Left => "left",
                TextAlign::Center => "center",
                TextAlign::Right => "right",
            };
            lines.push(format!("text-align: {ta};"));
            lines.push(format!("color: {};", color.to_hex()));
        }
        NodeKind::Line { stroke, .. } => {
            lines.push(format!(
                "border-top: {} {} {};",
                u(stroke.width),
                if stroke.dashed { "dashed" } else { "solid" },
                stroke.color.to_hex()
            ));
        }
        NodeKind::Path { fill, stroke, .. } => {
            if let Some(bg) = css_paint(fill) {
                lines.push(format!("fill: {bg};"));
            }
            if let Some(st) = stroke {
                lines.push(format!("stroke: {};", st.color.to_hex()));
                lines.push(format!("stroke-width: {};", u(st.width)));
            }
        }
        NodeKind::Image { .. } | NodeKind::Raster { .. } => {
            lines.push("object-fit: cover;".to_string());
        }
    }

    if let Some(sh) = &node.shadow {
        lines.push(format!(
            "box-shadow:\n  {} {} {}\n  rgba({}, {}, {}, {:.2});",
            u(sh.dx),
            u(sh.dy),
            u(sh.blur),
            sh.color.r,
            sh.color.g,
            sh.color.b,
            sh.color.alpha_f32()
        ));
    }
    if node.opacity < 0.995 {
        lines.push(format!("opacity: {:.2};", node.opacity));
    }
    lines.join("\n")
}

/// Generate Tailwind CSS utility classes for a layer relative to its screen origin.
pub fn generate_tailwind_snippet(node: &DesignNode, screen_origin: [f32; 2]) -> String {
    generate_tailwind_snippet_with_unit(node, screen_origin, crate::handoff::HandoffUnit::Px, 390.0)
}

/// Generate Tailwind CSS utility classes formatted in the chosen unit.
pub fn generate_tailwind_snippet_with_unit(
    node: &DesignNode,
    screen_origin: [f32; 2],
    unit: crate::handoff::HandoffUnit,
    screen_width: f32,
) -> String {
    let [x, y, w, h] = node.bounds();
    let rx = x - screen_origin[0];
    let ry = y - screen_origin[1];
    let u = |v: f32| unit.format_len(v, screen_width);
    let mut groups: Vec<String> = vec![
        format!("w-[{}] h-[{}]", u(w), u(h)),
        format!("left-[{}] top-[{}]", u(rx), u(ry)),
    ];

    match &node.kind {
        NodeKind::Rect { radius, fill, stroke, .. } => {
            if *radius > 0.1 {
                groups.push(format!("rounded-[{}]", u(*radius)));
            }
            match fill {
                Paint::Solid { color } => groups.push(format!("bg-[{}]", color.to_hex())),
                Paint::LinearGradient { from, to, .. } => {
                    groups.push("bg-gradient-to-br".to_string());
                    groups.push(format!("from-[{}] to-[{}]", from.to_hex(), to.to_hex()));
                }
                Paint::MultiLinearGradient { stops, .. } | Paint::RadialGradient { stops, .. } => {
                    if let (Some(first), Some(last)) = (stops.first(), stops.last()) {
                        groups.push("bg-gradient-to-br".to_string());
                        groups.push(format!(
                            "from-[{}] to-[{}]",
                            first.color.to_hex(),
                            last.color.to_hex()
                        ));
                    }
                }
                Paint::None => {}
            }
            if let Some(st) = stroke {
                let mut parts = vec![format!("border-[{}px]", st.width.round().max(1.0) as i32)];
                if st.dashed {
                    parts.push("border-dashed".to_string());
                }
                parts.push(format!("border-[{}]", st.color.to_hex()));
                groups.push(parts.join(" "));
            }
        }
        NodeKind::Ellipse { fill, stroke, .. } => {
            let mut parts = vec!["rounded-full".to_string()];
            if let Paint::Solid { color } = fill {
                parts.push(format!("bg-[{}]", color.to_hex()));
            }
            groups.push(parts.join(" "));
            if let Some(st) = stroke {
                groups.push(format!(
                    "border-[{}px] border-[{}]",
                    st.width.round().max(1.0) as i32,
                    st.color.to_hex()
                ));
            }
        }
        NodeKind::Text { font_size, bold, color, align, .. } => {
            let mut parts = vec![format!("text-[{}]", u(*font_size))];
            if *bold {
                parts.push("font-semibold".to_string());
            }
            parts.push(format!("text-[{}]", color.to_hex()));
            match align {
                TextAlign::Center => parts.push("text-center".to_string()),
                TextAlign::Right => parts.push("text-right".to_string()),
                TextAlign::Left => {}
            }
            groups.push(parts.join(" "));
        }
        NodeKind::Line { stroke, .. } => {
            groups.push(format!(
                "border-t-[{}px] border-[{}]",
                stroke.width.round().max(1.0) as i32,
                stroke.color.to_hex()
            ));
        }
        NodeKind::Path { .. } | NodeKind::Image { .. } | NodeKind::Raster { .. } => {}
    }

    if let Some(sh) = &node.shadow {
        groups.push(format!(
            "shadow-[{}_{}_{}_rgba({},{},{},{:.2})]",
            u(sh.dx),
            u(sh.dy),
            u(sh.blur),
            sh.color.r,
            sh.color.g,
            sh.color.b,
            sh.color.alpha_f32()
        ));
    }
    if node.opacity < 0.995 {
        groups.push(format!("opacity-[{:.2}]", node.opacity));
    }
    let body = groups
        .into_iter()
        .map(|g| format!("  {g}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!("className=\"\n{body}\n\"")
}

/// Generate a Rust `iced` widget snippet for QuickAgent / native Rust desktop handoff.
pub fn generate_iced_snippet(node: &DesignNode, _screen_origin: [f32; 2]) -> String {
    let [_, _, w, h] = node.bounds();
    match &node.kind {
        NodeKind::Text { content, font_size, bold, color, .. } => {
            let escaped = content.replace('"', "\\\"");
            let font_line = if *bold { "\n    .font(bold_font())" } else { "" };
            format!(
                "text(\"{escaped}\")\n    .size({font_size:.1}){font_line}\n    .color(Color::from_rgb8(0x{:02X}, 0x{:02X}, 0x{:02X}))",
                color.r, color.g, color.b
            )
        }
        NodeKind::Rect { radius, fill, stroke, .. } => {
            let bg = match fill {
                Paint::Solid { color } | Paint::LinearGradient { from: color, .. } => {
                    format!("Color::from_rgb8(0x{:02X}, 0x{:02X}, 0x{:02X})", color.r, color.g, color.b)
                }
                Paint::MultiLinearGradient { stops, .. } | Paint::RadialGradient { stops, .. } => {
                    let color = stops.first().map(|s| s.color).unwrap_or(Rgba8::BLACK);
                    format!("Color::from_rgb8(0x{:02X}, 0x{:02X}, 0x{:02X})", color.r, color.g, color.b)
                }
                Paint::None => "Color::TRANSPARENT".to_string(),
            };
            let border = if let Some(st) = stroke {
                format!(
                    "\n        .border(Border {{\n            color: Color::from_rgb8(0x{:02X}, 0x{:02X}, 0x{:02X}),\n            width: {:.1},\n            radius: {:.1}.into(),\n        }})",
                    st.color.r, st.color.g, st.color.b, st.width, radius
                )
            } else {
                String::new()
            };
            format!(
                "container(content)\n    .width(Length::Fixed({w:.1}))\n    .height(Length::Fixed({h:.1}))\n    .style(move |_| {{\n        flat_surface(\n            {bg},\n            {radius:.1}.into(),\n        ){border}\n    }})"
            )
        }
        _ => format!(
            "// {} ({w:.0}×{h:.0})\ncontainer(content)\n    .width(Length::Fixed({w:.1}))\n    .height(Length::Fixed({h:.1}))",
            node.name
        ),
    }
}

/// Export a single layer cleanly cropped to its own bounding box as transparent PNG bytes
/// (Lanhu 1x / 2x / 3x asset slice export).
pub fn export_layer_slice_png(doc: &DesignDocument, layer_id: &str, scale: f32) -> Result<Vec<u8>> {
    let mut node = doc
        .layers
        .iter()
        .find(|n| n.id == layer_id)
        .cloned()
        .ok_or_else(|| anyhow!("layer `{layer_id}` not found"))?;
    node.visible = true;
    let [bx, by, bw, bh] = node.bounds();
    let pad = 4.0f32;
    let sw = (bw + pad * 2.0).max(4.0);
    let sh = (bh + pad * 2.0).max(4.0);
    node.translate(-bx + pad, -by + pad);
    let slice_doc = DesignDocument {
        version: doc.version,
        artboard: Artboard {
            name: node.name.clone(),
            width: sw,
            height: sh,
            background: Rgba8::TRANSPARENT,
        },
        layers: vec![node],
        swatches: Vec::new(),
        steps: Vec::new(),
        screens: Vec::new(),
        links: Vec::new(),
        annotations: Vec::new(),
        paper_grain: 0.0,
        post_grade: crate::model::LayerFilters::default(),
        source_script: None,
    };
    let pixmap = render_document_pixmap(&slice_doc, scale.clamp(1.0, 4.0))?;
    pixmap.encode_png().context("encode slice PNG")
}

/// Export a single layer cropped to its own bounding box as a standalone SVG string.
pub fn export_layer_slice_svg(doc: &DesignDocument, layer_id: &str) -> Result<String> {
    let mut node = doc
        .layers
        .iter()
        .find(|n| n.id == layer_id)
        .cloned()
        .ok_or_else(|| anyhow!("layer `{layer_id}` not found"))?;
    node.visible = true;
    let [bx, by, bw, bh] = node.bounds();
    let pad = 2.0f32;
    let sw = (bw + pad * 2.0).max(4.0);
    let sh = (bh + pad * 2.0).max(4.0);
    node.translate(-bx + pad, -by + pad);
    let slice_doc = DesignDocument {
        version: doc.version,
        artboard: Artboard {
            name: node.name.clone(),
            width: sw,
            height: sh,
            background: Rgba8::TRANSPARENT,
        },
        layers: vec![node],
        swatches: Vec::new(),
        steps: Vec::new(),
        screens: Vec::new(),
        links: Vec::new(),
        annotations: Vec::new(),
        paper_grain: 0.0,
        post_grade: crate::model::LayerFilters::default(),
        source_script: None,
    };
    Ok(export_svg(&slice_doc))
}

/// Export a single `UiScreen` (and all layers intersecting it) as a self-contained SVG string.
pub fn export_screen_svg(doc: &DesignDocument, screen: &UiScreen) -> String {
    let mut screen_layers = Vec::new();
    for node in &doc.layers {
        if !node.visible {
            continue;
        }
        let [bx, by, bw, bh] = node.bounds();
        let intersects = bx + bw >= screen.x
            && bx <= screen.x + screen.width
            && by + bh >= screen.y
            && by <= screen.y + screen.height;
        if intersects {
            let mut moved = node.clone();
            moved.translate(-screen.x, -screen.y);
            screen_layers.push(moved);
        }
    }
    let tmp = DesignDocument {
        version: doc.version,
        artboard: Artboard {
            name: screen.name.clone(),
            width: screen.width,
            height: screen.height,
            background: screen.background,
        },
        layers: screen_layers,
        swatches: Vec::new(),
        steps: Vec::new(),
        screens: Vec::new(),
        links: Vec::new(),
        annotations: Vec::new(),
        paper_grain: 0.0,
        post_grade: crate::model::LayerFilters::default(),
        source_script: None,
    };
    export_svg(&tmp)
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Export the multi-screen prototype as a self-contained, zero-CDN offline interactive HTML file
/// with clickable link hotspots, screen switcher bar, back navigation, and Lanhu PRD sidebar.
pub fn export_interactive_html_prototype(doc: &DesignDocument) -> String {
    let screens = doc.effective_screens();
    let first_id = screens
        .first()
        .map(|s| s.id.clone())
        .unwrap_or_else(|| "screen_1".to_string());

    let mut nav_buttons = String::new();
    let mut screen_sections = String::new();

    for (idx, screen) in screens.iter().enumerate() {
        let active_cls = if idx == 0 { " active" } else { "" };
        nav_buttons.push_str(&format!(
            "<button class=\"tab{active_cls}\" data-screen=\"{}\" onclick=\"goTo('{}')\">{}</button>\n",
            escape_html(&screen.id),
            escape_html(&screen.id),
            escape_html(&screen.name)
        ));

        let svg = export_screen_svg(doc, screen);

        // Hotspots belonging to this screen.
        let mut hotspots = String::new();
        for link in &doc.links {
            if let Some(layer) = doc.layers.iter().find(|l| l.id == link.source_layer_id) {
                let [lx, ly, lw, lh] = layer.bounds();
                let cx = lx + lw * 0.5;
                let cy = ly + lh * 0.5;
                if screen.contains_point(cx, cy) {
                    let rx = lx - screen.x;
                    let ry = ly - screen.y;
                    let tip = if link.label.is_empty() {
                        format!("跳转到 {}", link.target_screen_id)
                    } else {
                        link.label.clone()
                    };
                    hotspots.push_str(&format!(
                        "<button class=\"hotspot\" title=\"{}\" style=\"left:{rx:.1}px;top:{ry:.1}px;width:{lw:.1}px;height:{lh:.1}px\" onclick=\"goTo('{}')\"></button>\n",
                        escape_html(&tip),
                        escape_html(&link.target_screen_id)
                    ));
                }
            }
        }

        // PRD annotation pins belonging to this screen.
        let mut pins = String::new();
        let mut prd_items = String::new();
        for ann in &doc.annotations {
            let belongs = ann.screen_id.as_deref() == Some(screen.id.as_str())
                || (ann.screen_id.is_none() && screen.contains_point(ann.x, ann.y));
            if belongs {
                let rx = ann.x - screen.x;
                let ry = ann.y - screen.y;
                pins.push_str(&format!(
                    "<div class=\"pin\" title=\"{}\" style=\"left:{rx:.1}px;top:{ry:.1}px\">{}</div>\n",
                    escape_html(&ann.title),
                    ann.number
                ));
                prd_items.push_str(&format!(
                    "<div class=\"prd-card\"><div class=\"prd-head\"><span class=\"prd-num\">{}</span><strong>{}</strong></div><p>{}</p></div>\n",
                    ann.number,
                    escape_html(&ann.title),
                    escape_html(&ann.body)
                ));
            }
        }

        if prd_items.is_empty() {
            prd_items.push_str("<p class=\"empty\">当前页面暂无 PRD 批注。</p>");
        }

        screen_sections.push_str(&format!(
            "<section class=\"screen-view{active_cls}\" id=\"screen-{}\">\
             <div class=\"stage-wrap\">\
               <div class=\"device\" style=\"width:{:.0}px;height:{:.0}px\">\
                 {svg}\
                 {hotspots}\
                 {pins}\
               </div>\
             </div>\
             <aside class=\"prd-panel\">\
               <h3>{} · PRD 标注</h3>\
               <p class=\"desc\">{}</p>\
               {prd_items}\
             </aside>\
             </section>\n",
            escape_html(&screen.id),
            screen.width,
            screen.height,
            escape_html(&screen.name),
            escape_html(&screen.description),
        ));
    }

    format!(
        r#"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>{title} · QuickAgent 交互原型</title>
<style>
  * {{ box-sizing: border-box; }}
  body {{ margin: 0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", sans-serif; background: #0F172A; color: #E2E8F0; display: flex; flex-direction: column; min-height: 100vh; }}
  header {{ display: flex; align-items: center; gap: 10px; padding: 10px 18px; background: #1E293B; border-bottom: 1px solid #334155; }}
  header h1 {{ font-size: 14px; margin: 0 12px 0 0; font-weight: 600; color: #F8FAFC; }}
  .tab, .ctrl {{ border: 1px solid #334155; background: #0F172A; color: #CBD5E1; padding: 5px 11px; border-radius: 7px; cursor: pointer; font-size: 12px; }}
  .tab.active {{ background: #10B981; border-color: #10B981; color: #052E16; font-weight: 600; }}
  .spacer {{ flex: 1; }}
  .screen-view {{ display: none; flex: 1; }}
  .screen-view.active {{ display: flex; }}
  .stage-wrap {{ flex: 1; display: flex; align-items: center; justify-content: center; padding: 28px; overflow: auto; }}
  .device {{ position: relative; border-radius: 24px; overflow: hidden; box-shadow: 0 24px 60px rgba(0,0,0,0.48); border: 6px solid #1E293B; background: #FFF; }}
  .device svg {{ display: block; width: 100%; height: 100%; }}
  .hotspot {{ position: absolute; border: 2px solid transparent; background: transparent; border-radius: 10px; cursor: pointer; transition: all 0.15s ease; }}
  body.show-hotspots .hotspot {{ border-color: #38BDF8; background: rgba(56,189,248,0.16); }}
  .hotspot:hover {{ border-color: #10B981; background: rgba(16,185,129,0.2); }}
  .pin {{ position: absolute; transform: translate(-50%,-50%); width: 22px; height: 22px; border-radius: 50%; background: #EF4444; color: #FFF; font-size: 11px; font-weight: 700; display: flex; align-items: center; justify-content: center; box-shadow: 0 3px 8px rgba(0,0,0,0.35); pointer-events: none; }}
  body.hide-pins .pin {{ display: none; }}
  .prd-panel {{ width: 300px; background: #1E293B; border-left: 1px solid #334155; padding: 16px; overflow-y: auto; }}
  .prd-panel h3 {{ margin: 0 0 6px; font-size: 14px; color: #F8FAFC; }}
  .desc {{ margin: 0 0 14px; font-size: 12px; color: #94A3B8; }}
  .prd-card {{ background: #0F172A; border: 1px solid #334155; border-radius: 10px; padding: 10px 12px; margin-bottom: 10px; }}
  .prd-head {{ display: flex; align-items: center; gap: 8px; margin-bottom: 4px; font-size: 12.5px; }}
  .prd-num {{ width: 20px; height: 20px; border-radius: 50%; background: #EF4444; color: #FFF; font-size: 11px; font-weight: 700; display: inline-flex; align-items: center; justify-content: center; }}
  .prd-card p {{ margin: 0; font-size: 12px; line-height: 1.5; color: #CBD5E1; }}
  .empty {{ font-size: 12px; color: #64748B; }}
</style>
</head>
<body class="show-hotspots">
<header>
  <h1>{title}</h1>
  {nav_buttons}
  <div class="spacer"></div>
  <button class="ctrl" onclick="goBack()">← 返回</button>
  <button class="ctrl" onclick="document.body.classList.toggle('show-hotspots')">热点高亮</button>
  <button class="ctrl" onclick="document.body.classList.toggle('hide-pins')">隐藏批注</button>
</header>
{screen_sections}
<script>
  const historyStack = ['{first_id}'];
  function goTo(id) {{
    if (!document.getElementById('screen-' + id)) return;
    if (historyStack[historyStack.length - 1] !== id) historyStack.push(id);
    render(id);
  }}
  function goBack() {{
    if (historyStack.length > 1) historyStack.pop();
    render(historyStack[historyStack.length - 1]);
  }}
  function render(id) {{
    document.querySelectorAll('.screen-view').forEach(el => el.classList.toggle('active', el.id === 'screen-' + id));
    document.querySelectorAll('.tab').forEach(el => el.classList.toggle('active', el.dataset.screen === id));
  }}
</script>
</body>
</html>"#,
        title = escape_html(&doc.artboard.name),
        nav_buttons = nav_buttons,
        screen_sections = screen_sections,
        first_id = escape_html(&first_id),
    )
}

/// Built-in 3-screen Lanhu/Stitch interactive mobile app prototype template:
/// Screen 1: 登录页 (`screen_login`) -> Screen 2: 今日工作台 (`screen_home`) -> Screen 3: 任务详情 (`screen_detail`)
pub fn build_mobile_prototype_flow_template() -> DesignDocument {
    let s1 = UiScreen {
        id: "screen_login".to_string(),
        name: "01 登录页".to_string(),
        x: 0.0,
        y: 0.0,
        width: 390.0,
        height: 844.0,
        background: Rgba8::rgb(0xF8, 0xFA, 0xFC),
        description: "移动端极简登录入口，点击「立即进入」跳转今日工作台。".to_string(),
    };
    let s2 = UiScreen {
        id: "screen_home".to_string(),
        name: "02 今日工作台".to_string(),
        x: 470.0,
        y: 0.0,
        width: 390.0,
        height: 844.0,
        background: Rgba8::rgb(0xF8, 0xFA, 0xFC),
        description: "核心首页：顶部问候与统计卡片、任务列表，点击任务卡片进入详情。".to_string(),
    };
    let s3 = UiScreen {
        id: "screen_detail".to_string(),
        name: "03 任务详情".to_string(),
        x: 940.0,
        y: 0.0,
        width: 390.0,
        height: 844.0,
        background: Rgba8::rgb(0xF8, 0xFA, 0xFC),
        description: "任务执行详情页：展示里程碑进度，支持返回工作台或完成打卡。".to_string(),
    };

    let mut layers = Vec::new();

    // --- Screen 1: 登录页 (x = 0) ---
    layers.push(DesignNode::with_id(
        "s1_brand_bg",
        "品牌徽章底",
        NodeKind::Rect {
            x: 155.0,
            y: 120.0,
            width: 80.0,
            height: 80.0,
            radius: 22.0,
            fill: Paint::LinearGradient {
                start: [0.0, 0.0],
                end: [1.0, 1.0],
                from: Rgba8::rgb(0x34, 0xD3, 0x99),
                to: Rgba8::rgb(0x05, 0x96, 0x69),
            },
            stroke: None,
        },
    ));
    layers.push(DesignNode::with_id(
        "s1_title",
        "欢迎标题",
        NodeKind::Text {
            x: 32.0,
            y: 224.0,
            width: 326.0,
            height: 36.0,
            content: "欢迎回到 Breeze".to_string(),
            font_size: 26.0,
            bold: true,
            color: Rgba8::rgb(0x0F, 0x17, 0x2A),
            align: TextAlign::Center,
        },
    ));
    layers.push(DesignNode::with_id(
        "s1_sub",
        "副标题说明",
        NodeKind::Text {
            x: 32.0,
            y: 266.0,
            width: 326.0,
            height: 22.0,
            content: "轻量、自由的个人专注与原型协作空间".to_string(),
            font_size: 13.5,
            bold: false,
            color: Rgba8::rgb(0x64, 0x74, 0x8B),
            align: TextAlign::Center,
        },
    ));
    layers.push(DesignNode::with_id(
        "s1_input_email",
        "账号输入框",
        NodeKind::Rect {
            x: 24.0,
            y: 332.0,
            width: 342.0,
            height: 52.0,
            radius: 14.0,
            fill: Paint::solid(Rgba8::WHITE),
            stroke: Some(StrokeStyle::new(Rgba8::rgb(0xCB, 0xD5, 0xE1), 1.2)),
        },
    ));
    layers.push(DesignNode::with_id(
        "s1_input_email_txt",
        "账号占位文",
        NodeKind::Text {
            x: 42.0,
            y: 348.0,
            width: 280.0,
            height: 20.0,
            content: "designer@quickagent.dev".to_string(),
            font_size: 14.0,
            bold: false,
            color: Rgba8::rgb(0x33, 0x41, 0x55),
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s1_input_pwd",
        "密码输入框",
        NodeKind::Rect {
            x: 24.0,
            y: 400.0,
            width: 342.0,
            height: 52.0,
            radius: 14.0,
            fill: Paint::solid(Rgba8::WHITE),
            stroke: Some(StrokeStyle::new(Rgba8::rgb(0xCB, 0xD5, 0xE1), 1.2)),
        },
    ));
    layers.push(DesignNode::with_id(
        "s1_input_pwd_txt",
        "密码占位文",
        NodeKind::Text {
            x: 42.0,
            y: 416.0,
            width: 280.0,
            height: 20.0,
            content: "••••••••••••".to_string(),
            font_size: 14.0,
            bold: false,
            color: Rgba8::rgb(0x94, 0xA3, 0xB8),
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s1_btn_login",
        "立即进入按钮",
        NodeKind::Rect {
            x: 24.0,
            y: 484.0,
            width: 342.0,
            height: 54.0,
            radius: 16.0,
            fill: Paint::LinearGradient {
                start: [0.0, 0.0],
                end: [1.0, 0.5],
                from: Rgba8::rgb(0x10, 0xB9, 0x81),
                to: Rgba8::rgb(0x05, 0x96, 0x69),
            },
            stroke: None,
        },
    ));
    layers.push(DesignNode::with_id(
        "s1_btn_login_txt",
        "登录按钮文案",
        NodeKind::Text {
            x: 24.0,
            y: 500.0,
            width: 342.0,
            height: 22.0,
            content: "立即进入工作台 →".to_string(),
            font_size: 15.5,
            bold: true,
            color: Rgba8::WHITE,
            align: TextAlign::Center,
        },
    ));

    // --- Screen 2: 今日工作台 (x = 470) ---
    let ox2 = s2.x;
    layers.push(DesignNode::with_id(
        "s2_header_title",
        "首页标题",
        NodeKind::Text {
            x: ox2 + 24.0,
            y: 56.0,
            width: 240.0,
            height: 30.0,
            content: "今日工作台".to_string(),
            font_size: 24.0,
            bold: true,
            color: Rgba8::rgb(0x0F, 0x17, 0x2A),
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_logout_pill",
        "切换账号胶囊",
        NodeKind::Rect {
            x: ox2 + 292.0,
            y: 56.0,
            width: 74.0,
            height: 30.0,
            radius: 15.0,
            fill: Paint::solid(Rgba8::rgb(0xE2, 0xE8, 0xF0)),
            stroke: None,
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_logout_txt",
        "退出文案",
        NodeKind::Text {
            x: ox2 + 292.0,
            y: 63.0,
            width: 74.0,
            height: 16.0,
            content: "登录页".to_string(),
            font_size: 12.0,
            bold: true,
            color: Rgba8::rgb(0x33, 0x41, 0x55),
            align: TextAlign::Center,
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_hero_card",
        "进度总览卡",
        NodeKind::Rect {
            x: ox2 + 24.0,
            y: 110.0,
            width: 342.0,
            height: 136.0,
            radius: 20.0,
            fill: Paint::LinearGradient {
                start: [0.0, 0.0],
                end: [1.0, 1.0],
                from: Rgba8::rgb(0x0F, 0x76, 0x6E),
                to: Rgba8::rgb(0x10, 0xB9, 0x81),
            },
            stroke: None,
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_hero_label",
        "总览标签",
        NodeKind::Text {
            x: ox2 + 44.0,
            y: 132.0,
            width: 240.0,
            height: 18.0,
            content: "本周原型交付进度".to_string(),
            font_size: 13.0,
            bold: false,
            color: Rgba8::rgb(0xD1, 0xFA, 0xE5),
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_hero_metric",
        "进度数值",
        NodeKind::Text {
            x: ox2 + 44.0,
            y: 158.0,
            width: 220.0,
            height: 44.0,
            content: "82% · 4 / 5 页".to_string(),
            font_size: 28.0,
            bold: true,
            color: Rgba8::WHITE,
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_task_card_1",
        "核心任务卡片",
        NodeKind::Rect {
            x: ox2 + 24.0,
            y: 274.0,
            width: 342.0,
            height: 112.0,
            radius: 18.0,
            fill: Paint::solid(Rgba8::WHITE),
            stroke: Some(StrokeStyle::new(Rgba8::rgb(0xE2, 0xE8, 0xF0), 1.2)),
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_task_card_1_title",
        "任务1标题",
        NodeKind::Text {
            x: ox2 + 44.0,
            y: 296.0,
            width: 280.0,
            height: 24.0,
            content: "蓝湖标注面板交互评审 →".to_string(),
            font_size: 16.0,
            bold: true,
            color: Rgba8::rgb(0x0F, 0x17, 0x2A),
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_task_card_1_sub",
        "任务1说明",
        NodeKind::Text {
            x: ox2 + 44.0,
            y: 328.0,
            width: 300.0,
            height: 36.0,
            content: "点击查看详情页：红线间距 + CSS/Tailwind 代码交付".to_string(),
            font_size: 12.5,
            bold: false,
            color: Rgba8::rgb(0x64, 0x74, 0x8B),
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_task_card_2",
        "次要任务卡片",
        NodeKind::Rect {
            x: ox2 + 24.0,
            y: 404.0,
            width: 342.0,
            height: 98.0,
            radius: 18.0,
            fill: Paint::solid(Rgba8::WHITE),
            stroke: Some(StrokeStyle::new(Rgba8::rgb(0xE2, 0xE8, 0xF0), 1.2)),
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_task_card_2_title",
        "任务2标题",
        NodeKind::Text {
            x: ox2 + 44.0,
            y: 426.0,
            width: 280.0,
            height: 24.0,
            content: "四叶风车图标三端切图导出".to_string(),
            font_size: 15.5,
            bold: true,
            color: Rgba8::rgb(0x0F, 0x17, 0x2A),
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s2_task_card_2_sub",
        "任务2说明",
        NodeKind::Text {
            x: ox2 + 44.0,
            y: 456.0,
            width: 300.0,
            height: 22.0,
            content: "待导出 macOS .icns / Windows .ico / Linux PNG".to_string(),
            font_size: 12.5,
            bold: false,
            color: Rgba8::rgb(0x64, 0x74, 0x8B),
            align: TextAlign::Left,
        },
    ));

    // --- Screen 3: 任务详情 (x = 940) ---
    let ox3 = s3.x;
    layers.push(DesignNode::with_id(
        "s3_back_btn",
        "返回工作台按钮",
        NodeKind::Rect {
            x: ox3 + 24.0,
            y: 54.0,
            width: 84.0,
            height: 34.0,
            radius: 10.0,
            fill: Paint::solid(Rgba8::rgb(0xE2, 0xE8, 0xF0)),
            stroke: None,
        },
    ));
    layers.push(DesignNode::with_id(
        "s3_back_txt",
        "返回文案",
        NodeKind::Text {
            x: ox3 + 24.0,
            y: 62.0,
            width: 84.0,
            height: 18.0,
            content: "← 返回".to_string(),
            font_size: 13.0,
            bold: true,
            color: Rgba8::rgb(0x0F, 0x17, 0x2A),
            align: TextAlign::Center,
        },
    ));
    layers.push(DesignNode::with_id(
        "s3_title",
        "详情页主标题",
        NodeKind::Text {
            x: ox3 + 24.0,
            y: 112.0,
            width: 342.0,
            height: 32.0,
            content: "蓝湖标注面板交互评审".to_string(),
            font_size: 22.0,
            bold: true,
            color: Rgba8::rgb(0x0F, 0x17, 0x2A),
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s3_spec_card",
        "需求说明卡片",
        NodeKind::Rect {
            x: ox3 + 24.0,
            y: 164.0,
            width: 342.0,
            height: 220.0,
            radius: 18.0,
            fill: Paint::solid(Rgba8::WHITE),
            stroke: Some(StrokeStyle::new(Rgba8::rgb(0xE2, 0xE8, 0xF0), 1.2)),
        },
    ));
    layers.push(DesignNode::with_id(
        "s3_spec_body",
        "需求正文",
        NodeKind::Text {
            x: ox3 + 44.0,
            y: 188.0,
            width: 302.0,
            height: 160.0,
            content: "1. 选中元素后悬停任意图层显示红线间距\n2. 右侧支持一键复制 CSS / Tailwind / Iced\n3. 支持单元素 1x / 2x / SVG 透明切图导出".to_string(),
            font_size: 13.5,
            bold: false,
            color: Rgba8::rgb(0x33, 0x41, 0x55),
            align: TextAlign::Left,
        },
    ));
    layers.push(DesignNode::with_id(
        "s3_cta_done",
        "标记完成按钮",
        NodeKind::Rect {
            x: ox3 + 24.0,
            y: 740.0,
            width: 342.0,
            height: 54.0,
            radius: 16.0,
            fill: Paint::solid(Rgba8::rgb(0x10, 0xB9, 0x81)),
            stroke: None,
        },
    ));
    layers.push(DesignNode::with_id(
        "s3_cta_done_txt",
        "完成按钮文案",
        NodeKind::Text {
            x: ox3 + 24.0,
            y: 756.0,
            width: 342.0,
            height: 22.0,
            content: "✓ 确认验收并返回首页".to_string(),
            font_size: 15.0,
            bold: true,
            color: Rgba8::WHITE,
            align: TextAlign::Center,
        },
    ));

    // Subtle Apple/Lanhu elevation shadows on primary CTA & cards
    for node in &mut layers {
        match node.id.as_str() {
            "s1_brand_bg" => node.shadow = Some(crate::model::DropShadow::soft(10.0, 22.0, 44)),
            "s1_btn_login" | "s3_cta_done" => {
                node.shadow = Some(crate::model::DropShadow {
                    dx: 0.0,
                    dy: 8.0,
                    blur: 18.0,
                    color: Rgba8::new(16, 185, 129, 76),
                });
            }
            "s2_hero_card" => node.shadow = Some(crate::model::DropShadow::soft(12.0, 26.0, 48)),
            "s2_task_card_1" | "s2_task_card_2" | "s3_spec_card" => {
                node.shadow = Some(crate::model::DropShadow::soft(4.0, 14.0, 22));
            }
            _ => {}
        }
    }

    let links = vec![
        PrototypeLink {
            id: "link_login_home".to_string(),
            source_layer_id: "s1_btn_login".to_string(),
            target_screen_id: "screen_home".to_string(),
            label: "登录进入".to_string(),
            transition: "push".to_string(),
        },
        PrototypeLink {
            id: "link_home_detail".to_string(),
            source_layer_id: "s2_task_card_1".to_string(),
            target_screen_id: "screen_detail".to_string(),
            label: "打开详情".to_string(),
            transition: "push".to_string(),
        },
        PrototypeLink {
            id: "link_detail_back".to_string(),
            source_layer_id: "s3_back_btn".to_string(),
            target_screen_id: "screen_home".to_string(),
            label: "返回首页".to_string(),
            transition: "back".to_string(),
        },
        PrototypeLink {
            id: "link_done_home".to_string(),
            source_layer_id: "s3_cta_done".to_string(),
            target_screen_id: "screen_home".to_string(),
            label: "验收返回".to_string(),
            transition: "fade".to_string(),
        },
        PrototypeLink {
            id: "link_home_login".to_string(),
            source_layer_id: "s2_logout_pill".to_string(),
            target_screen_id: "screen_login".to_string(),
            label: "切换账号".to_string(),
            transition: "fade".to_string(),
        },
    ];

    let annotations = vec![
        PrdAnnotation {
            id: "prd_1".to_string(),
            number: 1,
            x: 360.0,
            y: 484.0,
            title: "登录校验与状态保持".to_string(),
            body: "点击主按钮前校验邮箱格式；登录态自动持久化到本地安全存储，冷启动免登录直达工作台。".to_string(),
            target_layer_id: Some("s1_btn_login".to_string()),
            screen_id: Some("screen_login".to_string()),
        },
        PrdAnnotation {
            id: "prd_2".to_string(),
            number: 2,
            x: ox2 + 360.0,
            y: 274.0,
            title: "卡片点击热区与按压态".to_string(),
            body: "整张圆角卡片作为点击热区，按压时轻微缩放 0.98 并高亮描边 #10B981，支持左滑归档。".to_string(),
            target_layer_id: Some("s2_task_card_1".to_string()),
            screen_id: Some("screen_home".to_string()),
        },
        PrdAnnotation {
            id: "prd_3".to_string(),
            number: 3,
            x: ox3 + 360.0,
            y: 740.0,
            title: "底部安全区适配".to_string(),
            body: "固定吸底主按钮需预留 iOS Home Indicator 34px 底部安全间距，保证单手拇指热区可达。".to_string(),
            target_layer_id: Some("s3_cta_done".to_string()),
            screen_id: Some("screen_detail".to_string()),
        },
    ];

    DesignDocument {
        version: 1,
        artboard: Artboard {
            name: "Breeze 移动端交互原型（3 屏蓝湖示例）".to_string(),
            width: 390.0,
            height: 844.0,
            background: Rgba8::rgb(0xF8, 0xFA, 0xFC),
        },
        layers,
        swatches: default_swatches(),
        steps: Vec::new(),
        screens: vec![s1, s2, s3],
        links,
        annotations,
        paper_grain: 0.0,
        post_grade: crate::model::LayerFilters::default(),
        source_script: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceScript;

    #[test]
    fn redlines_measure_container_insets_and_sibling_gaps() {
        // Container edges (button inside 390x844 screen)
        let lines = compute_redlines([24.0, 100.0, 342.0, 54.0], None, [0.0, 0.0, 390.0, 844.0]);
        assert_eq!(lines.len(), 4);
        assert!(lines.iter().any(|l| l.horizontal && (l.distance_px - 24.0).abs() < 0.1));
        assert!(lines.iter().any(|l| !l.horizontal && (l.distance_px - 100.0).abs() < 0.1));
        assert!(lines.iter().any(|l| !l.horizontal && (l.distance_px - 690.0).abs() < 0.1));

        // Vertical gap between two stacked inputs (y=332..384 and y=400..452 => 16px gap)
        let gaps = compute_redlines(
            [24.0, 332.0, 342.0, 52.0],
            Some([24.0, 400.0, 342.0, 52.0]),
            [0.0, 0.0, 390.0, 844.0],
        );
        assert!(gaps.iter().any(|l| !l.horizontal && (l.distance_px - 16.0).abs() < 0.1));

        // Nested child inside parent card => 4 inner padding measurements
        let nested = compute_redlines(
            [44.0, 296.0, 280.0, 24.0],
            Some([24.0, 274.0, 342.0, 112.0]),
            [0.0, 0.0, 390.0, 844.0],
        );
        assert_eq!(nested.len(), 4);
        assert!(nested.iter().any(|l| l.horizontal && (l.distance_px - 20.0).abs() < 0.1));
        assert!(nested.iter().any(|l| !l.horizontal && (l.distance_px - 22.0).abs() < 0.1));
    }

    #[test]
    fn codegen_snippets_emit_css_tailwind_and_iced() {
        let doc = build_mobile_prototype_flow_template();
        let btn = doc.layers.iter().find(|n| n.id == "s1_btn_login").unwrap();
        let css = generate_css_snippet(btn, [0.0, 0.0]);
        assert!(css.contains("width: 342px;"));
        assert!(css.contains("border-radius: 16px;"));
        assert!(css.contains("linear-gradient("));

        let tw = generate_tailwind_snippet(btn, [0.0, 0.0]);
        assert!(tw.contains("w-[342px]"));
        assert!(tw.contains("rounded-[16px]"));
        assert!(tw.contains("from-[#10B981]"));

        let iced = generate_iced_snippet(btn, [0.0, 0.0]);
        assert!(iced.contains("Length::Fixed(342.0)"));
        assert!(iced.contains("flat_surface("));
    }

    #[test]
    fn prototype_template_slices_and_html_export_succeed() {
        let doc = build_mobile_prototype_flow_template();
        assert_eq!(doc.screens.len(), 3);
        assert_eq!(doc.links.len(), 5);
        assert_eq!(doc.annotations.len(), 3);
        for link in &doc.links {
            assert!(doc.layers.iter().any(|l| l.id == link.source_layer_id));
            assert!(doc.screens.iter().any(|s| s.id == link.target_screen_id));
        }

        let png = export_layer_slice_png(&doc, "s1_btn_login", 2.0).expect("slice png");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));

        let svg = export_layer_slice_svg(&doc, "s1_btn_login").expect("slice svg");
        assert!(svg.contains("<svg"));

        let html = export_interactive_html_prototype(&doc);
        assert!(html.contains("01 登录页"));
        assert!(html.contains("02 今日工作台"));
        assert!(html.contains("goTo('screen_home')"));
        assert!(html.contains("登录校验与状态保持"));
    }

    #[test]
    fn legacy_qdesign_without_prototype_fields_deserializes_cleanly() {
        let legacy = r#"{
            "version": 1,
            "artboard": { "name": "Old", "width": 512.0, "height": 512.0, "background": { "r": 255, "g": 255, "b": 255, "a": 255 } },
            "layers": []
        }"#;
        let doc: DesignDocument = serde_json::from_str(legacy).expect("legacy parse");
        assert!(doc.screens.is_empty());
        assert!(doc.links.is_empty());
        assert!(doc.annotations.is_empty());
        assert!(doc.source_script.is_none());
        assert_eq!(doc.effective_screens().len(), 1);
    }

    #[test]
    fn source_script_roundtrip_and_cross_platform_inference_work() {
        assert_eq!(SourceScript::infer_language(r"C:\art\iris\draw.mjs"), "js");
        assert_eq!(SourceScript::infer_language("scenes/hero.py"), "py");
        assert_eq!(
            SourceScript::infer_run_command("iris-sunshower/draw.mjs", "js").as_deref(),
            Some("node iris-sunshower/draw.mjs")
        );
        let mut doc = build_mobile_prototype_flow_template();
        doc.source_script = Some(SourceScript {
            language: "js".into(),
            path: Some("iris-sunshower/draw.mjs".into()),
            run_command: Some("node iris-sunshower/draw.mjs".into()),
            code: "export function drawEyes() {\n  return '<circle cx=\"10\" cy=\"10\" r=\"4\"/>';\n}\n".into(),
            note: "第一版：分部位参数化绘图脚本".into(),
        });
        let raw = serde_json::to_string(&doc).expect("serialize with source_script");
        let parsed: DesignDocument = serde_json::from_str(&raw).expect("deserialize source_script");
        let sc = parsed.source_script.expect("source_script preserved");
        assert_eq!(sc.language, "js");
        assert_eq!(sc.path.as_deref(), Some("iris-sunshower/draw.mjs"));
        assert_eq!(sc.file_extension(), "mjs");
        assert_eq!(sc.line_count(), 3);
    }
}
