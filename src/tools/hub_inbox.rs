//! Shared QuickAgent Hub Task Inbox, Digital Employee policy store, secret redactor,
//! and built-in local AI tools (`hub.inbox_list`, `hub.inbox_update`, `hub.reply_room`).

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxStatus {
    #[default]
    Pending,
    AiReviewing,
    Running,
    NeedsHuman,
    Completed,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxTask {
    pub id: String,
    pub room_id: String,
    pub room_name: String,
    pub sender_id: String,
    pub sender_name: String,
    #[serde(default)]
    pub from_ai: bool,
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub status: InboxStatus,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub local_task_id: Option<String>,
    #[serde(default)]
    pub result_summary: Option<String>,
    #[serde(default)]
    pub replied: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HubInboxStore {
    #[serde(default)]
    pub tasks: Vec<InboxTask>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationPolicy {
    #[default]
    HumanConfirm,
    AiAutoReview,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HubPolicyStore {
    /// Keyed by lowercased colleague account name.
    #[serde(default)]
    pub colleagues: BTreeMap<String, DelegationPolicy>,
}

pub fn inbox_path() -> PathBuf {
    crate::server::ai_proxy::config_dir().join("hub-inbox-v1.json")
}

pub fn policy_path() -> PathBuf {
    crate::server::ai_proxy::config_dir().join("hub-policy-v1.json")
}

fn atomic_write_json(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).with_context(|| format!("failed to persist {}: {err}", path.display()))?;
    }
    Ok(())
}

pub fn load_inbox_from(path: &Path) -> HubInboxStore {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_inbox_to(path: &Path, store: &HubInboxStore) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(store)?;
    atomic_write_json(path, &bytes)
}

pub fn load_policy_from(path: &Path) -> HubPolicyStore {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_policy_to(path: &Path, store: &HubPolicyStore) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(store)?;
    atomic_write_json(path, &bytes)
}

/// Redact common API keys, Bearer tokens, and secret env assignments before outbound sharing
/// or posting AI replies back to a Hub room.
pub fn redact_sensitive_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for (idx, line) in input.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&redact_line(line));
    }
    out
}

fn redact_line(line: &str) -> String {
    // Mask KEY=value / KEY: value lines when the key clearly denotes a secret.
    if let Some(pos) = line.find(['=', ':']) {
        let lhs = line[..pos].trim().to_ascii_uppercase();
        let is_secret_key = ["API_KEY", "SECRET", "PASSWORD", "TOKEN", "PRIVATE_KEY", "ACCESS_KEY"]
            .iter()
            .any(|kw| lhs.contains(kw))
            && lhs.len() <= 64
            && !lhs.contains(' ');
        if is_secret_key {
            let rhs = line[pos + 1..].trim();
            if rhs.len() >= 8 && !rhs.starts_with("[REDACTED") {
                let sep = &line[pos..=pos];
                return format!("{}{sep} [REDACTED]", &line[..pos]);
            }
        }
    }

    // Mask standalone token prefixes token-by-token while preserving whitespace.
    let mut result = String::with_capacity(line.len());
    let mut rest = line;
    while !rest.is_empty() {
        if let Some(ws_end) = rest.find(|c: char| !c.is_whitespace()) {
            if ws_end > 0 {
                result.push_str(&rest[..ws_end]);
                rest = &rest[ws_end..];
            }
        } else {
            result.push_str(rest);
            break;
        }
        let tok_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let token = &rest[..tok_end];
        rest = &rest[tok_end..];
        let cleaned = token.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '('));
        if is_secret_token(cleaned) {
            result.push_str("[REDACTED]");
        } else {
            result.push_str(token);
        }
    }
    result
}

fn is_secret_token(tok: &str) -> bool {
    let prefixes = [
        "sk-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "github_pat_",
        "AIza",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "AKIA",
    ];
    prefixes
        .iter()
        .any(|p| tok.starts_with(p) && tok.len() >= p.len() + 14)
}

#[derive(Deserialize)]
struct HubSessionFile {
    server: String,
    token: String,
}

fn find_hub_session() -> Option<HubSessionFile> {
    let cfg = crate::server::ai_proxy::config_dir();
    let mut candidates = vec![cfg.join("hub-session-v2.json")];
    if let Some(parent) = cfg.parent() {
        candidates.push(parent.join("hub-session-v2.json"));
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/share/quickagent/hub-session-v2.json"));
        candidates.push(h.join("Library/Application Support/quickagent/hub-session-v2.json"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(appdata).join("quickagent").join("hub-session-v2.json"));
    }
    for path in candidates {
        if let Ok(bytes) = fs::read(&path)
            && let Ok(sess) = serde_json::from_slice::<HubSessionFile>(&bytes)
            && !sess.server.is_empty()
            && !sess.token.is_empty()
        {
            return Some(sess);
        }
    }
    None
}

fn is_private_or_local_host(host: &str) -> bool {
    let lower = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".local") || lower.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                let [a, b, ..] = v4.octets();
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || (a == 100 && (64..=127).contains(&b))
            }
            IpAddr::V6(v6) => {
                let seg0 = v6.segments()[0];
                v6.is_loopback() || (seg0 & 0xfe00) == 0xfc00 || (seg0 & 0xffc0) == 0xfe80
            }
        };
    }
    false
}

