//! Multi-tier fuzzy text-edit anchor matching (typography, whitespace, indentation, and context fallback).

use super::{
    closest_lines_with_start, hashline, line_range_bytes, line_range_span_and_body, newline,
    normalize, select_anchor, token_match,
};
use crate::tools::{Result, SymbolEditMode, ToolError};
use std::path::Path;

// Normalize only the typography variants accepted by the last-resort anchor matcher.
pub(super) fn normalize_typography(text: &str) -> (String, Vec<(usize, usize)>) {
    let mut normalized = String::with_capacity(text.len());
    let mut offsets = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        let mut end = start + ch.len_utf8();
        let folded = match ch {
            '\r' => {
                if chars.peek().is_some_and(|&(_, next)| next == '\n') {
                    chars.next();
                    end += 1;
                }
                '\n'
            }
            '\u{2018}'..='\u{201b}' => '\'',
            '\u{201c}'..='\u{201f}' => '"',
            '\u{2010}'..='\u{2014}' | '\u{2212}' => '-',
            '\u{00a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}' | '\u{205f}' => ' ',
            _ => ch,
        };
        normalized.push(folded);
        if end - start != folded.len_utf8() {
            // At the boundary after a contraction, record the cumulative bytes removed.
            // Other character boundaries map with the same delta as the last entry.
            offsets.push((normalized.len(), end - normalized.len()));
        }
    }
    (normalized, offsets)
}

pub(super) fn find_typography_spans(source: &str, old_text: &str, replace_all: bool) -> Vec<(usize, usize)> {
    let (needle, _) = normalize_typography(old_text);
    let Some(first) = needle.chars().next() else {
        return Vec::new();
    };
    let (normalized, offsets) = normalize_typography(source);
    let source_offset = |offset| {
        let index = offsets.partition_point(|&(boundary, _)| boundary <= offset);
        offset + if index == 0 { 0 } else { offsets[index - 1].1 }
    };
    // Like exact matching, count overlaps for ambiguity, but replace leftmost non-overlapping spans.
    let stride = if replace_all { needle.len() } else { first.len_utf8() };
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(found) = normalized[from..].find(&needle) {
        let start = from + found;
        spans.push((source_offset(start), source_offset(start + needle.len())));
        from = start + stride;
    }
    spans
}

fn is_collapsed_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

pub(super) struct CollapsedText {
    text: String,
    byte_starts: Vec<usize>,
    byte_ends: Vec<usize>,
    non_ws_chars: usize,
}

/// Canonicalize code for formatter-resilient matching (e.g. `rustfmt` wrapping a
/// single line across multiple lines or inserting spaces after commas):
/// - Outside double-quoted strings, collapse whitespace between two word chars to
///   one `' '`, drop whitespace adjacent to punctuation/delimiters, and ignore a
///   trailing `,` followed by a newline and a closing `)`, `]`, or `}`.
/// - Inside `"..."` on a single line, preserve characters verbatim (resetting on
///   newline so an unclosed quote in a comment cannot affect later lines).
pub(super) fn canonicalize_collapsed_ws(input: &str) -> CollapsedText {
    let mut text = String::with_capacity(input.len());
    let mut byte_starts = Vec::with_capacity(input.len());
    let mut byte_ends = Vec::with_capacity(input.len());
    let mut non_ws_chars = 0usize;
    let mut in_double_quote = false;
    let mut escaped = false;
    let mut pending_ws: Option<(usize, usize)> = None;
    let mut last_char: Option<char> = None;

    let push_char = |text: &mut String,
                     byte_starts: &mut Vec<usize>,
                     byte_ends: &mut Vec<usize>,
                     ch: char,
                     start: usize,
                     end: usize| {
        text.push(ch);
        for _ in 0..ch.len_utf8() {
            byte_starts.push(start);
            byte_ends.push(end);
        }
    };

    for (idx, ch) in input.char_indices() {
        let end = idx + ch.len_utf8();
        if in_double_quote {
            if ch == '\n' || ch == '\r' {
                in_double_quote = false;
                escaped = false;
                pending_ws = Some(match pending_ws {
                    Some((s, _)) => (s, end),
                    None => (idx, end),
                });
                continue;
            }
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double_quote = false;
            }
            push_char(&mut text, &mut byte_starts, &mut byte_ends, ch, idx, end);
            last_char = Some(ch);
            if !ch.is_whitespace() {
                non_ws_chars += 1;
            }
            continue;
        }

        if ch.is_whitespace() {
            pending_ws = Some(match pending_ws {
                Some((s, _)) => (s, end),
                None => (idx, end),
            });
            continue;
        }

        if ch == ',' {
            let mut saw_newline = false;
            let mut closes_after_nl = false;
            for next in input[end..].chars() {
                if next == '\n' || next == '\r' {
                    saw_newline = true;
                } else if next.is_whitespace() {
                    continue;
                } else {
                    closes_after_nl = saw_newline && matches!(next, ')' | ']' | '}');
                    break;
                }
            }
            if closes_after_nl {
                pending_ws = Some(match pending_ws {
                    Some((s, _)) => (s, end),
                    None => (idx, end),
                });
                continue;
            }
        }

        if let Some((ws_start, ws_end)) = pending_ws.take() {
            if last_char.is_some_and(is_collapsed_word_char) && is_collapsed_word_char(ch) {
                push_char(&mut text, &mut byte_starts, &mut byte_ends, ' ', ws_start, ws_end);
            }
        }

        if ch == '"' {
            in_double_quote = true;
            escaped = false;
        }
        push_char(&mut text, &mut byte_starts, &mut byte_ends, ch, idx, end);
        last_char = Some(ch);
        non_ws_chars += 1;
    }

    CollapsedText {
        text,
        byte_starts,
        byte_ends,
        non_ws_chars,
    }
}

