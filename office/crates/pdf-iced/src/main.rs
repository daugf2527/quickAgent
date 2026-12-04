#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! External QuickAgent PDF Native Studio (`pdf-iced`).
//!
//! Integrates directly with `bundled_plugins/pdf/bin/pdf-server` (`--tool` JSON-RPC)
//! for real PDF inspection, recursive outline extraction, full-text search, on-demand
//! HiDPI page rendering with LRU image cache, lossless split/rotation export, workspace
//! `.pdf` file switching, AI `studio-context` sync, and built-in `--headless-repl`
//! verification.

use iced::widget::{button, column, container, image, row, space, text, text_input};
use iced::{Alignment, Color, ContentFit, Element, Length, Padding, Task};
use quickagent_iced_sdk::{
    cli::{StudioLaunchArgs, parse_launch_args},
    client::{
        KernelStudioClient, file_basename, normalize_posix_path, resolve_within_workspace,
        strip_verbatim_prefix,
    },
    headless::{HeadlessStudioApp, run_headless_cli},
    theme::{
        Palette, StudioTone, badge, bold_font, bordered_card, divider_h, divider_v, flat_surface,
        mono_font, pill_button, primary_button, semibold_font, studio_input_style, studio_scroll,
        ui_font,
    },
};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};

const PRESETS: &[&str] = &["demo", "outline", "search", "tools", "dark"];
const MAX_CACHED_RENDER_PAGES: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Thumbnails,
    Outline,
    Search,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    Annotations,
    Tools,
}

#[derive(Debug, Clone)]
struct PdfOutlineItem {
    title: String,
    page: usize, // 1-based
    level: u8,
}

#[derive(Debug, Clone)]
struct PdfAnnotation {
    page: usize,
    label: String,
    note: String,
}

#[derive(Debug, Clone)]
struct PdfSearchHit {
    page: usize,
    snippet: String,
}

#[derive(Debug, Clone)]
struct PdfPageData {
    page: usize,
    title: String,
    excerpt: String,
    width_pt: f32,
    height_pt: f32,
    rotation_deg: i32,
    image_handle: Option<image::Handle>,
}

#[derive(Debug, Clone)]
struct RealPdfInspection {
    file_label: String,
    abs_path: PathBuf,
    workspace_root: PathBuf,
    rel_path: String,
    doc_title: String,
    author: String,
    pages: Vec<PdfPageData>,
    outline: Vec<PdfOutlineItem>,
}

#[derive(Debug, Clone)]
struct PageRenderBatch {
    file_label: String,
    images: HashMap<usize, image::Handle>,
    texts: HashMap<usize, String>,
}

#[derive(Debug, Clone)]
enum Message {
    SetNavTab(NavTab),
    SetInspectorTab(InspectorTab),
    GoToPage(usize),
    PageInput(String),
    JumpToPage,
    OpenInput(String),
    OpenPath,
    CopyExcerpt,
    MergeInput(String),
    MergeOutput(String),
    RunMergeExport,
    PrevPage,
    NextPage,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    RotateCw,
    ToggleTextExcerpt,
    SearchQueryChanged(String),
    SubmitSearch,
    NoteDraftChanged(String),
    AddPageNote,
    RemoveNote(usize),
    SplitRangeChanged(String),
    SplitOutputChanged(String),
    RunSplitExport,
    RunRotatedExport,
    SelectWorkspacePdf(String),
    RefreshWorkspacePdfs,
    CycleTheme,
    SyncPageToAgent,
    PdfInspected(Result<RealPdfInspection, String>),
    PageBatchLoaded(Result<PageRenderBatch, String>),
    ServerSearchFinished(Result<Vec<PdfSearchHit>, String>),
    ExportFinished(Result<String, String>),
    PollStudioActions,
    StudioActionsLoaded(u64, Vec<Value>),
}

struct PdfStudio {
    tone: StudioTone,
    kernel: Option<KernelStudioClient>,
    workspace_root: Option<PathBuf>,
    workspace_pdf_files: Vec<String>,
    file_path: String,
    active_abs_path: Option<PathBuf>,
    active_ws_root: Option<PathBuf>,
    active_rel_path: Option<String>,
    doc_title: String,
    doc_author: String,
    is_real_pdf: bool,
    nav_tab: NavTab,
    inspector_tab: InspectorTab,
    pages: Vec<PdfPageData>,
    render_lru: VecDeque<usize>,
    current_page: usize, // 1-based
    zoom_pct: u32,
    page_input: String,
    open_input: String,
    merge_input: String,
    merge_output: String,
    show_excerpt: bool,
    outline: Vec<PdfOutlineItem>,
    search_query: String,
    server_search_hits: Vec<PdfSearchHit>,
    note_draft: String,
    annotations: Vec<PdfAnnotation>,
    split_ranges: String,
    split_output: String,
    last_action_seq: u64,
    busy: bool,
    status_notice: String,
    status_is_error: bool,
}

impl PdfStudio {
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

        let workspace_pdf_files = workspace_root
            .as_deref()
            .map(discover_pdf_files)
            .unwrap_or_default();

        let mut app = Self::demo_state(
            args.theme,
            kernel,
            workspace_root.clone(),
            workspace_pdf_files,
        );
        let mut boot_task = Task::none();

        if let Some(ref raw_file) = args.file {
            if let Some(resolved) = resolve_pdf_path(workspace_root.as_deref(), raw_file) {
                boot_task = app.begin_open_real_pdf(raw_file.clone(), resolved);
            }
        } else if args.state.is_none() && !app.workspace_pdf_files.is_empty() {
            let first = app.workspace_pdf_files[0].clone();
            if let Some(resolved) = resolve_pdf_path(workspace_root.as_deref(), &first) {
                boot_task = app.begin_open_real_pdf(first, resolved);
            }
        }

