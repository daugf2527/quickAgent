//! Pure-Paper Markdown block parser & Mac-2x iced renderer.
//! Renders headings, inline bold/italic/code, fenced code blocks (with copy),
//! task/bullet/numbered lists, blockquotes, tables, and clickable file/URL links
//! with zero box borders — pure typographic hierarchy and flat tonal fills.

use crate::font_engine::TextSpan;
use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::kernel::DownloadAssetSource;
use crate::state::{LightboxItem, Message};
use crate::text_cache::MacTextCache;
use crate::theme::{Palette, flat_button, flat_surface, ghost_button, rgba};
use crate::widgets::leaf_dot;
use cosmic_text::Weight as CosmicWeight;
use iced::widget::{Id, button, column, container, image, row, space, svg, text};
use iced::{Alignment, Color, ContentFit, Element, Length, Padding};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    Code { lang: String, code: String },
    Math(String),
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

        // Display math block `$$ ... $$` or `\[ ... \]`
        if let Some(rest) = trimmed.strip_prefix("$$") {
            let rest_trim = rest.trim();
            if let Some(single) = rest_trim.strip_suffix("$$")
                && !single.trim().is_empty()
            {
                blocks.push(MdBlock::Math(single.trim().to_string()));
                i += 1;
                continue;
            }
            i += 1;
            let mut math_lines = Vec::new();
            if !rest_trim.is_empty() {
                math_lines.push(rest_trim);
            }
            while i < lines.len() {
                let cur = lines[i].trim();
                if let Some(before_end) = cur.strip_suffix("$$") {
                    if !before_end.trim().is_empty() {
                        math_lines.push(before_end.trim());
                    }
                    i += 1;
                    break;
                }
                math_lines.push(lines[i]);
                i += 1;
            }
            let body = math_lines.join("\n").trim().to_string();
            if !body.is_empty() {
                blocks.push(MdBlock::Math(body));
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(r"\[") {
            let rest_trim = rest.trim();
            if let Some(single) = rest_trim.strip_suffix(r"\]")
                && !single.trim().is_empty()
            {
                blocks.push(MdBlock::Math(single.trim().to_string()));
                i += 1;
                continue;
            }
            i += 1;
            let mut math_lines = Vec::new();
            if !rest_trim.is_empty() {
                math_lines.push(rest_trim);
            }
            while i < lines.len() {
                let cur = lines[i].trim();
                if let Some(before_end) = cur.strip_suffix(r"\]") {
                    if !before_end.trim().is_empty() {
                        math_lines.push(before_end.trim());
                    }
                    i += 1;
                    break;
                }
                math_lines.push(lines[i]);
                i += 1;
            }
            let body = math_lines.join("\n").trim().to_string();
            if !body.is_empty() {
                blocks.push(MdBlock::Math(body));
            }
            continue;
        }

        // Horizontal rule
        if trimmed == "---" || trimmed == "___"
            || (trimmed.len() >= 3 && trimmed.bytes().all(|b| b == b'*')) {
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
                || next.starts_with("$$")
                || next.starts_with(r"\[")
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
    math: bool,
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
                math: false,
                is_link: false,
            });
        }
    };

    while i < n {
        // Escaped dollar `\$` -> literal `$` (never opens math)
        if chars[i] == '\\' && i + 1 < n && chars[i + 1] == '$' {
            buf.push('$');
            i += 2;
            continue;
        }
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
                    math: false,
                    is_link: false,
                });
                i += end + 2;
                continue;
            }
        }
        // Inline LaTeX math `\(...\)`
        if chars[i] == '\\' && i + 1 < n && chars[i + 1] == '(' {
            if let Some(end) = (i + 2..n.saturating_sub(1))
                .find(|&k| chars[k] == '\\' && chars[k + 1] == ')')
            {
                let raw_math: String = chars[i + 2..end].iter().collect();
                if !raw_math.trim().is_empty() {
                    flush(&mut buf, &mut runs);
                    runs.push(InlineRun {
                        text: crate::math_format::prettify_latex_math(&raw_math),
                        bold: false,
                        italic: false,
                        mono: false,
                        math: true,
                        is_link: false,
                    });
                    i = end + 2;
                    continue;
                }
            }
        }
        // Inline math `$ ... $` (Pandoc/KaTeX rules: skip prices like `$100` / `$200` & shell `$HOME`)
        if chars[i] == '$'
            && i + 1 < n
            && chars[i + 1] != '$'
            && !chars[i + 1].is_whitespace()
        {
            let prev_is_escape = i > 0 && chars[i - 1] == '\\';
            if !prev_is_escape {
                let mut close_idx = None;
                let mut k = i + 1;
                while k < n {
                    if chars[k] == '\n' {
                        break;
                    }
                    if chars[k] == '$'
                        && chars[k - 1] != '\\'
                        && !chars[k - 1].is_whitespace()
                        && chars.get(k + 1).is_none_or(|c| !c.is_ascii_digit())
                    {
                        // Avoid turning `$100 and $200` into math: if opening char is a digit and
                        // the span contains spaces + words (like `100 和 `), require real math operators/commands.
                        let inner: String = chars[i + 1..k].iter().collect();
                        let starts_like_price = chars[i + 1].is_ascii_digit()
                            && inner.contains(' ')
                            && !inner.contains('\\')
                            && !inner.contains('=')
                            && !inner.contains('^')
                            && !inner.contains('_')
                            && !inner.contains('+')
                            && !inner.contains('*');
                        if !inner.trim().is_empty() && !starts_like_price {
                            close_idx = Some(k);
                        }
                        break;
                    }
                    k += 1;
                }
                if let Some(end) = close_idx {
                    let raw_math: String = chars[i + 1..end].iter().collect();
                    flush(&mut buf, &mut runs);
                    runs.push(InlineRun {
                        text: crate::math_format::prettify_latex_math(&raw_math),
                        bold: false,
                        italic: false,
                        mono: false,
                        math: true,
                        is_link: false,
                    });
                    i = end + 1;
                    continue;
                }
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
                    math: false,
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
                            math: false,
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
                    math: false,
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

#[derive(Debug, PartialEq, Eq)]
struct MarkdownImage<'a> {
    start: usize,
    end: usize,
    alt: &'a str,
    destination: &'a str,
}

fn image_at(input: &str, start: usize) -> Option<MarkdownImage<'_>> {
    fn closing(input: &str, open: char, close: char) -> Option<usize> {
        let mut depth = 1;
        let mut escaped = false;
        for (at, ch) in input.char_indices() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                depth += 1;
            } else if ch == close {
                depth -= 1;
                if depth == 0 { return Some(at); }
            }
        }
        None
    }

    let alt = input.get(start..)?.strip_prefix("![")?;
    let alt_end = closing(alt, '[', ']')?;
    let body = alt[alt_end + 1..].strip_prefix('(')?.trim_start();
    let (destination, tail) = if let Some(angle) = body.strip_prefix('<') {
        let (path, rest) = angle.split_once('>')?;
        (path, rest)
    } else {
        let end = closing(body, '(', ')')?;
        let token_end = body[..end].find(char::is_whitespace).unwrap_or(end);
        (&body[..token_end], &body[token_end..])
    };
    let tail = tail.trim_start();
    let close = if let Some(quote @ ('"' | '\'')) = tail.chars().next() {
        let (_, rest) = tail[1..].split_once(quote)?;
        rest.trim_start().strip_prefix(')')?
    } else {
        tail.strip_prefix(')')?
    };
    if destination.is_empty() || destination.contains('\n') {
        return None;
    }
    Some(MarkdownImage { start, end: input.len() - close.len(), alt: &alt[..alt_end], destination })
}

