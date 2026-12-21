//! Line-indexed UTF-8 text buffer with O(1) line access, CRLF/LF preservation,
//! and incremental column width tracking for smooth large-file editing.

use crate::selection::Pos;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
        }
    }

    pub fn from_str_hint(s: &str) -> Self {
        if s == "\r\n" || s.eq_ignore_ascii_case("crlf") {
            Self::CrLf
        } else {
            Self::Lf
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextBuffer {
    lines: Vec<String>,
    line_ending: LineEnding,
    version: u64,
}

impl Default for TextBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextBuffer {
    pub fn new() -> Self {
        Self {
            lines: vec![String::new()],
            line_ending: LineEnding::Lf,
            version: 0,
        }
    }

    pub fn from_text(raw: &str) -> Self {
        let line_ending = if raw.contains("\r\n") {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        };
        let lines = split_lines_normalized(raw);
        Self {
            lines,
            line_ending,
            version: 1,
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn bump_version(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn set_line_ending(&mut self, eol: LineEnding) {
        if self.line_ending != eol {
            self.line_ending = eol;
            self.bump_version();
        }
    }

    pub fn line_count(&self) -> usize {
        self.lines.len().max(1)
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn line(&self, idx: usize) -> Option<&str> {
        self.lines.get(idx).map(String::as_str)
    }

    pub fn line_char_len(&self, idx: usize) -> usize {
        self.lines
            .get(idx)
            .map(|l| l.chars().count())
            .unwrap_or(0)
    }

    pub fn clamp_pos(&self, pos: Pos) -> Pos {
        let max_line = self.lines.len().saturating_sub(1);
        let line = pos.line.min(max_line);
        let col = pos.col.min(self.line_char_len(line));
        Pos::new(line, col)
    }

    pub fn end_pos(&self) -> Pos {
        let last = self.lines.len().saturating_sub(1);
        Pos::new(last, self.line_char_len(last))
    }

    /// Returns LF-normalized full document text (canonical representation for LSP & diffing).
    pub fn text_lf(&self) -> String {
        self.lines.join("\n")
    }

    /// Returns document text serialized using the buffer's active line ending (`LF` or `CRLF`).
    pub fn text_with_eol(&self) -> String {
        self.lines.join(self.line_ending.as_str())
    }

    /// Display column width of the widest line (tab = 4 or tab_size, non-ASCII = 2).
    pub fn max_display_columns(&self, tab_size: usize) -> usize {
        let tab = tab_size.max(1);
        self.lines
            .iter()
            .map(|l| display_columns(l, tab))
            .max()
            .unwrap_or(0)
    }

    /// Extract LF-normalized text between `start` and `end` (inclusive of start, exclusive of end).
    pub fn slice(&self, start: Pos, end: Pos) -> String {
        let a = self.clamp_pos(start.min(end));
        let b = self.clamp_pos(start.max(end));
        if a == b {
            return String::new();
        }
        if a.line == b.line {
            let line = &self.lines[a.line];
            let s = char_to_byte(line, a.col);
            let e = char_to_byte(line, b.col);
            return line[s..e].to_owned();
        }
        let mut out = String::new();
        let first = &self.lines[a.line];
        out.push_str(&first[char_to_byte(first, a.col)..]);
        for l in (a.line + 1)..b.line {
            out.push('\n');
            out.push_str(&self.lines[l]);
        }
        out.push('\n');
        let last = &self.lines[b.line];
        out.push_str(&last[..char_to_byte(last, b.col)]);
        out
    }

    /// Replace range `[start, end)` with `replacement` (auto-normalizing `\r\n` -> `\n`).
    /// Returns `(removed_text, new_end_pos)`.
    pub fn replace_range(&mut self, start: Pos, end: Pos, replacement: &str) -> (String, Pos) {
        let a = self.clamp_pos(start.min(end));
        let b = self.clamp_pos(start.max(end));
        let removed = self.slice(a, b);

        let prefix = {
            let line = &self.lines[a.line];
            line[..char_to_byte(line, a.col)].to_owned()
        };
        let suffix = {
            let line = &self.lines[b.line];
            line[char_to_byte(line, b.col)..].to_owned()
        };

        let ins_lines = split_lines_normalized(replacement);
        let new_end = if ins_lines.len() == 1 {
            let merged = format!("{prefix}{}{suffix}", ins_lines[0]);
            let end_col = a.col + ins_lines[0].chars().count();
            self.lines.splice(a.line..=b.line, std::iter::once(merged));
            Pos::new(a.line, end_col)
        } else {
            let last_ins_chars = ins_lines.last().map(|s| s.chars().count()).unwrap_or(0);
            let last_line_idx = a.line + ins_lines.len() - 1;
            let mut built = Vec::with_capacity(ins_lines.len());
            for (i, seg) in ins_lines.into_iter().enumerate() {
                if i == 0 {
                    built.push(format!("{prefix}{seg}"));
                } else {
                    built.push(seg);
                }
            }
            if let Some(last) = built.last_mut() {
                last.push_str(&suffix);
            }
            self.lines.splice(a.line..=b.line, built);
            Pos::new(last_line_idx, last_ins_chars)
        };

        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.bump_version();
        (removed, new_end)
    }

    pub fn char_at(&self, pos: Pos) -> Option<char> {
        self.lines.get(pos.line)?.chars().nth(pos.col)
    }

    /// Move one character left across line boundaries.
    pub fn prev_pos(&self, pos: Pos) -> Pos {
        let p = self.clamp_pos(pos);
        if p.col > 0 {
            Pos::new(p.line, p.col - 1)
        } else if p.line > 0 {
            Pos::new(p.line - 1, self.line_char_len(p.line - 1))
        } else {
            p
        }
    }

    /// Move one character right across line boundaries.
    pub fn next_pos(&self, pos: Pos) -> Pos {
        let p = self.clamp_pos(pos);
        let len = self.line_char_len(p.line);
        if p.col < len {
            Pos::new(p.line, p.col + 1)
        } else if p.line + 1 < self.lines.len() {
            Pos::new(p.line + 1, 0)
        } else {
            p
        }
    }
}

pub fn split_lines_normalized(raw: &str) -> Vec<String> {
    if raw.is_empty() {
        return vec![String::new()];
    }
    let normalized = if raw.contains('\r') {
        raw.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        raw.to_owned()
    };
    normalized.split('\n').map(str::to_owned).collect()
}

pub fn char_to_byte(s: &str, char_idx: usize) -> usize {
    if char_idx == 0 {
        return 0;
    }
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

pub fn byte_to_char(s: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(s.len());
    let mut b = clamped;
    while b > 0 && !s.is_char_boundary(b) {
        b -= 1;
    }
    s[..b].chars().count()
}

pub fn display_columns(line: &str, tab_size: usize) -> usize {
    let tab = tab_size.max(1);
    let mut col = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            col += tab - (col % tab);
        } else if !ch.is_ascii() {
            col += 2;
        } else {
            col += 1;
        }
    }
    col
}

/// Visual column offset (in ASCII cell units) of `char_col` within `line`.
pub fn char_col_to_visual_col(line: &str, char_col: usize, tab_size: usize) -> usize {
    let tab = tab_size.max(1);
    let mut vis = 0usize;
    for (i, ch) in line.chars().enumerate() {
        if i >= char_col {
            break;
        }
        if ch == '\t' {
            vis += tab - (vis % tab);
        } else if !ch.is_ascii() {
            vis += 2;
        } else {
            vis += 1;
        }
    }
    vis
}

/// Inverse of `char_col_to_visual_col`: maps a visual cell column to nearest char column.
pub fn visual_col_to_char_col(line: &str, target_vis: f32, tab_size: usize) -> usize {
    if target_vis <= 0.0 {
        return 0;
    }
    let tab = tab_size.max(1);
    let mut vis = 0usize;
    for (i, ch) in line.chars().enumerate() {
        let w = if ch == '\t' {
            tab - (vis % tab)
        } else if !ch.is_ascii() {
            2
        } else {
            1
        };
        let mid = vis as f32 + (w as f32) * 0.5;
        if target_vis < mid {
            return i;
        }
        vis += w;
    }
    line.chars().count()
}