/// Last-resort conservative fallback for formatter-wrapped or intra-line spacing
/// mismatches (e.g. single-line `old_text` vs `rustfmt`-wrapped multi-line code).
/// Refuses short anchors (`< 12` non-whitespace chars), pure-whitespace edits,
/// multi-line indentation-only mismatches, and ambiguous matches.
pub(super) fn find_collapsed_ws_match(
    source: &str,
    old_text: &str,
    new_text: &str,
    line_hint: Option<usize>,
    ending: &str,
) -> std::result::Result<Option<(usize, usize, String)>, String> {
    let needle = canonicalize_collapsed_ws(old_text);
    if needle.non_ws_chars < 12 || needle.text.is_empty() {
        return Ok(None);
    }
    let new_collapsed = canonicalize_collapsed_ws(new_text);
    if needle.text == new_collapsed.text {
        return Ok(None);
    }

    let haystack = canonicalize_collapsed_ws(source);
    let Some(first_ch) = needle.text.chars().next() else {
        return Ok(None);
    };
    let last_ch = needle.text.chars().next_back().unwrap_or(first_ch);
    let need_start_boundary = is_collapsed_word_char(first_ch);
    let need_end_boundary = is_collapsed_word_char(last_ch);

    let old_norm = normalize(old_text);
    let old_ends_nl = old_norm.ends_with('\n');
    let old_lead = leading_ws(old_norm.split('\n').next().unwrap_or(""));
    let old_trimmed_lines: Vec<&str> = old_norm
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();

    let stride = first_ch.len_utf8();
    let mut candidates: Vec<(usize, usize, usize)> = Vec::new();
    let mut from = 0usize;
    while let Some(found) = haystack.text[from..].find(&needle.text) {
        let m_start = from + found;
        let m_end = m_start + needle.text.len();
        from = m_start + stride;

        let raw_start = haystack.byte_starts[m_start];
        let raw_end = haystack.byte_ends[m_end - 1];

        if need_start_boundary
            && source[..raw_start]
                .chars()
                .next_back()
                .is_some_and(is_collapsed_word_char)
        {
            continue;
        }
        if need_end_boundary
            && source[raw_end..]
                .chars()
                .next()
                .is_some_and(is_collapsed_word_char)
        {
            continue;
        }

        // Preserve safety for indentation-only multi-line mismatches (already rejected
        // by `find_indent_shifted_spans` when relative indentation differs).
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

        let line_start = source[..raw_start].rfind('\n').map_or(0, |i| i + 1);
        let at_line_indent = source[line_start..raw_start]
            .bytes()
            .all(|b| b == b' ' || b == b'\t');
        if !old_lead.is_empty() && !at_line_indent {
            continue;
        }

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
            let after_ws = &tail[ws_len..];
            if after_ws.starts_with("\r\n") {
                span_end = raw_end + ws_len + 2;
            } else if after_ws.starts_with('\n') {
                span_end = raw_end + ws_len + 1;
            }
        }
        candidates.push((span_start, span_end, raw_start));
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
    let body = if !old_lead.is_empty() {
        let file_lead = &source[chosen.0..raw_start];
        if file_lead == old_lead {
            replacement
        } else {
            let Some(reindented) = reindent_replacement(
                new_text,
                old_lead,
                file_lead,
                IndentMode::SameRelative,
                ending,
            ) else {
                return Ok(None);
            };
            reindented
        }
    } else {
        replacement
    };
    Ok(Some((chosen.0, chosen.1, body)))
}

