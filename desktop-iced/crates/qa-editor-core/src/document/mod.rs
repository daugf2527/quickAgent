//! Unified stateful VS Code-grade document model (`CodeDocument`):
//! combines `TextBuffer`, `MultiSelection`, `EditHistory`, `FoldMap`, `IndentSpec`, and editing commands.

mod cursor;
mod lines;

use crate::buffer::{LineEnding, TextBuffer};
use crate::fold::FoldMap;
use crate::history::{EditHistory, EditKind, TextDelta, Transaction};
use crate::search::{SearchMatch, SearchQuery, find_matches};
use crate::selection::{MultiSelection, Pos, Selection, move_word_left, move_word_right};
use crate::syntax_helpers::{
    IndentSpec, OutlineSymbol, auto_pair_close, collect_word_completions, detect_indentation,
    extract_outline, find_matching_bracket, is_closing_pair_char,
};
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct CodeDocument {
    pub path: String,
    buffer: TextBuffer,
    selections: MultiSelection,
    history: EditHistory,
    folds: FoldMap,
    indent: IndentSpec,
    saved_version: u64,
    pub scroll_x: f32,
    pub scroll_y: f32,
    cached_max_cols: usize,
    cached_max_cols_ver: u64,
}

impl Default for CodeDocument {
    fn default() -> Self {
        Self::new(String::new(), "")
    }
}

impl CodeDocument {
    pub fn new(path: impl Into<String>, text: &str) -> Self {
        let path = path.into();
        let buffer = TextBuffer::from_text(text);
        let indent = detect_indentation(&buffer, &path);
        let saved_version = buffer.version();
        let mut folds = FoldMap::new();
        folds.sync_with_buffer(&buffer, indent.size);
        let max_cols = buffer.max_display_columns(indent.size);
        Self {
            path,
            buffer,
            selections: MultiSelection::default(),
            history: EditHistory::new(),
            folds,
            indent,
            saved_version,
            scroll_x: 0.0,
            scroll_y: 0.0,
            cached_max_cols: max_cols,
            cached_max_cols_ver: saved_version,
        }
    }

    /// Reload clean buffer from disk while preserving cursor position and scroll offset.
    pub fn reload_text(&mut self, text: &str, preserve_cursor: bool) {
        let prev_sels = self.selections.clone();
        let prev_scroll = (self.scroll_x, self.scroll_y);
        self.buffer = TextBuffer::from_text(text);
        self.indent = detect_indentation(&self.buffer, &self.path);
        self.saved_version = self.buffer.version();
        self.history.clear();
        self.folds.sync_with_buffer(&self.buffer, self.indent.size);
        if preserve_cursor {
            self.selections = prev_sels;
            self.selections.clamp(&self.buffer);
            self.scroll_x = prev_scroll.0;
            self.scroll_y = prev_scroll.1;
        } else {
            self.selections = MultiSelection::default();
            self.scroll_x = 0.0;
            self.scroll_y = 0.0;
        }
    }

    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    pub fn selections(&self) -> &MultiSelection {
        &self.selections
    }

    pub fn folds(&self) -> &FoldMap {
        &self.folds
    }

    pub fn folds_mut(&mut self) -> &mut FoldMap {
        &mut self.folds
    }

    pub fn indent(&self) -> IndentSpec {
        self.indent
    }

    pub fn set_indent(&mut self, spec: IndentSpec) {
        self.indent = spec;
        self.cached_max_cols_ver = u64::MAX;
    }

    pub fn line_ending(&self) -> LineEnding {
        self.buffer.line_ending()
    }

    pub fn set_line_ending(&mut self, eol: LineEnding) {
        self.buffer.set_line_ending(eol);
    }

    pub fn version(&self) -> u64 {
        self.buffer.version()
    }

    pub fn is_dirty(&self) -> bool {
        self.buffer.version() != self.saved_version
    }

    pub fn mark_saved(&mut self) {
        self.saved_version = self.buffer.version();
    }

    pub fn text(&self) -> String {
        self.buffer.text_lf()
    }

    pub fn text_with_eol(&self) -> String {
        self.buffer.text_with_eol()
    }

