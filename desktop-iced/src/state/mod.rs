//! Central Elm-architecture state, `Message` definitions, and runtime orchestration.

mod compact_text;
mod db;
mod event_index;
mod excel_studio;
mod markdown_studio;
mod message;
mod pdf_studio;
mod ppt_studio;
mod ssh;
mod substates;
mod transcript;
mod types;
mod word_studio;

pub use compact_text::CompactText;
pub use db::*;
pub use event_index::EventIndex;
pub use excel_studio::*;
pub use markdown_studio::*;
pub use message::*;
pub use pdf_studio::*;
pub use ppt_studio::*;
pub use ssh::*;
pub use substates::*;
pub use transcript::*;
pub use types::*;
pub use word_studio::*;

use crate::kernel::*;
use crate::theme::PaperTone;
use crate::workspace_columns::{COLLAPSED_WIDTH, MIN_CENTER_LAYOUT, MIN_COMPANION_WIDTH, MIN_INSPECTOR_WIDTH, WorkspaceColumns};
use iced::widget::text_editor;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub fn merge_context_usage(
    prev: Option<ContextUsageSummary>,
    delta: ContextUsageSummary,
) -> ContextUsageSummary {
    let Some(base) = prev else {
        return delta;
    };
    let (used, budget, percent) = if delta.budget > 0 {
        (delta.used, delta.budget, delta.percent)
    } else {
        (base.used, base.budget, base.percent)
    };
    let input_tokens = base.input_tokens.saturating_add(delta.input_tokens);
    let output_tokens = base.output_tokens.saturating_add(delta.output_tokens);
    let cache_read_tokens = base.cache_read_tokens.saturating_add(delta.cache_read_tokens);
    let cache_write_tokens = base
        .cache_write_tokens
        .saturating_add(delta.cache_write_tokens);
    let total_input_context = input_tokens.saturating_add(cache_read_tokens);
    let cache_hit_rate = if total_input_context > 0 && cache_read_tokens > 0 {
        Some(
            ((cache_read_tokens as f64 / total_input_context as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8,
        )
    } else {
        base.cache_hit_rate.or(delta.cache_hit_rate)
    };
    ContextUsageSummary {
        used,
        budget,
        percent,
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_write_tokens,
        cache_hit_rate,
        cost_cny: base.cost_cny + delta.cost_cny,
        cost_usd: base.cost_usd + delta.cost_usd,
        latest_cost: delta.latest_cost.or(base.latest_cost),
        turns_counted: base.turns_counted.saturating_add(delta.turns_counted),
    }
}

#[derive(Debug, Clone)]
pub struct PanelSplits {
    pub flow_right_width: f32,
    pub blueprint_left_width: f32,
    pub blueprint_right_width: f32,
    pub blueprint_modules_outline_width: f32,
    pub skill_left_width: f32,
    pub git_left_width: f32,
    pub git_inner_ratio: f32,
    pub git_branches_ratio: f32,
    pub ssh_left_width: f32,
    pub ssh_sftp_ratio: f32,
    pub daily_right_width: f32,
    pub daily_guide_ratio: f32,
    pub plugins_split_ratio: f32,
}

impl Default for PanelSplits {
    fn default() -> Self {
        Self {
            flow_right_width: 310.0,
            blueprint_left_width: 242.0,
            blueprint_right_width: 340.0,
            blueprint_modules_outline_width: 296.0,
            skill_left_width: 248.0,
            git_left_width: 248.0,
            git_inner_ratio: 0.50,
            git_branches_ratio: 0.40,
            ssh_left_width: 272.0,
            ssh_sftp_ratio: 0.50,
            daily_right_width: 318.0,
            daily_guide_ratio: 0.50,
            plugins_split_ratio: 0.50,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub text: String,
    pub attachments: Vec<String>,
    pub context: Option<String>,
}

#[derive(Default)]
pub struct PromptQueue {
    pub items: Vec<QueuedPrompt>,
    pub collapsed: bool,
    pub paused: bool,
}

#[derive(Debug)]
pub struct PendingUserMessage {
    pub request_id: String,
    pub target: PermissionTarget,
    pub session: Option<String>,
    pub body: String,
    pub badge: Option<String>,
    pub attachments: Vec<UserAttachmentInfo>,
    pub receipt: Option<SendReceipt>,
    pub detached: bool,
}

impl PendingUserMessage {
    pub fn new(request_id: String, target: PermissionTarget, session: Option<String>, prompt: &str, paths: &[String]) -> Self {
        let (context, mut body) = split_studio_view_context(prompt);
        let badge = context.map(|ctx| if ctx.label.is_empty() { truncate_chars(&ctx.text, 48) } else { ctx.label });
        let mut attachments = Vec::new();
        for path in paths {
            if copied_file_link(path).is_some() {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(path);
            } else {
                attachments.push(UserAttachmentInfo {
                    name: workspace_basename(path), is_image: is_image_path(path),
                    attachment_id: String::new(), local_path: Some(path.into()),
                });
            }
        }
        Self { request_id, target, session, body, badge, attachments, receipt: None, detached: false }
    }

    fn matches_event(&self, ev: &AgentEventItem) -> bool {
        if !matches!(ev.event_type.as_str(), "user/message" | "user/interjection") {
            return false;
        }
        if let Some(id) = ev.data["requestId"].as_str() {
            return id == self.request_id;
        }
        // Older kernels still identify the admitted turn / interjection in the POST response.
        self.receipt.as_ref().is_some_and(|receipt| {
            if ev.event_type == "user/interjection" {
                receipt.seq == Some(ev.seq)
            } else {
                receipt.turn.is_some_and(|turn| ev.data["turn"].as_u64() == Some(turn))
            }
        })
    }
}

pub struct AppRuntime {
    pub client: Option<Arc<KernelClient>>,
    pub connect_error: Option<String>,
    pub server_info: Option<ServerInfo>,
    pub settings_summary: Option<SettingsSummary>,
    pub full_settings: Option<FullSettingsData>,
    pub settings_draft: SettingsDraftState,
    pub shell_status: Option<ShellEnvStatus>,
    pub shell_setup: ShellSetupUiState,
    pub plugins_inventory: Option<PluginsInventory>,
    pub studio_catalog: Vec<StudioModuleCard>,
    pub office_recents: Vec<OfficeRecentDoc>,
    pub office_filter: String,
    pub office_search: String,
    pub markdown_studio: MarkdownStudioState,
    pub word_studio: WordStudioState,
    pub excel_studio: ExcelStudioState,
    pub pdf_studio: PdfStudioState,
    pub ppt_studio: PptStudioState,
    pub external_studio_context: Option<ExternalStudioContext>,
    pub dismissed_external_studio_ctx: Option<String>,

    // Visual & prefs
    pub scale_factor: f32,
    pub window_width: f32,
    pub window_height: f32,
    pub sidebar_width: f32,
    pub right_panel_width: f32,
    pub prefer_left_panel: bool,
    pub splits: PanelSplits,
    pub resizing_side: Option<ResizeSide>,
    pub hovered_resizer: Option<ResizeSide>,
    pub tone: PaperTone,
    pub last_light_tone: PaperTone,
    pub art_intensity: ArtIntensity,
    pub stamp_layout: StampLayout,
    pub veined_logo: bool,

    // Navigation & overlays
    pub active_dock: ActiveDock,
    pub chat_sub_view: ChatSubView,
    pub right_open: bool,
    pub inspector_tab: InspectorTab,
    pub active_modal: Option<ModalKind>,
    pub settings_tab: SettingsTab,
    pub confirm_dialog: Option<ConfirmDialogState>,
    pub rename_dialog: Option<RenameDialogState>,
    pub toasts: Vec<ToastNotice>,
    pub next_toast_id: u64,

    // Sidebar & projects
    pub sidebar_mode: SidebarMode,
    pub sidebar_collapsed: bool,
    pub sidebar_search_open: bool,
    pub hovered_sidebar_row: Option<RowMenuTarget>,
    pub open_row_menu: Option<RowMenuTarget>,
    pub projects: Vec<ProjectItem>,
    pub tasks: Vec<TaskItem>,
    pub collapsed_projects: HashSet<String>,
    pub sidebar_search: String,
    pub search_snippets: HashMap<String, String>,
    pub show_archived: bool,
    pub selected_workspace: Option<String>,
    pub new_project_path: String,
    pub new_project_title: String,

    // Active conversation
    pub active_task_id: Option<String>,
    pub hero_mode: bool,
    pub loading_task: bool,
    pub events: EventIndex,
    pub main_stream_cursor: Arc<std::sync::atomic::AtomicI64>,
    pub transcript_cursor: TranscriptCursor,
    pub transcript_blocks: Vec<TranscriptBlock>,
    pub cached_changes: Vec<TurnChangeSummary>,
    pub cached_approvals: Vec<PendingApproval>,
    pub cached_plan: Vec<PlanStepItem>,
    pub cached_notes: Vec<NoteProposalItem>,
    pub cached_context: Option<ContextUsageSummary>,
    pub cached_visuals: Vec<VisualEvidenceItem>,
    pub visual_cache_paths: HashMap<String, std::path::PathBuf>,
    pub pending_visual_downloads: HashSet<String>,
    pub failed_visual_downloads: HashMap<String, (usize, i64)>,
    pub user_attachment_paths: HashMap<String, Option<std::path::PathBuf>>,
    pub dismissed_notes: HashSet<String>,
    pub expanded_tools: HashSet<i64>,
    pub tool_details: HashMap<i64, CompactText>,
    pub pending_tool_details: HashSet<i64>,
    pub toggled_json_paths: HashSet<String>,
    pub expanded_process: HashSet<i64>,
    pub plan_expanded: Option<bool>,
    pub chat_history_start: Option<usize>,
    pub chat_scrolled_away: bool,
    pub chat_disclosure_revision: u64,

    // Native free text selection mode (real mouse-drag selectable text_editor!)
    pub select_mode: bool,
    pub select_editor: text_editor::Content,

    // Composer (G08 multiline adaptive text_editor + hero workspace switcher)
    pub draft: String,
    pub draft_editor: text_editor::Content,
    pub session_drafts: HashMap<MainDraftKey, ComposerDraft>,
    pub prompt_queues: HashMap<(PermissionTarget, String), PromptQueue>,
    pub composer_attachments: Vec<String>,
    pub pending_user_messages: Vec<PendingUserMessage>,
    pub pending_thumbnail_paths: HashMap<String, std::path::PathBuf>,
    pub new_chat_permission: String,
    pub saving_permissions: HashSet<String>,
    pub saving_models: HashSet<String>,
    pub model_picker: ModelPickerPopoverState,
    pub workspace_menu_open: bool,
    pub model_menu_open: bool,
    pub perm_menu_open: bool,
    pub risk_confirm_target: Option<(PermissionTarget, Option<String>)>,
    pub risk_acknowledged: bool,
    pub slash_commands: Vec<(String, String)>,
    pub file_suggestions: Vec<String>,
    pub sending: bool,

    // Right inspector state (G07 multi-tab file preview + #L line highlight)
    pub selected_diff_path: String,
    pub active_diff: Option<FileDiff>,
    pub workspace_files: Vec<String>,
    pub workspace_files_root: Option<String>,
    pub open_preview_tabs: Vec<OpenPreviewTab>,
    pub active_preview_idx: usize,
    pub editor_overview: bool,
    pub editor_changes_open: bool,
    pub editor_collapsed_folders: std::collections::BTreeSet<String>,
    pub editor_stack: iced::widget::pane_grid::State<bool>,
    pub git_changes_stack: iced::widget::pane_grid::State<bool>,
    pub inspector_changes_stack: iced::widget::pane_grid::State<bool>,


    // Workbenches & modals
    pub workbench_mode: WorkbenchMode,
    pub skill_wb: SkillWorkbenchState,
    pub flow: FlowUiState,
    pub observer: ObserverUiState,
    pub code_chat: CodeChatDockState,
    pub blueprint: BlueprintUiState,
    pub git: GitUiState,
    pub daily: DailyReportUiState,
    pub ssh: SshUiState,
    pub db: DbStudioState,
    pub skill_install_path: String,
    pub active_plugin_page: Option<String>,
    pub history_query: String,
    pub history_tab: HistoryTab,
    pub history_scope: HistoryScope,
    pub history_messages: Vec<HistoryMessageItem>,
    pub history_media: Vec<HistoryMediaItem>,
    pub history_calendar: HistoryCalendarData,
    pub history_month: String,
    pub history_selected_date: Option<String>,
    pub lightbox: Option<LightboxState>,
    pub memory_diag: MemoryDiagnosticsState,
}

impl AppRuntime {
    pub fn set_draft(&mut self, next: impl Into<String>) {
        self.draft = next.into();
        self.draft_editor = text_editor::Content::with_text(&self.draft);
    }

    pub fn main_draft_key(&self) -> MainDraftKey {
        self.active_task_id.clone().map_or(
            MainDraftKey::New(self.sidebar_mode),
            MainDraftKey::Session,
        )
    }

    pub fn switch_main_draft(&mut self, mode: SidebarMode, task_id: Option<String>) {
        let previous = self.main_draft_key();
        self.sidebar_mode = mode;
        self.active_task_id = task_id;
        let next = self.main_draft_key();
        if next != previous {
            let draft = ComposerDraft {
                text: std::mem::take(&mut self.draft),
                attachments: std::mem::take(&mut self.composer_attachments),
            };
            if !draft.text.is_empty() || !draft.attachments.is_empty() {
                self.session_drafts.insert(previous, draft);
            }
            let draft = self.session_drafts.remove(&next).unwrap_or_default();
            self.set_draft(draft.text);
            self.composer_attachments = draft.attachments;
        }
        self.file_suggestions.clear();
        self.perm_menu_open = false;
        self.model_menu_open = false;
    }

    pub fn estimate_composer_height(&self, composer_width: f32) -> f32 {
        let usable_w = (composer_width - 36.0).max(200.0);
        let chars_per_line = (usable_w / 10.5).max(20.0) as usize;
        let mut visual_lines = 0usize;
        for line in self.draft.split('\n') {
            let count = line.chars().count();
            visual_lines += (count / chars_per_line) + 1;
        }
        let lines = visual_lines.max(1);
        let raw_h = 16.0 + (lines as f32) * 21.5;
        raw_h.clamp(44.0, 180.0)
    }

    pub fn active_preview_tab(&self) -> Option<&OpenPreviewTab> {
        self.open_preview_tabs.get(self.active_preview_idx)
    }

    pub fn active_preview_tab_mut(&mut self) -> Option<&mut OpenPreviewTab> {
        self.open_preview_tabs.get_mut(self.active_preview_idx)
    }

    pub fn supports_code_chat_dock(&self) -> bool {
        matches!(
            self.active_dock,
            ActiveDock::Git
                | ActiveDock::Ssh
                | ActiveDock::Office
                | ActiveDock::Plugins
                | ActiveDock::Database
                | ActiveDock::Markdown
                | ActiveDock::Word
                | ActiveDock::Excel
                | ActiveDock::Pdf
                | ActiveDock::Ppt
        ) || (self.active_dock == ActiveDock::Workbench
            && self.workbench_mode == WorkbenchMode::Flows)
    }

    pub fn code_chat_is_running(&self) -> bool {
        let Some(tid) = self.code_chat.task_id.as_deref() else {
            return false;
        };
        self.tasks
            .iter()
            .find(|t| t.task_id == tid)
            .map(|t| matches!(t.status.as_str(), "running" | "queued" | "in_progress"))
            .unwrap_or(false)
    }

    /// Derive the live `StudioViewContext` badge & prompt snippet for the active non-chat workbench.
    pub fn active_studio_context(&self) -> Option<StudioContextTag> {
        let ctx = match self.active_dock {
            ActiveDock::Git => {
                let ws_name = workspace_basename(&self.active_workspace());
                let branch = self
                    .git
                    .snapshot
                    .as_ref()
                    .map(|s| s.branch.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("HEAD");
                let changed = self
                    .git
                    .snapshot
                    .as_ref()
                    .map(|s| s.status.len())
                    .unwrap_or(0);
                let active_file = self.git.active_file_path.trim();
                let detail = if !active_file.is_empty() {
                    format!("{branch} · {active_file}")
                } else {
                    format!("{ws_name} ({branch} · {changed} 改动)")
                };
                StudioContextTag {
                    id: format!("git:{ws_name}:{branch}:{active_file}:{changed}"),
                    badge: "Git 工作台".into(),
                    detail,
                    prompt_text: format!(
                        "当前处于 Git 工作台，仓库：{ws_name}，分支：{branch}，未提交改动：{changed} 项{}",
                        if active_file.is_empty() {
                            String::new()
                        } else {
                            format!("，当前选中文件：{active_file}")
                        }
                    ),
                }
            }
            ActiveDock::Ssh => {
                let srv = self.ssh.selected_id.as_deref().and_then(|id| {
                    self.ssh.servers.iter().find(|s| s.id == id)
                });
                let (id, detail, prompt_text) = if let Some(s) = srv {
                    (
                        format!("ssh:{}:{}", s.id, self.ssh.sftp_dir),
                        format!("{} ({})", s.name, s.host),
                        format!(
                            "当前处于 SSH 运维页，选中服务器：{} ({}@{}:{})，当前 SFTP 目录：{}",
                            s.name, s.username, s.host, s.port, self.ssh.sftp_dir
                        ),
                    )
                } else {
                    (
                        format!("ssh:list:{}", self.ssh.servers.len()),
                        format!("{} 台服务器", self.ssh.servers.len()),
                        format!("当前处于 SSH 运维页，共配置 {} 台服务器。", self.ssh.servers.len()),
                    )
                };
                StudioContextTag {
                    id,
                    badge: "SSH 运维".into(),
                    detail,
                    prompt_text,
                }
            }
            ActiveDock::Office => {
                if let Some(ext) = self.visible_external_studio_context() {
                    StudioContextTag {
                        id: format!("ext:{}:{}", ext.plugin_id, ext.updated_at_ms),
                        badge: ext.badge.clone(),
                        detail: ext.detail.clone(),
                        prompt_text: ext.prompt_text.clone(),
                    }
                } else {
                    let ws_name = workspace_basename(&self.active_workspace());
                    StudioContextTag {
                        id: format!("office:{ws_name}:{}", self.office_recents.len()),
                        badge: "Office Studio".into(),
                        detail: format!("{ws_name} · {} 份文档", self.office_recents.len()),
                        prompt_text: format!(
                            "当前处于 Office Studio，工作区：{ws_name}，最近文档数：{}。",
                            self.office_recents.len()
                        ),
                    }
                }
            }
            ActiveDock::Plugins => {
                if self.active_plugin_page.as_deref() == Some("daily-report") {
                    let is_guide = self.daily.tab == Some(DailyReportTab::Guide);
                    let date = if self.daily.draft_date.is_empty() {
                        "今日"
                    } else {
                        self.daily.draft_date.as_str()
                    };
                    let proj = if self.daily.draft_project.trim().is_empty() {
                        "未选项目"
                    } else {
                        self.daily.draft_project.trim()
                    };
                    StudioContextTag {
                        id: format!(
                            "daily:{}:{}:{}:{}",
                            if is_guide { "guide" } else { "fill" },
                            date,
                            proj,
                            self.daily.draft_work.len()
                        ),
                        badge: if is_guide { "日报规范".into() } else { "日报填报".into() },
                        detail: format!("{date} · {proj}"),
                        prompt_text: format!(
                            "当前处于工作日报插件（{}），日期：{date}，项目：{proj}。\n当前草稿：\n{}",
                            if is_guide { "写作规范" } else { "日报填报" },
                            self.daily.draft_work.trim()
                        ),
                    }
                } else {
                    let pkg_cnt = self
                        .plugins_inventory
                        .as_ref()
                        .map(|inv| inv.packages.len())
                        .unwrap_or(0);
                    StudioContextTag {
                        id: format!("plugins:{pkg_cnt}"),
                        badge: "技能与插件".into(),
                        detail: format!("{pkg_cnt} 技能包"),
                        prompt_text: format!("当前处于技能与插件管理页，已发现 {pkg_cnt} 个技能包。"),
                    }
                }
            }
            _ => return None,
        };

        if self.code_chat.dismissed_context_id.as_deref() == Some(ctx.id.as_str()) {
            None
        } else {
            Some(ctx)
        }
    }

    pub fn active_workspace(&self) -> String {
        if let Some(tid) = &self.active_task_id {
            if let Some(t) = self.tasks.iter().find(|x| &x.task_id == tid) {
                if let Some(ws) = &t.workspace {
                    if !ws.trim().is_empty() {
                        return ws.clone();
                    }
                }
            }
        }
        if let Some(ws) = &self.selected_workspace {
            if !ws.trim().is_empty() {
                return ws.clone();
            }
        }
        if let Some(p) = self.projects.first() {
            return p.path.clone();
        }
        std::env::current_dir()
            .map(|d| d.to_string_lossy().to_string())
            .unwrap_or_else(|_| ".".into())
    }

    pub fn chat_history_start(&self) -> usize {
        let total = self.transcript_blocks.len();
        self.chat_history_start
            .filter(|&start| start <= total)
            .unwrap_or_else(|| earlier_chat_start(&self.transcript_blocks, total, 80))
    }

    pub fn latest_question(&self, target: PermissionTarget) -> Option<(i64, &UserQuestion)> {
        let blocks = match target {
            PermissionTarget::Main => &self.transcript_blocks,
            PermissionTarget::CodeChat => &self.code_chat.blocks,
        };
        for block in blocks.iter().rev() {
            match block {
                TranscriptBlock::User { .. } => return None,
                TranscriptBlock::Assistant { seq, text, question, .. } if !text.trim().is_empty() => {
                    return question.as_ref().map(|question| (*seq, question));
                }
                _ => {}
            }
        }
        None
    }

    pub fn visible_pending(&self, target: PermissionTarget) -> impl Iterator<Item = &PendingUserMessage> {
        self.pending_user_messages.iter().filter(move |pending| {
            !pending.detached && pending.target == target && pending.session.as_deref() == self.permission_task(target)
        })
    }

    /// Confirm only messages from this session, in the same update as the durable snapshot.
    pub fn reconcile_pending(&mut self, task_id: &str, events: &[AgentEventItem]) {
        self.pending_user_messages.retain(|pending| {
            if pending.session.as_deref() != Some(task_id) { return true; }
            let Some(event) = events.iter().rev().find(|ev| pending.matches_event(ev)) else { return true; };
            for (saved, local) in extract_user_attachments(event).iter().zip(&pending.attachments) {
                if saved.is_image && saved.name == local.name
                    && let Some(key) = saved.download_url(task_id)
                    && let Some(path) = &local.local_path
                {
                    self.pending_thumbnail_paths.insert(key, path.clone());
                }
            }
            false
        });
    }

    pub fn prompt_queue(&self, target: PermissionTarget) -> Option<&PromptQueue> {
        self.prompt_queues.get(&(target, self.permission_task(target).unwrap_or_default().to_owned()))
    }

    pub fn prompt_queue_mut(&mut self, target: PermissionTarget, session: Option<&str>) -> &mut PromptQueue {
        self.prompt_queues.entry((target, session.unwrap_or_default().to_owned())).or_default()
    }

    pub fn composer_has_content(&self, target: PermissionTarget) -> bool {
        match target {
            PermissionTarget::Main => !self.draft.trim().is_empty() || !self.composer_attachments.is_empty(),
            PermissionTarget::CodeChat => !self.code_chat.draft.trim().is_empty() || !self.code_chat.attachments.is_empty(),
        }
    }

    pub fn visible_external_studio_context(&self) -> Option<&ExternalStudioContext> {
        let ext = self.external_studio_context.as_ref()?;
        let key = format!("{}:{}", ext.plugin_id, ext.updated_at_ms);
        if self.dismissed_external_studio_ctx.as_deref() == Some(key.as_str()) {
            None
        } else {
            Some(ext)
        }
    }

    pub fn take_composer(&mut self, target: PermissionTarget) -> QueuedPrompt {
        let context = match target {
            PermissionTarget::Main => self
                .visible_external_studio_context()
                .map(|ctx| {
                    let wire = crate::kernel::format_studio_view_context(&crate::kernel::StudioViewContext {
                        plugin: ctx.plugin_id.clone(),
                        id: ctx.plugin_id.clone(),
                        badge: ctx.badge.clone(),
                        detail: ctx.detail.clone(),
                        text: ctx.prompt_text.clone(),
                    });
                    format!("{wire}\n\n")
                }),
            PermissionTarget::CodeChat => self
                .active_studio_context()
                .map(|ctx| {
                    let wire = crate::kernel::format_studio_view_context(&crate::kernel::StudioViewContext {
                        plugin: ctx.id.clone(),
                        id: ctx.id.clone(),
                        badge: ctx.badge.clone(),
                        detail: ctx.detail.clone(),
                        text: ctx.prompt_text.clone(),
                    });
                    format!("{wire}\n\n")
                }),
        };
        let (text, attachments) = match target {
            PermissionTarget::Main => {
                let text = std::mem::take(&mut self.draft);
                self.set_draft("");
                (text, std::mem::take(&mut self.composer_attachments))
            }
            PermissionTarget::CodeChat => {
                let text = std::mem::take(&mut self.code_chat.draft);
                self.set_code_chat_draft("");
                (text, std::mem::take(&mut self.code_chat.attachments))
            }
        };
        QueuedPrompt { text, attachments, context }
    }

    /// Rewrite any mirrored `[AI] <server_id>:` prompt prefixes once `ssh.servers` finishes loading.
    pub fn resolve_ssh_term_server_prefixes(&mut self) {
        self.ssh.resolve_term_server_prefixes();
    }

    /// Mirror AI `ssh__*` tool calls (`ssh__exec`, `ssh__list_dir`, `ssh__read_file`,
    /// `ssh__tail_log`, `ssh__write_file`, `ssh__edit_file`, `ssh__upload`, `ssh__download`)
    /// from a transcript into the SSH terminal pane (and keep SFTP state synced) so the user sees
    /// every live AI remote operation directly inside the SSH workbench.
    pub fn mirror_ssh_blocks_to_terminal(
        &mut self,
        task_id: &str,
        blocks: &[TranscriptBlock],
    ) -> SshFollowAction {
        self.ssh
            .mirror_blocks_to_terminal(task_id, blocks, self.active_dock == ActiveDock::Ssh)
    }
}


impl AppRuntime {

    pub fn recall_prompt(&mut self, target: PermissionTarget, item: QueuedPrompt) {
        let (draft, attachments) = match target {
            PermissionTarget::Main => (&self.draft, &mut self.composer_attachments),
            PermissionTarget::CodeChat => (&self.code_chat.draft, &mut self.code_chat.attachments),
        };
        let text = if item.text.trim().is_empty() { draft.clone() }
            else if draft.trim().is_empty() { item.text }
            else { format!("{}\n{draft}", item.text) };
        for path in item.attachments {
            if !attachments.contains(&path) {
                attachments.push(path);
            }
        }
        match target {
            PermissionTarget::Main => self.set_draft(text),
            PermissionTarget::CodeChat => self.set_code_chat_draft(text),
        }
    }

    pub fn permission_task(&self, target: PermissionTarget) -> Option<&str> {
        match target {
            PermissionTarget::Main => self.active_task_id.as_deref(),
            PermissionTarget::CodeChat => self.code_chat.task_id.as_deref(),
        }
    }

    pub fn permission_mode(&self, target: PermissionTarget) -> &str {
        if let Some(id) = self.permission_task(target) {
            self.tasks.iter().find(|task| task.task_id == id)
                .and_then(|task| task.permission_mode.as_deref())
                .filter(|mode| known_permission_mode(mode))
                .unwrap_or(DEFAULT_PERMISSION_MODE)
        } else {
            match target {
                PermissionTarget::Main => self.new_chat_permission.as_str(),
                PermissionTarget::CodeChat => self.code_chat.new_chat_permission
                    .as_deref().unwrap_or(DEFAULT_PERMISSION_MODE),
            }
        }
    }

    /// Keep older in-flight list/poll replies from rolling back a saved model.
    pub fn retain_newer_generation(&self, incoming: &mut TaskItem) {
        if let Some(current) = self.tasks.iter().find(|task| task.task_id == incoming.task_id)
            && current.updated_at > incoming.updated_at
        {
            incoming.model.clone_from(&current.model);
            incoming.provider_name.clone_from(&current.provider_name);
            incoming.reasoning_effort.clone_from(&current.reasoning_effort);
            incoming.fast_mode = current.fast_mode;
            incoming.updated_at = current.updated_at;
        }
    }

    pub fn apply_saved_generation(&mut self, task: TaskItem) {
        if let Some(current) = self.tasks.iter_mut().find(|current| current.task_id == task.task_id) {
            if task.updated_at >= current.updated_at {
                current.model = task.model;
                current.provider_name = task.provider_name;
                current.reasoning_effort = task.reasoning_effort;
                current.fast_mode = task.fast_mode;
                current.updated_at = task.updated_at;
            }
        } else {
            self.tasks.push(task);
        }
    }

    pub fn upsert_permission_task(&mut self, task: TaskItem, saved: bool) {
        if let Some(slot) = self.tasks.iter_mut().find(|slot| slot.task_id == task.task_id) {
            if saved || slot.permission_mode.is_none() {
                slot.permission_mode = task.permission_mode;
            }
        } else if saved || self.active_task_id.as_deref() == Some(task.task_id.as_str())
            || self.code_chat.task_id.as_deref() == Some(task.task_id.as_str())
        {
            self.tasks.push(task);
        }
    }

    pub fn permission_saving(&self, target: PermissionTarget) -> bool {
        self.permission_task(target).is_some_and(|id| self.saving_permissions.contains(id))
    }

    pub fn active_task(&self) -> Option<&TaskItem> {
        let tid = self.active_task_id.as_deref()?;
        self.tasks.iter().find(|t| t.task_id == tid)
    }

    pub fn is_active_running(&self) -> bool {
        self.active_task()
            .map(|t| matches!(t.status.as_str(), "running" | "queued" | "in_progress" | "cancelling"))
            .unwrap_or(false)
    }

    pub fn reset_chat_history(&mut self) {
        self.events = EventIndex::default();
        self.main_stream_cursor
            .store(-1, std::sync::atomic::Ordering::Relaxed);
        self.transcript_cursor = TranscriptCursor::default();
        self.transcript_blocks = Vec::new();
        self.chat_history_start = None;
        self.expanded_tools = HashSet::new();
        self.tool_details = HashMap::new();
        self.pending_tool_details = HashSet::new();
        self.toggled_json_paths = HashSet::new();
        self.expanded_process = HashSet::new();
        self.select_mode = false;
        self.select_editor = text_editor::Content::new();
        self.refresh_derived_event_caches(&[]);
    }

    pub fn sync_main_stream_cursor(&self) {
        self.main_stream_cursor.store(
            self.events.cursor().unwrap_or(-1),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// Reuse projected blocks on append. A server compaction or replacement
    /// requires a rebuild, even when the most recent sequence has not changed.
    pub fn apply_chat_events(&mut self, events: Vec<AgentEventItem>) -> bool {
        let next = EventIndex::new(&events);
        let Some(from) = next.changed_from(&self.events) else {
            return false;
        };
        if from == 0 {
            self.transcript_blocks = Vec::new();
            self.transcript_cursor = TranscriptCursor::default();
        }
        extend_transcript(&mut self.transcript_blocks, &mut self.transcript_cursor, &events[from..]);
        self.events = next;
        self.sync_main_stream_cursor();
        self.refresh_derived_event_caches(&events);
        true
    }

    /// Apply an incremental delta slice (`?after_seq=` or SSE) without re-hashing
    /// or re-projecting already cached history. Falls back to full `apply_chat_events`
    /// on server `reset` (e.g. after Rewind) or legacy kernels that ignore `after_seq`.
    pub fn apply_chat_events_delta(
        &mut self,
        events: Vec<AgentEventItem>,
        reset: bool,
        high_water: Option<i64>,
    ) -> bool {
        if reset {
            self.reset_chat_history();
            let changed = self.apply_chat_events(events);
            self.events.note_high_water(high_water);
            self.sync_main_stream_cursor();
            return changed || high_water.is_some();
        }
        let cur_tail = self.events.tail.unwrap_or(-1);
        // Legacy kernel fallback ONLY: older kernels ignore `?after_seq=` and return a full
        // history slice starting at/before `self.events.head` without `high_water` metadata.
        // Modern incremental deltas (`high_water.is_some()` or partial slices starting after
        // `head`) may overlap `cur_tail` when SSE and fallback polling race; filter duplicates
        // cleanly without ever wiping prior transcript history.
        let is_legacy_full_snapshot = high_water.is_none()
            && events
                .first()
                .is_some_and(|e| self.events.head.is_some_and(|h| e.seq <= h));
        if is_legacy_full_snapshot {
            let changed = self.apply_chat_events(events);
            self.events.note_high_water(high_water);
            self.sync_main_stream_cursor();
            return changed;
        }
        let fresh: Vec<AgentEventItem> = events.into_iter().filter(|e| e.seq > cur_tail).collect();
        self.events.note_high_water(high_water);
        if fresh.is_empty() {
            self.sync_main_stream_cursor();
            return false;
        }
        extend_transcript(&mut self.transcript_blocks, &mut self.transcript_cursor, &fresh);
        self.events.extend(&fresh, high_water);
        self.sync_main_stream_cursor();
        self.merge_derived_event_caches(&fresh);
        true
    }

    fn refresh_derived_event_caches(&mut self, events: &[AgentEventItem]) {
        self.cached_changes = extract_turn_changes(events);
        self.cached_approvals = extract_pending_approvals(events);
        self.cached_plan = extract_latest_plan(events);
        self.cached_notes = extract_note_proposals(events);
        self.cached_context = extract_context_usage(events);
        let tid = self.active_task_id.as_deref().unwrap_or("");
        self.cached_visuals = extract_visual_evidence(events, tid);
        if self.select_mode {
            self.sync_select_editor();
        }
    }

    fn merge_derived_event_caches(&mut self, delta: &[AgentEventItem]) {
        // 1. Per-turn file changes
        let has_changes = delta.iter().any(|ev| {
            matches!(
                ev.event_type.as_str(),
                "workspace/changes" | "changes/updated" | "turn/changes"
            )
        });
        if has_changes {
            let mut by_turn: std::collections::BTreeMap<usize, TurnChangeSummary> = self
                .cached_changes
                .drain(..)
                .map(|c| (c.turn, c))
                .collect();
            let mut current_turn = self.transcript_cursor.turn.max(1);
            for ev in delta {
                if ev.event_type == "turn/start" || ev.event_type == "user/message" {
                    if let Some(t) = ev.data["turn"].as_u64() {
                        current_turn = (t as usize).max(1);
                    }
                }
                if matches!(
                    ev.event_type.as_str(),
                    "workspace/changes" | "changes/updated" | "turn/changes"
                ) {
                    let turn = ev.data["turn"]
                        .as_u64()
                        .map(|v| (v as usize).max(1))
                        .unwrap_or(current_turn);
                    if let Some(arr) = ev.data["files"].as_array() {
                        let files: Vec<_> = arr
                            .iter()
                            .filter_map(|file| {
                                let path = file["path"].as_str()?;
                                recorded_change_is_visible(path).then(|| FileChangeEntry {
                                    path: path.to_owned(),
                                    added: file["added"].as_u64().unwrap_or(0) as usize,
                                    deleted: file["deleted"].as_u64().unwrap_or(0) as usize,
                                    reverted: file["reverted"].as_bool().unwrap_or(false),
                                })
                            })
                            .collect();
                        if files.is_empty() {
                            by_turn.remove(&turn);
                        } else {
                            let undo_available = ev.data["undo_available"].as_bool().unwrap_or(false);
                            by_turn.insert(
                                turn,
                                TurnChangeSummary {
                                    turn,
                                    files,
                                    undo_available,
                                },
                            );
                        }
                    }
                }
            }
            self.cached_changes = by_turn.into_values().collect();
        }

        // 2. Pending approvals
        let decided: HashSet<&str> = delta
            .iter()
            .filter(|e| e.event_type == "approval/decision")
            .filter_map(|e| e.data["call_id"].as_str())
            .collect();
        if !decided.is_empty() {
            self.cached_approvals
                .retain(|a| !decided.contains(a.call_id.as_str()));
        }
        for req in extract_pending_approvals(delta) {
            if !self
                .cached_approvals
                .iter()
                .any(|a| a.call_id == req.call_id)
            {
                self.cached_approvals.push(req);
            }
        }

        // 3. Plan steps (scoped to current turn; a fresh turn/start clears stale completed plans)
        let saw_turn_start = delta.iter().any(|ev| ev.event_type == "turn/start");
        let plan = extract_latest_plan(delta);
        if !plan.is_empty() {
            self.cached_plan = plan;
        } else if saw_turn_start {
            self.cached_plan.clear();
        }

        // 4. Project note proposals
        for note in extract_note_proposals(delta) {
            if !self.cached_notes.iter().any(|n| n.call_id == note.call_id) {
                self.cached_notes.push(note);
            }
        }

        // 5. Context usage & cost accumulation
        if let Some(delta_ctx) = extract_context_usage(delta) {
            self.cached_context = Some(merge_context_usage(self.cached_context, delta_ctx));
        }

        // 6. Visual evidence thumbnails
        let tid = self.active_task_id.as_deref().unwrap_or("");
        for item in extract_visual_evidence(delta, tid) {
            let exists = self.cached_visuals.iter().any(|v| {
                v.task_id == item.task_id
                    && v.artifact_id == item.artifact_id
                    && v.call_id == item.call_id
            });
            if !exists {
                self.cached_visuals.push(item);
            }
        }

        if self.select_mode {
            self.sync_select_editor();
        }
    }

    pub fn sync_select_editor(&mut self) {
        let mut buf = String::new();
        for blk in &self.transcript_blocks {
            match blk {
                TranscriptBlock::User { text, .. } => {
                    buf.push_str("【用户】\n");
                    buf.push_str(text);
                    buf.push_str("\n\n");
                }
                TranscriptBlock::Assistant { text, .. } if !text.trim().is_empty() => {
                    buf.push_str("【QuickAgent】\n");
                    buf.push_str(text);
                    buf.push_str("\n\n");
                }
                TranscriptBlock::Tool {
                    meta,
                    name,
                    result_preview,
                    ..
                } if !result_preview.is_empty() => {
                    buf.push_str(&format!("[工具: {} ({name})]\n{result_preview}\n\n", meta.title));
                }
                _ => {}
            }
        }
        self.select_editor = text_editor::Content::with_text(&buf);
    }

    pub fn composer_task(&self, target: PermissionTarget) -> Option<&TaskItem> {
        let id = self.permission_task(target)?;
        self.tasks.iter().find(|task| task.task_id == id)
    }

    pub fn composer_generation(&self, target: PermissionTarget) -> ChatGeneration {
        let mut pick = if self.permission_task(target).is_some() {
            let Some(task) = self.composer_task(target) else { return ChatGeneration::default(); };
            ChatGeneration {
                provider: task.provider_name.clone().unwrap_or_default(),
                model: task.model.clone(),
                effort: task.reasoning_effort.clone().unwrap_or_default(),
                fast: task.fast_mode,
            }
        } else if let Some(summary) = &self.settings_summary {
            ChatGeneration {
                provider: summary.orchestrator_provider.clone(),
                model: summary.orchestrator_model.clone(),
                effort: summary.reasoning_effort.clone(),
                fast: summary.fast_mode,
            }
        } else {
            return ChatGeneration::default();
        };
        if let Some(option) = self.generation_capability(&pick) {
            pick.provider = option.provider_id.clone();
            pick.effort = resolve_effort(
                Some(&pick.effort), &option.reasoning_efforts, option.default_effort.as_deref(),
            );
            pick.fast &= option.fast_mode;
        }
        pick
    }

    pub fn generation_capability(&self, pick: &ChatGeneration) -> Option<&ModelOption> {
        let mut matches = self.settings_summary.as_ref()?.models.iter().filter(|option| {
            option.model_id == pick.model
                && (pick.provider.is_empty() || option.provider_id == pick.provider)
        });
        let first = matches.next()?;
        (matches.next().is_none()).then_some(first)
    }

    /// Resuming a saved conversation lets the kernel use its stored configuration.
    /// The first send carries the draft selection even if saving defaults is still in flight.
    pub fn new_turn_generation(&self, target: PermissionTarget) -> Option<ChatGeneration> {
        if self.permission_task(target).is_none() {
            return self.settings_summary.as_ref().map(|_| self.composer_generation(target));
        }
        self.composer_task(target)
            .filter(|task| task.status == "draft" && !task.model.is_empty())
            .map(|_| self.composer_generation(target))
    }

    pub fn model_saving(&self, target: PermissionTarget) -> bool {
        self.permission_task(target).is_some_and(|id| self.saving_models.contains(id))
    }

    /// Resolve the Observer's active `(provider, model)` (falling back to main orchestrator model)
    /// and its valid reasoning effort strictly against that model's declared capabilities.
    pub fn resolved_observer_model_and_effort(&self) -> (String, String, bool, String) {
        let cfg = self.observer.state.as_ref().map(|s| &s.config);
        let explicit_p = cfg
            .and_then(|c| c.provider.as_deref())
            .filter(|s| !s.trim().is_empty());
        let explicit_m = cfg
            .and_then(|c| c.model.as_deref())
            .filter(|s| !s.trim().is_empty());
        let is_follow_main = explicit_m.is_none();
        let (prov, model) = if let Some(m) = explicit_m {
            (explicit_p.unwrap_or("").to_owned(), m.to_owned())
        } else {
            let main = self.composer_generation(PermissionTarget::Main);
            (main.provider, main.model)
        };
        let eff_raw = cfg
            .and_then(|c| c.reasoning_effort.as_deref())
            .filter(|s| !s.trim().is_empty());
        let main = is_follow_main.then(|| self.composer_generation(PermissionTarget::Main));
        let effort = if let Some(opt) = self
            .settings_summary
            .as_ref()
            .and_then(|s| s.find_model(&prov, &model))
        {
            resolve_effort(
                eff_raw.or_else(|| main.as_ref().map(|pick| pick.effort.as_str())),
                &opt.reasoning_efforts,
                opt.default_effort.as_deref(),
            )
        } else {
            eff_raw.unwrap_or("").to_owned()
        };
        (prov, model, is_follow_main, effort)
    }

    pub fn set_code_chat_draft(&mut self, text: impl Into<String>) {
        let s = text.into();
        self.code_chat.draft_editor = text_editor::Content::with_text(&s);
        self.code_chat.draft = s;
    }

    /// True when the active session is a normal user session that can bind a Blueprint Observer.
    pub fn can_observe_active_task(&self) -> bool {
        if self.hero_mode {
            return false;
        }
        let Some(task) = self.active_task() else {
            return false;
        };
        let title = task.title.as_deref().unwrap_or("");
        !title.starts_with("[观察者]")
    }

    /// Whether the Blueprint Observer is switched ON for the currently active session (`watched_task_id`).
    pub fn observer_enabled_for_active(&self) -> bool {
        if !self.can_observe_active_task() {
            return false;
        }
        let Some(tid) = self.active_task_id.as_deref() else {
            return false;
        };
        if let Some(&explicit) = self.observer.enabled_sessions.get(tid) {
            return explicit;
        }
        self.observer
            .state
            .as_ref()
            .map(|s| s.config.enabled && s.link.observer_task_id.is_some())
            .unwrap_or(false)
    }

    pub fn observer_is_running(&self) -> bool {
        if self.observer.sending {
            return true;
        }
        let Some(obs_tid) = self
            .observer
            .state
            .as_ref()
            .and_then(|s| s.link.observer_task_id.as_deref())
        else {
            return false;
        };
        self.tasks
            .iter()
            .find(|t| t.task_id == obs_tid)
            .map(|t| t.is_running())
            .unwrap_or(false)
    }

    pub fn push_toast(&mut self, text: impl Into<String>, is_error: bool) -> u64 {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(ToastNotice {
            id,
            text: text.into(),
            is_error,
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        id
    }

    pub(crate) fn workspace_columns(&self) -> WorkspaceColumns {
        let home = self.active_dock == ActiveDock::Home;
        let collapsed = home && self.sidebar_collapsed && !self.editor_overview;
        let inspector = home && (self.editor_overview || (!self.hero_mode && self.right_open));
        let companion = self.supports_code_chat_dock() && self.code_chat.open;
        WorkspaceColumns::fit(
            self.window_width,
            if collapsed { COLLAPSED_WIDTH } else { 0.0 },
            (home && !collapsed).then_some(self.sidebar_width),
            if inspector {
                Some(self.right_panel_width)
            } else if companion {
                Some(self.right_panel_width.max(MIN_COMPANION_WIDTH))
            } else {
                None
            },
            self.prefer_left_panel,
        )
    }

    /// The chat and editor keep a stable layout width when the visible column becomes a sliver.
    pub fn center_content_width(&self) -> f32 {
        let columns = self.workspace_columns();
        if self.editor_overview && self.active_dock == ActiveDock::Home {
            return (columns.right.max(MIN_INSPECTOR_WIDTH) - 52.0).max(200.0);
        }
        let avail = (columns.center.max(MIN_CENTER_LAYOUT) - 64.0).min(860.0);
        (avail / 8.0).floor() * 8.0
    }
}

