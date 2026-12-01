//! Pure-Paper Markdown block parser & Mac-2x iced renderer.
//! Renders headings, inline bold/italic/code, fenced code blocks (with copy),
//! task/bullet/numbered lists, blockquotes, tables, and clickable file/URL links
//! with zero box borders — pure typographic hierarchy and flat tonal fills.

use crate::font_engine::TextSpan;
use crate::text_cache::MacTextCache;
use crate::theme::{Palette, flat_surface, ghost_button, rgba};
use crate::widgets::leaf_dot;
use cosmic_text::Weight as CosmicWeight;
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Element, Length, Padding};

#[derive(Debug, Clone)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    Code { lang: String, code: String },
    Quote(String),
    ListItem { marker: String, checked: Option<bool>, text: String },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    Rule,
}

pub fn parse_markdown_blocks(raw: &str) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block
        if let Some(rest) = trimmed.strip_prefix("```") {
            let lang = rest.trim().to_string();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(MdBlock::Code {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Horizontal rule
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            blocks.push(MdBlock::Rule);
            i += 1;
            continue;
        }

        // Headings
        if let Some(h) = trimmed.strip_prefix("#### ") {
            blocks.push(MdBlock::Heading { level: 4, text: h.trim().to_string() });
            i += 1;
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("### ") {
            blocks.push(MdBlock::Heading { level: 3, text: h.trim().to_string() });
            i += 1;
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("## ") {
            blocks.push(MdBlock::Heading { level: 2, text: h.trim().to_string() });
            i += 1;
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("# ") {
            blocks.push(MdBlock::Heading { level: 1, text: h.trim().to_string() });
            i += 1;
            continue;
        }

        // Blockquote
        if trimmed.starts_with("> ") || trimmed == ">" {
            let mut q = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim();
                if let Some(rest) = t.strip_prefix("> ") {
                    q.push(rest);
                    i += 1;
                } else if t == ">" {
                    q.push("");
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::Quote(q.join("\n")));
            continue;
        }

        // GFM Table
        if trimmed.contains('|')
            && i + 1 < lines.len()
            && is_table_separator(lines[i + 1].trim())
        {
            let headers = split_table_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim().contains('|') && !lines[i].trim().is_empty() {
                rows.push(split_table_row(lines[i].trim()));
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }

        // Task list / Bullet list
        if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
        {
            blocks.push(MdBlock::ListItem {
                marker: "✓".into(),
                checked: Some(true),
                text: rest.to_string(),
            });
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
            blocks.push(MdBlock::ListItem {
                marker: "○".into(),
                checked: Some(false),
                text: rest.to_string(),
            });
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "))
        {
            blocks.push(MdBlock::ListItem {
                marker: "•".into(),
                checked: None,
                text: rest.to_string(),
            });
            i += 1;
            continue;
        }
        if let Some((num, rest)) = split_ordered_list(trimmed) {
            blocks.push(MdBlock::ListItem {
                marker: num,
                checked: None,
                text: rest.to_string(),
            });
            i += 1;
            continue;
        }

        // Paragraph (coalesce contiguous plain lines)
        let mut para = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next = lines[i].trim();
            if next.is_empty()
                || next.starts_with("```")
                || next.starts_with('#')
                || next.starts_with("> ")
                || next.starts_with("- ")
                || next.starts_with("* ")
                || split_ordered_list(next).is_some()
                || next == "---"
            {
                break;
            }
            para.push(next);
            i += 1;
        }
        blocks.push(MdBlock::Paragraph(para.join("\n")));
    }

    blocks
}

fn is_table_separator(line: &str) -> bool {
    let stripped = line.trim().trim_matches('|');
    if stripped.is_empty() {
        return false;
    }
    stripped
        .split('|')
        .all(|cell| {
            let c = cell.trim().trim_matches(':');
            c.len() >= 2 && c.chars().all(|ch| ch == '-')
        })
}

fn split_table_row(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|s| s.trim().to_string())
        .collect()
}

fn split_ordered_list(line: &str) -> Option<(String, &str)> {
    let bytes = line.as_bytes();
    let mut digits = 0;
    while digits < bytes.len() && bytes[digits].is_ascii_digit() {
        digits += 1;
    }
    if digits == 0 || digits > 3 || digits + 2 > bytes.len() {
        return None;
    }
    if bytes[digits] == b'.' && bytes[digits + 1] == b' ' {
        Some((format!("{}.", &line[..digits]), &line[digits + 2..]))
    } else {
        None
    }
}

#[derive(Debug, Clone)]
struct InlineRun {
    text: String,
    bold: bool,
    italic: bool,
    mono: bool,
    is_link: bool,
}

fn parse_inline_runs(input: &str) -> Vec<InlineRun> {
    let mut runs = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut buf = String::new();

    let flush = |buf: &mut String, runs: &mut Vec<InlineRun>| {
        if !buf.is_empty() {
            runs.push(InlineRun {
                text: std::mem::take(buf),
                bold: false,
                italic: false,
                mono: false,
                is_link: false,
            });
        }
    };

    while i < n {
        // Inline code `...`
        if chars[i] == '`' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '`') {
                flush(&mut buf, &mut runs);
                let code: String = chars[i + 1..i + 1 + end].iter().collect();
                runs.push(InlineRun {
                    text: code,
                    bold: false,
                    italic: false,
                    mono: true,
                    is_link: false,
                });
                i += end + 2;
                continue;
            }
        }
        // Bold **...**
        if i + 1 < n && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end) = (i + 2..n.saturating_sub(1))
                .find(|&k| chars[k] == '*' && chars[k + 1] == '*')
            {
                flush(&mut buf, &mut runs);
                let bold_text: String = chars[i + 2..end].iter().collect();
                runs.push(InlineRun {
                    text: bold_text,
                    bold: true,
                    italic: false,
                    mono: false,
                    is_link: false,
                });
                i = end + 2;
                continue;
            }
        }
        // Markdown link [label](url)
        if chars[i] == '[' {
            if let Some(close_br) = chars[i + 1..].iter().position(|&c| c == ']') {
                let after = i + 1 + close_br + 1;
                if after < n && chars[after] == '(' {
                    if let Some(close_p) = chars[after + 1..].iter().position(|&c| c == ')') {
                        flush(&mut buf, &mut runs);
                        let label: String = chars[i + 1..i + 1 + close_br].iter().collect();
                        runs.push(InlineRun {
                            text: label,
                            bold: false,
                            italic: false,
                            mono: false,
                            is_link: true,
                        });
                        i = after + 1 + close_p + 1;
                        continue;
                    }
                }
            }
        }
        // Italic *...*
        if chars[i] == '*' && (i + 1 < n && chars[i + 1] != ' ') {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '*') {
                flush(&mut buf, &mut runs);
                let it_text: String = chars[i + 1..i + 1 + end].iter().collect();
                runs.push(InlineRun {
                    text: it_text,
                    bold: false,
                    italic: true,
                    mono: false,
                    is_link: false,
                });
                i += end + 2;
                continue;
            }
        }

        buf.push(chars[i]);
        i += 1;
    }
    flush(&mut buf, &mut runs);
    runs
}

