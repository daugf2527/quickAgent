#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! External QuickAgent Markdown Native Studio (`markdown-iced`).
//!
//! Launches as an independent native Iced binary (`renderer: "iced"`), supporting:
//! - Left H1-H6 live outline navigation & workspace `.md` file switcher
//! - Center sticky-gutter `NumberedEditor` with syntax highlighting & Ctrl/Cmd+S save
//! - Right live native Markdown preview (Edit / Split / Preview view modes)
//! - Kernel `studio-context` sync & universal `--headless` / `--headless-repl` verification

use iced::widget::{
    Id, button, column, container, operation, row, scrollable, space, text, text_editor, text_input,
};
use iced::{Alignment, Color, Element, Length, Padding, Rectangle, Task};
use quickagent_iced_sdk::{
    cli::{StudioLaunchArgs, parse_launch_args},
    client::{KernelStudioClient, file_basename, normalize_posix_path, resolve_within_workspace},
    headless::{HeadlessStudioApp, run_headless_cli},
    markdown_view::{OutlineHeading, extract_outline, render_markdown},
    numbered_editor::{INSET, LINE_HEIGHT, NumberedEditor, gutter_width, syntax_format, syntax_settings},
    theme::{
        Palette, StudioTone, badge, bold_font, bordered_card, divider_h, divider_v, flat_surface,
        mono_font, pill_button, primary_button, semibold_font, studio_editor_style,
        studio_input_style, studio_scroll, ui_font,
    },
};
use serde_json::{Value, json};
use std::cell::Cell;
use std::path::PathBuf;

const PRESETS: &[&str] = &["split", "edit", "preview", "dark", "warm"];

const DEMO_MARKDOWN: &str = r#"# QuickAgent 原生 Markdown Studio

外置原生 Iced 渲染视图：零 WebView、秒开低内存，与 Web 版共用同一套插件协议。

## 1. 核心特性

- **目录大纲自动同步**：实时解析 H1–H6 标题，跳过代码块中的 `#` 注释，点击一键跳转并高亮行带。
- **原生带行号编辑器**：左侧吸附行号、`Ctrl/Cmd+S` 保存、脏状态提示与语法高亮。
- **三态布局自由切换**：支持「纯编辑」「左右分屏」「纯预览」，亮色 / 暖纸 / 暗色主题无缝切换。

## 2. 插件双视图协议对比

| 渲染视图 | 适用场景 | 交付产物 |
| --- | --- | --- |
| 原生 Iced (`renderer: "iced"`) | 本地极速写作、大文档浏览、离线低内存 | `bin/markdown-iced` |
| Web (`renderer: "html"`) | 浏览器 / 远程访问 | `page/index.html` |

## 3. 代码块与引用

> 主 Agent 保持极简清爽；所有 Studio 界面通过 `quickagent-iced-sdk` 与 `--headless-repl` 自动完成无头验收。

```rust
pub fn render_outline_count(doc: &str) -> usize {
    quickagent_iced_sdk::markdown_view::extract_outline(doc).len()
}
```

### 快捷键提示

1. `Ctrl/Cmd + S`：保存当前 Markdown 文件到工作区。
2. 点击左侧目录条目：高亮并滚动到对应源码行。
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Edit,
    Split,
    Preview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Outline,
    Files,
}

