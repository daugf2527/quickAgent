use super::{AgentServiceState, Session, agent_service, business_tool, edit_targets::resolve_edits};
use super::super::tests::{TestWorkspace, init_task_row};
use crate::server::agent_service::PermissionMode;
use crate::tools::file_edit::display_path;
use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use tokio_util::sync::CancellationToken;

fn state(root: &Path, mode: PermissionMode) -> AgentServiceState {
    init_task_row(root, "task");
    let mut state = agent_service::tests::test_state(root, "127.0.0.1:1".parse().unwrap());
    state.permission_mode = mode;
    state
}

fn session<'a>(state: &'a AgentServiceState, cancel: &'a CancellationToken) -> Session<'a> {
    Session {
        agent_id: None, task_node_id: None, plugin: None,
        state, task: "task", model: "fake", turn: 1, cancel,
        ban_execution: false, scope: "main".into(), parent: None, input_budget: 100_000,
    }
}

fn entry(path: &Path, old: &str, new: &str) -> Value {
    json!({"path":path,"edits":[{"old_text":old,"new_text":new}]})
}

fn requests(root: &Path) -> Result<Vec<Value>> {
    let conn = agent_service::open_db(root)?;
    let mut statement = conn.prepare(
        "SELECT data FROM agent_task_events WHERE task_id='task' AND kind='approval/request' ORDER BY seq",
    )?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
}

