//! Read-only parsers for external AI app setups (Claude Code, Codex, Cursor).

use crate::runtime::flow_skills;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSourceId {
    ClaudeCode,
    Codex,
    Cursor,
}

impl ImportSourceId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude_code",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
        }
    }

    pub fn all() -> [Self; 3] {
        [Self::ClaudeCode, Self::Codex, Self::Cursor]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConflictStatus {
    New,
    Exists,
    Conflict,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ParsedMcpServer {
    pub id: String,
    pub name: String,
    pub transport: String, // "stdio" | "streamable_http"
    pub command_summary: String,
    pub env_keys: Vec<String>,
    pub raw_config: Value,
    pub requires_review: bool,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ParsedProject {
    pub id: String,
    pub path: String,
    pub title: String,
    pub exists_on_disk: bool,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ParsedRule {
    pub id: String,
    pub title: String,
    pub target_label: String,
    pub target_path: PathBuf,
    pub source_path: PathBuf,
    pub content: String,
    pub preview: String,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ParsedSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub target_path: PathBuf,
    pub source_path: PathBuf,
    pub content: String,
    pub conflict: ConflictStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ParsedHook {
    pub id: String,
    pub event: String,
    pub matcher: String,
    pub command: String,
    pub source_label: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ParsedSourceBundle {
    pub detected: bool,
    pub location_hint: String,
    pub mcp_servers: Vec<ParsedMcpServer>,
    pub projects: Vec<ParsedProject>,
    #[serde(skip)]
    pub sessions: Vec<super::sessions::Session>,
    pub rules: Vec<ParsedRule>,
    pub skills: Vec<ParsedSkill>,
    pub hooks: Vec<ParsedHook>,
}

pub(crate) fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()))
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
            .map(PathBuf::from)
    }
}

pub(crate) fn normalize_slashes(path: &Path) -> String {
    let clean = crate::tools::file_edit::strip_verbatim_prefix(path);
    clean.to_string_lossy().replace('\\', "/")
}

fn project_input(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.starts_with("file:") {
        return url::Url::parse(raw).ok()?.to_file_path().ok();
    }
    let clean = crate::tools::file_edit::strip_verbatim_prefix(Path::new(raw));
    #[cfg(windows)]
    return Some(PathBuf::from(normalize_slashes(&clean)));
    #[cfg(not(windows))]
    Some(clean)
}

pub(crate) fn project_key(path: &str) -> String {
    let clean = normalize_slashes(Path::new(path));
    if cfg!(windows) {
        clean.to_lowercase()
    } else {
        clean
    }
}

fn summarize_preview(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let mut out: String = trimmed.chars().take(max_chars).collect();
    if trimmed.chars().count() > max_chars {
        out.push('…');
    }
    out
}

pub(crate) fn sanitize_slug(raw: &str) -> String {
    let slug: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let joined = slug
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if joined.is_empty() {
        "imported".to_owned()
    } else {
        joined.chars().take(60).collect()
    }
}

fn extract_env_keys(obj: &Map<String, Value>) -> Vec<String> {
    let mut keys = Vec::new();
    for field in ["env", "headers"] {
        if let Some(map) = obj.get(field).and_then(Value::as_object) {
            for k in map.keys() {
                keys.push(k.clone());
            }
        }
    }
    keys.sort();
    keys.dedup();
    keys
}

fn parse_mcp_entry(name: &str, raw: &Value) -> Option<ParsedMcpServer> {
    let obj = raw.as_object()?;
    let command = obj
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let url = obj
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (transport, summary, requires_review) = if let Some(cmd) = command {
        if url.is_some() {
            return None;
        }
        let count = obj
            .get("args")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        (
            "stdio".to_owned(),
            format!("{} · {count} 个参数", summarize_preview(cmd, 120)),
            true,
        )
    } else if let Some(u) = url {
        let parsed = url::Url::parse(u).ok()?;
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host().is_none()
            || obj.get("type").and_then(Value::as_str) == Some("sse")
        {
            return None;
        }
        (
            "streamable_http".to_owned(),
            parsed.origin().ascii_serialization(),
            false,
        )
    } else {
        return None;
    };

    Some(ParsedMcpServer {
        id: format!("mcp:{}", name),
        name: name.to_owned(),
        transport,
        command_summary: summary,
        env_keys: extract_env_keys(obj),
        raw_config: raw.clone(),
        requires_review,
        conflict: ConflictStatus::New,
    })
}

fn parse_frontmatter(text: &str) -> (Option<String>, Option<String>) {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let (mut name, mut description) = (None, None);
    for line in lines.take_while(|line| line.trim() != "---") {
        if let Some(value) = line.strip_prefix("name:") {
            name = Some(value.trim().trim_matches('"').trim_matches('\'').to_owned());
        } else if let Some(value) = line.strip_prefix("description:") {
            description = Some(value.trim().trim_matches('"').trim_matches('\'').to_owned());
        }
    }
    (name, description)
}

fn collect_skill_dir(
    dir: &Path,
    skills_target_root: &Path,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<ParsedSkill>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for entry in paths {
        if !entry.is_dir() {
            continue;
        }
        let skill_file = entry.join("SKILL.md");
        if !skill_file.is_file() {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&skill_file) else {
            continue;
        };
        let folder_name = entry
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("skill");
        let (fm_name, fm_desc) = parse_frontmatter(&content);
        let slug = sanitize_slug(fm_name.as_deref().unwrap_or(folder_name));
        if !seen.insert(slug.clone()) {
            continue;
        }
        let description = fm_desc
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Imported skill".to_owned());
        let target_path = skills_target_root.join(&slug).join("SKILL.md");
        let conflict = if target_path.exists() {
            ConflictStatus::Exists
        } else {
            ConflictStatus::New
        };
        let content = flow_skills::render(&slug, &description, markdown_body(&content));
        out.push(ParsedSkill {
            id: format!("skill:{slug}"),
            name: slug,
            description,
            target_path,
            source_path: skill_file,
            content,
            conflict,
        });
    }
}

fn collect_markdown_commands(
    dir: &Path,
    source_label: &str,
    skills_target_root: &Path,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<ParsedSkill>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    files.sort();
    for file in files {
        if !file.is_file() {
            continue;
        }
        let ext = file
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase);
        if !matches!(ext.as_deref(), Some("md" | "mdc")) {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&file) else {
            continue;
        };
        if raw.trim().is_empty() {
            continue;
        }
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("command");
        let slug = sanitize_slug(stem);
        if !seen.insert(slug.clone()) {
            continue;
        }
        let (_, fm_desc) = parse_frontmatter(&raw);
        let description = fm_desc
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Imported from {source_label} ({stem})"));
        let normalized_content = flow_skills::render(&slug, &description, markdown_body(&raw));
        let target_path = skills_target_root.join(&slug).join("SKILL.md");
        let conflict = if target_path.exists() {
            ConflictStatus::Exists
        } else {
            ConflictStatus::New
        };
        out.push(ParsedSkill {
            id: format!("skill:{slug}"),
            name: slug,
            description,
            target_path,
            source_path: file,
            content: normalized_content,
            conflict,
        });
    }
}

fn markdown_body(text: &str) -> &str {
    let Some((first, rest)) = text.split_once('\n') else {
        return text;
    };
    if first.trim() == "---" {
        let mut offset = 0;
        for line in rest.split_inclusive('\n') {
            offset += line.len();
            if line.trim() == "---" {
                return &rest[offset..];
            }
        }
    }
    text
}

pub(super) fn push_project(
    raw_path: &str,
    seen_paths: &mut BTreeSet<String>,
    out: &mut Vec<ParsedProject>,
) {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return;
    }
    let Some(path_obj) = project_input(trimmed) else {
        return;
    };
    let windows_path = normalize_slashes(&path_obj).as_bytes().get(1..3) == Some(b":/");
    if !path_obj.is_absolute() && !windows_path {
        return;
    }
    let exists_on_disk = path_obj.is_dir();
    let canonical = if exists_on_disk {
        std::fs::canonicalize(&path_obj).unwrap_or_else(|_| path_obj.to_path_buf())
    } else {
        path_obj.to_path_buf()
    };
    let clean = normalize_slashes(&canonical);
    let dedupe_key = project_key(&clean);
    if !seen_paths.insert(dedupe_key) {
        return;
    }
    let title = canonical
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| clean.clone());
    out.push(ParsedProject {
        id: format!("project:{clean}"),
        path: clean,
        title,
        exists_on_disk,
        conflict: ConflictStatus::New,
    });
}