fn validate_hub_origin(raw: &str) -> Result<String> {
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| anyhow!("invalid Hub server URL"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(anyhow!("unsupported Hub scheme"));
    }
    if url.scheme() == "http" && !is_private_or_local_host(url.host_str().unwrap_or("")) {
        return Err(anyhow!("public Hub servers require https://"));
    }
    Ok(url.origin().ascii_serialization())
}

pub fn definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "hub_inbox_list",
            "description": "Read the user's QuickAgent Hub Task Inbox (delegated tasks, @Agent requests, and observer suggestions received from colleagues).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "status": {
                        "type": "string",
                        "enum": ["all", "pending", "ai_reviewing", "running", "needs_human", "completed", "dismissed"],
                        "default": "all"
                    },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 30 }
                }
            },
            "outputSchema": {
                "type": "object",
                "required": ["total", "pending_count", "tasks"],
                "properties": {
                    "total": { "type": "integer" },
                    "pending_count": { "type": "integer" },
                    "tasks": { "type": "array", "items": { "type": "object" } }
                }
            }
        }),
        json!({
            "name": "hub_inbox_update",
            "description": "Update a QuickAgent Hub Task Inbox item's status (e.g. mark completed with a result_summary, or escalate to needs_human when manual approval is required).",
            "inputSchema": {
                "type": "object",
                "required": ["id", "status"],
                "properties": {
                    "id": { "type": "string" },
                    "status": {
                        "type": "string",
                        "enum": ["pending", "ai_reviewing", "running", "needs_human", "completed", "dismissed"]
                    },
                    "result_summary": { "type": "string" },
                    "local_task_id": { "type": "string" }
                }
            },
            "outputSchema": {
                "type": "object",
                "required": ["ok", "task"],
                "properties": {
                    "ok": { "type": "boolean" },
                    "task": { "type": "object" }
                }
            }
        }),
        json!({
            "name": "hub_reply_room",
            "description": "Send a redacted text reply or delegated task back to a QuickAgent Hub room using the user's logged-in Hub session, optionally marking an inbox task as replied and completed.",
            "inputSchema": {
                "type": "object",
                "required": ["room_id", "text"],
                "properties": {
                    "room_id": { "type": "string" },
                    "text": { "type": "string" },
                    "kind": { "type": "string", "enum": ["text", "task"], "default": "text" },
                    "inbox_id": { "type": "string" }
                }
            },
            "outputSchema": {
                "type": "object",
                "required": ["ok", "seq"],
                "properties": {
                    "ok": { "type": "boolean" },
                    "seq": { "type": "integer" }
                }
            }
        }),
    ]
}

