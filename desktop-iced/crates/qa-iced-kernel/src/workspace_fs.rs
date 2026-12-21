//! Cross-platform lazy multi-level workspace filesystem explorer, safe CRUD operations,
//! Zed-style fuzzy file finder, global workspace text search, and Git status badges.

use super::{run_git_text, strip_verbatim_prefix};
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceDirEntry {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub size: u64,
    pub git_ignored: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceSearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub include_glob: String,
    pub exclude_glob: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSearchHit {
    pub line: usize, // 1-based
    pub col: usize,  // 1-based char column
    pub preview: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSearchGroup {
    pub path: String,
    pub hits: Vec<WorkspaceSearchHit>,
}

fn is_ignored_dir_name(depth: usize, name: &str) -> bool {
    let ignored = [
        ".git",
        ".codex-workspace-mcp",
        "node_modules",
        "target",
        "dist",
        ".next",
        "__pycache__",
        ".venv",
        "venv",
    ];
    if ignored.iter().any(|cand| name.eq_ignore_ascii_case(cand)) {
        return true;
    }
    depth <= 1 && name.eq_ignore_ascii_case("logs")
}

fn is_ignored_root_file(depth: usize, name: &str) -> bool {
    depth <= 1
        && ["agent.db", "agent.db-wal", "agent.db-shm", "agent.db-journal"]
            .iter()
            .any(|cand| name.eq_ignore_ascii_case(cand))
}

fn normalize_workspace_root(workspace: &str) -> Result<PathBuf> {
    let trimmed = strip_verbatim_prefix(workspace.trim());
    ensure!(!trimmed.is_empty(), "工作区路径为空");
    let root = PathBuf::from(&trimmed);
    ensure!(root.is_dir(), "工作区目录不存在: {trimmed}");
    let canon = std::fs::canonicalize(&root).unwrap_or(root);
    Ok(PathBuf::from(strip_verbatim_prefix(&canon.to_string_lossy())))
}

/// Normalize & validate a relative path inside `workspace`, returning `(abs_path, posix_rel)`.
pub fn resolve_workspace_rel(workspace: &str, raw_rel: &str, allow_empty: bool) -> Result<(PathBuf, String)> {
    let root = normalize_workspace_root(workspace)?;
    let cleaned = strip_verbatim_prefix(raw_rel.trim()).replace('\\', "/");
    let trimmed = cleaned.trim_matches('/');
    ensure!(!trimmed.contains('\0'), "路径包含非法字符");
    if trimmed.is_empty() {
        ensure!(allow_empty, "路径不能为空");
        return Ok((root, String::new()));
    }
    let rel_path = Path::new(trimmed);
    ensure!(
        !rel_path.is_absolute(),
        "仅允许工作区内的相对路径: {raw_rel}"
    );
    let mut safe_rel = PathBuf::new();
    let mut segs: Vec<String> = Vec::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                ensure!(
                    !s.is_empty() && !s.contains(':'),
                    "无效的路径片段: {s}"
                );
                safe_rel.push(seg);
                segs.push(s.into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("路径不能越出工作区边界: {raw_rel}");
            }
        }
    }
    if segs.is_empty() {
        ensure!(allow_empty, "路径不能为空");
        return Ok((root, String::new()));
    }
    let abs = root.join(&safe_rel);
    Ok((abs, segs.join("/")))
}

