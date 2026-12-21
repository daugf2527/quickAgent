//! Multi-cursor positions, selections, sorting/merging, and VS Code word boundaries.

use crate::buffer::TextBuffer;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub const ZERO: Self = Self { line: 0, col: 0 };

    pub const fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
    pub preferred_col: Option<usize>,
}

impl Selection {
    pub const fn caret(pos: Pos) -> Self {
        Self {
            anchor: pos,
            head: pos,
            preferred_col: None,
        }
    }

    pub const fn range(anchor: Pos, head: Pos) -> Self {
        Self {
            anchor,
            head,
            preferred_col: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn start(&self) -> Pos {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> Pos {
        self.anchor.max(self.head)
    }

    pub fn with_preferred_col(mut self, col: Option<usize>) -> Self {
        self.preferred_col = col;
        self
    }

    pub fn clamp(&self, buf: &TextBuffer) -> Self {
        Self {
            anchor: buf.clamp_pos(self.anchor),
            head: buf.clamp_pos(self.head),
            preferred_col: self.preferred_col,
        }
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        let (a_s, a_e) = (self.start(), self.end());
        let (b_s, b_e) = (other.start(), other.end());
        if a_s == a_e && b_s == b_e {
            return a_s == b_s;
        }
        if a_s == a_e {
            return b_s <= a_s && a_s <= b_e;
        }
        if b_s == b_e {
            return a_s <= b_s && b_s <= a_e;
        }
        a_s < b_e && b_s < a_e
    }

    pub fn merge(&self, other: &Self) -> Self {
        let start = self.start().min(other.start());
        let end = self.end().max(other.end());
        if self.head >= self.anchor {
            Self::range(start, end)
        } else {
            Self::range(end, start)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiSelection {
    items: Vec<Selection>,
    primary: usize,
}

impl Default for MultiSelection {
    fn default() -> Self {
        Self::single(Selection::caret(Pos::ZERO))
    }
}

impl MultiSelection {
    pub fn single(sel: Selection) -> Self {
        Self {
            items: vec![sel],
            primary: 0,
        }
    }

    pub fn from_vec(items: Vec<Selection>, primary: usize) -> Self {
        if items.is_empty() {
            return Self::default();
        }
        let mut ms = Self {
            primary: primary.min(items.len() - 1),
            items,
        };
        ms.normalize();
        ms
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn is_multi(&self) -> bool {
        self.items.len() > 1
    }

    pub fn all(&self) -> &[Selection] {
        &self.items
    }

    pub fn all_mut(&mut self) -> &mut [Selection] {
        &mut self.items
    }

    pub fn primary_index(&self) -> usize {
        self.primary.min(self.items.len().saturating_sub(1))
    }

    pub fn primary(&self) -> Selection {
        self.items
            .get(self.primary_index())
            .copied()
            .unwrap_or_else(|| Selection::caret(Pos::ZERO))
    }

    pub fn primary_mut(&mut self) -> &mut Selection {
        let idx = self.primary_index();
        &mut self.items[idx]
    }

    pub fn set_single(&mut self, sel: Selection) {
        self.items.clear();
        self.items.push(sel);
        self.primary = 0;
    }

    pub fn add(&mut self, sel: Selection) {
        self.items.push(sel);
        self.primary = self.items.len() - 1;
        self.normalize();
    }

    /// Toggle a caret at `pos`: if an existing caret is already there (and >1 cursors), remove it;
    /// otherwise add it as the new primary cursor (VS Code `Alt+Click`).
    pub fn toggle_caret(&mut self, pos: Pos) {
        if self.items.len() > 1
            && let Some(idx) = self
                .items
                .iter()
                .position(|s| s.is_empty() && s.head == pos)
        {
            self.items.remove(idx);
            if self.primary >= self.items.len() {
                self.primary = self.items.len() - 1;
            }
            return;
        }
        self.add(Selection::caret(pos));
    }

    pub fn collapse_to_primary(&mut self) {
        let p = self.primary();
        self.set_single(Selection::caret(p.head));
    }

    pub fn clamp(&mut self, buf: &TextBuffer) {
        for s in &mut self.items {
            *s = s.clamp(buf);
        }
        self.normalize();
    }

    /// Sorts all selections in ascending document order and merges overlapping ranges,
    /// preserving which selection is the primary cursor.
    pub fn normalize(&mut self) {
        if self.items.is_empty() {
            self.items.push(Selection::caret(Pos::ZERO));
            self.primary = 0;
            return;
        }
        let primary_idx = self.primary_index();
        let mut tagged: Vec<(Selection, bool)> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, &s)| (s, i == primary_idx))
            .collect();
        tagged.sort_by_key(|(s, _)| (s.start(), s.end()));

        let mut merged: Vec<(Selection, bool)> = Vec::with_capacity(tagged.len());
        for (sel, is_prim) in tagged {
            if let Some((last, last_prim)) = merged.last_mut()
                && last.overlaps(&sel)
            {
                *last = last.merge(&sel);
                *last_prim = *last_prim || is_prim;
            } else {
                merged.push((sel, is_prim));
            }
        }
        self.primary = merged.iter().position(|(_, p)| *p).unwrap_or(0);
        self.items = merged.into_iter().map(|(s, _)| s).collect();
    }

    pub fn any_non_empty(&self) -> bool {
        self.items.iter().any(|s| !s.is_empty())
    }

    pub fn total_selected_chars(&self, buf: &TextBuffer) -> usize {
        self.items
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| buf.slice(s.start(), s.end()).chars().count())
            .sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharClass {
    Whitespace,
    Word,
    Punctuation,
}

pub fn classify_char(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Whitespace
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punctuation
    }
}

/// Returns `(start_col, end_col)` of the word/token at `pos` (for double-click & `Ctrl+D`).
pub fn word_bounds_at(line: &str, col: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut idx = col.min(chars.len().saturating_sub(1));
    if col == chars.len() && col > 0 {
        idx = col - 1;
    } else if classify_char(chars[idx]) != CharClass::Word
        && idx > 0
        && classify_char(chars[idx - 1]) == CharClass::Word
    {
        idx -= 1;
    }
    let cls = classify_char(chars[idx]);
    let mut start = idx;
    while start > 0 && classify_char(chars[start - 1]) == cls {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && classify_char(chars[end]) == cls {
        end += 1;
    }
    Some((start, end))
}

pub fn move_word_left(buf: &TextBuffer, pos: Pos) -> Pos {
    let p = buf.clamp_pos(pos);
    if p.col == 0 {
        return if p.line > 0 {
            Pos::new(p.line - 1, buf.line_char_len(p.line - 1))
        } else {
            Pos::ZERO
        };
    }
    let chars: Vec<char> = buf.line(p.line).unwrap_or("").chars().collect();
    let mut i = p.col.min(chars.len());
    while i > 0 && classify_char(chars[i - 1]) == CharClass::Whitespace {
        i -= 1;
    }
    if i == 0 {
        return Pos::new(p.line, 0);
    }
    let cls = classify_char(chars[i - 1]);
    while i > 0 && classify_char(chars[i - 1]) == cls {
        i -= 1;
    }
    Pos::new(p.line, i)
}

pub fn move_word_right(buf: &TextBuffer, pos: Pos) -> Pos {
    let p = buf.clamp_pos(pos);
    let chars: Vec<char> = buf.line(p.line).unwrap_or("").chars().collect();
    if p.col >= chars.len() {
        return if p.line + 1 < buf.line_count() {
            Pos::new(p.line + 1, 0)
        } else {
            p
        };
    }
    let mut i = p.col;
    let cls = classify_char(chars[i]);
    if cls == CharClass::Whitespace {
        while i < chars.len() && classify_char(chars[i]) == CharClass::Whitespace {
            i += 1;
        }
    } else {
        while i < chars.len() && classify_char(chars[i]) == cls {
            i += 1;
        }
        while i < chars.len() && classify_char(chars[i]) == CharClass::Whitespace {
            i += 1;
        }
    }
    Pos::new(p.line, i)
}
