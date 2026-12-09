//! Embedded in-window Markdown Studio update handlers.

use crate::QuickAgentApp;
use crate::kernel::{open_path_in_os, strip_verbatim_prefix, workspace_basename};
use crate::state::*;
use iced::Task;
use iced::widget::text_editor;
use std::path::{Path, PathBuf};

fn scan_workspace_markdown_files(root: &str) -> Vec<String> {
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
        if matches!(ext.as_str(), "md" | "markdown")
            && let Ok(rel) = path.strip_prefix(root_path)
        {
            let norm = rel.to_string_lossy().replace('\\', "/");
            if !norm.is_empty() {
                out.push(norm);
            }
        }
        if out.len() >= 180 {
            break;
        }
    }
    out.sort();
    out
}

fn resolve_markdown_path(ws: &str, raw: &str) -> PathBuf {
    let clean = strip_verbatim_prefix(raw);
    let p = Path::new(&clean);
    if p.is_absolute() || ws.trim().is_empty() {
        p.to_path_buf()
    } else {
        Path::new(ws).join(p)
    }
}

fn snippet_text(kind: &str) -> &'static str {
    match kind {
        "h1" => "\n# 一级标题\n",
        "h2" => "\n## 二级标题\n",
        "h3" => "\n### 三级标题\n",
        "bold" => "**加粗文字**",
        "italic" => "*斜体文字*",
        "code" => "`inline_code`",
        "fence" => "\n```rust\n// 代码块\n```\n",
        "quote" => "\n> 引用内容\n",
        "task" => "\n- [ ] 待办事项\n",
        "table" => "\n| 列 1 | 列 2 | 列 3 |\n| --- | --- | --- |\n| 内容 | 内容 | 内容 |\n",
        _ => "",
    }
}