#[derive(Debug, Clone)]
enum Message {
    EditorAction(text_editor::Action),
    SetViewMode(ViewMode),
    SetSidebarTab(SidebarTab),
    ToggleOutline,
    CycleTheme,
    JumpToHeading(usize),
    SelectWorkspaceFile(String),
    FileFilterChanged(String),
    ToggleNewFileBar,
    NewFileNameChanged(String),
    CreateNewFile,
    InsertSnippet(&'static str),
    SaveFile,
    ReloadFile,
    SyncContextToAgent,
    PollStudioActions,
    StudioActionsLoaded(u64, Vec<Value>),
}

struct MarkdownStudio {
    tone: StudioTone,
    view_mode: ViewMode,
    sidebar_tab: SidebarTab,
    outline_open: bool,
    workspace_root: Option<PathBuf>,
    current_file: String,
    workspace_md_files: Vec<String>,
    file_filter: String,
    new_file_open: bool,
    new_file_name: String,
    editor: text_editor::Content,
    source_cache: String,
    outline: Vec<OutlineHeading>,
    highlight_line: Option<usize>,
    editor_viewport: Cell<Option<Rectangle>>,
    dirty: bool,
    last_action_seq: u64,
    status_notice: String,
    status_is_error: bool,
    kernel: Option<KernelStudioClient>,
}

fn editor_scroll_id() -> Id {
    Id::new("md_editor_scroll")
}

impl MarkdownStudio {
    fn from_args(args: &StudioLaunchArgs) -> (Self, Task<Message>) {
        let workspace_root = args.workspace.as_ref().map(PathBuf::from);
        let kernel = args.kernel_url.as_ref().and_then(|url| {
            KernelStudioClient::new(
                url.clone(),
                args.plugin_id.clone(),
                args.workspace.clone(),
                args.auth_token.clone(),
            )
            .ok()
        });

        let workspace_md_files = workspace_root
            .as_deref()
            .map(discover_markdown_files)
            .unwrap_or_default();

        let (current_file, initial_text, notice) =
            load_initial_markdown(workspace_root.as_deref(), args.file.as_deref());

        let outline = extract_outline(&initial_text);
        let editor = text_editor::Content::with_text(&initial_text);

        let mut app = Self {
            tone: args.theme,
            view_mode: ViewMode::Split,
            sidebar_tab: SidebarTab::Outline,
            outline_open: true,
            workspace_root,
            current_file,
            workspace_md_files,
            file_filter: String::new(),
            new_file_open: false,
            new_file_name: String::new(),
            editor,
            source_cache: initial_text,
            outline,
            highlight_line: Some(1),
            editor_viewport: Cell::new(None),
            dirty: false,
            last_action_seq: 0,
            status_notice: notice,
            status_is_error: false,
            kernel,
        };
        if let Some(ref state) = args.state {
            let _ = app.apply_preset(state);
        }
        (app, Task::none())
    }

    fn set_document(&mut self, file: String, content: String, notice: String) {
        self.current_file = file;
        self.editor = text_editor::Content::with_text(&content);
        self.outline = extract_outline(&content);
        self.source_cache = content;
        self.dirty = false;
        self.highlight_line = Some(1);
        self.status_notice = notice;
        self.status_is_error = false;
    }

    fn sync_context(&mut self) {
        let Some(ref client) = self.kernel else {
            self.status_notice = "离线模式：未连接 QuickAgent 内核".into();
            self.status_is_error = false;
            return;
        };
        let detail = format!(
            "{} · {} 行 · {} 个标题",
            self.current_file,
            self.source_cache.lines().count(),
            self.outline.len()
        );
        let prompt = format!(
            "当前 Markdown Studio 打开文件：`{}`（共 {} 行）。大纲标题：{}",
            self.current_file,
            self.source_cache.lines().count(),
            self.outline
                .iter()
                .take(12)
                .map(|h| format!("H{}:{}", h.level, h.title))
                .collect::<Vec<_>>()
                .join(" / ")
        );
        match client.report_studio_context("Markdown Studio", &detail, &prompt) {
            Ok(()) => {
                self.status_notice = "已同步文档上下文至主 Agent".into();
                self.status_is_error = false;
            }
            Err(err) => {
                self.status_notice = format!("同步失败：{err}");
                self.status_is_error = true;
            }
        }
    }

    fn save_current_file(&mut self) {
        let Some(ref root) = self.workspace_root else {
            self.dirty = false;
            self.status_notice = "演示文档已暂存（传入 --workspace 可落盘保存）".into();
            self.status_is_error = false;
            return;
        };
        match resolve_within_workspace(root, &self.current_file) {
            Ok(target) => {
                if let Err(err) = std::fs::write(&target, self.source_cache.as_bytes()) {
                    self.status_notice = format!("保存失败：{err}");
                    self.status_is_error = true;
                } else {
                    self.dirty = false;
                    self.status_notice = format!("已保存 {}", file_basename(&self.current_file));
                    self.status_is_error = false;
                }
            }
            Err(err) => {
                self.status_notice = format!("路径校验失败：{err}");
                self.status_is_error = true;
            }
        }
    }

