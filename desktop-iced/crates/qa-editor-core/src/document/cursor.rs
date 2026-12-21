//! Cursor navigation, selection expansion, and multi-cursor commands for `CodeDocument`.

use super::CodeDocument;
use crate::buffer::{char_col_to_visual_col, visual_col_to_char_col};
use crate::search::{SearchMatch, SearchQuery, find_matches};
use crate::selection::{
    MultiSelection, Pos, Selection, move_word_left, move_word_right, word_bounds_at,
};
use std::collections::BTreeSet;

impl CodeDocument {
    // ---------------------------------------------------------------------
    // Cursor & Multi-Cursor Navigation
    // ---------------------------------------------------------------------

    pub fn set_cursor(&mut self, pos: Pos) {
        let clamped = self.buffer.clamp_pos(pos);
        self.folds.reveal_line(clamped.line, self.buffer.line_count());
        self.selections.set_single(Selection::caret(clamped));
    }

    pub fn set_selection(&mut self, anchor: Pos, head: Pos) {
        let a = self.buffer.clamp_pos(anchor);
        let h = self.buffer.clamp_pos(head);
        self.folds.reveal_line(h.line, self.buffer.line_count());
        self.selections.set_single(Selection::range(a, h));
    }

    pub fn extend_primary_to(&mut self, head: Pos) {
        let h = self.buffer.clamp_pos(head);
        self.folds.reveal_line(h.line, self.buffer.line_count());
        self.selections.primary_mut().head = h;
        self.selections.primary_mut().preferred_col = None;
        self.selections.normalize();
    }

    pub fn select_all(&mut self) {
        let end = self.buffer.end_pos();
        self.selections.set_single(Selection::range(Pos::ZERO, end));
    }

    pub fn select_word_at(&mut self, pos: Pos) {
        let p = self.buffer.clamp_pos(pos);
        if let Some(line) = self.buffer.line(p.line)
            && let Some((s, e)) = word_bounds_at(line, p.col)
        {
            self.selections
                .set_single(Selection::range(Pos::new(p.line, s), Pos::new(p.line, e)));
        } else {
            self.set_cursor(p);
        }
    }

    pub fn select_line(&mut self, line: usize) {
        let line = line.min(self.buffer.line_count().saturating_sub(1));
        let start = Pos::new(line, 0);
        let end = if line + 1 < self.buffer.line_count() {
            Pos::new(line + 1, 0)
        } else {
            Pos::new(line, self.buffer.line_char_len(line))
        };
        self.selections.set_single(Selection::range(start, end));
    }

    pub fn toggle_cursor_at(&mut self, pos: Pos) {
        let p = self.buffer.clamp_pos(pos);
        self.folds.reveal_line(p.line, self.buffer.line_count());
        self.selections.toggle_caret(p);
    }

    pub fn collapse_to_primary_cursor(&mut self) -> bool {
        if self.selections.is_multi() || self.selections.any_non_empty() {
            self.selections.collapse_to_primary();
            true
        } else {
            false
        }
    }

    /// VS Code `Ctrl+Alt+Up` / `Ctrl+Alt+Down`: add a cursor on the adjacent visual line.
    pub fn add_cursor_vertical(&mut self, delta: i32) {
        let total = self.buffer.line_count();
        let tab_size = self.indent.size;
        let current = self.selections.all().to_vec();
        let anchor_sel = if delta < 0 {
            current.first().copied()
        } else {
            current.last().copied()
        };
        let Some(sel) = anchor_sel else {
            return;
        };
        let cur_vis = self.folds.doc_to_visual(sel.head.line);
        let max_vis = self.folds.visual_line_count(total).saturating_sub(1);
        let next_vis = if delta < 0 {
            if cur_vis == 0 {
                return;
            }
            cur_vis - 1
        } else {
            if cur_vis >= max_vis {
                return;
            }
            cur_vis + 1
        };
        let target_line = self.folds.visual_to_doc(next_vis, total);
        let pref = sel.preferred_col.unwrap_or_else(|| {
            let line_str = self.buffer.line(sel.head.line).unwrap_or("");
            char_col_to_visual_col(line_str, sel.head.col, tab_size)
        });
        let target_str = self.buffer.line(target_line).unwrap_or("");
        let target_col = visual_col_to_char_col(target_str, pref as f32, tab_size);
        self.selections.add(
            Selection::caret(Pos::new(target_line, target_col)).with_preferred_col(Some(pref)),
        );
    }

