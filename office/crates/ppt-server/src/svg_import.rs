//! Pure-Rust SVG-to-PPTX slide compiler.
//!
//! Treats `<svg viewBox="0 0 1280 720">` as a first-class AI slide design language and
//! compiles it into native, editable PowerPoint / QuickAgent PPT Studio shapes:
//! - Full-bleed solid background `<rect>` -> `slide.background`
//! - `<rect>` (opaque) -> `PptVisual::Rect` / `PptVisual::RoundRect`
//! - `<circle>` / `<ellipse>` (opaque) -> `PptVisual::Oval`
//! - Horizontal / vertical `<line>` -> native `PptVisual::Line` / thin `PptVisual::Rect`
//! - `<text>` / `<tspan>` -> native editable `PptShape` text boxes with exact pt sizing & alignment
//! - `<image>` -> embedded data-URI or workspace image
//! - Complex `<path>`, `<polygon>`, `<polyline>`, `<use>`, gradients (`url(#...)`), translucent
//!   shapes, dashed/diagonal lines, filters, and rotated vector groups -> tightly cropped 2×
//!   transparent PNGs rasterized in-process via `resvg` + `tiny-skia` (zero Python / Cairo).

use crate::model::{PptAlign, PptShape, PptSlide, PptVAlign, PptVisual};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine as _;
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::sync::Arc;

const DEFAULT_VB_W: f32 = 1280.0;
const DEFAULT_VB_H: f32 = 720.0;
/// 16:9 PowerPoint slide height in points (`7.5 in * 72 pt/in = 540 pt`).
const SLIDE_HEIGHT_PT: f32 = 540.0;
const RASTER_SCALE: f32 = 2.0;
const MAX_RASTER_W: u32 = 2560;
const MAX_RASTER_H: u32 = 1440;

#[derive(Debug, Clone, Default)]
pub struct SvgSlideStats {
    pub total_shapes: usize,
    pub editable_text_shapes: usize,
    pub native_shapes: usize,
    pub rasterized_vectors: usize,
    pub embedded_images: usize,
}

#[derive(Debug, Clone, PartialEq)]
enum Paint {
    None,
    Solid { rgb: u32, alpha: f32 },
    Url,
}

#[derive(Debug, Clone)]
struct StyleState {
    fill: Paint,
    stroke: Paint,
    stroke_width: f32,
    opacity: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    font_size: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    align: PptAlign,
    valign: PptVAlign,
    dashed: bool,
    has_marker: bool,
    has_effect: bool,
}

impl Default for StyleState {
    fn default() -> Self {
        Self {
            fill: Paint::Solid {
                rgb: 0x000000,
                alpha: 1.0,
            },
            stroke: Paint::None,
            stroke_width: 1.0,
            opacity: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            font_size: 16.0,
            bold: false,
            italic: false,
            underline: false,
            align: PptAlign::Left,
            valign: PptVAlign::Top,
            dashed: false,
            has_marker: false,
            has_effect: false,
        }
    }
}

#[derive(Debug, Clone)]
struct Transform2D {
    tx: f32,
    ty: f32,
    sx: f32,
    sy: f32,
    complex: bool,
}

impl Default for Transform2D {
    fn default() -> Self {
        Self {
            tx: 0.0,
            ty: 0.0,
            sx: 1.0,
            sy: 1.0,
            complex: false,
        }
    }
}

impl Transform2D {
    fn compose(&self, child: &Transform2D) -> Self {
        Self {
            tx: self.tx + self.sx * child.tx,
            ty: self.ty + self.sy * child.ty,
            sx: self.sx * child.sx,
            sy: self.sy * child.sy,
            complex: self.complex || child.complex,
        }
    }

    fn map_point(&self, x: f32, y: f32) -> (f32, f32) {
        (self.tx + self.sx * x, self.ty + self.sy * y)
    }

    fn map_rect(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let (x1, y1) = self.map_point(x, y);
        let (x2, y2) = self.map_point(x + w, y + h);
        (
            x1.min(x2),
            y1.min(y2),
            (x2 - x1).abs(),
            (y2 - y1).abs(),
        )
    }
}

#[derive(Debug, Clone)]
struct AncestorWrap {
    open_tag: String,
}

struct Compiler<'a, F> {
    raw_svg: &'a str,
    vb_x: f32,
    vb_y: f32,
    vb_w: f32,
    vb_h: f32,
    defs_xml: String,
    slide: PptSlide,
    stats: SvgSlideStats,
    bg_assigned: bool,
    has_title: bool,
    resolve_image: F,
}

/// Compile an SVG string into a native, editable [`PptSlide`] with conversion stats.
pub fn parse_svg_slide<F>(svg: &str, resolve_image: F) -> Result<(PptSlide, SvgSlideStats)>
where
    F: FnMut(&str) -> Result<(Vec<u8>, String)>,
{
    let cleaned = strip_bom_and_doctype(svg);
    let doc = Document::parse(cleaned).context("invalid SVG XML")?;
    let root = doc.root_element();
    ensure!(
        root.tag_name().name().eq_ignore_ascii_case("svg"),
        "SVG root element must be <svg>"
    );

    let (vb_x, vb_y, vb_w, vb_h) = parse_viewbox(root);
    let mut defs_xml = String::new();
    for child in root.children().filter(|n| n.is_element()) {
        if child.tag_name().name().eq_ignore_ascii_case("defs") {
            defs_xml.push_str(&cleaned[child.range()]);
        }
    }

    let mut compiler = Compiler {
        raw_svg: cleaned,
        vb_x,
        vb_y,
        vb_w,
        vb_h,
        defs_xml,
        slide: PptSlide::empty(),
        stats: SvgSlideStats::default(),
        bg_assigned: false,
        has_title: false,
        resolve_image,
    };

    let base_style = apply_node_style(&StyleState::default(), root);
    let mut wraps = Vec::new();
    compiler.walk_children(root, &base_style, &Transform2D::default(), &mut wraps)?;
    compiler.stats.total_shapes = compiler.slide.shapes.len();
    Ok((compiler.slide, compiler.stats))
}