    fn update_inner(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::EditorAction(action) => {
                let is_edit = action.is_edit();
                self.editor.perform(action);
                if is_edit {
                    let next = self.editor.text();
                    self.outline = extract_outline(&next);
                    self.source_cache = next;
                    self.dirty = true;
                }
                Task::none()
            }
            Message::SetViewMode(mode) => {
                self.view_mode = mode;
                Task::none()
            }
            Message::SetSidebarTab(tab) => {
                self.sidebar_tab = tab;
                Task::none()
            }
            Message::ToggleOutline => {
                self.outline_open = !self.outline_open;
                Task::none()
            }
            Message::CycleTheme => {
                self.tone = self.tone.next();
                Task::none()
            }
            Message::JumpToHeading(line) => {
                self.highlight_line = Some(line);
                if self.view_mode == ViewMode::Preview {
                    self.view_mode = ViewMode::Split;
                }
                let y = (line.saturating_sub(3) as f32) * LINE_HEIGHT;
                operation::scroll_to(
                    editor_scroll_id(),
                    scrollable::AbsoluteOffset { x: 0.0, y },
                )
            }
            Message::SelectWorkspaceFile(rel) => {
                if let Some(ref root) = self.workspace_root
                    && let Ok(full) = resolve_within_workspace(root, &rel)
                    && let Ok(text) = std::fs::read_to_string(&full)
                {
                    self.set_document(rel.clone(), text, format!("已打开 {}", file_basename(&rel)));
                }
                Task::none()
            }
            Message::FileFilterChanged(q) => {
                self.file_filter = q;
                Task::none()
            }
            Message::ToggleNewFileBar => {
                self.new_file_open = !self.new_file_open;
                Task::none()
            }
            Message::NewFileNameChanged(v) => {
                self.new_file_name = v;
                Task::none()
            }
            Message::CreateNewFile => {
                let normalized = normalize_new_markdown_name(&self.new_file_name);
                if normalized.is_empty() {
                    self.status_notice = "请输入新建文档路径（例如 docs/notes.md）".into();
                    self.status_is_error = true;
                    return Task::none();
                }
                let title = file_basename(&normalized)
                    .trim_end_matches(".md")
                    .to_owned();
                let template = format!("# {title}\n\n");
                if let Some(ref root) = self.workspace_root {
                    match resolve_within_workspace(root, &normalized) {
                        Ok(target) => {
                            if target.exists() {
                                self.status_notice = format!("文件已存在：{normalized}");
                                self.status_is_error = true;
                                return Task::none();
                            }
                            if let Some(parent) = target.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            if let Err(err) = std::fs::write(&target, template.as_bytes()) {
                                self.status_notice = format!("创建失败：{err}");
                                self.status_is_error = true;
                                return Task::none();
                            }
                            self.workspace_md_files = discover_markdown_files(root);
                            self.new_file_name.clear();
                            self.new_file_open = false;
                            self.set_document(
                                normalized.clone(),
                                template,
                                format!("已新建并打开 {normalized}"),
                            );
                        }
                        Err(err) => {
                            self.status_notice = format!("路径非法：{err}");
                            self.status_is_error = true;
                        }
                    }
                } else {
                    self.new_file_name.clear();
                    self.new_file_open = false;
                    self.set_document(
                        normalized.clone(),
                        template,
                        format!("演示模式：已新建内存文档 {normalized}"),
                    );
                }
                Task::none()
            }
            Message::InsertSnippet(snippet) => {
                if self.view_mode == ViewMode::Preview {
                    self.view_mode = ViewMode::Split;
                }
                self.editor.perform(text_editor::Action::Edit(
                    text_editor::Edit::Paste(std::sync::Arc::new(snippet.to_owned())),
                ));
                let next = self.editor.text();
                self.outline = extract_outline(&next);
                self.source_cache = next;
                self.dirty = true;
                Task::none()
            }
            Message::SaveFile => {
                self.save_current_file();
                Task::none()
            }
            Message::ReloadFile => {
                if let Some(ref root) = self.workspace_root
                    && let Ok(full) = resolve_within_workspace(root, &self.current_file)
                    && let Ok(text) = std::fs::read_to_string(&full)
                {
                    self.set_document(
                        self.current_file.clone(),
                        text,
                        format!("已重新加载 {}", file_basename(&self.current_file)),
                    );
                }
                Task::none()
            }
            Message::SyncContextToAgent => {
                self.sync_context();
                Task::none()
            }
            Message::PollStudioActions => {
                let Some(client) = self.kernel.clone() else {
                    return Task::none();
                };
                let after_seq = self.last_action_seq;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            fetch_studio_actions(&client, after_seq)
                        })
                        .await
                        .unwrap_or((after_seq, Vec::new()))
                    },
                    |(latest, actions)| Message::StudioActionsLoaded(latest, actions),
                )
            }
            Message::StudioActionsLoaded(latest, actions) => {
                if latest > self.last_action_seq {
                    self.last_action_seq = latest;
                }
                let mut tasks = Vec::new();
                for act in actions {
                    if let Some(kind) = act["action"].as_str() {
                        tasks.push(self.apply_studio_action(kind, &act["params"]));
                    }
                }
                Task::batch(tasks)
            }
        }
    }

    fn subscription(&self) -> iced::Subscription<Message> {
        if self.kernel.is_some() {
            iced::time::every(std::time::Duration::from_millis(800))
                .map(|_| Message::PollStudioActions)
        } else {
            iced::Subscription::none()
        }
    }

    fn apply_studio_action(&mut self, action: &str, params: &Value) -> Task<Message> {
        if action != "focus_view" {
            return Task::none();
        }
        if let Some(path) = params["path"].as_str().filter(|s| !s.trim().is_empty()) {
            let norm = normalize_posix_path(path);
            if norm != self.current_file
                && let Some(ref root) = self.workspace_root
                && let Ok(full) = resolve_within_workspace(root, &norm)
                && let Ok(text) = std::fs::read_to_string(&full)
            {
                self.set_document(norm.clone(), text, format!("AI 已切换至 {}", file_basename(&norm)));
            }
        }
        if let Some(line) = params["line"].as_u64() {
            let target = (line as usize).max(1);
            self.status_notice = format!("AI 已定位至第 {target} 行");
            self.status_is_error = false;
            return self.update_inner(Message::JumpToHeading(target));
        }
        if let Some(heading) = params["heading"].as_str().filter(|s| !s.trim().is_empty()) {
            let needle = heading.trim().to_ascii_lowercase();
            if let Some(h) = self
                .outline
                .iter()
                .find(|h| h.title.to_ascii_lowercase().contains(&needle))
                .cloned()
            {
                self.status_notice = format!("AI 已跳转至章节「{}」", h.title);
                self.status_is_error = false;
                return self.update_inner(Message::JumpToHeading(h.line));
            }
        }
        Task::none()
    }

    fn view_inner(&self) -> Element<'_, Message> {
        let p = self.tone.palette();

        // Top toolbar
        let mode_btn = |label: &'static str, mode: ViewMode| {
            let active = self.view_mode == mode;
            button(
                text(label)
                    .size(11.5)
                    .font(if active { semibold_font() } else { quickagent_iced_sdk::theme::ui_font() })
                    .shaping(text::Shaping::Advanced),
            )
            .padding([5, 11])
            .style(pill_button(
                if active { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_hover,
                if active { p.brand_deep } else { p.ink_2 },
                7.0,
            ))
            .on_press(Message::SetViewMode(mode))
        };

        let mut title_row = row![
            badge("MD", p.brand_soft, p.brand_deep),
            text(file_basename(&self.current_file))
                .size(13.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(p.ink_1),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if self.dirty {
            title_row = title_row.push(badge("未保存", p.ochre_soft, p.ochre));
        }

        let mode_group = container(
            row![
                mode_btn("纯编辑", ViewMode::Edit),
                mode_btn("分屏", ViewMode::Split),
                mode_btn("纯预览", ViewMode::Preview),
            ]
            .spacing(2),
        )
        .padding(2)
        .style(move |_| flat_surface(p.bg_subtle, 9.0));

        let toolbar = container(
            row![
                button(
                    text(if self.outline_open { "隐藏大纲" } else { "显示大纲" })
                        .size(11.5)
                        .shaping(text::Shaping::Advanced),
                )
                .padding([5, 10])
                .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 7.0))
                .on_press(Message::ToggleOutline),
                title_row,
                space::horizontal(),
                mode_group,
                button(
                    text("同步 AI")
                        .size(11.5)
                        .shaping(text::Shaping::Advanced),
                )
                .padding([5, 10])
                .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 7.0))
                .on_press(Message::SyncContextToAgent),
                button(
                    text(format!("主题·{}", self.tone.label()))
                        .size(11.5)
                        .shaping(text::Shaping::Advanced),
                )
                .padding([5, 10])
                .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 7.0))
                .on_press(Message::CycleTheme),
                button(
                    text("刷新")
                        .size(11.5)
                        .shaping(text::Shaping::Advanced),
                )
                .padding([5, 10])
                .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 7.0))
                .on_press(Message::ReloadFile),
                button(
                    text("保存")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced),
                )
                .padding([5, 14])
                .style(primary_button(p))
                .on_press(Message::SaveFile),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding(Padding::from([10, 16]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_panel, 0.0));

        // Body panes
        let mut body = row![].spacing(0).height(Length::Fill).width(Length::Fill);

        if self.outline_open {
            body = body.push(self.view_outline_sidebar(p)).push(divider_v(p));
        }

        if matches!(self.view_mode, ViewMode::Edit | ViewMode::Split) {
            body = body.push(self.view_editor_pane(p));
        }
        if self.view_mode == ViewMode::Split {
            body = body.push(divider_v(p));
        }
        if matches!(self.view_mode, ViewMode::Preview | ViewMode::Split) {
            body = body.push(self.view_preview_pane(p));
        }

        // Bottom status bar
        let line_count = self.source_cache.lines().count().max(1);
        let word_count = count_words_and_cjk(&self.source_cache);
        let read_mins = (word_count / 320).max(1);
        let status_color = if self.status_is_error { p.coral } else { p.ink_2 };
        let status_bar = container(
            row![
                text(self.status_notice.clone())
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(status_color),
                space::horizontal(),
                text(format!(
                    "{} · {} 行 · {} 字 · 约 {} 分钟 · {} 个标题",
                    normalize_posix_path(&self.current_file),
                    line_count,
                    word_count,
                    read_mins,
                    self.outline.len()
                ))
                .size(11.0)
                .font(mono_font())
                .color(p.ink_3),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding(Padding::from([6, 16]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_panel, 0.0));

        container(
            column![toolbar, divider_h(p), body, divider_h(p), status_bar]
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_canvas, 0.0))
        .into()
    }

    fn view_outline_sidebar(&self, p: Palette) -> Element<'_, Message> {
        let tab_btn = |label: String, tab: SidebarTab| {
            let active = self.sidebar_tab == tab;
            button(
                text(label)
                    .size(11.0)
                    .font(if active { semibold_font() } else { ui_font() })
                    .shaping(text::Shaping::Advanced),
            )
            .padding([4, 9])
            .style(pill_button(
                if active { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_hover,
                if active { p.brand_deep } else { p.ink_2 },
                6.0,
            ))
            .on_press(Message::SetSidebarTab(tab))
        };

        let tabs = row![
            tab_btn(format!("大纲 ({})", self.outline.len()), SidebarTab::Outline),
            tab_btn(
                format!("文件 ({})", self.workspace_md_files.len()),
                SidebarTab::Files
            ),
        ]
        .spacing(4);

        let content: Element<'_, Message> = match self.sidebar_tab {
            SidebarTab::Outline => {
                let mut col = column![].spacing(4).width(Length::Fill);
                if self.outline.is_empty() {
                    col = col.push(
                        text("暂无标题（使用 # 开头创建）")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_3),
                    );
                } else {
                    for h in &self.outline {
                        let indent = ((h.level.saturating_sub(1)) as f32) * 12.0 + 8.0;
                        let active = self.highlight_line == Some(h.line);
                        col = col.push(
                            button(
                                row![
                                    text(format!("H{}", h.level))
                                        .size(9.5)
                                        .font(mono_font())
                                        .color(if active { p.brand_deep } else { p.ink_3 }),
                                    text(h.title.clone())
                                        .size(12.0)
                                        .font(if active { semibold_font() } else { ui_font() })
                                        .wrapping(text::Wrapping::None)
                                        .shaping(text::Shaping::Advanced)
                                        .color(if active { p.ink_1 } else { p.ink_2 }),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center)
                                .width(Length::Fill),
                            )
                            .width(Length::Fill)
                            .padding(Padding {
                                top: 5.0,
                                right: 8.0,
                                bottom: 5.0,
                                left: indent,
                            })
                            .style(pill_button(
                                if active { p.brand_soft } else { Color::TRANSPARENT },
                                p.bg_hover,
                                p.ink_1,
                                6.0,
                            ))
                            .on_press(Message::JumpToHeading(h.line)),
                        );
                    }
                }
                studio_scroll(col, p).height(Length::Fill).into()
            }
            SidebarTab::Files => {
                let mut col = column![
                    row![
                        text_input("筛选 .md 文件…", &self.file_filter)
                            .on_input(Message::FileFilterChanged)
                            .padding([4, 8])
                            .size(11.0)
                            .style(studio_input_style(p)),
                        button(
                            text(if self.new_file_open { "×" } else { "+ 新建" })
                                .size(10.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced),
                        )
                        .padding([4, 8])
                        .style(pill_button(p.brand_soft, p.bg_hover, p.brand_deep, 6.0))
                        .on_press(Message::ToggleNewFileBar),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                ]
                .spacing(6)
                .width(Length::Fill);

                if self.new_file_open {
                    col = col.push(
                        container(
                            column![
                                text_input("docs/new-note.md", &self.new_file_name)
                                    .on_input(Message::NewFileNameChanged)
                                    .on_submit(Message::CreateNewFile)
                                    .padding([4, 8])
                                    .size(11.0)
                                    .style(studio_input_style(p)),
                                button(
                                    text("创建并打开")
                                        .size(11.0)
                                        .font(semibold_font())
                                        .shaping(text::Shaping::Advanced),
                                )
                                .width(Length::Fill)
                                .padding([4, 8])
                                .style(primary_button(p))
                                .on_press(Message::CreateNewFile),
                            ]
                            .spacing(5),
                        )
                        .padding(7)
                        .style(move |_| bordered_card(p.bg_card, p.border, 7.0)),
                    );
                }

                let filter = self.file_filter.trim().to_ascii_lowercase();
                let mut shown = 0usize;
                for path in &self.workspace_md_files {
                    if !filter.is_empty() && !path.to_ascii_lowercase().contains(&filter) {
                        continue;
                    }
                    shown += 1;
                    let active = path == &self.current_file;
                    col = col.push(
                        button(
                            column![
                                text(file_basename(path))
                                    .size(11.5)
                                    .font(if active { semibold_font() } else { ui_font() })
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(if active { p.brand_deep } else { p.ink_1 }),
                                text(path.clone())
                                    .size(9.5)
                                    .font(mono_font())
                                    .wrapping(text::Wrapping::None)
                                    .color(p.ink_3),
                            ]
                            .spacing(1)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([5, 8])
                        .style(pill_button(
                            if active { p.brand_soft } else { Color::TRANSPARENT },
                            p.bg_hover,
                            p.ink_1,
                            6.0,
                        ))
                        .on_press(Message::SelectWorkspaceFile(path.clone())),
                    );
                }
                if shown == 0 {
                    col = col.push(
                        text("暂无匹配的 Markdown 文件")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_3),
                    );
                }
                studio_scroll(col, p).height(Length::Fill).into()
            }
        };

        container(
            column![tabs, divider_h(p), content]
                .spacing(8)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fixed(246.0))
        .height(Length::Fill)
        .padding(Padding::from([12, 10]))
        .style(move |_| flat_surface(p.bg_panel, 0.0))
        .into()
    }

    fn view_editor_pane(&self, p: Palette) -> Element<'_, Message> {
        let lines = self.source_cache.lines().count().max(1);
        let gutter = gutter_width(lines);
        let max_cols = self
            .source_cache
            .lines()
            .map(|l| {
                l.chars()
                    .map(|c| if c == '\t' { 8 } else if !c.is_ascii() { 2 } else { 1 })
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(80);
        let content_w = (max_cols as f32 * 8.2 + gutter + 56.0).clamp(520.0, 6400.0);
        let editor_widget = text_editor(&self.editor)
            .font(mono_font())
            .size(13.0)
            .line_height(text::LineHeight::Absolute(iced::Pixels(LINE_HEIGHT)))
            .padding(Padding {
                top: INSET,
                right: 16.0,
                bottom: 24.0,
                left: gutter + 10.0,
            })
            .width(content_w)
            .height(Length::Shrink)
            .wrapping(text::Wrapping::None)
            .highlight_with::<iced_highlighter::Highlighter>(
                syntax_settings("md", p.is_dark),
                syntax_format,
            )
            .key_binding(|key| {
                use iced::keyboard::Key;
                use text_editor::Binding;
                if matches!(key.status, text_editor::Status::Focused { .. })
                    && matches!(key.key.as_ref(), Key::Character(c) if c.eq_ignore_ascii_case("s"))
                    && key.modifiers.command()
                {
                    return Some(Binding::Custom(Message::SaveFile));
                }
                Binding::from_key_press(key)
            })
            .style(studio_editor_style(p))
            .on_action(Message::EditorAction);

        let numbered = NumberedEditor {
            editor: editor_widget.into(),
            count: lines,
            marked: self.highlight_line.map(|l| (l, l)),
            viewport: &self.editor_viewport,
            palette: p,
        }
        .into_element();

        let fmt_btn = |label: &'static str, snippet: &'static str| {
            button(
                text(label)
                    .size(10.5)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced),
            )
            .padding([3, 7])
            .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 5.0))
            .on_press(Message::InsertSnippet(snippet))
        };

        let format_bar = container(
            row![
                fmt_btn("H1", "\n# 标题\n"),
                fmt_btn("H2", "\n## 小节\n"),
                fmt_btn("B", "**加粗**"),
                fmt_btn("`code`", "`inline`"),
                fmt_btn("引用", "\n> 引用说明\n"),
                fmt_btn("列表", "\n- 列表项\n"),
                fmt_btn("代码块", "\n```rust\n\n```\n"),
                fmt_btn("表格", "\n| 列1 | 列2 |\n| --- | --- |\n| 值1 | 值2 |\n"),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([5, 10]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_panel, 0.0));

        container(
            column![
                format_bar,
                divider_h(p),
                studio_scroll(numbered, p)
                    .direction(scrollable::Direction::Both {
                        vertical: scrollable::Scrollbar::new().width(6).scroller_width(6),
                        horizontal: scrollable::Scrollbar::new().width(6).scroller_width(6),
                    })
                    .id(editor_scroll_id())
                    .width(Length::Fill)
                    .height(Length::Fill),
            ]
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_canvas, 0.0))
        .into()
    }

    fn view_preview_pane(&self, p: Palette) -> Element<'_, Message> {
        let rendered = container(render_markdown(&self.source_cache, p))
            .padding(Padding::from([18, 26]))
            .width(Length::Fill);

        container(studio_scroll(rendered, p).width(Length::Fill).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| flat_surface(p.bg_card, 0.0))
            .into()
    }
}