pub(super) fn find_trailing_ws_spans(source: &str, old_text: &str) -> Vec<(usize, usize)> {
    let norm = normalize(old_text);
    let ends_with_nl = norm.ends_with('\n');
    let body = if ends_with_nl { &norm[..norm.len() - 1] } else { &norm };
    if body.is_empty() {
        return Vec::new();
    }
    let needle: Vec<&str> = body
        .split('\n')
        .map(|l| l.trim_end_matches([' ', '\t']))
        .collect();
    if needle.iter().all(|l| l.is_empty()) {
        return Vec::new();
    }
    let mut lines: Vec<(usize, usize, usize, &str)> = Vec::new();
    let mut pos = 0usize;
    for chunk in source.split_inclusive('\n') {
        let end_with_eol = pos + chunk.len();
        let trimmed_eol = chunk.trim_end_matches(['\r', '\n']);
        let end_no_eol = pos + trimmed_eol.len();
        let trimmed_ws = trimmed_eol.trim_end_matches([' ', '\t']);
        lines.push((pos, end_no_eol, end_with_eol, trimmed_ws));
        pos = end_with_eol;
    }
    if lines.len() < needle.len() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    for start_idx in 0..=lines.len() - needle.len() {
        if needle
            .iter()
            .enumerate()
            .all(|(offset, expected)| lines[start_idx + offset].3 == *expected)
        {
            let byte_start = lines[start_idx].0;
            let last = lines[start_idx + needle.len() - 1];
            let byte_end = if ends_with_nl { last.2 } else { last.1 };
            matches.push((byte_start, byte_end));
        }
    }
    matches
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IndentMode {
    SameRelative,
    SpacesToTabs(usize),
    TabsToSpaces(usize),
}

#[derive(Clone, Debug)]
pub(super) struct IndentMatch {
    span: (usize, usize),
    file_base: String,
    mode: IndentMode,
}

fn leading_ws(line: &str) -> &str {
    let end = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    &line[..end]
}

fn common_ws_prefix<'a>(a: &'a str, b: &str) -> &'a str {
    let n = a
        .bytes()
        .zip(b.bytes())
        .take_while(|(x, y)| x == y)
        .count();
    &a[..n]
}

fn common_leading_ws<'a>(lines: impl Iterator<Item = &'a str>) -> &'a str {
    let mut prefix: Option<&'a str> = None;
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let ws = leading_ws(line);
        prefix = Some(match prefix {
            None => ws,
            Some(prev) => common_ws_prefix(prev, ws),
        });
    }
    prefix.unwrap_or("")
}

/// Find full-line windows whose non-empty code and relative line-to-line indentation
/// match `old_text` identically, differing only by a uniform leading indentation shift
/// (e.g. Go `\t\t\t` vs `\t\t`, or spaces vs tabs).
pub(super) fn find_indent_shifted_spans(source: &str, old_text: &str) -> (String, Vec<IndentMatch>) {
    let norm = normalize(old_text);
    let ends_with_nl = norm.ends_with('\n');
    let body = if ends_with_nl { &norm[..norm.len() - 1] } else { &norm };
    if body.is_empty() {
        return (String::new(), Vec::new());
    }
    let old_lines: Vec<&str> = body
        .split('\n')
        .map(|l| l.trim_end_matches([' ', '\t']))
        .collect();
    if old_lines.iter().all(|l| l.is_empty()) {
        return (String::new(), Vec::new());
    }
    let old_base = common_leading_ws(old_lines.iter().copied());
    let old_parts: Vec<(bool, &str, &str)> = old_lines
        .iter()
        .map(|line| {
            if line.is_empty() {
                (true, "", "")
            } else {
                let rest = &line[old_base.len()..];
                let rel = leading_ws(rest);
                (false, rel, &rest[rel.len()..])
            }
        })
        .collect();

    let mut src_lines: Vec<(usize, usize, usize, &str)> = Vec::new();
    let mut pos = 0usize;
    for chunk in source.split_inclusive('\n') {
        let end_with_eol = pos + chunk.len();
        let trimmed_eol = chunk.trim_end_matches(['\r', '\n']);
        let end_no_eol = pos + trimmed_eol.len();
        let trimmed_ws = trimmed_eol.trim_end_matches([' ', '\t']);
        src_lines.push((pos, end_no_eol, end_with_eol, trimmed_ws));
        pos = end_with_eol;
    }
    if src_lines.len() < old_parts.len() {
        return (old_base.to_owned(), Vec::new());
    }

    let mut matches = Vec::new();
    for start_idx in 0..=src_lines.len() - old_parts.len() {
        let window = &src_lines[start_idx..start_idx + old_parts.len()];
        // Fast check: code content (ignoring leading/trailing ws) and blank-line positions must match 100%.
        let code_matches = old_parts.iter().enumerate().all(|(k, &(blank, _, code))| {
            let line = window[k].3;
            if blank {
                line.is_empty()
            } else {
                !line.is_empty() && line.trim_start_matches([' ', '\t']) == code
            }
        });
        if !code_matches {
            continue;
        }
        let file_base = common_leading_ws(window.iter().map(|l| l.3));
        let rel_pairs: Vec<(&str, &str)> = old_parts
            .iter()
            .enumerate()
            .filter_map(|(k, &(blank, old_rel, _))| {
                if blank {
                    None
                } else {
                    let file_rel = leading_ws(&window[k].3[file_base.len()..]);
                    Some((old_rel, file_rel))
                }
            })
            .collect();

        let mode = if rel_pairs.iter().all(|(o, f)| o == f) {
            let all_rel_empty = rel_pairs.iter().all(|(o, _)| o.is_empty());
            if all_rel_empty
                && !old_base.is_empty()
                && !file_base.is_empty()
                && old_base.bytes().all(|b| b == b' ')
                && file_base.bytes().all(|b| b == b'\t')
                && old_base.len() % file_base.len() == 0
                && matches!(old_base.len() / file_base.len(), 2 | 4)
            {
                Some(IndentMode::SpacesToTabs(old_base.len() / file_base.len()))
            } else if all_rel_empty
                && !old_base.is_empty()
                && !file_base.is_empty()
                && old_base.bytes().all(|b| b == b'\t')
                && file_base.bytes().all(|b| b == b' ')
                && file_base.len() % old_base.len() == 0
                && matches!(file_base.len() / old_base.len(), 2 | 4)
            {
                Some(IndentMode::TabsToSpaces(file_base.len() / old_base.len()))
            } else {
                Some(IndentMode::SameRelative)
            }
        } else if let Some(width) = [4usize, 2].into_iter().find(|&w| {
            rel_pairs.iter().any(|(o, _)| !o.is_empty())
                && rel_pairs.iter().all(|(o, f)| {
                    o.bytes().all(|b| b == b' ')
                        && f.bytes().all(|b| b == b'\t')
                        && o.len() % w == 0
                        && f.len() == o.len() / w
                })
        }) {
            Some(IndentMode::SpacesToTabs(width))
        } else if let Some(width) = [4usize, 2].into_iter().find(|&w| {
            rel_pairs.iter().any(|(o, _)| !o.is_empty())
                && rel_pairs.iter().all(|(o, f)| {
                    o.bytes().all(|b| b == b'\t')
                        && f.bytes().all(|b| b == b' ')
                        && f.len() == o.len() * w
                })
        }) {
            Some(IndentMode::TabsToSpaces(width))
        } else {
            None
        };

        if let Some(mode) = mode {
            let byte_start = window[0].0;
            let last = window[window.len() - 1];
            let byte_end = if ends_with_nl { last.2 } else { last.1 };
            matches.push(IndentMatch {
                span: (byte_start, byte_end),
                file_base: file_base.to_owned(),
                mode,
            });
        }
    }
    (old_base.to_owned(), matches)
}

