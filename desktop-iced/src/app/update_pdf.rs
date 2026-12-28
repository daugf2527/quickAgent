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

fn parse_pdf_inspector_tab(raw: &str) -> Option<PdfInspectorTab> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "annotate" | "annotations" | "notes" => Some(PdfInspectorTab::Annotate),
        "search" | "find" => Some(PdfInspectorTab::Search),
        "organize" | "pages" | "watermark" | "metadata" => Some(PdfInspectorTab::Organize),
        _ => None,
    }
}

impl QuickAgentApp {
    fn apply_pdf_focus_params(
        &mut self,
        page: Option<u32>,
        search_query: Option<String>,
        zoom_pct: Option<u16>,
        continuous_view: Option<bool>,
        show_text_drawer: Option<bool>,
        inspector_tab: Option<PdfInspectorTab>,
        message: Option<String>,
    ) -> Task<Message> {
        let mut tasks = Vec::new();
        if let Some(z) = zoom_pct {
            self.state.pdf_studio.zoom_pct = z.clamp(70, 160);
        }
        if let Some(cont) = continuous_view {
            self.state.pdf_studio.continuous_view = cont;
        }
        if let Some(drawer) = show_text_drawer {
            self.state.pdf_studio.show_text_drawer = drawer;
        }
        if let Some(tab) = inspector_tab {
            self.state.pdf_studio.inspector_open = true;
            self.state.pdf_studio.inspector_tab = tab;
        }
        if let Some(q) = search_query {
            let trimmed = q.trim().to_owned();
            if !trimmed.is_empty() {
                self.state.pdf_studio.search_query = trimmed;
                self.state.pdf_studio.inspector_open = true;
                self.state.pdf_studio.inspector_tab = PdfInspectorTab::Search;
                if let Ok(hits) = self.state.pdf_studio.run_search()
                    && hits > 0
                {
                    self.state.pdf_studio.search_active_index = 0;
                    if page.is_none()
                        && let Some(first) = self.state.pdf_studio.search_hits.first()
                    {
                        tasks.push(self.update(Message::Pdf(PdfMessage::GoToPage(
                            first.page as usize,
                        ))));
                    }
                }
            }
        }
        if let Some(p) = page {
            tasks.push(self.update(Message::Pdf(PdfMessage::GoToPage(p as usize))));
        }
        if let Some(msg) = message.filter(|m| !m.trim().is_empty()) {
            self.state.pdf_studio.notice = Some(msg);
        }
        Task::batch(tasks)
    }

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
                self.state.pdf_studio.zoom_pct = pct.clamp(60, 180);
                Task::none()
            }
            AdjustZoomDelta(delta) => {
                let cur = self.state.pdf_studio.zoom_pct as i16;
                self.state.pdf_studio.zoom_pct = (cur + delta).clamp(60, 180) as u16;
                Task::none()
            }
            SetSinglePageView => {
                self.state.pdf_studio.continuous_view = false;
                self.state.pdf_studio.two_page_view = false;
                Task::none()
            }
            ToggleContinuousView => {
                self.state.pdf_studio.continuous_view = !self.state.pdf_studio.continuous_view;
                if self.state.pdf_studio.continuous_view {
                    self.state.pdf_studio.two_page_view = false;
                    let missing: Vec<u32> = self
                        .state
                        .pdf_studio
                        .pages
                        .iter()
                        .take(5)
                        .filter(|p| p.image_handle.is_none())
                        .map(|p| p.page_num)
                        .collect();
                    if !missing.is_empty() {
                        return self.schedule_pdf_page_render(missing, 130, false);
                    }
                }
                Task::none()
            }
            ToggleTwoPageView => {
                self.state.pdf_studio.two_page_view = !self.state.pdf_studio.two_page_view;
                if self.state.pdf_studio.two_page_view {
                    self.state.pdf_studio.continuous_view = false;
                    let cur = self.state.pdf_studio.current_page;
                    let missing: Vec<u32> = [cur, cur + 1]
                        .into_iter()
                        .filter_map(|pno| {
                            self.state
                                .pdf_studio
                                .pages
                                .get(pno.saturating_sub(1))
                                .filter(|p| p.image_handle.is_none())
                                .map(|p| p.page_num)
                        })
                        .collect();
                    if !missing.is_empty() {
                        return self.schedule_pdf_page_render(missing, 130, false);
                    }
                }
                Task::none()
            }
            ToggleEyeCare => {
                self.state.pdf_studio.eye_care_mode = !self.state.pdf_studio.eye_care_mode;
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
            ExportMarkdown => {
                let md = self.state.pdf_studio.export_markdown();
                let title = self
                    .state
                    .pdf_studio
                    .title
                    .trim_end_matches(".pdf")
                    .to_owned();
                let md_path = self.state.pdf_studio.file_path.as_deref().map(|p| {
                    let pb = PathBuf::from(strip_verbatim_prefix(p)).with_extension("md");
                    strip_verbatim_prefix(&pb.to_string_lossy()).replace('\\', "/")
                });
                if let Some(path) = md_path.as_deref() {
                    if let Err(e) = std::fs::write(path, &md) {
                        self.state.pdf_studio.error = Some(format!("导出 Markdown 失败：{e}"));
                        return Task::none();
                    }
                    self.state.pdf_studio.notice = Some(format!("已导出 Markdown：{path}"));
                    return self.update(Message::Markdown(MarkdownMessage::Enter(Some(
                        path.to_owned(),
                    ))));
                }
                self.state.markdown_studio.load_document(None, md);
                self.state.markdown_studio.doc_title = format!("{title}.md");
                self.state.markdown_studio.dirty = true;
                self.state.markdown_studio.notice = Some("已从 PDF 导出至 Markdown 工作台".into());
                self.state.active_dock = ActiveDock::Markdown;
                Task::none()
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
                        self.state.pdf_studio.search_active_index = 0;
                        self.state.pdf_studio.notice = Some("全文未找到匹配关键词".into());
                        Task::none()
                    }
                    Ok(n) => {
                        self.state.pdf_studio.search_active_index = 0;
                        self.state.pdf_studio.notice = Some(format!("找到 {n} 处匹配"));
                        if let Some(first) = self.state.pdf_studio.search_hits.first() {
                            self.update(Message::Pdf(GoToPage(first.page as usize)))
                        } else {
                            Task::none()
                        }
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        Task::none()
                    }
                }
            }
            SearchStep(delta) => {
                let len = self.state.pdf_studio.search_hits.len();
                if len == 0 {
                    return Task::none();
                }
                let cur = self.state.pdf_studio.search_active_index.min(len - 1) as isize;
                let next = (cur + delta).rem_euclid(len as isize) as usize;
                self.state.pdf_studio.search_active_index = next;
                let page = self.state.pdf_studio.search_hits[next].page as usize;
                self.update(Message::Pdf(GoToPage(page)))
            }
            SetAnnotKind(k) => {
                self.state.pdf_studio.annot_kind = k;
                Task::none()
            }
            SetAnnotZone(z) => {
                self.state.pdf_studio.annot_zone = z;
                Task::none()
            }
            SetAnnotColor(c) => {
                self.state.pdf_studio.annot_color = c;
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
                let color = self.state.pdf_studio.annot_color.clone();
                let txt = self.state.pdf_studio.annot_text.clone();
                match bake_annotation_into_pdf(
                    &self.state.pdf_studio.pdf_bytes,
                    pg.page_num,
                    pg.width_pt,
                    pg.height_pt,
                    kind,
                    zone,
                    &txt,
                    color,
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
            ApplyPresetStamp(label) => {
                let Some(pg) = self.state.pdf_studio.current_page_data().cloned() else {
                    return Task::none();
                };
                let zone = self.state.pdf_studio.annot_zone;
                let color = self
                    .state
                    .pdf_studio
                    .annot_color
                    .clone()
                    .or_else(|| Some("#DC2626".into()));
                match bake_annotation_into_pdf(
                    &self.state.pdf_studio.pdf_bytes,
                    pg.page_num,
                    pg.width_pt,
                    pg.height_pt,
                    PdfAnnotKind::TextNote,
                    zone,
                    label,
                    color,
                ) {
                    Ok(updated) => {
                        self.state.pdf_studio.push_undo();
                        self.reload_mutated_pdf(
                            updated,
                            format!("已将印章「{label}」写入第 {} 页 PDF", pg.page_num),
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
            WatermarkTextChanged(s) => {
                self.state.pdf_studio.watermark_text = s;
                Task::none()
            }
            ApplyWatermark => {
                let text = self.state.pdf_studio.watermark_text.trim().to_owned();
                if text.is_empty() {
                    self.state.pdf_studio.error = Some("请输入水印内容（如 CONFIDENTIAL）".into());
                    return Task::none();
                }
                let color = self.state.pdf_studio.annot_color.clone();
                let mut doc = match rust_pdf::load(&self.state.pdf_studio.pdf_bytes) {
                    Ok(d) => d,
                    Err(e) => {
                        self.state.pdf_studio.error = Some(format!("加载 PDF 失败：{e}"));
                        return Task::none();
                    }
                };
                match rust_pdf::annotate::add_watermark(
                    &mut doc,
                    &text,
                    None,
                    0.22,
                    40.0,
                    44.0,
                    color.as_deref(),
                )
                .map_err(|e| format!("添加水印失败：{e}"))
                .and_then(|count| {
                    rust_pdf::save(doc)
                        .map_err(|e| format!("编码 PDF 失败：{e}"))
                        .map(|b| (count, b))
                }) {
                    Ok((count, updated)) => {
                        self.state.pdf_studio.push_undo();
                        self.reload_mutated_pdf(
                            updated,
                            format!("已为 {count} 页添加斜向水印「{text}」"),
                        )
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        Task::none()
                    }
                }
            }
            PageNumPrefixChanged(s) => {
                self.state.pdf_studio.page_num_prefix = s;
                Task::none()
            }
            ApplyPageNumbers => {
                let prefix = self.state.pdf_studio.page_num_prefix.clone();
                let mut doc = match rust_pdf::load(&self.state.pdf_studio.pdf_bytes) {
                    Ok(d) => d,
                    Err(e) => {
                        self.state.pdf_studio.error = Some(format!("加载 PDF 失败：{e}"));
                        return Task::none();
                    }
                };
                match rust_pdf::annotate::add_page_numbers(
                    &mut doc,
                    "bottom_center",
                    &prefix,
                    1,
                    10.0,
                )
                .map_err(|e| format!("写入页码失败：{e}"))
                .and_then(|count| {
                    rust_pdf::save(doc)
                        .map_err(|e| format!("编码 PDF 失败：{e}"))
                        .map(|b| (count, b))
                }) {
                    Ok((count, updated)) => {
                        self.state.pdf_studio.push_undo();
                        self.reload_mutated_pdf(
                            updated,
                            format!("已为 {count} 页写入底部居中页码"),
                        )
                    }
                    Err(e) => {
                        self.state.pdf_studio.error = Some(e);
                        Task::none()
                    }
                }
            }
            MetaTitleChanged(s) => {
                self.state.pdf_studio.meta_title_draft = s;
                Task::none()
            }
            MetaAuthorChanged(s) => {
                self.state.pdf_studio.meta_author_draft = s;
                Task::none()
            }
            ApplyMetadata => {
                let title = self.state.pdf_studio.meta_title_draft.trim().to_owned();
                let author = self.state.pdf_studio.meta_author_draft.trim().to_owned();
                let mut doc = match rust_pdf::load(&self.state.pdf_studio.pdf_bytes) {
                    Ok(d) => d,
                    Err(e) => {
                        self.state.pdf_studio.error = Some(format!("加载 PDF 失败：{e}"));
                        return Task::none();
                    }
                };
                match transform::set_metadata(
                    &mut doc,
                    Some(&title),
                    Some(&author),
                    None,
                    None,
                )
                .map_err(|e| format!("写入元数据失败：{e}"))
                .and_then(|()| rust_pdf::save(doc).map_err(|e| format!("编码 PDF 失败：{e}")))
                {
                    Ok(updated) => {
                        self.state.pdf_studio.push_undo();
                        self.reload_mutated_pdf(updated, "已更新 PDF 标题与作者元数据".into())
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
            ActionPoll(Err(_)) => {
                self.state.pdf_studio.action_polling = false;
                Task::none()
            }
            ActionPoll(Ok(payload)) => {
                self.state.pdf_studio.action_polling = false;
                if let Some(seq) = payload["latest_seq"].as_u64().or_else(|| payload["seq"].as_u64()) {
                    self.state.pdf_studio.action_seq = self.state.pdf_studio.action_seq.max(seq);
                }
                let Some(actions) = payload["actions"].as_array() else {
                    return Task::none();
                };
                for item in actions {
                    if let Some(seq) = item["seq"].as_u64() {
                        self.state.pdf_studio.action_seq = self.state.pdf_studio.action_seq.max(seq);
                    }
                }
                let ws = self.state.active_workspace();
                let mut tasks = Vec::new();
                for item in actions {
                    let kind = item["action"].as_str().unwrap_or("");
                    let params = &item["params"];
                    match kind {
                        "pdf_updated" => {
                            let raw_path = params["output_path"]
                                .as_str()
                                .filter(|s| !s.trim().is_empty())
                                .or_else(|| {
                                    params["path"].as_str().filter(|s| !s.trim().is_empty())
                                });
                            let Some(raw_path) = raw_path else {
                                continue;
                            };
                            let resolved = resolve_pdf_path(&ws, raw_path);
                            let display =
                                strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                            let created = params["created"].as_bool().unwrap_or(false);
                            if created {
                                tasks.push(self.update(Message::Pdf(RefreshFiles)));
                            }
                            let same_open =
                                self.state.pdf_studio.file_path.as_deref().is_some_and(|cur| {
                                    let a = cur.replace('\\', "/");
                                    if cfg!(windows) {
                                        a.eq_ignore_ascii_case(&display)
                                    } else {
                                        a == display
                                    }
                                });
                            let auto_open_created = created
                                && self.state.active_dock == ActiveDock::Pdf
                                && self.state.pdf_studio.file_path.is_none();
                            if same_open || auto_open_created {
                                let tool = params["tool"].as_str().unwrap_or("pdf").to_owned();
                                tasks.push(
                                    Task::future(async move {
                                        tokio::task::spawn_blocking(move || {
                                            let bytes = std::fs::read(&resolved).ok()?;
                                            inspect_pdf_bytes(Some(display), bytes, true).ok()
                                        })
                                        .await
                                        .ok()
                                        .flatten()
                                    })
                                    .then(move |loaded| match loaded {
                                        Some(payload) => Task::done(Message::Pdf(AiSyncedReload {
                                            payload,
                                            page: None,
                                            search_query: None,
                                            zoom_pct: None,
                                            continuous_view: None,
                                            show_text_drawer: None,
                                            inspector_tab: None,
                                            tool: tool.clone(),
                                            message: None,
                                        })),
                                        None => Task::none(),
                                    }),
                                );
                            }
                        }
                        "focus_view" => {
                            self.state.active_dock = ActiveDock::Pdf;
                            let page = params["page"].as_u64().map(|p| p as u32);
                            let search_query = params["search_query"]
                                .as_str()
                                .or_else(|| params["find_query"].as_str())
                                .map(str::to_owned);
                            let zoom_pct = params["zoom_pct"].as_u64().map(|z| z as u16);
                            let continuous_view = params["continuous_view"].as_bool();
                            let show_text_drawer = params["show_text_drawer"].as_bool();
                            let inspector_tab = params["inspector_tab"]
                                .as_str()
                                .and_then(parse_pdf_inspector_tab);
                            let message = params["message"].as_str().map(str::to_owned);
                            if let Some(raw_path) =
                                params["path"].as_str().filter(|s| !s.trim().is_empty())
                            {
                                let resolved = resolve_pdf_path(&ws, raw_path);
                                let display = strip_verbatim_prefix(&resolved.to_string_lossy())
                                    .replace('\\', "/");
                                let same_open =
                                    self.state.pdf_studio.file_path.as_deref().is_some_and(|cur| {
                                        let a = cur.replace('\\', "/");
                                        if cfg!(windows) {
                                            a.eq_ignore_ascii_case(&display)
                                        } else {
                                            a == display
                                        }
                                    });
                                if !same_open && resolved.is_file() {
                                    tasks.push(
                                        Task::future(async move {
                                            tokio::task::spawn_blocking(move || {
                                                let bytes = std::fs::read(&resolved).ok()?;
                                                inspect_pdf_bytes(Some(display), bytes, true).ok()
                                            })
                                            .await
                                            .ok()
                                            .flatten()
                                        })
                                        .then(move |loaded| match loaded {
                                            Some(payload) => {
                                                Task::done(Message::Pdf(AiSyncedReload {
                                                    payload,
                                                    page,
                                                    search_query: search_query.clone(),
                                                    zoom_pct,
                                                    continuous_view,
                                                    show_text_drawer,
                                                    inspector_tab,
                                                    tool: String::new(),
                                                    message: message.clone(),
                                                }))
                                            }
                                            None => Task::none(),
                                        }),
                                    );
                                    continue;
                                }
                            }
                            tasks.push(self.apply_pdf_focus_params(
                                page,
                                search_query,
                                zoom_pct,
                                continuous_view,
                                show_text_drawer,
                                inspector_tab,
                                message,
                            ));
                        }
                        _ => {}
                    }
                }
                if payload["truncated"].as_bool() == Some(true)
                    && tasks.is_empty()
                    && let Some(path) = self.state.pdf_studio.file_path.clone()
                {
                    tasks.push(self.update(Message::Pdf(OpenFile(path))));
                }
                Task::batch(tasks)
            }
            AiSyncedReload {
                payload,
                page,
                search_query,
                zoom_pct,
                continuous_view,
                show_text_drawer,
                inspector_tab,
                tool,
                message,
            } => {
                self.state.pdf_studio.apply_ai_synced_pdf(payload, &tool);
                self.apply_pdf_focus_params(
                    page,
                    search_query,
                    zoom_pct,
                    continuous_view,
                    show_text_drawer,
                    inspector_tab,
                    message,
                )
            }
        }
    }
}
