//! Embedded in-window PPT Studio (`.pptx`) update handlers.

use crate::QuickAgentApp;
use crate::kernel::{open_path_in_os, strip_verbatim_prefix};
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
            let display = strip_verbatim_path(&abs).to_string_lossy().replace('\\', "/");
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

impl QuickAgentApp {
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
                return scan;
            }
            BackToHub => {
                self.state.ppt_studio.presenting = false;
                self.state.active_dock = ActiveDock::Office;
                return Task::none();
            }
            RefreshFiles => {
                let ws = self.state.active_workspace();
                return scan_ppt_files_task(ws);
            }
            FilesScanned(files) => {
                self.state.ppt_studio.files = files;
                return Task::none();
            }
            FilterChanged(v) => {
                self.state.ppt_studio.filter = v;
                return Task::none();
            }
            SelectLeftTab(tab) => {
                self.state.ppt_studio.left_tab = tab;
                return Task::none();
            }
            ToggleLeftPanel => {
                self.state.ppt_studio.show_left_panel = !self.state.ppt_studio.show_left_panel;
                return Task::none();
            }
            ToggleInspector => {
                self.state.ppt_studio.show_inspector = !self.state.ppt_studio.show_inspector;
                return Task::none();
            }
            SelectInspectorTab(tab) => {
                self.state.ppt_studio.inspector_tab = tab;
                return Task::none();
            }
            ToggleNotesDrawer => {
                self.state.ppt_studio.show_notes = !self.state.ppt_studio.show_notes;
                return Task::none();
            }
            OpenFile(path) => {
                self.state.ppt_studio.loading = true;
                self.state.ppt_studio.error = None;
                self.state.ppt_studio.notice = None;
                let ws = self.state.active_workspace();
                return load_ppt_task(ws, path);
            }
            Loaded(res) => {
                self.state.ppt_studio.loading = false;
                match res {
                    Ok(payload) => {
                        let count = payload.deck.slides.len();
                        self.state.ppt_studio.apply_loaded(payload, false);
                        self.state.ppt_studio.notice = Some(format!("已载入演示文稿（共 {count} 页）"));
                    }
                    Err(err) => {
                        self.state.ppt_studio.error = Some(err);
                    }
                }
                return Task::none();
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
                return Task::none();
            }
            NewPathChanged(v) => {
                self.state.ppt_studio.new_file_path = v;
                return Task::none();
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
                let display = strip_verbatim_path(&abs).to_string_lossy().replace('\\', "/");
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
                return scan_ppt_files_task(ws);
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
                return Task::perform(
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
                );
            }
            Saved(res) => {
                self.state.ppt_studio.saving = false;
                match res {
                    Ok(path) => {
                        self.state.ppt_studio.current_path = Some(path.clone());
                        self.state.ppt_studio.dirty = false;
                        self.state.ppt_studio.notice = Some("已无损保存 PPTX 演示文稿".into());
                        // Re-anchor source bytes so subsequent edits diff cleanly against saved file.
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
                        }
                        let ws = self.state.active_workspace();
                        return scan_ppt_files_task(ws);
                    }
                    Err(err) => {
                        self.state.ppt_studio.error = Some(err);
                    }
                }
                return Task::none();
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
                return Task::none();
            }
            SelectSlide(idx) => {
                if idx < self.state.ppt_studio.deck.slides.len() {
                    self.state.ppt_studio.current_slide = idx;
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
                return Task::none();
            }
            PrevSlide => {
                if self.state.ppt_studio.current_slide > 0 {
                    let prev = self.state.ppt_studio.current_slide - 1;
                    return self.update_ppt(SelectSlide(prev));
                }
                return Task::none();
            }
            NextSlide => {
                if self.state.ppt_studio.current_slide + 1
                    < self.state.ppt_studio.deck.slides.len()
                {
                    let next = self.state.ppt_studio.current_slide + 1;
                    return self.update_ppt(SelectSlide(next));
                }
                return Task::none();
            }
            AddSlide => {
                self.state.ppt_studio.push_undo();
                let insert_at =
                    (self.state.ppt_studio.current_slide + 1).min(self.state.ppt_studio.deck.slides.len());
                let slide = PptSlide::titled_blank(insert_at + 1);
                self.state.ppt_studio.deck.slides.insert(insert_at, slide);
                self.state.ppt_studio.current_slide = insert_at;
                self.state.ppt_studio.selected_shape = Some(1);
                self.state.ppt_studio.editing_shape = None;
                self.state.ppt_studio.dirty = true;
                self.state.ppt_studio.sync_editors_from_selection();
                self.state.ppt_studio.notice = Some(format!("已插入第 {} 页幻灯片", insert_at + 1));
                return Task::none();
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
                return Task::none();
            }
            MoveSlideUp => {
                let idx = self.state.ppt_studio.current_slide;
                if idx > 0 {
                    self.state.ppt_studio.push_undo();
                    self.state.ppt_studio.deck.slides.swap(idx, idx - 1);
                    self.state.ppt_studio.current_slide = idx - 1;
                    self.state.ppt_studio.dirty = true;
                }
                return Task::none();
            }
            MoveSlideDown => {
                let idx = self.state.ppt_studio.current_slide;
                if idx + 1 < self.state.ppt_studio.deck.slides.len() {
                    self.state.ppt_studio.push_undo();
                    self.state.ppt_studio.deck.slides.swap(idx, idx + 1);
                    self.state.ppt_studio.current_slide = idx + 1;
                    self.state.ppt_studio.dirty = true;
                }
                return Task::none();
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
                return Task::none();
            }
            CanvasSelection(sel) => {
                self.state.ppt_studio.selected_shape = sel;
                if self.state.ppt_studio.editing_shape != sel {
                    self.state.ppt_studio.editing_shape = None;
                }
                if sel.is_some() {
                    self.state.ppt_studio.inspector_tab = PptInspectorTab::Element;
                }
                self.state.ppt_studio.sync_shape_editor_only();
                return Task::none();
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
                return Task::none();
            }
            StartEditText(explicit) => {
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
                return Task::none();
            }
            FinishEditText => {
                self.state.ppt_studio.editing_shape = None;
                return Task::none();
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
                return Task::none();
            }
            AddTextBox => {
                self.state.ppt_studio.push_undo();
                if let Some(slide) = self.state.ppt_studio.active_slide_mut() {
                    slide.shapes.push(PptShape::text_box());
                    let idx = slide.shapes.len() - 1;
                    self.state.ppt_studio.selected_shape = Some(idx);
                    self.state.ppt_studio.editing_shape = Some(idx);
                    self.state.ppt_studio.inspector_tab = PptInspectorTab::Element;
                    self.state.ppt_studio.dirty = true;
                    self.state.ppt_studio.sync_shape_editor_only();
                }
                return Task::none();
            }
            AddCardBlock => {
                self.state.ppt_studio.push_undo();
                if let Some(slide) = self.state.ppt_studio.active_slide_mut() {
                    slide.shapes.push(PptShape::card_block());
                    let idx = slide.shapes.len() - 1;
                    self.state.ppt_studio.selected_shape = Some(idx);
                    self.state.ppt_studio.editing_shape = None;
                    self.state.ppt_studio.inspector_tab = PptInspectorTab::Element;
                    self.state.ppt_studio.dirty = true;
                    self.state.ppt_studio.sync_shape_editor_only();
                }
                return Task::none();
            }
            AddOvalBadge => {
                self.state.ppt_studio.push_undo();
                if let Some(slide) = self.state.ppt_studio.active_slide_mut() {
                    slide.shapes.push(PptShape::oval_badge());
                    let idx = slide.shapes.len() - 1;
                    self.state.ppt_studio.selected_shape = Some(idx);
                    self.state.ppt_studio.editing_shape = None;
                    self.state.ppt_studio.inspector_tab = PptInspectorTab::Element;
                    self.state.ppt_studio.dirty = true;
                    self.state.ppt_studio.sync_shape_editor_only();
                }
                return Task::none();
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
                return Task::none();
            }
            ToggleBold => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.bold = !shape.bold;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                return Task::none();
            }
            ToggleBullets => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.bullets = !shape.bullets;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                return Task::none();
            }
            SetAlign(align) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.align = align;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                return Task::none();
            }
            SetFontSize(sz) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.size = sz.clamp(8.0, 120.0);
                        self.state.ppt_studio.dirty = true;
                    }
                }
                return Task::none();
            }
            SetTextColor(color) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.fg = color;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                return Task::none();
            }
            SetFillColor(fill) => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.fill = fill;
                        self.state.ppt_studio.dirty = true;
                    }
                }
                return Task::none();
            }
            SetSlideBackground(bg) => {
                self.state.ppt_studio.push_undo();
                if let Some(slide) = self.state.ppt_studio.active_slide_mut() {
                    slide.background = bg;
                    self.state.ppt_studio.dirty = true;
                }
                return Task::none();
            }
            NudgeShape { dx, dy } => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.xywh[0] = (shape.xywh[0] + dx).clamp(0.0, (1.0 - shape.xywh[2]).max(0.0));
                        shape.xywh[1] = (shape.xywh[1] + dy).clamp(0.0, (1.0 - shape.xywh[3]).max(0.0));
                        self.state.ppt_studio.dirty = true;
                    }
                }
                return Task::none();
            }
            ResizeShape { dw, dh } => {
                if self.state.ppt_studio.selected_shape.is_some() {
                    self.state.ppt_studio.push_undo();
                    if let Some(shape) = self.state.ppt_studio.selected_shape_mut() {
                        shape.xywh[2] = (shape.xywh[2] + dw).clamp(0.05, (1.0 - shape.xywh[0]).max(0.05));
                        shape.xywh[3] = (shape.xywh[3] + dh).clamp(0.04, (1.0 - shape.xywh[1]).max(0.04));
                        self.state.ppt_studio.dirty = true;
                    }
                }
                return Task::none();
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
                return Task::none();
            }
            SetZoom(z) => {
                self.state.ppt_studio.zoom_pct = z.clamp(50, 160);
                return Task::none();
            }
            TogglePresent => {
                self.state.ppt_studio.presenting = !self.state.ppt_studio.presenting;
                self.state.ppt_studio.editing_shape = None;
                return Task::none();
            }
            Undo => {
                if self.state.ppt_studio.undo() {
                    self.state.ppt_studio.notice = Some("已撤销上一步操作".into());
                }
                return Task::none();
            }
            Redo => {
                if self.state.ppt_studio.redo() {
                    self.state.ppt_studio.notice = Some("已重做操作".into());
                }
                return Task::none();
            }
        }
    }
}