impl<'a, F> Compiler<'a, F>
where
    F: FnMut(&str) -> Result<(Vec<u8>, String)>,
{
    fn norm_xywh(&self, x: f32, y: f32, w: f32, h: f32) -> [f32; 4] {
        let nx = ((x - self.vb_x) / self.vb_w).clamp(-0.05, 1.0);
        let ny = ((y - self.vb_y) / self.vb_h).clamp(-0.05, 1.0);
        let nw = (w / self.vb_w).clamp(0.002, 1.05);
        let nh = (h / self.vb_h).clamp(0.002, 1.05);
        [nx, ny, nw, nh]
    }

    fn px_to_pt(&self, px: f32) -> f32 {
        (px * (SLIDE_HEIGHT_PT / self.vb_h)).clamp(6.0, 96.0)
    }

    fn walk_children(
        &mut self,
        parent: Node<'a, 'a>,
        inherited_style: &StyleState,
        inherited_tx: &Transform2D,
        wraps: &mut Vec<AncestorWrap>,
    ) -> Result<()> {
        for node in parent.children().filter(|n| n.is_element()) {
            let tag = node.tag_name().name();
            if matches!(
                tag,
                "defs" | "title" | "desc" | "metadata" | "style" | "linearGradient"
                    | "radialGradient" | "filter" | "clipPath" | "mask" | "marker" | "pattern"
            ) {
                continue;
            }
            if is_hidden(node) {
                continue;
            }
            let style = apply_node_style(inherited_style, node);
            let local_tx = parse_transform(node.attribute("transform"));
            let tx = inherited_tx.compose(&local_tx);

            match tag {
                "g" | "svg" => {
                    // If a group has complex effects/transforms and contains NO <text>,
                    // rasterize the entire group as a single crisp transparent PNG.
                    let has_text = contains_tag(node, "text");
                    let force_raster_group = !has_text
                        && (style.has_effect
                            || style.opacity < 0.98
                            || tx.complex
                            || is_pure_vector_icon_group(node));
                    if force_raster_group {
                        self.rasterize_node(node, wraps, "矢量图标")?;
                    } else {
                        wraps.push(AncestorWrap {
                            open_tag: opening_tag_snippet(self.raw_svg, node),
                        });
                        self.walk_children(node, &style, &tx, wraps)?;
                        wraps.pop();
                    }
                }
                "rect" => self.handle_rect(node, &style, &tx, wraps)?,
                "circle" => self.handle_circle(node, &style, &tx, wraps)?,
                "ellipse" => self.handle_ellipse(node, &style, &tx, wraps)?,
                "line" => self.handle_line(node, &style, &tx, wraps)?,
                "text" => self.handle_text(node, &style, &tx)?,
                "image" => self.handle_image(node, &tx)?,
                "path" | "polygon" | "polyline" | "use" => {
                    self.rasterize_node(node, wraps, "矢量图形")?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn handle_rect(
        &mut self,
        node: Node<'a, 'a>,
        style: &StyleState,
        tx: &Transform2D,
        wraps: &[AncestorWrap],
    ) -> Result<()> {
        let raw_x = parse_len(node.attribute("x"), self.vb_w).unwrap_or(0.0);
        let raw_y = parse_len(node.attribute("y"), self.vb_h).unwrap_or(0.0);
        let raw_w = parse_len(node.attribute("width"), self.vb_w).unwrap_or(0.0);
        let raw_h = parse_len(node.attribute("height"), self.vb_h).unwrap_or(0.0);
        if raw_w <= 0.0 || raw_h <= 0.0 {
            return Ok(());
        }
        let (x, y, w, h) = tx.map_rect(raw_x, raw_y, raw_w, raw_h);
        let rx = parse_len(node.attribute("rx"), self.vb_w)
            .or_else(|| parse_len(node.attribute("ry"), self.vb_h))
            .unwrap_or(0.0)
            * tx.sx.abs();

        let needs_raster = tx.complex
            || style.has_effect
            || style.dashed
            || matches!(style.fill, Paint::Url)
            || matches!(style.stroke, Paint::Url)
            || is_translucent(style);

        // First full-bleed opaque rect without border/radius -> slide background.
        let covers_canvas = !self.bg_assigned
            && self.slide.shapes.is_empty()
            && x <= self.vb_x + 4.0
            && y <= self.vb_y + 4.0
            && w >= self.vb_w * 0.96
            && h >= self.vb_h * 0.96;

        if covers_canvas && !needs_raster && matches!(style.stroke, Paint::None) && rx <= 1.0 {
            if let Paint::Solid { rgb, .. } = style.fill {
                self.slide.background = rgb;
                self.bg_assigned = true;
                return Ok(());
            }
        }

        if needs_raster {
            return self.rasterize_node(node, wraps, "装饰底块");
        }

        let fill = solid_rgb(&style.fill);
        let stroke = solid_rgb(&style.stroke);
        if fill.is_none() && stroke.is_none() {
            return Ok(());
        }

        let visual = if rx > 0.5 {
            PptVisual::RoundRect
        } else {
            PptVisual::Rect
        };
        let stroke_pt = (style.stroke_width * tx.sx.abs() * (SLIDE_HEIGHT_PT / self.vb_h))
            .clamp(0.5, 8.0);
        self.slide.shapes.push(PptShape {
            index: None,
            name: shape_name(node, if rx > 0.5 { "圆角矩形" } else { "矩形" }),
            text: String::new(),
            xywh: self.norm_xywh(x, y, w, h),
            size: 14.0,
            align: PptAlign::Left,
            valign: PptVAlign::Middle,
            fg: 0x172f47,
            fill,
            stroke,
            stroke_width_pt: stroke_pt,
            bold: false,
            italic: false,
            underline: false,
            visual,
            text_box: false,
            title: false,
            bullets: false,
        });
        self.stats.native_shapes += 1;
        Ok(())
    }

    fn handle_circle(
        &mut self,
        node: Node<'a, 'a>,
        style: &StyleState,
        tx: &Transform2D,
        wraps: &[AncestorWrap],
    ) -> Result<()> {
        let cx = parse_len(node.attribute("cx"), self.vb_w).unwrap_or(0.0);
        let cy = parse_len(node.attribute("cy"), self.vb_h).unwrap_or(0.0);
        let r = parse_len(node.attribute("r"), self.vb_w).unwrap_or(0.0);
        if r <= 0.0 {
            return Ok(());
        }
        self.emit_oval(node, cx - r, cy - r, r * 2.0, r * 2.0, style, tx, wraps)
    }

    fn handle_ellipse(
        &mut self,
        node: Node<'a, 'a>,
        style: &StyleState,
        tx: &Transform2D,
        wraps: &[AncestorWrap],
    ) -> Result<()> {
        let cx = parse_len(node.attribute("cx"), self.vb_w).unwrap_or(0.0);
        let cy = parse_len(node.attribute("cy"), self.vb_h).unwrap_or(0.0);
        let rx = parse_len(node.attribute("rx"), self.vb_w).unwrap_or(0.0);
        let ry = parse_len(node.attribute("ry"), self.vb_h).unwrap_or(0.0);
        if rx <= 0.0 || ry <= 0.0 {
            return Ok(());
        }
        self.emit_oval(node, cx - rx, cy - ry, rx * 2.0, ry * 2.0, style, tx, wraps)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_oval(
        &mut self,
        node: Node<'a, 'a>,
        raw_x: f32,
        raw_y: f32,
        raw_w: f32,
        raw_h: f32,
        style: &StyleState,
        tx: &Transform2D,
        wraps: &[AncestorWrap],
    ) -> Result<()> {
        let needs_raster = tx.complex
            || style.has_effect
            || style.dashed
            || matches!(style.fill, Paint::Url)
            || matches!(style.stroke, Paint::Url)
            || is_translucent(style);
        if needs_raster {
            return self.rasterize_node(node, wraps, "圆形图形");
        }
        let fill = solid_rgb(&style.fill);
        let stroke = solid_rgb(&style.stroke);
        if fill.is_none() && stroke.is_none() {
            return Ok(());
        }
        let (x, y, w, h) = tx.map_rect(raw_x, raw_y, raw_w, raw_h);
        let stroke_pt = (style.stroke_width * tx.sx.abs() * (SLIDE_HEIGHT_PT / self.vb_h))
            .clamp(0.5, 8.0);
        self.slide.shapes.push(PptShape {
            index: None,
            name: shape_name(node, "圆形"),
            text: String::new(),
            xywh: self.norm_xywh(x, y, w, h),
            size: 14.0,
            align: PptAlign::Center,
            valign: PptVAlign::Middle,
            fg: 0x172f47,
            fill,
            stroke,
            stroke_width_pt: stroke_pt,
            bold: false,
            italic: false,
            underline: false,
            visual: PptVisual::Oval,
            text_box: false,
            title: false,
            bullets: false,
        });
        self.stats.native_shapes += 1;
        Ok(())
    }

    fn handle_line(
        &mut self,
        node: Node<'a, 'a>,
        style: &StyleState,
        tx: &Transform2D,
        wraps: &[AncestorWrap],
    ) -> Result<()> {
        let x1 = parse_len(node.attribute("x1"), self.vb_w).unwrap_or(0.0);
        let y1 = parse_len(node.attribute("y1"), self.vb_h).unwrap_or(0.0);
        let x2 = parse_len(node.attribute("x2"), self.vb_w).unwrap_or(0.0);
        let y2 = parse_len(node.attribute("y2"), self.vb_h).unwrap_or(0.0);
        let (px1, py1) = tx.map_point(x1, y1);
        let (px2, py2) = tx.map_point(x2, y2);
        let dx = (px2 - px1).abs();
        let dy = (py2 - py1).abs();
        if dx < 0.5 && dy < 0.5 {
            return Ok(());
        }

        let needs_raster = tx.complex
            || style.has_effect
            || style.dashed
            || style.has_marker
            || matches!(style.stroke, Paint::Url)
            || is_translucent(style)
            || (dx > 1.5 && dy > 1.5);
        if needs_raster {
            return self.rasterize_node(node, wraps, "连线");
        }
        let Some(stroke_rgb) = solid_rgb(&style.stroke) else {
            return Ok(());
        };
        let sw_px = (style.stroke_width * tx.sx.abs()).max(1.0);
        let stroke_pt = (sw_px * (SLIDE_HEIGHT_PT / self.vb_h)).clamp(0.75, 8.0);

        if dy <= 1.5 {
            // Horizontal line -> native PptVisual::Line centered on py1.
            let h_px = sw_px.max(4.0);
            self.slide.shapes.push(PptShape {
                index: None,
                name: shape_name(node, "分隔线"),
                text: String::new(),
                xywh: self.norm_xywh(px1.min(px2), py1 - h_px * 0.5, dx, h_px),
                size: 12.0,
                align: PptAlign::Left,
                valign: PptVAlign::Middle,
                fg: stroke_rgb,
                fill: None,
                stroke: Some(stroke_rgb),
                stroke_width_pt: stroke_pt,
                bold: false,
                italic: false,
                underline: false,
                visual: PptVisual::Line,
                text_box: false,
                title: false,
                bullets: false,
            });
        } else {
            // Vertical line -> thin filled Rect so both PPT Studio canvas and PowerPoint render vertically.
            let w_px = sw_px.max(1.5);
            self.slide.shapes.push(PptShape {
                index: None,
                name: shape_name(node, "竖向分隔线"),
                text: String::new(),
                xywh: self.norm_xywh(px1.min(px2) - w_px * 0.5, py1.min(py2), w_px, dy),
                size: 12.0,
                align: PptAlign::Left,
                valign: PptVAlign::Middle,
                fg: stroke_rgb,
                fill: Some(stroke_rgb),
                stroke: None,
                stroke_width_pt: 0.0,
                bold: false,
                italic: false,
                underline: false,
                visual: PptVisual::Rect,
                text_box: false,
                title: false,
                bullets: false,
            });
        }
        self.stats.native_shapes += 1;
        Ok(())
    }

    fn handle_text(
        &mut self,
        node: Node<'a, 'a>,
        style: &StyleState,
        tx: &Transform2D,
    ) -> Result<()> {
        let (lines, effective_style) = extract_text_lines(node, style);
        if lines.is_empty() {
            return Ok(());
        }
        let text = lines.join("\n");
        let raw_x = parse_len(node.attribute("x"), self.vb_w).unwrap_or(0.0);
        let raw_y = parse_len(node.attribute("y"), self.vb_h).unwrap_or(0.0);
        let (px, py) = tx.map_point(raw_x, raw_y);
        let fs_px = (effective_style.font_size * tx.sy.abs()).max(8.0);
        let fs_pt = self.px_to_pt(fs_px);

        let max_line_px = lines
            .iter()
            .map(|line| estimate_line_width_px(line, fs_px, effective_style.bold))
            .fold(0.0_f32, f32::max);
        // Add generous horizontal margin so PowerPoint / WPS / Iced never wrap single lines unexpectedly.
        let pad_px = (fs_px * 0.9).max(16.0);
        let mut box_w = (max_line_px + pad_px).max(fs_px * 2.0);
        let line_count = lines.len().max(1) as f32;
        let box_h = (line_count * fs_px * 1.38).max(fs_px * 1.45);

        let mut box_x = match effective_style.align {
            PptAlign::Left => px - fs_px * 0.12,
            PptAlign::Center => px - box_w * 0.5,
            PptAlign::Right => px - box_w + fs_px * 0.12,
        };
        let box_y = match effective_style.valign {
            PptVAlign::Top => py - fs_px * 0.92,
            PptVAlign::Middle => py - box_h * 0.5,
            PptVAlign::Bottom => py - box_h,
        };

        // Keep box within canvas horizontally without breaking alignment.
        let vb_right = self.vb_x + self.vb_w;
        if box_x < self.vb_x {
            let shift = self.vb_x - box_x;
            box_x = self.vb_x;
            box_w = (box_w - shift).max(fs_px * 1.5);
        }
        if box_x + box_w > vb_right {
            box_w = (vb_right - box_x).max(fs_px * 1.5);
        }

        let fg = solid_rgb(&effective_style.fill).unwrap_or(0x1e293b);
        let is_title = !self.has_title && fs_pt >= 18.0 && (py - self.vb_y) < self.vb_h * 0.45;
        if is_title {
            self.has_title = true;
        }

        self.slide.shapes.push(PptShape {
            index: None,
            name: shape_name(node, if is_title { "标题" } else { "文本框" }),
            text,
            xywh: self.norm_xywh(box_x, box_y, box_w, box_h),
            size: fs_pt,
            align: effective_style.align,
            valign: PptVAlign::Middle,
            fg,
            fill: None,
            stroke: None,
            stroke_width_pt: 0.0,
            bold: effective_style.bold,
            italic: effective_style.italic,
            underline: effective_style.underline,
            visual: PptVisual::Rect,
            text_box: true,
            title: is_title,
            bullets: false,
        });
        self.stats.editable_text_shapes += 1;
        Ok(())
    }

    fn handle_image(&mut self, node: Node<'a, 'a>, tx: &Transform2D) -> Result<()> {
        let href = node
            .attribute("href")
            .or_else(|| node.attribute(("http://www.w3.org/1999/xlink", "href")))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(href) = href else {
            return Ok(());
        };
        let raw_x = parse_len(node.attribute("x"), self.vb_w).unwrap_or(0.0);
        let raw_y = parse_len(node.attribute("y"), self.vb_h).unwrap_or(0.0);
        let raw_w = parse_len(node.attribute("width"), self.vb_w).unwrap_or(0.0);
        let raw_h = parse_len(node.attribute("height"), self.vb_h).unwrap_or(0.0);
        if raw_w <= 0.0 || raw_h <= 0.0 {
            return Ok(());
        }
        let (bytes, ext) = if let Some(rest) = href.strip_prefix("data:") {
            decode_data_uri_image(rest)?
        } else {
            (self.resolve_image)(href)?
        };
        let (x, y, w, h) = tx.map_rect(raw_x, raw_y, raw_w, raw_h);
        self.slide.shapes.push(PptShape::image_block(
            &shape_name(node, "图片"),
            bytes,
            &ext,
            self.norm_xywh(x, y, w, h),
        ));
        self.stats.embedded_images += 1;
        Ok(())
    }

    fn rasterize_node(
        &mut self,
        node: Node<'a, 'a>,
        wraps: &[AncestorWrap],
        fallback_name: &str,
    ) -> Result<()> {
        let mut snippet = String::new();
        snippet.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"{} {} {} {}\">",
            self.vb_x, self.vb_y, self.vb_w, self.vb_h
        ));
        snippet.push_str(&self.defs_xml);
        for w in wraps {
            snippet.push_str(&w.open_tag);
        }
        snippet.push_str(&self.raw_svg[node.range()]);
        for _ in wraps {
            snippet.push_str("</g>");
        }
        snippet.push_str("</svg>");

        let opts = resvg::usvg::Options::default();
        let Ok(tree) = resvg::usvg::Tree::from_str(&snippet, &opts) else {
            return Ok(());
        };
        let bbox = tree.root().abs_stroke_bounding_box();
        if bbox.width() <= 0.5 || bbox.height() <= 0.5 {
            return Ok(());
        }
        // Small safety margin for stroke caps/joins/glows, clamped to canvas.
        let margin = 2.0_f32;
        let x0 = (bbox.x() - margin).max(self.vb_x);
        let y0 = (bbox.y() - margin).max(self.vb_y);
        let x1 = (bbox.right() + margin).min(self.vb_x + self.vb_w);
        let y1 = (bbox.bottom() + margin).min(self.vb_y + self.vb_h);
        let bw = x1 - x0;
        let bh = y1 - y0;
        if bw <= 0.5 || bh <= 0.5 {
            return Ok(());
        }

        let scale_w = (MAX_RASTER_W as f32 / bw).min(RASTER_SCALE);
        let scale_h = (MAX_RASTER_H as f32 / bh).min(RASTER_SCALE);
        let scale = scale_w.min(scale_h).max(0.5);
        let pw = (bw * scale).ceil().clamp(2.0, MAX_RASTER_W as f32) as u32;
        let ph = (bh * scale).ceil().clamp(2.0, MAX_RASTER_H as f32) as u32;

        let Some(mut pixmap) = resvg::tiny_skia::Pixmap::new(pw, ph) else {
            return Ok(());
        };
        let render_tx = resvg::tiny_skia::Transform::from_scale(scale, scale)
            .pre_translate(-x0, -y0);
        resvg::render(&tree, render_tx, &mut pixmap.as_mut());
        let png_bytes = pixmap.encode_png().context("encode rasterized SVG vector to PNG")?;

        self.slide.shapes.push(PptShape {
            index: None,
            name: shape_name(node, fallback_name),
            text: String::new(),
            xywh: self.norm_xywh(x0, y0, bw, bh),
            size: 12.0,
            align: PptAlign::Center,
            valign: PptVAlign::Middle,
            fg: 0x172f47,
            fill: None,
            stroke: None,
            stroke_width_pt: 0.0,
            bold: false,
            italic: false,
            underline: false,
            visual: PptVisual::Image {
                bytes: Arc::from(png_bytes),
                ext: "png".to_owned(),
            },
            text_box: false,
            title: false,
            bullets: false,
        });
        self.stats.rasterized_vectors += 1;
        Ok(())
    }
}

fn strip_bom_and_doctype(svg: &str) -> &str {
    let mut s = svg.trim().trim_start_matches('\u{feff}').trim();
    // Strip optional XML declaration / DOCTYPE preamble cleanly before <svg
    if let Some(pos) = s.find("<svg") {
        s = &s[pos..];
    }
    s
}

fn parse_viewbox(root: Node<'_, '_>) -> (f32, f32, f32, f32) {
    if let Some(vb) = root.attribute("viewBox").or_else(|| root.attribute("viewbox")) {
        let nums: Vec<f32> = vb
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();
        if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
            return (nums[0], nums[1], nums[2], nums[3]);
        }
    }
    let w = parse_len(root.attribute("width"), DEFAULT_VB_W).unwrap_or(DEFAULT_VB_W);
    let h = parse_len(root.attribute("height"), DEFAULT_VB_H).unwrap_or(DEFAULT_VB_H);
    (0.0, 0.0, w.max(1.0), h.max(1.0))
}

fn parse_len(raw: Option<&str>, basis: f32) -> Option<f32> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(pct) = s.strip_suffix('%') {
        return pct.trim().parse::<f32>().ok().map(|v| basis * v / 100.0);
    }
    let stripped = s
        .strip_suffix("px")
        .or_else(|| s.strip_suffix("pt"))
        .unwrap_or(s);
    let mult = if s.ends_with("pt") { 4.0 / 3.0 } else { 1.0 };
    stripped.trim().parse::<f32>().ok().map(|v| v * mult)
}

fn parse_inline_style(style_attr: Option<&str>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(raw) = style_attr else {
        return map;
    };
    for decl in raw.split(';') {
        if let Some((k, v)) = decl.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_owned();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key, val);
            }
        }
    }
    map
}

