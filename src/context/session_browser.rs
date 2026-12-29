//! Durable sidebar state. Removing a project never removes its directory or chats.
use crate::server::agent_service::{self, AgentServiceState};
use anyhow::{Context, Result, ensure};
use chrono::{Local, NaiveDate, TimeZone};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path as FsPath, PathBuf};

pub(crate) mod workspace_switch;

pub fn schema(conn: &Connection, root: &FsPath) -> Result<()> {
    schema_with_default_project(conn, root, !std::env::args().any(|arg| arg == "--desktop-agent"))
}

fn schema_with_default_project(conn: &Connection, root: &FsPath, default_project: bool) -> Result<()> {
    let fresh = !conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='agent_projects')",
        [],
        |r| r.get::<_, bool>(0),
    )?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS agent_projects(path TEXT PRIMARY KEY,title TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS agent_session_meta(task_id TEXT PRIMARY KEY,title TEXT,pinned INTEGER NOT NULL DEFAULT 0,archived INTEGER NOT NULL DEFAULT 0,workspace TEXT);")?;
    crate::context::database::add_column(conn, "agent_session_meta", "kind", "TEXT NOT NULL DEFAULT 'code'")?;
    crate::context::database::add_column(conn, "agent_session_meta", "watched_task_id", "TEXT")?;
    crate::context::database::add_column(conn, "agent_session_meta", "previous_workspace", "TEXT")?;
    if fresh && default_project {
        conn.execute(
            "INSERT OR IGNORE INTO agent_projects(path,title) VALUES (?1,?2)",
            params![
                root.to_string_lossy(),
                root.file_name().unwrap_or_default().to_string_lossy()
            ],
        )?;
    }
    if !default_project {
        // Migrate the old desktop default only when no code sessions depend on it.
        // Remember the migration so an explicitly added folder stays registered.
        conn.execute_batch("CREATE TABLE IF NOT EXISTS agent_sidebar_migrations(name TEXT PRIMARY KEY);")?;
        let done: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM agent_sidebar_migrations WHERE name='desktop-default-project')", [], |r| r.get(0))?;
        if !done {
            conn.execute("DELETE FROM agent_projects WHERE path=?1 AND title=?2 AND NOT EXISTS (SELECT 1 FROM agent_tasks t LEFT JOIN agent_session_meta m ON m.task_id=t.id WHERE COALESCE(m.kind,'code')='code' AND (m.workspace IS NULL OR m.workspace=?1))", params![root.to_string_lossy(), root.file_name().unwrap_or_default().to_string_lossy()])?;
            conn.execute("INSERT OR IGNORE INTO agent_sidebar_migrations(name) VALUES ('desktop-default-project')", [])?;
        }
    }
    Ok(())
}

pub(crate) fn normalize_app_slot(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "word" => Some("word"),
        "excel" => Some("excel"),
        "ppt" => Some("ppt"),
        "pdf" => Some("pdf"),
        "markdown" => Some("markdown"),
        "db" | "database" => Some("database"),
        "design" => Some("design"),
        "medical" => Some("medical"),
        "nes" => Some("nes"),
        "studio3d" | "3d" => Some("studio3d"),
        _ => None,
    }
}

pub(crate) fn slot_id_for_tool(name: &str) -> Option<&'static str> {
    let prefix = name.split_once("__")?.0;
    normalize_app_slot(prefix)
}

pub(crate) fn record_auto_app_tag(root: &FsPath, task_id: &str, slot_id: &str, added_by: &str) -> Result<()> {
    let Some(slot) = normalize_app_slot(slot_id) else {
        return Ok(());
    };
    let conn = agent_service::open_db(root)?;
    conn.execute(
        "INSERT INTO agent_session_apps(task_id,slot_id,source,added_by,added_at,removed_at)
         VALUES (?1,?2,'auto',?3,?4,NULL)
         ON CONFLICT(task_id,slot_id) DO NOTHING",
        params![task_id, slot, added_by, agent_service::now()],
    )?;
    Ok(())
}

fn load_active_app_slots(conn: &Connection, task_id: &str) -> Vec<String> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT slot_id FROM agent_session_apps WHERE task_id=?1 AND removed_at IS NULL ORDER BY added_at ASC, slot_id ASC",
    ) else {
        return Vec::new();
    };
    stmt.query_map([task_id], |r| r.get::<_, String>(0))
        .ok()
        .map(|rows| rows.filter_map(|r| r.ok()).collect())
        .unwrap_or_default()
}

pub fn decorate(conn: &Connection, root: &FsPath, mut task: Value) -> Result<Value> {
    let id = task["task_id"].as_str().context("task id required")?;
    let meta = conn
        .query_row(
            "SELECT title,pinned,archived,workspace,kind FROM agent_session_meta WHERE task_id=?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    let plugin: Option<String> = conn
        .query_row(
            "SELECT plugin_id FROM plugin_sessions WHERE task_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let (title, pinned, archived, workspace, kind) = meta.unwrap_or_default();
    let awaiting = crate::tools::tool_approvals::awaiting(conn, id);
    let permission_mode = crate::server::agent_service::permission_mode_for(conn, id)?;
    let apps = load_active_app_slots(conn, id);
    let chat = plugin.is_some() || kind == "chat";
    task["kind"] = json!(if chat { "chat" } else { "code" });
    task["title"] = json!(title);
    task["pinned"] = json!(pinned);
    task["archived"] = json!(archived);
    task["workspace"] = if chat {
        Value::Null
    } else {
        let raw = workspace.unwrap_or_else(|| root.display().to_string());
        json!(crate::tools::file_edit::display_path(FsPath::new(&raw)))
    };
    task["plugin_id"] = json!(plugin);
    task["awaiting_approval"] = json!(awaiting);
    task["permission_mode"] = json!(permission_mode.as_str());
    task["apps"] = json!(apps);
    Ok(task)
}

/// Bulk-decorate a list of tasks in O(1) SQL queries instead of N+1 per-row queries.
pub fn decorate_batch(conn: &Connection, root: &FsPath, mut tasks: Vec<Value>) -> Result<Vec<Value>> {
    use std::collections::{HashMap, HashSet};
    if tasks.is_empty() {
        return Ok(tasks);
    }
    let ids: Vec<String> = tasks
        .iter()
        .map(|t| t["task_id"].as_str().context("task id required").map(str::to_owned))
        .collect::<Result<_>>()?;
    let placeholders = vec!["?"; ids.len()].join(",");
    let param_refs: Vec<&dyn rusqlite::ToSql> = ids.iter().map(|s| s as &dyn rusqlite::ToSql).collect();

    let mut meta_map: HashMap<String, (Option<String>, bool, bool, Option<String>, String)> = HashMap::new();
    {
        let sql = format!(
            "SELECT task_id,title,pinned,archived,workspace,kind FROM agent_session_meta WHERE task_id IN ({placeholders})"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(param_refs.as_slice(), |r| {
            Ok((
                r.get::<_, String>(0)?,
                (
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                ),
            ))
        })?;
        for row in rows {
            let (id, val) = row?;
            meta_map.insert(id, val);
        }
    }

    let mut plugin_map: HashMap<String, String> = HashMap::new();
    {
        let sql = format!("SELECT task_id,plugin_id FROM plugin_sessions WHERE task_id IN ({placeholders})");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(param_refs.as_slice(), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (id, val) = row?;
            plugin_map.insert(id, val);
        }
    }

    let mut awaiting_set: HashSet<String> = HashSet::new();
    if let Ok(mut stmt) = conn.prepare(&format!(
        "SELECT DISTINCT p.task_id FROM tool_approval_pending p
         JOIN agent_tasks t ON t.id = p.task_id
         WHERE p.task_id IN ({placeholders})
           AND t.status = 'running'
           AND NOT EXISTS (
               SELECT 1 FROM tool_approvals a
               WHERE a.task_id = p.task_id AND a.call_id = p.call_id
           )"
    )) && let Ok(rows) = stmt.query_map(param_refs.as_slice(), |r| r.get::<_, String>(0))
    {
        for id in rows.flatten() {
            awaiting_set.insert(id);
        }
    }

    let mut perm_map: HashMap<String, Option<String>> = HashMap::new();
    {
        let sql = format!("SELECT id,permission_mode FROM agent_tasks WHERE id IN ({placeholders})");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(param_refs.as_slice(), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        for row in rows {
            let (id, val) = row?;
            perm_map.insert(id, val);
        }
    }

    let mut apps_map: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(&format!(
        "SELECT task_id,slot_id FROM agent_session_apps WHERE removed_at IS NULL AND task_id IN ({placeholders}) ORDER BY added_at ASC, slot_id ASC"
    )) && let Ok(rows) = stmt.query_map(param_refs.as_slice(), |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    }) {
        for (id, slot) in rows.flatten() {
            apps_map.entry(id).or_default().push(slot);
        }
    }

    let default_ws = crate::tools::file_edit::display_path(root);
    for (task, id) in tasks.iter_mut().zip(ids.iter()) {
        let (title, pinned, archived, workspace, kind) =
            meta_map.remove(id).unwrap_or_default();
        let plugin = plugin_map.remove(id);
        let awaiting = awaiting_set.contains(id);
        let perm = perm_map
            .get(id)
            .and_then(|v| v.as_deref())
            .and_then(agent_service::PermissionMode::parse)
            .unwrap_or(agent_service::PermissionMode::Ask);
        let apps = apps_map.remove(id).unwrap_or_default();
        let chat = plugin.is_some() || kind == "chat";
        task["kind"] = json!(if chat { "chat" } else { "code" });
        task["title"] = json!(title);
        task["pinned"] = json!(pinned);
        task["archived"] = json!(archived);
        task["workspace"] = if chat {
            Value::Null
        } else {
            let ws = workspace
                .map(|raw| crate::tools::file_edit::display_path(FsPath::new(&raw)))
                .unwrap_or_else(|| default_ws.clone());
            json!(ws)
        };
        task["plugin_id"] = json!(plugin);
        task["awaiting_approval"] = json!(awaiting);
        task["permission_mode"] = json!(perm.as_str());
        task["apps"] = json!(apps);
    }
    Ok(tasks)
}

/// Unified folder for general-chat (`kind == "chat"`) generated assets, kept
/// separate from host state (`.codex-workspace-mcp/`) and code repositories.
/// Overridable via `GROW_CHAT_ASSETS_DIR`; defaults to `<root>/chat-assets`.
pub fn chat_assets_dir(root: &FsPath) -> Result<PathBuf> {
    let dir = std::env::var_os("GROW_CHAT_ASSETS_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("chat-assets"));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn is_general_chat(root: &FsPath, task: &str) -> Result<bool> {
    let conn = agent_service::open_db(root)?;
    let kind: Option<String> = conn
        .query_row(
            "SELECT kind FROM agent_session_meta WHERE task_id=?1",
            [task],
            |r| r.get(0),
        )
        .optional()?;
    Ok(kind.as_deref() == Some("chat"))
}

pub fn is_blueprint_session(root: &FsPath, task: &str) -> Result<bool> {
    let conn = agent_service::open_db(root)?;
    let kind: Option<String> = conn
        .query_row(
            "SELECT kind FROM agent_session_meta WHERE task_id=?1",
            [task],
            |r| r.get(0),
        )
        .optional()?;
    Ok(kind.as_deref() == Some("blueprint"))
}

/// If `task` is a dedicated read-only observer session (`kind == "observer"`),
/// return the main `watched_task_id` it observes.
pub fn observer_watched_task(root: &FsPath, task: &str) -> Result<Option<String>> {
    let conn = agent_service::open_db(root)?;
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT COALESCE(kind, 'code'), watched_task_id FROM agent_session_meta WHERE task_id=?1",
            [task],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match row {
        Some((kind, Some(target))) if kind == "observer" && !target.trim().is_empty() => Some(target),
        _ => None,
    })
}

pub(crate) fn private_files(root: &FsPath, task: &str) -> Result<PathBuf> {
    ensure!(!task.is_empty() && task.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'), "invalid session id");
    let base = std::env::var_os("GROW_CHAT_ASSETS_DIR").filter(|p| !p.is_empty())
        .map(PathBuf::from).unwrap_or_else(|| root.join(".codex-workspace-mcp/session-files"));
    std::fs::create_dir_all(&base)?;
    let base = base.canonicalize()?;
    let dir = base.join(task);
    match std::fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    ensure!(dir.symlink_metadata()?.file_type().is_dir() && dir.canonicalize()? == dir, "invalid session directory");
    for name in ["tmp", "uploads"] {
        let child = dir.join(name);
        std::fs::create_dir_all(&child)?;
        ensure!(child.symlink_metadata()?.is_dir() && child.canonicalize()? == child, "invalid session subdirectory");
    }
    Ok(dir)
}

/// Normalize a path strictly inside this task's own host `cad_out/<task>/`
/// directory (accepting an optional redundant `workspace/` prefix emitted by
/// `cad_eval` when MCP is bound to the parent of `root`, plus `file://` URIs
/// or absolute paths under `root`). Returns `None` for any traversal, host
/// state path, flat shared `cad_out/<file>`, or other session's subfolder.
pub(crate) fn own_cad_out_relative(root: &FsPath, task: &str, raw: &str) -> Option<PathBuf> {
    if task.is_empty() || !task.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return None;
    }
    let parsed = crate::server::file_stream::parse_local_path(raw)?;
    if parsed.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return None;
    }
    let root_is_workspace = root.file_name() == Some(std::ffi::OsStr::new("workspace"));
    let rel = if parsed.is_absolute() {
        parsed
            .strip_prefix(root)
            .ok()
            .or_else(|| {
                if root_is_workspace {
                    root.parent().and_then(|parent| parsed.strip_prefix(parent).ok())
                } else {
                    None
                }
            })?
    } else {
        parsed.as_path()
    };
    let mut comps: Vec<&std::ffi::OsStr> = Vec::new();
    for c in rel.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::Normal(name) => {
                if name.eq_ignore_ascii_case(".codex-workspace-mcp") {
                    return None;
                }
                comps.push(name);
            }
            _ => return None,
        }
    }
    if root_is_workspace && comps.first() == Some(&std::ffi::OsStr::new("workspace")) {
        comps.remove(0);
    }
    if comps.len() < 2
        || comps[0] != std::ffi::OsStr::new("cad_out")
        || comps[1] != std::ffi::OsStr::new(task)
    {
        return None;
    }
    let mut out = PathBuf::new();
    for c in comps {
        out.push(c);
    }
    Some(out)
}

