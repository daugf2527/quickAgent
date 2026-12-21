//! LSP semantic engine handlers + Cursor-style advanced editing ergonomics
//! (`Ctrl+/`, `Alt+↑/↓`, `Ctrl+Shift+D`, `Ctrl+Shift+K`, `Ctrl+L`, `F12`, `Shift+F12`, `Ctrl+Space`, `Shift+Alt+F`).

use crate::QuickAgentApp;
use crate::kernel::workspace_basename;
use crate::state::*;
use iced::Task;
use iced::widget::text_editor;
use qa_lsp::{LspEvent, LspServerKind, LspServerStatus, apply_text_edits};
use std::sync::Arc;

impl QuickAgentApp {
    /// Sync the currently active preview tab document to the workspace LSP client (if supported).
    pub(super) fn lsp_sync_active_tab(&self) -> Task<Message> {
        let ws = self.state.active_session_workspace();
        let Some(tab) = self.state.active_preview_tab() else {
            return Task::none();
        };
        if ws.trim().is_empty() || tab.is_image || tab.doc.as_ref().is_none_or(|d| d.binary) {
            return Task::none();
        }
        let Some(kind) = LspServerKind::from_path(&tab.path) else {
            return Task::none();
        };
        let path = tab.path.clone();
        let text = tab.editor.text();
        let lsp = Arc::clone(&self.lsp);
        Task::perform(
            async move {
                let _ = lsp.sync_document(&ws, &path, &text).await;
                let _ = kind;
                Message::Editor(EditorMessage::LspPollEvents)
            },
            |m| m,
        )
    }

    pub(super) fn lsp_notify_saved(&self, path: String, text: String) -> Task<Message> {
        let ws = self.state.active_session_workspace();
        if ws.trim().is_empty() || LspServerKind::from_path(&path).is_none() {
            return Task::none();
        }
        let lsp = Arc::clone(&self.lsp);
        Task::perform(
            async move {
                let _ = lsp.did_save(&ws, &path, &text).await;
                Message::Editor(EditorMessage::LspPollEvents)
            },
            |m| m,
        )
    }

