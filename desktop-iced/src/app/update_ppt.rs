//! Embedded in-window PPT Studio (`.pptx`) update handlers.

use crate::QuickAgentApp;
use crate::kernel::{open_path_in_os, pick_local_files_dialog, strip_verbatim_prefix};
use crate::state::*;
use iced::Task;
use std::path::{Path, PathBuf};

fn scan_workspace_ppt_files(root: &str) -> Vec<PptFileEntry> {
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
                ".git"
                    | "target"
                    | "node_modules"
                    | "dist"
                    | ".venv"
                    | "__pycache__"
                    | "bundled_plugins"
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
        if ext == "pptx"
            && let Ok(rel) = path.strip_prefix(root_path)
        {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("presentation.pptx")
                .to_owned();
            let rel_path = rel.to_string_lossy().replace('\\', "/");
            let abs_path = strip_verbatim_prefix(&path.to_string_lossy()).replace('\\', "/");
            out.push(PptFileEntry {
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

fn resolve_ppt_path(ws: &str, raw: &str) -> PathBuf {
    let clean = strip_verbatim_prefix(raw.trim());
    let p = Path::new(&clean);
    if p.is_absolute() || ws.trim().is_empty() {
        p.to_path_buf()
    } else {
        Path::new(ws).join(p)
    }
}

fn load_ppt_task(ws: String, raw_path: String) -> Task<Message> {
    Task::perform(
        tokio::task::spawn_blocking(move || {
            let abs = resolve_ppt_path(&ws, &raw_path);
            let deck = PptDeck::open(&abs).map_err(|e| format!("打开 PPTX 失败：{e}"))?;
            let display = strip_verbatim_path(&abs)
                .to_string_lossy()
                .replace('\\', "/");
            Ok(LoadedPptPayload {
                path: Some(display),
                deck,
            })
        }),
        |joined| match joined {
            Ok(res) => Message::Ppt(PptMessage::Loaded(res)),
            Err(e) => Message::Ppt(PptMessage::Loaded(Err(format!("PPTX 加载线程异常：{e}")))),
        },
    )
}

fn scan_ppt_files_task(ws: String) -> Task<Message> {
    Task::perform(
        tokio::task::spawn_blocking(move || scan_workspace_ppt_files(&ws)),
        |joined| Message::Ppt(PptMessage::FilesScanned(joined.unwrap_or_default())),
    )
}

fn parse_ppt_view_mode(raw: &str) -> Option<PptViewMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "grid" | "sorter" => Some(PptViewMode::Grid),
        "stage" | "canvas" | "edit" => Some(PptViewMode::Stage),
        _ => None,
    }
}

impl QuickAgentApp {
    fn apply_ppt_focus_params(
        &mut self,
        slide: Option<usize>,
        shape_index: Option<usize>,
        view_mode: Option<PptViewMode>,
        show_notes: Option<bool>,
        presenting: Option<bool>,
        message: Option<String>,
    ) {
        let ppt = &mut self.state.ppt_studio;
        if let Some(s) = slide
            && s >= 1
            && !ppt.deck.slides.is_empty()
        {
            ppt.current_slide = (s - 1).min(ppt.deck.slides.len() - 1);
            ppt.editing_shape = None;
        }
        if let Some(si) = shape_index {
            let valid = ppt
                .active_slide()
                .is_some_and(|sl| si < sl.shapes.len());
            if valid {
                ppt.selected_shape = Some(si);
                ppt.inspector_tab = PptInspectorTab::Element;
            }
        }
        if let Some(vm) = view_mode {
            ppt.view_mode = vm;
        }
        if let Some(sn) = show_notes {
            ppt.show_notes = sn;
        }
        if let Some(pr) = presenting {
            ppt.presenting = pr;
        }
        ppt.sync_editors_from_selection();
        if let Some(msg) = message.filter(|m| !m.trim().is_empty()) {
            ppt.notice = Some(msg);
        }
    }

    pub(super) fn update_ppt(&mut self, msg: PptMessage) -> Task<Message> {
        use PptMessage::*;
        match msg {
            Enter(target_path) => {
                self.state.active_dock = ActiveDock::Ppt;
                self.state.ppt_studio.presenting = false;
                self.state.ppt_studio.error = None;
                let ws = self.state.active_workspace();
                let scan = scan_ppt_files_task(ws.clone());
                if let Some(path) = target_path.filter(|p| !p.trim().is_empty()) {
                    self.state.ppt_studio.loading = true;
                    return Task::batch([scan, load_ppt_task(ws, path)]);
                }
                scan
            }
            BackToHub => {
                self.state.ppt_studio.presenting = false;
                self.state.active_dock = ActiveDock::Office;
                Task::none()
            }
            RefreshFiles => {
                let ws = self.state.active_workspace();
                scan_ppt_files_task(ws)
            }
            FilesScanned(files) => {
                self.state.ppt_studio.files = files;
                Task::none()
            }
            FilterChanged(v) => {
                self.state.ppt_studio.filter = v;
                Task::none()
            }
            SelectLeftTab(tab) => {
                self.state.ppt_studio.left_tab = tab;
                Task::none()
            }
            ToggleLeftPanel => {
                self.state.ppt_studio.show_left_panel = !self.state.ppt_studio.show_left_panel;
                Task::none()
            }
            ToggleInspector => {
                self.state.ppt_studio.show_inspector = !self.state.ppt_studio.show_inspector;
                Task::none()
            }
            SelectInspectorTab(tab) => {
                self.state.ppt_studio.inspector_tab = tab;
                Task::none()
            }
            ToggleNotesDrawer => {
                self.state.ppt_studio.show_notes = !self.state.ppt_studio.show_notes;
                Task::none()
            }
            SetViewMode(mode) => {
                self.state.ppt_studio.view_mode = mode;
                Task::none()
            }
            OpenFile(path) => {
                self.state.ppt_studio.loading = true;
                self.state.ppt_studio.error = None;
                self.state.ppt_studio.notice = None;
                let ws = self.state.active_workspace();
                load_ppt_task(ws, path)
            }
            Loaded(res) => {
                self.state.ppt_studio.loading = false;
                match res {
                    Ok(payload) => {
                        let count = payload.deck.slides.len();
                        self.state.ppt_studio.apply_loaded(payload, false);
                        self.state.ppt_studio.notice =
                            Some(format!("已载入演示文稿（共 {count} 页）"));
                    }
                    Err(err) => {
                        self.state.ppt_studio.error = Some(err);
                    }
                }
                Task::none()
            }
            LoadDemo => {
                self.state.ppt_studio.apply_loaded(
                    LoadedPptPayload {
                        path: None,
                        deck: PptDeck::demo(),
                    },
                    false,
                );
                self.state.ppt_studio.notice = Some("已载入示例演示文稿（4 页）".into());
                Task::none()
            }
            NewPathChanged(v) => {
                self.state.ppt_studio.new_file_path = v;
                Task::none()
            }
            CreateNew(tpl) => {
                let rel = match normalize_new_ppt_relpath(&self.state.ppt_studio.new_file_path) {
                    Ok(r) => r,
                    Err(e) => {
                        self.state.ppt_studio.error = Some(e);
                        return Task::none();
                    }
                };
                let ws = self.state.active_workspace();
                let abs = resolve_ppt_path(&ws, &rel);
                if abs.exists() {
                    self.state.ppt_studio.error = Some(format!("文件已存在：{rel}，请更换文件名"));
                    return Task::none();
                }
                let deck = match tpl {
                    PptTemplate::Blank => PptDeck::new(),
                    PptTemplate::QuarterlyReview => PptDeck::demo(),
                    PptTemplate::ProductLaunch => PptDeck::product_launch(),
                };
                if let Err(err) = deck.export(&abs, false) {
                    self.state.ppt_studio.error = Some(format!("创建演示文稿失败：{err}"));
                    return Task::none();
                }
                let display = strip_verbatim_path(&abs)
                    .to_string_lossy()
                    .replace('\\', "/");
                match PptDeck::open(&abs) {
                    Ok(reopened) => {
                        self.state.ppt_studio.apply_loaded(
                            LoadedPptPayload {
                                path: Some(display),
                                deck: reopened,
                            },
                            false,
                        );
                        self.state.ppt_studio.left_tab = PptLeftTab::Slides;
                        self.state.ppt_studio.notice =
                            Some(format!("已创建{}：{rel}", tpl.label()));
                    }
                    Err(e) => {
                        self.state.ppt_studio.error = Some(format!("重新读取新建文稿失败：{e}"));
                    }
                }
                scan_ppt_files_task(ws)
            }
            Save => {
                let ws = self.state.active_workspace();
                let target_path = if let Some(existing) = self.state.ppt_studio.current_path.clone()
                {
                    resolve_ppt_path(&ws, &existing)
                } else {
                    match normalize_new_ppt_relpath(&self.state.ppt_studio.new_file_path) {
                        Ok(rel) => resolve_ppt_path(&ws, &rel),
                        Err(e) => {
                            self.state.ppt_studio.error = Some(e);
                            return Task::none();
                        }
                    }
                };
                let replace = target_path.exists();
                let deck = self.state.ppt_studio.deck.clone();
                self.state.ppt_studio.saving = true;
                self.state.ppt_studio.error = None;
                Task::perform(
                    tokio::task::spawn_blocking(move || {
                        deck.export(&target_path, replace)
                            .map_err(|e| format!("保存 PPTX 失败：{e}"))?;
                        Ok(strip_verbatim_path(&target_path)
                            .to_string_lossy()
                            .replace('\\', "/"))
                    }),
                    |joined| match joined {
                        Ok(res) => Message::Ppt(PptMessage::Saved(res)),
                        Err(e) => Message::Ppt(PptMessage::Saved(Err(format!("保存线程异常：{e}")))),
                    },
                )
            }
            Saved(res) => {
                self.state.ppt_studio.saving = false;
                match res {
                    Ok(path) => {
                        self.state.ppt_studio.current_path = Some(path.clone());
                        self.state.ppt_studio.dirty = false;
                        self.state.ppt_studio.notice = Some("已无损保存 PPTX 演示文稿".into());
                        if let Ok(reopened) = PptDeck::open(Path::new(&path)) {
                            let cur_slide = self
                                .state
                                .ppt_studio
                                .current_slide
                                .min(reopened.slides.len().saturating_sub(1));
                            let sel = self.state.ppt_studio.selected_shape;
                            self.state.ppt_studio.deck = reopened;
                            self.state.ppt_studio.current_slide = cur_slide;
                            self.state.ppt_studio.selected_shape = sel.filter(|&i| {
                                self.state
                                    .ppt_studio
                                    .deck
                                    .slides
                                    .get(cur_slide)
                                    .is_some_and(|s| i < s.shapes.len())
                            });
                            self.state.ppt_studio.sync_editors_from_selection();
                        }
                        let ws = self.state.active_workspace();
                        return scan_ppt_files_task(ws);
                    }
                    Err(err) => {
                        self.state.ppt_studio.error = Some(err);
                    }
                }
                Task::none()
            }
            ExportMarkdown => {
                let title = self.state.ppt_studio.display_title();
                let md = ops::export_markdown(&self.state.ppt_studio.deck, &title);
                let md_path = self.state.ppt_studio.current_path.as_deref().map(|p| {
                    let pb = PathBuf::from(strip_verbatim_prefix(p)).with_extension("md");
                    strip_verbatim_prefix(&pb.to_string_lossy()).replace('\\', "/")
                });
                if let Some(path) = md_path.as_deref() {
                    if let Err(e) = std::fs::write(path, &md) {
                        self.state.ppt_studio.error = Some(format!("导出 Markdown 失败：{e}"));
                        return Task::none();
                    }
                    self.state.ppt_studio.notice = Some(format!("已导出 Markdown 讲稿：{path}"));
                    return self.update(Message::Markdown(MarkdownMessage::Enter(Some(
                        path.to_owned(),
                    ))));
                }
                self.state.markdown_studio.load_document(None, md);
                self.state.markdown_studio.doc_title =
                    format!("{}.md", title.trim_end_matches(".pptx"));
                self.state.markdown_studio.dirty = true;
                self.state.markdown_studio.notice = Some("已从 PPT 导出讲稿至 Markdown 工作台".into());
                self.state.active_dock = ActiveDock::Markdown;
                Task::none()
            }
            ExportHtml => {
                let title = self.state.ppt_studio.display_title();
                let html = ops::export_html(&self.state.ppt_studio.deck, &title);
                let ws = self.state.active_workspace();
                let target = if let Some(p) = self.state.ppt_studio.current_path.as_deref() {
                    PathBuf::from(strip_verbatim_prefix(p)).with_extension("html")
                } else {
                    let base = title
                        .trim()
                        .trim_end_matches(".pptx")
                        .replace(['/', '\\', ':'], "_");
                    resolve_ppt_path(
                        &ws,
                        &format!("{}.html", if base.is_empty() { "slides" } else { &base }),
                    )
                };
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                match std::fs::write(&target, html) {
                    Ok(()) => {
                        let disp =
                            strip_verbatim_prefix(&target.to_string_lossy()).replace('\\', "/");
                        self.state.ppt_studio.notice = Some(format!("已导出独立 HTML 演示包：{disp}"));
                    }
                    Err(e) => {
                        self.state.ppt_studio.error = Some(format!("导出 HTML 失败：{e}"));
                    }
                }
                Task::none()
            }
            RevealInFolder => {
                if let Some(path) = self.state.ppt_studio.current_path.as_deref() {
                    let p = Path::new(path);
                    let dir = p.parent().unwrap_or(p);
                    if let Err(e) = open_path_in_os(dir) {
                        self.state.ppt_studio.error = Some(format!("打开目录失败：{e}"));
                    }
                } else {
                    let ws = self.state.active_workspace();
                    if !ws.is_empty() {
                        let _ = open_path_in_os(Path::new(&ws));
                    }
                }
                Task::none()
            }
            SelectSlide(idx) => {
                if idx < self.state.ppt_studio.deck.slides.len() {
                    self.state.ppt_studio.current_slide = idx;
                    self.state.ppt_studio.view_mode = PptViewMode::Stage;
                    self.state.ppt_studio.editing_shape = None;
                    self.state.ppt_studio.selected_shape = self
                        .state
                        .ppt_studio
                        .deck
                        .slides
                        .get(idx)
                        .and_then(|s| s.title_index().or_else(|| (!s.shapes.is_empty()).then_some(0)));
                    self.state.ppt_studio.sync_editors_from_selection();
                }
                Task::none()
            }
            PrevSlide => {
                if self.state.ppt_studio.current_slide > 0 {
                    let prev = self.state.ppt_studio.current_slide - 1;
                    return self.update_ppt(SelectSlide(prev));
                }
                Task::none()
            }
            NextSlide => {
                if self.state.ppt_studio.current_slide + 1
                    < self.state.ppt_studio.deck.slides.len()
                {
                    let next = self.state.ppt_studio.current_slide + 1;
                    return self.update_ppt(SelectSlide(next));
                }
                Task::none()
            }
            AddSlide => self.update_ppt(AddSlideWithLayout(PptLayout::TitleBody)),
            AddSlideWithLayout(layout) => {
                self.state.ppt_studio.push_undo();
                let insert_at = (self.state.ppt_studio.current_slide + 1)
                    .min(self.state.ppt_studio.deck.slides.len());
                let slide = PptSlide::from_layout(layout, insert_at + 1);
                self.state.ppt_studio.deck.slides.insert(insert_at, slide);
                if self.state.ppt_studio.deck.show_slide_numbers
                    || !self.state.ppt_studio.deck.footer_text.is_empty()
                {
                    let ft = self.state.ppt_studio.deck.footer_text.clone();
                    let sn = self.state.ppt_studio.deck.show_slide_numbers;
                    ops::apply_footer_and_numbers(&mut self.state.ppt_studio.deck, &ft, sn);
                }
                self.state.ppt_studio.current_slide = insert_at;
                self.state.ppt_studio.view_mode = PptViewMode::Stage;
                self.state.ppt_studio.selected_shape = self
                    .state
                    .ppt_studio
                    .deck
                    .slides
                    .get(insert_at)
                    .and_then(|s| s.title_index().or_else(|| (!s.shapes.is_empty()).then_some(0)));
                self.state.ppt_studio.editing_shape = None;
                self.state.ppt_studio.dirty = true;
                self.state.ppt_studio.sync_editors_from_selection();
                self.state.ppt_studio.notice = Some(format!(
                    "已插入第 {} 页（{}）",
                    insert_at + 1,
                    layout.label()
                ));
                Task::none()
            }
            DuplicateSlide => {
                let idx = self.state.ppt_studio.current_slide;
                if let Some(orig) = self.state.ppt_studio.deck.slides.get(idx).cloned() {
                    self.state.ppt_studio.push_undo();
                    let mut dup = orig;
                    dup.primary = false;
                    let insert_at = idx + 1;
                    self.state.ppt_studio.deck.slides.insert(insert_at, dup);
                    self.state.ppt_studio.current_slide = insert_at;
                    self.state.ppt_studio.editing_shape = None;
                    self.state.ppt_studio.dirty = true;
                    self.state.ppt_studio.sync_editors_from_selection();
                    self.state.ppt_studio.notice = Some(format!("已复制至第 {} 页", insert_at + 1));
                }
                Task::none()
            }
            MoveSlideUp => {
                let idx = self.state.ppt_studio.current_slide;
                if idx > 0 {
                    self.state.ppt_studio.push_undo();
                    self.state.ppt_studio.deck.slides.swap(idx, idx - 1);
                    self.state.ppt_studio.current_slide = idx - 1;
                    self.state.ppt_studio.dirty = true;
                }
                Task::none()
            }
            MoveSlideDown => {
                let idx = self.state.ppt_studio.current_slide;
                if idx + 1 < self.state.ppt_studio.deck.slides.len() {
                    self.state.ppt_studio.push_undo();
                    self.state.ppt_studio.deck.slides.swap(idx, idx + 1);
                    self.state.ppt_studio.current_slide = idx + 1;
                    self.state.ppt_studio.dirty = true;
                }
                Task::none()
            }
            DeleteSlide => {
                if self.state.ppt_studio.deck.slides.len() <= 1 {
                    self.state.ppt_studio.error = Some("至少需要保留 1 页幻灯片".into());
                    return Task::none();
                }
                self.state.ppt_studio.push_undo();
                let idx = self.state.ppt_studio.current_slide;
                self.state.ppt_studio.deck.slides.remove(idx);
                let new_idx = idx.min(self.state.ppt_studio.deck.slides.len().saturating_sub(1));
                self.state.ppt_studio.current_slide = new_idx;
                self.state.ppt_studio.selected_shape = self
                    .state
                    .ppt_studio
                    .deck
                    .slides
                    .get(new_idx)
                    .and_then(|s| s.title_index());
                self.state.ppt_studio.editing_shape = None;
                self.state.ppt_studio.dirty = true;
                self.state.ppt_studio.sync_editors_from_selection();
                self.state.ppt_studio.notice = Some("已删除当前幻灯片".into());
                Task::none()
            }
            CanvasSelection(sel) => {
                self.state.ppt_studio.context_menu = None;
                if let (Some(idx), Some(style)) =
                    (sel, self.state.ppt_studio.format_painter.take())
                {
                    self.state.ppt_studio.push_undo();
                    if let Some(slide) = self
                        .state
                        .ppt_studio
                        .deck
                        .slides
                        .get_mut(self.state.ppt_studio.current_slide)
                        && let Some(shape) = slide.shapes.get_mut(idx)
                    {
                        shape.size = style.size;
                        shape.bold = style.bold;
                        shape.italic = style.italic;
                        shape.underline = style.underline;
                        shape.bullets = style.bullets;
                        shape.align = style.align;
                        shape.valign = style.valign;
                        shape.fg = style.color;
                        shape.fill = style.fill;
                        shape.stroke = style.stroke;
                        self.state.ppt_studio.dirty = true;
                        self.state.ppt_studio.notice = Some("已套用格式刷样式到目标元素".into());
                    }
                }
                self.state.ppt_studio.selected_shape = sel;
                if self.state.ppt_studio.editing_shape != sel {
                    self.state.ppt_studio.editing_shape = None;
                }
                if sel.is_some() {
                    self.state.ppt_studio.inspector_tab = PptInspectorTab::Element;
                }
                self.state.ppt_studio.sync_shape_editor_only();
                Task::none()
            }
            TransformShape { index, xywh, begin } => {
                if begin {
                    self.state.ppt_studio.push_undo();
                }
                if let Some(slide) = self.state.ppt_studio.active_slide_mut()
                    && let Some(shape) = slide.shapes.get_mut(index)
                {
                    shape.xywh = xywh;
                    self.state.ppt_studio.selected_shape = Some(index);
                    self.state.ppt_studio.dirty = true;
                }
                Task::none()
            }
            StartEditText(explicit) => {
                self.state.ppt_studio.context_menu = None;
                let idx = explicit.or(self.state.ppt_studio.selected_shape);
                if let Some(i) = idx
                    && self
                        .state
                        .ppt_studio
                        .active_slide()
                        .and_then(|s| s.shapes.get(i))
                        .is_some_and(|s| s.text_box)
                {
                    self.state.ppt_studio.selected_shape = Some(i);
                    self.state.ppt_studio.editing_shape = Some(i);
                    self.state.ppt_studio.inspector_tab = PptInspectorTab::Element;
                    self.state.ppt_studio.sync_shape_editor_only();
                }
                Task::none()
            }
            FinishEditText => {
                self.state.ppt_studio.editing_shape = None;
                Task::none()
            }
            ShapeTextAction(action) => {
                let is_edit = action.is_edit();
                if is_edit {
                    self.state.ppt_studio.push_undo();
                }
                self.state.ppt_studio.shape_editor.perform(action);
                if is_edit {
                    let updated = self.state.ppt_studio.shape_editor.text();
                    let trimmed = updated.strip_suffix('\n').unwrap_or(&updated).to_string();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.text = trimmed;
                        shape.text_box = true;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            AddTextBox => {
                self.push_new_ppt_shape(PptShape::text_box(), true);
                Task::none()
            }
            AddCardBlock => {
                self.push_new_ppt_shape(PptShape::card_block(), false);
                Task::none()
            }
            AddRoundCard => {
                self.push_new_ppt_shape(PptShape::round_card(), false);
                Task::none()
            }
            AddOvalBadge => {
                self.push_new_ppt_shape(PptShape::oval_badge(), false);
                Task::none()
            }
            AddArrowBadge => {
                self.push_new_ppt_shape(PptShape::arrow_badge(), false);
                Task::none()
            }
            AddDividerLine => {
                self.push_new_ppt_shape(PptShape::divider_line(), false);
                Task::none()
            }
            AddTable => {
                self.push_new_ppt_shape(PptShape::table_block(3, 3), false);
                self.state.ppt_studio.notice = Some("已插入 3×3 数据表格（可在右侧编辑单元格）".into());
                Task::none()
            }
            PickInsertImage => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                |paths| Message::Ppt(ImagesPicked(paths)),
            ),
            ImagesPicked(paths) => {
                let mut inserted = 0usize;
                for raw in paths {
                    let p = PathBuf::from(strip_verbatim_prefix(&raw));
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase())
                        .unwrap_or_default();
                    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp") {
                        continue;
                    }
                    let Ok(bytes) = std::fs::read(&p) else {
                        continue;
                    };
                    if bytes.len() > 16 * 1024 * 1024 {
                        self.state.ppt_studio.error = Some("单张图片不能超过 16 MiB".into());
                        continue;
                    }
                    let name = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Image")
                        .to_owned();
                    let offset = (inserted as f32) * 0.03;
                    let shape = PptShape::image_block(
                        &name,
                        bytes,
                        &ext,
                        [0.14 + offset, 0.28 + offset, 0.44, 0.48],
                    );
                    self.push_new_ppt_shape(shape, false);
                    inserted += 1;
                }
                if inserted > 0 {
                    self.state.ppt_studio.notice = Some(format!("已嵌入 {inserted} 张图片到当前页"));
                }
                Task::none()
            }
            DuplicateSelectedShape => {
                if let Some(idx) = self.state.ppt_studio.selected_shape
                    && let Some(orig) = self
                        .state
                        .ppt_studio
                        .active_slide()
                        .and_then(|s| s.shapes.get(idx))
                        .cloned()
                {
                    let mut clone = orig;
                    clone.index = None;
                    clone.xywh[0] = (clone.xywh[0] + 0.03).min(0.92);
                    clone.xywh[1] = (clone.xywh[1] + 0.03).min(0.92);
                    self.push_new_ppt_shape(clone, false);
                    self.state.ppt_studio.notice = Some("已复制选中元素".into());
                }
                Task::none()
            }
            DeleteSelectedShape => {
                if let Some(idx) = self.state.ppt_studio.selected_shape
                    && self
                        .state
                        .ppt_studio
                        .active_slide()
                        .is_some_and(|s| idx < s.shapes.len())
                {
                    self.state.ppt_studio.push_undo();
                    if let Some(slide) = self.state.ppt_studio.active_slide_mut() {
                        slide.shapes.remove(idx);
                    }
                    self.state.ppt_studio.selected_shape = None;
                    self.state.ppt_studio.editing_shape = None;
                    self.state.ppt_studio.dirty = true;
                    self.state.ppt_studio.sync_shape_editor_only();
                }
                Task::none()
            }
            ToggleBold => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.bold = !shape.bold;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            ToggleItalic => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.italic = !shape.italic;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            ToggleUnderline => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.underline = !shape.underline;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            ToggleBullets => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.bullets = !shape.bullets;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            SetAlign(align) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.align = align;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            SetVAlign(valign) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.valign = valign;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            SetFontSize(sz) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.size = sz.clamp(8.0, 120.0);
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            SetTextColor(color) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.fg = color;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            SetFillColor(fill) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.fill = fill;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            SetStrokeColor(stroke) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.stroke = stroke;
                        if stroke.is_some() && shape.stroke_width_pt <= 0.1 {
                            shape.stroke_width_pt = 1.2;
                        }
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            ReorderShape(op) => {
                if let Some(idx) = self.state.ppt_studio.selected_shape {
                    self.state.ppt_studio.push_undo();
                    if let Some(slide) = self.state.ppt_studio.active_slide_mut()
                        && let Some(new_idx) = ops::reorder_shape(slide, idx, op)
                    {
                        self.state.ppt_studio.selected_shape = Some(new_idx);
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            AlignShape(mode) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        ops::align_shape_on_slide(shape, mode);
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            SelectTableCell(r, c) => {
                self.state.ppt_studio.selected_table_cell = Some((r, c));
                self.state.ppt_studio.sync_shape_editor_only();
                Task::none()
            }
            TableCellDraftChanged(val) => {
                self.state.ppt_studio.table_cell_draft = val.clone();
                let Some((r, c)) = self.state.ppt_studio.selected_table_cell else {
                    return Task::none();
                };
                self.state.ppt_studio.push_undo();
                if let Some(shape) = self.state.ppt_studio.selected_shape_mut()
                    && let PptVisual::Table { rows, .. } = &mut shape.visual
                    && let Some(cell) = rows.get_mut(r).and_then(|row| row.get_mut(c))
                {
                    *cell = val;
                    self.state.ppt_studio.dirty = true;
                }
                Task::none()
            }
            TableAddRow => {
                self.state.ppt_studio.push_undo();
                if let Some(shape) = self.state.ppt_studio.selected_shape_mut()
                    && let PptVisual::Table { rows, .. } = &mut shape.visual
                {
                    let cols = rows.first().map(Vec::len).unwrap_or(3);
                    rows.push(vec![String::new(); cols]);
                    self.state.ppt_studio.dirty = true;
                }
                Task::none()
            }
            TableAddCol => {
                self.state.ppt_studio.push_undo();
                if let Some(shape) = self.state.ppt_studio.selected_shape_mut()
                    && let PptVisual::Table { rows, .. } = &mut shape.visual
                {
                    let next_col = rows.first().map(Vec::len).unwrap_or(0) + 1;
                    for (ri, r) in rows.iter_mut().enumerate() {
                        r.push(if ri == 0 {
                            format!("列 {next_col}")
                        } else {
                            String::new()
                        });
                    }
                    self.state.ppt_studio.dirty = true;
                }
                Task::none()
            }
            TableDeleteRow => {
                let sel_r = self
                    .state
                    .ppt_studio
                    .selected_table_cell
                    .map(|(r, _)| r)
                    .unwrap_or(0);
                self.state.ppt_studio.push_undo();
                if let Some(shape) = self.state.ppt_studio.selected_shape_mut()
                    && let PptVisual::Table { rows, .. } = &mut shape.visual
                    && rows.len() > 1
                {
                    let target = sel_r.min(rows.len() - 1);
                    rows.remove(target);
                    self.state.ppt_studio.dirty = true;
                    self.state.ppt_studio.sync_shape_editor_only();
                }
                Task::none()
            }
            TableHeaderFill(hex) => {
                self.state.ppt_studio.push_undo();
                if let Some(shape) = self.state.ppt_studio.selected_shape_mut()
                    && let PptVisual::Table { header_fill, .. } = &mut shape.visual
                {
                    *header_fill = hex;
                    self.state.ppt_studio.dirty = true;
                }
                Task::none()
            }
            SetSlideBackground(bg) => {
                self.state.ppt_studio.push_undo();
                if let Some(slide) = self.state.ppt_studio.active_slide_mut() {
                    slide.background = bg;
                    self.state.ppt_studio.dirty = true;
                }
                Task::none()
            }
            ApplyTheme(theme) => {
                self.state.ppt_studio.push_undo();
                let n = ops::apply_theme(&mut self.state.ppt_studio.deck, theme, None);
                self.state.ppt_studio.dirty = true;
                self.state.ppt_studio.notice =
                    Some(format!("已将「{}」主题应用到全部 {n} 页", theme.label()));
                Task::none()
            }
            FooterTextChanged(v) => {
                self.state.ppt_studio.footer_draft = v;
                Task::none()
            }
            ToggleSlideNumbers => {
                self.state.ppt_studio.push_undo();
                let next = !self.state.ppt_studio.deck.show_slide_numbers;
                let ft = self.state.ppt_studio.footer_draft.clone();
                ops::apply_footer_and_numbers(&mut self.state.ppt_studio.deck, &ft, next);
                self.state.ppt_studio.dirty = true;
                self.state.ppt_studio.notice = Some(if next {
                    "已开启全稿自动页码".into()
                } else {
                    "已关闭全稿页码".into()
                });
                Task::none()
            }
            ApplyFooterNumbers => {
                self.state.ppt_studio.push_undo();
                let ft = self.state.ppt_studio.footer_draft.clone();
                let sn = self.state.ppt_studio.deck.show_slide_numbers;
                ops::apply_footer_and_numbers(&mut self.state.ppt_studio.deck, &ft, sn);
                self.state.ppt_studio.dirty = true;
                self.state.ppt_studio.notice = Some("已同步页脚与页码至全部幻灯片".into());
                Task::none()
            }
            ToggleFindBar => {
                self.state.ppt_studio.find_open = !self.state.ppt_studio.find_open;
                Task::none()
            }
            FindQueryChanged(q) => {
                self.state.ppt_studio.find_query = q;
                Task::none()
            }
            ReplaceQueryChanged(r) => {
                self.state.ppt_studio.replace_query = r;
                Task::none()
            }
            RunFind => {
                let q = self.state.ppt_studio.find_query.clone();
                let (hits, count) =
                    ops::search_replace(&mut self.state.ppt_studio.deck, &q, None, false, true);
                self.state.ppt_studio.find_hits = hits;
                self.state.ppt_studio.find_active_index = 0;
                if let Some(first) = self.state.ppt_studio.find_hits.first().cloned() {
                    self.state.ppt_studio.current_slide = first.slide_index;
                    self.state.ppt_studio.selected_shape = Some(first.shape_index);
                    self.state.ppt_studio.view_mode = PptViewMode::Stage;
                    self.state.ppt_studio.sync_editors_from_selection();
                    self.state.ppt_studio.notice = Some(format!("全稿找到 {count} 处匹配"));
                } else {
                    self.state.ppt_studio.notice = Some("未找到匹配文本".into());
                }
                Task::none()
            }
            FindStep(delta) => {
                let len = self.state.ppt_studio.find_hits.len();
                if len == 0 {
                    return self.update_ppt(RunFind);
                }
                let cur = self.state.ppt_studio.find_active_index.min(len - 1) as isize;
                let next = (cur + delta).rem_euclid(len as isize) as usize;
                self.state.ppt_studio.find_active_index = next;
                let hit = self.state.ppt_studio.find_hits[next].clone();
                self.state.ppt_studio.current_slide = hit.slide_index;
                self.state.ppt_studio.selected_shape = Some(hit.shape_index);
                self.state.ppt_studio.view_mode = PptViewMode::Stage;
                self.state.ppt_studio.sync_editors_from_selection();
                Task::none()
            }
            ReplaceAll => {
                let q = self.state.ppt_studio.find_query.clone();
                let rep = self.state.ppt_studio.replace_query.clone();
                if q.trim().is_empty() {
                    return Task::none();
                }
                self.state.ppt_studio.push_undo();
                let (_, count) = ops::search_replace(
                    &mut self.state.ppt_studio.deck,
                    &q,
                    Some(&rep),
                    false,
                    false,
                );
                if count > 0 {
                    self.state.ppt_studio.dirty = true;
                    self.state.ppt_studio.find_hits.clear();
                    self.state.ppt_studio.sync_editors_from_selection();
                    self.state.ppt_studio.notice = Some(format!("已全稿替换 {count} 处匹配"));
                } else {
                    self.state.ppt_studio.notice = Some("未找到可替换的内容".into());
                }
                Task::none()
            }
            NudgeShape { dx, dy } => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.xywh[0] =
                            (shape.xywh[0] + dx).clamp(0.0, (1.0 - shape.xywh[2]).max(0.0));
                        shape.xywh[1] =
                            (shape.xywh[1] + dy).clamp(0.0, (1.0 - shape.xywh[3]).max(0.0));
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            ResizeShape { dw, dh } => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.xywh[2] =
                            (shape.xywh[2] + dw).clamp(0.05, (1.0 - shape.xywh[0]).max(0.05));
                        shape.xywh[3] =
                            (shape.xywh[3] + dh).clamp(0.02, (1.0 - shape.xywh[1]).max(0.02));
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            NotesAction(action) => {
                let is_edit = action.is_edit();
                self.state.ppt_studio.notes_editor.perform(action);
                if is_edit {
                    let text = self.state.ppt_studio.notes_editor.text();
                    let trimmed = text.strip_suffix('\n').unwrap_or(&text).to_string();
                    if let Some(slide) = self.state.ppt_studio.active_slide_mut() {
                        slide.notes = trimmed;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                Task::none()
            }
            SetZoom(z) => {
                self.state.ppt_studio.zoom_pct = z.clamp(50, 160);
                Task::none()
            }
            AdjustZoomDelta(delta) => {
                let cur = self.state.ppt_studio.zoom_pct as i16;
                self.state.ppt_studio.zoom_pct = (cur + delta).clamp(50, 160) as u16;
                Task::none()
            }
            ToggleGuides => {
                self.state.ppt_studio.show_guides = !self.state.ppt_studio.show_guides;
                Task::none()
            }
            ToggleFormatPainter => {
                let ppt = &mut self.state.ppt_studio;
                if ppt.format_painter.is_some() {
                    ppt.format_painter = None;
                    ppt.notice = Some("已关闭格式刷".into());
                } else if let Some(s) = ppt.selected_shape() {
                    ppt.format_painter = Some(PptFormatStyle {
                        size: s.size,
                        bold: s.bold,
                        italic: s.italic,
                        underline: s.underline,
                        bullets: s.bullets,
                        align: s.align,
                        valign: s.valign,
                        color: s.fg,
                        fill: s.fill,
                        stroke: s.stroke,
                    });
                    ppt.notice = Some("格式刷已就绪：点击任意目标元素即可套用样式".into());
                } else {
                    ppt.notice = Some("请先选中一个源元素再点击格式刷".into());
                }
                Task::none()
            }
            DistributeShapesH | DistributeShapesV => {
                let horizontal = matches!(msg, DistributeShapesH);
                let ppt = &mut self.state.ppt_studio;
                let cur_slide = ppt.current_slide;
                let count = ppt
                    .deck
                    .slides
                    .get(cur_slide)
                    .map(|s| s.shapes.len())
                    .unwrap_or(0);
                if count < 3 {
                    ppt.notice = Some("当前页至少需要 3 个元素才能等距分布".into());
                    return Task::none();
                }
                ppt.push_undo();
                if let Some(slide) = ppt.deck.slides.get_mut(cur_slide) {
                    let axis = if horizontal { 0 } else { 1 };
                    let dim = if horizontal { 2 } else { 3 };
                    let mut order: Vec<usize> = (0..slide.shapes.len()).collect();
                    order.sort_by(|&a, &b| {
                        slide.shapes[a].xywh[axis]
                            .partial_cmp(&slide.shapes[b].xywh[axis])
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                    let first = slide.shapes[order[0]].xywh[axis];
                    let last_idx = *order.last().unwrap();
                    let last_end = slide.shapes[last_idx].xywh[axis]
                        + slide.shapes[last_idx].xywh[dim];
                    let total_span: f32 = order
                        .iter()
                        .map(|&i| slide.shapes[i].xywh[dim])
                        .sum();
                    let gap = (last_end - first - total_span) / (order.len() as f32 - 1.0);
                    let mut cursor = first;
                    for &idx in &order {
                        slide.shapes[idx].xywh[axis] = cursor.clamp(0.0, 0.98);
                        cursor += slide.shapes[idx].xywh[dim] + gap;
                    }
                    ppt.dirty = true;
                    ppt.notice = Some(if horizontal {
                        "已对本页元素执行水平等距分布".into()
                    } else {
                        "已对本页元素执行垂直等距分布".into()
                    });
                }
                Task::none()
            }
            StartPresentFromFirst => {
                let ppt = &mut self.state.ppt_studio;
                ppt.current_slide = 0;
                ppt.editing_shape = None;
                ppt.presenting = true;
                ppt.sync_editors_from_selection();
                Task::none()
            }
            TogglePresent => {
                self.state.ppt_studio.presenting = !self.state.ppt_studio.presenting;
                self.state.ppt_studio.editing_shape = None;
                Task::none()
            }
            TogglePresentNotes => {
                self.state.ppt_studio.present_show_notes =
                    !self.state.ppt_studio.present_show_notes;
                Task::none()
            }
            SetRibbonTab(tab) => {
                self.state.ppt_studio.ribbon_tab = tab;
                self.state.ppt_studio.context_menu = None;
                Task::none()
            }
            OpenContextMenu(menu) => {
                if let Some(sidx) = menu.shape_index {
                    self.state.ppt_studio.selected_shape = Some(sidx);
                    self.state.ppt_studio.inspector_tab = PptInspectorTab::Element;
                    self.state.ppt_studio.sync_shape_editor_only();
                }
                self.state.ppt_studio.context_menu = Some(menu);
                Task::none()
            }
            HideContextMenu => {
                self.state.ppt_studio.context_menu = None;
                Task::none()
            }
            StepFontSize(delta) => {
                if let Some(cur) = self.state.ppt_studio.selected_shape().map(|s| s.size.round() as u16) {
                    let idx = PPT_FONT_SIZES
                        .iter()
                        .enumerate()
                        .min_by_key(|&(_, &v)| v.abs_diff(cur))
                        .map(|(i, _)| i as isize)
                        .unwrap_or(3);
                    let next = (idx + delta as isize)
                        .clamp(0, (PPT_FONT_SIZES.len() - 1) as isize)
                        as usize;
                    return self.update_ppt(SetFontSize(PPT_FONT_SIZES[next] as f32));
                }
                Task::none()
            }
            TriggerAiPolish(goal) => {
                let target = self
                    .state
                    .ppt_studio
                    .current_path
                    .clone()
                    .unwrap_or_else(|| self.state.ppt_studio.display_title());
                let slide_num = self.state.ppt_studio.current_slide + 1;
                let extra = self
                    .state
                    .ppt_studio
                    .selected_shape()
                    .map(|s| format!("（当前选中元素文案：「{}」）", s.text.trim()))
                    .unwrap_or_default();
                let prompt = format!(
                    "请使用 ppt 工具对演示文稿（{target}）第 {slide_num} 页进行「{goal}」{extra}：先读取该页内容；若做整页排版/视觉重构，优先用 1280x720 SVG 设计并调用 `ppt.compose_svg({{ path, mode: \"replace\", slide: {slide_num}, svg }})` 转为原生可编辑元素；若只微调单个文案/样式则用 `ppt.update_shape`，修改后会自动实时同步到画布。"
                );
                self.state.code_chat.open = true;
                self.state.code_chat.draft = prompt.clone();
                self.state.code_chat.draft_editor = iced::widget::text_editor::Content::with_text(&prompt);
                self.state.ppt_studio.context_menu = None;
                self.state.ppt_studio.notice = Some(format!("已在右侧 AI 助手填入「{goal}」指令"));
                Task::none()
            }
            DismissNotice => {
                self.state.ppt_studio.notice = None;
                self.state.ppt_studio.error = None;
                Task::none()
            }
            Undo => {
                if self.state.ppt_studio.undo() {
                    self.state.ppt_studio.notice = Some("已撤销上一步操作".into());
                }
                Task::none()
            }
            Redo => {
                if self.state.ppt_studio.redo() {
                    self.state.ppt_studio.notice = Some("已重做操作".into());
                }
                Task::none()
            }
            ActionPoll(Err(_)) => {
                self.state.ppt_studio.action_polling = false;
                Task::none()
            }
            ActionPoll(Ok(payload)) => {
                self.state.ppt_studio.action_polling = false;
                if let Some(seq) = payload["latest_seq"].as_u64().or_else(|| payload["seq"].as_u64()) {
                    self.state.ppt_studio.action_seq = self.state.ppt_studio.action_seq.max(seq);
                }
                let Some(actions) = payload["actions"].as_array() else {
                    return Task::none();
                };
                for item in actions {
                    if let Some(seq) = item["seq"].as_u64() {
                        self.state.ppt_studio.action_seq = self.state.ppt_studio.action_seq.max(seq);
                    }
                }
                let ws = self.state.active_workspace();
                let mut tasks = Vec::new();
                for item in actions {
                    let kind = item["action"].as_str().unwrap_or("");
                    let params = &item["params"];
                    match kind {
                        "deck_updated" => {
                            let Some(raw_path) =
                                params["path"].as_str().filter(|s| !s.trim().is_empty())
                            else {
                                continue;
                            };
                            let resolved = resolve_ppt_path(&ws, raw_path);
                            let display = strip_verbatim_path(&resolved)
                                .to_string_lossy()
                                .replace('\\', "/");
                            let created = params["created"].as_bool().unwrap_or(false);
                            if created {
                                tasks.push(scan_ppt_files_task(ws.clone()));
                            }
                            let same_open =
                                self.state.ppt_studio.current_path.as_deref().is_some_and(|cur| {
                                    let a = cur.replace('\\', "/");
                                    if cfg!(windows) {
                                        a.eq_ignore_ascii_case(&display)
                                    } else {
                                        a == display
                                    }
                                });
                            let auto_open_created = created
                                && self.state.active_dock == ActiveDock::Ppt
                                && self.state.ppt_studio.current_path.is_none();
                            if same_open || auto_open_created {
                                let slide = params["slide"].as_u64().map(|v| v as usize);
                                let shape_index =
                                    params["shape_index"].as_u64().map(|v| v as usize);
                                let tool = params["tool"].as_str().unwrap_or("ppt").to_owned();
                                tasks.push(
                                    Task::future(async move {
                                        tokio::task::spawn_blocking(move || {
                                            let deck = PptDeck::open(&resolved).ok()?;
                                            Some(LoadedPptPayload {
                                                path: Some(display),
                                                deck,
                                            })
                                        })
                                        .await
                                        .ok()
                                        .flatten()
                                    })
                                    .then(move |loaded| match loaded {
                                        Some(payload) => Task::done(Message::Ppt(AiSyncedReload {
                                            payload,
                                            slide,
                                            shape_index,
                                            view_mode: None,
                                            show_notes: None,
                                            presenting: None,
                                            tool: tool.clone(),
                                            message: None,
                                        })),
                                        None => Task::none(),
                                    }),
                                );
                            }
                        }
                        "focus_view" => {
                            self.state.active_dock = ActiveDock::Ppt;
                            let slide = params["slide"].as_u64().map(|v| v as usize);
                            let shape_index = params["shape_index"].as_u64().map(|v| v as usize);
                            let view_mode = params["view_mode"]
                                .as_str()
                                .and_then(parse_ppt_view_mode);
                            let show_notes = params["show_notes"].as_bool();
                            let presenting = params["presenting"].as_bool();
                            let message = params["message"].as_str().map(str::to_owned);
                            if let Some(raw_path) =
                                params["path"].as_str().filter(|s| !s.trim().is_empty())
                            {
                                let resolved = resolve_ppt_path(&ws, raw_path);
                                let display = strip_verbatim_path(&resolved)
                                    .to_string_lossy()
                                    .replace('\\', "/");
                                let same_open = self
                                    .state
                                    .ppt_studio
                                    .current_path
                                    .as_deref()
                                    .is_some_and(|cur| {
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
                                                let deck = PptDeck::open(&resolved).ok()?;
                                                Some(LoadedPptPayload {
                                                    path: Some(display),
                                                    deck,
                                                })
                                            })
                                            .await
                                            .ok()
                                            .flatten()
                                        })
                                        .then(move |loaded| match loaded {
                                            Some(payload) => {
                                                Task::done(Message::Ppt(AiSyncedReload {
                                                    payload,
                                                    slide,
                                                    shape_index,
                                                    view_mode,
                                                    show_notes,
                                                    presenting,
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
                            self.apply_ppt_focus_params(
                                slide,
                                shape_index,
                                view_mode,
                                show_notes,
                                presenting,
                                message,
                            );
                        }
                        _ => {}
                    }
                }
                if payload["truncated"].as_bool() == Some(true)
                    && tasks.is_empty()
                    && let Some(path) = self.state.ppt_studio.current_path.clone()
                {
                    tasks.push(self.update(Message::Ppt(OpenFile(path))));
                }
                Task::batch(tasks)
            }
            AiSyncedReload {
                payload,
                slide,
                shape_index,
                view_mode,
                show_notes,
                presenting,
                tool,
                message,
            } => {
                self.state.ppt_studio.apply_ai_synced_deck(payload, &tool);
                self.apply_ppt_focus_params(
                    slide,
                    shape_index,
                    view_mode,
                    show_notes,
                    presenting,
                    message,
                );
                Task::none()
            }
        }
    }

    fn push_new_ppt_shape(&mut self, shape: PptShape, start_editing: bool) {
        self.state.ppt_studio.push_undo();
        if let Some(slide) = self.state.ppt_studio.active_slide_mut() {
            slide.shapes.push(shape);
            let idx = slide.shapes.len() - 1;
            self.state.ppt_studio.selected_shape = Some(idx);
            self.state.ppt_studio.editing_shape = start_editing.then_some(idx);
            self.state.ppt_studio.inspector_tab = PptInspectorTab::Element;
            self.state.ppt_studio.dirty = true;
            self.state.ppt_studio.sync_shape_editor_only();
        }
    }
}
