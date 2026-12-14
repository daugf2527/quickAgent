use super::{parsers::*, *};
use rusqlite::params;
mod history;
mod repair;
use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader},
};

#[derive(Clone, Debug, Serialize)]
pub struct PreviewSession {
    pub id: String,
    pub workspace: String,
    pub date: String,
    pub title: Option<String>,
    pub count: usize,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug)]
pub(super) struct Session {
    pub info: PreviewSession,
    task: String,
    replaced_input: Option<(i64, String)>,
    messages: Vec<(i64, bool, String)>,
}

fn files(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if root.is_symlink() {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            files(&path, depth - 1, out)
        } else if kind.is_file() && path.extension().is_some_and(|x| x == "jsonl") {
            out.push(path)
        }
    }
}

type Titles = std::collections::HashMap<String, String>;

fn titles(home: &Path) -> Titles {
    let mut result = Titles::new();
    if let Ok(file) = fs::File::open(home.join(".codex/session_index.jsonl")) {
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let (Some(id), Some(name)) = (v["id"].as_str(), v["thread_name"].as_str()) {
                if !name.trim().is_empty() {
                    result.insert(id.to_owned(), name.trim().to_owned());
                }
            }
        }
    }
    result
}

fn main_checkout(root: &Path) -> Option<String> {
    let marker = root.join(".git");
    if !marker.is_file() {
        return None;
    }
    let gitfile = fs::read_to_string(&marker).ok()?;
    let admin = root
        .join(gitfile.strip_prefix("gitdir:")?.trim())
        .canonicalize()
        .ok()?;
    let worktrees = admin.parent()?;
    let common = worktrees.parent()?;
    if !worktrees.ends_with("worktrees") || !common.ends_with(".git") {
        return None;
    }
    let back = fs::read_to_string(admin.join("gitdir")).ok()?;
    let shared = fs::read_to_string(admin.join("commondir")).ok()?;
    if admin.join(back.trim()).canonicalize().ok()? != marker.canonicalize().ok()?
        || admin.join(shared.trim()).canonicalize().ok()? != common
    {
        return None;
    }
    Some(normalize_slashes(common.parent()?))
}

