//! Native, zero-glitch GPUI Markdown renderer 1:1 with QuickAgent's React `MarkdownText`.
//!
//! Advantages over `gpui-component`'s async `TextView::markdown`:
//! - Renders synchronously with zero layout flicker and zero dropped list items
//! - Styled 1:1 with `codex-theme.css` (headings, inline code pills, fenced code blocks with
//!   copy button, bullet/numbered lists, blockquotes)
//! - Workspace file links (`[label](src/foo.rs#L10-L20)`) render in Codex reading blue
//!   (`#1f6feb` / `#6ea8fe`) and **open directly in `CodexRightPanel` `预览` editor on click**!

use crate::{app::QuickAgentApp, theme::QuickPalette};
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, UnderlineStyle, div, px,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Code(String),
    Link { label: String, url: String },
}

/// Parse inline Markdown (`**bold**`, `` `code` ``, `[label](url)`, ``[`code`](url)``) cleanly.
pub fn parse_inline_spans(input: &str) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;

    let flush_buf = |buf: &mut String, out: &mut Vec<InlineSpan>| {
        if !buf.is_empty() {
            out.push(InlineSpan::Text(std::mem::take(buf)));
        }
    };

    while i < bytes.len() {
        // 1. Link: [label](url) or [`label`](url)
        if bytes[i] == b'[' {
            if let Some(close_bracket) = input[i + 1..].find("](") {
                let label_raw = &input[i + 1..i + 1 + close_bracket];
                let url_start = i + 1 + close_bracket + 2;
                if !label_raw.contains('\n')
                    && let Some(close_paren) = input[url_start..].find(')')
                {
                    let url = &input[url_start..url_start + close_paren];
                    if !url.contains('\n') && !url.is_empty() {
                        flush_buf(&mut buf, &mut out);
                        let clean_label = label_raw
                            .strip_prefix('`')
                            .and_then(|s| s.strip_suffix('`'))
                            .unwrap_or(label_raw);
                        out.push(InlineSpan::Link {
                            label: clean_label.to_owned(),
                            url: url.to_owned(),
                        });
                        i = url_start + close_paren + 1;
                        continue;
                    }
                }
            }
        }

        // 2. Bold: **text**
        if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            if let Some(end_rel) = input[i + 2..].find("**") {
                let inner = &input[i + 2..i + 2 + end_rel];
                if !inner.is_empty() && !inner.contains('\n') {
                    flush_buf(&mut buf, &mut out);
                    out.push(InlineSpan::Bold(inner.to_owned()));
                    i += 2 + end_rel + 2;
                    continue;
                }
            }
        }

        // 3. Inline code: `code`
        if bytes[i] == b'`' {
            if let Some(end_rel) = input[i + 1..].find('`') {
                let inner = &input[i + 1..i + 1 + end_rel];
                if !inner.is_empty() && !inner.contains('\n') {
                    flush_buf(&mut buf, &mut out);
                    out.push(InlineSpan::Code(inner.to_owned()));
                    i += 1 + end_rel + 1;
                    continue;
                }
            }
        }

        let ch = input[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }

    flush_buf(&mut buf, &mut out);
    out
}

/// Extract clean relative/workspace path from a markdown link target (`src/foo.rs#L10-L20` or `file:///...`).
pub fn link_target_to_file_path(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.starts_with('#')
    {
        return None;
    }
    let no_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let no_query = no_frag.split('?').next().unwrap_or(no_frag);
    let path = no_query
        .strip_prefix("file:///")
        .or_else(|| no_query.strip_prefix("file://"))
        .unwrap_or(no_query);
    if path.is_empty() {
        return None;
    }
    Some(path.to_owned())
}