    /// VS Code `Shift+Alt+I`: place a cursor at the end of every line spanned by current selections.
    pub fn add_cursors_to_line_ends(&mut self) {
        let mut lines = BTreeSet::new();
        for sel in self.selections.all() {
            let s = sel.start();
            let e = sel.end();
            let end_line = if e.line > s.line && e.col == 0 {
                e.line - 1
            } else {
                e.line
            };
            for l in s.line..=end_line {
                lines.insert(l);
            }
        }
        let items: Vec<Selection> = lines
            .into_iter()
            .map(|l| Selection::caret(Pos::new(l, self.buffer.line_char_len(l))))
            .collect();
        if !items.is_empty() {
            let last = items.len() - 1;
            self.selections = MultiSelection::from_vec(items, last);
        }
    }

    /// VS Code `Ctrl+D`: if primary selection is empty, select the word at cursor;
    /// otherwise find and add the next matching occurrence (wrapping around document).
    pub fn select_next_occurrence(&mut self) -> bool {
        let primary = self.selections.primary();
        if primary.is_empty() {
            let line = self.buffer.line(primary.head.line).unwrap_or("");
            if let Some((s, e)) = word_bounds_at(line, primary.head.col) {
                let p = self.selections.primary_mut();
                p.anchor = Pos::new(primary.head.line, s);
                p.head = Pos::new(primary.head.line, e);
                self.selections.normalize();
                return true;
            }
            return false;
        }
        let needle = self.buffer.slice(primary.start(), primary.end());
        if needle.is_empty() || needle.contains('\n') {
            return false;
        }
        let query = SearchQuery {
            needle,
            case_sensitive: true,
            whole_word: false,
            use_regex: false,
        };
        let Ok(matches) = find_matches(&self.buffer, &query) else {
            return false;
        };
        if matches.is_empty() {
            return false;
        }

        let last_end = self.selections.primary().end();
        let already_selected = |m: &SearchMatch| {
            self.selections
                .all()
                .iter()
                .any(|s| s.start() == m.start_pos() && s.end() == m.end_pos())
        };

        let next = matches
            .iter()
            .find(|m| m.start_pos() >= last_end && !already_selected(m))
            .or_else(|| matches.iter().find(|m| !already_selected(m)));

        if let Some(m) = next {
            self.folds.reveal_line(m.line, self.buffer.line_count());
            self.selections
                .add(Selection::range(m.start_pos(), m.end_pos()));
            true
        } else {
            false
        }
    }

    /// VS Code `Ctrl+Shift+L`: select all occurrences of current selection (or word under cursor).
    pub fn select_all_occurrences(&mut self) -> usize {
        let primary = self.selections.primary();
        let needle = if primary.is_empty() {
            let line = self.buffer.line(primary.head.line).unwrap_or("");
            let Some((s, e)) = word_bounds_at(line, primary.head.col) else {
                return 0;
            };
            self.buffer
                .slice(Pos::new(primary.head.line, s), Pos::new(primary.head.line, e))
        } else {
            self.buffer.slice(primary.start(), primary.end())
        };
        if needle.is_empty() || needle.contains('\n') {
            return 0;
        }
        let query = SearchQuery {
            needle,
            case_sensitive: true,
            whole_word: false,
            use_regex: false,
        };
        let Ok(matches) = find_matches(&self.buffer, &query) else {
            return 0;
        };
        if matches.is_empty() {
            return 0;
        }
        let mut items = Vec::with_capacity(matches.len());
        let mut prim_idx = 0usize;
        for (i, m) in matches.iter().enumerate() {
            self.folds.reveal_line(m.line, self.buffer.line_count());
            if m.start_pos() == primary.start() {
                prim_idx = i;
            }
            items.push(Selection::range(m.start_pos(), m.end_pos()));
        }
        let count = items.len();
        self.selections = MultiSelection::from_vec(items, prim_idx);
        count
    }