fn parse(
    paths: &[&Path],
    codex: bool,
    titles: &Titles,
    history: &history::History,
) -> Option<Session> {
    let mut cwd = None;
    let mut key = None;
    let mut events = Vec::new();
    let mut blocks = Vec::new();
    let mut at = 0;
    let mut messages = Vec::new();
    let mut replaced_input = None;
    for path in paths {
        for (part, end) in history.parts(path) {
            if end != u64::MAX && history.same_owner(part, path) {
                replaced_input = history::displaced_input(part, end);
            }
            for v in history::rows(part, end) {
                if let Some(t) = v["timestamp"]
                    .as_str()
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                {
                    at = t.timestamp_millis()
                }
                let p = &v["payload"];
                let msg = if codex {
                    match v["type"].as_str() {
                        Some("session_meta") if part == *path => {
                            cwd = v["payload"]["cwd"].as_str().map(str::to_owned);
                            key = p["id"].as_str().map(str::to_owned);
                            continue;
                        }
                        Some("event_msg") => {
                            let user = match p["type"].as_str() {
                                Some("user_message") => true,
                                Some("agent_message") => false,
                                _ => continue,
                            };
                            if let Some(s) = p["message"].as_str().filter(|s| !s.trim().is_empty())
                            {
                                events.push((at, user, s.to_owned()))
                            }
                            continue;
                        }
                        Some("response_item") if p["type"] == "message" => p,
                        _ => continue,
                    }
                } else {
                    if v["isSidechain"] == true || v["isMeta"] == true {
                        continue;
                    }
                    if cwd.is_none() {
                        cwd = v["cwd"].as_str().map(str::to_owned)
                    }
                    if key.is_none() {
                        key = v["sessionId"].as_str().map(str::to_owned)
                    }
                    &v["message"]
                };
                let user = match msg["role"].as_str() {
                    Some("user") => true,
                    Some("assistant") => false,
                    _ => continue,
                };
                let text = match &msg["content"] {
                    Value::String(s) => s.clone(),
                    Value::Array(a) => a
                        .iter()
                        .filter(|b| {
                            matches!(
                                b["type"].as_str(),
                                Some("text" | "input_text" | "output_text")
                            )
                        })
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => continue,
                };
                if text.trim().is_empty()
                    || (codex
                        && user
                        && (text.starts_with("<environment_context>")
                            || text.starts_with("# AGENTS.md instructions")))
                {
                    continue;
                }
                blocks.push((at, user, text));
            }
            let chunk = if events.iter().any(|(_, user, _)| *user) {
                std::mem::take(&mut events)
            } else {
                std::mem::take(&mut blocks)
            };
            events.clear();
            blocks.clear();
            let overlap = (1..=messages.len().min(chunk.len()))
                .rev()
                .find(|&n| messages[messages.len() - n..] == chunk[..n])
                .unwrap_or(0);
            messages.extend(chunk.into_iter().skip(overlap));
        }
    }
    let start = messages.iter().position(|(_, user, _)| *user)?;
    messages.drain(..start);
    let mut projects = vec![];
    push_project(&cwd?, &mut BTreeSet::new(), &mut projects);
    let project = projects.pop().filter(|p| p.exists_on_disk)?;
    let source = if codex { "codex" } else { "claude" };
    let key = key.filter(|k| !k.is_empty())?;
    let title = titles.get(&key).cloned();
    let task = format!("import-{source}-{:x}", Sha256::digest(&key));
    let workspace = main_checkout(Path::new(&project.path)).unwrap_or(project.path);
    let mut hash = Sha256::new();
    hash.update(&task);
    hash.update(serde_json::to_vec(&(&workspace, &title)).ok()?);
    hash.update(serde_json::to_vec(&messages).ok()?);
    let date = chrono::DateTime::from_timestamp_millis(messages[0].0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    Some(Session {
        replaced_input,
        task,
        info: PreviewSession {
            id: format!("{:x}", hash.finalize()),
            workspace,
            title,
            count: messages.len(),
            date,
            conflict: ConflictStatus::New,
        },
        messages,
    })
}

pub(super) fn scan(
    source: ImportSourceId,
    home: &Path,
    bundle: &mut ParsedSourceBundle,
    selected: &[String],
) {
    let mut paths = vec![];
    match source {
        ImportSourceId::Codex => {
            for dir in ["sessions", "archived_sessions"] {
                files(&home.join(".codex").join(dir), 3, &mut paths)
            }
        }
        ImportSourceId::ClaudeCode => files(&home.join(".claude/projects"), 1, &mut paths),
        _ => return,
    }
    paths.sort();
    let titles = if source == ImportSourceId::Codex {
        titles(home)
    } else {
        Titles::new()
    };
    let history = if source == ImportSourceId::Codex {
        history::History::index(&paths)
    } else {
        Default::default()
    };
    let mut seen = BTreeSet::new();
    let mut projects = bundle
        .projects
        .iter()
        .map(|p| project_key(&p.path))
        .collect();
    for group in history.groups(&paths) {
        let Some(mut s) = parse(&group, source == ImportSourceId::Codex, &titles, &history) else {
            continue;
        };
        if !seen.insert(s.task.clone()) {
            continue;
        }
        push_project(&s.info.workspace, &mut projects, &mut bundle.projects);
        if !selected.is_empty() && !selected.contains(&s.info.id) {
            s.messages = vec![]
        }
        bundle.sessions.push(s)
    }
    bundle
        .sessions
        .sort_by(|a, b| b.info.date.cmp(&a.info.date));
}

pub(super) fn preview(items: &[Session], root: &Path) -> Vec<PreviewSession> {
    if items.is_empty() {
        return vec![];
    }
    let conn = crate::server::agent_service::open_db(root).ok();
    items
        .iter()
        .map(|s| {
            let mut info = s.info.clone();
            if conn.as_ref().is_some_and(|db| {
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM agent_tasks WHERE id=?1)",
                    [&s.task],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap_or(false)
            }) {
                info.conflict = if conn
                    .as_ref()
                    .is_some_and(|db| repair::eligible(db, s).unwrap_or(false))
                {
                    ConflictStatus::Conflict
                } else {
                    ConflictStatus::Exists
                }
            }
            info
        })
        .collect()
}

pub(super) fn insert(tx: &rusqlite::Transaction, s: &Session) -> anyhow::Result<usize> {
    let first = s
        .messages
        .first()
        .ok_or_else(|| anyhow::anyhow!("会话为空"))?;
    let inserted=tx.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at,event_high_water) VALUES(?1,?2,'','completed',?3,?4,?5) ON CONFLICT(id) DO NOTHING",
 params![s.task,first.2,first.0,s.messages.last().unwrap().0,s.messages.len()])?;
    if inserted == 0 {
        if !repair::eligible(tx, s)? {
            return Ok(0);
        }
        tx.execute("UPDATE agent_tasks SET prompt=?2,created_at=?3,updated_at=?4,event_high_water=?5 WHERE id=?1",params![s.task,first.2,first.0,s.messages.last().unwrap().0,s.messages.len()])?;
    }
    if inserted > 0 {
        let title = s.info.title.clone().unwrap_or_else(|| {
            first
                .2
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(60)
                .collect::<String>()
        });
        tx.execute("INSERT INTO agent_session_meta(task_id,title,pinned,archived,workspace,kind) VALUES(?1,?2,0,0,?3,'code')",params![s.task,title,s.info.workspace])?;
    }
    let mut turn = 0;
    let mut stmt = tx.prepare(
        "INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data) VALUES(?1,?2,?3,?4,?5)
        ON CONFLICT(task_id,seq) DO UPDATE SET timestamp=excluded.timestamp,kind=excluded.kind,data=excluded.data",
    )?;
    for (i, (at, user, text)) in s.messages.iter().enumerate() {
        let role = if *user {
            turn += 1;
            "user"
        } else {
            "assistant"
        };
        let data = json!({"turn":turn,"message":{"role":role,"content":text}});
        stmt.execute(params![
            s.task,
            i + 1,
            at,
            format!("{role}/message"),
            data.to_string()
        ])?;
    }
    Ok(1)
}
#[cfg(test)]
mod tests;