fn render_rich_inline(
    text: &str,
    base_id: usize,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> AnyElement {
    let spans = parse_inline_spans(text);
    let has_links = spans
        .iter()
        .any(|s| matches!(s, InlineSpan::Link { .. }));

    if !has_links {
        // Pure StyledText with bold + inline code pill highlights — wraps seamlessly across lines!
        let mut full = String::new();
        let mut highlights = Vec::new();
        for span in spans {
            match span {
                InlineSpan::Text(t) => full.push_str(&t),
                InlineSpan::Bold(t) => {
                    let start = full.len();
                    full.push_str(&t);
                    highlights.push((
                        start..full.len(),
                        HighlightStyle {
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    ));
                }
                InlineSpan::Code(t) => {
                    let start = full.len();
                    full.push(' ');
                    full.push_str(&t);
                    full.push(' ');
                    highlights.push((
                        start..full.len(),
                        HighlightStyle {
                            background_color: Some(p.pill_track_bg),
                            color: Some(p.text_primary),
                            ..Default::default()
                        },
                    ));
                }
                InlineSpan::Link { label, .. } => full.push_str(&label),
            }
        }
        return StyledText::new(SharedString::from(full))
            .with_highlights(highlights)
            .into_any_element();
    }

    // Contains interactive links: render flex-wrapped inline runs so each workspace file link
    // is individually clickable and opens directly in CodexRightPanel `预览`!
    let mut parts: Vec<AnyElement> = Vec::with_capacity(spans.len());
    for (si, span) in spans.into_iter().enumerate() {
        match span {
            InlineSpan::Text(t) => {
                parts.push(div().child(t).into_any_element());
            }
            InlineSpan::Bold(t) => {
                parts.push(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t)
                        .into_any_element(),
                );
            }
            InlineSpan::Code(t) => {
                parts.push(
                    div()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(p.pill_track_bg)
                        .text_size(px(12.5))
                        .child(t)
                        .into_any_element(),
                );
            }
            InlineSpan::Link { label, url } => {
                let maybe_file = link_target_to_file_path(&url);
                let url_ext = url.clone();
                let label_len = label.len();
                parts.push(
                    div()
                        .id(("md-link", base_id * 100 + si))
                        .text_color(p.file_link)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(fp) = &maybe_file {
                                this.open_doc_in_editor(fp.clone(), window, cx);
                            } else {
                                cx.open_url(&url_ext);
                            }
                        }))
                        .child(StyledText::new(SharedString::from(label)).with_highlights([(
                            0..label_len,
                            HighlightStyle {
                                color: Some(p.file_link),
                                underline: Some(UnderlineStyle {
                                    thickness: px(1.),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            },
                        )]))
                        .into_any_element(),
                );
            }
        }
    }

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(4.))
        .children(parts)
        .into_any_element()
}

pub fn prettify_math(src: &str) -> String {
    src.replace(r"\to", "→")
        .replace(r"\rightarrow", "→")
        .replace(r"\leftarrow", "←")
        .replace(r"\Rightarrow", "⇒")
        .replace(r"\le", "≤")
        .replace(r"\leq", "≤")
        .replace(r"\ge", "≥")
        .replace(r"\geq", "≥")
        .replace(r"\ne", "≠")
        .replace(r"\neq", "≠")
        .replace(r"\approx", "≈")
        .replace(r"\times", "×")
        .replace(r"\cdot", "·")
        .replace(r"\pm", "±")
        .replace(r"\infty", "∞")
        .replace(r"\sum", "∑")
        .replace(r"\prod", "∏")
        .replace(r"\int", "∫")
        .replace(r"\sqrt", "√")
        .replace(r"\alpha", "α")
        .replace(r"\beta", "β")
        .replace(r"\gamma", "γ")
        .replace(r"\delta", "δ")
        .replace(r"\lambda", "λ")
        .replace(r"\pi", "π")
        .replace(r"\theta", "θ")
        .replace(r"\sigma", "σ")
        .replace(r"\Omega", "Ω")
}

pub fn parse_table_row(line: &str) -> Vec<String> {
    let s = line.trim().trim_start_matches('|').trim_end_matches('|');
    s.split('|').map(|cell| cell.trim().to_owned()).collect()
}

pub fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('|') && !trimmed.contains('-') {
        return false;
    }
    let cells = parse_table_row(trimmed);
    !cells.is_empty()
        && cells.iter().all(|c| {
            let t = c.trim();
            !t.is_empty() && t.chars().all(|ch| ch == '-' || ch == ':') && t.contains('-')
        })
}