impl QuickAgentApp {
    pub(super) fn update_markdown(&mut self, msg: MarkdownMessage) -> Task<Message> {
        use MarkdownMessage::*;
        match msg {
            Enter(opt_path) => {
                self.state.active_dock = ActiveDock::Markdown;
                self.state.markdown_studio.error = None;
                self.state.markdown_studio.notice = None;
                let mut batch = vec![self.update(Message::Markdown(RefreshFiles))];
                if let Some(path) = opt_path {
                    batch.push(self.update(Message::Markdown(OpenFile(path))));
                }
                Task::batch(batch)
            }
            RefreshFiles => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || scan_workspace_markdown_files(&ws))
                            .await
                            .unwrap_or_default()
                    },
                    |files| Message::Markdown(FilesLoaded(files)),
                )
            }
            FilesLoaded(files) => {
                self.state.markdown_studio.workspace_files = files;
                Task::none()
            }
            OpenFile(raw_path) => {
                let ws = self.state.active_workspace();
                let resolved = resolve_markdown_path(&ws, &raw_path);
                let display = strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                self.state.markdown_studio.loading = true;
                self.state.markdown_studio.error = None;
                self.state.markdown_studio.notice = None;
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            std::fs::read_to_string(&resolved).map_err(|e| format!("读取失败：{e}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("任务异常：{e}")));
                        (display, res)
                    },
                    |(path, result)| Message::Markdown(FileLoaded { path, result }),
                )
            }
            FileLoaded { path, result } => {
                self.state.markdown_studio.loading = false;
                match result {
                    Ok(content) => {
                        self.state.markdown_studio.load_document(Some(path), content);
                    }
                    Err(err) => {
                        self.state.markdown_studio.error = Some(err);
                    }
                }
                Task::none()
            }
            EditorAction(action) => {
                let is_edit = action.is_edit();
                let action = match action {
                    text_editor::Action::Edit(text_editor::Edit::Paste(text)) => {
                        let cleaned = crate::math_format::sanitize_pasted_katex_text(&text);
                        text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(
                            cleaned,
                        )))
                    }
                    other => other,
                };
                self.state.markdown_studio.editor.perform(action);
                if is_edit {
                    self.state.markdown_studio.sync_from_editor();
                    self.state.markdown_studio.dirty = true;
                    self.state.markdown_studio.notice = None;
                }
                Task::none()
            }
            SetViewMode(mode) => {
                self.state.markdown_studio.view_mode = mode;
                Task::none()
            }
            ToggleSidebar => {
                self.state.markdown_studio.sidebar_open = !self.state.markdown_studio.sidebar_open;
                Task::none()
            }
            SetSidebarTab(tab) => {
                self.state.markdown_studio.sidebar_tab = tab;
                Task::none()
            }
            SearchChanged(q) => {
                self.state.markdown_studio.file_search = q;
                Task::none()
            }
            InsertSnippet(kind) => {
                let text = snippet_text(kind);
                if !text.is_empty() {
                    if self.state.markdown_studio.view_mode == MarkdownViewMode::Preview {
                        self.state.markdown_studio.view_mode = MarkdownViewMode::Split;
                    }
                    self.state
                        .markdown_studio
                        .editor
                        .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                            std::sync::Arc::new(text.to_owned()),
                        )));
                    self.state.markdown_studio.sync_from_editor();
                    self.state.markdown_studio.dirty = true;
                    self.state.markdown_studio.notice = None;
                }
                Task::none()
            }
            ToggleNewDoc(open) => {
                self.state.markdown_studio.new_doc_open = open;
                if open {
                    self.state.markdown_studio.error = None;
                }
                Task::none()
            }
            NewDocNameChanged(name) => {
                self.state.markdown_studio.new_doc_name = name;
                Task::none()
            }
            CreateNewDoc => {
                let rel = match normalize_new_markdown_relpath(&self.state.markdown_studio.new_doc_name) {
                    Ok(r) => r,
                    Err(e) => {
                        self.state.markdown_studio.error = Some(e);
                        return Task::none();
                    }
                };
                let ws = self.state.active_workspace();
                if ws.trim().is_empty() {
                    self.state.markdown_studio.error = Some("当前未选择工作区，无法创建文档".into());
                    return Task::none();
                }
                let full = Path::new(&ws).join(&rel);
                if let Some(parent) = full.parent()
                    && let Err(e) = std::fs::create_dir_all(parent)
                {
                    self.state.markdown_studio.error = Some(format!("创建目录失败：{e}"));
                    return Task::none();
                }
                let title = full
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("新文档");
                let initial = format!("# {title}\n\n");
                if !full.exists()
                    && let Err(e) = std::fs::write(&full, &initial)
                {
                    self.state.markdown_studio.error = Some(format!("写入失败：{e}"));
                    return Task::none();
                }
                let abs = strip_verbatim_prefix(&full.to_string_lossy()).replace('\\', "/");
                self.state.markdown_studio.new_doc_open = false;
                self.state.markdown_studio.new_doc_name.clear();
                self.state.markdown_studio.load_document(Some(abs), initial);
                self.state.markdown_studio.notice = Some(format!("已创建 {rel}"));
                Task::batch([
                    self.update(Message::Markdown(RefreshFiles)),
                    self.update(Message::LoadOfficeRecents),
                ])
            }
            Save => {
                if self.state.markdown_studio.saving {
                    return Task::none();
                }
                let Some(path) = self.state.markdown_studio.file_path.clone() else {
                    self.state.markdown_studio.new_doc_open = true;
                    self.state.markdown_studio.notice =
                        Some("当前为示例文档，请先在左侧「+ 新建」指定文件名后再保存".into());
                    return Task::none();
                };
                let content = self.state.markdown_studio.raw_text.clone();
                self.state.markdown_studio.saving = true;
                self.state.markdown_studio.error = None;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let target = PathBuf::from(&path);
                            if let Some(parent) = target.parent() {
                                std::fs::create_dir_all(parent)
                                    .map_err(|e| format!("创建目录失败：{e}"))?;
                            }
                            std::fs::write(&target, content.as_bytes())
                                .map_err(|e| format!("保存失败：{e}"))?;
                            Ok(workspace_basename(&path))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("保存任务异常：{e}")))
                    },
                    |res| Message::Markdown(Saved(res)),
                )
            }
            Saved(res) => {
                self.state.markdown_studio.saving = false;
                match res {
                    Ok(name) => {
                        self.state.markdown_studio.dirty = false;
                        self.state.markdown_studio.notice = Some(format!("已保存 {name}"));
                    }
                    Err(err) => {
                        self.state.markdown_studio.error = Some(err);
                    }
                }
                self.update(Message::LoadOfficeRecents)
            }
            RevealFile => {
                if let Some(path) = self.state.markdown_studio.file_path.clone() {
                    let clean = strip_verbatim_prefix(&path);
                    let target = Path::new(&clean);
                    let dir = target.parent().unwrap_or(target);
                    let _ = open_path_in_os(dir);
                }
                Task::none()
            }
            JumpHeading(line) => {
                if self.state.markdown_studio.view_mode == MarkdownViewMode::Preview {
                    self.state.markdown_studio.view_mode = MarkdownViewMode::Split;
                }
                self.state.markdown_studio.notice = Some(format!("已定位到第 {line} 行"));
                Task::none()
            }
        }
    }
}
