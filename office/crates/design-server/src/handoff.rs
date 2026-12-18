//! Google Stitch & Lanhu Phase-2 Handoff Engine:
//! - Multi-unit conversion (`px`, `rem`, `rpx`, `dp`)
//! - Global Design Token extraction (`DesignTokensSummary` + CSS custom properties)
//! - Google Stitch `DESIGN.md` generation & parsing
//! - Semantic Layout Inference & Full-Screen Codegen (`HTML+Tailwind`, `React TSX`, `Rust Iced`)
//! - One-click Light ↔ Dark UI theme variant transformer

use crate::model::{DesignDocument, DesignNode, NodeKind, Paint, Rgba8, TextAlign};
use crate::prototype::UiScreen;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffUnit {
    #[default]
    Px,
    Rem,
    Rpx,
    Dp,
}

impl HandoffUnit {
    pub const ALL: [Self; 4] = [Self::Px, Self::Rem, Self::Rpx, Self::Dp];

    pub fn label(self) -> &'static str {
        match self {
            Self::Px => "px",
            Self::Rem => "rem",
            Self::Rpx => "rpx",
            Self::Dp => "dp",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "px" => Some(Self::Px),
            "rem" => Some(Self::Rem),
            "rpx" => Some(Self::Rpx),
            "dp" | "pt" => Some(Self::Dp),
            _ => None,
        }
    }

    /// Format a pixel length `px` into the target unit given the enclosing screen width
    /// (`rpx` normalizes to a 750rpx design grid; `rem` uses 16px root font size).
    pub fn format_len(self, px: f32, screen_width: f32) -> String {
        match self {
            Self::Px => format_clean(px, "px"),
            Self::Dp => format_clean(px, "dp"),
            Self::Rem => {
                let rem = px / 16.0;
                let s = format!("{rem:.3}");
                let trimmed = s.trim_end_matches('0').trim_end_matches('.');
                format!("{trimmed}rem")
            }
            Self::Rpx => {
                let base = screen_width.clamp(320.0, 1440.0);
                let rpx = px * (750.0 / base);
                format_clean(rpx, "rpx")
            }
        }
    }
}