        if let Some(ref state) = args.state {
            let _ = app.apply_preset(state);
            boot_task = Task::none();
        }
        (app, boot_task)
    }

    fn demo_state(
        tone: StudioTone,
        kernel: Option<KernelStudioClient>,
        workspace_root: Option<PathBuf>,
        workspace_pdf_files: Vec<String>,
    ) -> Self {
        let pages = vec![
            PdfPageData {
                page: 1,
                title: "第 1 页 · 架构总览与跨平台设计规范".into(),
                excerpt: "QuickAgent 外置原生 Iced 插件协议：每个插件独立拥有 Web 与原生 Iced 双渲染视图，主 Agent 保持极简清爽。本文档涵盖 Linux / Windows / macOS 三端路径归一化、HiDPI 渲染与无头自动化验收。".into(),
                width_pt: 612.0,
                height_pt: 792.0,
                rotation_deg: 0,
                image_handle: Some(make_demo_page_image(1)),
            },
            PdfPageData {
                page: 2,
                title: "第 2 页 · 本地服务代理与 SSE 联动总线".into(),
                excerpt: "外置 Studio 通过 /agent/skill-packages/{id}/local-api/* 与 pdf-server --tool 访问插件后端，通过 studio-context 上报当前选区与页码，实现与主 Agent 实时联动。".into(),
                width_pt: 612.0,
                height_pt: 792.0,
                rotation_deg: 0,
                image_handle: Some(make_demo_page_image(2)),
            },
            PdfPageData {
                page: 3,
                title: "第 3 页 · HiDPI 分页渲染与 LRU 页图缓存".into(),
                excerpt: "依据当前窗口 DPI 与缩放倍率按需调用 pdf__render_pages 渲染 PNG 页图，优先预热临近 ±1 页并按 LRU 上限自动释放远端页缓存，保证 500 页 PDF 翻页流畅且内存受控。".into(),
                width_pt: 612.0,
                height_pt: 792.0,
                rotation_deg: 0,
                image_handle: Some(make_demo_page_image(3)),
            },
            PdfPageData {
                page: 4,
                title: "第 4 页 · 批注固化、拆分与合并工作流".into(),
                excerpt: "支持按页添加批注、旋转导出与按范围拆分，直接通过 pdf-server 的 pdf__split / pdf__modify_pages 将结果无损输出到工作区。".into(),
                width_pt: 612.0,
                height_pt: 792.0,
                rotation_deg: 0,
                image_handle: Some(make_demo_page_image(4)),
            },
        ];

        let outline = vec![
            PdfOutlineItem {
                title: "1. 架构总览与设计目标".into(),
                page: 1,
                level: 1,
            },
            PdfOutlineItem {
                title: "1.1 外置双渲染视图模型".into(),
                page: 1,
                level: 2,
            },
            PdfOutlineItem {
                title: "2. 本地服务代理与 SSE 总线".into(),
                page: 2,
                level: 1,
            },
            PdfOutlineItem {
                title: "3. HiDPI 分页渲染与缓存".into(),
                page: 3,
                level: 1,
            },
            PdfOutlineItem {
                title: "4. 批注、拆分与合并".into(),
                page: 4,
                level: 1,
            },
        ];

        let annotations = vec![
            PdfAnnotation {
                page: 1,
                label: "架构确认".into(),
                note: "确认 Windows 下所有子进程均带 CREATE_NO_WINDOW，避免闪黑框。".into(),
            },
            PdfAnnotation {
                page: 2,
                label: "联动重点".into(),
                note: "Web 与 Iced 共用 studio-context 接口，切换视图无需重复配置。".into(),
            },
        ];

        Self {
            tone,
            kernel,
            workspace_root,
            workspace_pdf_files,
            file_path: "docs/QuickAgent-Architecture-Guide.pdf".into(),
            active_abs_path: None,
            active_ws_root: None,
            active_rel_path: None,
            doc_title: "QuickAgent Architecture Guide".into(),
            doc_author: "QuickAgent".into(),
            is_real_pdf: false,
            nav_tab: NavTab::Thumbnails,
            inspector_tab: InspectorTab::Annotations,
            pages,
            render_lru: VecDeque::new(),
            current_page: 1,
            zoom_pct: 100,
            page_input: "1".into(),
            open_input: String::new(),
            merge_input: String::new(),
            merge_output: "合并.pdf".into(),
            show_excerpt: true,
            outline,
            search_query: String::new(),
            server_search_hits: Vec::new(),
            note_draft: String::new(),
            annotations,
            split_ranges: "1-2".into(),
            split_output: "extracted-pages.pdf".into(),
            last_action_seq: 0,
            busy: false,
            status_notice: "PDF Studio 就绪（示例文档；工作区有 .pdf 时可在左侧「文件」切换或通过 --file 打开）".into(),
            status_is_error: false,
        }
    }

    fn begin_open_real_pdf(&mut self, label: String, abs_path: PathBuf) -> Task<Message> {
        let (ws_root, rel_path) =
            split_workspace_and_rel(self.workspace_root.as_deref(), &abs_path);
        if self.busy {
            return Task::none();
        }
        self.busy = true;
        self.status_notice = format!("正在通过 pdf-server 解析：{}", file_basename(&label));
        self.status_is_error = false;
        self.open_input = label.clone();
        inspect_real_pdf_task(label, abs_path, ws_root, rel_path)
    }

    fn request_window_render(&mut self) -> Task<Message> {
        if !self.is_real_pdf {
            return Task::none();
        }
        let (Some(abs_path), Some(ws_root), Some(rel_path)) = (
            self.active_abs_path.clone(),
            self.active_ws_root.clone(),
            self.active_rel_path.clone(),
        ) else {
            return Task::none();
        };
        let total = self.pages.len();
        if total == 0 {
            return Task::none();
        }
        let start = self.current_page.saturating_sub(1).max(1);
        let end = (self.current_page + 1).min(total);
        let missing_pages: Vec<usize> = (start..=end)
            .filter(|&p| {
                self.pages
                    .get(p - 1)
                    .is_some_and(|pg| pg.image_handle.is_none())
            })
            .collect();
        let need_text = self
            .pages
            .get(self.current_page - 1)
            .is_some_and(|pg| pg.excerpt.is_empty());
        if missing_pages.is_empty() && !need_text {
            return Task::none();
        }
        let dpi = ((120.0 * (self.zoom_pct as f32 / 100.0)).round() as u32).clamp(96, 220);
        render_and_read_batch_task(
            self.file_path.clone(),
            abs_path,
            ws_root,
            rel_path,
            missing_pages,
            if need_text {
                Some(self.current_page)
            } else {
                None
            },
            dpi,
        )
    }

    fn record_lru_page(&mut self, page: usize) {
        self.render_lru.retain(|&p| p != page);
        self.render_lru.push_back(page);
        while self.render_lru.len() > MAX_CACHED_RENDER_PAGES {
            if let Some(evict) = self.render_lru.pop_front()
                && evict != self.current_page
                && let Some(slot) = self.pages.get_mut(evict.saturating_sub(1))
            {
                slot.image_handle = None;
            }
        }
    }

    fn rotation(&self) -> i32 {
        self.current_page_data().map_or(0, |p| p.rotation_deg)
    }

    fn current_page_data(&self) -> Option<&PdfPageData> {
        self.pages.get(self.current_page.saturating_sub(1))
    }

    fn search_hits(&self) -> Vec<PdfSearchHit> {
        if self.is_real_pdf && !self.server_search_hits.is_empty() {
            return self.server_search_hits.clone();
        }
        let q = self.search_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        self.pages
            .iter()
            .filter(|pg| {
                pg.title.to_ascii_lowercase().contains(&q)
                    || pg.excerpt.to_ascii_lowercase().contains(&q)
            })
            .map(|pg| PdfSearchHit {
                page: pg.page,
                snippet: if !pg.excerpt.is_empty() {
                    truncate_chars(&pg.excerpt, 90)
                } else {
                    pg.title.clone()
                },
            })
            .collect()
    }

    fn sync_page_to_agent(&mut self) {
        let excerpt = self
            .current_page_data()
            .map(|p| truncate_chars(&p.excerpt, 600))
            .unwrap_or_default();
        let page_notes: Vec<String> = self
            .annotations
            .iter()
            .filter(|a| a.page == self.current_page)
            .map(|a| format!("[{}] {}", a.label, a.note))
            .collect();
        let detail = format!(
            "{} · 第 {}/{} 页 · {}%",
            file_basename(&self.file_path),
            self.current_page,
            self.pages.len(),
            self.zoom_pct
        );
        if let Some(ref client) = self.kernel {
            let notes_block = if page_notes.is_empty() {
                String::new()
            } else {
                format!("\n用户批注：\n- {}", page_notes.join("\n- "))
            };
            let prompt = format!(
                "当前 PDF Studio 打开：`{}`（标题：{}），正在浏览第 {}/{} 页（缩放 {}%，旋转 {}°）。\n当前页文本摘录：\n{}{}",
                self.file_path,
                self.doc_title,
                self.current_page,
                self.pages.len(),
                self.zoom_pct,
                self.rotation(),
                if excerpt.is_empty() {
                    "（无文本层/扫描页）"
                } else {
                    &excerpt
                },
                notes_block
            );
            match client.report_studio_context("PDF Studio", &detail, &prompt) {
                Ok(()) => {
                    self.status_notice =
                        format!("已同步第 {} 页上下文至主 Agent", self.current_page);
                    self.status_is_error = false;
                }
                Err(err) => {
                    self.status_notice = format!("同步 AI 失败：{err:#}");
                    self.status_is_error = true;
                }
            }
        } else {
            self.status_notice = format!("当前焦点：{detail}（离线演示）");
            self.status_is_error = false;
        }
    }

    fn update_inner(&mut self, message: Message) -> Task<Message> {
        if self.busy
            && matches!(
                message,
                Message::OpenPath
                    | Message::SelectWorkspacePdf(_)
                    | Message::RunSplitExport
                    | Message::RunMergeExport
                    | Message::RunRotatedExport
                    | Message::SubmitSearch
            )
        {
            return Task::none();
        }
        match message {
            Message::SetNavTab(tab) => {
                self.nav_tab = tab;
                Task::none()
            }
            Message::SetInspectorTab(tab) => {
                self.inspector_tab = tab;
                Task::none()
            }
            Message::PageInput(value) => {
                self.page_input = value;
                Task::none()
            }
            Message::JumpToPage => match self.page_input.trim().parse::<usize>() {
                Ok(page) if (1..=self.pages.len()).contains(&page) => {
                    self.update_inner(Message::GoToPage(page))
                }
                _ => {
                    self.status_notice = format!("请输入 1 至 {} 之间的页码", self.pages.len());
                    self.status_is_error = true;
                    Task::none()
                }
            },
            Message::OpenInput(value) => {
                self.open_input = value;
                Task::none()
            }
            Message::OpenPath => self.update_inner(Message::SelectWorkspacePdf(
                self.open_input.trim().to_owned(),
            )),
            Message::CopyExcerpt => {
                if let Some(page) = self
                    .current_page_data()
                    .filter(|page| !page.excerpt.trim().is_empty())
                {
                    let excerpt = page.excerpt.clone();
                    self.status_notice = format!("已复制第 {} 页的文字摘录", self.current_page);
                    self.status_is_error = false;
                    iced::clipboard::write(excerpt)
                } else {
                    self.status_notice = "没有可复制的文字；扫描件需要先做 OCR".into();
                    self.status_is_error = true;
                    Task::none()
                }
            }
            Message::MergeInput(value) => {
                self.merge_input = value;
                Task::none()
            }
            Message::MergeOutput(value) => {
                self.merge_output = value;
                Task::none()
            }
            Message::RunMergeExport => {
                let (Some(ws), Some(first)) =
                    (self.active_ws_root.clone(), self.active_rel_path.clone())
                else {
                    self.status_notice = "请先打开要合并的第一份 PDF".into();
                    self.status_is_error = true;
                    return Task::none();
                };
                let Some(second_path) = resolve_pdf_path(Some(&ws), &self.merge_input) else {
                    self.status_notice = "请选择工作区里要追加的 PDF 文件".into();
                    self.status_is_error = true;
                    return Task::none();
                };
                if self.active_abs_path.as_ref() == Some(&second_path) {
                    self.status_notice = "请选择另一份 PDF，不可与当前文件相同".into();
                    self.status_is_error = true;
                    return Task::none();
                }
                let (_, second) = split_workspace_and_rel(Some(&ws), &second_path);
                let out = self.merge_output.trim().to_owned();
                if !is_pdf(Path::new(&out)) {
                    self.status_notice = "请输入以 .pdf 结尾的输出文件名".into();
                    self.status_is_error = true;
                    return Task::none();
                }
                self.busy = true;
                self.status_notice = format!("正在合并 PDF：{out}…");
                self.status_is_error = false;
                export_pdf_task(ws, "pdf__merge", json!({ "paths": [first, second] }), out)
            }
            Message::GoToPage(page) => {
                self.current_page = page.clamp(1, self.pages.len().max(1));
                self.page_input = self.current_page.to_string();
                self.status_notice = format!("已跳转至第 {} 页", self.current_page);
                self.status_is_error = false;
                self.request_window_render()
            }
            Message::PrevPage => {
                self.update_inner(Message::GoToPage(self.current_page.saturating_sub(1)))
            }
            Message::NextPage => self.update_inner(Message::GoToPage(self.current_page + 1)),
            Message::ZoomIn => {
                self.zoom_pct = (self.zoom_pct + 20).min(250);
                Task::none()
            }
            Message::ZoomOut => {
                self.zoom_pct = self.zoom_pct.saturating_sub(20).max(50);
                Task::none()
            }
            Message::ZoomReset => {
                self.zoom_pct = 100;
                Task::none()
            }
            Message::RotateCw => {
                if let Some(pg) = self.pages.get_mut(self.current_page.saturating_sub(1)) {
                    pg.rotation_deg = (pg.rotation_deg + 90) % 360;
                }
                self.status_notice =
                    format!("第 {} 页已旋转 {}°", self.current_page, self.rotation());
                self.status_is_error = false;
                Task::none()
            }
            Message::ToggleTextExcerpt => {
                self.show_excerpt = !self.show_excerpt;
                Task::none()
            }
            Message::SearchQueryChanged(q) => {
                self.search_query = q;
                if self.search_query.trim().is_empty() {
                    self.server_search_hits.clear();
                }
                Task::none()
            }
            Message::SubmitSearch => {
                let query = self.search_query.trim().to_owned();
                if query.is_empty() {
                    self.server_search_hits.clear();
                    return Task::none();
                }
                if self.is_real_pdf
                    && let (Some(ws_root), Some(rel_path)) =
                        (self.active_ws_root.clone(), self.active_rel_path.clone())
                {
                    self.busy = true;
                    self.status_notice = format!("正在全文检索「{query}」…");
                    self.status_is_error = false;
                    return search_real_pdf_task(ws_root, rel_path, query);
                }
                let hits = self.search_hits().len();
                self.status_notice = format!("本地检索「{query}」命中 {hits} 页");
                self.status_is_error = false;
                Task::none()
            }
            Message::NoteDraftChanged(txt) => {
                self.note_draft = txt;
                Task::none()
            }
            Message::AddPageNote => {
                let trimmed = self.note_draft.trim().to_owned();
                if !trimmed.is_empty() {
                    self.annotations.push(PdfAnnotation {
                        page: self.current_page,
                        label: format!("P{} 批注", self.current_page),
                        note: trimmed,
                    });
                    self.note_draft.clear();
                    self.status_notice = format!("已在第 {} 页添加批注", self.current_page);
                    self.status_is_error = false;
                }
                Task::none()
            }
            Message::RemoveNote(idx) => {
                if idx < self.annotations.len() {
                    self.annotations.remove(idx);
                }
                Task::none()
            }
            Message::SplitRangeChanged(v) => {
                self.split_ranges = v;
                Task::none()
            }
            Message::SplitOutputChanged(v) => {
                self.split_output = v;
                Task::none()
            }
            Message::RunSplitExport => {
                if !self.is_real_pdf {
                    self.status_notice =
                        "当前为示例文档，请先打开工作区真实 .pdf 再拆分导出".into();
                    self.status_is_error = true;
                    return Task::none();
                }
                let (Some(ws_root), Some(rel_path)) =
                    (self.active_ws_root.clone(), self.active_rel_path.clone())
                else {
                    return Task::none();
                };
                let ranges = self.split_ranges.trim().to_owned();
                let out = self.split_output.trim().to_owned();
                if ranges.is_empty() || out.is_empty() {
                    self.status_notice = "请填写页码范围（如 1-3,5）和输出文件名".into();
                    self.status_is_error = true;
                    return Task::none();
                }
                self.busy = true;
                self.status_notice = format!("正在调用 pdf-server 拆分页面 {ranges} -> {out}…");
                self.status_is_error = false;
                export_pdf_task(
                    ws_root,
                    "pdf__split",
                    json!({ "path": rel_path, "ranges": ranges }),
                    out,
                )
            }
            Message::RunRotatedExport => {
                if !self.is_real_pdf {
                    self.status_notice =
                        "当前为示例文档，请先打开工作区真实 .pdf 再导出旋转副本".into();
                    self.status_is_error = true;
                    return Task::none();
                }
                let (Some(ws_root), Some(rel_path)) =
                    (self.active_ws_root.clone(), self.active_rel_path.clone())
                else {
                    return Task::none();
                };
                let page_ops: Vec<Value> = self
                    .pages
                    .iter()
                    .map(|pg| json!({ "page": pg.page, "rotation": pg.rotation_deg }))
                    .collect();
                let out = default_rotated_output_name(&rel_path);
                self.busy = true;
                self.status_notice = format!("正在固化旋转页序 -> {out}…");
                self.status_is_error = false;
                export_pdf_task(
                    ws_root,
                    "pdf__modify_pages",
                    json!({ "path": rel_path, "page_ops": page_ops }),
                    out,
                )
            }
            Message::SelectWorkspacePdf(rel) => {
                if let Some(resolved) = resolve_pdf_path(self.workspace_root.as_deref(), &rel) {
                    return self.begin_open_real_pdf(rel, resolved);
                }
                self.status_notice =
                    format!("无法打开：请输入有效的 PDF 路径，并确保文件在当前工作区内（{rel}）");
                self.status_is_error = true;
                Task::none()
            }
            Message::RefreshWorkspacePdfs => {
                if let Some(ref ws) = self.workspace_root {
                    self.workspace_pdf_files = discover_pdf_files(ws);
                    self.status_notice = format!(
                        "已刷新工作区 PDF 列表（共 {} 个）",
                        self.workspace_pdf_files.len()
                    );
                    self.status_is_error = false;
                }
                Task::none()
            }
            Message::CycleTheme => {
                self.tone = self.tone.next();
                Task::none()
            }
            Message::SyncPageToAgent => {
                self.sync_page_to_agent();
                Task::none()
            }
            Message::PdfInspected(res) => {
                self.busy = false;
                match res {
                    Ok(info) => {
                        self.file_path = info.file_label;
                        self.active_abs_path = Some(info.abs_path);
                        self.active_ws_root = Some(info.workspace_root);
                        self.split_output = default_split_output_name(&info.rel_path);
                        self.active_rel_path = Some(info.rel_path);
                        self.doc_title = info.doc_title;
                        self.doc_author = info.author;
                        self.pages = info.pages;
                        self.outline = info.outline;
                        self.render_lru.clear();
                        self.server_search_hits.clear();
                        self.current_page = 1;
                        self.page_input = "1".into();
                        self.annotations.clear();
                        self.note_draft.clear();
                        self.merge_input.clear();
                        self.is_real_pdf = true;
                        self.status_notice = format!(
                            "已加载 {}（共 {} 页 · {} 条目录），正在按需渲染首页…",
                            file_basename(&self.file_path),
                            self.pages.len(),
                            self.outline.len()
                        );
                        self.status_is_error = false;
                        return self.request_window_render();
                    }
                    Err(err) => {
                        self.status_notice = format!("解析 PDF 失败（保持当前视图）：{err}");
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::PageBatchLoaded(res) => {
                // Rendering does not own the foreground operation state.
                match res {
                    Ok(batch) => {
                        if batch.file_label != self.file_path {
                            return Task::none();
                        }
                        let rendered_count = batch.images.len();
                        for (pnum, handle) in batch.images {
                            if let Some(pg) = self.pages.get_mut(pnum.saturating_sub(1)) {
                                pg.image_handle = Some(handle);
                            }
                            self.record_lru_page(pnum);
                        }
                        for (pnum, txt) in batch.texts {
                            if let Some(pg) = self.pages.get_mut(pnum.saturating_sub(1)) {
                                pg.excerpt = txt;
                            }
                        }
                        if rendered_count > 0 && !self.busy {
                            self.status_notice = format!(
                                "{} · 第 {}/{} 页已高清渲染（缓存 {}/{} 页）",
                                file_basename(&self.file_path),
                                self.current_page,
                                self.pages.len(),
                                self.render_lru.len(),
                                MAX_CACHED_RENDER_PAGES
                            );
                            self.status_is_error = false;
                        }
                    }
                    Err(err) => {
                        self.status_notice = format!("页图渲染失败：{err}");
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::ServerSearchFinished(res) => {
                self.busy = false;
                match res {
                    Ok(hits) => {
                        let count = hits.len();
                        self.server_search_hits = hits;
                        self.status_notice = format!(
                            "全文检索「{}」完成：共 {} 处命中",
                            self.search_query.trim(),
                            count
                        );
                        self.status_is_error = false;
                    }
                    Err(err) => {
                        self.status_notice = format!("pdf-server 检索失败：{err}");
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::ExportFinished(res) => {
                self.busy = false;
                match res {
                    Ok(out) => {
                        if let Some(ref ws) = self.workspace_root {
                            self.workspace_pdf_files = discover_pdf_files(ws);
                        }
                        self.status_notice = format!("导出成功：{out}");
                        self.status_is_error = false;
                    }
                    Err(err) => {
                        self.status_notice = format!("导出失败：{err}");
                        self.status_is_error = true;
                    }
                }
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
        let mut tasks = Vec::new();
        if let Some(path) = params["path"].as_str().filter(|s| !s.trim().is_empty()) {
            let norm = normalize_posix_path(path);
            if norm != self.file_path
                && let Some(resolved) = resolve_pdf_path(self.workspace_root.as_deref(), &norm)
            {
                tasks.push(self.begin_open_real_pdf(norm, resolved));
            }
        }
        if let Some(zoom) = params["zoom_pct"].as_u64() {
            self.zoom_pct = (zoom as u32).clamp(50, 250);
        }
        if let Some(page) = params["page"].as_u64() {
            self.current_page = (page as usize).clamp(1, self.pages.len().max(1));
            self.page_input = self.current_page.to_string();
            self.status_notice = format!("AI 已跳转至第 {} 页", self.current_page);
            self.status_is_error = false;
            tasks.push(self.request_window_render());
        }
        if let Some(query) = params["query"].as_str().filter(|s| !s.trim().is_empty()) {
            self.nav_tab = NavTab::Search;
            self.search_query = query.to_owned();
            tasks.push(self.update_inner(Message::SubmitSearch));
        }
        Task::batch(tasks)
    }

    fn view_inner(&self) -> Element<'_, Message> {
        let p = self.tone.palette();

        let toolbar = container(
            row![
                badge("PDF", p.coral_soft, p.coral),
                text(file_basename(&self.file_path))
                    .size(13.5)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.ink_1),
                badge(
                    if self.is_real_pdf { "本地" } else { "示例" },
                    if self.is_real_pdf {
                        p.brand_soft
                    } else {
                        p.bg_subtle
                    },
                    if self.is_real_pdf {
                        p.brand_deep
                    } else {
                        p.ink_3
                    },
                ),
                space::horizontal(),
                button(text("上一页").size(11.0).shaping(text::Shaping::Advanced))
                    .padding([4, 9])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 6.0))
                    .on_press(Message::PrevPage),
                text_input("页码", &self.page_input)
                    .on_input(Message::PageInput)
                    .on_submit(Message::JumpToPage)
                    .padding([4, 6])
                    .size(11.5)
                    .width(55)
                    .style(studio_input_style(p)),
                text(format!("/ {}", self.pages.len().max(1)))
                    .size(12.0)
                    .font(mono_font())
                    .color(p.ink_1),
                button(text("跳转").size(11.0).shaping(text::Shaping::Advanced))
                    .padding([4, 7])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 6.0))
                    .on_press(Message::JumpToPage),
                button(text("下一页").size(11.0).shaping(text::Shaping::Advanced))
                    .padding([4, 9])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 6.0))
                    .on_press(Message::NextPage),
                button(text("-").size(12.0).font(mono_font()))
                    .padding([4, 8])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_1, 6.0))
                    .on_press(Message::ZoomOut),
                button(
                    text(format!("{}%", self.zoom_pct))
                        .size(11.0)
                        .font(mono_font())
                )
                .padding([4, 8])
                .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_1, 6.0))
                .on_press(Message::ZoomReset),
                button(text("+").size(12.0).font(mono_font()))
                    .padding([4, 8])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_1, 6.0))
                    .on_press(Message::ZoomIn),
                button(
                    text(format!("旋转 {}°", self.rotation()))
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                )
                .padding([4, 9])
                .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 6.0))
                .on_press(Message::RotateCw),
                button(
                    text(if self.show_excerpt {
                        "隐藏文本"
                    } else {
                        "提取文本"
                    })
                    .size(11.0)
                    .shaping(text::Shaping::Advanced),
                )
                .padding([4, 9])
                .style(pill_button(
                    if self.show_excerpt {
                        p.brand_soft
                    } else {
                        p.bg_subtle
                    },
                    p.bg_hover,
                    if self.show_excerpt {
                        p.brand_deep
                    } else {
                        p.ink_2
                    },
                    6.0,
                ))
                .on_press(Message::ToggleTextExcerpt),
                button(
                    text(format!("主题·{}", self.tone.label()))
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                )
                .padding([4, 9])
                .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 6.0))
                .on_press(Message::CycleTheme),
                button(
                    text("同步当前页给 AI")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced),
                )
                .padding([5, 12])
                .style(primary_button(p))
                .on_press(Message::SyncPageToAgent),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding(Padding::from([10, 16]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_panel, 0.0));

        let body = row![
            self.view_nav_sidebar(p),
            divider_v(p),
            self.view_page_canvas(p),
            divider_v(p),
            self.view_right_inspector(p),
        ]
        .width(Length::Fill)
        .height(Length::Fill);

        let status_bar = container(
            row![
                text(self.status_notice.clone())
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(if self.status_is_error {
                        p.coral
                    } else {
                        p.ink_2
                    }),
                space::horizontal(),
                text(format!(
                    "第 {}/{} 页 · {}% · 旋转 {}° · {} 条批注{}",
                    self.current_page,
                    self.pages.len(),
                    self.zoom_pct,
                    self.rotation(),
                    self.annotations.len(),
                    if self.busy { " · 处理中…" } else { "" }
                ))
                .size(11.0)
                .font(mono_font())
                .color(p.ink_3),
            ]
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

    fn view_nav_sidebar(&self, p: Palette) -> Element<'_, Message> {
        let tab_btn = |label: &'static str, tab: NavTab| {
            let active = self.nav_tab == tab;
            button(
                text(label)
                    .size(10.5)
                    .font(if active { semibold_font() } else { ui_font() })
                    .shaping(text::Shaping::Advanced),
            )
            .padding([4, 7])
            .style(pill_button(
                if active {
                    p.brand_soft
                } else {
                    Color::TRANSPARENT
                },
                p.bg_hover,
                if active { p.brand_deep } else { p.ink_2 },
                6.0,
            ))
            .on_press(Message::SetNavTab(tab))
        };

        let tabs = row![
            tab_btn("缩略图", NavTab::Thumbnails),
            tab_btn("目录", NavTab::Outline),
            tab_btn("搜索", NavTab::Search),
            tab_btn("文件", NavTab::Files),
        ]
        .spacing(3);

        let content: Element<'_, Message> = match self.nav_tab {
            NavTab::Thumbnails => {
                let mut col = column![].spacing(10).width(Length::Fill);
                for pg in &self.pages {
                    let active = pg.page == self.current_page;
                    let thumb_inner: Element<'_, Message> =
                        if let Some(ref handle) = pg.image_handle {
                            image(handle.clone())
                                .width(Length::Fill)
                                .rotation(iced::Rotation::Solid(iced::Radians(
                                    (pg.rotation_deg as f32).to_radians(),
                                )))
                                .height(Length::Fixed(112.0))
                                .content_fit(ContentFit::Contain)
                                .into()
                        } else {
                            container(
                                column![
                                    text(format!("P{}", pg.page))
                                        .size(16.0)
                                        .font(bold_font())
                                        .color(p.ink_3),
                                    text("点击按需渲染")
                                        .size(10.0)
                                        .shaping(text::Shaping::Advanced)
                                        .color(p.ink_3),
                                ]
                                .spacing(4)
                                .align_x(Alignment::Center),
                            )
                            .height(Length::Fixed(112.0))
                            .width(Length::Fill)
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .into()
                        };
                    let border = if active { p.brand } else { p.border };
                    col = col.push(
                        button(
                            column![
                                container(thumb_inner)
                                    .width(Length::Fill)
                                    .padding(4)
                                    .style(move |_| bordered_card(p.bg_card, border, 8.0)),
                                text(format!("第 {} 页", pg.page))
                                    .size(11.0)
                                    .font(if active { semibold_font() } else { mono_font() })
                                    .color(if active { p.brand_deep } else { p.ink_2 }),
                            ]
                            .spacing(4)
                            .align_x(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding(4)
                        .style(pill_button(
                            if active {
                                p.brand_mist
                            } else {
                                Color::TRANSPARENT
                            },
                            p.bg_hover,
                            p.ink_1,
                            10.0,
                        ))
                        .on_press(Message::GoToPage(pg.page)),
                    );
                }
                studio_scroll(col, p).height(Length::Fill).into()
            }
            NavTab::Outline => {
                let mut col = column![].spacing(4).width(Length::Fill);
                if self.outline.is_empty() {
                    col = col.push(
                        text("该 PDF 未包含书签目录")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_3),
                    );
                } else {
                    for item in &self.outline {
                        let indent = ((item.level.saturating_sub(1)) as f32) * 12.0 + 8.0;
                        let active = item.page == self.current_page;
                        col = col.push(
                            button(
                                row![
                                    text(item.title.clone())
                                        .size(11.5)
                                        .font(if active { semibold_font() } else { ui_font() })
                                        .shaping(text::Shaping::Advanced)
                                        .color(if active { p.ink_1 } else { p.ink_2 }),
                                    space::horizontal(),
                                    text(format!("P{}", item.page))
                                        .size(10.0)
                                        .font(mono_font())
                                        .color(p.ink_3),
                                ]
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
                                if active {
                                    p.brand_soft
                                } else {
                                    Color::TRANSPARENT
                                },
                                p.bg_hover,
                                p.ink_1,
                                6.0,
                            ))
                            .on_press(Message::GoToPage(item.page)),
                        );
                    }
                }
                studio_scroll(col, p).height(Length::Fill).into()
            }
            NavTab::Search => {
                let hits = self.search_hits();
                let mut col = column![
                    row![
                        text_input("输入关键词回车全文检索…", &self.search_query)
                            .on_input(Message::SearchQueryChanged)
                            .on_submit(Message::SubmitSearch)
                            .padding([6, 9])
                            .size(11.5)
                            .style(studio_input_style(p)),
                        button(
                            text("查")
                                .size(11.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                        )
                        .padding([6, 9])
                        .style(primary_button(p))
                        .on_press(Message::SubmitSearch),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                ]
                .spacing(8)
                .width(Length::Fill);
                if self.search_query.trim().is_empty() {
                    col = col.push(
                        text("支持通过 pdf-server 对整本 PDF 执行全文检索")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_3),
                    );
                } else if hits.is_empty() {
                    col = col.push(
                        text("未找到匹配页面（按回车触发全本检索）")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_3),
                    );
                } else {
                    for hit in hits {
                        col = col.push(
                            button(
                                column![
                                    badge(
                                        format!("第 {} 页", hit.page),
                                        p.brand_soft,
                                        p.brand_deep
                                    ),
                                    text(hit.snippet)
                                        .size(11.0)
                                        .line_height(1.4)
                                        .shaping(text::Shaping::Advanced)
                                        .color(p.ink_1),
                                ]
                                .spacing(4)
                                .width(Length::Fill),
                            )
                            .width(Length::Fill)
                            .padding([6, 8])
                            .style(pill_button(p.bg_card, p.bg_hover, p.ink_1, 8.0))
                            .on_press(Message::GoToPage(hit.page)),
                        );
                    }
                }
                studio_scroll(col, p).height(Length::Fill).into()
            }
            NavTab::Files => {
                let mut col = column![
                    row![
                        text_input("工作区 PDF 路径", &self.open_input)
                            .on_input(Message::OpenInput)
                            .on_submit(Message::OpenPath)
                            .padding([5, 8])
                            .size(11.5)
                            .style(studio_input_style(p)),
                        button(text("打开").size(11.0).shaping(text::Shaping::Advanced))
                            .padding([5, 9])
                            .style(primary_button(p))
                            .on_press_maybe((!self.busy).then_some(Message::OpenPath)),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                    row![
                        text(format!("工作区 PDF ({})", self.workspace_pdf_files.len()))
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_2),
                        space::horizontal(),
                        button(text("刷新").size(10.5).shaping(text::Shaping::Advanced))
                            .padding([3, 7])
                            .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 5.0))
                            .on_press(Message::RefreshWorkspacePdfs),
                    ]
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                ]
                .spacing(6)
                .width(Length::Fill);

                if self.workspace_pdf_files.is_empty() {
                    col = col.push(
                        text("当前工作区未扫描到 .pdf 文件")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_3),
                    );
                } else {
                    for file in &self.workspace_pdf_files {
                        let active = file == &self.file_path
                            || self.active_rel_path.as_deref() == Some(file.as_str());
                        col = col.push(
                            button(
                                column![
                                    text(file_basename(file))
                                        .size(11.5)
                                        .font(if active { semibold_font() } else { ui_font() })
                                        .shaping(text::Shaping::Advanced)
                                        .color(if active { p.brand_deep } else { p.ink_1 }),
                                    text(file.clone())
                                        .size(10.0)
                                        .font(mono_font())
                                        .color(p.ink_3),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                            )
                            .width(Length::Fill)
                            .padding([6, 8])
                            .style(pill_button(
                                if active {
                                    p.brand_soft
                                } else {
                                    Color::TRANSPARENT
                                },
                                p.bg_hover,
                                p.ink_1,
                                6.0,
                            ))
                            .on_press(Message::SelectWorkspacePdf(file.clone())),
                        );
                    }
                }
                studio_scroll(col, p).height(Length::Fill).into()
            }
        };

        container(
            column![tabs, divider_h(p), content]
                .spacing(10)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fixed(246.0))
        .height(Length::Fill)
        .padding(Padding::from([12, 10]))
        .style(move |_| flat_surface(p.bg_panel, 0.0))
        .into()
    }

    fn view_page_canvas(&self, p: Palette) -> Element<'_, Message> {
        let scale = (self.zoom_pct as f32) / 100.0;
        let page_w = (620.0 * scale).clamp(340.0, 1280.0);

        let page_card: Element<'_, Message> = if let Some(pg) = self.current_page_data() {
            let aspect = if pg.width_pt > 10.0 && pg.height_pt > 10.0 {
                (pg.height_pt / pg.width_pt).clamp(0.5, 1.8)
            } else {
                0.75
            };
            let img_h = if self.is_real_pdf {
                ((page_w - 44.0) * aspect).clamp(240.0, 1400.0)
            } else {
                (360.0 * scale).clamp(200.0, 820.0)
            };

            let mut inner = column![
                row![
                    badge(format!("第 {} 页", pg.page), p.brand_soft, p.brand_deep),
                    text(pg.title.clone())
                        .size(14.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(p.ink_1),
                    space::horizontal(),
                    text(format!(
                        "{}×{} pt",
                        pg.width_pt.round() as i32,
                        pg.height_pt.round() as i32
                    ))
                    .size(10.5)
                    .font(mono_font())
                    .color(p.ink_3),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .width(Length::Fill),
                divider_h(p),
            ]
            .spacing(12)
            .width(Length::Fill);

            if let Some(ref handle) = pg.image_handle {
                inner = inner.push(
                    container(
                        image(handle.clone())
                            .width(Length::Fill)
                            .rotation(iced::Rotation::Solid(iced::Radians(
                                (pg.rotation_deg as f32).to_radians(),
                            )))
                            .height(Length::Fixed(img_h))
                            .content_fit(ContentFit::Contain),
                    )
                    .width(Length::Fill)
                    .padding(6)
                    .style(move |_| flat_surface(p.bg_subtle, 10.0)),
                );
            } else {
                inner = inner.push(
                    container(
                        text("正在按需高清渲染该页…")
                            .size(13.0)
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_3),
                    )
                    .width(Length::Fill)
                    .height(Length::Fixed(320.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.bg_subtle, 10.0)),
                );
            }

            if self.show_excerpt && !pg.excerpt.trim().is_empty() {
                inner = inner.push(
                    container(
                        column![
                            row![
                                text("页面文字摘录")
                                    .size(10.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(p.ink_3),
                                space::horizontal(),
                                button(
                                    text("复制摘录").size(11.0).shaping(text::Shaping::Advanced)
                                )
                                .padding([3, 7])
                                .style(pill_button(p.bg_card, p.bg_hover, p.ink_2, 5.0))
                                .on_press(Message::CopyExcerpt),
                            ]
                            .align_y(Alignment::Center),
                            text(pg.excerpt.clone())
                                .size(12.5)
                                .line_height(1.55)
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_2),
                        ]
                        .spacing(6),
                    )
                    .width(Length::Fill)
                    .padding(12)
                    .style(move |_| flat_surface(p.bg_subtle, 8.0)),
                );
            }

            container(inner)
                .width(Length::Fixed(page_w))
                .padding(22)
                .style(move |_| bordered_card(p.bg_card, p.border, 12.0))
                .into()
        } else {
            container(text("未打开 PDF 文档").size(13.0).color(p.ink_3))
                .padding(32)
                .into()
        };

        let centered = container(page_card)
            .width(Length::Fill)
            .padding(24)
            .align_x(Alignment::Center);

        container(
            studio_scroll(centered, p)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_subtle, 0.0))
        .into()
    }

    fn view_right_inspector(&self, p: Palette) -> Element<'_, Message> {
        let tab_btn = |label: &'static str, tab: InspectorTab| {
            let active = self.inspector_tab == tab;
            button(
                text(label)
                    .size(11.0)
                    .font(if active { semibold_font() } else { ui_font() })
                    .shaping(text::Shaping::Advanced),
            )
            .padding([4, 9])
            .style(pill_button(
                if active {
                    p.brand_soft
                } else {
                    Color::TRANSPARENT
                },
                p.bg_hover,
                if active { p.brand_deep } else { p.ink_2 },
                6.0,
            ))
            .on_press(Message::SetInspectorTab(tab))
        };

        let header = row![
            tab_btn("临时备注", InspectorTab::Annotations),
            tab_btn("页面工具", InspectorTab::Tools),
        ]
        .spacing(4);

        let body: Element<'_, Message> = match self.inspector_tab {
            InspectorTab::Annotations => {
                let mut col = column![
                    row![
                        text_input("添加备注（不写入 PDF）", &self.note_draft)
                            .on_input(Message::NoteDraftChanged)
                            .on_submit(Message::AddPageNote)
                            .padding([5, 8])
                            .size(11.5)
                            .style(studio_input_style(p)),
                        button(
                            text("添加")
                                .size(11.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced),
                        )
                        .padding([5, 10])
                        .style(primary_button(p))
                        .on_press(Message::AddPageNote),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    divider_h(p),
                ]
                .spacing(8)
                .width(Length::Fill);

                let mut list = column![].spacing(8).width(Length::Fill);
                let mut count = 0usize;
                for (idx, ann) in self.annotations.iter().enumerate() {
                    if ann.page != self.current_page {
                        continue;
                    }
                    count += 1;
                    list = list.push(
                        container(
                            column![
                                row![
                                    badge(ann.label.clone(), p.ochre_soft, p.ochre),
                                    space::horizontal(),
                                    button(
                                        text("删除").size(10.0).shaping(text::Shaping::Advanced)
                                    )
                                    .padding([2, 6])
                                    .style(pill_button(
                                        Color::TRANSPARENT,
                                        p.coral_soft,
                                        p.coral,
                                        5.0
                                    ))
                                    .on_press(Message::RemoveNote(idx)),
                                ]
                                .align_y(Alignment::Center),
                                text(ann.note.clone())
                                    .size(12.0)
                                    .line_height(1.45)
                                    .shaping(text::Shaping::Advanced)
                                    .color(p.ink_1),
                            ]
                            .spacing(6),
                        )
                        .width(Length::Fill)
                        .padding(10)
                        .style(move |_| bordered_card(p.bg_card, p.border, 8.0)),
                    );
                }
                if count == 0 {
                    list = list.push(
                        text("本页暂无批注")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_3),
                    );
                }
                col = col.push(studio_scroll(list, p).height(Length::Fill));
                col.into()
            }
            InspectorTab::Tools => {
                let col = column![
                    container(
                        column![
                            text("文档元数据")
                                .size(11.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_1),
                            text(format!("标题：{}", self.doc_title))
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_2),
                            text(format!(
                                "作者：{}",
                                if self.doc_author.is_empty() {
                                    "未知"
                                } else {
                                    &self.doc_author
                                }
                            ))
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_2),
                            text(format!("总页数：{} 页", self.pages.len()))
                                .size(11.0)
                                .font(mono_font())
                                .color(p.ink_3),
                        ]
                        .spacing(4),
                    )
                    .width(Length::Fill)
                    .padding(10)
                    .style(move |_| bordered_card(p.bg_card, p.border, 8.0)),
                    container(
                        column![
                            text("提取页面")
                                .size(11.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_1),
                            text("页码范围，例如 1-3,5")
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_3),
                            text_input("1-2", &self.split_ranges)
                                .on_input(Message::SplitRangeChanged)
                                .padding([5, 8])
                                .size(11.5)
                                .style(studio_input_style(p)),
                            text("输出路径（工作区相对路径，不覆盖原文件）")
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_3),
                            text_input("extracted.pdf", &self.split_output)
                                .on_input(Message::SplitOutputChanged)
                                .padding([5, 8])
                                .size(11.5)
                                .style(studio_input_style(p)),
                            button(
                                text("提取为新 PDF")
                                    .size(11.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced),
                            )
                            .width(Length::Fill)
                            .padding([6, 10])
                            .style(primary_button(p))
                            .on_press(Message::RunSplitExport),
                        ]
                        .spacing(6),
                    )
                    .width(Length::Fill)
                    .padding(10)
                    .style(move |_| bordered_card(p.bg_card, p.border, 8.0)),
                    container(
                        column![
                            text("保存页面旋转")
                                .size(11.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_1),
                            text("将已调整的页面旋转角度无损导出为新副本。")
                                .size(10.5)
                                .line_height(1.4)
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_3),
                            button(
                                text("导出旋转副本")
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced),
                            )
                            .width(Length::Fill)
                            .padding([6, 10])
                            .style(pill_button(p.brand_soft, p.bg_hover, p.brand_deep, 6.0))
                            .on_press(Message::RunRotatedExport),
                        ]
                        .spacing(6),
                    )
                    .width(Length::Fill)
                    .padding(10)
                    .style(move |_| bordered_card(p.bg_card, p.border, 8.0)),
                    container(
                        column![
                            text("合并 PDF")
                                .size(11.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_1),
                            text_input("追加的 PDF 路径", &self.merge_input)
                                .on_input(Message::MergeInput)
                                .padding([5, 8])
                                .size(11.5)
                                .style(studio_input_style(p)),
                            text_input("输出 PDF 路径", &self.merge_output)
                                .on_input(Message::MergeOutput)
                                .on_submit(Message::RunMergeExport)
                                .padding([5, 8])
                                .size(11.5)
                                .style(studio_input_style(p)),
                            button(
                                text("合并为新 PDF")
                                    .size(11.0)
                                    .shaping(text::Shaping::Advanced)
                            )
                            .width(Length::Fill)
                            .padding([6, 10])
                            .style(primary_button(p))
                            .on_press_maybe(
                                (self.is_real_pdf && !self.busy).then_some(Message::RunMergeExport)
                            ),
                        ]
                        .spacing(6),
                    )
                    .width(Length::Fill)
                    .padding(10)
                    .style(move |_| bordered_card(p.bg_card, p.border, 8.0)),
                ]
                .spacing(10)
                .width(Length::Fill);
                studio_scroll(col, p).height(Length::Fill).into()
            }
        };

        container(
            column![header, divider_h(p), body]
                .spacing(8)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fixed(258.0))
        .height(Length::Fill)
        .padding(Padding::from([12, 10]))
        .style(move |_| flat_surface(p.bg_panel, 0.0))
        .into()
    }
}