impl HeadlessStudioApp for MarkdownStudio {
    type Message = Message;

    fn studio_name() -> &'static str {
        "markdown-iced"
    }

    fn presets() -> &'static [&'static str] {
        PRESETS
    }

    fn boot_headless(args: &StudioLaunchArgs) -> (Self, Task<Self::Message>) {
        Self::from_args(args)
    }

    fn apply_preset(&mut self, preset: &str) -> Task<Self::Message> {
        self.tone = StudioTone::PureWhite;
        self.outline_open = true;
        match preset {
            "edit" => self.view_mode = ViewMode::Edit,
            "preview" => self.view_mode = ViewMode::Preview,
            "dark" => {
                self.view_mode = ViewMode::Split;
                self.tone = StudioTone::Dark;
            }
            "warm" => {
                self.view_mode = ViewMode::Split;
                self.tone = StudioTone::WarmPaper;
            }
            _ => self.view_mode = ViewMode::Split,
        }
        Task::none()
    }

    fn set_tone(&mut self, tone: StudioTone) {
        self.tone = tone;
    }

    fn tone(&self) -> StudioTone {
        self.tone
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        self.update_inner(message)
    }

    fn view(&self) -> Element<'_, Self::Message> {
        self.view_inner()
    }

    fn info_json(&self) -> Value {
        json!({
            "studio": "markdown-iced",
            "file": self.current_file,
            "dirty": self.dirty,
            "headings": self.outline.len(),
            "theme": self.tone.as_str(),
        })
    }
}