/// Reserve uploads/ and tmp/ for this task. All other relative paths are project
/// files, except a task's own host `cad_out/<task>/` output directory (with or
/// without a redundant `workspace/` prefix when `root` is named `workspace`).
/// Returns `(effective_root, optional_normalized_relative_path)`.
pub(crate) fn resolve_session_file_target(
    root: &FsPath,
    task: &str,
    project: &FsPath,
    raw: &str,
) -> Result<(PathBuf, Option<String>)> {
    let parsed = crate::server::file_stream::parse_local_path(raw);
    let path = parsed
        .as_deref()
        .unwrap_or_else(|| FsPath::new(raw.strip_prefix("file://").unwrap_or(raw)));
    let private = private_files(root, task)?;

    let stripped = path.strip_prefix(project).unwrap_or(path);
    let full = if stripped.is_absolute() { stripped.to_owned() } else { project.join(stripped) };
    let explicitly_private = path.is_absolute() && full.starts_with(&private);
    if explicitly_private { return Ok((private, None)); }
    if !full.starts_with(&private) && let Some(base) = private.parent() {
        ensure!(!full.starts_with(base), "不能访问其他对话的资料");
    }
    if let Some(cad_rel) = own_cad_out_relative(root, task, raw) {
        let cad_str = cad_rel.to_string_lossy().into_owned();
        let rewritten = (raw != cad_str).then_some(cad_str);
        if private.join(&cad_rel).symlink_metadata().is_ok() {
            return Ok((private, rewritten));
        }
        let project_has_raw = !stripped.is_absolute()
            && project != private
            && project.join(stripped).symlink_metadata().is_ok();
        if !project_has_raw && root.join(&cad_rel).symlink_metadata().is_ok() {
            return Ok((root.to_owned(), rewritten));
        }
    }
    if full.starts_with(&private) { return Ok((private, None)); }
    if project == private {
        return Ok((private, None));
    }
    let has_parent = stripped.components().any(|c| matches!(c, std::path::Component::ParentDir));
    if stripped.starts_with("tmp") || stripped.starts_with("uploads") {
        // In code sessions (`project != private`), keep task-private uploads isolated,
        // while allowing host file tools to see existing project `uploads/` / `tmp/`
        // trees (and sibling writes inside an existing nested project subdirectory)
        // so they stay consistent with built-in plugins bound to `project`.
        if !stripped.is_absolute()
            && !has_parent
            && private.join(stripped).symlink_metadata().is_err()
        {
            if project.join(stripped).symlink_metadata().is_ok() {
                return Ok((project.to_owned(), None));
            }
            if let Some(parent) = stripped.parent()
                && parent != FsPath::new("")
                && parent != FsPath::new("uploads")
                && parent != FsPath::new("tmp")
                && private.join(parent).symlink_metadata().is_err()
                && project.join(parent).symlink_metadata().is_ok()
            {
                return Ok((project.to_owned(), None));
            }
        }
        return Ok((private, None));
    }
    if !stripped.is_absolute()
        && !stripped.as_os_str().is_empty()
        && !has_parent
        && project.join(stripped).symlink_metadata().is_err()
        && private.join(stripped).symlink_metadata().is_ok()
    {
        return Ok((private, None));
    }
    Ok((project.to_owned(), None))
}

#[cfg(test)]
pub(crate) fn session_file_root(root: &FsPath, task: &str, project: &FsPath, raw: &str) -> Result<PathBuf> {
    resolve_session_file_target(root, task, project, raw).map(|(dir, _)| dir)
}

pub fn task_workspace(root: &FsPath, task: &str) -> Result<PathBuf> {
    let conn = agent_service::open_db(root)?;
    task_workspace_from(&conn, root, task)
}

pub(crate) fn task_workspace_from(conn: &Connection, root: &FsPath, task: &str) -> Result<PathBuf> {
    let row: Option<(Option<String>, String)> = conn
        .query_row(
            "SELECT workspace, COALESCE(kind, 'code') FROM agent_session_meta WHERE task_id=?1",
            [task],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((path, kind)) = row {
        let trimmed = path.as_deref().filter(|p| !p.trim().is_empty());
        if kind == "chat" {
            let dir = private_files(root, task)?;
            let same_dir = path
                .as_deref()
                .map(FsPath::new)
                .is_some_and(|p| p == dir.as_path() || p.canonicalize().ok().as_deref() == Some(dir.as_path()));
            if !same_dir {
                // Use a SAVEPOINT so callers that already hold an active SQLite
                // transaction (e.g. `workspace_changes::turn_workspace`) do not fail
                // with "cannot start a transaction within a transaction".
                conn.execute_batch("SAVEPOINT migrate_legacy_chat")?;
                let migration = (|| -> Result<()> {
                    let has_table = |name: &str| {
                        conn.query_row(
                            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                            [name],
                            |r| r.get::<_, bool>(0),
                        )
                    };
                    if has_table("agent_file_changes")? {
                        let mut stmt = conn.prepare(
                            "SELECT path, after_bytes FROM agent_file_changes c WHERE task_id=?1
                             AND reverted=0 AND after_exists=1 AND after_bytes IS NOT NULL
                             AND turn=(SELECT max(turn) FROM agent_file_changes WHERE task_id=c.task_id AND path=c.path AND reverted=0)",
                        )?;
                        let mut rows = stmt.query([task])?;
                        while let Some(row) = rows.next()? {
                            let name: String = row.get(0)?;
                            let rel = FsPath::new(&name);
                            if !rel.components().all(|p| matches!(p, std::path::Component::Normal(_))) {
                                continue;
                            }
                            let target = dir.join(rel);
                            let parent = target.parent().context("missing parent")?;
                            std::fs::create_dir_all(parent)?;
                            ensure!(parent.canonicalize()?.starts_with(&dir), "invalid session subdirectory");
                            if !target.try_exists()? {
                                let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
                                std::io::Write::write_all(&mut tmp, &row.get::<_, Vec<u8>>(1)?)?;
                                match tmp.persist_noclobber(&target) {
                                    Ok(_) => {}
                                    Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {}
                                    Err(e) => return Err(e.into()),
                                }
                            }
                        }
                    }
                    if has_table("agent_attachments")? {
                        let mut stmt = conn.prepare(
                            "SELECT attachment_id,reference FROM agent_attachments WHERE task_id=?1 AND turn IS NOT NULL ORDER BY turn,rowid",
                        )?;
                        let mut rows = stmt.query([task])?;
                        while let Some(row) = rows.next()? {
                            let raw_ref: String = row.get(1)?;
                            let Ok(reference) = serde_json::from_str::<Value>(&raw_ref) else {
                                tracing::warn!(task, "skipping corrupt legacy attachment reference");
                                continue;
                            };
                            if let Some(name) = reference["name"].as_str() {
                                let id: String = row.get(0)?;
                                if crate::media::attachments::mirror_upload(root, task, &id, name).is_err() {
                                    tracing::warn!(task, "could not restore a legacy attachment");
                                }
                            }
                        }
                    }
                    conn.execute(
                        "UPDATE agent_session_meta SET workspace=?1 WHERE task_id=?2 AND kind='chat'",
                        params![dir.to_string_lossy(), task],
                    )?;
                    Ok(())
                })();
                match migration {
                    Ok(()) => conn.execute_batch("RELEASE SAVEPOINT migrate_legacy_chat")?,
                    Err(err) => {
                        let _ = conn.execute_batch(
                            "ROLLBACK TO SAVEPOINT migrate_legacy_chat; RELEASE SAVEPOINT migrate_legacy_chat",
                        );
                        return Err(err);
                    }
                }
            }
            return Ok(dir);
        }
        if let Some(p) = trimmed {
            return Ok(PathBuf::from(p));
        }
    }
    Ok(root.to_path_buf())
}

fn response(result: Result<Value>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => (
            StatusCode::CONFLICT,
            Json(json!({"error":error.to_string()})),
        )
            .into_response(),
    }
}

/// Plain text of a conversation event, for content search.
fn event_text(data: &Value) -> String {
    let content = &data["message"]["content"];
    let mut text = match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    if let Some(extra) = data["text"].as_str() {
        text.push_str(extra);
    }
    text
}

/// Up to `radius` characters either side of the first case-insensitive match.
fn snippet(text: &str, query: &str, radius: usize) -> Option<String> {
    let lower = text.to_lowercase();
    let at = lower.find(&query.to_lowercase())?;
    let chars = lower[..at].chars().count();
    let start = chars.saturating_sub(radius);
    let length = query.chars().count() + radius * 2;
    let body: String = text
        .chars()
        .skip(start)
        .take(length)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        body,
        if start + length < text.chars().count() {
            "…"
        } else {
            ""
        }
    ))
}

