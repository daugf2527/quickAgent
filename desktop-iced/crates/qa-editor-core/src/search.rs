//! In-document search & replace engine with case-sensitivity, whole-word, and regex support.

use crate::buffer::{TextBuffer, byte_to_char};
use crate::selection::Pos;
use regex::RegexBuilder;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchQuery {
    pub needle: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    /// 0-based line index.
    pub line: usize,
    /// 0-based inclusive start char column.
    pub start_col: usize,
    /// 0-based exclusive end char column.
    pub end_col: usize,
}

impl SearchMatch {
    pub fn start_pos(&self) -> Pos {
        Pos::new(self.line, self.start_col)
    }

    pub fn end_pos(&self) -> Pos {
        Pos::new(self.line, self.end_col)
    }
}

pub const MAX_SEARCH_MATCHES: usize = 5000;

/// Find all matches in `buf` matching `query`. Returns `Err(msg)` only on invalid regex syntax.
pub fn find_matches(buf: &TextBuffer, query: &SearchQuery) -> Result<Vec<SearchMatch>, String> {
    if query.needle.is_empty() {
        return Ok(Vec::new());
    }

    let pattern = if query.use_regex {
        if query.whole_word {
            format!(r"\b(?:{})\b", query.needle)
        } else {
            query.needle.clone()
        }
    } else {
        let escaped = regex::escape(&query.needle);
        if query.whole_word {
            format!(r"\b{escaped}\b")
        } else {
            escaped
        }
    };

    let re = RegexBuilder::new(&pattern)
        .case_insensitive(!query.case_sensitive)
        .build()
        .map_err(|e| format!("无效正则: {e}"))?;

    let mut out = Vec::new();
    for (line_idx, line) in buf.lines().iter().enumerate() {
        for m in re.find_iter(line) {
            if m.start() == m.end() {
                continue;
            }
            let start_col = byte_to_char(line, m.start());
            let end_col = byte_to_char(line, m.end());
            out.push(SearchMatch {
                line: line_idx,
                start_col,
                end_col,
            });
            if out.len() >= MAX_SEARCH_MATCHES {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

/// Binary-search slice of matches falling on `line` (assumes `matches` is sorted by line/col).
pub fn matches_on_line(matches: &[SearchMatch], line: usize) -> &[SearchMatch] {
    let start = matches.partition_point(|m| m.line < line);
    let end = matches[start..].partition_point(|m| m.line == line) + start;
    &matches[start..end]
}
