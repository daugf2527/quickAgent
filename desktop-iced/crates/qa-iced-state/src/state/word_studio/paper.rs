//! Document-wide caret, range edits, and run-preserving formatting for the paper editor.
use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct WordCaret {
    pub block: usize,
    pub byte: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WordSelection {
    pub anchor: WordCaret,
    pub caret: WordCaret,
}

impl WordSelection {
    pub fn range(self) -> Range<WordCaret> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn collapsed(self) -> bool {
        self.anchor == self.caret
    }
}

#[derive(Debug, Clone)]
pub enum PaperEdit {
    Place(WordCaret, bool),
    SelectWord(WordCaret),
    SelectAll,
    Horizontal {
        forward: bool,
        extend: bool,
        word: bool,
    },
    Insert(String),
    Erase {
        forward: bool,
        word: bool,
    },
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum InputGroup {
    Typing(WordCaret),
    Erasing(WordCaret),
}

pub fn text_bytes(block: &Block) -> usize {
    block
        .runs()
        .unwrap_or_default()
        .iter()
        .map(|r| r.text.len())
        .sum()
}

fn is_text(block: &&Block) -> bool {
    block.runs().is_some()
}

pub fn block_range(selection: Range<WordCaret>, block: usize, len: usize) -> Range<usize> {
    if block < selection.start.block || block > selection.end.block {
        return 0..0;
    }
    let start = if block == selection.start.block {
        selection.start.byte.min(len)
    } else {
        0
    };
    let end = if block == selection.end.block {
        selection.end.byte.min(len)
    } else {
        len
    };
    start..end
}

fn run_slice(runs: &[Run], range: Range<usize>) -> Vec<Run> {
    let mut at = 0;
    let mut result = Vec::new();
    for run in runs {
        let end = at + run.text.len();
        let lo = range.start.max(at);
        let hi = range.end.min(end);
        if lo < hi
            && let Some(text) = run.text.get(lo - at..hi - at)
        {
            result.push(Run {
                text: text.into(),
                ..run.clone()
            });
        }
        at = end;
    }
    result
}

fn compact(runs: Vec<Run>) -> Vec<Run> {
    let mut result: Vec<Run> = Vec::new();
    for mut run in runs {
        if run.text.is_empty() {
            continue;
        }
        if let Some(last) = result.last_mut() {
            let text = std::mem::take(&mut run.text);
            let mut style = last.clone();
            style.text.clear();
            if style == run {
                last.text.push_str(&text);
                continue;
            }
            run.text = text;
        }
        result.push(run);
    }
    result
}

fn run_at(runs: &[Run], byte: usize) -> Option<&Run> {
    let mut end = 0;
    for run in runs {
        end += run.text.len();
        if byte <= end {
            return Some(run);
        }
    }
    runs.last()
}

impl WordStudioState {
    pub fn paper_text(&self, block: usize) -> String {
        self.document
            .blocks
            .get(block)
            .and_then(Block::runs)
            .map(ops::text)
            .unwrap_or_default()
    }

    pub fn paper_edge(&self, end: bool) -> Option<WordCaret> {
        let mut items = self
            .document
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| is_text(b));
        let (block, entry) = if end {
            items.next_back()?
        } else {
            items.next()?
        };
        Some(WordCaret {
            block,
            byte: if end { text_bytes(entry) } else { 0 },
        })
    }

    pub(super) fn normalize_paper(&mut self) {
        if self.paper_edge(false).is_none() {
            let id = self.next_id("p");
            self.document.blocks.push(Block::Paragraph {
                id,
                align: Align::Left,
                runs: Vec::new(),
            });
        }
        self.paper = WordSelection::default();
        self.pending_run = None;
        self.input_group = None;
        self.place(self.paper_edge(false).unwrap_or_default(), false);
    }

    pub(super) fn repair_paper_selection(&mut self) {
        let current = self.paper.caret;
        if self
            .document
            .blocks
            .get(current.block)
            .and_then(Block::runs)
            .is_some()
        {
            self.place(current, false);
        } else if let Some(first) = self.paper_edge(false) {
            self.place(first, false);
        }
    }

    fn place(&mut self, mut target: WordCaret, extend: bool) {
        let Some(runs) = self.document.blocks.get(target.block).and_then(Block::runs) else {
            return;
        };
        let text = ops::text(runs);
        let byte = target.byte.min(text.len());
        target.byte = if byte == text.len() {
            byte
        } else {
            text.grapheme_indices(true)
                .map(|(i, _)| i)
                .take_while(|i| *i <= byte)
                .last()
                .unwrap_or(0)
        };
        if !extend {
            self.paper.anchor = target;
        }
        self.paper.caret = target;
        self.selected_block = Some(target.block);
        self.selected_cell = None;
        self.pending_run = None;
        self.input_group = None;
    }

    fn neighbor(&self, point: WordCaret, forward: bool, word: bool, allow_skip: bool) -> WordCaret {
        let text = self.paper_text(point.block);
        let boundary = if word {
            let words = text.unicode_word_indices();
            if forward {
                words.map(|(i, w)| i + w.len()).find(|&i| i > point.byte)
            } else {
                words.map(|(i, _)| i).take_while(|&i| i < point.byte).last()
            }
        } else if forward {
            text.grapheme_indices(true)
                .map(|(i, _)| i)
                .chain([text.len()])
                .find(|&i| i > point.byte)
        } else {
            text.grapheme_indices(true)
                .map(|(i, _)| i)
                .take_while(|&i| i < point.byte)
                .last()
        };
        let edge = if forward { text.len() } else { 0 };
        if let Some(byte) = boundary.or((point.byte != edge).then_some(edge)) {
            return WordCaret { byte, ..point };
        }
        let mut iter = self.document.blocks.iter().enumerate();
        let adjacent = if forward {
            iter.nth(point.block).and_then(|_| {
                if allow_skip {
                    iter.find(|(_, b)| is_text(b))
                } else {
                    iter.next().filter(|(_, b)| is_text(b))
                }
            })
        } else {
            let mut before = iter.take(point.block).rev();
            if allow_skip {
                before.find(|(_, b)| is_text(b))
            } else {
                before.next().filter(|(_, b)| is_text(b))
            }
        };
        adjacent.map_or(point, |(block, b)| WordCaret {
            block,
            byte: if forward { 0 } else { text_bytes(b) },
        })
    }

    pub fn paper_action(&mut self, action: PaperEdit) {
        match action {
            PaperEdit::Place(pos, extend) => self.place(pos, extend),
            PaperEdit::SelectWord(pos) => {
                self.place(pos, false);
                let text = self.paper_text(pos.block);
                let word = text
                    .split_word_bound_indices()
                    .find(|(i, x)| *i <= pos.byte && pos.byte < *i + x.len());
                if let Some((start, part)) = word {
                    self.place(WordCaret { byte: start, ..pos }, false);
                    self.place(
                        WordCaret {
                            byte: start + part.len(),
                            ..pos
                        },
                        true,
                    );
                }
            }
            PaperEdit::SelectAll => {
                if let (Some(first), Some(last)) = (self.paper_edge(false), self.paper_edge(true)) {
                    self.place(first, false);
                    self.place(last, true);
                }
            }
            PaperEdit::Horizontal {
                forward,
                extend,
                word,
            } => {
                let range = self.paper.range();
                let target = if !extend && !self.paper.collapsed() {
                    if forward { range.end } else { range.start }
                } else {
                    self.neighbor(self.paper.caret, forward, word, true)
                };
                self.place(target, extend);
            }
            PaperEdit::Insert(text) => {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                if !text.is_empty() {
                    self.replace_paper(self.paper.range(), &text, true);
                }
            }
            PaperEdit::Erase { forward, word } => {
                let mut range = self.paper.range();
                if range.is_empty() {
                    let next = self.neighbor(range.start, forward, word, false);
                    range = next.min(range.start)..next.max(range.start);
                }
                if !range.is_empty() {
                    self.replace_paper(range, "", false);
                }
            }
        }
    }

    fn replace_paper(&mut self, range: Range<WordCaret>, text: &str, insert: bool) {
        let (start, end) = (range.start, range.end);
        let blocks = &self.document.blocks;
        let Some(first) = blocks.get(start.block) else {
            return;
        };
        let Some(head) = first.runs() else {
            return;
        };
        let Some(tail) = blocks.get(end.block).and_then(Block::runs) else {
            return;
        };
        let continuation = match first {
            Block::Paragraph { align, .. } | Block::Heading { align, .. } => (Some(*align), None),
            Block::ListItem { ordered, level, .. } => (None, Some((*ordered, *level))),
            _ => return,
        };
        let pending = self.pending_run.clone();
        let style = pending
            .clone()
            .or_else(|| run_at(head, start.byte).cloned())
            .unwrap_or_default();
        let mut prefix = run_slice(head, 0..start.byte);
        let suffix = run_slice(tail, end.byte..usize::MAX);
        let objects = if start.block < end.block {
            blocks[start.block + 1..end.block]
                .iter()
                .filter(|b| b.runs().is_none())
                .cloned()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let suffix_block = (!objects.is_empty() && !suffix.is_empty()).then(|| {
            let mut block = blocks[end.block].clone();
            *block.runs_mut().unwrap() = compact(suffix.clone());
            block
        });
        let group = self.paper.collapsed() && start.block == end.block && !text.contains('\n');
        let expected = if insert {
            InputGroup::Typing(self.paper.caret)
        } else {
            InputGroup::Erasing(self.paper.caret)
        };
        if !group || self.input_group != Some(expected) {
            self.push_undo();
        }
        let mut inserted = Vec::new();
        let mut point = start;
        let mut parts = text.split('\n').peekable();
        while let Some(part) = parts.next() {
            let mut runs = std::mem::take(&mut prefix);
            if !part.is_empty() {
                runs.push(Run {
                    text: part.into(),
                    ..style.clone()
                });
            }
            point.byte = if inserted.is_empty() {
                start.byte + part.len()
            } else {
                part.len()
            };
            if parts.peek().is_none() && objects.is_empty() {
                runs.extend(suffix.iter().cloned());
            }
            if inserted.is_empty() {
                let mut block = self.document.blocks[start.block].clone();
                *block.runs_mut().unwrap() = compact(runs);
                inserted.push(block);
            } else {
                let id = self.next_id("p");
                let runs = compact(runs);
                inserted.push(match continuation {
                    (_, Some((ordered, level))) => Block::ListItem {
                        id,
                        ordered,
                        level,
                        runs,
                    },
                    (align, None) => Block::Paragraph {
                        id,
                        align: align.unwrap_or_default(),
                        runs,
                    },
                });
            }
        }
        point.block += inserted.len() - 1;
        inserted.extend(objects);
        inserted.extend(suffix_block);
        self.document
            .blocks
            .splice(start.block..=end.block, inserted);
        self.place(point, false);
        self.pending_run = pending;
        self.input_group = group.then_some(if insert {
            InputGroup::Typing(point)
        } else {
            InputGroup::Erasing(point)
        });
        self.dirty = true;
        self.rebuild_derived();
    }

    pub fn paper_selected_text(&self) -> String {
        let range = self.paper.range();
        if range.is_empty() {
            return String::new();
        }
        (range.start.block..=range.end.block)
            .filter_map(|idx| {
                let text = self.document.blocks.get(idx)?.runs().map(ops::text)?;
                text.get(block_range(range.clone(), idx, text.len()))
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn paper_primary_run(&self) -> Option<&Run> {
        if self.selected_cell.is_some() {
            return None;
        }
        self.pending_run.as_ref().or_else(|| {
            let range = self.paper.range();
            let runs = self.document.blocks.get(range.start.block)?.runs()?;
            let byte = range.start.byte + usize::from(!range.is_empty());
            run_at(runs, byte)
        })
    }

    pub fn format_paper(&mut self, set: impl Fn(&mut Run)) {
        let range = self.paper.range();
        self.input_group = None;
        if range.is_empty() {
            let mut style = self.paper_primary_run().cloned().unwrap_or_default();
            style.text.clear();
            set(&mut style);
            self.pending_run = Some(style);
            return;
        }
        self.push_undo();
        for idx in range.start.block..=range.end.block {
            let Some(runs) = self.document.blocks.get_mut(idx).and_then(Block::runs_mut) else {
                continue;
            };
            let len = runs.iter().map(|run| run.text.len()).sum();
            let part = block_range(range.clone(), idx, len);
            if part.is_empty() {
                continue;
            }
            let mut next = run_slice(runs, 0..part.start);
            next.extend(run_slice(runs, part.clone()).into_iter().map(|mut run| {
                set(&mut run);
                run
            }));
            next.extend(run_slice(runs, part.end..len));
            *runs = compact(next);
        }
        self.dirty = true;
    }

    pub fn selected_block_style(&self) -> BlockStyle {
        let idx = self.selected_block.unwrap_or(self.paper.caret.block);
        self.document
            .blocks
            .get(idx)
            .and_then(|b| self.document.block_styles.get(b.id()))
            .cloned()
            .unwrap_or_default()
    }

    pub fn mutate_selected_block_styles(&mut self, set: impl Fn(&mut BlockStyle)) {
        let range = self.paper.range();
        let ids: Vec<String> = if range.is_empty() {
            self.selected_block
                .or(Some(self.paper.caret.block))
                .and_then(|i| self.document.blocks.get(i))
                .filter(|b| b.runs().is_some())
                .map(|b| vec![b.id().to_owned()])
                .unwrap_or_default()
        } else {
            (range.start.block..=range.end.block)
                .filter_map(|i| self.document.blocks.get(i))
                .filter(|b| b.runs().is_some())
                .map(|b| b.id().to_owned())
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        self.push_undo();
        for id in ids {
            let mut style = self.document.block_styles.get(&id).cloned().unwrap_or_default();
            set(&mut style);
            if style.is_empty() {
                self.document.block_styles.remove(&id);
            } else {
                self.document.block_styles.insert(id, style);
            }
        }
        self.dirty = true;
    }

    pub fn clear_paper_formatting(&mut self) {
        self.format_paper(|r| {
            r.bold = None;
            r.italic = None;
            r.underline = None;
            r.strike = None;
            r.color = None;
            r.highlight = None;
            r.font_size_pt = None;
            r.font_family = None;
        });
        if self.paper.collapsed() {
            self.mutate_selected_block_styles(|s| *s = BlockStyle::default());
        }
    }

    pub fn apply_format_painter(&mut self) -> bool {
        let Some(template) = self.format_painter.take() else {
            return false;
        };
        if self.paper.collapsed() {
            self.paper_action(PaperEdit::SelectWord(self.paper.caret));
        }
        self.format_paper(|r| {
            r.bold = template.bold;
            r.italic = template.italic;
            r.underline = template.underline;
            r.strike = template.strike;
            r.color = template.color.clone();
            r.highlight = template.highlight.clone();
            r.font_size_pt = template.font_size_pt;
            r.font_family = template.font_family.clone();
        });
        true
    }

    pub fn find_matches(&self) -> Vec<(usize, Range<usize>)> {
        if self.find_query.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if self.find_case_sensitive {
            let needle = self.find_query.as_str();
            for (idx, block) in self.document.blocks.iter().enumerate() {
                let Some(runs) = block.runs() else { continue };
                let text = ops::text(runs);
                let mut pos = 0;
                while let Some(rel) = text[pos..].find(needle) {
                    let start = pos + rel;
                    let end = start + needle.len();
                    out.push((idx, start..end));
                    pos = end;
                }
            }
        } else {
            let needle_chars: Vec<char> = self
                .find_query
                .chars()
                .flat_map(|c| c.to_lowercase())
                .collect();
            if needle_chars.is_empty() {
                return out;
            }
            for (idx, block) in self.document.blocks.iter().enumerate() {
                let Some(runs) = block.runs() else { continue };
                let text = ops::text(runs);
                let mut folded: Vec<(char, usize, usize)> = Vec::new();
                for (byte_i, ch) in text.char_indices() {
                    let byte_end = byte_i + ch.len_utf8();
                    for lc in ch.to_lowercase() {
                        folded.push((lc, byte_i, byte_end));
                    }
                }
                let nlen = needle_chars.len();
                let mut i = 0;
                while i + nlen <= folded.len() {
                    if (0..nlen).all(|k| folded[i + k].0 == needle_chars[k]) {
                        let start = folded[i].1;
                        let end = folded[i + nlen - 1].2;
                        out.push((idx, start..end));
                        i += nlen;
                    } else {
                        i += 1;
                    }
                }
            }
        }
        out
    }

    pub fn jump_to_find_match(&mut self, index: usize) -> bool {
        let matches = self.find_matches();
        if matches.is_empty() {
            self.find_active_index = 0;
            return false;
        }
        let clamped = index % matches.len();
        self.find_active_index = clamped;
        let (block, range) = matches[clamped].clone();
        self.place(WordCaret { block, byte: range.start }, false);
        self.place(WordCaret { block, byte: range.end }, true);
        true
    }

    pub fn replace_current_find_match(&mut self) -> bool {
        let matches = self.find_matches();
        if matches.is_empty() {
            return false;
        }
        let idx = self.find_active_index.min(matches.len() - 1);
        let (block, range) = matches[idx].clone();
        let replacement = self.replace_text.clone();
        self.replace_paper(
            WordCaret { block, byte: range.start }..WordCaret { block, byte: range.end },
            &replacement,
            true,
        );
        let remaining = self.find_matches();
        if !remaining.is_empty() {
            self.jump_to_find_match(idx % remaining.len());
        } else {
            self.find_active_index = 0;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_paper_edits_preserve_run_styles_graphemes_and_intervening_objects() {
        let mut st = WordStudioState::default();
        let table = make_table_block(&mut |prefix| format!("{prefix}-original"), &[&["留存"]]);
        let doc = Document {
            blocks: vec![
                Block::Paragraph {
                    id: "a".into(),
                    align: Align::Left,
                    runs: vec![
                        Run {
                            text: "A👩‍💻".into(),
                            italic: Some(true),
                            ..Run::default()
                        },
                        make_run("B"),
                    ],
                },
                table.clone(),
                Block::Paragraph {
                    id: "b".into(),
                    align: Align::Right,
                    runs: vec![make_run("CD")],
                },
            ],
            ..Document::default()
        };
        st.load_document(None, doc.clone());
        st.paper_action(PaperEdit::Place(
            WordCaret {
                block: 0,
                byte: "A👩‍💻".len(),
            },
            false,
        ));
        st.paper_action(PaperEdit::Erase {
            forward: false,
            word: false,
        });
        assert_eq!(st.paper_text(0), "AB");
        assert_eq!(st.document.blocks[0].runs().unwrap()[0].italic, Some(true));
        assert!(st.undo());
        assert_eq!(st.document, doc);
        st.paper_action(PaperEdit::Place(WordCaret { block: 0, byte: 1 }, false));
        st.paper_action(PaperEdit::Place(WordCaret { block: 2, byte: 1 }, true));
        st.paper_action(PaperEdit::Insert("替换".into()));
        assert_eq!(st.paper_text(0), "A替换");
        assert_eq!(st.document.blocks[1], table);
        assert_eq!(st.paper_text(2), "D");
        assert!(matches!(
            st.document.blocks[2],
            Block::Paragraph {
                align: Align::Right,
                ..
            }
        ));
    }
}
