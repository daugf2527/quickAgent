//! Incremental Undo/Redo history with typing coalescing and full multi-cursor + scroll restoration.

use crate::buffer::TextBuffer;
use crate::selection::{MultiSelection, Pos};

const MAX_HISTORY_ENTRIES: usize = 400;
const COALESCE_WINDOW_MS: u64 = 450;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    InsertChar,
    DeleteBack,
    DeleteForward,
    Composite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextDelta {
    /// Start position at the time this delta was applied (in forward order).
    pub start: Pos,
    /// End position of `old_text` before applying.
    pub old_end: Pos,
    /// End position of `new_text` after applying.
    pub new_end: Pos,
    pub old_text: String,
    pub new_text: String,
}

#[derive(Debug, Clone)]
pub struct Transaction {
    pub deltas: Vec<TextDelta>,
    pub before_selections: MultiSelection,
    pub after_selections: MultiSelection,
    pub before_scroll_y: f32,
    pub after_scroll_y: f32,
    pub timestamp_ms: u64,
    pub kind: EditKind,
}

#[derive(Debug, Clone, Default)]
pub struct EditHistory {
    undo_stack: Vec<Transaction>,
    redo_stack: Vec<Transaction>,
}

impl EditHistory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn push(&mut self, tx: Transaction, allow_coalesce: bool) {
        if tx.deltas.is_empty() {
            return;
        }
        self.redo_stack.clear();

        if allow_coalesce
            && tx.deltas.len() == 1
            && let Some(prev) = self.undo_stack.last_mut()
            && prev.deltas.len() == 1
            && prev.kind == tx.kind
            && matches!(tx.kind, EditKind::InsertChar | EditKind::DeleteBack)
            && tx.timestamp_ms.saturating_sub(prev.timestamp_ms) <= COALESCE_WINDOW_MS
            && prev.after_selections == tx.before_selections
        {
            let d = &tx.deltas[0];
            let pd = &mut prev.deltas[0];
            if tx.kind == EditKind::InsertChar
                && d.old_text.is_empty()
                && pd.old_text.is_empty()
                && d.start == pd.new_end
                && !d.new_text.contains('\n')
                && !d.new_text.chars().all(char::is_whitespace)
            {
                pd.new_text.push_str(&d.new_text);
                pd.new_end = d.new_end;
                prev.after_selections = tx.after_selections;
                prev.after_scroll_y = tx.after_scroll_y;
                prev.timestamp_ms = tx.timestamp_ms;
                return;
            }
            if tx.kind == EditKind::DeleteBack
                && d.new_text.is_empty()
                && pd.new_text.is_empty()
                && d.old_end == pd.start
                && !d.old_text.contains('\n')
            {
                let mut combined = d.old_text.clone();
                combined.push_str(&pd.old_text);
                pd.start = d.start;
                pd.new_end = d.new_end;
                pd.old_text = combined;
                prev.after_selections = tx.after_selections;
                prev.after_scroll_y = tx.after_scroll_y;
                prev.timestamp_ms = tx.timestamp_ms;
                return;
            }
        }

        self.undo_stack.push(tx);
        if self.undo_stack.len() > MAX_HISTORY_ENTRIES {
            self.undo_stack.remove(0);
        }
    }

    pub fn undo(&mut self, buf: &mut TextBuffer) -> Option<(MultiSelection, f32)> {
        let tx = self.undo_stack.pop()?;
        for delta in tx.deltas.iter().rev() {
            buf.replace_range(delta.start, delta.new_end, &delta.old_text);
        }
        let restore = (tx.before_selections.clone(), tx.before_scroll_y);
        self.redo_stack.push(tx);
        Some(restore)
    }

    pub fn redo(&mut self, buf: &mut TextBuffer) -> Option<(MultiSelection, f32)> {
        let tx = self.redo_stack.pop()?;
        for delta in &tx.deltas {
            buf.replace_range(delta.start, delta.old_end, &delta.new_text);
        }
        let restore = (tx.after_selections.clone(), tx.after_scroll_y);
        self.undo_stack.push(tx);
        Some(restore)
    }
}
