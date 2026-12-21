//! Code folding ranges & O(log N) visual-line <-> document-line projection map.
//! Supports both indentation/brace structural folding (works out-of-the-box for any language)
//! and external folding ranges (e.g. from Tree-sitter / LSP `foldingRange`).

use crate::buffer::TextBuffer;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldRange {
    /// 0-based header line that remains visible when folded.
    pub start_line: usize,
    /// 0-based inclusive last line hidden when folded (`end_line > start_line`).
    pub end_line: usize,
}

#[derive(Debug, Clone, Default)]
pub struct FoldMap {
    /// Available foldable ranges indexed by `start_line`.
    ranges: BTreeMap<usize, usize>,
    /// Currently collapsed `start_line`s.
    folded: BTreeSet<usize>,
    /// Cached visible document line indices (`visual_line -> doc_line`).
    visible_lines: Vec<usize>,
    cached_doc_lines: usize,
    cached_version: u64,
    dirty_projection: bool,
}

impl FoldMap {
    pub fn new() -> Self {
        Self {
            dirty_projection: true,
            ..Self::default()
        }
    }

    pub fn ranges(&self) -> &BTreeMap<usize, usize> {
        &self.ranges
    }

    pub fn is_foldable(&self, doc_line: usize) -> bool {
        self.ranges.contains_key(&doc_line)
    }

    pub fn is_folded(&self, doc_line: usize) -> bool {
        self.folded.contains(&doc_line)
    }

    pub fn fold_end(&self, doc_line: usize) -> Option<usize> {
        self.ranges.get(&doc_line).copied()
    }

    pub fn hidden_count_at(&self, doc_line: usize) -> usize {
        if self.folded.contains(&doc_line)
            && let Some(&end) = self.ranges.get(&doc_line)
        {
            return end.saturating_sub(doc_line);
        }
        0
    }

    /// Recompute structural fold ranges when buffer version changed.
    pub fn sync_with_buffer(&mut self, buf: &TextBuffer, tab_size: usize) {
        let ver = buf.version();
        let count = buf.line_count();
        if self.cached_version == ver && self.cached_doc_lines == count && !self.dirty_projection {
            return;
        }
        if self.cached_version != ver || self.cached_doc_lines != count {
            let detected = compute_structural_folds(buf, tab_size);
            self.ranges.clear();
            for r in detected {
                if r.end_line > r.start_line && r.end_line < count {
                    self.ranges
                        .entry(r.start_line)
                        .and_modify(|e| *e = (*e).max(r.end_line))
                        .or_insert(r.end_line);
                }
            }
            // Drop stale folded markers that are no longer valid fold starts.
            self.folded.retain(|line| self.ranges.contains_key(line));
            self.cached_version = ver;
            self.cached_doc_lines = count;
        }
        self.rebuild_projection(count);
    }

    /// Allow external Tree-sitter / LSP folding ranges to override structural detection.
    pub fn set_external_ranges(&mut self, ranges: Vec<FoldRange>, total_doc_lines: usize) {
        self.ranges.clear();
        for r in ranges {
            if r.end_line > r.start_line && r.end_line < total_doc_lines {
                self.ranges
                    .entry(r.start_line)
                    .and_modify(|e| *e = (*e).max(r.end_line))
                    .or_insert(r.end_line);
            }
        }
        self.folded.retain(|line| self.ranges.contains_key(line));
        self.rebuild_projection(total_doc_lines);
    }

    pub fn toggle(&mut self, start_line: usize, total_doc_lines: usize) -> bool {
        if !self.ranges.contains_key(&start_line) {
            return false;
        }
        if !self.folded.remove(&start_line) {
            self.folded.insert(start_line);
        }
        self.rebuild_projection(total_doc_lines);
        true
    }

    pub fn fold_enclosing(&mut self, cursor_line: usize, total_doc_lines: usize) -> Option<usize> {
        // Find the innermost foldable range containing `cursor_line` that isn't folded yet.
        let target = self
            .ranges
            .iter()
            .filter(|&(&s, &e)| s <= cursor_line && cursor_line <= e && !self.folded.contains(&s))
            .max_by_key(|&(&s, _)| s)
            .map(|(&s, _)| s)?;
        self.folded.insert(target);
        self.rebuild_projection(total_doc_lines);
        Some(target)
    }

