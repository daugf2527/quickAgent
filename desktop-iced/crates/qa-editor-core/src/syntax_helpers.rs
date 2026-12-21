//! Language-aware editing helpers: bracket matching, indentation detection & guides,
//! comment tokens, outline symbols (zero-LSP fallback), and word-based completions.

use crate::buffer::TextBuffer;
use crate::selection::Pos;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndentSpec {
    pub use_tabs: bool,
    pub size: usize,
}

impl Default for IndentSpec {
    fn default() -> Self {
        Self {
            use_tabs: false,
            size: 4,
        }
    }
}

impl IndentSpec {
    pub fn unit(self) -> String {
        if self.use_tabs {
            "\t".to_owned()
        } else {
            " ".repeat(self.size.max(1))
        }
    }

    pub fn label(self) -> String {
        if self.use_tabs {
            format!("Tab: {}", self.size)
        } else {
            format!("空格: {}", self.size)
        }
    }
}

/// Auto-detect tab vs space indentation (2 or 4 spaces) from the first 300 lines.
pub fn detect_indentation(buf: &TextBuffer, path: &str) -> IndentSpec {
    let mut tab_lines = 0usize;
    let mut space_diffs_2 = 0usize;
    let mut space_diffs_4 = 0usize;
    let mut prev_spaces = 0usize;

    for line in buf.lines().iter().take(300) {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with('\t') {
            tab_lines += 1;
            prev_spaces = 0;
        } else {
            let sp = line.bytes().take_while(|&b| b == b' ').count();
            if sp > 0 {
                let diff = sp.abs_diff(prev_spaces);
                if diff == 2 {
                    space_diffs_2 += 1;
                } else if diff == 4 {
                    space_diffs_4 += 1;
                } else if sp % 4 == 0 {
                    space_diffs_4 += 1;
                } else if sp % 2 == 0 {
                    space_diffs_2 += 1;
                }
            }
            prev_spaces = sp;
        }
    }

    if tab_lines > (space_diffs_2 + space_diffs_4).max(2) {
        return IndentSpec {
            use_tabs: true,
            size: 4,
        };
    }
    if space_diffs_2 > space_diffs_4 {
        return IndentSpec {
            use_tabs: false,
            size: 2,
        };
    }
    if space_diffs_4 > 0 {
        return IndentSpec {
            use_tabs: false,
            size: 4,
        };
    }

    // Extension default when file is empty / unindented.
    let ext = path_ext(path);
    match ext.as_str() {
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "json" | "jsonc" | "yaml" | "yml"
        | "html" | "htm" | "css" | "scss" | "xml" | "svg" => IndentSpec {
            use_tabs: false,
            size: 2,
        },
        "go" | "makefile" => IndentSpec {
            use_tabs: true,
            size: 4,
        },
        _ => IndentSpec::default(),
    }
}

pub fn path_ext(path: &str) -> String {
    let base = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if base.eq_ignore_ascii_case("makefile") {
        return "makefile".to_owned();
    }
    if base.eq_ignore_ascii_case("dockerfile") {
        return "dockerfile".to_owned();
    }
    base.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn line_comment_prefix(path: &str) -> &'static str {
    match path_ext(path).as_str() {
        "py" | "pyi" | "sh" | "bash" | "zsh" | "toml" | "yaml" | "yml" | "rb" | "ps1"
        | "makefile" | "dockerfile" => "#",
        "sql" | "lua" | "hs" => "--",
        "html" | "htm" | "xml" | "svg" => "<!--",
        _ => "//",
    }
}

pub fn block_comment_delimiters(path: &str) -> (&'static str, &'static str) {
    match path_ext(path).as_str() {
        "html" | "htm" | "xml" | "svg" | "md" => ("<!--", "-->"),
        "py" | "pyi" => ("\"\"\"", "\"\"\""),
        "lua" => ("--[[", "]]"),
        _ => ("/*", "*/"),
    }
}

pub fn auto_pair_close(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        '`' => Some('`'),
        _ => None,
    }
}

