//! 1:1 GPUI translation of `frontend/src/App.tsx` — assembling QuickAgent's 4-column
//! workbench (`CodexDock` + `CodexSidebar` + Center Workspace + `CodexRightPanel`)
//! while staying a razor-thin shell over our local Rust kernel.

use crate::{
    components::{
        chat_view::{find_transcript_block_index_for_seq, render_chat_view},
        code_chat_dock::render_code_chat_dock,
        composer::render_codex_composer,
        dock::render_codex_dock,
        header::render_codex_header,
        hero::render_hero_page,
        observer_overlay::{
            has_unhandled_suggestion, render_observer_drawer, render_observer_pill,
            render_observer_popup,
        },
        plan_progress::render_plan_progress_dock,
        right_panel::render_codex_right_panel,
        sidebar::render_codex_sidebar,
        web_plugin_host::{WebPluginEvent, WebPluginHost},
    },
    kernel::{
        AgentEventItem, BlueprintKgResponse, BlueprintStateSummary, DailyReportSnapshot, FileDiff,
        FullSettingsData, GitSnapshot, HistoryCalendarData, HistoryMediaItem, HistoryMessageItem,
        KernelClient, MemoryEntry, ObserverStateResponse, OfficeRecentDoc, PluginsInventory,
        ProjectItem, RequestContextMeta, SettingsSummary, ShellEnvStatus, ShellInstallState,
        SshServerItem, SshSftpEntry, SshUsageItem, TaskItem, WorkflowDraftItem, WorkspaceDoc,
        build_studio_catalog, build_studio_url, find_preview_module, git_checkout_branch,
        git_commit, git_pull, git_push, git_stage_all, git_stage_file, git_unstage_file,
        is_image_path, list_repo_files, open_path_in_os, read_git_file_diff,
        read_git_file_diff_scoped, read_git_snapshot, read_repo_file_text,
        resolve_preview_image_path, shift_calendar_month,
    },
    theme::{DEFAULT_RIGHT_PANEL_WIDTH, DEFAULT_SIDEBAR_WIDTH, QuickPalette},
    views::{
        blueprint_workbench::render_skills_workbench,
        daily_report::render_daily_report_workbench,
        extra_docks::{
            render_git_workbench, render_office_studio, render_plugins_workbench,
            render_ssh_workbench,
        },
        flow_view::render_flow_view,
        modals::{
            render_history_modal, render_image_lightbox, render_memory_modal, render_notes_modal,
            render_settings_modal, render_shell_setup_modal, render_workspace_modal,
        },
    },
};
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PathPromptOptions, Render,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Theme, ThemeMode,
    input::{InputEvent, InputState},
};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DockTab {
    Home,
    Skills,
    Git,
    Ssh,
    Office,
    Plugins,
    DailyReport,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SidebarMode {
    Code,
    Chat,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConversationTab {
    Chat,
    Flow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WorkbenchMode {
    Flows,
    Blueprint,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BlueprintSubTab {
    JsEditor,
    ClassGraph,
    Playbooks,
    Inbox,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Models,
    Shell,
    Kernel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HistoryTab {
    All,
    Images,
    Files,
    Dates,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HistoryScope {
    Session,
    All,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RightPanelMode {
    Preview,
    Changes,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SshRightTab {
    Terminal,
    Sftp,
    AiLive,
    History,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DragTarget {
    Sidebar,
    RightPanel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PermissionMode {
    Ask,
    AutoReview,
    FullAccess,
}

impl PermissionMode {
    pub fn as_api_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AutoReview => "auto_review",
            Self::FullAccess => "full_access",
        }
    }
}

pub struct QuickAgentApp {
    pub kernel: Option<KernelClient>,
    pub kernel_status: String,
    pub dark: bool,

    // Navigation & shell state (1:1 with App.tsx)
    pub dock_tab: DockTab,
    pub workbench_mode: WorkbenchMode,
    pub conversation_tab: ConversationTab,
    pub hero_phase: bool,

    // Sidebar state (1:1 with Sidebar.tsx)
    pub sidebar_mode: SidebarMode,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub sidebar_search_open: bool,
    pub sidebar_search_state: Entity<InputState>,
    pub sidebar_archived: bool,
    pub collapsed_projects: HashMap<String, bool>,

    // Right inspector panel state (1:1 with CodexRightPanel.tsx: default CLOSED, 2 modes)
    pub right_panel_open: bool,
    pub right_panel_width: f32,
    pub right_panel_mode: RightPanelMode,
    pub changes_expanded: bool,
    pub open_preview_files: Vec<String>,
    pub active_diff: Option<FileDiff>,
    pub confirm_undo_turn: Option<usize>,
    dragging: Option<(DragTarget, f32, f32)>,

    // Workspace, settings & tasks state
    pub default_workspace: Option<String>,
    pub default_model: Option<String>,
    pub settings: SettingsSummary,
    pub projects: Vec<ProjectItem>,
    pub active_workspace: Option<String>,
    pub tasks: Vec<TaskItem>,
    pub selected_task_id: Option<String>,
    pub events: Vec<AgentEventItem>,
    pub expanded_processes: HashSet<i64>,
    pub expanded_tool_details: HashSet<i64>,
    pub expanded_reasoning: HashSet<i64>,
    pub submitted_approvals: HashSet<String>,
    pub plan_dock_expanded: bool,
    pub confirm_delete_task: Option<String>,
    pub confirm_rewind_turn: Option<usize>,
    pub confirm_full_access: bool,
    pub handled_note_proposals: HashMap<String, String>,
    pub editing_note_proposal: Option<String>,
    pub note_proposal_edit_state: Entity<InputState>,
    pub chat_scroll_handle: ScrollHandle,
    pub pending_attachments: Vec<std::path::PathBuf>,
    pub prompt_history: Vec<String>,
    pub prompt_history_cursor: Option<usize>,
    pub reasoning_effort: String,
    pub fast_mode: bool,
    pub composer_suggestions: Vec<(String, String, String)>,
    pub slash_commands: Vec<(String, String)>,
    pub renaming_task_id: Option<String>,
    pub renaming_project_path: Option<String>,
    pub rename_input_state: Entity<InputState>,
    pub lightbox_image: Option<std::path::PathBuf>,

    // Interactive FlowView state (`FlowView.tsx`)
    pub flow_chosen_turn: Option<usize>,
    pub flow_selected_node: Option<String>,
    pub flow_zoom: f32,
    pub flow_pan: (f32, f32),
    pub flow_dragging: Option<(f32, f32, f32, f32)>,

    // Live SSE cancellation token
    sse_stop: Option<Arc<AtomicBool>>,

    // Right-panel Tree-sitter code editor (`/workspace-doc`) + Image / Web Plugin preview + RequestContext debug
    pub editor_state: Entity<InputState>,
    pub active_doc: Option<WorkspaceDoc>,
    pub active_preview_path: Option<String>,
    pub active_preview_image: Option<std::path::PathBuf>,
    pub doc_status: String,
    pub doc_conflict: bool,
    pub doc_error: Option<String>,
    pub preview_use_web_plugin: bool,
    pub preview_web_plugin_key: Option<String>,
    pub context_debug_enabled: bool,
    pub request_contexts: Vec<RequestContextMeta>,
    pub selected_request_ctx_id: Option<i64>,
    pub request_context_detail: String,

    // Blueprint Workbench pure-JS KG & Tree-sitter JS editor + Playbooks / Inbox / Drafts / Inspector
    pub blueprint_sub_tab: BlueprintSubTab,
    pub kg: BlueprintKgResponse,
    pub blueprint_state: BlueprintStateSummary,
    pub workflow_drafts: Vec<WorkflowDraftItem>,
    pub workbench_programs: Vec<(usize, String)>,
    pub bp_selected_node_id: Option<String>,
    pub bp_inspector_output: String,
    pub expanded_playbook_id: Option<String>,
    pub selected_module_ns: Option<String>,
    pub bp_editor_state: Entity<InputState>,
    pub bp_status: String,
    pub code_chat_dock_open: bool,
    pub dock_chat_input_state: Entity<InputState>,

    // Modals (SettingsModal + WorkspaceModal + History + Memory + Notes)
    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    pub full_settings: FullSettingsData,
    pub settings_edit_provider_id: Option<String>,
    pub set_prov_id_state: Entity<InputState>,
    pub set_prov_url_state: Entity<InputState>,
    pub set_prov_key_state: Entity<InputState>,
    pub set_prov_models_state: Entity<InputState>,
    pub set_bash_path_state: Entity<InputState>,
    pub set_pwsh_path_state: Entity<InputState>,
    pub set_visual_model_state: Entity<InputState>,
    pub set_delegate_model_state: Entity<InputState>,
    pub set_web_search_state: Entity<InputState>,
    pub workspace_modal_open: bool,
    pub ws_modal_name_state: Entity<InputState>,
    pub ws_modal_path_state: Entity<InputState>,
    pub history_modal_open: bool,
    pub history_tab: HistoryTab,
    pub history_scope: HistoryScope,
    pub history_date_filter: Option<String>,
    pub history_search_state: Entity<InputState>,
    pub history_messages: Vec<HistoryMessageItem>,
    pub history_media: Vec<HistoryMediaItem>,
    pub history_calendar: HistoryCalendarData,
    pub history_month: Option<String>,
    pub highlighted_event_seq: Option<i64>,
    pub pending_scroll_seq: Option<i64>,
    pub memory_modal_project: Option<(String, String)>,
    pub memories: Vec<MemoryEntry>,
    pub editing_memory: Option<(String, i64)>,
    pub memory_edit_state: Entity<InputState>,
    pub notes_modal_project: Option<(String, String)>,
    pub notes_editor_state: Entity<InputState>,

    // Git, Plugins, Office & SSH workbenches + lazy wry WebView hosts
    pub git_snapshot: GitSnapshot,
    pub git_tree_mode: bool,
    pub git_repo_files: Vec<String>,
    pub git_selected_file: Option<String>,
    pub git_diff_text: String,
    pub git_diff_staged: bool,
    pub git_collapsed_dirs: HashSet<String>,
    pub git_code_editor_state: Entity<InputState>,
    pub git_commit_msg_state: Entity<InputState>,
    pub git_file_filter_state: Entity<InputState>,
    pub plugins_inventory: PluginsInventory,
    pub plugin_remote_bar_open: bool,
    pub plugin_remote_url_state: Entity<InputState>,
    pub plugin_remote_token_state: Entity<InputState>,
    pub web_hosts: HashMap<String, WebPluginHost>,
    pub web_event_tx: std::sync::mpsc::Sender<WebPluginEvent>,
    pub active_office_key: Option<String>,
    pub office_open_keys: Vec<String>,
    pub office_file_menu_open: bool,
    pub office_recent_docs: Vec<OfficeRecentDoc>,
    pub active_plugin_page_key: Option<String>,
    pub ssh_servers: Vec<SshServerItem>,
    pub ssh_selected_id: Option<String>,
    pub ssh_tab: SshRightTab,
    pub ssh_editing_id: Option<String>,
    pub ssh_env_tier: String,
    pub ssh_auth_type: String,
    pub ssh_require_approval: bool,
    pub ssh_sftp_path: String,
    pub ssh_sftp_entries: Vec<SshSftpEntry>,
    pub ssh_preview_text: String,
    pub ssh_history: Vec<SshUsageItem>,
    pub ssh_add_form_open: bool,
    pub ssh_name_state: Entity<InputState>,
    pub ssh_host_state: Entity<InputState>,
    pub ssh_port_state: Entity<InputState>,
    pub ssh_user_state: Entity<InputState>,
    pub ssh_cred_state: Entity<InputState>,
    pub ssh_key_path_state: Entity<InputState>,
    pub ssh_mkdir_state: Entity<InputState>,
    pub ssh_host_key_prompt: Option<(String, Option<String>, String)>,
    pub ssh_renaming_path: Option<String>,
    pub ssh_rename_state: Entity<InputState>,
    pub shell_status: ShellEnvStatus,
    pub shell_setup_modal_open: bool,
    pub shell_install_state: ShellInstallState,
    pub daily_report: DailyReportSnapshot,
    pub dr_extra_projects: Vec<(String, String)>,
    pub dr_url_state: Entity<InputState>,
    pub dr_user_state: Entity<InputState>,
    pub dr_pass_state: Entity<InputState>,
    pub dr_date_state: Entity<InputState>,
    pub dr_proj_state: Entity<InputState>,
    pub dr_work_state: Entity<InputState>,
    pub dr_problems_state: Entity<InputState>,
    pub dr_remark_state: Entity<InputState>,
    pub dr_reimb_state: Entity<InputState>,
    pub dr_reimb_reason_state: Entity<InputState>,

    // Floating Kernel Observer state (`BlueprintObserverHost.tsx`)
    pub observer_drawer_open: bool,
    pub observer_state: ObserverStateResponse,
    pub observer_events: Vec<AgentEventItem>,
    pub observer_chat_state: Entity<InputState>,

    // Composer
    pub composer_state: Entity<InputState>,
    pub permission_mode: PermissionMode,
    pub perm_menu_open: bool,
    pub model_menu_open: bool,
    pub sending: bool,
    pub toast: Option<String>,
    _subscriptions: Vec<Subscription>,
}

fn lang_for_path(path: &str) -> &'static str {
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "json" | "jsonc" => "json",
        "md" | "markdown" => "markdown",
        "css" | "scss" => "css",
        "py" => "python",
        "go" => "go",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        _ => "plaintext",
    }
}

impl QuickAgentApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer_state = cx.new(|cx| {
            InputState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("输入消息或工程指令，Enter 发送，Shift+Enter 换行…")
        });
        let sidebar_search_state = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索标题和聊天内容…")
        });
        let editor_state = cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("rust")
                .line_number(true)
        });
        let bp_editor_state = cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("javascript")
                .line_number(true)
        });
        let observer_chat_state = cx.new(|cx| {
            InputState::new(window, cx).placeholder("直接向蓝图观察者提问或下达核查指令…")
        });
        let ws_modal_name_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("例如：my-service"));
        let ws_modal_path_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("输入或粘贴文件夹的完整路径"));
        let set_prov_id_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("提供商 ID（如 openai / deepseek）"));
        let set_prov_url_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("Base URL（如 https://api.openai.com/v1）"));
        let set_prov_key_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("API Key（留空保留现有密钥）"));
        let set_prov_models_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("模型列表（逗号分隔，可点击自动发现）"));
        let set_bash_path_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("例如 /bin/bash 或 C:\\Program Files\\Git\\bin\\bash.exe"));
        let set_pwsh_path_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("例如 pwsh.exe 或 /usr/local/bin/pwsh"));
        let set_visual_model_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("视觉模型 (provider/model，可选)"));
        let set_delegate_model_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("子代理模型 (provider/model，可选)"));
        let set_web_search_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("联网搜索源 (如 bing/duckduckgo)"));
        let rename_input_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("新名称…"));
        let dock_chat_input_state =
            cx.new(|cx| InputState::new(window, cx).auto_grow(2, 4).placeholder("向伴随式 AI 助手提问…"));
        let history_search_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索历史消息、文件名或关键词…"));
        let memory_edit_state = cx.new(|cx| InputState::new(window, cx).auto_grow(2, 5));
        let note_proposal_edit_state = cx.new(|cx| {
            InputState::new(window, cx)
                .auto_grow(2, 5)
                .placeholder("编辑要写入 AGENTS.md 的项目备注…")
        });
        let notes_editor_state = cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("markdown")
                .line_number(true)
        });
        let plugin_remote_url_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("远程插件 URL (https://...)"));
        let plugin_remote_token_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("访问 Token（可选）"));
        let ssh_name_state = cx.new(|cx| InputState::new(window, cx).placeholder("主机名称"));
        let ssh_host_state = cx.new(|cx| InputState::new(window, cx).placeholder("主机 IP / 域名"));
        let ssh_port_state = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("22");
            st.set_value("22", window, cx);
            st
        });
        let ssh_user_state = cx.new(|cx| InputState::new(window, cx).placeholder("用户名 (root)"));
        let ssh_cred_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("密码 / 私钥口令（留空保持或走 Agent）"));
        let ssh_key_path_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("私钥文件路径（如 ~/.ssh/id_ed25519）"));
        let ssh_mkdir_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("新目录名称…"));
        let ssh_rename_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("新文件名…"));
        let git_code_editor_state = cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("rust")
                .line_number(true)
        });
        let git_commit_msg_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("输入 Commit 提交说明…"));
        let git_file_filter_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("按路径筛选仓库文件…"));
        let dr_url_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("日报系统地址 (https://...)"));
        let dr_user_state = cx.new(|cx| InputState::new(window, cx).placeholder("用户名"));
        let dr_pass_state = cx.new(|cx| InputState::new(window, cx).placeholder("密码"));
        let dr_date_state = cx.new(|cx| InputState::new(window, cx).placeholder("日期 YYYY-MM-DD"));
        let dr_proj_state = cx.new(|cx| InputState::new(window, cx).placeholder("项目名称"));
        let dr_work_state = cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("markdown")
                .placeholder("今日工作内容（支持 Markdown 列表）…")
        });
        let dr_problems_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("遇到的问题或风险（可选）"));
        let dr_remark_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("备注说明（可选）"));
        let dr_reimb_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("报销金额 (元，可选)"));
        let dr_reimb_reason_state =
            cx.new(|cx| InputState::new(window, cx).placeholder("报销事由（可选）"));

        let sub_enter = cx.subscribe_in(
            &composer_state,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { secondary: false } => {
                    this.submit_prompt(None, window, cx);
                }
                InputEvent::Change => {
                    this.update_composer_autocomplete(cx);
                    cx.notify();
                }
                _ => {}
            },
        );
        let sub_obs_enter = cx.subscribe_in(
            &observer_chat_state,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { secondary: false }) {
                    this.submit_observer_chat(window, cx);
                }
            },
        );
        let sub_search = cx.subscribe(&sidebar_search_state, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let sub_git_filter = cx.subscribe(&git_file_filter_state, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });

        let (web_event_tx, web_event_rx) = std::sync::mpsc::channel::<WebPluginEvent>();

        let mut app = Self {
            kernel: None,
            kernel_status: "正在连接本地 Rust 内核…".into(),
            dark: false,
            dock_tab: DockTab::Home,
            workbench_mode: WorkbenchMode::Blueprint,
            conversation_tab: ConversationTab::Chat,
            hero_phase: true,
            sidebar_mode: SidebarMode::Code,
            sidebar_collapsed: false,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            sidebar_search_open: false,
            sidebar_search_state,
            sidebar_archived: false,
            collapsed_projects: HashMap::new(),
            right_panel_open: false,
            right_panel_width: DEFAULT_RIGHT_PANEL_WIDTH,
            right_panel_mode: RightPanelMode::Changes,
            changes_expanded: true,
            open_preview_files: Vec::new(),
            active_diff: None,
            confirm_undo_turn: None,
            dragging: None,
            default_workspace: None,
            default_model: None,
            settings: SettingsSummary::default(),
            projects: Vec::new(),
            active_workspace: None,
            tasks: Vec::new(),
            selected_task_id: None,
            events: Vec::new(),
            expanded_processes: HashSet::new(),
            expanded_tool_details: HashSet::new(),
            expanded_reasoning: HashSet::new(),
            submitted_approvals: HashSet::new(),
            plan_dock_expanded: false,
            confirm_delete_task: None,
            confirm_rewind_turn: None,
            confirm_full_access: false,
            handled_note_proposals: HashMap::new(),
            editing_note_proposal: None,
            note_proposal_edit_state,
            chat_scroll_handle: ScrollHandle::new(),
            pending_attachments: Vec::new(),
            prompt_history: Vec::new(),
            prompt_history_cursor: None,
            reasoning_effort: String::new(),
            fast_mode: false,
            composer_suggestions: Vec::new(),
            slash_commands: Vec::new(),
            renaming_task_id: None,
            renaming_project_path: None,
            rename_input_state,
            lightbox_image: None,
            flow_chosen_turn: None,
            flow_selected_node: None,
            flow_zoom: 1.0,
            flow_pan: (0.0, 0.0),
            flow_dragging: None,
            sse_stop: None,
            editor_state,
            active_doc: None,
            active_preview_path: None,
            active_preview_image: None,
            doc_status: String::new(),
            doc_conflict: false,
            doc_error: None,
            preview_use_web_plugin: false,
            preview_web_plugin_key: None,
            context_debug_enabled: false,
            request_contexts: Vec::new(),
            selected_request_ctx_id: None,
            request_context_detail: String::new(),
            blueprint_sub_tab: BlueprintSubTab::JsEditor,
            kg: BlueprintKgResponse {
                kg: Default::default(),
                modules: Vec::new(),
            },
            blueprint_state: BlueprintStateSummary::default(),
            workflow_drafts: Vec::new(),
            workbench_programs: Vec::new(),
            bp_selected_node_id: None,
            bp_inspector_output: String::new(),
            expanded_playbook_id: None,
            selected_module_ns: None,
            bp_editor_state,
            bp_status: String::new(),
            code_chat_dock_open: false,
            dock_chat_input_state,
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            full_settings: FullSettingsData::default(),
            settings_edit_provider_id: None,
            set_prov_id_state,
            set_prov_url_state,
            set_prov_key_state,
            set_prov_models_state,
            set_bash_path_state,
            set_pwsh_path_state,
            set_visual_model_state,
            set_delegate_model_state,
            set_web_search_state,
            workspace_modal_open: false,
            ws_modal_name_state,
            ws_modal_path_state,
            history_modal_open: false,
            history_tab: HistoryTab::All,
            history_scope: HistoryScope::Session,
            history_date_filter: None,
            history_search_state,
            history_messages: Vec::new(),
            history_media: Vec::new(),
            history_calendar: HistoryCalendarData::default(),
            history_month: None,
            highlighted_event_seq: None,
            pending_scroll_seq: None,
            memory_modal_project: None,
            memories: Vec::new(),
            editing_memory: None,
            memory_edit_state,
            notes_modal_project: None,
            notes_editor_state,
            git_snapshot: GitSnapshot::default(),
            git_tree_mode: false,
            git_repo_files: Vec::new(),
            git_selected_file: None,
            git_diff_text: String::new(),
            git_diff_staged: false,
            git_collapsed_dirs: HashSet::new(),
            git_code_editor_state,
            git_commit_msg_state,
            git_file_filter_state,
            plugins_inventory: PluginsInventory::default(),
            plugin_remote_bar_open: false,
            plugin_remote_url_state,
            plugin_remote_token_state,
            web_hosts: HashMap::new(),
            web_event_tx,
            active_office_key: None,
            office_open_keys: Vec::new(),
            office_file_menu_open: false,
            office_recent_docs: Vec::new(),
            active_plugin_page_key: None,
            ssh_servers: Vec::new(),
            ssh_selected_id: None,
            ssh_tab: SshRightTab::Terminal,
            ssh_editing_id: None,
            ssh_env_tier: "dev".into(),
            ssh_auth_type: "agent".into(),
            ssh_require_approval: false,
            ssh_sftp_path: "/".into(),
            ssh_sftp_entries: Vec::new(),
            ssh_preview_text: String::new(),
            ssh_history: Vec::new(),
            ssh_add_form_open: false,
            ssh_name_state,
            ssh_host_state,
            ssh_port_state,
            ssh_user_state,
            ssh_cred_state,
            ssh_key_path_state,
            ssh_mkdir_state,
            ssh_host_key_prompt: None,
            ssh_renaming_path: None,
            ssh_rename_state,
            shell_status: ShellEnvStatus::default(),
            shell_setup_modal_open: false,
            shell_install_state: ShellInstallState::default(),
            daily_report: DailyReportSnapshot::default(),
            dr_extra_projects: Vec::new(),
            dr_url_state,
            dr_user_state,
            dr_pass_state,
            dr_date_state,
            dr_proj_state,
            dr_work_state,
            dr_problems_state,
            dr_remark_state,
            dr_reimb_state,
            dr_reimb_reason_state,
            observer_drawer_open: false,
            observer_state: Default::default(),
            observer_events: Vec::new(),
            observer_chat_state,
            composer_state,
            permission_mode: PermissionMode::Ask,
            perm_menu_open: false,
            model_menu_open: false,
            sending: false,
            toast: None,
            _subscriptions: vec![sub_enter, sub_obs_enter, sub_search, sub_git_filter],
        };

        app.boot_kernel_async(cx);
        app.start_background_sync(cx);
        app.start_web_plugin_event_pump(web_event_rx, window, cx);
        app
    }

    fn start_web_plugin_event_pump(
        &mut self,
        rx: std::sync::mpsc::Receiver<WebPluginEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = Arc::new(std::sync::Mutex::new(rx));
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let mut batch = Vec::new();
                if let Ok(guard) = rx.lock() {
                    while let Ok(ev) = guard.try_recv() {
                        batch.push(ev);
                    }
                }
                if batch.is_empty() {
                    continue;
                }
                let _ = this.update_in(cx, |view, window, cx| {
                    for ev in batch {
                        match ev {
                            WebPluginEvent::AskAi { plugin, prompt } => {
                                view.dock_tab = DockTab::Home;
                                if let Some(text) = prompt.filter(|s| !s.trim().is_empty()) {
                                    view.composer_state.update(cx, |st, cx| {
                                        st.set_value(text, window, cx);
                                    });
                                }
                                view.toast = Some(format!("已从 {plugin} 插件切换到 AI 对话"));
                                cx.notify();
                            }
                            WebPluginEvent::StudioContext { badge, detail } => {
                                if !detail.is_empty() {
                                    view.toast = Some(format!("{badge} · {detail}"));
                                    cx.notify();
                                }
                            }
                        }
                    }
                });
            }
        })
        .detach();
    }

    fn boot_kernel_async(&mut self, cx: &mut Context<Self>) {
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async {
                    let client = KernelClient::connect_or_spawn()?;
                    let shell = client.get_shell_status().ok();
                    Ok::<_, anyhow::Error>((client, shell))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((client, shell)) => {
                    view.kernel_status = format!("内核在线 · {}", client.base_url);
                    view.kernel = Some(client);
                    if let Some(sh) = shell {
                        if !sh.available && !sh.os.is_empty() {
                            view.shell_setup_modal_open = true;
                        }
                        view.shell_status = sh;
                    }
                    view.refresh_all_async(cx);
                    view.refresh_plugins_async(cx);
                    cx.notify();
                }
                Err(err) => {
                    view.kernel_status = format!("内核未就绪：{err}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Low-frequency metadata sync (task list + observer state); active running task events
    /// stream in real time via native SSE (`start_sse_for_task`).
    fn start_background_sync(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(3000))
                    .await;
                let snapshot = this
                    .read_with(cx, |view, _| {
                        (
                            view.kernel.clone(),
                            view.selected_task_id.clone(),
                            view.observer_state.link.observer_task_id.clone(),
                        )
                    })
                    .ok();
                let Some((Some(client), task_id, obs_id)) = snapshot else {
                    continue;
                };
                let bg = cx.background_executor().clone();
                let polled = bg
                    .spawn(async move {
                        let tasks = client.list_tasks(120).ok();
                        let obs_state = task_id
                            .as_deref()
                            .and_then(|id| client.get_observer_state(id).ok());
                        let obs_events = obs_state
                            .as_ref()
                            .and_then(|s| s.link.observer_task_id.as_deref())
                            .or(obs_id.as_deref())
                            .and_then(|oid| client.get_task_events(oid).ok());
                        (tasks, obs_state, obs_events)
                    })
                    .await;

                let _ = this.update(cx, |view, cx| {
                    if let Some(tasks) = polled.0 {
                        view.tasks = tasks;
                    }
                    if let Some(obs) = polled.1 {
                        view.observer_state = obs;
                    }
                    if let Some(obs_ev) = polled.2 {
                        view.observer_events = obs_ev;
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn stop_sse(&mut self) {
        if let Some(flag) = self.sse_stop.take() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    fn start_sse_for_task(&mut self, task_id: String, since_seq: i64, cx: &mut Context<Self>) {
        self.stop_sse();
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.sse_stop = Some(stop.clone());

        let (tx, rx) = std::sync::mpsc::channel::<AgentEventItem>();
        let tid_thread = task_id.clone();
        let client_thread = client.clone();
        let stop_thread = stop.clone();
        std::thread::spawn(move || {
            let _ = client_thread.stream_task_events(&tid_thread, since_seq, &stop_thread, |ev| {
                let _ = tx.send(ev);
            });
        });

        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(45))
                    .await;
                let mut batch = Vec::new();
                let mut disconnected = false;
                loop {
                    match rx.try_recv() {
                        Ok(ev) => batch.push(ev),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if !batch.is_empty() {
                    let _ = this.update(cx, |view, cx| {
                        if view.selected_task_id.as_deref() == Some(task_id.as_str()) {
                            let mut last = view.events.last().map(|e| e.seq).unwrap_or(-1);
                            for ev in batch {
                                if ev.seq > last {
                                    last = ev.seq;
                                    view.events.push(ev);
                                }
                            }
                            cx.notify();
                        }
                    });
                }
                if disconnected {
                    // Refresh final durable snapshot on stream end (mirrors useSession.ts)
                    let tid_fin = task_id.clone();
                    let final_snap = bg
                        .spawn(async move {
                            let tasks = client.list_tasks(120).ok();
                            let events = client.get_task_events(&tid_fin).ok();
                            (tasks, events)
                        })
                        .await;
                    let _ = this.update(cx, |view, cx| {
                        if let Some(tasks) = final_snap.0 {
                            view.tasks = tasks;
                        }
                        if view.selected_task_id.as_deref() == Some(task_id.as_str())
                            && let Some(evs) = final_snap.1
                        {
                            view.events = evs;
                        }
                        cx.notify();
                    });
                    break;
                }
            }
        })
        .detach();
    }

    pub fn refresh_all_async(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let fetched = bg
                .spawn(async move {
                    let info = client.get_server_info().ok();
                    let settings = client.get_settings().unwrap_or_default();
                    let projects = client.list_projects().unwrap_or_default();
                    let tasks = client.list_tasks(120).unwrap_or_default();
                    (info, settings, projects, tasks)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(info) = fetched.0 {
                    if !info.workspace.is_empty() {
                        view.default_workspace = Some(info.workspace);
                    }
                    view.default_model = info.default_model;
                }
                view.settings = fetched.1;
                view.projects = fetched.2;
                view.tasks = fetched.3;
                if view.active_workspace.is_none() {
                    view.active_workspace = view
                        .projects
                        .first()
                        .map(|p| p.path.clone())
                        .or_else(|| view.default_workspace.clone())
                        .or_else(|| view.tasks.iter().find_map(|t| t.workspace.clone()));
                }
                if view.selected_task_id.is_none()
                    && let Some(first) = view
                        .tasks
                        .iter()
                        .find(|t| !t.archived && !t.display_title().starts_with("[观察者]"))
                {
                    let id = first.task_id.clone();
                    view.select_task(id, cx);
                } else if let Some(ws) = view.active_workspace.clone() {
                    view.refresh_blueprint_kg(ws, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_dock_tab(&mut self, tab: DockTab, cx: &mut Context<Self>) {
        self.dock_tab = tab;
        self.perm_menu_open = false;
        self.model_menu_open = false;
        match tab {
            DockTab::Skills => {
                if let Some(ws) = self.active_workspace.clone() {
                    self.refresh_blueprint_kg(ws, cx);
                }
            }
            DockTab::Git => self.refresh_git_async(cx),
            DockTab::Ssh => self.refresh_ssh_servers_async(cx),
            DockTab::Office => self.refresh_office_recent_docs(cx),
            DockTab::Plugins => self.refresh_plugins_async(cx),
            _ => {}
        }
        cx.notify();
    }

    pub fn refresh_git_async(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let (snap, files) = bg
                .spawn(async move { (read_git_snapshot(&ws), list_repo_files(&ws, 400)) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.git_snapshot = snap;
                view.git_repo_files = files;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_git_repo(&mut self, ws: String, cx: &mut Context<Self>) {
        self.active_workspace = Some(ws);
        self.git_selected_file = None;
        self.git_diff_text.clear();
        self.git_collapsed_dirs.clear();
        self.refresh_git_async(cx);
        cx.notify();
    }

    pub fn load_repo_file_preview(
        &mut self,
        rel_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
        else {
            return;
        };
        self.git_selected_file = Some(rel_path.clone());
        let lang = lang_for_path(&rel_path);
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let text = bg
                .spawn(async move { read_repo_file_text(&ws, &rel_path) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.git_diff_text = text.clone();
                view.git_code_editor_state.update(cx, |st, cx| {
                    st.set_highlighter(lang, cx);
                    st.set_value(text, window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn load_git_diff(&mut self, rel_path: String, cx: &mut Context<Self>) {
        let staged = self.git_diff_staged;
        self.load_git_diff_scoped(rel_path, staged, cx);
    }

    pub fn load_git_diff_scoped(
        &mut self,
        rel_path: String,
        staged: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
        else {
            return;
        };
        self.git_diff_staged = staged;
        self.git_selected_file = Some(rel_path.clone());
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let diff = bg
                .spawn(async move {
                    if staged {
                        read_git_file_diff_scoped(&ws, &rel_path, true)
                    } else {
                        read_git_file_diff(&ws, &rel_path)
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.git_diff_text = diff;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn git_push_action(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let out = git_push(&ws)?;
                    Ok::<_, anyhow::Error>((out, read_git_snapshot(&ws)))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((_, snap)) => {
                    view.git_snapshot = snap;
                    view.toast = Some("Git Push 成功".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("Git Push 失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn git_pull_action(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let out = git_pull(&ws)?;
                    Ok::<_, anyhow::Error>((out, read_git_snapshot(&ws)))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((_, snap)) => {
                    view.git_snapshot = snap;
                    view.toast = Some("Git Pull 成功".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("Git Pull 失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn git_stage_toggle_action(&mut self, rel_path: String, stage: bool, cx: &mut Context<Self>) {
        let Some(ws) = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    if stage {
                        git_stage_file(&ws, &rel_path)?;
                    } else {
                        git_unstage_file(&ws, &rel_path)?;
                    }
                    Ok::<_, anyhow::Error>(read_git_snapshot(&ws))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(snap) => {
                    view.git_snapshot = snap;
                    view.toast = Some(if stage {
                        "已暂存文件".into()
                    } else {
                        "已取消暂存".into()
                    });
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("Git 暂存操作失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn git_stage_all_action(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    git_stage_all(&ws)?;
                    Ok::<_, anyhow::Error>(read_git_snapshot(&ws))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(snap) => {
                    view.git_snapshot = snap;
                    view.toast = Some("已暂存全部改动".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("全部暂存失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn git_commit_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
        else {
            return;
        };
        let msg = self.git_commit_msg_state.read(cx).value().trim().to_owned();
        if msg.is_empty() {
            self.toast = Some("请先输入 Commit 提交说明".into());
            cx.notify();
            return;
        }
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move {
                    git_commit(&ws, &msg)?;
                    Ok::<_, anyhow::Error>(read_git_snapshot(&ws))
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok(snap) => {
                    view.git_snapshot = snap;
                    view.git_diff_text.clear();
                    view.git_commit_msg_state
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                    view.toast = Some("Git 提交成功".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("Git 提交失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn git_checkout_branch_action(&mut self, branch: String, cx: &mut Context<Self>) {
        let Some(ws) = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        let br_label = branch.clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    git_checkout_branch(&ws, &branch)?;
                    Ok::<_, anyhow::Error>(read_git_snapshot(&ws))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(snap) => {
                    view.git_snapshot = snap;
                    view.toast = Some(format!("已切换至分支 {br_label}"));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("切换分支失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn refresh_plugins_async(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let inv = bg
                .spawn(async move { client.get_plugins_inventory().unwrap_or_default() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.plugins_inventory = inv;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn start_new_hero_session(&mut self, cx: &mut Context<Self>) {
        self.stop_sse();
        self.dock_tab = DockTab::Home;
        self.conversation_tab = ConversationTab::Chat;
        self.hero_phase = true;
        self.selected_task_id = None;
        self.events.clear();
        self.expanded_processes.clear();
        self.right_panel_open = false;
        self.observer_drawer_open = false;
        self.perm_menu_open = false;
        self.model_menu_open = false;
        cx.notify();
    }

    pub fn select_workspace(&mut self, path: String, cx: &mut Context<Self>) {
        self.active_workspace = Some(path.clone());
        self.refresh_blueprint_kg(path, cx);
        cx.notify();
    }

    pub fn cycle_workspace(&mut self, cx: &mut Context<Self>) {
        if self.projects.is_empty() {
            return;
        }
        let next_idx = self
            .active_workspace
            .as_deref()
            .and_then(|cur| self.projects.iter().position(|p| p.path == cur))
            .map(|idx| (idx + 1) % self.projects.len())
            .unwrap_or(0);
        let next_path = self.projects[next_idx].path.clone();
        self.select_workspace(next_path, cx);
    }

    pub fn select_model(&mut self, provider_id: String, model_id: String, cx: &mut Context<Self>) {
        self.model_menu_open = false;
        self.settings.orchestrator_provider = provider_id.clone();
        self.settings.orchestrator_model = model_id.clone();
        let Some(client) = self.kernel.clone() else {
            cx.notify();
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.set_orchestrator_model(&provider_id, &model_id) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Err(err) = res {
                    view.toast = Some(format!("切换模型失败：{err}"));
                } else {
                    view.toast = Some("已更新默认模型配置".into());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_task_from_sidebar(&mut self, task_id: String, cx: &mut Context<Self>) {
        self.dock_tab = DockTab::Home;
        self.conversation_tab = ConversationTab::Chat;
        self.perm_menu_open = false;
        self.model_menu_open = false;
        self.select_task(task_id, cx);
    }

    pub fn select_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        self.stop_sse();
        self.hero_phase = false;
        self.selected_task_id = Some(task_id.clone());
        self.expanded_processes.clear();
        self.flow_chosen_turn = None;
        self.flow_selected_node = None;
        self.flow_pan = (0.0, 0.0);
        self.flow_zoom = 1.0;
        if let Some(task) = self.tasks.iter().find(|t| t.task_id == task_id)
            && let Some(ws) = task.workspace.clone()
        {
            self.active_workspace = Some(ws);
        }
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let ws_opt = self.active_workspace.clone();
        let tid_load = task_id.clone();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let loaded = bg
                .spawn(async move {
                    let events = client.get_task_events(&tid_load).unwrap_or_default();
                    let obs = client.get_observer_state(&tid_load).unwrap_or_default();
                    let obs_events = obs
                        .link
                        .observer_task_id
                        .as_deref()
                        .and_then(|oid| client.get_task_events(oid).ok())
                        .unwrap_or_default();
                    let kg = ws_opt
                        .as_deref()
                        .and_then(|w| client.get_blueprint_kg(w).ok());
                    (events, obs, obs_events, kg)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.selected_task_id.as_deref() != Some(task_id.as_str()) {
                    return;
                }
                let last_seq = loaded.0.last().map(|e| e.seq).unwrap_or(-1);
                view.events = loaded.0;
                view.observer_state = loaded.1;
                view.observer_events = loaded.2;
                if let Some(kg) = loaded.3 {
                    view.kg = kg;
                }
                if let Some(seq) = view.pending_scroll_seq.take() {
                    view.scroll_to_event_seq(seq);
                }
                if view.active_task().is_some_and(|t| t.is_running()) {
                    view.start_sse_for_task(task_id.clone(), last_seq, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_blueprint_kg(&mut self, workspace: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let fetched = bg
                .spawn(async move {
                    let kg = client.get_blueprint_kg(&workspace).ok();
                    let state = client.get_blueprint_state(&workspace).ok();
                    let drafts = client.list_workflow_drafts().ok();
                    (kg, state, drafts)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Some(kg) = fetched.0 {
                    view.kg = kg;
                }
                if let Some(st) = fetched.1 {
                    view.blueprint_state = st;
                }
                if let Some(dr) = fetched.2 {
                    view.workflow_drafts = dr;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn create_workflow_draft_action(&mut self, task_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let title = client.create_workflow_draft(&task_id)?;
                    let drafts = client.list_workflow_drafts().unwrap_or_default();
                    Ok::<_, anyhow::Error>((title, drafts))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((title, drafts)) => {
                    view.workflow_drafts = drafts;
                    view.toast = Some(format!("已提炼工作流草稿：{title}"));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("提炼草稿失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn apply_all_blueprint_inbox_action(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(ws) = self.active_workspace.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let applied = client.apply_all_blueprint_inbox(&ws)?;
                    let kg = client.get_blueprint_kg(&ws).ok();
                    let st = client.get_blueprint_state(&ws).ok();
                    Ok::<_, anyhow::Error>((applied, kg, st))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((applied, kg, st)) => {
                    if let Some(k) = kg {
                        view.kg = k;
                    }
                    if let Some(s) = st {
                        view.blueprint_state = s;
                    }
                    view.toast = Some(format!("已将 {applied} 条观察者蓝图提案落盘"));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("一键落盘失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn undo_blueprint_inbox_action(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(ws) = self.active_workspace.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.undo_blueprint_inbox(&ws, &id)?;
                    Ok::<_, anyhow::Error>((
                        client.get_blueprint_kg(&ws).ok(),
                        client.get_blueprint_state(&ws).ok(),
                    ))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((kg, st)) => {
                    if let Some(k) = kg {
                        view.kg = k;
                    }
                    if let Some(s) = st {
                        view.blueprint_state = s;
                    }
                    view.toast = Some("已撤销该条蓝图落盘".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("撤销失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn delete_blueprint_inbox_action(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(ws) = self.active_workspace.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.delete_blueprint_inbox(&ws, &id)?;
                    client.get_blueprint_state(&ws)
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(st) => {
                    view.blueprint_state = st;
                    view.toast = Some("已删除该条提案".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("删除提案失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn load_session_programs_action(&mut self, task_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.get_session_programs(&task_id) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(list) => {
                    if list.is_empty() {
                        view.toast = Some("该会话暂无编排程序源码记录".into());
                    }
                    view.workbench_programs = list;
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("加载程序源码失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_workflow_draft_chat_action(&mut self, draft_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.open_workflow_draft_chat(&draft_id) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(tid) => {
                    view.open_task_from_sidebar(tid, cx);
                    view.toast = Some("已进入工作流草稿对话".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("打开草稿对话失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn select_blueprint_node_inspector(&mut self, node_id: String, cx: &mut Context<Self>) {
        self.bp_selected_node_id = Some(node_id);
        self.bp_inspector_output.clear();
        cx.notify();
    }

    pub fn load_blueprint_impact_action(&mut self, entity_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(ws) = self.active_workspace.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.get_blueprint_impact(&ws, &entity_id) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(text) => {
                    view.bp_inspector_output = text;
                    cx.notify();
                }
                Err(err) => {
                    view.bp_inspector_output = format!("影响面分析失败：{err}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn verify_blueprint_action(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(ws) = self.active_workspace.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg.spawn(async move { client.verify_blueprint(&ws) }).await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(text) => {
                    view.bp_inspector_output = text;
                    view.toast = Some("蓝图一致性核验完成".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("蓝图核验失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn submit_dock_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.dock_chat_input_state.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.dock_chat_input_state
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        let running = self.active_task().is_some_and(|t| t.is_running());
        if running {
            self.apply_observer_interject(text, window, cx);
        } else {
            self.submit_prompt(Some(text), window, cx);
        }
    }

    pub fn detect_shell_env_action(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bash_hint = self.set_bash_path_state.read(cx).value().trim().to_owned();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let hint = (!bash_hint.is_empty()).then_some(bash_hint.as_str());
                    client.detect_shell(hint)
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(status) => {
                    let ok = status.available;
                    view.shell_status = status;
                    view.toast = Some(if ok {
                        "终端 Shell 环境检测通过".into()
                    } else {
                        "未检测到可用终端环境，可手动指定路径或一键安装".into()
                    });
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("检测 Shell 环境失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn install_shell_env_action(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        self.shell_install_state = ShellInstallState {
            running: true,
            status: "starting".into(),
            progress: 5,
            message: "正在启动 Shell 环境安装…".into(),
        };
        cx.notify();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let start_client = client.clone();
            let start_res = bg
                .spawn(async move { start_client.start_shell_install() })
                .await;
            let ok = this
                .update(cx, |view, cx| match start_res {
                    Ok(msg) => {
                        view.shell_install_state.message = msg;
                        cx.notify();
                        true
                    }
                    Err(err) => {
                        view.shell_install_state.running = false;
                        view.shell_install_state.status = "failed".into();
                        view.shell_install_state.message = err.to_string();
                        view.toast = Some(format!("触发 Shell 安装失败：{err}"));
                        cx.notify();
                        false
                    }
                })
                .unwrap_or(false);
            if !ok {
                return;
            }
            for _ in 0..60 {
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
                let poll_client = client.clone();
                let st = bg
                    .spawn(async move { poll_client.get_shell_install_status() })
                    .await;
                let keep_polling = this
                    .update(cx, |view, cx| match st {
                        Ok(s) => {
                            let still = s.running;
                            view.shell_install_state = s;
                            if !still {
                                view.detect_shell_env_action(cx);
                            }
                            cx.notify();
                            still
                        }
                        Err(_) => false,
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn cancel_shell_install_action(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _ = bg.spawn(async move { client.cancel_shell_install() }).await;
            let _ = this.update(cx, |view, cx| {
                view.shell_install_state.running = false;
                view.shell_install_state.status = "cancelled".into();
                view.shell_install_state.message = "已取消安装".into();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_task_as_project_skill_action(&mut self, task_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.save_session_as_skill(&task_id) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((name, path)) => {
                    view.toast = Some(format!("已提炼并保存项目技能：{name} ({path})"));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("保存项目技能失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn add_daily_report_project_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let proj = self.dr_proj_state.read(cx).value().trim().to_owned();
        let work = self.dr_work_state.read(cx).value().trim().to_owned();
        if work.is_empty() {
            self.toast = Some("请先填写当前项目的工作内容后再追加下一条".into());
            cx.notify();
            return;
        }
        let name = if proj.is_empty() {
            format!("项目 {}", self.dr_extra_projects.len() + 1)
        } else {
            proj
        };
        self.dr_extra_projects.push((name, work));
        self.dr_proj_state
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.dr_work_state
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.toast = Some(format!(
            "已加入多项目列表（当前共 {} 条）",
            self.dr_extra_projects.len()
        ));
        cx.notify();
    }

    pub fn open_daily_report_workbench(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dock_tab = DockTab::DailyReport;
        self.refresh_daily_report(window, cx);
        cx.notify();
    }

    pub fn refresh_daily_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let ws = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
            .unwrap_or_default();
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move { client.get_daily_report_snapshot(&ws) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok(snap) => {
                    let base_url = snap.base_url.clone();
                    let date = snap.draft_date.clone();
                    let proj = snap.draft_project.clone();
                    let work = snap.draft_work.clone();
                    let problems = snap.draft_problems.clone();
                    let remark = snap.draft_remark.clone();
                    view.daily_report = snap;
                    if !base_url.is_empty() {
                        view.dr_url_state
                            .update(cx, |st, cx| st.set_value(base_url, window, cx));
                    }
                    if !date.is_empty() {
                        view.dr_date_state
                            .update(cx, |st, cx| st.set_value(date, window, cx));
                    }
                    if !proj.is_empty() {
                        view.dr_proj_state
                            .update(cx, |st, cx| st.set_value(proj, window, cx));
                    }
                    if !work.is_empty() {
                        view.dr_work_state
                            .update(cx, |st, cx| st.set_value(work, window, cx));
                    }
                    view.dr_problems_state
                        .update(cx, |st, cx| st.set_value(problems, window, cx));
                    view.dr_remark_state
                        .update(cx, |st, cx| st.set_value(remark, window, cx));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("拉取工作日报数据失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn login_daily_report_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let base_url = self.dr_url_state.read(cx).value().trim().to_owned();
        let username = self.dr_user_state.read(cx).value().trim().to_owned();
        let password = self.dr_pass_state.read(cx).value().to_string();
        if base_url.is_empty() || username.is_empty() || password.is_empty() {
            self.toast = Some("请填写日报系统地址、账号与密码".into());
            cx.notify();
            return;
        }
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move { client.daily_report_login(&base_url, &username, &password) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok(_) => {
                    view.dr_pass_state
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                    view.toast = Some("日报系统登录成功".into());
                    view.refresh_daily_report(window, cx);
                }
                Err(err) => {
                    view.toast = Some(format!("日报系统登录失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn save_or_submit_daily_report(&mut self, submit: bool, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let report_date = self.dr_date_state.read(cx).value().trim().to_owned();
        let project_name = self.dr_proj_state.read(cx).value().trim().to_owned();
        let work_content = self.dr_work_state.read(cx).value().trim().to_owned();
        let problems = self.dr_problems_state.read(cx).value().trim().to_owned();
        let remark = self.dr_remark_state.read(cx).value().trim().to_owned();
        let reimb_amount: f64 = self
            .dr_reimb_state
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or(0.0);
        let reimb_reason = self.dr_reimb_reason_state.read(cx).value().trim().to_owned();
        let overtime_hours = self.daily_report.overtime_hours;
        let leave_hours = self.daily_report.leave_hours;
        let mut projects_arr: Vec<serde_json::Value> = self
            .dr_extra_projects
            .iter()
            .map(|(n, w)| {
                json!({
                    "project_id": serde_json::Value::Null,
                    "project_name": n,
                    "work_content": w,
                })
            })
            .collect();
        if !work_content.is_empty() {
            projects_arr.push(json!({
                "project_id": serde_json::Value::Null,
                "project_name": if project_name.is_empty() { "默认项目" } else { project_name.as_str() },
                "work_content": work_content,
            }));
        }
        if projects_arr.is_empty() {
            self.toast = Some("请至少填写一条项目工作内容后再保存或提交".into());
            cx.notify();
            return;
        }
        let payload = json!({
            "report_date": report_date,
            "projects": projects_arr,
            "problems": problems,
            "remark": remark,
            "overtime_hours": overtime_hours,
            "leave_hours": leave_hours,
            "reimbursement": reimb_amount,
            "reimbursement_reason": reimb_reason,
            "action": "create",
            "origin": "desktop-gpui",
        });
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    if submit {
                        client.daily_report_submit(&payload)
                    } else {
                        client.daily_report_save_draft(&payload)
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(_) => {
                    view.toast = Some(if submit {
                        "今日日报已提交".into()
                    } else {
                        "日报草稿已保存".into()
                    });
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!(
                        "{}失败：{err}",
                        if submit { "提交日报" } else { "保存草稿" }
                    ));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn ask_ai_to_draft_daily_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let summary_lines = if self.daily_report.today_items.is_empty() {
            "请检索今日工作区会话和 Git 提交记录，为我整理结构化的今日工作日报草稿。".to_owned()
        } else {
            format!(
                "请根据今日活动汇总为我撰写工作日报（分条列出已完成事项、问题与明日计划）：\n{}",
                self.daily_report.today_items.join("\n")
            )
        };
        self.code_chat_dock_open = true;
        self.dock_chat_input_state
            .update(cx, |st, cx| st.set_value(summary_lines, window, cx));
        self.submit_dock_chat(window, cx);
    }

    pub fn open_doc_in_editor(
        &mut self,
        rel_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        self.right_panel_open = true;
        self.right_panel_mode = RightPanelMode::Preview;
        self.active_preview_path = Some(rel_path.clone());
        self.active_preview_image = None;
        if !self.open_preview_files.iter().any(|p| p == &rel_path) {
            self.open_preview_files.push(rel_path.clone());
        }
        if is_image_path(&rel_path) {
            let ws = self
                .active_task()
                .and_then(|t| t.workspace.as_deref())
                .or(self.active_workspace.as_deref())
                .or(self.default_workspace.as_deref());
            if let Some(img_path) = resolve_preview_image_path(ws, &rel_path) {
                self.preview_use_web_plugin = false;
                self.active_preview_image = Some(img_path);
                self.doc_status = format!("图片预览 · {rel_path}");
                self.doc_error = None;
                cx.notify();
                return;
            }
        }
        let lower = rel_path.to_lowercase();
        let is_binary_office = lower.ends_with(".pptx")
            || lower.ends_with(".docx")
            || lower.ends_with(".xlsx")
            || lower.ends_with(".pdf");
        if is_binary_office
            && find_preview_module(&rel_path, &self.plugins_inventory.packages).is_some()
        {
            self.open_preview_web_plugin(&rel_path, window, cx);
            return;
        }
        if self.preview_use_web_plugin {
            if find_preview_module(&rel_path, &self.plugins_inventory.packages).is_some() {
                self.open_preview_web_plugin(&rel_path, window, cx);
            } else {
                self.preview_use_web_plugin = false;
            }
        }
        self.doc_status = format!("正在读取 {rel_path}…");
        self.doc_error = None;
        self.doc_conflict = false;
        let bg = cx.background_executor().clone();
        let path_clone = rel_path.clone();
        let editor = self.editor_state.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move { client.read_workspace_doc(&task_id, &path_clone) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok(doc) => {
                    let lang = lang_for_path(&doc.path);
                    let text = doc.text.clone();
                    editor.update(cx, |st, cx| {
                        st.set_highlighter(lang, cx);
                        st.set_value(text, window, cx);
                    });
                    view.doc_status = format!(
                        "{} · {} · {}",
                        doc.path,
                        doc.line_ending.to_uppercase(),
                        doc.version.chars().take(15).collect::<String>()
                    );
                    view.doc_error = None;
                    view.doc_conflict = false;
                    view.active_doc = Some(doc);
                    cx.notify();
                }
                Err(err) => {
                    view.doc_error = Some(err.to_string());
                    view.doc_status = "读取失败".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_context_debug_action(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let next = !self.context_debug_enabled;
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.set_context_debug(&task_id, next) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(en) = res {
                    view.context_debug_enabled = en;
                    view.refresh_request_contexts_action(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn refresh_request_contexts_action(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let (en, list) = bg
                .spawn(async move {
                    (
                        client.get_context_debug(&task_id).unwrap_or(false),
                        client.list_request_contexts(&task_id).unwrap_or_default(),
                    )
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.context_debug_enabled = en;
                view.request_contexts = list;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn load_request_context_detail(&mut self, req_id: i64, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        self.selected_request_ctx_id = Some(req_id);
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let detail = bg
                .spawn(async move { client.get_request_context(&task_id, req_id).unwrap_or_default() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.request_context_detail = detail;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_preview_tab(&mut self, path: &str, cx: &mut Context<Self>) {
        self.open_preview_files.retain(|p| p != path);
        if self.active_preview_path.as_deref() == Some(path) {
            self.active_preview_path = self.open_preview_files.last().cloned();
            self.active_preview_image = None;
            self.preview_use_web_plugin = false;
        }
        if self.active_doc.as_ref().is_some_and(|d| d.path == path) {
            self.active_doc = None;
            self.doc_status.clear();
            self.doc_error = None;
        }
        cx.notify();
    }

    fn ensure_web_host(
        &mut self,
        key: String,
        owner_id: &str,
        page_id: &str,
        title: String,
        plugin_url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(host) = self.web_hosts.get_mut(&key) {
            host.navigate_plugin(&plugin_url, cx);
            return true;
        }
        let Some(client) = self.kernel.clone() else {
            self.toast = Some("本地 Rust 内核尚未就绪".into());
            return false;
        };
        let Some(owner) = self
            .plugins_inventory
            .packages
            .iter()
            .find(|pk| pk.id == owner_id)
            .cloned()
        else {
            self.toast = Some(format!("未找到插件包 {owner_id}"));
            return false;
        };
        let ws = self
            .active_task()
            .and_then(|t| t.workspace.clone())
            .or_else(|| self.active_workspace.clone())
            .or_else(|| self.default_workspace.clone())
            .unwrap_or_default();
        match WebPluginHost::new(
            key.clone(),
            owner,
            page_id.to_owned(),
            title,
            plugin_url,
            ws,
            self.dark,
            client,
            self.web_event_tx.clone(),
            window,
            cx,
        ) {
            Ok(host) => {
                self.web_hosts.insert(key, host);
                true
            }
            Err(err) => {
                self.toast = Some(format!("初始化 WebView 插件宿主失败：{err}"));
                false
            }
        }
    }

    pub fn open_office_module(
        &mut self,
        owner_id: String,
        page_id: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(base_url) = self.kernel.as_ref().map(|k| k.base_url.clone()) else {
            return;
        };
        let key = format!("office:{owner_id}:{page_id}");
        let theme = if self.dark { "dark" } else { "light" };
        let url = build_studio_url(&base_url, &owner_id, &page_id, None, None, None, Some(theme));
        if self.ensure_web_host(key.clone(), &owner_id, &page_id, title, url, window, cx) {
            if !self.office_open_keys.iter().any(|k| k == &key) {
                self.office_open_keys.push(key.clone());
            }
            self.active_office_key = Some(key);
        }
        cx.notify();
    }

    pub fn close_office_module(&mut self, key: &str, cx: &mut Context<Self>) {
        self.office_open_keys.retain(|k| k != key);
        if let Some(mut host) = self.web_hosts.remove(key) {
            host.set_visible(false, cx);
        }
        if self.active_office_key.as_deref() == Some(key) {
            self.active_office_key = self.office_open_keys.last().cloned();
        }
        cx.notify();
    }

    pub fn open_plugin_page(
        &mut self,
        owner_id: String,
        page_id: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(base_url) = self.kernel.as_ref().map(|k| k.base_url.clone()) else {
            return;
        };
        let key = format!("plugin:{owner_id}:{page_id}");
        let theme = if self.dark { "dark" } else { "light" };
        let url = build_studio_url(&base_url, &owner_id, &page_id, None, None, None, Some(theme));
        if self.ensure_web_host(key.clone(), &owner_id, &page_id, title, url, window, cx) {
            self.active_plugin_page_key = Some(key);
        }
        cx.notify();
    }

    pub fn install_local_skill_package(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择本地技能包目录".into()),
        });
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let path_str = dir.to_string_lossy().into_owned();
                let res = bg
                    .spawn(async move {
                        client.install_skill_package(&path_str)?;
                        client.get_plugins_inventory()
                    })
                    .await;
                let _ = this.update(cx, |view, cx| match res {
                    Ok(inv) => {
                        view.plugins_inventory = inv;
                        view.toast = Some("已安装本地技能包".into());
                        cx.notify();
                    }
                    Err(err) => {
                        view.toast = Some(format!("安装插件失败：{err}"));
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub fn connect_remote_plugin_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let url = self.plugin_remote_url_state.read(cx).value().trim().to_owned();
        let token = self.plugin_remote_token_state.read(cx).value().trim().to_owned();
        if url.is_empty() {
            self.toast = Some("请输入远程插件地址".into());
            cx.notify();
            return;
        }
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.connect_remote_skill_package(&url, &token)?;
                    client.get_plugins_inventory()
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok(inv) => {
                    view.plugins_inventory = inv;
                    view.plugin_remote_bar_open = false;
                    view.plugin_remote_url_state
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                    view.plugin_remote_token_state
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                    view.toast = Some("已连接远程插件包".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("连接远程插件失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_skill_package_enabled(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.set_skill_package_enabled(&id, enabled)?;
                    client.get_plugins_inventory()
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(inv) => {
                    view.plugins_inventory = inv;
                    view.toast = Some(if enabled { "插件已启用" } else { "插件已停用" }.into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("切换插件状态失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn reload_skill_package_action(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.reload_skill_package(&id)?;
                    client.get_plugins_inventory()
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(inv) => {
                    view.plugins_inventory = inv;
                    view.toast = Some("插件已重新加载".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("重载插件失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn remove_skill_package_action(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.remove_skill_package(&id)?;
                    client.get_plugins_inventory()
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(inv) => {
                    view.plugins_inventory = inv;
                    view.toast = Some("插件已卸载".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("卸载插件失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn refresh_office_recent_docs(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let ws = self.active_workspace.clone();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let docs = bg
                .spawn(async move { client.list_recent_office_docs(ws.as_deref()).unwrap_or_default() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.office_recent_docs = docs;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reveal_office_path(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg.spawn(async move { client.reveal_office_folder(&path) }).await;
            let _ = this.update(cx, |view, cx| {
                if let Err(err) = res {
                    view.toast = Some(format!("打开目录失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn pick_and_open_local_office_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择要打开的办公文档 (.md/.docx/.xlsx/.pptx/.pdf)".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let abs = path.to_string_lossy().into_owned();
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("doc")
                    .to_owned();
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let slot = match ext.as_str() {
                    "md" | "markdown" | "mdx" => "markdown",
                    "docx" => "word",
                    "xlsx" => "excel",
                    "pptx" => "ppt",
                    "pdf" => "pdf",
                    _ => "",
                };
                let file_url = format!("/agent/office/local-file?path={}", urlencoding::encode(&abs));
                let _ = this.update_in(cx, |view, window, cx| {
                    if slot.is_empty() {
                        view.toast = Some(format!("不支持的办公文档格式：{name}"));
                        cx.notify();
                    } else {
                        view.open_office_doc_by_url(slot, &file_url, &name, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub fn open_office_doc_by_url(
        &mut self,
        slot_id: &str,
        file_url: &str,
        filename: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(base_url) = self.kernel.as_ref().map(|k| k.base_url.clone()) else {
            return;
        };
        let catalog = build_studio_catalog(&self.plugins_inventory.packages);
        let Some(card) = catalog.into_iter().find(|c| c.slot_id == slot_id && c.ready) else {
            self.toast = Some(format!("未装配支持 {filename} 的编辑模块"));
            cx.notify();
            return;
        };
        let (Some(owner_id), Some(page_id)) = (card.owner, card.page) else {
            return;
        };
        let key = format!("office:{owner_id}:{page_id}");
        self.office_file_menu_open = false;
        if let Some(host) = self.web_hosts.get(&key) {
            host.open_file(file_url, filename, cx);
            if !self.office_open_keys.iter().any(|k| k == &key) {
                self.office_open_keys.push(key.clone());
            }
            self.active_office_key = Some(key);
            cx.notify();
            return;
        }
        let theme = if self.dark { "dark" } else { "light" };
        let url = build_studio_url(
            &base_url,
            &owner_id,
            &page_id,
            Some("edit"),
            Some(file_url),
            Some(filename),
            Some(theme),
        );
        if self.ensure_web_host(key.clone(), &owner_id, &page_id, card.title, url, window, cx) {
            if !self.office_open_keys.iter().any(|k| k == &key) {
                self.office_open_keys.push(key.clone());
            }
            self.active_office_key = Some(key);
        }
        cx.notify();
    }

    pub fn refresh_ssh_servers_async(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let list = bg
                .spawn(async move { client.list_ssh_servers().unwrap_or_default() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.ssh_servers = list;
                if view.ssh_selected_id.is_none()
                    && let Some(first) = view.ssh_servers.first()
                {
                    let id = first.id.clone();
                    view.select_ssh_server(id, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn start_edit_ssh_server(
        &mut self,
        srv: SshServerItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ssh_editing_id = Some(srv.id);
        self.ssh_add_form_open = true;
        self.ssh_env_tier = if srv.env_tier.is_empty() {
            "dev".into()
        } else {
            srv.env_tier
        };
        self.ssh_auth_type = if srv.auth_type.is_empty() {
            "agent".into()
        } else {
            srv.auth_type
        };
        self.ssh_require_approval = srv.require_approval;
        self.ssh_name_state
            .update(cx, |st, cx| st.set_value(srv.name, window, cx));
        self.ssh_host_state
            .update(cx, |st, cx| st.set_value(srv.host, window, cx));
        self.ssh_port_state
            .update(cx, |st, cx| st.set_value(srv.port.to_string(), window, cx));
        self.ssh_user_state
            .update(cx, |st, cx| st.set_value(srv.username, window, cx));
        self.ssh_cred_state
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.ssh_key_path_state.update(cx, |st, cx| {
            st.set_value(srv.key_path.unwrap_or_default(), window, cx)
        });
        cx.notify();
    }

    pub fn create_ssh_server_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let editing_id = self.ssh_editing_id.clone();
        let name = self.ssh_name_state.read(cx).value().trim().to_owned();
        let host = self.ssh_host_state.read(cx).value().trim().to_owned();
        let port: u16 = self.ssh_port_state.read(cx).value().trim().parse().unwrap_or(22);
        let user = self.ssh_user_state.read(cx).value().trim().to_owned();
        let cred = self.ssh_cred_state.read(cx).value().to_string();
        let key_path = self.ssh_key_path_state.read(cx).value().trim().to_owned();
        let env_tier = self.ssh_env_tier.clone();
        let auth_type = if !key_path.is_empty() && self.ssh_auth_type == "agent" {
            "key_file".to_owned()
        } else if !cred.is_empty() && self.ssh_auth_type == "agent" {
            "password".to_owned()
        } else {
            self.ssh_auth_type.clone()
        };
        let require_approval = self.ssh_require_approval;
        if host.is_empty() || user.is_empty() {
            self.toast = Some("请填写主机地址与用户名".into());
            cx.notify();
            return;
        }
        let mut payload = json!({
            "name": if name.is_empty() { host.clone() } else { name },
            "host": host,
            "port": port,
            "username": user,
            "auth_type": auth_type,
            "key_path": if key_path.is_empty() { serde_json::Value::Null } else { json!(key_path) },
            "env_tier": env_tier,
            "require_approval": require_approval,
            "default_dir": "/",
            "tags": [],
            "notes": null
        });
        if editing_id.is_none() && !cred.is_empty() {
            payload["credential"] = json!(cred);
        }
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let saved = if let Some(eid) = editing_id {
                        let s = client.update_ssh_server(&eid, &payload)?;
                        if !cred.is_empty() {
                            let _ = client.set_ssh_credential(&eid, &cred);
                        }
                        s
                    } else {
                        client.create_ssh_server(&payload)?
                    };
                    let list = client.list_ssh_servers().unwrap_or_default();
                    Ok::<_, anyhow::Error>((saved, list))
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok((saved, list)) => {
                    view.ssh_servers = list;
                    view.ssh_add_form_open = false;
                    view.ssh_editing_id = None;
                    view.ssh_cred_state
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                    view.select_ssh_server(saved.id, cx);
                    view.toast = Some("SSH 主机配置已保存".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("保存 SSH 主机失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_ssh_terminal(
        &mut self,
        server_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let key = format!("ssh-term:{server_id}");
        self.ssh_tab = SshRightTab::Terminal;
        if let Some(existing) = self.web_hosts.get(&key) {
            existing.reload(cx);
            cx.notify();
            return;
        }
        let title = self
            .ssh_servers
            .iter()
            .find(|s| s.id == server_id)
            .map(|s| format!("{} ({}@{}:{})", s.name, s.username, s.host, s.port))
            .unwrap_or_else(|| server_id.clone());
        match WebPluginHost::new_ssh_terminal(
            key.clone(),
            server_id,
            title,
            self.dark,
            &client,
            window,
            cx,
        ) {
            Ok(host) => {
                self.web_hosts.insert(key, host);
                self.toast = Some("已建立交互式 SSH PTY 终端".into());
            }
            Err(err) => {
                self.toast = Some(format!("启动 SSH 终端失败：{err}"));
            }
        }
        cx.notify();
    }

    pub fn ssh_sftp_mkdir_action(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let folder = self.ssh_mkdir_state.read(cx).value().trim().to_owned();
        if folder.is_empty() {
            self.toast = Some("请输入新目录名称".into());
            cx.notify();
            return;
        }
        let cur_dir = self.ssh_sftp_path.clone();
        let target = if cur_dir == "/" {
            format!("/{folder}")
        } else {
            format!("{}/{folder}", cur_dir.trim_end_matches('/'))
        };
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.ssh_sftp_mutate(&id, "mkdir", &target, None)?;
                    client.list_ssh_sftp(&id, &cur_dir)
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok((resolved, entries)) => {
                    view.ssh_sftp_path = resolved;
                    view.ssh_sftp_entries = entries;
                    view.ssh_mkdir_state
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                    view.toast = Some("远程目录已创建".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("新建远程目录失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn ssh_sftp_delete_action(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let cur_dir = self.ssh_sftp_path.clone();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.ssh_sftp_mutate(&id, "delete", &path, None)?;
                    client.list_ssh_sftp(&id, &cur_dir)
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((resolved, entries)) => {
                    view.ssh_sftp_path = resolved;
                    view.ssh_sftp_entries = entries;
                    view.toast = Some("已删除远程条目".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("删除远程条目失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn ssh_sftp_upload_action(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let cur_dir = self.ssh_sftp_path.clone();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择要上传到远程目录的本地文件".into()),
        });
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(local_path) = paths.into_iter().next() else {
                return;
            };
            let fname = local_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "upload.bin".into());
            let remote_path = if cur_dir == "/" {
                format!("/{fname}")
            } else {
                format!("{}/{fname}", cur_dir.trim_end_matches('/'))
            };
            let res = bg
                .spawn(async move {
                    client.ssh_sftp_upload(&id, &remote_path, &local_path)?;
                    client.list_ssh_sftp(&id, &cur_dir)
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((resolved, entries)) => {
                    view.ssh_sftp_path = resolved;
                    view.ssh_sftp_entries = entries;
                    view.toast = Some(format!("已上传 {fname} 至远程目录"));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("SFTP 上传失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn ssh_sftp_download_action(
        &mut self,
        id: String,
        remote_path: String,
        filename: String,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let dest_dir = self
            .active_workspace
            .clone()
            .or_else(|| self.default_workspace.clone())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let bytes = client.ssh_sftp_download(&id, &remote_path)?;
                    let safe_name = filename.replace(['/', '\\', ':'], "_");
                    let out_path = dest_dir.join(&safe_name);
                    std::fs::write(&out_path, &bytes)?;
                    Ok::<_, anyhow::Error>(out_path.to_string_lossy().into_owned())
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(saved) => {
                    view.toast = Some(format!("已下载至 {saved}"));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("SFTP 下载失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn select_ssh_server(&mut self, id: String, cx: &mut Context<Self>) {
        self.ssh_selected_id = Some(id.clone());
        let default_dir = self
            .ssh_servers
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.default_dir.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/".into());
        self.ssh_sftp_path = default_dir.clone();
        self.ssh_preview_text.clear();
        let Some(client) = self.kernel.clone() else {
            cx.notify();
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let hist = bg
                .spawn(async move { client.list_ssh_history(&id).unwrap_or_default() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.ssh_history = hist;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn test_ssh_server_action(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let sid = id.clone();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.test_ssh_server_checked(&id) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(Ok(srv)) => {
                    view.ssh_host_key_prompt = None;
                    view.toast = Some(format!("SSH 连接测试成功：{} ({})", srv.name, srv.host));
                    cx.notify();
                }
                Ok(Err((trusted, received))) => {
                    view.ssh_host_key_prompt = Some((sid, trusted, received));
                    view.toast = Some("检测到未信任或变更的主机指纹，请确认后信任".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("SSH 连接测试失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn trust_ssh_host_key_action(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some((id, trusted, received)) = self.ssh_host_key_prompt.take() else {
            return;
        };
        let id_retry = id.clone();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.trust_ssh_host_key(&id, trusted.as_deref(), &received)
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(_) => {
                    view.toast = Some("已信任主机指纹，正在重新测试连接…".into());
                    view.test_ssh_server_action(id_retry, cx);
                }
                Err(err) => {
                    view.toast = Some(format!("信任主机指纹失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_ssh_ai_stream(
        &mut self,
        server_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let key = format!("ssh-ai:{server_id}");
        self.ssh_tab = SshRightTab::AiLive;
        if let Some(existing) = self.web_hosts.get(&key) {
            existing.reload(cx);
            cx.notify();
            return;
        }
        let title = self
            .ssh_servers
            .iter()
            .find(|s| s.id == server_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| server_id.clone());
        let task_id = self.selected_task_id.clone().unwrap_or_default();
        match WebPluginHost::new_ssh_ai_stream(
            key.clone(),
            server_id,
            task_id,
            title,
            self.dark,
            &client,
            window,
            cx,
        ) {
            Ok(host) => {
                self.web_hosts.insert(key, host);
            }
            Err(err) => {
                self.toast = Some(format!("启动 SSH AI 实况流失败：{err}"));
            }
        }
        cx.notify();
    }

    pub fn start_ssh_sftp_rename(
        &mut self,
        path: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ssh_renaming_path = Some(path);
        self.ssh_rename_state
            .update(cx, |st, cx| st.set_value(name, window, cx));
        cx.notify();
    }

    pub fn submit_ssh_sftp_rename(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(old_path) = self.ssh_renaming_path.take() else {
            return;
        };
        let new_name = self.ssh_rename_state.read(cx).value().trim().to_owned();
        if new_name.is_empty() {
            cx.notify();
            return;
        }
        let cur_dir = self.ssh_sftp_path.clone();
        let dest = if cur_dir == "/" {
            format!("/{new_name}")
        } else {
            format!("{}/{new_name}", cur_dir.trim_end_matches('/'))
        };
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.ssh_sftp_mutate(&id, "rename", &old_path, Some(&dest))?;
                    client.list_ssh_sftp(&id, &cur_dir)
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok((resolved, entries)) => {
                    view.ssh_sftp_path = resolved;
                    view.ssh_sftp_entries = entries;
                    view.ssh_rename_state
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                    view.toast = Some("远程条目已重命名".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("重命名失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn delete_ssh_server_action(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        let id_check = id.clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.delete_ssh_server(&id)?;
                    client.list_ssh_servers()
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(list) => {
                    view.ssh_servers = list;
                    if view.ssh_selected_id.as_deref() == Some(id_check.as_str()) {
                        view.ssh_selected_id = None;
                        view.ssh_sftp_entries.clear();
                    }
                    view.toast = Some("已删除 SSH 主机".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("删除主机失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn load_ssh_sftp_dir(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg.spawn(async move { client.list_ssh_sftp(&id, &path) }).await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((resolved, entries)) => {
                    view.ssh_sftp_path = resolved;
                    view.ssh_sftp_entries = entries;
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("读取 SFTP 目录失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn preview_ssh_remote_file(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.preview_ssh_sftp(&id, &path) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(text) => {
                    view.ssh_preview_text = text;
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("预览远程文件失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_preview_web_plugin(
        &mut self,
        rel_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(base_url) = self.kernel.as_ref().map(|k| k.base_url.clone()) else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let Some((owner_id, page_id)) =
            find_preview_module(rel_path, &self.plugins_inventory.packages)
        else {
            self.toast = Some("当前文件类型未匹配到已启用的本地 Web 插件".into());
            cx.notify();
            return;
        };
        let file_url = format!(
            "/agent/tasks/{}/workspace-file?path={}",
            urlencoding::encode(&task_id),
            urlencoding::encode(rel_path),
        );
        let filename = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        let theme = if self.dark { "dark" } else { "light" };
        let key = format!("preview:{owner_id}:{page_id}");
        if let Some(host) = self.web_hosts.get(&key) {
            host.open_file(&file_url, filename, cx);
            self.preview_web_plugin_key = Some(key);
            self.preview_use_web_plugin = true;
            cx.notify();
            return;
        }
        let url = build_studio_url(
            &base_url,
            &owner_id,
            &page_id,
            Some("edit"),
            Some(&file_url),
            Some(filename),
            Some(theme),
        );
        if self.ensure_web_host(
            key.clone(),
            &owner_id,
            &page_id,
            filename.to_owned(),
            url,
            window,
            cx,
        ) {
            self.preview_web_plugin_key = Some(key);
            self.preview_use_web_plugin = true;
        }
        cx.notify();
    }

    /// Critical cross-platform HWND/NSView Z-order manager:
    /// Hides every native child WebView whenever switching tabs or opening any GPUI modal/drawer/popover.
    fn sync_webviews_visibility(&mut self, cx: &mut Context<Self>) {
        let obscured = self.settings_open
            || self.shell_setup_modal_open
            || self.workspace_modal_open
            || self.history_modal_open
            || self.memory_modal_project.is_some()
            || self.notes_modal_project.is_some()
            || self.lightbox_image.is_some()
            || self.office_file_menu_open
            || self.observer_drawer_open
            || self.perm_menu_open
            || self.model_menu_open;
        let visible_key: Option<String> = if obscured {
            None
        } else {
            match self.dock_tab {
                DockTab::Office => self.active_office_key.clone(),
                DockTab::Plugins => self.active_plugin_page_key.clone(),
                DockTab::Ssh => match self.ssh_tab {
                    SshRightTab::Terminal => self
                        .ssh_selected_id
                        .as_ref()
                        .map(|id| format!("ssh-term:{id}")),
                    SshRightTab::AiLive => self
                        .ssh_selected_id
                        .as_ref()
                        .map(|id| format!("ssh-ai:{id}")),
                    _ => None,
                },
                DockTab::Home
                    if !self.hero_phase
                        && self.right_panel_open
                        && self.right_panel_mode == RightPanelMode::Preview
                        && self.preview_use_web_plugin =>
                {
                    self.preview_web_plugin_key.clone()
                }
                _ => None,
            }
        };
        let dark = self.dark;
        for (key, host) in self.web_hosts.iter_mut() {
            host.sync_theme(dark, cx);
            let show = visible_key.as_deref() == Some(key.as_str());
            host.set_visible(show, cx);
        }
    }

    pub fn save_active_doc(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let Some(doc) = self.active_doc.clone() else {
            return;
        };
        let next_text = self.editor_state.read(cx).value().to_string();
        self.doc_status = "增量保存中…".into();
        self.doc_error = None;
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client
                        .patch_workspace_doc(
                            &task_id,
                            &doc.path,
                            &doc.version,
                            &doc.text,
                            &next_text,
                            force,
                        )
                        .map(|saved| (saved, next_text))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((saved, committed_text)) => {
                    if let Some(ref mut cur) = view.active_doc {
                        cur.version = saved.version.clone();
                        cur.bytes = saved.bytes;
                        cur.line_ending = saved.line_ending.clone();
                        cur.text = committed_text;
                    }
                    view.doc_conflict = false;
                    view.doc_error = None;
                    view.doc_status = format!(
                        "已增量保存 · {} · {}",
                        saved.line_ending.to_uppercase(),
                        saved.version.chars().take(15).collect::<String>()
                    );
                    view.toast = Some("已通过 Rust 内核增量补丁原子保存".into());
                    cx.notify();
                }
                Err(err) => {
                    let msg = err.to_string();
                    view.doc_conflict = msg.starts_with("409");
                    view.doc_error = Some(msg);
                    view.doc_status = if view.doc_conflict {
                        "版本冲突 (409)".into()
                    } else {
                        "保存失败".into()
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_blueprint_module(
        &mut self,
        ns: String,
        code: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_module_ns = Some(ns.clone());
        self.bp_status = format!("已加载纯 JS 模块：{ns}");
        self.bp_editor_state.update(cx, |st, cx| {
            st.set_highlighter("javascript", cx);
            st.set_value(code, window, cx);
        });
        cx.notify();
    }

    pub fn save_blueprint_module(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(ws) = self.active_workspace.clone() else {
            return;
        };
        let Some(ns) = self.selected_module_ns.clone() else {
            return;
        };
        let code = self.bp_editor_state.read(cx).value().to_string();
        self.bp_status = "正在 SWC 校验并落盘…".into();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.save_blueprint_module(&ws, &ns, &code)?;
                    client.get_blueprint_kg(&ws)
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(kg) => {
                    view.kg = kg;
                    view.bp_status = "SWC 校验通过，知识图谱已刷新".into();
                    view.toast = Some("纯 JS 蓝图模块已保存并同步到全局 BP SDK".into());
                    cx.notify();
                }
                Err(err) => {
                    view.bp_status = format!("SWC 校验失败：{err}");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn pick_attachments(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("选择要附加发送的文件或图片".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    for p in paths {
                        if !view.pending_attachments.contains(&p) {
                            view.pending_attachments.push(p);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn cycle_prompt_history(
        &mut self,
        older: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_history.is_empty() {
            return;
        }
        let next_idx = if older {
            match self.prompt_history_cursor {
                None => Some(self.prompt_history.len() - 1),
                Some(0) => Some(0),
                Some(i) => Some(i - 1),
            }
        } else {
            match self.prompt_history_cursor {
                None => None,
                Some(i) if i + 1 >= self.prompt_history.len() => None,
                Some(i) => Some(i + 1),
            }
        };
        self.prompt_history_cursor = next_idx;
        let next_text = next_idx
            .and_then(|i| self.prompt_history.get(i).cloned())
            .unwrap_or_default();
        self.composer_state
            .update(cx, |st, cx| st.set_value(next_text, window, cx));
        cx.notify();
    }

    /// Reads clipboard image or local file path and attaches it to pending attachments.
    /// Returns `true` if a clipboard image or file path was consumed.
    pub fn paste_clipboard_attachment(
        &mut self,
        explicit_button: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            if explicit_button {
                self.toast = Some("剪贴板为空".into());
                cx.notify();
            }
            return false;
        };
        for entry in item.entries() {
            if let gpui::ClipboardEntry::Image(img) = entry {
                let ext = match img.format {
                    gpui::ImageFormat::Png => "png",
                    gpui::ImageFormat::Jpeg => "jpg",
                    gpui::ImageFormat::Webp => "webp",
                    gpui::ImageFormat::Gif => "gif",
                    _ => "png",
                };
                let dir = std::env::temp_dir().join("quickagent-gpui-clipboard");
                let _ = std::fs::create_dir_all(&dir);
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                let path = dir.join(format!("clipboard-{ts}.{ext}"));
                if std::fs::write(&path, &img.bytes).is_ok() {
                    self.pending_attachments.push(path);
                    self.toast = Some("已从剪贴板粘贴图片附件".into());
                    cx.notify();
                    return true;
                }
            }
        }
        if explicit_button {
            if let Some(txt) = item.text() {
                let trimmed = txt.trim().trim_matches('"');
                let p = std::path::PathBuf::from(trimmed);
                if p.is_file() {
                    if !self.pending_attachments.contains(&p) {
                        self.pending_attachments.push(p);
                    }
                    self.toast = Some("已附加剪贴板中的本地文件".into());
                    cx.notify();
                    return true;
                }
            }
            self.toast = Some("剪贴板中没有图片或本地文件路径".into());
            cx.notify();
        }
        false
    }

    pub fn open_chat_attachment(
        &mut self,
        attachment_id: String,
        name: String,
        is_image: bool,
        cx: &mut Context<Self>,
    ) {
        if attachment_id.is_empty() {
            return;
        }
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.fetch_attachment_cached(&task_id, &attachment_id, &name) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(path) => {
                    if is_image || is_image_path(&path.to_string_lossy()) {
                        view.lightbox_image = Some(path);
                    } else if let Err(err) = open_path_in_os(&path) {
                        view.toast = Some(format!("已下载到 {}（打开失败：{err}）", path.display()));
                    } else {
                        view.toast = Some(format!("已打开附件：{}", path.display()));
                    }
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("加载附件失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn start_edit_note_proposal(
        &mut self,
        call_id: String,
        note: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_note_proposal = Some(call_id);
        self.note_proposal_edit_state
            .update(cx, |st, cx| st.set_value(note, window, cx));
        cx.notify();
    }

    pub fn save_edited_note_proposal(&mut self, call_id: String, cx: &mut Context<Self>) {
        let note = self
            .note_proposal_edit_state
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if note.is_empty() {
            self.toast = Some("备注内容不能为空".into());
            cx.notify();
            return;
        }
        self.accept_note_proposal(call_id, note, cx);
    }

    pub fn rewind_to_turn(&mut self, turn: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        self.confirm_rewind_turn = None;
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move { client.rewind_task(&task_id, turn) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok(prompt) => {
                    if !prompt.is_empty() {
                        view.composer_state.update(cx, |st, cx| {
                            st.set_value(prompt, window, cx);
                        });
                    }
                    if let Some(tid) = view.selected_task_id.clone() {
                        view.select_task(tid, cx);
                    }
                    view.toast = Some(format!("已回退到第 {turn} 轮并还原后续改动"));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("回退失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn accept_note_proposal(
        &mut self,
        call_id: String,
        note: String,
        cx: &mut Context<Self>,
    ) {
        self.editing_note_proposal = None;
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(ws) = self
            .active_task()
            .and_then(|t| t.workspace.clone())
            .or_else(|| self.active_workspace.clone())
        else {
            self.toast = Some("未找到当前项目工作区".into());
            cx.notify();
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.add_project_note(&ws, &note) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(_) => {
                    view.handled_note_proposals.insert(call_id, "saved".into());
                    view.toast = Some("已写入项目备注 (AGENTS.md)".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("保存备注失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn browse_workspace_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择项目源文件夹".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let path_str = dir.to_string_lossy().into_owned();
                let _ = this.update_in(cx, |view, window, cx| {
                    view.ws_modal_path_state.update(cx, |st, cx| {
                        st.set_value(path_str, window, cx);
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn refresh_full_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let (res, shell) = bg
                .spawn(async move {
                    (
                        client.get_full_settings(),
                        client.get_shell_status().unwrap_or_default(),
                    )
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.shell_status = shell;
                if let Ok(data) = res {
                    view.reasoning_effort = data.reasoning_effort.clone();
                    view.fast_mode = data.fast_mode;
                    let bash = data.bash_path.clone();
                    let pwsh = data.pwsh_path.clone();
                    let visual = if !data.visual_model.is_empty() {
                        format!("{}/{}", data.visual_provider, data.visual_model)
                    } else {
                        String::new()
                    };
                    let delegate = if !data.delegate_model.is_empty() {
                        format!("{}/{}", data.delegate_provider, data.delegate_model)
                    } else {
                        String::new()
                    };
                    let web_search = data.web_search_provider.clone();
                    let first_pid = data.providers.first().map(|p| p.id.clone());
                    view.full_settings = data;
                    view.set_bash_path_state.update(cx, |st, cx| {
                        st.set_value(bash, window, cx);
                    });
                    view.set_pwsh_path_state.update(cx, |st, cx| {
                        st.set_value(pwsh, window, cx);
                    });
                    view.set_visual_model_state.update(cx, |st, cx| {
                        st.set_value(visual, window, cx);
                    });
                    view.set_delegate_model_state.update(cx, |st, cx| {
                        st.set_value(delegate, window, cx);
                    });
                    view.set_web_search_state.update(cx, |st, cx| {
                        st.set_value(web_search, window, cx);
                    });
                    if view.settings_edit_provider_id.is_none() {
                        view.load_provider_into_editor(first_pid, window, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn load_provider_into_editor(
        &mut self,
        provider_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_edit_provider_id = provider_id.clone();
        let found = provider_id
            .as_deref()
            .and_then(|id| self.full_settings.providers.iter().find(|p| p.id == id))
            .cloned();
        let (id, url, models) = match found {
            Some(p) => (p.id, p.url, p.models.join(", ")),
            None => (String::new(), String::new(), String::new()),
        };
        self.set_prov_id_state
            .update(cx, |st, cx| st.set_value(id, window, cx));
        self.set_prov_url_state
            .update(cx, |st, cx| st.set_value(url, window, cx));
        self.set_prov_key_state
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.set_prov_models_state
            .update(cx, |st, cx| st.set_value(models, window, cx));
        cx.notify();
    }

    pub fn discover_provider_models_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let id = self.set_prov_id_state.read(cx).value().trim().to_owned();
        let url = self.set_prov_url_state.read(cx).value().trim().to_owned();
        let key = self.set_prov_key_state.read(cx).value().trim().to_owned();
        if url.is_empty() {
            self.toast = Some("请先填写 Base URL".into());
            cx.notify();
            return;
        }
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.discover_provider_models(
                        if id.is_empty() { "custom" } else { &id },
                        &url,
                        (!key.is_empty()).then_some(key.as_str()),
                    )
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok(models) => {
                    let count = models.len();
                    view.set_prov_models_state.update(cx, |st, cx| {
                        st.set_value(models.join(", "), window, cx);
                    });
                    view.toast = Some(format!("已自动发现 {count} 个模型"));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("自动发现模型失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn save_provider_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let id = self.set_prov_id_state.read(cx).value().trim().to_owned();
        let url = self.set_prov_url_state.read(cx).value().trim().to_owned();
        let key = self.set_prov_key_state.read(cx).value().trim().to_owned();
        let models_raw = self.set_prov_models_state.read(cx).value().to_string();
        if id.is_empty() || url.is_empty() {
            self.toast = Some("请填写提供商 ID 与 Base URL".into());
            cx.notify();
            return;
        }
        let models: Vec<String> = models_raw
            .split([',', '\n', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let mut providers_val = self
            .full_settings
            .raw
            .get("providers")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut updated = false;
        for entry in providers_val.iter_mut() {
            if entry["id"].as_str() == Some(id.as_str()) {
                entry["url"] = json!(url);
                entry["models"] = json!(models);
                if !key.is_empty() {
                    entry["api_key"] = json!(key);
                }
                updated = true;
                break;
            }
        }
        if !updated {
            let mut new_p = json!({
                "id": id,
                "display_name": id,
                "url": url,
                "api_type": "openai_compatible",
                "models": models,
                "model_capabilities": {},
            });
            if !key.is_empty() {
                new_p["api_key"] = json!(key);
            }
            providers_val.push(new_p);
        }
        let payload = self.build_save_settings_payload(providers_val, cx);
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let full = client.save_full_settings(&payload)?;
                    let summary = client.get_settings().unwrap_or_default();
                    Ok::<_, anyhow::Error>((full, summary))
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| match res {
                Ok((full, summary)) => {
                    view.full_settings = full;
                    view.settings = summary;
                    view.set_prov_key_state
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                    view.toast = Some("提供商配置已保存到内核".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("保存提供商失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn save_shell_and_reasoning_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let providers_val = self
            .full_settings
            .raw
            .get("providers")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let payload = self.build_save_settings_payload(providers_val, cx);
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = bg
                .spawn(async move { client.save_full_settings(&payload) })
                .await;
            let _ = this.update_in(cx, |view, _, cx| match res {
                Ok(full) => {
                    view.full_settings = full;
                    view.toast = Some("推理与 Shell 配置已保存到内核".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("保存配置失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn build_save_settings_payload(
        &self,
        providers: Vec<serde_json::Value>,
        cx: &Context<Self>,
    ) -> serde_json::Value {
        let bash = self.set_bash_path_state.read(cx).value().trim().to_owned();
        let pwsh = self.set_pwsh_path_state.read(cx).value().trim().to_owned();
        let mut payload = json!({
            "revision": self.full_settings.revision,
            "providers": providers,
            "orchestrator_provider": if self.settings.orchestrator_provider.is_empty() { serde_json::Value::Null } else { json!(self.settings.orchestrator_provider) },
            "orchestrator_model": if self.settings.orchestrator_model.is_empty() { serde_json::Value::Null } else { json!(self.settings.orchestrator_model) },
            "reasoning_effort": self.reasoning_effort,
            "fast_mode": self.fast_mode,
        });
        if !bash.is_empty() {
            payload["bash_path"] = json!(bash);
        }
        if !pwsh.is_empty() {
            payload["pwsh_path"] = json!(pwsh);
        }
        let web_search = self.set_web_search_state.read(cx).value().trim().to_owned();
        if !web_search.is_empty() {
            payload["web_search_provider"] = json!(web_search);
        }
        let visual = self.set_visual_model_state.read(cx).value().trim().to_owned();
        if let Some((prov, model)) = visual.split_once('/') {
            payload["visual_tool"] = json!({ "provider": prov.trim(), "model": model.trim() });
        }
        let delegate = self.set_delegate_model_state.read(cx).value().trim().to_owned();
        if let Some((prov, model)) = delegate.split_once('/') {
            payload["delegate_agent"] = json!({ "provider": prov.trim(), "model": model.trim() });
        }
        payload
    }

    pub fn probe_active_model_image(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let rev = self.full_settings.revision.clone();
        let prov = self.settings.orchestrator_provider.clone();
        let model = self.settings.orchestrator_model.clone();
        if prov.is_empty() || model.is_empty() {
            self.toast = Some("请先选择默认模型".into());
            cx.notify();
            return;
        }
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.probe_image_capability(&rev, &prov, &model) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(msg) => {
                    view.toast = Some(msg);
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("探测视觉能力失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn update_composer_autocomplete(&mut self, cx: &mut Context<Self>) {
        let text = self.composer_state.read(cx).value().to_string();
        let last_tok = text.split_whitespace().last().unwrap_or("");
        if let Some(q) = last_tok.strip_prefix('/') {
            if self.slash_commands.is_empty()
                && let Some(client) = self.kernel.clone()
            {
                let bg = cx.background_executor().clone();
                let q_owned = q.to_lowercase();
                cx.spawn(async move |this, cx| {
                    let cmds = bg
                        .spawn(async move { client.list_slash_commands().unwrap_or_default() })
                        .await;
                    let _ = this.update(cx, |view, cx| {
                        view.slash_commands = cmds;
                        view.composer_suggestions = view
                            .slash_commands
                            .iter()
                            .filter(|(n, _)| q_owned.is_empty() || n.to_lowercase().contains(&q_owned))
                            .take(10)
                            .map(|(n, d)| (format!("/{n}"), d.clone(), format!("/{n} ")))
                            .collect();
                        cx.notify();
                    });
                })
                .detach();
            } else {
                let ql = q.to_lowercase();
                self.composer_suggestions = self
                    .slash_commands
                    .iter()
                    .filter(|(n, _)| ql.is_empty() || n.to_lowercase().contains(&ql))
                    .take(10)
                    .map(|(n, d)| (format!("/{n}"), d.clone(), format!("/{n} ")))
                    .collect();
            }
            return;
        }
        if let Some(q) = last_tok.strip_prefix('@') {
            if let Some(client) = self.kernel.clone() {
                let query = q.to_owned();
                let bg = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let files = bg
                        .spawn(async move { client.search_workspace_files(&query).unwrap_or_default() })
                        .await;
                    let _ = this.update(cx, |view, cx| {
                        view.composer_suggestions = files
                            .into_iter()
                            .take(10)
                            .map(|f| {
                                let ins = if f.contains(' ') {
                                    format!("@\"{f}\" ")
                                } else {
                                    format!("@{f} ")
                                };
                                (f, "工作区文件".into(), ins)
                            })
                            .collect();
                        cx.notify();
                    });
                })
                .detach();
            }
            return;
        }
        self.composer_suggestions.clear();
    }

    pub fn apply_composer_suggestion(
        &mut self,
        insert: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = self.composer_state.read(cx).value().to_string();
        let next = if let Some(idx) = cur.rfind(|c: char| c.is_whitespace()) {
            format!("{}{insert}", &cur[..=idx])
        } else {
            insert.to_owned()
        };
        self.composer_suggestions.clear();
        self.composer_state.update(cx, |st, cx| {
            st.set_value(next, window, cx);
        });
        cx.notify();
    }

    pub fn open_visual_artifact_lightbox(
        &mut self,
        task_id: String,
        artifact_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.fetch_visual_artifact_cached(&task_id, &artifact_id) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(path) => {
                    view.lightbox_image = Some(path);
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("加载视觉截图失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn start_rename_session(
        &mut self,
        task_id: String,
        current_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.renaming_project_path = None;
        self.renaming_task_id = Some(task_id);
        self.rename_input_state
            .update(cx, |st, cx| st.set_value(current_title, window, cx));
        cx.notify();
    }

    pub fn submit_rename_session(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(tid) = self.renaming_task_id.take() else {
            return;
        };
        let title = self.rename_input_state.read(cx).value().trim().to_owned();
        if title.is_empty() {
            cx.notify();
            return;
        }
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.update_session(&tid, json!({ "title": title }))?;
                    client.list_tasks(120)
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(tasks) => {
                    view.tasks = tasks;
                    view.toast = Some("会话标题已更新".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("重命名失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn start_rename_project(
        &mut self,
        path: String,
        current_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.renaming_task_id = None;
        self.renaming_project_path = Some(path);
        self.rename_input_state
            .update(cx, |st, cx| st.set_value(current_title, window, cx));
        cx.notify();
    }

    pub fn submit_rename_project(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(path) = self.renaming_project_path.take() else {
            return;
        };
        let title = self.rename_input_state.read(cx).value().trim().to_owned();
        if title.is_empty() {
            cx.notify();
            return;
        }
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.rename_project(&path, &title)?;
                    client.list_projects()
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(projs) => {
                    view.projects = projs;
                    view.toast = Some("项目名称已更新".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("重命名项目失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn remove_project_action(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.remove_project(&path)?;
                    client.list_projects()
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(projs) => {
                    view.projects = projs;
                    view.toast = Some("已从工作区列表移除该项目".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("移除项目失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_history_modal(&mut self, cx: &mut Context<Self>) {
        self.history_modal_open = true;
        self.history_date_filter = None;
        self.history_month = None;
        self.refresh_history_search(cx);
        cx.notify();
    }

    pub fn shift_history_month(&mut self, delta: i32, cx: &mut Context<Self>) {
        let base = self
            .history_month
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                (!self.history_calendar.month.is_empty())
                    .then_some(self.history_calendar.month.as_str())
            })
            .unwrap_or("2026-11");
        self.history_month = Some(shift_calendar_month(base, delta));
        self.refresh_history_search(cx);
    }

    fn scroll_to_event_seq(&mut self, seq: i64) {
        if let Some(idx) = find_transcript_block_index_for_seq(&self.events, seq) {
            self.chat_scroll_handle.scroll_to_item(idx);
        }
    }

    pub fn jump_to_history_message(
        &mut self,
        task_id: String,
        seq: i64,
        cx: &mut Context<Self>,
    ) {
        self.history_modal_open = false;
        self.dock_tab = DockTab::Home;
        self.conversation_tab = ConversationTab::Chat;
        if seq > 0 {
            self.highlighted_event_seq = Some(seq);
            let same_task = self.selected_task_id.as_deref() == Some(task_id.as_str())
                && !self.events.is_empty();
            if same_task {
                self.pending_scroll_seq = None;
                self.scroll_to_event_seq(seq);
            } else {
                self.pending_scroll_seq = Some(seq);
                self.open_task_from_sidebar(task_id, cx);
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(3500))
                    .await;
                let _ = this.update(cx, |view, cx| {
                    if view.highlighted_event_seq == Some(seq) {
                        view.highlighted_event_seq = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            self.open_task_from_sidebar(task_id, cx);
        }
        cx.notify();
    }

    pub fn refresh_history_search(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let task_id = match self.history_scope {
            HistoryScope::Session => self.selected_task_id.clone(),
            HistoryScope::All => None,
        };
        let q = self.history_search_state.read(cx).value().to_string();
        let tab = self.history_tab;
        let date = self.history_date_filter.clone();
        let month = self.history_month.clone();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    match tab {
                        HistoryTab::All => (
                            client
                                .search_history_messages(task_id.as_deref(), &q, date.as_deref())
                                .unwrap_or_default(),
                            Vec::new(),
                            HistoryCalendarData::default(),
                        ),
                        HistoryTab::Images => (
                            Vec::new(),
                            client
                                .search_history_media(task_id.as_deref(), "images", &q)
                                .unwrap_or_default(),
                            HistoryCalendarData::default(),
                        ),
                        HistoryTab::Files => (
                            Vec::new(),
                            client
                                .search_history_media(task_id.as_deref(), "files", &q)
                                .unwrap_or_default(),
                            HistoryCalendarData::default(),
                        ),
                        HistoryTab::Dates => (
                            Vec::new(),
                            Vec::new(),
                            client
                                .get_history_dates(task_id.as_deref(), month.as_deref())
                                .unwrap_or_default(),
                        ),
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match tab {
                    HistoryTab::All => view.history_messages = res.0,
                    HistoryTab::Images | HistoryTab::Files => view.history_media = res.1,
                    HistoryTab::Dates => {
                        if view.history_month.is_none() && !res.2.month.is_empty() {
                            view.history_month = Some(res.2.month.clone());
                        }
                        view.history_calendar = res.2;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_memory_modal(&mut self, path: String, title: String, cx: &mut Context<Self>) {
        self.memory_modal_project = Some((path.clone(), title));
        self.editing_memory = None;
        let Some(client) = self.kernel.clone() else {
            cx.notify();
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let items = bg
                .spawn(async move { client.list_memories(&path).unwrap_or_default() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.memories = items;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_editing_memory(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some((ws, _)) = self.memory_modal_project.clone() else {
            return;
        };
        let Some((kind, id)) = self.editing_memory.clone() else {
            return;
        };
        let text = self.memory_edit_state.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.update_memory(&ws, &kind, id, &text) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(items) => {
                    view.memories = items;
                    view.editing_memory = None;
                    view.toast = Some("已更新项目记忆".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("更新记忆失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn forget_memory_item(&mut self, kind: String, id: i64, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some((ws, _)) = self.memory_modal_project.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.forget_memory(&ws, &kind, id) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(items) => {
                    view.memories = items;
                    view.toast = Some("已删除该条记忆".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("删除记忆失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_notes_modal(
        &mut self,
        path: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.notes_modal_project = Some((path.clone(), title));
        let Some(client) = self.kernel.clone() else {
            cx.notify();
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let content = bg
                .spawn(async move { client.get_project_notes(&path).unwrap_or_default() })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.notes_editor_state.update(cx, |st, cx| {
                    st.set_value(content, window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_project_notes_modal(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some((ws, _)) = self.notes_modal_project.clone() else {
            return;
        };
        let content = self.notes_editor_state.read(cx).value().to_string();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.save_project_notes(&ws, &content) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(_) => {
                    view.notes_modal_project = None;
                    view.toast = Some("已保存项目备注 (AGENTS.md)".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("保存项目备注失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn submit_prompt(
        &mut self,
        override_text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sending {
            return;
        }
        let text = override_text
            .unwrap_or_else(|| self.composer_state.read(cx).value().to_string())
            .trim()
            .to_owned();
        let attachments = std::mem::take(&mut self.pending_attachments);
        if text.is_empty() && attachments.is_empty() {
            return;
        }
        if !text.is_empty() && self.prompt_history.last().map(String::as_str) != Some(text.as_str())
        {
            self.prompt_history.push(text.clone());
            if self.prompt_history.len() > 50 {
                self.prompt_history.remove(0);
            }
        }
        self.prompt_history_cursor = None;
        let Some(client) = self.kernel.clone() else {
            self.pending_attachments = attachments;
            return;
        };
        let existing_task = if self.hero_phase {
            None
        } else {
            self.selected_task_id.clone()
        };
        let ws = self.active_workspace.clone();
        let kind = match self.sidebar_mode {
            SidebarMode::Code => "code",
            SidebarMode::Chat => "chat",
        };
        let perm = self.permission_mode.as_api_str().to_owned();
        let effort = self.reasoning_effort.clone();
        let fast = self.fast_mode;
        let prev_last_seq = self.events.last().map(|e| e.seq).unwrap_or(-1);
        self.sending = true;
        self.perm_menu_open = false;
        self.model_menu_open = false;
        self.composer_state.update(cx, |st, cx| {
            st.set_value(String::new(), window, cx);
        });
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let task_id = match existing_task {
                        Some(id) => id,
                        None => client.create_session(ws.as_deref(), kind)?,
                    };
                    let mut content = Vec::new();
                    for path in &attachments {
                        let receipt = client.upload_attachment_binary(&task_id, path)?;
                        content.push(json!({ "type": "file", "receiptId": receipt }));
                    }
                    client.send_prompt(
                        &task_id,
                        &text,
                        &perm,
                        content,
                        (!effort.is_empty()).then_some(effort.as_str()),
                        fast,
                    )?;
                    let tasks = client.list_tasks(120).unwrap_or_default();
                    Ok::<_, anyhow::Error>((task_id, tasks))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.sending = false;
                match res {
                    Ok((id, tasks)) => {
                        view.tasks = tasks;
                        view.hero_phase = false;
                        let same = view.selected_task_id.as_deref() == Some(id.as_str());
                        view.selected_task_id = Some(id.clone());
                        if same {
                            view.start_sse_for_task(id, prev_last_seq, cx);
                        } else {
                            view.select_task(id, cx);
                        }
                    }
                    Err(err) => {
                        view.toast = Some(format!("发送失败：{err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn cancel_active_task(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let _ = bg.spawn(async move { client.cancel_task(&task_id) }).await;
            let _ = this.update(cx, |view, cx| {
                view.toast = Some("已向 Rust 内核发出停止指令".into());
                cx.notify();
            });
        })
        .detach();
    }

    pub fn interject_from_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer_state.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.composer_state
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.apply_observer_interject(text, window, cx);
    }

    pub fn submit_approval(
        &mut self,
        call_id: String,
        decision: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        self.submitted_approvals.insert(call_id.clone());
        cx.notify();
        let bg = cx.background_executor().clone();
        let cid = call_id.clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.decide_approval(&task_id, &cid, decision) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(()) => {
                    view.toast = Some(if decision == "deny" {
                        "已拒绝该操作".into()
                    } else {
                        "已发送授权决策，内核继续执行".into()
                    });
                    cx.notify();
                }
                Err(err) => {
                    view.submitted_approvals.remove(&call_id);
                    view.toast = Some(format!("审批提交失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_pin_session(&mut self, task_id: String, pinned: bool, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.update_session(&task_id, json!({ "pinned": pinned }))?;
                    client.list_tasks(120)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(tasks) = res {
                    view.tasks = tasks;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_archive_session(
        &mut self,
        task_id: String,
        archived: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.update_session(&task_id, json!({ "archived": archived }))?;
                    client.list_tasks(120)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(tasks) = res {
                    view.tasks = tasks;
                    view.toast = Some(if archived {
                        "会话已归档".into()
                    } else {
                        "已取消归档".into()
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn delete_session_confirmed(&mut self, task_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        self.confirm_delete_task = None;
        let bg = cx.background_executor().clone();
        let tid_del = task_id.clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.delete_session(&tid_del)?;
                    client.list_tasks(120)
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(tasks) => {
                    view.tasks = tasks;
                    if view.selected_task_id.as_deref() == Some(task_id.as_str()) {
                        view.start_new_hero_session(cx);
                    }
                    view.toast = Some("会话已删除".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("删除失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_observer_flag(
        &mut self,
        key: &'static str,
        next_val: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.patch_observer_config(json!({ key: next_val })) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(cfg) = res {
                    view.observer_state.config = cfg;
                    view.toast = Some("观察者内核配置已持久化至 SQLite".into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn trigger_observer(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.trigger_observer_inspect(&task_id, kind) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(obs_id) => {
                    view.observer_state.link.observer_task_id = Some(obs_id);
                    view.toast = Some("Rust 内核已唤醒只读观察者".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("唤醒观察者失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn submit_observer_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.observer_chat_state.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        self.observer_chat_state.update(cx, |st, cx| {
            st.set_value(String::new(), window, cx);
        });
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.send_observer_chat(&task_id, &text) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(obs_id) => {
                    view.observer_state.link.observer_task_id = Some(obs_id);
                    view.toast = Some("已发送问题给只读观察者".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("观察者对话失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn dismiss_observer_suggestion(&mut self, suggestion_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        if !self
            .observer_state
            .link
            .dismissed_suggestion_ids
            .contains(&suggestion_id)
        {
            self.observer_state
                .link
                .dismissed_suggestion_ids
                .push(suggestion_id.clone());
        }
        cx.notify();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.dismiss_observer_suggestion(&task_id, &suggestion_id) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(link) = res {
                    view.observer_state.link = link;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn reset_observer_session(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.reset_observer_session(&task_id) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(()) => {
                    view.observer_state.link = Default::default();
                    view.observer_events.clear();
                    view.toast = Some("观察者会话绑定已重置".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("重置失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn apply_observer_interject(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let running = self.active_task().is_some_and(|t| t.is_running());
        if let Some(sug_id) = self
            .observer_state
            .link
            .latest_suggestion
            .as_ref()
            .map(|s| s.id.clone())
        {
            self.dismiss_observer_suggestion(sug_id, cx);
        }
        if !running {
            self.submit_prompt(Some(text), window, cx);
            return;
        }
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.interject_task(&task_id, &text) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(()) => {
                    view.toast = Some("已确认并插嘴到主会话".into());
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("插嘴失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_change_diff(&mut self, turn: usize, path: String, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { client.get_change_diff(&task_id, turn, &path) })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(diff) => {
                    view.active_diff = Some(diff);
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("加载 Diff 失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn undo_turn_changes(&mut self, turn: usize, cx: &mut Context<Self>) {
        let Some(client) = self.kernel.clone() else {
            return;
        };
        let Some(task_id) = self.selected_task_id.clone() else {
            return;
        };
        self.confirm_undo_turn = None;
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    client.undo_turn_changes(&task_id, turn)?;
                    let events = client.get_task_events(&task_id).unwrap_or_default();
                    Ok::<_, anyhow::Error>(events)
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok(events) => {
                    view.events = events;
                    view.active_diff = None;
                    view.toast = Some(format!("已撤销第 {turn} 轮文件变更"));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("撤销变更失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn submit_add_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.ws_modal_path_state.read(cx).value().trim().to_owned();
        if path.is_empty() {
            self.toast = Some("请输入文件夹路径".into());
            cx.notify();
            return;
        }
        let title = self.ws_modal_name_state.read(cx).value().trim().to_owned();
        let Some(client) = self.kernel.clone() else {
            return;
        };
        self.workspace_modal_open = false;
        self.ws_modal_name_state
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.ws_modal_path_state
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    let added = client.add_project(
                        &path,
                        if title.is_empty() {
                            None
                        } else {
                            Some(title.as_str())
                        },
                    )?;
                    let projects = client.list_projects().unwrap_or_default();
                    Ok::<_, anyhow::Error>((added, projects))
                })
                .await;
            let _ = this.update(cx, |view, cx| match res {
                Ok((added, projects)) => {
                    view.projects = projects;
                    view.active_workspace = Some(added.path);
                    view.toast = Some(format!("已添加项目：{}", added.title));
                    cx.notify();
                }
                Err(err) => {
                    view.toast = Some(format!("添加项目失败：{err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dark = !self.dark;
        Theme::change(
            if self.dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            Some(window),
            cx,
        );
        let p = QuickPalette::for_mode(self.dark);
        Theme::global_mut(cx).colors.link = p.file_link;
        Theme::global_mut(cx).colors.link_hover = p.file_link;
        cx.notify();
    }

    pub fn active_task(&self) -> Option<&TaskItem> {
        let id = self.selected_task_id.as_deref()?;
        self.tasks.iter().find(|t| t.task_id == id)
    }

    fn render_conversation_body(
        &self,
        p: QuickPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(p.bg_main)
            .child(match self.conversation_tab {
                ConversationTab::Chat => render_chat_view(self, p, window, cx).into_any_element(),
                ConversationTab::Flow => render_flow_view(self, p, cx).into_any_element(),
            })
            .when_some(
                if self.conversation_tab == ConversationTab::Chat {
                    render_plan_progress_dock(self, p, cx)
                } else {
                    None
                },
                |el, plan_dock| el.child(plan_dock),
            )
            .child(render_codex_composer(self, p, false, cx))
    }
}

impl Render for QuickAgentApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_webviews_visibility(cx);
        let p = QuickPalette::for_mode(self.dark);
        let is_home = self.dock_tab == DockTab::Home;
        let show_sidebar = is_home && !self.sidebar_collapsed;
        let show_right_panel = is_home && !self.hero_phase && self.right_panel_open;
        let show_obs_popup = self.observer_state.config.enabled
            && !self.observer_drawer_open
            && has_unhandled_suggestion(self);

        div()
            .size_full()
            .flex()
            .bg(p.bg_main)
            .text_color(p.text_primary)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let Some((target, start_x, start_w)) = this.dragging else {
                    return;
                };
                let dx = f32::from(ev.position.x) - start_x;
                match target {
                    DragTarget::Sidebar => {
                        this.sidebar_width = (start_w + dx).clamp(200., 420.);
                    }
                    DragTarget::RightPanel => {
                        this.right_panel_width = (start_w - dx).clamp(300., 960.);
                    }
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.dragging.is_some() {
                        this.dragging = None;
                        cx.notify();
                    }
                }),
            )
            // 1. Fixed 48px CodexDock
            .child(render_codex_dock(self, p, cx))
            // 2. Collapsible & resizable CodexSidebar (only on Home, 1:1 with App.tsx)
            .when(show_sidebar, |el| {
                el.child(render_codex_sidebar(self, p, cx)).child(
                    div()
                        .id("sidebar-drag-handle")
                        .w(px(5.))
                        .h_full()
                        .flex_none()
                        .ml(px(-2.))
                        .mr(px(-3.))
                        .cursor_col_resize()
                        .hover(move |s| s.bg(p.accent_border))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _, _| {
                                this.dragging = Some((
                                    DragTarget::Sidebar,
                                    f32::from(ev.position.x),
                                    this.sidebar_width,
                                ));
                            }),
                        ),
                )
            })
            // 3. Center Main Column
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .relative()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(match self.dock_tab {
                        DockTab::Home if self.hero_phase => {
                            render_hero_page(self, p, cx).into_any_element()
                        }
                        DockTab::Home => div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .relative()
                            .flex()
                            .flex_col()
                            .child(render_codex_header(self, p, cx))
                            .child(self.render_conversation_body(p, window, cx))
                            .child(render_observer_pill(self, p, cx))
                            .when(show_obs_popup, |el| {
                                el.child(render_observer_popup(self, p, cx))
                            })
                            .when(self.observer_drawer_open, |el| {
                                el.child(render_observer_drawer(self, p, window, cx))
                            })
                            .into_any_element(),
                        DockTab::Skills => render_skills_workbench(self, p, cx).into_any_element(),
                        DockTab::Git => render_git_workbench(self, p, cx).into_any_element(),
                        DockTab::Ssh => render_ssh_workbench(self, p, cx).into_any_element(),
                        DockTab::Office => render_office_studio(self, p, cx).into_any_element(),
                        DockTab::Plugins => {
                            render_plugins_workbench(self, p, cx).into_any_element()
                        }
                        DockTab::DailyReport => {
                            render_daily_report_workbench(self, p, cx).into_any_element()
                        }
                    }),
            )
            // 4. Right Inspector Panel (strictly 2 modes: 预览 | 变更, default closed, drag-resizable)
            .when(show_right_panel, |el| {
                el.child(
                    div()
                        .id("right-panel-drag-handle")
                        .w(px(5.))
                        .h_full()
                        .flex_none()
                        .ml(px(-3.))
                        .mr(px(-2.))
                        .cursor_col_resize()
                        .hover(move |s| s.bg(p.accent_border))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _, _| {
                                this.dragging = Some((
                                    DragTarget::RightPanel,
                                    f32::from(ev.position.x),
                                    this.right_panel_width,
                                ));
                            }),
                        ),
                )
                .child(render_codex_right_panel(self, p, cx))
            })
            // 4b. Companion CodeChatDock on non-Home workbenches (`CodeChatDock.tsx` + `BlueprintAgentDock.tsx`)
            .when(!is_home && self.code_chat_dock_open, |el| {
                el.child(render_code_chat_dock(self, p, cx))
            })
            .when(self.settings_open, |el| {
                el.child(render_settings_modal(self, p, cx))
            })
            .when(self.shell_setup_modal_open, |el| {
                el.child(render_shell_setup_modal(self, p, cx))
            })
            .when(self.workspace_modal_open, |el| {
                el.child(render_workspace_modal(self, p, cx))
            })
            .when(self.history_modal_open, |el| {
                el.child(render_history_modal(self, p, cx))
            })
            .when(self.memory_modal_project.is_some(), |el| {
                el.child(render_memory_modal(self, p, cx))
            })
            .when(self.notes_modal_project.is_some(), |el| {
                el.child(render_notes_modal(self, p, cx))
            })
            .when_some(self.lightbox_image.clone(), |el, path| {
                el.child(render_image_lightbox(path, p, cx))
            })
            .when_some(self.toast.clone(), |el, msg| {
                el.child(
                    div()
                        .id("gpui-toast")
                        .absolute()
                        .bottom(px(16.))
                        .right(px(16.))
                        .px(px(12.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .bg(p.brand)
                        .text_color(gpui::white())
                        .text_size(px(12.))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toast = None;
                            cx.notify();
                        }))
                        .child(msg),
                )
            })
    }
}
