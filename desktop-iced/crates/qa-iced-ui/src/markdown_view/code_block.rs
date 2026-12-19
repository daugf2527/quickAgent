//! Formatted, syntax-highlighted, translucent code blocks for Markdown views.
//! Uses `preview_syntax` (`iced_highlighter` / syntect) for programming languages,
//! pretty-prints minified JSON, highlights box-drawing/arrow connectors in plain
//! ASCII diagrams, and adds a clean non-selectable line-number gutter + horizontal
//! scroll for real code blocks.

use crate::icons::{UiIcon, ui_icon};
use crate::state::Message;
use crate::text_cache::MacTextCache;
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll_x, rgba};
use crate::widgets::{OwnedTextSpan, leaf_dot};
use iced::widget::text::{LineHeight, Shaping, Wrapping};
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Padding, Pixels, Shadow};

use super::{MarkdownSurfaceTokens, is_dark_palette, surface_card};

const CODE_FONT_SIZE: f32 = 12.5;
const CODE_LINE_HEIGHT: f32 = 21.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CodeBlockSpec {
    pub(super) badge: String,
    pub(super) syntax_hint: Option<String>,
    pub(super) is_plain_text: bool,
    pub(super) is_json: bool,
}

/// Normalize fenced Markdown language identifiers into display badges and `preview_syntax` hints.
/// Falls back to lightweight content sniffing when no language tag is provided.
pub(super) fn resolve_code_spec(lang: &str, code: &str) -> CodeBlockSpec {
    let raw = lang.trim();
    let lower = raw.to_ascii_lowercase();
    let explicit = match lower.as_str() {
        "" => None,
        "text" | "txt" | "plaintext" | "plain" | "ascii" | "diagram" => Some((
            if raw.is_empty() {
                "TEXT".to_owned()
            } else {
                raw.to_ascii_uppercase()
            },
            None,
            true,
            false,
        )),
        "rs" | "rust" => Some(("RUST".to_owned(), Some("snippet.rs".to_owned()), false, false)),
        "py" | "python" | "py3" => Some(("PYTHON".to_owned(), Some("snippet.py".to_owned()), false, false)),
        "js" | "javascript" | "mjs" | "cjs" => {
            Some(("JAVASCRIPT".to_owned(), Some("snippet.js".to_owned()), false, false))
        }
        "jsx" => Some(("JSX".to_owned(), Some("snippet.js".to_owned()), false, false)),
        // `syntect` default bundle highlights JS cleanly for TS/TSX when `.ts` grammar isn't bundled.
        "ts" | "typescript" | "mts" | "cts" => {
            Some(("TYPESCRIPT".to_owned(), Some("snippet.js".to_owned()), false, false))
        }
        "tsx" => Some(("TSX".to_owned(), Some("snippet.js".to_owned()), false, false)),
        "json" | "jsonc" => Some(("JSON".to_owned(), Some("snippet.json".to_owned()), false, true)),
        "toml" => Some(("TOML".to_owned(), Some("snippet.yaml".to_owned()), false, false)),
        "yaml" | "yml" => Some(("YAML".to_owned(), Some("snippet.yaml".to_owned()), false, false)),
        "sh" | "bash" | "zsh" | "shell" | "console" => {
            Some(("SHELL".to_owned(), Some("snippet.sh".to_owned()), false, false))
        }
        "ps1" | "powershell" | "pwsh" => {
            Some(("POWERSHELL".to_owned(), Some("snippet.sh".to_owned()), false, false))
        }
        "bat" | "cmd" => Some(("BATCH".to_owned(), Some("snippet.bat".to_owned()), false, false)),
        "sql" => Some(("SQL".to_owned(), Some("snippet.sql".to_owned()), false, false)),
        "html" | "htm" => Some(("HTML".to_owned(), Some("snippet.html".to_owned()), false, false)),
        "xml" | "svg" => Some((lower.to_ascii_uppercase(), Some("snippet.xml".to_owned()), false, false)),
        "css" | "scss" | "less" => {
            Some((lower.to_ascii_uppercase(), Some("snippet.css".to_owned()), false, false))
        }
        "go" | "golang" => Some(("GO".to_owned(), Some("snippet.go".to_owned()), false, false)),
        "java" => Some(("JAVA".to_owned(), Some("snippet.java".to_owned()), false, false)),
        "c" | "h" => Some(("C".to_owned(), Some("snippet.c".to_owned()), false, false)),
        "cpp" | "cc" | "cxx" | "c++" | "hpp" => {
            Some(("C++".to_owned(), Some("snippet.cpp".to_owned()), false, false))
        }
        "cs" | "csharp" | "c#" => Some(("C#".to_owned(), Some("snippet.cs".to_owned()), false, false)),
        "md" | "markdown" => {
            Some(("MARKDOWN".to_owned(), Some("snippet.md".to_owned()), false, false))
        }
        "diff" | "patch" => Some(("DIFF".to_owned(), Some("snippet.diff".to_owned()), false, false)),
        "dockerfile" | "docker" => {
            Some(("DOCKERFILE".to_owned(), Some("Dockerfile".to_owned()), false, false))
        }
        "makefile" | "make" => {
            Some(("MAKEFILE".to_owned(), Some("Makefile".to_owned()), false, false))
        }
        "rb" | "ruby" => Some(("RUBY".to_owned(), Some("snippet.rb".to_owned()), false, false)),
        "php" => Some(("PHP".to_owned(), Some("snippet.php".to_owned()), false, false)),
        "lua" => Some(("LUA".to_owned(), Some("snippet.lua".to_owned()), false, false)),
        other => Some((
            raw.to_ascii_uppercase(),
            Some(format!("snippet.{other}")),
            false,
            false,
        )),
    };

    if let Some((badge, syntax_hint, is_plain_text, is_json)) = explicit {
        return CodeBlockSpec {
            badge,
            syntax_hint,
            is_plain_text,
            is_json,
        };
    }

    // Lightweight sniff when fence has no language tag.
    let trimmed = code.trim();
    if is_structured_json(trimmed) {
        return CodeBlockSpec {
            badge: "JSON".to_owned(),
            syntax_hint: Some("snippet.json".to_owned()),
            is_plain_text: false,
            is_json: true,
        };
    }
    if looks_like_diagram(trimmed) {
        return CodeBlockSpec {
            badge: "TEXT".to_owned(),
            syntax_hint: None,
            is_plain_text: true,
            is_json: false,
        };
    }
    if let Some((badge, ext)) = sniff_code_language(trimmed) {
        return CodeBlockSpec {
            badge: badge.to_owned(),
            syntax_hint: Some(format!("snippet.{ext}")),
            is_plain_text: false,
            is_json: false,
        };
    }

    CodeBlockSpec {
        badge: "CODE".to_owned(),
        syntax_hint: None,
        is_plain_text: true,
        is_json: false,
    }
}

