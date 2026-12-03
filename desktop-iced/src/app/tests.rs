//! Unit tests for QuickAgentApp permissions, chat continuation, and queues.

use crate::QuickAgentApp;
use crate::kernel::*;
use crate::state::*;
use iced::Size;
use serde_json::json;
use std::sync::Arc;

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

#[cfg(test)]
mod architecture_guard_tests {
    use std::path::Path;

    fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn no_desktop_iced_source_exceeds_2000_lines() {
        const MAX_LINES: usize = 2000;
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        assert!(!files.is_empty(), "desktop-iced/src should contain Rust sources");

        let mut offenders = Vec::new();
        for path in files {
            let content = std::fs::read_to_string(&path).expect("read .rs source");
            let line_count = content.lines().count();
            if line_count >= MAX_LINES {
                let rel = path
                    .strip_prefix(&src_dir)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                offenders.push(format!("{rel}: {line_count} lines (limit < {MAX_LINES})"));
            }
        }
        offenders.sort();
        assert!(
            offenders.is_empty(),
            "desktop-iced source files must stay strictly under {MAX_LINES} lines:\n{}",
            offenders.join("\n")
        );
    }
}

