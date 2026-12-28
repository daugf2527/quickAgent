//! Resolve every structured write before asking for permission. The execution
//! workspace is only a coordinate system, never an additional sandbox grant.
use crate::tools::file_edit::{display_path, display_relative_or_abs, strip_verbatim_prefix, workspace_path};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

const SPLIT: &str = "Use one safe workspace_root containing all targets or split the edits by project";

pub(in crate::runtime::single_agent) struct EditTargets {
    pub root: PathBuf,
    pub outside: Vec<String>,
    // Preserve order and duplicates: apply_edits merges repeated paths sequentially.
    writes: Vec<(String, PathBuf)>,
    source: Option<PathBuf>,
}

fn input_path(raw: &str) -> Result<PathBuf> {
    ensure!(!raw.trim().is_empty(), "empty edit path");
    let mut text = crate::platform::strip_verbatim_prefix_str(raw).replace('\\', "/");
    if text.starts_with("file://") {
        // URL parsing would silently normalize parent traversal.
        ensure!(!text.split('/').any(|p| p.to_ascii_lowercase().replace("%2e", ".") == ".."),
            "path traversal is not allowed");
        let uri = reqwest::Url::parse(&text)?;
        let path = uri.to_file_path().map_err(|_| anyhow::anyhow!("invalid file URI"))?;
        text = path.to_str().context("non-UTF-8 edit path")?.replace('\\', "/");
    }
    #[cfg(not(windows))]
    ensure!(!text.starts_with("//") && !text.trim_start_matches('/').as_bytes().get(1).is_some_and(|b| *b == b':'),
        "foreign drive or network path");
    let path = PathBuf::from(&text);
    ensure!(!text.contains('\0') && !path.components().any(|c| c == Component::ParentDir),
        "path traversal is not allowed");
    ensure!(path.is_absolute() || (!path.has_root() && !text.contains(':')),
        "ambiguous drive or rooted path: {text}");
    #[cfg(windows)]
    ensure!(!text.starts_with("//./") && !text.starts_with("//?/"), "device paths are not allowed");
    #[cfg(windows)]
    for part in path.components() {
        if let Component::Normal(name) = part {
            let name = name.to_string_lossy();
            ensure!(!name.ends_with(['.', ' ']) && !name.contains(':'), "ambiguous Windows path");
        }
    }
    Ok(path)
}

// Resolve the longest existing prefix, including when parent creation is
// requested. Never turn a link (including a dangling link) into a new root.
fn resolve(base: &Path, raw: &str) -> Result<PathBuf> {
    let input = input_path(raw)?;
    let path = base.join(input);
    #[cfg(target_os = "macos")]
    let mut path = path;
    #[cfg(target_os = "macos")]
    for alias in ["/var", "/tmp", "/etc"] {
        if let Ok(rest) = path.strip_prefix(alias) {
            path = Path::new("/private").join(&alias[1..]).join(rest);
        }
    }
    let mut existing = path.as_path();
    while !existing.try_exists()? {
        ensure!(std::fs::symlink_metadata(existing).is_err(), "dangling link in edit path");
        existing = existing.parent().context("no existing parent for edit path")?;
    }
    let canonical = existing.canonicalize()?;
    canonical.to_str().context("non-UTF-8 edit path")?;
    let canonical = strip_verbatim_prefix(&canonical);
    ensure!(canonical == existing || (cfg!(windows) && display_path(&canonical)
        .eq_ignore_ascii_case(&display_path(existing).replace('/', "\\"))),
        "refusing to edit through a symbolic link or junction");
    let suffix = path.strip_prefix(existing)?;
    let mut path = canonical;
    for part in suffix.components() {
        path.push(part);
    }
    crate::context::database::check_source_access(&path)?;
    Ok(path)
}

fn protect(main: &Path, path: &Path) -> Result<()> {
    // Plugin scratch workspaces may themselves live below host state.
    let relative = path.strip_prefix(main).unwrap_or(path);
    ensure!(!main.starts_with(path) && !relative.components().any(|c| {
        let name = c.as_os_str().to_string_lossy();
        name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case(".codex-workspace-mcp")
    }), "cannot edit the workspace root, Git metadata or agent state");
    Ok(())
}

fn external_root(paths: &[(String, PathBuf)], explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(root) = explicit {
        return Ok(root.to_owned());
    }
    // Do not walk upwards to an arbitrary common ancestor of unrelated projects.
    // Allow a shared existing parent or a shared repository; otherwise require
    // the caller to identify the project explicitly.
    let parents = paths.iter().map(|(_, path)| {
        path.ancestors().skip(1).find(|p| p.is_dir()).context(SPLIT)
    }).collect::<Result<Vec<_>>>()?;
    let first = *parents.first().context(SPLIT)?;
    if parents.iter().all(|parent| *parent == first) {
        return Ok(first.to_owned());
    }
    fn repo(dir: &Path) -> Option<&Path> {
        dir.ancestors().find(|p| p.join(".git").exists())
    }
    let shared = repo(first);
    ensure!(parents.iter().all(|parent| repo(parent) == shared), SPLIT);
    // A parent already named by one target can also contain nested targets.
    let root = parents.iter().copied().find(|root| parents.iter().all(|p| p.starts_with(root)));
    Ok(root.or(shared).context(SPLIT)?.to_owned())
}

