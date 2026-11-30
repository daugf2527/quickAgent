mod font_engine;
mod icons;
mod kernel;
mod markdown_view;
mod state;
mod text_cache;
mod theme;
mod tool_format;
mod views;
mod widgets;

use icons::{BrandWatermarkCrop, brand_watermark};
use iced::keyboard::{self, Key, key::Named};
use iced::mouse;
use iced::widget::{
    container, mouse_area, operation, row, scrollable, space, stack, text_editor,
};
use iced::{
    Alignment, Color, Element, Event, Length, Padding, Size, Subscription, Task, Theme, clipboard,
    event, time, window,
};
use kernel::*;
use serde_json::json;
use state::*;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use text_cache::MacTextCache;
use theme::{DEFAULT_RIGHT_PANEL_WIDTH, DEFAULT_SIDEBAR_WIDTH, PaperTone, flat_surface};
use views::ui_font;

fn main() -> iced::Result {
    #[cfg(target_os = "linux")]
    icons::ensure_linux_desktop_icon();

    let mut win_settings = window::Settings {
        size: Size::new(1420.0, 880.0),
        position: window::Position::Centered,
        icon: icons::app_window_icon(),
        ..Default::default()
    };
    #[cfg(target_os = "linux")]
    {
        win_settings.platform_specific.application_id = "com.grow.agent".to_string();
    }

    iced::application(QuickAgentApp::boot, QuickAgentApp::update, QuickAgentApp::view)
        .title("QuickAgent")
        .theme(QuickAgentApp::theme)
        .subscription(QuickAgentApp::subscription)
        .antialiasing(true)
        .window(win_settings)
        .default_font(ui_font())
        .run()
}

struct QuickAgentApp {
    state: AppRuntime,
    text_cache: MacTextCache,
}

impl QuickAgentApp {
    fn boot() -> (Self, Task<Message>) {
        let prefs = load_ui_prefs();
        let tone = match prefs.theme_choice.as_str() {
            "paper" => PaperTone::WarmCotton,
            "dark" => PaperTone::FlatInk,
            _ if prefs.dark => PaperTone::FlatInk,
            _ => PaperTone::PureWhite,
        };
        let scale_factor = 1.0;

        let state = AppRuntime {
            client: None,
            connect_error: None,
            server_info: None,
            settings_summary: None,
            full_settings: None,
            settings_draft: SettingsDraftState::default(),
            shell_status: None,
            shell_setup: ShellSetupUiState::default(),
            plugins_inventory: None,
            studio_catalog: build_studio_catalog(&[]),
            office_recents: Vec::new(),

            scale_factor,
            window_width: 1420.0,
            window_height: 880.0,
            sidebar_width: prefs.sidebar_width.clamp(190.0, 440.0),
            right_panel_width: prefs.right_panel_width.clamp(240.0, 620.0),
            resizing_side: None,
            hovered_resizer: None,
            last_light_tone: if tone.is_dark() {
                PaperTone::PureWhite
            } else {
                tone
            },
            tone,
            art_intensity: ArtIntensity::Balanced,
            stamp_layout: StampLayout::DiagonalCorners,
            veined_logo: true,

            active_dock: ActiveDock::Home,
            chat_sub_view: ChatSubView::Transcript,
            right_open: false,
            inspector_tab: InspectorTab::Changes,
            active_modal: None,
            settings_tab: SettingsTab::General,
            confirm_dialog: None,
            rename_dialog: None,
            toasts: Vec::new(),
            next_toast_id: 1,

            sidebar_mode: SidebarMode::Code,
            sidebar_collapsed: prefs.sidebar_collapsed,
            sidebar_search_open: false,
            hovered_sidebar_row: None,
            open_row_menu: None,
            projects: Vec::new(),
            tasks: Vec::new(),
            collapsed_projects: HashSet::new(),
            sidebar_search: String::new(),
            search_snippets: HashMap::new(),
            show_archived: false,
            selected_workspace: prefs.active_workspace,
            new_project_path: String::new(),
            new_project_title: String::new(),

            active_task_id: None,
            hero_mode: true,
            loading_task: false,
            events: Vec::new(),
            events_fingerprint: (0, -1),
            transcript_blocks: Vec::new(),
            cached_changes: Vec::new(),
            cached_approvals: Vec::new(),
            cached_plan: Vec::new(),
            cached_notes: Vec::new(),
            cached_context: None,
            dismissed_notes: HashSet::new(),
            expanded_tools: HashSet::new(),
            expanded_reasoning: HashSet::new(),
            plan_expanded: None,
            visible_limit: 40,
            chat_scroll_content_h: 0.0,
            pending_scroll_anchor: None,
            chat_scrolled_away: false,

            select_mode: false,
            select_editor: text_editor::Content::new(),

            draft: String::new(),
            session_drafts: HashMap::new(),
            queued_prompts: Vec::new(),
            composer_attachments: Vec::new(),
            permission_mode: "ask".into(),
            reasoning_effort: "high".into(),
            model_menu_open: false,
            perm_menu_open: false,
            risk_confirm_open: false,
            risk_acknowledged: false,
            slash_commands: Vec::new(),
            file_suggestions: Vec::new(),
            sending: false,

            selected_diff_path: String::new(),
            active_diff: None,
            workspace_files: Vec::new(),
            preview_doc: None,
            preview_markdown_mode: false,

            workbench_mode: WorkbenchMode::Blueprint,
            skill_wb: SkillWorkbenchState::default(),
            flow: FlowUiState::default(),
            observer: ObserverUiState::default(),
            code_chat: CodeChatDockState::default(),
            blueprint: BlueprintUiState {
                zoom: 1.0,
                ..BlueprintUiState::default()
            },
            git: GitUiState::default(),
            daily: DailyReportUiState::default(),
            ssh: SshUiState {
                new_port: "22".into(),
                new_user: "root".into(),
                sftp_dir: "/".into(),
                ..SshUiState::default()
            },
            skill_install_path: String::new(),
            active_plugin_page: None,
            history_query: String::new(),
            history_tab: HistoryTab::All,
            history_scope: HistoryScope::All,
            history_messages: Vec::new(),
            history_media: Vec::new(),
            history_calendar: HistoryCalendarData::default(),
            history_month: String::new(),
            history_selected_date: None,
            lightbox: None,
        };

        let text_cache = MacTextCache::new(tone, scale_factor);

        let sync_dpi = window::oldest()
            .and_then(window::scale_factor)
            .map(Message::WindowRescaled);

        let sync_size = window::oldest()
            .and_then(window::size)
            .map(|s| Message::WindowResized(s.width, s.height));

        let connect = Task::perform(
            async {
                tokio::task::spawn_blocking(|| KernelClient::connect_or_spawn().map(Arc::new))
                    .await
                    .map_err(|e| format!("spawn_blocking: {e}"))
                    .and_then(|r| r.map_err(|e| format!("{e:#}")))
            },
            Message::KernelConnected,
        );

        (
            Self { state, text_cache },
            Task::batch([sync_dpi, sync_size, connect]),
        )
    }

    fn theme(&self) -> Theme {
        self.state.tone.iced_theme()
    }

    fn subscription(&self) -> Subscription<Message> {
        let win_and_keys = event::listen_with(|ev, _status, _id| match ev {
            Event::Window(window::Event::Rescaled(scale)) => Some(Message::WindowRescaled(scale)),
            Event::Window(window::Event::Resized(size)) => {
                Some(Message::WindowResized(size.width, size.height))
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => match key {
                Key::Named(Named::Escape) => Some(Message::KeyShortcut(ShortcutKey::Escape)),
                Key::Character(ref c) if modifiers.command() && c.eq_ignore_ascii_case("k") => {
                    Some(Message::KeyShortcut(ShortcutKey::FocusSearch))
                }
                Key::Character(ref c) if modifiers.command() && c.eq_ignore_ascii_case("f") => {
                    Some(Message::KeyShortcut(ShortcutKey::OpenHistory))
                }
                _ => None,
            },
            _ => None,
        });

        // Adaptive refresh: fast 1.2s poll ONLY while a task is actively running;
        // zero-overhead gentle 8s sync when idle.
        let poll_interval = if self.state.is_active_running()
            || self.state.sending
            || self.state.code_chat_is_running()
            || self.state.code_chat.sending
        {
            Duration::from_millis(1200)
        } else {
            Duration::from_secs(8)
        };
        let ticker = time::every(poll_interval).map(|_| Message::RefreshTick);

        if self.state.resizing_side.is_some() {
            let drag_sub = event::listen_with(|ev, _status, _id| match ev {
                Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    Some(Message::ResizeDragMove(position.x))
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    Some(Message::EndResize)
                }
                _ => None,
            });
            Subscription::batch([win_and_keys, ticker, drag_sub])
        } else {
            Subscription::batch([win_and_keys, ticker])
        }
    }

    fn persist_prefs(&self) {
        let mut prefs = load_ui_prefs();
        prefs.theme_choice = match self.state.tone {
            PaperTone::PureWhite => "light".into(),
            PaperTone::WarmCotton => "paper".into(),
            PaperTone::FlatInk => "dark".into(),
        };
        prefs.dark = self.state.tone.is_dark();
        prefs.sidebar_collapsed = self.state.sidebar_collapsed;
        prefs.sidebar_width = self.state.sidebar_width;
        prefs.right_panel_width = self.state.right_panel_width;
        prefs.active_workspace = self.state.selected_workspace.clone();
        save_ui_prefs(&prefs);
    }

    fn notify_toast(&mut self, msg: impl Into<String>, is_error: bool) -> Task<Message> {
        let id = self.state.push_toast(msg, is_error);
        Task::perform(
            async move {
                tokio::time::sleep(Duration::from_millis(3200)).await;
                id
            },
            Message::DismissToast,
        )
    }

    fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::KernelConnected(Ok(client)) => {
                self.state.client = Some(client.clone());
                self.state.connect_error = None;
                let ws = self.state.active_workspace();
                let bootstrap = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let info = client.get_server_info().ok();
                            let settings = client.get_settings().ok();
                            let projects = client.list_projects().unwrap_or_default();
                            let tasks = client.list_tasks(120).unwrap_or_default();
                            let slash_commands = client.list_slash_commands().unwrap_or_default();
                            let plugins = client.get_plugins_inventory().ok();
                            (info, settings, projects, tasks, slash_commands, plugins)
                        })
                        .await
                        .unwrap_or((None, None, Vec::new(), Vec::new(), Vec::new(), None))
                    },
                    |(info, settings, projects, tasks, slash_commands, plugins)| {
                        Message::BootstrapLoaded {
                            info,
                            settings,
                            projects,
                            tasks,
                            slash_commands,
                            plugins,
                        }
                    },
                );
                let git_load = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let snap = read_git_snapshot(&ws);
                            let files = list_repo_files(&ws, 5000);
                            (snap, files)
                        })
                        .await
                        .unwrap_or_else(|_| (GitSnapshot::default(), Vec::new()))
                    },
                    |(s, f)| Message::GitLoaded(s, f),
                );
                Task::batch([bootstrap, git_load])
            }
            Message::KernelConnected(Err(err)) => {
                self.state.connect_error = Some(err.clone());
                self.notify_toast(format!("内核连接失败：{err}"), true)
            }
            Message::BootstrapLoaded {
                info,
                settings,
                projects,
                tasks,
                slash_commands,
                plugins,
            } => {
                self.state.server_info = info;
                self.state.settings_summary = settings;
                self.state.projects = projects;
                self.state.tasks = tasks;
                self.state.slash_commands = slash_commands;
                if let Some(inv) = plugins {
                    self.state.studio_catalog = build_studio_catalog(&inv.packages);
                    self.state.plugins_inventory = Some(inv);
                }

                let mut tasks_out: Vec<Task<Message>> = Vec::new();
                let shot_state = std::env::var("QUICKAGENT_SHOT_STATE").ok();
                let want_shot = std::env::var("QUICKAGENT_SHOT_OUT").is_ok();

                match shot_state.as_deref() {
                    Some("hero") => {
                        self.state.hero_mode = true;
                        self.state.active_task_id = None;
                    }
                    Some("search") => {
                        self.state.sidebar_search_open = true;
                        self.state.sidebar_search = "蓝图".into();
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                    }
                    Some("chat_mode") => {
                        self.state.sidebar_mode = SidebarMode::Chat;
                        self.state.hero_mode = true;
                    }
                    Some("row_menu") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id.clone())));
                            self.state.open_row_menu = Some(RowMenuTarget::Session(id));
                        }
                    }
                    Some("dark") => {
                        self.state.tone = PaperTone::FlatInk;
                        self.text_cache
                            .sync_display(self.state.tone, self.state.scale_factor);
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                    }
                    Some("plan_open") => {
                        if let Some(target) = self
                            .state
                            .tasks
                            .iter()
                            .find(|t| !t.archived && t.prompt.contains("391c419"))
                            .or_else(|| self.state.tasks.iter().find(|t| !t.archived))
                        {
                            let id = target.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        self.state.plan_expanded = Some(true);
                    }
                    Some("plan_chat") => {
                        if let Some(target) = self
                            .state
                            .tasks
                            .iter()
                            .find(|t| !t.archived && t.prompt.contains("391c419"))
                            .or_else(|| self.state.tasks.iter().find(|t| !t.archived))
                        {
                            let id = target.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        self.state.plan_expanded = Some(false);
                    }
                    Some("flow") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        tasks_out.push(self.update(Message::SelectChatSubView(ChatSubView::Flow)));
                    }
                    Some("perm_menu") => {
                        self.state.perm_menu_open = true;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                    }
                    Some("model_menu") => {
                        self.state.model_menu_open = true;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                    }
                    Some("risk_confirm") => {
                        self.state.risk_confirm_open = true;
                        self.state.risk_acknowledged = false;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                    }
                    Some("scroll_away") => {
                        if let Some(target) = self
                            .state
                            .tasks
                            .iter()
                            .find(|t| !t.archived && t.prompt.contains("391c419"))
                            .or_else(|| self.state.tasks.iter().find(|t| !t.archived))
                        {
                            let id = target.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        self.state.chat_scrolled_away = true;
                    }
                    Some("right_changes") => {
                        self.state.right_open = true;
                        self.state.inspector_tab = InspectorTab::Changes;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                    }
                    Some("right_preview") => {
                        self.state.right_open = true;
                        self.state.inspector_tab = InspectorTab::Preview;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        tasks_out.push(self.update(Message::LoadWorkspaceFiles));
                    }
                    Some("settings_general") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        self.state.settings_tab = SettingsTab::General;
                        tasks_out.push(self.update(Message::OpenModal(ModalKind::Settings)));
                    }
                    Some("settings_models") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        self.state.settings_tab = SettingsTab::Models;
                        tasks_out.push(self.update(Message::OpenModal(ModalKind::Settings)));
                    }
                    Some("settings_edit_provider") => {
                        self.state.settings_tab = SettingsTab::Models;
                        self.state.settings_draft.dirty = true;
                        tasks_out.push(self.update(Message::OpenModal(ModalKind::Settings)));
                    }
                    Some("shell_setup") => {
                        self.state.shell_setup.manual_open = true;
                        tasks_out.push(self.update(Message::OpenModal(ModalKind::ShellSetup)));
                    }
                    Some("settings_special") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        self.state.settings_tab = SettingsTab::SpecialModels;
                        tasks_out.push(self.update(Message::OpenModal(ModalKind::Settings)));
                    }
                    Some("history_modal") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        tasks_out.push(self.update(Message::OpenModal(ModalKind::History)));
                        tasks_out.push(self.update(Message::SearchHistorySubmit));
                    }
                    Some("history_dates") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        self.state.history_tab = HistoryTab::Dates;
                        tasks_out.push(self.update(Message::OpenModal(ModalKind::History)));
                    }
                    Some("image_lightbox") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        let icon_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                            .join("../desktop/icons/icon.png");
                        self.state.lightbox = Some(LightboxState {
                            items: vec![
                                LightboxItem {
                                    title: "QuickAgent 四叶标识原图.png".into(),
                                    subtitle: "25 KB · 视觉证据预览".into(),
                                    path: icon_path.clone(),
                                    task_id: self.state.tasks.first().map(|t| t.task_id.clone()),
                                },
                                LightboxItem {
                                    title: "第二张示例图.png".into(),
                                    subtitle: "图集切换示例".into(),
                                    path: icon_path,
                                    task_id: None,
                                },
                            ],
                            index: 0,
                            zoom: 1.0,
                        });
                    }
                    Some("workspace_modal") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        tasks_out.push(self.update(Message::OpenModal(ModalKind::Workspace)));
                    }
                    Some("observer") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        tasks_out.push(self.update(Message::ToggleObserverDrawer));
                    }
                    Some("blueprint") => {
                        self.state.workbench_mode = WorkbenchMode::Blueprint;
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Workbench)));
                    }
                    Some("skill_workbench") => {
                        self.state.workbench_mode = WorkbenchMode::Flows;
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Workbench)));
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SkillWbSelectTask(id)));
                        }
                    }
                    Some("skill_workbench_diff") => {
                        self.state.workbench_mode = WorkbenchMode::Flows;
                        self.state.active_dock = ActiveDock::Workbench;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            self.state.skill_wb.selected_task_id = Some(id.clone());
                            let orig = "const status = await git.status();\nconst diff = await git.diff();\nreturn { status, diff };";
                            let next = "const status = await git.status({ includeUntracked: true });\nconst diff = await git.diff({ staged: false });\nconst summary = summarizeChanges(status, diff);\nreturn { status, diff, summary };";
                            self.state.skill_wb.programs = vec![(1, orig.into())];
                            self.state.skill_wb.drafts = vec![WorkflowDraftItem {
                                id: "draft-preview-01".into(),
                                title: "Git 变更巡检技能草稿".into(),
                                summary: "提炼自历史会话编排".into(),
                                source_task: id,
                                chat_task: None,
                            }];
                            self.state.skill_wb.active_draft_id = Some("draft-preview-01".into());
                            self.state.skill_wb.draft_files = vec![WorkflowDraftFile {
                                path: "programs/program-1.js".into(),
                                status: "modified".into(),
                                original: Some(orig.into()),
                                current: next.into(),
                            }];
                            self.state.skill_wb.code_tab = SkillCodeTab::Diff;
                        }
                    }
                    Some("git") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Git)));
                    }
                    Some("git_code_chat") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Git)));
                        self.state.code_chat.open = true;
                        self.state.right_panel_width = 390.0;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::CodeChatSelectTask(id)));
                        }
                    }
                    Some("git_code_chat_sessions") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Git)));
                        self.state.code_chat.open = true;
                        self.state.code_chat.sessions_open = true;
                        self.state.right_panel_width = 390.0;
                    }
                    Some("git_branches") => {
                        self.state.git.tab = Some(GitTab::BranchesAndStash);
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Git)));
                    }
                    Some("ssh") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Ssh)));
                    }
                    Some("office") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Office)));
                    }
                    Some("plugins") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Plugins)));
                    }
                    Some("daily_report") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Plugins)));
                        tasks_out.push(self.update(Message::OpenPluginPage(Some("daily-report".into()))));
                    }
                    Some("daily_report_picker") | Some("daily_report_guide") => {
                        let is_guide = shot_state.as_deref() == Some("daily_report_guide");
                        self.state.active_dock = ActiveDock::Plugins;
                        self.state.active_plugin_page = Some("daily-report".into());
                        self.state.daily.tab = Some(if is_guide {
                            DailyReportTab::Guide
                        } else {
                            DailyReportTab::Compose
                        });
                        self.state.daily.project_picker_open = !is_guide;
                        self.state.daily.calendar_month = "2026-11".into();
                        self.state.daily.draft_date = "2026-11-30".into();
                        self.state.daily.draft_project = "QuickAgent 桌面端重构".into();
                        self.state.daily.project_filter = "Quick".into();
                        let work_txt = "1. 具体任务或功能：日报插件页面纯纸美学重绘与可搜索项目选择器\n2. 今日完成工作：完成顶栏统一、两栏表单+月历布局、可搜索项目下拉及写作规范实时预览\n3. 进度：100%";
                        self.state.daily.draft_work = work_txt.into();
                        self.state.daily.work_editor = text_editor::Content::with_text(work_txt);
                        let guide_txt = "# 日报写作规范\n\n- 按项目分段，每段写清 **任务 / 今日完成 / 进度%**\n- 仅记录已核实的提交与改动文件\n\n> 如当日整天请假（>= 8h），可直接跳过项目内容提交。";
                        self.state.daily.guide_text = guide_txt.into();
                        self.state.daily.guide_editor = text_editor::Content::with_text(guide_txt);
                        self.state.daily.snapshot = Some(DailyReportSnapshot {
                            logged_in: true,
                            nick_name: "研发工程师".into(),
                            base_url: "https://oa.internal.example".into(),
                            draft_date: "2026-11-30".into(),
                            draft_project: "QuickAgent 桌面端重构".into(),
                            draft_work: work_txt.into(),
                            sessions_count: 6,
                            files_count: 14,
                            commits_count: 3,
                            projects_catalog: vec![
                                DailyReportProjectOption { id: Some(101), name: "QuickAgent 桌面端重构".into() },
                                DailyReportProjectOption { id: Some(102), name: "QuickAgent 知识图谱蓝图".into() },
                                DailyReportProjectOption { id: Some(108), name: "QuickOffice 文档编辑引擎".into() },
                                DailyReportProjectOption { id: Some(215), name: "RAG 检索与评估平台".into() },
                            ],
                            reports: vec![
                                DailyReportHistoryRow {
                                    id: "r1".into(),
                                    report_date: "2026-11-27".into(),
                                    projects: vec![(Some(101), "QuickAgent 桌面端重构".into(), "完成侧边栏字重统一与滚动状态修复".into())],
                                    summary: "完成侧边栏字重统一与滚动状态修复".into(),
                                    ..Default::default()
                                },
                                DailyReportHistoryRow {
                                    id: "r2".into(),
                                    report_date: "2026-11-26".into(),
                                    projects: vec![(Some(102), "QuickAgent 知识图谱蓝图".into(), "补齐蓝图空态与实体检查抽屉".into())],
                                    summary: "补齐蓝图空态与实体检查抽屉".into(),
                                    ..Default::default()
                                },
                                DailyReportHistoryRow {
                                    id: "r3".into(),
                                    report_date: "2026-11-24".into(),
                                    projects: vec![(Some(108), "QuickOffice 文档编辑引擎".into(), "核对 WASM 预览与最近文件列表".into())],
                                    summary: "核对 WASM 预览与最近文件列表".into(),
                                    ..Default::default()
                                },
                            ],
                            guide_content: guide_txt.into(),
                            guide_path: "~/.codex-workspace/plugins/daily-report/guide.md".into(),
                            ..Default::default()
                        });
                    }
                    Some("collapsed") => {
                        self.state.sidebar_collapsed = true;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                    }
                    _ => {
                        if self.state.active_task_id.is_none() {
                            if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                                let id = first.task_id.clone();
                                tasks_out.push(self.update(Message::SelectTask(id)));
                            }
                        }
                    }
                }

                if want_shot {
                    tasks_out.push(Task::perform(
                        async {
                            tokio::time::sleep(Duration::from_millis(900)).await;
                        },
                        |_| Message::TriggerDebugShot,
                    ));
                }

                Task::batch(tasks_out)
            }
            Message::RefreshTick => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let mut batch = Vec::new();
                if let Some(tid) = self.state.active_task_id.clone() {
                    if self.state.is_active_running() || self.state.sending {
                        let c = client.clone();
                        batch.push(Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    let task = c.get_task(&tid).ok();
                                    let events = c.get_task_events(&tid).unwrap_or_default();
                                    (tid, task, events)
                                })
                                .await
                                .unwrap_or_default()
                            },
                            |(task_id, task, events)| Message::TaskPolled {
                                task_id,
                                task,
                                events,
                            },
                        ));
                    }
                }
                if self.state.code_chat.open {
                    if let Some(tid) = self.state.code_chat.task_id.clone() {
                        if self.state.code_chat_is_running() || self.state.code_chat.sending {
                            let c = client.clone();
                            batch.push(Task::perform(
                                async move {
                                    tokio::task::spawn_blocking(move || {
                                        let events = c.get_task_events(&tid).unwrap_or_default();
                                        (tid, events)
                                    })
                                    .await
                                    .unwrap_or_default()
                                },
                                |(task_id, events)| Message::CodeChatEventsLoaded {
                                    task_id,
                                    events,
                                },
                            ));
                        }
                    }
                }
                batch.push(Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.list_tasks(120).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::TasksRefreshed,
                ));
                Task::batch(batch)
            }
            Message::TasksRefreshed(tasks) => {
                let was_running = self.state.is_active_running();
                let had_approval = self
                    .state
                    .active_task()
                    .map(|t| t.awaiting_approval)
                    .unwrap_or(false);
                if !tasks.is_empty() {
                    self.state.tasks = tasks;
                }
                let now_running = self.state.is_active_running();
                let now_approval = self
                    .state
                    .active_task()
                    .map(|t| t.awaiting_approval)
                    .unwrap_or(false);
                if was_running && !now_running {
                    send_desktop_notification("QuickAgent", "当前对话任务已完成");
                    if !self.state.queued_prompts.is_empty() {
                        return self.update(Message::PopNextQueuedPrompt);
                    }
                } else if !had_approval && now_approval {
                    send_desktop_notification("QuickAgent", "有工具操作等待您的审批");
                }
                Task::none()
            }
            Message::ProjectsRefreshed(projects) => {
                self.state.projects = projects;
                Task::none()
            }

            // Display & Theme
            Message::WindowRescaled(scale) => {
                if (self.state.scale_factor - scale).abs() > 0.02 {
                    self.state.scale_factor = scale;
                    self.text_cache.sync_display(self.state.tone, scale);
                }
                Task::none()
            }
            Message::WindowResized(w, h) => {
                self.state.window_width = w.max(640.0);
                self.state.window_height = h.max(480.0);
                // Keep panels within safe bounds if the window shrinks
                let max_left = (self.state.window_width - 54.0 - 22.0 - 360.0).clamp(190.0, 440.0);
                self.state.sidebar_width = self.state.sidebar_width.clamp(190.0, max_left);
                let max_right =
                    (self.state.window_width - 54.0 - 22.0 - self.state.sidebar_width - 360.0)
                        .clamp(240.0, 620.0);
                self.state.right_panel_width = self.state.right_panel_width.clamp(240.0, max_right);
                Task::none()
            }
            Message::HoverResizer(side) => {
                self.state.hovered_resizer = side;
                Task::none()
            }
            Message::StartResize(side) => {
                self.state.resizing_side = Some(side);
                Task::none()
            }
            Message::ResizeDragMove(cursor_x) => {
                if let Some(side) = self.state.resizing_side {
                    let right_active = self.state.observer.open
                        || self.state.right_open
                        || (self.state.supports_code_chat_dock() && self.state.code_chat.open);
                    match side {
                        ResizeSide::Left => {
                            let right_w = if right_active {
                                self.state.right_panel_width + 10.0
                            } else {
                                0.0
                            };
                            let max_left = (self.state.window_width - 48.0 - right_w - 360.0)
                                .clamp(200.0, 420.0);
                            self.state.sidebar_width = (cursor_x - 48.0).clamp(200.0, max_left);
                        }
                        ResizeSide::Right => {
                            let left_w = if self.state.active_dock != ActiveDock::Home {
                                0.0
                            } else if self.state.sidebar_collapsed {
                                40.0
                            } else {
                                self.state.sidebar_width + 10.0
                            };
                            let max_right =
                                (self.state.window_width - 48.0 - left_w - 360.0)
                                    .clamp(300.0, 680.0);
                            self.state.right_panel_width =
                                (self.state.window_width - cursor_x).clamp(300.0, max_right);
                        }
                    }
                }
                Task::none()
            }
            Message::EndResize => {
                if self.state.resizing_side.take().is_some() {
                    self.persist_prefs();
                }
                Task::none()
            }
            Message::ResetPanelWidth(side) => {
                match side {
                    ResizeSide::Left => self.state.sidebar_width = DEFAULT_SIDEBAR_WIDTH,
                    ResizeSide::Right => self.state.right_panel_width = DEFAULT_RIGHT_PANEL_WIDTH,
                }
                self.persist_prefs();
                Task::none()
            }
            Message::ToggleTheme => {
                if self.state.tone.is_dark() {
                    self.state.tone = self.state.last_light_tone;
                } else {
                    self.state.last_light_tone = self.state.tone;
                    self.state.tone = PaperTone::FlatInk;
                }
                self.text_cache
                    .sync_display(self.state.tone, self.state.scale_factor);
                self.persist_prefs();
                Task::none()
            }
            Message::SetTone(tone) => {
                if !tone.is_dark() {
                    self.state.last_light_tone = tone;
                }
                self.state.tone = tone;
                self.text_cache.sync_display(tone, self.state.scale_factor);
                self.persist_prefs();
                Task::none()
            }
            Message::ToggleSidebarCollapsed => {
                self.state.sidebar_collapsed = !self.state.sidebar_collapsed;
                self.persist_prefs();
                Task::none()
            }
            Message::ToggleSidebarSearch => {
                self.state.sidebar_search_open = !self.state.sidebar_search_open;
                if !self.state.sidebar_search_open {
                    self.state.sidebar_search.clear();
                    self.state.search_snippets.clear();
                }
                Task::none()
            }
            Message::SetSidebarMode(mode) => {
                self.state.sidebar_mode = mode;
                self.state.open_row_menu = None;
                Task::none()
            }
            Message::HoverSidebarRow(target) => {
                self.state.hovered_sidebar_row = target;
                Task::none()
            }
            Message::ToggleRowMenu(target) => {
                self.state.open_row_menu = target;
                Task::none()
            }
            Message::OpenRenameDialog(target, current) => {
                let title = match target {
                    RenameTarget::Session(_) => "重命名会话",
                    RenameTarget::Project(_) => "重命名项目",
                }
                .to_string();
                self.state.open_row_menu = None;
                self.state.rename_dialog = Some(RenameDialogState {
                    target,
                    title,
                    draft: current,
                });
                Task::none()
            }
            Message::RenameDraftChanged(v) => {
                if let Some(d) = self.state.rename_dialog.as_mut() {
                    d.draft = v;
                }
                Task::none()
            }
            Message::CloseRenameDialog => {
                self.state.rename_dialog = None;
                Task::none()
            }
            Message::SubmitRenameDialog => {
                let Some(dlg) = self.state.rename_dialog.take() else {
                    return Task::none();
                };
                let new_title = dlg.draft.trim().to_string();
                if new_title.is_empty() {
                    return Task::none();
                }
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || match dlg.target {
                            RenameTarget::Session(tid) => client
                                .update_session(&tid, json!({ "title": new_title }))
                                .map(|_| "已重命名会话".into())
                                .map_err(|e| format!("{e:#}")),
                            RenameTarget::Project(path) => client
                                .rename_project(&path, &new_title)
                                .map(|_| "已重命名项目".into())
                                .map_err(|e| format!("{e:#}")),
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::RenameDone,
                )
            }
            Message::RenameDone(res) => match res {
                Ok(msg) => {
                    let t1 = self.notify_toast(msg, false);
                    let t2 = self.update(Message::RefreshTick);
                    Task::batch([t1, t2])
                }
                Err(e) => self.notify_toast(format!("重命名失败：{e}"), true),
            },
            Message::TriggerDebugShot => window::oldest()
                .and_then(window::screenshot)
                .map(Message::DebugShotCaptured),
            Message::DebugShotCaptured(shot) => {
                if let Ok(out_path) = std::env::var("QUICKAGENT_SHOT_OUT") {
                    if let Some(parent) = Path::new(&out_path).parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Ok(file) = std::fs::File::create(&out_path) {
                        let mut enc = png::Encoder::new(file, shot.size.width, shot.size.height);
                        enc.set_color(png::ColorType::Rgba);
                        enc.set_depth(png::BitDepth::Eight);
                        if let Ok(mut writer) = enc.write_header() {
                            let _ = writer.write_image_data(&shot.rgba);
                        }
                    }
                    std::process::exit(0);
                }
                Task::none()
            }
            Message::CycleArtIntensity => {
                self.state.art_intensity = self.state.art_intensity.next();
                Task::none()
            }
            Message::CycleStampLayout => {
                self.state.stamp_layout = self.state.stamp_layout.next();
                Task::none()
            }
            Message::ToggleVeinedLogo => {
                self.state.veined_logo = !self.state.veined_logo;
                Task::none()
            }

            // Navigation
            Message::SelectDock(dock) => {
                self.state.active_dock = dock;
                self.state.active_modal = None;
                self.state.open_row_menu = None;
                match dock {
                    ActiveDock::Workbench => {
                        if self.state.workbench_mode == WorkbenchMode::Flows {
                            self.update(Message::SkillWbLoadDrafts)
                        } else if self.state.blueprint.kg.is_none() {
                            self.update(Message::LoadBlueprint)
                        } else {
                            Task::none()
                        }
                    }
                    ActiveDock::Git if self.state.git.snapshot.is_none() => {
                        self.update(Message::LoadGit)
                    }
                    ActiveDock::Ssh if self.state.ssh.servers.is_empty() => {
                        self.update(Message::LoadSsh)
                    }
                    ActiveDock::Office => self.update(Message::LoadOfficeRecents),
                    ActiveDock::Plugins => self.update(Message::LoadPluginsInventory),
                    _ => Task::none(),
                }
            }
            Message::SelectChatSubView(sv) => {
                self.state.chat_sub_view = sv;
                if sv == ChatSubView::Flow {
                    return self.update(Message::LoadTaskFrames);
                }
                Task::none()
            }
            Message::ToggleRightPanel => {
                self.state.right_open = !self.state.right_open;
                self.persist_prefs();
                Task::none()
            }
            Message::SelectInspectorTab(tab) => {
                self.state.inspector_tab = tab;
                match tab {
                    InspectorTab::Preview if self.state.workspace_files.is_empty() => {
                        self.update(Message::LoadWorkspaceFiles)
                    }
                    _ => Task::none(),
                }
            }
            Message::ToggleObserverDrawer => {
                self.state.observer.open = !self.state.observer.open;
                if self.state.observer.open {
                    return self.load_observer_state();
                }
                Task::none()
            }
            Message::OpenSettingsTab(tab) => {
                self.state.model_menu_open = false;
                self.state.perm_menu_open = false;
                self.state.settings_tab = tab;
                self.update(Message::OpenModal(ModalKind::Settings))
            }
            Message::OpenModal(kind) => {
                self.state.active_modal = Some(kind);
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                match kind {
                    ModalKind::Settings => {
                        let c1 = client.clone();
                        let c2 = client.clone();
                        Task::batch([
                            Task::perform(
                                async move {
                                    tokio::task::spawn_blocking(move || {
                                        c1.get_full_settings().map_err(|e| format!("{e:#}"))
                                    })
                                    .await
                                    .unwrap_or_else(|e| Err(format!("{e}")))
                                },
                                Message::FullSettingsLoaded,
                            ),
                            Task::perform(
                                async move {
                                    tokio::task::spawn_blocking(move || {
                                        c2.get_shell_status().map_err(|e| format!("{e:#}"))
                                    })
                                    .await
                                    .unwrap_or_else(|e| Err(format!("{e}")))
                                },
                                Message::ShellStatusLoaded,
                            ),
                        ])
                    }
                    ModalKind::History => self.update(Message::SearchHistorySubmit),
                    ModalKind::Workspace => Task::none(),
                    ModalKind::ShellSetup => self.update(Message::DetectShellNow),
                }
            }
            Message::CloseModal => {
                self.state.active_modal = None;
                Task::none()
            }
            Message::RequestConfirm(dlg) => {
                self.state.confirm_dialog = Some(dlg);
                Task::none()
            }
            Message::CancelConfirm => {
                self.state.confirm_dialog = None;
                Task::none()
            }
            Message::ExecuteConfirm => {
                let Some(dlg) = self.state.confirm_dialog.take() else {
                    return Task::none();
                };
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                match dlg.action {
                    ConfirmAction::DeleteSession(tid) => {
                        if self.state.active_task_id.as_deref() == Some(tid.as_str()) {
                            self.state.active_task_id = None;
                            self.state.hero_mode = true;
                            self.state.events.clear();
                            self.state.recompute_event_caches();
                        }
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    let _ = client.delete_session(&tid);
                                    client.list_tasks(120).unwrap_or_default()
                                })
                                .await
                                .unwrap_or_default()
                            },
                            Message::TasksRefreshed,
                        )
                    }
                    ConfirmAction::RemoveProject(path) => Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let _ = client.remove_project(&path);
                                client.list_projects().unwrap_or_default()
                            })
                            .await
                            .unwrap_or_default()
                        },
                        Message::ProjectsRefreshed,
                    ),
                    ConfirmAction::DeleteSshServer(id) => Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                client
                                    .delete_ssh_server(&id)
                                    .map(|_| "已删除 SSH 主机".into())
                                    .map_err(|e| format!("{e:#}"))
                            })
                            .await
                            .unwrap_or_else(|e| Err(format!("{e}")))
                        },
                        Message::SshOpDone,
                    ),
                    ConfirmAction::DeleteBlueprintGraph(gid) => Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                client
                                    .delete_blueprint_graph(&ws, &gid)
                                    .map(|_| "已删除蓝图画布".into())
                                    .map_err(|e| format!("{e:#}"))
                            })
                            .await
                            .unwrap_or_else(|e| Err(format!("{e}")))
                        },
                        Message::BlueprintActionDone,
                    ),
                    ConfirmAction::DeleteBlueprintPlaybook(pid) => Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                client
                                    .delete_blueprint_playbook(&ws, &pid)
                                    .map(|_| "已删除 Playbook".into())
                                    .map_err(|e| format!("{e:#}"))
                            })
                            .await
                            .unwrap_or_else(|e| Err(format!("{e}")))
                        },
                        Message::BlueprintActionDone,
                    ),
                    ConfirmAction::RemoveSkillPackage(id) => Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                client
                                    .remove_skill_package(&id)
                                    .map(|_| "已卸载技能包".into())
                                    .map_err(|e| format!("{e:#}"))
                            })
                            .await
                            .unwrap_or_else(|e| Err(format!("{e}")))
                        },
                        Message::SkillOpDone,
                    ),
                    ConfirmAction::UndoTurnChanges(tid, turn) => Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                client
                                    .undo_turn_changes(&tid, turn)
                                    .map(|_| format!("已撤销第 {turn} 轮文件改动"))
                                    .map_err(|e| format!("{e:#}"))
                            })
                            .await
                            .unwrap_or_else(|e| Err(format!("{e}")))
                        },
                        Message::ApprovalDecided,
                    ),
                }
            }
            Message::DismissToast(id) => {
                self.state.toasts.retain(|t| t.id != id);
                Task::none()
            }
            Message::CopyToClipboard(content, toast_msg) => {
                let copy = clipboard::write::<Message>(content);
                let toast = self.notify_toast(toast_msg, false);
                Task::batch([copy, toast])
            }
            Message::OpenLink(href) => {
                if let Some(raw_path) = href.strip_prefix("file://") {
                    let clean = raw_path.split('#').next().unwrap_or(raw_path);
                    let decoded = urlencoding::decode(clean)
                        .map(|s| s.into_owned())
                        .unwrap_or_else(|_| clean.to_string());
                    let _ = open_path_in_os(Path::new(&decoded));
                    return self.notify_toast(format!("已打开 {decoded}"), false);
                }
                let _ = open_path_in_os(Path::new(&href));
                self.notify_toast(format!("打开链接 {href}"), false)
            }

            // Sidebar & Session lifecycle
            Message::SidebarSearchChanged(q) => {
                self.state.sidebar_search = q.clone();
                if q.trim().len() < 2 {
                    self.state.search_snippets.clear();
                    return Task::none();
                }
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let q2 = q.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            client.search_sessions(&q2).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default();
                        (q, res)
                    },
                    |(q, hits)| Message::SidebarSearchResults(q, hits),
                )
            }
            Message::SidebarSearchResults(q, hits) => {
                if q == self.state.sidebar_search {
                    self.state.search_snippets = hits.into_iter().collect();
                }
                Task::none()
            }
            Message::ToggleArchivedSessions => {
                self.state.show_archived = !self.state.show_archived;
                Task::none()
            }
            Message::ToggleProjectCollapsed(path) => {
                if !self.state.collapsed_projects.remove(&path) {
                    self.state.collapsed_projects.insert(path);
                }
                Task::none()
            }
            Message::SelectWorkspace(ws) => {
                self.state.selected_workspace = ws;
                self.state.active_modal = None;
                self.persist_prefs();
                self.update(Message::LoadGit)
            }
            Message::StartNewChat => {
                // Save per-session draft before leaving
                if let Some(prev) = self.state.active_task_id.clone() {
                    self.state.session_drafts.insert(prev, self.state.draft.clone());
                }
                self.state.active_dock = ActiveDock::Home;
                self.state.chat_sub_view = ChatSubView::Transcript;
                self.state.hero_mode = true;
                self.state.active_task_id = None;
                self.state.open_row_menu = None;
                self.state.draft = self
                    .state
                    .session_drafts
                    .get("__new__")
                    .cloned()
                    .unwrap_or_default();
                Task::none()
            }
            Message::SelectTask(task_id) => {
                // Persist current draft under previous session key
                let prev_key = self
                    .state
                    .active_task_id
                    .clone()
                    .unwrap_or_else(|| "__new__".into());
                self.state.session_drafts.insert(prev_key, self.state.draft.clone());

                self.state.active_dock = ActiveDock::Home;
                self.state.hero_mode = false;
                self.state.open_row_menu = None;
                self.state.active_task_id = Some(task_id.clone());
                self.state.draft = self
                    .state
                    .session_drafts
                    .get(&task_id)
                    .cloned()
                    .unwrap_or_default();
                // Instant clear + loading state (0ms UI blocking — prevents GPUI-style waterfall freeze!)
                self.state.loading_task = true;
                self.state.events.clear();
                self.state.events_fingerprint = (0, -1);
                self.state.recompute_event_caches();
                self.state.visible_limit = 40;
                self.state.plan_expanded = None;
                self.state.chat_scroll_content_h = 0.0;
                self.state.pending_scroll_anchor = None;
                self.state.chat_scrolled_away = false;
                self.state.observer.state = None;
                self.state.observer.loading = false;
                self.state.active_diff = None;
                self.state.selected_diff_path.clear();

                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let obs_client = client.clone();
                let obs_tid = task_id.clone();
                let load_events = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let events = client.get_task_events(&task_id).unwrap_or_default();
                            (task_id, events)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(task_id, events)| Message::TaskEventsLoaded { task_id, events },
                );
                let load_obs = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            obs_client
                                .get_observer_state(&obs_tid)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ObserverStateLoaded,
                );
                Task::batch([load_events, load_obs])
            }
            Message::TaskEventsLoaded { task_id, events } => {
                if self.state.active_task_id.as_deref() != Some(task_id.as_str()) {
                    return Task::none();
                }
                self.state.loading_task = false;
                self.state.events = events;
                self.state.recompute_event_caches();
                let mut tasks: Vec<Task<Message>> =
                    vec![operation::snap_to_end(views::chat::chat_scroll_id())];
                if self.state.selected_diff_path.is_empty() {
                    if let Some((turn, path)) = self
                        .state
                        .cached_changes
                        .last()
                        .and_then(|tc| tc.files.first().map(|f| (tc.turn, f.path.clone())))
                    {
                        self.state.selected_diff_path = path.clone();
                        if let Some(client) = self.state.client.clone() {
                            tasks.push(Task::perform(
                                async move {
                                    let p2 = path.clone();
                                    let res = tokio::task::spawn_blocking(move || {
                                        client
                                            .get_change_diff(&task_id, turn, &p2)
                                            .map_err(|e| format!("{e:#}"))
                                    })
                                    .await
                                    .unwrap_or_else(|e| Err(format!("{e}")));
                                    (path, res)
                                },
                                |(p, r)| Message::DiffLoaded(p, r),
                            ));
                        }
                    }
                }
                Task::batch(tasks)
            }
            Message::TaskPolled {
                task_id,
                task,
                events,
            } => {
                if let Some(t) = task {
                    if let Some(slot) = self.state.tasks.iter_mut().find(|x| x.task_id == task_id) {
                        *slot = t;
                    }
                }
                if self.state.active_task_id.as_deref() == Some(task_id.as_str()) {
                    let prev_len = self.state.events.len();
                    let grew = events.len() > prev_len;
                    self.state.events = events;
                    self.state.recompute_event_caches();
                    if grew && !self.state.chat_scrolled_away {
                        return operation::snap_to_end(views::chat::chat_scroll_id());
                    }
                }
                Task::none()
            }
            Message::PinTask(tid, pinned) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let _ = client.update_session(&tid, json!({ "pinned": pinned }));
                            client.list_tasks(120).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::TasksRefreshed,
                )
            }
            Message::ArchiveTask(tid, archived) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let _ = client.update_session(&tid, json!({ "archived": archived }));
                            client.list_tasks(120).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::TasksRefreshed,
                )
            }
            Message::NewProjectPathChanged(v) => {
                self.state.new_project_path = v;
                Task::none()
            }
            Message::NewProjectTitleChanged(v) => {
                self.state.new_project_title = v;
                Task::none()
            }
            Message::AddProjectSubmit => {
                let path = self.state.new_project_path.trim().to_string();
                let title = self.state.new_project_title.trim().to_string();
                if path.is_empty() {
                    return Task::none();
                }
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.new_project_path.clear();
                self.state.new_project_title.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let t = if title.is_empty() {
                                None
                            } else {
                                Some(title.as_str())
                            };
                            let _ = client.add_project(&path, t);
                            client.list_projects().unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::ProjectsRefreshed,
                )
            }

            // Transcript interactions
            Message::ToggleToolExpand(seq) => {
                if !self.state.expanded_tools.remove(&seq) {
                    self.state.expanded_tools.insert(seq);
                }
                Task::none()
            }
            Message::ToggleReasoningExpand(seq) => {
                if !self.state.expanded_reasoning.remove(&seq) {
                    self.state.expanded_reasoning.insert(seq);
                }
                Task::none()
            }
            Message::TogglePlanExpand => {
                let all_done = !self.state.cached_plan.is_empty()
                    && self
                        .state
                        .cached_plan
                        .iter()
                        .all(|s| matches!(s.status.as_str(), "done" | "completed"));
                let current = self.state.plan_expanded.unwrap_or(!all_done);
                self.state.plan_expanded = Some(!current);
                Task::none()
            }
            Message::SelectEditorAction(action) => {
                // Keep transcript read-only while allowing full selection, cursor movement & scroll!
                if !action.is_edit() {
                    self.state.select_editor.perform(action);
                }
                Task::none()
            }
            Message::ChatScrolled {
                offset_y,
                content_height,
                viewport_height,
            } => {
                self.state.chat_scroll_content_h = content_height;
                let dist_from_bottom = (content_height - offset_y - viewport_height).max(0.0);
                self.state.chat_scrolled_away =
                    content_height > viewport_height + 24.0 && dist_from_bottom > 72.0;
                // Keep reading position stable right after prepending earlier messages
                if let Some(old_h) = self.state.pending_scroll_anchor {
                    if content_height > old_h + 4.0 {
                        self.state.pending_scroll_anchor = None;
                        return operation::scroll_by(
                            views::chat::chat_scroll_id(),
                            scrollable::AbsoluteOffset {
                                x: 0.0,
                                y: content_height - old_h,
                            },
                        );
                    }
                }
                let total = self.state.transcript_blocks.len();
                if self.state.pending_scroll_anchor.is_none()
                    && self.state.visible_limit < total
                    && (offset_y <= 140.0 || content_height <= viewport_height + 24.0)
                {
                    if content_height > viewport_height {
                        self.state.pending_scroll_anchor = Some(content_height);
                    }
                    self.state.visible_limit = (self.state.visible_limit + 40).min(total);
                }
                Task::none()
            }
            Message::ScrollChatToBottom => {
                self.state.chat_scrolled_away = false;
                operation::snap_to_end(views::chat::chat_scroll_id())
            }
            Message::DecideApproval { call_id, decision } => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .decide_approval(&tid, &call_id, &decision)
                                .map(|_| format!("已提交审批：{decision}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ApprovalDecided,
                )
            }
            Message::ApprovalDecided(res) => match res {
                Ok(msg) => {
                    let t = self.notify_toast(msg, false);
                    let r = self.update(Message::RefreshTick);
                    Task::batch([t, r])
                }
                Err(e) => self.notify_toast(e, true),
            },
            Message::RewindToTurn(turn) => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .rewind_task(&tid, turn)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::RewindDone,
                )
            }
            Message::RewindDone(Ok(prefill)) => {
                if !prefill.is_empty() {
                    self.state.draft = prefill;
                }
                let t = self.notify_toast("已回退至该轮次", false);
                if let Some(tid) = self.state.active_task_id.clone() {
                    return Task::batch([t, self.update(Message::SelectTask(tid))]);
                }
                t
            }
            Message::RewindDone(Err(e)) => self.notify_toast(e, true),
            Message::AcceptNoteProposal(call_id, note) => {
                self.state.dismissed_notes.insert(call_id);
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .add_project_note(&ws, &note)
                                .map(|_| "已写入 AGENTS.md 项目笔记".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ApprovalDecided,
                )
            }
            Message::DismissNoteProposal(call_id) => {
                self.state.dismissed_notes.insert(call_id);
                Task::none()
            }

            // Composer
            Message::DraftChanged(v) => {
                self.state.draft = v.clone();
                if let Some(last) = v.split_whitespace().last() {
                    if let Some(q) = last.strip_prefix('@') {
                        if let Some(client) = self.state.client.clone() {
                            let q_owned = q.to_string();
                            return Task::perform(
                                async move {
                                    tokio::task::spawn_blocking(move || {
                                        client.search_workspace_files(&q_owned).unwrap_or_default()
                                    })
                                    .await
                                    .unwrap_or_default()
                                },
                                Message::WorkspaceFileMatches,
                            );
                        }
                    }
                }
                self.state.file_suggestions.clear();
                Task::none()
            }
            Message::WorkspaceFileMatches(files) => {
                self.state.file_suggestions = files;
                Task::none()
            }
            Message::ApplyAutocomplete(insert) => {
                let mut words: Vec<&str> = self.state.draft.split_whitespace().collect();
                if !words.is_empty() {
                    words.pop();
                }
                let mut rebuilt = words.join(" ");
                if !rebuilt.is_empty() {
                    rebuilt.push(' ');
                }
                rebuilt.push_str(&insert);
                self.state.draft = rebuilt;
                self.state.file_suggestions.clear();
                Task::none()
            }
            Message::ToggleModelMenu => {
                self.state.model_menu_open = !self.state.model_menu_open;
                if self.state.model_menu_open {
                    self.state.perm_menu_open = false;
                }
                Task::none()
            }
            Message::SelectModel(provider, model) => {
                self.state.model_menu_open = false;
                if let Some(s) = &mut self.state.settings_summary {
                    s.orchestrator_provider = provider.clone();
                    s.orchestrator_model = model.clone();
                }
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let tid = self.state.active_task_id.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .set_orchestrator_model(&provider, &model)
                                .map_err(|e| format!("{e:#}"))?;
                            if let Some(id) = tid {
                                let _ = client.update_task(
                                    &id,
                                    json!({ "provider": provider, "model": model }),
                                );
                            }
                            Ok(format!("已切换模型：{model}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ApprovalDecided,
                )
            }
            Message::SetReasoningEffort(effort) => {
                self.state.reasoning_effort = effort;
                Task::none()
            }
            Message::TogglePermMenu => {
                self.state.perm_menu_open = !self.state.perm_menu_open;
                if self.state.perm_menu_open {
                    self.state.model_menu_open = false;
                }
                Task::none()
            }
            Message::SelectPermissionMode(next) => {
                self.state.perm_menu_open = false;
                if next == "full_access" && self.state.permission_mode != "full_access" {
                    self.state.risk_acknowledged = false;
                    self.state.risk_confirm_open = true;
                    return Task::none();
                }
                self.state.permission_mode = next;
                Task::none()
            }
            Message::ToggleRiskAcknowledge => {
                self.state.risk_acknowledged = !self.state.risk_acknowledged;
                Task::none()
            }
            Message::CancelRiskConfirm => {
                self.state.risk_confirm_open = false;
                self.state.risk_acknowledged = false;
                Task::none()
            }
            Message::ConfirmFullAccess => {
                if self.state.risk_acknowledged {
                    self.state.risk_confirm_open = false;
                    self.state.risk_acknowledged = false;
                    self.state.permission_mode = "full_access".into();
                    return self.notify_toast("已切换到完全权限", false);
                }
                Task::none()
            }
            Message::PickAttachment => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                Message::AttachmentsPicked,
            ),
            Message::AttachmentsPicked(paths) => {
                for p in paths {
                    if !self.state.composer_attachments.contains(&p) {
                        self.state.composer_attachments.push(p);
                    }
                }
                Task::none()
            }
            Message::RemoveAttachment(idx) => {
                if idx < self.state.composer_attachments.len() {
                    self.state.composer_attachments.remove(idx);
                }
                Task::none()
            }
            Message::QueuePrompt => {
                let prompt = self.state.draft.trim().to_string();
                if prompt.is_empty() {
                    return Task::none();
                }
                self.state.draft.clear();
                self.state.queued_prompts.push(prompt);
                self.notify_toast("已加入待发送队列，当前轮次完成后自动发送", false)
            }
            Message::SendStarterPrompt(prompt) => {
                self.state.draft = prompt;
                self.update(Message::SendPrompt)
            }
            Message::PopNextQueuedPrompt => {
                if !self.state.queued_prompts.is_empty() {
                    let next = self.state.queued_prompts.remove(0);
                    self.state.draft = next;
                    return self.update(Message::SendPrompt);
                }
                Task::none()
            }
            Message::RemoveQueuedPrompt(idx) => {
                if idx < self.state.queued_prompts.len() {
                    self.state.queued_prompts.remove(idx);
                }
                Task::none()
            }
            Message::SendPrompt => {
                let mut prompt = self.state.draft.trim().to_string();
                let attached = std::mem::take(&mut self.state.composer_attachments);
                if prompt.is_empty() && attached.is_empty() {
                    return Task::none();
                }
                if !attached.is_empty() {
                    let refs = attached
                        .iter()
                        .map(|p| format!("@{}", p.replace('\\', "/")))
                        .collect::<Vec<_>>()
                        .join(" ");
                    if prompt.is_empty() {
                        prompt = refs;
                    } else {
                        prompt = format!("{prompt}\n{refs}");
                    }
                }
                self.state.model_menu_open = false;
                self.state.perm_menu_open = false;
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                self.state.draft.clear();
                self.state.sending = true;
                self.state.hero_mode = false;
                let existing_id = self.state.active_task_id.clone();
                let ws = self.state.active_workspace();
                let perm = self.state.permission_mode.clone();
                let effort = self.state.reasoning_effort.clone();
                let mode = if self.state.sidebar_mode == SidebarMode::Chat {
                    "chat"
                } else {
                    "code"
                };

                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let tid = match existing_id {
                                Some(id) => id,
                                None => match client.create_session(Some(&ws), mode) {
                                    Ok(id) => id,
                                    Err(e) => {
                                        return (String::new(), Err(format!("创建会话失败: {e:#}")))
                                    }
                                },
                            };
                            let res = client
                                .send_prompt(&tid, &prompt, &perm, Vec::new(), Some(&effort), false)
                                .map_err(|e| format!("发送失败: {e:#}"));
                            (tid, res)
                        })
                        .await
                        .unwrap_or_else(|e| (String::new(), Err(format!("{e}"))))
                    },
                    |(task_id, result)| Message::PromptSent { task_id, result },
                )
            }
            Message::PromptSent { task_id, result } => {
                self.state.sending = false;
                match result {
                    Ok(()) => {
                        if !task_id.is_empty() {
                            self.state.active_task_id = Some(task_id.clone());
                            return Task::batch([
                                self.update(Message::SelectTask(task_id)),
                                self.update(Message::RefreshTick),
                            ]);
                        }
                        self.update(Message::RefreshTick)
                    }
                    Err(e) => self.notify_toast(e, true),
                }
            }
            Message::CancelRunningTask => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .cancel_task(&tid)
                                .map(|_| "已发送停止信号".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ApprovalDecided,
                )
            }

            // Right Inspector
            Message::SelectDiffFile(turn, path) => {
                self.state.right_open = true;
                self.state.inspector_tab = InspectorTab::Changes;
                self.state.selected_diff_path = path.clone();
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let p2 = path.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            client
                                .get_change_diff(&tid, turn, &p2)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")));
                        (path, res)
                    },
                    |(p, r)| Message::DiffLoaded(p, r),
                )
            }
            Message::DiffLoaded(_path, Ok(diff)) => {
                self.state.active_diff = Some(diff);
                Task::none()
            }
            Message::DiffLoaded(_, Err(e)) => self.notify_toast(e, true),
            Message::LoadWorkspaceFiles => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    let ws = self.state.active_workspace();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || list_repo_files(&ws, 300))
                                .await
                                .unwrap_or_default()
                        },
                        Message::WorkspaceFilesLoaded,
                    );
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.list_workspace_files(&tid).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::WorkspaceFilesLoaded,
                )
            }
            Message::WorkspaceFilesLoaded(files) => {
                self.state.workspace_files = files;
                Task::none()
            }
            Message::PreviewFile(path) => {
                self.state.right_open = true;
                self.state.inspector_tab = InspectorTab::Preview;
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    let ws = self.state.active_workspace();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let text = read_repo_file_text(&ws, &path);
                                let bytes = text.len();
                                Ok(WorkspaceDoc {
                                    path,
                                    version: String::new(),
                                    bytes,
                                    line_ending: "\n".into(),
                                    truncated: false,
                                    binary: false,
                                    editable: true,
                                    text,
                                })
                            })
                            .await
                            .unwrap_or_else(|e| Err(format!("{e}")))
                        },
                        Message::WorkspaceDocLoaded,
                    );
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .read_workspace_doc(&tid, &path)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::WorkspaceDocLoaded,
                )
            }
            Message::WorkspaceDocLoaded(Ok(doc)) => {
                self.state.preview_doc = Some(doc);
                Task::none()
            }
            Message::WorkspaceDocLoaded(Err(e)) => self.notify_toast(e, true),
            Message::TogglePreviewMarkdown => {
                self.state.preview_markdown_mode = !self.state.preview_markdown_mode;
                Task::none()
            }

            // FlowView
            Message::LoadTaskFrames => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                self.state.flow.loading = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.get_task_frames(&tid).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::TaskFramesLoaded,
                )
            }
            Message::TaskFramesLoaded(frames) => {
                self.state.flow.loading = false;
                self.state.flow.frames = frames;
                Task::none()
            }
            Message::SelectFlowTurn(t) => {
                self.state.flow.selected_turn = t;
                self.state.flow.selected_frame_id = None;
                Task::none()
            }
            Message::SelectFlowFrame(id) => {
                self.state.flow.selected_frame_id = id;
                Task::none()
            }

            // Observer Drawer
            Message::ObserverStateLoaded(Ok(obs)) => {
                self.state.observer.loading = false;
                self.state.observer.state = Some(obs);
                Task::none()
            }
            Message::ObserverStateLoaded(Err(_)) => {
                self.state.observer.loading = false;
                Task::none()
            }
            Message::ObserverDraftChanged(v) => {
                self.state.observer.draft = v;
                Task::none()
            }
            Message::ObserverInspectNow => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .trigger_observer_inspect(&tid, "manual")
                                .map(|_| "已触发蓝图观察者巡检".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ObserverActionDone,
                )
            }
            Message::ObserverSendChat => {
                let prompt = self.state.observer.draft.trim().to_string();
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                if prompt.is_empty() {
                    return Task::none();
                }
                self.state.observer.draft.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .send_observer_chat(&tid, &prompt)
                                .map(|_| "已向观察者发送指示".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ObserverActionDone,
                )
            }
            Message::ObserverToggleAutoInspect => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let next = !self
                    .state
                    .observer
                    .state
                    .as_ref()
                    .map(|s| s.config.auto_inspect)
                    .unwrap_or(false);
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .patch_observer_config(json!({ "autoInspect": next }))
                                .map(|_| {
                                    if next {
                                        "已开启观察者自动巡检".into()
                                    } else {
                                        "已关闭观察者自动巡检".into()
                                    }
                                })
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ObserverActionDone,
                )
            }
            Message::ObserverDismissSuggestion(sid) => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .dismiss_observer_suggestion(&tid, &sid)
                                .map(|_| "已忽略该建议".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ObserverActionDone,
                )
            }
            Message::ObserverInterjectSuggestion(text) => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .interject_task(&tid, &text)
                                .map(|_| "已将观察者纠偏注入主会话".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ObserverActionDone,
                )
            }
            Message::ObserverActionDone(res) => match res {
                Ok(m) => Task::batch([self.notify_toast(m, false), self.load_observer_state()]),
                Err(e) => self.notify_toast(e, true),
            },

            // Blueprint Workbench
            Message::SelectBlueprintTab(t) => {
                self.state.blueprint.tab = Some(t);
                Task::none()
            }
            Message::LoadBlueprint => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                self.state.blueprint.loading = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let summary = client.get_blueprint_state(&ws)?;
                            let kg = client.get_blueprint_kg(&ws)?;
                            Ok((summary, kg))
                        })
                        .await
                        .map_err(|e| format!("{e}"))
                        .and_then(|r: anyhow::Result<_>| r.map_err(|e| format!("{e:#}")))
                    },
                    Message::BlueprintLoaded,
                )
            }
            Message::BlueprintLoaded(Ok((summary, kg))) => {
                self.state.blueprint.loading = false;
                if self.state.blueprint.active_graph_id.is_empty() {
                    if let Some((gid, _)) = summary.graphs.first() {
                        self.state.blueprint.active_graph_id = gid.clone();
                    }
                }
                self.state.blueprint.summary = Some(summary);
                self.state.blueprint.kg = Some(kg);
                Task::none()
            }
            Message::BlueprintLoaded(Err(e)) => {
                self.state.blueprint.loading = false;
                self.notify_toast(format!("加载蓝图失败: {e}"), true)
            }
            Message::SelectBlueprintGraph(gid) => {
                self.state.blueprint.active_graph_id = gid.clone();
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .get_blueprint_graph(&ws, &gid)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintGraphLoaded,
                )
            }
            Message::BlueprintGraphLoaded(Ok(graph)) => {
                if let Some(kg) = &mut self.state.blueprint.kg {
                    kg.kg = graph;
                }
                Task::none()
            }
            Message::BlueprintGraphLoaded(Err(e)) => self.notify_toast(e, true),
            Message::SelectBlueprintNode(nid) => {
                self.state.blueprint.selected_node_id = nid.clone();
                let (Some(client), Some(id)) = (self.state.client.clone(), nid) else {
                    return Task::none();
                };
                let anchor = self
                    .state
                    .blueprint
                    .kg
                    .as_ref()
                    .and_then(|kg| kg.kg.nodes.iter().find(|n| n.id == id))
                    .and_then(|n| n.anchors.first().cloned());
                let Some(anchor_str) = anchor else {
                    self.state.blueprint.node_source = "该实体暂无绑定代码锚点".into();
                    return Task::none();
                };
                let (path, l1, l2) = parse_anchor_spec(&anchor_str);
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .get_blueprint_source(&ws, &path, l1, l2)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintNodeSourceLoaded,
                )
            }
            Message::BlueprintNodeSourceLoaded(Ok(src)) => {
                self.state.blueprint.node_source = src;
                Task::none()
            }
            Message::BlueprintNodeSourceLoaded(Err(e)) => {
                self.state.blueprint.node_source = e;
                Task::none()
            }
            Message::BlueprintAutoLayout => {
                if let Some(kg) = &mut self.state.blueprint.kg {
                    let pos = auto_layout_blueprint_nodes(&kg.kg.nodes, &kg.kg.edges);
                    for n in &mut kg.kg.nodes {
                        if let Some(&(x, y)) = pos.get(&n.id) {
                            n.x = Some(x);
                            n.y = Some(y);
                        }
                    }
                }
                self.notify_toast("已完成拓扑自动排版", false)
            }
            Message::BlueprintZoom(z) => {
                self.state.blueprint.zoom = z.clamp(0.45, 2.0);
                Task::none()
            }
            Message::BlueprintNewGraphTitleChanged(v) => {
                self.state.blueprint.new_graph_title = v;
                Task::none()
            }
            Message::BlueprintCreateGraph => {
                let title = self.state.blueprint.new_graph_title.trim().to_string();
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                if title.is_empty() {
                    return Task::none();
                }
                self.state.blueprint.new_graph_title.clear();
                let ws = self.state.active_workspace();
                let id = title.to_lowercase().replace(' ', "-");
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .create_blueprint_graph(&ws, &id, &title)
                                .map(|_| format!("已创建蓝图画布「{title}」"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintVerify => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .verify_blueprint(&ws)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintApplyAllInbox => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .apply_all_blueprint_inbox(&ws)
                                .map(|n| format!("已合入 {n} 条观察者发现"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintDeleteInbox(id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .delete_blueprint_inbox(&ws, &id)
                                .map(|_| "已移除收件箱条目".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintActionDone(res) => match res {
                Ok(msg) => {
                    self.state.blueprint.status_banner = msg.clone();
                    Task::batch([self.notify_toast(msg, false), self.update(Message::LoadBlueprint)])
                }
                Err(e) => self.notify_toast(e, true),
            },

            // Git Workbench
            Message::SelectGitTab(t) => {
                self.state.git.tab = Some(t);
                Task::none()
            }
            Message::LoadGit => {
                let ws = self.state.active_workspace();
                self.state.git.loading = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let snap = read_git_snapshot(&ws);
                            let files = list_repo_files(&ws, 20_000);
                            (snap, files)
                        })
                        .await
                        .unwrap_or_else(|_| (GitSnapshot::default(), Vec::new()))
                    },
                    |(s, f)| Message::GitLoaded(s, f),
                )
            }
            Message::GitLoaded(snap, files) => {
                self.state.git.loading = false;
                self.state.git.snapshot = Some(snap);
                self.state.git.repo_files = files;
                Task::none()
            }
            Message::GitFilterChanged(v) => {
                self.state.git.filter = v;
                Task::none()
            }
            Message::GitCommitMsgChanged(v) => {
                self.state.git.commit_message = v;
                Task::none()
            }
            Message::GitStageFile(path) => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_stage_file(&ws, &path)
                                .map(|_| format!("已暂存 {path}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitUnstageFile(path) => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_unstage_file(&ws, &path)
                                .map(|_| format!("已取消暂存 {path}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitStageAll => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_stage_all(&ws)
                                .map(|_| "已全部暂存".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitCommitSubmit => {
                let msg = self.state.git.commit_message.trim().to_string();
                if msg.is_empty() {
                    return self.notify_toast("请输入提交说明", true);
                }
                self.state.git.commit_message.clear();
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_commit(&ws, &msg).map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitCheckout(branch) => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_checkout_branch(&ws, &branch)
                                .map(|_| format!("已切换分支：{branch}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitFetch => self.run_git_op(|ws| git_fetch(&ws)),
            Message::GitPull => self.run_git_op(|ws| git_pull(&ws)),
            Message::GitPush => self.run_git_op(|ws| git_push(&ws)),
            Message::GitStashPush => self.run_git_op(|ws| git_stash_push(&ws, "QuickAgent stash")),
            Message::GitStashApply(r) => self.run_git_op(move |ws| git_stash_apply(&ws, &r)),
            Message::GitStashPop(r) => self.run_git_op(move |ws| git_stash_pop(&ws, &r)),
            Message::GitStashDrop(r) => self.run_git_op(move |ws| git_stash_drop(&ws, &r)),
            Message::GitSelectCommit(hash) => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            read_git_commit_detail(&ws, &hash).map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitCommitDetailLoaded,
                )
            }
            Message::GitCommitDetailLoaded(Ok(detail)) => {
                self.state.git.active_diff_title = format!("Commit {}", detail.hash);
                let hash = detail.hash.clone();
                let first_file = detail.files.first().map(|(f, _, _)| f.clone());
                self.state.git.selected_commit = Some(detail);
                if let Some(rel) = first_file {
                    let ws = self.state.active_workspace();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let d = read_git_commit_file_diff(&ws, &hash, &rel);
                                (format!("{hash} · {rel}"), d)
                            })
                            .await
                            .unwrap_or_default()
                        },
                        |(t, d)| Message::GitDiffLoaded(t, d),
                    );
                }
                Task::none()
            }
            Message::GitCommitDetailLoaded(Err(e)) => self.notify_toast(e, true),
            Message::GitSelectWorkingDiff(path, staged) => {
                self.state.git.selected_commit = None;
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let d = read_git_file_diff_scoped(&ws, &path, staged);
                            (path, d)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(t, d)| Message::GitDiffLoaded(t, d),
                )
            }
            Message::GitDiffLoaded(title, diff) => {
                self.state.git.active_diff_title = title;
                self.state.git.active_diff_text = diff;
                Task::none()
            }
            Message::GitSelectRepoFile(path) => {
                self.state.git.tab = Some(GitTab::Files);
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let content = read_repo_file_text(&ws, &path);
                            (path, content)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(p, c)| Message::GitRepoFileLoaded(p, c),
                )
            }
            Message::GitRepoFileLoaded(path, text) => {
                self.state.git.active_file_path = path;
                self.state.git.active_file_text = text;
                Task::none()
            }
            Message::GitSendFileToChat(path) => {
                self.state.active_dock = ActiveDock::Home;
                if !self.state.draft.is_empty() {
                    self.state.draft.push(' ');
                }
                self.state.draft.push_str(&format!("@{path} "));
                self.notify_toast(format!("已将 @{path} 插入对话输入框"), false)
            }
            Message::GitOpDone(res) => match res {
                Ok(m) => Task::batch([self.notify_toast(m, false), self.update(Message::LoadGit)]),
                Err(e) => self.notify_toast(e, true),
            },

            // Daily Report
            Message::SelectDailyReportTab(t) => {
                self.state.daily.tab = Some(t);
                Task::none()
            }
            Message::LoadDailyReport => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                self.state.daily.loading = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .get_daily_report_snapshot(&ws)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportLoaded,
                )
            }
            Message::DailyReportLoaded(Ok(snap)) => {
                self.state.daily.loading = false;
                if self.state.daily.draft_date.is_empty() {
                    self.state.daily.draft_date = snap.draft_date.clone();
                }
                if self.state.daily.calendar_month.is_empty() && snap.draft_date.len() >= 7 {
                    self.state.daily.calendar_month = snap.draft_date[..7].to_string();
                }
                if self.state.daily.draft_project.is_empty() {
                    self.state.daily.draft_project = snap.draft_project.clone();
                    self.state.daily.project_filter = snap.draft_project.clone();
                }
                if self.state.daily.draft_work.is_empty() {
                    self.state.daily.draft_work = snap.draft_work.clone();
                    self.state.daily.work_editor = text_editor::Content::with_text(&snap.draft_work);
                }
                if self.state.daily.draft_problems.is_empty() && !snap.draft_problems.is_empty() {
                    self.state.daily.draft_problems = snap.draft_problems.clone();
                    self.state.daily.problems_editor =
                        text_editor::Content::with_text(&snap.draft_problems);
                }
                if self.state.daily.draft_remark.is_empty() && !snap.draft_remark.is_empty() {
                    self.state.daily.draft_remark = snap.draft_remark.clone();
                    self.state.daily.remark_editor =
                        text_editor::Content::with_text(&snap.draft_remark);
                }
                self.state.daily.draft_overtime = snap.overtime_hours;
                self.state.daily.draft_leave = snap.leave_hours;
                if snap.draft_reimbursement > 0.0 && self.state.daily.draft_reimbursement.is_empty() {
                    self.state.daily.draft_reimbursement =
                        format!("{:.2}", snap.draft_reimbursement);
                }
                if self.state.daily.draft_reimbursement_reason.is_empty() {
                    self.state.daily.draft_reimbursement_reason =
                        snap.draft_reimbursement_reason.clone();
                }
                if self.state.daily.auth_url.is_empty() {
                    self.state.daily.auth_url = snap.base_url.clone();
                }
                if !self.state.daily.guide_dirty {
                    self.state.daily.guide_text = snap.guide_content.clone();
                    self.state.daily.guide_editor =
                        text_editor::Content::with_text(&snap.guide_content);
                }
                self.state.daily.draft_report_id = snap.draft_report_id.clone();
                self.state.daily.snapshot = Some(snap);
                Task::none()
            }
            Message::DailyReportLoaded(Err(e)) => {
                self.state.daily.loading = false;
                self.notify_toast(format!("加载日报失败: {e}"), true)
            }
            Message::DailyReportFieldChanged(field, val) => {
                match field {
                    DailyField::Date => {
                        if val.len() >= 7 {
                            self.state.daily.calendar_month = val[..7].to_string();
                        }
                        self.state.daily.draft_date = val;
                    }
                    DailyField::Reimbursement => self.state.daily.draft_reimbursement = val,
                    DailyField::ReimbursementReason => {
                        self.state.daily.draft_reimbursement_reason = val;
                    }
                    DailyField::BaseUrl => self.state.daily.auth_url = val,
                    DailyField::Username => self.state.daily.auth_user = val,
                    DailyField::Password => self.state.daily.auth_pass = val,
                    DailyField::Token => self.state.daily.auth_token = val,
                }
                Task::none()
            }
            Message::DailyReportToggleProjectPicker => {
                self.state.daily.project_picker_open = !self.state.daily.project_picker_open;
                if self.state.daily.project_picker_open {
                    self.state.daily.project_filter = self.state.daily.draft_project.clone();
                }
                Task::none()
            }
            Message::DailyReportProjectFilterChanged(val) => {
                self.state.daily.project_filter = val.clone();
                self.state.daily.draft_project = val;
                self.state.daily.project_picker_open = true;
                Task::none()
            }
            Message::DailyReportPickProject(name) => {
                self.state.daily.draft_project = name.clone();
                self.state.daily.project_filter = name;
                self.state.daily.project_picker_open = false;
                Task::none()
            }
            Message::DailyReportWorkAction(action) => {
                self.state.daily.work_editor.perform(action);
                self.state.daily.draft_work = self.state.daily.work_editor.text();
                Task::none()
            }
            Message::DailyReportProblemsAction(action) => {
                self.state.daily.problems_editor.perform(action);
                self.state.daily.draft_problems = self.state.daily.problems_editor.text();
                Task::none()
            }
            Message::DailyReportRemarkAction(action) => {
                self.state.daily.remark_editor.perform(action);
                self.state.daily.draft_remark = self.state.daily.remark_editor.text();
                Task::none()
            }
            Message::DailyReportGuideAction(action) => {
                let edited = action.is_edit();
                self.state.daily.guide_editor.perform(action);
                if edited {
                    self.state.daily.guide_text = self.state.daily.guide_editor.text();
                    self.state.daily.guide_dirty = true;
                }
                Task::none()
            }
            Message::DailyReportSetOvertime(h) => {
                self.state.daily.draft_overtime = h;
                Task::none()
            }
            Message::DailyReportSetLeave(h) => {
                self.state.daily.draft_leave = h;
                Task::none()
            }
            Message::DailyReportShiftMonth(delta) => {
                let cur = if self.state.daily.calendar_month.is_empty() {
                    "2026-11".to_string()
                } else {
                    self.state.daily.calendar_month.clone()
                };
                self.state.daily.calendar_month = shift_calendar_month(&cur, delta);
                Task::none()
            }
            Message::DailyReportSelectDate(date) => {
                self.state.daily.draft_date = date.clone();
                if date.len() >= 7 {
                    self.state.daily.calendar_month = date[..7].to_string();
                }
                self.state.daily.tab = Some(DailyReportTab::Compose);
                if let Some(snap) = &self.state.daily.snapshot {
                    if let Some(row) = snap.reports.iter().find(|r| r.report_date == date) {
                        self.load_report_into_form(row.clone());
                    } else {
                        self.state.daily.draft_report_id = None;
                    }
                }
                Task::none()
            }
            Message::DailyReportLoadHistoryRow(id) => {
                if let Some(row) = self
                    .state
                    .daily
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.reports.iter().find(|r| r.id == id).cloned())
                {
                    self.load_report_into_form(row);
                    self.state.daily.tab = Some(DailyReportTab::Compose);
                }
                Task::none()
            }
            Message::DailyReportCarryYesterday => {
                if let Some(prev) = self
                    .state
                    .daily
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.reports.first())
                {
                    let carry = prev
                        .projects
                        .iter()
                        .map(|(_, _, work)| work.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if let Some((_, proj, _)) = prev.projects.first() {
                        if self.state.daily.draft_project.trim().is_empty() {
                            self.state.daily.draft_project = proj.clone();
                            self.state.daily.project_filter = proj.clone();
                        }
                    }
                    if !carry.is_empty() {
                        self.state.daily.draft_work = carry.clone();
                        self.state.daily.work_editor = text_editor::Content::with_text(&carry);
                        return self.notify_toast("已带入上一条历史日报内容", false);
                    }
                }
                self.notify_toast("暂无可续写的历史日报", false)
            }
            Message::DailyReportSaveDraft => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let payload = self.build_daily_payload();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .daily_report_save_draft(&payload)
                                .map(|_| "已保存日报草稿".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportSubmit => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let payload = self.build_daily_payload();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .daily_report_submit(&payload)
                                .map(|_| "日报已提交".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportSaveGuide => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.daily.guide_dirty = false;
                let content = self.state.daily.guide_text.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .daily_report_save_guide(&content)
                                .map(|_| "已保存 guide.md 写作规范".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportLogin => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let url = self.state.daily.auth_url.trim().to_string();
                let token = self.state.daily.auth_token.trim().to_string();
                let user = self.state.daily.auth_user.trim().to_string();
                let pass = self.state.daily.auth_pass.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            if !token.is_empty() {
                                client.daily_report_login_token(&url, &token)
                            } else {
                                client.daily_report_login(&url, &user, &pass)
                            }
                            .map(|_| "日报系统登录成功".into())
                            .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportLogout => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .daily_report_logout()
                                .map(|_| "已退出日报登录".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportOpDone(res) => match res {
                Ok(m) => Task::batch([
                    self.notify_toast(m, false),
                    self.update(Message::LoadDailyReport),
                ]),
                Err(e) => self.notify_toast(e, true),
            },

            // SSH Workbench
            Message::SelectSshTab(t) => {
                self.state.ssh.tab = Some(t);
                if t == SshTab::Sftp && self.state.ssh.sftp_entries.is_empty() {
                    let dir = self.state.ssh.sftp_dir.clone();
                    return self.update(Message::SshSftpList(dir));
                }
                Task::none()
            }
            Message::LoadSsh => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.ssh.loading = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let servers = client.list_ssh_servers().unwrap_or_default();
                            let streams = client.list_ssh_ai_streams().unwrap_or_default();
                            (servers, streams)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(s, a)| Message::SshLoaded(s, a),
                )
            }
            Message::SshLoaded(servers, streams) => {
                self.state.ssh.loading = false;
                if self.state.ssh.selected_id.is_none() {
                    if let Some(first) = servers.first() {
                        self.state.ssh.selected_id = Some(first.id.clone());
                    }
                }
                self.state.ssh.servers = servers;
                self.state.ssh.ai_streams = streams;
                if let Some(id) = self.state.ssh.selected_id.clone() {
                    return self.update(Message::SelectSshServer(id));
                }
                Task::none()
            }
            Message::SelectSshServer(id) => {
                self.state.ssh.selected_id = Some(id.clone());
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.list_ssh_history(&id).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::SshHistoryLoaded,
                )
            }
            Message::SshHistoryLoaded(h) => {
                self.state.ssh.history = h;
                Task::none()
            }
            Message::SshTestServer(id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            match client.test_ssh_server_checked(&id) {
                                Ok(Ok(srv)) => Ok(format!("SSH 连接正常：{} ({})", srv.name, srv.host)),
                                Ok(Err((_, fp))) => Err(format!("主机指纹待信任：{fp}")),
                                Err(e) => Err(format!("{e:#}")),
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshSftpList(path) => {
                let (Some(client), Some(id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .list_ssh_sftp(&id, &path)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshSftpLoaded,
                )
            }
            Message::SshSftpLoaded(Ok((dir, entries))) => {
                self.state.ssh.sftp_dir = dir;
                self.state.ssh.sftp_entries = entries;
                Task::none()
            }
            Message::SshSftpLoaded(Err(e)) => self.notify_toast(e, true),
            Message::SshSftpPreview(path) => {
                let (Some(client), Some(id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .preview_ssh_sftp(&id, &path)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshSftpPreviewLoaded,
                )
            }
            Message::SshSftpPreviewLoaded(Ok(txt)) => {
                self.state.ssh.sftp_preview = txt;
                Task::none()
            }
            Message::SshSftpPreviewLoaded(Err(e)) => self.notify_toast(e, true),
            Message::SshNewFieldChanged(f, v) => {
                match f {
                    SshField::Name => self.state.ssh.new_name = v,
                    SshField::Host => self.state.ssh.new_host = v,
                    SshField::Port => self.state.ssh.new_port = v,
                    SshField::Username => self.state.ssh.new_user = v,
                    SshField::Password => self.state.ssh.new_pass = v,
                }
                Task::none()
            }
            Message::SshCreateServer => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let host = self.state.ssh.new_host.trim().to_string();
                if host.is_empty() {
                    return self.notify_toast("请填写 SSH 主机地址", true);
                }
                let name = if self.state.ssh.new_name.trim().is_empty() {
                    host.clone()
                } else {
                    self.state.ssh.new_name.trim().to_string()
                };
                let port: u16 = self.state.ssh.new_port.trim().parse().unwrap_or(22);
                let user = self.state.ssh.new_user.trim().to_string();
                let pass = self.state.ssh.new_pass.clone();
                self.state.ssh.new_name.clear();
                self.state.ssh.new_host.clear();
                self.state.ssh.new_pass.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let srv = client
                                .create_ssh_server(&json!({
                                    "name": name,
                                    "host": host,
                                    "port": port,
                                    "username": user,
                                    "authType": "password",
                                    "requireApproval": true
                                }))
                                .map_err(|e| format!("{e:#}"))?;
                            if !pass.is_empty() {
                                let _ = client.set_ssh_credential(&srv.id, &pass);
                            }
                            Ok(format!("已添加 SSH 主机：{}", srv.name))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshOpDone(res) => match res {
                Ok(m) => Task::batch([self.notify_toast(m, false), self.update(Message::LoadSsh)]),
                Err(e) => self.notify_toast(e, true),
            },

            // Office Studio & Skills
            Message::LoadOfficeRecents => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.list_recent_office_docs(Some(&ws)).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::OfficeRecentsLoaded,
                )
            }
            Message::OfficeRecentsLoaded(docs) => {
                self.state.office_recents = docs;
                Task::none()
            }
            Message::OpenOfficePath(path) => {
                let _ = open_path_in_os(Path::new(&path));
                self.notify_toast(format!("已打开文档 {path}"), false)
            }
            Message::RevealOfficeFolder(path) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let _ = client.reveal_office_folder(&path);
                self.notify_toast("已在文件管理器中定位目录", false)
            }
            Message::LoadPluginsInventory => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .get_plugins_inventory()
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::PluginsInventoryLoaded,
                )
            }
            Message::PluginsInventoryLoaded(Ok(inv)) => {
                self.state.studio_catalog = build_studio_catalog(&inv.packages);
                self.state.plugins_inventory = Some(inv);
                Task::none()
            }
            Message::PluginsInventoryLoaded(Err(e)) => self.notify_toast(e, true),
            Message::ToggleSkillPackage(id, enabled) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .set_skill_package_enabled(&id, enabled)
                                .map(|_| {
                                    if enabled {
                                        "已启用技能包".into()
                                    } else {
                                        "已停用技能包".into()
                                    }
                                })
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SkillOpDone,
                )
            }
            Message::ReloadSkillPackage(id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .reload_skill_package(&id)
                                .map(|_| "已重载技能包".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SkillOpDone,
                )
            }
            Message::SkillInstallPathChanged(v) => {
                self.state.skill_install_path = v;
                Task::none()
            }
            Message::InstallSkillPackage => {
                let path = self.state.skill_install_path.trim().to_string();
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                if path.is_empty() {
                    return Task::none();
                }
                self.state.skill_install_path.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            if path.starts_with("http://") || path.starts_with("https://") {
                                client.connect_remote_skill_package(&path, "")
                            } else {
                                client.install_skill_package(&path)
                            }
                            .map(|_| "技能包安装成功".into())
                            .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SkillOpDone,
                )
            }
            Message::OpenPluginPage(page) => {
                if page.is_some() {
                    self.state.active_dock = ActiveDock::Plugins;
                }
                self.state.active_plugin_page = page.clone();
                if page.as_deref() == Some("daily-report") {
                    return self.update(Message::LoadDailyReport);
                }
                Task::none()
            }
            Message::SkillOpDone(res) => match res {
                Ok(m) => Task::batch([
                    self.notify_toast(m, false),
                    self.update(Message::LoadPluginsInventory),
                ]),
                Err(e) => self.notify_toast(e, true),
            },

            // Modals: Settings / History / Memory / Notes
            Message::SelectSettingsTab(t) => {
                self.state.settings_tab = t;
                Task::none()
            }
            Message::FullSettingsLoaded(Ok(fs)) => {
                let was_dirty = self.state.settings_draft.dirty;
                self.state.settings_draft.load_from(&fs);
                if was_dirty && !self.state.settings_draft.providers.is_empty() {
                    self.state.settings_draft.editing_provider_idx = Some(0);
                    self.state.settings_draft.dirty = true;
                }
                self.state.full_settings = Some(fs);
                Task::none()
            }
            Message::FullSettingsLoaded(Err(_)) => Task::none(),
            Message::ShellStatusLoaded(Ok(sh)) => {
                self.state.shell_setup.busy = false;
                if !sh.available && !sh.error.is_empty() {
                    self.state.shell_setup.error = sh.error.clone();
                } else {
                    self.state.shell_setup.error.clear();
                }
                self.state.shell_status = Some(sh);
                Task::none()
            }
            Message::ShellStatusLoaded(Err(e)) => {
                self.state.shell_setup.busy = false;
                self.state.shell_setup.error = e;
                Task::none()
            }
            Message::DetectShellNow => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.get_shell_status().map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ShellStatusLoaded,
                )
            }
            Message::HistoryQueryChanged(q) => {
                self.state.history_query = q;
                Task::none()
            }
            Message::SelectHistoryTab(tab) => {
                self.state.history_tab = tab;
                Task::none()
            }
            Message::SelectHistoryScope(scope) => {
                self.state.history_scope = scope;
                self.update(Message::SearchHistorySubmit)
            }
            Message::SearchHistorySubmit => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let q = self.state.history_query.clone();
                let date_filter = self.state.history_selected_date.clone();
                let month_arg = if self.state.history_month.is_empty() {
                    None
                } else {
                    Some(self.state.history_month.clone())
                };
                let tid = match self.state.history_scope {
                    HistoryScope::Session => self.state.active_task_id.clone(),
                    HistoryScope::All => None,
                };
                let c2 = client.clone();
                let tid2 = tid.clone();
                let load_msgs = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let msgs = client
                                .search_history_messages(tid.as_deref(), &q, date_filter.as_deref())
                                .unwrap_or_default();
                            let media = client
                                .search_history_media(tid.as_deref(), "all", &q)
                                .unwrap_or_default();
                            (msgs, media)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(m, md)| Message::HistoryLoaded(m, md),
                );
                let load_cal = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            c2.get_history_dates(tid2.as_deref(), month_arg.as_deref())
                                .unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::HistoryCalendarLoaded,
                );
                Task::batch([load_msgs, load_cal])
            }
            Message::PickWorkspaceFolder => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_folder_dialog)
                        .await
                        .unwrap_or(None)
                },
                Message::WorkspaceFolderPicked,
            ),
            Message::WorkspaceFolderPicked(folder) => {
                if let Some(path) = folder {
                    if self.state.new_project_title.trim().is_empty() {
                        self.state.new_project_title = workspace_basename(&path);
                    }
                    self.state.new_project_path = path;
                }
                Task::none()
            }
            Message::HistoryLoaded(msgs, media) => {
                self.state.history_messages = msgs;
                self.state.history_media = media;
                Task::none()
            }
            Message::JumpToHistoryTask(tid) => {
                self.state.active_modal = None;
                self.state.lightbox = None;
                self.state.active_dock = ActiveDock::Home;
                self.state.hero_mode = false;
                self.update(Message::SelectTask(tid))
            }

            // Keyboard shortcuts
            Message::KeyShortcut(key) => match key {
                ShortcutKey::Escape => {
                    if self.state.lightbox.is_some() {
                        self.state.lightbox = None;
                    } else if self.state.confirm_dialog.is_some() {
                        self.state.confirm_dialog = None;
                    } else if self.state.rename_dialog.is_some() {
                        self.state.rename_dialog = None;
                    } else if self.state.active_modal.is_some() {
                        self.state.active_modal = None;
                    } else if self.state.open_row_menu.is_some() {
                        self.state.open_row_menu = None;
                    } else if self.state.sidebar_search_open {
                        self.state.sidebar_search_open = false;
                        self.state.sidebar_search.clear();
                        self.state.search_snippets.clear();
                    } else if self.state.model_menu_open {
                        self.state.model_menu_open = false;
                    } else if self.state.select_mode {
                        self.state.select_mode = false;
                    }
                    Task::none()
                }
                ShortcutKey::FocusSearch => {
                    self.state.active_dock = ActiveDock::Home;
                    self.state.sidebar_collapsed = false;
                    self.state.sidebar_search_open = true;
                    Task::none()
                }
                ShortcutKey::OpenHistory => {
                    self.update(Message::OpenModal(ModalKind::History))
                }
            },

            // Companion CodeChatDock (G03)
            Message::ToggleCodeChatDock => {
                self.state.code_chat.open = !self.state.code_chat.open;
                if self.state.code_chat.open {
                    if self.state.right_panel_width < 340.0 {
                        self.state.right_panel_width = 380.0;
                    }
                    if let Some(tid) = self.state.code_chat.task_id.clone() {
                        return self.update(Message::CodeChatSelectTask(tid));
                    }
                }
                Task::none()
            }
            Message::OpenCodeChatDock => {
                self.state.code_chat.open = true;
                if self.state.right_panel_width < 340.0 {
                    self.state.right_panel_width = 380.0;
                }
                if let Some(tid) = self.state.code_chat.task_id.clone() {
                    return self.update(Message::CodeChatSelectTask(tid));
                }
                Task::none()
            }
            Message::CodeChatSetMode(mode) => {
                self.state.code_chat.mode = Some(mode);
                Task::none()
            }
            Message::CodeChatToggleSessions => {
                self.state.code_chat.sessions_open = !self.state.code_chat.sessions_open;
                Task::none()
            }
            Message::CodeChatSessionQueryChanged(q) => {
                self.state.code_chat.session_query = q;
                Task::none()
            }
            Message::CodeChatSessionScopeChanged(scope) => {
                self.state.code_chat.session_scope = scope;
                Task::none()
            }
            Message::CodeChatNewSession => {
                self.state.code_chat.task_id = None;
                self.state.code_chat.events.clear();
                self.state.code_chat.blocks.clear();
                self.state.code_chat.sessions_open = false;
                Task::none()
            }
            Message::CodeChatSelectTask(task_id) => {
                self.state.code_chat.task_id = Some(task_id.clone());
                self.state.code_chat.sessions_open = false;
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let events = client.get_task_events(&task_id).unwrap_or_default();
                            (task_id, events)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(task_id, events)| Message::CodeChatEventsLoaded { task_id, events },
                )
            }
            Message::CodeChatEventsLoaded { task_id, events } => {
                if self.state.code_chat.task_id.as_deref() == Some(task_id.as_str()) {
                    self.state.code_chat.blocks = build_transcript_blocks(&events);
                    self.state.code_chat.events = events;
                }
                Task::none()
            }
            Message::CodeChatDraftChanged(v) => {
                self.state.code_chat.draft = v;
                Task::none()
            }
            Message::CodeChatDismissContext(id) => {
                self.state.code_chat.dismissed_context_id = Some(id);
                Task::none()
            }
            Message::CodeChatOpenInMain(tid) => {
                self.state.active_dock = ActiveDock::Home;
                self.state.hero_mode = false;
                self.update(Message::SelectTask(tid))
            }
            Message::CodeChatSend => {
                let raw = self.state.code_chat.draft.trim().to_string();
                if raw.is_empty() || self.state.code_chat.sending {
                    return Task::none();
                }
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let prompt = if let Some(ctx) = self.state.active_studio_context() {
                    format!("[当前视图上下文：{}]\n{}\n\n{}", ctx.badge, ctx.prompt_text, raw)
                } else {
                    raw
                };
                self.state.code_chat.draft.clear();
                self.state.code_chat.sending = true;
                let existing_id = self.state.code_chat.task_id.clone();
                let ws = self.state.active_workspace();
                let perm = self.state.permission_mode.clone();
                let effort = self.state.reasoning_effort.clone();
                let mode = if self.state.code_chat.mode == Some(SidebarMode::Chat) {
                    "chat"
                } else {
                    "code"
                };

                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let tid = match existing_id {
                                Some(id) => id,
                                None => match client.create_session(Some(&ws), mode) {
                                    Ok(id) => id,
                                    Err(e) => {
                                        return (String::new(), Err(format!("创建会话失败: {e:#}")));
                                    }
                                },
                            };
                            let res = client
                                .send_prompt(&tid, &prompt, &perm, Vec::new(), Some(&effort), false)
                                .map_err(|e| format!("发送失败: {e:#}"));
                            (tid, res)
                        })
                        .await
                        .unwrap_or_else(|e| (String::new(), Err(format!("{e}"))))
                    },
                    |(task_id, result)| Message::CodeChatSent { task_id, result },
                )
            }
            Message::CodeChatSent { task_id, result } => {
                self.state.code_chat.sending = false;
                match result {
                    Ok(()) => {
                        if !task_id.is_empty() {
                            self.state.code_chat.task_id = Some(task_id.clone());
                            return Task::batch([
                                self.update(Message::CodeChatSelectTask(task_id)),
                                self.update(Message::RefreshTick),
                            ]);
                        }
                        self.update(Message::RefreshTick)
                    }
                    Err(e) => self.notify_toast(e, true),
                }
            }
            Message::CodeChatStop => {
                let (Some(client), Some(tid)) = (
                    self.state.client.clone(),
                    self.state.code_chat.task_id.clone(),
                ) else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .cancel_task(&tid)
                                .map(|_| "已停止伴随助手任务".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ApprovalDecided,
                )
            }

            // Dock #2 Workbench Dual Mode + SkillWorkbench (G04)
            Message::SelectWorkbenchMode(mode) => {
                self.state.workbench_mode = mode;
                match mode {
                    WorkbenchMode::Blueprint => self.update(Message::LoadBlueprint),
                    WorkbenchMode::Flows => self.update(Message::SkillWbLoadDrafts),
                }
            }
            Message::SkillWbLoadDrafts => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.list_workflow_drafts().unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::SkillWbDraftsLoaded,
                )
            }
            Message::SkillWbDraftsLoaded(drafts) => {
                self.state.skill_wb.drafts = drafts;
                if let Some(sel) = self.state.skill_wb.selected_task_id.clone() {
                    if let Some(d) = self
                        .state
                        .skill_wb
                        .drafts
                        .iter()
                        .find(|d| d.source_task == sel)
                    {
                        let did = d.id.clone();
                        self.state.skill_wb.active_draft_id = Some(did.clone());
                        if let Some(client) = self.state.client.clone() {
                            return Task::perform(
                                async move {
                                    tokio::task::spawn_blocking(move || {
                                        let files = client
                                            .get_workflow_draft_files(&did)
                                            .unwrap_or_default();
                                        (did, files)
                                    })
                                    .await
                                    .unwrap_or_default()
                                },
                                |(draft_id, files)| Message::SkillWbDraftFilesLoaded {
                                    draft_id,
                                    files,
                                },
                            );
                        }
                    }
                }
                Task::none()
            }
            Message::SkillWbQueryChanged(q) => {
                self.state.skill_wb.query = q;
                Task::none()
            }
            Message::SkillWbSelectTask(task_id) => {
                self.state.skill_wb.selected_task_id = Some(task_id.clone());
                self.state.skill_wb.loading_programs = true;
                self.state.skill_wb.load_error.clear();
                self.state.skill_wb.programs.clear();
                self.state.skill_wb.selected_turn_idx = 0;
                self.state.skill_wb.selected_file_path = None;
                self.state.skill_wb.draft_files.clear();
                self.state.skill_wb.code_tab = SkillCodeTab::Original;

                let matching_draft = self
                    .state
                    .skill_wb
                    .drafts
                    .iter()
                    .find(|d| d.source_task == task_id)
                    .map(|d| d.id.clone());
                self.state.skill_wb.active_draft_id = matching_draft.clone();

                let Some(client) = self.state.client.clone() else {
                    self.state.skill_wb.loading_programs = false;
                    return Task::none();
                };
                let mut batch = Vec::new();
                let c1 = client.clone();
                let tid = task_id.clone();
                batch.push(Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let res = c1
                                .get_session_programs(&tid)
                                .map_err(|e| format!("{e:#}"));
                            (tid, res)
                        })
                        .await
                        .unwrap_or_else(|e| (String::new(), Err(format!("{e}"))))
                    },
                    |(task_id, programs)| Message::SkillWbProgramsLoaded { task_id, programs },
                ));
                if let Some(did) = matching_draft {
                    batch.push(Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let files = client
                                    .get_workflow_draft_files(&did)
                                    .unwrap_or_default();
                                (did, files)
                            })
                            .await
                            .unwrap_or_default()
                        },
                        |(draft_id, files)| Message::SkillWbDraftFilesLoaded { draft_id, files },
                    ));
                }
                Task::batch(batch)
            }
            Message::SkillWbProgramsLoaded { task_id, programs } => {
                if self.state.skill_wb.selected_task_id.as_deref() == Some(task_id.as_str()) {
                    self.state.skill_wb.loading_programs = false;
                    match programs {
                        Ok(list) => {
                            self.state.skill_wb.programs = list;
                            self.state.skill_wb.load_error.clear();
                        }
                        Err(e) => {
                            self.state.skill_wb.load_error = e;
                        }
                    }
                }
                Task::none()
            }
            Message::SkillWbSelectTurn(idx) => {
                self.state.skill_wb.selected_turn_idx = idx;
                self.state.skill_wb.selected_file_path = None;
                Task::none()
            }
            Message::SkillWbSelectCodeTab(tab) => {
                self.state.skill_wb.code_tab = tab;
                Task::none()
            }
            Message::SkillWbSelectFile(fp) => {
                self.state.skill_wb.selected_file_path = fp;
                Task::none()
            }
            Message::SkillWbDraftFilesLoaded { draft_id, files } => {
                if self.state.skill_wb.active_draft_id.as_deref() == Some(draft_id.as_str()) {
                    if !files.is_empty() && self.state.skill_wb.code_tab == SkillCodeTab::Original {
                        self.state.skill_wb.code_tab = SkillCodeTab::Draft;
                    }
                    self.state.skill_wb.draft_files = files;
                }
                Task::none()
            }
            Message::SkillWbCreateDraft(task_id) => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                self.state.skill_wb.creating_draft = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .create_workflow_draft(&task_id)
                                .map(|title| format!("已创建技能草稿：{title}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SkillWbDraftCreated,
                )
            }
            Message::SkillWbDraftCreated(res) => {
                self.state.skill_wb.creating_draft = false;
                match res {
                    Ok(msg) => Task::batch([
                        self.notify_toast(msg, false),
                        self.update(Message::SkillWbLoadDrafts),
                    ]),
                    Err(e) => self.notify_toast(format!("创建技能草稿失败: {e}"), true),
                }
            }
            Message::SkillWbOpenDraftChat(draft_id) => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .open_workflow_draft_chat(&draft_id)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SkillWbDraftChatOpened,
                )
            }
            Message::SkillWbDraftChatOpened(res) => match res {
                Ok(chat_tid) => {
                    self.state.code_chat.open = true;
                    if self.state.right_panel_width < 360.0 {
                        self.state.right_panel_width = 390.0;
                    }
                    self.update(Message::CodeChatSelectTask(chat_tid))
                }
                Err(e) => self.notify_toast(format!("打开草稿对话失败: {e}"), true),
            },
            Message::SkillWbDistillToBlueprint(task_id) => {
                self.state.workbench_mode = WorkbenchMode::Blueprint;
                self.state.active_dock = ActiveDock::Home;
                self.state.hero_mode = false;
                let prompt = format!(
                    "请复盘历史会话 `{task_id}` 的执行过程与编排代码，提炼成当前项目的架构蓝图节点、关键不变量与最短路径 Playbook。"
                );
                self.update(Message::SendStarterPrompt(prompt))
            }

            // G05 · Settings full form editing & ShellSetupDialog
            Message::SettingsEditProvider(idx) => {
                self.state.settings_draft.editing_provider_idx = idx;
                Task::none()
            }
            Message::SettingsAddProvider => {
                let n = self.state.settings_draft.providers.len() + 1;
                self.state.settings_draft.providers.push(EditableProvider {
                    id: format!("custom-{n}"),
                    display_name: format!("自定义提供商 {n}"),
                    url: "https://api.openai.com/v1".into(),
                    api_type: "openai_compatible".into(),
                    api_key_input: String::new(),
                    has_api_key: false,
                    models_csv: "gpt-4o".into(),
                });
                self.state.settings_draft.editing_provider_idx =
                    Some(self.state.settings_draft.providers.len() - 1);
                self.state.settings_draft.dirty = true;
                Task::none()
            }
            Message::SettingsDeleteProvider(idx) => {
                if idx < self.state.settings_draft.providers.len() {
                    self.state.settings_draft.providers.remove(idx);
                    self.state.settings_draft.editing_provider_idx = None;
                    self.state.settings_draft.dirty = true;
                }
                Task::none()
            }
            Message::SettingsProviderField(idx, field, val) => {
                if let Some(pr) = self.state.settings_draft.providers.get_mut(idx) {
                    match field {
                        ProviderField::Id => pr.id = val,
                        ProviderField::DisplayName => pr.display_name = val,
                        ProviderField::Url => pr.url = val,
                        ProviderField::ApiType => pr.api_type = val,
                        ProviderField::ApiKey => pr.api_key_input = val,
                        ProviderField::ModelsCsv => pr.models_csv = val,
                    }
                    self.state.settings_draft.dirty = true;
                }
                Task::none()
            }
            Message::SettingsSetSpecialModel(role, prov, model) => {
                match role {
                    SpecialModelRole::Visual => {
                        self.state.settings_draft.visual_provider = prov;
                        self.state.settings_draft.visual_model = model;
                    }
                    SpecialModelRole::Delegate => {
                        self.state.settings_draft.delegate_provider = prov;
                        self.state.settings_draft.delegate_model = model;
                    }
                }
                self.state.settings_draft.dirty = true;
                Task::none()
            }
            Message::SettingsSetWebSearch(prov) => {
                self.state.settings_draft.web_search_provider = prov;
                self.state.settings_draft.dirty = true;
                Task::none()
            }
            Message::SettingsShellPathChanged(is_pwsh, val) => {
                if is_pwsh {
                    self.state.settings_draft.pwsh_path = val;
                } else {
                    self.state.settings_draft.bash_path = val;
                }
                self.state.settings_draft.dirty = true;
                Task::none()
            }
            Message::SettingsDiscard => {
                if let Some(fs) = self.state.full_settings.clone() {
                    self.state.settings_draft.load_from(&fs);
                } else {
                    self.state.settings_draft.dirty = false;
                }
                self.notify_toast("已放弃未保存的设置更改", false)
            }
            Message::SettingsSave => {
                let (Some(client), Some(fs)) = (
                    self.state.client.clone(),
                    self.state.full_settings.clone(),
                ) else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let mut payload = fs.raw.clone();
                if !payload.is_object() {
                    payload = json!({});
                }
                let draft = &self.state.settings_draft;
                let existing_by_id: HashMap<String, serde_json::Value> = fs
                    .raw
                    .get("providers")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|p| {
                                p.get("id")
                                    .and_then(|s| s.as_str())
                                    .map(|id| (id.to_string(), p.clone()))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let providers_json: Vec<serde_json::Value> = draft
                    .providers
                    .iter()
                    .map(|ep| {
                        let mut obj = existing_by_id
                            .get(&ep.id)
                            .cloned()
                            .unwrap_or_else(|| json!({}));
                        let models: Vec<String> = ep
                            .models_csv
                            .split([',', '\n', ';'])
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        if let Some(map) = obj.as_object_mut() {
                            map.insert("id".into(), json!(ep.id.trim()));
                            map.insert("display_name".into(), json!(ep.display_name.trim()));
                            map.insert("url".into(), json!(ep.url.trim()));
                            map.insert("api_type".into(), json!(ep.api_type.trim()));
                            map.insert("models".into(), json!(models));
                            if !ep.api_key_input.trim().is_empty() {
                                map.insert("api_key".into(), json!(ep.api_key_input.trim()));
                            }
                        }
                        obj
                    })
                    .collect();
                if let Some(root) = payload.as_object_mut() {
                    root.insert("providers".into(), json!(providers_json));
                    root.insert("bash_path".into(), json!(draft.bash_path.trim()));
                    root.insert("pwsh_path".into(), json!(draft.pwsh_path.trim()));
                    root.insert(
                        "web_search_provider".into(),
                        json!(draft.web_search_provider.trim()),
                    );
                    root.insert(
                        "visual_tool".into(),
                        json!({
                            "provider": draft.visual_provider.trim(),
                            "model": draft.visual_model.trim(),
                        }),
                    );
                    root.insert(
                        "delegate_agent".into(),
                        json!({
                            "provider": draft.delegate_provider.trim(),
                            "model": draft.delegate_model.trim(),
                        }),
                    );
                }
                self.state.settings_draft.saving = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .save_full_settings(&payload)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SettingsSaved,
                )
            }
            Message::SettingsSaved(res) => {
                self.state.settings_draft.saving = false;
                match res {
                    Ok(fs) => {
                        self.state.settings_draft.load_from(&fs);
                        if let Some(sum) = self.state.settings_summary.as_mut() {
                            sum.orchestrator_provider = fs.orchestrator_provider.clone();
                            sum.orchestrator_model = fs.orchestrator_model.clone();
                            sum.models = fs
                                .providers
                                .iter()
                                .flat_map(|p| {
                                    p.models.iter().map(move |m| ModelOption {
                                        provider_id: p.id.clone(),
                                        provider_name: p.display_name.clone(),
                                        model_id: m.clone(),
                                    })
                                })
                                .collect();
                        }
                        self.state.full_settings = Some(fs);
                        self.notify_toast("设置已保存生效", false)
                    }
                    Err(e) => self.notify_toast(format!("保存设置失败: {e}"), true),
                }
            }
            Message::ShellSetupToggleManual => {
                self.state.shell_setup.manual_open = !self.state.shell_setup.manual_open;
                Task::none()
            }
            Message::ShellSetupManualPathChanged(v) => {
                self.state.shell_setup.manual_path = v;
                Task::none()
            }
            Message::ShellSetupDetectManual => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let manual = self.state.shell_setup.manual_path.trim().to_string();
                self.state.shell_setup.busy = true;
                self.state.shell_setup.error.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let arg = if manual.is_empty() {
                                None
                            } else {
                                Some(manual.as_str())
                            };
                            client.detect_shell(arg).map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ShellStatusLoaded,
                )
            }
            Message::ShellSetupStartInstall => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.shell_setup.busy = true;
                self.state.shell_setup.error.clear();
                self.state.shell_setup.log_text = "正在启动 Shell 安装程序…".into();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .start_shell_install()
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ShellSetupInstallResult,
                )
            }
            Message::ShellSetupInstallResult(res) => {
                self.state.shell_setup.busy = false;
                match res {
                    Ok(msg) => {
                        self.state.shell_setup.log_text = msg;
                        self.update(Message::DetectShellNow)
                    }
                    Err(e) => {
                        self.state.shell_setup.error = e;
                        Task::none()
                    }
                }
            }
            Message::ShellSetupCancelInstall => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.shell_setup.busy = false;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let _ = client.cancel_shell_install();
                            "已发送取消安装信号".to_string()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |msg| Message::ShellSetupInstallResult(Ok(msg)),
                )
            }

            // G06 · History Calendar & Global ImageLightbox
            Message::HistoryCalendarLoaded(cal) => {
                if self.state.history_month.is_empty() && !cal.month.is_empty() {
                    self.state.history_month = cal.month.clone();
                }
                self.state.history_calendar = cal;
                Task::none()
            }
            Message::HistoryShiftMonth(delta) => {
                let cur = if !self.state.history_month.is_empty() {
                    self.state.history_month.clone()
                } else if !self.state.history_calendar.month.is_empty() {
                    self.state.history_calendar.month.clone()
                } else {
                    "2026-11".to_string()
                };
                self.state.history_month = shift_calendar_month(&cur, delta);
                self.update(Message::SearchHistorySubmit)
            }
            Message::HistorySelectDate(date) => {
                self.state.history_selected_date = date;
                self.update(Message::SearchHistorySubmit)
            }
            Message::OpenLightbox { items, index } => {
                if !items.is_empty() {
                    let safe_idx = index.min(items.len() - 1);
                    self.state.lightbox = Some(LightboxState {
                        items,
                        index: safe_idx,
                        zoom: 1.0,
                    });
                }
                Task::none()
            }
            Message::CloseLightbox => {
                self.state.lightbox = None;
                Task::none()
            }
            Message::LightboxStep(delta) => {
                if let Some(lb) = self.state.lightbox.as_mut() {
                    let len = lb.items.len();
                    if len > 1 {
                        let cur = lb.index as isize;
                        let next = (cur + delta as isize).rem_euclid(len as isize) as usize;
                        lb.index = next;
                        lb.zoom = 1.0;
                    }
                }
                Task::none()
            }
            Message::LightboxZoom(z) => {
                if let Some(lb) = self.state.lightbox.as_mut() {
                    lb.zoom = z.clamp(0.5, 2.5);
                }
                Task::none()
            }
        }
    }

    fn run_git_op(
        &self,
        op: impl FnOnce(String) -> anyhow::Result<String> + Send + 'static,
    ) -> Task<Message> {
        let ws = self.state.active_workspace();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || op(ws).map_err(|e| format!("{e:#}")))
                    .await
                    .unwrap_or_else(|e| Err(format!("{e}")))
            },
            Message::GitOpDone,
        )
    }

    fn load_observer_state(&mut self) -> Task<Message> {
        let (Some(client), Some(tid)) = (
            self.state.client.clone(),
            self.state.active_task_id.clone(),
        ) else {
            return Task::none();
        };
        self.state.observer.loading = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client
                        .get_observer_state(&tid)
                        .map_err(|e| format!("{e:#}"))
                })
                .await
                .unwrap_or_else(|e| Err(format!("{e}")))
            },
            Message::ObserverStateLoaded,
        )
    }

    fn load_report_into_form(&mut self, row: DailyReportHistoryRow) {
        self.state.daily.draft_report_id = Some(row.id);
        self.state.daily.draft_date = row.report_date;
        if let Some((_, proj, work)) = row.projects.first() {
            self.state.daily.draft_project = proj.clone();
            self.state.daily.project_filter = proj.clone();
            self.state.daily.draft_work = work.clone();
            self.state.daily.work_editor = text_editor::Content::with_text(work);
        }
        self.state.daily.draft_problems = row.problems.clone();
        self.state.daily.problems_editor = text_editor::Content::with_text(&row.problems);
        self.state.daily.draft_remark = row.remark.clone();
        self.state.daily.remark_editor = text_editor::Content::with_text(&row.remark);
        self.state.daily.draft_overtime = row.overtime_hours;
        self.state.daily.draft_leave = row.leave_hours;
        self.state.daily.draft_reimbursement = if row.reimbursement > 0.0 {
            format!("{:.2}", row.reimbursement)
        } else {
            String::new()
        };
        self.state.daily.draft_reimbursement_reason = row.reimbursement_reason;
        self.state.daily.project_picker_open = false;
    }

    fn build_daily_payload(&self) -> serde_json::Value {
        let project_id = self
            .state
            .daily
            .snapshot
            .as_ref()
            .and_then(|s| {
                s.projects_catalog
                    .iter()
                    .find(|p| p.name == self.state.daily.draft_project)
                    .and_then(|p| p.id)
            });
        let reimbursement: f64 = self
            .state
            .daily
            .draft_reimbursement
            .trim()
            .parse::<f64>()
            .unwrap_or(0.0)
            .max(0.0);
        json!({
            "id": self.state.daily.draft_report_id,
            "reportDate": self.state.daily.draft_date,
            "projectId": project_id,
            "projectName": self.state.daily.draft_project,
            "workContent": self.state.daily.draft_work,
            "problems": self.state.daily.draft_problems,
            "remark": self.state.daily.draft_remark,
            "overtimeHours": self.state.daily.draft_overtime,
            "leaveHours": self.state.daily.draft_leave,
            "reimbursement": reimbursement,
            "reimbursementReason": if reimbursement > 0.0 {
                self.state.daily.draft_reimbursement_reason.as_str()
            } else {
                ""
            },
        })
    }

    fn view(&self) -> Element<'_, Message> {
        let p = self.state.tone.palette();
        self.text_cache
            .sync_display(self.state.tone, self.state.scale_factor);

        // Layer 0: Solid pure paper backdrop (0 gradients, 0 shadows)
        let paper_base: Element<'_, Message> = container(space())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
            .into();

        // Layer 1: Razor-sharp native-AA hair-veined QuickAgent 4-leaf watermark at true diagonal edges
        let art_layer = self.view_watermark_layer();

        // Layer 2: Strict React 4-column full-height workspace shell (NO redundant TopBar!)
        let main_surface: Element<'_, Message> = match self.state.active_dock {
            ActiveDock::Home => views::chat::view_chat_area(&self.state, p, &self.text_cache),
            ActiveDock::Workbench => views::workbenches::view_workbench_shell(&self.state, p),
            ActiveDock::Git => views::workbenches::view_git(&self.state, p),
            ActiveDock::Ssh => views::extra_views::view_ssh(&self.state, p),
            ActiveDock::Office => views::extra_views::view_office_studio(&self.state, p),
            ActiveDock::Plugins => views::extra_views::view_skills(&self.state, p),
        };

        let make_resizer = |side: ResizeSide| -> Element<'_, Message> {
            let active = self.state.resizing_side == Some(side);
            let hovered = self.state.hovered_resizer == Some(side);
            let pill_color = if active {
                Color::from_rgba8(p.brand[0], p.brand[1], p.brand[2], 0.78)
            } else if hovered {
                Color::from_rgba8(p.brand[0], p.brand[1], p.brand[2], 0.42)
            } else {
                Color::TRANSPARENT
            };
            let handle_pill = container(space())
                .width(Length::Fixed(if active { 3.5 } else { 2.5 }))
                .height(Length::Fixed(if active { 96.0 } else { 64.0 }))
                .style(move |_| flat_surface(pill_color, 999.0.into()));
            mouse_area(
                container(handle_pill)
                    .width(Length::Fixed(10.0))
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .interaction(mouse::Interaction::ResizingHorizontally)
            .on_press(Message::StartResize(side))
            .on_double_click(Message::ResetPanelWidth(side))
            .on_enter(Message::HoverResizer(Some(side)))
            .on_exit(Message::HoverResizer(None))
            .into()
        };

        let mut body_row = row![views::sidebar::view_dock(&self.state, p)]
            .spacing(0)
            .height(Length::Fill);

        if self.state.active_dock == ActiveDock::Home {
            body_row = body_row.push(views::sidebar::view_sidebar(
                &self.state,
                p,
                &self.text_cache,
            ));
            if !self.state.sidebar_collapsed {
                body_row = body_row.push(make_resizer(ResizeSide::Left));
            }
        }

        body_row = body_row.push(main_surface);

        if self.state.active_dock == ActiveDock::Home && !self.state.hero_mode && self.state.observer.open {
            body_row = body_row.push(make_resizer(ResizeSide::Right));
            body_row = body_row.push(views::right_panel::view_observer_drawer(&self.state, p));
        } else if self.state.active_dock == ActiveDock::Home && !self.state.hero_mode && self.state.right_open {
            body_row = body_row.push(make_resizer(ResizeSide::Right));
            body_row = body_row.push(views::right_panel::view_right_inspector(
                &self.state,
                p,
                &self.text_cache,
            ));
        } else if self.state.supports_code_chat_dock() && self.state.code_chat.open {
            body_row = body_row.push(make_resizer(ResizeSide::Right));
            body_row = body_row.push(views::right_panel::view_code_chat_dock(
                &self.state,
                p,
                &self.text_cache,
            ));
        }

        let foreground: Element<'_, Message> = container(body_row)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();

        let mut layers: Vec<Element<'_, Message>> = vec![paper_base, art_layer, foreground];

        if self.state.supports_code_chat_dock() && !self.state.code_chat.open {
            layers.push(views::right_panel::view_code_chat_launcher(&self.state, p));
        }

        if let Some(modal) = views::extra_views::view_modal_overlay(&self.state, p) {
            layers.push(modal);
        }
        if let Some(rename) = views::sidebar::view_rename_overlay(&self.state, p) {
            layers.push(rename);
        }
        if let Some(risk) = views::chat::view_risk_confirm_overlay(&self.state, p) {
            layers.push(risk);
        }
        if let Some(confirm) = views::extra_views::view_confirm_overlay(&self.state, p) {
            layers.push(confirm);
        }
        if let Some(lb) = views::extra_views::view_image_lightbox_overlay(&self.state, p) {
            layers.push(lb);
        }
        if let Some(toasts) = views::extra_views::view_toasts(&self.state, p) {
            layers.push(toasts);
        }

        stack(layers).into()
    }

    fn view_watermark_layer(&self) -> Element<'_, Message> {
        let dark = self.state.tone.is_dark();
        let veined = self.state.veined_logo;
        let alpha = self.state.art_intensity.opacity(dark);
        let softer = alpha * 0.65;
        match self.state.stamp_layout {
            StampLayout::DiagonalCorners => {
                let tr = container(brand_watermark(
                    BrandWatermarkCrop::TopRightCornerBleed,
                    veined,
                    dark,
                    204.0,
                    alpha,
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::End)
                .align_y(Alignment::Start);

                let bl = container(brand_watermark(
                    BrandWatermarkCrop::BottomLeftCornerBleed,
                    veined,
                    dark,
                    176.0,
                    softer,
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Start)
                .align_y(Alignment::End);

                stack![tr, bl].into()
            }
            StampLayout::SingleCorner => container(brand_watermark(
                BrandWatermarkCrop::BottomLeftCornerBleed,
                veined,
                dark,
                196.0,
                alpha,
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Start)
            .align_y(Alignment::End)
            .into(),
            StampLayout::StationeryScatter => {
                let tr = container(brand_watermark(
                    BrandWatermarkCrop::TopRightCornerBleed,
                    veined,
                    dark,
                    196.0,
                    alpha,
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::End)
                .align_y(Alignment::Start);

                let mid = container(brand_watermark(
                    BrandWatermarkCrop::Full,
                    veined,
                    dark,
                    116.0,
                    softer,
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding {
                    right: 328.0,
                    bottom: 132.0,
                    ..Padding::ZERO
                })
                .align_x(Alignment::End)
                .align_y(Alignment::End);

                let bl = container(brand_watermark(
                    BrandWatermarkCrop::BottomLeftCornerBleed,
                    veined,
                    dark,
                    172.0,
                    alpha,
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Start)
                .align_y(Alignment::End);

                stack![tr, mid, bl].into()
            }
        }
    }
}
