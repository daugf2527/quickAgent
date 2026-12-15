//! Rebind an idle code session. The immediate transaction is also the admission
//! boundary for resume, so no new turn can see a partially switched session.
use super::{agent_service, has_table};
use crate::tools::file_edit::{display_path, strip_verbatim_prefix};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;
use std::path::{Path, PathBuf};

fn registered(tx: &Transaction<'_>, requested: &str) -> Result<PathBuf> {
    // Compare exactly the paths exposed by read_projects. Never accept a
    // different directory just because a registered symlink now points to it.
    let mut stmt = tx.prepare("SELECT path FROM agent_projects")?;
    for row in stmt.query_map([], |row| row.get::<_, String>(0))? {
        let path = strip_verbatim_prefix(Path::new(&row?));
        if display_path(&path) != requested { continue; }
        let canonical = strip_verbatim_prefix(&path.canonicalize().context("项目目录不存在")?);
        ensure!(path.is_absolute() && canonical == path && canonical.is_dir(), "项目目录已变化，请重新添加");
        return Ok(canonical);
    }
    anyhow::bail!("请先添加目标项目")
}

pub(super) fn apply(
    tx: &Transaction<'_>, root: &Path, task: &str, expected: &str, target: &str,
) -> Result<()> {
    let current: Option<String> = tx.query_row(
        "SELECT m.workspace FROM agent_session_meta m JOIN agent_tasks t ON t.id=m.task_id
         WHERE t.id=?1 AND t.parent_task_id IS NULL AND m.kind='code' AND m.watched_task_id IS NULL
           AND NOT EXISTS(SELECT 1 FROM plugin_sessions WHERE task_id=t.id)
           AND t.status IN ('draft','completed','failed','cancelled','max_steps','interrupted')",
        [task], |row| row.get(0),
    ).optional()?.context("仅支持切换已停止的普通代码会话")?;
    let old = strip_verbatim_prefix(current.as_deref().map(Path::new).unwrap_or(root));
    ensure!(display_path(&old) == expected, "会话项目已变化，请刷新后重试");
    let new = registered(tx, target)?;
    if old == new { return Ok(()); }
    let busy: bool = tx.query_row(
        "WITH RECURSIVE family(id) AS (
            SELECT ?1 UNION SELECT t.id FROM agent_tasks t JOIN family f ON t.parent_task_id=f.id
            UNION SELECT m.task_id FROM agent_session_meta m JOIN family f ON m.watched_task_id=f.id
         ) SELECT EXISTS(SELECT 1 FROM agent_tasks WHERE id IN family AND status IN ('running','cancelling','queued'))
             OR EXISTS(SELECT 1 FROM agent_shell_change_intervals WHERE task_id IN family)",
        [task], |row| row.get(0),
    )?;
    ensure!(!busy && !crate::tools::tool_approvals::awaiting(tx, task), "请先停止会话、子任务和后台命令");

    // Pin the live per-turn projection, including pre-ledger databases. The
    // append-only ledger may contain older incarnations of a rewound turn.
    tx.execute(
        "INSERT INTO agent_change_turns(task_id,turn,workspace)
         SELECT DISTINCT task_id,turn,?2 FROM agent_file_changes WHERE task_id=?1
         ON CONFLICT(task_id,turn) DO UPDATE SET workspace=excluded.workspace
         WHERE agent_change_turns.workspace IS NULL",
        params![task, display_path(&old)],
    )?;
    if has_table(tx, "tool_approval_grants")? {
        tx.execute(
            "DELETE FROM tool_approval_grants WHERE scope=?1 OR scope='shell:'||?1
             OR ((scope LIKE 'outside-read:%' OR scope LIKE 'outside-write:%')
                 AND substr(scope,-length(?1)-1)=':'||?1)",
            [format!("task:{task}")],
        )?;
    }
    // An observer's notes and context belong to the former project. Do not
    // let the daemon reattach that observer to the new repository.
    if has_table(tx, "blueprint_observer_links")? {
        tx.execute("DELETE FROM blueprint_observer_links WHERE watched_task_id=?1", [task])?;
    }
    tx.execute("UPDATE agent_session_meta SET watched_task_id=NULL WHERE watched_task_id=?1 AND kind='observer'", [task])?;
    tx.execute("UPDATE agent_session_meta SET workspace=?2,previous_workspace=?3 WHERE task_id=?1",
        params![task, target, expected])?;
    agent_service::append_event_tx(tx, task, "workspace/switched",
        &json!({"from":expected,"workspace":target}), None)?;
    tx.execute("UPDATE agent_tasks SET updated_at=MAX(updated_at+1,?2) WHERE id=?1",
        params![task, agent_service::now()])?;
    Ok(())
}