/// Uniformly shift `new_text` from `old_base` to `file_base` (and adapt relative
/// spaces/tabs when `mode` detected a spaces<->tabs mismatch). Returns `None` if
/// any non-empty line in `new_text` does not start with `old_base`, preventing
/// unintended indentation changes on out-of-block edits.
pub(super) fn reindent_replacement(
    new_text: &str,
    old_base: &str,
    file_base: &str,
    mode: IndentMode,
    ending: &str,
) -> Option<String> {
    if new_text.is_empty() {
        return Some(String::new());
    }
    let norm = normalize(new_text);
    let ends_with_nl = norm.ends_with('\n');
    let body = if ends_with_nl { &norm[..norm.len() - 1] } else { &norm };
    let mut out_lines = Vec::new();
    for line in body.split('\n') {
        if line.trim().is_empty() {
            out_lines.push(String::new());
            continue;
        }
        let rest = line.strip_prefix(old_base)?;
        let rel = leading_ws(rest);
        let code = &rest[rel.len()..];
        let new_rel = match mode {
            IndentMode::SameRelative => rel.to_owned(),
            IndentMode::SpacesToTabs(w) => {
                if !rel.bytes().all(|b| b == b' ') || rel.len() % w != 0 {
                    return None;
                }
                "\t".repeat(rel.len() / w)
            }
            IndentMode::TabsToSpaces(w) => {
                if !rel.bytes().all(|b| b == b'\t') {
                    return None;
                }
                " ".repeat(rel.len() * w)
            }
        };
        out_lines.push(format!("{file_base}{new_rel}{code}"));
    }
    let mut result = out_lines.join(ending);
    if ends_with_nl {
        result.push_str(ending);
    }
    Some(result)
}

pub(super) fn select_span(source: &str, spans: &[(usize, usize)], hint: Option<usize>) -> std::result::Result<(usize, usize), String> {
    let count = spans.len();
    let mut lines = Vec::new();
    let mut best = (usize::MAX, spans[0]);
    let mut second = usize::MAX;
    let (mut previous, mut line) = (0, 1usize);
    for &(start, end) in spans {
        line += source[previous..start].bytes().filter(|&b| b == b'\n').count();
        previous = start;
        if lines.len() < 10 {
            lines.push(line);
        }
        let distance = hint.map_or(0, |target| line.abs_diff(target));
        if distance < best.0 {
            second = best.0;
            best = (distance, (start, end));
        } else if distance < second {
            second = distance;
        }
    }
    if count == 1
        || (hint.is_some_and(|hint| hint > 0)
            && ((best.0 == 0 && second > 0) || (best.0 <= 30 && second >= best.0 + 10)))
    {
        return Ok(best.1);
    }
    let list = lines.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
    let suffix = if count > 10 && lines.len() == 10 { ", ..." } else { "" };
    Err(format!(
        "old_text is ambiguous: it occurs {count} times, at {} {list}{suffix}; supply more surrounding text or a 1-based line_hint near a clearly separated match; no edits applied",
        if lines.len() == 1 { "line" } else { "lines" }
    ))
}

