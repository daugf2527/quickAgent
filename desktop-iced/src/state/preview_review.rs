use super::{PreviewQuote, PreviewSelection};
use crate::kernel::normalize_workspace_key;
use iced::widget::text_editor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ReviewAnchor {
    Exact {
        first: usize,
        last: usize,
        start: usize,
    },
    Block {
        block: usize,
        offset: usize,
    },
    Lines {
        first: usize,
        last: usize,
    },
    Pdf {
        page: u32,
        block: usize,
        offset: usize,
    },
    Cells {
        sheet: String,
        range: String,
    },
}

#[derive(Clone, Debug)]
pub enum NoteAction {
    Work(super::Work),
    Begin,
    Input(text_editor::Action),
    Save,
    Cancel,
    Reload,
    Filter(bool),
    Resolve(String),
    Edit(String),
    Locate(String),
    Reveal { workspace: String, id: String },
    Dismiss,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreviewNote {
    pub id: String,
    pub quote: PreviewQuote,
    pub anchor: ReviewAnchor,
    pub comment: String,
    pub done: bool,
}

pub struct NoteDraft {
    pub note: PreviewNote,
    pub input: text_editor::Content,
    pub editing: bool,
}

pub struct PreviewReview {
    root: PathBuf,
    books: HashMap<String, ReviewBook>,
}

impl PreviewReview {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root: root.join("preview-review"),
            books: HashMap::new(),
        }
    }
    pub fn book(&self, workspace: &str) -> Option<&ReviewBook> {
        self.books.get(&normalize_workspace_key(workspace))
    }
    pub fn ensure(&mut self, workspace: &str) -> &mut ReviewBook {
        let key = normalize_workspace_key(workspace);
        self.books.entry(key.clone()).or_insert_with(|| {
            let hash = Sha256::digest(key.as_bytes());
            let mut book = ReviewBook {
                path: self.root.join(format!("{hash:x}.json")),
                ..Default::default()
            };
            book.reload();
            book
        })
    }
}

#[derive(Default)]
pub struct ReviewBook {
    pub desk: super::Desk,
    pub transient: Option<PreviewNote>,
    path: PathBuf,
    pub notes: Vec<PreviewNote>,
    pub draft: Option<NoteDraft>,
    pub done: bool,
    pub error: Option<String>,
    pub located: Option<String>,
}

impl ReviewBook {
    pub fn verify_notes(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            Self::read(&self.path)? == self.notes,
            "意见已变化，请刷新后重新生成"
        );
        Ok(())
    }
    fn read(path: &Path) -> io::Result<Vec<PreviewNote>> {
        match File::open(path) {
            Ok(f) => Ok(serde_json::from_reader(f)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(e),
        }
    }
    pub fn reload(&mut self) {
        self.desk.load(&self.path);
        match Self::read(&self.path) {
            Ok(notes) => {
                self.notes = notes;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("无法读取批注，原记录已保留。{e}")),
        }
    }
    pub fn note(&self, id: &str) -> Option<&PreviewNote> {
        self.notes
            .iter()
            .chain(self.transient.iter())
            .find(|n| n.id == id)
    }
    pub fn pending(&self) -> usize {
        self.notes.iter().filter(|n| !n.done).count()
    }
    pub fn begin(&mut self, s: PreviewSelection) {
        self.located = None;
        self.draft = Some(NoteDraft {
            note: PreviewNote {
                id: uuid::Uuid::new_v4().to_string(),
                quote: s.quote,
                anchor: s.anchor,
                comment: String::new(),
                done: false,
            },
            input: text_editor::Content::new(),
            editing: false,
        });
    }
    pub fn edit(&mut self, id: &str) {
        if let Some(note) = self.note(id).cloned() {
            let mut input = text_editor::Content::with_text(&note.comment);
            input.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
            self.draft = Some(NoteDraft {
                note,
                input,
                editing: true,
            });
        }
    }
    pub fn save(&mut self) -> Result<(), String> {
        let draft = self.draft.as_ref().ok_or("没有正在编辑的批注")?;
        let mut note = draft.note.clone();
        note.comment = draft.input.text().trim().to_owned();
        if note.comment.is_empty() {
            return Err("请填写批注意见".into());
        }
        let mut next = self.notes.clone();
        if draft.editing {
            let prev = next
                .iter_mut()
                .find(|n| n.id == note.id)
                .ok_or("批注不存在")?;
            if *prev != draft.note {
                return Err("原意见已经更新，请取消后重新编辑。".into());
            }
            *prev = note;
        } else {
            next.insert(0, note);
        }
        self.persist(next)?;
        self.draft = None;
        Ok(())
    }
    pub fn resolve(&mut self, id: &str) -> Result<(), String> {
        let mut next = self.notes.clone();
        let note = next.iter_mut().find(|n| n.id == id).ok_or("批注不存在")?;
        note.done = !note.done;
        self.persist(next)
    }
    pub(crate) fn persist(&mut self, next: Vec<PreviewNote>) -> Result<(), String> {
        let io = || -> io::Result<()> {
            let dir = self.path.parent().unwrap();
            std::fs::create_dir_all(dir)?;
            let lock = File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(self.path.with_extension("lock"))?;
            lock.try_lock().map_err(io::Error::from)?;
            if Self::read(&self.path)? != self.notes {
                return Err(io::Error::other("其他窗口已更新意见，请刷新清单后再保存。"));
            }
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer(tmp.as_file_mut(), &next)?;
            tmp.as_file().sync_all()?;
            tmp.persist(&self.path)?;
            Ok(())
        };
        io().map_err(|e| format!("批注未保存。{e}"))?;
        self.notes = next;
        self.error = None;
        Ok(())
    }
}