fn collect_cursor_project_rules(bundle: &mut ParsedSourceBundle) {
    for project in &bundle.projects {
        if !project.exists_on_disk {
            continue;
        }
        let root = PathBuf::from(&project.path);
        let target = root.join(crate::context::project_notes::FILE);
        let mut rules = vec![root.join(".cursorrules")];
        if let Ok(entries) = std::fs::read_dir(root.join(".cursor/rules")) {
            let mut paths: Vec<_> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "mdc"))
                .collect();
            paths.sort();
            rules.extend(paths);
        }
        for file in rules {
            let Ok(content) = std::fs::read_to_string(&file) else {
                continue;
            };
            if content.trim().is_empty()
                || (file.extension().is_some_and(|ext| ext == "mdc")
                    && !content
                        .strip_prefix("---")
                        .and_then(|rest| rest.split_once("\n---"))
                        .is_some_and(|(metadata, _)| {
                            metadata
                                .lines()
                                .any(|line| line.trim() == "alwaysApply: true")
                        }))
            {
                continue;
            }
            bundle.rules.push(ParsedRule {
                id: format!("rule:cursor:{}", normalize_slashes(&file)),
                title: format!(
                    "{} · {}",
                    project.title,
                    file.file_name().unwrap_or_default().to_string_lossy()
                ),
                target_label: normalize_slashes(&target),
                conflict: if target.exists() {
                    ConflictStatus::Conflict
                } else {
                    ConflictStatus::New
                },
                target_path: target.clone(),
                source_path: file,
                preview: summarize_preview(markdown_body(&content), 180),
                content: markdown_body(&content).to_owned(),
            });
        }
    }
}