fn load_initial_markdown(root: Option<&std::path::Path>, file: Option<&str>) -> (String, String, String) {
    if let Some(raw_file) = file {
        if let Some(ws) = root
            && let Ok(full) = resolve_within_workspace(ws, raw_file)
            && let Ok(content) = std::fs::read_to_string(&full)
        {
            return (
                normalize_posix_path(raw_file),
                content,
                format!("已打开工作区文档 {}", file_basename(raw_file)),
            );
        }
        let direct = PathBuf::from(raw_file);
        if direct.is_file()
            && let Ok(content) = std::fs::read_to_string(&direct)
        {
            return (
                normalize_posix_path(raw_file),
                content,
                format!("已打开 {}", file_basename(raw_file)),
            );
        }
    }
    (
        "README.md".to_owned(),
        DEMO_MARKDOWN.to_owned(),
        "Markdown Studio 就绪（示例文档）".to_owned(),
    )
}

fn discover_markdown_files(root: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    walk_markdown_files(root, root, 0, &mut found);
    found.sort();
    found.truncate(120);
    found
}

fn walk_markdown_files(
    root: &std::path::Path,
    dir: &std::path::Path,
    depth: usize,
    out: &mut Vec<String>,
) {
    if depth > 4 || out.len() >= 120 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.')
            || matches!(
                name.as_str(),
                "target" | "target-gpt" | "node_modules" | "bundled_plugins" | "dist" | "build"
            )
        {
            continue;
        }
        if p.is_dir() {
            walk_markdown_files(root, &p, depth + 1, out);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
            && let Ok(rel) = p.strip_prefix(root)
        {
            out.push(normalize_posix_path(&rel.to_string_lossy()));
        }
    }
}

