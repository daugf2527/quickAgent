//! Zed / VSCode-style code editor & multi-level lazy workspace explorer update handlers.

use crate::QuickAgentApp;
use crate::kernel::*;
use crate::state::*;
use crate::views;
use iced::Task;
use iced::widget::{operation, scrollable, text_editor};

impl QuickAgentApp {
    pub(super) fn load_workspace_dir_task(&mut self, workspace: String, rel_dir: String) -> Task<Message> {
        self.state.editor.loading_dirs.insert(rel_dir.clone());
        Task::perform(
            async move {
                let ws_c = workspace.clone();
                let rd_c = rel_dir.clone();
                let entries = tokio::task::spawn_blocking(move || list_workspace_dir(&ws_c, &rd_c))
                    .await
                    .unwrap_or_default();
                Message::Editor(EditorMessage::DirLoaded {
                    workspace,
                    rel_dir,
                    entries,
                })
            },
            |m| m,
        )
    }

    pub(super) fn load_workspace_git_status_task(&self, workspace: String) -> Task<Message> {
        Task::perform(
            async move {
                let ws_c = workspace.clone();
                let status = tokio::task::spawn_blocking(move || detect_workspace_git_status(&ws_c))
                    .await
                    .unwrap_or_default();
                Message::Editor(EditorMessage::GitStatusLoaded { workspace, status })
            },
            |m| m,
        )
    }

    pub(super) fn ensure_editor_tree_loaded(&mut self) -> Task<Message> {
        let ws = self.state.active_session_workspace();
        if ws.trim().is_empty() {
            return Task::none();
        }
        let changed_ws = self.state.editor.tree_root.as_deref() != Some(ws.as_str());
        if changed_ws {
            self.state.editor.reset_for_workspace(ws.clone());
        }
        let needs_root = !self.state.editor.dir_children.contains_key("")
            && !self.state.editor.loading_dirs.contains("");
        if changed_ws || needs_root {
            let t_root = self.load_workspace_dir_task(ws.clone(), String::new());
            let t_git = self.load_workspace_git_status_task(ws);
            return Task::batch([t_root, t_git]);
        }
        Task::none()
    }

    pub(super) fn push_active_tab_undo(&mut self) {
        let Some(tab) = self.state.active_preview_tab_mut() else {
            return;
        };
        let snap = tab.editor.text();
        if tab.undo_stack.last().is_some_and(|prev| prev == &snap) {
            return;
        }
        tab.undo_stack.push(snap);
        if tab.undo_stack.len() > 100 {
            tab.undo_stack.remove(0);
        }
        tab.redo_stack.clear();
    }

    pub(super) fn scroll_preview_to_line(&self, line_1based: usize) -> Task<Message> {
        let y = (line_1based.saturating_sub(5) as f32) * views::right_panel::PREVIEW_CODE_LINE_HEIGHT;
        operation::scroll_to(
            views::right_panel::preview_code_scroll_id(),
            scrollable::AbsoluteOffset { x: 0.0, y },
        )
    }

