use crate::{QuickAgentApp, kernel::*, state::*};
use Work::*;
use anyhow::{Context, Result, ensure};
use iced::{
    Task,
    widget::{operation, text_editor},
};
use std::fs;

fn message(w: Work) -> Message {
    Message::PreviewReview(NoteAction::Work(w))
}
pub(super) fn checked(ws: &str, n: &PreviewNote) -> Result<Vec<u8>> {
    let bytes = fs::read(resolve_workspace_file_within_root(
        ws,
        &n.quote.path.replace('\\', "/"),
    )?)?;
    ensure!(
        compute_doc_version(&bytes) == n.quote.version,
        "文件已变化，请刷新后重新划选"
    );
    Ok(bytes)
}
impl QuickAgentApp {
    pub(super) fn sync_project(&mut self, ws: String) -> Task<Message> {
        let job = uuid::Uuid::new_v4().to_string();
        self.state.preview_review.ensure(&ws).desk.project_job = job.clone();
        Task::perform(
            async move {
                let path = ws.clone();
                let result = tokio::task::spawn_blocking(move || ProjectReview::read(&path))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map(Box::new).map_err(|e| e.to_string()));
                message(ProjectLoaded(ws, job, result))
            },
            |m| m,
        )
    }
    pub(super) fn review_work(&mut self, w: Work) -> Task<Message> {
        match self.run_review(w) {
            Ok(t) => t,
            Err(e) => self.notify_toast(format!("{e}"), true),
        }
    }
    fn run_review(&mut self, w: Work) -> Result<Task<Message>> {
        let ws = self.state.active_workspace();
        let owner = self.state.main_draft_key();
        let path = self.state.active_preview_tab().map(|t| t.path.clone());
        let b = self.state.preview_review.ensure(&ws);
        if matches!(w, Accept(_) | Generate(_) | Undo) {
            b.verify_notes()?;
        }
        let d = &mut b.desk;
        match w {
            ArchiveHome => {
                d.panel = Panel::Archive;
                d.ledger_query.clear();
                d.filing.limit = 50;
                if d.filing.job.is_empty() {
                    d.filing.data =
                        quickagent_bridge::engineering::archive::load(std::path::Path::new(&ws))?;
                }
            }
            ScanFolder => {
                return Ok(Task::perform(
                    async move {
                        let selected = tokio::task::spawn_blocking(|| {
                            pick_local_folder_dialog_with_title("选择当前项目内的工程资料目录")
                        })
                        .await
                        .ok()
                        .flatten();
                        message(Scan(ws, selected))
                    },
                    |m| m,
                ));
            }
            Scan(root, folder) => {
                let Some(folder) = folder else {
                    return Ok(Task::none());
                };
                ensure!(
                    ws == root && d.filing.job.is_empty(),
                    "项目已切换或正在建档"
                );
                let job = uuid::Uuid::new_v4().to_string();
                let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                d.filing.job = job.clone();
                d.filing.stop = Some(cancel.clone());
                d.filing.status = "正在读取项目资料…".into();
                return Ok(Task::perform(
                    async move {
                        let path = ws.clone();
                        let data = tokio::task::spawn_blocking(move || {
                            file_project(&path, &folder, &cancel)
                        })
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r.map(Box::new).map_err(|e| e.to_string()));
                        message(Scanned(ws, job, data))
                    },
                    |m| m,
                ));
            }
            Scanned(root, job, result) => {
                let target = &mut self.state.preview_review.ensure(&root).desk;
                if target.filing.job == job {
                    let f = &mut target.filing;
                    f.job.clear();
                    f.stop = None;
                    match result {
                        Ok(a) => {
                            f.data = *a;
                            f.limit = 50;
                            f.mode = if f.data.links.is_empty() { 2 } else { 0 };
                            f.status = if f.data.files.is_empty() {
                                "目录内没有可建档资料".into()
                            } else {
                                "建档完成".into()
                            };
                            if target.panel == Panel::Archive {
                                target.ledger_query.clear();
                            }
                        }
                        Err(e) => f.status = e,
                    }
                }
            }
            CancelScan => {
                if let Some(c) = &d.filing.stop {
                    c.store(true, std::sync::atomic::Ordering::Relaxed);
                    d.filing.status = "正在取消…".into();
                }
            }
            ArchiveTab(i) => {
                d.filing.mode = i;
                d.filing.limit = 50;
            }
            ArchiveMore => d.filing.limit += 50,
            ArchiveOpen(i, hash) => {
                let f = d.filing.data.files.get(i).context("档案已变化")?;
                let root = std::path::Path::new(&ws);
                let file = quickagent_bridge::engineering::resolve(root, &f.path)?;
                ensure!(
                    file.metadata()?.len() <= 64 * 1024 * 1024
                        && f.sha256 == hash
                        && quickagent_bridge::engineering::digest(&fs::read(file)?) == hash,
                    "资料已换版，请重新建档"
                );
                let path = f.path.clone();
                return Ok(self.update(Message::PreviewFile(path)));
            }
            Ledger => {
                d.panel = Panel::Ledger;
                d.ledger_query.clear();
                return Ok(self.sync_project(ws));
            }
            LedgerQuery(q) => d.ledger_query = q,
            ProjectLoaded(root, job, result) => {
                if root == ws && d.project_job == job {
                    d.project_job.clear();
                    if let Err(e) = result
                        .map_err(anyhow::Error::msg)
                        .and_then(|r| b.import_project(*r))
                    {
                        b.desk.project = ProjectReview::default();
                        b.error = Some(format!("工程台账同步失败。{e}"));
                    }
                }
            }
            Start => {
                ensure!(b.draft.is_none(), "请先保存当前批注");
                let s = self
                    .state
                    .preview_selection
                    .take()
                    .context("请先划选内容")?;
                ensure!(path.as_ref() == Some(&s.quote.path), "请重新划选");
                d.start(ref_note(s.quote, s.anchor));
                b.located = None;
                crate::widgets::clear_preview_highlight();
                return Ok(operation::focus("revision-text"));
            }
            Input(a) => d.input.perform(a),
            Direct => {
                d.direct = !d.direct;
                d.input = text_editor::Content::new();
                return Ok(operation::focus("revision-text"));
            }
            Close => {
                d.panel = Panel::Closed;
                d.inspect = None;
            }
            Source(i) => {
                let s = self.state.composer_quotes.get(i).context("引用已移除")?;
                return self
                    .run_review(Jump(Box::new(ref_note(s.quote.clone(), s.anchor.clone()))));
            }
            Jump(n) => {
                let id = n.id.clone();
                b.transient = Some(*n);
                d.panel = Panel::Closed;
                return Ok(self.update(Message::PreviewReview(NoteAction::Locate(id))));
            }
            Lock => {
                let n = d.focus.clone().context("请先选择原文")?;
                let bytes = checked(&ws, &n)?;
                if !reference_only(&n.quote.path) {
                    span(&plain(&n.quote.path, &bytes)?, &n)?;
                }
                d.check(&ws, &n)?;
                d.change(|j| {
                    j.locks.push(n);
                    Ok(())
                })?;
                d.panel = Panel::History;
            }
            Unlock(i) => d.change(|j| {
                ensure!(i < j.locks.len(), "锁定不存在");
                j.locks.remove(i);
                Ok(())
            })?,
            History => {
                d.panel = Panel::History;
                d.inspect = None;
            }
            Inspect(i) => {
                d.inspect = Some(i);
                d.viewing = plain(
                    &d.journal.history.get(i).context("版本不存在")?.path,
                    &d.snapshot(i)?,
                )?;
            }
            Rag(action) => return self.rag_action(action),
            Link => return self.rag_action(RagAction::List(None)),
            Bind(i) => {
                let s = self.state.composer_quotes.get(i).context("引用已移除")?;
                let a = d.focus.clone().context("请先选择原文")?;
                let source = ref_note(s.quote.clone(), s.anchor.clone());
                checked(&ws, &a)?;
                checked(&ws, &source)?;
                ensure!(
                    a.quote != source.quote || a.anchor != source.anchor,
                    "请选择另一处资料"
                );
                d.change(|j| {
                    ensure!(
                        !j.links.iter().any(|(x, y)| x.quote == a.quote
                            && x.anchor == a.anchor
                            && y.quote == source.quote
                            && y.anchor == source.anchor),
                        "已经关联"
                    );
                    j.links.push((a, source));
                    Ok(())
                })?;
            }
            Unbind(i) => d.change(|j| {
                ensure!(i < j.links.len(), "关联不存在");
                j.links.remove(i);
                Ok(())
            })?,
            Query(q) => d.query = q,
            Find => {
                if d.panel != Panel::Find {
                    let n = d.focus.as_ref().context("请先选择原文")?;
                    d.query = n.quote.text.clone();
                    if let ReviewAnchor::Cells { sheet, range } = &n.anchor
                        && let Some(cell) = self
                            .state
                            .open_preview_tabs
                            .iter()
                            .filter(|t| t.workspace == ws && t.path == n.quote.path)
                            .find_map(|t| match &t.office {
                                Some(OfficePreview::Excel(x)) => x
                                    .sheets
                                    .iter()
                                    .find(|s| s.name == *sheet)?
                                    .cells
                                    .get(range.split(':').next()?),
                                _ => None,
                            })
                    {
                        d.query = cell.display.clone();
                    }
                }
                let q = d.query.trim().to_string();
                ensure!(!q.is_empty(), "请输入查找内容");
                d.panel = Panel::Find;
                d.hits.clear();
                d.status = "查找中…".into();
                let id = uuid::Uuid::new_v4().to_string();
                d.search_job = id.clone();
                let docs: Vec<_> = self
                    .state
                    .open_preview_tabs
                    .iter()
                    .filter(|t| t.workspace == ws && !t.dirty && !t.loading && t.error.is_none())
                    .filter_map(|t| Some((t.doc.clone()?, t.office.clone())))
                    .collect();
                return Ok(Task::perform(
                    async move {
                        let (hits, status) = tokio::task::spawn_blocking(move || search(docs, &q))
                            .await
                            .unwrap_or_else(|_| (vec![], "查找中断".into()));
                        message(Found(ws, id, hits, status))
                    },
                    |m| m,
                ));
            }
            Found(root, id, hits, status) => {
                let desk = &mut self.state.preview_review.ensure(&root).desk;
                if desk.search_job == id {
                    desk.hits = hits;
                    desk.status = status
                }
            }
            Show => {
                d.owner = Some(owner);
                d.folded = false;
            }
            Fold => d.folded = true,
            Edit(id) => {
                let n = b
                    .notes
                    .iter()
                    .find(|n| n.id == id)
                    .cloned()
                    .context("原批注不存在")?;
                ensure!(!check_only(&n), "此项需要人工复核，不能直接改稿");
                d.start(n);
                return Ok(operation::focus("revision-text"));
            }
            Propose | Generate(_) => {
                let batch = matches!(w, Generate(true));
                ensure!(
                    !d.proposals.iter().any(|s| s.pending),
                    "请先等本轮建议生成完毕"
                );
                let mut notes: Vec<_> = if batch {
                    b.notes
                        .iter()
                        .filter(|n| !n.done && !check_only(n))
                        .cloned()
                        .collect()
                } else {
                    let mut n = d.focus.clone().context("请重新划选")?;
                    if !d.direct {
                        n.comment = d.input.text();
                    }
                    vec![n]
                };
                ensure!(!notes.is_empty(), "没有待处理意见");
                ensure!(
                    batch || !d.input.text().trim().is_empty(),
                    "请填写修改内容或要求"
                );
                let manual = matches!(w, Propose);
                if !manual {
                    ensure!(
                        self.state.client.is_some(),
                        "本地内核未连接，请先手动填写改稿"
                    );
                }
                let job = uuid::Uuid::new_v4().to_string();
                d.job = job.clone();
                let mut calls = vec![];
                for n in notes.drain(..) {
                    let mut item = Suggestion {
                        citations: vec![],
                        original_comment: b
                            .notes
                            .iter()
                            .find(|x| x.id == n.id)
                            .map(|x| x.comment.clone()),
                        references: vec![],
                        note: n.clone(),
                        replacement: None,
                        reason: String::new(),
                        pending: false,
                    };
                    let validation = checked(&ws, &n).and_then(|bytes| {
                        verify_change(&ws, &n)?;
                        let body = if reference_only(&n.quote.path) {
                            None
                        } else {
                            Some(plain(&n.quote.path, &bytes)?)
                        };
                        item.citations = d.cited(&n, body.as_deref());
                        d.check(&ws, &n)?;
                        if !reference_only(&n.quote.path) {
                            span(&plain(&n.quote.path, &bytes)?, &n)?;
                        }
                        Ok(())
                    });
                    if let Err(e) = validation {
                        item.reason = e.to_string();
                    } else if manual {
                        let value = d.input.text();
                        ensure!(value != n.quote.text, "改稿与原文相同");
                        item.replacement = Some(value);
                        item.reason = "手动修改".into()
                    } else {
                        let body = if reference_only(&n.quote.path) {
                            None
                        } else {
                            Some(plain(&n.quote.path, &checked(&ws, &n)?)?)
                        };
                        item.references = d
                            .linked(&n, body.as_deref())
                            .iter()
                            .map(|&i| d.journal.links[i].1.clone())
                            .collect();
                        let refs: Vec<_> = item.references.iter().map(|s| &s.quote).collect();
                        let evidence: Vec<_> = item
                            .citations
                            .iter()
                            .filter(|c| !c.review)
                            .map(|c| c.excerpt())
                            .collect();
                        let input=serde_json::json!({"原文":n.quote.text,"位置":n.quote.location,"意见":n.comment,"参考摘录":refs,"知识库摘录":evidence}).to_string();
                        if item.references.iter().any(|r| checked(&ws, r).is_err()) {
                            item.reason = "关联的依据已换版，请核对后重新关联".into();
                        } else {
                            item.pending = true;
                            calls.push((n.id.clone(), input, item.citations.clone()));
                        }
                    }
                    d.proposals.retain(|s| s.note.id != n.id);
                    d.proposals.push(item);
                }
                d.panel = Panel::Closed;
                d.owner = Some(owner);
                d.folded = false;
                if path.is_some() {
                    self.state.inspector_tab = InspectorTab::Preview;
                }
                if calls.is_empty() {
                    return Ok(Task::none());
                }
                let client = self.state.client.clone().unwrap();
                let task = self
                    .state
                    .active_task_id
                    .clone()
                    .unwrap_or_else(|| "preview-review".into());
                let (task, handle) = Task::run(
                    iced::stream::channel(1, async move |mut sender| {
                        use iced::futures::SinkExt;
                        for (id, input, citations) in calls {
                            if !citations.is_empty() {
                                let ok = tokio::task::spawn_blocking(move || {
                                    citations.iter().all(|h| {
                                        !h.review
                                            && h.current(&configured()).is_ok_and(|v| !v.changed)
                                    })
                                })
                                .await
                                .unwrap_or(false);
                                if !ok {
                                    if sender
                                            .send(Reply(
                                                ws.clone(),
                                                job.clone(),
                                                id,
                                                Err("知识库依据有变化或无法核实，请定位原文核对"
                                                    .into()),
                                            ))
                                            .await
                                            .is_err()
                                        {
                                            break;
                                        }
                                    continue;
                                }
                            }
                            let answer = tokio::time::timeout(
                                std::time::Duration::from_secs(120),
                                client.suggest_revision(&task, input),
                            )
                            .await
                            .map_err(|_| "生成超时，请重试".to_owned())
                            .and_then(|r| r.map_err(|e| format!("生成失败，{e}")));
                            if sender
                                .send(Reply(ws.clone(), job.clone(), id, answer))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                    }),
                    message,
                )
                .abortable();
                d.cancel = Some(handle);
                return Ok(task);
            }
            Stop => {
                if let Some(handle) = d.cancel.take() {
                    handle.abort();
                }
                d.job.clear();
                for s in &mut d.proposals {
                    if s.pending {
                        s.receive(Err("已取消".into()))
                    }
                }
            }
            Reply(root, job, id, result) => {
                let desk = &mut self.state.preview_review.ensure(&root).desk;
                if desk.job == job
                    && let Some(s) = desk
                        .proposals
                        .iter_mut()
                        .find(|p| p.note.id == id && p.pending)
                {
                    s.receive(result);
                }
            }
            Reject(id) => {
                d.proposals.retain(|s| s.note.id != id);
                if b.located.as_ref() == Some(&id) {
                    b.located = None;
                    b.transient = None;
                    crate::widgets::clear_preview_highlight();
                    self.state.preview_selection = None;
                    if let Some(tab) = self.state.active_preview_tab_mut() {
                        tab.highlight_lines = None;
                    }
                }
            }
            Accept(_) | Undo => {
                let (n, value, undo) = match w {
                    Accept(id) => {
                        let s = d
                            .proposals
                            .iter()
                            .find(|s| s.note.id == id)
                            .context("建议已失效")?;
                        let n = s.note.clone();
                        verify_change(&ws, &n)?;
                        ensure!(
                            s.references.iter().all(|r| checked(&ws, r).is_ok()),
                            "引用的依据已换版，请重新核对"
                        );
                        ensure!(
                            s.original_comment.as_ref()
                                == b.notes.iter().find(|x| x.id == id).map(|x| &x.comment),
                            "原意见已更新，请重新生成"
                        );
                        if let Some(current) = b.notes.iter().find(|x| x.id == id) {
                            ensure!(
                                !current.done
                                    && current.quote == n.quote
                                    && current.anchor == n.anchor,
                                "批注已变化，请重新生成"
                            );
                        }
                        (n, s.replacement.clone().context("没有可接受的改稿")?, None)
                    }
                    _ => {
                        let (i, h) = d
                            .journal
                            .history
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(_, h)| path.as_ref() == Some(&h.path))
                            .context("没有可撤销的修改")?;
                        let mut n = ref_note(
                            PreviewQuote {
                                path: h.path.clone(),
                                text: h.new.clone(),
                                location: "上一次修改".into(),
                                version: h.after.clone(),
                            },
                            ReviewAnchor::Exact {
                                first: 1,
                                last: 1,
                                start: h.start,
                            },
                        );
                        n.id = h.note_id.clone();
                        (n, h.old.clone(), Some(i))
                    }
                };
                let path = n.quote.path.clone();
                ensure!(
                    !self
                        .state
                        .open_preview_tabs
                        .iter()
                        .any(|t| t.workspace == ws
                            && t.path == path
                            && (t.dirty || t.loading || t.saving)),
                    "请先完成当前文件的保存或加载"
                );
                let mut notes = b.notes.clone();
                let linked = notes.iter_mut().find(|x| x.id == n.id);
                if let Some(x) = linked {
                    x.done = undo.is_none();
                }
                if reference_only(&path) {
                    checked(&ws, &n)?;
                    d.check(&ws, &n)?;
                    d.change(|j| {
                        j.decisions.push((n.clone(), value));
                        Ok(())
                    })?;
                } else {
                    let original = plain(&path, &checked(&ws, &n)?)?;
                    let h = d.apply(&ws, &n, &value, undo)?;
                    let mut next = original.clone();
                    next.replace_range(h.start..h.start + h.old.len(), &h.new);
                    for x in notes
                        .iter_mut()
                        .chain(d.proposals.iter_mut().map(|s| &mut s.note))
                    {
                        if x.quote.path == path && x.quote.version == h.before {
                            if x.id == n.id && undo.is_some() {
                                x.quote.text = h.new.clone();
                                set_position(x, &next, h.start, &h.after);
                            } else {
                                let _ = rebase(x, &original, &next, &h);
                            }
                        } else if undo.is_some() && x.id == n.id && x.quote.version == h.after {
                            set_position(x, &next, h.start, &h.after);
                        }
                    }
                    for t in self
                        .state
                        .open_preview_tabs
                        .iter_mut()
                        .filter(|t| t.workspace == ws && t.path == path)
                    {
                        if let Some(doc) = &mut t.doc {
                            doc.text = next.clone();
                            doc.version = h.after.clone();
                            doc.bytes = fs::metadata(resolve_workspace_file_within_root(
                                &ws, &path,
                            )?)?
                            .len() as usize;
                            t.editor = text_editor::Content::with_text(&next);
                            t.highlight_lines = None;
                            t.editor_columns = Self::preview_columns(&next);
                        }
                    }
                }
                d.proposals.retain(|s| s.note.id != n.id);
                d.inspect = None;
                b.located = None;
                if notes != b.notes
                    && let Err(e) = b.persist(notes)
                {
                    b.error = Some(format!("已保存改稿，意见状态需核对。{e}"));
                }
                self.state.preview_selection = None;
                crate::widgets::clear_preview_highlight();
                return Ok(self.notify_toast(
                    if undo.is_some() {
                        "已撤销上次修订"
                    } else if reference_only(&path) {
                        "已保存审阅结论，原资料未改动"
                    } else {
                        "已接受修订，原稿已存入历史版本"
                    },
                    false,
                ));
            }
        }
        Ok(Task::none())
    }
}
fn search(docs: Vec<(WorkspaceDoc, Option<OfficePreview>)>, q: &str) -> (Vec<PreviewNote>, String) {
    let mut hits = vec![];
    let mut skipped = 0;
    let count = docs.len();
    for (doc, office) in docs {
        let mut add = |location: String, anchor: ReviewAnchor, detail: String| {
            if hits.len() < 500 {
                let mut n = ref_note(
                    PreviewQuote {
                        path: doc.path.clone(),
                        version: doc.version.clone(),
                        location,
                        text: q.into(),
                    },
                    anchor,
                );
                n.comment = detail;
                hits.push(n)
            }
        };
        if doc.truncated || doc.binary {
            skipped += 1;
        }
        match office {
            Some(OfficePreview::Pdf { doc, count, .. }) => {
                for page in 1..=count {
                    let Ok(body) = pdf_page(&doc, page) else {
                        skipped += 1;
                        continue;
                    };
                    for (i, l) in body.lines().filter(|l| !l.trim().is_empty()).enumerate() {
                        for (offset, _) in l.match_indices(q) {
                            add(
                                format!("第 {page} 页"),
                                ReviewAnchor::Pdf {
                                    page,
                                    block: i + 1,
                                    offset,
                                },
                                l.into(),
                            )
                        }
                    }
                }
            }
            Some(OfficePreview::Excel(data)) => {
                for s in data.sheets.iter() {
                    for (addr, cell) in &s.cells {
                        let value = cell.formula.as_ref().map_or_else(
                            || cell.display.clone(),
                            |f| format!("{}  ={f}", cell.display),
                        );
                        if value.contains(q) {
                            add(
                                format!("{}!{addr}", s.name),
                                ReviewAnchor::Cells {
                                    sheet: s.name.clone(),
                                    range: addr.clone(),
                                },
                                value,
                            )
                        }
                    }
                }
            }
            None => {
                for (i, _) in doc.text.match_indices(q) {
                    let mut n = ref_note(
                        PreviewQuote {
                            path: doc.path.clone(),
                            version: doc.version.clone(),
                            location: String::new(),
                            text: q.into(),
                        },
                        ReviewAnchor::Lines { first: 1, last: 1 },
                    );
                    set_position(&mut n, &doc.text, i, &doc.version);
                    let start = doc.text[..i].rfind('\n').map_or(0, |i| i + 1);
                    add(
                        n.quote.location,
                        n.anchor,
                        doc.text[start..].lines().next().unwrap_or_default().into(),
                    )
                }
            }
        }
    }
    let status = format!(
        "已打开的 {count} 份原稿 · {} 处{}{}",
        hits.len(),
        if hits.len() == 500 {
            "（仅前 500 处）"
        } else {
            ""
        },
        if skipped > 0 {
            " · 部分页或文件无法完整检索"
        } else {
            ""
        }
    );
    (hits, status)
}
