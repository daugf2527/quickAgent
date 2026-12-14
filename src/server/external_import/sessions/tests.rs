use super::*;

#[test]
fn rotated_fork_repairs_only_matching_imports() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let logs = home.join(".codex/sessions");
    fs::create_dir_all(&logs).unwrap();
    let msg = |role: &str, text: &str| {
        format!(
            "{}\n",
            json!({"type":"response_item","payload":{"type":"message","role":role,"content":text}})
        )
    };
    let meta = |id: &str, parent: &str, base: &str, end: usize| {
        format!(
            "{}\n",
            json!({"type":"session_meta","payload":{"id":id,"cwd":home,"forked_from_id":parent,"history_base":{"thread_id":base,"end_byte_offset":end}}})
        )
    };
    let prefix = meta("root", "", "", 0) + msg("user", "before").as_str();
    fs::write(
        logs.join("root.jsonl"),
        prefix.clone() + msg("assistant", "excluded").as_str(),
    )
    .unwrap();
    let fork = meta("fork", "root", "root", prefix.len()) + msg("user", "new").as_str();
    fs::write(logs.join("fork.jsonl"), &fork).unwrap();
    fs::write(
        logs.join("fork_next.jsonl"),
        meta("fork", "root", "fork", fork.len()) + msg("assistant", "reply").as_str(),
    )
    .unwrap();
    let mut b = ParsedSourceBundle::default();
    scan(ImportSourceId::Codex, home, &mut b, &[]);
    assert_eq!(b.sessions.len(), 2);
    let s = b.sessions.iter().find(|s| s.messages.len() == 3).unwrap();
    assert_eq!(
        s.messages.iter().map(|m| m.2.as_str()).collect::<Vec<_>>(),
        ["before", "new", "reply"]
    );
    let mut db = crate::server::agent_service::open_db(home).unwrap();
    let tx = db.transaction().unwrap();
    let mut old = s.clone();
    old.messages = vec![s.messages[1].clone()];
    insert(&tx, &old).unwrap();
    assert!(repair::eligible(&tx, s).unwrap());
    tx.execute(
        "UPDATE agent_tasks SET status='running' WHERE id=?1",
        [&s.task],
    )
    .unwrap();
    assert_eq!(insert(&tx, s).unwrap(), 0);
    tx.execute(
        "UPDATE agent_tasks SET status='completed' WHERE id=?1",
        [&s.task],
    )
    .unwrap();
    assert_eq!(insert(&tx, s).unwrap(), 1);
    assert_eq!(insert(&tx, s).unwrap(), 0);
}

#[test]
fn indexed_worktree_session_uses_latest_title_and_verified_root() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let root = home.join("repo");
    let other = home.join("linked");
    let admin = root.join(".git/worktrees/linked");
    let logs = home.join(".codex/sessions");
    for path in [&admin, &other, &logs] {
        fs::create_dir_all(path).unwrap();
    }
    fs::write(
        other.join(".git"),
        "gitdir: ../repo/.git/worktrees/linked\n",
    )
    .unwrap();
    fs::write(admin.join("commondir"), "../..\n").unwrap();
    fs::write(admin.join("gitdir"), "../../../../linked/.git\n").unwrap();
    fs::write(
        home.join(".codex/session_index.jsonl"),
        r#"{"id":"a","thread_name":"old"}
{"id":"a","thread_name":"Updated (2)"}"#,
    )
    .unwrap();
    fs::write(
        logs.join("a.jsonl"),
        format!(
            "{}\n{}",
            json!({"type":"session_meta","payload":{"id":"a","cwd":other}}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"input"}})
        ),
    )
    .unwrap();
    let mut bundle = ParsedSourceBundle::default();
    scan(ImportSourceId::Codex, &home, &mut bundle, &[]);
    let info = &bundle.sessions[0].info;
    assert_eq!(info.workspace, normalize_slashes(&root));
    assert_eq!(info.title.as_deref(), Some("Updated (2)"));
    fs::write(admin.join("gitdir"), "wrong").unwrap();
    assert_eq!(main_checkout(&other), None);
}

#[test]
fn imports_text_once_with_project_and_no_preview_body() {
    for source in [ImportSourceId::Codex, ImportSourceId::ClaudeCode] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let codex = source == ImportSourceId::Codex;
        let folder = home.join(if codex {
            ".codex/sessions/2026/01/01"
        } else {
            ".claude/projects/sample"
        });
        fs::create_dir_all(&folder).unwrap();
        let lines = if codex {
            vec![
                json!({"type":"session_meta","payload":{"id":"a","cwd":home}}),
                json!({"type":"event_msg","payload":{"type":"user_message","message":"private input"}}),
                json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"private input"}]}}),
                json!({"type":"event_msg","payload":{"type":"agent_message","message":"reply"}}),
            ]
        } else {
            vec![
                json!({"sessionId":"a","cwd":home,"message":{"role":"user","content":"private input"}}),
                json!({"message":{"role":"user","content":[{"type":"tool_result","content":"ignore"}]}}),
                json!({"message":{"role":"assistant","content":[{"type":"text","text":"reply"}]}}),
            ]
        };
        let path = folder.join("a.jsonl");
        fs::write(
            &path,
            lines
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        let cfg = home.join("config");
        fs::create_dir_all(&cfg).unwrap();
        let view = preview_source_at(source, home, home, &cfg, None);
        assert_eq!(view.sessions[0].count, 2);
        assert!(
            !serde_json::to_string(&view)
                .unwrap()
                .contains("private input")
        );
        let selection = ImportSelection {
            session_ids: vec![view.sessions[0].id.clone()],
            ..Default::default()
        };
        let mut bundle = parsers::parse_source(source, home, &cfg);
        scan(source, home, &mut bundle, &selection.session_ids);
        for n in [1, 0] {
            let (r, _) = apply::apply_bundle(
                source,
                &bundle,
                &selection,
                home,
                &cfg,
                &cfg.join("mcp.json"),
            )
            .unwrap();
            assert_eq!(r.sessions_imported, n);
            assert_eq!(r.projects_imported, n);
        }
        let db = crate::server::agent_service::open_db(home).unwrap();
        let count:i64=db.query_row("SELECT count(*) FROM agent_task_events e JOIN agent_tasks t ON e.task_id=t.id JOIN agent_session_meta m ON m.task_id=t.id JOIN agent_projects p ON m.workspace=p.path WHERE t.event_high_water=2 AND json_extract(e.data,'$.turn')=1",[],|r|r.get(0)).unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            preview_source_at(source, home, home, &cfg, None).sessions[0].conflict,
            ConflictStatus::Exists
        );
    }
}

#[test]
fn windows_session_paths() {
    assert_eq!(project_key(r"\\?\C:\Work\App"), project_key("C:/Work/App"));
    assert_eq!(project_key(r"C:\Work\App"), project_key("C:/Work/App"));
}