pub async fn execute(name: &str, args: &Value) -> Result<Value> {
    match name {
        "hub_inbox_list" => {
            let status_filter = args.get("status").and_then(Value::as_str).unwrap_or("all");
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(30)
                .clamp(1, 100) as usize;
            let store = load_inbox_from(&inbox_path());
            let pending_count = store
                .tasks
                .iter()
                .filter(|t| matches!(t.status, InboxStatus::Pending | InboxStatus::NeedsHuman | InboxStatus::AiReviewing))
                .count();
            let filtered: Vec<&InboxTask> = store
                .tasks
                .iter()
                .filter(|t| {
                    status_filter == "all"
                        || serde_json::to_value(t.status)
                            .ok()
                            .and_then(|v| v.as_str().map(|s| s == status_filter))
                            .unwrap_or(false)
                })
                .take(limit)
                .collect();
            Ok(json!({
                "total": store.tasks.len(),
                "pending_count": pending_count,
                "tasks": filtered,
            }))
        }
        "hub_inbox_update" => {
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("missing required `id`"))?;
            let status_val = args
                .get("status")
                .cloned()
                .ok_or_else(|| anyhow!("missing required `status`"))?;
            let status: InboxStatus = serde_json::from_value(status_val)
                .map_err(|_| anyhow!("invalid `status` value"))?;
            let summary = args
                .get("result_summary")
                .and_then(Value::as_str)
                .map(redact_sensitive_text);
            let local_task_id = args
                .get("local_task_id")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let path = inbox_path();
            let mut store = load_inbox_from(&path);
            let now = chrono::Utc::now().timestamp_millis();
            let task = store
                .tasks
                .iter_mut()
                .find(|t| t.id == id)
                .ok_or_else(|| anyhow!("inbox task `{id}` not found"))?;
            task.status = status;
            task.updated_at = now;
            if let Some(s) = summary {
                task.result_summary = Some(s);
            }
            if let Some(tid) = local_task_id {
                task.local_task_id = Some(tid);
            }
            let updated = task.clone();
            save_inbox_to(&path, &store)?;
            Ok(json!({ "ok": true, "task": updated }))
        }
        "hub_reply_room" => {
            let room_id = args
                .get("room_id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("missing required `room_id`"))?;
            let raw_text = args
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow!("missing required `text`"))?;
            let kind = args.get("kind").and_then(Value::as_str).unwrap_or("text");
            if !matches!(kind, "text" | "task") {
                return Err(anyhow!("`kind` must be `text` or `task`"));
            }
            let text = redact_sensitive_text(raw_text);
            if text.len() > 16_384 {
                return Err(anyhow!("Hub reply exceeds 16 KiB limit"));
            }
            let session = find_hub_session()
                .ok_or_else(|| anyhow!("未找到已登录的 QuickAgent Hub 会话，请先在桌面端登录 Hub"))?;
            let origin = validate_hub_origin(&session.server)?;
            let mut rand_bytes = [0u8; 16];
            getrandom::fill(&mut rand_bytes).map_err(|e| anyhow!("rng error: {e}"))?;
            let client_id = base64::Engine::encode(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                rand_bytes,
            );
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(12))
                .build()?;
            let resp = client
                .post(format!("{origin}/agent/hub/v2/messages"))
                .bearer_auth(&session.token)
                .json(&json!({
                    "room_id": room_id,
                    "client_id": client_id,
                    "kind": kind,
                    "text": text,
                }))
                .send()
                .await
                .context("failed to reach Hub server")?;
            let status = resp.status();
            let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
            if !status.is_success() {
                let err_msg = body["error"]
                    .as_str()
                    .unwrap_or("Hub rejected the message");
                return Err(anyhow!("Hub HTTP {status}: {err_msg}"));
            }
            let seq = body["seq"].as_i64().unwrap_or(0);
            if let Some(inbox_id) = args.get("inbox_id").and_then(Value::as_str) {
                let path = inbox_path();
                let mut store = load_inbox_from(&path);
                if let Some(task) = store.tasks.iter_mut().find(|t| t.id == inbox_id) {
                    task.replied = true;
                    task.status = InboxStatus::Completed;
                    task.updated_at = chrono::Utc::now().timestamp_millis();
                    if task.result_summary.is_none() {
                        task.result_summary = Some(text.chars().take(400).collect());
                    }
                    let _ = save_inbox_to(&path, &store);
                }
            }
            Ok(json!({ "ok": true, "seq": seq }))
        }
        _ => Err(anyhow!("unknown hub tool `{name}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_api_keys_and_env_secrets_while_preserving_normal_code() {
        let sample = "API_KEY=sk-1234567890abcdef1234567890\nnormal line with token sk-abcdef123456789012345678\ncargo test --lib";
        let redacted = redact_sensitive_text(sample);
        assert!(!redacted.contains("sk-1234567890"));
        assert!(!redacted.contains("sk-abcdef1234567890"));
        assert!(redacted.contains("[REDACTED]"));
        assert!(redacted.contains("cargo test --lib"));
    }

    #[test]
    fn inbox_store_round_trips_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hub-inbox-v1.json");
        let store = HubInboxStore {
            tasks: vec![InboxTask {
                id: "hub:r1:1".into(),
                room_id: "r1".into(),
                room_name: "联调群".into(),
                sender_id: "u1".into(),
                sender_name: "李明".into(),
                from_ai: false,
                kind: "task".into(),
                text: "查一下编译慢的原因".into(),
                context: "李明: 最近编译慢".into(),
                status: InboxStatus::Pending,
                created_at: 1000,
                updated_at: 1000,
                local_task_id: None,
                result_summary: None,
                replied: false,
            }],
        };
        save_inbox_to(&path, &store).unwrap();
        let loaded = load_inbox_from(&path);
        assert_eq!(loaded.tasks.len(), 1);
        assert_eq!(loaded.tasks[0].id, "hub:r1:1");
        assert_eq!(loaded.tasks[0].status, InboxStatus::Pending);

        let p_path = dir.path().join("hub-policy-v1.json");
        let mut pol = HubPolicyStore::default();
        pol.colleagues
            .insert("李明".into(), DelegationPolicy::AiAutoReview);
        save_policy_to(&p_path, &pol).unwrap();
        let loaded_pol = load_policy_from(&p_path);
        assert_eq!(
            loaded_pol.colleagues.get("李明").copied(),
            Some(DelegationPolicy::AiAutoReview)
        );
    }
}