#[derive(Deserialize)]
pub struct SearchQuery {
    q: String,
}
/// Sessions whose messages mention the query, newest match first, with a snippet.
pub async fn search(
    State(state): State<AgentServiceState>,
    axum::extract::Query(query): axum::extract::Query<SearchQuery>,
) -> Response {
    response((|| {
        let q = query.q.trim();
        ensure!(q.chars().count() >= 2, "至少输入两个字");
        let conn = agent_service::open_db(state.workspace.root())?;
        let pattern = format!(
            "%{}%",
            q.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let mut stmt = conn.prepare(
            "SELECT task_id,data FROM agent_task_events WHERE kind IN ('user/message','assistant/message','user/interjection') AND data LIKE ?1 ESCAPE '\\' ORDER BY timestamp DESC,seq DESC LIMIT 2000",
        )?;
        let rows = stmt
            .query_map([pattern], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut seen = std::collections::HashSet::new();
        let mut matches = Vec::new();
        for (task, data) in rows {
            if seen.contains(&task) {
                continue;
            }
            let data: Value = serde_json::from_str(&data).unwrap_or_default();
            // LIKE also hits JSON keys and escapes; keep only real text matches.
            if let Some(snippet) = snippet(&event_text(&data), q, 24) {
                seen.insert(task.clone());
                matches.push(json!({"task_id":task,"snippet":snippet}));
                if matches.len() >= 50 {
                    break;
                }
            }
        }
        Ok(json!({"matches":matches}))
    })())
}

pub async fn projects(State(state): State<AgentServiceState>) -> Response {
    response(read_projects(&state).await.map(|projects| json!({"projects": projects})))
}

pub(crate) async fn read_projects(state: &AgentServiceState) -> anyhow::Result<Vec<Value>> {
    let root = state.workspace.root().to_path_buf();
    tokio::task::spawn_blocking(move || {
        let conn = agent_service::open_db(&root)?;
        let mut stmt = conn.prepare("SELECT path,title FROM agent_projects ORDER BY rowid")?;
        let projects = stmt.query_map([], |r| {
            let raw = r.get::<_, String>(0)?;
            let clean = crate::tools::file_edit::display_path(FsPath::new(&raw));
            Ok(json!({"path":clean,"title":r.get::<_,String>(1)?}))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(projects)
    }).await?
}

#[derive(Deserialize)]
pub struct ProjectInput {
    #[serde(default)]
    path: String,
    title: Option<String>,
    #[serde(default)]
    create_directory: bool,
}

fn create_cloud_project_dir(root: &FsPath, name: &str, mode: Option<&str>) -> Result<PathBuf> {
    ensure!(mode == Some("cloud"), "仅云端模式支持新建项目文件夹");
    // Apply Windows rules even on Unix, including device names with extensions.
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n));
    ensure!(
        !name.is_empty() && name == name.trim() && !name.ends_with('.')
            && !name.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
            && !name.chars().any(char::is_control) && !reserved,
        "请输入有效的单个文件夹名称，不要填写路径或系统保留名称"
    );
    let root = root.canonicalize().context("无法访问服务器工作区")?;
    let path = root.join(name);
    // Exclusive, non-recursive creation also rejects dangling symlinks.
    std::fs::create_dir(&path).context("无法新建项目文件夹，请检查名称是否已存在或是否有写入权限")?;
    ensure!(path.symlink_metadata()?.is_dir() && path.canonicalize()? == path, "项目目录已改变");
    Ok(path)
}

pub async fn add_project(
    State(state): State<AgentServiceState>,
    Json(input): Json<ProjectInput>,
) -> Response {
    response((|| {
        let root = state.workspace.root();
        let canonical = if input.create_directory {
            create_cloud_project_dir(
                root,
                &input.path,
                crate::tools::sys_info::runtime_identity().launch_mode.as_deref(),
            )?
        } else if input.path.trim().is_empty() {
            let name = input.title.as_deref().unwrap_or("").trim();
            ensure!(!name.is_empty() && name.len() <= 240 && !name.starts_with('.') && !name.contains(['/', '\\', ':']) && !name.chars().any(char::is_control), "请填写有效的项目名称");
            let base = managed_projects(root)?;
            let parent = base.join(agent_service::uuid_like());
            std::fs::create_dir(&parent)?;
            let project = parent.join(name);
            if let Err(err) = std::fs::create_dir(&project) {
                let _ = std::fs::remove_dir(&parent);
                return Err(err.into());
            }
            project
        } else {
            let dir = std::fs::canonicalize(input.path.trim()).context("服务器项目目录不存在")?;
            let host = root.canonicalize()?;
            let state_dir = crate::context::database::resolve_state_root(root)
                .join(".codex-workspace-mcp");
            let state_dir = state_dir.canonicalize().unwrap_or(state_dir);
            ensure!(
                !dir.starts_with(host.join(".codex-workspace-mcp"))
                    && !dir.starts_with(&state_dir)
                    && !dir.starts_with(host.join("chat-assets"))
                    && !dir.starts_with(host.join("uploads"))
                    && !dir.starts_with(host.join("cad_out"))
                    && (dir == host || !host.starts_with(&dir)),
                "请选择独立的项目资料目录"
            );
            if let Some(base) = std::env::var_os("GROW_CHAT_ASSETS_DIR").filter(|p| !p.is_empty())
                && let Ok(base) = std::fs::canonicalize(base)
            {
                ensure!(!dir.starts_with(&base) && !base.starts_with(&dir), "不可使用会话目录");
            }
            dir
        };
        ensure!(canonical.is_dir(), "请选择项目目录");
        let path = crate::tools::file_edit::strip_verbatim_prefix(&canonical);
        let title = input
            .title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
        let conn = agent_service::open_db(state.workspace.root())?;
        conn.execute(
            "INSERT OR IGNORE INTO agent_projects(path,title) VALUES (?1,?2)",
            params![path.to_string_lossy(), title],
        )?;
        let title: String = conn.query_row(
            "SELECT title FROM agent_projects WHERE path=?1",
            [path.to_string_lossy().as_ref()],
            |row| row.get(0),
        )?;
        Ok(json!({"path":path,"title":title}))
    })())
}
fn managed_projects(root: &FsPath) -> Result<PathBuf> {
    let base = root.canonicalize()?.join(".codex-workspace-mcp/projects");
    std::fs::create_dir_all(&base)?;
    ensure!(base.canonicalize()? == base, "项目存储目录无效");
    Ok(base)
}

#[derive(Deserialize)]
pub struct ProjectFile {
    path: String,
    relative: String,
}

fn project_destination(root: &FsPath, input: &ProjectFile) -> Result<PathBuf> {
    let project = FsPath::new(&input.path);
    let base = managed_projects(root)?;
    ensure!(project.parent().and_then(FsPath::parent) == Some(&base) && project.canonicalize()? == project, "请选择网页创建的项目");
    let conn = agent_service::open_db(root)?;
    ensure!(conn.query_row("SELECT EXISTS(SELECT 1 FROM agent_projects WHERE path=?1)", [&input.path], |r| r.get::<_,bool>(0))?, "项目未登记");
    let mut target = project.to_owned();
    let mut parts = input.relative.split('/').peekable();
    while let Some(part) = parts.next() {
        ensure!(!part.trim().is_empty() && !part.starts_with('.') && !part.contains(['\\', ':']) && !part.chars().any(char::is_control), "文件路径无效");
        target.push(part);
        if parts.peek().is_some() {
            match std::fs::create_dir(&target) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
            ensure!(target.symlink_metadata()?.is_dir() && target.canonicalize()? == target, "子目录无效");
        }
    }
    Ok(target)
}

pub async fn import_project_file(
    State(state): State<AgentServiceState>,
    axum::extract::Query(input): axum::extract::Query<ProjectFile>,
    body: axum::body::Body,
) -> Response {
    use futures::StreamExt;
    use tokio::io::AsyncWriteExt;
    use sha2::{Digest, Sha256};
    response(async {
        let target = project_destination(state.workspace.root(), &input)?;
        let tmp = tempfile::NamedTempFile::new_in(target.parent().context("目录无效")?)?;
        let mut file = tokio::fs::File::from_std(tmp.reopen()?);
        let mut stream = body.into_data_stream();
        let mut size = 0u64;
        let mut digest = Sha256::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            size += chunk.len() as u64;
            ensure!(size <= crate::media::attachments::PROJECT_MAX_FILE_BYTES, "单个文件不能超过 1 GiB");
            digest.update(&chunk);
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        let hex_sha = format!("{:x}", digest.finalize());
        if let Err(e) = tmp.persist_noclobber(&target) {
            if e.error.kind() != std::io::ErrorKind::AlreadyExists { return Err(e.into()); }
            ensure!(target.symlink_metadata()?.is_file() && target.metadata()?.len() == size, "已有同名文件，未覆盖");
            let existing_sha = hash_file_sha256(&target)?;
            ensure!(existing_sha == hex_sha, "已有同名文件，未覆盖");
        }
        let _ = register_file_in_cas(state.workspace.root(), &target, &hex_sha);
        Ok(json!({"bytes":size,"sha256":hex_sha}))
    }.await)
}

const MAX_DECOMPRESSED_CHUNK_BYTES: usize = 16 * 1024 * 1024;
const MAX_UPLOAD_CHUNKS: u32 = 256;

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn cas_blob_path(root: &FsPath, sha256: &str) -> Result<PathBuf> {
    let hex = sha256.trim().to_ascii_lowercase();
    ensure!(is_valid_sha256_hex(&hex), "invalid sha256");
    Ok(root.join(".codex-workspace-mcp/cas/v1").join(&hex[..2]).join(&hex))
}

fn legacy_attachment_blob_path(root: &FsPath, sha256: &str) -> Result<PathBuf> {
    let hex = sha256.trim().to_ascii_lowercase();
    ensure!(is_valid_sha256_hex(&hex), "invalid sha256");
    Ok(root.join(".codex-workspace-mcp/attachments/v1").join(&hex))
}

fn cas_staging_dir(root: &FsPath, sha256: &str, size: u64) -> Result<PathBuf> {
    let hex = sha256.trim().to_ascii_lowercase();
    ensure!(is_valid_sha256_hex(&hex), "invalid sha256");
    Ok(root.join(".codex-workspace-mcp/cas/staging").join(format!("{hex}_{size}")))
}

fn find_existing_cas_blob(root: &FsPath, sha256: &str, expected_size: u64) -> Option<PathBuf> {
    for cand in [cas_blob_path(root, sha256).ok()?, legacy_attachment_blob_path(root, sha256).ok()?] {
        if let Ok(meta) = std::fs::symlink_metadata(&cand)
            && meta.is_file()
            && meta.len() == expected_size
        {
            return Some(cand);
        }
    }
    None
}

fn hash_file_sha256(path: &FsPath) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn link_or_copy_cas(src: &FsPath, dest: &FsPath) -> Result<()> {
    let parent = dest.parent().context("目标目录无效")?;
    std::fs::create_dir_all(parent)?;
    if let Ok(meta) = std::fs::symlink_metadata(dest)
        && meta.is_file()
        && let Ok(src_meta) = std::fs::metadata(src)
        && meta.len() == src_meta.len()
        && same_inode(&meta, &src_meta)
    {
        return Ok(());
    }
    let tmp_name = format!(".cas_tmp_{}", agent_service::uuid_like());
    let tmp_path = parent.join(tmp_name);
    let _ = std::fs::remove_file(&tmp_path);
    if std::fs::hard_link(src, &tmp_path).is_err() {
        std::fs::copy(src, &tmp_path)?;
    }
    if let Err(err) = std::fs::rename(&tmp_path, dest) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

#[cfg(unix)]
fn same_inode(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_inode(_a: &std::fs::Metadata, _b: &std::fs::Metadata) -> bool {
    false
}

fn register_file_in_cas(root: &FsPath, src: &FsPath, sha256: &str) -> Result<PathBuf> {
    let dst = cas_blob_path(root, sha256)?;
    if let Ok(meta) = std::fs::symlink_metadata(&dst)
        && meta.is_file()
    {
        return Ok(dst);
    }
    link_or_copy_cas(src, &dst)?;
    Ok(dst)
}

fn is_cas_prewarm_ext(path: &FsPath) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "pdf" | "dwg" | "dxf" | "docx" | "doc" | "docm" | "xlsx" | "xls"
            | "csv" | "txt" | "md" | "png" | "jpg" | "jpeg" | "webp" | "bmp"
            | "tif" | "tiff" | "zip" | "tar" | "tgz" | "gz"
    )
}

fn prewarm_cas_dir(root: &FsPath, dir: &FsPath, indexed: &mut usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        let fname = entry.file_name().to_string_lossy().into_owned();
        if fname.starts_with('.') || fname.starts_with("~$") {
            continue;
        }
        if meta.is_dir() {
            if matches!(
                fname.as_str(),
                "extracted" | "ocr_work" | "cad_frames" | "figures"
                    | "unpacked_archives" | "node_modules" | "__pycache__"
                    | "tmp" | "logs"
            ) {
                continue;
            }
            prewarm_cas_dir(root, &p, indexed);
            continue;
        }
        if !meta.is_file() || meta.len() == 0 || meta.len() > crate::media::attachments::PROJECT_MAX_FILE_BYTES {
            continue;
        }
        if !is_cas_prewarm_ext(&p) {
            continue;
        }
        if let Ok(sha) = hash_file_sha256(&p)
            && register_file_in_cas(root, &p, &sha).is_ok()
        {
            *indexed += 1;
        }
    }
}

pub fn spawn_cas_prewarm(root: PathBuf) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static STARTED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let key = root.canonicalize().unwrap_or_else(|_| root.clone());
    let guard = STARTED.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut set) = guard.lock() {
        if !set.insert(key.clone()) {
            return;
        }
    } else {
        return;
    }
    std::thread::Builder::new()
        .name("cas-prewarm".into())
        .spawn(move || {
            let mut indexed = 0usize;
            // `root` is already the workspace root itself (e.g. `.../isolated/workspace`),
            // while hidden `.codex-workspace-mcp` is skipped automatically except `projects/`.
            prewarm_cas_dir(&key, &key, &mut indexed);
            let proj_dir = key.join(".codex-workspace-mcp/projects");
            if proj_dir.is_dir() {
                prewarm_cas_dir(&key, &proj_dir, &mut indexed);
            }
            tracing::info!(root=%key.display(), indexed, "CAS prewarm completed");
        })
        .ok();
}

enum FolderSyncTarget {
    Project(PathBuf),
    SessionUpload(PathBuf),
}

impl FolderSyncTarget {
    fn dir(&self) -> &FsPath {
        match self {
            Self::Project(p) | Self::SessionUpload(p) => p.as_path(),
        }
    }
}

fn sanitize_single_segment(name: &str) -> Result<String> {
    let trimmed = name.trim();
    ensure!(
        !trimmed.is_empty()
            && trimmed.len() <= 200
            && !trimmed.starts_with('.')
            && !trimmed.contains(['/', '\\', ':'])
            && !trimmed.chars().any(char::is_control),
        "目录名称无效"
    );
    Ok(trimmed.to_owned())
}

fn resolve_folder_sync_root(
    root: &FsPath,
    project_path: Option<&str>,
    task_id: Option<&str>,
    folder_name: Option<&str>,
) -> Result<FolderSyncTarget> {
    if let Some(pp) = project_path.map(str::trim).filter(|s| !s.is_empty()) {
        let project = FsPath::new(pp);
        let base = managed_projects(root)?;
        ensure!(
            project.parent().and_then(FsPath::parent) == Some(&base)
                && project.canonicalize()? == project,
            "请选择网页创建的项目"
        );
        let conn = agent_service::open_db(root)?;
        ensure!(
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM agent_projects WHERE path=?1)",
                [pp],
                |r| r.get::<_, bool>(0),
            )?,
            "项目未登记"
        );
        return Ok(FolderSyncTarget::Project(project.to_owned()));
    }
    let tid = task_id.map(str::trim).filter(|s| !s.is_empty()).context("缺少目标项目或会话 ID")?;
    let fname = sanitize_single_segment(folder_name.unwrap_or("资料夹"))?;
    let private = private_files(root, tid)?;
    let target = private.join("uploads").join(&fname);
    std::fs::create_dir_all(&target)?;
    ensure!(
        target.symlink_metadata()?.is_dir() && target.canonicalize()? == target,
        "会话资料目录无效"
    );
    Ok(FolderSyncTarget::SessionUpload(target))
}

fn resolve_relative_in_target(target_root: &FsPath, relative: &str) -> Result<PathBuf> {
    let mut target = target_root.to_owned();
    let mut parts = relative.split('/').peekable();
    let mut count = 0usize;
    while let Some(part) = parts.next() {
        ensure!(
            !part.trim().is_empty()
                && part != "."
                && part != ".."
                && !part.starts_with('.')
                && !part.contains(['\\', ':'])
                && !part.chars().any(char::is_control),
            "文件路径无效"
        );
        target.push(part);
        count += 1;
        if parts.peek().is_some() {
            match std::fs::create_dir(&target) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
            ensure!(
                target.symlink_metadata()?.is_dir() && target.canonicalize()? == target,
                "子目录无效"
            );
        }
    }
    ensure!(count > 0, "文件路径无效");
    Ok(target)
}

