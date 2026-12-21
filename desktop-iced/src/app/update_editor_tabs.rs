//! Editor tab batch management, layout toggles, external disk hot-reload,
//! live Git gutter marks loader, and Command Palette action dispatch.

use crate::QuickAgentApp;
use crate::kernel::*;
use crate::state::*;
use iced::Task;

impl QuickAgentApp {
    pub(super) fn load_git_line_marks_task(&self, workspace: String, rel_path: String) -> Task<Message> {
        if workspace.trim().is_empty() || rel_path.trim().is_empty() {
            return Task::none();
        }
        Task::perform(
            async move {
                let ws_c = workspace.clone();
                let p_c = rel_path.clone();
                let marks = tokio::task::spawn_blocking(move || compute_git_gutter_marks(&ws_c, &p_c))
                    .await
                    .unwrap_or_default();
                Message::Editor(EditorMessage::GitLineMarksLoaded {
                    workspace,
                    path: rel_path,
                    marks,
                })
            },
            |m| m,
        )
    }

    /// Handle tab management, layout toggles, hot-reload, Git marks, and Command Palette execution.
    pub(super) fn update_editor_tabs_and_chrome(
        &mut self,
        msg: EditorMessage,
    ) -> Result<Task<Message>, EditorMessage> {
        use EditorMessage::*;
        match msg {
            CloseOtherTabs(keep) => {
                if keep < self.state.open_preview_tabs.len() {
                    let kept_id = self.state.open_preview_tabs[keep].id.clone();
                    let mut closed = Vec::new();
                    self.state.open_preview_tabs.retain(|t| {
                        if t.id == kept_id || t.dirty {
                            true
                        } else {
                            closed.push(t.path.clone());
                            false
                        }
                    });
                    self.state.editor.closed_tabs_history.extend(closed);
                    self.state.active_preview_idx = self
                        .state
                        .open_preview_tabs
                        .iter()
                        .position(|t| t.id == kept_id)
                        .unwrap_or(0);
                }
                Ok(Task::none())
            }
            CloseTabsToRight(anchor) => {
                if anchor + 1 < self.state.open_preview_tabs.len() {
                    let mut i = self.state.open_preview_tabs.len();
                    while i > anchor + 1 {
                        i -= 1;
                        if !self.state.open_preview_tabs[i].dirty {
                            let removed = self.state.open_preview_tabs.remove(i);
                            self.state.editor.closed_tabs_history.push(removed.path);
                        }
                    }
                    if self.state.active_preview_idx >= self.state.open_preview_tabs.len() {
                        self.state.active_preview_idx =
                            self.state.open_preview_tabs.len().saturating_sub(1);
                    }
                }
                Ok(Task::none())
            }
            CloseSavedTabs => {
                let active_id = self.state.active_preview_tab().map(|t| t.id.clone());
                let mut closed = Vec::new();
                self.state.open_preview_tabs.retain(|t| {
                    if t.dirty {
                        true
                    } else {
                        closed.push(t.path.clone());
                        false
                    }
                });
                self.state.editor.closed_tabs_history.extend(closed);
                self.state.active_preview_idx = active_id
                    .and_then(|id| self.state.open_preview_tabs.iter().position(|t| t.id == id))
                    .unwrap_or(0);
                Ok(self.ensure_editor_tree_loaded())
            }
            CloseAllTabs => {
                let mut closed = Vec::new();
                self.state.open_preview_tabs.retain(|t| {
                    if t.dirty {
                        true
                    } else {
                        closed.push(t.path.clone());
                        false
                    }
                });
                self.state.editor.closed_tabs_history.extend(closed);
                self.state.active_preview_idx = 0;
                if !self.state.open_preview_tabs.is_empty() {
                    return Ok(self.notify_toast("已保留未保存的标签页，请先保存或单独关闭", false));
                }
                Ok(self.ensure_editor_tree_loaded())
            }
            ReopenClosedTab => {
                if let Some(path) = self.state.editor.closed_tabs_history.pop() {
                    Ok(self.update(Message::PreviewFile(path)))
                } else {
                    Ok(self.notify_toast("没有可恢复的已关闭标签页", false))
                }
            }
            PinTab(idx) => {
                if let Some(tab) = self.state.open_preview_tabs.get_mut(idx) {
                    tab.is_preview = false;
                }
                Ok(Task::none())
            }
            OpenTabContextMenu(tab_idx) => {
                self.state.editor.tab_context_menu = Some(TabContextMenuState { tab_idx });
                Ok(Task::none())
            }
            CloseTabContextMenu => {
                self.state.editor.tab_context_menu = None;
                Ok(Task::none())
            }
            ToggleLeftSidebar => {
                self.state.editor.left_sidebar_hidden = !self.state.editor.left_sidebar_hidden;
                Ok(Task::none())
            }
            ToggleRightAiPanel => {
                self.state.editor.right_ai_hidden = !self.state.editor.right_ai_hidden;
                Ok(Task::none())
            }
            ToggleAutoSave => {
                self.state.editor.auto_save = !self.state.editor.auto_save;
                let msg = if self.state.editor.auto_save {
                    "已开启自动保存 (Auto Save)"
                } else {
                    "已关闭自动保存"
                };
                Ok(self.notify_toast(msg, false))
            }
            FocusEditorPane(pane) => {
                if pane == EditorPaneFocus::Secondary && !self.state.editor.split_open {
                    return Ok(Task::none());
                }
                self.state.editor.focused_pane = pane;
                Ok(Task::none())
            }
            ReloadTabFromDisk(tab_id) => {
                let mut reloaded_path: Option<String> = None;
                if let Some(tab) = self.state.preview_by_id_mut(&tab_id)
                    && let Some(disk_text) = tab.disk_conflict.take()
                {
                    let bytes = disk_text.len();
                    tab.code.reload_text(&disk_text, true);
                    tab.dirty = false;
                    if let Some(doc) = &mut tab.doc {
                        doc.text = disk_text;
                        doc.bytes = bytes;
                    }
                    reloaded_path = Some(tab.path.clone());
                }
                if let Some(path) = reloaded_path {
                    let ws = self.state.active_session_workspace();
                    return Ok(Task::batch([
                        self.lsp_sync_active_tab(),
                        self.load_git_line_marks_task(ws, path),
                        self.notify_toast("已重新加载磁盘最新版本", false),
                    ]));
                }
                Ok(Task::none())
            }
            DismissDiskConflict(tab_id) => {
                if let Some(tab) = self.state.preview_by_id_mut(&tab_id) {
                    tab.disk_conflict = None;
                }
                Ok(Task::none())
            }
            ExternalFilePolled {
                tab_id,
                disk_text,
                fingerprint,
            } => {
                let mut auto_reloaded: Option<(String, String)> = None;
                if let Some(tab) = self.state.preview_by_id_mut(&tab_id) {
                    tab.disk_fingerprint = Some(fingerprint);
                    let current = tab.code.text();
                    let norm_disk = disk_text.replace("\r\n", "\n");
                    if norm_disk == current {
                        tab.disk_conflict = None;
                    } else if !tab.dirty && !tab.saving {
                        let bytes = disk_text.len();
                        tab.code.reload_text(&disk_text, true);
                        tab.disk_conflict = None;
                        if let Some(doc) = &mut tab.doc {
                            doc.text = norm_disk;
                            doc.bytes = bytes;
                        }
                        auto_reloaded = Some((tab.path.clone(), workspace_basename(&tab.path)));
                    } else {
                        tab.disk_conflict = Some(disk_text);
                    }
                }
                if let Some((path, name)) = auto_reloaded {
                    let ws = self.state.active_session_workspace();
                    return Ok(Task::batch([
                        self.lsp_sync_active_tab(),
                        self.load_git_line_marks_task(ws, path),
                        self.notify_toast(format!("已自动热更新 {name}"), false),
                    ]));
                }
                Ok(Task::none())
            }
            GitBranchLoaded { workspace, branch } => {
                if self.state.active_session_workspace() == workspace {
                    self.state.editor.git_branch = branch;
                }
                Ok(Task::none())
            }
            GitLineMarksLoaded {
                workspace,
                path,
                marks,
            } => {
                if self.state.active_session_workspace() == workspace {
                    if marks.is_empty() {
                        self.state.editor.git_line_marks.remove(&path);
                    } else {
                        self.state.editor.git_line_marks.insert(path, marks);
                    }
                }
                Ok(Task::none())
            }
            RunPaletteCommand(cmd_id) => {
                self.state.editor.quick_open_visible = false;
                Ok(self.execute_palette_command(&cmd_id))
            }
            other => Err(other),
        }
    }