    /// Handle Cursor Editor mode, split pane, advanced editing shortcuts, and LSP messages.
    /// Returns `Ok(task)` when handled, `Err(msg)` to fall back to `update_editor`.
    pub(super) fn update_editor_lsp_and_advanced(
        &mut self,
        msg: EditorMessage,
    ) -> Result<Task<Message>, EditorMessage> {
        use EditorMessage::*;
        match msg {
            EnterEditorMode => {
                self.state.active_dock = ActiveDock::Home;
                self.state.editor_overview = true;
                self.state.active_modal = None;
                self.state.open_row_menu = None;
                let t1 = self.ensure_editor_tree_loaded();
                let t2 = self.ensure_preview_catalog();
                let t3 = self.lsp_sync_active_tab();
                Ok(Task::batch([t1, t2, t3]))
            }
            ToggleSplitView => {
                self.state.editor.split_open = !self.state.editor.split_open;
                if self.state.editor.split_open {
                    let count = self.state.open_preview_tabs.len();
                    if count > 1 {
                        let next = (self.state.active_preview_idx + 1) % count;
                        self.state.editor.split_tab_idx = Some(next);
                    } else if count == 1 {
                        self.state.editor.split_tab_idx = Some(0);
                    } else {
                        self.state.editor.split_tab_idx = None;
                    }
                }
                Ok(Task::none())
            }
            SelectSplitTab(idx) => {
                if idx < self.state.open_preview_tabs.len() {
                    self.state.editor.split_tab_idx = Some(idx);
                }
                Ok(Task::none())
            }
            ToggleBottomPanel(tab) => {
                match tab {
                    Some(target) => {
                        if self.state.editor.bottom_panel_open && self.state.editor.bottom_tab == target {
                            self.state.editor.bottom_panel_open = false;
                        } else {
                            self.state.editor.bottom_panel_open = true;
                            self.state.editor.bottom_tab = target;
                        }
                    }
                    None => {
                        self.state.editor.bottom_panel_open = !self.state.editor.bottom_panel_open;
                    }
                }
                Ok(Task::none())
            }
            JumpToLocation { path, line } => {
                self.state.editor.hover_card = None;
                self.state.editor.completion_open = false;
                if let Some(idx) = self
                    .state
                    .open_preview_tabs
                    .iter()
                    .position(|t| t.path == path)
                {
                    self.state.active_preview_idx = idx;
                    if let Some(tab) = self.state.open_preview_tabs.get_mut(idx) {
                        tab.highlight_lines = Some((line, line));
                        tab.markdown_source = true;
                        move_editor_cursor_to_line(&mut tab.editor, line.saturating_sub(1));
                    }
                    return Ok(self.scroll_preview_to_line(line));
                }
                let open_task = self.update(Message::PreviewFile(path.clone()));
                if let Some(tab) = self
                    .state
                    .open_preview_tabs
                    .iter_mut()
                    .find(|t| t.path == path)
                {
                    tab.highlight_lines = Some((line, line));
                    tab.markdown_source = true;
                }
                Ok(Task::batch([open_task, self.scroll_preview_to_line(line)]))
            }
            AskAiAboutSelection => {
                let Some(tab) = self.state.active_preview_tab() else {
                    return Ok(Task::none());
                };
                let path = tab.path.clone();
                let cursor_line_1 = tab.editor.cursor().position.line + 1;
                let selected_text = tab.editor.selection().unwrap_or_default();
                let (mention, snippet_block) = if !selected_text.trim().is_empty() {
                    let sel_lines = selected_text.lines().count().max(1);
                    let full_text = tab.editor.text();
                    let (start_l, end_l) = locate_selection_lines(&full_text, &selected_text, cursor_line_1, sel_lines);
                    let m = if start_l == end_l {
                        format!("@{path}#L{start_l}")
                    } else {
                        format!("@{path}#L{start_l}-{end_l}")
                    };
                    let trimmed: String = selected_text.chars().take(1200).collect();
                    let ext = path.rsplit('.').next().unwrap_or("");
                    (m, Some(format!("```{ext}\n{trimmed}\n```")))
                } else {
                    let m = format!("@{path}#L{cursor_line_1}");
                    (m, None)
                };
                let next_draft = if self.state.draft.trim().is_empty() {
                    if let Some(code) = snippet_block {
                        format!("请结合 {mention} 帮我分析/修改这段代码：\n{code}\n")
                    } else {
                        format!("请查看 {mention} ")
                    }
                } else if let Some(code) = snippet_block {
                    format!("{}\n{mention}\n{code}\n", self.state.draft.trim_end())
                } else {
                    format!("{} {mention} ", self.state.draft.trim_end())
                };
                self.state.set_draft(next_draft);
                Ok(self.notify_toast(
                    format!("已将 {mention} 发送到右侧 AI 对话框"),
                    false,
                ))
            }
            ToggleActiveFileContext => {
                if let Some(path) = self.state.active_preview_tab().map(|t| t.path.clone()) {
                    if self.state.editor.dismissed_context_file.as_deref() == Some(path.as_str()) {
                        self.state.editor.dismissed_context_file = None;
                    } else {
                        self.state.editor.dismissed_context_file = Some(path);
                    }
                }
                Ok(Task::none())
            }
            OpenTreeContextMenu { path, is_dir } => {
                self.state.editor.selected_tree_path = Some(path.clone());
                self.state.editor.selected_tree_is_dir = is_dir;
                self.state.editor.tree_context_menu =
                    Some(TreeContextMenuTarget { path, is_dir });
                Ok(Task::none())
            }
            CloseTreeContextMenu => {
                self.state.editor.tree_context_menu = None;
                Ok(Task::none())
            }
            OpenFileToSide(path) => {
                self.state.editor.tree_context_menu = None;
                if let Some(idx) = self
                    .state
                    .open_preview_tabs
                    .iter()
                    .position(|t| t.path == path)
                {
                    self.state.editor.split_open = true;
                    self.state.editor.split_tab_idx = Some(idx);
                    return Ok(Task::none());
                }
                let prev_idx = self.state.active_preview_idx;
                let open_task = self.update(Message::PreviewFile(path.clone()));
                if let Some(new_idx) = self
                    .state
                    .open_preview_tabs
                    .iter()
                    .position(|t| t.path == path)
                {
                    self.state.editor.split_open = true;
                    self.state.editor.split_tab_idx = Some(new_idx);
                    if prev_idx < self.state.open_preview_tabs.len() && prev_idx != new_idx {
                        self.state.active_preview_idx = prev_idx;
                    }
                }
                Ok(open_task)
            }
            AddFileToAiChat(path) => {
                self.state.editor.tree_context_menu = None;
                let mention = format!("@{path} ");
                let next_draft = if self.state.draft.trim().is_empty() {
                    format!("请查看 {mention}")
                } else {
                    format!("{} {mention}", self.state.draft.trim_end())
                };
                self.state.set_draft(next_draft);
                Ok(self.notify_toast(
                    format!("已将 {} 添加到右侧 AI 对话", workspace_basename(&path)),
                    false,
                ))
            }
            CopyTreePath { path, relative } => {
                self.state.editor.tree_context_menu = None;
                let value = if relative {
                    path.clone()
                } else {
                    let ws = crate::kernel::strip_verbatim_prefix(
                        &self.state.active_session_workspace(),
                    )
                    .replace('\\', "/");
                    let ws = ws.trim_end_matches('/');
                    if ws.is_empty() {
                        path.clone()
                    } else {
                        format!("{ws}/{}", path.trim_start_matches('/'))
                    }
                };
                let toast = if relative {
                    "已复制相对路径".to_owned()
                } else {
                    format!("已复制 {} 完整路径", workspace_basename(&path))
                };
                Ok(self.update(Message::CopyToClipboard(value, toast)))
            }
            AskAiFixDiagnostic(diag) => {
                let sev = diag.severity.label();
                let code_tag = diag
                    .code
                    .as_deref()
                    .map(|c| format!(" ({c})"))
                    .unwrap_or_default();
                let prompt = format!(
                    "请帮我修复 @{}#L{} 的 LSP {sev}{code_tag}：\n> {}\n",
                    diag.path, diag.line, diag.message
                );
                self.state.set_draft(prompt);
                let jump = self.update_editor_lsp_and_advanced(JumpToLocation {
                    path: diag.path.clone(),
                    line: diag.line,
                })
                .unwrap_or_else(|_| Task::none());
                Ok(Task::batch([
                    jump,
                    self.notify_toast(format!("已将第 {} 行诊断交给右侧 AI", diag.line), false),
                ]))
            }
            ToggleLineComment => Ok(self.edit_active_lines_transform(LineEditKind::ToggleComment)),
            MoveLine(delta) => Ok(self.edit_active_lines_transform(LineEditKind::Move(delta))),
            DuplicateLine => Ok(self.edit_active_lines_transform(LineEditKind::Duplicate)),
            DeleteLine => Ok(self.edit_active_lines_transform(LineEditKind::Delete)),

            LspPollEvents => {
                let events = self.lsp.drain_events();
                let cur_ws = qa_lsp::uri::normalize_slashes(&self.state.active_session_workspace())
                    .trim_end_matches('/')
                    .to_owned();
                for ev in events {
                    match ev {
                        LspEvent::Status { workspace, kind, status } => {
                            if cur_ws.is_empty() || workspace.eq_ignore_ascii_case(&cur_ws) {
                                self.state.editor.lsp_status.insert(kind, status);
                            }
                        }
                        LspEvent::Diagnostics { workspace, path, items } => {
                            if cur_ws.is_empty() || workspace.eq_ignore_ascii_case(&cur_ws) {
                                if items.is_empty() {
                                    self.state.editor.diagnostics.remove(&path);
                                } else {
                                    self.state.editor.diagnostics.insert(path, items);
                                }
                            }
                        }
                    }
                }
                Ok(Task::none())
            }
            LspSyncActive => Ok(self.lsp_sync_active_tab()),
            LspRestart => {
                let ws = self.state.active_session_workspace();
                let Some(path) = self.state.active_preview_tab().map(|t| t.path.clone()) else {
                    return Ok(self.notify_toast("请先打开一个代码文件再启动 LSP", false));
                };
                let Some(kind) = LspServerKind::from_path(&path) else {
                    return Ok(self.notify_toast("当前文件类型暂无匹配的 LSP 语言服务", false));
                };
                let text = self
                    .state
                    .active_preview_tab()
                    .map(|t| t.editor.text())
                    .unwrap_or_default();
                self.state
                    .editor
                    .lsp_status
                    .insert(kind, LspServerStatus::Starting(kind.display_name().into()));
                let lsp = Arc::clone(&self.lsp);
                Ok(Task::perform(
                    async move {
                        let _ = lsp.restart(&ws, kind).await;
                        let _ = lsp.sync_document(&ws, &path, &text).await;
                        Message::Editor(EditorMessage::LspPollEvents)
                    },
                    |m| m,
                ))
            }
            LspHoverAtCursor => {
                let ws = self.state.active_session_workspace();
                let Some(tab) = self.state.active_preview_tab() else {
                    return Ok(Task::none());
                };
                let path = tab.path.clone();
                let text = tab.editor.text();
                let pos = tab.editor.cursor().position;
                self.state.editor.hover_loading = true;
                let lsp = Arc::clone(&self.lsp);
                Ok(Task::perform(
                    async move {
                        let res = lsp
                            .hover(&ws, &path, &text, pos.line, pos.column)
                            .await
                            .map_err(|e| format!("{e:#}"));
                        Message::Editor(EditorMessage::LspHoverLoaded(res))
                    },
                    |m| m,
                ))
            }
            LspHoverLoaded(res) => {
                self.state.editor.hover_loading = false;
                match res {
                    Ok(Some(hover)) => {
                        self.state.editor.hover_card = Some(hover);
                        Ok(Task::none())
                    }
                    Ok(None) => {
                        self.state.editor.hover_card = None;
                        Ok(self.notify_toast("光标位置暂无类型或文档信息", false))
                    }
                    Err(err) => {
                        self.state.editor.hover_card = None;
                        Ok(self.notify_toast(err, true))
                    }
                }
            }
            DismissHover => {
                self.state.editor.hover_card = None;
                Ok(Task::none())
            }
            LspGotoDefinition => {
                let ws = self.state.active_session_workspace();
                let Some(tab) = self.state.active_preview_tab() else {
                    return Ok(Task::none());
                };
                let path = tab.path.clone();
                let text = tab.editor.text();
                let pos = tab.editor.cursor().position;
                let lsp = Arc::clone(&self.lsp);
                Ok(Task::perform(
                    async move {
                        let res = lsp
                            .goto_definition(&ws, &path, &text, pos.line, pos.column)
                            .await
                            .map_err(|e| format!("{e:#}"));
                        Message::Editor(EditorMessage::LspDefinitionLoaded(res))
                    },
                    |m| m,
                ))
            }
            LspDefinitionLoaded(res) => match res {
                Ok(locs) if locs.len() == 1 => {
                    let loc = &locs[0];
                    self.update_editor_lsp_and_advanced(JumpToLocation {
                        path: loc.path.clone(),
                        line: loc.line,
                    })
                }
                Ok(locs) if locs.len() > 1 => {
                    let first = locs[0].clone();
                    self.state.editor.references_symbol = "定义位置".into();
                    self.state.editor.references = locs;
                    self.state.editor.bottom_panel_open = true;
                    self.state.editor.bottom_tab = EditorBottomTab::References;
                    self.update_editor_lsp_and_advanced(JumpToLocation {
                        path: first.path,
                        line: first.line,
                    })
                }
                Ok(_) => Ok(self.notify_toast("未找到该符号的定义位置", false)),
                Err(err) => Ok(self.notify_toast(err, true)),
            },
            LspFindReferences => {
                let ws = self.state.active_session_workspace();
                let Some(tab) = self.state.active_preview_tab() else {
                    return Ok(Task::none());
                };
                let path = tab.path.clone();
                let text = tab.editor.text();
                let pos = tab.editor.cursor().position;
                let symbol = word_at_cursor(&text, pos.line, pos.column)
                    .unwrap_or_else(|| format!("{}:{}", workspace_basename(&path), pos.line + 1));
                let lsp = Arc::clone(&self.lsp);
                Ok(Task::perform(
                    async move {
                        let res = lsp
                            .find_references(&ws, &path, &text, pos.line, pos.column)
                            .await
                            .map_err(|e| format!("{e:#}"));
                        Message::Editor(EditorMessage::LspReferencesLoaded { symbol, result: res })
                    },
                    |m| m,
                ))
            }
            LspReferencesLoaded { symbol, result } => match result {
                Ok(locs) => {
                    let count = locs.len();
                    self.state.editor.references_symbol = symbol;
                    self.state.editor.references = locs;
                    self.state.editor.bottom_panel_open = true;
                    self.state.editor.bottom_tab = EditorBottomTab::References;
                    Ok(self.notify_toast(format!("找到 {count} 处引用"), false))
                }
                Err(err) => Ok(self.notify_toast(err, true)),
            },
            LspTriggerCompletion => {
                let ws = self.state.active_session_workspace();
                let Some(tab) = self.state.active_preview_tab() else {
                    return Ok(Task::none());
                };
                let path = tab.path.clone();
                let text = tab.editor.text();
                let pos = tab.editor.cursor().position;
                let lsp = Arc::clone(&self.lsp);
                Ok(Task::perform(
                    async move {
                        let res = lsp
                            .completion(&ws, &path, &text, pos.line, pos.column)
                            .await
                            .map_err(|e| format!("{e:#}"));
                        Message::Editor(EditorMessage::LspCompletionLoaded(res))
                    },
                    |m| m,
                ))
            }
            LspCompletionLoaded(res) => match res {
                Ok(items) if !items.is_empty() => {
                    self.state.editor.completions = items;
                    self.state.editor.completion_selected = 0;
                    self.state.editor.completion_open = true;
                    Ok(Task::none())
                }
                Ok(_) => {
                    self.state.editor.completion_open = false;
                    Ok(self.notify_toast("当前位置暂无补全候选项", false))
                }
                Err(err) => {
                    self.state.editor.completion_open = false;
                    Ok(self.notify_toast(err, true))
                }
            },
            LspCompletionStep(delta) => {
                let len = self.state.editor.completions.len();
                if len > 0 {
                    let cur = self.state.editor.completion_selected as isize;
                    self.state.editor.completion_selected =
                        (cur + delta as isize).rem_euclid(len as isize) as usize;
                }
                Ok(Task::none())
            }
            LspApplyCompletion(explicit_idx) => {
                let idx = explicit_idx.unwrap_or(self.state.editor.completion_selected);
                let Some(item) = self.state.editor.completions.get(idx).cloned() else {
                    self.state.editor.completion_open = false;
                    return Ok(Task::none());
                };
                self.state.editor.completion_open = false;
                self.push_active_tab_undo();
                let Some(tab) = self.state.active_preview_tab_mut() else {
                    return Ok(Task::none());
                };
                let pos = tab.editor.cursor().position;
                let line_str = tab
                    .editor
                    .line(pos.line)
                    .map(|l| l.text.to_string())
                    .unwrap_or_default();
                let prefix_chars = trailing_ident_len(&line_str, pos.column);
                for _ in 0..prefix_chars {
                    tab.editor.perform(text_editor::Action::Edit(
                        text_editor::Edit::Backspace,
                    ));
                }
                tab.editor.perform(text_editor::Action::Edit(
                    text_editor::Edit::Paste(Arc::new(item.insert_text)),
                ));
                let txt = tab.editor.text();
                tab.dirty = tab.doc.as_ref().is_some_and(|d| txt != d.text);
                tab.editor_columns = Self::preview_columns(&txt);
                Ok(Task::batch([
                    self.reveal_preview_cursor(),
                    self.lsp_sync_active_tab(),
                ]))
            }
            DismissCompletion => {
                self.state.editor.completion_open = false;
                Ok(Task::none())
            }
            LspFormatDocument => {
                let ws = self.state.active_session_workspace();
                let Some(tab) = self.state.active_preview_tab() else {
                    return Ok(Task::none());
                };
                if !tab.doc.as_ref().is_some_and(|d| d.editable && !d.binary && !d.truncated) {
                    return Ok(self.notify_toast("当前文件不可编辑", false));
                }
                let tab_id = tab.id.clone();
                let path = tab.path.clone();
                let text = tab.editor.text();
                let lsp = Arc::clone(&self.lsp);
                Ok(Task::perform(
                    async move {
                        let res = lsp
                            .formatting(&ws, &path, &text, 4)
                            .await
                            .map_err(|e| format!("{e:#}"));
                        Message::Editor(EditorMessage::LspFormatLoaded { tab_id, result: res })
                    },
                    |m| m,
                ))
            }
            LspFormatLoaded { tab_id, result } => match result {
                Ok(edits) if !edits.is_empty() => {
                    self.push_active_tab_undo();
                    if let Some(tab) = self.state.preview_by_id_mut(&tab_id) {
                        let old = tab.editor.text();
                        let line = tab.editor.cursor().position.line;
                        let formatted = apply_text_edits(&old, &edits);
                        if formatted != old {
                            tab.editor = text_editor::Content::with_text(&formatted);
                            move_editor_cursor_to_line(&mut tab.editor, line);
                            tab.dirty = tab.doc.as_ref().is_some_and(|d| formatted != d.text);
                            tab.editor_columns = Self::preview_columns(&formatted);
                            tab.editor_viewport.set(None);
                            return Ok(Task::batch([
                                self.lsp_sync_active_tab(),
                                self.notify_toast("已完成 LSP 代码格式化", false),
                            ]));
                        }
                    }
                    Ok(self.notify_toast("代码已符合格式规范", false))
                }
                Ok(_) => Ok(self.notify_toast("代码已符合格式规范", false)),
                Err(err) => Ok(self.notify_toast(err, true)),
            },
            other => Err(other),
        }
    }