pub(in crate::runtime::single_agent) fn resolve_edits(
    main: &Path,
    name: &str,
    args: &mut Value,
) -> Result<Option<EditTargets>> {
    resolve_edits_with_source_base(main, None, name, args)
}

pub(in crate::runtime::single_agent) fn resolve_edits_with_source_base(
    main: &Path,
    source_base: Option<&Path>,
    name: &str,
    args: &mut Value,
) -> Result<Option<EditTargets>> {
    let slots: Vec<String> = match name {
        "apply_edits" => {
            let files = args["files"].as_array().context("files must be an array")?;
            ensure!((1..=32).contains(&files.len()), "files must contain 1 to 32 entries");
            (0..files.len()).map(|i| format!("/files/{i}/path")).collect()
        }
        "rename_path" => vec!["/path".into(), "/to".into()],
        "copy_path" => vec!["/to".into()],
        "write_file" | "edit_file" | "replace_range" | "create_dir" | "delete_path" => vec!["/path".into()],
        _ => return Ok(None),
    };
    let main = strip_verbatim_prefix(main);
    let explicit = match &args["workspace_root"] {
        Value::Null => None,
        Value::String(raw) if raw.trim().is_empty() => None,
        Value::String(raw) => {
            let root = resolve(&main, raw)?;
            ensure!(root.is_dir(), "workspace_root must be an existing directory");
            if root != main {
                protect(&main, &root)?;
            }
            Some(root)
        }
        _ => anyhow::bail!("workspace_root must be a path"),
    };
    let base = explicit.as_deref().unwrap_or(&main);
    let mut writes = Vec::new();
    let mut outside = Vec::new();
    for slot in slots {
        let raw = args.pointer(&slot).and_then(Value::as_str).context("missing edit path")?;
        let path = resolve(base, raw)?;
        protect(&main, &path)?;
        ensure!(explicit.is_none() || (path.starts_with(base) && path != base),
            "edit target must be below workspace_root. {SPLIT}");
        if !path.starts_with(&main) {
            let display = display_path(&path);
            if !outside.contains(&display) {
                outside.push(display);
            }
        }
        writes.push((slot, path));
    }
    let root = if outside.is_empty() {
        main.clone()
    } else {
        ensure!(writes.iter().all(|(_, path)| !path.starts_with(&main)), SPLIT);
        let root = external_root(&writes, explicit.as_deref())?;
        ensure!(!main.starts_with(&root) && crate::tools::tool_approvals::safe_directory_scope(&root), SPLIT);
        root
    };
    let source = if name == "copy_path" {
        let path = resolve(base, args["from"].as_str().context("missing copy source")?)?;
        let protect_root = source_base.unwrap_or(&main);
        protect(protect_root, &path)?;
        args["from"] = json!(display_path(&path));
        Some(path)
    } else {
        None
    };
    for (slot, path) in &writes {
        ensure!(path.starts_with(&root) && path != &root, SPLIT);
        *args.pointer_mut(slot).context("missing edit path")? = json!(display_relative_or_abs(&root, path));
    }
    // Downstream handlers must not be able to select a different workspace.
    let root_label = display_path(&root);
    ensure!(root_label.trim() == root_label, "ambiguous workspace_root");
    args["workspace_root"] = json!(root_label);
    Ok(Some(EditTargets { root, outside, writes, source }))
}

impl EditTargets {
    pub(super) fn external_source(&self, main: &Path) -> bool {
        self.source.as_ref().is_some_and(|source| !source.starts_with(strip_verbatim_prefix(main)))
    }

    // Recheck exact identities, not just containment: even a link to a sibling
    // in the approved directory must not redirect an edit while waiting.
    pub(super) fn verify(&self, root: &Path, args: &Value) -> Result<()> {
        ensure!(strip_verbatim_prefix(&root.canonicalize()?) == self.root, "edit workspace changed");
        for (slot, path) in &self.writes {
            let raw = args.pointer(slot).and_then(Value::as_str).context("missing edit path")?;
            let current = workspace_path(root, raw)?;
            ensure!(strip_verbatim_prefix(&current) == *path, "edit target changed while waiting");
        }
        if let Some(source) = &self.source {
            let current = resolve(root, args["from"].as_str().context("missing copy source")?)?;
            ensure!(current == *source, "copy source changed while waiting");
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn edit_paths_handle_windows_drives_verbatim_prefixes_and_file_uris() {
    assert_eq!(input_path(r"src\nested\a.txt").unwrap(), Path::new("src/nested/a.txt"));
    assert!(input_path(r"C:relative.txt").is_err());
    assert!(input_path("file:///C:/repo/%2e%2e/escape").is_err());
    for raw in [r"\\?\C:\repo\a.txt", "//?/c:/repo/a.txt", "file:///C:/repo/a.txt"] {
        #[cfg(windows)]
        assert_eq!(input_path(raw).unwrap(), Path::new("C:/repo/a.txt"));
        #[cfg(not(windows))]
        assert!(input_path(raw).is_err(), "foreign drive must not become a local path");
    }
    let path = std::env::temp_dir().join("folder with spaces").join("file.txt");
    let uri = reqwest::Url::from_file_path(&path).unwrap();
    assert_eq!(input_path(uri.as_str()).unwrap(), path);
}