async fn answer(root: &Path, call_id: &str, decision: &str) -> Result<Value> {
    loop {
        if let Some(event) = requests(root)?.into_iter().find(|r| r["call_id"] == call_id) {
            agent_service::open_db(root)?.execute(
                "INSERT INTO tool_approvals VALUES ('task',?1,?2)", [call_id, decision],
            )?;
            return Ok(event);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn full_access_executes_external_batch_rename_and_copy_without_project_undo() -> Result<()> {
    let main = TestWorkspace::new("edit-main");
    let other = TestWorkspace::new("edit-other");
    let root = other.path().canonicalize()?;
    let state = state(main.path(), PermissionMode::FullAccess);
    let cancel = CancellationToken::new();
    let s = session(&state, &cancel);
    fs::write(root.join("a.txt"), "old")?;
    fs::write(root.join("b.txt"), "old")?;
    fs::write(main.path().join("a.txt"), "untouched")?;
    // A real local write also initializes the undo tables.
    business_tool(&s, "node", "write_file", json!({"path":"local.txt","content":"local"}), "local").await?;
    let count = || agent_service::open_db(main.path()).unwrap().query_row(
        "SELECT count(*) FROM agent_file_changes WHERE task_id='task'", [], |row| row.get::<_, i64>(0),
    ).unwrap();
    let local = count();
    assert!(local > 0);
    tokio::time::timeout(Duration::from_secs(10), async {
        let batch = json!({"atomic":true,"files":[
            entry(&root.join("a.txt"), "old", "new"), entry(&root.join("b.txt"), "old", "second")
        ]});
        let result = business_tool(&s, "node", "apply_edits", batch, "batch").await?;
        assert_eq!(result["changed"], 2, "{result}");
        let rename = json!({"workspace_root":root,"path":"a.txt","to":r"nested\new.txt"});
        business_tool(&s, "node", "rename_path", rename, "rename").await?;
        let copy = json!({"from":"local.txt","to":root.join("copy.txt")});
        business_tool(&s, "node", "copy_path", copy, "copy").await?;
        Ok::<_, anyhow::Error>(())
    }).await??;
    assert_eq!(fs::read_to_string(root.join("nested/new.txt"))?, "new");
    assert_eq!(fs::read_to_string(root.join("b.txt"))?, "second");
    assert_eq!(fs::read_to_string(root.join("copy.txt"))?, "local");
    assert_eq!(fs::read_to_string(main.path().join("a.txt"))?, "untouched");
    assert_eq!(count(), local);
    assert!(requests(main.path())?.is_empty());
    Ok(())
}

#[tokio::test]
async fn approval_shows_resolved_batch_once_and_checks_both_rename_endpoints() -> Result<()> {
    for mode in [PermissionMode::Ask, PermissionMode::WorkspaceWrite] {
        let main = TestWorkspace::new("approval-main");
        let other = TestWorkspace::new("approval-other");
        let root = other.path().canonicalize()?;
        let state = state(main.path(), mode);
        let cancel = CancellationToken::new();
        let s = session(&state, &cancel);
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        let dest = root.join("sub/new.txt");
        fs::write(&a, "old")?;
        fs::write(&b, "old")?;
        let batch = json!({"workspace_root":root,"atomic":true,"files":[
            entry(Path::new("a.txt"), "old", "step"), entry(&b, "old", "done"),
            entry(Path::new("./a.txt"), "step", "done")
        ]});
        tokio::time::timeout(Duration::from_secs(10), async {
            let (result, card) = tokio::join!(
                business_tool(&s, "node", "apply_edits", batch, "edit"),
                answer(main.path(), "edit", "once"),
            );
            let card = card?;
            assert_eq!(card["outside_paths"], json!([display_path(&a), display_path(&b)]));
            assert_eq!(card["outside_write"], true);
            assert_eq!(result?["changed"], 2);
            assert_eq!(fs::read_to_string(&a)?, "done");
            assert_eq!(fs::read_to_string(&b)?, "done");
            let rename = json!({"path":a,"to":dest});
            let (denied, card) = tokio::join!(
                business_tool(&s, "node", "rename_path", rename.clone(), "denied"),
                answer(main.path(), "denied", "deny"),
            );
            assert_eq!(card?["outside_paths"], json!([display_path(&a), display_path(&dest)]));
            assert!(denied.unwrap_err().to_string().contains("USER_DENIED"));
            assert!(a.exists() && !dest.exists());
            let (allowed, card) = tokio::join!(
                business_tool(&s, "node", "rename_path", rename, "allowed"),
                answer(main.path(), "allowed", "session"),
            );
            card?;
            allowed?;
            Ok::<_, anyhow::Error>(())
        }).await??;
        assert_eq!(requests(main.path())?.len(), 3);
        assert_eq!(fs::read_to_string(dest)?, "done");
        assert_eq!(crate::tools::tool_approvals::approved_writable_roots(main.path(), "task")?, vec![root]);
    }
    Ok(())
}

#[tokio::test]
async fn explicit_execution_root_is_not_a_grant_for_unlisted_siblings() -> Result<()> {
    let main = TestWorkspace::new("narrow-main");
    let other = TestWorkspace::new("narrow-other");
    let root = other.path().canonicalize()?;
    let state = state(main.path(), PermissionMode::Ask);
    let cancel = CancellationToken::new();
    let s = session(&state, &cancel);
    for dir in ["one", "two"] {
        fs::create_dir(root.join(dir))?;
        fs::write(root.join(dir).join("a.txt"), "old")?;
    }
    let first = json!({"workspace_root":root,"files":[entry(Path::new("one/a.txt"), "old", "new")]});
    let second = json!({"workspace_root":root,"path":"one/a.txt","to":"two/b.txt"});
    tokio::time::timeout(Duration::from_secs(10), async {
        let (result, card) = tokio::join!(
            business_tool(&s, "node", "apply_edits", first, "first"),
            answer(main.path(), "first", "session"),
        );
        card?;
        assert_eq!(result?["changed"], 1);
        assert_eq!(crate::tools::tool_approvals::approved_writable_roots(main.path(), "task")?,
            vec![root.join("one")]);
        let (result, card) = tokio::join!(
            business_tool(&s, "node", "rename_path", second, "second"),
            answer(main.path(), "second", "deny"),
        );
        assert_eq!(card?["outside_paths"].as_array().unwrap().len(), 2);
        assert!(result.unwrap_err().to_string().contains("USER_DENIED"));
        Ok::<_, anyhow::Error>(())
    }).await??;
    assert_eq!(fs::read_to_string(root.join("one/a.txt"))?, "new");
    assert!(!root.join("two/b.txt").exists());
    Ok(())
}

#[tokio::test]
async fn copy_source_read_approval_does_not_authorize_external_destination() -> Result<()> {
    let main = TestWorkspace::new("copy-main");
    let other = TestWorkspace::new("copy-other");
    let root = other.path().canonicalize()?;
    let state = state(main.path(), PermissionMode::Ask);
    let cancel = CancellationToken::new();
    let s = session(&state, &cancel);
    let args = json!({"workspace_root":root,"from":"source.txt","to":"copy.txt"});
    fs::write(root.join("source.txt"), "text")?;
    tokio::time::timeout(Duration::from_secs(10), async {
        let (result, read, write) = tokio::join!(
            business_tool(&s, "node", "copy_path", args, "copy"),
            answer(main.path(), "copy:source", "once"),
            answer(main.path(), "copy", "deny"),
        );
        assert_eq!(read?["outside_paths"], json!([display_path(&root.join("source.txt"))]));
        assert_eq!(write?["outside_paths"], json!([display_path(&root.join("copy.txt"))]));
        assert!(result.unwrap_err().to_string().contains("USER_DENIED"));
        Ok::<_, anyhow::Error>(())
    }).await??;
    assert!(!root.join("copy.txt").exists());
    Ok(())
}

#[tokio::test]
async fn restricted_sessions_cannot_remap_external_edits() -> Result<()> {
    let main = TestWorkspace::new("restricted-main");
    let other = TestWorkspace::new("restricted-other");
    fs::write(other.path().join("a"), "old")?;
    for mode in [PermissionMode::ReadOnly, PermissionMode::FullAccess] {
        let state = state(main.path(), mode);
        let cancel = CancellationToken::new();
        let mut s = session(&state, &cancel);
        s.ban_execution = mode == PermissionMode::FullAccess;
        let args = json!({"workspace_root":other.path(),"path":"a","to":"b"});
        assert!(business_tool(&s, "node", "rename_path", args.clone(), "restricted").await.is_err());
        s.ban_execution = false;
        s.plugin = Some("plugin".into());
        assert!(business_tool(&s, "node", "rename_path", args, "plugin").await.is_err());
    }
    assert!(requests(main.path())?.is_empty());
    assert_eq!(fs::read_to_string(other.path().join("a"))?, "old");
    Ok(())
}

#[test]
fn mixed_broad_traversal_and_protected_edit_targets_fail_closed() -> Result<()> {
    let main = TestWorkspace::new("reject-main");
    let other = TestWorkspace::new("reject-other");
    let third = TestWorkspace::new("reject-third");
    let root = main.path().canonicalize()?;
    let outside = other.path().canonicalize()?;
    for target in [root.join("local"), third.path().join("elsewhere")] {
        let mut args = json!({"files":[{"path":outside.join("a")},{"path":target}]});
        let err = resolve_edits(&root, "apply_edits", &mut args).err().unwrap();
        assert!(err.to_string().contains("split"), "{err}");
    }
    for target in ["../b", r"..\b", r".GiT\config", ".codex-workspace-mcp/state", ".env"] {
        let mut args = json!({"workspace_root":outside,"path":"a","to":target});
        assert!(resolve_edits(&root, "rename_path", &mut args).is_err(), "{target}");
    }
    let mut wrong = json!({"workspace_root":outside,"path":"a","to":third.path().join("b")});
    assert!(resolve_edits(&root, "rename_path", &mut wrong).is_err());
    let mut broad = json!({"workspace_root":std::env::temp_dir(),"path":outside.join("a")});
    assert!(resolve_edits(&root, "write_file", &mut broad).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn edit_targets_reject_dangling_links_and_recheck_sibling_redirection() -> Result<()> {
    use std::os::unix::fs::symlink;
    let main = TestWorkspace::new("link-main");
    let other = TestWorkspace::new("link-other");
    let root = main.path().canonicalize()?;
    let outside = other.path().canonicalize()?;
    symlink(&outside, root.join("escape"))?;
    symlink(outside.join("absent"), outside.join("dangling"))?;
    let mut escape = json!({"files":[{"path":"escape/a"}]});
    assert!(resolve_edits(&root, "apply_edits", &mut escape).is_err());
    let mut dangling = json!({"workspace_root":outside,"path":"a","to":"dangling/b"});
    assert!(resolve_edits(&root, "rename_path", &mut dangling).is_err());
    fs::write(outside.join("sibling"), "untouched")?;
    let mut args = json!({"workspace_root":outside,"files":[{"path":"a"}]});
    let edit = resolve_edits(&root, "apply_edits", &mut args)?.unwrap();
    symlink(outside.join("sibling"), outside.join("a"))?;
    assert!(edit.verify(&outside, &args).is_err());
    Ok(())
}