    pub(super) fn update_editor(&mut self, msg: EditorMessage) -> Task<Message> {
        if !matches!(
            msg,
            EditorMessage::OpenTreeContextMenu { .. } | EditorMessage::LspPollEvents
        ) {
            self.state.editor.tree_context_menu = None;
        }
        let msg = match self.update_editor_lsp_and_advanced(msg) {
            Ok(task) => return task,
            Err(remaining) => remaining,
        };
        use EditorMessage::*;
        match msg {
            RefreshTree => {
                let ws = self.state.active_session_workspace();
                if ws.trim().is_empty() {
                    return Task::none();
                }
                if self.state.editor.tree_root.as_deref() != Some(ws.as_str()) {
                    self.state.editor.reset_for_workspace(ws.clone());
                }
                let mut dirs: Vec<String> = self.state.editor.expanded_dirs.iter().cloned().collect();
                if !dirs.iter().any(|d| d.is_empty()) {
                    dirs.push(String::new());
                }
                let mut tasks: Vec<Task<Message>> = dirs
                    .into_iter()
                    .map(|rel| self.load_workspace_dir_task(ws.clone(), rel))
                    .collect();
                tasks.push(self.load_workspace_git_status_task(ws));
                Task::batch(tasks)
            }
            ToggleDir(rel) => {
                let ws = self.state.active_session_workspace();
                self.state.editor.selected_tree_path = Some(rel.clone());
                self.state.editor.selected_tree_is_dir = true;
                if self.state.editor.expanded_dirs.contains(&rel) {
                    self.state.editor.expanded_dirs.remove(&rel);
                    Task::none()
                } else {
                    self.state.editor.expanded_dirs.insert(rel.clone());
                    if !self.state.editor.dir_children.contains_key(&rel) {
                        self.load_workspace_dir_task(ws, rel)
                    } else {
                        Task::none()
                    }
                }
            }
            DirLoaded {
                workspace,
                rel_dir,
                entries,
            } => {
                self.state.editor.loading_dirs.remove(&rel_dir);
                if self.state.active_session_workspace() == workspace {
                    self.state.editor.tree_root = Some(workspace);
                    self.state.editor.dir_children.insert(rel_dir, entries);
                }
                Task::none()
            }
            GitStatusLoaded { workspace, status } => {
                if self.state.active_session_workspace() == workspace {
                    self.state.editor.git_status = status;
                }
                Task::none()
            }
            CollapseAllDirs => {
                self.state.editor.expanded_dirs.clear();
                self.state.editor.expanded_dirs.insert(String::new());
                Task::none()
            }
            SelectTreeEntry { path, is_dir } => {
                self.state.editor.selected_tree_path = Some(path);
                self.state.editor.selected_tree_is_dir = is_dir;
                Task::none()
            }
            RevealPathInTree(rel_path) => {
                let ws = self.state.active_session_workspace();
                let norm = rel_path.trim_matches('/').replace('\\', "/");
                if norm.is_empty() {
                    return Task::none();
                }
                self.state.editor.sidebar_tab = EditorSidebarTab::Explorer;
                self.state.editor.tree_filter.clear();
                self.state.editor.tree_filter_hits.clear();
                self.state.editor.right_show_explorer = !self.state.editor_overview;
                let mut tasks = vec![self.ensure_editor_tree_loaded()];
                let mut accum = String::new();
                for seg in norm.split('/') {
                    if !accum.is_empty() {
                        accum.push('/');
                    }
                    accum.push_str(seg);
                    self.state.editor.expanded_dirs.insert(accum.clone());
                    if !self.state.editor.dir_children.contains_key(&accum) {
                        tasks.push(self.load_workspace_dir_task(ws.clone(), accum.clone()));
                    }
                }
                self.state.editor.selected_tree_path = Some(norm);
                self.state.editor.selected_tree_is_dir = true;
                Task::batch(tasks)
            }
            ToggleRightExplorer => {
                self.state.editor.right_show_explorer = !self.state.editor.right_show_explorer;
                if self.state.editor.right_show_explorer {
                    self.ensure_editor_tree_loaded()
                } else {
                    Task::none()
                }
            }
            SetSidebarTab(tab) => {
                self.state.editor.sidebar_tab = tab;
                if tab == EditorSidebarTab::Explorer {
                    self.ensure_editor_tree_loaded()
                } else {
                    Task::none()
                }
            }
            TreeFilterChanged(query) => {
                self.state.editor.tree_filter = query.clone();
                if query.trim().is_empty() {
                    self.state.editor.tree_filter_hits.clear();
                    return Task::none();
                }
                let ws = self.state.active_session_workspace();
                Task::perform(
                    async move {
                        let ws_c = ws.clone();
                        let q_c = query.clone();
                        let hits = tokio::task::spawn_blocking(move || {
                            search_workspace_files_fuzzy(&ws_c, &q_c, 80)
                        })
                        .await
                        .unwrap_or_default();
                        Message::Editor(TreeFilterLoaded {
                            workspace: ws,
                            query,
                            hits,
                        })
                    },
                    |m| m,
                )
            }
            TreeFilterLoaded {
                workspace,
                query,
                hits,
            } => {
                if self.state.active_session_workspace() == workspace
                    && self.state.editor.tree_filter == query
                {
                    self.state.editor.tree_filter_hits = hits;
                }
                Task::none()
            }

            StartNewFile(parent) => {
                let target = if parent.is_empty() {
                    self.state.editor.target_parent_dir()
                } else {
                    parent
                };
                self.state.editor.sidebar_tab = EditorSidebarTab::Explorer;
                self.state.editor.inline_fs_op = Some(InlineFsOp::NewFile {
                    parent_dir: target,
                    draft: String::new(),
                });
                Task::none()
            }
            StartNewFolder(parent) => {
                let target = if parent.is_empty() {
                    self.state.editor.target_parent_dir()
                } else {
                    parent
                };
                self.state.editor.sidebar_tab = EditorSidebarTab::Explorer;
                self.state.editor.inline_fs_op = Some(InlineFsOp::NewFolder {
                    parent_dir: target,
                    draft: String::new(),
                });
                Task::none()
            }
            StartRename(old_path) => {
                self.state.editor.sidebar_tab = EditorSidebarTab::Explorer;
                self.state.editor.inline_fs_op = Some(InlineFsOp::Rename {
                    draft: old_path.clone(),
                    old_path,
                });
                Task::none()
            }
            InlineFsDraftChanged(val) => {
                if let Some(op) = &mut self.state.editor.inline_fs_op {
                    match op {
                        InlineFsOp::NewFile { draft, .. }
                        | InlineFsOp::NewFolder { draft, .. }
                        | InlineFsOp::Rename { draft, .. } => *draft = val,
                    }
                }
                Task::none()
            }
            CancelInlineFs => {
                self.state.editor.inline_fs_op = None;
                Task::none()
            }
            CommitInlineFs => {
                let Some(op) = self.state.editor.inline_fs_op.take() else {
                    return Task::none();
                };
                let ws = self.state.active_session_workspace();
                match op {
                    InlineFsOp::NewFile { parent_dir, draft } => {
                        let clean = draft.trim().replace('\\', "/");
                        if clean.is_empty() {
                            return Task::none();
                        }
                        let rel = if parent_dir.is_empty() || clean.contains('/') {
                            clean
                        } else {
                            format!("{parent_dir}/{clean}")
                        };
                        match create_workspace_file(&ws, &rel) {
                            Ok(created) => {
                                let pdir = created
                                    .rsplit_once('/')
                                    .map_or(String::new(), |(p, _)| p.to_owned());
                                if !pdir.is_empty() {
                                    self.state.editor.expanded_dirs.insert(pdir.clone());
                                }
                                self.state.editor.right_show_explorer = false;
                                let t_refresh = self.update_editor(RefreshTree);
                                let t_open = self.update(Message::PreviewFile(created.clone()));
                                let t_toast = self.notify_toast(format!("已新建文件 {created}"), false);
                                Task::batch([t_refresh, t_open, t_toast])
                            }
                            Err(e) => self.notify_toast(format!("新建文件失败：{e:#}"), true),
                        }
                    }
                    InlineFsOp::NewFolder { parent_dir, draft } => {
                        let clean = draft.trim().replace('\\', "/");
                        if clean.is_empty() {
                            return Task::none();
                        }
                        let rel = if parent_dir.is_empty() || clean.contains('/') {
                            clean
                        } else {
                            format!("{parent_dir}/{clean}")
                        };
                        match create_workspace_folder(&ws, &rel) {
                            Ok(created) => {
                                self.state.editor.expanded_dirs.insert(created.clone());
                                self.state.editor.selected_tree_path = Some(created.clone());
                                self.state.editor.selected_tree_is_dir = true;
                                let t_refresh = self.update_editor(RefreshTree);
                                let t_toast = self.notify_toast(format!("已新建文件夹 {created}"), false);
                                Task::batch([t_refresh, t_toast])
                            }
                            Err(e) => self.notify_toast(format!("新建文件夹失败：{e:#}"), true),
                        }
                    }
                    InlineFsOp::Rename { old_path, draft } => {
                        let clean = draft.trim().replace('\\', "/");
                        if clean.is_empty() || clean == old_path {
                            return Task::none();
                        }
                        match rename_workspace_entry(&ws, &old_path, &clean) {
                            Ok(new_rel) => {
                                for tab in &mut self.state.open_preview_tabs {
                                    if tab.path == old_path {
                                        tab.diff = None;
                                        tab.path = new_rel.clone();
                                    } else if let Some(rest) =
                                        tab.path.strip_prefix(&format!("{old_path}/"))
                                    {
                                        tab.diff = None;
                                        tab.path = format!("{new_rel}/{rest}");
                                    }
                                }
                                self.state.editor.selected_tree_path = Some(new_rel.clone());
                                let t_refresh = self.update_editor(RefreshTree);
                                let t_toast = self.notify_toast(format!("已重命名为 {new_rel}"), false);
                                Task::batch([t_refresh, t_toast])
                            }
                            Err(e) => self.notify_toast(format!("重命名失败：{e:#}"), true),
                        }
                    }
                }
            }
            RequestDeleteEntry(path, is_dir) => {
                let kind = if is_dir { "文件夹及其全部内容" } else { "文件" };
                self.update(Message::RequestConfirm(ConfirmDialogState {
                    title: format!("删除工作区{kind}？"),
                    body: format!("确定永久删除 `{path}` 吗？此操作无法撤销。"),
                    confirm_label: "确认删除".into(),
                    action: ConfirmAction::DeleteWorkspaceEntry(path),
                }))
            }
            RevealInSystemExplorer(rel_path) => {
                let ws = self.state.active_session_workspace();
                if let Ok((abs, _)) = resolve_workspace_rel(&ws, &rel_path, true) {
                    let target = if abs.is_dir() {
                        abs
                    } else {
                        abs.parent().map(std::path::Path::to_path_buf).unwrap_or(abs)
                    };
                    if let Err(e) = open_path_in_os(&target) {
                        return self.notify_toast(format!("打开目录失败：{e:#}"), true);
                    }
                }
                Task::none()
            }

            GlobalQueryChanged(q) => {
                self.state.editor.global_query = q;
                Task::none()
            }
            ToggleGlobalCase => {
                self.state.editor.global_case_sensitive = !self.state.editor.global_case_sensitive;
                if !self.state.editor.global_query.trim().is_empty() {
                    self.update_editor(RunGlobalSearch)
                } else {
                    Task::none()
                }
            }
            RunGlobalSearch => {
                let query = self.state.editor.global_query.trim().to_owned();
                if query.is_empty() {
                    self.state.editor.global_results.clear();
                    self.state.editor.global_searching = false;
                    return Task::none();
                }
                let ws = self.state.active_session_workspace();
                let cs = self.state.editor.global_case_sensitive;
                self.state.editor.global_searching = true;
                Task::perform(
                    async move {
                        let ws_c = ws.clone();
                        let q_c = query.clone();
                        let groups = tokio::task::spawn_blocking(move || {
                            search_workspace_text(&ws_c, &q_c, cs, 240)
                        })
                        .await
                        .unwrap_or_default();
                        Message::Editor(GlobalSearchLoaded {
                            workspace: ws,
                            query,
                            groups,
                        })
                    },
                    |m| m,
                )
            }
            GlobalSearchLoaded {
                workspace,
                query,
                groups,
            } => {
                if self.state.active_session_workspace() == workspace
                    && self.state.editor.global_query.trim() == query
                {
                    self.state.editor.global_searching = false;
                    self.state.editor.global_results = groups;
                }
                Task::none()
            }

            OpenQuickOpen => {
                self.state.editor.quick_open_visible = true;
                self.state.editor.quick_open_selected = 0;
                let query = self.state.editor.quick_open_query.clone();
                let ws = self.state.active_session_workspace();
                Task::perform(
                    async move {
                        let ws_c = ws.clone();
                        let q_c = query.clone();
                        let results = tokio::task::spawn_blocking(move || {
                            search_workspace_files_fuzzy(&ws_c, &q_c, 36)
                        })
                        .await
                        .unwrap_or_default();
                        Message::Editor(QuickOpenLoaded {
                            workspace: ws,
                            query,
                            results,
                        })
                    },
                    |m| m,
                )
            }
            CloseQuickOpen => {
                self.state.editor.quick_open_visible = false;
                Task::none()
            }
            QuickOpenQueryChanged(query) => {
                self.state.editor.quick_open_query = query.clone();
                self.state.editor.quick_open_selected = 0;
                let ws = self.state.active_session_workspace();
                Task::perform(
                    async move {
                        let ws_c = ws.clone();
                        let q_c = query.clone();
                        let results = tokio::task::spawn_blocking(move || {
                            search_workspace_files_fuzzy(&ws_c, &q_c, 36)
                        })
                        .await
                        .unwrap_or_default();
                        Message::Editor(QuickOpenLoaded {
                            workspace: ws,
                            query,
                            results,
                        })
                    },
                    |m| m,
                )
            }
            QuickOpenLoaded {
                workspace,
                query,
                results,
            } => {
                if self.state.active_session_workspace() == workspace
                    && self.state.editor.quick_open_query == query
                {
                    self.state.editor.quick_open_results = results;
                    self.state.editor.quick_open_selected = 0;
                }
                Task::none()
            }
            QuickOpenStep(delta) => {
                let len = self.state.editor.quick_open_results.len();
                if len > 0 {
                    let cur = self.state.editor.quick_open_selected as i32;
                    let next = (cur + delta).rem_euclid(len as i32) as usize;
                    self.state.editor.quick_open_selected = next;
                }
                Task::none()
            }
            QuickOpenConfirm(explicit) => {
                let chosen = explicit.or_else(|| {
                    self.state
                        .editor
                        .quick_open_results
                        .get(self.state.editor.quick_open_selected)
                        .cloned()
                });
                self.state.editor.quick_open_visible = false;
                if let Some(path) = chosen {
                    self.state.editor.right_show_explorer = false;
                    self.update(Message::PreviewFile(path))
                } else {
                    Task::none()
                }
            }

            OpenFind { with_replace } => {
                self.state.editor.find_open = true;
                self.state.editor.replace_open = with_replace || self.state.editor.replace_open;
                self.state.editor.goto_line_open = false;
                if let Some((sel_opt, txt)) = self.state.active_preview_tab().map(|tab| {
                    let sel = tab
                        .editor
                        .selection()
                        .filter(|s| !s.trim().is_empty() && !s.contains('\n'));
                    (sel, tab.editor.text())
                }) {
                    if let Some(sel) = sel_opt {
                        self.state.editor.find_query = sel;
                    }
                    self.state.editor.recompute_find_matches(&txt);
                }
                Task::none()
            }
            CloseFind => {
                self.state.editor.find_open = false;
                self.state.editor.replace_open = false;
                self.state.editor.find_matches.clear();
                Task::none()
            }
            FindQueryChanged(q) => {
                self.state.editor.find_query = q;
                self.state.editor.find_current = 0;
                if let Some(tab) = self.state.active_preview_tab() {
                    let txt = tab.editor.text();
                    self.state.editor.recompute_find_matches(&txt);
                }
                self.focus_current_find_match()
            }
            ReplaceQueryChanged(q) => {
                self.state.editor.replace_query = q;
                Task::none()
            }
            ToggleFindCase => {
                self.state.editor.find_case_sensitive = !self.state.editor.find_case_sensitive;
                if let Some(tab) = self.state.active_preview_tab() {
                    let txt = tab.editor.text();
                    self.state.editor.recompute_find_matches(&txt);
                }
                self.focus_current_find_match()
            }
            FindStep(delta) => {
                let len = self.state.editor.find_matches.len();
                if len == 0 {
                    return Task::none();
                }
                let next = (self.state.editor.find_current as i32 + delta).rem_euclid(len as i32) as usize;
                self.state.editor.find_current = next;
                self.focus_current_find_match()
            }
            ReplaceCurrent => {
                let query = self.state.editor.find_query.clone();
                if query.is_empty() || self.state.editor.find_matches.is_empty() {
                    return Task::none();
                }
                let idx = self.state.editor.find_current.min(self.state.editor.find_matches.len() - 1);
                let (target_line, col_chars, len_chars) = self.state.editor.find_matches[idx];
                let repl = self.state.editor.replace_query.clone();
                let Some(tab) = self.state.active_preview_tab() else {
                    return Task::none();
                };
                if !tab.doc.as_ref().is_some_and(|d| d.editable && !d.binary && !d.truncated) {
                    return self.notify_toast("当前文件不可编辑", true);
                }
                let current_text = tab.editor.text();
                let mut lines: Vec<String> = current_text.split('\n').map(str::to_owned).collect();
                if let Some(line) = lines.get_mut(target_line.saturating_sub(1)) {
                    let start_b = line
                        .char_indices()
                        .nth(col_chars)
                        .map(|(b, _)| b)
                        .unwrap_or(line.len());
                    let end_b = line
                        .char_indices()
                        .nth(col_chars + len_chars)
                        .map(|(b, _)| b)
                        .unwrap_or(line.len());
                    if start_b <= end_b {
                        self.push_active_tab_undo();
                        line.replace_range(start_b..end_b, &repl);
                        let next_text = lines.join("\n");
                        if let Some(tab) = self.state.active_preview_tab_mut() {
                            tab.editor = text_editor::Content::with_text(&next_text);
                            tab.dirty = tab.doc.as_ref().is_some_and(|d| next_text != d.text);
                            tab.editor_columns = Self::preview_columns(&next_text);
                        }
                        self.state.editor.recompute_find_matches(&next_text);
                        return self.focus_current_find_match();
                    }
                }
                Task::none()
            }
            ReplaceAll => {
                let query = self.state.editor.find_query.clone();
                if query.is_empty() {
                    return Task::none();
                }
                let repl = self.state.editor.replace_query.clone();
                let cs = self.state.editor.find_case_sensitive;
                let Some(tab) = self.state.active_preview_tab() else {
                    return Task::none();
                };
                if !tab.doc.as_ref().is_some_and(|d| d.editable && !d.binary && !d.truncated) {
                    return self.notify_toast("当前文件不可编辑", true);
                }
                let orig = tab.editor.text();
                let (next_text, count) = replace_all_text(&orig, &query, &repl, cs);
                if count == 0 {
                    return Task::none();
                }
                self.push_active_tab_undo();
                if let Some(tab) = self.state.active_preview_tab_mut() {
                    tab.editor = text_editor::Content::with_text(&next_text);
                    tab.dirty = tab.doc.as_ref().is_some_and(|d| next_text != d.text);
                    tab.editor_columns = Self::preview_columns(&next_text);
                }
                self.state.editor.recompute_find_matches(&next_text);
                self.notify_toast(format!("已替换 {count} 处匹配"), false)
            }

            OpenGotoLine => {
                self.state.editor.goto_line_open = true;
                self.state.editor.find_open = false;
                self.state.editor.goto_line_draft.clear();
                Task::none()
            }
            CloseGotoLine => {
                self.state.editor.goto_line_open = false;
                Task::none()
            }
            GotoLineDraftChanged(v) => {
                self.state.editor.goto_line_draft = v;
                Task::none()
            }
            GotoLineConfirm => {
                let raw = self.state.editor.goto_line_draft.trim().to_owned();
                self.state.editor.goto_line_open = false;
                let Ok(line) = raw.parse::<usize>() else {
                    return Task::none();
                };
                if line == 0 {
                    return Task::none();
                }
                if let Some(tab) = self.state.active_preview_tab_mut() {
                    let max_line = tab.editor.line_count().max(1);
                    let target = line.min(max_line);
                    tab.highlight_lines = Some((target, target));
                    tab.markdown_source = true;
                    return self.scroll_preview_to_line(target);
                }
                Task::none()
            }

            Undo => {
                let Some(tab) = self.state.active_preview_tab_mut() else {
                    return Task::none();
                };
                if let Some(prev) = tab.undo_stack.pop() {
                    let cur = tab.editor.text();
                    tab.redo_stack.push(cur);
                    tab.editor = text_editor::Content::with_text(&prev);
                    tab.dirty = tab.doc.as_ref().is_some_and(|d| prev != d.text);
                    tab.editor_columns = Self::preview_columns(&prev);
                }
                Task::none()
            }
            Redo => {
                let Some(tab) = self.state.active_preview_tab_mut() else {
                    return Task::none();
                };
                if let Some(next) = tab.redo_stack.pop() {
                    let cur = tab.editor.text();
                    tab.undo_stack.push(cur);
                    tab.editor = text_editor::Content::with_text(&next);
                    tab.dirty = tab.doc.as_ref().is_some_and(|d| next != d.text);
                    tab.editor_columns = Self::preview_columns(&next);
                }
                Task::none()
            }
            InsertTabIndent => {
                let editable = self
                    .state
                    .active_preview_tab()
                    .and_then(|t| t.doc.as_ref())
                    .is_some_and(|d| d.editable && !d.binary && !d.truncated);
                if !editable {
                    return Task::none();
                }
                self.push_active_tab_undo();
                if let Some(tab) = self.state.active_preview_tab_mut() {
                    tab.editor.perform(text_editor::Action::Edit(
                        text_editor::Edit::Paste(std::sync::Arc::new("    ".to_owned())),
                    ));
                    let txt = tab.editor.text();
                    tab.dirty = tab.doc.as_ref().is_some_and(|d| txt != d.text);
                    tab.editor_columns = Self::preview_columns(&txt);
                }
                self.reveal_preview_cursor()
            }
            InsertNewlineIndent => {
                let editable = self
                    .state
                    .active_preview_tab()
                    .and_then(|t| t.doc.as_ref())
                    .is_some_and(|d| d.editable && !d.binary && !d.truncated);
                if !editable {
                    return Task::none();
                }
                self.push_active_tab_undo();
                if let Some(tab) = self.state.active_preview_tab_mut() {
                    let cur_line = tab.editor.cursor().position.line;
                    let indent: String = tab
                        .editor
                        .line(cur_line)
                        .map(|l| {
                            l.text
                                .chars()
                                .take_while(|c| *c == ' ' || *c == '\t')
                                .collect()
                        })
                        .unwrap_or_default();
                    let insert = format!("\n{indent}");
                    tab.editor.perform(text_editor::Action::Edit(
                        text_editor::Edit::Paste(std::sync::Arc::new(insert)),
                    ));
                    let txt = tab.editor.text();
                    tab.dirty = tab.doc.as_ref().is_some_and(|d| txt != d.text);
                    tab.editor_columns = Self::preview_columns(&txt);
                }
                self.reveal_preview_cursor()
            }
            StepFontSize(delta) => {
                self.state.editor.font_size =
                    (self.state.editor.font_size + delta as f32).clamp(10.0, 20.0);
                Task::none()
            }
            ToggleWordWrap => {
                self.state.editor.word_wrap = !self.state.editor.word_wrap;
                Task::none()
            }
            CloseOtherTabs(keep) => {
                if keep < self.state.open_preview_tabs.len() {
                    let kept = self.state.open_preview_tabs.remove(keep);
                    self.state.open_preview_tabs.clear();
                    self.state.open_preview_tabs.push(kept);
                    self.state.active_preview_idx = 0;
                }
                Task::none()
            }
            CloseAllTabs => {
                self.state.open_preview_tabs.clear();
                self.state.active_preview_idx = 0;
                self.ensure_editor_tree_loaded()
            }
            AskAiAboutActiveFile => {
                let Some((path, highlight_lines)) = self
                    .state
                    .active_preview_tab()
                    .map(|tab| (tab.path.clone(), tab.highlight_lines))
                else {
                    return Task::none();
                };
                let mention = if let Some((s, e)) = highlight_lines {
                    if s == e {
                        format!("@{path}#L{s} ")
                    } else {
                        format!("@{path}#L{s}-{e} ")
                    }
                } else {
                    format!("@{path} ")
                };
                let next_draft = if self.state.draft.trim().is_empty() {
                    format!("请帮我分析并优化 {mention}")
                } else {
                    format!("{} {mention}", self.state.draft.trim_end())
                };
                self.state.set_draft(next_draft);
                self.notify_toast(
                    format!("已将 {} 引用添加到 AI 对话框", workspace_basename(&path)),
                    false,
                )
            }
            _ => Task::none(),
        }
    }