/// Lazy single-directory listing for the multi-level explorer tree (no 300-file truncation,
/// preserves empty folders, sorts directories first then files case-insensitively).
pub fn list_workspace_dir(workspace: &str, rel_dir: &str) -> Vec<WorkspaceDirEntry> {
    let Ok((dir_abs, norm_rel)) = resolve_workspace_rel(workspace, rel_dir, true) else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(&dir_abs) else {
        return Vec::new();
    };
    let depth = if norm_rel.is_empty() {
        1
    } else {
        norm_rel.split('/').count() + 1
    };

    let root_norm = normalize_workspace_root(workspace).ok();
    let gitignore = root_norm.as_deref().and_then(|root| {
        let gi_path = root.join(".gitignore");
        if gi_path.is_file() {
            let mut b = ignore::gitignore::GitignoreBuilder::new(root);
            let _ = b.add(gi_path);
            b.build().ok()
        } else {
            None
        }
    });

    let mut entries = Vec::new();
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if name.is_empty() {
            continue;
        }
        let Ok(meta) = item.metadata() else {
            continue;
        };
        let is_dir = meta.is_dir();
        if is_dir {
            if is_ignored_dir_name(depth, &name) {
                continue;
            }
        } else if is_ignored_root_file(depth, &name) {
            continue;
        }
        let rel_path = if norm_rel.is_empty() {
            name.clone()
        } else {
            format!("{norm_rel}/{name}")
        };
        let git_ignored = gitignore
            .as_ref()
            .is_some_and(|gi| gi.matched_path_or_any_parents(&rel_path, is_dir).is_ignore());
        entries.push(WorkspaceDirEntry {
            name,
            rel_path,
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            git_ignored,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    entries
}

fn fuzzy_score(path: &str, query_lower: &str) -> Option<i32> {
    if query_lower.is_empty() {
        return Some(0);
    }
    let path_lower = path.to_ascii_lowercase();
    let base_lower = path_lower.rsplit('/').next().unwrap_or(&path_lower);
    if base_lower == query_lower {
        return Some(1000);
    }
    if base_lower.starts_with(query_lower) {
        return Some(850 - (base_lower.len() as i32).min(200));
    }
    if let Some(pos) = base_lower.find(query_lower) {
        return Some(700 - (pos as i32 * 4).min(200) - (path.len() as i32).min(150));
    }
    if let Some(pos) = path_lower.find(query_lower) {
        return Some(500 - (pos as i32).min(200) - (path.len() as i32).min(150));
    }
    // Ordered character subsequence match (Zed / VSCode Ctrl+P style)
    let mut q_chars = query_lower.chars();
    let mut target = q_chars.next()?;
    let mut matched_span_start = None;
    let mut last_idx = 0usize;
    let mut consecutive = 0i32;
    for (idx, ch) in path_lower.chars().enumerate() {
        if ch == target {
            if matched_span_start.is_none() {
                matched_span_start = Some(idx);
            } else if idx == last_idx + 1 {
                consecutive += 6;
            }
            last_idx = idx;
            match q_chars.next() {
                Some(next) => target = next,
                None => {
                    let span = (last_idx - matched_span_start.unwrap_or(0)) as i32;
                    return Some(250 + consecutive - span.min(180) - (path.len() as i32 / 2).min(80));
                }
            }
        }
    }
    None
}

fn build_workspace_walker(root: &Path) -> ignore::Walk {
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| {
            let depth = entry.depth();
            if depth == 0 {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            let is_dir = entry.file_type().is_some_and(|ft| ft.is_dir());
            if is_dir {
                !is_ignored_dir_name(depth, &name)
            } else {
                !is_ignored_root_file(depth, &name)
            }
        })
        .build()
}

/// Fast Zed/VSCode-style fuzzy file finder across the workspace (for `Ctrl+P` and Explorer filter).
pub fn search_workspace_files_fuzzy(workspace: &str, query: &str, limit: usize) -> Vec<String> {
    let Ok(root) = normalize_workspace_root(workspace) else {
        return Vec::new();
    };
    if limit == 0 {
        return Vec::new();
    }
    let query_lower = query.trim().replace('\\', "/").to_ascii_lowercase();
    let mut scored: Vec<(i32, String)> = Vec::new();
    let max_scan = 15_000usize;
    let mut scanned = 0usize;

    let walker = build_workspace_walker(&root);

    for entry in walker.skip(1).flatten() {
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        scanned += 1;
        if scanned > max_scan {
            break;
        }
        let Ok(rel) = entry.path().strip_prefix(&root) else {
            continue;
        };
        let rel_posix = rel.to_string_lossy().replace('\\', "/");
        if query_lower.is_empty() {
            scored.push((0, rel_posix));
            if scored.len() >= limit {
                break;
            }
        } else if let Some(score) = fuzzy_score(&rel_posix, &query_lower) {
            scored.push((score, rel_posix));
        }
    }

    if !query_lower.is_empty() {
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    } else {
        scored.sort_by(|a, b| a.1.cmp(&b.1));
    }
    scored.into_iter().take(limit).map(|(_, p)| p).collect()
}

fn build_workspace_search_regex(query: &str, opts: &WorkspaceSearchOptions) -> Result<regex::Regex> {
    let mut pat = if opts.use_regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    if opts.whole_word {
        pat = format!(r"\b(?:{pat})\b");
    }
    regex::RegexBuilder::new(&pat)
        .case_insensitive(!opts.case_sensitive)
        .build()
        .map_err(|e| anyhow::anyhow!("正则表达式无效：{e}"))
}

fn glob_pattern_matches(pattern: &str, rel_posix: &str) -> bool {
    let pat = pattern.trim().replace('\\', "/");
    if pat.is_empty() {
        return false;
    }
    let target = if pat.contains('/') {
        rel_posix
    } else {
        rel_posix.rsplit('/').next().unwrap_or(rel_posix)
    };
    // Simple wildcard matcher supporting `*` and `?` (case-insensitive on filenames)
    let p_chars: Vec<char> = pat.to_ascii_lowercase().chars().collect();
    let t_chars: Vec<char> = target.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None::<usize>, 0usize);
    while ti < t_chars.len() {
        if pi < p_chars.len() && (p_chars[pi] == '?' || p_chars[pi] == t_chars[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p_chars.len() && p_chars[pi] == '*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p_chars.len() && p_chars[pi] == '*' {
        pi += 1;
    }
    pi == p_chars.len()
}

fn path_passes_filters(rel_posix: &str, include_glob: &str, exclude_glob: &str) -> bool {
    let inc_list: Vec<&str> = include_glob
        .split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !inc_list.is_empty() && !inc_list.iter().any(|pat| glob_pattern_matches(pat, rel_posix)) {
        return false;
    }
    let exc_list: Vec<&str> = exclude_glob
        .split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if exc_list.iter().any(|pat| glob_pattern_matches(pat, rel_posix)) {
        return false;
    }
    true
}

/// Fast VSCode/Zed-style global workspace text search with regex, whole-word, and glob filters.
pub fn search_workspace_text_opts(
    workspace: &str,
    query: &str,
    opts: &WorkspaceSearchOptions,
    max_matches: usize,
) -> Result<Vec<WorkspaceSearchGroup>> {
    let needle_raw = query.trim();
    if needle_raw.is_empty() || max_matches == 0 {
        return Ok(Vec::new());
    }
    let root = normalize_workspace_root(workspace)?;
    let re = build_workspace_search_regex(needle_raw, opts)?;

    let mut groups: Vec<WorkspaceSearchGroup> = Vec::new();
    let mut total_hits = 0usize;
    let max_file_bytes = 1024 * 1024u64;
    let max_files_scanned = 6000usize;
    let mut files_scanned = 0usize;

    let walker = build_workspace_walker(&root);

    for entry in walker.skip(1).flatten() {
        if total_hits >= max_matches || files_scanned >= max_files_scanned {
            break;
        }
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(&root) else {
            continue;
        };
        let rel_posix = rel.to_string_lossy().replace('\\', "/");
        if !path_passes_filters(&rel_posix, &opts.include_glob, &opts.exclude_glob) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.len() == 0 || meta.len() > max_file_bytes {
            continue;
        }
        files_scanned += 1;
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        if bytes.iter().take(4096).any(|&b| b == 0) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };

        let mut file_hits = Vec::new();
        for (idx, line) in text.lines().enumerate() {
            if total_hits + file_hits.len() >= max_matches {
                break;
            }
            if let Some(m) = re.find(line) {
                let col = line[..m.start()].chars().count() + 1;
                let trimmed = line.trim();
                let preview = if trimmed.chars().count() > 110 {
                    let s: String = trimmed.chars().take(109).collect();
                    format!("{s}…")
                } else {
                    trimmed.to_owned()
                };
                file_hits.push(WorkspaceSearchHit {
                    line: idx + 1,
                    col,
                    preview,
                });
                if file_hits.len() >= 25 {
                    break;
                }
            }
        }

        if !file_hits.is_empty() {
            total_hits += file_hits.len();
            groups.push(WorkspaceSearchGroup {
                path: rel_posix,
                hits: file_hits,
            });
        }
    }

    Ok(groups)
}

/// Replace all matches across the workspace (or inside a single `target_rel_file`), returning
/// `(files_modified, total_replacements)`.
pub fn replace_workspace_text_opts(
    workspace: &str,
    query: &str,
    replacement: &str,
    opts: &WorkspaceSearchOptions,
    target_rel_file: Option<&str>,
) -> Result<(usize, usize)> {
    let needle_raw = query.trim();
    ensure!(!needle_raw.is_empty(), "搜索关键词不能为空");
    let root = normalize_workspace_root(workspace)?;
    let re = build_workspace_search_regex(needle_raw, opts)?;
    let max_file_bytes = 2 * 1024 * 1024u64;

    let files: Vec<PathBuf> = if let Some(rel) = target_rel_file {
        let (abs, _) = resolve_workspace_rel(workspace, rel, false)?;
        vec![abs]
    } else {
        let mut out = Vec::new();
        let walker = build_workspace_walker(&root);
        for entry in walker.skip(1).flatten() {
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(&root) else {
                continue;
            };
            let rel_posix = rel.to_string_lossy().replace('\\', "/");
            if !path_passes_filters(&rel_posix, &opts.include_glob, &opts.exclude_glob) {
                continue;
            }
            out.push(entry.into_path());
            if out.len() >= 4000 {
                break;
            }
        }
        out
    };

    let mut files_modified = 0usize;
    let mut total_replacements = 0usize;
    for abs in files {
        let Ok(meta) = std::fs::metadata(&abs) else {
            continue;
        };
        if meta.len() == 0 || meta.len() > max_file_bytes {
            continue;
        }
        let Ok(bytes) = std::fs::read(&abs) else {
            continue;
        };
        if bytes.iter().take(4096).any(|&b| b == 0) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let count = re.find_iter(text).count();
        if count == 0 {
            continue;
        }
        let replaced = if opts.use_regex {
            re.replace_all(text, replacement)
        } else {
            re.replace_all(text, regex::NoExpand(replacement))
        };
        if replaced.as_ref() != text {
            std::fs::write(&abs, replaced.as_bytes()).context("写回替换结果失败")?;
            files_modified += 1;
            total_replacements += count;
        }
    }

    Ok((files_modified, total_replacements))
}

/// Fast VSCode/Zed-style global workspace text search (`Ctrl+Shift+F`).
pub fn search_workspace_text(
    workspace: &str,
    query: &str,
    case_sensitive: bool,
    max_matches: usize,
) -> Vec<WorkspaceSearchGroup> {
    let opts = WorkspaceSearchOptions {
        case_sensitive,
        ..Default::default()
    };
    search_workspace_text_opts(workspace, query, &opts, max_matches).unwrap_or_default()
}

/// Parse `git status --porcelain` into a POSIX relative path -> status char map (`M`/`A`/`D`/`?`/`R`)
/// plus mark ancestor folders with `•` (`'m'`) so collapsed folders show dirty indicators.
pub fn detect_workspace_git_status(workspace: &str) -> HashMap<String, char> {
    let clean = strip_verbatim_prefix(workspace.trim());
    let mut map = HashMap::new();
    let Some(out) = run_git_text(&clean, &["status", "--porcelain", "-uall"]) else {
        return map;
    };
    for line in out.lines() {
        if line.len() < 4 {
            continue;
        }
        let bytes = line.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let raw_path = line[3..].trim();
        let path = raw_path
            .rsplit(" -> ")
            .next()
            .unwrap_or(raw_path)
            .trim_matches('"')
            .replace('\\', "/");
        if path.is_empty() {
            continue;
        }
        let badge = if x == '?' && y == '?' {
            '?'
        } else if x == 'A' || y == 'A' {
            'A'
        } else if x == 'D' || y == 'D' {
            'D'
        } else if x == 'R' || y == 'R' {
            'R'
        } else {
            'M'
        };
        map.insert(path.clone(), badge);
        // Propagate folder dirty marker to parent directories
        let mut cur = path.as_str();
        while let Some((parent, _)) = cur.rsplit_once('/') {
            map.entry(parent.to_owned()).or_insert('m');
            cur = parent;
        }
    }
    map
}

pub fn create_workspace_file(workspace: &str, rel_path: &str) -> Result<String> {
    let (abs, norm) = resolve_workspace_rel(workspace, rel_path, false)?;
    ensure!(!abs.exists(), "文件已存在: {norm}");
    if let Some(parent) = abs.parent() {
        std::fs::create_dir_all(parent).context("创建父目录失败")?;
    }
    std::fs::write(&abs, "").context("创建文件失败")?;
    Ok(norm)
}

pub fn create_workspace_folder(workspace: &str, rel_path: &str) -> Result<String> {
    let (abs, norm) = resolve_workspace_rel(workspace, rel_path, false)?;
    ensure!(!abs.exists(), "文件夹已存在: {norm}");
    std::fs::create_dir_all(&abs).context("创建文件夹失败")?;
    Ok(norm)
}

pub fn rename_workspace_entry(workspace: &str, old_rel: &str, new_rel: &str) -> Result<String> {
    let (old_abs, old_norm) = resolve_workspace_rel(workspace, old_rel, false)?;
    let (new_abs, new_norm) = resolve_workspace_rel(workspace, new_rel, false)?;
    ensure!(old_abs.exists(), "源路径不存在: {old_norm}");
    ensure!(old_norm != new_norm, "新旧路径相同");
    ensure!(!new_abs.exists(), "目标路径已存在: {new_norm}");
    if let Some(parent) = new_abs.parent() {
        std::fs::create_dir_all(parent).context("创建目标父目录失败")?;
    }
    std::fs::rename(&old_abs, &new_abs).context("重命名失败")?;
    Ok(new_norm)
}

pub fn delete_workspace_entry(workspace: &str, rel_path: &str) -> Result<()> {
    let (abs, norm) = resolve_workspace_rel(workspace, rel_path, false)?;
    ensure!(abs.exists(), "目标不存在: {norm}");
    if abs.is_dir() {
        std::fs::remove_dir_all(&abs).context("删除目录失败")?;
    } else {
        std::fs::remove_file(&abs).context("删除文件失败")?;
    }
    Ok(())
}

/// Direct atomic-ish fallback file writer used when editing locally without a connected HTTP kernel.
pub fn save_workspace_file_direct(
    workspace: &str,
    rel_path: &str,
    text: &str,
) -> Result<(usize, String)> {
    let (abs, _) = resolve_workspace_rel(workspace, rel_path, false)?;
    if let Some(parent) = abs.parent() {
        std::fs::create_dir_all(parent).context("创建父目录失败")?;
    }
    std::fs::write(&abs, text.as_bytes()).context("写入文件失败")?;
    let line_ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Ok((text.len(), line_ending.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazy_dir_tree_nested_empty_folders_and_crud_cross_platform() {
        let tmp = std::env::temp_dir().join(format!(
            "quickagent_wsfs_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("src/nested")).unwrap();
        std::fs::create_dir_all(tmp.join("empty_dir")).unwrap();
        std::fs::write(tmp.join("README.md"), "# Hello QuickAgent\n").unwrap();
        std::fs::write(tmp.join("src/nested/main.rs"), "fn main() {\n    println!(\"ZedStyle\");\n}\n").unwrap();

        let ws_raw = tmp.to_string_lossy().into_owned();
        // Verify verbatim Windows prefix stripping compatibility
        let ws_verbatim = format!(r"\\?\{}", ws_raw.trim_start_matches(r"\\?\"));
        let root_entries = list_workspace_dir(&ws_raw, "");
        assert_eq!(root_entries.len(), 3);
        // Folders sorted first alphabetically, including empty_dir!
        assert!(root_entries[0].is_dir && root_entries[0].name == "empty_dir");
        assert!(root_entries[1].is_dir && root_entries[1].name == "src");
        assert!(!root_entries[2].is_dir && root_entries[2].name == "README.md");

        // Backslash relative dir normalizes cleanly to POSIX `/`
        let nested = list_workspace_dir(&ws_raw, r"src\nested");
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].rel_path, "src/nested/main.rs");

        // Escape attempts must fail
        assert!(resolve_workspace_rel(&ws_raw, "../outside.txt", false).is_err());
        assert!(resolve_workspace_rel(&ws_raw, r"src\..\..\outside.txt", false).is_err());
        // Verbatim prefix handled gracefully on Windows paths
        assert_eq!(
            strip_verbatim_prefix(&ws_verbatim).replace('\\', "/"),
            ws_raw.replace('\\', "/")
        );

        // CRUD: create, rename, global search, fuzzy find, delete
        let created = create_workspace_file(&ws_raw, r"src\helper.rs").unwrap();
        assert_eq!(created, "src/helper.rs");
        save_workspace_file_direct(&ws_raw, "src/helper.rs", "pub const MAGIC: &str = \"ZedStyle\";\n").unwrap();

        let fuzzy = search_workspace_files_fuzzy(&ws_raw, "main.rs", 10);
        assert_eq!(fuzzy.first().map(String::as_str), Some("src/nested/main.rs"));

        let hits = search_workspace_text(&ws_raw, "zedstyle", false, 20);
        assert_eq!(hits.len(), 2);

        // Regex + whole-word + include glob + global replace
        let opts = WorkspaceSearchOptions {
            case_sensitive: false,
            whole_word: true,
            use_regex: true,
            include_glob: "*.rs".into(),
            exclude_glob: "*helper.rs".into(),
        };
        let filtered = search_workspace_text_opts(&ws_raw, "zed[a-z]+", &opts, 20).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].path, "src/nested/main.rs");

        let (files_mod, count) = replace_workspace_text_opts(&ws_raw, "ZedStyle", "VSCodeStyle", &opts, None).unwrap();
        assert_eq!(files_mod, 1);
        assert_eq!(count, 1);
        assert!(std::fs::read_to_string(tmp.join("src/nested/main.rs")).unwrap().contains("VSCodeStyle"));

        let renamed = rename_workspace_entry(&ws_raw, "src/helper.rs", "src/utils.rs").unwrap();
        assert_eq!(renamed, "src/utils.rs");
        delete_workspace_entry(&ws_raw, "src/utils.rs").unwrap();
        assert!(!tmp.join("src/utils.rs").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
