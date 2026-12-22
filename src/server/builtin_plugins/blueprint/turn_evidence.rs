//! Deterministic, token-free extraction of compact evidence for a completed agent turn.
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeSet, HashMap}, path::Path};

const CARD_LIMIT: usize = 6 * 1024;
const SOURCE_EXTENSIONS: &[&str] = &["rs", "ts", "tsx", "js", "jsx", "py", "go", "java", "kt", "swift", "c", "h", "cpp", "hpp", "cs", "rb", "php", "vue", "svelte"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct TurnEvidenceCard {
    pub task_id: String,
    pub turn: usize,
    pub workspace: String,
    pub start_seq: i64,
    pub end_seq: i64,
    pub user_intent: String,
    pub read_files: Vec<String>,
    pub edited_files: Vec<String>,
    pub touched_symbols: Vec<String>,
    pub key_errors: Vec<String>,
    pub assistant_summary: String,
    #[serde(default)]
    pub touched_resources: Vec<String>,
    pub worth_archiving: bool,
    pub archivist_status: String,
    pub touched_blueprint: Vec<String>,
    pub undo_id: Option<String>,
}

#[derive(Default)]
struct EventEvidence {
    intent: String,
    reads: BTreeSet<String>,
    edits: BTreeSet<String>,
    symbols: BTreeSet<String>,
    errors: Vec<String>,
    resources: BTreeSet<String>,
    summaries: Vec<String>,
    end_seq: i64,
}

/// Create the durable ledger table. Safe to call on every extraction.
pub(crate) fn ensure_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS blueprint_turn_evidence (
            task_id TEXT NOT NULL,
            turn INTEGER NOT NULL,
            workspace TEXT NOT NULL,
            start_seq INTEGER NOT NULL,
            end_seq INTEGER NOT NULL,
            user_intent TEXT NOT NULL DEFAULT '',
            read_files_json TEXT NOT NULL DEFAULT '[]',
            edited_files_json TEXT NOT NULL DEFAULT '[]',
            touched_symbols_json TEXT NOT NULL DEFAULT '[]',
            key_errors_json TEXT NOT NULL DEFAULT '[]',
            assistant_summary TEXT NOT NULL DEFAULT '',
            worth_archiving INTEGER NOT NULL DEFAULT 0,
            archivist_status TEXT NOT NULL DEFAULT 'pending',
            touched_blueprint_json TEXT NOT NULL DEFAULT '[]',
            touched_resources_json TEXT NOT NULL DEFAULT '[]',
            undo_id TEXT,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            PRIMARY KEY(task_id, turn)
        );
        CREATE TABLE IF NOT EXISTS blueprint_archivist_tasks (
            child_task_id TEXT PRIMARY KEY, parent_task_id TEXT NOT NULL, turn INTEGER NOT NULL,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );"
    )?;
    let has_resources: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('blueprint_turn_evidence') WHERE name='touched_resources_json')",
        [], |row| row.get(0),
    )?;
    if !has_resources {
        conn.execute("ALTER TABLE blueprint_turn_evidence ADD COLUMN touched_resources_json TEXT NOT NULL DEFAULT '[]'", [])?;
    }
    Ok(())
}