// Compare trimmed lines with an insertion/deletion similarity (2 * LCS / total chars).
// A single missing delimiter still matches, but unrelated lines score zero.
pub(super) fn context_line_similarity(expected: &str, actual: &str) -> f64 {
    let (expected, actual) = (expected.trim(), actual.trim());
    if expected == actual {
        return 1.0;
    }
    let mut left = expected.chars().collect::<Vec<_>>();
    let mut right = actual.chars().collect::<Vec<_>>();
    let total = left.len() + right.len();
    let prefix = left.iter().zip(&right).take_while(|(a, b)| a == b).count();
    let suffix = left[prefix..].iter().rev().zip(right[prefix..].iter().rev())
        .take_while(|(a, b)| a == b).count();
    left.truncate(left.len() - suffix);
    right.truncate(right.len() - suffix);
    let (left, right) = (&left[prefix..], &right[prefix..]);
    // Bound the quadratic work; long identical lines and small typos still compare normally.
    if left.len().saturating_mul(right.len()) > 16_384 {
        return 0.0;
    }
    let mut lcs = vec![0; right.len() + 1];
    for a in left {
        let mut diagonal = 0;
        for (j, b) in right.iter().enumerate() {
            let previous = lcs[j + 1];
            lcs[j + 1] = if a == b { diagonal + 1 } else { lcs[j].max(previous) };
            diagonal = previous;
        }
    }
    2.0 * (prefix + suffix + lcs[right.len()]) as f64 / total as f64
}

