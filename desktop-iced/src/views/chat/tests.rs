use super::changes_card::inline_changes_for_latest_turn;
use super::process_row::{TranscriptRow, process_summary, transcript_rows};
use crate::state::TranscriptBlock;

fn thought(seq: i64, reasoning: &str, text: &str) -> TranscriptBlock {
    TranscriptBlock::Assistant { seq, turn: 1, text: text.into(), reasoning: reasoning.into(), streaming: true, tool_progress: None, question: None }
}

fn tool(seq: i64, path: &str, status: &str) -> TranscriptBlock {
    let args = serde_json::json!({"path": path});
    let meta = crate::tool_format::classify_tool("io.read", &args, &serde_json::Value::Null, status, None);
    TranscriptBlock::Tool {
        seq, call_id: format!("call-{seq}"), name: "io.read".into(), meta, status: status.into(),
        full_args: args.to_string().into(), full_result: Default::default(),
        detail_seq: None, result_preview: String::new(),
    }
}

#[test]
fn folded_tool_summary_keeps_the_end_of_a_long_path() {
    let path = format!("desktop-iced/{}/final_marker.rs", "nested/".repeat(24));
    let summary = process_summary(&[tool(1, &path, "running")], true).0;
    assert!(summary.ends_with(&path), "{summary}");
}

#[test]
fn folded_row_tracks_current_tool_or_reasoning_and_keeps_answer_visible() {
    let mut blocks = vec![thought(1, "Earlier thought", ""), tool(2, "a.rs", "done"), tool(3, "latest.rs", "running")];
    assert!(process_summary(&blocks, true).0.contains("latest.rs"));
    blocks.push(thought(4, "First line\nCurrent thought", ""));
    assert_eq!(process_summary(&blocks, true), ("Current thought".into(), true));
    blocks.push(thought(5, "Final thought", "The final answer"));

    let collapsed = transcript_rows(&blocks, &Default::default(), false);
    assert!(matches!(collapsed[0], TranscriptRow::Process { key: 1, .. }));
    assert!(matches!(collapsed.last(), Some(TranscriptRow::Body(TranscriptBlock::Assistant { seq: 5, .. }))));
    assert_eq!(collapsed.len(), 4); // Header, two independent evidence slots, answer.
    let expanded = transcript_rows(&blocks, &[1].into(), false);
    assert!(expanded.iter().any(|row| matches!(row, TranscriptRow::Detail {
        block: TranscriptBlock::Assistant { seq: 5, .. }, show_body: false,
    })));
    assert_eq!(expanded.len(), collapsed.len() + blocks.len());
}

#[test]
fn intermediate_assistant_text_stays_visible_between_tool_runs() {
    let blocks = vec![
        thought(1, "", "我先确认模块入口"),
        tool(2, "a.rs", "done"),
        tool(3, "b.rs", "done"),
        thought(4, "", "已定位完成，开始修改"),
        tool(5, "c.rs", "running"),
    ];
    let rows = transcript_rows(&blocks, &Default::default(), true);
    // Opening progress message is visible directly as a Body row
    assert!(matches!(rows[0], TranscriptRow::Body(TranscriptBlock::Assistant { seq: 1, .. })));
    // Mid-turn progress message is ALSO visible as a Body row after the first folded tool group
    assert!(rows.iter().any(|r| matches!(r, TranscriptRow::Body(TranscriptBlock::Assistant { seq: 4, .. }))));
    // Final running tool chunk stays live
    assert!(rows.iter().any(|r| matches!(r, TranscriptRow::Process { key: 5, live: true, .. })));
}

#[test]
fn live_tool_progress_shows_even_when_assistant_has_opening_text_and_new_turn_clears_stale_plan() {
    use crate::kernel::{AgentEventItem, extract_latest_plan};
    let streaming_with_text = TranscriptBlock::Assistant {
        seq: 1,
        turn: 2,
        text: "我会把 Excel 界面改成中文".into(),
        reasoning: String::new(),
        streaming: true,
        tool_progress: Some("正在编写执行脚本… (12.4 KB)".into()),
        question: None,
    };
    assert_eq!(
        process_summary(&[streaming_with_text], true),
        ("正在编写执行脚本… (12.4 KB)".into(), true)
    );
    let events = vec![
        AgentEventItem {
            seq: 1,
            time: 0,
            event_type: "plan/updated".into(),
            data: serde_json::json!({"steps":[{"id":"a","title":"旧任务","status":"done"}]}),
        },
        AgentEventItem {
            seq: 2,
            time: 1,
            event_type: "turn/start".into(),
            data: serde_json::json!({"turn": 2}),
        },
    ];
    assert!(extract_latest_plan(&events).is_empty());
    assert_eq!(extract_latest_plan(&events[..1]).len(), 1);
}