/// Extract one root conversation turn using only its recorded host events, then cache it.
pub(crate) fn extract_turn_evidence(
    conn: &Connection,
    workspace: &Path,
    task_id: &str,
    turn: usize,
) -> Result<TurnEvidenceCard> {
    ensure_schema(conn)?;
    let (start_seq, next_start): (Option<i64>, Option<i64>) = conn.query_row(
        "SELECT
            MIN(CASE WHEN CAST(json_extract(data,'$.turn') AS INTEGER)=?2 THEN seq END),
            MIN(CASE WHEN CAST(json_extract(data,'$.turn') AS INTEGER)>?2 THEN seq END)
         FROM agent_task_events WHERE task_id=?1
           AND kind='user/message' AND COALESCE(json_extract(data,'$.task_node_id'),'n0') IN ('n0','request')",
        params![task_id, turn as i64],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let start_seq = start_seq.context("turn has no recorded user message")?;
    let mut stmt = conn.prepare(
        "SELECT seq,kind,data FROM agent_task_events WHERE task_id=?1 AND seq>=?2 AND (?3 IS NULL OR seq<?3) ORDER BY seq"
    )?;
    let rows = stmt.query_map(params![task_id, start_seq, next_start], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
    })?;
    let events = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut evidence = parse_events(&events, workspace);
    evidence.end_seq = events.last().map(|row| row.0).unwrap_or(start_seq);
    if evidence.intent.is_empty() {
        evidence.intent = "".into();
    }
    let workspace_display = crate::tools::file_edit::display_path(workspace);
    let mut card = TurnEvidenceCard {
        task_id: task_id.to_owned(),
        turn,
        workspace: normalize_path(&workspace_display),
        start_seq,
        end_seq: evidence.end_seq,
        user_intent: clip(&evidence.intent, 900),
        read_files: evidence.reads.into_iter().take(40).collect(),
        edited_files: evidence.edits.into_iter().take(40).collect(),
        touched_symbols: evidence.symbols.into_iter().take(60).collect(),
        key_errors: dedupe(evidence.errors).into_iter().take(12).collect(),
        assistant_summary: clip(&evidence.summaries.join("\n"), 1800),
        touched_resources: evidence.resources.into_iter().take(40).collect(),
        worth_archiving: false,
        archivist_status: "pending".into(),
        touched_blueprint: Vec::new(),
        undo_id: None,
    };
    let has_source = card.read_files.iter().chain(&card.edited_files).any(|path| is_source_path(path));
    if has_source && workspace.join(".codex-workspace-mcp/codex_state.db").is_file() {
        card.touched_symbols.extend(extract_symbols(workspace, &card.read_files, &card.edited_files));
    }
    card.touched_symbols.sort();
    card.touched_symbols.dedup();
    card.worth_archiving = is_worth_archiving(&card);
    if !card.worth_archiving {
        card.archivist_status = "skipped".into();
    }
    fit_card(&mut card);
    persist(conn, &card)?;
    Ok(card)
}

pub(crate) fn read_or_extract(conn: &Connection, workspace: &Path, task_id: &str, turn: usize) -> Result<TurnEvidenceCard> {
    ensure_schema(conn)?;
    let cached = conn.query_row(
        "SELECT workspace,start_seq,end_seq,user_intent,read_files_json,edited_files_json,touched_symbols_json,key_errors_json,assistant_summary,worth_archiving,archivist_status,touched_blueprint_json,undo_id,touched_resources_json FROM blueprint_turn_evidence WHERE task_id=?1 AND turn=?2",
        params![task_id, turn as i64],
        |row| Ok(TurnEvidenceCard {
            task_id: task_id.to_owned(), turn, workspace: row.get(0)?, start_seq: row.get(1)?, end_seq: row.get(2)?,
            user_intent: row.get(3)?, read_files: serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default(),
            edited_files: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
            touched_symbols: serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or_default(),
            key_errors: serde_json::from_str(&row.get::<_, String>(7)?).unwrap_or_default(), assistant_summary: row.get(8)?,
            worth_archiving: row.get::<_, i64>(9)? != 0, archivist_status: row.get(10)?,
            touched_blueprint: touched_blueprint_values(&row.get::<_, String>(11)?), undo_id: row.get(12)?,
            touched_resources: serde_json::from_str(&row.get::<_, String>(13)?).unwrap_or_default(),
        })
    ).optional()?;
    match cached { Some(card) => Ok(card), None => extract_turn_evidence(conn, workspace, task_id, turn) }
}

