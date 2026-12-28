//! Generic, reusable multi-agent orchestration runtime for quickAgent.
//!
//! Works identically for read-only multi-expert reviews (e.g. `plan_review_panel`),
//! parallel construction-plan authoring (`plan_authoring_team`), and ad-hoc custom
//! role fan-outs with per-agent model, permission ceiling, and intact upstream skills.
//!
//! Key invariants:
//! - Third-party skills under `vendor_skills/` are read verbatim from disk (never patched).
//! - Child tasks cannot spawn grandchildren (depth <= 1) and cannot escalate permissions
//!   above the parent task's `PermissionMode`.
//! - Parent cancellation cascades immediately to every running child task.
//! - Live child milestones forward as `subagent/start`, `subagent/event`, `subagent/end`,
//!   and `subagent/review` into the parent task event log, reusing the existing UI cards.

use super::{AgentServiceState, PermissionMode, emit, open_db, routes, uuid_like};
use anyhow::{Context, Result, anyhow, bail, ensure};
use regex::Regex;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Semaphore;

const DEFAULT_ROLES_JSON: &str =
    include_str!("../builtin_plugins/eng_14ju/agent_roles.json");
const DEFAULT_TEAMS_JSON: &str =
    include_str!("../builtin_plugins/eng_14ju/agent_teams.json");
const DEFAULT_MAX_CONCURRENCY: usize = 3;
const HARD_MAX_CONCURRENCY: usize = 6;
const HARD_MAX_AGENTS: usize = 8;
const DEFAULT_TIMEOUT_SECS: u64 = 480;
const MIN_TIMEOUT_SECS: u64 = 30;
const MAX_TIMEOUT_SECS: u64 = 900;
const DEFAULT_RAG_URL: &str = "http://127.0.0.1:8082";

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct RoleSpec {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_read_only_str")]
    pub permission_mode: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub skill_sources: Vec<String>,
    #[serde(default)]
    pub auto_match_dir: Option<String>,
    #[serde(default)]
    pub max_matched: usize,
    #[serde(default)]
    pub upstream: Option<String>,
}

fn default_read_only_str() -> String {
    "read_only".to_owned()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct TeamSpec {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default = "default_concurrency")]
    pub max_concurrency: usize,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default = "default_post_check")]
    pub post_check: String,
    #[serde(default)]
    pub synthesis_guidance: String,
}

fn default_concurrency() -> usize {
    DEFAULT_MAX_CONCURRENCY
}

fn default_timeout_secs() -> u64 {
    DEFAULT_TIMEOUT_SECS
}

fn default_post_check() -> String {
    "none".to_owned()
}

#[derive(Deserialize)]
struct RolesFile {
    roles: Vec<RoleSpec>,
}

#[derive(Deserialize)]
struct TeamsFile {
    teams: Vec<TeamSpec>,
}

#[derive(Clone, Debug, Deserialize)]
struct SpawnAgentInput {
    #[serde(default)]
    role_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    task: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    permission_mode: Option<String>,
    #[serde(default)]
    skill_paths: Vec<String>,
}

#[derive(Debug)]
struct ResolvedChildJob {
    agent_id: String,
    role_id: String,
    name: String,
    upstream: String,
    model_override: Option<String>,
    provider_override: Option<String>,
    effort_override: Option<String>,
    permission_mode: PermissionMode,
    prompt: String,
    matched_specialized: Vec<Value>,
}

pub(crate) fn schema(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS multi_agent_children (
            child_task_id TEXT PRIMARY KEY REFERENCES agent_tasks(id) ON DELETE CASCADE,
            parent_task_id TEXT NOT NULL,
            role_id TEXT NOT NULL,
            agent_name TEXT NOT NULL,
            team_id TEXT,
            created_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS multi_agent_parent_idx
            ON multi_agent_children(parent_task_id);",
    )
}

fn skills_base_dir() -> PathBuf {
    crate::resources::root().join("src/server/builtin_plugins/eng_14ju")
}

fn override_dir(state_root: &Path) -> PathBuf {
    state_root.join(".codex-workspace-mcp").join("multi_agent")
}

fn load_roles(state_root: &Path) -> Result<Vec<RoleSpec>> {
    let custom = override_dir(state_root).join("roles.json");
    let raw = if custom.is_file() {
        std::fs::read_to_string(&custom)
            .with_context(|| format!("failed reading {}", custom.display()))?
    } else {
        DEFAULT_ROLES_JSON.to_owned()
    };
    let parsed: RolesFile = serde_json::from_str(&raw).context("invalid agent_roles.json")?;
    Ok(parsed.roles)
}

fn load_teams(state_root: &Path) -> Result<Vec<TeamSpec>> {
    let custom = override_dir(state_root).join("teams.json");
    let raw = if custom.is_file() {
        std::fs::read_to_string(&custom)
            .with_context(|| format!("failed reading {}", custom.display()))?
    } else {
        DEFAULT_TEAMS_JSON.to_owned()
    };
    let parsed: TeamsFile = serde_json::from_str(&raw).context("invalid agent_teams.json")?;
    Ok(parsed.teams)
}

pub(crate) fn handle_list_roles(state_root: &Path) -> Result<Value> {
    let roles = load_roles(state_root)?;
    let custom_override = override_dir(state_root).join("roles.json").is_file();
    Ok(json!({
        "override_active": custom_override,
        "roles": roles.into_iter().map(|r| json!({
            "id": r.id,
            "name": r.name,
            "description": r.description,
            "permission_mode": r.permission_mode,
            "model": r.model,
            "provider": r.provider,
            "reasoning_effort": r.reasoning_effort,
            "skill_sources": r.skill_sources,
            "auto_match_dir": r.auto_match_dir,
            "max_matched": r.max_matched,
            "upstream": r.upstream,
        })).collect::<Vec<_>>()
    }))
}