fn markdown_images(input: &str) -> Vec<MarkdownImage<'_>> {
    let mut images = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if bytes.get(i + 1).is_some_and(u8::is_ascii_punctuation) => i += 2,
            b'`' => {
                let start = i;
                while bytes.get(i) == Some(&b'`') { i += 1; }
                let count = i - start;
                let mut scan = i;
                while let Some(offset) = input[scan..].find('`') {
                    let open = scan + offset;
                    scan = open;
                    while bytes.get(scan) == Some(&b'`') { scan += 1; }
                    if scan - open == count {
                        i = scan;
                        break;
                    }
                }
            }
            b'!' => {
                if let Some(reference) = image_at(input, i) {
                    i = reference.end;
                    images.push(reference);
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    images
}

/// Markdown is untrusted. Only images inside the relevant workspace are read automatically.
fn local_image_path(workspace: &str, document: Option<&str>, destination: &str) -> Option<PathBuf> {
    use crate::kernel::{classify_file_open_kind, strip_verbatim_prefix, FileOpenKind};
    let root = Path::new(workspace).canonicalize().ok()?;
    let source = if destination.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("file://")) {
        let url = reqwest::Url::parse(destination).ok()?;
        if url.host_str().is_some_and(|host| host != "localhost") { return None; }
        url.to_file_path().ok()?
    } else {
        let decoded = urlencoding::decode(destination).ok()?;
        let cleaned = strip_verbatim_prefix(&decoded).replace('\\', "/");
        if cleaned.starts_with("//") || cleaned.contains("://") { return None; }
        PathBuf::from(cleaned)
    };
    let base = document.and_then(|doc| Path::new(doc).parent()).map_or_else(|| root.clone(), |dir| root.join(dir));
    let candidate = base.join(source).canonicalize().ok()?;
    if !candidate.starts_with(&root)
        || !matches!(classify_file_open_kind(&candidate.to_string_lossy()), FileOpenKind::Image { .. })
    {
        return None;
    }
    let meta = candidate.metadata().ok()?;
    (meta.is_file() && meta.len() <= 20 * 1024 * 1024).then_some(candidate)
}