    pub fn line_count(&self) -> usize {
        self.buffer.line_count()
    }

    pub fn visual_line_count(&self) -> usize {
        self.folds.visual_line_count(self.buffer.line_count())
    }

    pub fn line(&self, idx: usize) -> Option<&str> {
        self.buffer.line(idx)
    }

    pub fn cursor_pos(&self) -> Pos {
        self.selections.primary().head
    }

    pub fn max_display_columns(&mut self) -> usize {
        if self.cached_max_cols_ver != self.buffer.version() {
            self.cached_max_cols = self.buffer.max_display_columns(self.indent.size);
            self.cached_max_cols_ver = self.buffer.version();
        }
        self.cached_max_cols
    }

    pub fn primary_selection_text(&self) -> Option<String> {
        let sel = self.selections.primary();
        if sel.is_empty() {
            None
        } else {
            Some(self.buffer.slice(sel.start(), sel.end()))
        }
    }

    pub fn all_selections_text(&self) -> Option<String> {
        if !self.selections.any_non_empty() {
            return None;
        }
        let parts: Vec<String> = self
            .selections
            .all()
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| self.buffer.slice(s.start(), s.end()))
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\n"))
        }
    }

    pub fn matching_brackets(&self) -> Option<(Pos, Pos)> {
        find_matching_bracket(&self.buffer, self.cursor_pos())
    }

    pub fn outline(&self) -> Vec<OutlineSymbol> {
        extract_outline(&self.buffer, &self.path)
    }

    pub fn word_completions(&self, max_items: usize) -> Vec<String> {
        let pos = self.cursor_pos();
        let line = self.buffer.line(pos.line).unwrap_or("");
        let chars: Vec<char> = line.chars().take(pos.col).collect();
        let mut start = chars.len();
        while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
            start -= 1;
        }
        let prefix: String = chars[start..].iter().collect();
        collect_word_completions(&self.buffer, &prefix, max_items)
    }

    // ---------------------------------------------------------------------
    // Transactional Multi-Cursor Editing Engine
    // ---------------------------------------------------------------------

    /// Core edit executor: applies `(start, end, replacement, new_anchor_offset, new_head_offset)`
    /// in reverse document order so multi-cursor offsets never collide, records an incremental undo tx.
    fn apply_batch_edits(
        &mut self,
        specs: Vec<(Pos, Pos, String)>,
        kind: EditKind,
        allow_coalesce: bool,
        cursor_mode: BatchCursorMode,
    ) {
        if specs.is_empty() {
            return;
        }
        let before_selections = self.selections.clone();
        let before_scroll_y = self.scroll_y;

        // Sort ascending by `(start, end)`.
        let mut sorted = specs;
        sorted.sort_by_key(|(s, e, _)| (*s, *e));

        let mut final_ranges: Vec<(Pos, Pos)> = Vec::with_capacity(sorted.len());

        // Apply in forward order while shifting subsequent coordinates cleanly!
        // Applying forward keeps Transaction deltas naturally ordered for redo/undo.
        let mut deltas: Vec<TextDelta> = Vec::with_capacity(sorted.len());
        let mut line_shift: isize = 0;
        let mut last_orig_end_line: Option<usize> = None;
        let mut same_line_col_shift: isize = 0;

        for (orig_start, orig_end, replacement) in sorted {
            let start = shift_pos(orig_start, line_shift, last_orig_end_line, same_line_col_shift);
            let end = shift_pos(orig_end, line_shift, last_orig_end_line, same_line_col_shift);
            let (old_text, new_end) = self.buffer.replace_range(start, end, &replacement);

            let old_line_span = (end.line as isize) - (start.line as isize);
            let new_line_span = (new_end.line as isize) - (start.line as isize);
            line_shift += new_line_span - old_line_span;

            if last_orig_end_line == Some(orig_end.line) && orig_start.line == orig_end.line {
                same_line_col_shift += (new_end.col as isize) - (end.col as isize);
            } else {
                same_line_col_shift = (new_end.col as isize) - (orig_end.col as isize);
            }
            last_orig_end_line = Some(orig_end.line);

            deltas.push(TextDelta {
                start,
                old_end: end,
                new_end,
                old_text,
                new_text: replacement,
            });
            final_ranges.push((start, new_end));
        }

        let primary_idx = before_selections.primary_index();
        let next_sels: Vec<Selection> = match cursor_mode {
            BatchCursorMode::EndOfInsert => final_ranges
                .iter()
                .map(|&(_, end)| Selection::caret(end))
                .collect(),
            BatchCursorMode::BeforeClosingPair => final_ranges
                .iter()
                .map(|&(_, end)| Selection::caret(self.buffer.prev_pos(end)))
                .collect(),
            BatchCursorMode::KeepSurroundedInner => final_ranges
                .iter()
                .map(|&(start, end)| {
                    Selection::range(self.buffer.next_pos(start), self.buffer.prev_pos(end))
                })
                .collect(),
            BatchCursorMode::Custom(custom) => custom,
        };

        self.selections = MultiSelection::from_vec(next_sels, primary_idx);
        self.selections.clamp(&self.buffer);
        self.folds.sync_with_buffer(&self.buffer, self.indent.size);
        self.reveal_primary_cursor_fold();

        let tx = Transaction {
            deltas,
            before_selections,
            after_selections: self.selections.clone(),
            before_scroll_y,
            after_scroll_y: self.scroll_y,
            timestamp_ms: now_millis(),
            kind,
        };
        self.history.push(tx, allow_coalesce);
    }

    /// Insert text at all cursors, with VS Code auto-pairing, overtype closing bracket,
    /// and surround-selection behavior for single-char bracket/quote input.
    pub fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let chars: Vec<char> = text.chars().collect();
        if chars.len() == 1 {
            let ch = chars[0];
            // 1) Surround selection when typing an opening bracket/quote with active selection(s)
            if let Some(close) = auto_pair_close(ch)
                && self.selections.any_non_empty()
            {
                let specs: Vec<(Pos, Pos, String)> = self
                    .selections
                    .all()
                    .iter()
                    .map(|s| {
                        let inner = self.buffer.slice(s.start(), s.end());
                        (s.start(), s.end(), format!("{ch}{inner}{close}"))
                    })
                    .collect();
                self.apply_batch_edits(
                    specs,
                    EditKind::Composite,
                    false,
                    BatchCursorMode::KeepSurroundedInner,
                );
                return;
            }
            // 2) Overtype closing bracket/quote if all carets are right before that same closing char
            if is_closing_pair_char(ch)
                && !self.selections.any_non_empty()
                && self
                    .selections
                    .all()
                    .iter()
                    .all(|s| self.buffer.char_at(s.head) == Some(ch))
            {
                self.move_horizontal(1, false, false);
                return;
            }
            // 3) Auto-pair opening bracket/quote when next char is whitespace or delimiter
            if let Some(close) = auto_pair_close(ch)
                && !self.selections.any_non_empty()
                && self.selections.all().iter().all(|s| {
                    let prev_ok = ch != '\''
                        || s.head.col == 0
                        || self
                            .buffer
                            .char_at(Pos::new(s.head.line, s.head.col - 1))
                            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
                    let next_ok = self.buffer.char_at(s.head).is_none_or(|c| {
                        c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';' | ':')
                    });
                    prev_ok && next_ok
                })
            {
                let pair = format!("{ch}{close}");
                let specs: Vec<(Pos, Pos, String)> = self
                    .selections
                    .all()
                    .iter()
                    .map(|s| (s.start(), s.end(), pair.clone()))
                    .collect();
                self.apply_batch_edits(
                    specs,
                    EditKind::Composite,
                    false,
                    BatchCursorMode::BeforeClosingPair,
                );
                return;
            }
        }

        let allow_coalesce = chars.len() == 1 && chars[0] != '\n';
        let specs: Vec<(Pos, Pos, String)> = self
            .selections
            .all()
            .iter()
            .map(|s| (s.start(), s.end(), text.to_owned()))
            .collect();
        self.apply_batch_edits(
            specs,
            if allow_coalesce {
                EditKind::InsertChar
            } else {
                EditKind::Composite
            },
            allow_coalesce,
            BatchCursorMode::EndOfInsert,
        );
    }

    /// VS Code smart paste: if clipboard line count equals cursor count (multi-cursor),
    /// distributes one line per cursor!
    pub fn paste_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let normalized = text.replace("\r\n", "\n");
        let lines: Vec<&str> = normalized.split('\n').collect();
        let cursor_count = self.selections.len();
        let specs: Vec<(Pos, Pos, String)> = if cursor_count > 1 && lines.len() == cursor_count {
            self.selections
                .all()
                .iter()
                .zip(lines.iter())
                .map(|(s, &line)| (s.start(), s.end(), line.to_owned()))
                .collect()
        } else {
            self.selections
                .all()
                .iter()
                .map(|s| (s.start(), s.end(), normalized.clone()))
                .collect()
        };
        self.apply_batch_edits(
            specs,
            EditKind::Composite,
            false,
            BatchCursorMode::EndOfInsert,
        );
    }

    /// VS Code smart copy: returns selected text, or full line (with trailing `\n`) when no selection.
    pub fn copy_text(&self) -> String {
        if let Some(sel) = self.all_selections_text() {
            return sel;
        }
        let mut lines = BTreeSet::new();
        for s in self.selections.all() {
            lines.insert(s.head.line);
        }
        let mut out = String::new();
        for l in lines {
            if let Some(text) = self.buffer.line(l) {
                out.push_str(text);
                out.push('\n');
            }
        }
        out
    }

    /// VS Code smart cut: cuts selections, or cuts full line(s) when no selection.
    pub fn cut_text(&mut self) -> String {
        let copied = self.copy_text();
        if self.selections.any_non_empty() {
            let specs: Vec<(Pos, Pos, String)> = self
                .selections
                .all()
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| (s.start(), s.end(), String::new()))
                .collect();
            self.apply_batch_edits(specs, EditKind::Composite, false, BatchCursorMode::EndOfInsert);
        } else {
            self.delete_lines();
        }
        copied
    }

    /// Backspace across all cursors (with empty-pair deletion `(|)` -> ``).
    pub fn backspace(&mut self, word: bool) {
        let mut specs = Vec::new();
        for sel in self.selections.all() {
            if !sel.is_empty() {
                specs.push((sel.start(), sel.end(), String::new()));
            } else if sel.head != Pos::ZERO {
                let prev = if word {
                    move_word_left(&self.buffer, sel.head)
                } else {
                    self.buffer.prev_pos(sel.head)
                };
                // Empty pair deletion: `(|)` -> delete both `(` and `)`.
                let end = if !word
                    && let Some(prev_ch) = self.buffer.char_at(prev)
                    && let Some(close) = auto_pair_close(prev_ch)
                    && self.buffer.char_at(sel.head) == Some(close)
                {
                    self.buffer.next_pos(sel.head)
                } else {
                    sel.head
                };
                specs.push((prev, end, String::new()));
            }
        }
        let can_coalesce = !word && !self.selections.any_non_empty() && specs.len() == 1;
        self.apply_batch_edits(
            specs,
            if can_coalesce {
                EditKind::DeleteBack
            } else {
                EditKind::Composite
            },
            can_coalesce,
            BatchCursorMode::EndOfInsert,
        );
    }

    pub fn delete_forward(&mut self, word: bool) {
        let end_doc = self.buffer.end_pos();
        let mut specs = Vec::new();
        for sel in self.selections.all() {
            if !sel.is_empty() {
                specs.push((sel.start(), sel.end(), String::new()));
            } else if sel.head < end_doc {
                let next = if word {
                    move_word_right(&self.buffer, sel.head)
                } else {
                    self.buffer.next_pos(sel.head)
                };
                specs.push((sel.head, next, String::new()));
            }
        }
        self.apply_batch_edits(
            specs,
            EditKind::DeleteForward,
            false,
            BatchCursorMode::EndOfInsert,
        );
    }

    /// Smart Enter: preserves indentation, increases indent after `{`/`[`/`(`/`:`,
    /// and expands `{|}` into 3 indented lines with cursor in the middle.
    pub fn insert_newline(&mut self) {
        let unit = self.indent.unit();
        let mut specs = Vec::new();
        let mut split_pair = false;

        for sel in self.selections.all() {
            let start = sel.start();
            let line = self.buffer.line(start.line).unwrap_or("");
            let base_indent: String = line
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let before_cursor: String = line.chars().take(start.col).collect();
            let trimmed_before = before_cursor.trim_end();
            let prev_sig = trimmed_before.chars().last();
            let next_sig = self
                .buffer
                .line(sel.end().line)
                .and_then(|l| l.chars().nth(sel.end().col));

            let opens_block = matches!(prev_sig, Some('{' | '[' | '(' | ':'));
            let closes_immediately = matches!(
                (prev_sig, next_sig),
                (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')'))
            );

            if closes_immediately {
                split_pair = true;
                let text = format!("\n{base_indent}{unit}\n{base_indent}");
                specs.push((sel.start(), sel.end(), text));
            } else if opens_block {
                let text = format!("\n{base_indent}{unit}");
                specs.push((sel.start(), sel.end(), text));
            } else {
                let text = format!("\n{base_indent}");
                specs.push((sel.start(), sel.end(), text));
            }
        }

        if split_pair && specs.len() == 1 {
            let (s, e, rep) = specs.remove(0);
            let inner_indent_len = rep
                .split('\n')
                .nth(1)
                .map(|l| l.chars().count())
                .unwrap_or(0);
            let custom = vec![Selection::caret(Pos::new(s.line + 1, inner_indent_len))];
            self.apply_batch_edits(
                vec![(s, e, rep)],
                EditKind::Composite,
                false,
                BatchCursorMode::Custom(custom),
            );
        } else {
            self.apply_batch_edits(specs, EditKind::Composite, false, BatchCursorMode::EndOfInsert);
        }
    }

    // ---------------------------------------------------------------------
    // Undo / Redo (preserves multi-cursor & scroll)
    // ---------------------------------------------------------------------

    pub fn undo(&mut self) -> bool {
        if let Some((sels, scroll_y)) = self.history.undo(&mut self.buffer) {
            self.selections = sels;
            self.selections.clamp(&self.buffer);
            self.scroll_y = scroll_y;
            self.folds.sync_with_buffer(&self.buffer, self.indent.size);
            self.reveal_primary_cursor_fold();
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some((sels, scroll_y)) = self.history.redo(&mut self.buffer) {
            self.selections = sels;
            self.selections.clamp(&self.buffer);
            self.scroll_y = scroll_y;
            self.folds.sync_with_buffer(&self.buffer, self.indent.size);
            self.reveal_primary_cursor_fold();
            true
        } else {
            false
        }
    }

    // ---------------------------------------------------------------------
    // Folding
    // ---------------------------------------------------------------------

    pub fn toggle_fold(&mut self, doc_line: usize) -> bool {
        self.folds.toggle(doc_line, self.buffer.line_count())
    }

    pub fn fold_at_cursor(&mut self) -> bool {
        let line = self.cursor_pos().line;
        if let Some(folded_header) = self.folds.fold_enclosing(line, self.buffer.line_count()) {
            let col = self.buffer.line_char_len(folded_header);
            self.selections
                .set_single(Selection::caret(Pos::new(folded_header, col)));
            true
        } else {
            false
        }
    }

    pub fn unfold_at_cursor(&mut self) -> bool {
        self.folds
            .unfold_at(self.cursor_pos().line, self.buffer.line_count())
    }

    pub fn fold_all(&mut self) {
        self.folds.fold_all(self.buffer.line_count());
    }

    pub fn unfold_all(&mut self) {
        self.folds.unfold_all(self.buffer.line_count());
    }

    // ---------------------------------------------------------------------
    // Search & Replace + LSP Text Edits
    // ---------------------------------------------------------------------

    pub fn find_all(&self, query: &SearchQuery) -> Result<Vec<SearchMatch>, String> {
        find_matches(&self.buffer, query)
    }

    pub fn replace_match(&mut self, m: SearchMatch, replacement: &str) {
        self.folds.reveal_line(m.line, self.buffer.line_count());
        self.apply_batch_edits(
            vec![(m.start_pos(), m.end_pos(), replacement.to_owned())],
            EditKind::Composite,
            false,
            BatchCursorMode::EndOfInsert,
        );
    }

    pub fn replace_all(&mut self, query: &SearchQuery, replacement: &str) -> Result<usize, String> {
        let matches = find_matches(&self.buffer, query)?;
        let count = matches.len();
        if count == 0 {
            return Ok(0);
        }
        let specs: Vec<(Pos, Pos, String)> = matches
            .into_iter()
            .map(|m| (m.start_pos(), m.end_pos(), replacement.to_owned()))
            .collect();
        self.apply_batch_edits(specs, EditKind::Composite, false, BatchCursorMode::EndOfInsert);
        Ok(count)
    }

    /// Replace full text as a single undoable transaction (e.g., LSP formatting).
    pub fn apply_formatted_text(&mut self, formatted: &str) -> bool {
        if formatted == self.buffer.text_lf() {
            return false;
        }
        let cur = self.cursor_pos();
        let end = self.buffer.end_pos();
        let custom = vec![Selection::caret(cur)];
        self.apply_batch_edits(
            vec![(Pos::ZERO, end, formatted.to_owned())],
            EditKind::Composite,
            false,
            BatchCursorMode::Custom(custom),
        );
        true
    }

    /// Replace trailing identifier prefix at primary cursor with an LSP/word completion.
    pub fn apply_completion(&mut self, insert_text: &str) {
        let pos = self.cursor_pos();
        let line = self.buffer.line(pos.line).unwrap_or("");
        let chars: Vec<char> = line.chars().take(pos.col).collect();
        let mut prefix_len = 0usize;
        for &c in chars.iter().rev() {
            if c.is_alphanumeric() || c == '_' {
                prefix_len += 1;
            } else {
                break;
            }
        }
        let start = Pos::new(pos.line, pos.col.saturating_sub(prefix_len));
        self.apply_batch_edits(
            vec![(start, pos, insert_text.to_owned())],
            EditKind::Composite,
            false,
            BatchCursorMode::EndOfInsert,
        );
    }

    // ---------------------------------------------------------------------
    // Internal helpers
    // ---------------------------------------------------------------------

    fn reveal_primary_cursor_fold(&mut self) {
        let line = self.cursor_pos().line;
        self.folds.reveal_line(line, self.buffer.line_count());
    }

    fn selected_line_set(&self) -> Vec<usize> {
        let mut set = BTreeSet::new();
        for sel in self.selections.all() {
            let s = sel.start();
            let e = sel.end();
            let end_line = if e.line > s.line && e.col == 0 {
                e.line - 1
            } else {
                e.line
            };
            for l in s.line..=end_line {
                set.insert(l);
            }
        }
        set.into_iter().collect()
    }

    fn shift_selections_by_line_deltas(&self, shifts: &[(usize, isize)]) -> Vec<Selection> {
        let delta_for = |line: usize| -> isize {
            shifts
                .iter()
                .find(|&&(l, _)| l == line)
                .map(|&(_, d)| d)
                .unwrap_or(0)
        };
        self.selections
            .all()
            .iter()
            .map(|s| {
                let a_col = (s.anchor.col as isize + delta_for(s.anchor.line)).max(0) as usize;
                let h_col = (s.head.col as isize + delta_for(s.head.line)).max(0) as usize;
                Selection::range(Pos::new(s.anchor.line, a_col), Pos::new(s.head.line, h_col))
            })
            .collect()
    }
}

enum BatchCursorMode {
    EndOfInsert,
    BeforeClosingPair,
    KeepSurroundedInner,
    Custom(Vec<Selection>),
}

fn shift_pos(
    pos: Pos,
    line_shift: isize,
    last_orig_end_line: Option<usize>,
    same_line_col_shift: isize,
) -> Pos {
    let line = (pos.line as isize + line_shift).max(0) as usize;
    let col = if last_orig_end_line == Some(pos.line) {
        (pos.col as isize + same_line_col_shift).max(0) as usize
    } else {
        pos.col
    };
    Pos::new(line, col)
}