pub(crate) fn task_turns(conn: &Connection, task_id: &str) -> Result<Value> {
    ensure_schema(conn)?;
    let mut stmt = conn.prepare("SELECT turn,archivist_status,worth_archiving,touched_blueprint_json,undo_id,assistant_summary FROM blueprint_turn_evidence WHERE task_id=?1 ORDER BY turn")?;
    let rows = stmt.query_map([task_id], |row| {
        let touched = touched_blueprint_json(&row.get::<_, String>(3)?);
        Ok(json!({
            "turn":row.get::<_,i64>(0)?,
            "status":row.get::<_,String>(1)?,
            "worth_archiving":row.get::<_,bool>(2)?,
            "touched_nodes":touched["touched_nodes"].as_array().cloned().unwrap_or_default(),
            "touched_edges":touched["touched_edges"].as_array().cloned().unwrap_or_default(),
            "undo_id":row.get::<_,Option<String>>(4)?,
            "summary":row.get::<_,String>(5)?
        }))
    })?;
    let mut turns = Vec::new();
    for row in rows { turns.push(row?); }
    Ok(json!({"task_id":task_id,"turns":turns}))
}

fn parse_events(events: &[(i64, String, String)], workspace: &Path) -> EventEvidence {
    let mut evidence = EventEvidence::default();
    let mut calls = HashMap::<String, (String, Value)>::new();
    for (_, kind, raw) in events {
        let Ok(data) = serde_json::from_str::<Value>(raw) else { continue };
        match kind.as_str() {
            "user/message" if evidence.intent.is_empty() => {
                evidence.intent = text_value(data.pointer("/message/content").unwrap_or(&Value::Null));
                for name in attachment_names(&data) { evidence.resources.insert(clip(&format!("attachment:{name}"), 180)); }
            }
            "assistant/message" => {
                let content = text_value(data.pointer("/message/content").unwrap_or(&Value::Null));
                if !content.trim().is_empty() && data.pointer("/message/tool_calls").is_none_or(|calls| calls.as_array().is_none_or(Vec::is_empty)) {
                    evidence.summaries.push(clip(&content, 900));
                }
            }
            "tool/call" => {
                let name = data["name"].as_str().unwrap_or_default();
                let args = parse_arguments(&data["arguments"]);
                if let Some(call_id) = data["callId"].as_str() {
                    calls.insert(call_id.to_owned(), (name.to_owned(), args.clone()));
                }
                record_paths(name, &args, workspace, &mut evidence);
            }
            "tool/result" => {
                let Some(call_id) = data.pointer("/message/toolCallId").and_then(Value::as_str) else { continue };
                let Some((name, _)) = calls.get(call_id) else { continue };
                let payload = data.pointer("/meta/result").or_else(|| data.pointer("/message/content")).unwrap_or(&Value::Null);
                if data.pointer("/message/isError") == Some(&Value::Bool(true)) {
                    let message = text_value(payload);
                    if !message.is_empty() { evidence.errors.push(clip(&message, 260)); }
                }
                if name == "process.exec_command" {
                    if let Some(code) = payload.get("exit_code").and_then(Value::as_i64).filter(|code| *code != 0) {
                        evidence.errors.push(format!("process.exec_command exited with code {code}: {}", clip(&text_value(payload.get("stderr").unwrap_or(&Value::Null)), 180)));
                    }
                }
            }
            "program/error" => {
                let summary = text_value(&data);
                if !summary.is_empty() { evidence.errors.push(clip(&summary, 260)); }
            }
            _ => {}
        }
    }
    evidence
}

fn touched_blueprint_json(raw: &str) -> Value {
    let Ok(value) = serde_json::from_str::<Value>(raw) else { return json!({"touched_nodes":[],"touched_edges":[]}) };
    match value {
        Value::Object(object) => json!({
            "touched_nodes":object.get("touched_nodes").and_then(Value::as_array).cloned().unwrap_or_default(),
            "touched_edges":object.get("touched_edges").and_then(Value::as_array).cloned().unwrap_or_default()
        }),
        Value::Array(items) => json!({"touched_nodes":items,"touched_edges":[]}),
        _ => json!({"touched_nodes":[],"touched_edges":[]}),
    }
}