fn parse_claude_hooks(settings_val: &Value, out: &mut Vec<ParsedHook>) {
    let Some(hooks_obj) = settings_val.get("hooks").and_then(Value::as_object) else {
        return;
    };
    for (event, entries) in hooks_obj {
        let Some(arr) = entries.as_array() else {
            continue;
        };
        for (idx, item) in arr.iter().enumerate() {
            let matcher = item
                .get("matcher")
                .and_then(Value::as_str)
                .unwrap_or("*")
                .to_owned();
            if let Some(sub_hooks) = item.get("hooks").and_then(Value::as_array) {
                for (sub_idx, sub) in sub_hooks.iter().enumerate() {
                    if let Some(cmd) = sub.get("command").and_then(Value::as_str) {
                        out.push(ParsedHook {
                            id: format!("hook:claude_code:{event}:{idx}:{sub_idx}"),
                            event: event.clone(),
                            matcher: matcher.clone(),
                            command: hook_summary(cmd),
                            source_label: "Claude Code".to_owned(),
                        });
                    }
                }
            } else if let Some(cmd) = item.get("command").and_then(Value::as_str) {
                out.push(ParsedHook {
                    id: format!("hook:claude_code:{event}:{idx}"),
                    event: event.clone(),
                    matcher,
                    command: hook_summary(cmd),
                    source_label: "Claude Code".to_owned(),
                });
            }
        }
    }
}

fn hook_summary(command: &str) -> String {
    match command.split_whitespace().next() {
        Some(program) if !program.contains(['=', '?', '@', '$']) => {
            format!("{} · 脚本与参数已隐藏", summarize_preview(program, 96))
        }
        _ => "命令已隐藏".to_owned(),
    }
}