pub(crate) fn handle_list_teams(state_root: &Path) -> Result<Value> {
    let teams = load_teams(state_root)?;
    let custom_override = override_dir(state_root).join("teams.json").is_file();
    Ok(json!({
        "override_active": custom_override,
        "teams": teams,
    }))
}

fn permission_rank(mode: PermissionMode) -> u8 {
    match mode {
        PermissionMode::ReadOnly => 0,
        PermissionMode::WorkspaceWrite => 1,
        PermissionMode::Ask => 2,
        PermissionMode::AutoReview => 3,
        PermissionMode::FullAccess => 4,
    }
}

pub(crate) fn clamp_permission(requested: PermissionMode, parent: PermissionMode) -> PermissionMode {
    if permission_rank(requested) <= permission_rank(parent) {
        requested
    } else {
        parent
    }
}

fn resolve_safe_skill_file(base_dir: &Path, workspace_root: &Path, rel_or_abs: &str) -> Result<PathBuf> {
    let trimmed = rel_or_abs.trim();
    ensure!(!trimmed.is_empty(), "empty skill path");
    ensure!(
        !trimmed.contains(".."),
        "skill path traversal rejected: {trimmed}"
    );
    let candidate = Path::new(trimmed);
    let allowed_roots = [
        base_dir
            .canonicalize()
            .unwrap_or_else(|_| base_dir.to_path_buf()),
        workspace_root
            .canonicalize()
            .unwrap_or_else(|_| workspace_root.to_path_buf()),
    ];
    let resolved = if candidate.is_absolute() {
        candidate.canonicalize().with_context(|| format!("skill file missing: {trimmed}"))?
    } else {
        let in_base = base_dir.join(candidate);
        if in_base.is_file() {
            in_base.canonicalize()?
        } else {
            workspace_root
                .join(candidate)
                .canonicalize()
                .with_context(|| format!("skill file missing: {trimmed}"))?
        }
    };
    ensure!(
        allowed_roots.iter().any(|root| resolved.starts_with(root)),
        "skill path escapes allowed roots: {trimmed}"
    );
    ensure!(resolved.is_file(), "skill path is not a file: {trimmed}");
    Ok(resolved)
}