pub(super) fn find_trimmed_context_span(
    source: &str,
    old_text: &str,
    new_text: &str,
    line_hint: Option<usize>,
) -> Option<(usize, usize, String)> {
    let old = normalize(old_text);
    let new = normalize(new_text);
    if old == new {
        return None;
    }
    let old_eol = old.ends_with('\n');
    let new_eol = new.ends_with('\n');
    let old: Vec<_> = old.split_terminator('\n').collect();
    let new: Vec<_> = new.split_terminator('\n').collect();
    if old.len() < 2 {
        return None;
    }
    // Compare literal lines so a requested whitespace change can't be stripped as context.
    let prefix = old.iter().take(old.len() - 1).zip(&new)
        .take_while(|(a, b)| a == b).count();
    let suffix = if old_eol == new_eol {
        old[prefix..].iter().rev().take(old.len() - prefix - 1)
            .zip(new[prefix..].iter().rev()).take_while(|(a, b)| a == b).count()
    } else {
        0
    };
    let old_end = old.len() - suffix;
    let core = &old[prefix..old_end];
    if prefix + suffix == 0
        || core.iter().flat_map(|line| line.chars()).filter(|c| !c.is_whitespace()).take(12).count() < 12
    {
        return None;
    }

    let mut offset = 0;
    let lines: Vec<_> = source.split_inclusive('\n').map(|chunk| {
        let body = chunk.strip_suffix('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line)).unwrap_or(chunk);
        let start = offset;
        offset += chunk.len();
        (start, body, offset)
    }).collect();
    let core_has_eol = suffix > 0 || old_eol;
    let matches: Vec<_> = lines.windows(core.len()).filter_map(|block| {
        let &(start, _, _) = block.first()?;
        let &(last_start, last, end) = block.last()?;
        let body_end = last_start + last.len();
        (block.iter().zip(core).all(|(line, &expected)| line.1 == expected)
            && (!core_has_eol || body_end < end)).then_some((start, body_end))
    }).collect();
    if matches.is_empty() {
        return None;
    }
    // The public hint start is for the original excerpt, including the stripped prefix.
    let hint = line_hint.filter(|&hint| hint > 0).and_then(|hint| hint.checked_add(prefix));
    let (start, body_end) = select_span(source, &matches, hint).ok()?;
    let first = lines.binary_search_by_key(&start, |line| line.0).ok()?;
    let after = first + core.len();
    let before = first.checked_sub(prefix)?;
    let neighbors = lines[before..first].iter().chain(lines.get(after..after + suffix)?);
    let expected = old[..prefix].iter().chain(&old[old_end..]);
    let (mut score, mut compared) = (0.0, 0);
    for (expected, (_, actual, _)) in expected.zip(neighbors) {
        if expected.trim().is_empty() {
            if !actual.trim().is_empty() {
                return None;
            }
        } else {
            score += context_line_similarity(expected, actual);
            compared += 1;
        }
    }
    if compared == 0 || score < 0.60 * f64::from(compared) {
        return None;
    }

    let line_end = lines[after - 1].2;
    let core_new = &new[prefix..new.len() - suffix];
    if core_new.is_empty() {
        // Delete the complete line(s), including their terminator when present.
        return Some((start, line_end, String::new()));
    }
    let eol = newline(source);
    let mut replacement = core_new.join(eol);
    if suffix > 0 || new_eol {
        replacement.push_str(eol);
    }
    Some((start, if core_has_eol { line_end } else { body_end }, replacement))
}

pub(super) fn adjust_ranges(ranges: &mut Vec<(usize, usize)>, start: usize, end: usize, new_len: usize) {
    let new_end = start + new_len;
    let delta = new_len as isize - (end - start) as isize;
    for (b, e) in ranges.iter_mut() {
        if *e <= start {
            continue;
        } else if *b >= end {
            *b = (*b as isize + delta).max(0) as usize;
            *e = (*e as isize + delta).max(0) as usize;
        } else {
            *b = (*b).min(start);
            *e = ((*e as isize + delta).max(new_end as isize)).max(0) as usize;
        }
    }
    ranges.push((start, new_end));
}

pub(super) fn old_text_preview(raw: &str) -> String {
    const MAX_CHARS: usize = 80;
    let mut chars = raw.chars();
    let clipped: String = chars.by_ref().take(MAX_CHARS).collect();
    let suffix = if chars.next().is_some() { "…" } else { "" };
    format!("{:?}{suffix}", clipped)
}

/// Apply text edits in memory (atomic all-or-nothing on error).
/// - Edits with `start_line` + `end_line` replace exact 1-based inclusive line ranges
///   (supporting pure insert `end_line == start_line - 1` and optional `old_text` safety check).
/// - When every edit in `edits` is a line-range edit, ranges are validated as non-overlapping
///   and applied in descending line order so earlier edits never shift later line numbers.
/// - Otherwise edits are applied sequentially in order, supporting both disjoint and chained edits.
pub fn text_edits_with_ranges_replace_all(
    source: &str,
    edits: &[crate::tools::TextEdit],
    replace_all: bool,
) -> Result<(String, Vec<(usize, usize)>)> {
    text_edits_for_path(None, source, edits, replace_all)
}

/// Apply text edits with optional file path context (enabling AST `symbol` editing,
/// `start_anchor`/`end_anchor` hashlines, token-stream fuzzy fallback, and AST symbol hints).
pub fn text_edits_for_path(
    path: Option<&Path>,
    source: &str,
    edits: &[crate::tools::TextEdit],
    replace_all: bool,
) -> Result<(String, Vec<(usize, usize)>)> {
    if edits.is_empty() || edits.len() > 128 {
        return Err(ToolError::InvalidEdit(
            "provide between 1 and 128 edits".into(),
        ));
    }
    for (index, edit) in edits.iter().enumerate() {
        if edit.start_line.is_some() != edit.end_line.is_some() {
            return Err(ToolError::IndexedEdit {
                index,
                message: "start_line and end_line must both be provided together".into(),
            });
        }
        if edit.end_anchor.is_some() && edit.start_anchor.is_none() {
            return Err(ToolError::IndexedEdit {
                index,
                message: "end_anchor requires start_anchor".into(),
            });
        }
    }
    let all_line_ranges = edits.iter().all(|edit| {
        edit.start_line.is_some()
            && edit.end_line.is_some()
            && edit.symbol.is_none()
            && edit.start_anchor.is_none()
    });
    let execution_order: Vec<usize> = if all_line_ranges && edits.len() > 1 {
        let mut sorted: Vec<(usize, usize, usize)> = edits
            .iter()
            .enumerate()
            .map(|(idx, e)| (e.start_line.unwrap(), e.end_line.unwrap(), idx))
            .collect();
        sorted.sort_by_key(|&(start, end, idx)| (start, end, idx));
        for pair in sorted.windows(2) {
            let (ps, pe, pidx) = pair[0];
            let (cs, ce, cidx) = pair[1];
            let prev_insert = ps >= 1 && pe == ps - 1;
            let curr_insert = cs >= 1 && ce == cs - 1;
            let overlaps = if prev_insert && curr_insert {
                cs == ps
            } else if prev_insert {
                // Pure insert right before `ps` followed by replacement starting at `cs == ps` is ambiguous.
                cs == ps
            } else {
                // Regular `[ps, pe]` overlaps regular `[cs, ce]` or pure insert at `cs <= pe`.
                cs <= pe
            };
            if overlaps {
                return Err(ToolError::IndexedEdit {
                    index: cidx,
                    message: format!(
                        "line range {cs}..={ce} overlaps with edit #{pidx} ({ps}..={pe}); combine or separate overlapping line-range edits"
                    ),
                });
            }
        }
        // Apply from bottom to top so replacing higher line numbers never shifts lower ones.
        sorted.into_iter().rev().map(|(_, _, idx)| idx).collect()
    } else {
        (0..edits.len()).collect()
    };

    let ending = newline(source);
    let mut output = source.to_owned();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for index in execution_order {
        let edit = &edits[index];
        let invalid = |message| ToolError::IndexedEdit { index, message };

        // 1) Hashline anchor range (`start_anchor` + optional `end_anchor`, e.g. `42#a3f1`)
        if let Some(start_anchor) = edit.start_anchor.as_deref() {
            let start = hashline::resolve_hash_anchor(&output, start_anchor).map_err(invalid)?;
            let end = match edit.end_anchor.as_deref() {
                Some(end_anchor) => hashline::resolve_hash_anchor(&output, end_anchor).map_err(invalid)?,
                None => start,
            };
            let expected = (!edit.old_text.is_empty()).then_some(edit.old_text.as_str());
            let (begin, finish, body) =
                line_range_span_and_body(&output, start, end, &edit.new_text, expected)
                    .map_err(|err| invalid(err.to_string()))?;
            output.replace_range(begin..finish, &body);
            adjust_ranges(&mut ranges, begin, finish, body.len());
            continue;
        }

        // 2) AST symbol-level or symbol-scoped edit (`symbol` + optional `symbol_mode`)
        if let Some(sym_query) = edit.symbol.as_deref() {
            let effective_path = path.unwrap_or_else(|| Path::new("snippet.rs"));
            let spans = qa_code_index::index::symbol_span::extract_file_symbol_spans(
                effective_path,
                &output,
            );
            let sym = qa_code_index::index::symbol_span::resolve_symbol_span(
                &spans,
                sym_query,
                edit.line_hint,
            )
            .map_err(invalid)?;
            let mode = edit.symbol_mode.unwrap_or_else(|| {
                if edit.old_text.is_empty() {
                    SymbolEditMode::Replace
                } else {
                    SymbolEditMode::EditInside
                }
            });
            match mode {
                SymbolEditMode::Replace => {
                    let expected = (!edit.old_text.is_empty()).then_some(edit.old_text.as_str());
                    let (begin, finish, body) = line_range_span_and_body(
                        &output,
                        sym.start_line,
                        sym.end_line,
                        &edit.new_text,
                        expected,
                    )
                    .map_err(|err| invalid(err.to_string()))?;
                    output.replace_range(begin..finish, &body);
                    adjust_ranges(&mut ranges, begin, finish, body.len());
                    continue;
                }
                SymbolEditMode::InsertBefore => {
                    let (begin, finish, body) = line_range_span_and_body(
                        &output,
                        sym.start_line,
                        sym.start_line - 1,
                        &edit.new_text,
                        None,
                    )
                    .map_err(|err| invalid(err.to_string()))?;
                    output.replace_range(begin..finish, &body);
                    adjust_ranges(&mut ranges, begin, finish, body.len());
                    continue;
                }
                SymbolEditMode::InsertAfter => {
                    let (begin, finish, body) = line_range_span_and_body(
                        &output,
                        sym.end_line + 1,
                        sym.end_line,
                        &edit.new_text,
                        None,
                    )
                    .map_err(|err| invalid(err.to_string()))?;
                    output.replace_range(begin..finish, &body);
                    adjust_ranges(&mut ranges, begin, finish, body.len());
                    continue;
                }
                SymbolEditMode::EditInside => {
                    if edit.old_text.is_empty() {
                        return Err(invalid(
                            "symbol_mode='edit_inside' requires non-empty old_text".into(),
                        ));
                    }
                    let Some((sym_b, sym_e)) =
                        line_range_bytes(&output, sym.start_line, sym.end_line)
                    else {
                        return Err(invalid(format!(
                            "symbol `{}` span L{}-L{} out of bounds",
                            sym.qualified_name, sym.start_line, sym.end_line
                        )));
                    };
                    let slice = &output[sym_b..sym_e];
                    let rel_hint = edit
                        .line_hint
                        .map(|h| h.saturating_sub(sym.start_line - 1).max(1));
                    let replacements = match_anchor_replacements(
                        slice,
                        &edit.old_text,
                        &edit.new_text,
                        rel_hint,
                        replace_all || edit.replace_all,
                        ending,
                        None,
                    )
                    .map_err(|msg| {
                        invalid(format!(
                            "inside symbol `{}` (L{}-L{}): {msg}",
                            sym.qualified_name, sym.start_line, sym.end_line
                        ))
                    })?;
                    for (s, e, body) in replacements.into_iter().rev() {
                        let abs_s = sym_b + s;
                        let abs_e = sym_b + e;
                        output.replace_range(abs_s..abs_e, &body);
                        adjust_ranges(&mut ranges, abs_s, abs_e, body.len());
                    }
                    continue;
                }
            }
        }

        // 3) Explicit 1-based line-range edit
        if let (Some(start), Some(end)) = (edit.start_line, edit.end_line) {
            let expected = (!edit.old_text.is_empty()).then_some(edit.old_text.as_str());
            let (begin, finish, body) =
                line_range_span_and_body(&output, start, end, &edit.new_text, expected)
                    .map_err(|err| invalid(err.to_string()))?;
            output.replace_range(begin..finish, &body);
            adjust_ranges(&mut ranges, begin, finish, body.len());
            continue;
        }
        if edit.old_text.is_empty() {
            return Err(invalid("old_text must be a nonempty unique anchor (or provide start_line + end_line, start_anchor, or symbol); insert by retaining the anchor in new_text".into()));
        }

        let replacements = match_anchor_replacements(
            &output,
            &edit.old_text,
            &edit.new_text,
            edit.line_hint,
            replace_all || edit.replace_all,
            ending,
            path,
        )
        .map_err(invalid)?;

        for (start, end, body) in replacements.into_iter().rev() {
            output.replace_range(start..end, &body);
            adjust_ranges(&mut ranges, start, end, body.len());
        }
    }
    ranges.sort_by_key(|r| r.0);
    Ok((output, ranges))
}

fn match_anchor_replacements(
    output: &str,
    old_text: &str,
    new_text: &str,
    line_hint: Option<usize>,
    all: bool,
    ending: &str,
    path: Option<&Path>,
) -> std::result::Result<Vec<(usize, usize, String)>, String> {
    // Multi-tier anchor matching:
    // 1) Exact bytes
    // 2) Newline-normalized bytes
    // 3) Trailing-whitespace-normalized full lines
    // 4) Uniform leading-indentation-shifted full lines (auto-reindenting new_text)
    // 5) Unique whole-line core with verified unchanged edge context
    // 6) Conservative Unicode typography normalization
    // 7) Formatter/whitespace-collapsed unique match
    // 8) Compiler-grade lexical token-stream match (ignoring comments, wrapping & trailing commas)
    let normalized = normalize(old_text).replace('\n', ending);
    let replacement = normalize(new_text).replace('\n', ending);
    let old_preview = old_text_preview(old_text);
    let not_found_error = |current: &str| {
        match closest_lines_with_start(current, old_text) {
            Some((closest_ln, lines)) => {
                let sym_hint = path
                    .and_then(|p| {
                        let spans =
                            qa_code_index::index::symbol_span::extract_file_symbol_spans(p, current);
                        qa_code_index::index::symbol_span::enclosing_symbol_at_line(&spans, closest_ln)
                            .map(|s| {
                                format!(
                                    "\nInside AST symbol `{}` (lines {}-{}). Tip: you can pass `symbol: \"{}\"` to scope or replace this symbol directly.",
                                    s.qualified_name, s.start_line, s.end_line, s.qualified_name
                                )
                            })
                    })
                    .unwrap_or_default();
                format!(
                    "old_text not found ({old_preview}); no edits applied. The closest {lines}\nCopy old_text exactly from these lines, without the line numbers.{sym_hint}"
                )
            }
            None => format!(
                "old_text not found ({old_preview}), and no line of it appears in the file; no edits applied"
            ),
        }
    };

    if output.contains(old_text) {
        if all {
            return Ok(output
                .match_indices(old_text)
                .map(|(start, _)| (start, start + old_text.len(), replacement.clone()))
                .collect());
        } else {
            let start = select_anchor(output, old_text, line_hint)?;
            return Ok(vec![(start, start + old_text.len(), replacement)]);
        }
    }
    if output.contains(&normalized) {
        if all {
            return Ok(output
                .match_indices(&normalized)
                .map(|(start, _)| (start, start + normalized.len(), replacement.clone()))
                .collect());
        } else {
            let start = select_anchor(output, &normalized, line_hint)?;
            return Ok(vec![(start, start + normalized.len(), replacement)]);
        }
    }

    let ws_matches = find_trailing_ws_spans(output, old_text);
    if !ws_matches.is_empty() {
        if all {
            let mut filtered = Vec::new();
            let mut cursor = 0usize;
            for (s, e) in ws_matches {
                if s >= cursor {
                    filtered.push((s, e, replacement.clone()));
                    cursor = e;
                }
            }
            return Ok(filtered);
        } else {
            let (s, e) = select_span(output, &ws_matches, line_hint)?;
            return Ok(vec![(s, e, replacement)]);
        }
    }

    let (old_base, indent_matches) = find_indent_shifted_spans(output, old_text);
    if !indent_matches.is_empty() {
        let selected_matches: Vec<IndentMatch> = if all {
            let mut filtered = Vec::new();
            let mut cursor = 0usize;
            for m in indent_matches {
                if m.span.0 >= cursor {
                    cursor = m.span.1;
                    filtered.push(m);
                }
            }
            filtered
        } else {
            let raw_spans: Vec<(usize, usize)> = indent_matches.iter().map(|m| m.span).collect();
            let chosen = select_span(output, &raw_spans, line_hint)?;
            let matched = indent_matches
                .into_iter()
                .find(|m| m.span == chosen)
                .expect("selected span comes from indent_matches");
            vec![matched]
        };
        let mut reindented = Vec::with_capacity(selected_matches.len());
        for m in selected_matches {
            let Some(new_body) =
                reindent_replacement(new_text, &old_base, &m.file_base, m.mode, ending)
            else {
                return Err(not_found_error(output));
            };
            reindented.push((m.span.0, m.span.1, new_body));
        }
        return Ok(reindented);
    }

    if !all
        && let Some(fallback) = find_trimmed_context_span(output, old_text, new_text, line_hint)
    {
        return Ok(vec![fallback]);
    }

    let spans = find_typography_spans(output, old_text, all);
    if !spans.is_empty() {
        if all {
            return Ok(spans
                .into_iter()
                .map(|(s, e)| (s, e, replacement.clone()))
                .collect());
        } else {
            let (s, e) = select_span(output, &spans, line_hint)?;
            return Ok(vec![(s, e, replacement)]);
        }
    }

    if !all {
        if let Some(fallback) =
            find_collapsed_ws_match(output, old_text, new_text, line_hint, ending)?
        {
            return Ok(vec![fallback]);
        }
        if let Some(fallback) =
            token_match::find_token_stream_match(output, old_text, new_text, line_hint, ending)?
        {
            return Ok(vec![fallback]);
        }
    }

    Err(not_found_error(output))
}