/// Extract clickable links `[label](href)` from a markdown string for clean link pills.
/// Includes `file://`, `http(s)://`, and local workspace/relative file paths (including `#L10-L25`).
pub fn extract_markdown_links(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            // Skip Markdown image syntax `![alt](src)`
            if i > 0 && bytes[i - 1] == b'!' {
                i += 1;
                continue;
            }
            if let Some(rb) = raw[i + 1..].find(']') {
                let mid = i + 1 + rb;
                if raw.as_bytes().get(mid + 1) == Some(&b'(') {
                    if let Some(rp) = raw[mid + 2..].find(')') {
                        let label = raw[i + 1..mid].trim();
                        let href = raw[mid + 2..mid + 2 + rp].trim();
                        let is_web_or_file = href.starts_with("file://")
                            || href.starts_with("http://")
                            || href.starts_with("https://");
                        let is_local_path = !href.is_empty()
                            && !href.starts_with('#')
                            && !href.contains("://")
                            && !href.starts_with("mailto:")
                            && (href.contains('/')
                                || href.contains('\\')
                                || href.contains('.')
                                || href.contains("#L"));
                        if !label.is_empty() && (is_web_or_file || is_local_path) {
                            out.push((label.to_string(), href.to_string()));
                        }
                        i = mid + 2 + rp + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out
}

pub fn render_markdown<'a, M: Clone + 'a>(
    raw: &str,
    max_width: f32,
    p: Palette,
    cache: &MacTextCache,
    on_copy: impl Fn(String) -> M + 'a,
    on_link: impl Fn(String) -> M + 'a,
) -> Element<'a, M> {
    let blocks = parse_markdown_blocks(raw);
    let mut col = column![].spacing(10);
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    for (block_idx, block) in blocks.into_iter().enumerate() {
        match block {
            MdBlock::Heading { level, text: h } => {
                // Ant Design natural heading scale + Gestalt proximity top margin
                let (sz, lh, top_pad) = match level {
                    1 => (22.0, 30.0, if block_idx > 0 { 10.0 } else { 0.0 }),
                    2 => (18.0, 26.0, if block_idx > 0 { 8.0 } else { 0.0 }),
                    3 => (16.0, 24.0, if block_idx > 0 { 6.0 } else { 0.0 }),
                    _ => (14.5, 22.0, if block_idx > 0 { 4.0 } else { 0.0 }),
                };
                let heading_el = cache.render_text(
                    &h,
                    sz,
                    lh,
                    max_width,
                    p.ink_1,
                    CosmicWeight::SEMIBOLD,
                    false,
                );
                if top_pad > 0.0 {
                    col = col.push(container(heading_el).padding(Padding {
                        top: top_pad,
                        ..Padding::ZERO
                    }));
                } else {
                    col = col.push(heading_el);
                }
            }
            MdBlock::Paragraph(body) => {
                col = col.push(render_rich_inline(&body, 14.0, 22.5, max_width, p.ink_1, p, cache));
            }
            MdBlock::Quote(q) => {
                let bar = container(space())
                    .width(Length::Fixed(3.0))
                    .height(Length::Fixed(22.0))
                    .style(move |_| flat_surface(brand, 2.0.into()));
                col = col.push(
                    row![
                        bar,
                        render_rich_inline(&q, 13.5, 22.0, (max_width - 18.0).max(120.0), p.ink_2, p, cache),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Start),
                );
            }
            MdBlock::ListItem { marker, checked, text: item } => {
                let bullet: Element<'a, M> = if let Some(done) = checked {
                    text(if done { "✓" } else { "○" })
                        .size(13.0)
                        .color(if done { brand } else { ink3 })
                        .into()
                } else if marker == "•" {
                    container(leaf_dot(6.0, brand))
                        .padding(Padding { top: 8.0, ..Padding::ZERO })
                        .into()
                } else {
                    text(marker)
                        .size(12.5)
                        .font(crate::views::semibold_font())
                        .color(brand)
                        .into()
                };
                col = col.push(
                    row![
                        bullet,
                        render_rich_inline(
                            &item,
                            14.0,
                            22.5,
                            (max_width - 24.0).max(120.0),
                            p.ink_1,
                            p,
                            cache,
                        ),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Start),
                );
            }
            MdBlock::Code { lang, code } => {
                let header_label = if lang.is_empty() {
                    "CODE".to_string()
                } else {
                    lang.to_uppercase()
                };
                let copy_msg = on_copy(code.clone());
                let code_el = cache.render_text(
                    &code,
                    12.5,
                    20.0,
                    (max_width - 36.0).max(160.0),
                    p.ink_1,
                    CosmicWeight::NORMAL,
                    true,
                );
                let card = container(
                    column![
                        row![
                            text(header_label).size(10.5).color(ink3),
                            space::horizontal(),
                            button(
                                text("复制代码")
                                    .size(11.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand),
                            )
                            .padding([2, 4])
                            .style(ghost_button(brand, ink1))
                            .on_press(copy_msg),
                        ]
                        .align_y(Alignment::Center),
                        code_el,
                    ]
                    .spacing(8),
                )
                .padding(Padding::from([12, 16]))
                .width(Length::Fixed(max_width))
                .style(move |_| flat_surface(p.bg_code, 18.0.into()));
                col = col.push(card);
            }
            MdBlock::Table { headers, rows } => {
                let col_count = headers
                    .len()
                    .max(rows.iter().map(|r| r.len()).max().unwrap_or(0))
                    .max(1);

                // Estimate natural width per column (CJK counts ~2 display units, Latin ~1)
                let display_units = |s: &str| -> usize {
                    s.chars()
                        .map(|c| if c.is_ascii() { 1 } else { 2 })
                        .sum()
                };
                let mut natural_widths: Vec<f32> = vec![84.0; col_count];
                for (ci, h) in headers.iter().enumerate().take(col_count) {
                    let w = (display_units(h) as f32 * 7.8 + 26.0).clamp(84.0, 240.0);
                    natural_widths[ci] = natural_widths[ci].max(w);
                }
                for r in &rows {
                    for (ci, cell) in r.iter().enumerate().take(col_count) {
                        let w = (display_units(cell) as f32 * 7.4 + 26.0).clamp(84.0, 260.0);
                        natural_widths[ci] = natural_widths[ci].max(w);
                    }
                }
                let natural_sum: f32 = natural_widths.iter().sum();
                let target_w = max_width.max(240.0);
                let col_widths: Vec<f32> = if natural_sum < target_w {
                    let scale = target_w / natural_sum.max(1.0);
                    natural_widths.iter().map(|w| w * scale).collect()
                } else {
                    natural_widths
                };
                let table_total_w: f32 = col_widths.iter().sum();

                let mut tcol = column![].spacing(0);

                // Header row (`bg_tint_solid`, bold `ink_1`, zero borders)
                let mut hrow = row![].spacing(0).align_y(Alignment::Center);
                for ci in 0..col_count {
                    let htxt = headers.get(ci).cloned().unwrap_or_default();
                    let cw = col_widths[ci];
                    hrow = hrow.push(
                        container(
                            text(htxt)
                                .size(12.2)
                                .font(crate::views::semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                        )
                        .width(Length::Fixed(cw))
                        .padding(Padding::from([8, 12])),
                    );
                }
                tcol = tcol.push(
                    container(hrow)
                        .width(Length::Fixed(table_total_w))
                        .style(move |_| {
                            flat_surface(
                                p.bg_tint_solid,
                                iced::border::Radius {
                                    top_left: 12.0,
                                    top_right: 12.0,
                                    bottom_right: 0.0,
                                    bottom_left: 0.0,
                                },
                            )
                        }),
                );

                // Alternating zebra rows (`bg_paper` / `bg_tint_panel`, zero borders)
                let row_len = rows.len();
                for (ri, r) in rows.into_iter().enumerate() {
                    let is_odd = ri % 2 == 1;
                    let is_last = ri + 1 == row_len;
                    let mut rrow = row![].spacing(0).align_y(Alignment::Start);
                    for ci in 0..col_count {
                        let cell_raw = r.get(ci).cloned().unwrap_or_default();
                        let cell_clean = cell_raw.replace("**", "").replace('`', "");
                        let cw = col_widths[ci];
                        let cell_color = if ci == 0 { ink1 } else { rgba(p.ink_2) };
                        let cell_font = if ci == 0 {
                            crate::views::semibold_font()
                        } else {
                            crate::views::ui_font()
                        };
                        rrow = rrow.push(
                            container(
                                text(cell_clean)
                                    .size(12.5)
                                    .line_height(1.5)
                                    .font(cell_font)
                                    .shaping(text::Shaping::Advanced)
                                    .color(cell_color),
                            )
                            .width(Length::Fixed(cw))
                            .padding(Padding::from([8, 12])),
                        );
                    }
                    let row_bg = if is_odd { p.bg_tint_panel } else { p.bg_paper };
                    let radius = if is_last {
                        iced::border::Radius {
                            top_left: 0.0,
                            top_right: 0.0,
                            bottom_right: 12.0,
                            bottom_left: 12.0,
                        }
                    } else {
                        0.0.into()
                    };
                    tcol = tcol.push(
                        container(rrow)
                            .width(Length::Fixed(table_total_w))
                            .style(move |_| flat_surface(row_bg, radius)),
                    );
                }

                let table_box: Element<'a, M> = if table_total_w > target_w + 1.0 {
                    crate::theme::paper_scroll_x(
                        tcol.padding(Padding {
                            bottom: 6.0,
                            ..Padding::ZERO
                        }),
                        p,
                    )
                    .width(Length::Fixed(target_w))
                    .into()
                } else {
                    container(tcol)
                        .width(Length::Fixed(target_w))
                        .into()
                };

                col = col.push(
                    container(table_box)
                        .padding(2)
                        .width(Length::Fixed(max_width))
                        .style(move |_| flat_surface(p.bg_code, 14.0.into())),
                );
            }
            MdBlock::Rule => {
                col = col.push(
                    container(space())
                        .width(Length::Fixed(max_width * 0.45))
                        .height(Length::Fixed(1.5))
                        .style(move |_| flat_surface(p.bg_tint_hover, 1.0.into())),
                );
            }
        }
    }

    // Surface clickable file:// / local / http(s):// references as clean flat typographic link pills
    let links = extract_markdown_links(raw);
    if !links.is_empty() {
        let mut lrow = row![].spacing(8).align_y(Alignment::Center);
        for (label, href) in links.into_iter().take(6) {
            let short_label = if label.chars().count() > 28 {
                let mut s: String = label.chars().take(27).collect();
                s.push('…');
                s
            } else {
                label
            };
            let msg = on_link(href);
            lrow = lrow.push(
                button(
                    text(format!("↗ {short_label}"))
                        .size(11.5)
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.brand_deep)),
                )
                .padding([3, 10])
                .style(crate::theme::flat_button(
                    p.brand_soft,
                    p.bg_tint_hover,
                    rgba(p.brand_deep),
                    crate::theme::capsule_cut_radius(),
                ))
                .on_press(msg),
            );
        }
        col = col.push(
            crate::theme::paper_scroll_x(
                lrow.padding(Padding {
                    bottom: 4.0,
                    ..Padding::ZERO
                }),
                p,
            )
            .width(Length::Fixed(max_width)),
        );
    }

    col.into()
}

