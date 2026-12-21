//! Native `qa-editor-core` action dispatcher for both Primary and Split Secondary editor panes.

use crate::QuickAgentApp;
use crate::code_editor::{LINE_HEIGHT, TOP_INSET};
use crate::state::*;
use iced::Task;
use qa_editor_core::{CodeEditorAction, IndentSpec, LineEnding};

impl QuickAgentApp {
    pub(super) fn tab_for_pane_mut(&mut self, pane: EditorPaneFocus) -> Option<&mut OpenPreviewTab> {
        match pane {
            EditorPaneFocus::Secondary => {
                let idx = self.state.editor.split_tab_idx?;
                self.state.open_preview_tabs.get_mut(idx)
            }
            EditorPaneFocus::Primary | EditorPaneFocus::None => self.state.active_preview_tab_mut(),
        }
    }

    pub(super) fn tab_idx_for_pane(&self, pane: EditorPaneFocus) -> Option<usize> {
        match pane {
            EditorPaneFocus::Secondary => self
                .state
                .editor
                .split_tab_idx
                .filter(|&i| i < self.state.open_preview_tabs.len()),
            EditorPaneFocus::Primary | EditorPaneFocus::None => {
                (!self.state.open_preview_tabs.is_empty()).then_some(self.state.active_preview_idx)
            }
        }
    }

    pub(super) fn ensure_code_cursor_visible(tab: &mut OpenPreviewTab, viewport_lines: usize) {
        let vis_line = tab.code.folds().doc_to_visual(tab.code.cursor_pos().line);
        let y = TOP_INSET + vis_line as f32 * LINE_HEIGHT;
        let view_h = (viewport_lines.max(8) as f32) * LINE_HEIGHT;
        if y < tab.code.scroll_y {
            tab.code.scroll_y = (y - LINE_HEIGHT).max(0.0);
        } else if y + LINE_HEIGHT * 2.0 > tab.code.scroll_y + view_h {
            tab.code.scroll_y = (y + LINE_HEIGHT * 2.0 - view_h).max(0.0);
        }
    }

    pub(super) fn scroll_tab_to_doc_line(tab: &mut OpenPreviewTab, line_1based: usize) {
        let doc_line = line_1based.saturating_sub(1);
        let total = tab.code.line_count();
        tab.code.folds_mut().reveal_line(doc_line, total);
        let vis = tab.code.folds().doc_to_visual(doc_line);
        tab.code.scroll_y = (vis.saturating_sub(5) as f32) * LINE_HEIGHT;
    }