/// Remains authoritative even after compaction or rewinding past the switch.
/// Paths are data, not project instructions. Do not replay old project rules.
pub(crate) fn prompt(root: &Path, task: &str) -> Result<Option<String>> {
    let conn = agent_service::open_db(root)?;
    let pair = conn.query_row(
        "SELECT previous_workspace,workspace FROM agent_session_meta
         WHERE task_id=?1 AND previous_workspace IS NOT NULL AND workspace IS NOT NULL",
        [task], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    ).optional()?;
    Ok(pair.map(|(old, new)| format!(
        "\n\n[Workspace switched: {}]\nRelative paths now use the current project. Prior project rules, file references and tool results are historical. Check the current AGENTS.md before editing; do not reuse old file baselines.",
        json!({"previous":old,"current":new})
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::session_browser::task_workspace;
    use crate::tools::workspace_changes::{summary, undo};
    use std::fs;

    fn init() -> Result<(tempfile::TempDir, String, String)> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let db = agent_service::open_db(root)?;
        let register = |name: &str| -> Result<String> {
            let path = root.join(name);
            fs::create_dir(&path)?;
            let path = display_path(&path.canonicalize()?);
            db.execute("INSERT INTO agent_projects(path,title) VALUES (?1,?2)", params![path,name])?;
            Ok(path)
        };
        let a = register("甲")?;
        let b = register("other project")?;
        db.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at)
                    VALUES ('t','hello','fake','completed',0,0)", [])?;
        db.execute("INSERT INTO agent_session_meta(task_id,workspace,title,pinned) VALUES ('t',?1,'keep',1)", [&a])?;
        Ok((dir, a, b))
    }

    fn switch(root: &Path, expected: &str, target: &str) -> Result<()> {
        let mut db = agent_service::open_db(root)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        apply(&tx, root, "t", expected, target)?;
        tx.commit()?;
        Ok(())
    }

    #[test]
    fn switch_preserves_turn_roots_across_round_trips_and_resets_grants() -> Result<()> {
        let (dir, a, b) = init()?;
        let root = dir.path();
        let db = agent_service::open_db(root)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS tool_approval_grants(scope TEXT PRIMARY KEY);
            INSERT INTO tool_approval_grants VALUES ('task:t'),('shell:task:t'),('outside-write:dir:other:task:t'),
                ('outside-read:dir:other:task:t'),('task:other'),('project:old');")?;
        let record = |project: &str, turn: usize, old: &[u8]| -> Result<()> {
            fs::write(Path::new(project).join("same.txt"), b"new")?;
            db.execute("INSERT INTO agent_file_changes(task_id,turn,path,before_exists,before_bytes,
                after_exists,after_bytes,added,deleted,binary,coarse,unavailable)
                VALUES ('t',?1,'same.txt',1,?2,1,?3,1,1,0,0,0)", params![turn,old,b"new".as_slice()])?;
            Ok(())
        };
        record(&a, 1, b"first")?;
        assert!(prompt(root,"t")?.is_none());
        switch(root, &a, &b)?;
        assert_eq!(task_workspace(root, "t")?, Path::new(&b));
        assert!(prompt(root,"t")?.unwrap().contains("other project"));
        assert_eq!(db.query_row("SELECT COUNT(*) FROM tool_approval_grants", [], |r| r.get::<_,i64>(0))?, 2);
        record(&b, 2, b"second")?;
        switch(root, &b, &a)?;
        assert_eq!(summary(root,"t",1)?["workspace"], a);
        assert_eq!(summary(root,"t",2)?["workspace"], b);
        undo(root,"t",2)?;
        assert_eq!(fs::read(Path::new(&b).join("same.txt"))?, b"second");
        assert_eq!(fs::read(Path::new(&a).join("same.txt"))?, b"new");
        undo(root,"t",1)?;
        assert_eq!(fs::read(Path::new(&a).join("same.txt"))?, b"first");
        let preserved: bool = db.query_row("SELECT pinned AND title='keep' FROM agent_session_meta WHERE task_id='t'", [], |r| r.get(0))?;
        assert!(preserved);
        Ok(())
    }

    #[test]
    fn switch_rejects_busy_special_stale_or_unregistered_without_side_effects() -> Result<()> {
        let (dir,a,b) = init()?;
        let root = dir.path();
        let db = agent_service::open_db(root)?;
        assert!(switch(root, &b, &b).is_err());
        assert!(switch(root, &a, &display_path(&std::env::temp_dir())).is_err());
        db.execute("UPDATE agent_tasks SET status='running'", [])?;
        assert!(switch(root, &a, &b).is_err());
        db.execute("UPDATE agent_tasks SET status='completed'", [])?;
        db.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at,parent_task_id)
                    VALUES ('child','','fake','running',0,0,'t')", [])?;
        assert!(switch(root, &a, &b).is_err());
        db.execute("UPDATE agent_tasks SET status='completed'", [])?;
        db.execute("UPDATE agent_session_meta SET kind='observer'", [])?;
        assert!(switch(root, &a, &b).is_err());
        assert!(prompt(root,"t")?.is_none());
        assert_eq!(task_workspace(root, "t")?, Path::new(&a));
        Ok(())
    }
}