fn attr_or_style<'a>(node: Node<'a, 'a>, style_map: &'a HashMap<String, String>, name: &str) -> Option<&'a str> {
    style_map
        .get(name)
        .map(String::as_str)
        .or_else(|| node.attribute(name))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn apply_node_style(base: &StyleState, node: Node<'_, '_>) -> StyleState {
    let mut s = base.clone();
    let map = parse_inline_style(node.attribute("style"));

    if let Some(fill) = attr_or_style(node, &map, "fill") {
        s.fill = parse_paint(fill);
    }
    if let Some(stroke) = attr_or_style(node, &map, "stroke") {
        s.stroke = parse_paint(stroke);
    }
    if let Some(sw) = attr_or_style(node, &map, "stroke-width").and_then(|v| parse_len(Some(v), 1.0)) {
        s.stroke_width = sw;
    }
    if let Some(op) = attr_or_style(node, &map, "opacity").and_then(|v| v.parse::<f32>().ok()) {
        s.opacity *= op.clamp(0.0, 1.0);
    }
    if let Some(op) = attr_or_style(node, &map, "fill-opacity").and_then(|v| v.parse::<f32>().ok()) {
        s.fill_opacity = op.clamp(0.0, 1.0);
    }
    if let Some(op) = attr_or_style(node, &map, "stroke-opacity").and_then(|v| v.parse::<f32>().ok()) {
        s.stroke_opacity = op.clamp(0.0, 1.0);
    }
    if let Some(fs) = attr_or_style(node, &map, "font-size").and_then(|v| parse_len(Some(v), 16.0)) {
        s.font_size = fs;
    }
    if let Some(fw) = attr_or_style(node, &map, "font-weight") {
        s.bold = matches!(fw.to_ascii_lowercase().as_str(), "bold" | "bolder")
            || fw.parse::<u16>().is_ok_and(|n| n >= 600);
    }
    if let Some(fst) = attr_or_style(node, &map, "font-style") {
        s.italic = matches!(fst.to_ascii_lowercase().as_str(), "italic" | "oblique");
    }
    if let Some(td) = attr_or_style(node, &map, "text-decoration") {
        s.underline = td.to_ascii_lowercase().contains("underline");
    }
    if let Some(anchor) = attr_or_style(node, &map, "text-anchor") {
        s.align = match anchor.to_ascii_lowercase().as_str() {
            "middle" => PptAlign::Center,
            "end" => PptAlign::Right,
            _ => PptAlign::Left,
        };
    }
    if let Some(db) = attr_or_style(node, &map, "dominant-baseline") {
        s.valign = match db.to_ascii_lowercase().as_str() {
            "middle" | "central" => PptVAlign::Middle,
            "hanging" | "text-before-edge" => PptVAlign::Top,
            _ => PptVAlign::Top,
        };
    }
    if let Some(da) = attr_or_style(node, &map, "stroke-dasharray")
        && !da.eq_ignore_ascii_case("none")
    {
        s.dashed = true;
    }
    if attr_or_style(node, &map, "marker-end").is_some()
        || attr_or_style(node, &map, "marker-start").is_some()
        || attr_or_style(node, &map, "marker-mid").is_some()
    {
        s.has_marker = true;
    }
    if attr_or_style(node, &map, "filter").is_some()
        || attr_or_style(node, &map, "clip-path").is_some()
        || attr_or_style(node, &map, "mask").is_some()
    {
        s.has_effect = true;
    }
    s
}

