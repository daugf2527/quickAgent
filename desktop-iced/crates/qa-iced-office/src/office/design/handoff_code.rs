//! Syntax-highlighted, line-numbered code card for Lanhu Dev Handoff
//! (CSS / Tailwind / Rust `iced`) with drag-selectable rich text and horizontal scroll.

use crate::state::{DesignMessage, HandoffCodeLang, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{bold_font, mono_font, semibold_font};
use crate::widgets::{OwnedTextSpan, selectable_rich_text};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Color, Element, Font, Length, Pixels, font};

#[derive(Clone, Copy)]
struct CodeSyntaxPalette {
    comment: Color,
    keyword: Color,
    func: Color,
    type_name: Color,
    string_val: Color,
    number_val: Color,
    hex_val: Color,
    punct: Color,
    plain: Color,
    line_num: Color,
    header_bg: Color,
    gutter_bg: Color,
    code_bg: Color,
    selection: Color,
}

impl CodeSyntaxPalette {
    fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                comment: Color::from_rgb8(0x6E, 0x7F, 0x8D),
                keyword: Color::from_rgb8(0xC0, 0x84, 0xFC),
                func: Color::from_rgb8(0x4E, 0xC9, 0xB0),
                type_name: Color::from_rgb8(0x7D, 0xD3, 0xFC),
                string_val: Color::from_rgb8(0xE5, 0xA9, 0x7C),
                number_val: Color::from_rgb8(0xA7, 0xF3, 0xD0),
                hex_val: Color::from_rgb8(0xFB, 0xBF, 0x24),
                punct: Color::from_rgb8(0x76, 0x83, 0x90),
                plain: Color::from_rgb8(0xE2, 0xE8, 0xF0),
                line_num: Color::from_rgb8(0x5B, 0x67, 0x73),
                header_bg: Color::from_rgb8(0x13, 0x1A, 0x1D),
                gutter_bg: Color::from_rgb8(0x16, 0x1F, 0x22),
                code_bg: Color::from_rgb8(0x1A, 0x23, 0x27),
                selection: Color::from_rgba8(0x1D, 0x9E, 0x75, 0.30),
            }
        } else {
            Self {
                comment: Color::from_rgb8(0x64, 0x74, 0x8B),
                keyword: Color::from_rgb8(0x6D, 0x28, 0xD9),
                func: Color::from_rgb8(0x0D, 0x7A, 0x5F),
                type_name: Color::from_rgb8(0x03, 0x69, 0xA1),
                string_val: Color::from_rgb8(0xB4, 0x53, 0x09),
                number_val: Color::from_rgb8(0x1D, 0x4E, 0xD8),
                hex_val: Color::from_rgb8(0xBE, 0x18, 0x5D),
                punct: Color::from_rgb8(0x64, 0x74, 0x8B),
                plain: Color::from_rgb8(0x11, 0x18, 0x27),
                line_num: Color::from_rgb8(0x94, 0xA3, 0xB8),
                header_bg: Color::from_rgb8(0xEB, 0xF1, 0xEE),
                gutter_bg: Color::from_rgb8(0xF1, 0xF5, 0xF3),
                code_bg: Color::from_rgb8(0xF7, 0xFA, 0xF9),
                selection: Color::from_rgba8(0x1D, 0x9E, 0x75, 0.22),
            }
        }
    }
}

fn bold_mono() -> Font {
    Font {
        weight: font::Weight::Semibold,
        ..mono_font()
    }
}

/// Visual column width (counts wide CJK glyphs as 2 monospace cells).
fn visual_cols(line: &str) -> usize {
    line.chars()
        .map(|c| if c.is_ascii() { 1 } else { 2 })
        .sum()
}