fn list_received_chunks(staging_dir: &FsPath) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir(staging_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(idx_s) = name.strip_prefix("part.")
            && let Ok(idx) = idx_s.parse::<u32>()
        {
            out.push(idx);
        }
    }
    out.sort_unstable();
    out
}

#[derive(Deserialize)]
pub struct SyncManifestItem {
    relative: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
pub struct SyncManifestRequest {
    path: Option<String>,
    task_id: Option<String>,
    folder_name: Option<String>,
    files: Vec<SyncManifestItem>,
}

fn sync_manifest_inner(root: &FsPath, req: SyncManifestRequest) -> Result<Value> {
    ensure!(req.files.len() <= 5000, "单次资料夹文件数超过上限（5000）");
    let target_root = resolve_folder_sync_root(
        root,
        req.path.as_deref(),
        req.task_id.as_deref(),
        req.folder_name.as_deref(),
    )?;
    let mut cas_hits = 0usize;
    let mut already_present = 0usize;
    let mut saved_bytes = 0u64;
    let mut missing = Vec::new();

    for item in req.files {
        let hex = item.sha256.trim().to_ascii_lowercase();
        ensure!(is_valid_sha256_hex(&hex), "文件哈希格式无效: {}", item.relative);
        ensure!(
            item.size > 0 && item.size <= crate::media::attachments::PROJECT_MAX_FILE_BYTES,
            "文件必须非空且不超过 1 GiB: {}",
            item.relative
        );
        let dest = resolve_relative_in_target(target_root.dir(), &item.relative)?;
        let existing_cas = find_existing_cas_blob(root, &hex, item.size);

        if let Ok(dest_meta) = std::fs::symlink_metadata(&dest)
            && dest_meta.is_file()
            && dest_meta.len() == item.size
        {
            if let Some(cas_p) = &existing_cas
                && let Ok(cas_meta) = std::fs::metadata(cas_p)
                && same_inode(&dest_meta, &cas_meta)
            {
                already_present += 1;
                saved_bytes = saved_bytes.saturating_add(item.size);
                continue;
            }
            if let Ok(dest_sha) = hash_file_sha256(&dest)
                && dest_sha == hex
            {
                if existing_cas.is_none() {
                    let _ = register_file_in_cas(root, &dest, &hex);
                }
                already_present += 1;
                saved_bytes = saved_bytes.saturating_add(item.size);
                continue;
            }
        }

        if let Some(cas_p) = existing_cas {
            link_or_copy_cas(&cas_p, &dest)?;
            cas_hits += 1;
            saved_bytes = saved_bytes.saturating_add(item.size);
            continue;
        }

        let staging = cas_staging_dir(root, &hex, item.size)?;
        let received_chunks = list_received_chunks(&staging);
        missing.push(json!({
            "relative": item.relative,
            "size": item.size,
            "sha256": hex,
            "received_chunks": received_chunks,
        }));
    }

    let total_files = cas_hits + already_present + missing.len();
    Ok(json!({
        "mounted_dir": crate::tools::file_edit::strip_verbatim_prefix(target_root.dir()),
        "total_files": total_files,
        "cas_hits": cas_hits,
        "already_present": already_present,
        "saved_bytes": saved_bytes,
        "missing": missing,
    }))
}

pub async fn sync_manifest_handler(
    State(state): State<AgentServiceState>,
    Json(req): Json<SyncManifestRequest>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    spawn_cas_prewarm(root.clone());
    let res = tokio::task::spawn_blocking(move || sync_manifest_inner(&root, req)).await;
    match res {
        Ok(inner) => response(inner),
        Err(e) => response(Err(anyhow::anyhow!("同步清单处理失败: {e}"))),
    }
}

#[derive(Deserialize)]
pub struct UploadChunkQuery {
    path: Option<String>,
    task_id: Option<String>,
    folder_name: Option<String>,
    relative: String,
    sha256: String,
    chunk_index: u32,
    total_chunks: u32,
    total_size: u64,
    #[serde(default)]
    gzip: bool,
}

fn assemble_staged_file(
    root: &FsPath,
    staging: &FsPath,
    target_dest: &FsPath,
    sha256_hex: &str,
    total_chunks: u32,
    total_size: u64,
) -> Result<bool> {
    use sha2::{Digest, Sha256};
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};

    static ASSEMBLING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let lock_key = format!("{sha256_hex}_{total_size}");
    let mutex = ASSEMBLING.get_or_init(|| Mutex::new(HashSet::new()));
    {
        let mut set = mutex.lock().map_err(|_| anyhow::anyhow!("assembly lock poisoned"))?;
        if let Some(cas_p) = find_existing_cas_blob(root, sha256_hex, total_size) {
            link_or_copy_cas(&cas_p, target_dest)?;
            return Ok(true);
        }
        let received = list_received_chunks(staging);
        if received.len() < total_chunks as usize {
            return Ok(false);
        }
        for i in 0..total_chunks {
            if !received.contains(&i) {
                return Ok(false);
            }
        }
        if !set.insert(lock_key.clone()) {
            return Ok(false);
        }
    }

    struct Guard<'a> {
        mutex: &'a Mutex<HashSet<String>>,
        key: String,
    }
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            if let Ok(mut set) = self.mutex.lock() {
                set.remove(&self.key);
            }
        }
    }
    let _guard = Guard { mutex, key: lock_key };

    let cas_dst = cas_blob_path(root, sha256_hex)?;
    let cas_parent = cas_dst.parent().context("CAS 目录无效")?;
    std::fs::create_dir_all(cas_parent)?;
    let tmp = tempfile::NamedTempFile::new_in(cas_parent)?;
    let mut out_file = tmp.reopen()?;
    let mut hasher = Sha256::new();
    let mut written = 0u64;
    let mut buf = vec![0u8; 256 * 1024];

    for i in 0..total_chunks {
        let part_p = staging.join(format!("part.{i}"));
        let mut part_f = std::fs::File::open(&part_p)?;
        loop {
            let n = std::io::Read::read(&mut part_f, &mut buf)?;
            if n == 0 {
                break;
            }
            written += n as u64;
            ensure!(written <= total_size, "重组文件长度超出声明大小");
            hasher.update(&buf[..n]);
            std::io::Write::write_all(&mut out_file, &buf[..n])?;
        }
    }
    std::io::Write::flush(&mut out_file)?;
    out_file.sync_all()?;
    drop(out_file);

    let actual_sha = format!("{:x}", hasher.finalize());
    if written != total_size || actual_sha != sha256_hex {
        let _ = std::fs::remove_dir_all(staging);
        anyhow::bail!("文件校验失败（期望 {sha256_hex}/{total_size}，实际 {actual_sha}/{written}）");
    }

    if let Err(e) = tmp.persist_noclobber(&cas_dst)
        && e.error.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    link_or_copy_cas(&cas_dst, target_dest)?;
    let _ = std::fs::remove_dir_all(staging);
    Ok(true)
}

pub async fn upload_chunk_handler(
    State(state): State<AgentServiceState>,
    axum::extract::Query(q): axum::extract::Query<UploadChunkQuery>,
    body: axum::body::Body,
) -> Response {
    use futures::StreamExt;
    let root = state.workspace.root().to_path_buf();
    response(async {
        let hex = q.sha256.trim().to_ascii_lowercase();
        ensure!(is_valid_sha256_hex(&hex), "invalid sha256");
        ensure!(
            q.total_size > 0 && q.total_size <= crate::media::attachments::PROJECT_MAX_FILE_BYTES,
            "单个文件不能超过 1 GiB"
        );
        ensure!(q.total_chunks > 0 && q.total_chunks <= MAX_UPLOAD_CHUNKS, "分片数量无效");
        ensure!(q.chunk_index < q.total_chunks, "分片序号越界");

        let mut raw_bytes = Vec::new();
        let mut stream = body.into_data_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            ensure!(
                raw_bytes.len() + chunk.len() <= MAX_DECOMPRESSED_CHUNK_BYTES * 2,
                "分片载荷过大"
            );
            raw_bytes.extend_from_slice(&chunk);
        }

        let res = tokio::task::spawn_blocking(move || -> Result<Value> {
            let target_root = resolve_folder_sync_root(
                &root,
                q.path.as_deref(),
                q.task_id.as_deref(),
                q.folder_name.as_deref(),
            )?;
            let target_dest = resolve_relative_in_target(target_root.dir(), &q.relative)?;

            if let Some(cas_p) = find_existing_cas_blob(&root, &hex, q.total_size) {
                link_or_copy_cas(&cas_p, &target_dest)?;
                return Ok(json!({"ok": true, "completed": true, "bytes": q.total_size, "cas_hit": true}));
            }

            let decoded: Vec<u8> = if q.gzip {
                use std::io::Read;
                let gz = flate2::read::GzDecoder::new(std::io::Cursor::new(&raw_bytes));
                let mut out = Vec::new();
                gz.take((MAX_DECOMPRESSED_CHUNK_BYTES + 1) as u64).read_to_end(&mut out)?;
                ensure!(out.len() <= MAX_DECOMPRESSED_CHUNK_BYTES, "解压后分片超过 16 MiB 上限");
                out
            } else {
                ensure!(raw_bytes.len() <= MAX_DECOMPRESSED_CHUNK_BYTES, "分片超过 16 MiB 上限");
                raw_bytes
            };

            let staging = cas_staging_dir(&root, &hex, q.total_size)?;
            std::fs::create_dir_all(&staging)?;
            let part_path = staging.join(format!("part.{}", q.chunk_index));
            let tmp = tempfile::NamedTempFile::new_in(&staging)?;
            std::fs::write(tmp.path(), &decoded)?;
            tmp.persist(&part_path)?;

            let completed = assemble_staged_file(
                &root,
                &staging,
                &target_dest,
                &hex,
                q.total_chunks,
                q.total_size,
            )?;
            Ok(json!({"ok": true, "completed": completed, "bytes": q.total_size}))
        })
        .await??;
        Ok(res)
    }.await)
}

pub async fn rename_project(
    State(state): State<AgentServiceState>,
    Json(input): Json<ProjectInput>,
) -> Response {
    response((|| {
        let title = input.title.context("请输入项目名称")?;
        ensure!(!title.trim().is_empty(), "请输入项目名称");
        let conn = agent_service::open_db(state.workspace.root())?;
        let legacy = format!(r"\\?\{}", input.path);
        ensure!(
            conn.execute(
                "UPDATE agent_projects SET title=?2 WHERE path=?1 OR path=?3",
                params![input.path, title.trim(), legacy]
            )? > 0,
            "项目不存在"
        );
        Ok(json!({"ok":true}))
    })())
}
pub async fn remove_project(
    State(state): State<AgentServiceState>,
    Json(input): Json<ProjectInput>,
) -> Response {
    response((|| {
        let conn = agent_service::open_db(state.workspace.root())?;
        let legacy = format!(r"\\?\{}", input.path);
        conn.execute("DELETE FROM agent_projects WHERE path=?1 OR path=?2", params![input.path, legacy])?;
        Ok(json!({"ok":true}))
    })())
}
#[derive(Deserialize)]
#[serde(untagged)]
enum SessionAppEntry {
    Slot(String),
    Detailed {
        slot_id: String,
        #[serde(default)]
        source: Option<String>,
        #[serde(default)]
        added_by: Option<String>,
    },
}

impl SessionAppEntry {
    fn parts(&self) -> (&str, &str, &str) {
        match self {
            Self::Slot(slot) => (slot.as_str(), "manual", "user"),
            Self::Detailed {
                slot_id,
                source,
                added_by,
            } => (
                slot_id.as_str(),
                source.as_deref().unwrap_or("manual"),
                added_by.as_deref().unwrap_or("user"),
            ),
        }
    }
}