fn parse_paint(raw: &str) -> Paint {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("transparent") {
        return Paint::None;
    }
    if s.starts_with("url(") || s.starts_with("URL(") {
        return Paint::Url;
    }
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 3 {
            let b = hex.as_bytes();
            let expand = |c: u8| -> Option<u32> {
                let d = (c as char).to_digit(16)?;
                Some(d * 17)
            };
            if let (Some(r), Some(g), Some(bl)) = (expand(b[0]), expand(b[1]), expand(b[2])) {
                return Paint::Solid {
                    rgb: (r << 16) | (g << 8) | bl,
                    alpha: 1.0,
                };
            }
        } else if hex.len() == 6
            && let Ok(rgb) = u32::from_str_radix(hex, 16)
        {
            return Paint::Solid { rgb, alpha: 1.0 };
        } else if hex.len() == 8
            && let Ok(rgba) = u32::from_str_radix(hex, 16)
        {
            return Paint::Solid {
                rgb: rgba >> 8,
                alpha: ((rgba & 0xff) as f32) / 255.0,
            };
        }
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|v| v.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner
            .split(|c: char| c == ',' || c == '/' || c.is_ascii_whitespace())
            .filter(|t| !t.is_empty())
            .collect();
        if parts.len() >= 3
            && let (Ok(r), Ok(g), Ok(b)) = (
                parts[0].parse::<f32>(),
                parts[1].parse::<f32>(),
                parts[2].parse::<f32>(),
            )
        {
            let a = parts
                .get(3)
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            let rgb = ((r.clamp(0.0, 255.0) as u32) << 16)
                | ((g.clamp(0.0, 255.0) as u32) << 8)
                | (b.clamp(0.0, 255.0) as u32);
            return Paint::Solid { rgb, alpha: a };
        }
    }
    let named = match lower.as_str() {
        "white" => Some(0xffffff),
        "black" => Some(0x000000),
        "gray" | "grey" => Some(0x808080),
        "silver" => Some(0xc0c0c0),
        "red" => Some(0xff0000),
        "green" => Some(0x008000),
        "blue" => Some(0x0000ff),
        "yellow" => Some(0xffff00),
        "orange" => Some(0xffa500),
        "purple" => Some(0x800080),
        "teal" => Some(0x008080),
        "navy" => Some(0x000080),
        "cyan" | "aqua" => Some(0x00ffff),
        _ => None,
    };
    named
        .map(|rgb| Paint::Solid { rgb, alpha: 1.0 })
        .unwrap_or(Paint::None)
}