pub fn is_closing_pair_char(ch: char) -> bool {
    matches!(ch, ')' | ']' | '}' | '"' | '\'' | '`')
}

/// Find the matching bracket pair `(open_or_cursor_pos, matching_pos)` if cursor is adjacent to `()[]{}`.
pub fn find_matching_bracket(buf: &TextBuffer, cursor: Pos) -> Option<(Pos, Pos)> {
    let p = buf.clamp_pos(cursor);
    let line = buf.line(p.line)?;
    let chars: Vec<char> = line.chars().collect();

    let candidates = [
        p.col.checked_sub(1).and_then(|c| chars.get(c).map(|&ch| (Pos::new(p.line, c), ch))),
        chars.get(p.col).map(|&ch| (Pos::new(p.line, p.col), ch)),
    ];

    let (origin, bracket) = candidates
        .into_iter()
        .flatten()
        .find(|(_, ch)| matches!(ch, '(' | ')' | '[' | ']' | '{' | '}'))?;

    let (target, forward) = match bracket {
        '(' => (')', true),
        '[' => (']', true),
        '{' => ('}', true),
        ')' => ('(', false),
        ']' => ('[', false),
        '}' => ('{', false),
        _ => return None,
    };

    const MAX_SCAN_LINES: usize = 800;
    let mut depth = 0i32;

    if forward {
        let end_line = (origin.line + MAX_SCAN_LINES).min(buf.line_count());
        for l in origin.line..end_line {
            let text = buf.line(l).unwrap_or("");
            let start_c = if l == origin.line { origin.col } else { 0 };
            for (c, ch) in text.chars().enumerate().skip(start_c) {
                if ch == bracket {
                    depth += 1;
                } else if ch == target {
                    depth -= 1;
                    if depth == 0 {
                        return Some((origin, Pos::new(l, c)));
                    }
                }
            }
        }
    } else {
        let start_line = origin.line.saturating_sub(MAX_SCAN_LINES);
        for l in (start_line..=origin.line).rev() {
            let text = buf.line(l).unwrap_or("");
            let chars: Vec<char> = text.chars().collect();
            let end_c = if l == origin.line {
                origin.col
            } else {
                chars.len().saturating_sub(1)
            };
            if chars.is_empty() {
                continue;
            }
            for c in (0..=end_c.min(chars.len() - 1)).rev() {
                let ch = chars[c];
                if ch == bracket {
                    depth += 1;
                } else if ch == target {
                    depth -= 1;
                    if depth == 0 {
                        return Some((origin, Pos::new(l, c)));
                    }
                }
            }
        }
    }
    None
}

/// Visual indent column for a line (for empty lines, infers minimum indent of nearest surrounding non-empty lines).
pub fn indent_guide_level(buf: &TextBuffer, line_idx: usize, tab_size: usize) -> usize {
    let tab = tab_size.max(1);
    let measure = |s: &str| -> Option<usize> {
        if s.trim().is_empty() {
            return None;
        }
        let mut col = 0usize;
        for ch in s.chars() {
            match ch {
                ' ' => col += 1,
                '\t' => col += tab - (col % tab),
                _ => break,
            }
        }
        Some(col / tab)
    };
    if let Some(lvl) = buf.line(line_idx).and_then(measure) {
        return lvl;
    }
    let prev = (0..line_idx)
        .rev()
        .take(30)
        .find_map(|i| buf.line(i).and_then(measure));
    let next = ((line_idx + 1)..buf.line_count())
        .take(30)
        .find_map(|i| buf.line(i).and_then(measure));
    match (prev, next) {
        (Some(a), Some(b)) => a.min(b),
        _ => 0,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineSymbol {
    pub name: String,
    pub kind: &'static str,
    /// 1-based line number.
    pub line: usize,
    pub depth: usize,
}

/// Lightweight zero-LSP document outline extractor (functions, types, traits, impls, classes, headings).
pub fn extract_outline(buf: &TextBuffer, path: &str) -> Vec<OutlineSymbol> {
    let ext = path_ext(path);
    let mut out = Vec::new();
    for (idx, line) in buf.lines().iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let indent = line.len().saturating_sub(trimmed.len());
        let depth = (indent / 4).min(4);

        if matches!(ext.as_str(), "md" | "markdown" | "mdx") {
            let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
            if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
                let title = trimmed[hashes..].trim();
                if !title.is_empty() {
                    out.push(OutlineSymbol {
                        name: title.to_owned(),
                        kind: "h",
                        line: idx + 1,
                        depth: hashes - 1,
                    });
                }
            }
            continue;
        }

        if let Some((kind, name)) = parse_code_outline_line(trimmed, &ext) {
            out.push(OutlineSymbol {
                name,
                kind,
                line: idx + 1,
                depth,
            });
            if out.len() >= 400 {
                break;
            }
        }
    }
    out
}

