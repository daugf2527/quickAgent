//! Kernel-resident Blueprint Observer daemon, SQLite state store, pure-JS parser,
//! and automatic lifecycle orchestration.
//!
//! Thick-kernel / thin-UI design:
//! - Observer config (`enabled`, `auto_inspect`, `auto_apply_blueprint`, model) and
//!   per-session links (`watched_task_id <-> observer_task_id`, dedup seq, suggestions,
//!   dismissed IDs) live durably in SQLite — zero `localStorage` dependency.
//! - Main task turn completions automatically wake the linked read-only Observer inside
//!   the Rust backend, even when no browser tab is open or the UI framework changes.
//! - Observer turn completions are parsed directly in Rust (`blueprint-js` pure JS blocks
//!   and legacy `blueprint-note` JSON) and deterministically auto-applied into the workspace
//!   `.quickagent/blueprint/` with full undo snapshots.

use super::{
    observer,
    observer_blueprint::{ObserverModulePayload, ObserverRelationPayload, ObserverSubmissionCreate},
    store::Store,
};
use crate::server::agent_service::{
    self, AgentServiceState, ContinueTaskRequest, PermissionMode, now, open_db, uuid_like,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

const OBSERVER_TITLE_PREFIX: &str = "[观察者] ";
const OBSERVER_COOLDOWN_MS: i64 = 45_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObserverConfig {
    pub enabled: bool,
    pub auto_inspect: bool,
    pub auto_apply_blueprint: bool,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub fast_mode: bool,
    #[serde(default)]
    pub updated_at: String,
}

impl Default for ObserverConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_inspect: true,
            auto_apply_blueprint: true,
            provider: None,
            model: None,
            reasoning_effort: None,
            fast_mode: false,
            updated_at: String::new(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct ObserverConfigPatch {
    pub enabled: Option<bool>,
    pub auto_inspect: Option<bool>,
    pub auto_apply_blueprint: Option<bool>,
    pub provider: Option<Option<String>>,
    pub model: Option<Option<String>>,
    pub reasoning_effort: Option<Option<String>>,
    pub fast_mode: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObserverSuggestionRecord {
    pub id: String,
    pub should_interject: bool,
    pub action: String,
    pub severity: String,
    pub title: String,
    pub reason: String,
    pub interject: String,
    pub source_seq: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ObserverLinkState {
    pub watched_task_id: String,
    pub observer_task_id: Option<String>,
    pub last_inspected_seq: i64,
    pub last_inspected_at: i64,
    pub last_applied_seq: i64,
    pub last_apply_notice: Option<String>,
    pub latest_suggestion: Option<ObserverSuggestionRecord>,
    pub dismissed_ids: Vec<String>,
    pub dismissed_titles: Vec<String>,
}

pub(crate) fn ensure_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS blueprint_observer_config (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            enabled INTEGER NOT NULL DEFAULT 0,
            auto_inspect INTEGER NOT NULL DEFAULT 1,
            auto_apply_blueprint INTEGER NOT NULL DEFAULT 1,
            provider TEXT,
            model TEXT,
            reasoning_effort TEXT,
            fast_mode INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE IF NOT EXISTS blueprint_observer_links (
            watched_task_id TEXT PRIMARY KEY,
            observer_task_id TEXT NOT NULL,
            last_inspected_seq INTEGER NOT NULL DEFAULT 0,
            last_inspected_at INTEGER NOT NULL DEFAULT 0,
            last_applied_seq INTEGER NOT NULL DEFAULT 0,
            last_apply_notice TEXT,
            last_suggestion_json TEXT,
            dismissed_ids_json TEXT NOT NULL DEFAULT '[]',
            dismissed_titles_json TEXT NOT NULL DEFAULT '[]',
            updated_at TEXT NOT NULL DEFAULT ''
        );",
    )?;
    Ok(())
}

pub(crate) fn load_config(state_root: &Path) -> Result<ObserverConfig> {
    let conn = open_db(state_root)?;
    load_config_conn(&conn)
}

fn load_config_conn(conn: &Connection) -> Result<ObserverConfig> {
    ensure_schema(conn)?;
    let row = conn
        .query_row(
            "SELECT enabled, auto_inspect, auto_apply_blueprint, provider, model, reasoning_effort, fast_mode, updated_at
             FROM blueprint_observer_config WHERE id = 1",
            [],
            |r| {
                Ok(ObserverConfig {
                    enabled: r.get::<_, i64>(0)? != 0,
                    auto_inspect: r.get::<_, i64>(1)? != 0,
                    auto_apply_blueprint: r.get::<_, i64>(2)? != 0,
                    provider: r.get::<_, Option<String>>(3)?.filter(|s| !s.trim().is_empty()),
                    model: r.get::<_, Option<String>>(4)?.filter(|s| !s.trim().is_empty()),
                    reasoning_effort: r
                        .get::<_, Option<String>>(5)?
                        .filter(|s| !s.trim().is_empty()),
                    fast_mode: r.get::<_, i64>(6)? != 0,
                    updated_at: r.get::<_, String>(7)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

pub(crate) fn update_config(state_root: &Path, patch: ObserverConfigPatch) -> Result<ObserverConfig> {
    let conn = open_db(state_root)?;
    ensure_schema(&conn)?;
    let mut cfg = load_config_conn(&conn)?;
    if let Some(v) = patch.enabled {
        cfg.enabled = v;
    }
    if let Some(v) = patch.auto_inspect {
        cfg.auto_inspect = v;
    }
    if let Some(v) = patch.auto_apply_blueprint {
        cfg.auto_apply_blueprint = v;
    }
    if let Some(v) = patch.provider {
        cfg.provider = v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    }
    if let Some(v) = patch.model {
        cfg.model = v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    }
    if let Some(v) = patch.reasoning_effort {
        cfg.reasoning_effort = v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    }
    if let Some(v) = patch.fast_mode {
        cfg.fast_mode = v;
    }
    cfg.updated_at = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO blueprint_observer_config
         (id, enabled, auto_inspect, auto_apply_blueprint, provider, model, reasoning_effort, fast_mode, updated_at)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
            enabled = excluded.enabled,
            auto_inspect = excluded.auto_inspect,
            auto_apply_blueprint = excluded.auto_apply_blueprint,
            provider = excluded.provider,
            model = excluded.model,
            reasoning_effort = excluded.reasoning_effort,
            fast_mode = excluded.fast_mode,
            updated_at = excluded.updated_at",
        params![
            i64::from(cfg.enabled),
            i64::from(cfg.auto_inspect),
            i64::from(cfg.auto_apply_blueprint),
            cfg.provider,
            cfg.model,
            cfg.reasoning_effort,
            i64::from(cfg.fast_mode),
            cfg.updated_at,
        ],
    )?;
    Ok(cfg)
}

pub(crate) fn load_link(state_root: &Path, watched_task_id: &str) -> Result<ObserverLinkState> {
    let conn = open_db(state_root)?;
    load_link_conn(&conn, watched_task_id)
}

fn load_link_conn(conn: &Connection, watched_task_id: &str) -> Result<ObserverLinkState> {
    ensure_schema(conn)?;
    let row = conn
        .query_row(
            "SELECT observer_task_id, last_inspected_seq, last_inspected_at, last_applied_seq,
                    last_apply_notice, last_suggestion_json, dismissed_ids_json, dismissed_titles_json
             FROM blueprint_observer_links WHERE watched_task_id = ?1",
            [watched_task_id],
            |r| {
                let obs_id: String = r.get(0)?;
                let last_inspected_seq: i64 = r.get(1)?;
                let last_inspected_at: i64 = r.get(2)?;
                let last_applied_seq: i64 = r.get(3)?;
                let last_apply_notice: Option<String> = r.get(4)?;
                let last_suggestion_json: Option<String> = r.get(5)?;
                let dismissed_ids_json: String = r.get(6)?;
                let dismissed_titles_json: String = r.get(7)?;
                Ok(ObserverLinkState {
                    watched_task_id: watched_task_id.to_owned(),
                    observer_task_id: (!obs_id.trim().is_empty()).then_some(obs_id),
                    last_inspected_seq,
                    last_inspected_at,
                    last_applied_seq,
                    last_apply_notice,
                    latest_suggestion: last_suggestion_json
                        .as_deref()
                        .and_then(|s| serde_json::from_str(s).ok()),
                    dismissed_ids: serde_json::from_str(&dismissed_ids_json).unwrap_or_default(),
                    dismissed_titles: serde_json::from_str(&dismissed_titles_json)
                        .unwrap_or_default(),
                })
            },
        )
        .optional()?;
    if let Some(mut link) = row {
        // Verify linked observer session still exists in agent_tasks.
        if let Some(ref obs_id) = link.observer_task_id {
            let exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM agent_tasks WHERE id = ?1)",
                    [obs_id],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if !exists {
                link.observer_task_id = None;
            }
        }
        return Ok(link);
    }
    // Fallback: check if an observer session already exists in agent_session_meta.
    let existing_obs: Option<String> = conn
        .query_row(
            "SELECT m.task_id FROM agent_session_meta m
             JOIN agent_tasks t ON t.id = m.task_id
             WHERE m.kind = 'observer' AND m.watched_task_id = ?1
             ORDER BY t.created_at DESC LIMIT 1",
            [watched_task_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(ObserverLinkState {
        watched_task_id: watched_task_id.to_owned(),
        observer_task_id: existing_obs,
        ..Default::default()
    })
}

pub(crate) fn dismiss_suggestion(
    state_root: &Path,
    watched_task_id: &str,
    suggestion_id: &str,
    title: Option<&str>,
) -> Result<ObserverLinkState> {
    let conn = open_db(state_root)?;
    ensure_schema(&conn)?;
    let mut link = load_link_conn(&conn, watched_task_id)?;
    let sid = suggestion_id.trim();
    if !sid.is_empty() && !link.dismissed_ids.iter().any(|x| x == sid) {
        link.dismissed_ids.push(sid.to_owned());
        if link.dismissed_ids.len() > 200 {
            let drain = link.dismissed_ids.len() - 200;
            link.dismissed_ids.drain(0..drain);
        }
    }
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty())
        && !link.dismissed_titles.iter().any(|x| x == t)
    {
        link.dismissed_titles.push(t.to_owned());
        if link.dismissed_titles.len() > 30 {
            let drain = link.dismissed_titles.len() - 30;
            link.dismissed_titles.drain(0..drain);
        }
    }
    let obs_id = link.observer_task_id.clone().unwrap_or_default();
    conn.execute(
        "INSERT INTO blueprint_observer_links
         (watched_task_id, observer_task_id, last_inspected_seq, last_inspected_at, last_applied_seq,
          last_apply_notice, last_suggestion_json, dismissed_ids_json, dismissed_titles_json, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(watched_task_id) DO UPDATE SET
            dismissed_ids_json = excluded.dismissed_ids_json,
            dismissed_titles_json = excluded.dismissed_titles_json,
            updated_at = excluded.updated_at",
        params![
            watched_task_id,
            obs_id,
            link.last_inspected_seq,
            link.last_inspected_at,
            link.last_applied_seq,
            link.last_apply_notice,
            link.latest_suggestion
                .as_ref()
                .and_then(|s| serde_json::to_string(s).ok()),
            serde_json::to_string(&link.dismissed_ids)?,
            serde_json::to_string(&link.dismissed_titles)?,
            chrono::Utc::now().to_rfc3339(),
        ],
    )?;
    Ok(link)
}

pub(crate) fn reset_link(state_root: &Path, watched_task_id: &str) -> Result<()> {
    let conn = open_db(state_root)?;
    ensure_schema(&conn)?;
    conn.execute(
        "DELETE FROM blueprint_observer_links WHERE watched_task_id = ?1",
        [watched_task_id],
    )?;
    Ok(())
}

/// Extract fenced code blocks whose info-string starts with `tag` (case-insensitive).
fn extract_fenced_blocks(text: &str, tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    let tag_lower = tag.to_ascii_lowercase();
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        if let Some(rest) = trimmed.strip_prefix("```") {
            let info = rest.trim();
            let info_lower = info.to_ascii_lowercase();
            let matches_tag = info_lower == tag_lower
                || info_lower
                    .strip_prefix(&tag_lower)
                    .is_some_and(|after| after.starts_with(char::is_whitespace));
            if matches_tag {
                let header = info[tag.len()..].trim().to_owned();
                i += 1;
                let mut body_lines = Vec::new();
                while i < lines.len() {
                    if lines[i].trim_start().starts_with("```") {
                        break;
                    }
                    body_lines.push(lines[i]);
                    i += 1;
                }
                let body = body_lines.join("\n").trim().to_owned();
                if !body.is_empty() {
                    out.push((header, body));
                }
            }
        }
        i += 1;
    }
    out
}

fn first_js_class_name(code: &str) -> Option<String> {
    for line in code.lines() {
        let trimmed = line.trim();
        let rest = trimmed
            .strip_prefix("export default class ")
            .or_else(|| trimmed.strip_prefix("export class "))
            .or_else(|| trimmed.strip_prefix("class "));
        if let Some(after) = rest {
            let name: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

fn first_jsdoc_line(code: &str) -> Option<String> {
    let start = code.find("/**")?;
    let rest = &code[start + 3..];
    let end = rest.find("*/")?;
    for line in rest[..end].lines() {
        let clean = line.trim().trim_start_matches('*').trim();
        if !clean.is_empty() && !clean.starts_with('@') {
            return Some(clean.chars().take(160).collect());
        }
    }
    None
}

fn camel_to_snake(name: &str) -> String {
    let mut out = String::new();
    for (idx, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn parse_namespace_header(header: &str) -> Option<String> {
    for token in header.split_whitespace() {
        if let Some((k, v)) = token.split_once('=') {
            let kl = k.trim().to_ascii_lowercase();
            if matches!(kl.as_str(), "namespace" | "ns" | "module" | "path") {
                let clean = v.trim().trim_matches(|c| c == '"' || c == '\'' || c == '`');
                if !clean.is_empty() {
                    return Some(clean.to_owned());
                }
            }
        } else if token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
            && !token.is_empty()
        {
            return Some(token.to_owned());
        }
    }
    None
}

pub(super) fn parse_blueprint_js_fences(text: &str) -> Vec<ObserverModulePayload> {
    let mut out = Vec::new();
    for (header, code) in extract_fenced_blocks(text, "blueprint-js") {
        let namespace = parse_namespace_header(&header).unwrap_or_else(|| {
            first_js_class_name(&code)
                .map(|c| format!("observer.{}", camel_to_snake(&c)))
                .unwrap_or_else(|| "observer.module".into())
        });
        let summary = first_jsdoc_line(&code).unwrap_or_default();
        out.push(ObserverModulePayload {
            namespace,
            code,
            summary,
        });
    }
    out
}

pub(crate) fn parse_observer_suggestion(
    text: &str,
    source_seq: i64,
) -> Option<ObserverSuggestionRecord> {
    let mut last_parsed: Option<Value> = None;
    for tag in ["observer-suggestion", "json"] {
        for (_, body) in extract_fenced_blocks(text, tag) {
            if !body.starts_with('{') {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(&body)
                && val.is_object()
                && (val.get("should_interject").is_some()
                    || val.get("interject").is_some()
                    || val.get("action").is_some())
            {
                last_parsed = Some(val);
            }
        }
    }
    let rec = last_parsed?;
    let should_interject = rec["should_interject"].as_bool().unwrap_or(false);
    let action = match rec["action"].as_str().unwrap_or("") {
        "stop" => "stop",
        "stop_and_continue" | "stop_and_interject" => "stop_and_continue",
        _ => "interject",
    }
    .to_owned();
    let severity = match rec["severity"].as_str().unwrap_or("") {
        "blocker" | "error" | "high" => "blocker",
        "warn" | "warning" | "medium" => "warn",
        _ => "tip",
    }
    .to_owned();
    let title = rec["title"].as_str().unwrap_or("").trim().to_owned();
    let reason = rec["reason"].as_str().unwrap_or("").trim().to_owned();
    let interject = rec["interject"].as_str().unwrap_or("").trim().to_owned();

    let actionable = should_interject && (action == "stop" || !interject.is_empty());
    if !actionable {
        return Some(ObserverSuggestionRecord {
            id: format!("obs:{source_seq}:noop"),
            should_interject: false,
            action,
            severity,
            title,
            reason,
            interject: String::new(),
            source_seq,
        });
    }
    let id_tail = if !title.is_empty() {
        title.clone()
    } else {
        interject.chars().take(24).collect()
    };
    Some(ObserverSuggestionRecord {
        id: format!("obs:{source_seq}:{action}:{id_tail}"),
        should_interject: true,
        action: action.clone(),
        severity,
        title: if title.is_empty() {
            if action == "stop" {
                "建议停止当前运行".into()
            } else {
                "观察者纠偏建议".into()
            }
        } else {
            title
        },
        reason: if reason.is_empty() {
            "观察者从任务轨迹中发现了值得确认的决断事项。".into()
        } else {
            reason
        },
        interject,
        source_seq,
    })
}

pub(super) fn parse_observer_blueprint_payload(
    text: &str,
    watched_task_id: &str,
    watched_title: &str,
    observer_task_id: &str,
    source_seq: i64,
) -> Option<ObserverSubmissionCreate> {
    // Daemon output has no stable logical proposal ID. The inbox uses the
    // watched task, Observer session, and event sequence for exact retries.
    let fenced_modules = parse_blueprint_js_fences(text);

    let mut last_note: Option<Value> = None;
    for (_, body) in extract_fenced_blocks(text, "blueprint-note") {
        if !body.starts_with('{') {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(&body)
            && val.is_object()
        {
            last_note = Some(val);
        }
    }

    let first_str = |obj: &Value, keys: &[&str]| -> String {
        for k in keys {
            if let Some(s) = obj.get(*k).and_then(Value::as_str) {
                let t = s.trim();
                if !t.is_empty() {
                    return t.to_owned();
                }
            }
        }
        String::new()
    };
    let first_str_list = |obj: &Value, keys: &[&str]| -> Vec<String> {
        for k in keys {
            if let Some(arr) = obj.get(*k).and_then(Value::as_array) {
                let list: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                if !list.is_empty() {
                    return list;
                }
            }
        }
        Vec::new()
    };

    if let Some(rec) = last_note {
        let title = first_str(&rec, &["title", "area", "topic", "name"]);
        if !title.is_empty() {
            let mut modules: Vec<ObserverModulePayload> = rec
                .get("modules")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let ns = first_str(item, &["namespace", "ns", "module", "path"]);
                            let code = item.get("code").and_then(Value::as_str)?.trim().to_owned();
                            if ns.is_empty() || code.is_empty() {
                                return None;
                            }
                            Some(ObserverModulePayload {
                                namespace: ns,
                                code,
                                summary: first_str(item, &["summary"]),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            for m in fenced_modules {
                if !modules.iter().any(|x| x.namespace == m.namespace) {
                    modules.push(m);
                }
            }
            let relations: Vec<ObserverRelationPayload> = rec
                .get("relations")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            return Some(ObserverSubmissionCreate {
                id: None,
                source_task_id: watched_task_id.to_owned(),
                source_task_title: watched_title.to_owned(),
                observer_task_id: Some(observer_task_id.to_owned()),
                source_seq: Some(source_seq),
                title,
                trigger: first_str(&rec, &["trigger", "when", "scenario"]),
                summary: first_str(&rec, &["summary", "conclusion", "description"]),
                anchor_files: first_str_list(&rec, &["anchor_files", "anchors", "files"]),
                environment: first_str_list(&rec, &["environment", "reusable_constraints", "constraints"]),
                pitfalls: first_str_list(&rec, &["pitfalls", "rules", "warnings"]),
                verify_commands: first_str_list(&rec, &["verify_commands", "verification_playbook", "verify"]),
                modules,
                relations,
            });
        }
    }

    if fenced_modules.is_empty() {
        return None;
    }
    let ns_list: Vec<&str> = fenced_modules.iter().map(|m| m.namespace.as_str()).collect();
    let title = if !fenced_modules[0].summary.is_empty() {
        fenced_modules[0].summary.clone()
    } else {
        format!("纯 JS 蓝图：{}", ns_list.join(", "))
    };
    let summary = fenced_modules
        .iter()
        .map(|m| {
            if !m.summary.is_empty() {
                m.summary.as_str()
            } else {
                m.namespace.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join("；");
    Some(ObserverSubmissionCreate {
        id: None,
        source_task_id: watched_task_id.to_owned(),
        source_task_title: watched_title.to_owned(),
        observer_task_id: Some(observer_task_id.to_owned()),
        source_seq: Some(source_seq),
        title,
        trigger: format!("需要查询或追踪 {} 相关模块链路时", ns_list.join(" / ")),
        summary,
        anchor_files: Vec::new(),
        environment: Vec::new(),
        pitfalls: Vec::new(),
        verify_commands: Vec::new(),
        modules: fenced_modules,
        relations: Vec::new(),
    })
}

fn extract_event_text(data: &Value) -> String {
    if let Some(msg) = data.get("message")
        && let Some(content) = msg.get("content")
    {
        if let Some(s) = content.as_str() {
            return s.to_owned();
        }
        if let Some(arr) = content.as_array() {
            let mut out = String::new();
            for item in arr {
                if item.get("type").and_then(Value::as_str) == Some("reasoning") {
                    continue;
                }
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    out.push_str(t);
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    data.get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn load_latest_assistant_message(conn: &Connection, task_id: &str) -> Result<Option<(i64, String)>> {
    let mut stmt = conn.prepare(
        "SELECT seq, data FROM agent_task_events
         WHERE task_id = ?1 AND kind = 'assistant/message'
         ORDER BY seq DESC LIMIT 8",
    )?;
    let rows = stmt.query_map([task_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows.flatten() {
        if let Ok(val) = serde_json::from_str::<Value>(&row.1) {
            let text = extract_event_text(&val);
            if !text.trim().is_empty() {
                return Ok(Some((row.0, text)));
            }
        }
    }
    Ok(None)
}

fn task_title_and_workspace(conn: &Connection, state_root: &Path, task_id: &str) -> Result<(String, PathBuf)> {
    let row: Option<(Option<String>, String)> = conn
        .query_row(
            "SELECT m.title, t.prompt FROM agent_tasks t
             LEFT JOIN agent_session_meta m ON m.task_id = t.id
             WHERE t.id = ?1",
            [task_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let title = row
        .and_then(|(meta_title, prompt)| {
            meta_title
                .filter(|s| !s.trim().is_empty())
                .or_else(|| (!prompt.trim().is_empty()).then_some(prompt))
        })
        .unwrap_or_else(|| task_id.to_owned());
    let ws = crate::context::session_browser::task_workspace(state_root, task_id)
        .unwrap_or_else(|_| state_root.to_path_buf());
    Ok((title, ws))
}

/// Process a completed Observer turn directly in the Rust kernel:
/// extracts structured suggestion + pure-JS `blueprint-js` modules and auto-applies them.
pub(crate) fn handle_observer_turn_finished_sync(
    state_root: &Path,
    observer_task_id: &str,
    watched_task_id: &str,
) -> Result<Option<String>> {
    let conn = open_db(state_root)?;
    ensure_schema(&conn)?;
    let Some((seq, text)) = load_latest_assistant_message(&conn, observer_task_id)? else {
        return Ok(None);
    };
    let mut link = load_link_conn(&conn, watched_task_id)?;
    let suggestion = parse_observer_suggestion(&text, seq);
    if let Some(ref sug) = suggestion {
        link.latest_suggestion = Some(sug.clone());
    }

    let cfg = load_config_conn(&conn)?;
    let mut notice: Option<String> = None;
    let (watched_title, workspace) = task_title_and_workspace(&conn, state_root, watched_task_id)?;

    if seq > link.last_applied_seq
        && let Some(payload) = parse_observer_blueprint_payload(
            &text,
            watched_task_id,
            &watched_title,
            observer_task_id,
            seq,
        )
    {
        let title_for_notice = payload.title.clone();
        let store = Store::open(&workspace)?;
        if cfg.auto_apply_blueprint {
            match store.apply_observer_note(payload) {
                Ok(res) => {
                    // The workspace inbox is the final replay guard (for example,
                    // if a previous apply succeeded before the SQLite cursor was saved).
                    link.last_applied_seq = seq;
                    if res["replayed"].as_bool() != Some(true) {
                        let mod_count = res["updated_modules"]
                            .as_array()
                            .map(|a| a.len())
                            .unwrap_or(0);
                        notice = Some(if mod_count > 0 {
                            format!("内核已自动应用纯 JS 蓝图（{mod_count} 个模块）：{title_for_notice}")
                        } else {
                            format!("内核已自动应用蓝图：{title_for_notice}")
                        });
                        link.last_apply_notice = notice.clone();
                        tracing::info!(
                            watched_task_id,
                            observer_task_id,
                            mod_count,
                            "kernel auto-applied observer blueprint"
                        );
                    }
                }
                Err(err) => {
                    let msg = format!("内核自动应用蓝图失败：{err}");
                    tracing::warn!(watched_task_id, observer_task_id, error = %err, "kernel auto-apply failed");
                    link.last_apply_notice = Some(msg);
                }
            }
        } else {
            match store.submit_observer_note(payload) {
                Ok(_) => {
                    notice = Some(format!("已呈报蓝图线索到收件箱：{title_for_notice}"));
                    link.last_applied_seq = seq;
                    link.last_apply_notice = notice.clone();
                }
                Err(err) => {
                    tracing::warn!(watched_task_id, observer_task_id, error = %err, "kernel inbox submit failed");
                }
            }
        }
    }

    conn.execute(
        "INSERT INTO blueprint_observer_links
         (watched_task_id, observer_task_id, last_inspected_seq, last_inspected_at, last_applied_seq,
          last_apply_notice, last_suggestion_json, dismissed_ids_json, dismissed_titles_json, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(watched_task_id) DO UPDATE SET
            observer_task_id = excluded.observer_task_id,
            last_applied_seq = excluded.last_applied_seq,
            last_apply_notice = excluded.last_apply_notice,
            last_suggestion_json = excluded.last_suggestion_json,
            updated_at = excluded.updated_at",
        params![
            watched_task_id,
            observer_task_id,
            link.last_inspected_seq,
            link.last_inspected_at,
            link.last_applied_seq,
            link.last_apply_notice,
            link.latest_suggestion
                .as_ref()
                .and_then(|s| serde_json::to_string(s).ok()),
            serde_json::to_string(&link.dismissed_ids)?,
            serde_json::to_string(&link.dismissed_titles)?,
            chrono::Utc::now().to_rfc3339(),
        ],
    )?;

    Ok(notice)
}

fn ensure_observer_session_conn(
    conn: &mut Connection,
    state_root: &Path,
    watched_task_id: &str,
    default_provider: &str,
    default_model: &str,
    default_effort: Option<&str>,
    default_fast: bool,
) -> Result<(String, ObserverLinkState)> {
    ensure_schema(conn)?;
    let mut link = load_link_conn(conn, watched_task_id)?;
    if let Some(ref obs_id) = link.observer_task_id {
        return Ok((obs_id.clone(), link));
    }

    let (watched_title, workspace) = task_title_and_workspace(conn, state_root, watched_task_id)?;
    let obs_title: String = format!(
        "{OBSERVER_TITLE_PREFIX}{}",
        watched_title.chars().take(36).collect::<String>()
    );
    let obs_id = format!("task_{}", uuid_like());
    let ts = now();
    let ts_iso = chrono::Utc::now().to_rfc3339();
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at,provider_name,reasoning_effort,fast_mode,permission_mode)
         VALUES (?1,'',?2,'draft',?3,?3,?4,?5,?6,'read_only')",
        params![
            obs_id,
            default_model,
            ts,
            default_provider,
            default_effort,
            default_fast
        ],
    )?;
    tx.execute(
        "INSERT INTO agent_session_meta(task_id,title,archived,workspace,kind,watched_task_id)
         VALUES (?1,?2,1,?3,'observer',?4)",
        params![obs_id, obs_title, workspace.to_string_lossy(), watched_task_id],
    )?;
    tx.execute(
        "INSERT INTO blueprint_observer_links
         (watched_task_id, observer_task_id, last_inspected_seq, last_inspected_at, last_applied_seq,
          dismissed_ids_json, dismissed_titles_json, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(watched_task_id) DO UPDATE SET
            observer_task_id = excluded.observer_task_id,
            updated_at = excluded.updated_at",
        params![
            watched_task_id,
            obs_id,
            link.last_inspected_seq,
            link.last_inspected_at,
            link.last_applied_seq,
            serde_json::to_string(&link.dismissed_ids)?,
            serde_json::to_string(&link.dismissed_titles)?,
            ts_iso,
        ],
    )?;
    tx.commit()?;
    link.observer_task_id = Some(obs_id.clone());
    Ok((obs_id, link))
}

fn build_inspect_prompt(
    trigger_kind: &str,
    watched_status: &str,
    detail: Option<&str>,
    dismissed_titles: &[String],
) -> String {
    let detail_note = detail
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("（{s}）"))
        .unwrap_or_default();
    let dismissed_note = if dismissed_titles.is_empty() {
        String::new()
    } else {
        format!(
            "（注：用户已忽略此前建议「{}」，请勿重复提醒。）",
            dismissed_titles.join("」「")
        )
    };
    match trigger_kind {
        "blueprint_report" => {
            "请复盘主会话截至目前的实战进展、核心模块边界、源码锚点与红线，直接输出一个或多个可执行纯 JS 蓝图模块（```blueprint-js namespace=模块命名空间```），用类属性组合与方法体调用顺序串联各层逻辑，并在每条调用语句旁用 `// 中文说明` 写清连线意图，呈报给架构蓝图工作台。".to_owned()
        }
        "turn_completed" => format!(
            "[主会话动态] 主会话本轮已完成（状态：{watched_status}）。请对照本轮核心目标复盘结果；如本次沉淀了值得复用的业务模块、跨类调用链、源码锚点或安全红线，请在末尾直接附纯 JS 代码块 ```blueprint-js namespace=xxx``` 呈报给蓝图工作台（方法体里的调用顺序和行尾 // 注释会自动成为知识图谱连线，无需手写 JSON 枚举）。{dismissed_note}"
        ),
        "turn_failed" => format!(
            "[主会话动态] 主会话本轮报错中断{detail_note}（状态：{watched_status}）。请自主分析根因并判断是否需要给主会话提供纠偏建议。{dismissed_note}"
        ),
        "plan_phase" => format!(
            "[主会话动态] 计划推进{detail_note}（状态：{watched_status}）。请围绕本轮核心目标与验收重点轻量查看进展；正常推进则简述主线进度即可，仅在明显偏离核心目标、触碰硬红线或卡死时介入。{dismissed_note}"
        ),
        "stalled_tool" => format!(
            "[主会话动态] 疑似卡死看门狗{detail_note}（状态：{watched_status}）。请自主判断是正常耗时还是已卡死，必要时给出处置建议。{dismissed_note}"
        ),
        _ => format!(
            "[主会话动态] 用户手动触发巡检{detail_note}（状态：{watched_status}）。请围绕本轮核心目标自主判断主会话当前主线进展与是否需要提醒。{dismissed_note}"
        ),
    }
}

pub(crate) async fn dispatch_observer_prompt(
    state: AgentServiceState,
    watched_task_id: String,
    prompt: String,
    advance_seq: Option<i64>,
    is_auto: bool,
) -> Result<String> {
    let state = state.with_latest_config().await;
    ensure!(!prompt.trim().is_empty(), "observer prompt must not be empty");
    let root = state.workspace.root().to_path_buf();
    let watched = watched_task_id.clone();
    let def_provider = state.provider_name.clone();
    let def_model = state.default_model.clone();
    let def_effort = state.reasoning_effort.clone();
    let def_fast = state.fast_mode;

    let (observer_task_id, provider, model, reasoning_effort, fast_mode) =
        tokio::task::spawn_blocking(move || -> Result<(String, Option<String>, Option<String>, Option<String>, Option<bool>)> {
            let mut conn = open_db(&root)?;
            let cfg = load_config_conn(&conn)?;
            // Inherit watched task's provider/model when observer config doesn't pin one explicitly.
            let watched_model: Option<(Option<String>, Option<String>)> = conn
                .query_row(
                    "SELECT provider_name, model FROM agent_tasks WHERE id = ?1",
                    [&watched],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let eff_provider = cfg
                .provider
                .clone()
                .or_else(|| watched_model.as_ref().and_then(|(p, _)| p.clone()))
                .filter(|s| !s.trim().is_empty());
            let eff_model = cfg
                .model
                .clone()
                .or_else(|| watched_model.as_ref().and_then(|(_, m)| m.clone()))
                .filter(|s| !s.trim().is_empty());
            let (obs_id, _) = ensure_observer_session_conn(
                &mut conn,
                &root,
                &watched,
                eff_provider.as_deref().unwrap_or(&def_provider),
                eff_model.as_deref().unwrap_or(&def_model),
                cfg.reasoning_effort.as_deref().or(def_effort.as_deref()),
                cfg.fast_mode || def_fast,
            )?;
            let now_ms = chrono::Utc::now().timestamp_millis();
            if let Some(seq) = advance_seq {
                conn.execute(
                    "UPDATE blueprint_observer_links
                     SET last_inspected_seq = MAX(last_inspected_seq, ?2),
                         last_inspected_at = CASE WHEN ?3 THEN ?4 ELSE last_inspected_at END,
                         updated_at = ?5
                     WHERE watched_task_id = ?1",
                    params![watched, seq, i64::from(is_auto), now_ms, chrono::Utc::now().to_rfc3339()],
                )?;
            }
            Ok((
                obs_id,
                eff_provider,
                eff_model,
                cfg.reasoning_effort,
                Some(cfg.fast_mode),
            ))
        })
        .await??;

    let req = ContinueTaskRequest {
        program_resource: None,
        prompt,
        content: Vec::new(),
        request_id: Some(format!("kernel-obs-{}", uuid_like())),
        model,
        provider,
        reasoning_effort,
        fast_mode,
        permission_mode: Some(PermissionMode::ReadOnly),
    };
    agent_service::dispatch_internal_turn(state, observer_task_id.clone(), req).await?;
    Ok(observer_task_id)
}

pub(crate) async fn trigger_inspect(
    state: AgentServiceState,
    watched_task_id: String,
    trigger_kind: String,
    detail: Option<String>,
) -> Result<String> {
    let root = state.workspace.root().to_path_buf();
    let wid = watched_task_id.clone();
    let (watched_status, latest_seq, dismissed_titles) =
        tokio::task::spawn_blocking(move || -> Result<(String, i64, Vec<String>)> {
            let conn = open_db(&root)?;
            ensure_schema(&conn)?;
            let status: String = conn
                .query_row(
                    "SELECT status FROM agent_tasks WHERE id = ?1",
                    [&wid],
                    |r| r.get(0),
                )
                .optional()?
                .context("watched task not found")?;
            let seq: i64 = conn
                .query_row(
                    "SELECT COALESCE(MAX(seq), 0) FROM agent_task_events WHERE task_id = ?1",
                    [&wid],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let link = load_link_conn(&conn, &wid)?;
            Ok((status, seq, link.dismissed_titles))
        })
        .await??;

    let prompt = build_inspect_prompt(
        &trigger_kind,
        &watched_status,
        detail.as_deref(),
        &dismissed_titles,
    );
    let is_auto = !matches!(trigger_kind.as_str(), "manual" | "blueprint_report");
    dispatch_observer_prompt(state, watched_task_id, prompt, Some(latest_seq), is_auto).await
}

/// Kernel lifecycle hook invoked automatically whenever ANY task turn finishes.
pub(crate) fn on_task_turn_finished(state: AgentServiceState, task_id: String) {
    if state.plugin_cancel.is_cancelled() {
        return;
    }
    tokio::spawn(async move {
        let root = state.workspace.root().to_path_buf();
        let tid = task_id.clone();

        // Branch 1: If this finished task IS an Observer session, parse & auto-apply its blueprint directly in Rust!
        let watched_opt = tokio::task::spawn_blocking({
            let root = root.clone();
            let tid = tid.clone();
            move || observer::watched_task(&root, &tid)
        })
        .await
        .ok()
        .flatten();

        if let Some(watched_task_id) = watched_opt {
            let root_apply = root.clone();
            let obs_id = tid.clone();
            let wid = watched_task_id.clone();
            let res = tokio::task::spawn_blocking(move || {
                handle_observer_turn_finished_sync(&root_apply, &obs_id, &wid)
            })
            .await;
            if let Ok(Err(err)) = res {
                tracing::warn!(
                    observer_task_id = %tid,
                    watched_task_id = %watched_task_id,
                    error = %err,
                    "observer post-turn blueprint sync failed"
                );
            }
            return;
        }

        // Branch 2: Main task finished -> evaluate whether kernel should automatically wake its Observer.
        let decision = tokio::task::spawn_blocking(move || -> Result<Option<(String, Option<String>, i64)>> {
            let conn = open_db(&root)?;
            ensure_schema(&conn)?;
            let cfg = load_config_conn(&conn)?;
            if !cfg.enabled || !cfg.auto_inspect {
                return Ok(None);
            }
            // Never observe blueprint/observer/plugin sessions or subagents.
            let task_row: Option<(String, Option<String>)> = conn
                .query_row(
                    "SELECT status, parent_task_id FROM agent_tasks WHERE id = ?1",
                    [&tid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((status, parent_id)) = task_row else {
                return Ok(None);
            };
            if parent_id.is_some() {
                return Ok(None);
            }
            let kind: String = conn
                .query_row(
                    "SELECT COALESCE(kind, 'code') FROM agent_session_meta WHERE task_id = ?1",
                    [&tid],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_else(|| "code".into());
            if matches!(kind.as_str(), "observer" | "blueprint") {
                return Ok(None);
            }
            let is_plugin: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM plugin_sessions WHERE task_id = ?1)",
                    [&tid],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if is_plugin {
                return Ok(None);
            }

            let latest_seq: i64 = conn
                .query_row(
                    "SELECT COALESCE(MAX(seq), 0) FROM agent_task_events WHERE task_id = ?1",
                    [&tid],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let link = load_link_conn(&conn, &tid)?;
            if latest_seq <= link.last_inspected_seq {
                return Ok(None);
            }

            // Never wake on user-cancelled or aborted turns.
            let latest_end_kind: Option<String> = conn
                .query_row(
                    "SELECT json_extract(data, '$.reason.kind') FROM agent_task_events
                     WHERE task_id = ?1 AND kind = 'turn/end' ORDER BY seq DESC LIMIT 1",
                    [&tid],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            if matches!(status.as_str(), "cancelled" | "cancelling")
                || matches!(latest_end_kind.as_deref(), Some("aborted" | "cancelled"))
            {
                let _ = conn.execute(
                    "UPDATE blueprint_observer_links SET last_inspected_seq = MAX(last_inspected_seq, ?2) WHERE watched_task_id = ?1",
                    params![tid, latest_seq],
                );
                return Ok(None);
            }

            let (trigger_kind, detail) = match status.as_str() {
                "completed" => ("turn_completed".to_owned(), None),
                "failed" | "max_steps" | "interrupted" => {
                    ("turn_failed".to_owned(), latest_end_kind)
                }
                _ => return Ok(None),
            };

            let now_ms = chrono::Utc::now().timestamp_millis();
            if trigger_kind != "turn_failed"
                && link.last_inspected_at > 0
                && now_ms.saturating_sub(link.last_inspected_at) < OBSERVER_COOLDOWN_MS
            {
                return Ok(None);
            }

            // Skip if linked observer is already running.
            if let Some(ref obs_id) = link.observer_task_id {
                let obs_status: Option<String> = conn
                    .query_row(
                        "SELECT status FROM agent_tasks WHERE id = ?1",
                        [obs_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if matches!(obs_status.as_deref(), Some("running" | "cancelling")) {
                    return Ok(None);
                }
            }

            Ok(Some((trigger_kind, detail, latest_seq)))
        })
        .await;

        let Ok(Ok(Some((trigger_kind, detail, _latest_seq)))) = decision else {
            return;
        };

        tracing::info!(
            watched_task_id = %task_id,
            trigger_kind = %trigger_kind,
            "kernel automatically waking observer on task turn completion"
        );
        if let Err(err) = trigger_inspect(state, task_id.clone(), trigger_kind, detail).await {
            tracing::warn!(
                watched_task_id = %task_id,
                error = %err,
                "kernel observer auto-trigger failed"
            );
        }
    });
}