fn is_structured_json(trimmed: &str) -> bool {
    ((trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']')))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
}

fn looks_like_diagram(trimmed: &str) -> bool {
    trimmed.chars().any(is_diagram_glyph)
}

fn sniff_code_language(trimmed: &str) -> Option<(&'static str, &'static str)> {
    let first = trimmed.lines().find(|l| !l.trim().is_empty())?.trim();
    if first.starts_with("fn ")
        || first.starts_with("pub fn ")
        || first.starts_with("use ")
        || first.starts_with("impl ")
        || first.starts_with("struct ")
    {
        return Some(("RUST", "rs"));
    }
    if first.starts_with("def ")
        || first.starts_with("import ")
        || first.starts_with("from ")
        || first.starts_with("async def ")
    {
        return Some(("PYTHON", "py"));
    }
    if first.starts_with("function ")
        || first.starts_with("const ")
        || first.starts_with("export ")
    {
        return Some(("JAVASCRIPT", "js"));
    }
    if first.starts_with("#!/") || first.starts_with("$ ") || first.starts_with("cargo ") {
        return Some(("SHELL", "sh"));
    }
    if first.to_ascii_uppercase().starts_with("SELECT ")
        || first.to_ascii_uppercase().starts_with("CREATE TABLE ")
    {
        return Some(("SQL", "sql"));
    }
    None
}

/// Normalize line endings and pretty-print compact single-line JSON without mutating code semantics.
pub(super) fn format_code_for_display(spec: &CodeBlockSpec, raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n");
    let trimmed_end = normalized.trim_end_matches('\n');
    if spec.is_json && !trimmed_end.contains('\n') {
        let t = trimmed_end.trim();
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(t)
            && (val.is_object() || val.is_array())
            && let Ok(pretty) = serde_json::to_string_pretty(&val)
        {
            return pretty;
        }
    }
    trimmed_end.to_owned()
}

