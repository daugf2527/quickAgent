//! Workspace file explorer, multi-tab preview/editor, saving, and task flow frames handlers.

use crate::QuickAgentApp;
use crate::{views};
use crate::kernel::*;
use crate::state::*;
use iced::widget::{operation, scrollable, text_editor};
use iced::Task;

pub(crate) mod quote;
mod office;
mod review;
mod work;
mod rag;

impl QuickAgentApp {
    pub(super) fn update_preview(&mut self, msg: Message) -> Task<Message> {
        if matches!(&msg, Message::PreviewFileAt { .. } | Message::SelectPreviewTab(_)
            | Message::ClosePreviewTab(_) | Message::RefreshActivePreviewTab
            | Message::TogglePreviewMarkdown | Message::ToggleEditorOverview
            | Message::PreviewEditorAction(_) | Message::EditorPage(..)) {
            if self.state.preview_selection.take().is_some() {
                crate::widgets::clear_preview_highlight();
            }
        }
        match msg {
            Message::PreviewReview(action) => self.update_preview_review(action),
            Message::PreviewOffice(action) => self.update_office_preview(action),
            Message::PreviewSelected { position, rendered } => {
                self.state.preview_selection = self.state.active_preview_tab_mut()
                    .and_then(|tab| quote::capture(tab, position, rendered));
                Task::none()
            }
            Message::DismissPreviewSelection => {
                self.state.preview_selection = None;
                Task::none()
            }
            Message::AskPreviewSelection => {
                let Some(selected) = self.state.preview_selection.take() else { return Task::none() };
                if self.state.active_dock != ActiveDock::Home || !self.state.right_open
                    || !self.state.active_preview_tab().is_some_and(|t| t.path == selected.quote.path && !t.loading) {
                    return Task::none();
                }
                let list = &mut self.state.composer_quotes;
                list.retain(|s| s.quote != selected.quote || s.anchor != selected.anchor);
                list.push(selected);
                self.state.draft_editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                crate::widgets::clear_preview_highlight();
                operation::focus("main-chat-input")
            }
            Message::RemovePreviewQuote(i) => {
                if i < self.state.composer_quotes.len() { self.state.composer_quotes.remove(i); }
                operation::focus("main-chat-input")
            }
            Message::LoadWorkspaceFiles => {
                let workspace = self.state.active_workspace();
                if self.state.workspace_files_root.as_deref() != Some(workspace.as_str()) {
                    self.state.workspace_files.clear();
                    self.state.workspace_files_root = Some(workspace.clone());
                }
                Task::perform(
                    async move {
                        let root = workspace.clone();
                        let files = tokio::task::spawn_blocking(move || list_preview_files(&root, 300))
                            .await
                            .unwrap_or_default();
                        Message::WorkspaceFilesLoaded { workspace, files }
                    },
                    |message| message,
                )
            }
            Message::WorkspaceFilesLoaded { workspace, files } => {
                if self.state.workspace_files_root.as_deref() == Some(workspace.as_str()) {
                    if self.state.active_workspace() == workspace {
                        self.state.workspace_files = files;
                    } else {
                        self.state.workspace_files_root = None;
                        self.state.workspace_files.clear();
                    }
                }
                Task::none()
            }
            Message::PreviewFile(raw) => {
                let ws = self.state.active_workspace();
                let parsed = parse_local_file_link(&raw, &ws).unwrap_or(ParsedFileLink {
                    path: strip_verbatim_prefix(&raw).replace('\\', "/"),
                    lines: None,
                });
                self.update(Message::PreviewFileAt {
                    path: parsed.path,
                    lines: parsed.lines,
                })
            }
            Message::PreviewFileAt { path, lines } => {
                let ws = self.state.active_workspace();
                self.state.preview_review.ensure(&ws).located=None;
                self.state.preview_review.ensure(&ws).desk.rag.clear();
                self.state.preview_review.ensure(&ws).desk.panel=Panel::Closed;
                let norm_path = strip_verbatim_prefix(&path).replace('\\', "/");

                // Unified React-aligned click routing:
                // 1) Supported Office documents open read-only next to chat.
                // 2) Images (raster + SVG) -> display image inline + Lightbox
                // 3) Code / Text / Markdown -> open editable code editor (or #L jump / Markdown render)
                let kind = classify_file_open_kind(&norm_path);
                let inline_office = self.state.active_dock == ActiveDock::Home && !self.state.editor_overview
                    && OfficeFormat::for_file(&norm_path).is_some();
                if let FileOpenKind::Plugin { slot_id } = kind && !inline_office {
                    return self.update(Message::OpenOfficeInWebEditor {
                        path: norm_path,
                        slot_id: slot_id.to_string(),
                    });
                }

                self.state.right_open = true;
                self.state.inspector_tab = InspectorTab::Preview;
                self.state.observer.open = false;

                let (is_img, is_svg) = match kind {
                    FileOpenKind::Image { is_svg } => (true, is_svg),
                    FileOpenKind::Code { .. } => (false, false),
                    FileOpenKind::Plugin { .. } => (false, false),
                };

                let already_loaded = if let Some(idx) = self
                    .state
                    .open_preview_tabs
                    .iter()
                    .position(|t| t.workspace == ws && t.path == norm_path)
                {
                    self.state.active_preview_idx = idx;
                    let tab = &mut self.state.open_preview_tabs[idx];
                    if lines.is_some() {
                        tab.highlight_lines = lines;
                        tab.editor_viewport.set(None);
                        tab.markdown_source = true;
                    }
                    if is_img {
                        tab.is_image = true;
                        tab.is_svg = is_svg;
                        tab.image_path = resolve_preview_image_path(Some(&ws), &norm_path);
                        tab.loading = false;
                        true
                    } else {
                        tab.doc.is_some() && !tab.loading
                    }
                } else {
                    let img_path = if is_img {
                        resolve_preview_image_path(Some(&ws), &norm_path)
                    } else {
                        None
                    };
                    self.state.open_preview_tabs.push(OpenPreviewTab {
                        office: None,
                        workspace: ws.clone(),
                        path: norm_path.clone(),
                        editor_columns: 0,
                        editor_viewport: Default::default(),
                        doc: None,
                        highlight_lines: lines,
                        is_image: is_img,
                        is_svg,
                        image_path: img_path,
                        markdown_source: lines.is_some(),
                        editor: iced::widget::text_editor::Content::new(),
                        dirty: false,
                        saving: false,
                        loading: !is_img,
                        error: None,
                    });
                    self.state.active_preview_idx = self.state.open_preview_tabs.len() - 1;
                    is_img
                };

                if already_loaded {
                    let project=self.sync_project(ws);
                    if let Some((start, _)) = lines {
                        let y = (start.saturating_sub(5) as f32)
                            * views::right_panel::PREVIEW_CODE_LINE_HEIGHT;
                        return Task::batch([project,operation::scroll_to(
                            views::right_panel::preview_code_scroll_id(),
                            scrollable::AbsoluteOffset { x: 0.0, y },
                        )]);
                    }
                    return project;
                }

                Task::batch([self.fetch_preview_tab_doc(norm_path),self.sync_project(ws)])
            }
            Message::SelectPreviewTab(idx) => {
                if self.state.open_preview_tabs.get(idx).is_some_and(|t| t.workspace == self.state.active_workspace()) {
                    self.state.active_preview_idx = idx;
                    let ws=self.state.active_workspace();
                    self.state.preview_review.ensure(&ws).desk.panel=Panel::Closed;
                    return self.restore_preview_scroll();
                }
                Task::none()
            }
            Message::ClosePreviewTab(idx) => {
                if idx < self.state.open_preview_tabs.len() {
                    self.state.open_preview_tabs.remove(idx);
                    if idx == self.state.active_preview_idx {
                        let ws = self.state.active_workspace();
                        self.state.active_preview_idx = self.state.open_preview_tabs.iter()
                            .rposition(|t| t.workspace == ws).unwrap_or(0);
                        return self.ensure_preview_catalog();
                    }
                    if self.state.open_preview_tabs.is_empty() {
                        self.state.active_preview_idx = 0;
                    } else if self.state.active_preview_idx >= self.state.open_preview_tabs.len() {
                        self.state.active_preview_idx = self.state.open_preview_tabs.len() - 1;
                    } else if idx < self.state.active_preview_idx {
                        self.state.active_preview_idx -= 1;
                    }
                }
                self.ensure_preview_catalog()
            }
            Message::RefreshActivePreviewTab => {
                let ws = self.state.active_workspace();
                if let Some(tab) = self.state.active_preview_tab_mut() {
                    let path = tab.path.clone();
                    if tab.is_image {
                        tab.image_path = resolve_preview_image_path(Some(&ws), &path);
                        return Task::none();
                    }
                    tab.loading = true;
                    tab.error = None;
                    return self.fetch_preview_tab_doc(path);
                }
                self.update(Message::LoadWorkspaceFiles)
            }
            Message::WorkspaceDocLoaded(workspace, path, Ok((doc, office))) => {
                let mut scroll_target: Option<usize> = None;
                if let Some(idx) = self
                    .state
                    .open_preview_tabs
                    .iter()
                    .position(|t| t.workspace == workspace && t.path == path)
                {
                    let tab = &mut self.state.open_preview_tabs[idx];
                    tab.loading = false;
                    tab.error = None;
                    tab.editor = iced::widget::text_editor::Content::with_text(&doc.text);
                    tab.dirty = false;
                    tab.saving = false;
                    tab.editor_columns = Self::preview_columns(&doc.text);
                    tab.editor_viewport.set(None);
                    tab.office = office;
                    tab.doc = Some(doc);
                    if idx == self.state.active_preview_idx {
                        scroll_target = tab.highlight_lines.map(|(s, _)| s);
                    }
                }
                if let Some(start) = scroll_target {
                    let y = (start.saturating_sub(5) as f32)
                        * views::right_panel::PREVIEW_CODE_LINE_HEIGHT;
                    return operation::scroll_to(
                        views::right_panel::preview_code_scroll_id(),
                        scrollable::AbsoluteOffset { x: 0.0, y },
                    );
                }
                Task::none()
            }
            Message::WorkspaceDocLoaded(workspace, path, Err(e)) => {
                if let Some(tab) = self
                    .state
                    .open_preview_tabs
                    .iter_mut()
                    .find(|t| t.workspace == workspace && t.path == path)
                {
                    tab.loading = false;
                    tab.error = Some(e.clone());
                }
                if self.state.active_workspace() == workspace { self.notify_toast(e, true) } else { Task::none() }
            }
            Message::TogglePreviewMarkdown => {
                if let Some(tab) = self.state.active_preview_tab_mut() {
                    tab.markdown_source = !tab.markdown_source;
                }
                Task::none()
            }
            Message::ToggleEditorOverview => {
                self.state.editor_overview = !self.state.editor_overview;
                Task::batch([self.restore_preview_scroll(), self.ensure_preview_catalog()])
            }
            Message::ToggleEditorChanges => {
                self.state.editor_changes_open = !self.state.editor_changes_open;
                self.restore_preview_scroll()
            }
            Message::ToggleEditorFolder(path) => {
                if !self.state.editor_collapsed_folders.remove(&path) {
                    self.state.editor_collapsed_folders.insert(path);
                }
                Task::none()
            }
            Message::ResizeEditorStack(e) => {
                self.state.editor_stack.resize(e.split, e.ratio);
                Task::none()
            }
            Message::ResizeInspectorChanges(e) => {
                self.state.inspector_changes_stack.resize(e.split, e.ratio);
                Task::none()
            }
            Message::EditorPage(direction, selecting) => {
                let Some(tab) = self.state.active_preview_tab_mut() else { return Task::none(); };
                let page = tab.editor_viewport.get().map_or(20, |v| {
                    (v.height / views::right_panel::PREVIEW_CODE_LINE_HEIGHT).floor().max(2.0) as usize - 1
                });
                let motion = if direction < 0 { text_editor::Motion::Up } else { text_editor::Motion::Down };
                for _ in 0..page {
                    tab.editor.perform(if selecting { text_editor::Action::Select(motion) } else { text_editor::Action::Move(motion) });
                }
                self.reveal_preview_cursor()
            }
            Message::PreviewEditorAction(action) => {
                let Some(tab) = self.state.active_preview_tab_mut() else { return Task::none(); };
                let is_edit = action.is_edit();
                if is_edit && !tab.doc.as_ref().is_some_and(|doc| doc.editable && !doc.binary && !doc.truncated) {
                    return Task::none();
                }
                tab.editor.perform(action);
                if is_edit {
                    let text = tab.editor.text();
                    tab.dirty = tab.doc.as_ref().is_some_and(|doc| text != doc.text);
                    tab.editor_columns = Self::preview_columns(&text);
                }
                self.reveal_preview_cursor()
            }
            Message::PreviewSaveActiveFile => {
                let root=self.state.active_workspace();
                if let Some(path)=self.state.active_preview_tab().map(|t|t.path.clone()){
                    let desk=&mut self.state.preview_review.ensure(&root).desk;
                    if desk.guard().is_err() || desk.locked(&root,&path).unwrap_or(true) {
                        return self.notify_toast("有锁定内容或审阅记录已变化，请在意见页核对",true);
                    }
                }
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接，无法保存文件", true);
                };
                let ws = self.state.active_workspace();
                let Some(tab) = self.state.active_preview_tab_mut() else {
                    return Task::none();
                };
                if tab.saving || !tab.dirty || !tab.doc.as_ref().is_some_and(|doc| doc.editable && !doc.binary && !doc.truncated) {
                    return Task::none();
                }
                let path = tab.path.clone();
                let base_ver = tab.doc.as_ref().map(|d| d.version.clone()).unwrap_or_default();
                let next_text = tab.editor.text();
                tab.saving = true;
                Task::perform(
                    async move {
                        let p_clone = path.clone();
                        let snapshot = next_text.clone();
                        let root = ws.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            client
                                .patch_workspace_doc(Some(&root), &p_clone, &base_ver, &next_text, false)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                        (ws, path, snapshot, res)
                    },
                    |(ws, path, snapshot, res)| Message::PreviewFileSaved(ws, path, snapshot, res),
                )
            }
            Message::PreviewFileSaved(workspace, path, saved_text, res) => {
                let mut notice = None;
                if let Some(tab) = self
                    .state
                    .open_preview_tabs
                    .iter_mut()
                    .find(|t| t.workspace == workspace && t.path == path)
                {
                    tab.saving = false;
                    match res {
                        Ok(resp) => {
                            tab.dirty = tab.editor.text() != saved_text;
                            if let Some(doc) = &mut tab.doc {
                                doc.version = resp.version;
                                doc.bytes = resp.bytes;
                                doc.line_ending = resp.line_ending;
                                doc.text = saved_text;
                            }
                            notice = Some((format!("已保存 {}", workspace_basename(&path)), false));
                        }
                        Err(err) => {
                            notice = Some((format!("保存失败：{err}"), true));
                        }
                    }
                }
                if let Some((msg, is_err)) = notice {
                    self.notify_toast(msg, is_err)
                } else {
                    Task::none()
                }
            }

            // FlowView
            Message::LoadTaskFrames => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                let workspace = self.state.active_workspace();
                self.state.flow.loading = true;
                self.state.flow.task_id = Some(tid.clone());
                self.state.flow.turn_statuses.clear();
                self.state.flow.turn_status_error = None;
                let frame_client = client.clone();
                let frame_task = tid.clone();
                let turn_task = tid.clone();
                Task::batch([
                    Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                frame_client.get_task_frames(&frame_task).unwrap_or_default()
                            })
                            .await
                            .unwrap_or_default()
                        },
                        Message::TaskFramesLoaded,
                    ),
                    Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                client.get_blueprint_task_turns(&workspace, &turn_task)
                                    .map_err(|error| format!("{error:#}"))
                            })
                            .await
                            .unwrap_or_else(|error| Err(format!("{error}")))
                        },
                        |result| Message::BlueprintTaskTurnsLoaded { task_id: tid, result },
                    ),
                ])
            }
            Message::TaskFramesLoaded(frames) => {
                self.state.flow.loading = false;
                self.state.flow.frames = frames;
                Task::none()
            }
            Message::BlueprintTaskTurnsLoaded { task_id, result } => {
                if self.state.active_task_id.as_deref() == Some(task_id.as_str()) {
                    match result {
                        Ok(turns) => self.state.flow.turn_statuses = turns,
                        Err(error) => self.state.flow.turn_status_error = Some(error),
                    }
                }
                Task::none()
            }
            Message::SelectFlowTurn(t) => {
                self.state.flow.selected_turn = t;
                self.state.flow.selected_frame_id = None;
                Task::none()
            }
            Message::SelectFlowFrame(id) => {
                self.state.flow.selected_frame_id = id;
                Task::none()
            }

            // Observer Drawer & Live Conversation
            _ => unreachable!("message routed to wrong domain handler"),
        }
    }

    pub(super) fn preview_columns(text: &str) -> usize {
        text.lines().map(views::preview_editor::columns).max().unwrap_or_default()
    }

    pub(super) fn restore_preview_scroll(&self) -> Task<Message> {
        let Some(tab) = self.state.active_preview_tab() else { return Task::none(); };
        let offset = tab.editor_viewport.get().map_or_else(|| scrollable::AbsoluteOffset {
            x: 0.0,
            y: tab.highlight_lines.map_or(0.0, |(start, _)| (start.saturating_sub(5) as f32)
                * views::right_panel::PREVIEW_CODE_LINE_HEIGHT),
        }, |v| scrollable::AbsoluteOffset { x: v.x, y: v.y });
        operation::scroll_to(views::right_panel::preview_code_scroll_id(), offset)
    }

    pub(super) fn reveal_preview_cursor(&self) -> Task<Message> {
        let Some(tab) = self.state.active_preview_tab() else { return Task::none(); };
        let Some(v) = tab.editor_viewport.get() else { return Task::none(); };
        let pos = tab.editor.cursor().position;
        let row_h = views::right_panel::PREVIEW_CODE_LINE_HEIGHT;
        let row_top = views::preview_editor::INSET + pos.line as f32 * row_h;
        let mut offset = scrollable::AbsoluteOffset { x: v.x, y: v.y };
        if row_top < v.y {
            offset.y = (row_top - row_h).max(0.0);
        } else if row_top + row_h + 12.0 > v.y + v.height {
            offset.y = row_top + row_h + 12.0 - v.height;
        }
        if offset.y != v.y {
            return operation::scroll_to(views::right_panel::preview_code_scroll_id(), offset);
        }
        Task::none()
    }


    pub(super) fn ensure_preview_catalog(&mut self) -> Task<Message> {
        let browsing = self.state.editor_overview
            || (self.state.right_open && self.state.inspector_tab == InspectorTab::Preview
                && self.state.active_preview_tab().is_none());
        if browsing && self.state.workspace_files_root.as_deref() != Some(self.state.active_workspace().as_str()) {
            self.update(Message::LoadWorkspaceFiles)
        } else {
            Task::none()
        }
    }

    pub(super) fn fetch_preview_tab_doc(&self, path: String) -> Task<Message> {
        let workspace = self.state.active_workspace();
        if let Some(format) = OfficeFormat::for_file(&path) {
            let ws = workspace.clone();
            let raw = path.clone();
            let source = self.state.client.clone().zip(self.state.active_task_id.clone());
            return Task::perform(async move {
                let result = tokio::task::spawn_blocking(move || {
                    let bytes = if let Some((client, tid)) = source {
                        client.download_workspace_file_bytes(&tid, &raw)
                            .map_err(|e| format!("读取文件失败，{e:#}"))?
                    } else {
                        let file = resolve_workspace_file_within_root(&ws, &raw).map_err(|e| e.to_string())?;
                        std::fs::read(file).map_err(|e| format!("读取文件失败，{e}"))?
                    };
                    quote::office_bytes(format, raw, bytes)
                })
                    .await.unwrap_or_else(|e| Err(e.to_string()));
                Message::WorkspaceDocLoaded(workspace, path, result)
            }, |msg| msg);
        }
        let (Some(client), Some(tid)) =
            (self.state.client.clone(), self.state.active_task_id.clone())
        else {
            let ws = self.state.active_workspace();
            let req_path = path.clone();
            return Task::perform(
                async move {
                    let p2 = req_path.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        let text = read_repo_file_text(&ws, &p2);
                        let bytes = text.len();
                        Ok(WorkspaceDoc {
                            path: p2,
                            version: compute_doc_version(text.as_bytes()),
                            bytes,
                            line_ending: "\n".into(),
                            truncated: false,
                            binary: false,
                            editable: true,
                            text,
                        })
                    })
                    .await
                    .unwrap_or_else(|e| Err(format!("{e}")));
                    (req_path, res)
                },
                move |(p, r)| Message::WorkspaceDocLoaded(workspace.clone(), p, r.map(|doc| (doc, None))),
            );
        };
        let req_path = path.clone();
        Task::perform(
            async move {
                let p2 = req_path.clone();
                let res = tokio::task::spawn_blocking(move || {
                    client
                        .read_workspace_doc(&tid, &p2)
                        .map_err(|e| format!("{e:#}"))
                })
                .await
                .unwrap_or_else(|e| Err(format!("{e}")));
                (req_path, res)
            },
            move |(p, r)| Message::WorkspaceDocLoaded(workspace.clone(), p, r.map(|doc| (doc, None))),
        )
    }

}
