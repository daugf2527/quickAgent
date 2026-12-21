//! Integrated local PTY terminal & Output channel handlers for Editor Mode (`Ctrl+``).

use crate::QuickAgentApp;
use crate::kernel::strip_verbatim_prefix;
use crate::state::*;
use iced::Task;
use std::path::PathBuf;

impl QuickAgentApp {
    pub(super) fn append_editor_output(&mut self, line: impl Into<String>) {
        self.state.editor.output_logs.push(line.into());
        if self.state.editor.output_logs.len() > 400 {
            let excess = self.state.editor.output_logs.len() - 400;
            self.state.editor.output_logs.drain(0..excess);
        }
    }

    pub(super) fn sync_terminal_tab_metas(&mut self) {
        let sessions = self.terminal.list();
        self.state.editor.terminal_tabs = sessions
            .iter()
            .map(|s| TerminalTabMeta {
                id: s.id,
                title: s.display_title(),
                exited: s.is_exited(),
            })
            .collect();
        if let Some(active) = self.state.editor.active_terminal_id {
            if !sessions.iter().any(|s| s.id == active) {
                self.state.editor.active_terminal_id = sessions.last().map(|s| s.id);
            }
        } else {
            self.state.editor.active_terminal_id = sessions.first().map(|s| s.id);
        }
    }

    pub(super) fn spawn_local_terminal(&mut self) -> Task<Message> {
        let ws = strip_verbatim_prefix(&self.state.active_session_workspace());
        let cwd = (!ws.trim().is_empty()).then(|| PathBuf::from(&ws));
        match self.terminal.spawn_local(cwd.as_deref(), 16, 100) {
            Ok(id) => {
                self.state.editor.active_terminal_id = Some(id);
                self.state.editor.bottom_panel_open = true;
                self.state.editor.bottom_tab = EditorBottomTab::Terminal;
                self.state.editor.terminal_focused = true;
                self.state.editor.focused_pane = EditorPaneFocus::None;
                self.sync_terminal_tab_metas();
                self.append_editor_output(format!("[Terminal #{id}] 已启动本地终端（工作目录: {}）", ws));
                Task::none()
            }
            Err(err) => {
                let msg = format!("启动本地终端失败：{err:#}");
                self.append_editor_output(format!("[Terminal] {msg}"));
                self.notify_toast(msg, true)
            }
        }
    }

    pub(super) fn update_editor_terminal(&mut self, msg: EditorMessage) -> Result<Task<Message>, EditorMessage> {
        use EditorMessage::*;
        match msg {
            TerminalSpawn => Ok(self.spawn_local_terminal()),
            TerminalSelect(id) => {
                self.state.editor.active_terminal_id = Some(id);
                self.state.editor.terminal_focused = true;
                self.state.editor.focused_pane = EditorPaneFocus::None;
                Ok(Task::none())
            }
            TerminalClose(id) => {
                self.terminal.close(id);
                self.sync_terminal_tab_metas();
                if self.state.editor.terminal_tabs.is_empty()
                    && self.state.editor.bottom_tab == EditorBottomTab::Terminal
                {
                    self.state.editor.bottom_panel_open = false;
                    self.state.editor.terminal_focused = false;
                }
                Ok(Task::none())
            }
            TerminalInput(id, bytes) => {
                if let Some(sess) = self.terminal.get(id) {
                    let _ = sess.write_bytes(&bytes);
                    self.state.editor.terminal_tick = self.state.editor.terminal_tick.wrapping_add(1);
                }
                Ok(Task::none())
            }
            TerminalResize(id, rows, cols) => {
                if let Some(sess) = self.terminal.get(id) {
                    sess.resize(rows, cols);
                }
                Ok(Task::none())
            }
            TerminalScroll(id, delta) => {
                if let Some(sess) = self.terminal.get(id) {
                    sess.scroll_by(delta);
                    self.state.editor.terminal_tick = self.state.editor.terminal_tick.wrapping_add(1);
                }
                Ok(Task::none())
            }
            TerminalClear(id) => {
                if let Some(sess) = self.terminal.get(id) {
                    sess.clear();
                    self.state.editor.terminal_tick = self.state.editor.terminal_tick.wrapping_add(1);
                }
                Ok(Task::none())
            }
            TerminalFocus(focused) => {
                self.state.editor.terminal_focused = focused;
                if focused {
                    self.state.editor.focused_pane = EditorPaneFocus::None;
                }
                Ok(Task::none())
            }
            TerminalPoll => {
                self.sync_terminal_tab_metas();
                let ver: u64 = self
                    .state
                    .editor
                    .active_terminal_id
                    .and_then(|id| self.terminal.get(id))
                    .map(|s| s.grid_version())
                    .unwrap_or(0);
                if ver != self.state.editor.terminal_tick {
                    self.state.editor.terminal_tick = ver;
                }
                Ok(Task::none())
            }
            ToggleBottomPanelTall => {
                self.state.editor.bottom_panel_tall = !self.state.editor.bottom_panel_tall;
                Ok(Task::none())
            }
            other => Err(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_bottom_terminal_spawns_runs_and_closes_cleanly() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1420.0, 880.0), 1.0);
        app.state.editor_overview = true;

        // Opening Terminal tab auto-spawns a local PTY session
        let _ = app.update_editor(EditorMessage::ToggleBottomPanel(Some(
            EditorBottomTab::Terminal,
        )));
        assert!(app.state.editor.bottom_panel_open);
        assert_eq!(app.state.editor.bottom_tab, EditorBottomTab::Terminal);
        assert_eq!(app.state.editor.terminal_tabs.len(), 1);
        let first_id = app
            .state
            .editor
            .active_terminal_id
            .expect("first terminal spawned");

        // Spawning a second terminal tab works and switches active id
        let _ = app.update_editor(EditorMessage::TerminalSpawn);
        assert_eq!(app.state.editor.terminal_tabs.len(), 2);
        let second_id = app
            .state
            .editor
            .active_terminal_id
            .expect("second terminal spawned");
        assert_ne!(first_id, second_id);

        // Sending input + resizing does not panic
        let _ = app.update_editor(EditorMessage::TerminalResize(second_id, 20, 90));
        let _ = app.update_editor(EditorMessage::TerminalInput(second_id, b"echo ok\r".to_vec()));
        let _ = app.update_editor(EditorMessage::TerminalPoll);

        // Closing both closes the terminal panel cleanly
        let _ = app.update_editor(EditorMessage::TerminalClose(second_id));
        assert_eq!(app.state.editor.terminal_tabs.len(), 1);
        assert_eq!(app.state.editor.active_terminal_id, Some(first_id));
        let _ = app.update_editor(EditorMessage::TerminalClose(first_id));
        assert!(app.state.editor.terminal_tabs.is_empty());
        assert!(!app.state.editor.bottom_panel_open);
    }
}
