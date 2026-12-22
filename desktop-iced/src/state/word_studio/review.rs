use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub enum ReviewAction {
    Toggle,
    Begin(bool),
    Input(text_editor::Action),
    Cancel,
    Submit,
    Ask,
    Lookup,
    Locate(usize),
    Resolve(usize),
    ShowDone(bool),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Passage {
    pub range: Range<WordCaret>,
    pub quote: String,
    fingerprint: [u8; 32],
}

impl Passage {
    fn capture(w: &WordStudioState, range: Range<WordCaret>) -> Option<Self> {
        let blocks = w.document.blocks.get(range.start.block..=range.end.block)?;
        if range.is_empty() || blocks.is_empty() {
            return None;
        }
        let mut hash = Sha256::new();
        let mut parts = vec![];
        for (i, b) in blocks.iter().enumerate() {
            let text = ops::text(b.runs()?);
            hash.update((text.len() as u64).to_le_bytes());
            hash.update(text.as_bytes());
            parts.push(
                text.get(block_range(
                    range.clone(),
                    range.start.block + i,
                    text.len(),
                ))?
                .to_owned(),
            );
        }
        let quote = parts.join("\n");
        if quote.trim().is_empty() {
            return None;
        }
        Some(Self {
            range,
            quote,
            fingerprint: hash.finalize().into(),
        })
    }
    fn valid(&self, w: &WordStudioState) -> bool {
        Self::capture(w, self.range.clone()).as_ref() == Some(self)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReviewNote {
    pub passage: Passage,
    pub text: String,
    pub done: bool,
}

pub struct ReviewDraft {
    pub passage: Passage,
    pub edit: bool,
    pub input: text_editor::Content,
}

#[derive(Default)]
pub struct WordReview {
    pub open: bool,
    pub done: bool,
    pub notes: Vec<ReviewNote>,
    pub draft: Option<ReviewDraft>,
    pub error: Option<String>,
    file: Option<PathBuf>,
}

impl WordReview {
    pub fn open(path: Option<&str>, root: &Path) -> Self {
        let Some(path) = path else {
            return Self::default();
        };
        let key = crate::kernel::strip_verbatim_prefix(path).replace('\\', "/");
        let id = Sha256::digest(key.as_bytes());
        let file = root.join("word-review").join(format!("{id:x}.json"));
        match Self::read(&file) {
            Ok(notes) => Self {
                file: Some(file),
                notes,
                ..Self::default()
            },
            Err(err) => Self {
                error: Some(format!("批注读取失败，已保护原记录。{err}")),
                ..Self::default()
            },
        }
    }
    fn read(path: &Path) -> std::io::Result<Vec<ReviewNote>> {
        match std::fs::File::open(path) {
            Ok(f) => Ok(serde_json::from_reader(f)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(e),
        }
    }
    pub fn pending(&self) -> usize {
        self.notes.iter().filter(|n| !n.done).count()
    }
    fn persist(&mut self, next: Vec<ReviewNote>) -> Result<(), String> {
        let Some(path) = self.file.as_ref() else {
            return Err(self
                .error
                .clone()
                .unwrap_or_else(|| "请先保存文档，再添加批注".into()));
        };
        let write = || -> std::io::Result<()> {
            let dir = path.parent().unwrap();
            std::fs::create_dir_all(dir)?;
            let lock = std::fs::File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(path.with_extension("lock"))?;
            lock.try_lock().map_err(std::io::Error::from)?;
            if Self::read(path)? != self.notes {
                return Err(std::io::Error::other(
                    "批注已在其他窗口更新，请重新打开文档",
                ));
            }
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer(temp.as_file_mut(), &next)?;
            temp.as_file().sync_all()?;
            temp.persist(path)?;
            Ok(())
        };
        write().map_err(|e| format!("批注未保存。{e}"))?;
        self.notes = next;
        self.error = None;
        Ok(())
    }
    pub fn resolve(&mut self, i: usize) -> Result<(), String> {
        let mut next = self.notes.clone();
        let note = next.get_mut(i).ok_or("批注不存在")?;
        note.done = !note.done;
        self.persist(next)
    }
}

impl WordStudioState {
    pub fn begin_review(&mut self, edit: bool) -> Result<(), String> {
        if self.review.draft.is_some() {
            return Err("请先处理当前草稿".into());
        }
        if self.loading || self.selected_cell.is_some() {
            return Err("请先选择正文".into());
        }
        let passage = Passage::capture(self, self.paper.range())
            .ok_or("请选择连续正文，选区不能跨越表格或图片")?;
        if !edit && self.review.file.is_none() {
            return Err(self
                .review
                .error
                .clone()
                .unwrap_or_else(|| "请先保存文档，再添加批注".into()));
        }
        let input = text_editor::Content::with_text(if edit { &passage.quote } else { "" });
        self.review.draft = Some(ReviewDraft {
            passage,
            edit,
            input,
        });
        self.review.open = true;
        self.review.error = None;
        Ok(())
    }
    pub fn submit_review(&mut self) -> Result<bool, String> {
        let draft = self.review.draft.as_ref().ok_or("请先选择正文")?;
        let edit = draft.edit;
        let value = draft.input.text();
        if self.loading || !draft.passage.valid(self) {
            return Err("原文或段落位置已变化，请核实后重新选取".into());
        }
        if value.trim().is_empty() {
            return Err("内容不能为空".into());
        }
        if edit {
            if draft.passage.quote == value {
                return Err("修改内容与原文相同".into());
            }
            let r = draft.passage.range.clone();
            self.paper_action(PaperEdit::Place(r.start, false));
            self.paper_action(PaperEdit::Place(r.end, true));
            if self.paper.range() != r {
                return Err("选区已变化，请重新选取".into());
            }
            self.paper_action(PaperEdit::Insert(value));
            self.input_group = None;
            self.review.open = false;
        } else {
            let mut next = self.review.notes.clone();
            next.push(ReviewNote {
                passage: draft.passage.clone(),
                text: value.trim().to_string(),
                done: false,
            });
            self.review.persist(next)?;
            self.review.done = false;
            self.paper_action(PaperEdit::Place(self.paper.caret, false));
        }
        self.review.draft = None;
        self.review.error = None;
        Ok(edit)
    }
    pub fn locate_review(&mut self, i: usize) -> Result<(), String> {
        let p = &self.review.notes.get(i).ok_or("批注不存在")?.passage;
        if !p.valid(self) {
            return Err("原段落已变化，保留原批注，请手动核对".into());
        }
        let r = p.range.clone();
        self.paper_action(PaperEdit::Place(r.start, false));
        self.paper_action(PaperEdit::Place(r.end, true));
        self.review.error = None;
        Ok(())
    }
}