/// Recognize only the host's task-scoped visual route, never arbitrary URLs or paths.
pub(crate) fn visual_artifact_route(destination: &str) -> Option<(&str, &str)> {
    let mut parts = destination.strip_prefix("/agent/tasks/")?.split('/');
    let task = parts.next()?;
    if parts.next()? != "visual-artifacts" { return None; }
    let artifact = parts.next()?;
    if parts.next()? != "image" || parts.next().is_some() { return None; }
    let safe = |s: &str| !s.is_empty() && s.len() < 160
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (safe(task) && safe(artifact) && artifact.starts_with("visual-")).then_some((task, artifact))
}

#[derive(Clone, Copy)]
pub struct MarkdownMedia<'a> {
    pub workspace: &'a str,
    pub document: Option<&'a str>,
    pub visual_cache: Option<&'a std::collections::HashMap<String, PathBuf>>,
    pub task_id: Option<&'a str>,
}

fn cached_visual_path(media: MarkdownMedia<'_>, destination: &str) -> Option<PathBuf> {
    let (task, artifact) = visual_artifact_route(destination)?;
    if media.task_id != Some(task) { return None; }
    media.visual_cache?.get(&format!("{task}/{artifact}"))
        .filter(|path| path.is_file()).cloned()
}

fn has_user_markup(blocks: &[MdBlock]) -> bool {
    blocks.iter().any(|block| match block {
        MdBlock::Paragraph(body) => !markdown_images(body).is_empty() || parse_inline_runs(body)
            .iter().any(|run| run.bold || run.italic || run.mono || run.math || run.is_link),
        _ => true,
    })
}

pub fn render_user_message<'a>(
    raw: &str,
    max_width: f32,
    p: Palette,
    cache: &MacTextCache,
    media: MarkdownMedia<'_>,
    on_copy: impl Fn(String) -> Message + 'a,
    on_link: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    let sanitized = crate::math_format::sanitize_pasted_katex_text(raw);
    let blocks = parse_markdown_blocks(&sanitized);
    if has_user_markup(&blocks) {
        render_blocks(&sanitized, blocks, max_width, p, cache, false, media, on_copy, on_link)
    } else {
        cache.render_selectable_text(&sanitized, 14.0, 23.0, max_width, p.ink_1, CosmicWeight::MEDIUM, false)
    }
}

pub fn render_markdown<'a>(
    raw: &str,
    max_width: f32,
    p: Palette,
    cache: &MacTextCache,
    media: MarkdownMedia<'_>,
    on_copy: impl Fn(String) -> Message + 'a,
    on_link: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    render_blocks(raw, parse_markdown_blocks(raw), max_width, p, cache, false, media, on_copy, on_link)
}

pub(crate) fn reasoning_summary(raw: &str) -> Option<String> {
    let raw = crate::state::normalize_reasoning(raw);
    let line = raw.lines().rev().map(str::trim).find(|line| !line.is_empty())?;
    Some(parse_inline_runs(line).into_iter().map(|run| run.text).collect())
}

pub(crate) fn render_reasoning<'a>(
    raw: &str,
    max_width: f32,
    p: Palette,
    cache: &MacTextCache,
    media: MarkdownMedia<'_>,
) -> Element<'a, Message> {
    let raw = crate::state::normalize_reasoning(raw);
    render_blocks(
        &raw, parse_markdown_blocks(&raw), max_width, p, cache, true, media,
        |code| Message::CopyToClipboard(code, "已复制代码块".into()), Message::OpenLink,
    )
}

