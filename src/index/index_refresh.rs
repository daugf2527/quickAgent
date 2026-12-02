use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

use ignore::WalkBuilder;
#[cfg(test)]
use std::collections::BTreeSet;
use tracing::debug;

const NOISE_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".turbo",
    ".venv",
    "venv",
    "__pycache__",
    ".codex-workspace-mcp",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IndexLanguage {
    Rust,
    TypeScript,
    Python,
    Go,
}

#[cfg(test)]
fn detect_workspace_languages(root: &Path) -> BTreeSet<IndexLanguage> {
    scan_source_mtimes(root)
        .keys()
        .filter_map(|path| language_for_path(path))
        .collect()
}

pub(crate) fn scan_source_mtimes(root: &Path) -> HashMap<PathBuf, SystemTime> {
    let mut mtimes = HashMap::new();
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .parents(true)
        .filter_entry(|entry| {
            entry
                .file_name()
                .to_str()
                .map(|name| !NOISE_DIRS.contains(&name))
                .unwrap_or(true)
        });

    for entry in builder.build().filter_map(Result::ok) {
        let path = entry.path();
        if language_for_path(path).is_none() {
            continue;
        }
        match std::fs::metadata(path).and_then(|metadata| metadata.modified()) {
            Ok(mtime) => {
                mtimes.insert(path.to_path_buf(), mtime);
            }
            Err(error) => {
                debug!(path = %path.display(), error = %error, "index refresh: could not read mtime");
            }
        }
    }

    mtimes
}

fn language_for_path(path: &Path) -> Option<IndexLanguage> {
    match path.extension().and_then(|value| value.to_str()) {
        Some("rs") => Some(IndexLanguage::Rust),
        Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") => Some(IndexLanguage::TypeScript),
        Some("py") => Some(IndexLanguage::Python),
        Some("go") => Some(IndexLanguage::Go),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn refresh_returns_source_diagnostics_for_all_supported_parsers() {
        let root = std::env::temp_dir().join(format!("codex_index_refresh_diagnostics_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let cases = [
            ("main.rs", "\nfn main() {", "rust", "L2:11: unclosed delimiter `{` (expected `}`) | fn main() {"),
            ("app.ts", "\nconst x = ;", "ts", "L2:11: Expression expected | const x = ;"),
            ("main.go", "package main\nfunc f() { println(1 }\n", "go", "L2:21: MISSING ) | func f() { println(1 }"),
            ("app.py", "\né = 1 + * 2\n", "python", "L2:9: invalid syntax. Got unexpected token '*' | é = 1 + * 2"),
        ];
        for (name, source) in [
            ("main.rs", "fn main() {}\n"),
            ("app.ts", "const x = 1;\n"),
            ("main.go", "package main\nfunc f() {}\n"),
            ("app.py", "x = 1\n"),
        ] {
            fs::write(root.join(name), source).unwrap();
        }
        crate::index::rust_index::index_workspace(&root).unwrap();
        crate::index::ts_index::index_workspace(&root).unwrap();
        crate::index::go_index::index_workspace(&root).unwrap();
        crate::index::python_index::index_workspace(&root).unwrap();

        for (name, source, language, diagnostic) in cases {
            let path = root.join(name);
            fs::write(&path, source).unwrap();
            let refresh = crate::tools::refresh_written_index(&root, &path, true);
            assert_eq!(refresh["status"], "incomplete", "{name}: {refresh}");
            assert_eq!(refresh["language"], language);
            assert_eq!(refresh["error"], diagnostic);
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn syntax_guard_reports_unindexed_languages_without_building_symbols() {
        let root = std::env::temp_dir().join(crate::server::agent_service::uuid_like());
        fs::create_dir_all(&root).unwrap();
        for (file, good, bad, line) in [
            ("main.rs", "fn main() {}", "\nfn main() {", "L2:11:"),
            ("app.ts", "const x = 1;", "\nconst x = ;", "L2:11:"),
            ("app.py", "é = 1\n", "\né = 1 + * 2\n", "L2:9:"),
            ("main.go", "package main\n", "package main\nfunc f() { println(1 }\n", "L2:21:"),
        ] {
            let path = root.join(file);
            fs::write(&path, good).unwrap();
            let receipt = crate::tools::refresh_written_index(&root, &path, true);
            assert_eq!(receipt["status"], "syntax_ok", "{file}: {receipt}");
            assert_eq!(receipt["index_initialized"], false);
            fs::write(&path, bad).unwrap();
            let receipt = crate::tools::refresh_written_index(&root, &path, true);
            assert_eq!(receipt["status"], "syntax_error", "{file}: {receipt}");
            assert_eq!(receipt["index_initialized"], false);
            assert!(receipt["error"].as_str().unwrap().starts_with(line), "{file}: {receipt}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn detects_workspace_languages_from_source_files() {
        let root = std::env::temp_dir().join(format!("codex_index_refresh_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src").join("main.rs"), "fn main() {}\n").unwrap();
        fs::write(root.join("src").join("app.ts"), "export const x = 1;\n").unwrap();

        let languages = detect_workspace_languages(&root);
        assert!(languages.contains(&IndexLanguage::Rust));
        assert!(languages.contains(&IndexLanguage::TypeScript));

        let _ = fs::remove_dir_all(root);
    }
}