fn find_pdf_server_bin() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "pdf-server.exe"
    } else {
        "pdf-server"
    };
    if let Ok(cur_exe) = std::env::current_exe()
        && let Some(dir) = cur_exe.parent()
    {
        let sibling = dir.join(exe_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let candidate = cwd.join("bin").join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn invoke_pdf_server_tool(
    workspace_root: &Path,
    tool_name: &str,
    args: Value,
) -> Result<Value, String> {
    let server = find_pdf_server_bin().ok_or_else(|| "未找到 pdf-server 二进制".to_owned())?;
    let mut cmd = std::process::Command::new(&server);
    cmd.arg("--tool")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 pdf-server 失败：{e}"))?;
    let ws_str = normalize_posix_path(&workspace_root.to_string_lossy());
    let req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": args,
            "workspace_root": ws_str,
        }
    });
    if let Some(mut stdin) = child.stdin.take() {
        let body = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
        stdin.write_all(&body).map_err(|e| e.to_string())?;
        stdin.write_all(b"\n").map_err(|e| e.to_string())?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("等待 pdf-server 返回失败：{e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim()).map_err(|e| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        format!("pdf-server 返回解析失败：{e} ({stderr})")
    })?;
    if let Some(err) = parsed.get("error") {
        let msg = err["message"]
            .as_str()
            .unwrap_or("pdf-server tool call error");
        return Err(msg.to_owned());
    }
    Ok(parsed.get("result").cloned().unwrap_or(Value::Null))
}

