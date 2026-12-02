mod font_engine;
mod headless;
mod icons;
mod kernel;
mod markdown_view;
mod preview_syntax;
mod state;
mod text_cache;
mod theme;
mod tool_format;
mod views;
mod widgets;
mod workspace_columns;

use icons::{BrandWatermarkCrop, brand_watermark};
use iced::keyboard::{self, Key, key::Named};
use iced::mouse;
use iced::widget::{
    container, operation, row, scrollable, space, stack, text_editor,
};
use iced::{
    Alignment, Element, Event, Length, Padding, Size, Subscription, Task, Theme, clipboard,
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
use workspace_columns::*;


#[cfg(test)]
mod permission_tests {
    use super::*;

    fn chat(id: &str, mode: Option<&str>) -> TaskItem {
        serde_json::from_value(json!({"task_id": id, "permission_mode": mode})).unwrap()
    }

    fn model_task(id: &str, provider: &str, model: &str, status: &str, updated_at: i64) -> TaskItem {
        serde_json::from_value(json!({
            "task_id": id, "status": status, "provider_name": provider, "model": model,
            "updated_at": updated_at, "reasoning_effort": "high", "fast_mode": true,
        })).unwrap()
    }

    #[test]
    fn changing_the_new_chat_model_does_not_change_saved_models_or_resume_options() {
        use PermissionTarget::{CodeChat, Main};
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        app.state.settings_summary = Some(SettingsSummary::default());
        let _ = app.update(Message::TasksRefreshed(vec![
            model_task("old", "original", "original-model", "completed", 10),
            model_task("side", "side-provider", "side-model", "draft", 10),
        ]));
        let _ = app.update(Message::CommitModelSelection {
            target: ModelPickerTarget::Main, provider: "deepseek".into(),
            model: "deepseek-flash".into(), effort: "low".into(),
        });
        assert_eq!(app.state.new_turn_generation(Main).unwrap().model, "deepseek-flash");
        let _ = app.update(Message::SelectTask("old".into()));
        let _ = app.update(Message::CodeChatSelectTask("side".into()));
        let _ = app.update(Message::OpenModelPicker(ModelPickerTarget::Main));
        let old = app.state.composer_generation(Main);
        assert_eq!((&*old.provider, &*old.model, &*old.effort, old.fast),
            ("original", "original-model", "high", true));
        assert_eq!(app.state.model_picker.focused_model, Some((old.provider, old.model)));
        assert_eq!(app.state.new_turn_generation(Main), None);
        let side = app.state.new_turn_generation(CodeChat).unwrap();
        assert_eq!((&*side.provider, &*side.model), ("side-provider", "side-model"));
        app.state.active_task_id = None;
        assert_eq!(app.state.composer_generation(Main).model, "deepseek-flash");
    }

    #[test]
    fn saved_model_updates_only_its_session_and_survives_an_older_list_reply() {
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        let old = model_task("old", "original", "original-model", "completed", 10);
        let other = model_task("other", "other", "other-model", "completed", 10);
        let _ = app.update(Message::TasksRefreshed(vec![old.clone(), other.clone()]));
        let _ = app.update(Message::SelectTask("other".into()));
        app.state.saving_models.insert("old".into());
        let _ = app.update(Message::ModelSaved {
            task_id: "old".into(), result: Ok(model_task("old", "new", "new-model", "completed", 11)),
        });
        let _ = app.update(Message::TasksRefreshed(vec![old, other]));
        assert!(app.state.saving_models.is_empty());
        assert_eq!(app.state.composer_generation(PermissionTarget::Main).model, "other-model");
        let _ = app.update(Message::SelectTask("old".into()));
        assert_eq!(app.state.composer_generation(PermissionTarget::Main).model, "new-model");
    }

    #[test]
    fn restores_permissions_independently_from_the_kernel_after_restart() {
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        let _ = app.update(Message::TasksRefreshed(vec![
            chat("main", Some("full_access")),
            chat("companion", Some("auto_review")),
            chat("legacy", None),
            chat("unknown", Some("future_mode")),
        ]));
        let _ = app.update(Message::SelectTask("main".into()));
        let _ = app.update(Message::CodeChatSelectTask("companion".into()));
        assert_eq!(app.state.permission_mode(PermissionTarget::Main), "full_access");
        assert_eq!(app.state.permission_mode(PermissionTarget::CodeChat), "auto_review");
        for id in ["legacy", "unknown"] {
            let _ = app.update(Message::SelectTask(id.into()));
            assert_eq!(app.state.permission_mode(PermissionTarget::Main), "ask");
        }
        let _ = app.update(Message::StartNewChat);
        let _ = app.update(Message::CodeChatNewSession);
        assert_eq!(app.state.permission_mode(PermissionTarget::Main), "ask");
        assert_eq!(app.state.permission_mode(PermissionTarget::CodeChat), "ask");
    }

    #[test]
    fn confirming_full_access_cannot_apply_to_a_different_session() {
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        let _ = app.update(Message::SelectTask("first".into()));
        let _ = app.update(Message::SelectPermissionMode(PermissionTarget::Main, "full_access".into()));
        assert!(app.state.risk_confirm_target.is_some());
        let _ = app.update(Message::StartNewChat);
        let _ = app.update(Message::ToggleRiskAcknowledge);
        let _ = app.update(Message::ConfirmFullAccess);
        assert!(app.state.risk_confirm_target.is_none());
        assert_eq!(app.state.permission_mode(PermissionTarget::Main), "ask");
    }
}

#[cfg(test)]
mod chat_continuation_tests {
    use super::*;

    fn event(seq: i64, event_type: &str, data: serde_json::Value) -> AgentEventItem {
        AgentEventItem { seq, time: 0, event_type: event_type.into(), data }
    }

    #[test]
    fn continuing_chat_keeps_history_scroll_and_polling_appends_new_events() {
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        let task_id = "existing-session".to_string();
        app.state.active_task_id = Some(task_id.clone());
        let first = event(1, "user/message", json!({"text":"earlier message"}));
        let tool = event(2, "tool/call", json!({"name":"io.read", "callId":"read-1"}));
        assert!(app.state.apply_chat_events(vec![first.clone(), tool.clone()]));
        app.state.chat_history_start = Some(0);
        app.state.chat_scrolled_away = true;
        app.state.expanded_process.insert(2);

        let _ = app.update(Message::ComposerSent {
            task_id: task_id.clone(), target: PermissionTarget::Main, session: Some(task_id.clone()),
            request_id: "test-send".into(), result: Ok(SendReceipt::default()), item: QueuedPrompt { text: "follow-up".into(), attachments: Vec::new(), context: None },
            queue_index: None,
        });
        assert!(!app.state.loading_task);
        assert_eq!(app.state.chat_history_start, Some(0));
        assert!(app.state.chat_scrolled_away && app.state.expanded_process.contains(&2));
        assert_eq!(app.state.events.len(), 2);
        assert_eq!(app.state.transcript_blocks.len(), 2);
        let result = event(3, "tool/result", json!({"callId":"read-1", "output":"done"}));
        let next = event(4, "user/message", json!({"text":"follow-up"}));
        let snapshot = vec![first.clone(), tool, result, next];
        let _ = app.update(Message::TaskPolled {
            task_id: task_id.clone(), task: None, events: Some(snapshot),
        });
        assert!(matches!(&app.state.transcript_blocks[0], TranscriptBlock::User { text, .. } if text == "earlier message"));
        assert!(matches!(&app.state.transcript_blocks[1], TranscriptBlock::Tool { status, .. } if status == "done"));
        assert!(matches!(&app.state.transcript_blocks[2], TranscriptBlock::User { text, .. } if text == "follow-up"));
        for events in [None, Some(vec![first])] {
            let _ = app.update(Message::TaskPolled { task_id: task_id.clone(), task: None, events });
            assert_eq!(app.state.transcript_blocks.len(), 3);
        }
    }

    #[test]
    fn accepted_prompt_stays_visible_until_its_turn_arrives_on_an_older_kernel() {
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        let item = QueuedPrompt { text: "first prompt".into(), attachments: Vec::new(), context: None };
        let target = PermissionTarget::Main;
        app.state.pending_user_messages.push(PendingUserMessage::new("local".into(), target, None, &item.text, &[]));
        let _ = app.update(Message::ComposerSent {
            target, session: None, task_id: "new-session".into(), request_id: "local".into(),
            item, queue_index: None, result: Ok(SendReceipt { turn: Some(1), seq: None }),
        });
        assert!(!app.state.loading_task);
        assert_eq!(app.state.active_task_id.as_deref(), Some("new-session"));
        assert_eq!(app.state.visible_pending(target).count(), 1);
        let _ = app.update(Message::TaskPolled {
            task_id: "new-session".into(), task: None,
            events: Some(vec![event(1, "turn/start", json!({"turn":1}))]),
        });
        assert_eq!(app.state.visible_pending(target).count(), 1);
        let _ = app.update(Message::TaskPolled {
            task_id: "new-session".into(), task: None,
            events: Some(vec![event(1, "turn/start", json!({"turn":1})),
                event(2, "user/message", json!({"turn":1,"text":"first prompt"}))]),
        });
        assert_eq!(app.state.visible_pending(target).count(), 0);
        assert_eq!(app.state.transcript_blocks.len(), 1);
    }

    #[test]
    fn queue_keeps_attachments_and_isolated_drafts_in_both_composers() {
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        use PermissionTarget::{CodeChat, Main};
        app.state.active_task_id = Some("a".into());
        app.state.code_chat.task_id = Some("b".into());
        app.state.composer_attachments = vec!["a.png".into()];
        app.state.set_code_chat_draft("伴随消息");
        app.state.code_chat.attachments = vec!["b.png".into()];
        let _ = app.update(Message::QueuePrompt);
        let _ = app.update(Message::CodeChatQueuePrompt);
        assert!(!app.state.composer_has_content(Main));
        assert!(!app.state.composer_has_content(CodeChat));
        assert_eq!(app.state.prompt_queue(Main).unwrap().items[0].attachments, ["a.png"]);
        app.state.active_task_id = Some("switched".into());
        assert!(app.state.prompt_queue(Main).is_none());
        app.state.active_task_id = Some("a".into());
        app.state.set_code_chat_draft("新草稿");
        app.state.code_chat.attachments = vec!["b.png".into(), "new.png".into()];
        let _ = app.update(Message::QueueAction(CodeChat, QueueAction::Edit(0)));
        assert_eq!(app.state.code_chat.draft, "伴随消息\n新草稿");
        assert_eq!(app.state.code_chat.attachments, ["b.png", "new.png"]);
        assert!(app.state.prompt_queue(CodeChat).unwrap().items.is_empty());
    }

    #[test]
    fn failed_queue_send_restores_original_session_without_overwriting_new_draft() {
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        use PermissionTarget::Main;
        app.state.active_task_id = Some("other".into());
        app.state.set_draft("新草稿");
        app.state.composer_attachments = vec!["new.png".into()];
        let item = QueuedPrompt { text: "queued".into(), attachments: vec!["queued.png".into()], context: None };
        let _ = app.update(Message::ComposerSent {
            target: Main, session: Some("original".into()), task_id: "original".into(),
            request_id: "test-failed-send".into(),
            item: item.clone(), queue_index: Some(0), result: Err("network error".into()),
        });
        assert!(app.state.prompt_queue(Main).is_none());
        assert_eq!(app.state.draft, "新草稿");
        assert_eq!(app.state.composer_attachments, ["new.png"]);
        app.state.active_task_id = Some("original".into());
        let queue = app.state.prompt_queue(Main).unwrap();
        assert_eq!(queue.items, [item]);
        assert!(queue.paused);
    }

    #[test]
    fn clicking_an_answer_keeps_the_composer_draft_and_ignores_duplicate_or_stale_clicks() {
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        app.state.active_task_id = Some("question-chat".into());
        app.state.client = Some(Arc::new(KernelClient::test_client()));
        app.state.tasks.push(serde_json::from_value(json!({"task_id":"question-chat","status":"completed"})).unwrap());
        app.state.set_draft("My own draft");
        let reply = event(2, "assistant/message", json!({
            "message":{"content":"What next?"},
            "user_question":{"question":"What next?","options":[
                {"label":"Option A","recommended":true}, {"label":"Option B"},
            ]}
        }));
        assert!(app.state.apply_chat_events(vec![reply.clone()]));
        let _ = app.update(Message::AnswerQuestion(PermissionTarget::Main, "wrong-chat".into(), 2, 0));
        assert!(app.state.visible_pending(PermissionTarget::Main).next().is_none());
        for _ in 0..2 {
            let _ = app.update(Message::AnswerQuestion(PermissionTarget::Main, "question-chat".into(), 2, 1));
        }
        assert_eq!(app.state.draft, "My own draft");
        let messages: Vec<_> = app.state.visible_pending(PermissionTarget::Main).map(|pending| pending.body.as_str()).collect();
        assert_eq!(messages, ["Option B"]);
        let answer = event(3, "user/message", json!({"text":"My own answer"}));
        assert!(app.state.apply_chat_events(vec![reply, answer]));
        assert!(app.state.latest_question(PermissionTarget::Main).is_none());
    }

    #[test]
    fn copied_file_reference_does_not_enter_the_text_editor() {
        let mut app = QuickAgentApp::boot_headless(Size::new(1280.0, 800.0), 1.0);
        let token = "[plan.md](file;file:///home/dev/plan.md)";
        let _ = app.update(Message::ComposerPasteResolved {
            files: Vec::new(), fallback_text: Some(format!("{token} 请核对")),
        });
        assert_eq!(app.state.draft.trim(), "请核对");
        assert_eq!(app.state.composer_attachments, [token]);
    }
}

fn install_crash_log_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let log_path = desktop_data_dir().join("iced-crash.log");
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("unnamed");
        let bt = std::backtrace::Backtrace::force_capture();
        let entry = format!(
            "=== quickagent-iced panic @ unix={ts} thread={thread_name} ===\n{info}\n{bt}\n\n"
        );
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            use std::io::Write;
            let _ = file.write_all(entry.as_bytes());
        }
        prev(info);
    }));
}

