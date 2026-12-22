use super::{PreviewNote, PreviewQuote, ReviewAnchor};
use crate::kernel::{
    compute_doc_version, normalize_workspace_key, resolve_workspace_file_within_root,
};
use anyhow::{Context, Result, ensure};
use iced::widget::text_editor;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub enum Work {
    ArchiveHome,
    ScanFolder,
    Scan(String,Option<String>),
    Scanned(String,String,Result<Box<quickagent_bridge::engineering::archive::Archive>,String>),
    CancelScan,
    ArchiveTab(usize),
    ArchiveMore,
    ArchiveOpen(usize,String),
    Ledger,
    LedgerQuery(String),
    ProjectLoaded(String, String, Result<Box<super::ProjectReview>, String>),
    Rag(super::RagAction),
    Start,
    Close,
    Input(text_editor::Action),
    Direct,
    Propose,
    Generate(bool),
    Stop,
    Reply(String, String, String, Result<String, String>),
    Accept(String),
    Reject(String),
    History,
    Undo,
    Inspect(usize),
    Lock,
    Unlock(usize),
    Source(usize),
    Find,
    Query(String),
    Found(String, String, Vec<PreviewNote>, String),
    Jump(Box<PreviewNote>),
    Bind(usize),
    Unbind(usize),
    Show,
    Fold,
    Edit(String),
    Link,
}
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Journal {
    #[serde(default)]
    pub imported: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub citations: Vec<(PreviewNote, super::RagHit)>,
    pub locks: Vec<PreviewNote>,
    pub history: Vec<Revision>,
    pub links: Vec<(PreviewNote, PreviewNote)>,
    pub decisions: Vec<(PreviewNote, String)>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    pub path: String,
    pub before: String,
    pub after: String,
    pub old: String,
    pub new: String,
    pub start: usize,
    pub snapshot: String,
    pub undo: bool,
    pub note_id: String,
}
#[derive(Clone)]
pub struct Suggestion {
    pub citations: Vec<super::RagHit>,
    pub original_comment: Option<String>,
    pub references: Vec<PreviewNote>,
    pub note: PreviewNote,
    pub replacement: Option<String>,
    pub reason: String,
    pub pending: bool,
}
#[derive(Deserialize)]
struct Answer {
    replacement: Option<String>,
    reason: String,
}
impl Suggestion {
    pub fn receive(&mut self, result: Result<String, String>) {
        self.pending = false;
        self.replacement = None;
        let parsed = result.and_then(|raw| {
            let raw = raw
                .trim()
                .trim_start_matches("\x60\x60\x60json")
                .trim_start_matches("\x60\x60\x60")
                .trim_end_matches("\x60\x60\x60")
                .trim();
            serde_json::from_str::<Answer>(raw)
                .map_err(|_| "建议格式异常，未改动原稿。请重试或手动修改。".to_owned())
        });
        match parsed {
            Ok(a) => {
                self.reason = a.reason;
                self.replacement = a.replacement.filter(|s| {
                    !s.trim().is_empty() && s != &self.note.quote.text && !s.contains('\0')
                });
            }
            Err(e) => self.reason = e,
        }
    }
}

