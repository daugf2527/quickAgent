//! 5th-level compiler-grade token-stream fuzzy anchor matcher.
//! Resilient to arbitrary line-wrapping, formatter spacing, trailing commas, and inline comment differences,
//! while enforcing strict semantic token minimums and uniqueness guardrails.

use super::fuzzy_match::{IndentMode, reindent_replacement, select_span};
use super::normalize;

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokKind {
    Ident,
    Number,
    StringLit,
    Punct,
}

#[derive(Debug, Clone)]
struct LexToken {
    kind: TokKind,
    text: String,
    start: usize,
    end: usize,
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident_cont(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Lightweight cross-language lexer covering Rust / TS / JS / Python / Go / Java / C / C++ / C#.
/// Skips whitespace, `// ...`, `/* ... */`, and `# ...` comments (outside strings) and drops
/// trailing commas immediately before `)`, `]`, or `}`.
fn lex_tokens(input: &str) -> Vec<LexToken> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut raw: Vec<LexToken> = Vec::new();

    while i < len {
        let ch = input[i..].chars().next().unwrap();
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        // Line comment `// ...`
        if ch == '/' && i + 1 < len && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment `/* ... */`
        if ch == '/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        // Python / Shell `# ...` comment (skip Rust attributes `#[` and `#![`)
        if ch == '#' && !(i + 1 < len && (bytes[i + 1] == b'[' || bytes[i + 1] == b'!')) {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Double-quoted or single-quoted string literal (avoid Rust lifetime `'a` by checking closing quote on same line)
        if ch == '"' || ch == '`' || (ch == '\'' && looks_like_char_or_str_literal(input, i)) {
            let quote = ch;
            let start = i;
            i += quote.len_utf8();
            let mut esc = false;
            while i < len {
                let c = input[i..].chars().next().unwrap();
                i += c.len_utf8();
                if esc {
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == quote || (quote != '`' && c == '\n') {
                    break;
                }
            }
            raw.push(LexToken {
                kind: TokKind::StringLit,
                text: input[start..i].to_owned(),
                start,
                end: i,
            });
            continue;
        }
        // Identifier / keyword
        if is_ident_start(ch) {
            let start = i;
            i += ch.len_utf8();
            while i < len {
                let c = input[i..].chars().next().unwrap();
                if is_ident_cont(c) {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            raw.push(LexToken {
                kind: TokKind::Ident,
                text: input[start..i].to_owned(),
                start,
                end: i,
            });
            continue;
        }
        // Number literal
        if ch.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < len {
                let c = input[i..].chars().next().unwrap();
                if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            raw.push(LexToken {
                kind: TokKind::Number,
                text: input[start..i].to_owned(),
                start,
                end: i,
            });
            continue;
        }
        // Multi-char operators (`::`, `->`, `=>`, `==`, `!=`, `<=`, `>=`, `&&`, `||`)
        let start = i;
        let two = input.get(i..i + 2);
        let step = if matches!(
            two,
            Some("::" | "->" | "=>" | "==" | "!=" | "<=" | ">=" | "&&" | "||" | "+=" | "-=" | "*=" | "/=")
        ) {
            2
        } else {
            ch.len_utf8()
        };
        i += step;
        raw.push(LexToken {
            kind: TokKind::Punct,
            text: input[start..i].to_owned(),
            start,
            end: i,
        });
    }

    // Drop trailing commas ONLY when followed by a newline before closing `)`, `]`, `}`
    // (preserves Python single-line 1-tuples like `(item,)`).
    let mut filtered = Vec::with_capacity(raw.len());
    for idx in 0..raw.len() {
        let is_trailing_comma = raw[idx].kind == TokKind::Punct
            && raw[idx].text == ","
            && raw.get(idx + 1).is_some_and(|n| {
                n.kind == TokKind::Punct
                    && matches!(n.text.as_str(), ")" | "]" | "}")
                    && input[raw[idx].end..n.start].contains('\n')
            });
        if !is_trailing_comma {
            filtered.push(raw[idx].clone());
        }
    }
    filtered
}

fn looks_like_char_or_str_literal(input: &str, start: usize) -> bool {
    let rest = &input[start + 1..];
    let mut esc = false;
    for (idx, c) in rest.char_indices() {
        if c == '\n' || c == '\r' {
            return false;
        }
        if esc {
            esc = false;
            continue;
        }
        if c == '\\' {
            esc = true;
            continue;
        }
        if c == '\'' {
            return idx > 0;
        }
    }
    false
}

fn leading_ws(line: &str) -> &str {
    let end = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    &line[..end]
}

/// 5th-level conservative token-stream fallback.
/// Returns `Ok(Some((byte_start, byte_end, replacement)))` when `old_text` matches uniquely
/// at the lexical token level (ignoring formatting/line-wrap/comment diffs).
pub(super) fn find_token_stream_match(
    source: &str,
    old_text: &str,
    new_text: &str,
    line_hint: Option<usize>,
    ending: &str,
) -> std::result::Result<Option<(usize, usize, String)>, String> {
    let non_ws_chars = old_text.chars().filter(|c| !c.is_whitespace()).count();
    if non_ws_chars < 12 {
        return Ok(None);
    }
    let needle = lex_tokens(old_text);
    let semantic_count = needle
        .iter()
        .filter(|t| !matches!(t.kind, TokKind::Punct))
        .count();
    // Guardrail: refuse tiny or punctuation-only anchors
    if needle.len() < 6 || semantic_count < 3 {
        return Ok(None);
    }
    let new_toks = lex_tokens(new_text);
    if needle.len() == new_toks.len()
        && needle
            .iter()
            .zip(&new_toks)
            .all(|(a, b)| a.kind == b.kind && a.text == b.text)
    {
        // Refuse pure formatting/comment-only edits via token-stream fallback
        return Ok(None);
    }

    let hay = lex_tokens(source);
    if hay.len() < needle.len() {
        return Ok(None);
    }

    let old_norm = normalize(old_text);
    let old_ends_nl = old_norm.ends_with('\n');
    let old_lead = leading_ws(old_norm.split('\n').next().unwrap_or(""));
    let old_trimmed_lines: Vec<&str> = old_norm
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();

    let mut candidates: Vec<(usize, usize, usize)> = Vec::new();
    for i in 0..=hay.len() - needle.len() {
        let window = &hay[i..i + needle.len()];
        if window
            .iter()
            .zip(&needle)
            .all(|(h, n)| h.kind == n.kind && h.text == n.text)
        {
            let raw_start = window[0].start;
            let raw_end = window[window.len() - 1].end;
            // Preserve safety for indentation-only multi-line mismatches (e.g. Python blocks)
            if old_trimmed_lines.len() >= 2 {
                let file_norm = normalize(&source[raw_start..raw_end]);
                let file_trimmed_lines: Vec<&str> = file_norm
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect();
                if file_trimmed_lines == old_trimmed_lines {
                    continue;
                }
            }
            let line_start = source[..raw_start].rfind('\n').map_or(0, |idx| idx + 1);
            let at_line_indent = source[line_start..raw_start]
                .bytes()
                .all(|b| b == b' ' || b == b'\t');
            let span_start = if !old_lead.is_empty() && at_line_indent {
                line_start
            } else {
                raw_start
            };
            let mut span_end = raw_end;
            if old_ends_nl {
                let tail = &source[raw_end..];
                let ws_len = tail
                    .bytes()
                    .take_while(|&b| b == b' ' || b == b'\t')
                    .count();
                let after = &tail[ws_len..];
                if after.starts_with("\r\n") {
                    span_end = raw_end + ws_len + 2;
                } else if after.starts_with('\n') {
                    span_end = raw_end + ws_len + 1;
                }
            }
            candidates.push((span_start, span_end, raw_start));
        }
    }

    if candidates.is_empty() {
        return Ok(None);
    }

    let spans: Vec<(usize, usize)> = candidates.iter().map(|&(s, e, _)| (s, e)).collect();
    let chosen = select_span(source, &spans, line_hint)?;
    let &(_, _, raw_start) = candidates
        .iter()
        .find(|&&(s, e, _)| (s, e) == chosen)
        .expect("selected span comes from candidates");

    let replacement = normalize(new_text).replace('\n', ending);
    let body = if !old_lead.is_empty() && chosen.0 < raw_start {
        let file_lead = &source[chosen.0..raw_start];
        if file_lead == old_lead {
            replacement
        } else {
            reindent_replacement(new_text, old_lead, file_lead, IndentMode::SameRelative, ending)
                .unwrap_or(replacement)
        }
    } else {
        replacement
    };
    Ok(Some((chosen.0, chosen.1, body)))
}
