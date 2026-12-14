//! Transactional and atomic persistence for external AI app imports.

use super::parsers::{
    ConflictStatus, ImportSourceId, ParsedSourceBundle, build_mcp_json_entry, normalize_slashes,
    project_key,
};
use anyhow::{Context, Result};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SourceImportRecord {
    pub last_imported_at: i64,
    pub imported_items: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewItemKind {
    McpStdio,
    Hook,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewItemStatus {
    Pending,
    Approved,
    Dismissed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingReviewItem {
    pub id: String,
    pub kind: ReviewItemKind,
    pub source: ImportSourceId,
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub target_id: Option<String>,
    pub status: ReviewItemStatus,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ImportState {
    #[serde(default)]
    pub sources: BTreeMap<ImportSourceId, SourceImportRecord>,
    #[serde(default)]
    pub pending_reviews: Vec<PendingReviewItem>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ImportSelection {
    #[serde(default)]
    pub mcp_ids: Vec<String>,
    #[serde(default)]
    pub project_ids: Vec<String>,
    #[serde(default)]
    pub session_ids: Vec<String>,
    #[serde(default)]
    pub rule_ids: Vec<String>,
    #[serde(default)]
    pub skill_ids: Vec<String>,
    #[serde(default)]
    pub hook_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ImportApplyReport {
    pub mcp_imported: usize,
    pub mcp_skipped: usize,
    pub projects_imported: usize,
    pub sessions_imported: usize,
    pub projects_skipped: usize,
    pub rules_imported: usize,
    pub rules_skipped: usize,
    pub skills_imported: usize,
    pub skills_skipped: usize,
    pub hooks_quarantined: usize,
    pub needs_attention_added: usize,
}

pub(crate) fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(crate) fn import_state_path(grow_config_dir: &Path) -> PathBuf {
    grow_config_dir.join("import-state.json")
}

pub(crate) fn load_import_state(grow_config_dir: &Path) -> Result<ImportState> {
    let path = import_state_path(grow_config_dir);
    if !path.is_file() {
        return Ok(ImportState::default());
    }
    let bytes = std::fs::read(&path)?;
    Ok(serde_json::from_slice(&bytes)?)
}

pub(crate) fn save_import_state(grow_config_dir: &Path, state: &ImportState) -> Result<()> {
    let path = import_state_path(grow_config_dir);
    write_secret_file(&path, &serde_json::to_vec_pretty(state)?)
}

pub(crate) fn write_secret_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub(crate) fn read_mcp_root(path: &Path) -> Result<Map<String, Value>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(err) => return Err(err.into()),
    };
    let root: Map<String, Value> = serde_json::from_slice(&bytes).context("MCP 配置无效")?;
    anyhow::ensure!(
        root.get("mcpServers").is_none_or(Value::is_object),
        "MCP 配置中的 mcpServers 不是对象"
    );
    Ok(root)
}

pub(crate) fn review_items(
    state: &ImportState,
    mcp: &Map<String, Value>,
) -> Vec<PendingReviewItem> {
    let mut pending: Vec<_> = state
        .pending_reviews
        .iter()
        .filter(|item| {
            item.kind == ReviewItemKind::Hook && item.status == ReviewItemStatus::Pending
        })
        .cloned()
        .collect();
    for (name, entry) in mcp {
        if entry["pending_review"] == true
            && let Ok(mut item) =
                serde_json::from_value::<PendingReviewItem>(entry["import_review"].clone())
            && item.status == ReviewItemStatus::Pending
        {
            item.target_id = Some(name.clone());
            pending.push(item);
        }
    }
    pending
}

pub(crate) fn existing_project_keys(workspace_root: &Path) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let Ok(conn) = crate::context::database::open_read_only(workspace_root) else {
        return keys;
    };
    let Ok(mut stmt) = conn.prepare("SELECT path FROM agent_projects") else {
        return keys;
    };
    if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
        for raw in rows.flatten() {
            keys.insert(project_key(&raw));
        }
    }
    keys
}

pub(crate) fn apply_bundle(
    source: ImportSourceId,
    bundle: &ParsedSourceBundle,
    selection: &ImportSelection,
    workspace_root: &Path,
    grow_config_dir: &Path,
    mcp_path: &Path,
) -> Result<(ImportApplyReport, ImportState)> {
    let mut report = ImportApplyReport::default();
    let mut state = load_import_state(grow_config_dir)?;
    let now = now_unix_secs();

    let sel_mcp: BTreeSet<&str> = selection.mcp_ids.iter().map(String::as_str).collect();
    let mut sel_proj: BTreeSet<&str> = selection.project_ids.iter().map(String::as_str).collect();
    let selected: Vec<_> = bundle
        .sessions
        .iter()
        .filter(|s| selection.session_ids.contains(&s.info.id))
        .collect();
    for session in &selected {
        if let Some(project) = bundle
            .projects
            .iter()
            .find(|p| p.path == session.info.workspace)
        {
            sel_proj.insert(&project.id);
        }
    }
    let sel_rule: BTreeSet<&str> = selection.rule_ids.iter().map(String::as_str).collect();
    let sel_skill: BTreeSet<&str> = selection.skill_ids.iter().map(String::as_str).collect();
    let sel_hook: BTreeSet<&str> = selection.hook_ids.iter().map(String::as_str).collect();

    // 1. MCP servers -> mcp-servers.json (new stdio servers default disabled & enter Needs attention)
    let mut mcp_root = if sel_mcp.is_empty() {
        Map::new()
    } else {
        read_mcp_root(mcp_path)?
    };
    let original_mcp = mcp_root.clone();
    let mut mcp_map = mcp_root
        .get("mcpServers")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let previous_ids =
        crate::server::skill_packages::mcp_packages::server_id_map(mcp_map.keys().cloned());
    for srv in &bundle.mcp_servers {
        if !sel_mcp.contains(srv.id.as_str()) {
            continue;
        }
        if mcp_map.contains_key(&srv.name) {
            report.mcp_skipped += 1;
            continue;
        }
        let mut entry = build_mcp_json_entry(&srv.raw_config, srv.requires_review);
        if srv.requires_review {
            let item = PendingReviewItem {
                id: format!("mcp:{}:{}", source.as_str(), srv.name),
                kind: ReviewItemKind::McpStdio,
                source,
                title: format!("MCP 服务 · {}", srv.name),
                detail: format!(
                    "{} · 环境变量键名 [{}]",
                    srv.command_summary,
                    srv.env_keys.join(", ")
                ),
                target_id: None,
                status: ReviewItemStatus::Pending,
                created_at: now,
            };
            entry["import_review"] = serde_json::to_value(item)?;
            report.needs_attention_added += 1;
        }
        mcp_map.insert(srv.name.clone(), entry);
        report.mcp_imported += 1;
    }
    let next_ids =
        crate::server::skill_packages::mcp_packages::server_id_map(mcp_map.keys().cloned());
    anyhow::ensure!(
        previous_ids
            .iter()
            .all(|(name, id)| next_ids.get(name) == Some(id)),
        "MCP 服务名称与现有服务冲突"
    );

    // 2. Projects -> agent_projects
    if !sel_proj.is_empty() {
        let mut conn = crate::server::agent_service::open_db(workspace_root)?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut keys = {
            let mut stmt = tx.prepare("SELECT path FROM agent_projects")?;
            stmt.query_map([], |row| row.get::<_, String>(0))?
                .map(|path| path.map(|raw| project_key(&raw)))
                .collect::<rusqlite::Result<BTreeSet<_>>>()?
        };
        for proj in &bundle.projects {
            if !sel_proj.contains(proj.id.as_str()) {
                continue;
            }
            if !proj.exists_on_disk {
                report.projects_skipped += 1;
                continue;
            }
            let Ok(canonical) = std::fs::canonicalize(&proj.path) else {
                report.projects_skipped += 1;
                continue;
            };
            if !canonical.is_dir() {
                report.projects_skipped += 1;
                continue;
            }
            let clean_path = normalize_slashes(&canonical);
            if !keys.insert(project_key(&clean_path)) {
                report.projects_skipped += 1;
                continue;
            }
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO agent_projects(path, title) VALUES (?1, ?2)",
                params![clean_path, proj.title],
            )?;
            if inserted > 0 {
                report.projects_imported += 1;
            } else {
                report.projects_skipped += 1;
            }
        }
        for session in selected {
            anyhow::ensure!(
                keys.contains(&project_key(&session.info.workspace)),
                "会话项目目录不可用"
            );
            report.sessions_imported += super::sessions::insert(&tx, session)?;
        }
        tx.commit()?;
    }

    // 3. Rules -> AGENTS.md or imported-rules/*.md (non-destructive merge)
    for rule in &bundle.rules {
        if !sel_rule.contains(rule.id.as_str()) {
            continue;
        }
        let marker = format!("<!-- QuickAgent-Imported: {} -->", rule.id);
        let original = crate::tools::file_edit::snapshot(&rule.target_path)?;
        let next_content = match &original {
            Some(existing_bytes) => {
                let existing =
                    std::str::from_utf8(existing_bytes).context("现有规则文件不是 UTF-8")?;
                if existing.contains(&marker) || rule.conflict == ConflictStatus::Exists {
                    report.rules_skipped += 1;
                    continue;
                }
                let sep = if existing.ends_with('\n') {
                    "\n"
                } else {
                    "\n\n"
                };
                format!(
                    "{existing}{sep}{marker}\n## Imported from {}\n\n{}\n",
                    source.display_name(),
                    rule.content.trim()
                )
            }
            None => {
                if let Some(parent) = rule.target_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                format!("{marker}\n{}\n", rule.content.trim())
            }
        };
        crate::tools::file_edit::commit(
            &rule.target_path,
            original.as_deref(),
            next_content.as_bytes(),
        )?;
        report.rules_imported += 1;
    }

    // 4. Skills -> ~/.agents/skills/<slug>/SKILL.md
    for skill in &bundle.skills {
        if !sel_skill.contains(skill.id.as_str()) {
            continue;
        }
        if skill.target_path.exists() {
            report.skills_skipped += 1;
            continue;
        }
        if let Some(parent) = skill.target_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let original = crate::tools::file_edit::snapshot(&skill.target_path)?;
        if original.is_some() {
            report.skills_skipped += 1;
            continue;
        }
        crate::tools::file_edit::commit(
            &skill.target_path,
            original.as_deref(),
            skill.content.as_bytes(),
        )?;
        report.skills_imported += 1;
    }

    // 5. Hooks -> quarantined in Needs attention (never auto-executed)
    for hook in &bundle.hooks {
        if !sel_hook.contains(hook.id.as_str()) {
            continue;
        }
        if !state.pending_reviews.iter().any(|r| r.id == hook.id) {
            state.pending_reviews.push(PendingReviewItem {
                id: hook.id.clone(),
                kind: ReviewItemKind::Hook,
                source,
                title: format!("{} · {} ({})", hook.source_label, hook.event, hook.matcher),
                detail: hook.command.clone(),
                target_id: None,
                status: ReviewItemStatus::Pending,
                created_at: now,
            });
            report.hooks_quarantined += 1;
            report.needs_attention_added += 1;
        }
    }

    let imported_items = report.mcp_imported
        + report.projects_imported
        + report.sessions_imported
        + report.rules_imported
        + report.skills_imported
        + report.hooks_quarantined;
    if report.mcp_imported > 0 {
        anyhow::ensure!(
            read_mcp_root(mcp_path)? == original_mcp,
            "MCP 配置已变更，请重新预览"
        );
        mcp_root.insert("mcpServers".to_owned(), Value::Object(mcp_map));
        write_secret_file(mcp_path, &serde_json::to_vec_pretty(&mcp_root)?)?;
    }
    if imported_items > 0 {
        let record = state.sources.entry(source).or_default();
        record.last_imported_at = now;
        record.imported_items += imported_items;
        save_import_state(grow_config_dir, &state)?;
    }
    Ok((report, state))
}
