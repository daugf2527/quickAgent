//! Pretty-formatted, syntax-highlighted SVG source viewer (VS Code / Figma Dev Mode style)
//! with line numbers, selectable rich text, and 2D horizontal+vertical scrolling.

use crate::preview_syntax::code_spans;
use crate::state::{DesignMessage, DesignStudioState, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use crate::widgets::{OwnedTextSpan, selectable_rich_text};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Color, Element, Font, Length, font};

/// Pretty-formats compact SVG markup into cleanly indented XML with aligned attributes
/// so tags never wrap awkwardly mid-attribute inside narrow inspector panels.
pub fn format_pretty_svg(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 2);
    let mut indent: usize = 0;
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        // Skip inter-tag whitespace
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        if bytes[i] == b'<' {
            let start = i;
            let mut in_quote: Option<u8> = None;
            i += 1;
            while i < len {
                let b = bytes[i];
                if let Some(q) = in_quote {
                    if b == q {
                        in_quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    in_quote = Some(b);
                } else if b == b'>' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            let tag = &raw[start..i];
            let is_closing = tag.starts_with("</");
            let is_self_closing = tag.ends_with("/>") || tag.starts_with("<?") || tag.starts_with("<!");

            if is_closing {
                indent = indent.saturating_sub(1);
                push_indent(&mut out, indent);
                out.push_str(tag);
                out.push('\n');
            } else {
                // Check if inline text immediately follows before matching closing tag (e.g., <text ...>Title</text>)
                let text_start = i;
                while i < len && bytes[i] != b'<' {
                    i += 1;
                }
                let inner_text = raw[text_start..i].trim();

                format_open_tag(&mut out, tag, indent, is_self_closing);

                if !inner_text.is_empty() && !is_self_closing {
                    // Check if immediately followed by closing tag
                    if raw[i..].starts_with("</") {
                        let close_start = i;
                        while i < len && bytes[i] != b'>' {
                            i += 1;
                        }
                        if i < len {
                            i += 1;
                        }
                        let close_tag = &raw[close_start..i];
                        push_indent(&mut out, indent + 1);
                        out.push_str(inner_text);
                        out.push('\n');
                        push_indent(&mut out, indent);
                        out.push_str(close_tag);
                        out.push('\n');
                    } else {
                        indent += 1;
                        push_indent(&mut out, indent);
                        out.push_str(inner_text);
                        out.push('\n');
                    }
                } else if !is_self_closing {
                    indent += 1;
                }
            }
        } else {
            let start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            let txt = raw[start..i].trim();
            if !txt.is_empty() {
                push_indent(&mut out, indent);
                out.push_str(txt);
                out.push('\n');
            }
        }
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

fn push_indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn format_open_tag(out: &mut String, tag: &str, indent: usize, self_closing: bool) {
    let trimmed = tag.trim();
    // Keep short tags on a single clean line
    if trimmed.chars().count() <= 46 {
        push_indent(out, indent);
        out.push_str(trimmed);
        out.push('\n');
        return;
    }
    let suffix = if self_closing { "/>" } else { ">" };
    let body = trimmed
        .strip_prefix('<')
        .unwrap_or(trimmed)
        .strip_suffix(suffix)
        .unwrap_or(trimmed)
        .trim();

    let (tag_name, attr_tokens) = split_tag_and_attrs(body);
    if attr_tokens.len() <= 1 {
        push_indent(out, indent);
        out.push_str(trimmed);
        out.push('\n');
        return;
    }

    push_indent(out, indent);
    out.push('<');
    out.push_str(tag_name);
    out.push('\n');
    for attr in &attr_tokens {
        push_indent(out, indent + 1);
        out.push_str(attr);
        out.push('\n');
    }
    push_indent(out, indent);
    out.push_str(suffix);
    out.push('\n');
}

fn split_tag_and_attrs(body: &str) -> (&str, Vec<&str>) {
    let bytes = body.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len && !bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let name = &body[..i];
    let mut attrs = Vec::new();
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let start = i;
        let mut in_quote: Option<u8> = None;
        while i < len {
            let b = bytes[i];
            if let Some(q) = in_quote {
                if b == q {
                    in_quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                in_quote = Some(b);
            } else if b.is_ascii_whitespace() {
                break;
            }
            i += 1;
        }
        attrs.push(&body[start..i]);
    }
    (name, attrs)
}

#[derive(Clone, Copy)]
struct SvgSyntaxPalette {
    punct: Color,
    tag_name: Color,
    attr_name: Color,
    string_val: Color,
    number_val: Color,
    hex_val: Color,
    plain_text: Color,
    line_num: Color,
    gutter_bg: Color,
    selection: Color,
}

impl SvgSyntaxPalette {
    fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                punct: Color::from_rgb8(0x76, 0x83, 0x90),
                tag_name: Color::from_rgb8(0x4E, 0xC9, 0xB0),   // VS Code teal
                attr_name: Color::from_rgb8(0x9C, 0xDC, 0xFE),  // VS Code sky blue
                string_val: Color::from_rgb8(0xCE, 0x91, 0x78), // VS Code warm string
                number_val: Color::from_rgb8(0xB5, 0xCE, 0xA8), // VS Code mint number
                hex_val: Color::from_rgb8(0xF5, 0x9E, 0x0B),    // Highlighted hex color literal
                plain_text: Color::from_rgb8(0xE2, 0xE8, 0xF0),
                line_num: Color::from_rgb8(0x5B, 0x67, 0x73),
                gutter_bg: Color::from_rgb8(0x14, 0x1A, 0x1A),
                selection: Color::from_rgba8(0x1D, 0x9E, 0x75, 0.30),
            }
        } else {
            Self {
                punct: Color::from_rgb8(0x64, 0x74, 0x8B),
                tag_name: Color::from_rgb8(0x0D, 0x7A, 0x5F),   // Emerald teal tag
                attr_name: Color::from_rgb8(0x6D, 0x28, 0xD9),  // Violet attribute
                string_val: Color::from_rgb8(0xB4, 0x53, 0x09), // Amber string
                number_val: Color::from_rgb8(0x1D, 0x4E, 0xD8), // Cobalt number
                hex_val: Color::from_rgb8(0xBE, 0x18, 0x5D),    // Magenta hex color literal
                plain_text: Color::from_rgb8(0x11, 0x18, 0x27),
                line_num: Color::from_rgb8(0x94, 0xA3, 0xB8),
                gutter_bg: Color::from_rgb8(0xEE, 0xF3, 0xF1),
                selection: Color::from_rgba8(0x1D, 0x9E, 0x75, 0.22),
            }
        }
    }
}