    fn edit_active_lines_transform(&mut self, kind: LineEditKind) -> Task<Message> {
        let can_edit = self
            .state
            .active_preview_tab()
            .and_then(|t| t.doc.as_ref())
            .is_some_and(|d| d.editable && !d.binary && !d.truncated);
        if !can_edit {
            return Task::none();
        }
        self.push_active_tab_undo();
        let Some(tab) = self.state.active_preview_tab_mut() else {
            return Task::none();
        };
        let path = tab.path.clone();
        let cur_line = tab.editor.cursor().position.line;
        let old = tab.editor.text();
        let had_trailing_nl = old.ends_with('\n');
        let mut lines: Vec<String> = old.lines().map(ToOwned::to_owned).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        let idx = cur_line.min(lines.len().saturating_sub(1));
        let next_line = match kind {
            LineEditKind::ToggleComment => {
                let prefix = line_comment_prefix(&path);
                let line = &mut lines[idx];
                let indent_len = line.len() - line.trim_start().len();
                let trimmed = &line[indent_len..];
                if let Some(rest) = trimmed
                    .strip_prefix(&format!("{prefix} "))
                    .or_else(|| trimmed.strip_prefix(prefix))
                {
                    let indent = line[..indent_len].to_owned();
                    *line = format!("{indent}{rest}");
                } else {
                    let indent = line[..indent_len].to_owned();
                    let body = line[indent_len..].to_owned();
                    *line = format!("{indent}{prefix} {body}");
                }
                idx
            }
            LineEditKind::Move(delta) => {
                if delta < 0 && idx > 0 {
                    lines.swap(idx, idx - 1);
                    idx - 1
                } else if delta > 0 && idx + 1 < lines.len() {
                    lines.swap(idx, idx + 1);
                    idx + 1
                } else {
                    return Task::none();
                }
            }
            LineEditKind::Duplicate => {
                let dup = lines[idx].clone();
                lines.insert(idx + 1, dup);
                idx + 1
            }
            LineEditKind::Delete => {
                if lines.len() == 1 {
                    lines[0].clear();
                    0
                } else {
                    lines.remove(idx);
                    idx.min(lines.len().saturating_sub(1))
                }
            }
        };
        let mut rebuilt = lines.join("\n");
        if had_trailing_nl {
            rebuilt.push('\n');
        }
        tab.editor = text_editor::Content::with_text(&rebuilt);
        move_editor_cursor_to_line(&mut tab.editor, next_line);
        tab.dirty = tab.doc.as_ref().is_some_and(|d| rebuilt != d.text);
        tab.editor_columns = Self::preview_columns(&rebuilt);
        tab.editor_viewport.set(None);
        Task::batch([self.reveal_preview_cursor(), self.lsp_sync_active_tab()])
    }
}