pub(crate) fn parse_claude_code(home: &Path, grow_config_dir: &Path) -> ParsedSourceBundle {
    let mut bundle = ParsedSourceBundle {
        location_hint: normalize_slashes(&home.join(".claude")),
        ..Default::default()
    };
    let claude_json = home.join(".claude.json");
    let claude_dir = home.join(".claude");
    let settings_json = claude_dir.join("settings.json");
    let global_claude_md = claude_dir.join("CLAUDE.md");

    if !claude_json.is_file() && !claude_dir.is_dir() {
        return bundle;
    }
    bundle.detected = true;

    let skills_root = grow_config_dir
        .join("imported-assets")
        .join(flow_skills::DIR);
    let mut seen_mcp = BTreeSet::new();
    let mut seen_projects = BTreeSet::new();
    let mut seen_skills = BTreeSet::new();

    if let Ok(raw_text) = std::fs::read_to_string(&claude_json)
        && let Ok(val) = serde_json::from_str::<Value>(&raw_text)
    {
        if let Some(servers) = val.get("mcpServers").and_then(Value::as_object) {
            for (name, cfg) in servers {
                if seen_mcp.insert(name.clone())
                    && let Some(parsed) = parse_mcp_entry(name, cfg)
                {
                    bundle.mcp_servers.push(parsed);
                }
            }
        }
        if let Some(projects) = val.get("projects").and_then(Value::as_object) {
            for (proj_path, proj_val) in projects {
                push_project(proj_path, &mut seen_projects, &mut bundle.projects);
                if let Some(servers) = proj_val.get("mcpServers").and_then(Value::as_object) {
                    for (name, cfg) in servers {
                        if seen_mcp.insert(name.clone())
                            && let Some(parsed) = parse_mcp_entry(name, cfg)
                        {
                            bundle.mcp_servers.push(parsed);
                        }
                    }
                }
            }
        }
    }

    if let Ok(raw_settings) = std::fs::read_to_string(&settings_json)
        && let Ok(val) = serde_json::from_str::<Value>(&raw_settings)
    {
        if let Some(servers) = val.get("mcpServers").and_then(Value::as_object) {
            for (name, cfg) in servers {
                if seen_mcp.insert(name.clone())
                    && let Some(parsed) = parse_mcp_entry(name, cfg)
                {
                    bundle.mcp_servers.push(parsed);
                }
            }
        }
        parse_claude_hooks(&val, &mut bundle.hooks);
    }

    if global_claude_md.is_file()
        && let Ok(content) = std::fs::read_to_string(&global_claude_md)
        && !content.trim().is_empty()
    {
        let target = grow_config_dir
            .join("imported-rules")
            .join("claude-code-global.md");
        bundle.rules.push(ParsedRule {
            id: "rule:claude_code:global".to_owned(),
            title: "全局 CLAUDE.md 指令".to_owned(),
            target_label: normalize_slashes(&target),
            conflict: if target.exists() {
                ConflictStatus::Exists
            } else {
                ConflictStatus::New
            },
            target_path: target,
            source_path: global_claude_md,
            preview: summarize_preview(&content, 180),
            content,
        });
    }

    // Check CLAUDE.md inside discovered existing projects -> AGENTS.md
    for proj in &bundle.projects {
        if !proj.exists_on_disk {
            continue;
        }
        let proj_dir = PathBuf::from(&proj.path);
        let proj_claude = proj_dir.join("CLAUDE.md");
        if proj_claude.is_file()
            && let Ok(content) = std::fs::read_to_string(&proj_claude)
            && !content.trim().is_empty()
        {
            let target = proj_dir.join("AGENTS.md");
            bundle.rules.push(ParsedRule {
                id: format!("rule:claude_code:proj:{}", proj.path),
                title: format!("{} · CLAUDE.md → AGENTS.md", proj.title),
                target_label: normalize_slashes(&target),
                conflict: if target.exists() {
                    ConflictStatus::Conflict
                } else {
                    ConflictStatus::New
                },
                target_path: target,
                source_path: proj_claude,
                preview: summarize_preview(&content, 180),
                content,
            });
        }
    }

    collect_skill_dir(
        &claude_dir.join("skills"),
        &skills_root,
        &mut seen_skills,
        &mut bundle.skills,
    );
    collect_markdown_commands(
        &claude_dir.join("commands"),
        "Claude Code",
        &skills_root,
        &mut seen_skills,
        &mut bundle.skills,
    );

    bundle
}