fn touched_blueprint_values(raw: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<Value>(raw) else { return Vec::new() };
    let mut values = BTreeSet::new();
    match value {
        Value::Array(items) => values.extend(items.into_iter().filter_map(|item| item.as_str().map(str::to_owned))),
        Value::Object(object) => for key in ["touched_nodes", "touched_edges"] {
            values.extend(object.get(key).and_then(Value::as_array).into_iter().flatten()
                .filter_map(|item| item.as_str().map(str::to_owned)));
        },
        _ => {}
    }
    values.into_iter().collect()
}

fn parse_arguments(value: &Value) -> Value {
    match value {
        Value::String(raw) => serde_json::from_str(raw).unwrap_or(Value::Null),
        other => other.clone(),
    }
}

fn record_paths(name: &str, args: &Value, workspace: &Path, evidence: &mut EventEvidence) {
    let mut paths = Vec::new();
    if let Some(path) = args.get("path").and_then(Value::as_str) { paths.push(path.to_owned()); }
    for key in ["files", "paths"] {
        if let Some(items) = args.get(key).and_then(Value::as_array) {
            paths.extend(items.iter().filter_map(|item| item.as_str()
                .or_else(|| item.get("path").and_then(Value::as_str)).map(str::to_owned)));
        }
    }
    let read = matches!(name, "io.read" | "io.read_lines" | "io.read_chunk" | "io.search" | "io.stat" | "read_file" | "read_file_lines" | "read_file_chunk");
    let edit = matches!(name, "io.edit" | "io.apply_edits" | "io.write" | "io.replace" | "io.rename" | "edit_file" | "write_file" | "apply_patch");
    let category = name.split("__").next().unwrap_or(name);
    if matches!(category, "word" | "excel" | "pdf" | "ppt") {
        let target = paths.first().map(|path| workspace_path(workspace, path)).unwrap_or_else(|| name.to_owned());
        evidence.resources.insert(clip(&format!("doc:{target}"), 180));
    } else if category == "db" {
        let target = args.get("table").or_else(|| args.get("connection")).and_then(Value::as_str).unwrap_or(name);
        evidence.resources.insert(clip(&format!("db:{target}"), 180));
    } else if category == "ssh" {
        let target = args.get("host").and_then(Value::as_str).unwrap_or(name);
        evidence.resources.insert(clip(&format!("ssh:{target}"), 180));
    } else if name.starts_with("web_search") || name == "fetch" || name.starts_with("browser") {
        let target = args.get("query").or_else(|| args.get("url")).and_then(Value::as_str).unwrap_or(name);
        evidence.resources.insert(clip(&format!("web:{target}"), 180));
    }
    if !read && !edit { return; }
    for path in paths {
        let path = workspace_path(workspace, &path);
        if !is_knowledge_path(&path) { continue; }
        if read { evidence.reads.insert(path.clone()); }
        if edit { evidence.edits.insert(path); }
    }
}

fn workspace_path(workspace: &Path, path: &str) -> String {
    let normalized = normalize_path(path);
    let workspace = normalize_path(&crate::tools::file_edit::display_path(workspace));
    let trimmed = normalized.trim_start_matches("./");
    let is_absolute = Path::new(path).is_absolute() || has_windows_drive(&normalized);
    if is_absolute {
        let lower_path = normalized.to_ascii_lowercase();
        let lower_root = workspace.trim_end_matches('/').to_ascii_lowercase();
        if lower_path.starts_with(&format!("{lower_root}/")) {
            return normalized[workspace.trim_end_matches('/').len() + 1..].to_owned();
        }
    }
    trimmed.to_owned()
}

fn normalize_path(path: &str) -> String {
    let mut value = path.replace('\\', "/");
    if let Some(rest) = value.strip_prefix("//?/UNC/") {
        value = format!("//{rest}");
    } else if let Some(rest) = value.strip_prefix("//?/") {
        value = rest.to_owned();
    }
    let prefix = if value.starts_with("//") { "//" } else if value.starts_with('/') { "/" } else { "" };
    let components = value.split('/').filter(|part| !part.is_empty()).collect::<Vec<_>>();
    format!("{prefix}{}", components.join("/"))
}

fn has_windows_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'/' | b'\\')
}

