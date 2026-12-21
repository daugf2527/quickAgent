//! Line-level editing operations for `CodeDocument`: indent/outdent, comments, move/duplicate/delete/insert blank lines.

use super::{BatchCursorMode, CodeDocument};
use crate::history::EditKind;
use crate::selection::{Pos, Selection};
use crate::syntax_helpers::{block_comment_delimiters, line_comment_prefix};

impl CodeDocument {
    /// `Tab` (indent) or `Shift+Tab` (outdent) 鈥?handles single cursor, single-line, and multi-line selections.
    pub fn indent_or_outdent(&mut self, outdent: bool) {
        let unit = self.indent.unit();
        let tab_size = self.indent.size.max(1);
        let multi_line_sel = self
            .selections
            .all()
            .iter()
            .any(|s| !s.is_empty() && (s.start().line != s.end().line || outdent));

        if !outdent && !multi_line_sel && !self.selections.any_non_empty() {
            // Normal Tab at caret: insert indent unit.
            let specs: Vec<(Pos, Pos, String)> = self
                .selections
                .all()
                .iter()
                .map(|s| (s.start(), s.end(), unit.clone()))
                .collect();
            self.apply_batch_edits(specs, EditKind::Composite, false, BatchCursorMode::EndOfInsert);
            return;
        }

        let target_lines = self.selected_line_set();
        let mut specs = Vec::new();
        let mut shifts: Vec<(usize, isize)> = Vec::new();

        for line_idx in target_lines {
            let line = self.buffer.line(line_idx).unwrap_or("");
            if outdent {
                let remove_chars = if line.starts_with('\t') {
                    1
                } else {
                    line.chars()
                        .take(tab_size)
                        .take_while(|&c| c == ' ')
                        .count()
                };
                if remove_chars > 0 {
                    specs.push((
                        Pos::new(line_idx, 0),
                        Pos::new(line_idx, remove_chars),
                        String::new(),
                    ));
                    shifts.push((line_idx, -(remove_chars as isize)));
                }
            } else {
                specs.push((Pos::new(line_idx, 0), Pos::new(line_idx, 0), unit.clone()));
                shifts.push((line_idx, unit.chars().count() as isize));
            }
        }
        if specs.is_empty() {
            return;
        }
        let custom = self.shift_selections_by_line_deltas(&shifts);
        self.apply_batch_edits(specs, EditKind::Composite, false, BatchCursorMode::Custom(custom));
    }

    /// VS Code `Ctrl+/`: toggles line comments across all selected lines (or cursor lines).
    pub fn toggle_line_comment(&mut self) {
        let prefix = line_comment_prefix(&self.path);
        let is_html = prefix == "<!--";
        let target_lines = self.selected_line_set();
        if target_lines.is_empty() {
            return;
        }

        let all_commented = target_lines.iter().all(|&l| {
            let t = self.buffer.line(l).unwrap_or("").trim();
            t.is_empty() || t.starts_with(prefix)
        });

        let mut specs = Vec::new();
        let mut shifts = Vec::new();

        for line_idx in target_lines {
            let line = self.buffer.line(line_idx).unwrap_or("");
            if line.trim().is_empty() {
                continue;
            }
            let indent_chars = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
            let trimmed = line.trim_start();
            if all_commented {
                if is_html {
                    let inner = trimmed
                        .strip_prefix("<!-- ")
                        .or_else(|| trimmed.strip_prefix("<!--"))
                        .unwrap_or(trimmed);
                    let inner = inner
                        .strip_suffix(" -->")
                        .or_else(|| inner.strip_suffix("-->"))
                        .unwrap_or(inner);
                    let indent: String = line.chars().take(indent_chars).collect();
                    let next = format!("{indent}{inner}");
                    let delta = next.chars().count() as isize - line.chars().count() as isize;
                    specs.push((
                        Pos::new(line_idx, 0),
                        Pos::new(line_idx, line.chars().count()),
                        next,
                    ));
                    shifts.push((line_idx, delta));
                } else {
                    let strip_len = if trimmed.starts_with(&format!("{prefix} ")) {
                        prefix.chars().count() + 1
                    } else if trimmed.starts_with(prefix) {
                        prefix.chars().count()
                    } else {
                        0
                    };
                    if strip_len > 0 {
                        specs.push((
                            Pos::new(line_idx, indent_chars),
                            Pos::new(line_idx, indent_chars + strip_len),
                            String::new(),
                        ));
                        shifts.push((line_idx, -(strip_len as isize)));
                    }
                }
            } else if is_html {
                let indent: String = line.chars().take(indent_chars).collect();
                let next = format!("{indent}<!-- {trimmed} -->");
                specs.push((
                    Pos::new(line_idx, 0),
                    Pos::new(line_idx, line.chars().count()),
                    next,
                ));
                shifts.push((line_idx, 5));
            } else {
                let ins = format!("{prefix} ");
                let ins_len = ins.chars().count() as isize;
                specs.push((
                    Pos::new(line_idx, indent_chars),
                    Pos::new(line_idx, indent_chars),
                    ins,
                ));
                shifts.push((line_idx, ins_len));
            }
        }
        if specs.is_empty() {
            return;
        }
        let custom = self.shift_selections_by_line_deltas(&shifts);
        self.apply_batch_edits(specs, EditKind::Composite, false, BatchCursorMode::Custom(custom));
    }