#[derive(Deserialize)]
pub struct SessionInput {
    title: Option<String>,
    pinned: Option<bool>,
    archived: Option<bool>,
    workspace: Option<String>,
    expected_workspace: Option<String>,
    #[serde(default)]
    apps_add: Option<Vec<SessionAppEntry>>,
    #[serde(default)]
    apps_remove: Option<Vec<String>>,
}
pub async fn update_session(
    State(state): State<AgentServiceState>,
    Path(id): Path<String>,
    Json(input): Json<SessionInput>,
) -> Response {
    response((|| {
        let mut conn = agent_service::open_db(state.workspace.root())?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let status: String = tx
            .query_row("SELECT status FROM agent_tasks WHERE id=?1", [&id], |r| {
                r.get(0)
            })
            .optional()?
            .context("会话不存在")?;
        ensure!(
            input.archived != Some(true) || !matches!(status.as_str(), "running" | "cancelling"),
            "请先停止会话再归档"
        );
        tx.execute(
            "INSERT OR IGNORE INTO agent_session_meta(task_id) VALUES (?1)",
            [&id],
        )?;
        if let Some(target) = input.workspace {
            let expected = input.expected_workspace.as_deref().context("缺少原项目，请刷新会话")?;
            workspace_switch::apply(&tx, state.workspace.root(), &id, expected, &target)?;
        }
        if let Some(title) = input.title {
            ensure!(!title.trim().is_empty(), "请输入会话名称");
            tx.execute(
                "UPDATE agent_session_meta SET title=?2 WHERE task_id=?1",
                params![id, title.trim()],
            )?;
        }
        if let Some(pinned) = input.pinned {
            tx.execute("UPDATE agent_session_meta SET pinned=?2,archived=CASE WHEN ?2 THEN 0 ELSE archived END WHERE task_id=?1", params![id,pinned])?;
        }
        if let Some(archived) = input.archived {
            tx.execute("UPDATE agent_session_meta SET archived=?2,pinned=CASE WHEN ?2 THEN 0 ELSE pinned END WHERE task_id=?1", params![id,archived])?;
        }
        let now_ms = agent_service::now();
        if let Some(entries) = input.apps_add {
            for entry in entries {
                let (raw_slot, source, added_by) = entry.parts();
                let Some(slot) = normalize_app_slot(raw_slot) else {
                    continue;
                };
                if source == "auto" {
                    tx.execute(
                        "INSERT INTO agent_session_apps(task_id,slot_id,source,added_by,added_at,removed_at)
                         VALUES (?1,?2,'auto',?3,?4,NULL)
                         ON CONFLICT(task_id,slot_id) DO NOTHING",
                        params![id, slot, added_by, now_ms],
                    )?;
                } else {
                    tx.execute(
                        "INSERT INTO agent_session_apps(task_id,slot_id,source,added_by,added_at,removed_at)
                         VALUES (?1,?2,'manual',?3,?4,NULL)
                         ON CONFLICT(task_id,slot_id) DO UPDATE SET
                           source='manual', added_by=excluded.added_by, added_at=excluded.added_at, removed_at=NULL",
                        params![id, slot, added_by, now_ms],
                    )?;
                }
            }
        }
        if let Some(removals) = input.apps_remove {
            for raw_slot in removals {
                let Some(slot) = normalize_app_slot(&raw_slot) else {
                    continue;
                };
                tx.execute(
                    "INSERT INTO agent_session_apps(task_id,slot_id,source,added_by,added_at,removed_at)
                     VALUES (?1,?2,'manual','user',?3,?3)
                     ON CONFLICT(task_id,slot_id) DO UPDATE SET removed_at=?3",
                    params![id, slot, now_ms],
                )?;
            }
        }
        tx.commit()?;
        Ok(json!({"ok":true}))
    })())
}

/// Delete the full task family and all its local records in one transaction.
/// Running work must stop first, so background writers cannot recreate history.
pub fn delete(conn: &mut Connection, id: &str) -> Result<Vec<String>> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut stmt = tx.prepare("WITH RECURSIVE family(id) AS (SELECT id FROM agent_tasks WHERE id=?1 UNION SELECT t.id FROM agent_tasks t JOIN family f ON t.parent_task_id=f.id) SELECT id FROM family")?;
    let ids = stmt
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    ensure!(!ids.is_empty(), "会话不存在");
    for id in &ids {
        let status: String =
            tx.query_row("SELECT status FROM agent_tasks WHERE id=?1", [id], |r| {
                r.get(0)
            })?;
        ensure!(
            !matches!(status.as_str(), "running" | "cancelling"),
            "请先停止会话及其子任务再删除"
        );
    }
    // Several legacy runtime tables predate foreign keys. Remove their records
    // explicitly as well as the tables that already declare cascading deletes.
    let mut stmt = tx.prepare(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT GLOB 'sqlite_*'",
    )?;
    let tables = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    if tables.iter().any(|table| table == "agent_delegates")
        && tables
            .iter()
            .any(|table| table == "agent_delegate_executors")
    {
        for id in &ids {
            tx.execute("DELETE FROM agent_delegate_executors WHERE agent_id IN (SELECT id FROM agent_delegates WHERE task_id=?1)", [id])?;
        }
    }
    for table in tables.iter().filter(|t| t.as_str() != "agent_tasks") {
        let quoted = format!("\"{}\"", table.replace('"', "\"\""));
        let mut stmt = tx.prepare(&format!("PRAGMA table_info({quoted})"))?;
        let columns = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        for column in ["task_id", "host_task_id"] {
            if columns.iter().any(|c| c == column) {
                for id in &ids {
                    tx.execute(&format!("DELETE FROM {quoted} WHERE {column}=?1"), [id])?;
                }
            }
        }
    }
    for id in &ids {
        tx.execute("DELETE FROM agent_tasks WHERE id=?1", [id])?;
    }
    tx.commit()?;
    Ok(ids)
}
fn remove_session_cad_out(root: &FsPath, id: &str) {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return;
    }
    let cad_root = root.join("cad_out");
    let target = cad_root.join(id);
    let Ok(meta) = std::fs::symlink_metadata(&target) else {
        return;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return;
    }
    let (Ok(canon_root), Ok(canon_target)) = (cad_root.canonicalize(), target.canonicalize()) else {
        return;
    };
    if canon_target.parent() == Some(canon_root.as_path()) {
        let _ = std::fs::remove_dir_all(&canon_target);
    }
}

pub async fn delete_session(
    State(state): State<AgentServiceState>,
    Path(id): Path<String>,
) -> Response {
    if state.cancellations.lock().await.contains_key(&id) {
        return response(Err(anyhow::anyhow!("请等待会话停止后再删除")));
    }
    let root = state.workspace.root().to_path_buf();
    match tokio::task::spawn_blocking(move || {
        let ids = delete(&mut agent_service::open_db(&root)?, &id)?;
        // A deleted chat's module folder and scoped CAD outputs go with it.
        for id in &ids {
            crate::runtime::single_agent::modules::remove(&root, id);
            remove_session_cad_out(&root, id);
        }
        Ok(json!({"deleted":ids}))
    })
    .await
    {
        Ok(result) => response(result),
        Err(error) => response(Err(error.into())),
    }
}

// ---------- Chat history and material browsing ----------
/// The events a person means by "聊天记录": what they typed and what the model
/// answered. Tool traffic sits in the same table and would drown the search.
const MESSAGE_KINDS: &str = "'user/message','assistant/message','user/interjection'";
/// One dialog query never needs more candidate rows than this in memory; the
/// bound also keeps a content search over a huge state database predictable.
const SCAN_LIMIT: usize = 20_000;
/// Answers are stored whole, but a dialog row only ever shows a preview, and one
/// opened hit is read in full.
const TEXT_LIMIT: usize = 8_000;
/// Visual products that are just copies of an upload; the upload row already
/// represents them, so listing both would show one picture twice.
const UPLOAD_COPY_SOURCES: &[&str] = &["user_attachment", "user_pdf", "attachment"];

/// Plain one-line text of a message, cut to max_chars characters.
fn collapse(text: &str, chars: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= chars {
        return flat;
    }
    let mut out: String = flat.chars().take(chars).collect();
    out.push('…');
    out
}

/// The local day's bounds in the millisecond clock the state database uses.
fn day_bounds(date: &str) -> Result<(i64, i64)> {
    let text = date.trim();
    let day = NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .with_context(|| format!("{text} is not a YYYY-MM-DD date"))?;
    let midnight = |day: NaiveDate| {
        day.and_hms_opt(0, 0, 0)
            .and_then(|naive| naive.and_local_timezone(Local).earliest())
            .map(|moment| moment.timestamp_millis())
            .context("the local day has no midnight")
    };
    Ok((
        midnight(day)?,
        midnight(day.succ_opt().context("the calendar has no next day")?)?,
    ))
}

fn trim_option(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

/// The half-open millisecond window a dialog request asks for, if any.
fn time_window(
    date: Option<&str>,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<Option<(i64, i64)>> {
    if let Some(date) = trim_option(date) {
        return day_bounds(date).map(Some);
    }
    let start = match trim_option(from) {
        Some(from) => Some(day_bounds(from)?.0),
        None => None,
    };
    let end = match trim_option(to) {
        Some(to) => Some(day_bounds(to)?.1),
        None => None,
    };
    Ok(match (start, end) {
        (None, None) => None,
        (start, end) => Some((start.unwrap_or(i64::MIN), end.unwrap_or(i64::MAX))),
    })
}

/// A LIKE pattern that matches the query as plain text, not as wildcards.
fn like_pattern(query: &str) -> String {
    format!(
        "%{}%",
        query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

/// Optional tables: a state database only grows them once the feature that owns
/// them has been used, so an unfilled store must read as empty, not as an error.
fn has_table(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name],
        |r| r.get::<_, bool>(0),
    )?)
}
fn local_day(timestamp: i64) -> Option<String> {
    Local
        .timestamp_millis_opt(timestamp)
        .single()
        .map(|moment| moment.format("%Y-%m-%d").to_string())
}

/// Where a row without its own message lands: the turn, the message and the
/// moment it belongs to.
#[derive(Clone, Copy)]
struct Anchor {
    seq: i64,
    turn: i64,
    time: i64,
}

/// Every message of one conversation in sequence order, for anchoring pictures,
/// files and captured images onto the turn that produced them.
fn message_anchors(conn: &Connection, task: &str) -> Result<Vec<(i64, i64, Anchor)>> {
    let mut stmt = conn.prepare(
        "SELECT seq,timestamp,data FROM agent_task_events WHERE task_id=?1 AND kind IN ('user/message','assistant/message') ORDER BY seq",
    )?;
    let rows = stmt
        .query_map([task], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(seq, time, data)| {
            let turn = serde_json::from_str::<Value>(&data)
                .ok()
                .and_then(|value| value["turn"].as_i64())
                .unwrap_or(0);
            (time, seq, Anchor { seq, turn, time })
        })
        .collect())
}

/// The last message at or before the given moment, so an artifact without a turn
/// lands next to what was being discussed when it appeared.
fn anchor_at(anchors: &[(i64, i64, Anchor)], time: i64) -> Option<Anchor> {
    let mut found = anchors.first().map(|row| row.2);
    for (at, _, anchor) in anchors {
        if *at > time {
            break;
        }
        found = Some(*anchor);
    }
    found
}

/// Loads each conversation's message list once per request.
struct Anchors<'a> {
    conn: &'a Connection,
    loaded: std::collections::HashMap<String, Vec<(i64, i64, Anchor)>>,
}

impl<'a> Anchors<'a> {
    fn new(conn: &'a Connection) -> Self {
        Self {
            conn,
            loaded: std::collections::HashMap::new(),
        }
    }

    fn list(&mut self, task: &str) -> Result<&Vec<(i64, i64, Anchor)>> {
        if !self.loaded.contains_key(task) {
            let rows = message_anchors(self.conn, task)?;
            self.loaded.insert(task.to_owned(), rows);
        }
        self.loaded.get(task).context("anchor list missing")
    }

    /// The first message of a turn: the prompt that started it.
    fn of_turn(&mut self, task: &str, turn: i64) -> Result<Option<Anchor>> {
        Ok(self
            .list(task)?
            .iter()
            .find(|row| row.2.turn == turn)
            .map(|row| row.2))
    }

    fn by_time(&mut self, task: &str, time: i64) -> Result<Option<Anchor>> {
        Ok(anchor_at(self.list(task)?, time))
    }
}

