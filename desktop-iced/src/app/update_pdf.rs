//! Embedded in-window PDF Studio (`.pdf`) update handlers, powered by `rust_pdf`.

use crate::QuickAgentApp;
use crate::kernel::{open_path_in_os, strip_verbatim_prefix};
use crate::state::*;
use iced::widget::image;
use iced::{Task, clipboard};
use rust_pdf::transform::{self, PageOp};
use std::path::{Path, PathBuf};

fn scan_workspace_pdf_files(root: &str) -> Vec<PdfFileEntry> {
    let root_path = Path::new(root);
    if !root_path.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let walker = ignore::WalkBuilder::new(root_path)
        .hidden(false)
        .git_ignore(true)
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                ".git" | "target" | "node_modules" | "dist" | ".venv" | "__pycache__" | "bundled_plugins"
            )
        })
        .max_depth(Some(6))
        .build();

    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "pdf"
            && let Ok(rel) = path.strip_prefix(root_path)
        {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("document.pdf")
                .to_owned();
            let rel_path = rel.to_string_lossy().replace('\\', "/");
            let abs_path = strip_verbatim_prefix(&path.to_string_lossy()).replace('\\', "/");
            out.push(PdfFileEntry {
                name,
                rel_path,
                abs_path,
            });
        }
        if out.len() >= 160 {
            break;
        }
    }
    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    out
}

fn resolve_pdf_path(ws: &str, raw: &str) -> PathBuf {
    let clean = strip_verbatim_prefix(raw.trim());
    let p = Path::new(&clean);
    if p.is_absolute() || ws.trim().is_empty() {
        p.to_path_buf()
    } else {
        Path::new(ws).join(p)
    }
}