    pub(super) fn execute_palette_command(&mut self, cmd_id: &str) -> Task<Message> {
        use EditorMessage::*;
        match cmd_id {
            "file.save" => self.update(Message::PreviewSaveActiveFile),
            "file.save_all" => {
                let mut tasks = Vec::new();
                let prev = self.state.active_preview_idx;
                for i in 0..self.state.open_preview_tabs.len() {
                    if self.state.open_preview_tabs[i].dirty {
                        self.state.active_preview_idx = i;
                        tasks.push(self.update(Message::PreviewSaveActiveFile));
                    }
                }
                self.state.active_preview_idx = prev;
                Task::batch(tasks)
            }
            "file.new" => self.update_editor(StartNewFile(String::new())),
            "file.auto_save" => self.update_editor(ToggleAutoSave),
            "tab.close" => self.update(Message::ClosePreviewTab(self.state.active_preview_idx)),
            "tab.close_others" => self.update_editor(CloseOtherTabs(self.state.active_preview_idx)),
            "tab.close_saved" => self.update_editor(CloseSavedTabs),
            "tab.close_all" => self.update_editor(CloseAllTabs),
            "tab.reopen" => self.update_editor(ReopenClosedTab),
            "view.split" => self.update_editor(ToggleSplitView),
            "view.sidebar" => self.update_editor(ToggleLeftSidebar),
            "view.bottom" => self.update_editor(ToggleBottomPanel(None)),
            "view.terminal" => self.update_editor(ToggleBottomPanel(Some(EditorBottomTab::Terminal))),
            "view.problems" => self.update_editor(ToggleBottomPanel(Some(EditorBottomTab::Problems))),
            "view.ai_panel" => self.update_editor(ToggleRightAiPanel),
            "view.search" => {
                self.state.editor.left_sidebar_hidden = false;
                self.update_editor(SetSidebarTab(EditorSidebarTab::Search))
            }
            "view.replace_in_files" => {
                self.state.editor.left_sidebar_hidden = false;
                self.state.editor.global_replace_open = true;
                self.update_editor(SetSidebarTab(EditorSidebarTab::Search))
            }
            "view.scm" => {
                self.state.editor.left_sidebar_hidden = false;
                self.update_editor(SetSidebarTab(EditorSidebarTab::SourceControl))
            }
            "view.word_wrap" => self.update_editor(ToggleWordWrap),
            "view.zoom_in" => self.update_editor(StepFontSize(1)),
            "view.zoom_out" => self.update_editor(StepFontSize(-1)),
            "view.theme" => self.update(Message::ToggleTheme),
            "edit.find" => self.update_editor(OpenFind { with_replace: false }),
            "edit.replace" => self.update_editor(OpenFind { with_replace: true }),
            "edit.goto_line" => self.update_editor(OpenGotoLine),
            "edit.goto_symbol" => self.update_editor(OpenSymbolPalette),
            "edit.format" => self.update_editor(LspFormatDocument),
            "edit.fold_all" => self.update_editor(FoldAll),
            "edit.unfold_all" => self.update_editor(UnfoldAll),
            "edit.indent" => self.update_editor(CycleIndentSpec),
            "edit.eol" => self.update_editor(ToggleLineEnding),
            "lsp.restart" => self.update_editor(LspRestart),
            "lsp.definition" => self.update_editor(LspGotoDefinition),
            "lsp.references" => self.update_editor(LspFindReferences),
            "session.pin" => self.update_shortcut(ShortcutKey::TogglePinActiveConversation),
            "window.pin" => self.update(Message::ToggleWindowPin),
            _ => Task::none(),
        }
    }
}