fn render_blocks<'a>(
    raw: &str,
    blocks: Vec<MdBlock>,
    max_width: f32,
    p: Palette,
    cache: &MacTextCache,
    compact: bool,
    media: MarkdownMedia<'_>,
    on_copy: impl Fn(String) -> Message + 'a,
    on_link: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    let mut col = column![].spacing(if compact { 6 } else { 10 });
    let (body_size, body_height, body_ink) = if compact {
        (12.5, 20.5, p.ink_2)
    } else {
        (14.0, 22.5, p.ink_1)
    };
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    for (block_idx, block) in blocks.into_iter().enumerate() {
        match block {
            MdBlock::Heading { level, text: h } => {
                // Ant Design natural heading scale + Gestalt proximity top margin
                let (sz, lh, top_pad) = match level {
                    _ if compact => (body_size, body_height, 0.0),
                    1 => (22.0, 30.0, if block_idx > 0 { 10.0 } else { 0.0 }),
                    2 => (18.0, 26.0, if block_idx > 0 { 8.0 } else { 0.0 }),
                    3 => (16.0, 24.0, if block_idx > 0 { 6.0 } else { 0.0 }),
                    _ => (14.5, 22.0, if block_idx > 0 { 4.0 } else { 0.0 }),
                };
                let heading_el = cache.render_selectable_text(
                    &h,
                    sz,
                    lh,
                    max_width,
                    body_ink,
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
                col = col.push(render_media_inline(&body, body_size, body_height, max_width, body_ink, p, cache, media));
            }
            MdBlock::Quote(q) => {
                let bar = container(space())
                    .width(Length::Fixed(3.0))
                    .height(Length::Fixed(22.0))
                    .style(move |_| flat_surface(brand, 2.0.into()));
                col = col.push(
                    row![
                        bar,
                        render_media_inline(&q, 13.5, 22.0, (max_width - 18.0).max(120.0), p.ink_2, p, cache, media),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Start),
                );
            }
            MdBlock::ListItem { marker, checked, text: item } => {
                if let Some((label, href, rest)) = extract_leading_file_link(&item) {
                    let icon_target = icon_path_for_link(&label, &href);
                    let msg = on_link(href);
                    let file_btn = button(
                        row![
                            material_file_icon(&icon_target, 16.0),
                            text(label)
                                .size(13.5)
                                .font(crate::views::mono_font())
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.brand_deep)),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center),
                    )
                    .padding([3, 8])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.brand_soft,
                        rgba(p.brand_deep),
                        7.0.into(),
                    ))
                    .on_press(msg);

                    let mut frow = row![].spacing(6).align_y(Alignment::Center);
                    if let Some(done) = checked {
                        frow = frow.push(
                            text(if done { "✓" } else { "○" })
                                .size(13.0)
                                .color(if done { brand } else { ink3 }),
                        );
                    } else if marker != "•" {
                        frow = frow.push(
                            text(marker)
                                .size(12.5)
                                .font(crate::views::semibold_font())
                                .color(brand),
                        );
                    }
                    frow = frow.push(file_btn);
                    if !rest.is_empty() {
                        let rest_w = (max_width - 210.0).max(140.0);
                        frow = frow.push(render_media_inline(
                            &rest,
                            13.5,
                            22.0,
                            rest_w,
                            p.ink_2,
                            p,
                            cache,
                            media,
                        ));
                    }
                    col = col.push(frow);
                } else {
                    let bullet: Element<'a, Message> = if let Some(done) = checked {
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
                            render_media_inline(
                                &item,
                                body_size,
                                body_height,
                                (max_width - 24.0).max(120.0),
                                body_ink,
                                p,
                                cache,
                                media,
                            ),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Start),
                    );
                }
            }
            MdBlock::Code { lang, code } => {
                let header_label = if lang.is_empty() {
                    "CODE".to_string()
                } else {
                    lang.to_uppercase()
                };
                let copy_msg = on_copy(code.clone());
                let code_el = cache.render_selectable_text(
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
            MdBlock::Math(latex) => {
                let pretty = crate::math_format::prettify_latex_math(&latex);
                let copy_msg = on_copy(latex.clone());
                let math_el = cache.render_selectable_text(
                    &pretty,
                    if compact { 13.5 } else { 15.0 },
                    if compact { 21.0 } else { 24.0 },
                    (max_width - 42.0).max(160.0),
                    p.brand_deep,
                    CosmicWeight::MEDIUM,
                    false,
                );
                let card = container(
                    column![
                        row![
                            leaf_dot(5.5, brand),
                            text("公式")
                                .size(10.5)
                                .font(crate::views::semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.brand_deep)),
                            space::horizontal(),
                            button(
                                text("复制公式")
                                    .size(11.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(brand),
                            )
                            .padding([2, 4])
                            .style(ghost_button(brand, ink1))
                            .on_press(copy_msg),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                        container(math_el)
                            .width(Length::Fill)
                            .padding(Padding::from([2, 4])),
                    ]
                    .spacing(6),
                )
                .padding(Padding::from([10, 16]))
                .width(Length::Fixed(max_width))
                .style(move |_| flat_surface(p.brand_mist, 16.0.into()));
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
                        let cell_color = if ci == 0 { p.ink_1 } else { p.ink_2 };
                        let cell_weight = if ci == 0 {
                            CosmicWeight::SEMIBOLD
                        } else {
                            CosmicWeight::NORMAL
                        };
                        rrow = rrow.push(
                            container(cache.render_selectable_text(
                                &cell_clean,
                                12.5,
                                19.0,
                                (cw - 24.0).max(48.0),
                                cell_color,
                                cell_weight,
                                false,
                            ))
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

                let table_box: Element<'a, Message> = if table_total_w > target_w + 1.0 {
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

    // Surface clickable file:// / local / http(s):// references as slanted leaf-parallelogram pills
    let links = extract_markdown_links(raw);
    if !links.is_empty() {
        let mut lrow = row![].spacing(8).align_y(Alignment::Center);
        for (label, href) in links.into_iter().take(16) {
            let short_label = if label.chars().count() > 28 {
                let mut s: String = label.chars().take(27).collect();
                s.push('…');
                s
            } else {
                label.clone()
            };
            let is_web = href.starts_with("http://") || href.starts_with("https://");
            let pill_content: Element<'a, Message> = if is_web {
                text(format!("↗ {short_label}"))
                    .size(11.5)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.brand_deep))
                    .into()
            } else {
                let icon_target = icon_path_for_link(&label, &href);
                row![
                    material_file_icon(&icon_target, 14.0),
                    text(short_label)
                        .size(11.5)
                        .font(crate::views::mono_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.brand_deep)),
                ]
                .spacing(5)
                .align_y(Alignment::Center)
                .into()
            };
            let msg = on_link(href.clone());
            let open_pill = crate::widgets::leaf_parallelogram_button(
                pill_content,
                p.brand_soft,
                p.bg_tint_hover,
            )
            .padding([4, 13])
            .on_press(msg);
            if is_web {
                lrow = lrow.push(open_pill);
            } else {
                let dl_source = if let Some((task, artifact)) = visual_artifact_route(&href) {
                    DownloadAssetSource::VisualArtifact {
                        task_id: task.to_owned(),
                        artifact_id: artifact.to_owned(),
                        suggested_name: Some(label.clone()),
                    }
                } else {
                    DownloadAssetSource::WorkspaceFile {
                        workspace_root: media.workspace.to_owned(),
                        task_id: media.task_id.map(str::to_owned),
                        path: href,
                        suggested_name: None,
                    }
                };
                let dl_btn = button(
                    container(ui_icon(UiIcon::Download, 12.0, rgba(p.brand_deep)))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                )
                .width(Length::Fixed(24.0))
                .height(Length::Fixed(24.0))
                .padding(0)
                .style(flat_button(
                    p.brand_soft,
                    p.bg_tint_hover,
                    rgba(p.brand_deep),
                    999.0.into(),
                ))
                .on_press(Message::DownloadAsset(dl_source));
                lrow = lrow.push(
                    row![open_pill, dl_btn]
                        .spacing(3)
                        .align_y(Alignment::Center),
                );
            }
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

/// Extract a leading clickable local file link from a Markdown list item:
/// supports `[label](href) ...`, `**[label](href)** ...`, ``[`label`](href) ...``,
/// and bare backtick file references like `` `src/main.rs` — desc ``.
fn extract_leading_file_link(item: &str) -> Option<(String, String, String)> {
    let s = item.trim();
    if s.is_empty() {
        return None;
    }

    // 1. Explicit Markdown link at start: `[label](href)` or `**[label](href)**`
    let (inner, wrapped_bold) = if let Some(rest) = s.strip_prefix("**") {
        (rest, true)
    } else {
        (s, false)
    };
    if let Some(after_open) = inner.strip_prefix('[')
        && let Some(close_br) = after_open.find(']')
    {
        let raw_label = &after_open[..close_br];
        let after_br = &after_open[close_br + 1..];
        if let Some(after_lp) = after_br.strip_prefix('(')
            && let Some(close_rp) = after_lp.find(')')
        {
            let href = after_lp[..close_rp].trim();
            let mut tail = &after_lp[close_rp + 1..];
            if wrapped_bold {
                tail = tail.strip_prefix("**").unwrap_or(tail);
            }
            let lower = href.to_ascii_lowercase();
            let is_web = lower.starts_with("http://") || lower.starts_with("https://");
            if !href.is_empty() && !href.starts_with('#') && !is_web {
                let clean_label = raw_label.trim().trim_matches('`').trim();
                let display = if clean_label.is_empty() {
                    href.to_string()
                } else {
                    clean_label.to_string()
                };
                return Some((display, href.to_string(), tail.trim().to_string()));
            }
        }
    }

    // 2. Bare inline-code file path/name at start: `` `path/file.rs` ... ``
    if let Some(after_tick) = s.strip_prefix('`')
        && let Some(close_tick) = after_tick.find('`')
    {
        let token = after_tick[..close_tick].trim();
        let tail = after_tick[close_tick + 1..].trim();
        if looks_like_file_ref(token) {
            return Some((token.to_string(), token.to_string(), tail.to_string()));
        }
    }

    None
}

fn looks_like_file_ref(token: &str) -> bool {
    if token.is_empty()
        || token.len() > 200
        || token.chars().any(char::is_whitespace)
        || token.starts_with('-')
        || token.starts_with("http://")
        || token.starts_with("https://")
    {
        return false;
    }
    let clean = token.split('#').next().unwrap_or(token);
    let clean = clean.split(':').next().unwrap_or(clean);
    let base = clean.rsplit(['/', '\\']).next().unwrap_or(clean);
    if matches!(
        base,
        "Cargo.toml" | "Cargo.lock" | "Makefile" | "Dockerfile" | ".gitignore" | "AGENTS.md"
    ) {
        return true;
    }
    let Some((_, ext)) = base.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "py"
            | "go"
            | "java"
            | "kt"
            | "c"
            | "cc"
            | "cpp"
            | "h"
            | "hpp"
            | "cs"
            | "rb"
            | "php"
            | "swift"
            | "sh"
            | "bash"
            | "zsh"
            | "ps1"
            | "sql"
            | "md"
            | "mdx"
            | "txt"
            | "json"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "html"
            | "css"
            | "scss"
            | "vue"
            | "svelte"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "svg"
            | "pdf"
            | "docx"
            | "doc"
            | "xlsx"
            | "xls"
            | "csv"
            | "pptx"
            | "ppt"
            | "db"
            | "sqlite"
            | "sqlite3"
    )
}

fn icon_path_for_link(label: &str, href: &str) -> String {
    let strip_frag = |s: &str| -> String {
        let no_scheme = s
            .strip_prefix("file://")
            .or_else(|| s.strip_prefix("FILE://"))
            .unwrap_or(s);
        let no_hash = no_scheme.split('#').next().unwrap_or(no_scheme);
        let decoded = urlencoding::decode(no_hash)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| no_hash.to_string());
        decoded
    };
    let h = strip_frag(href);
    if !h.is_empty() && h.contains('.') {
        h
    } else {
        strip_frag(label)
    }
}

fn render_media_inline<'a>(
    input: &str, font_size: f32, line_height: f32, max_width: f32,
    base_color: [u8; 4], p: Palette, cache: &MacTextCache, media: MarkdownMedia<'_>,
) -> Element<'a, Message> {
    let refs = markdown_images(input);
    let copy = |text: &str| render_rich_inline(text, font_size, line_height, max_width, base_color, p, cache);
    if refs.is_empty() {
        return copy(input);
    }
    let mut parts = column![].spacing(6);
    let mut start = 0;
    for reference in refs {
        let before = input[start..reference.start].trim();
        if !before.is_empty() {
            parts = parts.push(copy(before));
        }
        start = reference.end;
        let caption = if reference.alt.is_empty() { "图片" } else { reference.alt };
        if let Some(path) = cached_visual_path(media, reference.destination)
            .or_else(|| local_image_path(media.workspace, media.document, reference.destination)) {
            let is_svg = path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
            let visual: Element<'a, Message> = if is_svg {
                svg(svg::Handle::from_path(&path)).width(Length::Shrink).height(Length::Shrink)
                    .content_fit(ContentFit::Contain).into()
            } else {
                image(image::Handle::from_path(&path)).width(Length::Shrink).height(Length::Shrink)
                    .content_fit(ContentFit::Contain).into()
            };
            let dl_path = path.clone();
            let item = LightboxItem {
                title: caption.to_owned(), subtitle: reference.destination.to_owned(), path, task_id: media.task_id.map(str::to_owned),
            };
            let picture = container(visual).max_width(max_width.min(640.0)).max_height(280.0)
                .id(Id::new("markdown-image-thumbnail"));
            let preview = button(picture).padding(0)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
                .on_press(Message::OpenLightbox { items: vec![item.clone()], index: 0 });
            let actions = row![
                button(
                    row![
                        ui_icon(UiIcon::Download, 12.0, rgba(p.brand_deep)),
                        text("下载图片")
                            .size(11.0)
                            .font(crate::views::semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.brand_deep)),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([3, 9])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, rgba(p.brand_deep), 999.0.into()))
                .on_press(Message::DownloadAsset(DownloadAssetSource::LocalFile {
                    path: dl_path,
                    suggested_name: Some(caption.to_owned()),
                })),
                button(
                    text("放大预览")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.ink_2)),
                )
                .padding([3, 9])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, rgba(p.ink_1), 999.0.into()))
                .on_press(Message::OpenLightbox { items: vec![item], index: 0 }),
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            parts = parts.push(column![preview, actions].spacing(5));
        } else if let Some((task, artifact)) = visual_artifact_route(reference.destination)
            .filter(|(task, _)| media.task_id == Some(*task))
        {
            parts = parts.push(
                row![
                    button(text(format!("加载图片：{caption}")).size(12).shaping(text::Shaping::Advanced))
                        .style(ghost_button(rgba(p.brand_deep), rgba(p.ink_1)))
                        .on_press(Message::OpenLink(reference.destination.to_owned())),
                    button(
                        row![
                            ui_icon(UiIcon::Download, 12.0, rgba(p.brand_deep)),
                            text("下载图片")
                                .size(11.0)
                                .font(crate::views::semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.brand_deep)),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .padding([3, 9])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, rgba(p.brand_deep), 999.0.into()))
                    .on_press(Message::DownloadAsset(DownloadAssetSource::VisualArtifact {
                        task_id: task.to_owned(),
                        artifact_id: artifact.to_owned(),
                        suggested_name: Some(caption.to_owned()),
                    })),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        } else if reqwest::Url::parse(reference.destination).is_ok_and(|url| matches!(url.scheme(), "http" | "https")) {
            parts = parts.push(button(text(format!("↗ {caption}")).size(12).shaping(text::Shaping::Advanced))
                .style(ghost_button(rgba(p.brand_deep), rgba(p.ink_1)))
                .on_press(Message::OpenLink(reference.destination.to_owned())));
        } else {
            parts = parts.push(copy(&format!("图片不可用：{caption}")));
        }
    }
    let after = input[start..].trim();
    if !after.is_empty() {
        parts = parts.push(copy(after));
    }
    parts.into()
}