enum LineEditKind {
    ToggleComment,
    Move(i32),
    Duplicate,
    Delete,
}

fn line_comment_prefix(path: &str) -> &'static str {
    let ext = path
        .rsplit('.')
        .next()
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "py" | "pyi" | "sh" | "bash" | "zsh" | "toml" | "yaml" | "yml" | "rb" | "ps1" => "#",
        "sql" | "lua" | "hs" => "--",
        _ => "//",
    }
}

fn move_editor_cursor_to_line(editor: &mut text_editor::Content, line_0based: usize) {
    editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentStart));
    for _ in 0..line_0based {
        editor.perform(text_editor::Action::Move(text_editor::Motion::Down));
    }
}

fn locate_selection_lines(
    full_text: &str,
    selected: &str,
    cursor_line_1: usize,
    sel_lines: usize,
) -> (usize, usize) {
    if let Some(pos) = full_text.find(selected) {
        let start = full_text[..pos].bytes().filter(|&b| b == b'\n').count() + 1;
        let end = start + sel_lines.saturating_sub(1);
        return (start, end);
    }
    let start = cursor_line_1.saturating_sub(sel_lines.saturating_sub(1)).max(1);
    (start, cursor_line_1.max(start))
}

fn word_at_cursor(text: &str, line_0based: usize, col_char: usize) -> Option<String> {
    let line = text.lines().nth(line_0based)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut i = col_char.min(chars.len().saturating_sub(1));
    if !is_word(chars[i]) && i > 0 && is_word(chars[i - 1]) {
        i -= 1;
    }
    if !is_word(chars[i]) {
        return None;
    }
    let mut s = i;
    while s > 0 && is_word(chars[s - 1]) {
        s -= 1;
    }
    let mut e = i + 1;
    while e < chars.len() && is_word(chars[e]) {
        e += 1;
    }
    Some(chars[s..e].iter().collect())
}

