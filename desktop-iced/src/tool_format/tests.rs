use super::*;
use serde_json::json;

#[test]
fn classify_tool_matches_react_categories_and_summaries() {
    let meta = classify_tool(
        "plan_update",
        &json!({"id": "s2", "status": "done", "note": "监听已生效"}),
        &json!({"ok": true}),
        "done",
        Some(42),
    );
    assert_eq!(meta.icon, ToolIcon::Task);
    assert_eq!(meta.title, "更新了任务进度");
    assert!(meta.summary.contains("s2"));
    assert!(meta.summary.contains("完成"));
    assert_eq!(meta.duration_label.as_deref(), Some("42 ms"));

    let ssh = classify_tool(
        "ssh__exec",
        &json!({"server": "201", "command": "systemctl status rag"}),
        &json!({"exit_code": 0, "stdout": "active"}),
        "done",
        Some(1450),
    );
    assert_eq!(ssh.icon, ToolIcon::Ssh);
    assert_eq!(ssh.title, "远程 SSH 执行");
    assert_eq!(ssh.shell_badge, Some(("退出码 0".into(), false)));
    assert_eq!(ssh.duration_label.as_deref(), Some("1.4 s"));

    let stdin_poll = classify_tool(
        "write_stdin",
        &json!({"session_id": "shell_a1b2c3d4e5f6"}),
        &json!({"exit_code": 0}),
        "done",
        None,
    );
    assert_eq!(stdin_poll.title, "读取了命令输出");
    assert!(stdin_poll.summary.contains("shell_a1b2c3"));
}

#[test]
fn format_tool_result_detects_terminal_search_folder_and_diff() {
    let term = format_tool_result(
        "exec_command",
        &json!({"cmd": "cargo test", "workdir": "/app"}),
        &json!({"exit_code": 0, "stdout": "ok 19 passed", "stderr": ""}),
        "",
    );
    assert!(matches!(
        term,
        FormattedResult::Terminal {
            exit_code: Some(0),
            ..
        }
    ));

    let search = format_tool_result(
        "search_text",
        &json!({"query": "ToolIcon"}),
        &json!({"matches": [{"path": "src/icons.rs", "line": 42, "preview": "pub enum ToolIcon"}]}),
        "",
    );
    assert!(matches!(search, FormattedResult::SearchGroups { total: 1, .. }));

    let folder = format_tool_result(
        "list_dir",
        &json!({"path": "src"}),
        &json!({"entries": [{"path": "src/views/", "kind": "dir"}, {"path": "src/main.rs", "kind": "file", "size_bytes": 2048}]}),
        "",
    );
    assert!(matches!(folder, FormattedResult::FolderEntries { .. }));

    let diff = format_tool_result(
        "replace_range",
        &json!({"path": "src/main.rs", "expected_old_text": "let a = 1;", "replacement": "let a = 2;"}),
        &json!({"changed": true}),
        "",
    );
    assert!(matches!(diff, FormattedResult::Diff { .. }));
    assert!(has_expandable_detail(&diff));

    let empty_term = format_tool_result(
        "exec_command",
        &json!({"cmd": "true"}),
        &json!({"exit_code": 0, "stdout": "", "stderr": ""}),
        "",
    );
    assert!(!has_expandable_detail(&empty_term));

    let trivial_ack = format_tool_result(
        "plan_update",
        &json!({"id": "s1", "status": "done"}),
        &json!({"ok": true}),
        "",
    );
    assert!(!has_expandable_detail(&trivial_ack));
}

#[test]
fn ask_user_needs_user_is_not_classified_as_error() {
    let meta = classify_tool(
        "ask_user",
        &json!({"question": "请确认缩放比例？"}),
        &json!({"code": "NEEDS_USER", "question": "请确认缩放比例？", "message": "请确认缩放比例？"}),
        "done",
        Some(12),
    );
    assert_eq!(meta.title, "向你提问");
    assert_eq!(meta.summary, "请确认缩放比例？");
    assert_eq!(meta.shell_badge, Some(("等待回复".into(), false)));

    let invalid = classify_tool(
        "ask_user",
        &json!({"question": ""}),
        &json!({"error": "ask_user requires a non-empty question"}),
        "error",
        Some(5),
    );
    assert_eq!(invalid.shell_badge, Some(("失败".into(), true)));
}