    pub(super) fn handle_code_editor_action(
        &mut self,
        pane: EditorPaneFocus,
        action: CodeEditorAction,
    ) -> Task<Message> {
        use CodeEditorAction::*;

        if !matches!(action, OpenContextMenu { .. } | Scroll { .. } | ScrollTo { .. }) {
            self.state.editor.code_context_menu = None;
        }

        // Prevent edits while switching project
        if self.state.switching_project.is_some() && is_mutating_action(&action) {
            return self.notify_toast("正在切换项目，请稍后再操作文件", false);
        }

        // Workbench / LSP shortcuts routed cleanly to existing handlers
        match action {
            Focus => {
                self.state.editor.focused_pane = pane;
                return Task::none();
            }
            Blur => {
                if self.state.editor.focused_pane == pane {
                    self.state.editor.focused_pane = EditorPaneFocus::None;
                }
                return Task::none();
            }
            Save => {
                if pane == EditorPaneFocus::Secondary
                    && let Some(idx) = self.state.editor.split_tab_idx
                    && idx < self.state.open_preview_tabs.len()
                {
                    let prev = self.state.active_preview_idx;
                    self.state.active_preview_idx = idx;
                    let t = self.update(Message::PreviewSaveActiveFile);
                    self.state.active_preview_idx = prev;
                    return t;
                }
                return self.update(Message::PreviewSaveActiveFile);
            }
            OpenFind { with_replace } => {
                return self.update_editor(EditorMessage::OpenFind { with_replace });
            }
            OpenGotoLine => return self.update_editor(EditorMessage::OpenGotoLine),
            OpenQuickOpen => {
                return self.update_editor(EditorMessage::OpenQuickOpen);
            }
            OpenCommandPalette => {
                return self.update_editor(EditorMessage::OpenCommandPalette);
            }
            ToggleSplitView => return self.update_editor(EditorMessage::ToggleSplitView),
            AskAiAboutSelection => return self.update_editor(EditorMessage::AskAiAboutSelection),
            LspGotoDefinition => return self.update_editor(EditorMessage::LspGotoDefinition),
            LspGotoDefinitionAt(pos) => {
                if let Some(tab) = self.tab_for_pane_mut(pane) {
                    tab.code.set_cursor(pos);
                }
                return self.update_editor(EditorMessage::LspGotoDefinition);
            }
            LspFindReferences => return self.update_editor(EditorMessage::LspFindReferences),
            LspTriggerCompletion => return self.update_editor(EditorMessage::LspTriggerCompletion),
            LspFormatDocument => return self.update_editor(EditorMessage::LspFormatDocument),
            OpenContextMenu { pos, x, y } => {
                self.state.editor.focused_pane = pane;
                if let Some(tab) = self.tab_for_pane_mut(pane) {
                    let inside_sel = tab.code.selections().all().iter().any(|s| {
                        !s.is_empty() && pos >= s.start() && pos <= s.end()
                    });
                    if !inside_sel {
                        tab.code.set_cursor(pos);
                    }
                }
                self.state.editor.code_context_menu = Some(EditorContextMenuState {
                    pane,
                    pos,
                    x,
                    y,
                });
                return Task::none();
            }
            _ => {}
        }

        let Some(tab_idx) = self.tab_idx_for_pane(pane) else {
            return Task::none();
        };
        let editable = self.state.open_preview_tabs[tab_idx]
            .doc
            .as_ref()
            .is_some_and(|d| d.editable && !d.binary && !d.truncated);
        let mutating = is_mutating_action(&action);
        if mutating && !editable {
            return Task::none();
        }
        if mutating {
            self.state.editor.hover_card = None;
        }

        let prev_ver = self.state.open_preview_tabs[tab_idx].code.version();
        let tab = &mut self.state.open_preview_tabs[tab_idx];
        let max_scroll_y = ((tab.code.visual_line_count().saturating_sub(1)) as f32 * LINE_HEIGHT).max(0.0);
        let max_scroll_x = ((tab.code.max_display_columns() as f32) * (self.state.editor.font_size * 0.65)).max(0.0);

        match action {
            Scroll { dx, dy } => {
                tab.code.scroll_x = (tab.code.scroll_x + dx).clamp(0.0, max_scroll_x);
                tab.code.scroll_y = (tab.code.scroll_y + dy).clamp(0.0, max_scroll_y);
                return Task::none();
            }
            ScrollTo { x, y } => {
                tab.code.scroll_x = x.clamp(0.0, max_scroll_x);
                tab.code.scroll_y = y.clamp(0.0, max_scroll_y);
                return Task::none();
            }
            SetCursor(pos) => {
                tab.code.set_cursor(pos);
                tab.highlight_lines = None;
            }
            ExtendSelection(pos) => tab.code.extend_primary_to(pos),
            SelectWordAt(pos) => tab.code.select_word_at(pos),
            SelectLine(line) => tab.code.select_line(line),
            ToggleCursorAt(pos) => tab.code.toggle_cursor_at(pos),
            MoveHorizontal { dir, word, selecting } => {
                tab.code.move_horizontal(dir, word, selecting);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            MoveVertical { delta, selecting } => {
                tab.code.move_vertical(delta, selecting);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            MoveHome { selecting } => {
                tab.code.move_home(selecting);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            MoveEnd { selecting } => {
                tab.code.move_end(selecting);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            MoveDocBoundary { to_end, selecting } => {
                tab.code.move_doc_boundary(to_end, selecting);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            Page { delta, selecting } => {
                tab.code.move_vertical(delta * 20, selecting);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            SelectAll => tab.code.select_all(),
            SelectNextOccurrence => {
                tab.code.select_next_occurrence();
                Self::ensure_code_cursor_visible(tab, 24);
            }
            SelectAllOccurrences => {
                tab.code.select_all_occurrences();
            }
            AddCursorVertical(delta) => {
                tab.code.add_cursor_vertical(delta);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            AddCursorsToLineEnds => tab.code.add_cursors_to_line_ends(),
            CollapseCursors => {
                tab.code.collapse_to_primary_cursor();
            }
            InsertText(ref s) => {
                tab.code.insert_text(s);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            PasteText(ref s) => {
                tab.code.paste_text(s);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            CutSelection => {
                let _ = tab.code.cut_text();
                Self::ensure_code_cursor_visible(tab, 24);
            }
            Backspace { word } => {
                tab.code.backspace(word);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            DeleteForward { word } => {
                tab.code.delete_forward(word);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            InsertNewline => {
                tab.code.insert_newline();
                Self::ensure_code_cursor_visible(tab, 24);
            }
            Indent { outdent } => {
                tab.code.indent_or_outdent(outdent);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            ToggleLineComment => tab.code.toggle_line_comment(),
            ToggleBlockComment => tab.code.toggle_block_comment(),
            MoveLines(delta) => {
                tab.code.move_lines(delta);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            DuplicateLines { down } => {
                tab.code.duplicate_lines(down);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            DeleteLines => {
                tab.code.delete_lines();
                Self::ensure_code_cursor_visible(tab, 24);
            }
            InsertBlankLine { above } => {
                tab.code.insert_blank_line(above);
                Self::ensure_code_cursor_visible(tab, 24);
            }
            Undo => {
                tab.code.undo();
                Self::ensure_code_cursor_visible(tab, 24);
            }
            Redo => {
                tab.code.redo();
                Self::ensure_code_cursor_visible(tab, 24);
            }
            ToggleFold(doc_line) => {
                tab.code.toggle_fold(doc_line);
            }
            FoldAtCursor => {
                tab.code.fold_at_cursor();
                Self::ensure_code_cursor_visible(tab, 24);
            }
            UnfoldAtCursor => {
                tab.code.unfold_at_cursor();
            }
            _ => {}
        }

        let changed = tab.code.version() != prev_ver;
        if changed {
            tab.is_preview = false;
            let txt = tab.code.text();
            tab.dirty = tab.doc.as_ref().is_some_and(|d| txt != d.text);
            let trigger_completion = match &action {
                InsertText(s) => {
                    if s == "." {
                        true
                    } else if s == ":" || s == ">" {
                        let cur = tab.code.cursor_pos();
                        let line = tab.code.line(cur.line).unwrap_or_default();
                        let before: String = line.chars().take(cur.col).collect();
                        before.ends_with("::") || before.ends_with("->")
                    } else if self.state.editor.completion_open {
                        s.chars().all(|c| c.is_alphanumeric() || c == '_')
                    } else {
                        false
                    }
                }
                _ => false,
            };
            let dismiss_completion = match &action {
                InsertText(s) => s.chars().any(|c| matches!(c, ' ' | ';' | '(' | ')' | '{' | '}' | ',')),
                InsertNewline | Undo | Redo => true,
                _ => false,
            };
            if dismiss_completion {
                self.state.editor.completion_open = false;
            }
            if self.state.editor.find_open && tab_idx == self.state.active_preview_idx {
                let doc_clone = self.state.open_preview_tabs[tab_idx].code.clone();
                self.state.editor.recompute_find_matches_for_doc(&doc_clone);
            }
            let lsp_t = self.lsp_sync_active_tab();
            let comp_t = if trigger_completion && tab_idx == self.state.active_preview_idx {
                self.update_editor(EditorMessage::LspTriggerCompletion)
            } else {
                Task::none()
            };
            if self.state.editor.auto_save && tab_idx == self.state.active_preview_idx {
                return Task::batch([lsp_t, comp_t, self.update(Message::PreviewSaveActiveFile)]);
            }
            return Task::batch([lsp_t, comp_t]);
        }
        Task::none()
    }

    pub(super) fn cycle_active_indent_spec(&mut self) -> Task<Message> {
        let Some(tab) = self.state.active_preview_tab_mut() else {
            return Task::none();
        };
        let next = match tab.code.indent() {
            IndentSpec { use_tabs: false, size: 4 } => IndentSpec { use_tabs: false, size: 2 },
            IndentSpec { use_tabs: false, size: 2 } => IndentSpec { use_tabs: true, size: 4 },
            _ => IndentSpec { use_tabs: false, size: 4 },
        };
        tab.code.set_indent(next);
        self.notify_toast(format!("缩进已切换为 {}", next.label()), false)
    }

    pub(super) fn toggle_active_line_ending(&mut self) -> Task<Message> {
        let Some(tab) = self.state.active_preview_tab_mut() else {
            return Task::none();
        };
        let next = match tab.code.line_ending() {
            LineEnding::Lf => LineEnding::CrLf,
            LineEnding::CrLf => LineEnding::Lf,
        };
        tab.code.set_line_ending(next);
        tab.dirty = true;
        self.notify_toast(format!("行尾序列已切换为 {}", next.label()), false)
    }
}

fn is_mutating_action(action: &CodeEditorAction) -> bool {
    use CodeEditorAction::*;
    matches!(
        action,
        InsertText(_)
            | PasteText(_)
            | CutSelection
            | Backspace { .. }
            | DeleteForward { .. }
            | InsertNewline
            | Indent { .. }
            | ToggleLineComment
            | ToggleBlockComment
            | MoveLines(_)
            | DuplicateLines { .. }
            | DeleteLines
            | InsertBlankLine { .. }
            | Undo
            | Redo
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::WorkspaceDoc;
    use qa_editor_core::{CodeDocument, Pos};

    fn make_editable_tab(path: &str, text: &str) -> OpenPreviewTab {
        OpenPreviewTab {
            diff: None,
            id: iced::widget::Id::unique(),
            path: path.into(),
            doc: Some(WorkspaceDoc {
                path: path.into(),
                version: "1".into(),
                bytes: text.len(),
                line_ending: "\n".into(),
                truncated: false,
                binary: false,
                editable: true,
                text: text.into(),
            }),
            highlight_lines: None,
            is_image: false,
            is_svg: false,
            image_path: None,
            markdown_source: true,
            code: CodeDocument::new(path, text),
            is_preview: false,
            disk_fingerprint: None,
            disk_conflict: None,
            dirty: false,
            saving: false,
            loading: false,
            error: None,
        }
    }

    #[test]
    fn primary_and_split_panes_edit_independently_with_multicursor_and_fold() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1420.0, 880.0), 1.0);
        app.state.open_preview_tabs = vec![
            make_editable_tab("src/a.rs", "fn a() {\n    let x = 1;\n    let y = x;\n}\n"),
            make_editable_tab("src/b.rs", "const B: i32 = 1;\n"),
        ];
        app.state.active_preview_idx = 0;
        app.state.editor.split_open = true;
        app.state.editor.split_tab_idx = Some(1);

        // Multi-cursor Ctrl+D rename `x` -> `val` in primary pane
        let _ = app.update_editor(EditorMessage::CodeAction {
            pane: EditorPaneFocus::Primary,
            action: CodeEditorAction::SetCursor(Pos::new(1, 8)),
        });
        let _ = app.update_editor(EditorMessage::CodeAction {
            pane: EditorPaneFocus::Primary,
            action: CodeEditorAction::SelectNextOccurrence,
        });
        let _ = app.update_editor(EditorMessage::CodeAction {
            pane: EditorPaneFocus::Primary,
            action: CodeEditorAction::SelectNextOccurrence,
        });
        let _ = app.update_editor(EditorMessage::CodeAction {
            pane: EditorPaneFocus::Primary,
            action: CodeEditorAction::InsertText("val".into()),
        });
        assert!(app.state.open_preview_tabs[0].dirty);
        assert!(app.state.open_preview_tabs[0].code.text().contains("let val = 1;"));
        assert!(app.state.open_preview_tabs[0].code.text().contains("let y = val;"));

        // Edit secondary split pane independently!
        let _ = app.update_editor(EditorMessage::CodeAction {
            pane: EditorPaneFocus::Secondary,
            action: CodeEditorAction::SetCursor(Pos::new(0, 16)),
        });
        let _ = app.update_editor(EditorMessage::CodeAction {
            pane: EditorPaneFocus::Secondary,
            action: CodeEditorAction::InsertText("00".into()),
        });
        assert!(app.state.open_preview_tabs[1].dirty);
        assert_eq!(app.state.open_preview_tabs[1].code.text(), "const B: i32 = 100;\n");

        // Fold line 0 in primary pane
        let _ = app.update_editor(EditorMessage::CodeAction {
            pane: EditorPaneFocus::Primary,
            action: CodeEditorAction::ToggleFold(0),
        });
        assert!(app.state.open_preview_tabs[0].code.folds().is_folded(0));
    }

    #[test]
    fn command_palette_dirty_close_guard_and_external_hot_reload_work() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1420.0, 880.0), 1.0);
        app.state.editor_overview = true;
        app.state.open_preview_tabs = vec![make_editable_tab(
            "src/demo.rs",
            "pub fn alpha() {}\npub fn beta() {}\n",
        )];
        app.state.active_preview_idx = 0;
        let tab_id = app.state.open_preview_tabs[0].id.clone();

        // Command palette `>` mode executes layout toggle command
        let _ = app.update_editor(EditorMessage::OpenCommandPalette);
        assert_eq!(app.state.editor.palette_mode(), PaletteMode::Commands);
        let _ = app.update_editor(EditorMessage::QuickOpenQueryChanged("> 切换主侧边栏".into()));
        let _ = app.update_editor(EditorMessage::QuickOpenConfirm(None));
        assert!(app.state.editor.left_sidebar_hidden);

        // `@` symbol jump moves cursor to `beta` on line 2
        let _ = app.update_editor(EditorMessage::OpenSymbolPalette);
        assert_eq!(app.state.editor.palette_mode(), PaletteMode::Symbols);
        let _ = app.update_editor(EditorMessage::QuickOpenQueryChanged("@beta".into()));
        let _ = app.update_editor(EditorMessage::QuickOpenConfirm(None));
        assert_eq!(app.state.open_preview_tabs[0].code.cursor_pos().line, 1);

        // Clean tab hot-reloads automatically on external Agent disk change
        let _ = app.update_editor(EditorMessage::ExternalFilePolled {
            tab_id: tab_id.clone(),
            disk_text: "pub fn alpha() {}\npub fn beta() { /* agent */ }\n".into(),
            fingerprint: (1000, 48),
        });
        assert!(!app.state.open_preview_tabs[0].dirty);
        assert!(app.state.open_preview_tabs[0].disk_conflict.is_none());
        assert!(app.state.open_preview_tabs[0].code.text().contains("/* agent */"));

        // Make tab dirty -> closing triggers confirm guard instead of silently dropping edits
        let _ = app.update_editor(EditorMessage::CodeAction {
            pane: EditorPaneFocus::Primary,
            action: CodeEditorAction::InsertText("// local ".into()),
        });
        assert!(app.state.open_preview_tabs[0].dirty);
        let _ = app.update(Message::ClosePreviewTab(0));
        assert_eq!(app.state.open_preview_tabs.len(), 1);
        assert!(matches!(
            app.state.confirm_dialog.as_ref().map(|d| &d.action),
            Some(ConfirmAction::DiscardDirtyTab(0))
        ));

        // External disk change on dirty tab sets non-blocking conflict banner without overwriting local edits
        let _ = app.update_editor(EditorMessage::ExternalFilePolled {
            tab_id: tab_id.clone(),
            disk_text: "pub fn from_disk() {}\n".into(),
            fingerprint: (2000, 22),
        });
        assert!(app.state.open_preview_tabs[0].disk_conflict.is_some());
        assert!(app.state.open_preview_tabs[0].code.text().contains("// local "));

        // Accepting disk version reloads cleanly and clears dirty flag
        let _ = app.update_editor(EditorMessage::ReloadTabFromDisk(tab_id));
        assert!(!app.state.open_preview_tabs[0].dirty);
        assert_eq!(app.state.open_preview_tabs[0].code.text(), "pub fn from_disk() {}\n");
    }

    #[test]
    fn sidebar_three_piece_suite_outline_and_git_diff_tab_work() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1420.0, 880.0), 1.0);
        app.state.editor_overview = true;
        app.state.open_preview_tabs = vec![make_editable_tab(
            "src/demo.rs",
            "pub struct Engine {}\npub fn start() {}\n",
        )];
        app.state.active_preview_idx = 0;

        // Outline extracts both struct and fn
        let outline = app.state.open_preview_tabs[0].code.outline();
        assert_eq!(outline.len(), 2);

        // Collapsible sections toggle cleanly
        let _ = app.update_editor(EditorMessage::ToggleOpenEditorsSection);
        assert!(!app.state.editor.open_editors_expanded);
        let _ = app.update_editor(EditorMessage::ToggleOutlineSection);
        assert!(!app.state.editor.outline_expanded);

        // Switching to Search & SourceControl sidebar tabs works
        let _ = app.update_editor(EditorMessage::SetSidebarTab(EditorSidebarTab::Search));
        assert_eq!(app.state.editor.sidebar_tab, EditorSidebarTab::Search);
        let _ = app.update_editor(EditorMessage::ToggleGlobalReplaceOpen);
        assert!(app.state.editor.global_replace_open);
        let _ = app.update_editor(EditorMessage::SetSidebarTab(EditorSidebarTab::SourceControl));
        assert_eq!(app.state.editor.sidebar_tab, EditorSidebarTab::SourceControl);

        // Loading unified diff into an editor tab populates PreviewDiff
        let _ = app.update_editor(EditorMessage::GitDiffTabLoaded {
            path: "src/demo.rs".into(),
            staged: false,
            diff_text: "@@ -1,2 +1,2 @@\n-pub struct Engine {}\n+pub struct EngineV2 {}\n pub fn start() {}\n".into(),
        });
        let diff = app.state.open_preview_tabs[0]
            .diff
            .as_ref()
            .expect("diff attached");
        assert!(diff.visible);
        let lines = diff.result.as_ref().unwrap().as_ref().unwrap();
        assert!(lines.iter().any(|l| l.kind == crate::kernel::DiffLineKind::Added));
    }
}