fn strip_visibility_prefix(s: &str) -> &str {
    let mut cur = s;
    for kw in [
        "pub(crate) ",
        "pub(super) ",
        "pub ",
        "export default ",
        "export ",
        "async ",
        "unsafe ",
        "default ",
        "abstract ",
        "static ",
    ] {
        if let Some(rest) = cur.strip_prefix(kw) {
            cur = rest.trim_start();
        }
    }
    cur
}

fn parse_code_outline_line(trimmed: &str, ext: &str) -> Option<(&'static str, String)> {
    let s = strip_visibility_prefix(trimmed);

    let take_ident = |rest: &str| -> Option<String> {
        let ident: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '<' | '>'))
            .collect();
        let clean = ident.trim_end_matches([':', '<', '>']);
        if clean.is_empty() {
            None
        } else {
            Some(clean.to_owned())
        }
    };

    match ext {
        "rs" => {
            if let Some(r) = s.strip_prefix("fn ") {
                return Some(("fn", take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("struct ") {
                return Some(("typ", take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("enum ") {
                return Some(("enm", take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("trait ") {
                return Some(("trt", take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("impl") && r.starts_with([' ', '<']) {
                let sig: String = r.trim().split('{').next().unwrap_or("").trim().chars().take(48).collect();
                if !sig.is_empty() {
                    return Some(("imp", format!("impl {sig}")));
                }
            }
            if let Some(r) = s.strip_prefix("mod ") {
                return Some(("mod", take_ident(r)?));
            }
        }
        "py" | "pyi" => {
            if let Some(r) = s.strip_prefix("def ") {
                return Some(("fn", take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("class ") {
                return Some(("typ", take_ident(r)?));
            }
        }
        "go" => {
            if let Some(r) = s.strip_prefix("func ") {
                let sig: String = r.split('{').next().unwrap_or("").trim().chars().take(48).collect();
                if !sig.is_empty() {
                    return Some(("fn", sig));
                }
            }
            if let Some(r) = s.strip_prefix("type ") {
                return Some(("typ", take_ident(r)?));
            }
        }
        _ => {
            if let Some(r) = s.strip_prefix("function ") {
                return Some(("fn", take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("class ") {
                return Some(("typ", take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("interface ") {
                return Some(("trt", take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("type ") {
                return Some(("typ", take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("enum ") {
                return Some(("enm", take_ident(r)?));
            }
        }
    }
    None
}

/// Word-based completion fallback (matches Vanilla VS Code when no LSP server is running).
pub fn collect_word_completions(buf: &TextBuffer, prefix: &str, max_items: usize) -> Vec<String> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let prefix_lower = prefix.to_ascii_lowercase();
    let mut exact_prefix = BTreeSet::new();
    let mut contains = BTreeSet::new();

    for line in buf.lines() {
        for word in line.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            if word.len() <= prefix.len() || word == prefix || word.len() > 64 {
                continue;
            }
            if word.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            let lower = word.to_ascii_lowercase();
            if lower.starts_with(&prefix_lower) {
                exact_prefix.insert(word.to_owned());
            } else if lower.contains(&prefix_lower) {
                contains.insert(word.to_owned());
            }
        }
    }

    let mut out: Vec<String> = exact_prefix.into_iter().take(max_items).collect();
    if out.len() < max_items {
        out.extend(contains.into_iter().take(max_items - out.len()));
    }
    out
}
