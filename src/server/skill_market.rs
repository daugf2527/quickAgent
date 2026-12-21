//! Unified Markdown `SKILL.md` inventory + Community / Private Git Skill Market.
//!
//! Brings OpenClaw / Claude / Codex / Cursor standard `SKILL.md` skills into the
//! Plugins & Skills hub alongside `plugin.json` packages and MCP servers:
//! - Discovers installed skills across Project (`.agents/skills`), Global (`~/.agents/skills`),
//!   Imported (`<config_dir>/imported-assets/.agents/skills`), and read-only external tool roots
//!   (`~/.claude/skills`, `~/.codex/skills`, `~/.cursor/skills`, `~/.openclaw/skills`).
//! - Toggle enable/disable via a lightweight `.disabled` marker inside the skill directory.
//! - Import local `SKILL.md` files or skill directories into Global or Project scope.
//! - Browse and 1-click install/update from curated GitHub repos (`anthropics/skills`,
//!   `openclaw/agent-skills`, `openai/skills`) or custom/private Git repos (falling back to
//!   shallow `git clone` with `CREATE_NO_WINDOW` on Windows when private/non-GitHub).

use crate::server::ai_proxy::config_dir;
use crate::tools::file_edit::strip_verbatim_prefix;
use anyhow::{Context, Result, anyhow, bail, ensure};
use axum::{
    Json,
    extract::{Path as AxumPath, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_SKILL_BYTES: usize = 256 * 1024;
const MARKET_CACHE_TTL_SECS: u64 = 15 * 60;
const HTTP_USER_AGENT: &str = concat!("QuickAgent-SkillMarket/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct InstalledSkillEntry {
    pub name: String,
    pub title: String,
    pub description: String,
    /// `"project"` | `"global"` | `"imported"` | `"external"`
    pub scope: String,
    pub source_label: String,
    pub path: String,
    pub skill_dir: String,
    pub enabled: bool,
    pub removable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_source: Option<String>,
    pub preview: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SkillMarketSource {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default = "default_branch")]
    pub branch: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub description: String,
}

fn default_branch() -> String {
    "main".to_owned()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct MarketSkillItem {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub source_id: String,
    pub source_name: String,
    /// Path to the skill directory inside the repo (or `"."` for repo root).
    pub repo_dir: String,
    pub skill_md_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_url: Option<String>,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_scope: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SkillSourceSidecar {
    source_id: String,
    source_name: String,
    repo_url: String,
    repo_dir: String,
    installed_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedMarketCatalog {
    fetched_at: u64,
    items: Vec<MarketSkillItem>,
}

pub(crate) fn builtin_market_sources() -> Vec<SkillMarketSource> {
    vec![
        SkillMarketSource {
            id: "anthropic-official".into(),
            name: "Anthropic 官方 Skills".into(),
            url: "https://github.com/anthropics/skills".into(),
            branch: "main".into(),
            builtin: true,
            description: "Claude 官方标准 SKILL.md 仓库（文档、前端设计、MCP、测试与工作流）".into(),
        },
        SkillMarketSource {
            id: "openclaw-community".into(),
            name: "OpenClaw 社区 Skills".into(),
            url: "https://github.com/openclaw/agent-skills".into(),
            branch: "main".into(),
            builtin: true,
            description: "OpenClaw 开源社区通用 Agent 工作流与工程技能".into(),
        },
        SkillMarketSource {
            id: "openai-skills".into(),
            name: "OpenAI Codex Skills".into(),
            url: "https://github.com/openai/skills".into(),
            branch: "main".into(),
            builtin: true,
            description: "OpenAI 官方 Codex / Agent 标准技能合集".into(),
        },
    ]
}

fn home_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
    } else {
        std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    }
    .filter(|v| !v.is_empty())
    .map(PathBuf::from)
}

pub(crate) fn global_skills_root() -> Option<PathBuf> {
    Some(home_dir()?.join(".agents").join("skills"))
}

fn imported_skills_root() -> PathBuf {
    config_dir()
        .join("imported-assets")
        .join(".agents")
        .join("skills")
}

fn market_sources_file() -> PathBuf {
    config_dir().join("skill-markets.json")
}

fn market_cache_dir() -> PathBuf {
    config_dir().join("skill-market-cache")
}

fn display_posix(path: &Path) -> String {
    strip_verbatim_prefix(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn slugify_skill_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if matches!(ch, '-' | '_' | ' ' | '.' | '/') && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > 64 {
        out.truncate(64);
        while out.ends_with('-') {
            out.pop();
        }
    }
    out
}

/// Extract `(name, description, body_preview)` from a `SKILL.md` file.
pub(crate) fn parse_skill_md(text: &str, fallback_name: &str) -> (String, String, String) {
    let mut fm_name: Option<String> = None;
    let mut fm_desc: Option<String> = None;
    let body_start: &str;

    let normalized = text.replace("\r\n", "\n");
    let mut lines = normalized.lines();
    if lines.next().map(str::trim) == Some("---") {
        let mut consumed = 4usize; // "---\n"
        let mut found_end = false;
        let mut in_multiline_desc = false;
        let mut desc_lines: Vec<String> = Vec::new();
        for line in lines {
            consumed += line.len() + 1;
            let trimmed = line.trim();
            if trimmed == "---" {
                found_end = true;
                break;
            }
            if in_multiline_desc {
                if line.starts_with(' ') || line.starts_with('\t') {
                    desc_lines.push(trimmed.to_owned());
                    continue;
                } else {
                    in_multiline_desc = false;
                    if !desc_lines.is_empty() {
                        fm_desc = Some(desc_lines.join(" "));
                    }
                }
            }
            if let Some(v) = line.strip_prefix("name:") {
                let cleaned = v.trim().trim_matches(['"', '\'']).trim();
                if !cleaned.is_empty() {
                    fm_name = Some(cleaned.to_owned());
                }
            } else if let Some(v) = line.strip_prefix("description:") {
                let cleaned = v.trim().trim_matches(['"', '\'']).trim();
                if cleaned == "|" || cleaned == ">" || cleaned == "|-" || cleaned == ">-" || cleaned.is_empty() {
                    in_multiline_desc = true;
                    desc_lines.clear();
                } else {
                    fm_desc = Some(cleaned.to_owned());
                }
            }
        }
        if in_multiline_desc && !desc_lines.is_empty() {
            fm_desc = Some(desc_lines.join(" "));
        }
        body_start = if found_end && consumed <= normalized.len() {
            &normalized[consumed..]
        } else {
            normalized.as_str()
        };
    } else {
        body_start = normalized.as_str();
    }

    let name = fm_name.unwrap_or_else(|| fallback_name.to_owned());
    let description = fm_desc.unwrap_or_else(|| {
        body_start
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("```"))
            .unwrap_or("Markdown Skill 技能说明")
            .chars()
            .take(160)
            .collect()
    });
    let preview: String = body_start.trim().chars().take(650).collect();
    (name, description, preview)
}

fn ensure_valid_front_matter(text: &str, slug: &str, fallback_desc: &str) -> String {
    let normalized = text.replace("\r\n", "\n");
    let (parsed_name, parsed_desc, _) = parse_skill_md(&normalized, slug);
    let desc = if parsed_desc.trim().is_empty() {
        fallback_desc.to_owned()
    } else {
        parsed_desc.replace(['\n', '\r'], " ")
    };

    if normalized.starts_with("---\n") {
        // Rewrite `name:` line to match directory slug so `flow_skills::list` always accepts it.
        if let Some(end_idx) = normalized[4..].find("\n---") {
            let fm_block = &normalized[4..4 + end_idx];
            let rest = &normalized[4 + end_idx + 4..];
            let mut has_name = false;
            let mut has_desc = false;
            let mut rebuilt = Vec::new();
            for line in fm_block.lines() {
                if line.starts_with("name:") {
                    rebuilt.push(format!("name: {slug}"));
                    has_name = true;
                } else {
                    if line.starts_with("description:") {
                        has_desc = true;
                    }
                    rebuilt.push(line.to_owned());
                }
            }
            if !has_name {
                rebuilt.insert(0, format!("name: {slug}"));
            }
            if !has_desc {
                rebuilt.push(format!("description: {}", desc.trim()));
            }
            return format!("---\n{}\n---{}", rebuilt.join("\n"), rest);
        }
    }
    let _ = parsed_name;
    format!(
        "---\nname: {slug}\ndescription: {}\n---\n\n{}\n",
        desc.trim(),
        normalized.trim()
    )
}

fn scan_skill_root(
    root: &Path,
    scope: &str,
    source_label: &str,
    removable: bool,
    out: &mut Vec<InstalledSkillEntry>,
) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let skill_md = dir.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let Ok(text) = fs::read_to_string(&skill_md) else {
            continue;
        };
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        let (title, description, preview) = parse_skill_md(&text, &dir_name);
        let enabled = !dir.join(".disabled").exists();
        let repo_source = fs::read_to_string(dir.join(".skill-source.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<SkillSourceSidecar>(&s).ok())
            .map(|sc| sc.source_name);
        out.push(InstalledSkillEntry {
            name: dir_name,
            title,
            description,
            scope: scope.to_owned(),
            source_label: source_label.to_owned(),
            path: display_posix(&skill_md),
            skill_dir: display_posix(&dir),
            enabled,
            removable,
            repo_source,
            preview,
        });
    }
}

pub(crate) fn list_installed_skills(workspace: Option<&Path>) -> Vec<InstalledSkillEntry> {
    let mut out = Vec::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();

    let mut add_root = |root: PathBuf, scope: &str, label: &str, removable: bool| {
        let key = display_posix(&root).to_ascii_lowercase();
        if seen_dirs.insert(key) {
            scan_skill_root(&root, scope, label, removable, &mut out);
        }
    };

    if let Some(ws) = workspace
        && !ws.as_os_str().is_empty()
    {
        add_root(
            ws.join(".agents").join("skills"),
            "project",
            "当前项目 (.agents/skills)",
            true,
        );
    }
    if let Some(global) = global_skills_root() {
        add_root(global, "global", "全局 (~/.agents/skills)", true);
    }
    add_root(imported_skills_root(), "imported", "外部导入资产", true);

    if let Some(home) = home_dir() {
        for (rel, label) in [
            (".claude/skills", "Claude Code (~/.claude/skills)"),
            (".openclaw/skills", "OpenClaw (~/.openclaw/skills)"),
            (".openclaw/workspace/skills", "OpenClaw Workspace"),
            (".codex/skills", "Codex (~/.codex/skills)"),
            (".cursor/skills", "Cursor (~/.cursor/skills)"),
        ] {
            add_root(home.join(rel), "external", label, false);
        }
    }

    out.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "project" => 0,
            "global" => 1,
            "imported" => 2,
            _ => 3,
        };
        rank(&a.scope)
            .cmp(&rank(&b.scope))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

fn managed_skill_roots(workspace: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(ws) = workspace
        && !ws.as_os_str().is_empty()
    {
        roots.push(ws.join(".agents").join("skills"));
    }
    if let Some(g) = global_skills_root() {
        roots.push(g);
    }
    roots.push(imported_skills_root());
    roots
}

fn validate_managed_skill_dir(skill_dir: &Path, workspace: Option<&Path>) -> Result<PathBuf> {
    let canon = fs::canonicalize(skill_dir)
        .with_context(|| format!("技能目录不存在：{}", skill_dir.display()))?;
    let canon_clean = strip_verbatim_prefix(&canon);
    for root in managed_skill_roots(workspace) {
        if let Ok(root_canon) = fs::canonicalize(&root) {
            let root_clean = strip_verbatim_prefix(&root_canon);
            if canon_clean.starts_with(&root_clean) && canon_clean != root_clean {
                ensure!(
                    canon_clean.join("SKILL.md").is_file(),
                    "目标目录不是有效的 SKILL.md 技能目录"
                );
                return Ok(canon_clean);
            }
        }
    }
    bail!("只能操作全局、当前项目或导入目录中的技能，不能修改系统或其他外部目录");
}

pub(crate) fn toggle_installed_skill(
    skill_dir: &Path,
    enabled: bool,
    workspace: Option<&Path>,
) -> Result<()> {
    let dir = validate_managed_skill_dir(skill_dir, workspace)?;
    let marker = dir.join(".disabled");
    if enabled {
        if marker.exists() {
            fs::remove_file(&marker)?;
        }
    } else {
        fs::write(&marker, "disabled\n")?;
    }
    Ok(())
}

pub(crate) fn delete_installed_skill(skill_dir: &Path, workspace: Option<&Path>) -> Result<()> {
    let dir = validate_managed_skill_dir(skill_dir, workspace)?;
    fs::remove_dir_all(&dir).with_context(|| format!("删除技能目录失败：{}", dir.display()))?;
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            ".git" | "node_modules" | "target" | ".DS_Store" | ".disabled"
        ) {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if from.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if from.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn resolve_target_skills_root(scope: &str, workspace: Option<&Path>) -> Result<PathBuf> {
    if scope.eq_ignore_ascii_case("project") {
        let ws = workspace
            .filter(|p| !p.as_os_str().is_empty())
            .context("请先选择一个项目工作区，再安装到当前项目")?;
        return Ok(ws.join(".agents").join("skills"));
    }
    global_skills_root().context("无法定位用户主目录，无法写入全局 ~/.agents/skills")
}

/// Import a local `SKILL.md` file or directory (single skill or folder containing multiple skills).
pub(crate) fn import_local_skill(
    source_path: &Path,
    scope: &str,
    workspace: Option<&Path>,
) -> Result<Vec<InstalledSkillEntry>> {
    let cleaned = strip_verbatim_prefix(source_path);
    ensure!(
        cleaned.exists(),
        "找不到本地路径：{}",
        cleaned.display()
    );
    let target_root = resolve_target_skills_root(scope, workspace)?;
    fs::create_dir_all(&target_root)?;

    let mut installed = Vec::new();
    if cleaned.is_file() {
        let text = fs::read_to_string(&cleaned)
            .with_context(|| format!("无法读取文件：{}", cleaned.display()))?;
        ensure!(text.len() <= MAX_SKILL_BYTES, "SKILL.md 文件过大（超过 256 KB）");
        let parent_fallback = cleaned
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("custom-skill");
        let stem_fallback = cleaned
            .file_stem()
            .and_then(|n| n.to_str())
            .filter(|s| !s.eq_ignore_ascii_case("skill"))
            .unwrap_or(parent_fallback);
        let (parsed_name, desc, _) = parse_skill_md(&text, stem_fallback);
        let slug = slugify_skill_name(&parsed_name);
        ensure!(!slug.is_empty(), "无法从文件名或 front matter 推断有效的技能名称");
        let dst_dir = target_root.join(&slug);
        fs::create_dir_all(&dst_dir)?;
        let normalized = ensure_valid_front_matter(&text, &slug, &desc);
        fs::write(dst_dir.join("SKILL.md"), normalized)?;
        installed.push(load_single_installed(&dst_dir, scope)?);
        return Ok(installed);
    }

    if cleaned.join("SKILL.md").is_file() {
        installed.push(import_single_skill_dir(&cleaned, &target_root, scope, None)?);
        return Ok(installed);
    }

    // Batch import if user picked a folder containing multiple `<skill>/SKILL.md` subdirectories.
    let mut found = Vec::new();
    collect_skill_dirs(&cleaned, 2, &mut found);
    ensure!(
        !found.is_empty(),
        "所选目录中未找到 SKILL.md 文件（请选择 SKILL.md 或包含 SKILL.md 的技能文件夹）"
    );
    for dir in found {
        installed.push(import_single_skill_dir(&dir, &target_root, scope, None)?);
    }
    Ok(installed)
}

fn collect_skill_dirs(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 || !dir.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target") {
            continue;
        }
        if p.join("SKILL.md").is_file() {
            out.push(p);
        } else {
            collect_skill_dirs(&p, depth - 1, out);
        }
    }
}

fn import_single_skill_dir(
    src_dir: &Path,
    target_root: &Path,
    scope: &str,
    sidecar: Option<&SkillSourceSidecar>,
) -> Result<InstalledSkillEntry> {
    let skill_md_path = src_dir.join("SKILL.md");
    let text = fs::read_to_string(&skill_md_path)
        .with_context(|| format!("读取 SKILL.md 失败：{}", skill_md_path.display()))?;
    ensure!(text.len() <= MAX_SKILL_BYTES, "SKILL.md 超过 256 KB 限制");
    let dir_fallback = src_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("skill");
    let (parsed_name, desc, _) = parse_skill_md(&text, dir_fallback);
    let slug = slugify_skill_name(if !dir_fallback.is_empty() && dir_fallback != "." {
        dir_fallback
    } else {
        &parsed_name
    });
    let slug = if slug.is_empty() {
        slugify_skill_name(&parsed_name)
    } else {
        slug
    };
    ensure!(!slug.is_empty(), "技能名称不能为空");

    let dst_dir = target_root.join(&slug);
    if dst_dir.exists() {
        fs::remove_dir_all(&dst_dir)?;
    }
    copy_dir_recursive(src_dir, &dst_dir)?;
    let normalized = ensure_valid_front_matter(&text, &slug, &desc);
    fs::write(dst_dir.join("SKILL.md"), normalized)?;
    if let Some(sc) = sidecar {
        let _ = fs::write(
            dst_dir.join(".skill-source.json"),
            serde_json::to_string_pretty(sc)?,
        );
    }
    load_single_installed(&dst_dir, scope)
}

fn load_single_installed(skill_dir: &Path, scope: &str) -> Result<InstalledSkillEntry> {
    let skill_md = skill_dir.join("SKILL.md");
    let text = fs::read_to_string(&skill_md)?;
    let name = skill_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("skill")
        .to_owned();
    let (title, description, preview) = parse_skill_md(&text, &name);
    let source_label = if scope.eq_ignore_ascii_case("project") {
        "当前项目 (.agents/skills)"
    } else {
        "全局 (~/.agents/skills)"
    };
    let repo_source = fs::read_to_string(skill_dir.join(".skill-source.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<SkillSourceSidecar>(&s).ok())
        .map(|sc| sc.source_name);
    Ok(InstalledSkillEntry {
        name,
        title,
        description,
        scope: scope.to_ascii_lowercase(),
        source_label: source_label.to_owned(),
        path: display_posix(&skill_md),
        skill_dir: display_posix(skill_dir),
        enabled: !skill_dir.join(".disabled").exists(),
        removable: true,
        repo_source,
        preview,
    })
}

// ---------------------------------------------------------------------------
// Market Sources Registry
// ---------------------------------------------------------------------------

pub(crate) fn list_market_sources() -> Vec<SkillMarketSource> {
    let mut sources = builtin_market_sources();
    if let Ok(raw) = fs::read_to_string(market_sources_file())
        && let Ok(custom) = serde_json::from_str::<Vec<SkillMarketSource>>(&raw)
    {
        for src in custom {
            if !sources.iter().any(|s| s.id == src.id) {
                sources.push(src);
            }
        }
    }
    sources
}

fn save_custom_market_sources(custom: &[SkillMarketSource]) -> Result<()> {
    let file = market_sources_file();
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&file, serde_json::to_string_pretty(custom)?)?;
    Ok(())
}

pub(crate) fn add_market_source(
    name: &str,
    url: &str,
    branch: Option<&str>,
) -> Result<SkillMarketSource> {
    let trimmed_url = url.trim();
    ensure!(!trimmed_url.is_empty(), "请填写 Git / GitHub 仓库地址或本地目录路径");
    let normalized_url = normalize_market_url(trimmed_url);
    let display_name = if name.trim().is_empty() {
        infer_repo_display_name(&normalized_url)
    } else {
        name.trim().to_owned()
    };
    let base_id = slugify_skill_name(&display_name);
    let base_id = if base_id.is_empty() {
        "custom-market".to_owned()
    } else {
        base_id
    };

    let existing = list_market_sources();
    let mut id = base_id.clone();
    let mut n = 2usize;
    while existing.iter().any(|s| s.id == id) {
        id = format!("{base_id}-{n}");
        n += 1;
    }

    let source = SkillMarketSource {
        id,
        name: display_name,
        url: normalized_url,
        branch: branch
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("main")
            .to_owned(),
        builtin: false,
        description: format!("自定义仓库源：{}", trimmed_url),
    };

    let mut custom: Vec<SkillMarketSource> = fs::read_to_string(market_sources_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    custom.push(source.clone());
    save_custom_market_sources(&custom)?;
    Ok(source)
}

pub(crate) fn remove_market_source(id: &str) -> Result<()> {
    ensure!(
        !builtin_market_sources().iter().any(|s| s.id == id),
        "内置精选市场源不可删除"
    );
    let mut custom: Vec<SkillMarketSource> = fs::read_to_string(market_sources_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let before = custom.len();
    custom.retain(|s| s.id != id);
    ensure!(custom.len() < before, "未找到指定的自定义市场源");
    save_custom_market_sources(&custom)?;
    let _ = fs::remove_dir_all(market_cache_dir().join(id));
    let _ = fs::remove_file(market_cache_dir().join(format!("{id}.json")));
    Ok(())
}

fn normalize_market_url(raw: &str) -> String {
    let t = raw.trim().trim_end_matches('/');
    if !t.contains("://") && !t.starts_with("git@") && !Path::new(t).exists() {
        let parts: Vec<&str> = t.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() == 2 {
            return format!("https://github.com/{}/{}", parts[0], parts[1]);
        }
    }
    t.to_owned()
}

fn infer_repo_display_name(url: &str) -> String {
    let trimmed = url.trim_end_matches('/').trim_end_matches(".git");
    trimmed
        .rsplit(['/', ':'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("自定义技能源")
        .to_owned()
}

fn parse_github_owner_repo(url: &str) -> Option<(String, String)> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    if !host.eq_ignore_ascii_case("github.com") && !host.eq_ignore_ascii_case("www.github.com") {
        return None;
    }
    let segs: Vec<&str> = parsed
        .path_segments()?
        .filter(|s| !s.is_empty())
        .collect();
    if segs.len() < 2 {
        return None;
    }
    Some((
        segs[0].to_owned(),
        segs[1].trim_end_matches(".git").to_owned(),
    ))
}

fn build_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(HTTP_USER_AGENT)
        .timeout(Duration::from_secs(25))
        .build()
        .context("初始化技能市场 HTTP 客户端失败")
}

fn run_git_command(args: &[&str], cwd: Option<&Path>) -> Result<()> {
    let mut cmd = std::process::Command::new("git");
    cmd.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output().context("调用系统 git 命令失败，请确认本机已安装 git")?;
    ensure!(
        output.status.success(),
        "git 执行失败：{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

fn sync_git_repo_cache(source: &SkillMarketSource, force_refresh: bool) -> Result<PathBuf> {
    let local_path = Path::new(&source.url);
    if local_path.is_dir() {
        return Ok(local_path.to_path_buf());
    }
    let cache_root = market_cache_dir();
    fs::create_dir_all(&cache_root)?;
    let repo_dir = cache_root.join(&source.id);
    if repo_dir.join(".git").exists() {
        if force_refresh {
            let _ = run_git_command(&["pull", "--ff-only"], Some(&repo_dir));
        }
        return Ok(repo_dir);
    }
    if repo_dir.exists() {
        let _ = fs::remove_dir_all(&repo_dir);
    }
    let repo_str = repo_dir.to_string_lossy().into_owned();
    let res = run_git_command(
        &[
            "clone",
            "--depth",
            "1",
            "--branch",
            &source.branch,
            &source.url,
            &repo_str,
        ],
        None,
    );
    if res.is_err() {
        // Retry without explicit branch in case repo uses `master` or another default branch.
        let _ = fs::remove_dir_all(&repo_dir);
        run_git_command(&["clone", "--depth", "1", &source.url, &repo_str], None)?;
    }
    Ok(repo_dir)
}

fn scan_local_repo_skills(
    repo_root: &Path,
    source: &SkillMarketSource,
) -> Vec<MarketSkillItem> {
    let mut dirs = Vec::new();
    if repo_root.join("SKILL.md").is_file() {
        dirs.push(repo_root.to_path_buf());
    }
    collect_skill_dirs(repo_root, 4, &mut dirs);

    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for dir in dirs {
        let rel = dir
            .strip_prefix(repo_root)
            .map(display_posix)
            .unwrap_or_else(|_| ".".to_owned());
        let repo_dir = if rel.is_empty() { ".".to_owned() } else { rel };
        let skill_md_path = if repo_dir == "." {
            "SKILL.md".to_owned()
        } else {
            format!("{repo_dir}/SKILL.md")
        };
        let fallback_name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("skill");
        let text = fs::read_to_string(dir.join("SKILL.md")).unwrap_or_default();
        let (title, description, _) = parse_skill_md(&text, fallback_name);
        let slug = slugify_skill_name(if repo_dir == "." { &title } else { fallback_name });
        if slug.is_empty() || !seen.insert(slug.clone()) {
            continue;
        }
        items.push(MarketSkillItem {
            slug,
            name: title,
            description,
            source_id: source.id.clone(),
            source_name: source.name.clone(),
            repo_dir,
            skill_md_path,
            html_url: None,
            installed: false,
            installed_scope: None,
        });
    }
    items.sort_by(|a, b| a.slug.cmp(&b.slug));
    items
}

async fn fetch_github_market_items(
    source: &SkillMarketSource,
    owner: &str,
    repo: &str,
) -> Result<Vec<MarketSkillItem>> {
    let client = build_http_client()?;
    let mut branch = source.branch.clone();
    let mut tree_url = format!(
        "https://api.github.com/repos/{owner}/{repo}/git/trees/{branch}?recursive=1"
    );
    let mut resp = client
        .get(&tree_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .with_context(|| format!("连接 GitHub 技能仓库失败：{owner}/{repo}"))?;

    if resp.status() == StatusCode::NOT_FOUND && branch == "main" {
        branch = "master".into();
        tree_url = format!(
            "https://api.github.com/repos/{owner}/{repo}/git/trees/{branch}?recursive=1"
        );
        resp = client
            .get(&tree_url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await?;
    }
    ensure!(
        resp.status().is_success(),
        "GitHub 仓库目录查询返回状态码 {}",
        resp.status()
    );
    let tree_json: Value = resp.json().await?;
    let entries = tree_json["tree"]
        .as_array()
        .context("GitHub Git Tree 响应缺少 tree 字段")?;

    let mut skill_paths: Vec<String> = entries
        .iter()
        .filter(|e| e["type"].as_str() == Some("blob"))
        .filter_map(|e| e["path"].as_str())
        .filter(|p| {
            let fname = p.rsplit('/').next().unwrap_or(p);
            fname.eq_ignore_ascii_case("SKILL.md")
                && !p.contains("/tests/")
                && !p.starts_with("tests/")
                && !p.contains("/.git/")
        })
        .map(str::to_owned)
        .take(60)
        .collect();
    skill_paths.sort();

    // Fetch raw SKILL.md front matter concurrently (bounded to 8 concurrent requests).
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(8));
    let mut handles = Vec::with_capacity(skill_paths.len());
    for skill_path in skill_paths {
        let client = client.clone();
        let owner = owner.to_owned();
        let repo = repo.to_owned();
        let branch = branch.clone();
        let source_id = source.id.clone();
        let source_name = source.name.clone();
        let sem = sem.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire().await.ok()?;
            let repo_dir = skill_path
                .rsplit_once('/')
                .map(|(d, _)| d.to_owned())
                .unwrap_or_else(|| ".".to_owned());
            let dir_leaf = if repo_dir == "." {
                repo.as_str()
            } else {
                repo_dir.rsplit('/').next().unwrap_or(repo_dir.as_str())
            };
            let raw_url = format!(
                "https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{skill_path}"
            );
            let text = match client.get(&raw_url).send().await {
                Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
                _ => String::new(),
            };
            let (title, description, _) = if text.is_empty() {
                (dir_leaf.to_owned(), format!("来自 {owner}/{repo} 的社区技能"), String::new())
            } else {
                parse_skill_md(&text, dir_leaf)
            };
            let slug = slugify_skill_name(if repo_dir == "." { &title } else { dir_leaf });
            if slug.is_empty() {
                return None;
            }
            Some(MarketSkillItem {
                slug,
                name: title,
                description,
                source_id,
                source_name,
                html_url: Some(format!(
                    "https://github.com/{owner}/{repo}/blob/{branch}/{skill_path}"
                )),
                repo_dir,
                skill_md_path: skill_path,
                installed: false,
                installed_scope: None,
            })
        }));
    }

    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for h in handles {
        if let Ok(Some(item)) = h.await
            && seen.insert(item.slug.clone())
        {
            items.push(item);
        }
    }
    items.sort_by(|a, b| a.slug.cmp(&b.slug));
    Ok(items)
}

pub(crate) async fn fetch_market_catalog(
    source_id: &str,
    force_refresh: bool,
    workspace: Option<&Path>,
) -> Result<(SkillMarketSource, Vec<MarketSkillItem>)> {
    let sources = list_market_sources();
    let source = sources
        .into_iter()
        .find(|s| s.id == source_id)
        .or_else(|| list_market_sources().into_iter().next())
        .context("没有可用的技能市场源")?;

    let cache_dir = market_cache_dir();
    let cache_file = cache_dir.join(format!("{}.json", source.id));
    let mut items_opt: Option<Vec<MarketSkillItem>> = None;

    if !force_refresh
        && let Ok(raw) = fs::read_to_string(&cache_file)
        && let Ok(cached) = serde_json::from_str::<CachedMarketCatalog>(&raw)
        && unix_now().saturating_sub(cached.fetched_at) < MARKET_CACHE_TTL_SECS
        && !cached.items.is_empty()
    {
        items_opt = Some(cached.items);
    }

    let mut items = match items_opt {
        Some(cached) => cached,
        None => {
            let fetched = if let Some((owner, repo)) = parse_github_owner_repo(&source.url) {
                match fetch_github_market_items(&source, &owner, &repo).await {
                    Ok(list) => list,
                    Err(gh_err) => {
                        // Fall back to shallow git clone (works for private GitHub repos or when rate-limited).
                        let src_clone = source.clone();
                        tokio::task::spawn_blocking(move || {
                            let dir = sync_git_repo_cache(&src_clone, force_refresh)?;
                            Ok::<_, anyhow::Error>(scan_local_repo_skills(&dir, &src_clone))
                        })
                        .await
                        .map_err(|e| anyhow!("{e}"))?
                        .with_context(|| format!("GitHub API 失败（{gh_err:#}）且 Git 克隆回退失败"))?
                    }
                }
            } else {
                let src_clone = source.clone();
                tokio::task::spawn_blocking(move || {
                    let dir = sync_git_repo_cache(&src_clone, force_refresh)?;
                    Ok::<_, anyhow::Error>(scan_local_repo_skills(&dir, &src_clone))
                })
                .await
                .map_err(|e| anyhow!("{e}"))??
            };
            let _ = fs::create_dir_all(&cache_dir);
            let _ = fs::write(
                &cache_file,
                serde_json::to_string_pretty(&CachedMarketCatalog {
                    fetched_at: unix_now(),
                    items: fetched.clone(),
                })
                .unwrap_or_default(),
            );
            fetched
        }
    };

    // Annotate which market skills are already installed locally.
    let installed = list_installed_skills(workspace);
    for item in &mut items {
        if let Some(found) = installed.iter().find(|ins| ins.name == item.slug) {
            item.installed = true;
            item.installed_scope = Some(found.scope.clone());
        }
    }

    Ok((source, items))
}

fn safe_rel_path(rel: &str) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for c in Path::new(&rel.replace('\\', "/")).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => bail!("非法相对路径：{rel}"),
        }
    }
    ensure!(!out.as_os_str().is_empty(), "路径不能为空");
    Ok(out)
}

pub(crate) async fn install_market_skill(
    source_id: &str,
    repo_dir: &str,
    skill_md_path: &str,
    slug: &str,
    scope: &str,
    workspace: Option<&Path>,
) -> Result<InstalledSkillEntry> {
    let source = list_market_sources()
        .into_iter()
        .find(|s| s.id == source_id)
        .context("未找到指定的技能市场源")?;
    let clean_slug = slugify_skill_name(slug);
    ensure!(!clean_slug.is_empty(), "技能标识不能为空");
    let target_root = resolve_target_skills_root(scope, workspace)?;
    fs::create_dir_all(&target_root)?;

    let sidecar = SkillSourceSidecar {
        source_id: source.id.clone(),
        source_name: source.name.clone(),
        repo_url: source.url.clone(),
        repo_dir: repo_dir.to_owned(),
        installed_at: unix_now(),
    };

    // If local/cloned cache already exists or non-GitHub repo, install directly from git cache.
    if parse_github_owner_repo(&source.url).is_none() || market_cache_dir().join(&source.id).join(".git").exists() {
        let src_clone = source.clone();
        let repo_dir_owned = repo_dir.to_owned();
        let scope_owned = scope.to_owned();
        return tokio::task::spawn_blocking(move || {
            let repo_root = sync_git_repo_cache(&src_clone, false)?;
            let src_skill_dir = if repo_dir_owned == "." || repo_dir_owned.is_empty() {
                repo_root
            } else {
                repo_root.join(safe_rel_path(&repo_dir_owned)?)
            };
            import_single_skill_dir(&src_skill_dir, &target_root, &scope_owned, Some(&sidecar))
        })
        .await
        .map_err(|e| anyhow!("{e}"))?;
    }

    // Download directly from GitHub (SKILL.md + any sibling files in the skill folder).
    let (owner, repo) = parse_github_owner_repo(&source.url).context("无效 GitHub 仓库地址")?;
    let client = build_http_client()?;
    let branch = &source.branch;
    let raw_skill_url = format!(
        "https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{}",
        skill_md_path.trim_start_matches('/')
    );
    let mut resp = client.get(&raw_skill_url).send().await?;
    let used_branch = if resp.status() == StatusCode::NOT_FOUND && branch == "main" {
        let fallback_url = format!(
            "https://raw.githubusercontent.com/{owner}/{repo}/master/{}",
            skill_md_path.trim_start_matches('/')
        );
        resp = client.get(&fallback_url).send().await?;
        "master"
    } else {
        branch.as_str()
    };
    ensure!(
        resp.status().is_success(),
        "下载 SKILL.md 失败（HTTP {}）",
        resp.status()
    );
    let skill_text = resp.text().await?;
    ensure!(skill_text.len() <= MAX_SKILL_BYTES, "SKILL.md 超过 256 KB 限制");

    let (_, desc, _) = parse_skill_md(&skill_text, &clean_slug);
    let dst_dir = target_root.join(&clean_slug);
    if dst_dir.exists() {
        fs::remove_dir_all(&dst_dir)?;
    }
    fs::create_dir_all(&dst_dir)?;
    let normalized = ensure_valid_front_matter(&skill_text, &clean_slug, &desc);
    fs::write(dst_dir.join("SKILL.md"), normalized)?;

    // Also opportunistically fetch companion files inside `repo_dir` (e.g., references/, scripts/) via GitHub Contents API.
    if repo_dir != "." && !repo_dir.is_empty() {
        let api_dir = format!(
            "https://api.github.com/repos/{owner}/{repo}/contents/{}?ref={used_branch}",
            repo_dir.trim_start_matches('/')
        );
        if let Ok(list_resp) = client
            .get(&api_dir)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            && list_resp.status().is_success()
            && let Ok(entries) = list_resp.json::<Vec<Value>>().await
        {
            for entry in entries.into_iter().take(24) {
                if entry["type"].as_str() != Some("file") {
                    continue;
                }
                let Some(fname) = entry["name"].as_str() else { continue };
                if fname.eq_ignore_ascii_case("SKILL.md") || fname.starts_with('.') {
                    continue;
                }
                let Some(dl) = entry["download_url"].as_str() else { continue };
                if let Ok(rel) = safe_rel_path(fname)
                    && let Ok(fresp) = client.get(dl).send().await
                    && fresp.status().is_success()
                    && let Ok(bytes) = fresp.bytes().await
                    && bytes.len() <= MAX_SKILL_BYTES
                {
                    let _ = fs::write(dst_dir.join(rel), &bytes);
                }
            }
        }
    }

    fs::write(
        dst_dir.join(".skill-source.json"),
        serde_json::to_string_pretty(&sidecar)?,
    )?;
    load_single_installed(&dst_dir, scope)
}

// ---------------------------------------------------------------------------
// Axum HTTP Route Handlers
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub(crate) struct SkillsQuery {
    #[serde(default)]
    workspace: Option<String>,
}

pub(crate) async fn get_skills_inventory(Query(q): Query<SkillsQuery>) -> Response {
    let ws = q
        .workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let installed = list_installed_skills(ws.as_deref());
    let sources = list_market_sources();
    let global_root = global_skills_root().map(|p| display_posix(&p));
    Json(json!({
        "installed": installed,
        "sources": sources,
        "global_root": global_root,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub(crate) struct ToggleSkillBody {
    skill_dir: String,
    enabled: bool,
    #[serde(default)]
    workspace: Option<String>,
}

pub(crate) async fn post_toggle_skill(Json(body): Json<ToggleSkillBody>) -> Response {
    let ws = body
        .workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    match toggle_installed_skill(Path::new(&body.skill_dir), body.enabled, ws.as_deref()) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("{e:#}")})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct DeleteSkillBody {
    skill_dir: String,
    #[serde(default)]
    workspace: Option<String>,
}

pub(crate) async fn post_delete_skill(Json(body): Json<DeleteSkillBody>) -> Response {
    let ws = body
        .workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    match delete_installed_skill(Path::new(&body.skill_dir), ws.as_deref()) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("{e:#}")})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct ImportLocalSkillBody {
    source_path: String,
    #[serde(default = "default_global_scope")]
    scope: String,
    #[serde(default)]
    workspace: Option<String>,
}

fn default_global_scope() -> String {
    "global".to_owned()
}

pub(crate) async fn post_import_local_skill(Json(body): Json<ImportLocalSkillBody>) -> Response {
    let ws = body
        .workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    match import_local_skill(Path::new(&body.source_path), &body.scope, ws.as_deref()) {
        Ok(imported) => Json(json!({"ok": true, "imported": imported})).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("{e:#}")})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct MarketCatalogQuery {
    #[serde(default)]
    source_id: String,
    #[serde(default)]
    refresh: bool,
    #[serde(default)]
    workspace: Option<String>,
}

pub(crate) async fn get_market_catalog(Query(q): Query<MarketCatalogQuery>) -> Response {
    let ws = q
        .workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    match fetch_market_catalog(&q.source_id, q.refresh, ws.as_deref()).await {
        Ok((source, items)) => Json(json!({
            "source": source,
            "items": items,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({"error": format!("{e:#}")})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct AddMarketSourceBody {
    #[serde(default)]
    name: String,
    url: String,
    #[serde(default)]
    branch: Option<String>,
}

pub(crate) async fn post_add_market_source(Json(body): Json<AddMarketSourceBody>) -> Response {
    match add_market_source(&body.name, &body.url, body.branch.as_deref()) {
        Ok(source) => Json(json!({"ok": true, "source": source, "sources": list_market_sources()})).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("{e:#}")})),
        )
            .into_response(),
    }
}

pub(crate) async fn delete_market_source_route(AxumPath(id): AxumPath<String>) -> Response {
    match remove_market_source(&id) {
        Ok(()) => Json(json!({"ok": true, "sources": list_market_sources()})).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("{e:#}")})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct InstallMarketSkillBody {
    source_id: String,
    repo_dir: String,
    skill_md_path: String,
    slug: String,
    #[serde(default = "default_global_scope")]
    scope: String,
    #[serde(default)]
    workspace: Option<String>,
}

pub(crate) async fn post_install_market_skill(
    Json(body): Json<InstallMarketSkillBody>,
) -> Response {
    let ws = body
        .workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    match install_market_skill(
        &body.source_id,
        &body.repo_dir,
        &body.skill_md_path,
        &body.slug,
        &body.scope,
        ws.as_deref(),
    )
    .await
    {
        Ok(entry) => Json(json!({"ok": true, "installed": entry})).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("{e:#}")})),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_skill_md_handles_yaml_frontmatter_and_plain_markdown() {
        let md = "---\nname: frontend-design\ndescription: \"Build high-craft web UIs\"\n---\n\n# Frontend Design\nFollow visual clarity.";
        let (name, desc, preview) = parse_skill_md(md, "fallback");
        assert_eq!(name, "frontend-design");
        assert_eq!(desc, "Build high-craft web UIs");
        assert!(preview.contains("Frontend Design"));

        let plain = "# My Plain Skill\nRun cargo test cleanly.\n";
        let (name2, desc2, _) = parse_skill_md(plain, "plain-skill");
        assert_eq!(name2, "plain-skill");
        assert_eq!(desc2, "Run cargo test cleanly.");
    }

    #[test]
    fn import_toggle_and_delete_project_skill_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let src_skill = tmp.path().join("src_community").join("Code_Review");
        fs::create_dir_all(&src_skill).unwrap();
        fs::write(
            src_skill.join("SKILL.md"),
            "---\nname: Code_Review\ndescription: Automated code review checklist\n---\n\n# Review Steps\n1. Check diffs.\n",
        )
        .unwrap();
        fs::write(src_skill.join("checklist.md"), "- security\n").unwrap();

        let ws = tmp.path().join("my_project");
        fs::create_dir_all(&ws).unwrap();

        let imported = import_local_skill(&src_skill, "project", Some(&ws)).unwrap();
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].name, "code-review");
        assert!(imported[0].enabled);
        assert!(ws.join(".agents/skills/code-review/checklist.md").is_file());

        // `flow_skills::list` picks up the normalized community skill immediately.
        let active = crate::runtime::flow_skills::list(&ws);
        assert!(active.iter().any(|s| s.name == "code-review"));

        // Toggling off hides it from `flow_skills::list`.
        let skill_dir = ws.join(".agents/skills/code-review");
        toggle_installed_skill(&skill_dir, false, Some(&ws)).unwrap();
        assert!(crate::runtime::flow_skills::list(&ws).is_empty());

        // Toggling back on restores it.
        toggle_installed_skill(&skill_dir, true, Some(&ws)).unwrap();
        assert_eq!(crate::runtime::flow_skills::list(&ws).len(), 1);

        // Deleting removes it cleanly.
        delete_installed_skill(&skill_dir, Some(&ws)).unwrap();
        assert!(!skill_dir.exists());
    }

    #[test]
    fn github_url_normalization_and_local_repo_scan_work() {
        assert_eq!(
            normalize_market_url("openclaw/agent-skills"),
            "https://github.com/openclaw/agent-skills"
        );
        assert_eq!(
            parse_github_owner_repo("https://github.com/anthropics/skills"),
            Some(("anthropics".into(), "skills".into()))
        );

        let tmp = tempfile::tempdir().unwrap();
        let sk = tmp.path().join("skills/sql-audit");
        fs::create_dir_all(&sk).unwrap();
        fs::write(
            sk.join("SKILL.md"),
            "---\nname: sql-audit\ndescription: Inspect slow queries\n---\n\nCheck indexes.\n",
        )
        .unwrap();
        let src = SkillMarketSource {
            id: "local-team".into(),
            name: "团队私有库".into(),
            url: tmp.path().to_string_lossy().into_owned(),
            branch: "main".into(),
            builtin: false,
            description: String::new(),
        };
        let items = scan_local_repo_skills(tmp.path(), &src);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].slug, "sql-audit");
        assert_eq!(items[0].description, "Inspect slow queries");
    }
}