fn solid_rgb(paint: &Paint) -> Option<u32> {
    match paint {
        Paint::Solid { rgb, alpha } if *alpha > 0.01 => Some(*rgb),
        _ => None,
    }
}

fn is_translucent(style: &StyleState) -> bool {
    if style.opacity < 0.98 {
        return true;
    }
    if let Paint::Solid { alpha, .. } = style.fill
        && (alpha * style.fill_opacity) < 0.98
    {
        return true;
    }
    if let Paint::Solid { alpha, .. } = style.stroke
        && (alpha * style.stroke_opacity) < 0.98
    {
        return true;
    }
    false
}

fn is_hidden(node: Node<'_, '_>) -> bool {
    if node.attribute("display").is_some_and(|v| v.trim().eq_ignore_ascii_case("none")) {
        return true;
    }
    if node.attribute("visibility").is_some_and(|v| v.trim().eq_ignore_ascii_case("hidden")) {
        return true;
    }
    let map = parse_inline_style(node.attribute("style"));
    map.get("display").is_some_and(|v| v.eq_ignore_ascii_case("none"))
        || map.get("visibility").is_some_and(|v| v.eq_ignore_ascii_case("hidden"))
}

fn parse_transform(raw: Option<&str>) -> Transform2D {
    let mut tx = Transform2D::default();
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return tx;
    };
    let mut rest = raw;
    while let Some(open) = rest.find('(') {
        let func = rest[..open].trim().rsplit(|c: char| c.is_ascii_whitespace() || c == ',').next().unwrap_or("").to_ascii_lowercase();
        let Some(close_rel) = rest[open + 1..].find(')') else {
            tx.complex = true;
            break;
        };
        let args_str = &rest[open + 1..open + 1 + close_rel];
        let nums: Vec<f32> = args_str
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();
        match func.as_str() {
            "translate" => {
                let dx = nums.first().copied().unwrap_or(0.0);
                let dy = nums.get(1).copied().unwrap_or(0.0);
                tx = tx.compose(&Transform2D {
                    tx: dx,
                    ty: dy,
                    ..Transform2D::default()
                });
            }
            "scale" => {
                let sx = nums.first().copied().unwrap_or(1.0);
                let sy = nums.get(1).copied().unwrap_or(sx);
                tx = tx.compose(&Transform2D {
                    sx,
                    sy,
                    ..Transform2D::default()
                });
            }
            "rotate" => {
                let deg = nums.first().copied().unwrap_or(0.0);
                if deg.abs() > 0.1 {
                    tx.complex = true;
                }
            }
            "matrix" | "skewx" | "skewy" => {
                tx.complex = true;
            }
            _ => {}
        }
        rest = &rest[open + 1 + close_rel + 1..];
    }
    tx
}