/// Render a formatted, syntax-highlighted, line-numbered code card for CSS / Tailwind / Rust Iced.
pub(super) fn view_handoff_code_card<'a>(
    snippet: &str,
    lang: HandoffCodeLang,
    unit_label: &'a str,
    p: Palette,
) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.5;
    let sp = CodeSyntaxPalette::for_theme(dark);
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let line_count = snippet.lines().count().max(1);
    let max_cols = snippet.lines().map(visual_cols).max().unwrap_or(20);
    let code_min_w = (max_cols as f32 * 6.5 + 16.0).max(176.0);

    let gutter_nums: String = (1..=line_count)
        .map(|n| format!("{n:>2}"))
        .collect::<Vec<_>>()
        .join("\n");

    let spans = match lang {
        HandoffCodeLang::Css => tokenize_css(snippet, sp),
        HandoffCodeLang::Tailwind => tokenize_tailwind(snippet, sp),
        HandoffCodeLang::Iced => tokenize_rust_iced(snippet, sp),
    };

    let code_view = selectable_rich_text(
        spans,
        10.5,
        16.5,
        f32::INFINITY,
        mono_font(),
        sp.plain,
        sp.selection,
    );

    let header = container(
        row![
            container(
                text(lang.label())
                    .size(9.5)
                    .font(bold_font())
                    .wrapping(text::Wrapping::None)
                    .color(brand_deep),
            )
            .padding([2, 6])
            .style(move |_| flat_surface(p.brand_soft, 5.0.into())),
            text(format!("{line_count} 行 · {unit_label}"))
                .size(9.8)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(ink3),
            space::horizontal(),
            button(
                text("复制代码")
                    .size(10.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 8])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 5.0.into()))
            .on_press(Message::Design(DesignMessage::CopyHandoffCode)),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([5, 8])
    .style(move |_| flat_surface(sp.header_bg, 0.0.into()));

    let code_scroll = scrollable(
        container(code_view)
            .width(Length::Fixed(code_min_w))
            .padding([8, 10]),
    )
    .direction(scrollable::Direction::Horizontal(
        scrollable::Scrollbar::new().width(5).scroller_width(4),
    ))
    .width(Length::Fill);

    let body = row![
        container(
            text(gutter_nums)
                .size(10.5)
                .line_height(text::LineHeight::Absolute(Pixels(16.5)))
                .font(mono_font())
                .color(sp.line_num),
        )
        .padding([8, 7])
        .style(move |_| flat_surface(sp.gutter_bg, 0.0.into())),
        code_scroll,
    ]
    .spacing(0)
    .align_y(Alignment::Start);

    container(column![header, body].spacing(0).width(Length::Fill))
        .width(Length::Fill)
        .style(move |_| flat_surface(sp.code_bg, 8.0.into()))
        .clip(true)
        .into()
}

fn tokenize_css(src: &str, sp: CodeSyntaxPalette) -> Vec<OwnedTextSpan> {
    let mono = mono_font();
    let bm = bold_mono();
    let mut spans = Vec::with_capacity(src.len() / 4);
    for (idx, line) in src.lines().enumerate() {
        if idx > 0 {
            spans.push(OwnedTextSpan::new("\n", sp.plain, mono));
        }
        let trimmed = line.trim_start();
        let lead = line.len() - trimmed.len();
        if lead > 0 {
            spans.push(OwnedTextSpan::new(&line[..lead], sp.plain, mono));
        }
        if trimmed.starts_with("/*") {
            spans.push(OwnedTextSpan::new(trimmed, sp.comment, mono));
            continue;
        }
        // Property declaration `prop: value;`
        if let Some(colon) = trimmed.find(':')
            && !trimmed[..colon].contains('(')
            && !trimmed[..colon].contains(' ')
        {
            spans.push(OwnedTextSpan::new(&trimmed[..colon], sp.keyword, mono));
            spans.push(OwnedTextSpan::new(":", sp.punct, mono));
            tokenize_css_value(&trimmed[colon + 1..], sp, mono, bm, &mut spans);
        } else {
            tokenize_css_value(trimmed, sp, mono, bm, &mut spans);
        }
    }
    spans
}

fn tokenize_css_value(
    val: &str,
    sp: CodeSyntaxPalette,
    mono: Font,
    bm: Font,
    spans: &mut Vec<OwnedTextSpan>,
) {
    let bytes = val.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let s = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            spans.push(OwnedTextSpan::new(&val[s..i], sp.plain, mono));
        } else if b == b'#' {
            let s = i;
            i += 1;
            while i < len && bytes[i].is_ascii_hexdigit() {
                i += 1;
            }
            spans.push(OwnedTextSpan::new(&val[s..i], sp.hex_val, bm));
        } else if b.is_ascii_digit() || (b == b'-' && i + 1 < len && bytes[i + 1].is_ascii_digit())
        {
            let s = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'%'))
            {
                i += 1;
            }
            spans.push(OwnedTextSpan::new(&val[s..i], sp.number_val, mono));
        } else if matches!(b, b'(' | b')' | b',' | b';' | b':') {
            spans.push(OwnedTextSpan::new(&val[i..i + 1], sp.punct, mono));
            i += 1;
        } else if b.is_ascii_alphabetic() || b == b'-' {
            let s = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
                i += 1;
            }
            let tok = &val[s..i];
            let col = if i < len && bytes[i] == b'(' {
                sp.func
            } else {
                sp.string_val
            };
            spans.push(OwnedTextSpan::new(tok, col, mono));
        } else {
            let ch = val[i..].chars().next().unwrap();
            let clen = ch.len_utf8();
            spans.push(OwnedTextSpan::new(&val[i..i + clen], sp.plain, mono));
            i += clen;
        }
    }
}