fn bold_mono_font() -> Font {
    Font {
        weight: font::Weight::Semibold,
        ..mono_font()
    }
}

fn is_numeric_literal(inner: &str) -> bool {
    !inner.is_empty()
        && inner
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '%' | ' '))
        && inner.chars().any(|c| c.is_ascii_digit())
}

fn is_hex_color_literal(inner: &str) -> bool {
    let Some(hex) = inner.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

fn tokenize_svg_into_spans(formatted: &str, sp: SvgSyntaxPalette) -> Vec<OwnedTextSpan> {
    let mono = mono_font();
    let bold_mono = bold_mono_font();
    let mut spans = Vec::with_capacity(formatted.len() / 4);
    let lines: Vec<&str> = formatted.lines().collect();

    for (line_idx, line) in lines.iter().enumerate() {
        if line_idx > 0 {
            spans.push(OwnedTextSpan::new("\n", sp.plain_text, mono));
        }
        tokenize_line(line, sp, mono, bold_mono, &mut spans);
    }
    spans
}

fn tokenize_line(
    line: &str,
    sp: SvgSyntaxPalette,
    mono: Font,
    bold_mono: Font,
    spans: &mut Vec<OwnedTextSpan>,
) {
    let trimmed = line.trim_start();
    let lead_len = line.len() - trimmed.len();
    if lead_len > 0 {
        spans.push(OwnedTextSpan::new(&line[..lead_len], sp.plain_text, mono));
    }
    if trimmed.is_empty() {
        return;
    }

    // Standalone attribute line inside a multi-line formatted tag (e.g. `fill="#1D9E75"` or `/>`)
    if trimmed == ">" || trimmed == "/>" {
        spans.push(OwnedTextSpan::new(trimmed, sp.punct, mono));
        return;
    }
    if !trimmed.starts_with('<') && trimmed.contains('=') && (trimmed.contains('"') || trimmed.contains('\'')) {
        tokenize_attrs_segment(trimmed, sp, mono, bold_mono, spans);
        return;
    }

    let bytes = trimmed.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        if bytes[i] == b'<' {
            let open_end = if trimmed[i..].starts_with("</") { i + 2 } else { i + 1 };
            spans.push(OwnedTextSpan::new(&trimmed[i..open_end], sp.punct, mono));
            i = open_end;

            // Tag name
            let name_start = i;
            while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
                i += 1;
            }
            if i > name_start {
                spans.push(OwnedTextSpan::new(&trimmed[name_start..i], sp.tag_name, bold_mono));
            }

            // Attributes until `>` or `/>`
            let attr_start = i;
            let mut in_quote: Option<u8> = None;
            while i < len {
                let b = bytes[i];
                if let Some(q) = in_quote {
                    if b == q {
                        in_quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    in_quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                i += 1;
            }
            let close_start = if i > attr_start && bytes[i - 1] == b'/' {
                i - 1
            } else {
                i
            };
            if close_start > attr_start {
                tokenize_attrs_segment(&trimmed[attr_start..close_start], sp, mono, bold_mono, spans);
            }
            if i < len {
                spans.push(OwnedTextSpan::new(&trimmed[close_start..=i], sp.punct, mono));
                i += 1;
            }
        } else {
            let start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            spans.push(OwnedTextSpan::new(&trimmed[start..i], sp.plain_text, mono));
        }
    }
}

fn tokenize_attrs_segment(
    seg: &str,
    sp: SvgSyntaxPalette,
    mono: Font,
    bold_mono: Font,
    spans: &mut Vec<OwnedTextSpan>,
) {
    let bytes = seg.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i].is_ascii_whitespace() {
            let s = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            spans.push(OwnedTextSpan::new(&seg[s..i], sp.plain_text, mono));
        } else if bytes[i] == b'=' {
            spans.push(OwnedTextSpan::new("=", sp.punct, mono));
            i += 1;
        } else if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            let s = i;
            i += 1;
            while i < len && bytes[i] != q {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            let token = &seg[s..i];
            let inner = token
                .strip_prefix(q as char)
                .and_then(|t| t.strip_suffix(q as char))
                .unwrap_or("");
            let (col, fnt) = if is_hex_color_literal(inner) {
                (sp.hex_val, bold_mono)
            } else if is_numeric_literal(inner) {
                (sp.number_val, mono)
            } else {
                (sp.string_val, mono)
            };
            spans.push(OwnedTextSpan::new(token, col, fnt));
        } else {
            let s = i;
            while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
                i += 1;
            }
            spans.push(OwnedTextSpan::new(&seg[s..i], sp.attr_name, mono));
        }
    }
}