fn contains_tag(node: Node<'_, '_>, tag: &str) -> bool {
    node.descendants()
        .any(|d| d.is_element() && d.tag_name().name().eq_ignore_ascii_case(tag))
}

fn is_pure_vector_icon_group(node: Node<'_, '_>) -> bool {
    let mut has_path_like = false;
    let mut child_count = 0usize;
    for d in node.descendants().filter(|d| d.is_element() && *d != node) {
        child_count += 1;
        match d.tag_name().name() {
            "path" | "polygon" | "polyline" | "use" => has_path_like = true,
            "text" | "image" => return false,
            _ => {}
        }
    }
    has_path_like && child_count >= 2 && child_count <= 48
}

fn opening_tag_snippet(raw: &str, node: Node<'_, '_>) -> String {
    let range = node.range();
    let slice = &raw[range];
    let mut quote = None;
    for (i, c) in slice.char_indices() {
        match (c, quote) {
            (c, Some(q)) if c == q => quote = None,
            ('\'' | '"', None) => quote = Some(c),
            ('>', None) => {
                let tag = &slice[..=i];
                if let Some(inner) = tag.strip_prefix("<svg") {
                    return format!("<g{inner}");
                }
                return tag.to_owned();
            }
            _ => {}
        }
    }
    "<g>".to_owned()
}