fn render_rich_inline<'a, M: 'a>(
    input: &str,
    font_size: f32,
    line_height: f32,
    max_width: f32,
    base_color: [u8; 4],
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, M> {
    let runs = parse_inline_runs(input);
    if runs.is_empty() {
        return space().into();
    }
    let spans: Vec<TextSpan<'_>> = runs
        .iter()
        .map(|r| TextSpan {
            text: &r.text,
            color: if r.mono || r.is_link {
                p.brand_deep
            } else {
                base_color
            },
            bold: r.bold,
            italic: r.italic,
            mono: r.mono,
        })
        .collect();
    cache.render_spans(&spans, font_size, line_height, max_width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_code_lists_and_links() {
        let md = "# Title\n\nHello **world** with `code` and [file](file:///tmp/a.rs#L10).\n\n- [x] Done\n- [ ] Todo\n\n```rust\nfn main() {}\n```\n";
        let blocks = parse_markdown_blocks(md);
        assert!(matches!(blocks[0], MdBlock::Heading { level: 1, .. }));
        assert!(matches!(blocks[1], MdBlock::Paragraph(_)));
        assert!(matches!(blocks[2], MdBlock::ListItem { checked: Some(true), .. }));
        assert!(matches!(blocks[3], MdBlock::ListItem { checked: Some(false), .. }));
        assert!(matches!(blocks[4], MdBlock::Code { .. }));
        let links = extract_markdown_links(md);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].1, "file:///tmp/a.rs#L10");

        let rel_md = "See [right_panel.rs](src/views/right_panel.rs#L15-L22), [win](file:///C:/repo/a.ts#L3), ![img](pic.png), and [sec](#anchor).";
        let rel_links = extract_markdown_links(rel_md);
        assert_eq!(rel_links.len(), 2);
        assert_eq!(rel_links[0].1, "src/views/right_panel.rs#L15-L22");
        assert_eq!(rel_links[1].1, "file:///C:/repo/a.ts#L3");

        let tbl_md = "| 模块 | 状态 |\n| --- | --- |\n| G09 | 已验收 |\n| G10 | 进行中 |\n";
        let tbl_blocks = parse_markdown_blocks(tbl_md);
        assert_eq!(tbl_blocks.len(), 1);
        match &tbl_blocks[0] {
            MdBlock::Table { headers, rows } => {
                assert_eq!(headers, &vec!["模块".to_string(), "状态".to_string()]);
                assert_eq!(rows.len(), 2);
            }
            other => panic!("expected table, got {other:?}"),
        }
    }
}