fn main() -> iced::Result {
    install_crash_log_hook();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if headless::should_intercept(&args) {
        if let Err(err) = headless::run_cli(&args) {
            eprintln!("quickagent-iced headless error: {err:#}");
            std::process::exit(1);
        }
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    icons::ensure_linux_desktop_icon();

    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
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

pub(crate) struct QuickAgentApp {
    pub(crate) state: AppRuntime,
    pub(crate) text_cache: MacTextCache,
    headless_preset: Option<String>,
    persist_ui_prefs: bool,
}

impl QuickAgentApp {
    pub(crate) fn boot_headless(size: Size, scale_factor: f32) -> Self {
        let mut app = Self::boot_inner(false, size, scale_factor);
        app.state.hero_mode = true;
        app
    }

    fn boot() -> (Self, Task<Message>) {
        let app = Self::boot_inner(true, Size::new(1420.0, 880.0), 1.0);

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

        (app, Task::batch([sync_dpi, sync_size, connect]))
    }

    fn boot_inner(load_prefs: bool, size: Size, scale_factor: f32) -> Self {
        let prefs = if load_prefs {
            load_ui_prefs()
        } else {
            UiPrefs::default()
        };
        let tone = match prefs.theme_choice.as_str() {
            "paper" => PaperTone::WarmCotton,
            "dark" => PaperTone::FlatInk,
            _ if prefs.dark => PaperTone::FlatInk,
            _ => PaperTone::PureWhite,
        };
        let scale_factor = scale_factor.clamp(1.0, 3.0);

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
            external_studio_context: None,
            dismissed_external_studio_ctx: None,

            scale_factor,
            window_width: size.width.max(1.0),
            window_height: size.height.max(480.0),
            sidebar_width: prefs.sidebar_width.max(MIN_SIDEBAR_WIDTH),
            right_panel_width: prefs.right_panel_width.max(MIN_INSPECTOR_WIDTH),
            prefer_left_panel: prefs.prefer_left_panel,
            splits: PanelSplits::default(),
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
            transcript_cursor: TranscriptCursor::default(),
            transcript_blocks: Vec::new(),
            cached_changes: Vec::new(),
            cached_approvals: Vec::new(),
            cached_plan: Vec::new(),
            cached_notes: Vec::new(),
            cached_context: None,
            cached_visuals: Vec::new(),
            visual_cache_paths: HashMap::new(),
            user_attachment_paths: HashMap::new(),
            dismissed_notes: HashSet::new(),
            expanded_tools: HashSet::new(),
            toggled_json_paths: HashSet::new(),
            expanded_process: HashSet::new(),
            plan_expanded: None,
            chat_history_start: None,
            chat_scrolled_away: false,
            chat_disclosure_revision: 0,

            select_mode: false,
            select_editor: text_editor::Content::new(),

            draft: String::new(),
            draft_editor: text_editor::Content::new(),
            session_drafts: HashMap::new(),
            prompt_queues: Default::default(),
            composer_attachments: Vec::new(),
            pending_user_messages: Vec::new(),
            pending_thumbnail_paths: Default::default(),
            new_chat_permission: DEFAULT_PERMISSION_MODE.into(),
            saving_permissions: HashSet::new(),
            saving_models: HashSet::new(),
            model_picker: ModelPickerPopoverState::default(),
            workspace_menu_open: false,
            model_menu_open: false,
            perm_menu_open: false,
            risk_confirm_target: None,
            risk_acknowledged: false,
            slash_commands: Vec::new(),
            file_suggestions: Vec::new(),
            sending: false,

            selected_diff_path: String::new(),
            active_diff: None,
            workspace_files: Vec::new(),
            workspace_files_root: None,
            open_preview_tabs: Vec::new(),
            active_preview_idx: 0,
            editor_overview: false,
            editor_changes_open: false,
            editor_collapsed_folders: Default::default(),
            editor_stack: vertical_split(0.70),
            inspector_changes_stack: vertical_split(0.61),

            workbench_mode: WorkbenchMode::Blueprint,
            skill_wb: SkillWorkbenchState::default(),
            flow: FlowUiState::default(),
            observer: ObserverUiState::default(),
            code_chat: CodeChatDockState::default(),
            blueprint: BlueprintUiState {
                zoom: 1.0,
                view_kg_mode: true,
                ..BlueprintUiState::default()
            },
            git: GitUiState::default(),
            daily: DailyReportUiState::default(),
            ssh: SshUiState {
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
        Self {
            state,
            text_cache,
            headless_preset: None,
            persist_ui_prefs: load_prefs,
        }
    }

    pub(crate) fn apply_preset(&mut self, preset: &str) -> Task<Message> {
        // Reset transient UI drawers/modals/menus so switching presets inside one
        // headless session produces clean, deterministic renders.
        self.state.active_dock = ActiveDock::Home;
        self.state.chat_sub_view = ChatSubView::Transcript;
        self.state.prompt_queues.clear();
        self.state.sidebar_mode = SidebarMode::Code;
        self.state.sidebar_collapsed = false;
        self.state.sidebar_search_open = false;
        self.state.sidebar_search.clear();
        self.state.open_row_menu = None;
        self.state.active_modal = None;
        self.state.confirm_dialog = None;
        self.state.rename_dialog = None;
        self.state.right_open = false;
        self.state.observer.open = false;
        self.state.code_chat.open = false;
        self.state.lightbox = None;
        self.state.workspace_menu_open = false;
        self.state.model_menu_open = false;
        self.state.model_picker.target = None;
        self.state.model_picker.focused_model = None;
        self.state.perm_menu_open = false;
        self.state.code_chat.perm_menu_open = false;
        self.state.risk_confirm_target = None;
        self.state.plan_expanded = None;
        self.state.tone = PaperTone::PureWhite;
        self.text_cache
            .sync_display(self.state.tone, self.state.scale_factor);

        self.headless_preset = Some(preset.to_owned());
        let info = self.state.server_info.clone();
        let settings = self.state.settings_summary.clone();
        let projects = self.state.projects.clone();
        let tasks = self.state.tasks.clone();
        let slash_commands = self.state.slash_commands.clone();
        let plugins = self.state.plugins_inventory.clone();
        self.update(Message::BootstrapLoaded {
            info,
            settings,
            projects,
            tasks,
            slash_commands,
            plugins,
        })
    }

    pub(crate) fn theme(&self) -> Theme {
        self.state.tone.iced_theme()
    }

    pub(crate) fn panel_drag_event(event: &Event) -> Option<Message> {
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Message::ResizeDragMove(position.x)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Window(window::Event::Unfocused) => Some(Message::EndResize),
            _ => None,
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        let win_and_keys = event::listen_with(|ev, _status, _id| match ev {
            Event::Window(window::Event::Rescaled(scale)) => Some(Message::WindowRescaled(scale)),
            Event::Window(window::Event::Resized(size)) => {
                Some(Message::WindowResized(size.width, size.height))
            }
            Event::Window(window::Event::Focused) => Some(Message::RefreshStudioContexts),
            Event::Window(window::Event::FileDropped(path)) => {
                let norm = strip_verbatim_prefix(&path.to_string_lossy()).replace('\\', "/");
                Some(Message::AttachmentsPicked(vec![norm]))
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
            || [PermissionTarget::Main, PermissionTarget::CodeChat].into_iter()
                .any(|target| self.state.visible_pending(target).next().is_some())
            || self.state.blueprint.agent.running
            || self.state.blueprint.agent.sending
        {
            Duration::from_millis(1200)
        } else {
            Duration::from_secs(8)
        };
        let ticker = time::every(poll_interval).map(|_| Message::RefreshTick);

        if self.state.resizing_side.is_some() {
            let drag_sub = event::listen_with(|ev, _status, _id| Self::panel_drag_event(&ev));
            Subscription::batch([win_and_keys, ticker, drag_sub])
        } else {
            Subscription::batch([win_and_keys, ticker])
        }
    }

    fn persist_prefs(&self) {
        if !self.persist_ui_prefs {
            return;
        }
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
        prefs.prefer_left_panel = self.state.prefer_left_panel;
        prefs.active_workspace = self.state.selected_workspace.clone();
        save_ui_prefs(&prefs);
    }

    fn save_chat_generation(
        &mut self, target: PermissionTarget, pick: ChatGeneration, change_model: bool,
    ) -> Task<Message> {
        let Some(task_id) = self.state.permission_task(target).map(str::to_owned) else {
            return self.save_generation_defaults(pick, change_model);
        };
        if self.composer_running(target) || self.composer_busy(target) {
            return self.notify_toast("请在当前会话空闲时调整模型设置", false);
        }
        let Some(client) = self.state.client.clone() else {
            return self.notify_toast("本地内核尚未连接，无法保存会话模型", true);
        };
        if !self.state.saving_models.insert(task_id.clone()) {
            return Task::none();
        }
        let mut body = json!({"fast_mode":pick.fast});
        if change_model {
            body["model"] = json!(pick.model);
            body["provider"] = json!(pick.provider);
            body["reasoning_effort"] = json!(pick.effort);
        }
        Task::perform(
            async move {
                let id = task_id.clone();
                let result = tokio::task::spawn_blocking(move || {
                    client.update_task_generation(&id, body).map_err(|err| format!("{err:#}"))
                }).await.unwrap_or_else(|err| Err(err.to_string()));
                Message::ModelSaved { task_id, result }
            },
            |message| message,
        )
    }

    fn save_generation_defaults(&mut self, pick: ChatGeneration, change_model: bool) -> Task<Message> {
        if let Some(settings) = &mut self.state.settings_summary {
            if change_model {
                settings.orchestrator_provider.clone_from(&pick.provider);
                settings.orchestrator_model.clone_from(&pick.model);
                settings.reasoning_effort.clone_from(&pick.effort);
            }
            settings.fast_mode = pick.fast;
        }
        let Some(client) = self.state.client.clone() else { return Task::none(); };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client.set_generation_options(
                        change_model.then_some(pick.provider.as_str()),
                        change_model.then_some(pick.model.as_str()),
                        change_model.then_some(pick.effort.as_str()),
                        Some(pick.fast),
                    ).map_err(|err| format!("无法保存默认模型：{err:#}"))?;
                    Ok(if change_model { format!("已切换默认模型：{}", pick.model) }
                        else if pick.fast { "已开启请求加速".into() } else { "已关闭请求加速".into() })
                }).await.unwrap_or_else(|err| Err(err.to_string()))
            },
            Message::ApprovalDecided,
        )
    }

    fn with_model_selection(&self, mut pick: ChatGeneration, provider: String, model: String, effort: String) -> ChatGeneration {
        pick.provider = provider;
        pick.model = model;
        pick.effort = effort;
        if let Some(capability) = self.state.generation_capability(&pick) {
            pick.effort = resolve_effort(Some(&pick.effort), &capability.reasoning_efforts, capability.default_effort.as_deref());
            pick.fast &= capability.fast_mode;
        }
        pick
    }

    fn save_permission_mode(&mut self, target: PermissionTarget, mode: String) -> Task<Message> {
        let Some(task_id) = self.state.permission_task(target).map(str::to_owned) else {
            match target {
                PermissionTarget::Main => self.state.new_chat_permission = mode,
                PermissionTarget::CodeChat => self.state.code_chat.new_chat_permission = Some(mode),
            }
            return Task::none();
        };
        let Some(client) = self.state.client.clone() else {
            return self.notify_toast("本地内核尚未连接，无法保存会话权限", true);
        };
        if !self.state.saving_permissions.insert(task_id.clone()) {
            return Task::none();
        }
        Task::perform(
            async move {
                let id = task_id.clone();
                let result = tokio::task::spawn_blocking(move || {
                    client.update_permission(&id, &mode).map_err(|err| format!("{err:#}"))
                })
                .await
                .unwrap_or_else(|err| Err(err.to_string()));
                (task_id, result)
            },
            |(task_id, result)| Message::PermissionSaved { task_id, result },
        )
    }

    // Sessions opened from history or just created may not be in the sidebar response yet.
    fn load_permission_task(&self, task_id: String) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        if self.state.tasks.iter().any(|task| task.task_id == task_id && task.permission_mode.is_some() && !task.model.is_empty()) {
            return Task::none();
        }
        Task::perform(
            async move { tokio::task::spawn_blocking(move || client.get_task(&task_id).ok()).await.ok().flatten() },
            Message::PermissionTaskLoaded,
        )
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

    pub(crate) fn update(&mut self, msg: Message) -> Task<Message> {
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
                if std::env::var("QUICKAGENT_SHOT_OUT").is_ok() {
                    return self.update(Message::BootstrapLoaded {
                        info: None,
                        settings: None,
                        projects: Vec::new(),
                        tasks: Vec::new(),
                        slash_commands: Vec::new(),
                        plugins: None,
                    });
                }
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
                let shot_state = self
                    .headless_preset
                    .take()
                    .or_else(|| std::env::var("QUICKAGENT_SHOT_STATE").ok());
                let want_shot = std::env::var("QUICKAGENT_SHOT_OUT").is_ok();

                match shot_state.as_deref() {
                    Some("hero") => {
                        self.state.hero_mode = true;
                        self.state.active_task_id = None;
                    }
                    Some("composer_multiline") => {
                        self.state.hero_mode = true;
                        self.state.active_task_id = None;
                        self.state.workspace_menu_open = true;
                        if self.state.projects.is_empty() {
                            self.state.projects = vec![
                                ProjectItem {
                                    path: "D:/enterpriseProject/codex-workspace-mcp".into(),
                                    title: "codex-workspace-mcp".into(),
                                },
                                ProjectItem {
                                    path: "D:/enterpriseProject/ai-ppt-server".into(),
                                    title: "ai-ppt-server".into(),
                                },
                                ProjectItem {
                                    path: "D:/enterpriseProject/rag-go".into(),
                                    title: "rag-go".into(),
                                },
                            ];
                        }
                        if self.state.selected_workspace.is_none() {
                            self.state.selected_workspace =
                                self.state.projects.first().map(|p| p.path.clone());
                        }
                        self.state.set_draft(
                            "请帮我梳理右侧文件预览和 Composer 输入体验的收口要点：\n1. 支持多行自适应高度与 Shift+Enter 换行\n2. 核对 Hero 态工作区快速切换菜单的留白与层次\n3. 验证跨平台 Ctrl+V 粘贴截图与文件附件胶囊",
                        );
                        self.state.composer_attachments = vec![
                            "desktop/icons/icon.png".into(),
                            "reports/Q4产品汇报.pptx".into(),
                            "metrics/营收明细.xlsx".into(),
                            "docs/PLAN_DESKTOP_ICED_REACT_PARITY.md".into(),
                        ];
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
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        tasks_out.push(self.update(Message::OpenModelPicker(ModelPickerTarget::Main)));
                    }
                    Some("risk_confirm") => {
                        self.state.risk_confirm_target = Some((PermissionTarget::Main,
                            self.state.tasks.iter().find(|t| !t.archived).map(|t| t.task_id.clone())));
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
                        self.state.hero_mode = false;
                        self.state.right_open = true;
                        self.state.right_panel_width = 430.0;
                        self.state.inspector_tab = InspectorTab::Preview;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        tasks_out.push(self.update(Message::LoadWorkspaceFiles));
                    }
                    Some("queued_messages") => {
                        let id = "demo-queue";
                        self.state.hero_mode = false;
                        self.state.active_task_id = Some(id.into());
                        self.state.tasks = vec![serde_json::from_value(json!({
                            "task_id":id,"status":"running","title":"排队消息验收"
                        })).unwrap()];
                        let events = [
                            AgentEventItem { seq:1, time:0, event_type:"user/message".into(), data:json!({"text":"先核对当前运行状态。"}) },
                            AgentEventItem { seq:2, time:0, event_type:"user/interjection".into(), data:json!({"text":"补充：保留当前日志。"}) },
                        ];
                        self.state.transcript_blocks = build_transcript_blocks(&events);
                        self.state.set_draft("**下一轮**请核对这个结果。\n\n- 第一项：核对生成的文件和日志，保留完整上下文。\n- 第二项：确认这一段正文没有被缩写或省略。");
                        let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../desktop/icons/icon.png");
                        self.state.composer_attachments = vec![icon.to_string_lossy().into_owned()];
                        tasks_out.push(self.update(Message::QueuePrompt));
                    }
                    Some("copied_file_reference") => {
                        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
                        self.state.selected_workspace = Some(root.to_string_lossy().into_owned());
                        self.state.hero_mode = false;
                        self.state.right_open = false;
                        self.state.active_task_id = Some("demo-file-reference".into());
                        let reference = |file: &str| {
                            let abs = root.join(file).to_string_lossy().replace('\\', "/");
                            format!("[{}](file;file:///{})", workspace_basename(file), abs.trim_start_matches('/'))
                        };
                        tasks_out.push(self.update(Message::ComposerPasteResolved {
                            files: Vec::new(), fallback_text: Some(reference("desktop-iced/Cargo.toml")),
                        }));
                        let text = format!("请核对这份文件。\n\n{}", reference("AGENTS.md"));
                        self.state.transcript_blocks = build_transcript_blocks(&[AgentEventItem {
                            seq: 1, time: 0, event_type: "user/message".into(), data: json!({"text": text}),
                        }]);
                    }
                    Some("user_attachment_message") => {
                        let task = "demo-user-attachments";
                        self.state.hero_mode = false;
                        self.state.right_open = false;
                        self.state.active_task_id = Some(task.into());
                        let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("../desktop/icons/icon.png");
                        let id = format!("sha256:{}", "f".repeat(64));
                        let events = [AgentEventItem { seq: 1, time: 0, event_type: "user/message".into(), data: json!({
                            "message":{"content":[
                                {"type":"text","text":"请核对这张图片和验收文件。"},
                                {"type":"image","attachment":{"name":"app-icon.png","attachmentId":id}},
                                {"type":"file","attachment":{"name":"验收清单.md","attachmentId":"file-1"}}
                            ]}
                        })}];
                        let attachments = extract_user_attachments(&events[0]);
                        self.state.user_attachment_paths.insert(attachments[0].download_url(task).unwrap(), Some(image));
                        self.state.transcript_blocks = build_transcript_blocks(&events);
                    }
                    Some("chat_disclosure_anchor") => {
                        self.state.hero_mode = false;
                        self.state.right_open = false;
                        self.state.active_task_id = Some("demo-disclosure-anchor".into());
                        self.state.chat_history_start = Some(16);
                        self.state.chat_scrolled_away = true;
                        self.state.expanded_process.clear();
                        let mut events = Vec::new();
                        for turn in 1..=21 {
                            events.push(json!({"type":"user/message","data":{"text":format!("历史问题 {turn:02}")}}));
                            if turn == 10 {
                                let details = (1..=32).map(|i| format!("第 {i} 项长过程明细\n\n")).collect::<String>();
                                events.push(json!({"type":"assistant/reasoning","data":{"delta":details}}));
                            }
                            events.push(json!({"type":"assistant/message","data":{"text":format!("历史答复 {turn:02}")}}));
                        }
                        let events = events.into_iter().enumerate().map(|(seq, mut event)| {
                            event["seq"] = json!(seq + 1);
                            serde_json::from_value(event).expect("headless disclosure event fixture")
                        }).collect::<Vec<AgentEventItem>>();
                        self.state.transcript_blocks = build_transcript_blocks(&events);
                        // Simulate reading near the oldest loaded message without paging back.
                        tasks_out.push(operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::END));
                    }
                    Some("chat_history_prepend") => {
                        self.state.hero_mode = false;
                        self.state.right_open = false;
                        self.state.active_task_id = Some("demo-history-prepend".into());
                        self.state.chat_history_start = None;
                        self.state.chat_scrolled_away = false;
                        self.state.expanded_process.clear();
                        let mut events = Vec::new();
                        for turn in 1..=28 {
                            let question = format!("历史问题 {turn:02}");
                            let answer = format!("历史答复 {turn:02}：完整保留本轮消息和执行过程。");
                            events.push(json!({"type":"user/message","data":{"text":question}}));
                            if turn == 28 {
                                for index in 0..96 {
                                    events.push(json!({"type":"tool/call","data":{"name":"io.read","callId":index.to_string(),"input":{"path":"desktop-iced/src/views/chat.rs"}}}));
                                }
                            }
                            events.push(json!({"type":"assistant/message","data":{"message":{"content":[{"type":"text","text":answer}]}}}));
                        }
                        let events = events.into_iter().enumerate().map(|(seq, mut event)| {
                            event["seq"] = json!(seq + 1);
                            serde_json::from_value(event).expect("headless history event fixture")
                        }).collect::<Vec<AgentEventItem>>();
                        self.state.transcript_blocks = build_transcript_blocks(&events);
                        tasks_out.push(operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START));
                    }
                    Some("chat_markdown_image" | "right_markdown_image") => {
                        let in_panel = shot_state.as_deref() == Some("right_markdown_image");
                        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
                        let workspace = root.to_string_lossy().into_owned();
                        self.state.selected_workspace = Some(workspace.clone());
                        self.state.hero_mode = false;
                        self.state.right_open = in_panel;
                        self.state.active_task_id = Some("demo-markdown-image".into());
                        self.state.tasks.push(serde_json::from_value(json!({
                            "task_id":"demo-markdown-image", "title":"Markdown 图片预览",
                            "status":"completed", "kind":"code", "workspace": workspace,
                        })).unwrap());
                        let markdown = "## Markdown 图片预览\n\n![聊天图片预览](desktop/icons/icon.png)\n\n![找不到文件](desktop/icons/not-found.png)";
                        self.state.apply_chat_events(vec![
                            AgentEventItem { seq:1,time:0,event_type:"user/message".into(),data:json!({"turn":1,"text":"展示 Markdown 图片。"}) },
                            AgentEventItem { seq:2,time:0,event_type:"assistant/message".into(),data:json!({"turn":1,"message":{"content":markdown}}) },
                        ]);
                        if in_panel {
                            self.state.right_panel_width = 430.0;
                            self.state.inspector_tab = InspectorTab::Preview;
                            let path = "docs/demo-image.md".to_owned();
                            let text = "## 文档相对路径\n\n![文档图片预览](../desktop/icons/icon.png)".to_owned();
                            self.state.open_preview_tabs = vec![OpenPreviewTab {
                                path: path.clone(),
                                doc: Some(WorkspaceDoc {
                                    path, version: "v1".into(), bytes: text.len(), line_ending: "lf".into(),
                                    truncated: false, binary: false, editable: true, text: text.clone(),
                                }),
                                editor_columns: Self::preview_columns(&text),
                                editor_viewport: Default::default(), highlight_lines: None,
                                is_image: false, is_svg: false, image_path: None, markdown_source: false,
                                editor: iced::widget::text_editor::Content::with_text(&text),
                                dirty: false, saving: false, loading: false, error: None,
                            }];
                            self.state.active_preview_idx = 0;
                        }
                    }
                    Some("chat_user_question") => {
                        self.state.hero_mode = false;
                        self.state.right_open = false;
                        let task = "demo-user-question";
                        self.state.active_task_id = Some(task.into());
                        self.state.tasks.push(serde_json::from_value(json!({
                            "task_id":task,"title":"确认预览布局","status":"completed","kind":"code",
                        })).unwrap());
                        let events = [
                            AgentEventItem { seq:1,time:0,event_type:"user/message".into(),data:json!({"turn":1,"text":"把工作区的文件预览整理一下。"}) },
                            AgentEventItem { seq:2,time:0,event_type:"assistant/message".into(),data:json!({
                                "turn":1,"message":{"content":"你希望文件预览默认怎么打开？"},
                                "user_question":{"question":"你希望文件预览默认怎么打开？","options":[
                                    {"label":"在右侧打开","description":"保留当前对话，方便同时查看代码和回复。","recommended":true},
                                    {"label":"打开编辑器全览","description":"给文件更多空间，适合连续阅读和修改。"},
                                    {"label":"沿用现有行为","description":"只整理布局，不改变默认打开方式。"}
                                ]}
                            }) },
                        ];
                        self.state.apply_chat_events(events.to_vec());
                    }
                    Some("chat_process_tool" | "chat_process_reasoning") => {
                        const TASK: &str = "demo-compact-process";
                        self.state.hero_mode = false;
                        self.state.right_open = false;
                        self.state.active_task_id = Some(TASK.into());
                        self.state.tasks.retain(|task| task.task_id != TASK);
                        self.state.tasks.push(serde_json::from_value(json!({
                            "task_id": TASK, "status": "running", "title": "Markdown 与执行过程",
                        })).expect("headless task fixture"));
                        self.state.expanded_process.clear();
                        self.state.expanded_tools.clear();
                        self.state.cached_visuals.clear();
                        let markdown = "## 发布验收\n\n请检查 **离线构建** 和 `main.rs`。\n\n- [x] 核对配置\n- [ ] 验证改动\n\n```rust\nfn verify() {\n    assert!(true);\n}\n```";
                        let mut events = vec![
                            json!({"seq":1,"type":"user/message","data":{"text":markdown}}),
                            json!({"seq":2,"type":"assistant/reasoning","data":{"delta":"先核对当前工作区。\n确认离线构建能命中缓存。"}}),
                            json!({"seq":3,"type":"tool/call","data":{"name":"io.read","callId":"read","input":{"path":"desktop-iced/src/views/chat.rs"}}}),
                            json!({"seq":4,"type":"tool/result","data":{"callId":"read","output":"source loaded"}}),
                        ];
                        if shot_state.as_deref() == Some("chat_process_reasoning") {
                            events.push(json!({"seq":5,"type":"assistant/reasoning","data":{"delta":"当前要确认执行摘要不会遮住最终回复。接下来检查工具调用密集的历史会话，保证完整的上下文能随滚动及时出现；这段较长的思考文字应该自然换行，最后几个字也必须看得到。"}}));
                        } else {
                            events.push(json!({"seq":5,"type":"tool/call","data":{"name":"io.read","callId":"render","input":{"path":"desktop-iced/src/views/long-directory-for-the-running-step/another-long-directory-for-wrapping/historical-transcript-renderer-final-marker.rs"}}}));
                        }
                        let events = events.into_iter().map(|event| {
                            serde_json::from_value(event).expect("headless event fixture")
                        }).collect::<Vec<AgentEventItem>>();
                        self.state.transcript_blocks = build_transcript_blocks(&events);
                    }
                    Some("tool_json_and_table") => {
                        self.state.hero_mode = false;
                        self.state.active_dock = ActiveDock::Home;
                        self.state.active_task_id = Some("demo-g09".into());
                        self.state.right_open = false;
                        let icon_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                            .join("../desktop/icons/icon.png");
                        let demo_args = json!({
                            "target": "desktop-iced",
                            "include_metrics": true
                        });
                        let demo_res = json!({
                            "status": "passed",
                            "duration_ms": 1420,
                            "zero_warnings": true,
                            "deprecated_api": null,
                            "modules": {
                                "right_panel": "G07 multi-tab + #L highlight",
                                "composer": "G08 multiline + paste",
                                "tool_format": "G09 JsonTree + VisualEvidence"
                            },
                            "checks": [
                                "cargo test --offline",
                                "cargo build --offline",
                                "wgpu screenshot verify"
                            ]
                        });
                        let full_res = serde_json::to_string_pretty(&demo_res).unwrap_or_default();
                        let meta = tool_format::classify_tool(
                            "browser_screenshot",
                            &demo_args,
                            &demo_res,
                            "done",
                            Some(1420),
                        );
                        self.state.transcript_blocks = vec![
                            TranscriptBlock::User {
                                seq: 1,
                                turn: 1,
                                text: "请检查 G09 的 JSON Tree 折叠树、视觉证据缩略条以及 Markdown GFM 表格渲染效果。".into(),
                                studio_badge: None,
                                attachments: Vec::new(),
                                interjection: false,
                            },
                            TranscriptBlock::Tool {
                                seq: 2,
                                call_id: "call-g09-demo".into(),
                                name: "browser_screenshot".into(),
                                meta,
                                status: "done".into(),
                                args_val: demo_args,
                                result_val: demo_res,
                                full_args: r#"{"target":"desktop-iced","include_metrics":true}"#.into(),
                                full_result: full_res.clone(),
                                result_preview: full_res,
                            },
                            TranscriptBlock::Assistant {
                                seq: 3,
                                turn: 1,
                                text: "已完成 **G09** 三项核心组件升级，各模块实测状态如下：\n\n| 模块编号 | 组件名称 | 核心交互与视觉特性 | 当前状态 |\n| --- | --- | --- | --- |\n| G07 | FilePreviewPane | 多标签切换、等宽行号、#L 高亮自动定位 | 已验收 |\n| G08 | Multiline Composer | 44–180px 自适应高度、Hero 工作区切换、Ctrl+V 粘贴 | 已验收 |\n| G09 | JsonTree & GFM Table | 语法着色可折叠树、无边框斑马纹表格、缩略条直入灯箱 | 实机审图中 |\n| G10 | Blueprint Canvas | 节点点选拖拽缩放 + 9 模式检查抽屉 + 蓝图助手 | 待推进 |\n".into(),
                                reasoning: String::new(),
                                streaming: false,
                                question: None,
                            },
                        ];
                        self.state.expanded_process.insert(2);
                        self.state.expanded_tools.insert(2);
                        // Collapse `checks` array by default in demo so both collapsed badge `[… 3 items]`
                        // and expanded object `{ 3 }` plus full GFM table fit on one screen!
                        self.state.toggled_json_paths.insert("2.checks".into());
                        self.state.cached_visuals = vec![
                            VisualEvidenceItem {
                                task_id: "demo-g09".into(),
                                artifact_id: "shot-main.png".into(),
                                tool: "screenshot".into(),
                                call_id: Some("call-g09-demo".into()),
                            },
                            VisualEvidenceItem {
                                task_id: "demo-g09".into(),
                                artifact_id: "brand-2x.png".into(),
                                tool: "analyze".into(),
                                call_id: Some("call-g09-demo".into()),
                            },
                        ];
                        if icon_path.is_file() {
                            self.state.visual_cache_paths.insert(
                                "demo-g09/shot-main.png".into(),
                                icon_path.clone(),
                            );
                            self.state.visual_cache_paths.insert(
                                "demo-g09/brand-2x.png".into(),
                                icon_path,
                            );
                        }
                        tasks_out.push(operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START));
                    }
                    Some("right_large_diff") => {
                        self.state.hero_mode = false;
                        self.state.right_open = true;
                        self.state.right_panel_width = 570.0;
                        self.state.inspector_tab = InspectorTab::Changes;
                        let path = "desktop-iced/src/main.rs".to_owned();
                        let old: Vec<_> = (1..=7200).map(|i| format!("// original line {i}")).collect();
                        let mut new = old.clone();
                        new.splice(7197..7197, (1..=4).map(|i| format!("// bottom insertion {i}")));
                        new.splice(3..3, (1..=3).map(|i| format!("// top insertion {i}")));
                        self.state.active_diff = Some(FileDiff {
                            path: path.clone(), old_text: old.join("\n"), new_text: Some(new.join("\n")),
                            ..FileDiff::default()
                        });
                        self.state.selected_diff_path = path.clone();
                        self.state.cached_changes = vec![TurnChangeSummary { turn: 1,
                            files: vec![FileChangeEntry { path, added: 7, deleted: 0, reverted: false }],
                            undo_available: false,
                        }];
                    }
                    Some("right_preview_tabs") | Some("right_preview_image") | Some("right_preview_editor") => {
                        let show_image = shot_state.as_deref() == Some("right_preview_image");
                        self.state.hero_mode = false;
                        self.state.right_open = true;
                        self.state.right_panel_width = 430.0;
                        self.state.inspector_tab = InspectorTab::Preview;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        let sample_rs = [
                            "//! Right Tonal Inspector (`预览 | 变更`) + Multi-Tab Preview",
                            "use crate::kernel::{ParsedFileLink, parse_local_file_link};",
                            "use crate::state::{AppRuntime, Message, OpenPreviewTab};",
                            "use crate::theme::{Palette, flat_surface, paper_scroll};",
                            "use iced::{Alignment, Element, Length, Padding};",
                            "",
                            "pub const PREVIEW_CODE_LINE_HEIGHT: f32 = 19.0;",
                            "",
                            "/// Resolve local `#L15-L22` target and jump to the matching line.",
                            "pub fn open_preview_target(",
                            "    app: &mut AppRuntime,",
                            "    href: &str,",
                            ") -> Option<ParsedFileLink> {",
                            "    let ws = app.active_workspace();",
                            "    let parsed = parse_local_file_link(href, &ws)?;",
                            "    if let Some(idx) = app.open_preview_tabs.iter().position(|t| t.path == parsed.path) {",
                            "        app.active_preview_idx = idx;",
                            "        app.open_preview_tabs[idx].highlight_lines = parsed.lines;",
                            "    } else {",
                            "        app.open_preview_tabs.push(OpenPreviewTab::new(parsed.path.clone(), parsed.lines));",
                            "        app.active_preview_idx = app.open_preview_tabs.len() - 1;",
                            "    }",
                            "    Some(parsed)",
                            "}",
                            "",
                            "/// Keep line numbers right-aligned and vertically locked to code rows.",
                            "pub fn format_line_badge(range: (usize, usize)) -> String {",
                            "    if range.0 == range.1 {",
                            "        format!(\"L{}\", range.0)",
                            "    } else {",
                            "        format!(\"L{}-{}\", range.0, range.1)",
                            "    }",
                            "}",
                        ]
                        .join("\n");
                        let icon_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                            .join("../desktop/icons/icon.png");
                        let sample_editor = iced::widget::text_editor::Content::with_text(&sample_rs);
                        let md_text = "# QuickAgent Desktop Parity\n\n- **G07**: Multi-tab file preview & `#L` jump\n".to_string();
                        let md_editor = iced::widget::text_editor::Content::with_text(&md_text);
                        self.state.open_preview_tabs = vec![
                            OpenPreviewTab {
                                path: "desktop-iced/src/views/right_panel.rs".into(),
                                editor_columns: Self::preview_columns(&sample_rs),
                                editor_viewport: Default::default(),
                                doc: Some(WorkspaceDoc {
                                    path: "desktop-iced/src/views/right_panel.rs".into(),
                                    version: "v1".into(),
                                    bytes: sample_rs.len(),
                                    line_ending: "lf".into(),
                                    truncated: false,
                                    binary: false,
                                    editable: true,
                                    text: sample_rs,
                                }),
                                highlight_lines: Some((15, 22)),
                                is_image: false,
                                is_svg: false,
                                image_path: None,
                                markdown_source: false,

                                editor: sample_editor,
                                dirty: false,
                                saving: false,
                                loading: false,
                                error: None,
                            },
                            OpenPreviewTab {
                                path: "docs/PLAN_DESKTOP_ICED_REACT_PARITY.md".into(),
                                editor_columns: Self::preview_columns(&md_text),
                                editor_viewport: Default::default(),
                                doc: Some(WorkspaceDoc {
                                    path: "docs/PLAN_DESKTOP_ICED_REACT_PARITY.md".into(),
                                    version: "v1".into(),
                                    bytes: md_text.len(),
                                    line_ending: "lf".into(),
                                    truncated: false,
                                    binary: false,
                                    editable: true,
                                    text: md_text,
                                }),
                                highlight_lines: None,
                                is_image: false,
                                is_svg: false,
                                image_path: None,
                                markdown_source: false,
                                editor: md_editor,
                                dirty: false,
                                saving: false,
                                loading: false,
                                error: None,
                            },
                            OpenPreviewTab {
                                path: "desktop/icons/icon.png".into(),
                                editor_columns: 0,
                                editor_viewport: Default::default(),
                                doc: None,
                                highlight_lines: None,
                                is_image: true,
                                is_svg: false,
                                image_path: icon_path.is_file().then_some(icon_path),
                                markdown_source: false,
                                editor: iced::widget::text_editor::Content::new(),
                                dirty: false,
                                saving: false,
                                loading: false,
                                error: None,
                            },
                        ];
                        self.state.active_preview_idx = if show_image { 2 } else { 0 };
                        self.state.workspace_files_root = Some(self.state.active_workspace());
                        self.state.workspace_files = vec![
                            "desktop-iced/src/views/right_panel.rs".into(),
                            "frontend/src/App.tsx".into(),
                            "scripts/check.py".into(),
                            "docs/PLAN_DESKTOP_ICED_REACT_PARITY.md".into(),
                            "desktop/icons/icon.png".into(),
                            "docs/architecture.pdf".into(),
                            "docs/quarterly-report.docx".into(),
                            "benchmarks/latency.xlsx".into(),
                            "docs/release-deck.pptx".into(),
                        ];
                        if !show_image {
                            let target_y = (15usize.saturating_sub(5) as f32)
                                * views::right_panel::PREVIEW_CODE_LINE_HEIGHT;
                            tasks_out.push(operation::scroll_to(
                                views::right_panel::preview_code_scroll_id(),
                                scrollable::AbsoluteOffset {
                                    x: 0.0,
                                    y: target_y,
                                },
                            ));
                        }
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
                            self.state.observer.enabled_sessions.insert(id.clone(), true);
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        self.state.right_open = true;
                        self.state.inspector_tab = InspectorTab::Observer;
                        self.state.observer.open = true;
                        tasks_out.push(self.load_observer_state());
                        tasks_out.push(self.update(Message::OpenModelPicker(ModelPickerTarget::Observer)));
                    }
                    Some("observer_edge_tab") => {
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            self.state.observer.enabled_sessions.insert(id.clone(), true);
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                        self.state.right_open = false;
                        self.state.observer.open = false;
                    }
                    Some("code_chat_office") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Office)));
                        self.state.code_chat.open = true;
                        self.state.right_panel_width = 410.0;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            tasks_out.push(self.update(Message::CodeChatSelectTask(
                                first.task_id.clone(),
                            )));
                        }
                        tasks_out.push(self.update(Message::OpenModelPicker(ModelPickerTarget::CodeChat)));
                    }
                    Some("blueprint") => {
                        self.state.workbench_mode = WorkbenchMode::Blueprint;
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Workbench)));
                    }
                    Some("blueprint_inspector")
                    | Some("blueprint_agent")
                    | Some("blueprint_modules")
                    | Some("blueprint_inbox") => {
                        let mode_tag = shot_state.as_deref().unwrap_or("blueprint_inspector");
                        let show_agent = mode_tag == "blueprint_agent";
                        self.state.active_dock = ActiveDock::Workbench;
                        self.state.workbench_mode = WorkbenchMode::Blueprint;
                        self.state.blueprint.view_kg_mode = true;
                        self.state.blueprint.active_namespace.clear();
                        self.state.blueprint.tab = Some(match mode_tag {
                            "blueprint_modules" => BlueprintTab::Modules,
                            "blueprint_inbox" => BlueprintTab::Inbox,
                            _ => BlueprintTab::Canvas,
                        });
                        self.state.blueprint.active_graph_id.clear();
                        self.state.blueprint.zoom = 1.0;
                        self.state.blueprint.selected_node_id = Some("blueprint-store".into());
                        self.state.blueprint.inspector_mode = BlueprintInspectorMode::Entities;
                        self.state.blueprint.impact_report = "目标实体：blueprint-store\n\n上游调用方 (2)：\n  • agent-service:routes (1 跳 · calls)\n  • observer-daemon:apply (1 跳 · composes)\n\n下游依赖 (1)：\n  • knowledge-graph:index (1 跳 · guards)\n\n红线不变量 (1)：\n  ! 写入前必须通过 SWC 语法校验并保留 Undo 快照".into();
                        self.state.blueprint.node_source = "export class BlueprintStore extends WorkspaceStore {\n  static anchors = [\n    'src/server/builtin_plugins/blueprint/store.rs:18',\n    'src/server/builtin_plugins/blueprint/routes.rs:95',\n  ];\n  static rules = ['落盘前必须 SWC 校验并保留撤销快照'];\n  graph = new KnowledgeGraph();\n\n  async applyObserverNote(note) {\n    this.validateSwcModules(note.modules);\n    return this.graph.rebuild();\n  }\n}".into();
                        let sample_module_code = "import { WorkspaceStore } from './core/store.js';\nimport { KnowledgeGraph } from './plugin/kg.js';\n\n/**\n * 蓝图持久化与原子撤销仓库\n */\nexport class BlueprintStore extends WorkspaceStore {\n  static anchors = [\n    'src/server/builtin_plugins/blueprint/store.rs:18',\n    'src/server/builtin_plugins/blueprint/routes.rs:95',\n  ];\n  static rules = [\n    '落盘前必须通过 SWC 语法校验',\n    '自动应用观察者提案必须写入撤销快照',\n  ];\n\n  graph = new KnowledgeGraph();\n  schemaVersion = 2;\n\n  async applyObserverNote(note) {\n    // 验证模块语法后原子写入\n    return this.graph.indexModules(note.modules);\n  }\n\n  undoSubmission(id) {\n    return this.restoreSnapshot(id);\n  }\n}\n";
                        self.state.blueprint.selected_module_ns = Some("plugin.blueprint".into());
                        self.state.blueprint.module_ns = "plugin.blueprint".into();
                        self.state.blueprint.module_code = sample_module_code.into();
                        self.state.blueprint.module_editor =
                            iced::widget::text_editor::Content::with_text(sample_module_code);
                        self.state.blueprint.module_error.clear();
                        self.state.blueprint.summary = Some(BlueprintStateSummary {
                            graphs: vec![
                                ("core-arch".into(), "核心运行时与蓝图闭环".into()),
                                ("desktop-ui".into(), "Iced 纯纸桌面端渲染链路".into()),
                            ],
                            playbooks: vec![BlueprintPlaybookSummary {
                                id: "pb-iced-verify".into(),
                                title: "Iced 桌面端实机 GPU 截图验收路径".into(),
                                trigger: "修改 desktop-iced UI 或蓝图视图后".into(),
                                summary: "cargo test → cargo build → QUICKAGENT_SHOT_STATE 逐像素审图".into(),
                                steps_count: 4,
                                anchor_count: 3,
                                ..Default::default()
                            }],
                            inbox: vec![
                                BlueprintInboxItem {
                                    id: "obs-sub-001".into(),
                                    title: "蓝图路由强制同源 Sec-Fetch-Site 校验".into(),
                                    kind: "blueprint".into(),
                                    trigger: "在原生客户端新增 /api/blueprint/* 写接口调用时".into(),
                                    status: "applied".into(),
                                    summary: "所有 /api/blueprint/* 路由都挂了 local_browser 中间件，POST/PUT/DELETE 必须携带 Sec-Fetch-Site: same-origin，否则稳定返回 403。".into(),
                                    anchor_files: vec![
                                        "src/server/builtin_plugins/blueprint/routes.rs".into(),
                                        "desktop-iced/src/kernel.rs".into(),
                                    ],
                                    source_task_id: Some("task-bp-audit".into()),
                                    source_task_title: "核查蓝图与观察者客户端实现".into(),
                                    created_at: "2026-12-01T08:23:05+08:00".into(),
                                    merged_playbook_id: Some("pb-iced-verify".into()),
                                    environment: vec!["所有蓝图 HTTP 写请求必须开启 same_origin = true".into()],
                                    pitfalls: vec![
                                        "POST /api/blueprint/observer/chat 请求体字段名为 message 而非 prompt".into(),
                                        "ObserverLink 已忽略字段名为 dismissed_ids 而非 dismissed_suggestion_ids".into(),
                                    ],
                                    verify_commands: vec!["cd desktop-iced && cargo test".into()],
                                    modules_count: 1,
                                    relations_count: 2,
                                },
                                BlueprintInboxItem {
                                    id: "obs-sub-002".into(),
                                    title: "JS 类蓝图模块 SWC 语法校验与 VM 预加载约定".into(),
                                    kind: "module".into(),
                                    trigger: "新增或重构 .quickagent/blueprint/modules/*.js 类蓝图时".into(),
                                    status: "pending".into(),
                                    summary: "可执行 JS 模块按命名空间映射文件路径，支持 extends 与属性实例化组合（new ClassName()），并自动在 run_js VM 中挂载为 BP.<ns>.<Class>。".into(),
                                    anchor_files: vec![
                                        "src/server/builtin_plugins/blueprint/js_modules.rs".into(),
                                        "src/server/builtin_plugins/blueprint/knowledge_graph.rs".into(),
                                    ],
                                    source_task_id: Some("task-js-bp".into()),
                                    source_task_title: "可执行 JS 类蓝图与知识图谱升级".into(),
                                    created_at: "2026-12-01T08:15:00+08:00".into(),
                                    merged_playbook_id: None,
                                    environment: vec!["单模块大小上限 512 KB，仅允许纯 JS（ES2022）".into()],
                                    pitfalls: vec!["暂仅支持具名 import { A } from './...'，避免 default/namespace 导入".into()],
                                    verify_commands: vec!["cargo test blueprint".into()],
                                    modules_count: 2,
                                    relations_count: 1,
                                },
                            ],
                            drifted_playbooks: 0,
                            drifted_ports: 0,
                        });
                        self.state.blueprint.kg = Some(BlueprintKgResponse {
                            primary_graph_id: Some("core-arch".into()),
                            kg: KgGraph {
                                namespaces: vec![
                                    "server.routes".into(),
                                    "plugin.blueprint".into(),
                                    "plugin.observer".into(),
                                    "plugin.kg".into(),
                                ],
                                nodes: vec![
                                    KgNode {
                                        id: "agent-service".into(),
                                        name: "AgentService".into(),
                                        namespace: "server.routes".into(),
                                        kind: "service".into(),
                                        source_kind: "js".into(),
                                        module_file: Some("server/routes.js".into()),
                                        extends: None,
                                        summary: "统一 HTTP/SSE 会话与工作区路由入口".into(),
                                        anchors: vec!["src/server/agent_service/routes.rs:42".into()],
                                        rules: Vec::new(),
                                        properties: vec![KgProperty {
                                            name: "store".into(),
                                            kind: "class_ref".into(),
                                            value: "new BlueprintStore()".into(),
                                            class_ref: Some("BlueprintStore".into()),
                                        }],
                                        ports: vec![KgPort {
                                            id: "dispatch".into(),
                                            name: "dispatch".into(),
                                            direction: "in".into(),
                                            signature: "dispatch(req)".into(),
                                            summary: "分发请求至内核服务".into(),
                                            line_start: 12,
                                            line_end: 28,
                                        }],
                                        x: Some(36.0),
                                        y: Some(36.0),
                                    },
                                    KgNode {
                                        id: "blueprint-store".into(),
                                        name: "BlueprintStore".into(),
                                        namespace: "plugin.blueprint".into(),
                                        kind: "store".into(),
                                        source_kind: "js".into(),
                                        module_file: Some("plugin/blueprint.js".into()),
                                        extends: Some("WorkspaceStore".into()),
                                        summary: "蓝图持久化、JS 模块校验与撤销快照仓库".into(),
                                        anchors: vec![
                                            "src/server/builtin_plugins/blueprint/store.rs:18".into(),
                                            "src/server/builtin_plugins/blueprint/routes.rs:95".into(),
                                        ],
                                        rules: vec!["落盘前必须 SWC 校验并保留撤销快照".into()],
                                        properties: vec![
                                            KgProperty {
                                                name: "graph".into(),
                                                kind: "class_ref".into(),
                                                value: "new KnowledgeGraph()".into(),
                                                class_ref: Some("KnowledgeGraph".into()),
                                            },
                                            KgProperty {
                                                name: "schemaVersion".into(),
                                                kind: "value".into(),
                                                value: "2".into(),
                                                class_ref: None,
                                            },
                                        ],
                                        ports: vec![
                                            KgPort {
                                                id: "applyObserverNote".into(),
                                                name: "applyObserverNote".into(),
                                                direction: "both".into(),
                                                signature: "async applyObserverNote(note)".into(),
                                                summary: "校验并原子写入观察者提案".into(),
                                                line_start: 18,
                                                line_end: 24,
                                            },
                                            KgPort {
                                                id: "undoSubmission".into(),
                                                name: "undoSubmission".into(),
                                                direction: "both".into(),
                                                signature: "undoSubmission(id)".into(),
                                                summary: "按快照撤销自动应用".into(),
                                                line_start: 26,
                                                line_end: 30,
                                            },
                                        ],
                                        x: Some(346.0),
                                        y: Some(92.0),
                                    },
                                    KgNode {
                                        id: "observer-daemon".into(),
                                        name: "ObserverDaemon".into(),
                                        namespace: "plugin.observer".into(),
                                        kind: "service".into(),
                                        source_kind: "js".into(),
                                        module_file: Some("plugin/observer.js".into()),
                                        extends: None,
                                        summary: "内核常驻只读观察者守护进程".into(),
                                        anchors: vec!["src/server/builtin_plugins/blueprint/observer_daemon.rs:12".into()],
                                        rules: vec!["只读观察者严禁触发写工具".into()],
                                        properties: vec![KgProperty {
                                            name: "store".into(),
                                            kind: "class_ref".into(),
                                            value: "new BlueprintStore()".into(),
                                            class_ref: Some("BlueprintStore".into()),
                                        }],
                                        ports: vec![KgPort {
                                            id: "triggerInspect".into(),
                                            name: "triggerInspect".into(),
                                            direction: "in".into(),
                                            signature: "async triggerInspect(taskId)".into(),
                                            summary: "轮次结束后自动旁观巡检".into(),
                                            line_start: 10,
                                            line_end: 22,
                                        }],
                                        x: Some(36.0),
                                        y: Some(218.0),
                                    },
                                    KgNode {
                                        id: "knowledge-graph".into(),
                                        name: "KnowledgeGraph".into(),
                                        namespace: "plugin.kg".into(),
                                        kind: "module".into(),
                                        source_kind: "js".into(),
                                        module_file: Some("plugin/kg.js".into()),
                                        extends: None,
                                        summary: "SWC AST 类图、语义边与相似类检索索引".into(),
                                        anchors: vec!["src/server/builtin_plugins/blueprint/knowledge_graph.rs:1".into()],
                                        rules: Vec::new(),
                                        properties: Vec::new(),
                                        ports: vec![KgPort {
                                            id: "indexModules".into(),
                                            name: "indexModules".into(),
                                            direction: "in".into(),
                                            signature: "indexModules(modules)".into(),
                                            summary: "聚合 AST 与语义关系边".into(),
                                            line_start: 8,
                                            line_end: 19,
                                        }],
                                        x: Some(346.0),
                                        y: Some(274.0),
                                    },
                                ],
                                edges: vec![
                                    KgEdge {
                                        id: "e-calls-1".into(),
                                        source_entity: "agent-service".into(),
                                        source_port: "dispatch".into(),
                                        target_entity: "blueprint-store".into(),
                                        target_port: "applyObserverNote".into(),
                                        relation: "calls".into(),
                                        label: "calls".into(),
                                        invariant: None,
                                        severity: "info".into(),
                                        origin: "semantic".into(),
                                    },
                                    KgEdge {
                                        id: "e-comp-1".into(),
                                        source_entity: "observer-daemon".into(),
                                        source_port: "store".into(),
                                        target_entity: "blueprint-store".into(),
                                        target_port: "".into(),
                                        relation: "composes".into(),
                                        label: "composes".into(),
                                        invariant: None,
                                        severity: "info".into(),
                                        origin: "ast".into(),
                                    },
                                    KgEdge {
                                        id: "e-guard-1".into(),
                                        source_entity: "blueprint-store".into(),
                                        source_port: "graph".into(),
                                        target_entity: "knowledge-graph".into(),
                                        target_port: "indexModules".into(),
                                        relation: "guards".into(),
                                        label: "guards".into(),
                                        invariant: Some("SWC 校验后才重建索引".into()),
                                        severity: "warn".into(),
                                        origin: "ast".into(),
                                    },
                                ],
                                similar_pairs: vec![SimilarClassHint {
                                    a: "plugin.blueprint.BlueprintStore".into(),
                                    b: "plugin.observer.ObserverDaemon".into(),
                                    reason: "共享蓝图路由锚点文件，建议复查职责边界".into(),
                                    shared_anchors: vec!["src/server/builtin_plugins/blueprint/routes.rs".into()],
                                }],
                                module_count: 3,
                                playbook_count: 1,
                            },
                            modules: vec![
                                BlueprintModule {
                                    namespace: "plugin.blueprint".into(),
                                    rel_file: "plugin/blueprint.js".into(),
                                    code: sample_module_code.into(),
                                    class_names: vec!["BlueprintStore".into()],
                                },
                                BlueprintModule {
                                    namespace: "plugin.observer".into(),
                                    rel_file: "plugin/observer.js".into(),
                                    code: "import { BlueprintStore } from './blueprint.js';\n\nexport class ObserverDaemon {\n  static anchors = ['src/server/builtin_plugins/blueprint/observer_daemon.rs:12'];\n  static rules = ['只读观察者严禁触发写工具'];\n  store = new BlueprintStore();\n\n  async triggerInspect(taskId) {\n    return this.store.applyObserverNote({ taskId });\n  }\n}\n".into(),
                                    class_names: vec!["ObserverDaemon".into()],
                                },
                                BlueprintModule {
                                    namespace: "plugin.kg".into(),
                                    rel_file: "plugin/kg.js".into(),
                                    code: "export class KnowledgeGraph {\n  static anchors = ['src/server/builtin_plugins/blueprint/knowledge_graph.rs:1'];\n  indexModules(modules) {\n    return modules.length;\n  }\n}\n".into(),
                                    class_names: vec!["KnowledgeGraph".into()],
                                },
                            ],
                            module_errors: Vec::new(),
                        });
                        if show_agent {
                            self.state.blueprint.agent.open = true;
                            self.state.blueprint.agent.blocks = vec![
                                TranscriptBlock::User {
                                    seq: 1,
                                    turn: 1,
                                    text: "分析 BlueprintStore 的影响面，并校验所有红线约束是否完整。".into(),
                                    studio_badge: None,
                                    attachments: Vec::new(),
                                    interjection: false,
                                },
                                TranscriptBlock::Tool {
                                    seq: 2,
                                    call_id: "bp-c1".into(),
                                    name: "blueprint__search".into(),
                                    meta: tool_format::classify_tool(
                                        "blueprint__search",
                                        &json!({"query": "BlueprintStore"}),
                                        &json!({"ok": true}),
                                        "done",
                                        Some(38),
                                    ),
                                    status: "done".into(),
                                    args_val: json!({}),
                                    result_val: json!({}),
                                    full_args: String::new(),
                                    full_result: String::new(),
                                    result_preview: String::new(),
                                },
                                TranscriptBlock::Assistant {
                                    seq: 3,
                                    turn: 1,
                                    text: "已核对 4 个可执行 JS 类实体与 3 条关系边：\n1. BlueprintStore 受 AgentService 与 ObserverDaemon 共同依赖；\n2. 下游 KnowledgeGraph 具备 guards 守卫边；\n3. 所有锚点文件均存在且无漂移，画布已同步更新。".into(),
                                    reasoning: String::new(),
                                    streaming: false,
                                    question: None,
                                },
                            ];
                        }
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
                    Some("ssh_terminal") | Some("ssh_server_modal") => {
                        let show_modal = shot_state.as_deref() == Some("ssh_server_modal");
                        self.state.active_dock = ActiveDock::Ssh;
                        self.state.ssh.tab = Some(SshTab::Terminal);
                        self.state.ssh.servers = vec![
                            SshServerItem {
                                id: "srv-prod-201".into(),
                                name: "prod-gpu-201".into(),
                                host: "10.0.12.201".into(),
                                port: 22,
                                username: "ops".into(),
                                auth_type: "key_file".into(),
                                env_tier: "prod".into(),
                                require_approval: true,
                                key_path: Some("~/.ssh/id_ed25519".into()),
                                default_dir: Some("/srv/rag-go".into()),
                                host_key_fingerprint: Some("SHA256:9xK2m...f8Q".into()),
                            },
                            SshServerItem {
                                id: "srv-dev-88".into(),
                                name: "dev-staging-88".into(),
                                host: "10.0.12.88".into(),
                                port: 2222,
                                username: "deploy".into(),
                                auth_type: "password".into(),
                                env_tier: "staging".into(),
                                require_approval: false,
                                key_path: None,
                                default_dir: Some("/opt/quickagent".into()),
                                host_key_fingerprint: None,
                            },
                        ];
                        self.state.ssh.selected_id = Some("srv-prod-201".into());
                        self.state.ssh.term_history = vec![
                            "uname -a".into(),
                            "systemctl status rag-api --no-pager".into(),
                        ];
                        self.state.ssh.term_lines = vec![
                            SshTermLine {
                                kind: SshTermLineKind::Info,
                                text: "已就绪 · prod-gpu-201 (ops@10.0.12.201:22 · key_file)".into(),
                            },
                            SshTermLine {
                                kind: SshTermLineKind::Prompt,
                                text: "ops@10.0.12.201:~$ uname -a".into(),
                            },
                            SshTermLine {
                                kind: SshTermLineKind::Output,
                                text: "Linux prod-gpu-201 6.8.0-49-generic #49-Ubuntu SMP x86_64 GNU/Linux".into(),
                            },
                            SshTermLine {
                                kind: SshTermLineKind::Prompt,
                                text: "ops@10.0.12.201:~$ systemctl status rag-api --no-pager".into(),
                            },
                            SshTermLine {
                                kind: SshTermLineKind::Output,
                                text: "● rag-api.service - QuickAgent RAG Go Backend\n   Loaded: loaded (/etc/systemd/system/rag-api.service; enabled)\n   Active: active (running) since Mon 2026-11-30 09:12:41 CST; 10h ago\n   Memory: 248.6M (peak: 312.0M)".into(),
                            },
                        ];
                        if show_modal {
                            self.state.ssh.server_modal = Some(SshServerModalState {
                                editing_id: Some("srv-prod-201".into()),
                                name: "prod-gpu-201".into(),
                                host: "10.0.12.201".into(),
                                port: "22".into(),
                                username: "ops".into(),
                                auth_type: "key_file".into(),
                                key_path: "~/.ssh/id_ed25519".into(),
                                secret: String::new(),
                                env_tier: "prod".into(),
                                default_dir: "/srv/rag-go".into(),
                                notes: "华东生产 GPU 推理节点".into(),
                                saving: false,
                            });
                        }
                    }
                    Some("interrupted") => {
                        self.state.hero_mode = false;
                        self.state.active_dock = ActiveDock::Home;
                        let tid = "task-interrupted-demo".to_owned();
                        self.state.active_task_id = Some(tid.clone());
                        self.state.tasks = vec![TaskItem {
                            task_id: tid.clone(),
                            status: "interrupted".into(),
                            title: Some("实现原生 word-iced 编辑器与 A4 排版".into()),
                            prompt: "请实现 word-iced 原生编辑器".into(),
                            workspace: Some(
                                "/home/goodtime/Documents/project/codex-workspace-mcp".into(),
                            ),
                            model: "gpt-6.2-sol".into(),
                            created_at: 1_796_197_400_000,
                            updated_at: 1_796_198_383_000,
                            pinned: false,
                            ..Default::default()
                        }];
                        self.state.events = vec![
                            AgentEventItem {
                                seq: 1,
                                event_type: "user/message".into(),
                                time: 1_796_197_400_000,
                                data: json!({ "text": "实现原生 word-iced 编辑器，完成后跑单测和无头截图自检。" }),
                            },
                            AgentEventItem {
                                seq: 2,
                                event_type: "assistant/message".into(),
                                time: 1_796_198_383_000,
                                data: json!({ "text": "已完成 `backend.rs`、`model.rs`、`ui.rs` 编写，准备执行最终测试…" }),
                            },
                        ];
                        self.state.external_studio_context = Some(ExternalStudioContext {
                            plugin_id: "word".into(),
                            badge: "Word Studio".into(),
                            detail: "Fieldwork Report.docx · p_summary".into(),
                            prompt_text: "当前选中段落 p_summary".into(),
                            updated_at_ms: 1_796_198_390_000,
                        });
                    }
                    Some("office") => {
                        if self.state.plugins_inventory.is_none() {
                            self.state.studio_catalog = build_studio_catalog(&demo_office_studio_packages());
                        }
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Office)));
                    }
                    Some("office_g12") | Some("warm_cotton") => {
                        if shot_state.as_deref() == Some("warm_cotton") {
                            self.state.tone = PaperTone::WarmCotton;
                            self.text_cache
                                .sync_display(self.state.tone, self.state.scale_factor);
                        }
                        if self.state.plugins_inventory.is_none() {
                            self.state.studio_catalog = build_studio_catalog(&demo_office_studio_packages());
                        }
                        self.state.active_dock = ActiveDock::Office;
                        self.state.office_recents = vec![
                            OfficeRecentDoc {
                                path: "docs/PLAN_DESKTOP_ICED_REACT_PARITY.md".into(),
                                name: "PLAN_DESKTOP_ICED_REACT_PARITY.md".into(),
                                slot_id: "markdown".into(),
                                file_url: String::new(),
                            },
                            OfficeRecentDoc {
                                path: "docs/releases/QuickAgent-v2.0-Overview.pptx".into(),
                                name: "QuickAgent-v2.0-Overview.pptx".into(),
                                slot_id: "ppt".into(),
                                file_url: String::new(),
                            },
                            OfficeRecentDoc {
                                path: "docs/Q4-Architecture-Review.docx".into(),
                                name: "Q4-Architecture-Review.docx".into(),
                                slot_id: "word".into(),
                                file_url: String::new(),
                            },
                            OfficeRecentDoc {
                                path: "benchmarks/latency-matrix.xlsx".into(),
                                name: "latency-matrix.xlsx".into(),
                                slot_id: "excel".into(),
                                file_url: String::new(),
                            },
                        ];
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
                    if self.state.is_active_running() || self.state.visible_pending(PermissionTarget::Main).any(|p| p.receipt.is_some()) {
                        batch.push(self.poll_main_chat(tid));
                    }
                }
                if self.state.observer_enabled_for_active()
                    && (self.state.observer_is_running()
                        || (self.state.right_open
                            && self.state.inspector_tab == InspectorTab::Observer))
                {
                    if let Some(obs_tid) = self
                        .state
                        .observer
                        .state
                        .as_ref()
                        .and_then(|s| s.link.observer_task_id.clone())
                    {
                        let c = client.clone();
                        batch.push(Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    let events = c.get_task_events(&obs_tid).unwrap_or_default();
                                    (obs_tid, events)
                                })
                                .await
                                .unwrap_or_default()
                            },
                            |(observer_task_id, events)| Message::ObserverEventsLoaded {
                                observer_task_id,
                                events,
                            },
                        ));
                    }
                }
                if self.state.code_chat.open {
                    if let Some(tid) = self.state.code_chat.task_id.clone() {
                        if self.state.code_chat_is_running() || self.state.visible_pending(PermissionTarget::CodeChat).any(|p| p.receipt.is_some()) {
                            batch.push(self.poll_code_chat(tid));
                        }
                    }
                }
                if self.state.blueprint.agent.open {
                    if let Some(tid) = self.state.blueprint.agent.task_id.clone() {
                        if self.state.blueprint.agent.running || self.state.blueprint.agent.sending {
                            let c = client.clone();
                            batch.push(Task::perform(
                                async move {
                                    tokio::task::spawn_blocking(move || {
                                        let running = c
                                            .get_task(&tid)
                                            .ok()
                                            .map(|t| {
                                                matches!(
                                                    t.status.as_str(),
                                                    "running" | "queued" | "in_progress"
                                                )
                                            })
                                            .unwrap_or(false);
                                        let events = c.get_task_events(&tid).unwrap_or_default();
                                        (tid, events, running)
                                    })
                                    .await
                                    .unwrap_or_else(|_| (String::new(), Vec::new(), false))
                                },
                                |(task_id, events, running)| Message::BlueprintAgentEventsLoaded {
                                    task_id,
                                    events,
                                    running,
                                },
                            ));
                        }
                    }
                }
                let ctx_client = client.clone();
                batch.push(Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            ctx_client.list_studio_contexts().unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::StudioContextsLoaded,
                ));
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
            Message::TasksRefreshed(mut tasks) => {
                let was_running = self.state.is_active_running();
                let had_approval = self
                    .state
                    .active_task()
                    .map(|t| t.awaiting_approval)
                    .unwrap_or(false);
                if !tasks.is_empty() {
                    for task in &mut tasks {
                        self.state.retain_newer_generation(task);
                    }
                    for id in [&self.state.active_task_id, &self.state.code_chat.task_id].into_iter().flatten() {
                        if !tasks.iter().any(|task| &task.task_id == id)
                            && let Some(task) = self.state.tasks.iter().find(|task| &task.task_id == id)
                        {
                            tasks.push(task.clone());
                        }
                    }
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
                } else if !had_approval && now_approval {
                    send_desktop_notification("QuickAgent", "有工具操作等待您的审批");
                }
                Task::batch([
                    self.dispatch_queued(PermissionTarget::Main, 0, false),
                    self.dispatch_queued(PermissionTarget::CodeChat, 0, false),
                ])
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
                self.state.window_width = w.max(1.0);
                self.state.window_height = h.max(480.0);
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
                    let win_w = self.state.window_width.max(760.0);
                    let dock_w = DOCK_WIDTH;
                    let columns = self.state.workspace_columns();
                    let code_chat_w = if columns.right > 0.0 && self.state.active_dock != ActiveDock::Home {
                        columns.right + SPLITTER_WIDTH
                    } else { 0.0 };
                    let home_right_w = if columns.right > 0.0 && self.state.active_dock == ActiveDock::Home {
                        columns.right + SPLITTER_WIDTH
                    } else { 0.0 };
                    let home_left_w = if self.state.active_dock != ActiveDock::Home {
                        0.0
                    } else if self.state.sidebar_collapsed && !self.state.editor_overview {
                        columns.left
                    } else {
                        columns.left + SPLITTER_WIDTH
                    };
                    let ratio_between = |x_start: f32, x_end: f32| -> f32 {
                        let span = (x_end - x_start).max(200.0);
                        ((cursor_x - x_start) / span).clamp(0.22, 0.78)
                    };

                    match side {
                        ResizeSide::Left => {
                            self.state.prefer_left_panel = true;
                            self.state.sidebar_width = (cursor_x - DOCK_WIDTH - SPLITTER_WIDTH / 2.0)
                                .max(MIN_SIDEBAR_WIDTH);
                            self.state.sidebar_width = self.state.workspace_columns().left.max(MIN_SIDEBAR_WIDTH);
                        }
                        ResizeSide::Right => {
                            self.state.prefer_left_panel = false;
                            let min_width = if self.state.active_dock == ActiveDock::Home {
                                MIN_INSPECTOR_WIDTH
                            } else {
                                MIN_COMPANION_WIDTH
                            };
                            self.state.right_panel_width = (self.state.window_width - cursor_x - SPLITTER_WIDTH / 2.0)
                                .max(min_width);
                            self.state.right_panel_width = self.state.workspace_columns().right.max(min_width);
                        }
                        ResizeSide::FlowRight => {
                            let x_right = win_w - home_right_w;
                            let max_w = (x_right - dock_w - home_left_w - 280.0).clamp(220.0, 560.0);
                            self.state.splits.flow_right_width = (x_right - cursor_x).clamp(220.0, max_w);
                        }
                        ResizeSide::BlueprintLeft => {
                            let right_used = self.state.splits.blueprint_right_width + 10.0;
                            let max_w = (win_w - dock_w - right_used - 280.0).clamp(180.0, 440.0);
                            self.state.splits.blueprint_left_width = (cursor_x - dock_w).clamp(180.0, max_w);
                        }
                        ResizeSide::BlueprintRight => {
                            let left_used = self.state.splits.blueprint_left_width + 10.0;
                            let max_w = (win_w - dock_w - left_used - 280.0).clamp(240.0, 620.0);
                            self.state.splits.blueprint_right_width = (win_w - cursor_x).clamp(240.0, max_w);
                        }
                        ResizeSide::BlueprintModulesOutline => {
                            let left_used = self.state.splits.blueprint_left_width + 10.0;
                            let x_right = win_w - 18.0;
                            let max_w = (x_right - dock_w - left_used - 280.0).clamp(200.0, 560.0);
                            self.state.splits.blueprint_modules_outline_width =
                                (x_right - cursor_x).clamp(200.0, max_w);
                        }
                        ResizeSide::SkillLeft => {
                            let max_w = (win_w - dock_w - 360.0).clamp(180.0, 480.0);
                            self.state.splits.skill_left_width = (cursor_x - dock_w).clamp(180.0, max_w);
                        }
                        ResizeSide::GitLeft => {
                            let max_w = (win_w - dock_w - code_chat_w - 400.0).clamp(170.0, 460.0);
                            self.state.splits.git_left_width = (cursor_x - dock_w).clamp(170.0, max_w);
                        }
                        ResizeSide::GitInnerSplit => {
                            let x_start = dock_w + self.state.splits.git_left_width + 10.0 + 18.0;
                            let x_end = win_w - code_chat_w - 18.0;
                            self.state.splits.git_inner_ratio = ratio_between(x_start, x_end);
                        }
                        ResizeSide::GitBranchesSplit => {
                            let x_start = dock_w + self.state.splits.git_left_width + 10.0 + 18.0;
                            let x_end = win_w - code_chat_w - 18.0;
                            self.state.splits.git_branches_ratio = ratio_between(x_start, x_end);
                        }
                        ResizeSide::SshLeft => {
                            let max_w = (win_w - dock_w - code_chat_w - 380.0).clamp(190.0, 460.0);
                            self.state.splits.ssh_left_width = (cursor_x - dock_w).clamp(190.0, max_w);
                        }
                        ResizeSide::SshSftpSplit => {
                            let x_start = dock_w + self.state.splits.ssh_left_width + 10.0 + 18.0;
                            let x_end = win_w - code_chat_w - 18.0;
                            self.state.splits.ssh_sftp_ratio = ratio_between(x_start, x_end);
                        }
                        ResizeSide::DailyRight => {
                            let x_right = win_w - code_chat_w - 22.0;
                            let max_w = (x_right - dock_w - 380.0).clamp(240.0, 520.0);
                            self.state.splits.daily_right_width = (x_right - cursor_x).clamp(240.0, max_w);
                        }
                        ResizeSide::DailyGuideSplit => {
                            let x_start = dock_w + 22.0;
                            let x_end = win_w - code_chat_w - 22.0;
                            self.state.splits.daily_guide_ratio = ratio_between(x_start, x_end);
                        }
                        ResizeSide::PluginsSplit => {
                            let x_start = dock_w + 22.0;
                            let x_end = win_w - code_chat_w - 22.0;
                            self.state.splits.plugins_split_ratio = ratio_between(x_start, x_end);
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
                let d = PanelSplits::default();
                match side {
                    ResizeSide::Left => self.state.sidebar_width = DEFAULT_SIDEBAR_WIDTH,
                    ResizeSide::Right => self.state.right_panel_width = DEFAULT_RIGHT_PANEL_WIDTH,
                    ResizeSide::FlowRight => self.state.splits.flow_right_width = d.flow_right_width,
                    ResizeSide::BlueprintLeft => self.state.splits.blueprint_left_width = d.blueprint_left_width,
                    ResizeSide::BlueprintRight => self.state.splits.blueprint_right_width = d.blueprint_right_width,
                    ResizeSide::BlueprintModulesOutline => self.state.splits.blueprint_modules_outline_width = d.blueprint_modules_outline_width,
                    ResizeSide::SkillLeft => self.state.splits.skill_left_width = d.skill_left_width,
                    ResizeSide::GitLeft => self.state.splits.git_left_width = d.git_left_width,
                    ResizeSide::GitInnerSplit => self.state.splits.git_inner_ratio = d.git_inner_ratio,
                    ResizeSide::GitBranchesSplit => self.state.splits.git_branches_ratio = d.git_branches_ratio,
                    ResizeSide::SshLeft => self.state.splits.ssh_left_width = d.ssh_left_width,
                    ResizeSide::SshSftpSplit => self.state.splits.ssh_sftp_ratio = d.ssh_sftp_ratio,
                    ResizeSide::DailyRight => self.state.splits.daily_right_width = d.daily_right_width,
                    ResizeSide::DailyGuideSplit => self.state.splits.daily_guide_ratio = d.daily_guide_ratio,
                    ResizeSide::PluginsSplit => self.state.splits.plugins_split_ratio = d.plugins_split_ratio,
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
                if !self.state.right_open {
                    self.state.observer.open = false;
                }
                self.persist_prefs();
                self.ensure_preview_catalog()
            }
            Message::SelectInspectorTab(tab) => {
                self.state.inspector_tab = tab;
                match tab {
                    InspectorTab::Preview => self.ensure_preview_catalog(),
                    InspectorTab::Observer => self.load_observer_state(),
                    _ => Task::none(),
                }
            }
            Message::ObserverOpenTab => {
                self.state.right_open = true;
                self.state.inspector_tab = InspectorTab::Observer;
                self.state.observer.open = true;
                self.load_observer_state()
            }
            Message::ObserverToggleSessionEnabled => {
                let Some(tid) = self.state.active_task_id.clone() else {
                    return Task::none();
                };
                let next = !self.state.observer_enabled_for_active();
                self.state
                    .observer
                    .enabled_sessions
                    .insert(tid.clone(), next);
                if let Some(st) = &mut self.state.observer.state {
                    st.config.enabled = next;
                }
                if next {
                    self.state.right_open = true;
                    self.state.inspector_tab = InspectorTab::Observer;
                    self.state.observer.open = true;
                } else {
                    self.state.observer.open = false;
                    self.state.observer.model_menu_open = false;
                    if self.state.inspector_tab == InspectorTab::Observer {
                        self.state.inspector_tab = InspectorTab::Preview;
                        self.state.right_open = false;
                    }
                }
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .patch_observer_config(json!({ "enabled": next }))
                                .map(|_| {
                                    if next {
                                        "已为当前会话开启观察者".into()
                                    } else {
                                        "已关闭当前会话观察者".into()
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
                    ConfirmAction::DeleteSshSftp(server_id, remote_path) => Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                client
                                    .ssh_sftp_mutate(&server_id, "delete", &remote_path, None)
                                    .map(|_| format!("已删除远端路径：{remote_path}"))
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
                    ConfirmAction::DeleteBlueprintEntity(eid) => Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                client
                                    .delete_blueprint_entity(&ws, &eid)
                                    .map(|_| format!("已删除蓝图实体 {eid}"))
                                    .map_err(|e| format!("{e:#}"))
                            })
                            .await
                            .unwrap_or_else(|e| Err(format!("{e}")))
                        },
                        Message::BlueprintActionDone,
                    ),
                    ConfirmAction::DeleteBlueprintModule(ns) => {
                        if self.state.blueprint.selected_module_ns.as_deref() == Some(ns.as_str()) {
                            self.state.blueprint.selected_module_ns = None;
                            self.state.blueprint.module_ns.clear();
                            self.state.blueprint.module_code.clear();
                            self.state.blueprint.module_editor =
                                iced::widget::text_editor::Content::new();
                        }
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    client
                                        .delete_blueprint_module(&ws, &ns)
                                        .map(|_| format!("已删除 JS 蓝图模块 {ns}"))
                                        .map_err(|e| format!("{e:#}"))
                                })
                                .await
                                .unwrap_or_else(|e| Err(format!("{e}")))
                            },
                            Message::BlueprintActionDone,
                        )
                    }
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
                widgets::record_internal_clipboard_copy(&content);
                let copy = clipboard::write::<Message>(content);
                let toast = self.notify_toast(toast_msg, false);
                Task::batch([copy, toast])
            }
            Message::OpenLink(href) => {
                let ws = self.state.active_workspace();
                if let Some(parsed) = parse_local_file_link(&href, &ws) {
                    return self.update(Message::PreviewFileAt {
                        path: parsed.path,
                        lines: parsed.lines,
                    });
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
                self.state.workspace_menu_open = false;
                self.state.active_modal = None;
                self.persist_prefs();
                Task::batch([self.update(Message::LoadGit), self.ensure_preview_catalog()])
            }
            Message::StartNewChat => {
                self.detach_new_send(PermissionTarget::Main);
                // Save per-session draft before leaving
                if let Some(prev) = self.state.active_task_id.clone() {
                    self.state.session_drafts.insert(prev, self.state.draft.clone());
                }
                self.state.active_dock = ActiveDock::Home;
                self.state.chat_sub_view = ChatSubView::Transcript;
                self.state.hero_mode = true;
                self.state.active_task_id = None;
                self.state.new_chat_permission = DEFAULT_PERMISSION_MODE.into();
                self.state.loading_task = false;
                self.state.events.clear();
                self.state.events_fingerprint = (0, -1);
                self.state.recompute_event_caches();
                self.state.plan_expanded = None;
                self.state.chat_history_start = None;
                self.state.chat_scrolled_away = false;
                self.state.observer.state = None;
                self.state.observer.events.clear();
                self.state.observer.blocks.clear();
                self.state.observer.cached_context = None;
                self.state.observer.loading = false;
                self.state.observer.sending = false;
                self.state.observer.open = false;
                self.state.observer.model_menu_open = false;
                if self.state.inspector_tab == InspectorTab::Observer {
                    self.state.inspector_tab = InspectorTab::Preview;
                }
                self.state.open_row_menu = None;
                self.state.workspace_menu_open = false;
                let restored = self
                    .state
                    .session_drafts
                    .get("__new__")
                    .cloned()
                    .unwrap_or_default();
                self.state.set_draft(restored);
                self.ensure_preview_catalog()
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
                self.state.workspace_menu_open = false;
                if self.state.active_task_id.as_deref() != Some(&task_id) {
                    self.state.expanded_process.clear();
                }
                self.state.active_task_id = Some(task_id.clone());
                let restored = self
                    .state
                    .session_drafts
                    .get(&task_id)
                    .cloned()
                    .unwrap_or_default();
                self.state.set_draft(restored);
                // Instant clear + loading state (0ms UI blocking — prevents GPUI-style waterfall freeze!)
                self.state.loading_task = true;
                self.state.events.clear();
                self.state.events_fingerprint = (0, -1);
                self.state.recompute_event_caches();
                self.state.chat_history_start = None;
                self.state.plan_expanded = None;
                self.state.chat_scrolled_away = false;
                self.state.observer.state = None;
                self.state.observer.events.clear();
                self.state.observer.blocks.clear();
                self.state.observer.cached_context = None;
                self.state.observer.loading = false;
                self.state.observer.sending = false;
                self.state.observer.model_menu_open = false;
                if !self.state.observer_enabled_for_active() {
                    self.state.observer.open = false;
                    if self.state.inspector_tab == InspectorTab::Observer {
                        self.state.inspector_tab = InspectorTab::Preview;
                        self.state.right_open = false;
                    }
                }
                self.state.active_diff = None;
                self.state.selected_diff_path.clear();

                let load_files = self.ensure_preview_catalog();
                let Some(client) = self.state.client.clone() else {
                    return load_files;
                };
                let load_permission = self.load_permission_task(task_id.clone());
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
                Task::batch([load_events, load_obs, load_permission, load_files])
            }
            Message::TaskEventsLoaded { task_id, events } => {
                if self.state.active_task_id.as_deref() != Some(task_id.as_str()) {
                    return Task::none();
                }
                self.state.loading_task = false;
                self.state.reconcile_pending(&task_id, &events);
                self.state.events = events;
                self.state.recompute_event_caches();
                let blocks_snapshot = self.state.transcript_blocks.clone();
                self.state.mirror_ssh_blocks_to_terminal(&task_id, &blocks_snapshot);
                let mut tasks: Vec<Task<Message>> =
                    vec![operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START)];
                tasks.extend(self.fetch_missing_visual_artifacts());
                tasks.extend(self.fetch_user_images(&task_id, false));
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
                if self.state.active_task_id.as_deref() != Some(task_id.as_str()) {
                    return Task::none();
                }
                let Some(events) = events else { return Task::none(); };
                let old_tail = self.state.events.last().map(|event| event.seq);
                let new_tail = events.last().map(|event| event.seq);
                if new_tail < old_tail {
                    return Task::none();
                }
                if let Some(mut t) = task {
                    self.state.retain_newer_generation(&mut t);
                    if let Some(slot) = self.state.tasks.iter_mut().find(|x| x.task_id == task_id) {
                        *slot = t;
                    } else {
                        self.state.tasks.push(t);
                    }
                }
                self.state.reconcile_pending(&task_id, &events);
                if !self.state.apply_chat_events(events) {
                    return Task::none();
                }
                let blocks_snapshot = self.state.transcript_blocks.clone();
                self.state.mirror_ssh_blocks_to_terminal(&task_id, &blocks_snapshot);
                let mut batch = self.fetch_missing_visual_artifacts();
                batch.extend(self.fetch_user_images(&task_id, false));
                if new_tail > old_tail && !self.state.chat_scrolled_away {
                    batch.push(operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START));
                }
                Task::batch(batch)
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
                self.state.chat_disclosure_revision = self.state.chat_disclosure_revision.wrapping_add(1);
                if !self.state.expanded_tools.remove(&seq) {
                    self.state.expanded_tools.insert(seq);
                }
                Task::none()
            }
            Message::ToggleJsonNode(path_key) => {
                self.state.chat_disclosure_revision = self.state.chat_disclosure_revision.wrapping_add(1);
                if !self.state.toggled_json_paths.remove(&path_key) {
                    self.state.toggled_json_paths.insert(path_key);
                }
                Task::none()
            }
            Message::OpenUserAttachment { task_id, attachment } => {
                let path = attachment.local_path.clone().or_else(|| {
                    self.state.user_attachment_paths.get(&attachment.download_url(&task_id)?).cloned().flatten()
                }).filter(|path| path.is_file());
                if let Some(path) = path {
                    if attachment.is_image {
                        return self.update(Message::OpenLightbox { index: 0, items: vec![LightboxItem {
                            title: attachment.name, subtitle: "消息附件图片".into(), path, task_id: Some(task_id),
                        }] });
                    }
                    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("").to_ascii_lowercase();
                    let displayable = matches!(extension.as_str(), "txt" | "md" | "csv" | "json" | "pdf" | "docx" | "xlsx" | "pptx");
                    let target = if displayable { path.as_path() } else { path.parent().unwrap_or(path.as_path()) };
                    if let Err(error) = open_path_in_os(target) {
                        return self.notify_toast(format!("无法打开附件：{error}"), true);
                    }
                    return Task::none();
                }
                if self.state.client.is_none() || attachment.download_url(&task_id).is_none() {
                    return self.notify_toast("附件当前不可用", true);
                }
                self.user_attachment_task(task_id, attachment, true)
            }
            Message::UserAttachmentLoaded { key, task_id, attachment, open, result } => {
                match result {
                    Ok(path) => {
                        self.state.pending_thumbnail_paths.remove(&key);
                        self.state.user_attachment_paths.insert(key, Some(path));
                        if open {
                            return self.update(Message::OpenUserAttachment { task_id, attachment });
                        }
                    }
                    Err(error) if open => return self.notify_toast(format!("读取附件失败：{error}"), true),
                    Err(_) => {}
                }
                Task::none()
            }
            Message::VisualArtifactCached(key, path) => {
                self.state.visual_cache_paths.insert(key, path);
                Task::none()
            }
            Message::ToggleProcessExpand(seq) => {
                self.state.chat_disclosure_revision = self.state.chat_disclosure_revision.wrapping_add(1);
                if !self.state.expanded_process.remove(&seq) {
                    self.state.expanded_process.insert(seq);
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
            Message::ChatScrolled { distance_from_bottom } => {
                self.state.chat_scrolled_away = distance_from_bottom > 72.0;
                Task::none()
            }
            Message::ChatScrollUp { near_top } => {
                // Freeze the loaded window when the user begins reading back, never on a redraw.
                self.state.chat_history_start = Some(self.state.chat_history_start());
                if near_top {
                    return self.update(Message::LoadEarlierChat);
                }
                Task::none()
            }
            Message::LoadEarlierChat => {
                let start = self.state.chat_history_start();
                if self.state.chat_history_start.is_none() && self.state.chat_scrolled_away {
                    self.state.chat_history_start = Some(start);
                }
                if start == 0 {
                    return Task::none();
                }
                self.state.chat_history_start = Some(earlier_chat_start(&self.state.transcript_blocks, start, 0));
                // The viewport is anchored to the bottom: prepending doesn't move existing rows.
                if let Some(task_id) = self.state.active_task_id.clone() {
                    return Task::batch(self.fetch_user_images(&task_id, false));
                }
                Task::none()
            }
            Message::ScrollChatToBottom => {
                self.state.chat_scrolled_away = false;
                operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START)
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
                    self.state.set_draft(prefill);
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
            Message::DraftEditorAction(action) => {
                self.state.draft_editor.perform(action);
                let txt = self.state.draft_editor.text();
                let changed = txt != self.state.draft;
                self.state.draft = txt.clone();
                if changed {
                    self.trigger_draft_autocomplete(&txt)
                } else {
                    Task::none()
                }
            }
            Message::ComposerPaste => {
                let read_files = Task::perform(
                    async {
                        tokio::task::spawn_blocking(read_os_clipboard_files_or_image)
                            .await
                            .unwrap_or_default()
                    },
                    |files| Message::ComposerPasteResolved {
                        files,
                        fallback_text: None,
                    },
                );
                read_files
            }
            Message::ComposerPasteResolved {
                files,
                fallback_text,
            } => {
                let to_code_chat =
                    self.state.supports_code_chat_dock() && self.state.code_chat.open;
                if !files.is_empty() {
                    let mut added = 0usize;
                    let target = if to_code_chat {
                        &mut self.state.code_chat.attachments
                    } else {
                        &mut self.state.composer_attachments
                    };
                    for f in files {
                        if !target.contains(&f) {
                            target.push(f);
                            added += 1;
                        }
                    }
                    if added > 0 {
                        return self.notify_toast(format!("已从剪贴板粘贴 {added} 个文件/图片"), false);
                    }
                    return Task::none();
                }
                if let Some(resolved) = fallback_text {
                    let (resolved, references) = split_copied_file_links(&resolved);
                    let target = if to_code_chat {
                        &mut self.state.code_chat.attachments
                    } else {
                        &mut self.state.composer_attachments
                    };
                    for token in references {
                        if !target.contains(&token) {
                            target.push(token);
                        }
                    }
                    if !resolved.is_empty() {
                        if to_code_chat {
                            self.state
                                .code_chat
                                .draft_editor
                                .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                                    Arc::new(resolved),
                                )));
                            self.state.code_chat.draft = self.state.code_chat.draft_editor.text();
                            return Task::none();
                        }
                        self.state.draft_editor.perform(text_editor::Action::Edit(
                            text_editor::Edit::Paste(Arc::new(resolved)),
                        ));
                        let next = self.state.draft_editor.text();
                        self.state.draft = next.clone();
                        return self.trigger_draft_autocomplete(&next);
                    }
                    return Task::none();
                }
                // No files/image on clipboard -> read plain text via iced clipboard, falling back
                // off-thread so Windows PowerShell clipboard reads never stall the UI thread.
                clipboard::read().then(|opt| {
                    let txt = opt.unwrap_or_default();
                    if !txt.is_empty() {
                        Task::done(Message::ComposerPasteResolved {
                            files: Vec::new(),
                            fallback_text: Some(txt),
                        })
                    } else {
                        Task::perform(
                            async {
                                tokio::task::spawn_blocking(|| {
                                    read_os_clipboard_text_fallback()
                                        .or_else(widgets::recent_internal_clipboard_copy)
                                        .unwrap_or_default()
                                })
                                .await
                                .unwrap_or_default()
                            },
                            |resolved| Message::ComposerPasteResolved {
                                files: Vec::new(),
                                fallback_text: Some(resolved),
                            },
                        )
                    }
                })
            }
            Message::ToggleWorkspaceMenu => {
                self.state.workspace_menu_open = !self.state.workspace_menu_open;
                if self.state.workspace_menu_open {
                    self.state.model_menu_open = false;
                    self.state.perm_menu_open = false;
                }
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
                self.state.set_draft(rebuilt);
                self.state.file_suggestions.clear();
                Task::none()
            }
            Message::OpenModelPicker(target) => {
                if self.state.model_picker.target == Some(target) {
                    self.state.model_picker.target = None;
                    self.state.model_menu_open = false;
                    self.state.code_chat.model_menu_open = false;
                    self.state.observer.model_menu_open = false;
                    return Task::none();
                }
                self.state.perm_menu_open = false;
                self.state.workspace_menu_open = false;
                self.state.code_chat.perm_menu_open = false;
                self.state.model_menu_open = target == ModelPickerTarget::Main;
                self.state.code_chat.model_menu_open = target == ModelPickerTarget::CodeChat;
                self.state.observer.model_menu_open = target == ModelPickerTarget::Observer;
                let initial_focus = match target {
                    ModelPickerTarget::Main | ModelPickerTarget::CodeChat => {
                        let target = if target == ModelPickerTarget::Main { PermissionTarget::Main } else { PermissionTarget::CodeChat };
                        let active = self.state.composer_generation(target);
                        (!active.model.is_empty()).then_some((active.provider, active.model))
                    }
                    ModelPickerTarget::Observer => {
                        let (prov, model, _, _) = self.state.resolved_observer_model_and_effort();
                        if !model.is_empty() {
                            Some((prov, model))
                        } else {
                            None
                        }
                    }
                };
                self.state.model_picker = ModelPickerPopoverState {
                    target: Some(target),
                    focused_model: initial_focus,
                };
                Task::none()
            }
            Message::CloseModelPicker => {
                self.state.model_picker.target = None;
                self.state.model_menu_open = false;
                self.state.code_chat.model_menu_open = false;
                self.state.observer.model_menu_open = false;
                Task::none()
            }
            Message::FocusModelInPicker(provider, model) => {
                self.state.model_picker.focused_model = Some((provider, model));
                Task::none()
            }
            Message::CommitModelSelection {
                target,
                provider,
                model,
                effort,
            } => {
                self.state.model_picker.target = None;
                self.state.model_menu_open = false;
                self.state.code_chat.model_menu_open = false;
                self.state.observer.model_menu_open = false;

                match target {
                    ModelPickerTarget::Main | ModelPickerTarget::CodeChat => {
                        let target = if target == ModelPickerTarget::Main { PermissionTarget::Main } else { PermissionTarget::CodeChat };
                        let current = self.state.composer_generation(target);
                        let pick = self.with_model_selection(current, provider, model, effort);
                        self.save_chat_generation(target, pick, true)
                    }
                    ModelPickerTarget::Observer => {
                        let follow_main = model.is_empty();
                        let (next_p, next_m, next_eff) = if follow_main {
                            (None, None, None)
                        } else {
                            let resolved = if let Some(opt) = self
                                .state
                                .settings_summary
                                .as_ref()
                                .and_then(|s| s.find_model(&provider, &model))
                            {
                                resolve_effort(
                                    (!effort.is_empty()).then_some(effort.as_str()),
                                    &opt.reasoning_efforts,
                                    opt.default_effort.as_deref(),
                                )
                            } else {
                                effort.clone()
                            };
                            (
                                (!provider.is_empty()).then_some(provider),
                                Some(model),
                                (!resolved.is_empty()).then_some(resolved),
                            )
                        };
                        if let Some(st) = &mut self.state.observer.state {
                            st.config.provider = next_p.clone();
                            st.config.model = next_m.clone();
                            st.config.reasoning_effort = next_eff.clone();
                        }
                        let Some(client) = self.state.client.clone() else {
                            return Task::none();
                        };
                        let label = match (&next_m, &next_eff) {
                            (None, _) => "跟随主会话模型".to_string(),
                            (Some(m), Some(e)) => format!("{m} · {}", effort_word_zh(e)),
                            (Some(m), None) => m.clone(),
                        };
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    client
                                        .patch_observer_config(json!({
                                            "provider": next_p,
                                            "model": next_m,
                                            "reasoning_effort": next_eff,
                                        }))
                                        .map(|_| format!("已切换观察者模型：{label}"))
                                        .map_err(|e| format!("{e:#}"))
                                })
                                .await
                                .unwrap_or_else(|e| Err(format!("{e}")))
                            },
                            Message::ObserverActionDone,
                        )
                    }
                }
            }
            Message::ToggleFastMode(target) => {
                match target {
                    ModelPickerTarget::Main | ModelPickerTarget::CodeChat => {
                        let target = if target == ModelPickerTarget::Main { PermissionTarget::Main } else { PermissionTarget::CodeChat };
                        let mut pick = self.state.composer_generation(target);
                        if !self.state.generation_capability(&pick).is_some_and(|model| model.fast_mode) {
                            return Task::none();
                        }
                        pick.fast = !pick.fast;
                        self.save_chat_generation(target, pick, false)
                    }
                    ModelPickerTarget::Observer => {
                        let next = !self
                            .state
                            .observer
                            .state
                            .as_ref()
                            .map(|s| s.config.fast_mode)
                            .unwrap_or(false);
                        if let Some(st) = &mut self.state.observer.state {
                            st.config.fast_mode = next;
                        }
                        let Some(client) = self.state.client.clone() else {
                            return Task::none();
                        };
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    client
                                        .patch_observer_config(json!({ "fast_mode": next }))
                                        .map(|_| {
                                            if next {
                                                "已开启观察者请求加速".into()
                                            } else {
                                                "已关闭观察者请求加速".into()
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
                }
            }
            Message::SelectModel(provider, model) => {
                let mut pick = ChatGeneration::default();
                if let Some(settings) = &self.state.settings_summary {
                    pick.effort.clone_from(&settings.reasoning_effort);
                    pick.fast = settings.fast_mode;
                }
                let effort = std::mem::take(&mut pick.effort);
                let pick = self.with_model_selection(pick, provider, model, effort);
                self.save_generation_defaults(pick, true)
            }
            Message::ModelSaved { task_id, result } => {
                self.state.saving_models.remove(&task_id);
                match result {
                    Ok(task) => {
                        let message = format!("会话模型设置已保存：{}", task.model);
                        self.state.apply_saved_generation(task);
                        Task::batch([
                            self.notify_toast(message, false),
                            self.dispatch_queued(PermissionTarget::Main, 0, false),
                            self.dispatch_queued(PermissionTarget::CodeChat, 0, false),
                        ])
                    }
                    Err(err) => self.notify_toast(format!("无法保存会话模型设置：{err}"), true),
                }
            }
            Message::TogglePermMenu => {
                self.state.perm_menu_open = !self.state.perm_menu_open;
                if self.state.perm_menu_open {
                    self.state.model_menu_open = false;
                    self.state.workspace_menu_open = false;
                }
                Task::none()
            }
            Message::SelectPermissionMode(target, next) => {
                self.state.perm_menu_open = false;
                self.state.code_chat.perm_menu_open = false;
                if !known_permission_mode(&next) || self.state.permission_saving(target) {
                    return Task::none();
                }
                if next == "full_access" && self.state.permission_mode(target) != "full_access" {
                    self.state.risk_acknowledged = false;
                    self.state.risk_confirm_target = Some((
                        target,
                        self.state.permission_task(target).map(str::to_owned),
                    ));
                    return Task::none();
                }
                self.save_permission_mode(target, next)
            }
            Message::PermissionSaved { task_id, result } => {
                self.state.saving_permissions.remove(&task_id);
                let feedback = match result {
                    Ok(task) => {
                        let full_access = task.permission_mode.as_deref() == Some("full_access");
                        self.state.upsert_permission_task(task, true);
                        if full_access {
                            self.notify_toast("已切换到完全权限", false)
                        } else {
                            Task::none()
                        }
                    }
                    Err(err) => return self.notify_toast(format!("无法保存会话权限：{err}"), true),
                };
                Task::batch([
                    feedback,
                    self.dispatch_queued(PermissionTarget::Main, 0, false),
                    self.dispatch_queued(PermissionTarget::CodeChat, 0, false),
                ])
            }
            Message::PermissionTaskLoaded(task) => {
                if let Some(task) = task {
                    if !task.model.is_empty() && self.state.tasks.iter().any(|slot| slot.task_id == task.task_id) {
                        self.state.apply_saved_generation(task.clone());
                    }
                    self.state.upsert_permission_task(task, false);
                }
                Task::none()
            }
            Message::ToggleRiskAcknowledge => {
                self.state.risk_acknowledged = !self.state.risk_acknowledged;
                Task::none()
            }
            Message::CancelRiskConfirm => {
                self.state.risk_confirm_target = None;
                self.state.risk_acknowledged = false;
                Task::none()
            }
            Message::ConfirmFullAccess => {
                if std::mem::take(&mut self.state.risk_acknowledged)
                    && let Some((target, task_id)) = self.state.risk_confirm_target.take()
                    && self.state.permission_task(target) == task_id.as_deref()
                {
                    return self.save_permission_mode(target, "full_access".into());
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
                let target = if self.state.supports_code_chat_dock() && self.state.code_chat.open {
                    &mut self.state.code_chat.attachments
                } else {
                    &mut self.state.composer_attachments
                };
                for p in paths {
                    if !target.contains(&p) {
                        target.push(p);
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
            Message::QueuePrompt => self.enqueue_composer(PermissionTarget::Main),
            Message::SendStarterPrompt(prompt) => {
                self.state.set_draft(prompt);
                self.update(Message::SendPrompt)
            }
            Message::AnswerQuestion(target, session, seq, index) => {
                if self.state.permission_task(target) != Some(session.as_str())
                    || self.composer_busy(target) || self.composer_running(target)
                    || self.state.permission_saving(target) || self.state.model_saving(target)
                    || self.state.visible_pending(target).next().is_some()
                    || !self.state.composer_task(target).is_some_and(|task| task.status == "completed" && task.parent_task_id.is_none())
                {
                    return Task::none();
                }
                let Some((latest, question)) = self.state.latest_question(target) else { return Task::none(); };
                let Some(option) = question.options.get(index).filter(|_| latest == seq) else { return Task::none(); };
                let item = QueuedPrompt { text: option.label.clone(), attachments: vec![], context: None };
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                self.dispatch_composer(target, client, Some(session), item, None, false)
            }
            Message::SendPrompt => self.send_composer(PermissionTarget::Main),
            Message::ResumeInterruptedTask => {
                if self.state.draft.trim().is_empty() && self.state.composer_attachments.is_empty() {
                    self.state.set_draft("继续完成剩余步骤");
                }
                self.send_composer(PermissionTarget::Main)
            }
            Message::QueueAction(target, action) => {
                let session = self.state.permission_task(target).map(str::to_owned);
                if let QueueAction::Send(index) = action {
                    return self.dispatch_queued(target, index, true);
                }
                let queue = self.state.prompt_queue_mut(target, session.as_deref());
                match action {
                    QueueAction::Edit(index) if index < queue.items.len() => {
                        let item = queue.items.remove(index);
                        self.state.recall_prompt(target, item);
                        self.notify_toast("已撤回至输入框", false)
                    }
                    QueueAction::Delete(index) if index < queue.items.len() => {
                        queue.items.remove(index);
                        Task::none()
                    }
                    QueueAction::Toggle => {
                        queue.collapsed = !queue.collapsed;
                        Task::none()
                    }
                    _ => Task::none(),
                }
            }
            Message::ComposerSent { target, session, task_id, request_id, item, queue_index, result } => {
                match target {
                    PermissionTarget::Main => self.state.sending = false,
                    PermissionTarget::CodeChat => self.state.code_chat.sending = false,
                }
                let still_selected = self.state.permission_task(target) == session.as_deref()
                    && !self.state.pending_user_messages.iter().any(|p| p.request_id == request_id && p.detached);
                let receipt = match result {
                    Ok(receipt) => receipt,
                    Err(error) => {
                        self.state.pending_user_messages.retain(|p| p.request_id != request_id);
                        if let Some(index) = queue_index {
                            let queue = self.state.prompt_queue_mut(target, session.as_deref());
                            queue.items.insert(index.min(queue.items.len()), item);
                            queue.paused = true;
                            queue.collapsed = false;
                        } else if still_selected {
                            self.state.recall_prompt(target, item);
                            if target == PermissionTarget::Main && session.is_none() {
                                self.state.hero_mode = true;
                            }
                        } else {
                            let queue = self.state.prompt_queue_mut(target, session.as_deref());
                            queue.items.push(item);
                            queue.paused = true;
                            queue.collapsed = false;
                        }
                        return self.notify_toast(error, true);
                    }
                };
                if let Some(pending) = self.state.pending_user_messages.iter_mut().find(|p| p.request_id == request_id) {
                    pending.session = Some(task_id.clone());
                    pending.receipt = Some(receipt);
                    pending.detached = false;
                }
                if !still_selected { return Task::none(); }
                if session.is_none() {
                    // The draft is already showing as a chat. Adopt the new session without
                    // re-selecting it or replacing the pane with a loading screen.
                    match target {
                        PermissionTarget::Main => self.state.active_task_id = Some(task_id.clone()),
                        PermissionTarget::CodeChat => self.state.code_chat.task_id = Some(task_id.clone()),
                    }
                }
                match target {
                    PermissionTarget::Main => self.poll_main_chat(task_id),
                    PermissionTarget::CodeChat => Task::batch([
                        self.load_permission_task(task_id.clone()),
                        self.poll_code_chat(task_id),
                    ]),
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
                let workspace = self.state.active_workspace();
                if self.state.workspace_files_root.as_deref() != Some(workspace.as_str()) {
                    self.state.workspace_files.clear();
                    self.state.workspace_files_root = Some(workspace.clone());
                }
                Task::perform(
                    async move {
                        let root = workspace.clone();
                        let files = tokio::task::spawn_blocking(move || list_preview_files(&root, 300))
                            .await
                            .unwrap_or_default();
                        Message::WorkspaceFilesLoaded { workspace, files }
                    },
                    |message| message,
                )
            }
            Message::WorkspaceFilesLoaded { workspace, files } => {
                if self.state.workspace_files_root.as_deref() == Some(workspace.as_str()) {
                    if self.state.active_workspace() == workspace {
                        self.state.workspace_files = files;
                    } else {
                        self.state.workspace_files_root = None;
                        self.state.workspace_files.clear();
                    }
                }
                Task::none()
            }
            Message::PreviewFile(raw) => {
                let ws = self.state.active_workspace();
                let parsed = parse_local_file_link(&raw, &ws).unwrap_or(ParsedFileLink {
                    path: strip_verbatim_prefix(&raw).replace('\\', "/"),
                    lines: None,
                });
                self.update(Message::PreviewFileAt {
                    path: parsed.path,
                    lines: parsed.lines,
                })
            }
            Message::PreviewFileAt { path, lines } => {
                let ws = self.state.active_workspace();
                let norm_path = strip_verbatim_prefix(&path).replace('\\', "/");

                // Unified React-aligned click routing:
                // 1) Office / PDF / SQLite -> launch corresponding Studio plugin
                // 2) Images (raster + SVG) -> display image inline + Lightbox
                // 3) Code / Text / Markdown -> open editable code editor (or #L jump / Markdown render)
                let kind = classify_file_open_kind(&norm_path);
                if let FileOpenKind::Plugin { slot_id } = kind {
                    return self.update(Message::OpenOfficeInWebEditor {
                        path: norm_path,
                        slot_id: slot_id.to_string(),
                    });
                }

                self.state.right_open = true;
                self.state.inspector_tab = InspectorTab::Preview;
                self.state.observer.open = false;

                let (is_img, is_svg) = match kind {
                    FileOpenKind::Image { is_svg } => (true, is_svg),
                    FileOpenKind::Code { .. } => (false, false),
                    FileOpenKind::Plugin { .. } => unreachable!(),
                };

                let already_loaded = if let Some(idx) = self
                    .state
                    .open_preview_tabs
                    .iter()
                    .position(|t| t.path == norm_path)
                {
                    self.state.active_preview_idx = idx;
                    let tab = &mut self.state.open_preview_tabs[idx];
                    if lines.is_some() {
                        tab.highlight_lines = lines;
                        tab.editor_viewport.set(None);
                        tab.markdown_source = true;
                    }
                    if is_img {
                        tab.is_image = true;
                        tab.is_svg = is_svg;
                        tab.image_path = resolve_preview_image_path(Some(&ws), &norm_path);
                        tab.loading = false;
                        true
                    } else {
                        tab.doc.is_some() && !tab.loading
                    }
                } else {
                    let img_path = if is_img {
                        resolve_preview_image_path(Some(&ws), &norm_path)
                    } else {
                        None
                    };
                    self.state.open_preview_tabs.push(OpenPreviewTab {
                        path: norm_path.clone(),
                        editor_columns: 0,
                        editor_viewport: Default::default(),
                        doc: None,
                        highlight_lines: lines,
                        is_image: is_img,
                        is_svg,
                        image_path: img_path,
                        markdown_source: lines.is_some(),
                        editor: iced::widget::text_editor::Content::new(),
                        dirty: false,
                        saving: false,
                        loading: !is_img,
                        error: None,
                    });
                    self.state.active_preview_idx = self.state.open_preview_tabs.len() - 1;
                    is_img
                };

                if already_loaded {
                    if let Some((start, _)) = lines {
                        let y = (start.saturating_sub(5) as f32)
                            * views::right_panel::PREVIEW_CODE_LINE_HEIGHT;
                        return operation::scroll_to(
                            views::right_panel::preview_code_scroll_id(),
                            scrollable::AbsoluteOffset { x: 0.0, y },
                        );
                    }
                    return Task::none();
                }

                self.fetch_preview_tab_doc(norm_path)
            }
            Message::SelectPreviewTab(idx) => {
                if idx < self.state.open_preview_tabs.len() {
                    self.state.active_preview_idx = idx;
                    return self.restore_preview_scroll();
                }
                Task::none()
            }
            Message::ClosePreviewTab(idx) => {
                if idx < self.state.open_preview_tabs.len() {
                    self.state.open_preview_tabs.remove(idx);
                    if self.state.open_preview_tabs.is_empty() {
                        self.state.active_preview_idx = 0;
                    } else if self.state.active_preview_idx >= self.state.open_preview_tabs.len() {
                        self.state.active_preview_idx = self.state.open_preview_tabs.len() - 1;
                    } else if idx < self.state.active_preview_idx {
                        self.state.active_preview_idx -= 1;
                    }
                }
                self.ensure_preview_catalog()
            }
            Message::RefreshActivePreviewTab => {
                let ws = self.state.active_workspace();
                if let Some(tab) = self.state.active_preview_tab_mut() {
                    let path = tab.path.clone();
                    if tab.is_image {
                        tab.image_path = resolve_preview_image_path(Some(&ws), &path);
                        return Task::none();
                    }
                    tab.loading = true;
                    tab.error = None;
                    return self.fetch_preview_tab_doc(path);
                }
                self.update(Message::LoadWorkspaceFiles)
            }
            Message::WorkspaceDocLoaded(path, Ok(doc)) => {
                let mut scroll_target: Option<usize> = None;
                if let Some(idx) = self
                    .state
                    .open_preview_tabs
                    .iter()
                    .position(|t| t.path == path)
                {
                    let tab = &mut self.state.open_preview_tabs[idx];
                    tab.loading = false;
                    tab.error = None;
                    tab.editor = iced::widget::text_editor::Content::with_text(&doc.text);
                    tab.dirty = false;
                    tab.saving = false;
                    tab.editor_columns = Self::preview_columns(&doc.text);
                    tab.editor_viewport.set(None);
                    tab.doc = Some(doc);
                    if idx == self.state.active_preview_idx {
                        scroll_target = tab.highlight_lines.map(|(s, _)| s);
                    }
                }
                if let Some(start) = scroll_target {
                    let y = (start.saturating_sub(5) as f32)
                        * views::right_panel::PREVIEW_CODE_LINE_HEIGHT;
                    return operation::scroll_to(
                        views::right_panel::preview_code_scroll_id(),
                        scrollable::AbsoluteOffset { x: 0.0, y },
                    );
                }
                Task::none()
            }
            Message::WorkspaceDocLoaded(path, Err(e)) => {
                if let Some(tab) = self
                    .state
                    .open_preview_tabs
                    .iter_mut()
                    .find(|t| t.path == path)
                {
                    tab.loading = false;
                    tab.error = Some(e.clone());
                }
                self.notify_toast(e, true)
            }
            Message::TogglePreviewMarkdown => {
                if let Some(tab) = self.state.active_preview_tab_mut() {
                    tab.markdown_source = !tab.markdown_source;
                }
                Task::none()
            }
            Message::ToggleEditorOverview => {
                self.state.editor_overview = !self.state.editor_overview;
                Task::batch([self.restore_preview_scroll(), self.ensure_preview_catalog()])
            }
            Message::ToggleEditorChanges => {
                self.state.editor_changes_open = !self.state.editor_changes_open;
                self.restore_preview_scroll()
            }
            Message::ToggleEditorFolder(path) => {
                if !self.state.editor_collapsed_folders.remove(&path) {
                    self.state.editor_collapsed_folders.insert(path);
                }
                Task::none()
            }
            Message::ResizeEditorStack(e) => {
                self.state.editor_stack.resize(e.split, e.ratio);
                Task::none()
            }
            Message::ResizeInspectorChanges(e) => {
                self.state.inspector_changes_stack.resize(e.split, e.ratio);
                Task::none()
            }
            Message::EditorPage(direction, selecting) => {
                let Some(tab) = self.state.active_preview_tab_mut() else { return Task::none(); };
                let page = tab.editor_viewport.get().map_or(20, |v| {
                    (v.height / views::right_panel::PREVIEW_CODE_LINE_HEIGHT).floor().max(2.0) as usize - 1
                });
                let motion = if direction < 0 { text_editor::Motion::Up } else { text_editor::Motion::Down };
                for _ in 0..page {
                    tab.editor.perform(if selecting { text_editor::Action::Select(motion) } else { text_editor::Action::Move(motion) });
                }
                self.reveal_preview_cursor()
            }
            Message::PreviewEditorAction(action) => {
                let Some(tab) = self.state.active_preview_tab_mut() else { return Task::none(); };
                let is_edit = action.is_edit();
                if is_edit && !tab.doc.as_ref().is_some_and(|doc| doc.editable && !doc.binary && !doc.truncated) {
                    return Task::none();
                }
                tab.editor.perform(action);
                if is_edit {
                    let text = tab.editor.text();
                    tab.dirty = tab.doc.as_ref().is_some_and(|doc| text != doc.text);
                    tab.editor_columns = Self::preview_columns(&text);
                }
                self.reveal_preview_cursor()
            }
            Message::PreviewSaveActiveFile => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接，无法保存文件", true);
                };
                let ws = self.state.active_workspace();
                let Some(tab) = self.state.active_preview_tab_mut() else {
                    return Task::none();
                };
                if tab.saving || !tab.dirty || !tab.doc.as_ref().is_some_and(|doc| doc.editable && !doc.binary && !doc.truncated) {
                    return Task::none();
                }
                let path = tab.path.clone();
                let base_ver = tab.doc.as_ref().map(|d| d.version.clone()).unwrap_or_default();
                let next_text = tab.editor.text();
                tab.saving = true;
                Task::perform(
                    async move {
                        let p_clone = path.clone();
                        let snapshot = next_text.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            client
                                .patch_workspace_doc(Some(&ws), &p_clone, &base_ver, &next_text, false)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                        (path, snapshot, res)
                    },
                    |(path, snapshot, res)| Message::PreviewFileSaved(path, snapshot, res),
                )
            }
            Message::PreviewFileSaved(path, saved_text, res) => {
                let mut notice = None;
                if let Some(tab) = self
                    .state
                    .open_preview_tabs
                    .iter_mut()
                    .find(|t| t.path == path)
                {
                    tab.saving = false;
                    match res {
                        Ok(resp) => {
                            tab.dirty = tab.editor.text() != saved_text;
                            if let Some(doc) = &mut tab.doc {
                                doc.version = resp.version;
                                doc.bytes = resp.bytes;
                                doc.line_ending = resp.line_ending;
                                doc.text = saved_text;
                            }
                            notice = Some((format!("已保存 {}", workspace_basename(&path)), false));
                        }
                        Err(err) => {
                            notice = Some((format!("保存失败：{err}"), true));
                        }
                    }
                }
                if let Some((msg, is_err)) = notice {
                    self.notify_toast(msg, is_err)
                } else {
                    Task::none()
                }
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

            // Observer Drawer & Live Conversation
            Message::ObserverStateLoaded(Ok(obs)) => {
                self.state.observer.loading = false;
                let obs_tid = obs.link.observer_task_id.clone();
                if let Some(tid) = self.state.active_task_id.clone() {
                    self.state
                        .observer
                        .enabled_sessions
                        .entry(tid)
                        .or_insert(obs.config.enabled && obs_tid.is_some());
                }
                self.state.observer.state = Some(obs);
                if let (Some(client), Some(otid)) = (self.state.client.clone(), obs_tid) {
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let events = client.get_task_events(&otid).unwrap_or_default();
                                (otid, events)
                            })
                            .await
                            .unwrap_or_default()
                        },
                        |(observer_task_id, events)| Message::ObserverEventsLoaded {
                            observer_task_id,
                            events,
                        },
                    );
                }
                self.state.observer.events.clear();
                self.state.observer.blocks.clear();
                self.state.observer.cached_context = None;
                Task::none()
            }
            Message::ObserverStateLoaded(Err(_)) => {
                self.state.observer.loading = false;
                Task::none()
            }
            Message::ObserverEventsLoaded {
                observer_task_id,
                events,
            } => {
                let current_obs_tid = self
                    .state
                    .observer
                    .state
                    .as_ref()
                    .and_then(|s| s.link.observer_task_id.as_deref());
                if current_obs_tid == Some(observer_task_id.as_str()) {
                    self.state.observer.blocks = build_transcript_blocks(&events);
                    self.state.observer.cached_context = extract_context_usage(&events);
                    self.state.observer.events = events;
                }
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
                self.state.observer.sending = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let _ = client.patch_observer_config(json!({ "enabled": true }));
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
                if prompt.is_empty() || self.state.observer.sending {
                    return Task::none();
                }
                self.state.observer.draft.clear();
                self.state.observer.sending = true;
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
                if let Some(st) = &mut self.state.observer.state {
                    st.config.auto_inspect = next;
                }
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .patch_observer_config(json!({ "auto_inspect": next }))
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
            Message::ObserverActionDone(res) => {
                self.state.observer.sending = false;
                match res {
                    Ok(m) => Task::batch([
                        self.notify_toast(m, false),
                        self.load_observer_state(),
                        self.update(Message::RefreshTick),
                    ]),
                    Err(e) => self.notify_toast(e, true),
                }
            }

            // Blueprint Workbench
            Message::SelectBlueprintTab(t) => {
                self.state.blueprint.tab = Some(t);
                if t == BlueprintTab::Modules
                    && self.state.blueprint.selected_module_ns.is_none()
                    && self.state.blueprint.module_ns.is_empty()
                {
                    if let Some(first_mod) = self
                        .state
                        .blueprint
                        .kg
                        .as_ref()
                        .and_then(|k| k.modules.first())
                        .cloned()
                    {
                        self.state.blueprint.selected_module_ns = Some(first_mod.namespace.clone());
                        self.state.blueprint.module_ns = first_mod.namespace;
                        self.state.blueprint.module_code = first_mod.code.clone();
                        self.state.blueprint.module_editor =
                            iced::widget::text_editor::Content::with_text(&first_mod.code);
                        self.state.blueprint.module_error.clear();
                    }
                }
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
                if !self.state.blueprint.view_kg_mode && self.state.blueprint.active_graph_id.is_empty()
                {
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
            Message::BlueprintSelectKg(ns) => {
                let need_reload = !self.state.blueprint.view_kg_mode;
                self.state.blueprint.tab = Some(BlueprintTab::Canvas);
                self.state.blueprint.view_kg_mode = true;
                self.state.blueprint.active_namespace = ns.clone();
                self.state.blueprint.scope_namespace = ns;
                self.state.blueprint.active_graph_id.clear();
                if need_reload {
                    self.update(Message::LoadBlueprint)
                } else {
                    Task::none()
                }
            }
            Message::SelectBlueprintGraph(gid) => {
                self.state.blueprint.tab = Some(BlueprintTab::Canvas);
                self.state.blueprint.view_kg_mode = false;
                self.state.blueprint.active_namespace.clear();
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
            Message::BlueprintPan(px, py) => {
                self.state.blueprint.pan_x = px.clamp(-1600.0, 1600.0);
                self.state.blueprint.pan_y = py.clamp(-1200.0, 1200.0);
                Task::none()
            }
            Message::BlueprintResetView => {
                self.state.blueprint.zoom = 1.0;
                self.state.blueprint.pan_x = 0.0;
                self.state.blueprint.pan_y = 0.0;
                Task::none()
            }
            Message::BlueprintMoveNode { id, x, y } => {
                if let Some(kg) = &mut self.state.blueprint.kg {
                    if let Some(node) = kg.kg.nodes.iter_mut().find(|n| n.id == id) {
                        node.x = Some(x);
                        node.y = Some(y);
                    }
                }
                Task::none()
            }
            Message::BlueprintCommitLayout => {
                let (Some(client), Some(kg)) =
                    (self.state.client.clone(), self.state.blueprint.kg.as_ref())
                else {
                    return Task::none();
                };
                let gid = if self.state.blueprint.active_graph_id.is_empty() {
                    "default".to_string()
                } else {
                    self.state.blueprint.active_graph_id.clone()
                };
                let ws = self.state.active_workspace();
                let nodes: Vec<(String, f32, f32)> = kg
                    .kg
                    .nodes
                    .iter()
                    .enumerate()
                    .map(|(i, n)| {
                        (
                            n.id.clone(),
                            n.x.unwrap_or(36.0 + (i % 3) as f32 * 240.0),
                            n.y.unwrap_or(36.0 + (i / 3) as f32 * 124.0),
                        )
                    })
                    .collect();
                Task::perform(
                    async move {
                        let _ = tokio::task::spawn_blocking(move || {
                            client.save_blueprint_graph_layout(&ws, &gid, &nodes)
                        })
                        .await;
                    },
                    |_| Message::DismissToast(0),
                )
            }
            Message::BlueprintSetInspectorMode(mode) => {
                self.state.blueprint.inspector_mode = mode;
                // Pre-fill entity editor when entering EditEntity with a selected node
                if mode == BlueprintInspectorMode::EditEntity {
                    if let (Some(sid), Some(kg)) = (
                        self.state.blueprint.selected_node_id.clone(),
                        self.state.blueprint.kg.as_ref(),
                    ) {
                        if let Some(node) = kg.kg.nodes.iter().find(|n| n.id == sid) {
                            self.state.blueprint.entity_id = node.id.clone();
                            self.state.blueprint.entity_name = node.name.clone();
                            if self.state.blueprint.entity_kind.is_empty() {
                                self.state.blueprint.entity_kind = "service".into();
                            }
                            self.state.blueprint.entity_file =
                                node.anchors.first().cloned().unwrap_or_default();
                        }
                    }
                } else if mode == BlueprintInspectorMode::Impact {
                    if let Some(sid) = self.state.blueprint.selected_node_id.clone() {
                        if self.state.blueprint.impact_report.is_empty() {
                            return self.update(Message::BlueprintLoadImpact(sid));
                        }
                    }
                }
                Task::none()
            }
            Message::BlueprintFieldChanged(field, val) => {
                let bp = &mut self.state.blueprint;
                match field {
                    BlueprintField::EntityId => bp.entity_id = val,
                    BlueprintField::EntityName => bp.entity_name = val,
                    BlueprintField::EntityKind => bp.entity_kind = val,
                    BlueprintField::EntityFile => bp.entity_file = val,
                    BlueprintField::EntitySummary => bp.entity_summary = val,
                    BlueprintField::EdgeSource => bp.edge_source = val,
                    BlueprintField::EdgeTarget => bp.edge_target = val,
                    BlueprintField::EdgeRelation => bp.edge_relation = val,
                    BlueprintField::ScopeQuery => bp.scope_query = val,
                    BlueprintField::ScopeNamespace => bp.scope_namespace = val,
                    BlueprintField::PlaybookId => bp.pb_id = val,
                    BlueprintField::PlaybookTitle => bp.pb_title = val,
                    BlueprintField::PlaybookTrigger => bp.pb_trigger = val,
                    BlueprintField::PlaybookSummary => bp.pb_summary = val,
                    BlueprintField::PlaybookCode => bp.pb_code = val,
                    BlueprintField::ModuleNamespace => bp.module_ns = val,
                }
                Task::none()
            }
            Message::BlueprintSaveEntity => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let name = self.state.blueprint.entity_name.trim().to_string();
                if name.is_empty() {
                    return self.notify_toast("请填写实体名称", true);
                }
                let id = {
                    let raw = self.state.blueprint.entity_id.trim();
                    if raw.is_empty() {
                        name.to_lowercase().replace(' ', "-")
                    } else {
                        raw.to_string()
                    }
                };
                let kind = {
                    let k = self.state.blueprint.entity_kind.trim();
                    if k.is_empty() { "service".to_string() } else { k.to_string() }
                };
                let file = self.state.blueprint.entity_file.trim().to_string();
                let summary = self.state.blueprint.entity_summary.trim().to_string();
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let f = if file.is_empty() { None } else { Some(file.as_str()) };
                            client
                                .upsert_blueprint_entity(&ws, &id, &name, &kind, f, &summary)
                                .map(|_| format!("已保存蓝图实体「{name}」"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintAddEdge => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let src = self.state.blueprint.edge_source.trim().to_string();
                let dst = self.state.blueprint.edge_target.trim().to_string();
                if src.is_empty() || dst.is_empty() {
                    return self.notify_toast("请填写源实体与目标实体 ID", true);
                }
                let rel = {
                    let r = self.state.blueprint.edge_relation.trim();
                    if r.is_empty() { "calls".to_string() } else { r.to_string() }
                };
                let use_semantic = self.state.blueprint.view_kg_mode
                    || self.state.blueprint.active_graph_id.is_empty();
                let gid = self.state.blueprint.active_graph_id.clone();
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            if use_semantic {
                                client
                                    .upsert_blueprint_relation(&ws, &src, &dst, &rel, &rel)
                                    .map(|_| format!("已添加语义关系 {src} → {dst} ({rel})"))
                                    .map_err(|e| format!("{e:#}"))
                            } else {
                                client
                                    .add_blueprint_edge(&ws, &gid, &src, &dst, &rel)
                                    .map(|_| format!("已添加画布连线 {src} → {dst} ({rel})"))
                                    .map_err(|e| format!("{e:#}"))
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintRemoveEdge(src, dst) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let gid = if self.state.blueprint.active_graph_id.is_empty() {
                    "default".to_string()
                } else {
                    self.state.blueprint.active_graph_id.clone()
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .remove_blueprint_edge(&ws, &gid, &src, &dst)
                                .map(|_| format!("已删除关系边 {src} → {dst}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintDeleteRelation(rel_id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .delete_blueprint_relation(&ws, &rel_id)
                                .map(|_| format!("已删除语义关系 {rel_id}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintLoadImpact(entity_id) => {
                self.state.blueprint.inspector_mode = BlueprintInspectorMode::Impact;
                if entity_id.trim().is_empty() {
                    return Task::none();
                }
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.blueprint.impact_loading = true;
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .get_blueprint_impact(&ws, &entity_id)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintImpactLoaded,
                )
            }
            Message::BlueprintImpactLoaded(res) => {
                self.state.blueprint.impact_loading = false;
                match res {
                    Ok(report) => {
                        self.state.blueprint.impact_report = report;
                        Task::none()
                    }
                    Err(e) => self.notify_toast(format!("影响面分析失败: {e}"), true),
                }
            }
            Message::BlueprintSavePlaybook => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let title = self.state.blueprint.pb_title.trim().to_string();
                if title.is_empty() {
                    return self.notify_toast("请填写 Playbook 标题", true);
                }
                let id = {
                    let raw = self.state.blueprint.pb_id.trim();
                    if raw.is_empty() {
                        format!("pb-{}", title.to_lowercase().replace(' ', "-"))
                    } else {
                        raw.to_string()
                    }
                };
                let trigger = self.state.blueprint.pb_trigger.trim().to_string();
                let summary = self.state.blueprint.pb_summary.trim().to_string();
                let code = self.state.blueprint.pb_code.trim().to_string();
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .upsert_blueprint_playbook(&ws, &id, &title, &trigger, &summary, &code)
                                .map(|_| format!("已保存 Playbook「{title}」"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintOpenModule(opt_ns) => {
                self.state.blueprint.tab = Some(BlueprintTab::Modules);
                self.state.blueprint.module_error.clear();
                match opt_ns {
                    Some(ns) => {
                        let existing = self
                            .state
                            .blueprint
                            .kg
                            .as_ref()
                            .and_then(|k| k.modules.iter().find(|m| m.namespace == ns))
                            .cloned();
                        if let Some(m) = existing {
                            self.state.blueprint.selected_module_ns = Some(m.namespace.clone());
                            self.state.blueprint.module_ns = m.namespace;
                            self.state.blueprint.module_code = m.code.clone();
                            self.state.blueprint.module_editor =
                                iced::widget::text_editor::Content::with_text(&m.code);
                        } else {
                            let starter = format!(
                                "/**\n * 命名空间：{ns}\n */\nexport class NewService {{\n  static anchors = ['src/main.rs:1'];\n  static rules = [];\n\n  run() {{\n    return true;\n  }}\n}}\n"
                            );
                            self.state.blueprint.selected_module_ns = Some(ns.clone());
                            self.state.blueprint.module_ns = ns;
                            self.state.blueprint.module_code = starter.clone();
                            self.state.blueprint.module_editor =
                                iced::widget::text_editor::Content::with_text(&starter);
                        }
                    }
                    None => {
                        let starter = "/**\n * 可执行 JS 类蓝图（自动挂载为 BP.<namespace>.<Class>）\n */\nexport class ExampleService {\n  static anchors = ['src/main.rs:1'];\n  static rules = ['在此声明业务红线'];\n\n  execute() {\n    return { ok: true };\n  }\n}\n";
                        self.state.blueprint.selected_module_ns = None;
                        self.state.blueprint.module_ns = "core.example".into();
                        self.state.blueprint.module_code = starter.into();
                        self.state.blueprint.module_editor =
                            iced::widget::text_editor::Content::with_text(starter);
                    }
                }
                Task::none()
            }
            Message::BlueprintModuleEditorAction(action) => {
                self.state.blueprint.module_editor.perform(action);
                self.state.blueprint.module_code = self.state.blueprint.module_editor.text();
                Task::none()
            }
            Message::BlueprintSaveModule => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let ns = self.state.blueprint.module_ns.trim().to_string();
                let editor_text = self.state.blueprint.module_editor.text();
                let code = if !editor_text.trim().is_empty() {
                    editor_text
                } else {
                    self.state.blueprint.module_code.clone()
                };
                if ns.is_empty() || code.trim().is_empty() {
                    return self.notify_toast("请填写命名空间与模块代码", true);
                }
                self.state.blueprint.module_saving = true;
                self.state.blueprint.module_error.clear();
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .save_blueprint_module(&ws, &ns, &code)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintModuleSaved,
                )
            }
            Message::BlueprintModuleSaved(res) => {
                self.state.blueprint.module_saving = false;
                match res {
                    Ok(saved) => {
                        self.state.blueprint.module_error.clear();
                        self.state.blueprint.selected_module_ns = Some(saved.namespace.clone());
                        let msg = format!(
                            "已通过 SWC 校验并保存模块 {}（解析出 {} 个类）",
                            saved.namespace,
                            saved.class_names.len()
                        );
                        self.state.blueprint.status_banner = msg.clone();
                        Task::batch([
                            self.notify_toast(msg, false),
                            self.update(Message::LoadBlueprint),
                        ])
                    }
                    Err(e) => {
                        self.state.blueprint.module_error = e.clone();
                        self.notify_toast(format!("保存模块失败：{e}"), true)
                    }
                }
            }
            Message::BlueprintToggleAgentDock => {
                self.state.blueprint.agent.open = !self.state.blueprint.agent.open;
                Task::none()
            }
            Message::BlueprintAgentDraftChanged(v) => {
                self.state.blueprint.agent.draft = v;
                Task::none()
            }
            Message::BlueprintAgentSend(override_prompt) => {
                let prompt = override_prompt
                    .unwrap_or_else(|| std::mem::take(&mut self.state.blueprint.agent.draft))
                    .trim()
                    .to_string();
                if prompt.is_empty() || self.state.blueprint.agent.sending {
                    return Task::none();
                }
                self.state.blueprint.agent.open = true;
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                self.state.blueprint.agent.sending = true;
                let existing = self.state.blueprint.agent.task_id.clone();
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let tid = match existing {
                                Some(id) => id,
                                None => {
                                    let id = match client.create_session(Some(&ws), "blueprint") {
                                        Ok(id) => id,
                                        Err(e) => {
                                            return (
                                                String::new(),
                                                Err(format!("创建蓝图助手会话失败: {e:#}")),
                                            )
                                        }
                                    };
                                    let _ = client.update_session(
                                        &id,
                                        json!({
                                            "title": format!("[蓝图] {}", workspace_basename(&ws)),
                                            "archived": true
                                        }),
                                    );
                                    id
                                }
                            };
                            let res = client
                                .send_prompt(&tid, &prompt, Some("workspace_write"), Vec::new(), None, false)
                                .map_err(|e| format!("发送失败: {e:#}"));
                            (tid, res)
                        })
                        .await
                        .unwrap_or_else(|e| (String::new(), Err(format!("{e}"))))
                    },
                    |(task_id, result)| Message::BlueprintAgentSent { task_id, result },
                )
            }
            Message::BlueprintAgentSent { task_id, result } => {
                self.state.blueprint.agent.sending = false;
                match result {
                    Ok(()) => {
                        if !task_id.is_empty() {
                            self.state.blueprint.agent.task_id = Some(task_id);
                            self.state.blueprint.agent.running = true;
                        }
                        self.update(Message::RefreshTick)
                    }
                    Err(e) => self.notify_toast(e, true),
                }
            }
            Message::BlueprintAgentEventsLoaded {
                task_id,
                events,
                running,
            } => {
                if self.state.blueprint.agent.task_id.as_deref() == Some(task_id.as_str()) {
                    let was_running = self.state.blueprint.agent.running;
                    self.state.blueprint.agent.running = running;
                    self.state.blueprint.agent.blocks = build_transcript_blocks(&events);
                    self.state.blueprint.agent.events = events;
                    if was_running && !running {
                        return Task::batch([
                            self.notify_toast("蓝图助手任务已完成，已刷新蓝图", false),
                            self.update(Message::LoadBlueprint),
                        ]);
                    }
                }
                Task::none()
            }
            Message::BlueprintAgentStop => {
                let (Some(client), Some(tid)) = (
                    self.state.client.clone(),
                    self.state.blueprint.agent.task_id.clone(),
                ) else {
                    return Task::none();
                };
                self.state.blueprint.agent.running = false;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .cancel_task(&tid)
                                .map(|_| "已停止蓝图助手任务".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintAgentReset => {
                self.state.blueprint.agent.task_id = None;
                self.state.blueprint.agent.events.clear();
                self.state.blueprint.agent.blocks.clear();
                self.state.blueprint.agent.running = false;
                self.state.blueprint.agent.sending = false;
                self.notify_toast("已重置蓝图助手会话", false)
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
            Message::BlueprintSetInboxFilter(f) => {
                self.state.blueprint.inbox_filter = f;
                Task::none()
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
            Message::BlueprintUndoInbox(id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .undo_blueprint_inbox(&ws, &id)
                                .map(|_| "已撤销该条自动应用并恢复蓝图快照".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintSetInboxStatus(id, status) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                let label = match status.as_str() {
                    "dismissed" => "已忽略该条呈报",
                    "pending" => "已恢复为待处理",
                    _ => "已更新呈报状态",
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .update_blueprint_inbox_status(&ws, &id, &status)
                                .map(|_| label.to_owned())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintSaveInboxAsPlaybook(id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let Some(item) = self
                    .state
                    .blueprint
                    .summary
                    .as_ref()
                    .and_then(|s| s.inbox.iter().find(|it| it.id == id))
                    .cloned()
                else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .save_inbox_as_playbook(&ws, &item)
                                .map(|pb_id| format!("已直接存为最短路径「{pb_id}」"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::BlueprintActionDone,
                )
            }
            Message::BlueprintOpenInboxSession(task_id) => {
                self.state.active_dock = ActiveDock::Home;
                self.update(Message::SelectTask(task_id))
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
                let norm_path = strip_verbatim_prefix(&path).replace('\\', "/");
                let ws = self.state.active_workspace();
                match classify_file_open_kind(&norm_path) {
                    FileOpenKind::Plugin { slot_id } => {
                        return self.update(Message::OpenOfficeInWebEditor {
                            path: norm_path,
                            slot_id: slot_id.to_string(),
                        });
                    }
                    FileOpenKind::Image { is_svg } => {
                        self.state.git.tab = Some(GitTab::Files);
                        self.state.git.active_file_path = norm_path.clone();
                        self.state.git.active_file_text.clear();
                        self.state.git.active_file_editor = iced::widget::text_editor::Content::new();
                        self.state.git.active_file_version.clear();
                        self.state.git.active_file_dirty = false;
                        self.state.git.active_file_saving = false;
                        self.state.git.active_file_image =
                            resolve_preview_image_path(Some(&ws), &norm_path);
                        self.state.git.active_file_is_svg = is_svg;
                        return Task::none();
                    }
                    FileOpenKind::Code { .. } => {}
                }

                self.state.git.tab = Some(GitTab::Files);
                self.state.git.active_file_path = norm_path.clone();
                self.state.git.active_file_image = None;
                self.state.git.active_file_is_svg = false;
                self.state.git.active_file_dirty = false;
                self.state.git.active_file_saving = false;
                let client_opt = self.state.client.clone();
                let tid_opt = self.state.active_task_id.clone();
                Task::perform(
                    async move {
                        let p_clone = norm_path.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            if let (Some(client), Some(tid)) = (client_opt, tid_opt.as_deref()) {
                                client
                                    .read_workspace_doc(tid, &p_clone)
                                    .map_err(|e| format!("{e:#}"))
                            } else {
                                let content = read_repo_file_text(&ws, &p_clone);
                                Ok(WorkspaceDoc {
                                    path: p_clone,
                                    version: String::new(),
                                    bytes: content.len(),
                                    line_ending: "lf".into(),
                                    truncated: false,
                                    binary: false,
                                    editable: true,
                                    text: content,
                                })
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                        (norm_path, res)
                    },
                    |(p, r)| Message::GitRepoFileLoaded(p, r),
                )
            }
            Message::GitRepoFileLoaded(path, res) => {
                self.state.git.active_file_path = path;
                match res {
                    Ok(doc) => {
                        self.state.git.active_file_text = doc.text.clone();
                        self.state.git.active_file_editor =
                            iced::widget::text_editor::Content::with_text(&doc.text);
                        self.state.git.active_file_version = doc.version;
                        self.state.git.active_file_dirty = false;
                        self.state.git.active_file_saving = false;
                        Task::none()
                    }
                    Err(err) => {
                        self.state.git.active_file_text = err.clone();
                        self.state.git.active_file_editor =
                            iced::widget::text_editor::Content::with_text(&err);
                        self.state.git.active_file_dirty = false;
                        self.notify_toast(format!("读取文件失败：{err}"), true)
                    }
                }
            }
            Message::GitEditorAction(action) => {
                let is_edit = action.is_edit();
                self.state.git.active_file_editor.perform(action);
                if is_edit {
                    self.state.git.active_file_dirty = true;
                }
                Task::none()
            }
            Message::GitSaveActiveFile => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接，无法保存文件", true);
                };
                if self.state.git.active_file_path.is_empty()
                    || self.state.git.active_file_image.is_some()
                    || self.state.git.active_file_saving
                {
                    return Task::none();
                }
                let ws = self.state.active_workspace();
                let path = self.state.git.active_file_path.clone();
                let base_ver = self.state.git.active_file_version.clone();
                let next_text = self.state.git.active_file_editor.text();
                self.state.git.active_file_saving = true;
                Task::perform(
                    async move {
                        let p_clone = path.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            client
                                .patch_workspace_doc(Some(&ws), &p_clone, &base_ver, &next_text, false)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                        (path, res)
                    },
                    |(p, r)| Message::GitFileSaved(p, r),
                )
            }
            Message::GitFileSaved(path, res) => {
                self.state.git.active_file_saving = false;
                match res {
                    Ok(resp) => {
                        self.state.git.active_file_dirty = false;
                        self.state.git.active_file_version = resp.version;
                        self.state.git.active_file_text = self.state.git.active_file_editor.text();
                        Task::batch([
                            self.notify_toast(format!("已保存 {}", workspace_basename(&path)), false),
                            self.update(Message::LoadGit),
                        ])
                    }
                    Err(err) => self.notify_toast(format!("保存失败：{err}"), true),
                }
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
                self.state.ssh.ai_streams = streams.clone();
                self.state.resolve_ssh_term_server_prefixes();
                if let Some(tid) = self.state.code_chat.task_id.clone() {
                    let blocks_snapshot = self.state.code_chat.blocks.clone();
                    self.state.mirror_ssh_blocks_to_terminal(&tid, &blocks_snapshot);
                }
                let mut batch: Vec<Task<Message>> = Vec::new();
                if let Some(id) = self.state.ssh.selected_id.clone() {
                    batch.push(self.update(Message::SelectSshServer(id)));
                }
                if let Some(client) = self.state.client.clone() {
                    for st in streams.into_iter().take(6) {
                        let c = client.clone();
                        let tid = st.task_id.clone();
                        let sid = st.server_id.clone();
                        batch.push(Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    let lines = c.get_ssh_ai_stream_tail(&tid, &sid, 120).unwrap_or_default();
                                    (tid, sid, lines)
                                })
                                .await
                                .unwrap_or_default()
                            },
                            |(tid, sid, lines)| Message::SshAiStreamTailLoaded(tid, sid, lines),
                        ));
                    }
                }
                Task::batch(batch)
            }
            Message::SshAiStreamTailLoaded(task_id, server_id, lines) => {
                if !lines.is_empty() {
                    self.state
                        .ssh
                        .ai_stream_tails
                        .insert((task_id, server_id), lines);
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
            Message::SshOpenServerModal(edit_id) => {
                let modal = if let Some(id) = edit_id
                    && let Some(srv) = self.state.ssh.servers.iter().find(|s| s.id == id)
                {
                    SshServerModalState {
                        editing_id: Some(srv.id.clone()),
                        name: srv.name.clone(),
                        host: srv.host.clone(),
                        port: srv.port.to_string(),
                        username: srv.username.clone(),
                        auth_type: if srv.auth_type.is_empty() {
                            "agent".into()
                        } else {
                            srv.auth_type.clone()
                        },
                        key_path: srv.key_path.clone().unwrap_or_default(),
                        secret: String::new(),
                        env_tier: if srv.env_tier.is_empty() {
                            "dev".into()
                        } else {
                            srv.env_tier.clone()
                        },
                        default_dir: srv.default_dir.clone().unwrap_or_default(),
                        notes: String::new(),
                        saving: false,
                    }
                } else {
                    SshServerModalState {
                        editing_id: None,
                        name: String::new(),
                        host: String::new(),
                        port: "22".into(),
                        username: "root".into(),
                        auth_type: "password".into(),
                        key_path: String::new(),
                        secret: String::new(),
                        env_tier: "dev".into(),
                        default_dir: String::new(),
                        notes: String::new(),
                        saving: false,
                    }
                };
                self.state.ssh.server_modal = Some(modal);
                Task::none()
            }
            Message::SshCloseServerModal => {
                self.state.ssh.server_modal = None;
                Task::none()
            }
            Message::SshModalFieldChanged(field, val) => {
                if let Some(m) = self.state.ssh.server_modal.as_mut() {
                    match field {
                        SshField::Name => m.name = val,
                        SshField::Host => m.host = val,
                        SshField::Port => m.port = val,
                        SshField::Username => m.username = val,
                        SshField::AuthType => m.auth_type = val,
                        SshField::KeyPath => m.key_path = val,
                        SshField::Secret => m.secret = val,
                        SshField::EnvTier => m.env_tier = val,
                        SshField::DefaultDir => m.default_dir = val,
                        SshField::Notes => m.notes = val,
                    }
                }
                Task::none()
            }
            Message::SshSaveServerModal => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let Some(modal) = self.state.ssh.server_modal.clone() else {
                    return Task::none();
                };
                let host = modal.host.trim().to_string();
                if host.is_empty() && modal.editing_id.is_none() {
                    return self.notify_toast("请填写 SSH 主机地址", true);
                }
                let name = if modal.name.trim().is_empty() {
                    host.clone()
                } else {
                    modal.name.trim().to_string()
                };
                let port: u16 = modal.port.trim().parse().unwrap_or(22);
                let user = modal.username.trim().to_string();
                let auth_type = modal.auth_type.clone();
                let key_path = modal.key_path.trim().to_string();
                let secret = modal.secret.clone();
                let env_tier = modal.env_tier.clone();
                let default_dir = modal.default_dir.trim().to_string();
                let notes = modal.notes.trim().to_string();
                let editing_id = modal.editing_id.clone();
                if let Some(m) = self.state.ssh.server_modal.as_mut() {
                    m.saving = true;
                }
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            if let Some(id) = editing_id {
                                let mut payload = json!({
                                    "name": name,
                                    "env_tier": env_tier,
                                    "require_approval": env_tier == "prod",
                                });
                                if !default_dir.is_empty() {
                                    payload["default_dir"] = json!(default_dir);
                                }
                                if !notes.is_empty() {
                                    payload["notes"] = json!(notes);
                                }
                                client
                                    .update_ssh_server(&id, &payload)
                                    .map_err(|e| format!("{e:#}"))?;
                                if auth_type != "agent" && !secret.is_empty() {
                                    let _ = client.set_ssh_credential(&id, &secret);
                                }
                                Ok(format!("已更新 SSH 主机：{name}"))
                            } else {
                                let mut payload = json!({
                                    "name": name,
                                    "host": host,
                                    "port": port,
                                    "username": user,
                                    "auth_type": auth_type,
                                    "env_tier": env_tier,
                                    "require_approval": env_tier == "prod",
                                });
                                if auth_type == "key_file" && !key_path.is_empty() {
                                    payload["key_path"] = json!(key_path);
                                }
                                if !default_dir.is_empty() {
                                    payload["default_dir"] = json!(default_dir);
                                }
                                if !notes.is_empty() {
                                    payload["notes"] = json!(notes);
                                }
                                if auth_type != "agent" && !secret.is_empty() {
                                    payload["credential"] = json!(secret);
                                }
                                let srv = client
                                    .create_ssh_server(&payload)
                                    .map_err(|e| format!("{e:#}"))?;
                                Ok(format!("已添加 SSH 主机：{}", srv.name))
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshTermInputChanged(v) => {
                self.state.ssh.term_input = v;
                self.state.ssh.term_history_idx = None;
                Task::none()
            }
            Message::SshTermHistoryStep(delta) => {
                let len = self.state.ssh.term_history.len();
                if len == 0 {
                    return Task::none();
                }
                let next_idx = match self.state.ssh.term_history_idx {
                    None if delta < 0 => Some(len - 1),
                    None => None,
                    Some(cur) if delta < 0 => Some(cur.saturating_sub(1)),
                    Some(cur) if cur + 1 < len => Some(cur + 1),
                    Some(_) => None,
                };
                self.state.ssh.term_history_idx = next_idx;
                self.state.ssh.term_input = next_idx
                    .and_then(|i| self.state.ssh.term_history.get(i).cloned())
                    .unwrap_or_default();
                Task::none()
            }
            Message::SshTermClear => {
                self.state.ssh.term_lines.clear();
                self.state.ssh.mirrored_ssh_calls.clear();
                Task::none()
            }
            Message::SshOpenWebTerminal => {
                if let Some(client) = self.state.client.as_ref() {
                    let url = format!("{}/", client.base_url);
                    let _ = open_path_in_os(Path::new(&url));
                    return self.notify_toast("已在浏览器中打开完整 Web PTY 终端", false);
                }
                self.notify_toast("本地内核尚未连接", true)
            }
            Message::SshTermRun => {
                let cmd = self.state.ssh.term_input.trim().to_string();
                if cmd.is_empty() || self.state.ssh.term_running {
                    return Task::none();
                }
                let Some(srv) = self
                    .state
                    .ssh
                    .selected_id
                    .as_deref()
                    .and_then(|id| self.state.ssh.servers.iter().find(|s| s.id == id))
                    .cloned()
                else {
                    return self.notify_toast("请先选择左侧 SSH 服务器", true);
                };
                self.state.ssh.term_input.clear();
                self.state.ssh.term_history_idx = None;
                if self.state.ssh.term_history.last().map(String::as_str) != Some(cmd.as_str()) {
                    self.state.ssh.term_history.push(cmd.clone());
                }
                self.state.ssh.term_lines.push(SshTermLine {
                    kind: SshTermLineKind::Prompt,
                    text: format!("{}@{}:~$ {}", srv.username, srv.host, cmd),
                });
                self.state.ssh.term_running = true;
                let client_opt = self.state.client.clone();
                let cwd_opt = if self.state.ssh.sftp_dir.trim().is_empty() {
                    srv.default_dir.clone()
                } else {
                    Some(self.state.ssh.sftp_dir.clone())
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            if let Some(client) = client_opt {
                                client
                                    .exec_ssh_command(
                                        &srv.id,
                                        &cmd,
                                        cwd_opt.as_deref(),
                                        true,
                                    )
                                    .map_err(|e| format!("{e:#}"))
                            } else {
                                run_ssh_oneshot_command(
                                    &srv.host,
                                    srv.port,
                                    &srv.username,
                                    srv.key_path.as_deref(),
                                    &cmd,
                                )
                                .map_err(|e| format!("{e:#}"))
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshTermCommandDone,
                )
            }
            Message::SshTermCommandDone(result) => {
                self.state.ssh.term_running = false;
                match result {
                    Ok((code, stdout, stderr)) => {
                        if !stdout.trim().is_empty() {
                            self.state.ssh.term_lines.push(SshTermLine {
                                kind: SshTermLineKind::Output,
                                text: stdout.trim_end().to_string(),
                            });
                        }
                        if !stderr.trim().is_empty() {
                            self.state.ssh.term_lines.push(SshTermLine {
                                kind: SshTermLineKind::Error,
                                text: stderr.trim_end().to_string(),
                            });
                        }
                        if code != 0 {
                            self.state.ssh.term_lines.push(SshTermLine {
                                kind: SshTermLineKind::Info,
                                text: format!("[退出码 {code}]"),
                            });
                        }
                    }
                    Err(e) => {
                        self.state.ssh.term_lines.push(SshTermLine {
                            kind: SshTermLineKind::Error,
                            text: format!("执行失败：{e}"),
                        });
                    }
                }
                Task::none()
            }
            Message::SshSftpMkdirDraftChanged(v) => {
                self.state.ssh.sftp_mkdir_draft = v;
                Task::none()
            }
            Message::SshSftpMkdirSubmit => {
                let name = self.state.ssh.sftp_mkdir_draft.trim().to_string();
                if name.is_empty() {
                    return Task::none();
                }
                let (Some(client), Some(srv_id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return self.notify_toast("请先选择 SSH 服务器", true);
                };
                let dir_now = if self.state.ssh.sftp_dir.is_empty() {
                    "/".to_string()
                } else {
                    self.state.ssh.sftp_dir.clone()
                };
                let target = join_remote_posix(&dir_now, &name);
                self.state.ssh.sftp_mkdir_draft.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .ssh_sftp_mutate(&srv_id, "mkdir", &target, None)
                                .map(|_| format!("已创建远端目录：{target}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshSftpUploadPick => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                Message::SshSftpUploadFiles,
            ),
            Message::SshSftpUploadFiles(paths) => {
                if paths.is_empty() {
                    return Task::none();
                }
                let (Some(client), Some(srv_id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return self.notify_toast("请先选择 SSH 服务器", true);
                };
                let dir_now = if self.state.ssh.sftp_dir.is_empty() {
                    "/".to_string()
                } else {
                    self.state.ssh.sftp_dir.clone()
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let mut uploaded = 0usize;
                            for p in paths {
                                let clean = strip_verbatim_prefix(&p);
                                let fname = workspace_basename(&clean);
                                let remote = join_remote_posix(&dir_now, &fname);
                                client
                                    .ssh_sftp_upload(&srv_id, &remote, Path::new(&clean))
                                    .map_err(|e| format!("上传 {fname} 失败: {e:#}"))?;
                                uploaded += 1;
                            }
                            Ok(format!("已上传 {uploaded} 个文件到 {dir_now}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshSftpDownload(remote_path) => {
                let (Some(client), Some(srv_id)) =
                    (self.state.client.clone(), self.state.ssh.selected_id.clone())
                else {
                    return self.notify_toast("请先选择 SSH 服务器", true);
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let bytes = client
                                .ssh_sftp_download(&srv_id, &remote_path)
                                .map_err(|e| format!("下载失败: {e:#}"))?;
                            let fname = workspace_basename(&remote_path);
                            let dl_dir = std::env::var_os("USERPROFILE")
                                .or_else(|| std::env::var_os("HOME"))
                                .map(|h| std::path::PathBuf::from(h).join("Downloads"))
                                .filter(|d| d.is_dir())
                                .unwrap_or_else(std::env::temp_dir);
                            let target = dl_dir.join(&fname);
                            std::fs::write(&target, &bytes)
                                .map_err(|e| format!("写入本地文件失败: {e}"))?;
                            Ok(format!("已下载到 {}", strip_verbatim_prefix(&target.to_string_lossy())))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SshOpDone,
                )
            }
            Message::SshOpDone(res) => {
                self.state.ssh.server_modal = None;
                match res {
                    Ok(m) => {
                        let mut batch = vec![
                            self.notify_toast(m, false),
                            self.update(Message::LoadSsh),
                        ];
                        if self.state.ssh.tab == Some(SshTab::Sftp) {
                            let dir = if self.state.ssh.sftp_dir.is_empty() {
                                "/".into()
                            } else {
                                self.state.ssh.sftp_dir.clone()
                            };
                            batch.push(self.update(Message::SshSftpList(dir)));
                        }
                        Task::batch(batch)
                    }
                    Err(e) => self.notify_toast(e, true),
                }
            }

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
                let clean = strip_verbatim_prefix(&path);
                let _ = open_path_in_os(Path::new(&clean));
                self.notify_toast(format!("已调用系统应用打开 {}", workspace_basename(&clean)), false)
            }
            Message::OpenOfficeInWebEditor { path, slot_id } => {
                let clean = strip_verbatim_prefix(&path).replace('\\', "/");
                let fname = workspace_basename(&clean);
                let ws = self.state.active_workspace();
                let abs_path = {
                    let p_obj = Path::new(&clean);
                    if p_obj.is_absolute() || ws.trim().is_empty() {
                        clean.clone()
                    } else {
                        strip_verbatim_prefix(&Path::new(&ws).join(&clean).to_string_lossy())
                            .replace('\\', "/")
                    }
                };
                let Some(client) = self.state.client.as_ref() else {
                    // Offline fallback: still open via OS default app if file exists locally
                    if Path::new(&abs_path).is_file() {
                        let _ = open_path_in_os(Path::new(&abs_path));
                        return self.notify_toast(format!("内核离线，已用系统应用打开 {fname}"), false);
                    }
                    return self.notify_toast("本地内核尚未连接，无法打开插件", true);
                };

                // Build an HTTP file URL that HTML plugins (`pdf` / `word` / `excel` / `ppt` / `markdown` / `database`) can `fetch(file)` directly.
                let file_param = if clean.starts_with("http://")
                    || clean.starts_with("https://")
                    || clean.starts_with("/agent/")
                {
                    clean.clone()
                } else if let Some(tid) = self.state.active_task_id.as_deref()
                    && !Path::new(&clean).is_absolute()
                {
                    format!(
                        "/agent/tasks/{}/workspace-file?path={}",
                        urlencoding::encode(tid),
                        urlencoding::encode(&clean),
                    )
                } else {
                    format!("/agent/office/local-file?path={}", urlencoding::encode(&abs_path))
                };

                let theme_str = if self.state.tone.is_dark() { "dark" } else { "light" };
                let matched_card = self
                    .state
                    .studio_catalog
                    .iter()
                    .find(|c| {
                        (c.slot_id == slot_id
                            || (slot_id == "database" && c.accent == "database"))
                            && c.ready
                            && c.owner.is_some()
                            && (c.native_page.is_some() || c.page.is_some())
                    })
                    .cloned();
                if let Some(card) = matched_card
                    && let Some(owner) = card.owner.clone()
                {
                    if let Some(native_page) = card.native_page.clone() {
                        return self.update(Message::OpenPluginNativeUi {
                            owner,
                            page: native_page,
                            file: Some(abs_path),
                        });
                    }
                    if let Some(page) = card.page.as_deref() {
                        let url = build_studio_url(
                            &client.base_url,
                            &owner,
                            page,
                            Some("edit"),
                            Some(&file_param),
                            Some(&fname),
                            Some(theme_str),
                        );
                        let _ = open_path_in_os(Path::new(&url));
                        return self.notify_toast(
                            format!("已打开「{}」插件：{fname}", card.title),
                            false,
                        );
                    }
                }
                // If no dedicated HTML plugin is installed for this slot, fall back to system app cleanly.
                if Path::new(&abs_path).is_file() {
                    let _ = open_path_in_os(Path::new(&abs_path));
                    return self.notify_toast(
                        format!("未安装 {slot_id} 插件，已调用系统应用打开 {fname}"),
                        false,
                    );
                }
                let fallback_url = format!("{}/", client.base_url);
                let _ = open_path_in_os(Path::new(&fallback_url));
                self.notify_toast(format!("未找到 {slot_id} 插件页，已打开本地 Web 工作台"), false)
            }
            Message::PickLocalOfficeFile => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                Message::LocalOfficeFilesPicked,
            ),
            Message::LocalOfficeFilesPicked(paths) => {
                if let Some(first) = paths.into_iter().next() {
                    let clean = strip_verbatim_prefix(&first).replace('\\', "/");
                    let name = workspace_basename(&clean);
                    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                    let slot_id = match ext.as_str() {
                        "pptx" => "ppt",
                        "docx" => "word",
                        "xlsx" => "excel",
                        "pdf" => "pdf",
                        "md" | "markdown" => "markdown",
                        "db" | "sqlite" | "sqlite3" => "database",
                        _ => "markdown",
                    }
                    .to_string();
                    if !self.state.office_recents.iter().any(|d| d.path == clean) {
                        self.state.office_recents.insert(
                            0,
                            OfficeRecentDoc {
                                path: clean.clone(),
                                name,
                                slot_id: slot_id.clone(),
                                file_url: String::new(),
                            },
                        );
                    }
                    return self.update(Message::OpenOfficePath(clean));
                }
                Task::none()
            }
            Message::OpenPluginWebPage { owner, page } => {
                let Some(client) = self.state.client.as_ref() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let theme_str = if self.state.tone.is_dark() { "dark" } else { "light" };
                let url = build_studio_url(
                    &client.base_url,
                    &owner,
                    &page,
                    Some("edit"),
                    None,
                    None,
                    Some(theme_str),
                );
                let _ = open_path_in_os(Path::new(&url));
                self.notify_toast(format!("已在浏览器中打开插件页面：{owner}/{page}"), false)
            }
            Message::OpenPluginNativeUi { owner, page, file } => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let ws = self.state.active_workspace();
                let workspace = (!ws.trim().is_empty()).then_some(ws);
                let theme_str = match self.state.tone {
                    PaperTone::PureWhite => "pure_white",
                    PaperTone::WarmCotton => "warm_paper",
                    PaperTone::FlatInk => "dark",
                }
                .to_owned();
                let owner_label = owner.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .open_plugin_native_ui(
                                    &owner,
                                    Some(page.as_str()),
                                    workspace.as_deref(),
                                    file.as_deref(),
                                    &theme_str,
                                )
                                .map(|_| format!("已启动原生工作台：{owner_label}"))
                                .map_err(|e| format!("启动原生工作台失败：{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::NativeUiOpened,
                )
            }
            Message::NativeUiOpened(Ok(msg)) => self.notify_toast(msg, false),
            Message::NativeUiOpened(Err(err)) => self.notify_toast(err, true),
            Message::StudioContextsLoaded(list) => {
                self.state.external_studio_context = list.into_iter().next();
                Task::none()
            }
            Message::RefreshStudioContexts => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.list_studio_contexts().unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::StudioContextsLoaded,
                )
            }
            Message::DismissExternalStudioContext(plugin_id) => {
                if let Some(ref ext) = self.state.external_studio_context
                    && ext.plugin_id == plugin_id
                {
                    self.state.dismissed_external_studio_ctx =
                        Some(format!("{}:{}", ext.plugin_id, ext.updated_at_ms));
                }
                self.state.external_studio_context = None;
                if let Some(client) = self.state.client.clone() {
                    return Task::perform(
                        async move {
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = client.clear_studio_context(&plugin_id);
                            })
                            .await;
                        },
                        |()| Message::StudioContextCleared,
                    );
                }
                Task::none()
            }
            Message::StudioContextCleared => Task::none(),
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
                    if self.state.model_picker.target.is_some() {
                        return self.update(Message::CloseModelPicker);
                    }
                    if self.state.lightbox.is_some() {
                        self.state.lightbox = None;
                    } else if self.state.ssh.server_modal.is_some() {
                        self.state.ssh.server_modal = None;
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
                    } else if self.state.workspace_menu_open {
                        self.state.workspace_menu_open = false;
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
                    if let Some(tid) = self.state.code_chat.task_id.clone() {
                        return self.update(Message::CodeChatSelectTask(tid));
                    }
                }
                Task::none()
            }
            Message::OpenCodeChatDock => {
                self.state.code_chat.open = true;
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
                self.detach_new_send(PermissionTarget::CodeChat);
                self.state.code_chat.task_id = None;
                self.state.code_chat.new_chat_permission = None;
                self.state.code_chat.events.clear();
                self.state.code_chat.blocks.clear();
                self.state.code_chat.cached_context = None;
                self.state.code_chat.attachments.clear();
                self.state.code_chat.perm_menu_open = false;
                self.state.code_chat.model_menu_open = false;
                self.state.code_chat.sessions_open = false;
                self.state.set_code_chat_draft("");
                Task::none()
            }
            Message::CodeChatSelectTask(task_id) => {
                self.state.code_chat.task_id = Some(task_id.clone());
                self.state.code_chat.sessions_open = false;
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let load_permission = self.load_permission_task(task_id.clone());
                let events = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let events = client.get_task_events(&task_id).unwrap_or_default();
                            (task_id, events)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(task_id, events)| Message::CodeChatEventsLoaded { task_id, events },
                );
                Task::batch([load_permission, events])
            }
            Message::CodeChatEventsLoaded { task_id, events } => {
                if self.state.code_chat.task_id.as_deref() == Some(task_id.as_str()) {
                    self.state.reconcile_pending(&task_id, &events);
                    if events == self.state.code_chat.events
                        || events.last().map(|event| event.seq) < self.state.code_chat.events.last().map(|event| event.seq)
                    {
                        return Task::none();
                    }
                    self.state.code_chat.blocks = build_transcript_blocks(&events);
                    self.state.code_chat.cached_context = extract_context_usage(&events);
                    self.state.code_chat.events = events;
                    let blocks_snapshot = self.state.code_chat.blocks.clone();
                    let mirrored_ssh = self
                        .state
                        .mirror_ssh_blocks_to_terminal(&task_id, &blocks_snapshot);
                    let mut batch = self.fetch_user_images(&task_id, true);
                    if mirrored_ssh && self.state.active_dock == ActiveDock::Ssh {
                        if let Some(client) = self.state.client.clone() {
                            batch.push(Task::perform(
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
                            ));
                        }
                    }
                    return Task::batch(batch);
                }
                Task::none()
            }
            Message::CodeChatEditorAction(action) => {
                self.state.code_chat.draft_editor.perform(action);
                self.state.code_chat.draft = self.state.code_chat.draft_editor.text();
                Task::none()
            }
            Message::CodeChatTogglePermMenu => {
                self.state.code_chat.perm_menu_open = !self.state.code_chat.perm_menu_open;
                if self.state.code_chat.perm_menu_open {
                    self.state.code_chat.model_menu_open = false;
                }
                Task::none()
            }
            Message::CodeChatPickAttachment => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                Message::AttachmentsPicked,
            ),
            Message::CodeChatRemoveAttachment(idx) => {
                if idx < self.state.code_chat.attachments.len() {
                    self.state.code_chat.attachments.remove(idx);
                }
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
            Message::CodeChatQueuePrompt => self.enqueue_composer(PermissionTarget::CodeChat),
            Message::CodeChatInterjectPrompt | Message::CodeChatSend => self.send_composer(PermissionTarget::CodeChat),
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
                        self.state.settings_summary = Some(parse_settings_summary(&fs.raw));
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

    fn preview_columns(text: &str) -> usize {
        text.lines().map(views::preview_editor::columns).max().unwrap_or_default()
    }

    fn restore_preview_scroll(&self) -> Task<Message> {
        let Some(tab) = self.state.active_preview_tab() else { return Task::none(); };
        let offset = tab.editor_viewport.get().map_or_else(|| scrollable::AbsoluteOffset {
            x: 0.0,
            y: tab.highlight_lines.map_or(0.0, |(start, _)| (start.saturating_sub(5) as f32)
                * views::right_panel::PREVIEW_CODE_LINE_HEIGHT),
        }, |v| scrollable::AbsoluteOffset { x: v.x, y: v.y });
        operation::scroll_to(views::right_panel::preview_code_scroll_id(), offset)
    }

    fn reveal_preview_cursor(&self) -> Task<Message> {
        let Some(tab) = self.state.active_preview_tab() else { return Task::none(); };
        let Some(v) = tab.editor_viewport.get() else { return Task::none(); };
        let pos = tab.editor.cursor().position;
        let row_h = views::right_panel::PREVIEW_CODE_LINE_HEIGHT;
        let row_top = views::preview_editor::INSET + pos.line as f32 * row_h;
        let mut offset = scrollable::AbsoluteOffset { x: v.x, y: v.y };
        if row_top < v.y {
            offset.y = (row_top - row_h).max(0.0);
        } else if row_top + row_h + 12.0 > v.y + v.height {
            offset.y = row_top + row_h + 12.0 - v.height;
        }
        if offset.y != v.y {
            return operation::scroll_to(views::right_panel::preview_code_scroll_id(), offset);
        }
        Task::none()
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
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

        let make_resizer = |side: ResizeSide| views::panel_resizer(&self.state, side, p);

        use views::horizontal_viewport::horizontal_viewport;
        let columns = self.state.workspace_columns();
        let home = self.state.active_dock == ActiveDock::Home;
        let overview = home && self.state.editor_overview;
        let mut body_row = row![views::sidebar::view_dock(&self.state, p)]
            .spacing(0)
            .height(Length::Fill);

        if home {
            let collapsed = self.state.sidebar_collapsed && !overview;
            let left = if overview {
                views::right_panel::view_editor_explorer(&self.state, p)
            } else {
                views::sidebar::view_sidebar(&self.state, p, &self.text_cache)
            };
            body_row = body_row.push(horizontal_viewport(
                "workspace-left", columns.left,
                if collapsed { COLLAPSED_WIDTH } else { MIN_SIDEBAR_WIDTH }, false, left,
            ));
            if !collapsed {
                body_row = body_row.push(make_resizer(ResizeSide::Left));
            }
        }

        let (center, right) = if overview {
            (views::right_panel::view_editor_overview(&self.state, p, &self.text_cache), Some(main_surface))
        } else {
            let right = if home && !self.state.hero_mode && self.state.right_open {
                Some(views::right_panel::view_right_inspector(&self.state, p, &self.text_cache))
            } else if self.state.supports_code_chat_dock() && self.state.code_chat.open {
                Some(views::right_panel::view_code_chat_dock(&self.state, p, &self.text_cache))
            } else {
                None
            };
            (main_surface, right)
        };
        body_row = body_row.push(horizontal_viewport(
            "workspace-center", columns.center, MIN_CENTER_LAYOUT, self.state.prefer_left_panel, center,
        ));
        if let Some(right) = right {
            body_row = body_row.push(make_resizer(ResizeSide::Right));
            body_row = body_row.push(horizontal_viewport(
                "workspace-right", columns.right,
                if home { MIN_INSPECTOR_WIDTH } else { MIN_COMPANION_WIDTH }, true, right,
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

        if let Some(mp) = views::chat::view_model_picker_overlay(&self.state, p) {
            layers.push(mp);
        }
        if let Some(modal) = views::extra_views::view_modal_overlay(&self.state, p) {
            layers.push(modal);
        }
        if let Some(ssh_modal) = views::extra_views::view_ssh_server_modal_overlay(&self.state, p) {
            layers.push(ssh_modal);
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

    fn user_attachment_task(&self, task_id: String, attachment: UserAttachmentInfo, open: bool) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let Some(key) = attachment.download_url(&task_id) else {
            return Task::none();
        };
        let remote = attachment.clone();
        let task = task_id.clone();
        Task::perform(async move {
            tokio::task::spawn_blocking(move || client.fetch_user_attachment(&task, &remote).map_err(|e| format!("{e:#}")))
                .await.unwrap_or_else(|e| Err(e.to_string()))
        }, move |result| Message::UserAttachmentLoaded {
            key: key.clone(), task_id: task_id.clone(), attachment: attachment.clone(), open, result,
        })
    }

    fn fetch_user_images(&mut self, task_id: &str, companion: bool) -> Vec<Task<Message>> {
        let blocks = if companion { &self.state.code_chat.blocks } else { &self.state.transcript_blocks };
        let start = if companion { blocks.len().saturating_sub(36) } else { self.state.chat_history_start() };
        if self.state.client.is_none() {
            return Vec::new();
        }
        let mut pending = Vec::new();
        for block in blocks[start..].iter().rev() {
            if let TranscriptBlock::User { attachments, .. } = block {
                for attachment in attachments.iter().filter(|a| a.is_image) {
                    if let Some(key) = attachment.download_url(task_id)
                        && let std::collections::hash_map::Entry::Vacant(entry) = self.state.user_attachment_paths.entry(key)
                    {
                        entry.insert(None);
                        pending.push(attachment.clone());
                    }
                }
            }
        }
        pending.into_iter().map(|attachment| self.user_attachment_task(task_id.to_owned(), attachment, false)).collect()
    }

    fn fetch_missing_visual_artifacts(&self) -> Vec<Task<Message>> {
        let Some(client) = self.state.client.clone() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for it in self.state.cached_visuals.iter().take(16) {
            let key = format!("{}/{}", it.task_id, it.artifact_id);
            if self.state.visual_cache_paths.contains_key(&key) {
                continue;
            }
            if std::path::Path::new(&it.artifact_id).is_file() {
                continue;
            }
            let c = client.clone();
            let tid = it.task_id.clone();
            let aid = it.artifact_id.clone();
            out.push(Task::perform(
                async move {
                    let res = tokio::task::spawn_blocking(move || {
                        c.download_visual_artifact_to_cache(&tid, &aid).ok()
                    })
                    .await
                    .ok()
                    .flatten();
                    (key, res)
                },
                |(k, opt)| match opt {
                    Some(p) => Message::VisualArtifactCached(k, p),
                    None => Message::DismissToast(0),
                },
            ));
        }
        out
    }

    fn trigger_draft_autocomplete(&mut self, text: &str) -> Task<Message> {
        if let Some(last) = text.split_whitespace().last() {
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

    fn composer_busy(&self, target: PermissionTarget) -> bool {
        match target {
            PermissionTarget::Main => self.state.sending || self.state.loading_task,
            PermissionTarget::CodeChat => self.state.code_chat.sending,
        }
    }

    fn composer_running(&self, target: PermissionTarget) -> bool {
        match target {
            PermissionTarget::Main => self.state.is_active_running(),
            PermissionTarget::CodeChat => self.state.code_chat_is_running(),
        }
    }

    fn enqueue_composer(&mut self, target: PermissionTarget) -> Task<Message> {
        if !self.state.composer_has_content(target) {
            return Task::none();
        }
        if self.state.permission_task(target).is_none() {
            return self.send_composer(target);
        }
        let item = self.state.take_composer(target);
        let session = self.state.permission_task(target).map(str::to_owned);
        let queue = self.state.prompt_queue_mut(target, session.as_deref());
        queue.items.push(item);
        queue.paused = false;
        queue.collapsed = false;
        self.dispatch_queued(target, 0, false)
    }

    fn dispatch_queued(&mut self, target: PermissionTarget, index: usize, explicit: bool) -> Task<Message> {
        if self.composer_busy(target) || self.state.permission_saving(target) || self.state.model_saving(target) {
            return Task::none();
        }
        let running = self.composer_running(target);
        let Some(session) = self.state.permission_task(target).map(str::to_owned) else { return Task::none(); };
        if !explicit && (running || (target == PermissionTarget::CodeChat && !self.state.code_chat.open)) {
            return Task::none();
        }
        let Some(queue) = self.state.prompt_queue(target) else { return Task::none(); };
        if index >= queue.items.len() || (!explicit && queue.paused) {
            return Task::none();
        }
        let Some(client) = self.state.client.clone() else {
            return if explicit { self.notify_toast("本地内核尚未连接", true) } else { Task::none() };
        };
        let queue = self.state.prompt_queue_mut(target, Some(&session));
        queue.paused = false;
        let item = queue.items.remove(index);
        self.dispatch_composer(target, client, Some(session), item, Some(index), running)
    }

    fn send_composer(&mut self, target: PermissionTarget) -> Task<Message> {
        if self.composer_busy(target) || !self.state.composer_has_content(target) {
            return Task::none();
        }
        if self.state.permission_saving(target) {
            return self.notify_toast("正在保存会话权限，请稍后再发送", false);
        }
        if self.state.model_saving(target) {
            return self.notify_toast("正在保存会话模型，请稍后再发送", false);
        }
        let Some(client) = self.state.client.clone() else {
            return self.notify_toast("本地内核尚未连接", true);
        };
        let session = self.state.permission_task(target).map(str::to_owned);
        let running = self.composer_running(target);
        let item = self.state.take_composer(target);
        self.dispatch_composer(target, client, session, item, None, running)
    }

    fn detach_new_send(&mut self, target: PermissionTarget) {
        for pending in &mut self.state.pending_user_messages {
            if pending.target == target && pending.session.is_none() { pending.detached = true; }
        }
    }

    fn dispatch_composer(
        &mut self, target: PermissionTarget, client: Arc<KernelClient>, session: Option<String>,
        item: QueuedPrompt, queue_index: Option<usize>, interject: bool,
    ) -> Task<Message> {
        let sidebar_mode = match target {
            PermissionTarget::Main => {
                self.state.sending = true;
                self.state.hero_mode = false;
                self.state.workspace_menu_open = false;
                self.state.model_menu_open = false;
                self.state.perm_menu_open = false;
                self.state.sidebar_mode
            }
            PermissionTarget::CodeChat => {
                self.state.code_chat.sending = true;
                self.state.code_chat.perm_menu_open = false;
                self.state.code_chat.model_menu_open = false;
                self.state.code_chat.mode.unwrap_or(SidebarMode::Code)
            }
        };
        let ws = self.state.active_workspace();
        let perm = session.is_none().then(|| self.state.permission_mode(target).to_owned());
        let generation = self.state.new_turn_generation(target);
        let mode = if sidebar_mode == SidebarMode::Chat { "chat" } else { "code" };
        let existing = session.clone();
        let prompt = format!("{}{}", item.context.as_deref().unwrap_or_default(), item.text.trim());
        let paths = item.attachments.clone();
        static SEND_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let serial = SEND_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let request_id = format!("iced-{stamp}-{serial}");
        if target == PermissionTarget::Main && self.state.chat_history_start.is_none() {
            self.state.chat_history_start = Some(self.state.chat_history_start());
        }
        self.state.pending_user_messages.push(PendingUserMessage::new(
            request_id.clone(), target, session.clone(), &prompt, &paths,
        ));
        let follow = if target == PermissionTarget::Main && (queue_index.is_none() || !self.state.chat_scrolled_away) {
            self.state.chat_scrolled_away = false;
            operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START)
        } else { Task::none() };
        let wire_id = request_id.clone();
        let send = Task::perform(
            async move {
                let (task_id, result) = tokio::task::spawn_blocking(move || {
                    let task_id = match existing {
                        Some(id) => id,
                        None => match client.create_session(Some(&ws), mode) {
                            Ok(id) => id,
                            Err(e) => return (String::new(), Err(format!("创建会话失败: {e:#}"))),
                        },
                    };
                    let result = if interject {
                        client.interject_with_attachments(&task_id, &prompt, &paths, &wire_id)
                            .map_err(|e| format!("插话失败: {e:#}"))
                    } else {
                        client.send_prompt_with_attachments(&task_id, &prompt, perm.as_deref(), &paths, generation.as_ref(), &wire_id)
                            .map_err(|e| format!("发送失败: {e:#}"))
                    };
                    (task_id, result)
                }).await.unwrap_or_else(|e| (String::new(), Err(e.to_string())));
                Message::ComposerSent { target, session, task_id, request_id, item, queue_index, result }
            },
            |message| message,
        );
        Task::batch([follow, send])
    }

    fn poll_main_chat(&self, task_id: String) -> Task<Message> {
        let Some(client) = self.state.client.clone() else { return Task::none(); };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let task = client.get_task(&task_id).ok();
                    let events = client.get_task_events(&task_id).ok();
                    (task_id, task, events)
                }).await.unwrap_or_default()
            },
            |(task_id, task, events)| Message::TaskPolled { task_id, task, events },
        )
    }

    fn poll_code_chat(&self, task_id: String) -> Task<Message> {
        let Some(client) = self.state.client.clone() else { return Task::none(); };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client.get_task_events(&task_id).ok().map(|events| (task_id, events))
                }).await.ok().flatten().unwrap_or_default()
            },
            |(task_id, events)| Message::CodeChatEventsLoaded { task_id, events },
        )
    }

    fn ensure_preview_catalog(&mut self) -> Task<Message> {
        let browsing = self.state.editor_overview
            || (self.state.right_open && self.state.inspector_tab == InspectorTab::Preview
                && self.state.open_preview_tabs.is_empty());
        if browsing && self.state.workspace_files_root.as_deref() != Some(self.state.active_workspace().as_str()) {
            self.update(Message::LoadWorkspaceFiles)
        } else {
            Task::none()
        }
    }

    fn fetch_preview_tab_doc(&self, path: String) -> Task<Message> {
        let (Some(client), Some(tid)) =
            (self.state.client.clone(), self.state.active_task_id.clone())
        else {
            let ws = self.state.active_workspace();
            let req_path = path.clone();
            return Task::perform(
                async move {
                    let p2 = req_path.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        let text = read_repo_file_text(&ws, &p2);
                        let bytes = text.len();
                        Ok(WorkspaceDoc {
                            path: p2,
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
                    .unwrap_or_else(|e| Err(format!("{e}")));
                    (req_path, res)
                },
                |(p, r)| Message::WorkspaceDocLoaded(p, r),
            );
        };
        let req_path = path.clone();
        Task::perform(
            async move {
                let p2 = req_path.clone();
                let res = tokio::task::spawn_blocking(move || {
                    client
                        .read_workspace_doc(&tid, &p2)
                        .map_err(|e| format!("{e:#}"))
                })
                .await
                .unwrap_or_else(|e| Err(format!("{e}")));
                (req_path, res)
            },
            |(p, r)| Message::WorkspaceDocLoaded(p, r),
        )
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