fn shape_name(node: Node<'_, '_>, fallback: &str) -> String {
    node.attribute("id")
        .or_else(|| node.attribute("data-name"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

fn extract_text_lines(node: Node<'_, '_>, base: &StyleState) -> (Vec<String>, StyleState) {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut style = base.clone();
    let mut has_tspan = false;

    for child in node.children() {
        if child.is_text() {
            let chunk = normalize_svg_text(child.text().unwrap_or(""));
            if !chunk.is_empty() {
                current.push_str(&chunk);
            }
        } else if child.is_element() && child.tag_name().name().eq_ignore_ascii_case("tspan") {
            let tspan_text = normalize_svg_text(&collect_plain_text(child));
            if tspan_text.is_empty() {
                continue;
            }
            if !has_tspan {
                style = apply_node_style(base, child);
            }
            let starts_new_line = has_tspan
                && (child.attribute("dy").and_then(|v| parse_len(Some(v), style.font_size)).is_some_and(|d| d.abs() > 1.0)
                    || child.attribute("y").is_some());
            if starts_new_line && !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current.push_str(&tspan_text);
            has_tspan = true;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    (lines, style)
}

fn collect_plain_text(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    for d in node.descendants() {
        if d.is_text() {
            out.push_str(d.text().unwrap_or(""));
        }
    }
    out
}

fn normalize_svg_text(raw: &str) -> String {
    let collapsed: Vec<&str> = raw.split_whitespace().collect();
    collapsed.join(" ")
}

fn estimate_line_width_px(line: &str, fs_px: f32, bold: bool) -> f32 {
    let bold_factor = if bold { 1.07 } else { 1.0 };
    let mut units = 0.0_f32;
    for ch in line.chars() {
        let w = if ch.is_ascii() {
            if ch.is_ascii_uppercase() || matches!(ch, 'W' | 'M' | '%' | '@' | '&') {
                0.70
            } else if matches!(ch, 'i' | 'l' | 'I' | '.' | ',' | ':' | ';' | '!' | '|' | ' ') {
                0.36
            } else {
                0.58
            }
        } else {
            // CJK / full-width punctuation
            1.05
        };
        units += w;
    }
    units * fs_px * bold_factor
}

fn decode_data_uri_image(rest: &str) -> Result<(Vec<u8>, String)> {
    let (meta, payload) = rest
        .split_once(',')
        .context("invalid data: URI in SVG <image>")?;
    ensure!(
        meta.to_ascii_lowercase().contains(";base64"),
        "only base64 data: URIs are supported in SVG <image>"
    );
    let mime = meta.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let ext = match mime.as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        "image/png" => "png",
        other => bail!("unsupported SVG <image> data URI MIME: {other}"),
    };
    let compact: String = payload.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(compact)
        .context("decode base64 SVG <image>")?;
    Ok((bytes, ext.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_rich_architecture_svg_into_native_editable_shapes_and_raster_icons() {
        let svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1280 720">
  <defs>
    <linearGradient id="heroGrad" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#087164"/>
      <stop offset="100%" stop-color="#0F172A"/>
    </linearGradient>
  </defs>
  <rect width="1280" height="720" fill="#F8FAFC" />
  <rect x="0" y="0" width="8" height="720" fill="#2E5C8E" />
  <text x="60" y="75" font-size="28" font-weight="bold" fill="#1E293B">核心架构</text>
  <text x="60" y="105" font-size="16" fill="#64748B">
    Core Architecture
  </text>
  <line x1="60" y1="125" x2="500" y2="125" stroke="#E5E7EB" stroke-width="2" />
  <rect x="60" y="150" width="275" height="460" rx="12" fill="#FFFFFF" stroke="#E5E7EB" stroke-width="1" />
  <rect x="60" y="150" width="275" height="8" rx="4" fill="url(#heroGrad)" />
  <circle cx="197" cy="240" r="32" fill="#EBF4FF" />
  <path d="M185 240 L197 224 L209 240 Z" fill="#2E5C8E" />
  <text x="197" y="310" font-size="20" font-weight="600" fill="#1E293B" text-anchor="middle">LLM 推理核心</text>
  <text x="90" y="400" font-size="14" fill="#6B7280">
    <tspan x="90" dy="0">• 选择适合任务的模型</tspan>
    <tspan x="90" dy="28">• 控制输出格式与长度</tspan>
  </text>
</svg>
"##;
        let (slide, stats) = parse_svg_slide(svg, |_| bail!("unexpected external image")).unwrap();
        assert_eq!(slide.background, 0xF8FAFC);
        assert_eq!(stats.editable_text_shapes, 4);
        assert!(stats.native_shapes >= 4); // left accent bar, divider line, card roundRect, icon circle
        assert!(stats.rasterized_vectors >= 2); // gradient bar + vector path triangle

        // Title is native editable text with accurate pt size (28px * 0.75 = 21pt)
        let title = slide
            .shapes
            .iter()
            .find(|s| s.text == "核心架构")
            .expect("native editable title");
        assert!(title.text_box);
        assert!(title.title);
        assert!(title.bold);
        assert!((title.size - 21.0).abs() < 0.2);

        // Multi-line tspan collapsed cleanly with newline
        let bullets = slide
            .shapes
            .iter()
            .find(|s| s.text.contains("选择适合任务的模型"))
            .expect("native tspan text");
        assert_eq!(bullets.text, "• 选择适合任务的模型\n• 控制输出格式与长度");

        // Rasterized vectors produced real PNG bytes
        let pngs: Vec<_> = slide
            .shapes
            .iter()
            .filter_map(|s| match &s.visual {
                PptVisual::Image { bytes, ext } => Some((bytes, ext)),
                _ => None,
            })
            .collect();
        assert_eq!(pngs.len(), 2);
        for (bytes, ext) in pngs {
            assert_eq!(ext, "png");
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
    }
}