fn render_rich_inline<'a, M: Clone + 'a>(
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
            color: if r.mono || r.math || r.is_link {
                p.brand_deep
            } else {
                base_color
            },
            bold: r.bold,
            italic: r.italic,
            mono: r.mono,
        })
        .collect();
    cache.render_selectable_spans(&spans, font_size, line_height, max_width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_images_parse_spaces_and_balanced_paths_but_skip_code_and_escapes() {
        let input = r#"开头 ![First [alt]](<folder/图 (1).png> "a title") and ![Second](dir/a(b).png) `![code](a.png)` \![escaped](b.png)"#;
        let refs = markdown_images(input);
        assert_eq!(refs.iter().map(|r| (r.alt,r.destination)).collect::<Vec<_>>(),
            [("First [alt]", "folder/图 (1).png"), ("Second", "dir/a(b).png")]);
        assert_eq!(&input[refs[1].start..refs[1].end], "![Second](dir/a(b).png)");
        assert!(markdown_images("``` ![code](a.png) ```").is_empty());
        assert!(markdown_images("![partial](a.png").is_empty());
    }

    #[test]
    fn markdown_image_paths_resolve_relative_to_the_document_but_never_escape_the_workspace() {
        let desktop = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace = desktop.parent().unwrap();
        let root = workspace.to_str().unwrap();
        let icon = workspace.join("desktop/icons/icon.png").canonicalize().unwrap();
        assert_eq!(local_image_path(root, None, "desktop/icons/icon.png"), Some(icon.clone()));
        assert_eq!(local_image_path(root, Some("docs/README.md"), r"..\desktop\icons\icon.png"), Some(icon.clone()));
        let file_uri = reqwest::Url::from_file_path(workspace.join("desktop/icons/icon.png")).unwrap();
        assert_eq!(local_image_path(root, None, file_uri.as_str()), Some(icon));
        assert!(local_image_path(desktop.to_str().unwrap(), None, "../desktop/icons/icon.png").is_none());
        assert!(local_image_path(root, None, "//network/share/file.png").is_none());
        assert!(local_image_path(root, None, "https://example.invalid/test.png").is_none());
        assert!(local_image_path(root, None, "desktop/icons/missing.png").is_none());
    }

    #[test]
    fn visual_routes_are_task_scoped_and_reject_other_paths() {
        let route = "/agent/tasks/task_123/visual-artifacts/visual-123/image";
        assert_eq!(visual_artifact_route(route), Some(("task_123", "visual-123")));
        assert!(visual_artifact_route("https://evil/agent/tasks/task_123/visual-artifacts/visual-123/image").is_none());
        assert!(visual_artifact_route("/agent/tasks/task_123/visual-artifacts/../image").is_none());
        assert!(visual_artifact_route("/agent/tasks/task_123/visual-artifacts/visual-123/image?x=1").is_none());
        assert!(visual_artifact_route("/agent/tasks/task_123/visual-artifacts/visual-123/image/extra").is_none());
    }

    #[test]
    fn visual_cache_is_used_only_for_the_current_task() {
        let route = "/agent/tasks/task_123/visual-artifacts/visual-123/image";
        let mut cache = std::collections::HashMap::new();
        let path = std::env::current_exe().unwrap();
        cache.insert("task_123/visual-123".to_owned(), path.clone());
        let media = MarkdownMedia { workspace: "", document: None, visual_cache: Some(&cache), task_id: Some("task_123") };
        assert_eq!(cached_visual_path(media, route), Some(path));
        let other = MarkdownMedia { task_id: Some("task_other"), ..media };
        assert_eq!(cached_visual_path(other, route), None);
        assert_eq!(cached_visual_path(media, "/agent/tasks/task_123/visual-artifacts/visual-missing/image"), None);
    }

    #[test]
    fn user_message_only_switches_renderer_when_markdown_is_present() {
        assert!(!has_user_markup(&parse_markdown_blocks("普通消息\n保留原始换行")));
        assert!(has_user_markup(&parse_markdown_blocks("Plain text with **bold** and `code`")));
        let pasted = "# 验收清单\n\n- [x] 第一项\n\n```rust\nfn main() {}\n```";
        let blocks = parse_markdown_blocks(pasted);
        assert!(has_user_markup(&blocks));
        assert!(matches!(blocks[0], MdBlock::Heading { .. }));
        assert!(matches!(blocks[1], MdBlock::ListItem { checked: Some(true), .. }));
        assert!(matches!(blocks[2], MdBlock::Code { .. }));
    }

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

    #[test]
    fn leading_file_link_extracts_markdown_and_backtick_file_refs_cross_platform() {
        let (label, href, rest) =
            extract_leading_file_link("[tools_workspace.inc.rs](file:///repo/src/tools_workspace.inc.rs#L12)")
                .expect("should parse file URI link");
        assert_eq!(label, "tools_workspace.inc.rs");
        assert_eq!(href, "file:///repo/src/tools_workspace.inc.rs#L12");
        assert!(rest.is_empty());
        assert_eq!(
            icon_path_for_link(&label, &href),
            "/repo/src/tools_workspace.inc.rs"
        );

        let (label2, href2, rest2) =
            extract_leading_file_link("**[`database.rs`](file:///C:/repo/src/database.rs)** — 新增索引")
                .expect("should parse bold code link with description");
        assert_eq!(label2, "database.rs");
        assert_eq!(href2, "file:///C:/repo/src/database.rs");
        assert_eq!(rest2, "— 新增索引");

        let (label3, href3, rest3) =
            extract_leading_file_link("`frontend/tests/chat-process.test.mjs` — Node 单测")
                .expect("should parse bare backtick code file");
        assert_eq!(label3, "frontend/tests/chat-process.test.mjs");
        assert_eq!(href3, "frontend/tests/chat-process.test.mjs");
        assert_eq!(rest3, "— Node 单测");

        // Regular web URL or non-file text must NOT become a local file icon item
        assert!(extract_leading_file_link("[AntD](https://ant.design)").is_none());
        assert!(extract_leading_file_link("`cargo test --bin foo` — 通过").is_none());
    }

    #[test]
    fn markdown_math_parses_display_and_inline_without_breaking_prices() {
        let md = "设公式为 $s(A,V,B) = (e_A \\times e_B) \\cdot v$，价格 \\$100 与 $200 不应误判。\n\n$$\n\\frac{a + b}{2} \\le \\sqrt{x^2 + y_1^2}\n$$\n";
        let blocks = parse_markdown_blocks(md);
        assert_eq!(blocks.len(), 2);
        match &blocks[0] {
            MdBlock::Paragraph(p) => {
                let runs = parse_inline_runs(p);
                assert!(
                    runs.iter()
                        .any(|r| r.math && r.text == "s(A,V,B) = (e_A × e_B) · v"),
                    "expected prettified inline math run, got {runs:?}"
                );
                assert!(
                    runs.iter().any(|r| !r.math && r.text.contains("$100")),
                    "escaped dollar price must stay plain text: {runs:?}"
                );
                assert!(
                    runs.iter().any(|r| !r.math && r.text.contains("$200")),
                    "bare price must stay plain text: {runs:?}"
                );
            }
            other => panic!("expected paragraph, got {other:?}"),
        }
        match &blocks[1] {
            MdBlock::Math(latex) => {
                assert_eq!(
                    crate::math_format::prettify_latex_math(latex),
                    "(a + b) / 2 ≤ √(x² + y₁²)"
                );
            }
            other => panic!("expected display math block, got {other:?}"),
        }
    }
}