    /// VS Code `Shift+Alt+A`: toggle block comment around selections.
    pub fn toggle_block_comment(&mut self) {
        let (open, close) = block_comment_delimiters(&self.path);
        let specs: Vec<(Pos, Pos, String)> = self
            .selections
            .all()
            .iter()
            .map(|s| {
                let text = self.buffer.slice(s.start(), s.end());
                let trimmed = text.trim();
                let next = if trimmed.starts_with(open)
                    && trimmed.ends_with(close)
                    && trimmed.len() >= open.len() + close.len()
                {
                    trimmed[open.len()..trimmed.len() - close.len()]
                        .trim()
                        .to_owned()
                } else if text.is_empty() {
                    format!("{open}  {close}")
                } else {
                    format!("{open} {text} {close}")
                };
                (s.start(), s.end(), next)
            })
            .collect();
        self.apply_batch_edits(specs, EditKind::Composite, false, BatchCursorMode::EndOfInsert);
    }

    /// VS Code `Alt+Up` / `Alt+Down`: move selected line block up or down by 1 line.
    pub fn move_lines(&mut self, delta: i32) {
        let lines = self.selected_line_set();
        let (Some(&first), Some(&last)) = (lines.first(), lines.last()) else {
            return;
        };
        let total = self.buffer.line_count();
        if delta < 0 && first == 0 {
            return;
        }
        if delta > 0 && last + 1 >= total {
            return;
        }

        let (start_line, end_line, replacement, line_shift): (usize, usize, String, isize) =
            if delta < 0 {
                let above = self.buffer.line(first - 1).unwrap_or("").to_owned();
                let mut block: Vec<String> = (first..=last)
                    .map(|l| self.buffer.line(l).unwrap_or("").to_owned())
                    .collect();
                block.push(above);
                (first - 1, last, block.join("\n"), -1)
            } else {
                let below = self.buffer.line(last + 1).unwrap_or("").to_owned();
                let mut block = vec![below];
                block.extend((first..=last).map(|l| self.buffer.line(l).unwrap_or("").to_owned()));
                (first, last + 1, block.join("\n"), 1)
            };

        let custom: Vec<Selection> = self
            .selections
            .all()
            .iter()
            .map(|s| {
                Selection::range(
                    Pos::new((s.anchor.line as isize + line_shift).max(0) as usize, s.anchor.col),
                    Pos::new((s.head.line as isize + line_shift).max(0) as usize, s.head.col),
                )
            })
            .collect();
        let end_col = self.buffer.line_char_len(end_line);
        self.apply_batch_edits(
            vec![(Pos::new(start_line, 0), Pos::new(end_line, end_col), replacement)],
            EditKind::Composite,
            false,
            BatchCursorMode::Custom(custom),
        );
    }

    /// VS Code `Shift+Alt+Down` / `Shift+Alt+Up` / `Ctrl+Shift+D`: duplicate selected line block.
    pub fn duplicate_lines(&mut self, down: bool) {
        let lines = self.selected_line_set();
        let (Some(&first), Some(&last)) = (lines.first(), lines.last()) else {
            return;
        };
        let block: String = (first..=last)
            .map(|l| self.buffer.line(l).unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        let shift = (last - first + 1) as isize;
        let replacement = format!("{block}\n{block}");
        let end_col = self.buffer.line_char_len(last);
        let custom: Vec<Selection> = self
            .selections
            .all()
            .iter()
            .map(|s| {
                if down {
                    Selection::range(
                        Pos::new((s.anchor.line as isize + shift) as usize, s.anchor.col),
                        Pos::new((s.head.line as isize + shift) as usize, s.head.col),
                    )
                } else {
                    *s
                }
            })
            .collect();
        self.apply_batch_edits(
            vec![(Pos::new(first, 0), Pos::new(last, end_col), replacement)],
            EditKind::Composite,
            false,
            BatchCursorMode::Custom(custom),
        );
    }

    /// VS Code `Ctrl+Shift+K`: delete lines spanned by cursors/selections.
    pub fn delete_lines(&mut self) {
        let lines = self.selected_line_set();
        let (Some(&first), Some(&last)) = (lines.first(), lines.last()) else {
            return;
        };
        let total = self.buffer.line_count();
        let (start, end) = if last + 1 < total {
            (Pos::new(first, 0), Pos::new(last + 1, 0))
        } else if first > 0 {
            (
                Pos::new(first - 1, self.buffer.line_char_len(first - 1)),
                Pos::new(last, self.buffer.line_char_len(last)),
            )
        } else {
            (Pos::ZERO, Pos::new(last, self.buffer.line_char_len(last)))
        };
        let target_line = first.min(total.saturating_sub(last - first + 2));
        let custom = vec![Selection::caret(Pos::new(target_line, 0))];
        self.apply_batch_edits(
            vec![(start, end, String::new())],
            EditKind::Composite,
            false,
            BatchCursorMode::Custom(custom),
        );
    }

    /// VS Code `Ctrl+Enter` (below) / `Ctrl+Shift+Enter` (above).
    pub fn insert_blank_line(&mut self, above: bool) {
        let cur = self.cursor_pos().line;
        let line_str = self.buffer.line(cur).unwrap_or("");
        let indent: String = line_str
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let indent_len = indent.chars().count();
        if above {
            let pos = Pos::new(cur, 0);
            let custom = vec![Selection::caret(Pos::new(cur, indent_len))];
            self.apply_batch_edits(
                vec![(pos, pos, format!("{indent}\n"))],
                EditKind::Composite,
                false,
                BatchCursorMode::Custom(custom),
            );
        } else {
            let pos = Pos::new(cur, self.buffer.line_char_len(cur));
            let custom = vec![Selection::caret(Pos::new(cur + 1, indent_len))];
            self.apply_batch_edits(
                vec![(pos, pos, format!("\n{indent}"))],
                EditKind::Composite,
                false,
                BatchCursorMode::Custom(custom),
            );
        }
    }

}