fn atomic_write_pdf(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let tmp = path.with_extension(format!("pdf.tmp.{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("写入临时文件失败：{e}"))?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(path, bytes).map_err(|e| format!("保存失败（{err} / {e}）"))?;
    }
    Ok(())
}

impl QuickAgentApp {
    fn schedule_pdf_page_render(&self, pages_to_render: Vec<u32>, dpi: u32, is_thumb: bool) -> Task<Message> {
        if pages_to_render.is_empty() || self.state.pdf_studio.pdf_bytes.is_empty() {
            return Task::none();
        }
        let bytes = self.state.pdf_studio.pdf_bytes.clone();
        let rev = self.state.pdf_studio.revision;
        Task::perform(
            async move {
                let res = tokio::task::spawn_blocking(move || {
                    rust_pdf::render::pages(&bytes, &pages_to_render, dpi)
                        .map_err(|e| format!("{e}"))
                })
                .await
                .unwrap_or_else(|e| Err(format!("{e}")));
                Message::Pdf(PdfMessage::PagesRendered(rev, res, is_thumb))
            },
            |m| m,
        )
    }

    fn reload_mutated_pdf(&mut self, new_bytes: Vec<u8>, notice: String) -> Task<Message> {
        let path = self.state.pdf_studio.file_path.clone();
        match inspect_pdf_bytes(path, new_bytes, false) {
            Ok(payload) => {
                self.state.pdf_studio.apply_loaded(payload, true);
                self.state.pdf_studio.dirty = true;
                self.state.pdf_studio.notice = Some(notice);
                let cur = self.state.pdf_studio.current_page as u32;
                let total = self.state.pdf_studio.pages.len() as u32;
                let batch: Vec<u32> = [cur, (cur + 1).min(total)]
                    .into_iter()
                    .filter(|&p| p >= 1 && p <= total)
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
                self.schedule_pdf_page_render(batch, 130, false)
            }
            Err(err) => {
                self.state.pdf_studio.error = Some(err);
                Task::none()
            }
        }
    }

    pub(super) fn update_pdf(&mut self, msg: PdfMessage) -> Task<Message> {
        use PdfMessage::*;
        match msg {
            Enter(opt_path) => {
                self.state.active_dock = ActiveDock::Pdf;
                self.state.pdf_studio.error = None;
                self.state.pdf_studio.notice = None;
                let mut batch = vec![self.update(Message::Pdf(RefreshFiles))];
                if let Some(path) = opt_path.filter(|p| !p.trim().is_empty()) {
                    batch.push(self.update(Message::Pdf(OpenFile(path))));
                } else if self
                    .state
                    .pdf_studio
                    .current_page_data()
                    .is_some_and(|p| p.image_handle.is_none())
                {
                    let total = self.state.pdf_studio.pages.len().min(3) as u32;
                    let pages: Vec<u32> = (1..=total).collect();
                    batch.push(self.schedule_pdf_page_render(pages, 130, false));
                }
                Task::batch(batch)
            }
            RefreshFiles => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || scan_workspace_pdf_files(&ws))
                            .await
                            .unwrap_or_default()
                    },
                    |files| Message::Pdf(FilesLoaded(files)),
                )
            }
            FilesLoaded(files) => {
                self.state.pdf_studio.files = files;
                Task::none()
            }
            OpenFile(raw_path) => {
                let ws = self.state.active_workspace();
                let resolved = resolve_pdf_path(&ws, &raw_path);
                let display = strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                self.state.pdf_studio.loading = true;
                self.state.pdf_studio.error = None;
                self.state.pdf_studio.notice = None;
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            let bytes = std::fs::read(&resolved)
                                .map_err(|e| format!("读取 PDF 失败：{e}"))?;
                            inspect_pdf_bytes(Some(display), bytes, true)
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("任务异常：{e}")));
                        Message::Pdf(DocumentLoaded(res))
                    },
                    |m| m,
                )
            }
            LoadSample => {
                self.state.pdf_studio.loading = true;
                self.state.pdf_studio.error = None;
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            let bytes = rust_pdf::sample::generate()
                                .map_err(|e| format!("生成示例 PDF 失败：{e}"))?;
                            inspect_pdf_bytes(None, bytes, true)
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("任务异常：{e}")));
                        Message::Pdf(DocumentLoaded(res))
                    },
                    |m| m,
                )
            }
            DocumentLoaded(Ok(payload)) => {
                let page_count = payload.pages.len();
                self.state.pdf_studio.current_page = 1;
                self.state.pdf_studio.apply_loaded(payload, false);
                self.state.pdf_studio.notice = Some(format!("已加载 PDF（共 {page_count} 页）"));
                Task::none()
            }
            DocumentLoaded(Err(err)) => {
                self.state.pdf_studio.loading = false;
                self.state.pdf_studio.error = Some(err);
                Task::none()
            }
            PagesRendered(rev, Ok(rendered), is_thumb) => {
                if rev != self.state.pdf_studio.revision {
                    return Task::none();
                }
                for (pno, png) in rendered {
                    if let Some(slot) = self
                        .state
                        .pdf_studio
                        .pages
                        .get_mut(pno.saturating_sub(1) as usize)
                    {
                        let handle = image::Handle::from_bytes(png);
                        if is_thumb {
                            slot.thumb_handle = Some(handle);
                        } else {
                            slot.image_handle = Some(handle.clone());
                            if slot.thumb_handle.is_none() {
                                slot.thumb_handle = Some(handle);
                            }
                        }
                    }
                }
                self.state.pdf_studio.render_fallback_reason = None;
                Task::none()
            }
            PagesRendered(rev, Err(err), _) => {
                if rev == self.state.pdf_studio.revision {
                    self.state.pdf_studio.render_fallback_reason =
                        Some(format!("文本阅读模式（位图渲染不可用：{err}）"));
                }
                Task::none()
            }
            ToggleSidebar => {
                self.state.pdf_studio.sidebar_open = !self.state.pdf_studio.sidebar_open;
                Task::none()
            }
            SetNavTab(tab) => {
                self.state.pdf_studio.nav_tab = tab;
                Task::none()
            }
            ToggleInspector => {
                self.state.pdf_studio.inspector_open = !self.state.pdf_studio.inspector_open;
                Task::none()
            }
            SetInspectorTab(tab) => {
                self.state.pdf_studio.inspector_tab = tab;
                Task::none()
            }
            FileSearchChanged(q) => {
                self.state.pdf_studio.file_search = q;
                Task::none()
            }
            GoToPage(page) => {
                let total = self.state.pdf_studio.pages.len().max(1);
                let target = page.clamp(1, total);
                self.state.pdf_studio.current_page = target;
                self.state.pdf_studio.page_input = target.to_string();
                let need_render = self
                    .state
                    .pdf_studio
                    .current_page_data()
                    .is_some_and(|p| p.image_handle.is_none());
                if need_render {
                    let mut batch = vec![target as u32];
                    if target < total
                        && self
                            .state
                            .pdf_studio
                            .pages
                            .get(target)
                            .is_some_and(|p| p.image_handle.is_none())
                    {
                        batch.push((target + 1) as u32);
                    }
                    return self.schedule_pdf_page_render(batch, 130, false);
                }
                Task::none()
            }
            PrevPage => {
                let cur = self.state.pdf_studio.current_page;
                if cur > 1 {
                    return self.update(Message::Pdf(GoToPage(cur - 1)));
                }
                Task::none()
            }
            NextPage => {
                let cur = self.state.pdf_studio.current_page;
                let total = self.state.pdf_studio.pages.len();
                if cur < total {
                    return self.update(Message::Pdf(GoToPage(cur + 1)));
                }
                Task::none()
            }
            PageInputChanged(s) => {
                self.state.pdf_studio.page_input = s;
                Task::none()
            }
            JumpToPageInput => {
                let total = self.state.pdf_studio.pages.len();
                match self.state.pdf_studio.page_input.trim().parse::<usize>() {
                    Ok(n) if n >= 1 && n <= total => {
                        self.state.pdf_studio.error = None;
                        self.update(Message::Pdf(GoToPage(n)))
                    }
                    _ => {
                        self.state.pdf_studio.error =
                            Some(format!("页码超出范围（有效页码：1–{}）", total.max(1)));
                        Task::none()
                    }
                }
            }
            SetZoom(pct) => {
                self.state.pdf_studio.zoom_pct = pct.clamp(70, 160);
                Task::none()
            }
            ToggleTextDrawer => {
                self.state.pdf_studio.show_text_drawer = !self.state.pdf_studio.show_text_drawer;
                Task::none()
            }
            CopyPageText => {
                let text = self
                    .state
                    .pdf_studio
                    .current_page_data()
                    .map(|p| p.text.clone())
                    .unwrap_or_default();
                if text.trim().is_empty() {
                    self.state.pdf_studio.notice = Some("当前页未提取到可复制文本".into());
                    return Task::none();
                }
                self.state.pdf_studio.notice = Some(format!(
                    "已复制第 {} 页文本（{} 字符）",
                    self.state.pdf_studio.current_page,
                    text.chars().count()
                ));
                clipboard::write(text)
            }
            SearchQueryChanged(q) => {
                self.state.pdf_studio.search_query = q;
                Task::none()
            }
            ToggleSearchCase => {
                self.state.pdf_studio.search_case_sensitive =
                    !self.state.pdf_studio.search_case_sensitive;
                Task::none()
            }
            RunSearch => {
                self.state.pdf_studio.error = None;
                match self.state.pdf_studio.run_search() {
                    Ok(0) => {
                        self.state.pdf_studio.notice = Some("全文未找到匹配关键词".into());
                    }
                    Ok(n) => {
                        self.state.pdf_studio.notice = Some(format!("找到 {n} 处匹配"));
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                    }
                }
                Task::none()
            }
            SetAnnotKind(k) => {
                self.state.pdf_studio.annot_kind = k;
                Task::none()
            }
            SetAnnotZone(z) => {
                self.state.pdf_studio.annot_zone = z;
                Task::none()
            }
            AnnotTextChanged(s) => {
                self.state.pdf_studio.annot_text = s;
                Task::none()
            }
            ApplyPdfAnnotation => {
                let Some(pg) = self.state.pdf_studio.current_page_data().cloned() else {
                    return Task::none();
                };
                let kind = self.state.pdf_studio.annot_kind;
                let zone = self.state.pdf_studio.annot_zone;
                let txt = self.state.pdf_studio.annot_text.clone();
                match bake_annotation_into_pdf(
                    &self.state.pdf_studio.pdf_bytes,
                    pg.page_num,
                    pg.width_pt,
                    pg.height_pt,
                    kind,
                    zone,
                    &txt,
                ) {
                    Ok(updated) => {
                        self.state.pdf_studio.push_undo();
                        self.state.pdf_studio.annot_text.clear();
                        self.reload_mutated_pdf(
                            updated,
                            format!("已将「{kind}」写入第 {} 页 PDF", pg.page_num),
                        )
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        Task::none()
                    }
                }
            }
            NoteDraftChanged(s) => {
                self.state.pdf_studio.note_draft = s;
                Task::none()
            }
            AddReadingNote => {
                let draft = std::mem::take(&mut self.state.pdf_studio.note_draft);
                self.state.pdf_studio.add_reading_note(draft);
                Task::none()
            }
            RemoveReadingNote(id) => {
                self.state.pdf_studio.notes.retain(|n| n.id != id);
                Task::none()
            }
            RotateCurrentPage(delta) => {
                let cur = self.state.pdf_studio.current_page as u32;
                let ops: Vec<PageOp> = self
                    .state
                    .pdf_studio
                    .pages
                    .iter()
                    .map(|p| PageOp {
                        page: p.page_num,
                        rotation: if p.page_num == cur { delta } else { 0 },
                    })
                    .collect();
                match apply_page_ops_to_pdf(&self.state.pdf_studio.pdf_bytes, &ops) {
                    Ok(updated) => {
                        self.state.pdf_studio.push_undo();
                        self.reload_mutated_pdf(updated, format!("已旋转第 {cur} 页 ({delta:+}°)"))
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        Task::none()
                    }
                }
            }
            MoveCurrentPage(delta) => {
                let len = self.state.pdf_studio.pages.len();
                let cur_idx = self.state.pdf_studio.current_page.saturating_sub(1);
                let next_idx = cur_idx as isize + delta;
                if next_idx < 0 || next_idx as usize >= len {
                    return Task::none();
                }
                let next_idx = next_idx as usize;
                let mut order: Vec<u32> = self.state.pdf_studio.pages.iter().map(|p| p.page_num).collect();
                order.swap(cur_idx, next_idx);
                let ops: Vec<PageOp> = order
                    .into_iter()
                    .map(|page| PageOp { page, rotation: 0 })
                    .collect();
                match apply_page_ops_to_pdf(&self.state.pdf_studio.pdf_bytes, &ops) {
                    Ok(updated) => {
                        self.state.pdf_studio.push_undo();
                        self.state.pdf_studio.current_page = next_idx + 1;
                        self.reload_mutated_pdf(
                            updated,
                            format!("已将页面移至第 {} 页", next_idx + 1),
                        )
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        Task::none()
                    }
                }
            }
            DeleteCurrentPage => {
                if self.state.pdf_studio.pages.len() <= 1 {
                    self.state.pdf_studio.error = Some("PDF 至少保留 1 页".into());
                    return Task::none();
                }
                let cur = self.state.pdf_studio.current_page as u32;
                let ops: Vec<PageOp> = self
                    .state
                    .pdf_studio
                    .pages
                    .iter()
                    .filter(|p| p.page_num != cur)
                    .map(|p| PageOp {
                        page: p.page_num,
                        rotation: 0,
                    })
                    .collect();
                match apply_page_ops_to_pdf(&self.state.pdf_studio.pdf_bytes, &ops) {
                    Ok(updated) => {
                        self.state.pdf_studio.push_undo();
                        self.state.pdf_studio.current_page =
                            self.state.pdf_studio.current_page.min(ops.len()).max(1);
                        self.reload_mutated_pdf(updated, format!("已删除原第 {cur} 页"))
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        Task::none()
                    }
                }
            }
            SplitRangeChanged(s) => {
                self.state.pdf_studio.split_range = s;
                Task::none()
            }
            SplitOutputChanged(s) => {
                self.state.pdf_studio.split_output = s;
                Task::none()
            }
            RunSplitExport => {
                let range = self.state.pdf_studio.split_range.trim().to_owned();
                let rel = match normalize_new_pdf_relpath(&self.state.pdf_studio.split_output) {
                    Ok(r) => r,
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        return Task::none();
                    }
                };
                let ws = self.state.active_workspace();
                let target = resolve_pdf_path(&ws, &rel);
                let mut doc = match rust_pdf::load(&self.state.pdf_studio.pdf_bytes) {
                    Ok(d) => d,
                    Err(e) => {
                        self.state.pdf_studio.error = Some(format!("解析 PDF 失败：{e}"));
                        return Task::none();
                    }
                };
                if let Err(e) = transform::split(&mut doc, &range) {
                    self.state.pdf_studio.error = Some(format!("拆分范围无效：{e}"));
                    return Task::none();
                }
                match rust_pdf::save(doc)
                    .map_err(|e| format!("编码失败：{e}"))
                    .and_then(|b| atomic_write_pdf(&target, &b))
                {
                    Ok(()) => {
                        self.state.pdf_studio.error = None;
                        self.state.pdf_studio.notice = Some(format!("已拆分导出：{rel}"));
                        self.update(Message::Pdf(RefreshFiles))
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        Task::none()
                    }
                }
            }
            MergeFilesChanged(s) => {
                self.state.pdf_studio.merge_files = s;
                Task::none()
            }
            AppendMergeFile(path) => {
                let s = &mut self.state.pdf_studio.merge_files;
                if !s.trim().is_empty() && !s.trim_end().ends_with(',') {
                    s.push_str(", ");
                }
                s.push_str(&path);
                Task::none()
            }
            MergeOutputChanged(s) => {
                self.state.pdf_studio.merge_output = s;
                Task::none()
            }
            RunMergeExport => {
                let rel = match normalize_new_pdf_relpath(&self.state.pdf_studio.merge_output) {
                    Ok(r) => r,
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        return Task::none();
                    }
                };
                let ws = self.state.active_workspace();
                let mut docs = Vec::new();
                if let Ok(cur_doc) = rust_pdf::load(&self.state.pdf_studio.pdf_bytes) {
                    docs.push(cur_doc);
                }
                for entry in self.state.pdf_studio.merge_files.split([',', '\n']) {
                    let trimmed = entry.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let path = resolve_pdf_path(&ws, trimmed);
                    match rust_pdf::load_file(&path) {
                        Ok(d) => docs.push(d),
                        Err(e) => {
                            self.state.pdf_studio.error =
                                Some(format!("读取待合并文件 {trimmed} 失败：{e}"));
                            return Task::none();
                        }
                    }
                }
                if docs.len() < 2 {
                    self.state.pdf_studio.error =
                        Some("请至少填写 1 个要追加合并的 PDF 路径".into());
                    return Task::none();
                }
                let target = resolve_pdf_path(&ws, &rel);
                match transform::merge(docs)
                    .map_err(|e| format!("合并失败：{e}"))
                    .and_then(|d| rust_pdf::save(d).map_err(|e| format!("编码失败：{e}")))
                    .and_then(|b| atomic_write_pdf(&target, &b))
                {
                    Ok(()) => {
                        self.state.pdf_studio.error = None;
                        self.state.pdf_studio.notice = Some(format!("已合并导出：{rel}"));
                        self.update(Message::Pdf(RefreshFiles))
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        Task::none()
                    }
                }
            }
            Undo => {
                let Some(prev) = self.state.pdf_studio.undo_stack.pop() else {
                    return Task::none();
                };
                self.state
                    .pdf_studio
                    .redo_stack
                    .push(self.state.pdf_studio.pdf_bytes.clone());
                self.reload_mutated_pdf(prev, "已撤销上一步 PDF 修改".into())
            }
            Redo => {
                let Some(next) = self.state.pdf_studio.redo_stack.pop() else {
                    return Task::none();
                };
                self.state
                    .pdf_studio
                    .undo_stack
                    .push(self.state.pdf_studio.pdf_bytes.clone());
                self.reload_mutated_pdf(next, "已重做 PDF 修改".into())
            }
            Save => {
                let ws = self.state.active_workspace();
                let target = if let Some(existing) = self.state.pdf_studio.file_path.as_deref() {
                    PathBuf::from(strip_verbatim_prefix(existing))
                } else {
                    let base = self
                        .state
                        .pdf_studio
                        .title
                        .trim()
                        .trim_end_matches(".pdf")
                        .replace(['/', '\\', ':'], "_");
                    let rel = format!("{}.pdf", if base.is_empty() { "document" } else { &base });
                    resolve_pdf_path(&ws, &rel)
                };
                let bytes = self.state.pdf_studio.pdf_bytes.clone();
                let display = strip_verbatim_prefix(&target.to_string_lossy()).replace('\\', "/");
                self.state.pdf_studio.saving = true;
                self.state.pdf_studio.error = None;
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            atomic_write_pdf(&target, &bytes)?;
                            Ok::<String, String>(display)
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("保存异常：{e}")));
                        Message::Pdf(Saved(res))
                    },
                    |m| m,
                )
            }
            Saved(Ok(path)) => {
                self.state.pdf_studio.saving = false;
                self.state.pdf_studio.dirty = false;
                self.state.pdf_studio.file_path = Some(path);
                self.state.pdf_studio.notice = Some("已无损保存 PDF".into());
                self.update(Message::Pdf(RefreshFiles))
            }
            Saved(Err(err)) => {
                self.state.pdf_studio.saving = false;
                self.state.pdf_studio.error = Some(err);
                Task::none()
            }
            RevealFile => {
                if let Some(p) = self.state.pdf_studio.file_path.as_deref() {
                    let path = Path::new(p);
                    let dir = path.parent().unwrap_or(path);
                    let _ = open_path_in_os(dir);
                }
                Task::none()
            }
        }
    }
}