pub fn view_svg_source_panel<'a>(st: &'a DesignStudioState, p: Palette) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.5;
    let sp = SvgSyntaxPalette::for_theme(dark);
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let border_c = rgba(p.ink_4).scale_alpha(0.28);

    let sub_pill = |label: &'a str, active: bool, target: bool| -> Element<'a, Message> {
        let bg = if active { p.brand_soft } else { p.bg_tint_solid };
        let fg = if active { brand_deep } else { ink2 };
        button(
            text(label)
                .size(10.2)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(fg),
        )
        .padding([3, 8])
        .style(flat_button(bg, p.bg_tint_hover, ink1, 6.0.into()))
        .on_press(Message::Design(DesignMessage::SetCodeSubTab(target)))
        .into()
    };

    let script_label = if st.doc.source_script.is_some() {
        "过程脚本 ●"
    } else {
        "过程脚本"
    };
    let sub_switcher = row![
        sub_pill("SVG 源码", !st.show_source_script_tab, false),
        sub_pill(script_label, st.show_source_script_tab, true),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    if st.show_source_script_tab {
        let script_card = view_source_script_card(st, p, sp, dark);
        return column![sub_switcher, script_card]
            .spacing(6)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }

    let formatted = format_pretty_svg(&st.svg_source_draft);
    let line_count = formatted.lines().count().max(1);
    let max_line_chars = formatted
        .lines()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(24);
    let code_min_w = (max_line_chars as f32 * 6.8 + 20.0).max(200.0);

    // Line-number gutter (1-based monospace)
    let gutter_nums: String = (1..=line_count)
        .map(|n| format!("{n:>3}"))
        .collect::<Vec<_>>()
        .join("\n");

    let spans = tokenize_svg_into_spans(&formatted, sp);
    let code_view = selectable_rich_text(
        spans,
        11.0,
        16.5,
        f32::INFINITY,
        mono_font(),
        sp.plain_text,
        sp.selection,
    );

    let editor_header = container(
        row![
            container(
                text("SVG")
                    .size(9.8)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .color(brand_deep),
            )
            .padding([2, 6])
            .style(move |_| flat_surface(p.brand_soft, 5.0.into())),
            text(format!("{line_count} 行"))
                .size(10.0)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(ink3),
            space::horizontal(),
            button(
                text("复制 SVG")
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 8])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Design(DesignMessage::CopySvgSource)),
            button(
                text("下载")
                    .size(10.5)
                    .font(ui_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([3, 7])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Design(DesignMessage::ExportSvgDownload)),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([6, 8])
    .width(Length::Fill)
    .style(move |_| flat_surface(sp.gutter_bg, 0.0.into()));

    let code_body = row![
        container(
            text(gutter_nums)
                .size(11.0)
                .line_height(text::LineHeight::Absolute(iced::Pixels(16.5)))
                .font(mono_font())
                .color(sp.line_num),
        )
        .padding([8, 6])
        .style(move |_| flat_surface(sp.gutter_bg, 0.0.into())),
        container(space::horizontal())
            .width(Length::Fixed(1.0))
            .height(Length::Fill)
            .style(move |_| flat_surface(border_c, 0.0.into())),
        container(code_view)
            .width(Length::Fixed(code_min_w))
            .padding([8, 10]),
    ]
    .spacing(0)
    .align_y(Alignment::Start);

    let scroll = scrollable(code_body)
        .direction(scrollable::Direction::Both {
            vertical: scrollable::Scrollbar::new().width(6).scroller_width(5),
            horizontal: scrollable::Scrollbar::new().width(6).scroller_width(5),
        })
        .width(Length::Fill)
        .height(Length::Fill);

    let svg_card: Element<'a, Message> = container(
        column![
            editor_header,
            scroll,
        ]
        .spacing(0)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_code, 9.0.into()))
    .clip(true)
    .into();

    column![sub_switcher, svg_card]
        .spacing(6)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn view_source_script_card<'a>(
    st: &'a DesignStudioState,
    p: Palette,
    sp: SvgSyntaxPalette,
    dark: bool,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let border_c = rgba(p.ink_4).scale_alpha(0.22);

    let Some(script) = st.doc.source_script.as_ref() else {
        return container(
            column![
                text("画作即代码（Design-as-Code）")
                    .size(12.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("将生成当前画作的过程脚本（如 draw.mjs / scene.py）内嵌绑定进 .qdesign 后，未来在任意会话打开此文件，AI 都能直接读源码并精准改某一部分而不跑偏。")
                    .size(11.0)
                    .line_height(1.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                button(
                    text("绑定本地脚本 (.js / .py / .ts)")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([6, 12])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 7.0.into()))
                .on_press(Message::Design(DesignMessage::PickSourceScriptFile)),
            ]
            .spacing(10)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding([14, 12])
        .style(move |_| flat_surface(p.bg_code, 9.0.into()))
        .into();
    };

    let line_count = script.code.lines().count().max(1);
    let max_cols = script
        .code
        .lines()
        .map(|l| l.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>())
        .max()
        .unwrap_or(24);
    let code_min_w = (max_cols as f32 * 6.5 + 20.0).max(200.0);

    let gutter_nums: String = (1..=line_count)
        .map(|n| format!("{n:>3}"))
        .collect::<Vec<_>>()
        .join("\n");

    let ext_hint = format!("script.{}", script.file_extension());
    let spans = code_spans(&ext_hint, &script.code, dark, sp.plain_text, mono_font());
    let code_view = selectable_rich_text(
        spans,
        10.8,
        16.5,
        f32::INFINITY,
        mono_font(),
        sp.plain_text,
        sp.selection,
    );

    let lang_badge = script.language.to_ascii_uppercase();
    let header = container(
        row![
            container(
                text(lang_badge)
                    .size(9.5)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .color(brand_deep),
            )
            .padding([2, 6])
            .style(move |_| flat_surface(p.brand_soft, 5.0.into())),
            text(format!("{line_count} 行"))
                .size(10.0)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(ink3),
            space::horizontal(),
            button(
                text("复制")
                    .size(10.2)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 7])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 5.0.into()))
            .on_press(Message::Design(DesignMessage::CopySourceScript)),
            button(
                text("导出")
                    .size(10.2)
                    .font(ui_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([3, 7])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 5.0.into()))
            .on_press(Message::Design(DesignMessage::ExportSourceScript)),
            button(
                text("换绑")
                    .size(10.2)
                    .font(ui_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([3, 7])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 5.0.into()))
            .on_press(Message::Design(DesignMessage::PickSourceScriptFile)),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([6, 8])
    .width(Length::Fill)
    .style(move |_| flat_surface(sp.gutter_bg, 0.0.into()));

    let mut meta_lines = column![].spacing(2).width(Length::Fill);
    if let Some(ref spath) = script.path {
        meta_lines = meta_lines.push(
            text(format!("来源：{spath}"))
                .size(10.0)
                .font(mono_font())
                .color(ink2),
        );
    }
    if let Some(ref cmd) = script.run_command {
        meta_lines = meta_lines.push(
            text(format!("重跑：{cmd}"))
                .size(10.0)
                .font(mono_font())
                .color(brand_deep),
        );
    }
    if !script.note.trim().is_empty() {
        meta_lines = meta_lines.push(
            text(script.note.as_str())
                .size(10.2)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    let code_body = row![
        container(
            text(gutter_nums)
                .size(10.8)
                .line_height(text::LineHeight::Absolute(iced::Pixels(16.5)))
                .font(mono_font())
                .color(sp.line_num),
        )
        .padding([8, 6])
        .style(move |_| flat_surface(sp.gutter_bg, 0.0.into())),
        container(space::horizontal())
            .width(Length::Fixed(1.0))
            .height(Length::Fill)
            .style(move |_| flat_surface(border_c, 0.0.into())),
        container(code_view)
            .width(Length::Fixed(code_min_w))
            .padding([8, 10]),
    ]
    .spacing(0)
    .align_y(Alignment::Start);

    let scroll = scrollable(code_body)
        .direction(scrollable::Direction::Both {
            vertical: scrollable::Scrollbar::new().width(6).scroller_width(5),
            horizontal: scrollable::Scrollbar::new().width(6).scroller_width(5),
        })
        .width(Length::Fill)
        .height(Length::Fill);

    let mut card_col = column![header].spacing(0).height(Length::Fill);
    if script.path.is_some() || script.run_command.is_some() || !script.note.trim().is_empty() {
        card_col = card_col.push(
            container(meta_lines)
                .width(Length::Fill)
                .padding([5, 8])
                .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into())),
        );
    }
    card_col = card_col.push(scroll);

    container(card_col)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_code, 9.0.into()))
        .clip(true)
        .into()
}