const KNOWLEDGE_FILE_EXTENSIONS: &[&str] = &["rs","ts","tsx","js","jsx","py","go","java","kt","swift","c","h","cpp","hpp","cs","rb","php","vue","svelte","md","txt","rst","docx","xlsx","xls","pptx","pdf","csv","tsv","sql","json","yaml","yml","toml","xml","html","ini","conf"];

fn is_knowledge_path(path: &str) -> bool {
    Path::new(path).extension().and_then(|ext| ext.to_str()).is_some_and(|ext| KNOWLEDGE_FILE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn is_source_path(path: &str) -> bool {
    Path::new(path).extension().and_then(|ext| ext.to_str()).is_some_and(|ext| SOURCE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn extract_symbols(workspace: &Path, reads: &[String], edits: &[String]) -> Vec<String> {
    let mut symbols = BTreeSet::new();
    for file in reads.iter().chain(edits).take(20) {
        let query = Path::new(file).file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
        if query.is_empty() { continue; }
        let request = crate::index::code_map::Request {
            query: query.to_owned(), language: None, file_path: Some(file.clone()), directory: None,
            offset: 0, group_offset: 0, limit: 4, entry_limit: 8,
        };
        let Ok(result) = crate::index::code_map::search(workspace, request) else { continue };
        for group in result["groups"].as_array().into_iter().flatten() {
            for entry in group["entries"].as_array().into_iter().flatten() {
                if let Some(name) = entry["name"].as_str() { symbols.insert(format!("{file}::{name}")); }
            }
        }
    }
    symbols.into_iter().take(60).collect()
}

pub(super) fn is_worth_archiving(card: &TurnEvidenceCard) -> bool {
    if !card.edited_files.is_empty() || card.read_files.len() >= 2 { return true; }
    if !card.touched_resources.is_empty() && card.assistant_summary.chars().count() >= 80 { return true; }
    let summary = card.assistant_summary.to_lowercase();
    summary.chars().count() >= 220 && ["结论","决定","确定","方案","规则","规范","流程","定义","边界","约束","口径","指标","根因","原因是","排障","对比","架构","数据流","协议","decision","policy","rule","workflow","spec","conclusion","root cause","definition","architecture"]
        .iter().any(|needle| summary.contains(&needle.to_lowercase()))
}

fn persist(conn: &Connection, card: &TurnEvidenceCard) -> Result<()> {
    let read = serde_json::to_string(&card.read_files)?;
    let edited = serde_json::to_string(&card.edited_files)?;
    let symbols = serde_json::to_string(&card.touched_symbols)?;
    let errors = serde_json::to_string(&card.key_errors)?;
    let touched = serde_json::to_string(&card.touched_blueprint)?;
    let resources = serde_json::to_string(&card.touched_resources)?;
    conn.execute(
        "INSERT INTO blueprint_turn_evidence(task_id,turn,workspace,start_seq,end_seq,user_intent,read_files_json,edited_files_json,touched_symbols_json,key_errors_json,assistant_summary,worth_archiving,archivist_status,touched_blueprint_json,undo_id,updated_at,touched_resources_json)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,CURRENT_TIMESTAMP,?16)
         ON CONFLICT(task_id,turn) DO UPDATE SET workspace=excluded.workspace,start_seq=excluded.start_seq,end_seq=excluded.end_seq,user_intent=excluded.user_intent,read_files_json=excluded.read_files_json,edited_files_json=excluded.edited_files_json,touched_symbols_json=excluded.touched_symbols_json,key_errors_json=excluded.key_errors_json,assistant_summary=excluded.assistant_summary,worth_archiving=excluded.worth_archiving,archivist_status=excluded.archivist_status,touched_resources_json=excluded.touched_resources_json,updated_at=CURRENT_TIMESTAMP",
        params![card.task_id, card.turn as i64, card.workspace, card.start_seq, card.end_seq, card.user_intent, read, edited, symbols, errors, card.assistant_summary, card.worth_archiving, card.archivist_status, touched, card.undo_id, resources],
    )?;
    Ok(())
}

fn attachment_names(data: &Value) -> Vec<String> {
    let mut names = BTreeSet::new();
    let raw = data.to_string();
    for ext in ["docx","xlsx","xls","pptx","pdf","md","txt","csv","png","jpg","jpeg"] {
        for token in raw.split_whitespace() {
            let token = token.trim_matches(|ch: char| !ch.is_alphanumeric() && !matches!(ch, '.' | '_' | '-' | '/'));
            if token.to_ascii_lowercase().ends_with(&format!(".{ext}")) { names.insert(token.to_owned()); }
        }
    }
    names.into_iter().take(12).collect()
}

fn clip(text: &str, max_chars: usize) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = clean.chars();
    let mut value = chars.by_ref().take(max_chars).collect::<String>();
    if chars.next().is_some() { value.push('…'); }
    value
}

fn text_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|part| part.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(" "),
        Value::Object(map) => map.get("content").map(text_value).unwrap_or_else(|| serde_json::to_string(value).unwrap_or_default()),
        _ => String::new(),
    }
}

fn dedupe(values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values.into_iter().filter(|item| seen.insert(item.clone())).collect()
}

fn fit_card(card: &mut TurnEvidenceCard) {
    while serde_json::to_vec(card).map_or(usize::MAX, |json| json.len()) > CARD_LIMIT {
        if card.assistant_summary.len() > 180 {
            let mut cut = card.assistant_summary.len() / 2;
            while cut > 0 && !card.assistant_summary.is_char_boundary(cut) {
                cut -= 1;
            }
            card.assistant_summary.truncate(cut);
        } else if !card.touched_symbols.is_empty() {
            card.touched_symbols.pop();
        } else if !card.key_errors.is_empty() {
            card.key_errors.pop();
        } else if !card.read_files.is_empty() {
            card.read_files.pop();
        } else if !card.edited_files.is_empty() {
            card.edited_files.pop();
        } else {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use std::path::PathBuf;

    fn fixture() -> (Connection, PathBuf) {
        let root = std::env::temp_dir().join(format!("turn-evidence-{}", crate::server::agent_service::uuid_like()));
        std::fs::create_dir_all(&root).unwrap();
        let conn = crate::server::agent_service::open_db(&root).unwrap();
        conn.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('task','test','fake','completed',0,0)", []).unwrap();
        (conn, root)
    }

    fn insert(conn: &Connection, seq: i64, kind: &str, value: Value) {
        conn.execute("INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data,node_id) VALUES('task',?1,?1,?2,?3,'request')",
            params![seq, kind, value.to_string()]).unwrap();
    }

    #[test]
    fn extracts_paths_errors_and_summary_and_normalizes_windows_paths() {
        let (conn, root) = fixture();
        insert(&conn, 1, "user/message", json!({"turn":1,"message":{"content":"Fix the parser"}}));
        insert(&conn, 2, "tool/call", json!({"turn":1,"name":"io.read","callId":"r","arguments":{"path":r"C:\\repo\\src\\parser.rs","start_line":12,"end_line":30}}));
        insert(&conn, 3, "tool/call", json!({"turn":1,"name":"io.apply_edits","callId":"w","arguments":{"files":[{"path":r"\\?\C:\\repo\\src\\parser.rs"}]}}));
        insert(&conn, 4, "tool/call", json!({"turn":1,"name":"io.search","callId":"s","arguments":{"paths":["src/other.rs",{"path":"src/windows.rs"}]}}));
        insert(&conn, 5, "tool/call", json!({"turn":1,"name":"process.exec_command","callId":"p","arguments":{"cmd":"cargo test"}}));
        insert(&conn, 6, "tool/result", json!({"message":{"toolCallId":"p","isError":false},"meta":{"result":{"exit_code":101,"stderr":"parser test failed"}}}));
        insert(&conn, 7, "assistant/message", json!({"turn":1,"message":{"content":"Fixed the parser architecture and verified the failure."}}));
        let card = extract_turn_evidence(&conn, Path::new(r"C:\repo"), "task", 1).unwrap();
        assert_eq!(card.read_files, ["src/other.rs", "src/parser.rs", "src/windows.rs"]);
        assert_eq!(card.edited_files, ["src/parser.rs"]);
        assert_eq!(card.workspace, "C:/repo");
        assert!(card.key_errors.iter().any(|error| error.contains("101") && error.contains("parser test failed")));
        assert!(card.assistant_summary.contains("parser architecture"));
        assert!(card.worth_archiving);
        assert_eq!(serde_json::to_vec(&card).unwrap().len() <= CARD_LIMIT, true);
        let stored: i64 = conn.query_row("SELECT COUNT(*) FROM blueprint_turn_evidence WHERE task_id='task' AND turn=1", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 1);
        drop(conn);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn skips_small_talk_without_source_touches() {
        let (conn, root) = fixture();
        insert(&conn, 1, "user/message", json!({"turn":1,"message":{"content":"Hello"}}));
        insert(&conn, 2, "assistant/message", json!({"turn":1,"message":{"content":"Hi there!"}}));
        let card = extract_turn_evidence(&conn, &root, "task", 1).unwrap();
        assert!(!card.worth_archiving);
        assert_eq!(card.archivist_status, "skipped");
        drop(conn);
        std::fs::remove_dir_all(root).unwrap();
    }


    #[test]
    fn task_turns_reports_archive_state_and_touched_blueprint_items() {
        let (conn, root) = fixture();
        ensure_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO blueprint_turn_evidence(task_id,turn,workspace,start_seq,end_seq,user_intent,assistant_summary,worth_archiving,archivist_status,touched_blueprint_json) VALUES('task',2,'/work',1,9,'update graph','summary',1,'applied',?1)",
            [json!({"touched_nodes":["app.Auth"],"touched_edges":["auth->store"]}).to_string()],
        ).unwrap();
        let result = task_turns(&conn, "task").unwrap();
        assert_eq!(result["turns"][0]["status"], "applied");
        assert_eq!(result["turns"][0]["touched_nodes"][0], "app.Auth");
        assert_eq!(result["turns"][0]["touched_edges"][0], "auth->store");
        let card = read_or_extract(&conn, Path::new("/work"), "task", 2).unwrap();
        assert!(card.touched_blueprint.contains(&"app.Auth".to_owned()));
        assert!(card.touched_blueprint.contains(&"auth->store".to_owned()));
        drop(conn);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn path_normalization_handles_verbatim_unc_and_relative_paths() {
        assert_eq!(normalize_path(r"\\?\C:\repo\src\main.rs"), "C:/repo/src/main.rs");
        assert_eq!(normalize_path(r"\\?\UNC\server\share\a.rs"), "//server/share/a.rs");
        assert_eq!(workspace_path(Path::new(r"C:\repo"), r"c:\REPO\src\lib.rs"), "src/lib.rs");
        assert_eq!(workspace_path(Path::new("/work/repo"), "./src/lib.rs"), "src/lib.rs");
    }

    #[test]
    fn fit_card_truncates_multibyte_chinese_summary_without_panicking() {
        let mut card = TurnEvidenceCard {
            task_id: "task".into(),
            turn: 1,
            workspace: "D:/repo".into(),
            start_seq: 1,
            end_seq: 10,
            user_intent: "梳理同步链路".into(),
            read_files: (0..40).map(|i| format!("desktop-iced/src/app/file_{i}.rs")).collect(),
            edited_files: Vec::new(),
            touched_symbols: (0..40).map(|i| format!("sym_{i}")).collect(),
            touched_resources: Vec::new(),
            key_errors: Vec::new(),
            assistant_summary: "理清了两条链路：动作总线与界面热同步。".repeat(300),
            touched_blueprint: Vec::new(),
            worth_archiving: true,
            archivist_status: "pending".into(),
            undo_id: None,
        };
        fit_card(&mut card);
        assert!(serde_json::to_vec(&card).unwrap().len() <= CARD_LIMIT);
    }
}