#[derive(Default, PartialEq)]
pub enum Panel {
    Archive,
    Ledger,
    #[default]
    Closed,
    Edit,
    History,
    Find,
    Links,
}
#[derive(Default)]
pub struct Desk {
    pub filing:super::Filing,
    pub project: super::ProjectReview,
    pub project_job: String,
    pub ledger_query: String,
    pub rag: super::RagState,
    path: PathBuf,
    pub journal: Journal,
    pub focus: Option<PreviewNote>,
    pub panel: Panel,
    pub input: text_editor::Content,
    pub direct: bool,
    pub proposals: Vec<Suggestion>,
    pub folded: bool,
    pub owner: Option<super::MainDraftKey>,
    pub job: String,
    pub search_job: String,
    pub viewing: String,
    pub query: String,
    pub hits: Vec<PreviewNote>,
    pub status: String,
    pub inspect: Option<usize>,
    pub cancel: Option<iced::task::Handle>,
    pub read_error: Option<String>,
}
pub fn ref_note(quote: PreviewQuote, anchor: ReviewAnchor) -> PreviewNote {
    PreviewNote {
        id: uuid::Uuid::new_v4().to_string(),
        quote,
        anchor,
        comment: String::new(),
        done: false,
    }
}
pub fn reference_only(path: &str) -> bool {
    matches!(
        super::OfficeFormat::for_file(path),
        Some(super::OfficeFormat::Excel | super::OfficeFormat::Pdf)
    )
}
pub fn local_key(ws: &str, path: &str) -> Result<String> {
    let file = resolve_workspace_file_within_root(ws, &path.replace('\\', "/"))?;
    Ok(normalize_workspace_key(&file.to_string_lossy()))
}
fn atomic(path: &Path, write: impl FnOnce(&mut fs::File) -> Result<()>) -> Result<()> {
    let mut t = tempfile::NamedTempFile::new_in(path.parent().context("无效路径")?)?;
    write(t.as_file_mut())?;
    t.as_file().sync_all()?;
    t.persist(path)?;
    Ok(())
}
impl Desk {
    pub fn linked(&self, n: &PreviewNote, body: Option<&str>) -> Vec<usize> {
        self.journal
            .links
            .iter()
            .enumerate()
            .filter(|(_, (a, _))| {
                a.quote.path == n.quote.path
                    && a.quote.version == n.quote.version
                    && a.quote.text == n.quote.text
                    && (a.anchor == n.anchor
                        || body
                            .is_some_and(|s| matches!((span(s,a),span(s,n)),(Ok(x),Ok(y)) if x==y)))
            })
            .map(|(i, _)| i)
            .collect()
    }
    fn read(&self) -> Result<Journal> {
        match fs::File::open(&self.path) {
            Ok(f) => Ok(serde_json::from_reader(f)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Journal::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn load(&mut self, path: &Path) {
        self.path = path.with_extension("history.json");
        match self.read() {
            Ok(j) => {
                self.journal = j;
                self.read_error = None
            }
            Err(e) => self.read_error = Some(format!("审阅记录无法读取，已暂停写入。{e}")),
        }
    }
    pub fn guard(&self) -> Result<fs::File> {
        ensure!(self.read_error.is_none(), "请先修复审阅记录");
        fs::create_dir_all(self.path.parent().context("缺少审阅目录")?)?;
        let f = fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.path.with_extension("lock"))?;
        f.try_lock().map_err(std::io::Error::from)?;
        ensure!(
            self.read()? == self.journal,
            "其他窗口已更新记录，请刷新意见清单"
        );
        Ok(f)
    }
    fn save(&mut self, j: Journal) -> Result<()> {
        atomic(&self.path, |f| Ok(serde_json::to_writer(f, &j)?))?;
        self.journal = j;
        Ok(())
    }
    pub fn change(&mut self, f: impl FnOnce(&mut Journal) -> Result<()>) -> Result<()> {
        let _lock = self.guard()?;
        let mut j = self.journal.clone();
        f(&mut j)?;
        self.save(j)
    }
    pub fn start(&mut self, n: PreviewNote) {
        self.input = text_editor::Content::with_text(&n.comment);
        self.focus = Some(n);
        self.panel = Panel::Edit;
        self.direct = false;
    }
    pub fn locked(&self, ws: &str, path: &str) -> Result<bool> {
        let key = local_key(ws, path)?;
        for l in &self.journal.locks {
            if l.quote.path == path || local_key(ws, &l.quote.path).is_ok_and(|k| k == key) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn check(&self, ws: &str, n: &PreviewNote) -> Result<()> {
        let key = local_key(ws, &n.quote.path)?;
        for l in &self.journal.locks {
            if l.quote.path != n.quote.path
                && local_key(ws, &l.quote.path).as_ref().ok() != Some(&key)
            {
                continue;
            }
            ensure!(
                l.quote.version == n.quote.version,
                "原稿已换版，请核对并解除旧锁定"
            );
            if reference_only(&n.quote.path) {
                match (&l.anchor, &n.anchor) {
                    (ReviewAnchor::Pdf { page: a, .. }, ReviewAnchor::Pdf { page: b, .. })
                        if a != b =>
                    {
                        continue;
                    }
                    (
                        ReviewAnchor::Cells { sheet: a, range: r },
                        ReviewAnchor::Cells { sheet: b, range: s },
                    ) => {
                        if a != b {
                            continue;
                        }
                        use excel_editor_engine::model::Range;
                        let (x, y) = (Range::parse(r).ok(), Range::parse(s).ok());
                        if let (Some(x), Some(y)) = (x, y)
                            && (x.end.row < y.start.row
                                || y.end.row < x.start.row
                                || x.end.col < y.start.col
                                || y.end.col < x.start.col)
                        {
                            continue;
                        }
                    }
                    _ => {}
                }
                anyhow::bail!("该页或单元格已锁定")
            }
            let raw = fs::read(&key)?;
            let body = plain(&n.quote.path, &raw)?;
            let a = span(&body, l)?;
            let b = span(&body, n)?;
            ensure!(a.end <= b.start || b.end <= a.start, "选区包含已锁定内容")
        }
        Ok(())
    }
    pub fn snapshot(&self, index: usize) -> Result<Vec<u8>> {
        let h = self.journal.history.get(index).context("版本不存在")?;
        let id = uuid::Uuid::parse_str(&h.snapshot)?;
        let data = fs::read(self.path.with_file_name(format!("{id}.original")))?;
        ensure!(compute_doc_version(&data) == h.before, "版本校验失败");
        Ok(data)
    }
    pub fn apply(
        &mut self,
        ws: &str,
        n: &PreviewNote,
        replacement: &str,
        undo: Option<usize>,
    ) -> Result<Revision> {
        use std::io::Write;
        let _lock = self.guard()?;
        let path = &n.quote.path;
        ensure!(!reference_only(path), "参考资料只保存审阅结论");
        let target = resolve_workspace_file_within_root(ws, &path.replace('\\', "/"))?;
        let key = local_key(ws, path)?;
        let raw = fs::read(&target)?;
        let before = compute_doc_version(&raw);
        ensure!(before == n.quote.version, "文件已换版，请刷新后重新核对");
        self.check(ws, n)?;
        let body = plain(path, &raw)?;
        let range = span(&body, n)?;
        let new = if body.contains("\r\n") {
            replacement.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            replacement.into()
        };
        ensure!(
            new != n.quote.text && !new.trim().is_empty() && !new.contains('\0'),
            "请填写有变化的修订稿"
        );
        let mut expected = body.clone();
        expected.replace_range(range.clone(), &new);
        let next = if let Some(i) = undo {
            let h = self.journal.history.get(i).context("版本不存在")?;
            ensure!(h.path == *path && h.after == before, "当前版本已变化");
            self.snapshot(i)?
        } else if path.to_ascii_lowercase().ends_with(".docx") {
            word_patch(&raw, range.clone(), &new)?
        } else {
            expected.clone().into_bytes()
        };
        ensure!(
            plain(path, &next)? == expected,
            "无法保持其他内容不变，已停止写入"
        );
        let after = compute_doc_version(&next);
        let id = uuid::Uuid::new_v4().to_string();
        atomic(&self.path.with_file_name(format!("{id}.original")), |f| {
            Ok(f.write_all(&raw)?)
        })?;
        let h = Revision {
            path: path.clone(),
            before,
            after,
            old: n.quote.text.clone(),
            new,
            start: range.start,
            snapshot: id,
            undo: undo.is_some(),
            note_id: n.id.clone(),
        };
        let mut j = self.journal.clone();
        for l in &mut j.locks {
            if local_key(ws, &l.quote.path).as_ref().ok() == Some(&key) {
                rebase(l, &body, &expected, &h)?;
            }
        }
        {
            for x in j
                .links
                .iter_mut()
                .flat_map(|(a, b)| [a, b])
                .chain(j.citations.iter_mut().map(|(n, _)| n))
            {
                if x.quote.path == *path && x.quote.version == h.before {
                    if span(&body, x).ok() == Some(range.clone()) {
                        x.quote.text = h.new.clone();
                        set_position(x, &expected, h.start, &h.after);
                    } else {
                        let _ = rebase(x, &body, &expected, &h);
                    }
                }
            }
        }
        j.history.push(h.clone());
        let previous = self.journal.clone();
        self.save(j)?;
        let result = atomic(&target, |f| {
            let permissions = fs::metadata(&target)?.permissions();
            ensure!(!permissions.readonly(), "文件只读");
            f.write_all(&next)?;
            f.set_permissions(permissions)?;
            ensure!(fs::read(&target)? == raw, "原稿已变化，取消写入");
            Ok(())
        });
        if let Err(e) = result {
            self.save(previous)?;
            return Err(e);
        }
        Ok(h)
    }
}
pub fn plain(path: &str, raw: &[u8]) -> Result<String> {
    if path.to_ascii_lowercase().ends_with(".docx") {
        crate::app::update_preview::quote::word_text(raw).map_err(anyhow::Error::msg)
    } else {
        Ok(std::str::from_utf8(raw)?.to_owned())
    }
}
fn word_patch(raw: &[u8], range: Range<usize>, value: &str) -> Result<Vec<u8>> {
    use rust_docx::{ooxml, ops};
    let mut doc = ooxml::parse(raw)?;
    let mut base = 0;
    for b in &mut doc.blocks {
        let len = crate::app::update_preview::quote::block_text(b).len();
        if base <= range.start && range.end <= base + len {
            let runs = b.runs_mut().context("当前仅支持 Word 正文段落修改")?;
            ensure!(ops::text(runs).len() == len, "段落结构有变化");
            for r in runs {
                let end = base + r.text.len();
                if base < range.end && end > range.start {
                    let a = range.start.saturating_sub(base);
                    let b = range.end.min(end) - base;
                    r.text
                        .replace_range(a..b, if base <= range.start { value } else { "" });
                }
                base = end;
            }
            return Ok(ooxml::export(&doc)?);
        }
        base += len + 1;
    }
    anyhow::bail!("请在同一个 Word 正文段落中划选")
}
pub fn span(body: &str, n: &PreviewNote) -> Result<Range<usize>> {
    let q = &n.quote.text;
    ensure!(!q.is_empty(), "空选区");
    let start = match n.anchor {
        ReviewAnchor::Exact { start, .. } => start,
        ReviewAnchor::Lines { first, last } => {
            let base = body
                .split_inclusive('\n')
                .take(first.saturating_sub(1))
                .map(str::len)
                .sum::<usize>();
            let end = body
                .split_inclusive('\n')
                .take(last)
                .map(str::len)
                .sum::<usize>();
            let s = body.get(base..end).context("行号失效")?;
            ensure!(s.matches(q).count() == 1, "同一行有多处匹配，请重新划选");
            base + s.find(q).unwrap()
        }
        ReviewAnchor::Block { block, offset } => {
            let word = n.quote.path.to_ascii_lowercase().ends_with(".docx");
            let line = body
                .lines()
                .filter(|l| !l.trim().is_empty())
                .nth(block.saturating_sub(1));
            let matches: Vec<_> = body.match_indices(q).take(2).collect();
            if !word && matches.len() == 1 {
                matches[0].0
            } else {
                let line = line.context("无法定位段落，请在源码中重新划选")?;
                if !word {
                    let blocks = crate::markdown_view::parse_markdown_blocks(body);
                    ensure!(
                        blocks.len() == body.lines().filter(|l| !l.trim().is_empty()).count()
                            && blocks.iter().all(|b| matches!(
                                b,
                                crate::markdown_view::MdBlock::Heading { .. }
                                    | crate::markdown_view::MdBlock::Paragraph(_)
                            )),
                        "有重复文本，请切换源码划选"
                    );
                }
                let pos = line.as_ptr() as usize - body.as_ptr() as usize;
                if !word && line.matches(q).count() == 1 {
                    pos + line.find(q).unwrap()
                } else {
                    pos.checked_add(offset).context("段落位置无效")?
                }
            }
        }
        _ => anyhow::bail!("参考资料无法直接修改"),
    };
    let end = start.checked_add(q.len()).context("选区无效")?;
    ensure!(
        body.get(start..end) == Some(q),
        "选文无法与原稿精确对应，请重新划选"
    );
    Ok(start..end)
}
pub fn set_position(n: &mut PreviewNote, body: &str, start: usize, version: &str) {
    n.quote.version = version.into();
    if n.quote.path.to_ascii_lowercase().ends_with(".docx") {
        let pre = &body[..start];
        let offset = pre.rsplit('\n').next().unwrap_or_default().len();
        let block = body[..start - offset]
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count()
            + 1;
        n.anchor = ReviewAnchor::Block { block, offset };
        n.quote.location = format!("预览第 {block} 段");
    } else {
        let first = body[..start].matches('\n').count() + 1;
        let last = first + n.quote.text.matches('\n').count();
        n.anchor = ReviewAnchor::Exact { first, last, start };
        n.quote.location = format!("第 {first} 行");
    }
}
pub fn rebase(n: &mut PreviewNote, old: &str, next: &str, h: &Revision) -> Result<()> {
    ensure!(n.quote.version == h.before, "原稿已变化");
    let r = span(old, n)?;
    let start = if r.end <= h.start {
        r.start
    } else if r.start >= h.start + h.old.len() {
        r.start - h.old.len() + h.new.len()
    } else {
        anyhow::bail!("选区重叠，请重新核对")
    };
    ensure!(
        next.get(start..start + n.quote.text.len()) == Some(&n.quote.text),
        "选区发生变化"
    );
    set_position(n, next, start, &h.after);
    Ok(())
}