fn is_diagram_glyph(c: char) -> bool {
    matches!(
        c,
        '┌' | '┐' | '└' | '┘' | '│' | '─' | '├' | '┤' | '┬' | '┴' | '┼'
            | '╭' | '╮' | '╰' | '╯' | '═' | '║' | '╔' | '╗' | '╚' | '╝'
            | '↓' | '↑' | '←' | '→' | '▼' | '▲' | '▶' | '◀' | '↔' | '↕'
    )
}

/// Build syntax-highlighted spans for code, or connector-accented spans for plain ASCII diagrams.
pub(super) fn highlight_code_spans(
    spec: &CodeBlockSpec,
    source: &str,
    p: Palette,
    font: Font,
) -> Vec<OwnedTextSpan> {
    let dark = is_dark_palette(p);
    let fg = rgba(p.ink_1);
    if let Some(hint) = &spec.syntax_hint {
        let spans = crate::preview_syntax::code_spans(hint, source, dark, fg, font);
        if !spans.is_empty() {
            return spans;
        }
    }
    if looks_like_diagram(source) {
        return highlight_diagram_spans(source, fg, rgba(p.brand), font);
    }
    vec![OwnedTextSpan::new(source, fg, font)]
}

fn highlight_diagram_spans(
    source: &str,
    fg: Color,
    accent: Color,
    font: Font,
) -> Vec<OwnedTextSpan> {
    let mut spans = Vec::new();
    let mut start = 0;
    let mut in_glyph = false;
    for (idx, ch) in source.char_indices() {
        let glyph = is_diagram_glyph(ch);
        if idx == 0 {
            in_glyph = glyph;
            continue;
        }
        if glyph != in_glyph {
            let color = if in_glyph { accent } else { fg };
            spans.push(OwnedTextSpan::new(&source[start..idx], color, font));
            start = idx;
            in_glyph = glyph;
        }
    }
    if start < source.len() {
        let color = if in_glyph { accent } else { fg };
        spans.push(OwnedTextSpan::new(&source[start..], color, font));
    }
    spans
}

fn visual_cols(line: &str) -> usize {
    line.chars()
        .map(|c| match c {
            '\t' => 4,
            c if c.is_ascii() => 1,
            c if is_diagram_glyph(c) => 1,
            _ => 2,
        })
        .sum()
}

fn is_vertical_arrow_line(line: &str) -> bool {
    let t = line.trim();
    matches!(t, "↓" | "⬇" | "▼" | "→" | "↓ ↓")
        || (!t.is_empty() && t.chars().all(|c| matches!(c, '↓' | '⬇' | '▼' | '│' | ' ')))
            && t.chars().any(|c| matches!(c, '↓' | '⬇' | '▼'))
}

fn has_box_drawing(source: &str) -> bool {
    source.chars().any(|c| {
        matches!(
            c,
            '┌' | '┐' | '└' | '┘' | '─' | '├' | '┤' | '┬' | '┴' | '┼'
                | '╭' | '╮' | '╰' | '╯' | '═' | '║' | '╔' | '╗' | '╚' | '╝'
        )
    })
}

/// Detect pure linear vertical step flows (`步骤A\n↓\n步骤B\n↓\n...`) so they can
/// render as calm editorial paper timelines instead of raw monospace code boxes.
pub(super) fn parse_vertical_flow(source: &str) -> Option<Vec<String>> {
    if has_box_drawing(source) {
        return None;
    }
    let lines: Vec<&str> = source
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() < 5 || lines.len() % 2 == 0 {
        return None;
    }
    let mut steps = Vec::with_capacity((lines.len() + 1) / 2);
    for (idx, line) in lines.iter().enumerate() {
        if idx % 2 == 0 {
            if is_vertical_arrow_line(line) || line.len() > 160 {
                return None;
            }
            steps.push((*line).to_owned());
        } else if !is_vertical_arrow_line(line) {
            return None;
        }
    }
    (steps.len() >= 3).then_some(steps)
}