fn normalize_new_markdown_name(raw: &str) -> String {
    let trimmed = normalize_posix_path(raw.trim());
    let clean = trimmed.trim_start_matches('/').trim();
    if clean.is_empty() {
        return String::new();
    }
    let lower = clean.to_ascii_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        clean.to_owned()
    } else {
        format!("{clean}.md")
    }
}

fn fetch_studio_actions(client: &KernelStudioClient, after_seq: u64) -> (u64, Vec<Value>) {
    let url = format!(
        "{}/agent/skill-packages/{}/studio-actions?after_seq={after_seq}",
        client.base_url,
        urlencoding::encode(&client.plugin_id)
    );
    let Ok(http) = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(2))
        .build()
    else {
        return (after_seq, Vec::new());
    };
    let mut req = http.get(url);
    if let Some(ref tok) = client.auth_token {
        req = req.header("x-quickagent-token", tok);
    }
    let Ok(resp) = req.send() else {
        return (after_seq, Vec::new());
    };
    let Ok(val) = resp.json::<Value>() else {
        return (after_seq, Vec::new());
    };
    let latest = val["latest_seq"].as_u64().unwrap_or(after_seq);
    let actions = val["actions"].as_array().cloned().unwrap_or_default();
    (latest, actions)
}

fn count_words_and_cjk(text: &str) -> usize {
    let mut count = 0usize;
    let mut in_ascii_word = false;
    for ch in text.chars() {
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3400}'..='\u{4DBF}').contains(&ch) {
            count += 1;
            in_ascii_word = false;
        } else if ch.is_alphanumeric() {
            if !in_ascii_word {
                count += 1;
                in_ascii_word = true;
            }
        } else {
            in_ascii_word = false;
        }
    }
    count
}