fn tokenize_tailwind(src: &str, sp: CodeSyntaxPalette) -> Vec<OwnedTextSpan> {
    let mono = mono_font();
    let bm = bold_mono();
    let mut spans = Vec::with_capacity(src.len() / 4);
    for (idx, line) in src.lines().enumerate() {
        if idx > 0 {
            spans.push(OwnedTextSpan::new("\n", sp.plain, mono));
        }
        let trimmed = line.trim_start();
        let lead = line.len() - trimmed.len();
        if lead > 0 {
            spans.push(OwnedTextSpan::new(&line[..lead], sp.plain, mono));
        }
        if let Some(rest) = trimmed.strip_prefix("className=") {
            spans.push(OwnedTextSpan::new("className", sp.keyword, mono));
            spans.push(OwnedTextSpan::new("=", sp.punct, mono));
            spans.push(OwnedTextSpan::new(rest, sp.string_val, mono));
            continue;
        }
        if trimmed == "\"" {
            spans.push(OwnedTextSpan::new("\"", sp.string_val, mono));
            continue;
        }
        // Highlight each utility class token (`prefix-[#HEX]` / `prefix-[24px]` / `bg-gradient-to-br`)
        let mut first = true;
        for token in trimmed.split(' ') {
            if !first {
                spans.push(OwnedTextSpan::new(" ", sp.plain, mono));
            }
            first = false;
            if let Some(lb) = token.find('[')
                && let Some(rb) = token.rfind(']')
                && rb > lb
            {
                spans.push(OwnedTextSpan::new(&token[..lb], sp.func, mono));
                spans.push(OwnedTextSpan::new("[", sp.punct, mono));
                let inner = &token[lb + 1..rb];
                if inner.starts_with('#') {
                    spans.push(OwnedTextSpan::new(inner, sp.hex_val, bm));
                } else {
                    spans.push(OwnedTextSpan::new(inner, sp.number_val, mono));
                }
                spans.push(OwnedTextSpan::new(&token[rb..], sp.punct, mono));
            } else {
                spans.push(OwnedTextSpan::new(token, sp.func, mono));
            }
        }
    }
    spans
}

fn tokenize_rust_iced(src: &str, sp: CodeSyntaxPalette) -> Vec<OwnedTextSpan> {
    let mono = mono_font();
    let bm = bold_mono();
    let mut spans = Vec::with_capacity(src.len() / 4);
    for (idx, line) in src.lines().enumerate() {
        if idx > 0 {
            spans.push(OwnedTextSpan::new("\n", sp.plain, mono));
        }
        let trimmed = line.trim_start();
        let lead = line.len() - trimmed.len();
        if lead > 0 {
            spans.push(OwnedTextSpan::new(&line[..lead], sp.plain, mono));
        }
        if trimmed.starts_with("//") {
            spans.push(OwnedTextSpan::new(trimmed, sp.comment, mono));
            continue;
        }
        let bytes = trimmed.as_bytes();
        let len = bytes.len();
        let mut i = 0usize;
        while i < len {
            let b = bytes[i];
            if b.is_ascii_whitespace() {
                let s = i;
                while i < len && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                spans.push(OwnedTextSpan::new(&trimmed[s..i], sp.plain, mono));
            } else if b == b'"' {
                let s = i;
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                spans.push(OwnedTextSpan::new(&trimmed[s..i], sp.string_val, mono));
            } else if b == b'0' && i + 1 < len && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X') {
                let s = i;
                i += 2;
                while i < len && bytes[i].is_ascii_hexdigit() {
                    i += 1;
                }
                spans.push(OwnedTextSpan::new(&trimmed[s..i], sp.hex_val, bm));
            } else if b.is_ascii_digit() {
                let s = i;
                i += 1;
                while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                spans.push(OwnedTextSpan::new(&trimmed[s..i], sp.number_val, mono));
            } else if b.is_ascii_alphabetic() || b == b'_' {
                let s = i;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let tok = &trimmed[s..i];
                let col = if matches!(tok, "move" | "let" | "fn" | "pub" | "if" | "else") {
                    sp.keyword
                } else if tok.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                    sp.type_name
                } else if i < len && bytes[i] == b'(' {
                    sp.func
                } else {
                    sp.plain
                };
                spans.push(OwnedTextSpan::new(tok, col, mono));
            } else if matches!(
                b,
                b'(' | b')' | b'{' | b'}' | b'[' | b']' | b'.' | b',' | b':' | b';' | b'|'
            ) {
                spans.push(OwnedTextSpan::new(&trimmed[i..i + 1], sp.punct, mono));
                i += 1;
            } else {
                let ch = trimmed[i..].chars().next().unwrap();
                let clen = ch.len_utf8();
                spans.push(OwnedTextSpan::new(&trimmed[i..i + clen], sp.plain, mono));
                i += clen;
            }
        }
    }
    spans
}