fn render_step_column<'a>(
    items: Vec<(usize, String)>,
    col_w: f32,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let dark = is_dark_palette(p);
    let node_bg = p.brand_mist;
    let node_border = Color::from_rgba8(p.brand[0], p.brand[1], p.brand[2], if dark { 0.40 } else { 0.30 });
    let node_fg = rgba(p.brand_deep);
    let rail_color = Color::from_rgba8(p.brand[0], p.brand[1], p.brand[2], if dark { 0.36 } else { 0.30 });
    let text_w = (col_w - 30.0).max(80.0);
    let total = items.len();
    let mut col = column![].spacing(0);
    for (idx, (step_no, label)) in items.into_iter().enumerate() {
        let is_last = idx + 1 == total;
        let node = container(
            text(step_no.to_string())
                .size(10.0)
                .font(crate::views::semibold_font())
                .wrapping(Wrapping::None)
                .color(node_fg),
        )
        .width(Length::Fixed(19.0))
        .height(Length::Fixed(19.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| container::Style {
            background: Some(Background::Color(node_bg)),
            border: Border {
                color: node_border,
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
            ..container::Style::default()
        });

        let rail: Element<'a, Message> = if is_last {
            container(node).width(Length::Fixed(20.0)).into()
        } else {
            // Safe deterministic connector height for single/two-line steps inside scrolling transcript.
            let est_units: usize = label.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
            let est_lines = ((est_units as f32 * 6.8) / text_w).ceil().max(1.0) as usize;
            let conn_h = 14.0 + (est_lines.saturating_sub(1) as f32 * 18.0);
            column![
                node,
                container(
                    container(space())
                        .width(Length::Fixed(1.2))
                        .height(Length::Fixed(conn_h))
                        .style(move |_| flat_surface(rail_color, 0.0.into())),
                )
                .width(Length::Fixed(20.0))
                .align_x(Alignment::Center),
            ]
            .spacing(0)
            .width(Length::Fixed(20.0))
            .align_x(Alignment::Center)
            .into()
        };

        let label_el = cache.render_selectable_text(
            &label,
            12.8,
            19.0,
            text_w,
            p.ink_1,
            cosmic_text::Weight::MEDIUM,
            false,
        );
        col = col.push(
            row![rail, label_el]
                .spacing(10)
                .align_y(Alignment::Start),
        );
    }
    col.width(Length::Fixed(col_w)).into()
}