#[derive(Deserialize)]
pub struct HistoryMessagesQuery {
    task_id: Option<String>,
    q: Option<String>,
    date: Option<String>,
    from: Option<String>,
    to: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

/// One page of chat messages, newest first, optionally across every conversation.
pub async fn history_messages(
    State(state): State<AgentServiceState>,
    axum::extract::Query(query): axum::extract::Query<HistoryMessagesQuery>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    let result = tokio::task::spawn_blocking(move || messages(&root, &query)).await;
    response(result.unwrap_or_else(|error| Err(anyhow::anyhow!("history query aborted: {error}"))))
}

fn messages(root: &FsPath, query: &HistoryMessagesQuery) -> Result<Value> {
    let conn = agent_service::open_db(root)?;
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let offset = query.offset.unwrap_or(0);
    let needle = trim_option(query.q.as_deref());
    let window = time_window(
        query.date.as_deref(),
        query.from.as_deref(),
        query.to.as_deref(),
    )?;
    let task = trim_option(query.task_id.as_deref());

    let mut clause = String::new();
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(task) = task {
        clause.push_str(" AND e.task_id=?");
        values.push(rusqlite::types::Value::Text(task.to_owned()));
    }
    if let Some((start, end)) = window {
        clause.push_str(" AND e.timestamp>=? AND e.timestamp<?");
        values.push(rusqlite::types::Value::Integer(start));
        values.push(rusqlite::types::Value::Integer(end));
    }
    if let Some(needle) = needle {
        // The pattern narrows the scan; the exact text check below decides.
        clause.push_str(" AND e.data LIKE ? ESCAPE '\\'");
        values.push(rusqlite::types::Value::Text(like_pattern(needle)));
    }
    let where_sql = format!("WHERE e.kind IN ({MESSAGE_KINDS}){clause}");

    let mut stmt = conn.prepare(&format!(
        "SELECT e.task_id,e.seq,e.timestamp,e.kind,e.data,
                COALESCE(NULLIF(m.title,''),NULLIF(t.prompt,''),'')
         FROM agent_task_events e
         LEFT JOIN agent_session_meta m ON m.task_id=e.task_id
         LEFT JOIN agent_tasks t ON t.id=e.task_id
         {where_sql}
         ORDER BY e.timestamp DESC,e.seq DESC LIMIT {}",
        if needle.is_some() {
            SCAN_LIMIT
        } else {
            limit + offset
        }
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut items = Vec::new();
    let mut matched = 0;
    for (task_id, seq, timestamp, kind, data, title) in rows {
        let data: Value = serde_json::from_str(&data).unwrap_or_default();
        let text = event_text(&data);
        let snippet = match needle {
            Some(needle) => match snippet(&text, needle, 44) {
                Some(snippet) => snippet,
                // LIKE also hits JSON keys and escapes; keep only real text.
                None => continue,
            },
            None => collapse(&text, 200),
        };
        matched += 1;
        if needle.is_some() && matched <= offset {
            continue;
        }
        if items.len() >= limit {
            continue;
        }
        items.push(json!({
            "task_id": task_id,
            "task_title": title,
            // The transcript keys its rows by event kind and sequence, so the
            // dialog can name the exact row it wants to reveal.
            "key": format!("{kind}:{seq}"),
            "seq": seq,
            "turn": data["turn"].as_i64().unwrap_or(0),
            "role": if kind == "assistant/message" { "assistant" } else { "user" },
            "timestamp": timestamp,
            "snippet": snippet,
            "text": collapse(&text, TEXT_LIMIT),
            "attachments": attachment_names(&data),
        }));
    }
    let total = match needle {
        Some(_) => matched as i64,
        None => conn.query_row(
            &format!("SELECT COUNT(*) FROM agent_task_events e {where_sql}"),
            rusqlite::params_from_iter(values.iter()),
            |r| r.get::<_, i64>(0),
        )?,
    };
    Ok(json!({"total": total, "items": items}))
}

/// Attachment names carried by a user message, so a picture-only message still
/// reads as something in the dialog.
fn attachment_names(data: &Value) -> Vec<Value> {
    data["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["attachment"]["name"].as_str())
        .map(|name| json!(name))
        .collect()
}

#[derive(Deserialize)]
pub struct HistoryMediaQuery {
    task_id: Option<String>,
    kind: Option<String>,
    q: Option<String>,
    date: Option<String>,
    from: Option<String>,
    to: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

/// One page of pictures or files, newest first, across one or every conversation.
pub async fn history_media(
    State(state): State<AgentServiceState>,
    axum::extract::Query(query): axum::extract::Query<HistoryMediaQuery>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    let result = tokio::task::spawn_blocking(move || media(&root, &query)).await;
    response(result.unwrap_or_else(|error| Err(anyhow::anyhow!("history query aborted: {error}"))))
}

fn media(root: &FsPath, query: &HistoryMediaQuery) -> Result<Value> {
    let conn = agent_service::open_db(root)?;
    let files_wanted = query.kind.as_deref() == Some("files");
    let limit = query.limit.unwrap_or(80).clamp(1, 200);
    let offset = query.offset.unwrap_or(0);
    let needle = trim_option(query.q.as_deref());
    let window = time_window(
        query.date.as_deref(),
        query.from.as_deref(),
        query.to.as_deref(),
    )?;
    let task = trim_option(query.task_id.as_deref());

    let mut items = if files_wanted {
        file_items(&conn, task)?
    } else {
        image_items(&conn, task)?
    };
    if let Some((start, end)) = window {
        items.retain(|item| {
            item["timestamp"]
                .as_i64()
                .is_some_and(|time| time >= start && time < end)
        });
    }
    if let Some(needle) = needle {
        let needle = needle.to_lowercase();
        items.retain(|item| {
            ["label", "name", "path", "task_title"]
                .iter()
                .filter_map(|key| item[*key].as_str())
                .any(|text| text.to_lowercase().contains(&needle))
        });
    }
    // Newest first, so the dialog opens on what just happened.
    items.sort_by(|a, b| {
        b["timestamp"]
            .as_i64()
            .unwrap_or_default()
            .cmp(&a["timestamp"].as_i64().unwrap_or_default())
    });
    let total = items.len();
    Ok(json!({
        "total": total,
        "items": items.into_iter().skip(offset).take(limit).collect::<Vec<_>>(),
    }))
}

/// Pictures: what the user attached plus what the model saw or drew.
fn image_items(conn: &Connection, task: Option<&str>) -> Result<Vec<Value>> {
    let mut anchors = Anchors::new(conn);
    let mut items = Vec::new();
    if has_table(conn, "agent_attachments")? {
        items.extend(uploaded_images(&mut anchors, conn, task)?);
    }
    if has_table(conn, "agent_visual_artifacts")? {
        items.extend(captured_images(&mut anchors, conn, task)?);
    }
    Ok(items)
}

/// Pictures the user attached: the bytes live under a per-conversation receipt.
fn uploaded_images(
    anchors: &mut Anchors<'_>,
    conn: &Connection,
    task: Option<&str>,
) -> Result<Vec<Value>> {
    let filter = if task.is_some() {
        " AND a.task_id=?1"
    } else {
        ""
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT a.task_id,a.receipt,a.reference,a.turn,
                COALESCE(NULLIF(m.title,''),NULLIF(t.prompt,''),'')
         FROM agent_attachments a
         LEFT JOIN agent_session_meta m ON m.task_id=a.task_id
         LEFT JOIN agent_tasks t ON t.id=a.task_id
         WHERE (a.media_type LIKE 'image/%' OR a.image_artifact IS NOT NULL){filter}
         ORDER BY a.rowid DESC"
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(task.into_iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut items = Vec::new();
    for (task_id, receipt, reference, turn, title) in rows {
        let reference: Value = serde_json::from_str(&reference).unwrap_or_default();
        let anchor = match turn {
            Some(turn) => anchors.of_turn(&task_id, turn)?,
            None => None,
        };
        let anchor = match anchor {
            Some(anchor) => Some(anchor),
            None => anchors.list(&task_id)?.last().map(|row| row.2),
        };
        let url = format!("/agent/tasks/{task_id}/attachments/{receipt}");
        items.push(json!({
            "source": "upload",
            "url": url,
            "thumb_url": url,
            "label": reference["name"].as_str().unwrap_or("图片"),
            "bytes": reference["bytes"].as_i64(),
            "timestamp": anchor.map(|anchor| anchor.time).unwrap_or_default(),
            "turn": anchor.map(|anchor| anchor.turn).unwrap_or_default(),
            "seq": anchor.map(|anchor| anchor.seq).unwrap_or_default(),
            "task_id": task_id,
            "task_title": title,
        }));
    }
    Ok(items)
}

/// Pictures the agent captured or drew: browser screenshots, generations and
/// plugin renders. Copies of an upload are skipped; that upload has its own row.
fn captured_images(
    anchors: &mut Anchors<'_>,
    conn: &Connection,
    task: Option<&str>,
) -> Result<Vec<Value>> {
    let filter = if task.is_some() {
        " AND v.task_id=?1"
    } else {
        ""
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT v.task_id,v.artifact_id,v.metadata,
                COALESCE(NULLIF(m.title,''),NULLIF(t.prompt,''),'')
         FROM agent_visual_artifacts v
         LEFT JOIN agent_session_meta m ON m.task_id=v.task_id
         LEFT JOIN agent_tasks t ON t.id=v.task_id
         WHERE 1=1{filter}
         ORDER BY v.rowid DESC"
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(task.into_iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut items = Vec::new();
    for (task_id, artifact_id, metadata, title) in rows {
        let metadata: Value = serde_json::from_str(&metadata).unwrap_or_default();
        let source = metadata["source"].as_str().unwrap_or_default();
        if UPLOAD_COPY_SOURCES.contains(&source) {
            continue;
        }
        let captured = metadata["captured_at"].as_i64().unwrap_or_default();
        let anchor = anchors.by_time(&task_id, captured)?;
        let url = metadata["image_url"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| {
                format!("/agent/tasks/{task_id}/visual-artifacts/{artifact_id}/image")
            });
        items.push(json!({
            "source": "artifact",
            "url": url,
            "thumb_url": url,
            "label": artifact_label(source),
            "artifact_id": artifact_id,
            "width": metadata["width"].as_i64(),
            "height": metadata["height"].as_i64(),
            "timestamp": anchor.map(|anchor| anchor.time).unwrap_or(captured),
            "turn": anchor.map(|anchor| anchor.turn).unwrap_or_default(),
            "seq": anchor.map(|anchor| anchor.seq).unwrap_or_default(),
            "task_id": task_id,
            "task_title": title,
        }));
    }
    Ok(items)
}
/// A short Chinese name for where a picture came from: the store records the
/// tool that produced it, which is the only thing the reader needs to know.
fn artifact_label(source: &str) -> &'static str {
    if source.contains("screenshot") {
        "截图"
    } else if source.contains("generate_image") {
        "AI 生成图"
    } else if source.contains("register_image") {
        "本地图片"
    } else if source == "plugin_page" {
        "插件渲染图"
    } else if source == "analysis_sheet" {
        "拼图分析"
    } else {
        "视觉产物"
    }
}

/// Files: what the user attached plus what the agent changed in the workspace.
fn file_items(conn: &Connection, task: Option<&str>) -> Result<Vec<Value>> {
    let mut anchors = Anchors::new(conn);
    let mut items = Vec::new();
    if has_table(conn, "agent_attachments")? {
        items.extend(uploaded_files(&mut anchors, conn, task)?);
    }
    if has_table(conn, "agent_file_changes")? {
        items.extend(changed_files(&mut anchors, conn, task)?);
    }
    Ok(items)
}

/// Non-picture attachments: documents the user handed to the conversation.
fn uploaded_files(
    anchors: &mut Anchors<'_>,
    conn: &Connection,
    task: Option<&str>,
) -> Result<Vec<Value>> {
    let filter = if task.is_some() {
        " AND a.task_id=?1"
    } else {
        ""
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT a.task_id,a.receipt,a.reference,a.media_type,a.turn,
                COALESCE(NULLIF(m.title,''),NULLIF(t.prompt,''),'')
         FROM agent_attachments a
         LEFT JOIN agent_session_meta m ON m.task_id=a.task_id
         LEFT JOIN agent_tasks t ON t.id=a.task_id
         WHERE a.media_type NOT LIKE 'image/%' AND a.image_artifact IS NULL{filter}
         ORDER BY a.rowid DESC"
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(task.into_iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut items = Vec::new();
    for (task_id, receipt, reference, media_type, turn, title) in rows {
        let reference: Value = serde_json::from_str(&reference).unwrap_or_default();
        let anchor = match turn {
            Some(turn) => anchors.of_turn(&task_id, turn)?,
            None => None,
        };
        let name = reference["name"].as_str().unwrap_or("附件").to_owned();
        items.push(json!({
            "source": "upload",
            "name": name,
            "path": name,
            "media_type": media_type,
            "bytes": reference["bytes"].as_i64(),
            "download_url": format!("/agent/tasks/{task_id}/attachments/{receipt}"),
            "timestamp": anchor.map(|anchor| anchor.time).unwrap_or_default(),
            "turn": anchor.map(|anchor| anchor.turn).unwrap_or_default(),
            "seq": anchor.map(|anchor| anchor.seq).unwrap_or_default(),
            "task_id": task_id,
            "task_title": title,
        }));
    }
    Ok(items)
}

/// Workspace files the agent created, edited or deleted, with their line counts.
fn changed_files(
    anchors: &mut Anchors<'_>,
    conn: &Connection,
    task: Option<&str>,
) -> Result<Vec<Value>> {
    let filter = if task.is_some() {
        " AND c.task_id=?1"
    } else {
        ""
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT c.task_id,c.turn,c.path,c.added,c.deleted,c.binary,c.after_exists,
                COALESCE(NULLIF(m.title,''),NULLIF(t.prompt,''),'')
         FROM agent_file_changes c
         LEFT JOIN agent_session_meta m ON m.task_id=c.task_id
         LEFT JOIN agent_tasks t ON t.id=c.task_id
         WHERE 1=1{filter}
         ORDER BY c.rowid DESC"
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(task.into_iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut items = Vec::new();
    for (task_id, turn, path, added, deleted, binary, after_exists, title) in rows {
        let anchor = anchors.of_turn(&task_id, turn)?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_owned();
        let download = format!(
            "/agent/tasks/{task_id}/workspace-file?path={}",
            url::form_urlencoded::byte_serialize(path.as_bytes()).collect::<String>()
        );
        items.push(json!({
            "source": "workspace_change",
            "name": name,
            "path": path,
            "added": added,
            "deleted": deleted,
            "binary": binary == 1,
            "removed": after_exists == 0,
            "download_url": download,
            "timestamp": anchor.map(|anchor| anchor.time).unwrap_or_default(),
            "turn": turn,
            "seq": anchor.map(|anchor| anchor.seq).unwrap_or_default(),
            "task_id": task_id,
            "task_title": title,
        }));
    }
    Ok(items)
}

#[derive(Deserialize)]
pub struct HistoryDatesQuery {
    task_id: Option<String>,
    month: Option<String>,
}

/// The calendar behind the date tab: which days hold messages, and which months
/// hold anything at all.
pub async fn history_dates(
    State(state): State<AgentServiceState>,
    axum::extract::Query(query): axum::extract::Query<HistoryDatesQuery>,
) -> Response {
    let root = state.workspace.root().to_path_buf();
    let result = tokio::task::spawn_blocking(move || dates(&root, &query)).await;
    response(result.unwrap_or_else(|error| Err(anyhow::anyhow!("history query aborted: {error}"))))
}

fn dates(root: &FsPath, query: &HistoryDatesQuery) -> Result<Value> {
    let conn = agent_service::open_db(root)?;
    let task = trim_option(query.task_id.as_deref());
    let filter = if task.is_some() { " AND task_id=?1" } else { "" };
    let mut stmt = conn.prepare(&format!(
        "SELECT timestamp FROM agent_task_events WHERE kind IN ({MESSAGE_KINDS}){filter} ORDER BY timestamp DESC LIMIT {SCAN_LIMIT}"
    ))?;
    let stamps = stmt
        .query_map(rusqlite::params_from_iter(task.into_iter()), |r| {
            r.get::<_, i64>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut days: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for stamp in stamps {
        if let Some(day) = local_day(stamp) {
            *days.entry(day).or_default() += 1;
        }
    }
    let months = days
        .keys()
        .map(|day| day[..7].to_owned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let month = match trim_option(query.month.as_deref()) {
        Some(month) => month.to_owned(),
        // A calendar with no month of its own opens on the newest activity.
        None => months
            .last()
            .cloned()
            .unwrap_or_else(|| Local::now().format("%Y-%m").to_string()),
    };
    let entries = days
        .iter()
        .filter(|(day, _)| day.starts_with(&month))
        .map(|(day, count)| json!({"date": day, "count": count}))
        .collect::<Vec<_>>();
    Ok(json!({"month": month, "days": entries, "months": months}))
}

/// Conversations the agent may read, newest activity first.
pub fn list_sessions(root: &FsPath, args: &Value) -> Result<Value> {
    let conn = agent_service::open_db(root)?;
    let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 50);
    let needle = trim_option(args["query"].as_str());
    let workspace = trim_option(args["workspace"].as_str());
    let window = time_window(
        args["date"].as_str(),
        args["since"].as_str(),
        args["until"].as_str(),
    )?;
    let mut clause = String::new();
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    if let Some((start, end)) = window {
        clause.push_str(" AND t.created_at>=? AND t.created_at<?");
        values.push(rusqlite::types::Value::Integer(start));
        values.push(rusqlite::types::Value::Integer(end));
    }
    if let Some(workspace) = workspace {
        clause.push_str(" AND COALESCE(m.workspace,'')=?");
        values.push(rusqlite::types::Value::Text(workspace.to_owned()));
    }
    if let Some(needle) = needle {
        clause.push_str(" AND (t.prompt LIKE ? ESCAPE '\\' OR m.title LIKE ? ESCAPE '\\')");
        let pattern = like_pattern(needle);
        values.push(rusqlite::types::Value::Text(pattern.clone()));
        values.push(rusqlite::types::Value::Text(pattern));
    }
    // A store that has never held a picture or a tracked change reports zero
    // instead of failing the whole listing.
    let images = if has_table(&conn, "agent_attachments")? {
        "(SELECT COUNT(*) FROM agent_attachments a WHERE a.task_id=t.id AND (a.media_type LIKE 'image/%' OR a.image_artifact IS NOT NULL))"
    } else {
        "0"
    };
    let visuals = if has_table(&conn, "agent_visual_artifacts")? {
        "(SELECT COUNT(*) FROM agent_visual_artifacts v WHERE v.task_id=t.id
            AND v.metadata NOT LIKE '%\"source\":\"user_attachment\"%'
            AND v.metadata NOT LIKE '%\"source\":\"user_pdf\"%'
            AND v.metadata NOT LIKE '%\"source\":\"attachment\"%')"
    } else {
        "0"
    };
    let changes = if has_table(&conn, "agent_file_changes")? {
        "(SELECT COUNT(*) FROM agent_file_changes c WHERE c.task_id=t.id)"
    } else {
        "0"
    };
    let from = format!(
        "FROM agent_tasks t
         LEFT JOIN agent_session_meta m ON m.task_id=t.id
         WHERE 1=1{clause}"
    );
    let mut stmt = conn.prepare(&format!(
        "SELECT t.id,
                COALESCE(NULLIF(m.title,''),NULLIF(t.prompt,''),''),
                COALESCE(m.workspace,''),t.status,t.created_at,t.updated_at,
                CASE WHEN COALESCE(m.kind,'code')='chat'
                      OR EXISTS(SELECT 1 FROM plugin_sessions p WHERE p.task_id=t.id)
                     THEN 'chat' ELSE 'code' END,
                (SELECT COUNT(*) FROM agent_task_events e WHERE e.task_id=t.id AND e.kind IN ({MESSAGE_KINDS})),
                {images} + {visuals},
                {changes}
         {from}
         ORDER BY t.updated_at DESC LIMIT {limit}"
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values.iter()), |r| {
            Ok(json!({
                "task_id": r.get::<_, String>(0)?,
                "title": r.get::<_, String>(1)?,
                "workspace": r.get::<_, String>(2)?,
                "status": r.get::<_, String>(3)?,
                "kind": r.get::<_, String>(6)?,
                "created_at": r.get::<_, i64>(4)?,
                "updated_at": r.get::<_, i64>(5)?,
                "message_count": r.get::<_, i64>(7)?,
                "image_count": r.get::<_, i64>(8)?,
                "file_count": r.get::<_, i64>(9)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) {from}"),
        rusqlite::params_from_iter(values.iter()),
        |r| r.get(0),
    )?;
    Ok(json!({"sessions": rows, "total": total}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_project_requires_opt_in_and_cloud_mode() {
        let input: ProjectInput = serde_json::from_value(json!({"path":"existing"})).unwrap();
        assert!(!input.create_directory);
        let root = tempfile::tempdir().unwrap();
        for mode in [None, Some("desktop"), Some("isolated")] {
            assert!(create_cloud_project_dir(root.path(), "new", mode).is_err());
        }
        assert!(!root.path().join("new").exists());
    }

    #[test]
    fn cloud_project_creates_only_a_fresh_direct_child() {
        let root = tempfile::tempdir().unwrap();
        let create = |name: &str| create_cloud_project_dir(root.path(), name, Some("cloud"));
        let path = create("示例 project.v2").unwrap();
        assert_eq!(path, root.path().canonicalize().unwrap().join("示例 project.v2"));
        assert!(path.is_dir());
        assert!(create("示例 project.v2").is_err());
        std::fs::write(root.path().join("file"), "keep").unwrap();
        assert!(create("file").is_err());
    }

    #[test]
    fn cloud_project_rejects_paths_and_reserved_names() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        for name in [
            "", " ", ".", "..", "../escape", r"..\escape", "a/b", r"a\b", "a/", "/",
            r"C:\", "C:relative", r"\\server\share", "a:b", "a*", "a\0b", "a.", "a ",
            "con", "PRN.txt", "NUL .zip", "aux", "COM1.log", "lpt9", "COM¹", "CONOUT$",
        ] {
            assert!(create_cloud_project_dir(&root, name, Some("cloud")).is_err(), "{name:?}");
        }
        assert!(!tmp.path().join("escape").exists());
        assert_eq!(root.read_dir().unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn cloud_project_rejects_live_and_dangling_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        for (name, target) in [("live", outside.path().to_owned()), ("dangling", outside.path().join("missing"))] {
            let link = root.path().join(name);
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(create_cloud_project_dir(root.path(), name, Some("cloud")).is_err());
            assert_eq!(link.read_link().unwrap(), target);
        }
        assert!(!outside.path().join("missing").exists());
    }

    #[test]
    fn content_search_snippets_center_on_the_match() {
        let text = "上次改 pptx 导图的时候，把封面换成了蓝色背景，然后又调整了目录页。";
        assert_eq!(
            snippet(text, "PPTX 导图", 4).unwrap(),
            "上次改 pptx 导图的时候，…"
        );
        assert_eq!(snippet(text, "蓝色", 2).unwrap(), "…成了蓝色背景…");
        assert!(snippet(text, "不存在", 4).is_none());
        let data = json!({"message":{"content":[{"type":"text","text":"封面换成蓝色"}]}});
        assert_eq!(event_text(&data), "封面换成蓝色");
    }
    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE agent_tasks(id TEXT PRIMARY KEY,status TEXT,parent_task_id TEXT,permission_mode TEXT);
            CREATE TABLE plugin_sessions(task_id TEXT PRIMARY KEY,plugin_id TEXT);
            CREATE TABLE agent_task_events(task_id TEXT,seq INTEGER);
            CREATE TABLE agent_runtime_windows(task_id TEXT,scope TEXT,state TEXT);
            CREATE TABLE ppt_session_jobs(host_task_id TEXT,remote_task_id TEXT);
            CREATE TABLE agent_attachments(task_id TEXT,receipt TEXT);
            CREATE TABLE agent_delegates(id TEXT,task_id TEXT);
            CREATE TABLE agent_delegate_executors(agent_id TEXT);",
        )
        .unwrap();
        schema(&conn, FsPath::new("/projects/current")).unwrap();
        conn
    }
    #[test]
    fn desktop_removes_only_unused_legacy_default_once() {
        let conn = db();
        let root = FsPath::new("/projects/current");
        schema_with_default_project(&conn, root, false).unwrap();
        assert_eq!(conn.query_row("SELECT count(*) FROM agent_projects", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        conn.execute("INSERT INTO agent_projects(path,title) VALUES ('/projects/current','current')", []).unwrap();
        schema_with_default_project(&conn, root, false).unwrap();
        assert_eq!(conn.query_row("SELECT count(*) FROM agent_projects", [], |r| r.get::<_, i64>(0)).unwrap(), 1);

        let used = db();
        used.execute("INSERT INTO agent_tasks(id,status,parent_task_id) VALUES ('old','completed',NULL)", []).unwrap();
        schema_with_default_project(&used, root, false).unwrap();
        assert_eq!(used.query_row("SELECT count(*) FROM agent_projects", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }
    #[test]
    fn deletes_descendants_and_legacy_records_without_touching_other_sessions() {
        let mut conn = db();
        conn.execute_batch("INSERT INTO agent_tasks(id,status,parent_task_id) VALUES ('root','completed',NULL),('child','completed','root'),('grandchild','failed','child'),('other','draft',NULL);
            INSERT INTO plugin_sessions VALUES ('root','ppt-master');
            INSERT INTO agent_runtime_windows VALUES ('child','main','{}'),('other','main','{}');
            INSERT INTO agent_task_events VALUES ('root',1),('grandchild',1),('other',1);
            INSERT INTO ppt_session_jobs VALUES ('root','remote');
            INSERT INTO agent_attachments VALUES ('child','receipt');
            INSERT INTO agent_delegates VALUES ('delegate','root');
            INSERT INTO agent_delegate_executors VALUES ('delegate');
            INSERT INTO agent_session_meta(task_id,title) VALUES ('root','Custom name');").unwrap();
        let deleted = delete(&mut conn, "root").unwrap();
        assert_eq!(deleted.len(), 3);
        for table in [
            "plugin_sessions",
            "ppt_session_jobs",
            "agent_attachments",
            "agent_session_meta",
            "agent_delegates",
            "agent_delegate_executors",
        ] {
            assert_eq!(
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(
            conn.query_row("SELECT id FROM agent_tasks", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "other"
        );
        assert_eq!(
            conn.query_row("SELECT task_id FROM agent_runtime_windows", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "other"
        );
        assert_eq!(
            conn.query_row("SELECT task_id FROM agent_task_events", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "other"
        );
    }
    #[test]
    fn active_descendant_rejects_deletion_atomically() {
        let mut conn = db();
        conn.execute_batch("INSERT INTO agent_tasks(id,status,parent_task_id) VALUES ('root','completed',NULL),('child','running','root'); INSERT INTO agent_task_events VALUES ('root',1);").unwrap();
        assert!(delete(&mut conn, "root").is_err());
        assert_eq!(
            conn.query_row("SELECT count(*) FROM agent_tasks", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM agent_task_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    #[test]
    fn removing_the_default_project_is_durable_and_does_not_delete_sessions() {
        let conn = db();
        conn.execute_batch(
            "INSERT INTO agent_tasks(id,status,parent_task_id) VALUES ('root','completed',NULL); DELETE FROM agent_projects;",
        )
        .unwrap();
        schema(&conn, FsPath::new("/projects/current")).unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM agent_projects", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        let task = decorate(
            &conn,
            FsPath::new("/projects/current"),
            json!({"task_id":"root"}),
        )
        .unwrap();
        assert_eq!(task["workspace"], "/projects/current");
    }
    #[test]
    fn classifies_chat_and_project_sessions_and_keeps_title_separate_from_prompt() {
        let conn = db();
        conn.execute_batch("INSERT INTO plugin_sessions VALUES ('plugin','ppt-master');
            INSERT INTO agent_session_meta(task_id,title,pinned,archived,workspace,kind) VALUES ('code','Renamed',1,0,'/projects/second','code'),('chat',NULL,0,0,NULL,'chat');").unwrap();
        let task = decorate(
            &conn,
            FsPath::new("/projects/current"),
            json!({"task_id":"code","prompt":"Original user request"}),
        )
        .unwrap();
        assert_eq!(task["title"], "Renamed");
        assert_eq!(task["prompt"], "Original user request");
        assert_eq!(task["workspace"], "/projects/second");
        assert_eq!(task["pinned"], true);
        for id in ["plugin", "chat"] {
            let chat = decorate(
                &conn,
                FsPath::new("/projects/current"),
                json!({"task_id":id}),
            )
            .unwrap();
            assert_eq!(chat["kind"], "chat");
            assert!(chat["workspace"].is_null());
        }
    }
    /// A throwaway workspace whose state database is created by the real schema.
    fn history_root(label: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("session-browser-{label}-{stamp}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Two conversations over two days, with a picture, a document and a tracked
    /// change, so every dialog tab has something real to read.
    fn seed_history(root: &FsPath) -> (i64, i64) {
        let (first, _) = day_bounds("2026-11-20").unwrap();
        let (second, _) = day_bounds("2026-11-22").unwrap();
        let conn = agent_service::open_db(root).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS agent_attachments(receipt TEXT PRIMARY KEY, task_id TEXT NOT NULL, attachment_id TEXT NOT NULL, reference TEXT NOT NULL, image_artifact TEXT, media_type TEXT NOT NULL, turn INTEGER, remote_scope TEXT, remote_path TEXT);
             CREATE TABLE IF NOT EXISTS agent_visual_artifacts(artifact_id TEXT PRIMARY KEY, task_id TEXT NOT NULL, metadata TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS agent_file_changes(task_id TEXT NOT NULL, turn INTEGER NOT NULL, path TEXT NOT NULL,
                before_exists INTEGER NOT NULL, before_bytes BLOB, after_exists INTEGER NOT NULL, after_bytes BLOB,
                added INTEGER NOT NULL, deleted INTEGER NOT NULL, binary INTEGER NOT NULL, coarse INTEGER NOT NULL,
                unavailable INTEGER NOT NULL, conflicted INTEGER NOT NULL DEFAULT 0, reverted INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(task_id,turn,path));",
        )
        .unwrap();
        let insert = |id: &str, prompt: &str, created: i64| {
            conn.execute(
                "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES (?1,?2,'fake','completed',?3,?3)",
                params![id, prompt, created],
            )
            .unwrap();
        };
        insert("deploy", "把服务部署到测试环境", first + 1_000);
        insert("report", "整理本季度的复盘稿", second + 1_000);
        conn.execute_batch(
            "INSERT INTO agent_session_meta(task_id,title,pinned,archived,workspace,kind) VALUES
                ('deploy','部署测试环境',0,0,'/projects/alpha','code'),
                ('report','季度复盘',0,0,'/projects/beta','code');",
        )
        .unwrap();
        let event = |task: &str, seq: i64, at: i64, kind: &str, data: Value| {
            conn.execute(
                "INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data) VALUES (?1,?2,?3,?4,?5)",
                params![task, seq, at, kind, data.to_string()],
            )
            .unwrap();
        };
        event("deploy", 1, first + 2_000, "user/message",
            json!({"turn":1,"message":{"role":"user","content":"把服务部署到测试环境，顺便看看端口"}}));
        event("deploy", 2, first + 3_000, "assistant/message",
            json!({"turn":1,"message":{"content":"已经部署完成，端口 3001 在监听。"}}));
        event("deploy", 3, first + 4_000, "tool/call",
            json!({"turn":1,"name":"exec_command","arguments":"{}"}));
        event("report", 1, second + 2_000, "user/message",
            json!({"turn":1,"message":{"role":"user","content":"整理本季度的复盘稿，重点讲端口迁移"}}));
        event("report", 2, second + 3_000, "assistant/message",
            json!({"turn":1,"message":{"content":"复盘稿已经写好，分成三部分。"}}));
        conn.execute_batch(&format!(
            "INSERT INTO agent_attachments(receipt,task_id,attachment_id,reference,media_type,turn) VALUES
                ('r-img','deploy','sha256:{0}','{{\"attachmentId\":\"sha256:{0}\",\"name\":\"topology.png\",\"bytes\":2048}}','image/png',1),
                ('r-doc','report','sha256:{1}','{{\"attachmentId\":\"sha256:{1}\",\"name\":\"review.docx\",\"bytes\":4096}}','application/vnd.openxmlformats-officedocument.wordprocessingml.document',1);
             INSERT INTO agent_visual_artifacts(artifact_id,task_id,metadata) VALUES
                ('visual-shot','deploy','{{\"source\":\"browser_screenshot\",\"captured_at\":{2},\"width\":1280,\"height\":720,\"image_url\":\"/agent/tasks/deploy/visual-artifacts/visual-shot/image\"}}'),
                ('visual-copy','deploy','{{\"source\":\"user_attachment\",\"captured_at\":{2}}}');
             INSERT INTO agent_file_changes(task_id,turn,path,before_exists,before_bytes,after_exists,after_bytes,added,deleted,binary,coarse,unavailable)
                VALUES ('deploy',1,'src/server/gateway.rs',1,X'00',1,X'01',12,3,0,0,0);",
            "a".repeat(64),
            "b".repeat(64),
            first + 3_500,
        ))
        .unwrap();
        (first, second)
    }

    fn items(value: &Value) -> &Vec<Value> {
        value["items"].as_array().unwrap()
    }

    fn listed(value: &Value) -> &Vec<Value> {
        value["sessions"].as_array().unwrap()
    }

    #[test]
    fn history_messages_scope_by_task_and_search_every_conversation() {
        let root = history_root("messages");
        seed_history(&root);
        let all = messages(
            &root,
            &HistoryMessagesQuery {
                task_id: None,
                q: None,
                date: None,
                from: None,
                to: None,
                limit: None,
                offset: None,
            },
        )
        .unwrap();
        // Tool traffic is not chat: only the two questions and two answers.
        assert_eq!(all["total"], 4);
        assert_eq!(items(&all).len(), 4);
        assert_eq!(items(&all)[0]["role"], "assistant");
        assert_eq!(items(&all)[0]["task_title"], "季度复盘");

        let scoped = messages(
            &root,
            &HistoryMessagesQuery {
                task_id: Some("deploy".to_owned()),
                q: None,
                date: None,
                from: None,
                to: None,
                limit: None,
                offset: None,
            },
        )
        .unwrap();
        assert_eq!(scoped["total"], 2);
        assert!(items(&scoped).iter().all(|row| row["task_id"] == "deploy"));

        // One word across every conversation, with a snippet around each hit.
        let found = messages(
            &root,
            &HistoryMessagesQuery {
                task_id: None,
                q: Some("端口".to_owned()),
                date: None,
                from: None,
                to: None,
                limit: None,
                offset: None,
            },
        )
        .unwrap();
        // Three messages mention the word: both halves of the deployment turn and
        // the review prompt that asks about the same subject.
        assert_eq!(found["total"], 3);
        assert!(items(&found)
            .iter()
            .all(|row| row["snippet"].as_str().is_some_and(|text| text.contains("端口"))));

        // A day narrows the same search to what happened on it.
        let dated = messages(
            &root,
            &HistoryMessagesQuery {
                task_id: None,
                q: Some("端口".to_owned()),
                date: Some("2026-11-20".to_owned()),
                from: None,
                to: None,
                limit: None,
                offset: None,
            },
        )
        .unwrap();
        assert_eq!(dated["total"], 2);
        assert!(items(&dated).iter().all(|row| row["task_id"] == "deploy"));
    }

    #[test]
    fn history_images_merge_uploads_and_captures_without_repeating_a_copy() {
        let root = history_root("images");
        seed_history(&root);
        let value = media(
            &root,
            &HistoryMediaQuery {
                task_id: None,
                kind: Some("images".to_owned()),
                q: None,
                date: None,
                from: None,
                to: None,
                limit: None,
                offset: None,
            },
        )
        .unwrap();
        let rows = items(&value);
        // The uploaded picture and the browser screenshot; the artifact copy of an
        // upload is the same picture and must not appear twice.
        assert_eq!(value["total"], 2);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|row| row["source"] == "upload" && row["label"] == "topology.png"));
        assert!(rows.iter().any(|row| row["source"] == "artifact"
            && row["label"] == "截图"
            && row["width"] == 1280));
        // Each picture points back at the turn it belongs to.
        for row in rows {
            assert_eq!(row["task_id"], "deploy");
            assert_eq!(row["turn"], 1);
            assert!(row["seq"].as_i64().unwrap() > 0);
            assert!(row["timestamp"].as_i64().unwrap() > 0);
        }
    }

    #[test]
    fn history_files_merge_uploads_and_workspace_changes() {
        let root = history_root("files");
        seed_history(&root);
        let value = media(
            &root,
            &HistoryMediaQuery {
                task_id: None,
                kind: Some("files".to_owned()),
                q: None,
                date: None,
                from: None,
                to: None,
                limit: None,
                offset: None,
            },
        )
        .unwrap();
        let rows = items(&value);
        assert_eq!(value["total"], 2);
        let upload = rows.iter().find(|row| row["source"] == "upload").unwrap();
        assert_eq!(upload["name"], "review.docx");
        assert_eq!(upload["task_id"], "report");
        assert_eq!(upload["download_url"], "/agent/tasks/report/attachments/r-doc");
        let change = rows
            .iter()
            .find(|row| row["source"] == "workspace_change")
            .unwrap();
        assert_eq!(change["name"], "gateway.rs");
        assert_eq!(change["path"], "src/server/gateway.rs");
        assert_eq!(change["added"], 12);
        assert_eq!(change["deleted"], 3);
        assert_eq!(change["removed"], false);
        assert!(change["download_url"]
            .as_str()
            .unwrap()
            .contains("workspace-file?path=src%2Fserver%2Fgateway.rs"));
    }

    #[test]
    fn history_dates_count_messages_per_local_day() {
        let root = history_root("dates");
        seed_history(&root);
        let value = dates(
            &root,
            &HistoryDatesQuery {
                task_id: None,
                month: Some("2026-11".to_owned()),
            },
        )
        .unwrap();
        assert_eq!(value["month"], "2026-11");
        assert_eq!(
            value["days"],
            json!([{"date":"2026-11-20","count":2},{"date":"2026-11-22","count":2}])
        );
        assert_eq!(value["months"], json!(["2026-11"]));

        let scoped = dates(
            &root,
            &HistoryDatesQuery {
                task_id: Some("report".to_owned()),
                month: None,
            },
        )
        .unwrap();
        assert_eq!(scoped["days"], json!([{"date":"2026-11-22","count":2}]));
    }

    #[test]
    fn list_sessions_reports_activity_and_filters_by_day_workspace_and_words() {
        let root = history_root("sessions");
        let (first, second) = seed_history(&root);
        let value = list_sessions(&root, &json!({})).unwrap();
        assert_eq!(value["total"], 2);
        let newest = listed(&value)[0].clone();
        assert_eq!(newest["task_id"], "report");
        assert_eq!(newest["title"], "季度复盘");
        assert_eq!(newest["workspace"], "/projects/beta");
        assert_eq!(newest["kind"], "code");
        assert_eq!(newest["status"], "completed");
        assert_eq!(newest["message_count"], 2);
        assert_eq!(newest["image_count"], 0);
        assert_eq!(newest["file_count"], 0);
        let deploy = listed(&value)
            .iter()
            .find(|row| row["task_id"] == "deploy")
            .unwrap();
        assert_eq!(deploy["image_count"], 2);
        assert_eq!(deploy["file_count"], 1);

        let words = list_sessions(&root, &json!({"query": "复盘"})).unwrap();
        assert_eq!(words["total"], 1);
        assert_eq!(listed(&words)[0]["task_id"], "report");

        let project = list_sessions(&root, &json!({"workspace": "/projects/alpha"})).unwrap();
        assert_eq!(project["total"], 1);
        assert_eq!(listed(&project)[0]["task_id"], "deploy");

        let day = list_sessions(&root, &json!({"date": "2026-11-20"})).unwrap();
        assert_eq!(day["total"], 1);
        assert_eq!(listed(&day)[0]["created_at"], first + 1_000);
        let window = list_sessions(&root, &json!({"since": "2026-11-21", "until": "2026-11-22"})).unwrap();
        assert_eq!(window["total"], 1);
        assert_eq!(listed(&window)[0]["created_at"], second + 1_000);

        // The limit is capped so one call cannot walk the whole state database.
        let capped = list_sessions(&root, &json!({"limit": 500})).unwrap();
        assert_eq!(listed(&capped).len(), 2);
    }

    #[test]
    fn session_apps_auto_tag_soft_delete_and_batch_decorate() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = agent_service::open_db(root).unwrap();
        conn.execute(
            "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('s1','hello','m','completed',10,20)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO agent_session_meta(task_id,title,pinned,archived,workspace,kind) VALUES ('s1','设计图',0,0,'/repo','code')",
            [],
        )
        .unwrap();

        assert_eq!(slot_id_for_tool("db__query"), Some("database"));
        assert_eq!(slot_id_for_tool("studio3d__add_objects"), Some("studio3d"));
        assert_eq!(slot_id_for_tool("design__focus_view"), Some("design"));

        record_auto_app_tag(root, "s1", "design", "tool:design__focus_view").unwrap();
        record_auto_app_tag(root, "s1", "db", "tool:db__query").unwrap();
        let batch = decorate_batch(&conn, root, vec![json!({"task_id": "s1"})]).unwrap();
        assert_eq!(batch[0]["apps"], json!(["design", "database"]));

        // Soft-delete `design` manually; subsequent auto-tag must NOT resurrect it.
        conn.execute(
            "UPDATE agent_session_apps SET removed_at=99 WHERE task_id='s1' AND slot_id='design'",
            [],
        )
        .unwrap();
        record_auto_app_tag(root, "s1", "design", "tool:design__paint_stroke").unwrap();
        let single = decorate(&conn, root, json!({"task_id": "s1"})).unwrap();
        assert_eq!(single["apps"], json!(["database"]));
    }

    #[test]
    fn remove_session_cad_out_deletes_only_safe_matching_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let target = root.join("cad_out").join("task_del_me");
        let sibling = root.join("cad_out").join("task_keep_me");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(target.join("a.dxf"), b"dxf").unwrap();
        std::fs::write(sibling.join("b.dxf"), b"dxf").unwrap();

        remove_session_cad_out(root, "../escape");
        remove_session_cad_out(root, "task_del_me");

        assert!(!target.exists(), "deleted session cad_out dir should be gone");
        assert!(sibling.exists(), "sibling session cad_out dir must remain");
    }
}