fn format_clean(v: f32, suffix: &str) -> String {
    let r = v.round();
    if (v - r).abs() < 0.05 {
        format!("{}{suffix}", r as i32)
    } else {
        format!("{v:.1}{suffix}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticCodeTarget {
    #[default]
    HtmlTailwind,
    ReactTailwind,
    RustIced,
}

impl SemanticCodeTarget {
    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "html" | "html_tailwind" | "tailwind" => Some(Self::HtmlTailwind),
            "react" | "tsx" | "jsx" | "react_tailwind" => Some(Self::ReactTailwind),
            "iced" | "rust" | "rust_iced" => Some(Self::RustIced),
            _ => None,
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::HtmlTailwind => "html",
            Self::ReactTailwind => "tsx",
            Self::RustIced => "rs",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorToken {
    pub role: String,
    pub hex: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypographyToken {
    pub role: String,
    pub size_px: f32,
    pub bold: bool,
    pub sample: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignTokensSummary {
    pub colors: Vec<ColorToken>,
    pub typography: Vec<TypographyToken>,
    pub radii_px: Vec<i32>,
    pub screen_count: usize,
}

/// Extract global Lanhu/Stitch design tokens (deduplicated colors, typography scale, corner radii)
/// across all visible layers and screens in a document.
pub fn extract_design_tokens(doc: &DesignDocument) -> DesignTokensSummary {
    let mut color_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut typo_map: BTreeMap<(i32, bool), String> = BTreeMap::new();
    let mut radii_set: std::collections::BTreeSet<i32> = std::collections::BTreeSet::new();

    for scr in doc.effective_screens() {
        *color_counts.entry(scr.background.to_hex()).or_insert(0) += 1;
    }

    fn record_paint(color_counts: &mut BTreeMap<String, usize>, paint: &Paint) {
        match paint {
            Paint::Solid { color } => {
                *color_counts.entry(color.to_hex()).or_insert(0) += 1;
            }
            Paint::LinearGradient { from, to, .. } => {
                *color_counts.entry(from.to_hex()).or_insert(0) += 1;
                *color_counts.entry(to.to_hex()).or_insert(0) += 1;
            }
            Paint::MultiLinearGradient { stops, .. } | Paint::RadialGradient { stops, .. } => {
                for s in stops {
                    *color_counts.entry(s.color.to_hex()).or_insert(0) += 1;
                }
            }
            Paint::None => {}
        }
    }

    for node in &doc.layers {
        if !node.visible {
            continue;
        }
        match &node.kind {
            NodeKind::Rect { radius, fill, stroke, .. } => {
                let r = radius.round() as i32;
                if r > 0 {
                    radii_set.insert(r);
                }
                record_paint(&mut color_counts, fill);
                if let Some(st) = stroke {
                    *color_counts.entry(st.color.to_hex()).or_insert(0) += 1;
                }
            }
            NodeKind::Ellipse { fill, stroke, .. } | NodeKind::Path { fill, stroke, .. } => {
                record_paint(&mut color_counts, fill);
                if let Some(st) = stroke {
                    *color_counts.entry(st.color.to_hex()).or_insert(0) += 1;
                }
            }
            NodeKind::Text { content, font_size, bold, color, .. } => {
                *color_counts.entry(color.to_hex()).or_insert(0) += 1;
                typo_map
                    .entry((font_size.round() as i32, *bold))
                    .or_insert_with(|| content.chars().take(18).collect());
            }
            NodeKind::Line { stroke, .. } => {
                *color_counts.entry(stroke.color.to_hex()).or_insert(0) += 1;
            }
            NodeKind::Raster { .. } | NodeKind::Image { .. } => {}
        }
    }

    let mut color_vec: Vec<(String, usize)> = color_counts.into_iter().collect();
    color_vec.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let colors: Vec<ColorToken> = color_vec
        .into_iter()
        .take(12)
        .enumerate()
        .map(|(i, (hex, count))| {
            let role = classify_color_role(&hex, i);
            ColorToken { role, hex, count }
        })
        .collect();

    let mut typo_entries: Vec<((i32, bool), String)> = typo_map.into_iter().collect();
    typo_entries.sort_by(|a, b| b.0.0.cmp(&a.0.0).then_with(|| b.0.1.cmp(&a.0.1)));
    let typography: Vec<TypographyToken> = typo_entries
        .into_iter()
        .enumerate()
        .map(|(i, ((sz, bold), sample))| {
            let role = match (i, sz) {
                (_, s) if s >= 24 => "Heading / Display",
                (_, s) if s >= 18 => "Title / Section",
                (_, s) if s >= 15 => "Subtitle / CTA",
                (_, s) if s >= 13 => "Body",
                _ => "Caption / Meta",
            }
            .to_string();
            TypographyToken {
                role,
                size_px: sz as f32,
                bold,
                sample,
            }
        })
        .collect();

    DesignTokensSummary {
        colors,
        typography,
        radii_px: radii_set.into_iter().collect(),
        screen_count: doc.effective_screens().len(),
    }
}

fn classify_color_role(hex: &str, index: usize) -> String {
    let Some(c) = Rgba8::from_hex(hex) else {
        return format!("token-{index}");
    };
    let max = c.r.max(c.g).max(c.b) as f32;
    let min = c.r.min(c.g).min(c.b) as f32;
    let luma = (0.299 * c.r as f32 + 0.587 * c.g as f32 + 0.114 * c.b as f32) / 255.0;
    let chroma = (max - min) / 255.0;
    let sat = if max > 1.0 { (max - min) / max } else { 0.0 };
    if chroma > 0.22 && sat > 0.35 {
        format!("brand-accent-{}", index + 1)
    } else if luma > 0.92 {
        format!("surface-light-{}", index + 1)
    } else if luma > 0.72 {
        format!("border-muted-{}", index + 1)
    } else if luma < 0.25 {
        format!("ink-primary-{}", index + 1)
    } else {
        format!("ink-secondary-{}", index + 1)
    }
}

/// Generate a copy-ready CSS Custom Properties (`:root { ... }`) token sheet.
pub fn generate_css_tokens(tokens: &DesignTokensSummary, unit: HandoffUnit, screen_width: f32) -> String {
    let mut out = String::from("/* QuickAgent Design Tokens (Lanhu / Stitch) */\n:root {\n");
    for c in &tokens.colors {
        out.push_str(&format!("  --{}: {};\n", c.role, c.hex));
    }
    if !tokens.radii_px.is_empty() {
        out.push('\n');
        for (i, r) in tokens.radii_px.iter().enumerate() {
            out.push_str(&format!(
                "  --radius-{}: {};\n",
                i + 1,
                unit.format_len(*r as f32, screen_width)
            ));
        }
    }
    if !tokens.typography.is_empty() {
        out.push('\n');
        for (i, t) in tokens.typography.iter().enumerate() {
            out.push_str(&format!(
                "  --font-size-{}: {}; /* {} */\n",
                i + 1,
                unit.format_len(t.size_px, screen_width),
                t.role
            ));
        }
    }
    out.push_str("}\n");
    out
}

/// Generate a Google Stitch–compatible `DESIGN.md` design system specification from the document.
pub fn generate_design_md(doc: &DesignDocument) -> String {
    let tokens = extract_design_tokens(doc);
    let screens = doc.effective_screens();
    let mut md = format!("# DESIGN.md — {}\n\n", doc.artboard.name);
    md.push_str("> Auto-generated by QuickAgent Design Studio (Google Stitch–compatible design system lock).\n");
    md.push_str("> Keep all new screens aligned to these exact colors, typography, radii, and elevation rules.\n\n");

    md.push_str("## 1. Color Palette\n\n| Token | Hex | Usage Count |\n|---|---|---|\n");
    for c in &tokens.colors {
        md.push_str(&format!("| `--{}` | `{}` | {} |\n", c.role, c.hex, c.count));
    }

    md.push_str("\n## 2. Typography Scale\n\n| Role | Size | Weight | Sample |\n|---|---|---|---|\n");
    for t in &tokens.typography {
        md.push_str(&format!(
            "| {} | `{:.0}px` | `{}` | {} |\n",
            t.role,
            t.size_px,
            if t.bold { "600 Bold" } else { "400 Regular" },
            t.sample.replace('|', "\\|")
        ));
    }

    md.push_str("\n## 3. Corner Radii\n\n");
    if tokens.radii_px.is_empty() {
        md.push_str("- Default: `8px`, `12px`, `16px`\n");
    } else {
        let list: Vec<String> = tokens.radii_px.iter().map(|r| format!("`{r}px`")).collect();
        md.push_str(&format!("- Active radii: {}\n", list.join(", ")));
    }

    md.push_str("\n## 4. Screens & Navigation Flow\n\n");
    for s in &screens {
        md.push_str(&format!(
            "- **{}** (`{}` · `{}×{}` · bg `{}`): {}\n",
            s.name,
            s.id,
            s.width.round() as i32,
            s.height.round() as i32,
            s.background.to_hex(),
            if s.description.is_empty() { "UI 页面" } else { s.description.as_str() }
        ));
    }

    if !doc.links.is_empty() {
        md.push_str("\n### Interactive Links\n");
        for l in &doc.links {
            let src = doc
                .find_node(&l.source_layer_id)
                .map(|n| n.name.as_str())
                .unwrap_or(&l.source_layer_id);
            md.push_str(&format!(
                "- `{src}` → `{}` ({}, transition: `{}`)\n",
                l.target_screen_id,
                if l.label.is_empty() { "click" } else { l.label.as_str() },
                l.transition
            ));
        }
    }

    if !doc.annotations.is_empty() {
        md.push_str("\n## 5. PRD Annotations\n\n");
        for a in &doc.annotations {
            md.push_str(&format!("{}. **{}**: {}\n", a.number, a.title, a.body));
        }
    }

    md
}

/// Google Stitch–style one-click Light ↔ Dark UI theme variant transformer.
/// Preserves brand/accent colors while cleanly inverting surfaces, borders, and body ink.
pub fn apply_theme_variant(doc: &mut DesignDocument, dark: bool) {
    let map_color = |c: Rgba8| -> Rgba8 {
        let max = c.r.max(c.g).max(c.b) as f32;
        let min = c.r.min(c.g).min(c.b) as f32;
        let chroma = (max - min) / 255.0;
        let sat = if max > 1.0 { (max - min) / max } else { 0.0 };
        // Keep brand / accent hues vibrant across both light and dark modes,
        // while still inverting cool neutral slates (e.g. #0F172A, #334155).
        if chroma > 0.22 && sat > 0.32 {
            return c;
        }
        let luma = (0.299 * c.r as f32 + 0.587 * c.g as f32 + 0.114 * c.b as f32) / 255.0;
        if dark {
            if luma > 0.992 {
                Rgba8::new(0x1E, 0x29, 0x3B, c.a) // Pure card white -> Slate 800
            } else if luma > 0.90 {
                Rgba8::new(0x0F, 0x17, 0x2A, c.a) // Off-white canvas bg -> Slate 900
            } else if luma > 0.78 {
                Rgba8::new(0x33, 0x41, 0x55, c.a) // Border/pill -> Slate 700
            } else if luma < 0.22 {
                Rgba8::new(0xF1, 0xF5, 0xF9, c.a) // Primary ink -> Slate 100 (distinct from #FFFFFF button text)
            } else if luma < 0.42 {
                Rgba8::new(0xCB, 0xD5, 0xE1, c.a) // Secondary ink -> Slate 300
            } else {
                Rgba8::new(0x94, 0xA3, 0xB8, c.a) // Muted ink -> Slate 400
            }
        } else if luma < 0.13 {
            Rgba8::new(0xF8, 0xFA, 0xFC, c.a) // Slate 900 -> Canvas light
        } else if luma < 0.22 {
            Rgba8::new(0xFF, 0xFF, 0xFF, c.a) // Slate 800 -> Card white
        } else if luma < 0.34 {
            Rgba8::new(0xE2, 0xE8, 0xF0, c.a) // Slate 700 -> Border light
        } else if luma > 0.88 {
            Rgba8::new(0x0F, 0x17, 0x2A, c.a) // Light ink -> Primary dark ink
        } else if luma > 0.70 {
            Rgba8::new(0x33, 0x41, 0x55, c.a) // Slate 300 -> Secondary dark ink
        } else {
            Rgba8::new(0x64, 0x74, 0x8B, c.a) // Muted ink
        }
    };

    let map_paint = |paint: &mut Paint| {
        if let Paint::Solid { color } = paint {
            *color = map_color(*color);
        }
    };

    doc.artboard.background = map_color(doc.artboard.background);
    for s in &mut doc.screens {
        s.background = map_color(s.background);
    }
    for node in &mut doc.layers {
        match &mut node.kind {
            NodeKind::Rect { fill, stroke, .. }
            | NodeKind::Ellipse { fill, stroke, .. }
            | NodeKind::Path { fill, stroke, .. } => {
                map_paint(fill);
                if let Some(st) = stroke {
                    st.color = map_color(st.color);
                }
            }
            NodeKind::Text { color, .. } => {
                // Keep pure white text (#FFFFFF) on dark/vibrant CTA buttons white!
                let is_white_on_button = color.r >= 252 && color.g >= 252 && color.b >= 252;
                if !is_white_on_button {
                    *color = map_color(*color);
                }
            }
            NodeKind::Line { stroke, .. } => {
                stroke.color = map_color(stroke.color);
            }
            NodeKind::Raster { .. } | NodeKind::Image { .. } => {}
        }
        if let Some(sh) = &mut node.shadow {
            sh.color = if dark {
                Rgba8::new(0, 0, 0, 110)
            } else {
                Rgba8::new(15, 23, 42, 28)
            };
        }
    }
}

/// Infer a semantic Flexbox layout tree for a `UiScreen` and generate clean, maintainable
/// HTML+Tailwind, React TSX, or Rust `iced` component code.
pub fn generate_semantic_screen_code(
    doc: &DesignDocument,
    screen: &UiScreen,
    target: SemanticCodeTarget,
) -> String {
    // Collect visible layers whose centers fall inside `screen`.
    let screen_nodes: Vec<&DesignNode> = doc
        .layers
        .iter()
        .filter(|n| {
            if !n.visible {
                return false;
            }
            let [x, y, w, h] = n.bounds();
            screen.contains_point(x + w * 0.5, y + h * 0.5)
        })
        .collect();

    // Build parent -> children containment map (smallest enclosing container Rect wins).
    let mut parent_of: Vec<Option<usize>> = vec![None; screen_nodes.len()];
    for (i, child) in screen_nodes.iter().enumerate() {
        let cb = child.bounds();
        let mut best_parent: Option<(usize, f32)> = None;
        for (j, cand) in screen_nodes.iter().enumerate() {
            if i == j || !matches!(cand.kind, NodeKind::Rect { .. }) {
                continue;
            }
            let pb = cand.bounds();
            let encloses = cb[0] >= pb[0] - 4.0
                && cb[1] >= pb[1] - 4.0
                && cb[0] + cb[2] <= pb[0] + pb[2] + 4.0
                && cb[1] + cb[3] <= pb[1] + pb[3] + 4.0;
            let area_p = pb[2] * pb[3];
            let area_c = cb[2] * cb[3];
            if encloses && area_p > area_c * 1.05 {
                if best_parent.is_none_or(|(_, best_a)| area_p < best_a) {
                    best_parent = Some((j, area_p));
                }
            }
        }
        parent_of[i] = best_parent.map(|(j, _)| j);
    }

    let mut children_map: Vec<Vec<usize>> = vec![Vec::new(); screen_nodes.len()];
    let mut roots: Vec<usize> = Vec::new();
    for (i, p) in parent_of.iter().enumerate() {
        if let Some(pi) = p {
            children_map[*pi].push(i);
        } else {
            roots.push(i);
        }
    }
    roots.sort_by(|&a, &b| {
        let ba = screen_nodes[a].bounds();
        let bb = screen_nodes[b].bounds();
        ba[1].total_cmp(&bb[1]).then_with(|| ba[0].total_cmp(&bb[0]))
    });
    for list in &mut children_map {
        list.sort_by(|&a, &b| {
            let ba = screen_nodes[a].bounds();
            let bb = screen_nodes[b].bounds();
            ba[1].total_cmp(&bb[1]).then_with(|| ba[0].total_cmp(&bb[0]))
        });
    }

    // Group roots sharing nearly identical Y coordinates into horizontal flex rows!
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for idx in roots {
        let b = screen_nodes[idx].bounds();
        let cy = b[1] + b[3] * 0.5;
        if let Some(last_row) = rows.last_mut() {
            let lb = screen_nodes[last_row[0]].bounds();
            let lcy = lb[1] + lb[3] * 0.5;
            if (cy - lcy).abs() <= 18.0 && (b[0] >= lb[0] + lb[2] - 8.0 || lb[0] >= b[0] + b[2] - 8.0) {
                last_row.push(idx);
                last_row.sort_by(|&a, &b| screen_nodes[a].bounds()[0].total_cmp(&screen_nodes[b].bounds()[0]));
                continue;
            }
        }
        rows.push(vec![idx]);
    }

    match target {
        SemanticCodeTarget::RustIced => emit_semantic_iced(screen, &screen_nodes, &rows, &children_map),
        SemanticCodeTarget::ReactTailwind => {
            emit_semantic_web(doc, screen, &screen_nodes, &rows, &children_map, true)
        }
        SemanticCodeTarget::HtmlTailwind => {
            emit_semantic_web(doc, screen, &screen_nodes, &rows, &children_map, false)
        }
    }
}

fn tw_bg_and_border(node: &DesignNode) -> String {
    let mut cls = Vec::new();
    match &node.kind {
        NodeKind::Rect { radius, fill, stroke, .. } => {
            if *radius > 0.5 {
                cls.push(format!("rounded-[{}px]", radius.round() as i32));
            }
            match fill {
                Paint::Solid { color } => cls.push(format!("bg-[{}]", color.to_hex())),
                Paint::LinearGradient { from, to, .. } => {
                    cls.push(format!("bg-gradient-to-br from-[{}] to-[{}]", from.to_hex(), to.to_hex()));
                }
                Paint::MultiLinearGradient { stops, .. } | Paint::RadialGradient { stops, .. } => {
                    if let (Some(f), Some(l)) = (stops.first(), stops.last()) {
                        cls.push(format!("bg-gradient-to-br from-[{}] to-[{}]", f.color.to_hex(), l.color.to_hex()));
                    }
                }
                Paint::None => {}
            }
            if let Some(st) = stroke {
                cls.push(format!(
                    "border border-[{}]",
                    st.color.to_hex()
                ));
            }
        }
        NodeKind::Text { font_size, bold, color, align, .. } => {
            cls.push(format!("text-[{}px]", font_size.round() as i32));
            if *bold {
                cls.push("font-semibold".into());
            }
            cls.push(format!("text-[{}]", color.to_hex()));
            match align {
                TextAlign::Center => cls.push("text-center".into()),
                TextAlign::Right => cls.push("text-right".into()),
                TextAlign::Left => {}
            }
        }
        _ => {}
    }
    if let Some(sh) = &node.shadow {
        cls.push(format!(
            "shadow-[{}px_{}px_{}px_rgba({},{},{},{:.2})]",
            sh.dx.round() as i32,
            sh.dy.round() as i32,
            sh.blur.round() as i32,
            sh.color.r,
            sh.color.g,
            sh.color.b,
            sh.color.alpha_f32()
        ));
    }
    cls.join(" ")
}

fn emit_semantic_web(
    doc: &DesignDocument,
    screen: &UiScreen,
    nodes: &[&DesignNode],
    rows: &[Vec<usize>],
    children_map: &[Vec<usize>],
    react: bool,
) -> String {
    let cls_attr = if react { "className" } else { "class" };
    let mut body = String::new();
    for row in rows {
        if row.len() > 1 {
            body.push_str(&format!(
                "      <div {cls_attr}=\"flex items-center justify-between gap-3\">\n"
            ));
            for &idx in row {
                emit_web_node(doc, nodes, idx, children_map, cls_attr, "        ", &mut body);
            }
            body.push_str("      </div>\n");
        } else {
            emit_web_node(doc, nodes, row[0], children_map, cls_attr, "      ", &mut body);
        }
    }

    if react {
        let comp = screen
            .id
            .split('_')
            .filter(|s| !s.is_empty())
            .map(|s| {
                let mut ch = s.chars();
                match ch.next() {
                    Some(first) => first.to_ascii_uppercase().to_string() + ch.as_str(),
                    None => String::new(),
                }
            })
            .collect::<String>();
        let comp_name = if comp.is_empty() { "GeneratedScreen".into() } else { comp };
        format!(
            "import React from 'react';\n\nexport function {comp_name}() {{\n  return (\n    <main className=\"mx-auto flex min-h-[{h}px] w-[{w}px] flex-col gap-4 bg-[{bg}] p-6\">\n{body}    </main>\n  );\n}}\n",
            w = screen.width.round() as i32,
            h = screen.height.round() as i32,
            bg = screen.background.to_hex(),
        )
    } else {
        format!(
            "<!doctype html>\n<html lang=\"zh-CN\">\n<head>\n  <meta charset=\"utf-8\" />\n  <title>{name}</title>\n  <script src=\"https://cdn.tailwindcss.com\"></script>\n</head>\n<body class=\"flex min-h-screen items-center justify-center bg-slate-900 p-8\">\n  <main class=\"flex min-h-[{h}px] w-[{w}px] flex-col gap-4 rounded-[28px] bg-[{bg}] p-6 shadow-2xl\">\n{body}  </main>\n</body>\n</html>\n",
            name = screen.name,
            w = screen.width.round() as i32,
            h = screen.height.round() as i32,
            bg = screen.background.to_hex(),
        )
    }
}

fn emit_web_node(
    doc: &DesignDocument,
    nodes: &[&DesignNode],
    idx: usize,
    children_map: &[Vec<usize>],
    cls_attr: &str,
    indent: &str,
    out: &mut String,
) {
    let node = nodes[idx];
    let kids = &children_map[idx];
    let has_link = doc.links.iter().any(|l| l.source_layer_id == node.id);
    let style = tw_bg_and_border(node);
    let [_, _, w, h] = node.bounds();

    match &node.kind {
        NodeKind::Text { content, .. } => {
            let tag = if content.len() <= 24 && style.contains("font-semibold") { "h2" } else { "p" };
            out.push_str(&format!("{indent}<{tag} {cls_attr}=\"{style}\">{content}</{tag}>\n"));
        }
        NodeKind::Rect { .. } => {
            let is_input = node.name.contains("输入") || node.name.to_ascii_lowercase().contains("input");
            let is_button = has_link || node.name.contains("按钮") || node.name.contains("胶囊");
            if is_input && kids.len() == 1 && matches!(nodes[kids[0]].kind, NodeKind::Text { .. }) {
                let placeholder = match &nodes[kids[0]].kind {
                    NodeKind::Text { content, .. } => content.as_str(),
                    _ => "",
                };
                out.push_str(&format!(
                    "{indent}<input {cls_attr}=\"w-full h-[{}px] px-4 text-sm outline-none {style}\" placeholder=\"{placeholder}\" />\n",
                    h.round() as i32
                ));
            } else if is_button && kids.len() == 1 && matches!(nodes[kids[0]].kind, NodeKind::Text { .. }) {
                let (label, txt_cls) = match &nodes[kids[0]].kind {
                    NodeKind::Text { content, .. } => (content.as_str(), tw_bg_and_border(nodes[kids[0]])),
                    _ => ("", String::new()),
                };
                out.push_str(&format!(
                    "{indent}<button type=\"button\" {cls_attr}=\"flex items-center justify-center min-h-[{}px] px-4 cursor-pointer transition hover:opacity-95 {style} {txt_cls}\">{label}</button>\n",
                    h.round() as i32
                ));
            } else if kids.is_empty() {
                out.push_str(&format!(
                    "{indent}<div {cls_attr}=\"w-[{}px] h-[{}px] mx-auto {style}\" aria-label=\"{}\"></div>\n",
                    w.round() as i32,
                    h.round() as i32,
                    node.name
                ));
            } else {
                let tag = if has_link { "button" } else { "div" };
                let extra = if has_link {
                    "w-full text-left cursor-pointer transition hover:scale-[0.99] "
                } else {
                    ""
                };
                out.push_str(&format!(
                    "{indent}<{tag} {cls_attr}=\"{extra}flex flex-col gap-2 p-5 {style}\">\n"
                ));
                let child_indent = format!("{indent}  ");
                for &k in kids {
                    emit_web_node(doc, nodes, k, children_map, cls_attr, &child_indent, out);
                }
                out.push_str(&format!("{indent}</{tag}>\n"));
            }
        }
        _ => {
            out.push_str(&format!(
                "{indent}<!-- {} ({:.0}x{:.0}) -->\n",
                node.name, w, h
            ));
        }
    }
}

fn emit_semantic_iced(
    screen: &UiScreen,
    nodes: &[&DesignNode],
    rows: &[Vec<usize>],
    children_map: &[Vec<usize>],
) -> String {
    let mut out = format!(
        "// Generated semantic Rust iced view for `{}` ({:.0}×{:.0})\n",
        screen.name, screen.width, screen.height
    );
    out.push_str("let screen_body = column![\n");
    for row in rows {
        if row.len() > 1 {
            out.push_str("    row![\n");
            for &idx in row {
                emit_iced_node(nodes, idx, children_map, "        ", &mut out);
            }
            out.push_str("    ].spacing(10).align_y(Alignment::Center),\n");
        } else {
            emit_iced_node(nodes, row[0], children_map, "    ", &mut out);
        }
    }
    out.push_str(&format!(
        "].spacing(14).padding(24).width(Length::Fixed({:.1}));\n",
        screen.width
    ));
    out
}

fn emit_iced_node(
    nodes: &[&DesignNode],
    idx: usize,
    children_map: &[Vec<usize>],
    indent: &str,
    out: &mut String,
) {
    let node = nodes[idx];
    let kids = &children_map[idx];
    match &node.kind {
        NodeKind::Text { content, font_size, bold, color, .. } => {
            let esc = content.replace('"', "\\\"").replace('\n', "\\n");
            let font = if *bold { ".font(bold_font())" } else { "" };
            out.push_str(&format!(
                "{indent}text(\"{esc}\").size({font_size:.1}){font}.color(Color::from_rgb8(0x{:02X}, 0x{:02X}, 0x{:02X})),\n",
                color.r, color.g, color.b
            ));
        }
        NodeKind::Rect { height, radius, fill, .. } => {
            let bg = fill.solid_color().unwrap_or(Rgba8::WHITE);
            out.push_str(&format!("{indent}container(column![\n"));
            let ci = format!("{indent}    ");
            for &k in kids {
                emit_iced_node(nodes, k, children_map, &ci, out);
            }
            out.push_str(&format!(
                "{indent}].spacing(6)).padding(14).width(Length::Fill).height(Length::Fixed({height:.1})).style(move |_| flat_surface(Color::from_rgb8(0x{:02X}, 0x{:02X}, 0x{:02X}), {radius:.1}.into())),\n",
                bg.r, bg.g, bg.b
            ));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prototype::build_mobile_prototype_flow_template;

    #[test]
    fn unit_conversions_handle_px_rem_rpx_and_dp() {
        assert_eq!(HandoffUnit::Px.format_len(24.0, 390.0), "24px");
        assert_eq!(HandoffUnit::Rem.format_len(24.0, 390.0), "1.5rem");
        assert_eq!(HandoffUnit::Rpx.format_len(375.0, 375.0), "750rpx");
        assert_eq!(HandoffUnit::Dp.format_len(16.0, 390.0), "16dp");
    }

    #[test]
    fn design_tokens_design_md_semantic_code_and_theme_variant_work() {
        let mut doc = build_mobile_prototype_flow_template();
        let tokens = extract_design_tokens(&doc);
        assert!(tokens.colors.len() >= 4);
        assert!(tokens.typography.len() >= 3);
        assert!(tokens.radii_px.contains(&16));

        let css_vars = generate_css_tokens(&tokens, HandoffUnit::Rem, 390.0);
        assert!(css_vars.contains(":root {"));
        assert!(css_vars.contains("rem;"));

        let md = generate_design_md(&doc);
        assert!(md.contains("# DESIGN.md"));
        assert!(md.contains("01 登录页"));
        assert!(md.contains("登录校验与状态保持"));

        let s1 = doc.effective_screens()[0].clone();
        let react = generate_semantic_screen_code(&doc, &s1, SemanticCodeTarget::ReactTailwind);
        assert!(react.contains("export function ScreenLogin()"));
        assert!(react.contains("<input "));
        assert!(react.contains("<button "));

        let iced = generate_semantic_screen_code(&doc, &s1, SemanticCodeTarget::RustIced);
        assert!(iced.contains("column!["));
        assert!(iced.contains("欢迎回到 Breeze"));

        // Switch to dark theme variant and verify canvas + heading ink flip while emerald accent & button white survive
        apply_theme_variant(&mut doc, true);
        assert_eq!(doc.screens[0].background, Rgba8::rgb(0x0F, 0x17, 0x2A));
        let heading = doc.find_node("s1_title").unwrap();
        assert!(matches!(
            heading.kind,
            NodeKind::Text { color, .. } if color == Rgba8::rgb(0xF1, 0xF5, 0xF9)
        ));
        let btn_lbl = doc.find_node("s2_hero_metric").unwrap();
        assert!(matches!(
            btn_lbl.kind,
            NodeKind::Text { color, .. } if color == Rgba8::rgb(0xFF, 0xFF, 0xFF)
        ));
        let login_btn = doc.find_node("s1_btn_login").unwrap();
        assert!(matches!(
            login_btn.kind,
            NodeKind::Rect { fill: Paint::LinearGradient { from, .. }, .. } if from == Rgba8::rgb(0x10, 0xB9, 0x81)
        ));

        // Round-trip back to light mode and verify heading restores dark slate ink while button stays white
        apply_theme_variant(&mut doc, false);
        let heading_light = doc.find_node("s1_title").unwrap();
        assert!(matches!(
            heading_light.kind,
            NodeKind::Text { color, .. } if color == Rgba8::rgb(0x0F, 0x17, 0x2A)
        ));
        let btn_lbl_light = doc.find_node("s2_hero_metric").unwrap();
        assert!(matches!(
            btn_lbl_light.kind,
            NodeKind::Text { color, .. } if color == Rgba8::rgb(0xFF, 0xFF, 0xFF)
        ));
    }
}