    pub fn unfold_at(&mut self, cursor_line: usize, total_doc_lines: usize) -> bool {
        if self.folded.remove(&cursor_line) {
            self.rebuild_projection(total_doc_lines);
            return true;
        }
        // Otherwise unfold innermost enclosing folded range.
        if let Some(target) = self
            .folded
            .iter()
            .copied()
            .filter(|&s| {
                self.ranges
                    .get(&s)
                    .is_some_and(|&e| s <= cursor_line && cursor_line <= e)
            })
            .max()
        {
            self.folded.remove(&target);
            self.rebuild_projection(total_doc_lines);
            return true;
        }
        false
    }

    /// Ensure `doc_line` is visible by unfolding any enclosing collapsed regions.
    pub fn reveal_line(&mut self, doc_line: usize, total_doc_lines: usize) -> bool {
        let enclosing: Vec<usize> = self
            .folded
            .iter()
            .copied()
            .filter(|&s| {
                self.ranges
                    .get(&s)
                    .is_some_and(|&e| s < doc_line && doc_line <= e)
            })
            .collect();
        if enclosing.is_empty() {
            return false;
        }
        for s in enclosing {
            self.folded.remove(&s);
        }
        self.rebuild_projection(total_doc_lines);
        true
    }

    pub fn fold_all(&mut self, total_doc_lines: usize) {
        self.folded = self.ranges.keys().copied().collect();
        self.rebuild_projection(total_doc_lines);
    }

    pub fn unfold_all(&mut self, total_doc_lines: usize) {
        self.folded.clear();
        self.rebuild_projection(total_doc_lines);
    }

    pub fn visual_line_count(&self, total_doc_lines: usize) -> usize {
        if self.folded.is_empty() {
            total_doc_lines.max(1)
        } else {
            self.visible_lines.len().max(1)
        }
    }

    pub fn visual_to_doc(&self, visual_line: usize, total_doc_lines: usize) -> usize {
        if self.folded.is_empty() {
            visual_line.min(total_doc_lines.saturating_sub(1))
        } else {
            self.visible_lines
                .get(visual_line)
                .copied()
                .unwrap_or_else(|| {
                    self.visible_lines
                        .last()
                        .copied()
                        .unwrap_or(0)
                })
        }
    }

    pub fn doc_to_visual(&self, doc_line: usize) -> usize {
        if self.folded.is_empty() {
            return doc_line;
        }
        match self.visible_lines.binary_search(&doc_line) {
            Ok(idx) => idx,
            Err(ins) => ins.saturating_sub(1),
        }
    }

    fn rebuild_projection(&mut self, total_doc_lines: usize) {
        self.dirty_projection = false;
        if self.folded.is_empty() {
            self.visible_lines.clear();
            return;
        }
        self.visible_lines.clear();
        let mut line = 0usize;
        while line < total_doc_lines {
            self.visible_lines.push(line);
            if self.folded.contains(&line)
                && let Some(&end) = self.ranges.get(&line)
            {
                line = end.saturating_add(1);
            } else {
                line += 1;
            }
        }
        if self.visible_lines.is_empty() {
            self.visible_lines.push(0);
        }
    }
}

/// Indentation + brace structural fold detector (fast O(N), works for Rust/TS/Python/JSON/YAML/MD).
fn compute_structural_folds(buf: &TextBuffer, tab_size: usize) -> Vec<FoldRange> {
    let lines = buf.lines();
    let n = lines.len();
    if n < 2 {
        return Vec::new();
    }
    let tab = tab_size.max(1);
    let mut indents: Vec<Option<usize>> = Vec::with_capacity(n);
    for line in lines {
        if line.trim().is_empty() {
            indents.push(None);
        } else {
            let mut col = 0usize;
            for ch in line.chars() {
                match ch {
                    ' ' => col += 1,
                    '\t' => col += tab - (col % tab),
                    _ => break,
                }
            }
            indents.push(Some(col));
        }
    }

    let mut out = Vec::new();
    for start in 0..(n - 1) {
        let Some(base_indent) = indents[start] else {
            continue;
        };
        let mut last_non_empty = start;
        let mut has_child = false;
        for j in (start + 1)..n {
            if let Some(ind) = indents[j] {
                if ind > base_indent {
                    has_child = true;
                    last_non_empty = j;
                } else {
                    // If the closing line is a standalone closing brace/bracket at same indent,
                    // keep it visible (like VS Code) so folding `fn foo() {` shows `fn foo() { ... }`.
                    break;
                }
            }
        }
        if has_child && last_non_empty > start {
            out.push(FoldRange {
                start_line: start,
                end_line: last_non_empty,
            });
        }
    }
    out
}