fn main() -> iced::Result {
    let argv: Vec<String> = std::env::args().collect();
    let launch = match parse_launch_args("markdown", &argv) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("markdown-iced error: {err:#}");
            std::process::exit(2);
        }
    };
    if launch.is_headless_mode() {
        if let Err(err) = run_headless_cli::<MarkdownStudio>(&launch) {
            eprintln!("markdown-iced headless error: {err:#}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let launch_for_boot = launch.clone();
    iced::application(
        move || MarkdownStudio::from_args(&launch_for_boot),
        MarkdownStudio::update_inner,
        MarkdownStudio::view_inner,
    )
    .title(|app: &MarkdownStudio| format!("{} — QuickAgent Markdown Studio", file_basename(&app.current_file)))
    .theme(|app: &MarkdownStudio| app.tone.iced_theme())
    .subscription(MarkdownStudio::subscription)
    .window_size(launch.size)
    .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_studio_presets_and_editing_update_outline() {
        let args = StudioLaunchArgs::default_for("markdown");
        let (mut app, _) = MarkdownStudio::from_args(&args);
        assert!(app.outline.len() >= 4);
        let _ = app.apply_preset("dark");
        assert_eq!(app.tone, StudioTone::Dark);
        let _ = app.update_inner(Message::JumpToHeading(7));
        assert_eq!(app.highlight_line, Some(7));
        let _ = app.update_inner(Message::SetViewMode(ViewMode::Preview));
        assert_eq!(app.view_mode, ViewMode::Preview);
        let _ = app.update_inner(Message::InsertSnippet("\n## 新增章节\n"));
        assert!(app.dirty);
        assert!(app.outline.iter().any(|h| h.title == "新增章节"));
    }

    #[test]
    fn new_markdown_name_and_word_count_are_cross_platform() {
        assert_eq!(normalize_new_markdown_name(r"docs\guide"), "docs/guide.md");
        assert_eq!(normalize_new_markdown_name("README.MD"), "README.MD");
        assert_eq!(count_words_and_cjk("Hello world 你好世界"), 6);
    }
}