pub(crate) fn parse_codex(home: &Path, grow_config_dir: &Path) -> ParsedSourceBundle {
    let codex_dir = home.join(".codex");
    let mut bundle = ParsedSourceBundle {
        location_hint: normalize_slashes(&codex_dir),
        ..Default::default()
    };
    if !codex_dir.is_dir() {
        return bundle;
    }
    bundle.detected = true;

    let skills_root = grow_config_dir
        .join("imported-assets")
        .join(flow_skills::DIR);
    let mut seen_projects = BTreeSet::new();
    let mut seen_skills = BTreeSet::new();

    let config_toml = codex_dir.join("config.toml");
    if config_toml.is_file()
        && let Ok(raw) = std::fs::read_to_string(&config_toml)
        && let Ok(toml_val) = raw.parse::<toml::Value>()
    {
        if let Some(mcp_table) = toml_val.get("mcp_servers").and_then(|v| v.as_table()) {
            for (name, srv) in mcp_table {
                if let Ok(json_cfg) = serde_json::to_value(srv)
                    && let Some(parsed) = parse_mcp_entry(name, &json_cfg)
                {
                    bundle.mcp_servers.push(parsed);
                }
            }
        }
        if let Some(projects_table) = toml_val.get("projects").and_then(|v| v.as_table()) {
            for proj_path in projects_table.keys() {
                push_project(proj_path, &mut seen_projects, &mut bundle.projects);
            }
        }
    }

    let global_agents = codex_dir.join("AGENTS.md");
    if global_agents.is_file()
        && let Ok(content) = std::fs::read_to_string(&global_agents)
        && !content.trim().is_empty()
    {
        let target = grow_config_dir
            .join("imported-rules")
            .join("codex-global.md");
        bundle.rules.push(ParsedRule {
            id: "rule:codex:global".to_owned(),
            title: "全局 Codex AGENTS.md".to_owned(),
            target_label: normalize_slashes(&target),
            conflict: if target.exists() {
                ConflictStatus::Exists
            } else {
                ConflictStatus::New
            },
            target_path: target,
            source_path: global_agents,
            preview: summarize_preview(&content, 180),
            content,
        });
    }

    collect_skill_dir(
        &codex_dir.join("skills"),
        &skills_root,
        &mut seen_skills,
        &mut bundle.skills,
    );
    collect_skill_dir(
        &home.join(flow_skills::DIR),
        &skills_root,
        &mut seen_skills,
        &mut bundle.skills,
    );

    bundle
}