    fn focus_current_find_match(&mut self) -> Task<Message> {
        let Some(&(line, _, _)) = self
            .state
            .editor
            .find_matches
            .get(self.state.editor.find_current)
        else {
            return Task::none();
        };
        if let Some(tab) = self.state.active_preview_tab_mut() {
            tab.highlight_lines = Some((line, line));
            tab.markdown_source = true;
        }
        self.scroll_preview_to_line(line)
    }
}

fn replace_all_text(haystack: &str, needle: &str, replacement: &str, case_sensitive: bool) -> (String, usize) {
    if needle.is_empty() {
        return (haystack.to_owned(), 0);
    }
    if case_sensitive {
        let count = haystack.matches(needle).count();
        return (haystack.replace(needle, replacement), count);
    }
    let needle_lower = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(haystack.len());
    let mut count = 0usize;
    let mut rest = haystack;
    while !rest.is_empty() {
        let lower = rest.to_ascii_lowercase();
        if let Some(pos) = lower.find(&needle_lower) {
            // Ensure char boundaries match safely when slicing original UTF-8
            if rest.is_char_boundary(pos) && rest.is_char_boundary(pos + needle.len()) {
                out.push_str(&rest[..pos]);
                out.push_str(replacement);
                rest = &rest[pos + needle.len()..];
                count += 1;
                continue;
            }
        }
        out.push_str(rest);
        break;
    }
    (out, count)
}