fn render_vertical_flow<'a>(
    steps: Vec<String>,
    max_width: f32,
    p: Palette,
    surface: MarkdownSurfaceTokens,
    cache: &MacTextCache,
    copy_msg: Message,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let step_count = steps.len();

    let copy_btn = button(
        row![
            ui_icon(UiIcon::Copy, 12.0, ink3),
            text("复制")
                .size(11.0)
                .wrapping(Wrapping::None)
                .shaping(Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([2, 7])
    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
    .on_press(copy_msg);

    let toolbar = row![
        leaf_dot(5.5, brand),
        text(format!("流程步骤 · 共 {step_count} 步"))
            .size(11.0)
            .shaping(Shaping::Advanced)
            .color(ink3),
        space::horizontal(),
        copy_btn,
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let rule = container(space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_| flat_surface(surface.table_divider, 0.0.into()));

    let numbered: Vec<(usize, String)> = steps
        .into_iter()
        .enumerate()
        .map(|(i, s)| (i + 1, s))
        .collect();

    let body: Element<'a, Message> = if max_width >= 480.0 && numbered.len() >= 6 {
        let gap = 24.0;
        let col_w = ((max_width - 8.0 - gap) / 2.0).max(160.0);
        let mid = numbered.len().div_ceil(2);
        let left = numbered[..mid].to_vec();
        let right = numbered[mid..].to_vec();
        row![
            render_step_column(left, col_w, p, cache),
            render_step_column(right, col_w, p, cache),
        ]
        .spacing(gap)
        .align_y(Alignment::Start)
        .into()
    } else {
        let col_w = (max_width - 8.0).max(160.0);
        render_step_column(numbered, col_w, p, cache)
    };

    container(
        column![toolbar, rule, body]
            .spacing(10)
            .width(Length::Fill),
    )
    .width(Length::Fixed(max_width))
    .padding(Padding {
        top: 4.0,
        right: 4.0,
        bottom: 6.0,
        left: 2.0,
    })
    .into()
}

pub(super) fn render_code_block<'a>(
    lang: &str,
    code: &str,
    max_width: f32,
    p: Palette,
    surface: MarkdownSurfaceTokens,
    cache: &MacTextCache,
    on_copy: impl Fn(String) -> Message,
) -> Element<'a, Message> {
    let spec = resolve_code_spec(lang, code);
    let display_code = format_code_for_display(&spec, code);
    let copy_payload = if spec.is_json {
        display_code.clone()
    } else {
        code.to_owned()
    };
    let copy_msg = on_copy(copy_payload);

    if spec.is_plain_text
        && let Some(steps) = parse_vertical_flow(&display_code)
    {
        return render_vertical_flow(steps, max_width, p, surface, cache, copy_msg);
    }

    let dark = is_dark_palette(p);
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let mono = crate::views::mono_font();

    let line_count = display_code.lines().count().max(1);
    let show_gutter = !spec.is_plain_text && line_count >= 2;
    let gutter_digits = line_count.to_string().len().max(2);
    let gutter_w = if show_gutter {
        (gutter_digits as f32 * 7.8 + 16.0).max(34.0)
    } else {
        0.0
    };

    let body_viewport_w = (max_width - 2.0 - gutter_w).max(160.0);
    let max_cols = display_code.lines().map(visual_cols).max().unwrap_or(16);
    let natural_code_w = max_cols as f32 * 7.6 + 32.0;
    let needs_hscroll = natural_code_w > body_viewport_w;
    let code_inner_w = if needs_hscroll {
        natural_code_w
    } else {
        (body_viewport_w - 28.0).max(120.0)
    };

    let spans = highlight_code_spans(&spec, &display_code, p, mono);
    let code_el = cache.render_selectable_owned_spans(
        spans,
        CODE_FONT_SIZE,
        CODE_LINE_HEIGHT,
        if needs_hscroll { f32::INFINITY } else { code_inner_w },
        mono,
        ink1,
    );

    let copy_hover = Color::from_rgba8(
        p.brand[0],
        p.brand[1],
        p.brand[2],
        if dark { 0.18 } else { 0.10 },
    );

    let header = container(
        row![
            text(format!("{} · {line_count} 行", spec.badge))
                .size(10.5)
                .font(mono)
                .wrapping(Wrapping::None)
                .shaping(Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
            button(
                row![
                    ui_icon(UiIcon::Copy, 11.5, ink3),
                    text("复制")
                        .size(11.0)
                        .wrapping(Wrapping::None)
                        .shaping(Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([2, 7])
            .style(flat_button(Color::TRANSPARENT, copy_hover, ink1, 6.0.into()))
            .on_press(copy_msg),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding {
        top: 8.0,
        right: 12.0,
        bottom: 2.0,
        left: 14.0,
    });

    let code_padded = container(code_el)
        .padding(Padding {
            top: 4.0,
            right: 14.0,
            bottom: 12.0,
            left: if show_gutter { 6.0 } else { 14.0 },
        })
        .width(if needs_hscroll {
            Length::Fixed(natural_code_w)
        } else {
            Length::Fill
        });

    let code_pane: Element<'a, Message> = if needs_hscroll {
        paper_scroll_x(
            container(code_padded).padding(Padding {
                bottom: 4.0,
                ..Padding::ZERO
            }),
            p,
        )
        .width(Length::Fill)
        .into()
    } else {
        code_padded.into()
    };

    let body: Element<'a, Message> = if show_gutter {
        let gutter_text: String = (1..=line_count)
            .map(|n| format!("{n:>gutter_digits$}"))
            .collect::<Vec<_>>()
            .join("\n");
        let gutter = container(
            text(gutter_text)
                .size(CODE_FONT_SIZE)
                .line_height(LineHeight::Absolute(Pixels(CODE_LINE_HEIGHT)))
                .font(mono)
                .wrapping(Wrapping::None)
                .color(ink4),
        )
        .width(Length::Fixed(gutter_w))
        .align_x(Alignment::End)
        .padding(Padding {
            top: 4.0,
            right: 8.0,
            bottom: 12.0,
            left: 8.0,
        });
        row![gutter, code_pane]
            .spacing(0)
            .align_y(Alignment::Start)
            .width(Length::Fill)
            .into()
    } else {
        code_pane
    };

    container(column![header, body].spacing(0).width(Length::Fill))
        .width(Length::Fixed(max_width))
        .style(move |_| {
            surface_card(
                surface.code_bg,
                surface.card_border,
                surface.card_border_width,
                surface.card_shadow,
                12.0.into(),
            )
        })
        .into()
}
