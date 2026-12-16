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

#[test]
fn design_textbook_tools_promote_layer_name_and_note_to_top_level_summary() {
    let draw = classify_tool(
        "design__draw_structure",
        &json!({
            "path": "plaster_cube_textbook.qdesign",
            "layer_name": "结构辅助层",
            "note": "定视平线，两组平行棱分别向画外左右灭点收敛"
        }),
        &json!({
            "layer_name": "结构辅助层",
            "note": "定视平线，两组平行棱分别向画外左右灭点收敛"
        }),
        "done",
        Some(18),
    );
    assert_eq!(draw.title, "绘制了结构线");
    assert_eq!(
        draw.summary,
        "结构辅助层：定视平线，两组平行棱分别向画外左右灭点收敛"
    );

    let region = classify_tool(
        "design__paint_region",
        &json!({
            "path": "plaster_cube_textbook.qdesign",
            "layer_name": "正方体主体",
            "note": "两组排线相交 30°，压实前棱，保留右下方桌面反光"
        }),
        &json!({}),
        "done",
        Some(24),
    );
    assert_eq!(region.title, "铺绘了块面");
    assert_eq!(
        region.summary,
        "正方体主体：两组排线相交 30°，压实前棱，保留右下方桌面反光"
    );

    let step = classify_tool(
        "design__record_step",
        &json!({ "title": "03 三大面块面", "principle": "严格区分亮面、灰面与暗面反光" }),
        &json!({ "title": "03 三大面块面", "principle": "严格区分亮面、灰面与暗面反光" }),
        "done",
        Some(12),
    );
    assert_eq!(step.title, "记录了美术书步骤");
    assert_eq!(step.summary, "03 三大面块面 · 严格区分亮面、灰面与暗面反光");

    let analyze = classify_tool(
        "design__analyze_reference",
        &json!({ "image_path": "portrait_head_ref.jpg" }),
        &json!({
            "image_path": "portrait_head_ref.jpg",
            "plane_count": 38,
            "principal_axis": { "tilt_deg": -21.5 }
        }),
        "done",
        Some(16),
    );
    assert_eq!(analyze.title, "解构了参考图空间块面");
    assert_eq!(
        analyze.summary,
        "portrait_head_ref.jpg（提取 38 个几何块面，主轴倾角 -21.5°）"
    );

    let scene3d = classify_tool(
        "design__render_3d_scene",
        &json!({
            "path": "asaro_3d.qdesign",
            "style": "charcoal_planar",
            "note": "构建 3D 阿萨罗分面头骨与左上 45° 强侧光"
        }),
        &json!({ "style": "charcoal_planar", "faces": 680 }),
        "done",
        Some(42),
    );
    assert_eq!(scene3d.title, "3D 建模并转绘了画稿");
    assert_eq!(
        scene3d.summary,
        "炭笔切面：构建 3D 阿萨罗分面头骨与左上 45° 强侧光"
    );

    let mod3d = classify_tool(
        "design__model3d_modify",
        &json!({
            "path": "sculpt.qdesign",
            "target": "石膏主块",
            "note": "对称压深眼窝并执行 Catmull-Clark 细分"
        }),
        &json!({ "style": "clay_wireframe" }),
        "done",
        Some(18),
    );
    assert_eq!(mod3d.title, "雕刻/修改了 3D 网格");
    assert_eq!(mod3d.summary, "3D 白模：对称压深眼窝并执行 Catmull-Clark 细分");

    let exp_obj = classify_tool(
        "design__model3d_export_obj",
        &json!({ "path": "sculpt.qdesign" }),
        &json!({ "output_path": "sculpt.obj" }),
        "done",
        Some(6),
    );
    assert_eq!(exp_obj.title, "导出了标准 .obj 3D 模型");
    assert_eq!(exp_obj.summary, "sculpt.obj");
}