fn flatten_outline(nodes: &[Value], level: u8, out: &mut Vec<PdfOutlineItem>) {
    for node in nodes {
        if let (Some(title), Some(page)) = (node["title"].as_str(), node["page"].as_u64()) {
            out.push(PdfOutlineItem {
                title: title.trim().to_owned(),
                page: page.max(1) as usize,
                level,
            });
        }
        if let Some(children) = node["children"].as_array() {
            flatten_outline(children, level.saturating_add(1).min(5), out);
        }
    }
}

fn inspect_real_pdf_task(
    file_label: String,
    abs_path: PathBuf,
    workspace_root: PathBuf,
    rel_path: String,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || -> Result<RealPdfInspection, String> {
                let res = invoke_pdf_server_tool(
                    &workspace_root,
                    "pdf__inspect",
                    json!({ "path": rel_path }),
                );
                match res {
                    Ok(val) => {
                        let page_count = val["page_count"].as_u64().unwrap_or(0) as usize;
                        let mut pages = Vec::with_capacity(page_count.max(1));
                        if let Some(arr) = val["pages"].as_array() {
                            for pg in arr {
                                let pnum = pg["page"].as_u64().unwrap_or(1) as usize;
                                pages.push(PdfPageData {
                                    page: pnum,
                                    title: format!("第 {pnum} 页"),
                                    excerpt: String::new(),
                                    width_pt: pg["width"].as_f64().unwrap_or(612.0) as f32,
                                    height_pt: pg["height"].as_f64().unwrap_or(792.0) as f32,
                                    rotation_deg: 0,
                                    image_handle: None,
                                });
                            }
                        }
                        if pages.len() < page_count {
                            for pnum in pages.len() + 1..=page_count {
                                pages.push(PdfPageData {
                                    page: pnum,
                                    title: format!("第 {pnum} 页"),
                                    excerpt: String::new(),
                                    width_pt: 612.0,
                                    height_pt: 792.0,
                                    rotation_deg: 0,
                                    image_handle: None,
                                });
                            }
                        }
                        let mut outline = Vec::new();
                        if let Some(arr) = val["outline"].as_array() {
                            flatten_outline(arr, 1, &mut outline);
                        }
                        let doc_title = val["title"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| file_basename(&file_label));
                        let author = val["author"].as_str().unwrap_or("").to_owned();
                        Ok(RealPdfInspection {
                            file_label,
                            abs_path,
                            workspace_root,
                            rel_path,
                            doc_title,
                            author,
                            pages,
                            outline,
                        })
                    }
                    Err(error) => Err(error),
                }
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        Message::PdfInspected,
    )
}