fn parse_frontmatter_keywords(md_text: &str) -> (String, Vec<String>) {
    if !md_text.starts_with("---") {
        return (String::new(), Vec::new());
    }
    let mut parts = md_text.splitn(3, "---");
    let _ = parts.next();
    let Some(fm) = parts.next() else {
        return (String::new(), Vec::new());
    };
    let scheme_type = Regex::new(r#"scheme_type:\s*"([^"]+)""#)
        .ok()
        .and_then(|re| re.captures(fm))
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_owned())
        .unwrap_or_default();
    let keywords = Regex::new(r"keywords:\s*\[([^\]]+)\]")
        .ok()
        .and_then(|re| re.captures(fm))
        .and_then(|c| c.get(1))
        .map(|m| {
            m.as_str()
                .split(',')
                .map(|tok| tok.trim().trim_matches('"').trim_matches('\'').to_owned())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    (scheme_type, keywords)
}

fn count_capped(haystack: &str, needle: &str, cap: usize) -> usize {
    if needle.is_empty() {
        return 0;
    }
    haystack.match_indices(needle).take(cap).count()
}

pub(crate) fn match_specialized_files(
    spec_dir: &Path,
    heading_text: &str,
    full_text: &str,
    max_matched: usize,
) -> Vec<(PathBuf, String, usize, Vec<String>)> {
    if max_matched == 0 || !spec_dir.is_dir() {
        return Vec::new();
    }
    let hay_full = if full_text.is_empty() {
        heading_text
    } else {
        full_text
    };
    let core_suffix_re = Regex::new(r"(工程|作业|安装)$").ok();
    let mut scored: Vec<((usize, usize, usize, usize), PathBuf, String, Vec<String>)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(spec_dir) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(".md") || name.starts_with('_') {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let (scheme_type, kws) = parse_frontmatter_keywords(&text);
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
        let raw_core = if scheme_type.is_empty() {
            stem
        } else {
            scheme_type.as_str()
        };
        let core = core_suffix_re
            .as_ref()
            .map(|re| re.replace(raw_core, "").into_owned())
            .unwrap_or_else(|| raw_core.to_owned());
        let head_hits: Vec<String> = kws
            .iter()
            .filter(|kw| heading_text.contains(kw.as_str()))
            .cloned()
            .collect();
        let core_head = count_capped(heading_text, &core, 20);
        let body_hits: Vec<String> = kws
            .iter()
            .filter(|kw| hay_full.contains(kw.as_str()))
            .cloned()
            .collect();
        let body_freq: usize = body_hits
            .iter()
            .map(|kw| count_capped(hay_full, kw, 20))
            .sum();
        if !head_hits.is_empty() || !body_hits.is_empty() {
            let mut merged = Vec::new();
            let mut seen = BTreeSet::new();
            for kw in head_hits.iter().chain(body_hits.iter()) {
                if seen.insert(kw.clone()) {
                    merged.push(kw.clone());
                }
            }
            let name_owned = name.to_owned();
            scored.push((
                (head_hits.len(), core_head, body_hits.len(), body_freq),
                path,
                name_owned,
                merged,
            ));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    scored
        .into_iter()
        .take(max_matched)
        .map(|(k, p, n, hits)| (p, n, k.0 * 100 + k.1 * 25 + k.3, hits))
        .collect()
}

async fn extract_doc_text_for_matching(workspace_root: &Path, doc_path: &str) -> (String, String) {
    let trimmed = doc_path.trim();
    if trimmed.is_empty() {
        return (String::new(), String::new());
    }
    let path = if Path::new(trimmed).is_absolute() {
        PathBuf::from(trimmed)
    } else {
        workspace_root.join(trimmed)
    };
    if !path.is_file() {
        return (String::new(), String::new());
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "docx" {
        // Pure stdlib Python zip/xml reader avoids coupling to docx_track_changes.py.
        let py = r#"import json, re, sys, zipfile
p = sys.argv[1]
with zipfile.ZipFile(p) as z:
    xml = z.read('word/document.xml').decode('utf-8', 'ignore')
heads = []
for m in re.finditer(r'<w:p[ >].*?</w:p>', xml, re.S):
    blk = m.group(0)
    if re.search(r'<w:pStyle[^>]*w:val="(?:Heading\d*|Title|[1-4])"', blk, re.I):
        t = ''.join(re.findall(r'<w:t(?:\s[^>]*)?>(.*?)</w:t>', blk, re.S)).strip()
        if t:
            heads.append(t)
full = ''.join(re.findall(r'<w:t(?:\s[^>]*)?>(.*?)</w:t>', xml, re.S))
print(json.dumps({'headings': '\n'.join(heads), 'full': full}, ensure_ascii=False))
"#;
        match tokio::process::Command::new("python3")
            .arg("-c")
            .arg(py)
            .arg(&path)
            .output()
            .await
        {
            Ok(output) if output.status.success() => {
                if let Ok(val) = serde_json::from_slice::<Value>(&output.stdout) {
                    return (
                        val["headings"].as_str().unwrap_or_default().to_owned(),
                        val["full"].as_str().unwrap_or_default().to_owned(),
                    );
                }
                tracing::warn!(path = %path.display(), "docx text match helper returned invalid JSON");
            }
            Ok(output) => {
                tracing::warn!(
                    path = %path.display(),
                    rc = ?output.status.code(),
                    stderr = %String::from_utf8_lossy(&output.stderr),
                    "docx text match helper failed"
                );
            }
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "failed spawning python3 for docx text match");
            }
        }
        return (String::new(), String::new());
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let headings = text
        .lines()
        .filter(|l| l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    (headings, text)
}

fn wrap_child_prompt(
    name: &str,
    upstream: &str,
    permission_mode: PermissionMode,
    doc_path: Option<&str>,
    as_of_date: Option<&str>,
    task: &str,
    skill_blocks: &[(String, String)],
) -> String {
    let mode_note = if permission_mode == PermissionMode::ReadOnly {
        "当前子专席为**只读模式**：严禁修改任何文件、严禁调用 `修订Word文档` 或写文件工具；未在原文/工具核实的内容标「待核实」，禁止编造条款号。"
    } else {
        "当前子专席为**受控写入模式（workspace_write）**：仅写入任务明确指定的独立草稿文件，严禁覆盖原稿或他人文件；引用标准号须通过知识库台账核验。"
    };
    let mut header = format!(
        "你现在担任多 Agent 协同组中的独立专席「{name}」（来源：{upstream}）。\n{mode_note}\n"
    );
    if let Some(doc) = doc_path.filter(|s| !s.trim().is_empty()) {
        header.push_str(&format!("目标文档：`{doc}`。\n"));
        if doc.to_ascii_lowercase().ends_with(".docx") {
            let date_arg = as_of_date
                .filter(|s| !s.trim().is_empty())
                .map(|d| format!(", as_of_date: \"{d}\""))
                .unwrap_or_default();
            header.push_str(&format!(
                "若需读取 `.docx`，首调 `十四局工程.读取Word文档`（`input_docx: \"{doc}\"`, `mode: \"overview\"`, `check_standards: true`{date_arg}），再按 `key_sections` / `table_index` / `search` 调 `mode: \"detail\"` 精读。\n"
            ));
        }
    }
    if let Some(d) = as_of_date.filter(|s| !s.trim().is_empty()) {
        header.push_str(&format!("适用基准日：`{d}`。\n"));
    }
    header.push_str(&format!("\n### 本专席任务\n{task}\n"));
    if !skill_blocks.is_empty() {
        header.push_str(
            "\n请严格遵循下方 `<UPSTREAM_SKILL_INTACT>` 原装技能方法执行（忽略本环境不存在的外部脚本或 `ima_mcp`，直接用本平台工具替代，保持该技能自身视角与输出结构）：\n\n<UPSTREAM_SKILL_INTACT>\n",
        );
        for (idx, (src, body)) in skill_blocks.iter().enumerate() {
            if idx > 0 {
                header.push_str("\n\n---\n\n");
            }
            header.push_str(&format!("<!-- intact source: {src} -->\n{body}"));
        }
        header.push_str("\n</UPSTREAM_SKILL_INTACT>\n");
    }
    header
}

fn is_already_child(root: &Path, task_id: &str) -> bool {
    open_db(root)
        .ok()
        .and_then(|conn| {
            let _ = schema(&conn);
            conn.query_row(
                "SELECT 1 FROM multi_agent_children WHERE child_task_id=?1",
                [task_id],
                |r| r.get::<_, i64>(0),
            )
            .ok()
        })
        .is_some()
}

fn resolve_child_state(
    base: &AgentServiceState,
    model_override: Option<&str>,
    provider_override: Option<&str>,
    effort_override: Option<&str>,
    permission_mode: PermissionMode,
) -> Result<AgentServiceState> {
    let mut settings = base.delegate_agent_settings.clone();
    if let Some(m) = model_override.filter(|s| !s.trim().is_empty()) {
        settings.model = Some(m.trim().to_owned());
    }
    if let Some(p) = provider_override.filter(|s| !s.trim().is_empty()) {
        settings.provider = Some(p.trim().to_owned());
    }
    if let Some(e) = effort_override.filter(|s| !s.trim().is_empty()) {
        settings.reasoning_effort = Some(e.trim().to_owned());
    }
    let mut child = if settings.model.is_some() || settings.provider.is_some() {
        let mut resolved = settings.resolve(base, &base.default_model)?;
        if let Some(e) = effort_override.filter(|s| !s.trim().is_empty()) {
            resolved.reasoning_effort = Some(e.trim().to_owned());
        }
        resolved
    } else {
        let mut resolved = base.clone();
        if let Some(e) = effort_override.filter(|s| !s.trim().is_empty()) {
            resolved.reasoning_effort = Some(e.trim().to_owned());
        }
        resolved
    };
    child.permission_mode = permission_mode;
    child.fast_mode = false;
    Ok(child)
}

async fn run_standards_ledger_post_check(
    reports: &[String],
    as_of_date: Option<&str>,
) -> Value {
    let client = match reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
    {
        Ok(c) => c,
        Err(e) => return json!({ "ok": false, "error": e.to_string() }),
    };
    let mut texts = Vec::new();
    for r in reports {
        let chars: Vec<char> = r.chars().collect();
        for chunk in chars.chunks(3500) {
            texts.push(chunk.iter().collect::<String>());
        }
    }
    if texts.is_empty() {
        return json!({ "skipped": true, "reason": "no child text" });
    }
    let base = std::env::var("RAG_V2_BASE_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_RAG_URL.to_owned());
    let mut payload = json!({ "texts": texts });
    if let Some(d) = as_of_date.filter(|s| !s.trim().is_empty()) {
        payload["as_of_date"] = json!(d.trim());
    }
    match client
        .post(format!("{base}/api/v1/standards/check-batch"))
        .timeout(Duration::from_secs(30))
        .json(&payload)
        .send()
        .await
    {
        Ok(resp) => {
            let status = resp.status();
            match resp.json::<Value>().await {
                Ok(val) if status.is_success() => json!({
                    "ok": true,
                    "base_url": base,
                    "abolished_alerts": val["abolished_alerts"],
                    "related_abolished_alerts": val["related_abolished_alerts"],
                    "prefix_mismatch_alerts": val["prefix_mismatch_alerts"],
                    "upcoming_notices": val["upcoming_notices"],
                    "regulation_alerts": val["regulation_alerts"],
                    "duplicate_regulation_alerts": val["duplicate_regulation_alerts"],
                    "unmatched_codes": val["unmatched_codes"],
                }),
                Ok(val) => json!({ "ok": false, "status": status.as_u16(), "error": val }),
                Err(e) => json!({ "ok": false, "status": status.as_u16(), "error": e.to_string() }),
            }
        }
        Err(e) => json!({ "ok": false, "base_url": base, "error": e.to_string() }),
    }
}

/// Shrinks child events forwarded into the parent task stream so collapsed UI cards
/// never pull multi-megabyte raw `tool/result` blobs over SSE. Full untouched records
/// always remain in the child task's own `agent_task_events`.
fn compact_forwarded_event(kind: &str, ev: &Value) -> Option<Value> {
    const MAX_PREVIEW_CHARS: usize = 240;
    fn truncate_chars(s: &str, max_chars: usize) -> String {
        if s.chars().count() <= max_chars {
            return s.to_owned();
        }
        let head: String = s.chars().take(max_chars).collect();
        format!("{head}…（已精简，完整见子会话）")
    }
    match kind {
        "tool/call" => {
            let mut out = ev.clone();
            if let Some(args) = out.get("arguments").and_then(Value::as_str)
                && args.chars().count() > 400
            {
                out["arguments"] = json!(truncate_chars(args, 400));
            }
            Some(out)
        }
        "tool/result" => {
            let msg = ev.get("message").unwrap_or(ev);
            let call_id = msg.get("toolCallId").or_else(|| ev.get("callId")).cloned().unwrap_or(Value::Null);
            let is_error = msg.get("isError").or_else(|| ev.get("is_error")).and_then(Value::as_bool).unwrap_or(false);
            let role = msg.get("role").and_then(Value::as_str).unwrap_or("tool");
            let preview = if let Some(arr) = msg.get("content").and_then(Value::as_array) {
                let text = arr.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(" ");
                truncate_chars(&text, MAX_PREVIEW_CHARS)
            } else if let Some(s) = msg.get("content").and_then(Value::as_str) {
                truncate_chars(s, MAX_PREVIEW_CHARS)
            } else {
                truncate_chars(&msg.to_string(), MAX_PREVIEW_CHARS)
            };
            Some(json!({
                "message": {
                    "role": role,
                    "toolCallId": call_id,
                    "isError": is_error,
                    "content": [{ "type": "text", "text": preview }],
                }
            }))
        }
        // Final report is delivered once via `subagent/end`.
        "assistant/message" => None,
        _ => None,
    }
}

async fn run_one_child(
    base_state: AgentServiceState,
    parent_task: String,
    parent_cancel: tokio_util::sync::CancellationToken,
    team_id: Option<String>,
    job: ResolvedChildJob,
    semaphore: Arc<Semaphore>,
    timeout_secs: u64,
) -> Value {
    let _permit = match semaphore.acquire_owned().await {
        Ok(p) => p,
        Err(_) => {
            return json!({
                "agent_id": job.agent_id, "role_id": job.role_id, "name": job.name,
                "status": "cancelled", "report": "", "error": "semaphore closed"
            });
        }
    };
    let root = base_state.workspace.root().to_path_buf();
    let started = std::time::Instant::now();
    let child_state = match resolve_child_state(
        &base_state,
        job.model_override.as_deref(),
        job.provider_override.as_deref(),
        job.effort_override.as_deref(),
        job.permission_mode,
    ) {
        Ok(s) => s,
        Err(err) => {
            let msg = format!("{err:#}");
            let _ = emit(
                &root,
                &parent_task,
                "subagent/end",
                json!({"agent_id": job.agent_id, "status": "failed", "result": {"report": "", "error": msg}}),
            )
            .await;
            return json!({
                "agent_id": job.agent_id, "role_id": job.role_id, "name": job.name,
                "status": "failed", "report": "", "error": msg
            });
        }
    };
    let child_model = child_state.default_model.clone();
    let child_provider = child_state.provider_name.clone();
    let child_effort = child_state.reasoning_effort.clone();
    let child_perm = child_state.permission_mode;
    let display_workspace = crate::tools::file_edit::display_path(&root).replace('\\', "/");

    let db_res = tokio::task::spawn_blocking({
        let root = root.clone();
        let child_id = job.agent_id.clone();
        let parent_id = parent_task.clone();
        let role_id = job.role_id.clone();
        let name = job.name.clone();
        let team_id = team_id.clone();
        let prompt = job.prompt.clone();
        let model = child_model.clone();
        let provider = child_provider.clone();
        let effort = child_effort.clone();
        move || -> Result<()> {
            let conn = open_db(&root)?;
            schema(&conn)?;
            let ts = super::now();
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at,parent_task_id,provider_name,reasoning_effort,fast_mode,permission_mode) VALUES(?1,?2,?3,'running',?4,?4,?5,?6,?7,0,?8)",
                params![child_id, prompt, model, ts, parent_id, provider, effort, child_perm.as_str()],
            )?;
            tx.execute(
                "INSERT INTO agent_session_meta(task_id,title,archived,workspace,kind,watched_task_id) VALUES(?1,?2,1,?3,'subagent',?4)",
                params![child_id, name, display_workspace, parent_id],
            )?;
            tx.execute(
                "INSERT INTO multi_agent_children(child_task_id,parent_task_id,role_id,agent_name,team_id,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
                params![child_id, parent_id, role_id, name, team_id, ts],
            )?;
            tx.commit()?;
            Ok(())
        }
    })
    .await;
    if let Err(err) = db_res.map_err(|e| anyhow!(e)).and_then(|r| r) {
        let msg = format!("failed creating child task: {err}");
        return json!({
            "agent_id": job.agent_id, "role_id": job.role_id, "name": job.name,
            "status": "failed", "report": "", "error": msg
        });
    }

    let _ = emit(
        &root,
        &parent_task,
        "subagent/start",
        json!({
            "agent_id": job.agent_id,
            "name": job.name,
            "role_id": job.role_id,
            "model": child_model,
            "permission_mode": child_perm.as_str(),
            "upstream": job.upstream,
        }),
    )
    .await;

    let cancel = parent_cancel.child_token();
    let run_id = uuid_like();
    let active = super::ActiveTask::new(run_id, cancel.clone());
    child_state
        .cancellations
        .lock()
        .await
        .insert(job.agent_id.clone(), active.clone());
    let ban_run_command = child_perm == PermissionMode::ReadOnly;
    routes::spawn_supervised_task(
        child_state.clone(),
        job.agent_id.clone(),
        active,
        child_model.clone(),
        job.prompt.clone(),
        1,
        ban_run_command,
        None,
    );

    let mut last_seq: i64 = -1;
    let deadline = started + Duration::from_secs(timeout_secs);
    let final_status: String;
    let mut final_report = String::new();
    let mut final_error: Option<String> = None;
    let mut tool_calls: usize = 0;

    loop {
        if parent_cancel.is_cancelled() {
            cancel.cancel();
            final_status = "cancelled".to_owned();
            final_error = Some("parent task cancelled".to_owned());
            break;
        }
        let poll_root = root.clone();
        let child_id = job.agent_id.clone();
        let after = last_seq;
        let snapshot = tokio::task::spawn_blocking(move || -> Result<(String, Vec<(i64, String, Value)>, String)> {
            let conn = open_db(&poll_root)?;
            let status: String = conn.query_row(
                "SELECT status FROM agent_tasks WHERE id=?1",
                [&child_id],
                |r| r.get(0),
            )?;
            let mut stmt = conn.prepare(
                "SELECT seq, kind, data FROM agent_task_events WHERE task_id=?1 AND seq>?2 AND kind IN ('tool/call','tool/result','assistant/message') ORDER BY seq ASC LIMIT 32",
            )?;
            let evs = stmt
                .query_map(params![child_id, after], |r| {
                    let s: i64 = r.get(0)?;
                    let k: String = r.get(1)?;
                    let raw: String = r.get(2)?;
                    Ok((s, k, raw))
                })?
                .filter_map(|r| r.ok())
                .filter_map(|(s, k, raw)| serde_json::from_str::<Value>(&raw).ok().map(|v| (s, k, v)))
                .collect::<Vec<_>>();
            let ans: String = conn
                .query_row(
                    "SELECT COALESCE(json_extract(data,'$.message.content'),'') FROM agent_task_events WHERE task_id=?1 AND kind='assistant/message' ORDER BY seq DESC LIMIT 1",
                    [&child_id],
                    |r| r.get(0),
                )
                .unwrap_or_default();
            Ok((status, evs, ans))
        })
        .await;

        if let Ok(Ok((status, evs, ans))) = snapshot {
            for (seq, kind, ev) in evs {
                last_seq = seq;
                if kind == "tool/call" {
                    tool_calls += 1;
                }
                if let Some(compact) = compact_forwarded_event(&kind, &ev) {
                    let _ = emit(
                        &root,
                        &parent_task,
                        "subagent/event",
                        json!({
                            "agent_id": job.agent_id,
                            "event_type": kind,
                            "event": compact,
                        }),
                    )
                    .await;
                }
            }
            if !matches!(status.as_str(), "running" | "cancelling") {
                final_report = ans;
                if status == "completed" {
                    final_status = "done".to_owned();
                } else {
                    final_status = status.clone();
                    final_error = Some(format!("child ended with status: {status}"));
                }
                break;
            }
        }
        if std::time::Instant::now() >= deadline {
            cancel.cancel();
            final_status = "timeout".to_owned();
            final_error = Some(format!("child timed out after {timeout_secs}s"));
            break;
        }
        tokio::time::sleep(Duration::from_millis(1200)).await;
    }

    let elapsed_s = (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let _ = emit(
        &root,
        &parent_task,
        "subagent/end",
        json!({
            "agent_id": job.agent_id,
            "status": final_status,
            "result": {
                "report": final_report,
                "error": final_error,
            }
        }),
    )
    .await;
    let (decision, evidence) = if final_status == "done" && !final_report.trim().is_empty() {
        ("accepted", format!("已完成（{elapsed_s}s / {tool_calls} 工具 / {} 字）", final_report.chars().count()))
    } else {
        ("unresolved", final_error.clone().unwrap_or_else(|| "无输出".to_owned()))
    };
    let _ = emit(
        &root,
        &parent_task,
        "subagent/review",
        json!({
            "agent_id": job.agent_id,
            "review": {
                "decision": decision,
                "evidence": evidence,
            }
        }),
    )
    .await;

    json!({
        "agent_id": job.agent_id,
        "role_id": job.role_id,
        "name": job.name,
        "upstream": job.upstream,
        "model": child_model,
        "permission_mode": child_perm.as_str(),
        "status": final_status,
        "elapsed_s": elapsed_s,
        "tool_count": tool_calls,
        "matched_specialized": job.matched_specialized,
        "report": final_report,
        "error": final_error,
    })
}

pub(crate) async fn handle_spawn_agents(
    state: &AgentServiceState,
    parent_task: &str,
    parent_cancel: &tokio_util::sync::CancellationToken,
    args: &Value,
) -> Result<Value> {
    let root = state.workspace.root();
    ensure!(
        !is_already_child(root, parent_task),
        "NESTED_SPAWN_DENIED: subagent tasks cannot spawn nested subagents (max depth = 1)"
    );
    let latest_state = state.clone().with_latest_config().await;
    let roles = load_roles(root)?;
    let teams = load_teams(root)?;
    let base_dir = skills_base_dir();

    let team_id = args["team"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let doc_path = args["doc_path"]
        .as_str()
        .or_else(|| args["input_docx"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let as_of_date = args["as_of_date"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let shared_task = args["task"].as_str().map(str::trim).unwrap_or("");

    let selected_team = if let Some(tid) = team_id {
        Some(
            teams
                .iter()
                .find(|t| t.id == tid)
                .ok_or_else(|| anyhow!("unknown team `{tid}`; call agents.list_teams() first"))?
                .clone(),
        )
    } else {
        None
    };

    let raw_inputs: Vec<SpawnAgentInput> = if let Some(arr) = args["agents"].as_array() {
        serde_json::from_value(Value::Array(arr.clone())).context("invalid `agents` array")?
    } else if let Some(team) = &selected_team {
        ensure!(
            !shared_task.is_empty(),
            "`task` is required when invoking a preset `team`"
        );
        team.roles
            .iter()
            .map(|rid| SpawnAgentInput {
                role_id: Some(rid.clone()),
                name: None,
                task: shared_task.to_owned(),
                model: None,
                provider: None,
                reasoning_effort: None,
                permission_mode: None,
                skill_paths: Vec::new(),
            })
            .collect()
    } else {
        bail!("provide either `team` (with `task`) or `agents` array");
    };

    ensure!(
        !raw_inputs.is_empty() && raw_inputs.len() <= HARD_MAX_AGENTS,
        "agents count must be in 1..={HARD_MAX_AGENTS}, got {}",
        raw_inputs.len()
    );

    let max_concurrency = args["max_concurrency"]
        .as_u64()
        .map(|v| v as usize)
        .or_else(|| selected_team.as_ref().map(|t| t.max_concurrency))
        .unwrap_or(DEFAULT_MAX_CONCURRENCY)
        .clamp(1, HARD_MAX_CONCURRENCY);
    let timeout_secs = args["timeout_secs"]
        .as_u64()
        .or_else(|| selected_team.as_ref().map(|t| t.timeout_secs))
        .unwrap_or(DEFAULT_TIMEOUT_SECS)
        .clamp(MIN_TIMEOUT_SECS, MAX_TIMEOUT_SECS);
    let post_check = args["post_check"]
        .as_str()
        .or_else(|| selected_team.as_ref().map(|t| t.post_check.as_str()))
        .unwrap_or("none")
        .to_owned();

    let need_doc_match = doc_path.is_some()
        && raw_inputs.iter().any(|inp| {
            inp.role_id
                .as_deref()
                .and_then(|rid| roles.iter().find(|r| r.id == rid))
                .is_some_and(|r| r.auto_match_dir.is_some() && r.max_matched > 0)
        });
    let (doc_headings, doc_full) = if need_doc_match {
        extract_doc_text_for_matching(root, doc_path.unwrap_or_default()).await
    } else {
        (String::new(), String::new())
    };

    let mut jobs = Vec::with_capacity(raw_inputs.len());
    for (idx, inp) in raw_inputs.into_iter().enumerate() {
        ensure!(!inp.task.trim().is_empty(), "agent[{idx}].task is empty");
        let role = if let Some(rid) = inp.role_id.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(
                roles
                    .iter()
                    .find(|r| r.id == rid)
                    .ok_or_else(|| anyhow!("unknown role_id `{rid}`; call agents.list_roles() first"))?
                    .clone(),
            )
        } else {
            None
        };
        let role_id = role
            .as_ref()
            .map(|r| r.id.clone())
            .unwrap_or_else(|| format!("custom_{}", idx + 1));
        let name = inp
            .name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| role.as_ref().map(|r| r.name.clone()))
            .unwrap_or_else(|| format!("子专席 {}", idx + 1));
        let upstream = role
            .as_ref()
            .and_then(|r| r.upstream.clone())
            .unwrap_or_else(|| "custom".to_owned());

        let req_perm_str = inp
            .permission_mode
            .as_deref()
            .or_else(|| role.as_ref().map(|r| r.permission_mode.as_str()))
            .unwrap_or("read_only");
        let req_perm = PermissionMode::parse(req_perm_str)
            .ok_or_else(|| anyhow!("invalid permission_mode `{req_perm_str}`"))?;
        let effective_perm = clamp_permission(req_perm, latest_state.permission_mode);

        let mut skill_blocks = Vec::new();
        let mut sources = role
            .as_ref()
            .map(|r| r.skill_sources.clone())
            .unwrap_or_default();
        sources.extend(inp.skill_paths);
        for src in sources {
            let p = resolve_safe_skill_file(&base_dir, root, &src)?;
            let body = std::fs::read_to_string(&p)
                .with_context(|| format!("failed reading skill {}", p.display()))?;
            skill_blocks.push((src, body));
        }

        let mut matched_meta = Vec::new();
        if let Some(r) = &role
            && let Some(rel_dir) = &r.auto_match_dir
            && r.max_matched > 0
            && (!doc_headings.is_empty() || !doc_full.is_empty())
        {
            let dir_path = base_dir.join(rel_dir);
            ensure!(
                !rel_dir.contains(".."),
                "auto_match_dir traversal rejected: {rel_dir}"
            );
            for (path, file_name, score, hits) in
                match_specialized_files(&dir_path, &doc_headings, &doc_full, r.max_matched)
            {
                let body = std::fs::read_to_string(&path).unwrap_or_default();
                skill_blocks.push((format!("{rel_dir}/{file_name}"), body));
                matched_meta.push(json!({"file": file_name, "score": score, "hits": hits}));
            }
        }

        let prompt = wrap_child_prompt(
            &name,
            &upstream,
            effective_perm,
            doc_path,
            as_of_date,
            inp.task.trim(),
            &skill_blocks,
        );
        jobs.push(ResolvedChildJob {
            agent_id: format!("task_sub_{}", uuid_like()),
            role_id,
            name,
            upstream,
            model_override: inp
                .model
                .or_else(|| role.as_ref().and_then(|r| r.model.clone())),
            provider_override: inp
                .provider
                .or_else(|| role.as_ref().and_then(|r| r.provider.clone())),
            effort_override: inp
                .reasoning_effort
                .or_else(|| role.as_ref().and_then(|r| r.reasoning_effort.clone())),
            permission_mode: effective_perm,
            prompt,
            matched_specialized: matched_meta,
        });
    }

    let started_all = std::time::Instant::now();
    let sem = Arc::new(Semaphore::new(max_concurrency));
    let mut handles = Vec::with_capacity(jobs.len());
    for job in jobs {
        handles.push(tokio::spawn(run_one_child(
            latest_state.clone(),
            parent_task.to_owned(),
            parent_cancel.clone(),
            team_id.map(str::to_owned),
            job,
            sem.clone(),
            timeout_secs,
        )));
    }
    let mut results = Vec::with_capacity(handles.len());
    for h in handles {
        match h.await {
            Ok(v) => results.push(v),
            Err(e) => results.push(json!({
                "agent_id": "",
                "role_id": "",
                "name": "",
                "upstream": "",
                "model": "",
                "permission_mode": "read_only",
                "status": "failed",
                "elapsed_s": 0.0,
                "tool_count": 0,
                "matched_specialized": [],
                "error": e.to_string(),
                "report": ""
            })),
        }
    }

    let standards_audit = if post_check == "standards_ledger" {
        let reports: Vec<String> = results
            .iter()
            .filter_map(|v| v["report"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        run_standards_ledger_post_check(&reports, as_of_date).await
    } else {
        json!({ "skipped": true })
    };

    let done_count = results.iter().filter(|v| v["status"] == "done").count();
    Ok(json!({
        "team": team_id,
        "completed": done_count,
        "total": results.len(),
        "wall_s": (started_all.elapsed().as_secs_f64() * 100.0).round() / 100.0,
        "synthesis_guidance": selected_team.as_ref().map(|t| t.synthesis_guidance.clone()),
        "results": results,
        "standards_ledger_audit": standards_audit,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_roles_and_teams_parse_and_link_valid_ids() {
        let dir = tempfile::TempDir::new().unwrap();
        let roles: RolesFile = serde_json::from_str(DEFAULT_ROLES_JSON).unwrap();
        let teams: TeamsFile = serde_json::from_str(DEFAULT_TEAMS_JSON).unwrap();
        let role_ids: BTreeSet<&str> = roles.roles.iter().map(|r| r.id.as_str()).collect();
        assert!(role_ids.len() >= 6);
        for t in &teams.teams {
            for rid in &t.roles {
                assert!(
                    role_ids.contains(rid.as_str()),
                    "team `{}` references unknown role `{rid}`",
                    t.id
                );
            }
        }
        let listed = handle_list_roles(dir.path()).unwrap();
        assert_eq!(listed["override_active"], false);
        assert!(listed["roles"].as_array().unwrap().len() >= 6);
    }

    #[test]
    fn permission_clamp_never_escalates_above_parent() {
        assert_eq!(
            clamp_permission(PermissionMode::WorkspaceWrite, PermissionMode::ReadOnly),
            PermissionMode::ReadOnly
        );
        assert_eq!(
            clamp_permission(PermissionMode::ReadOnly, PermissionMode::FullAccess),
            PermissionMode::ReadOnly
        );
        assert_eq!(
            clamp_permission(PermissionMode::WorkspaceWrite, PermissionMode::AutoReview),
            PermissionMode::WorkspaceWrite
        );
    }

    #[test]
    fn specialized_auto_match_ranks_by_headings_then_body_and_ignores_underscores() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("_README.md"),
            "---\nscheme_type: \"说明\"\nkeywords: [\"隧道\"]\n---\nignored",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("有限空间作业.md"),
            "---\nscheme_type: \"有限空间作业\"\nkeywords: [\"有限空间\", \"隧道\"]\n---\nbody",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("临时用电工程.md"),
            "---\nscheme_type: \"临时用电工程\"\nkeywords: [\"临时用电\", \"配电\"]\n---\nbody",
        )
        .unwrap();
        let hits = match_specialized_files(
            dir.path(),
            "5.1 有限空间通风与监测",
            "隧道内有限空间作业，临时用电配电",
            2,
        );
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].1, "有限空间作业.md");
        assert_eq!(hits[1].1, "临时用电工程.md");
    }

    #[test]
    fn path_traversal_in_skill_source_is_rejected() {
        let base = tempfile::TempDir::new().unwrap();
        let ws = tempfile::TempDir::new().unwrap();
        let err = resolve_safe_skill_file(base.path(), ws.path(), "../../etc/passwd").unwrap_err();
        assert!(err.to_string().contains("traversal"));
    }

    #[test]
    fn custom_override_roles_json_replaces_builtin_catalog() {
        let ws = tempfile::TempDir::new().unwrap();
        let d = override_dir(ws.path());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("roles.json"),
            r#"{"roles":[{"id":"custom_a","name":"自定义A","permission_mode":"read_only","skill_sources":[]}]}"#,
        )
        .unwrap();
        let listed = handle_list_roles(ws.path()).unwrap();
        assert_eq!(listed["override_active"], true);
        assert_eq!(listed["roles"].as_array().unwrap().len(), 1);
        assert_eq!(listed["roles"][0]["id"], "custom_a");
    }

    #[test]
    fn compact_forwarded_event_truncates_tool_results_and_skips_assistant_message() {
        let huge = "规".repeat(50_000);
        let ev = json!({
            "message": {
                "role": "tool",
                "toolCallId": "c1",
                "isError": false,
                "content": [{ "type": "text", "text": huge }]
            }
        });
        let compacted = compact_forwarded_event("tool/result", &ev).unwrap();
        let text = compacted["message"]["content"][0]["text"].as_str().unwrap();
        assert!(text.chars().count() < 300);
        assert!(text.contains("已精简"));
        assert_eq!(compacted["message"]["toolCallId"], "c1");
        assert!(compact_forwarded_event("assistant/message", &json!({"message": {"content": "big"}})).is_none());
    }

    #[tokio::test]
    async fn extract_doc_text_for_matching_parses_real_docx_zip() {
        let dir = tempfile::TempDir::new().unwrap();
        let docx = dir.path().join("sample.docx");
        let make_py = r#"import sys, zipfile
with zipfile.ZipFile(sys.argv[1], 'w') as z:
    z.writestr('word/document.xml', '<w:document><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>有限空间通风</w:t></w:r></w:p><w:p><w:r><w:t>隧道内临时用电</w:t></w:r></w:p></w:body></w:document>')
"#;
        let st = std::process::Command::new("python3").arg("-c").arg(make_py).arg(&docx).status().unwrap();
        assert!(st.success());
        let (heads, full) = extract_doc_text_for_matching(dir.path(), "sample.docx").await;
        assert!(heads.contains("有限空间通风"), "heads={heads:?}");
        assert!(full.contains("隧道内临时用电"), "full={full:?}");
    }
}