    pub fn move_horizontal(&mut self, dir: i32, word: bool, selecting: bool) {
        let buf = &self.buffer;
        for sel in self.selections.all_mut() {
            if !selecting && !sel.is_empty() && !word {
                let target = if dir < 0 { sel.start() } else { sel.end() };
                *sel = Selection::caret(target);
                continue;
            }
            let next = match (dir < 0, word) {
                (true, false) => buf.prev_pos(sel.head),
                (false, false) => buf.next_pos(sel.head),
                (true, true) => move_word_left(buf, sel.head),
                (false, true) => move_word_right(buf, sel.head),
            };
            sel.head = next;
            sel.preferred_col = None;
            if !selecting {
                sel.anchor = next;
            }
        }
        self.selections.normalize();
        self.reveal_primary_cursor_fold();
    }

    pub fn move_vertical(&mut self, delta_visual_lines: i32, selecting: bool) {
        let total = self.buffer.line_count();
        let max_vis = self.folds.visual_line_count(total).saturating_sub(1);
        let tab_size = self.indent.size;

        for sel in self.selections.all_mut() {
            let cur_vis = self.folds.doc_to_visual(sel.head.line);
            let next_vis = (cur_vis as isize + delta_visual_lines as isize)
                .clamp(0, max_vis as isize) as usize;
            let pref = sel.preferred_col.unwrap_or_else(|| {
                let line_str = self.buffer.line(sel.head.line).unwrap_or("");
                char_col_to_visual_col(line_str, sel.head.col, tab_size)
            });
            let target_line = self.folds.visual_to_doc(next_vis, total);
            let target_str = self.buffer.line(target_line).unwrap_or("");
            let target_col = visual_col_to_char_col(target_str, pref as f32, tab_size);
            let next = Pos::new(target_line, target_col);
            sel.head = next;
            sel.preferred_col = Some(pref);
            if !selecting {
                sel.anchor = next;
            }
        }
        self.selections.normalize();
    }

    /// VS Code smart `Home`: jumps to first non-whitespace column, or column 0 if already there.
    pub fn move_home(&mut self, selecting: bool) {
        for sel in self.selections.all_mut() {
            let line = self.buffer.line(sel.head.line).unwrap_or("");
            let first_non_ws = line
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .count();
            let target_col = if sel.head.col == first_non_ws {
                0
            } else {
                first_non_ws
            };
            let next = Pos::new(sel.head.line, target_col);
            sel.head = next;
            sel.preferred_col = None;
            if !selecting {
                sel.anchor = next;
            }
        }
        self.selections.normalize();
    }

    pub fn move_end(&mut self, selecting: bool) {
        for sel in self.selections.all_mut() {
            let len = self.buffer.line_char_len(sel.head.line);
            let next = Pos::new(sel.head.line, len);
            sel.head = next;
            sel.preferred_col = None;
            if !selecting {
                sel.anchor = next;
            }
        }
        self.selections.normalize();
    }

    pub fn move_doc_boundary(&mut self, to_end: bool, selecting: bool) {
        let target = if to_end {
            self.buffer.end_pos()
        } else {
            Pos::ZERO
        };
        let anchor = if selecting {
            self.selections.primary().anchor
        } else {
            target
        };
        self.selections.set_single(Selection::range(anchor, target));
        self.reveal_primary_cursor_fold();
    }

}