fn render_and_read_batch_task(
    file_label: String,
    abs_path: PathBuf,
    workspace_root: PathBuf,
    rel_path: String,
    pages_to_render: Vec<usize>,
    read_text_page: Option<usize>,
    dpi: u32,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || -> Result<PageRenderBatch, String> {
                let mut images = HashMap::new();
                let mut texts = HashMap::new();

                if !pages_to_render.is_empty() {
                    let rendered = render_pages_via_pdftoppm(&abs_path, &pages_to_render, dpi)?;
                    images.extend(rendered);
                }

                if let Some(pnum) = read_text_page
                    && let Ok(val) = invoke_pdf_server_tool(
                        &workspace_root,
                        "pdf__read_pages",
                        json!({
                            "path": rel_path,
                            "start_page": pnum,
                            "end_page": pnum,
                            "max_chars": 4000,
                        }),
                    )
                    && let Some(arr) = val["pages"].as_array()
                {
                    for pg in arr {
                        if let (Some(n), Some(txt)) = (pg["page"].as_u64(), pg["text"].as_str()) {
                            texts.insert(n as usize, txt.trim().to_owned());
                        }
                    }
                }

                Ok(PageRenderBatch {
                    file_label,
                    images,
                    texts,
                })
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        Message::PageBatchLoaded,
    )
}