pub(crate) fn parse_cursor(home: &Path, grow_config_dir: &Path) -> ParsedSourceBundle {
    let cursor_dir = home.join(".cursor");
    let mut bundle = ParsedSourceBundle {
        location_hint: normalize_slashes(&cursor_dir),
        ..Default::default()
    };
    if !cursor_dir.is_dir() {
        return bundle;
    }
    bundle.detected = true;

    let skills_root = grow_config_dir
        .join("imported-assets")
        .join(flow_skills::DIR);
    let mut seen_skills = BTreeSet::new();
    let mut seen_projects = BTreeSet::new();
    let workspace_stores = [
        home.join("Library/Application Support/Cursor/User/workspaceStorage"),
        home.join("AppData/Roaming/Cursor/User/workspaceStorage"),
        home.join(".config/Cursor/User/workspaceStorage"),
    ];
    for store in workspace_stores {
        if let Ok(entries) = std::fs::read_dir(store) {
            let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
            paths.sort();
            for path in paths {
                if let Ok(bytes) = std::fs::read(path.join("workspace.json"))
                    && let Ok(metadata) = serde_json::from_slice::<Value>(&bytes)
                    && let Some(folder) = metadata["folder"].as_str()
                {
                    push_project(folder, &mut seen_projects, &mut bundle.projects);
                }
            }
        }
    }

    collect_cursor_project_rules(&mut bundle);
    let mcp_json = cursor_dir.join("mcp.json");
    if mcp_json.is_file()
        && let Ok(raw) = std::fs::read_to_string(&mcp_json)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(servers) = val.get("mcpServers").and_then(Value::as_object)
    {
        for (name, cfg) in servers {
            if let Some(parsed) = parse_mcp_entry(name, cfg) {
                bundle.mcp_servers.push(parsed);
            }
        }
    }

    let rules_dir = cursor_dir.join("rules");
    if rules_dir.is_dir()
        && let Ok(entries) = std::fs::read_dir(&rules_dir)
    {
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        for file in files {
            if !file.is_file() {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&file) else {
                continue;
            };
            if content.trim().is_empty() {
                continue;
            }
            let stem = file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("cursor-rule");
            let slug = sanitize_slug(stem);
            let target = grow_config_dir
                .join("imported-rules")
                .join(format!("cursor-{slug}.md"));
            bundle.rules.push(ParsedRule {
                id: format!("rule:cursor:{slug}"),
                title: format!("Cursor 规则 · {stem}"),
                target_label: normalize_slashes(&target),
                conflict: if target.exists() {
                    ConflictStatus::Exists
                } else {
                    ConflictStatus::New
                },
                target_path: target,
                source_path: file,
                preview: summarize_preview(&content, 180),
                content,
            });
        }
    }

    collect_skill_dir(
        &cursor_dir.join("skills"),
        &skills_root,
        &mut seen_skills,
        &mut bundle.skills,
    );
    collect_skill_dir(
        &cursor_dir.join("skills-cursor"),
        &skills_root,
        &mut seen_skills,
        &mut bundle.skills,
    );

    bundle
}

pub(crate) fn parse_source(
    source: ImportSourceId,
    home: &Path,
    grow_config_dir: &Path,
) -> ParsedSourceBundle {
    match source {
        ImportSourceId::ClaudeCode => parse_claude_code(home, grow_config_dir),
        ImportSourceId::Codex => parse_codex(home, grow_config_dir),
        ImportSourceId::Cursor => parse_cursor(home, grow_config_dir),
    }
}

pub(crate) fn build_mcp_json_entry(raw_config: &Value, force_disabled: bool) -> Value {
    let mut obj = raw_config.as_object().cloned().unwrap_or_default();
    obj.remove("pending_review");
    obj.remove("import_review");
    if let Some(headers) = obj.remove("http_headers") {
        obj.entry("headers").or_insert(headers);
    }
    let mut headers = obj
        .remove("headers")
        .and_then(|headers| headers.as_object().cloned())
        .unwrap_or_default();
    if let Some(env_headers) = obj
        .remove("env_http_headers")
        .and_then(|headers| headers.as_object().cloned())
    {
        for (name, variable) in env_headers {
            if let Some(variable) = variable.as_str() {
                headers.insert(name, json!(format!("${{{variable}}}")));
            }
        }
    }
    if let Some(variable) = obj
        .remove("bearer_token_env_var")
        .and_then(|value| value.as_str().map(str::to_owned))
    {
        headers.insert(
            "Authorization".into(),
            json!(format!("Bearer ${{{variable}}}")),
        );
    }
    if !headers.is_empty() {
        obj.insert("headers".into(), Value::Object(headers));
    }
    if force_disabled {
        obj.insert("enabled".to_owned(), json!(false));
        obj.insert("pending_review".to_owned(), json!(true));
    }
    Value::Object(obj)
}