pub fn render_markdown_document(
    markdown: &str,
    msg_id: usize,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> AnyElement {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut blocks: Vec<AnyElement> = Vec::new();
    let mut i = 0usize;
    let mut block_seq = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 1. Fenced code block ```lang ... ```
        if let Some(lang_raw) = trimmed.strip_prefix("```") {
            let lang = lang_raw.trim().to_owned();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let code_body = code_lines.join("\n");
            let copy_code = code_body.clone();
            let id_seed = msg_id * 1000 + block_seq;
            block_seq += 1;

            // Special visual card for Mermaid / Flow diagrams (`FlowDiagram.tsx` parity)
            if lang.eq_ignore_ascii_case("mermaid") {
                let edges: Vec<(String, String)> = code_lines
                    .iter()
                    .filter_map(|ln| {
                        let t = ln.trim();
                        if let Some((a, b)) = t.split_once("-->") {
                            Some((a.trim().to_owned(), b.trim().to_owned()))
                        } else if let Some((a, b)) = t.split_once("->") {
                            Some((a.trim().to_owned(), b.trim().to_owned()))
                        } else {
                            None
                        }
                    })
                    .collect();
                blocks.push(
                    div()
                        .w_full()
                        .min_w_0()
                        .my(px(4.))
                        .rounded(px(10.))
                        .bg(p.sidebar_bg)
                        .border_1()
                        .border_color(p.accent_border)
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .border_b_1()
                                .border_color(p.border_subtle)
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.sprout_strong)
                                        .child("Mermaid 流程图预览"),
                                )
                                .child(
                                    div()
                                        .id(("md-code-copy", id_seed))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(5.))
                                        .text_size(px(11.))
                                        .text_color(p.text_muted)
                                        .cursor_pointer()
                                        .hover(move |s| {
                                            s.bg(p.hover_bg).text_color(p.text_primary)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_code.clone(),
                                            ));
                                            this.toast = Some("已复制 Mermaid 源码".into());
                                            cx.notify();
                                        }))
                                        .child("复制源码"),
                                ),
                        )
                        .child(if !edges.is_empty() {
                            div()
                                .p(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .children(edges.into_iter().map(|(a, b)| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .px(px(8.))
                                                .py(px(3.))
                                                .rounded(px(6.))
                                                .bg(p.card_bg)
                                                .border_1()
                                                .border_color(p.card_border)
                                                .text_size(px(12.))
                                                .text_color(p.text_primary)
                                                .child(a),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(p.sprout_strong)
                                                .child("→"),
                                        )
                                        .child(
                                            div()
                                                .px(px(8.))
                                                .py(px(3.))
                                                .rounded(px(6.))
                                                .bg(p.card_bg)
                                                .border_1()
                                                .border_color(p.card_border)
                                                .text_size(px(12.))
                                                .text_color(p.text_primary)
                                                .child(b),
                                        )
                                }))
                                .into_any_element()
                        } else {
                            div()
                                .px(px(12.))
                                .py(px(10.))
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(p.text_primary)
                                .child(code_body)
                                .into_any_element()
                        })
                        .into_any_element(),
                );
                continue;
            }

            blocks.push(
                div()
                    .w_full()
                    .min_w_0()
                    .my(px(4.))
                    .rounded(px(10.))
                    .bg(p.sidebar_bg)
                    .border_1()
                    .border_color(p.border_subtle)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .border_b_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_muted)
                                    .child(if lang.is_empty() {
                                        "code".to_owned()
                                    } else {
                                        lang
                                    }),
                            )
                            .child(
                                div()
                                    .id(("md-code-copy", id_seed))
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(5.))
                                    .text_size(px(11.))
                                    .text_color(p.text_muted)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.hover_bg).text_color(p.text_primary))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_code.clone(),
                                        ));
                                        this.toast = Some("已复制代码块".into());
                                        cx.notify();
                                    }))
                                    .child("复制"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px(px(12.))
                            .py(px(10.))
                            .text_size(px(12.5))
                            .line_height(px(19.))
                            .text_color(p.text_primary)
                            .child(code_body),
                    )
                    .into_any_element(),
            );
            continue;
        }

        // 1b. Display Math Block `$$ ... $$`
        if trimmed.starts_with("$$") {
            let mut math_lines = Vec::new();
            let rest = trimmed.trim_start_matches("$$").trim();
            if let Some(inline_end) = rest.strip_suffix("$$") {
                math_lines.push(inline_end.trim().to_owned());
                i += 1;
            } else {
                if !rest.is_empty() {
                    math_lines.push(rest.to_owned());
                }
                i += 1;
                while i < lines.len() && !lines[i].trim().starts_with("$$") {
                    math_lines.push(lines[i].trim().to_owned());
                    i += 1;
                }
                if i < lines.len() {
                    i += 1;
                }
            }
            let pretty = prettify_math(&math_lines.join("\n"));
            block_seq += 1;
            blocks.push(
                div()
                    .w_full()
                    .my(px(4.))
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(9.))
                    .bg(p.sidebar_bg)
                    .border_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(pretty)
                    .into_any_element(),
            );
            continue;
        }

        // 1c. GFM Markdown Table (`| a | b |` + `| --- | --- |`)
        if trimmed.contains('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1]) {
            let headers = parse_table_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let row_trim = lines[i].trim();
                if row_trim.is_empty() || !row_trim.contains('|') {
                    break;
                }
                rows.push(parse_table_row(row_trim));
                i += 1;
            }
            let cols = headers.len().max(1);
            let mut table_rows = Vec::new();
            // Header row
            let mut header_cells = Vec::new();
            for (ci, h) in headers.into_iter().enumerate() {
                let seed = msg_id * 1000 + block_seq * 50 + ci;
                header_cells.push(
                    div()
                        .flex_1()
                        .min_w(px(72.))
                        .px(px(10.))
                        .py(px(7.))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(render_rich_inline(&h, seed, p, cx)),
                );
            }
            table_rows.push(
                div()
                    .w_full()
                    .bg(p.sidebar_bg)
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .flex()
                    .children(header_cells),
            );
            for (ri, row) in rows.into_iter().enumerate() {
                let mut cells = Vec::new();
                for ci in 0..cols {
                    let txt = row.get(ci).map(String::as_str).unwrap_or("");
                    let seed = msg_id * 1000 + block_seq * 50 + (ri + 1) * 16 + ci;
                    cells.push(
                        div()
                            .flex_1()
                            .min_w(px(72.))
                            .px(px(10.))
                            .py(px(6.))
                            .text_size(px(12.5))
                            .text_color(p.text_secondary)
                            .child(render_rich_inline(txt, seed, p, cx)),
                    );
                }
                table_rows.push(
                    div()
                        .w_full()
                        .bg(if ri % 2 == 1 { p.sidebar_bg } else { p.bg_main })
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .flex()
                        .children(cells),
                );
            }
            block_seq += 1;
            blocks.push(
                div()
                    .w_full()
                    .my(px(4.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(p.border_subtle)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .children(table_rows)
                    .into_any_element(),
            );
            continue;
        }

        // 2. Headings (# / ## / ### / ####)
        if let Some(rest) = trimmed.strip_prefix("#### ") {
            let id_seed = msg_id * 1000 + block_seq;
            block_seq += 1;
            blocks.push(
                div()
                    .pt(px(6.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(render_rich_inline(rest, id_seed, p, cx))
                    .into_any_element(),
            );
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            let id_seed = msg_id * 1000 + block_seq;
            block_seq += 1;
            blocks.push(
                div()
                    .pt(px(8.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(render_rich_inline(rest, id_seed, p, cx))
                    .into_any_element(),
            );
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("## ") {
            let id_seed = msg_id * 1000 + block_seq;
            block_seq += 1;
            blocks.push(
                div()
                    .pt(px(10.))
                    .text_size(px(16.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(render_rich_inline(rest, id_seed, p, cx))
                    .into_any_element(),
            );
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("# ") {
            let id_seed = msg_id * 1000 + block_seq;
            block_seq += 1;
            blocks.push(
                div()
                    .pt(px(10.))
                    .text_size(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.text_primary)
                    .child(render_rich_inline(rest, id_seed, p, cx))
                    .into_any_element(),
            );
            i += 1;
            continue;
        }

        // 3. Horizontal rule
        if trimmed == "---" || trimmed == "***" {
            blocks.push(
                div()
                    .w_full()
                    .h(px(1.))
                    .my(px(6.))
                    .bg(p.border_subtle)
                    .into_any_element(),
            );
            i += 1;
            continue;
        }

        // 4. Bullet list item (`- ` or `* `)
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let id_seed = msg_id * 1000 + block_seq;
            block_seq += 1;
            blocks.push(
                div()
                    .w_full()
                    .min_w_0()
                    .pl(px(6.))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .pt(px(8.))
                            .child(
                                div()
                                    .w(px(5.))
                                    .h(px(5.))
                                    .rounded_full()
                                    .bg(p.text_secondary),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.))
                            .line_height(px(23.))
                            .text_color(p.text_primary)
                            .child(render_rich_inline(rest, id_seed, p, cx)),
                    )
                    .into_any_element(),
            );
            i += 1;
            continue;
        }

        // 5. Ordered list item (`1. `)
        if let Some(dot_pos) = trimmed.find(". ")
            && dot_pos > 0
            && dot_pos <= 3
            && trimmed[..dot_pos].chars().all(|c| c.is_ascii_digit())
        {
            let num = &trimmed[..dot_pos];
            let rest = &trimmed[dot_pos + 2..];
            let id_seed = msg_id * 1000 + block_seq;
            block_seq += 1;
            blocks.push(
                div()
                    .w_full()
                    .min_w_0()
                    .pl(px(4.))
                    .flex()
                    .items_start()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_muted)
                            .child(format!("{num}.")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.))
                            .line_height(px(23.))
                            .text_color(p.text_primary)
                            .child(render_rich_inline(rest, id_seed, p, cx)),
                    )
                    .into_any_element(),
            );
            i += 1;
            continue;
        }

        // 6. Blockquote (`> `)
        if let Some(rest) = trimmed.strip_prefix("> ") {
            let id_seed = msg_id * 1000 + block_seq;
            block_seq += 1;
            blocks.push(
                div()
                    .w_full()
                    .min_w_0()
                    .pl(px(12.))
                    .py(px(2.))
                    .border_l_2()
                    .border_color(p.card_border)
                    .text_size(px(13.5))
                    .line_height(px(22.))
                    .text_color(p.text_secondary)
                    .child(render_rich_inline(rest, id_seed, p, cx))
                    .into_any_element(),
            );
            i += 1;
            continue;
        }

        // 7. Standard paragraph (join consecutive plain lines)
        let mut para = String::from(trimmed);
        i += 1;
        while i < lines.len() {
            let next = lines[i].trim();
            if next.is_empty()
                || next.starts_with('#')
                || next.starts_with("```")
                || next.starts_with("- ")
                || next.starts_with("* ")
                || next.starts_with("> ")
                || next == "---"
            {
                break;
            }
            para.push('\n');
            para.push_str(next);
            i += 1;
        }
        let id_seed = msg_id * 1000 + block_seq;
        block_seq += 1;
        blocks.push(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(14.))
                .line_height(px(23.))
                .text_color(p.text_primary)
                .child(render_rich_inline(&para, id_seed, p, cx))
                .into_any_element(),
        );
    }

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(6.))
        .children(blocks)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bold_code_and_workspace_links() {
        let spans = parse_inline_spans(
            "- **唤醒链**：[`routes.rs`](src/server/routes.rs#L10-L20) 与 `continue_task`",
        );
        assert!(spans.contains(&InlineSpan::Bold("唤醒链".into())));
        assert!(spans.contains(&InlineSpan::Link {
            label: "routes.rs".into(),
            url: "src/server/routes.rs#L10-L20".into(),
        }));
        assert!(spans.contains(&InlineSpan::Code("continue_task".into())));
        assert_eq!(
            link_target_to_file_path("src/server/routes.rs#L10-L20").as_deref(),
            Some("src/server/routes.rs")
        );
        assert_eq!(link_target_to_file_path("https://example.com"), None);
    }

    #[test]
    fn parses_gfm_tables_and_prettifies_math() {
        assert!(is_table_separator("| --- | :---: | ---: |"));
        assert!(!is_table_separator("| a | b |"));
        assert_eq!(parse_table_row("| 名称 | 状态 |"), vec!["名称", "状态"]);
        assert_eq!(prettify_math(r"\alpha \to \beta \le \infty"), "α → β ≤ ∞");
    }
}