fn render_pages_via_pdftoppm(
    pdf_path: &Path,
    pages: &[usize],
    dpi: u32,
) -> Result<HashMap<usize, image::Handle>, String> {
    let mut handles = HashMap::new();
    for &page in pages {
        let mut cmd = std::process::Command::new("pdftoppm");
        let page_arg = page.to_string();
        cmd.args([
            "-png",
            "-singlefile",
            "-r",
            &dpi.to_string(),
            "-f",
            &page_arg,
            "-l",
            &page_arg,
        ])
        .arg(pdf_path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let output = cmd
            .output()
            .map_err(|e| format!("无法调用 pdftoppm 渲染第 {page} 页：{e}"))?;
        if !output.status.success() || !output.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
            let reason = String::from_utf8_lossy(&output.stderr);
            return Err(format!("无法渲染第 {page} 页：{}", reason.trim()));
        }
        handles.insert(page, image::Handle::from_bytes(output.stdout));
    }
    Ok(handles)
}

fn search_real_pdf_task(workspace_root: PathBuf, rel_path: String, query: String) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || -> Result<Vec<PdfSearchHit>, String> {
                let val = invoke_pdf_server_tool(
                    &workspace_root,
                    "pdf__search",
                    json!({
                        "path": rel_path,
                        "query": query,
                        "limit": 40,
                    }),
                )?;
                let mut hits = Vec::new();
                if let Some(arr) = val["matches"]
                    .as_array()
                    .or_else(|| val["hits"].as_array())
                    .or_else(|| val["results"].as_array())
                {
                    for item in arr {
                        let page = item["page"].as_u64().unwrap_or(1) as usize;
                        let snippet = item["snippet"]
                            .as_str()
                            .or_else(|| item["context"].as_str())
                            .or_else(|| item["text"].as_str())
                            .unwrap_or("")
                            .trim()
                            .to_owned();
                        hits.push(PdfSearchHit { page, snippet });
                    }
                }
                Ok(hits)
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        Message::ServerSearchFinished,
    )
}