fn trailing_ident_len(line: &str, col_char: usize) -> usize {
    let chars: Vec<char> = line.chars().take(col_char).collect();
    let mut n = 0usize;
    for &c in chars.iter().rev() {
        if c.is_alphanumeric() || c == '_' {
            n += 1;
        } else {
            break;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_and_trailing_ident_helpers_handle_identifiers_and_unicode() {
        assert_eq!(
            word_at_cursor("let total_count = foo.bar();", 0, 7).as_deref(),
            Some("total_count")
        );
        assert_eq!(trailing_ident_len("self.state.edi", 14), 3);
        assert_eq!(line_comment_prefix("script.py"), "#");
        assert_eq!(line_comment_prefix("main.rs"), "//");
        assert_eq!(line_comment_prefix("query.sql"), "--");
    }

    #[test]
    fn active_editor_file_chip_attaches_and_toggles_cleanly() {
        let mk_tab = |path: &str, lines: Option<(usize, usize)>| OpenPreviewTab {
            id: iced::widget::Id::unique(),
            path: path.into(),
            doc: None,
            diff: None,
            highlight_lines: lines,
            is_image: false,
            is_svg: false,
            image_path: None,
            markdown_source: false,
            editor: text_editor::Content::with_text("fn main() {}\n"),
            editor_columns: 12,
            editor_viewport: Default::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty: false,
            saving: false,
            loading: false,
            error: None,
        };
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1420.0, 880.0), 1.0);
        app.state.active_dock = ActiveDock::Home;
        app.state.editor_overview = true;
        app.state.open_preview_tabs = vec![mk_tab("src/demo.rs", Some((10, 18)))];
        app.state.active_preview_idx = 0;

        let chip = app.state.active_editor_file_chip().expect("chip visible");
        assert_eq!(chip.0, "src/demo.rs");
        assert_eq!(chip.1, "demo.rs");
        assert_eq!(chip.2.as_deref(), Some("L10-18"));
        assert!(chip.3);

        app.state.set_draft("帮我重构一下");
        let sent = app.state.take_composer(PermissionTarget::Main);
        assert!(
            sent.context
                .as_deref()
                .is_some_and(|c| c.contains("src/demo.rs") && c.contains("L10-18"))
        );

        let _ = app.update_editor(EditorMessage::ToggleActiveFileContext);
        let chip_off = app.state.active_editor_file_chip().expect("re-attach chip visible");
        assert!(!chip_off.3);

        app.state.set_draft("普通提问");
        let sent_without = app.state.take_composer(PermissionTarget::Main);
        assert!(sent_without.context.is_none());

        // Switching to a different file automatically re-attaches context for the new file.
        app.state
            .open_preview_tabs
            .push(mk_tab("src/other.rs", None));
        app.state.active_preview_idx = 1;
        let chip_other = app.state.active_editor_file_chip().expect("new file chip");
        assert_eq!(chip_other.1, "other.rs");
        assert!(chip_other.3);
    }

    #[test]
    fn tree_context_menu_opens_acts_and_closes_cleanly() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1420.0, 880.0), 1.0);
        let _ = app.update_editor(EditorMessage::OpenTreeContextMenu {
            path: "src/main.rs".into(),
            is_dir: false,
        });
        assert_eq!(
            app.state.editor.tree_context_menu,
            Some(TreeContextMenuTarget {
                path: "src/main.rs".into(),
                is_dir: false,
            })
        );
        let _ = app.update_editor(EditorMessage::AddFileToAiChat("src/main.rs".into()));
        assert!(app.state.editor.tree_context_menu.is_none());
        assert!(app.state.draft.contains("@src/main.rs"));
    }
}