#[test]
fn inline_changes_card_hides_previous_turn_edits_after_readonly_turn() {
    use crate::kernel::{FileChangeEntry, TurnChangeSummary};

    let user = |seq: i64, turn: usize| TranscriptBlock::User {
        seq,
        turn,
        text: format!("turn {turn}"),
        studio_badge: None,
        attachments: vec![],
        interjection: false,
    };
    let turn7_changes = TurnChangeSummary {
        turn: 7,
        files: vec![FileChangeEntry {
            path: "office/crates/ppt-iced/src/ui.rs".into(),
            added: 10,
            deleted: 2,
            reverted: false,
        }],
        undo_available: true,
    };
    // Same turn -> show inline card.
    assert_eq!(
        inline_changes_for_latest_turn(
            &[user(1, 7)],
            std::slice::from_ref(&turn7_changes),
            false,
        )
        .map(|c| c.turn),
        Some(7)
    );
    // Subsequent read-only turn 8 with no new changes -> must NOT re-pop turn 7 card!
    assert!(
        inline_changes_for_latest_turn(
            &[user(1, 7), user(2, 8)],
            std::slice::from_ref(&turn7_changes),
            false,
        )
        .is_none()
    );
    // Pending new user prompt -> hide previous card immediately.
    assert!(
        inline_changes_for_latest_turn(
            &[user(1, 7)],
            std::slice::from_ref(&turn7_changes),
            true,
        )
        .is_none()
    );
    // Once turn 8 records its own edit -> show turn 8 card.
    let turn8_changes = TurnChangeSummary {
        turn: 8,
        files: vec![FileChangeEntry {
            path: "desktop-iced/src/views/chat/transcript.rs".into(),
            added: 4,
            deleted: 1,
            reverted: false,
        }],
        undo_available: true,
    };
    assert_eq!(
        inline_changes_for_latest_turn(
            &[user(1, 7), user(2, 8)],
            &[turn7_changes, turn8_changes],
            false,
        )
        .map(|c| c.turn),
        Some(8)
    );
}

#[test]
fn turn_end_nested_reason_error_surfaces_in_transcript_and_marks_running_tools_error() {
    use crate::kernel::AgentEventItem;
    use crate::state::{TranscriptBlock, TranscriptCursor, extend_transcript};
    use serde_json::json;

    let build = |events: &[AgentEventItem]| {
        let mut blocks = Vec::new();
        let mut cursor = TranscriptCursor::default();
        extend_transcript(&mut blocks, &mut cursor, events);
        blocks
    };

    let events = vec![
        AgentEventItem {
            seq: 1,
            time: 1000,
            event_type: "user/message".into(),
            data: json!({"turn": 1, "content": "帮我检查一下服务"}),
        },
        AgentEventItem {
            seq: 2,
            time: 1001,
            event_type: "tool/call".into(),
            data: json!({"turn": 1, "callId": "c1", "name": "session_diagnostics", "arguments": "{}"}),
        },
        AgentEventItem {
            seq: 3,
            time: 7000,
            event_type: "turn/end".into(),
            data: json!({
                "turn": 1,
                "reason": {
                    "kind": "error",
                    "error": {
                        "message": "model request failed: HTTP 404 Not Found: model `bad-model` does not exist",
                        "code": "WORKER_FAILED"
                    }
                }
            }),
        },
    ];
    let blocks = build(&events);
    let err_block = blocks.iter().find_map(|b| match b {
        TranscriptBlock::TurnError { message, interrupted, .. } => Some((message.as_str(), *interrupted)),
        _ => None,
    });
    assert_eq!(
        err_block,
        Some((
            "model request failed: HTTP 404 Not Found: model `bad-model` does not exist",
            false
        ))
    );
    let tool_status = blocks.iter().find_map(|b| match b {
        TranscriptBlock::Tool { status, .. } => Some(status.as_str()),
        _ => None,
    });
    assert_eq!(tool_status, Some("error"));

    // Even if `reason.kind == "error"` has no message field, a fallback TurnError must still appear.
    let bare_fail = vec![AgentEventItem {
        seq: 1,
        time: 1000,
        event_type: "turn/end".into(),
        data: json!({"turn": 1, "reason": {"kind": "error"}}),
    }];
    let bare_blocks = build(&bare_fail);
    assert!(bare_blocks.iter().any(|b| matches!(
        b,
        TranscriptBlock::TurnError { interrupted: false, message, .. } if message.contains("本轮执行失败")
    )));
}