fn export_pdf_task(
    workspace_root: PathBuf,
    tool: &'static str,
    mut args: Value,
    output_path: String,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                args["output_path"] = json!(output_path);
                args["overwrite"] = json!(false);
                invoke_pdf_server_tool(&workspace_root, tool, args)?;
                Ok(output_path)
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        Message::ExportFinished,
    )
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

fn resolve_pdf_path(workspace: Option<&Path>, raw: &str) -> Option<PathBuf> {
    let path = match workspace {
        Some(ws) => resolve_within_workspace(ws, raw).ok()?,
        None => strip_verbatim_prefix(
            &Path::new(&raw.trim().replace('\\', "/"))
                .canonicalize()
                .ok()?,
        ),
    };
    (is_pdf(&path) && path.is_file()).then_some(path)
}

fn split_workspace_and_rel(workspace: Option<&Path>, abs_path: &Path) -> (PathBuf, String) {
    if let Some(ws) = workspace {
        let canon_ws = ws.canonicalize().unwrap_or_else(|_| ws.to_path_buf());
        let canon_abs = abs_path
            .canonicalize()
            .unwrap_or_else(|_| abs_path.to_path_buf());
        if let Ok(rel) = canon_abs.strip_prefix(&canon_ws) {
            return (canon_ws, normalize_posix_path(&rel.to_string_lossy()));
        }
    }
    let parent = abs_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let name = abs_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document.pdf".into());
    (parent, name)
}

fn discover_pdf_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk_pdfs(root, root, 0, &mut out);
    out.sort();
    out.truncate(60);
    out
}

fn walk_pdfs(root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > 4 || out.len() >= 60 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.')
            || matches!(
                name.as_str(),
                "target" | "target-gpt" | "node_modules" | "bundled_plugins" | "dist" | "build"
            )
        {
            continue;
        }
        if path.is_dir() {
            walk_pdfs(root, &path, depth + 1, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(normalize_posix_path(&rel.to_string_lossy()));
        }
    }
}

fn default_split_output_name(rel_path: &str) -> String {
    let clean = normalize_posix_path(rel_path);
    if let Some(stem) = clean.strip_suffix(".pdf") {
        format!("{stem}-split.pdf")
    } else {
        format!("{clean}-split.pdf")
    }
}

fn default_rotated_output_name(rel_path: &str) -> String {
    let clean = normalize_posix_path(rel_path);
    if let Some(stem) = clean.strip_suffix(".pdf") {
        format!("{stem}-rotated.pdf")
    } else {
        format!("{clean}-rotated.pdf")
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

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_owned()
    } else {
        let head: String = text.chars().take(max_chars).collect();
        format!("{head}…")
    }
}

/// Synthesize a crisp 480x300 pure-Rust RGBA preview card for demo pages so
/// offline and headless verification requires zero external image assets.
fn make_demo_page_image(page: usize) -> image::Handle {
    let (w, h) = (480u32, 300u32);
    let mut pixels = vec![250u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let mut rgba = [252u8, 253, 252, 255];
            if y < 38 {
                rgba = match page % 3 {
                    1 => [43, 158, 112, 255],
                    2 => [36, 134, 118, 255],
                    _ => [52, 142, 98, 255],
                };
            }
            if (58..136).contains(&y) && (26..226).contains(&x) {
                rgba = [232, 247, 240, 255];
            }
            if (58..136).contains(&y) && (246..454).contains(&x) {
                rgba = [241, 245, 243, 255];
            }
            for row_idx in 0..5u32 {
                let ry = 158 + row_idx * 22;
                let max_x = if row_idx == 4 { 310 } else { 448 };
                if (ry..ry + 8).contains(&y) && (28..max_x).contains(&x) {
                    rgba = [196, 208, 202, 255];
                }
            }
            if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                rgba = [216, 224, 220, 255];
            }
            pixels[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
    image::Handle::from_rgba(w, h, pixels)
}

impl HeadlessStudioApp for PdfStudio {
    type Message = Message;

    fn studio_name() -> &'static str {
        "pdf-iced"
    }

    fn presets() -> &'static [&'static str] {
        PRESETS
    }

    fn boot_headless(args: &StudioLaunchArgs) -> (Self, Task<Self::Message>) {
        Self::from_args(args)
    }

    fn apply_preset(&mut self, preset: &str) -> Task<Self::Message> {
        self.tone = StudioTone::PureWhite;
        self.search_query.clear();
        self.inspector_tab = InspectorTab::Annotations;
        match preset {
            "outline" => {
                self.nav_tab = NavTab::Outline;
                self.current_page = 2;
            }
            "search" => {
                self.nav_tab = NavTab::Search;
                self.search_query = "HiDPI".into();
                self.current_page = 3;
            }
            "tools" => {
                self.nav_tab = NavTab::Thumbnails;
                self.inspector_tab = InspectorTab::Tools;
                self.current_page = 1;
            }
            "dark" => {
                self.nav_tab = NavTab::Thumbnails;
                self.inspector_tab = InspectorTab::Tools;
                self.tone = StudioTone::Dark;
            }
            _ => {
                self.nav_tab = NavTab::Thumbnails;
                self.current_page = 1;
            }
        }
        self.page_input = self.current_page.to_string();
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
            "studio": "pdf-iced",
            "file": self.file_path,
            "is_real_pdf": self.is_real_pdf,
            "page": self.current_page,
            "total_pages": self.pages.len(),
            "zoom_pct": self.zoom_pct,
            "rotation_deg": self.rotation(),
            "status": self.status_notice,
            "page_rendered": self.current_page_data().is_some_and(|pg| pg.image_handle.is_some()),
            "theme": self.tone.as_str(),
        })
    }
}

fn main() -> iced::Result {
    let argv: Vec<String> = std::env::args().collect();
    let launch = match parse_launch_args("pdf", &argv) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("pdf-iced error: {err:#}");
            std::process::exit(2);
        }
    };
    if launch.is_headless_mode() {
        if let Err(err) = run_headless_cli::<PdfStudio>(&launch) {
            eprintln!("pdf-iced headless error: {err:#}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let launch_for_boot = launch.clone();
    iced::application(
        move || PdfStudio::from_args(&launch_for_boot),
        PdfStudio::update_inner,
        PdfStudio::view_inner,
    )
    .title(|app: &PdfStudio| format!("{} — QuickAgent PDF 工作台", file_basename(&app.file_path)))
    .theme(|app: &PdfStudio| app.tone.iced_theme())
    .subscription(PdfStudio::subscription)
    .window_size(launch.size)
    .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_studio_navigation_search_and_annotations_work() {
        let args = StudioLaunchArgs::default_for("pdf");
        let (mut app, _) = PdfStudio::from_args(&args);
        assert_eq!(app.pages.len(), 4);
        let _ = app.update_inner(Message::NextPage);
        assert_eq!(app.current_page, 2);
        let _ = app.update_inner(Message::SearchQueryChanged("LRU".into()));
        let hits = app.search_hits();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page, 3);
        let _ = app.update_inner(Message::NoteDraftChanged("新批注".into()));
        let _ = app.update_inner(Message::AddPageNote);
        assert_eq!(app.annotations.len(), 3);
    }

    #[test]
    fn jump_rejects_out_of_range_and_rotation_follows_the_page() {
        let args = StudioLaunchArgs::default_for("pdf");
        let (mut app, _) = PdfStudio::from_args(&args);
        let _ = app.update_inner(Message::PageInput("9".into()));
        let _ = app.update_inner(Message::JumpToPage);
        assert!(app.status_is_error);
        assert_eq!(app.current_page, 1);
        let _ = app.update_inner(Message::PageInput("3".into()));
        let _ = app.update_inner(Message::JumpToPage);
        let _ = app.update_inner(Message::RotateCw);
        assert_eq!((app.current_page, app.rotation()), (3, 90));
        let _ = app.update_inner(Message::PrevPage);
        assert_eq!((app.page_input.as_str(), app.rotation()), ("2", 0));
        let _ = app.update_inner(Message::NextPage);
        assert_eq!((app.page_input.as_str(), app.rotation()), ("3", 90));
    }

    #[test]
    fn flatten_outline_and_output_paths_normalize_cross_platform() {
        let raw = vec![json!({
            "title": "Chapter 1",
            "page": 1,
            "children": [
                { "title": "Section 1.1", "page": 2, "children": [] }
            ]
        })];
        let mut items = Vec::new();
        flatten_outline(&raw, 1, &mut items);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].level, 1);
        assert_eq!(items[1].level, 2);
        assert_eq!(items[1].page, 2);
        assert_eq!(
            default_split_output_name(r"docs\spec.pdf"),
            "docs/spec-split.pdf"
        );
        assert_eq!(
            default_rotated_output_name(r"docs\spec.pdf"),
            "docs/spec-rotated.pdf"
        );
    }
}
