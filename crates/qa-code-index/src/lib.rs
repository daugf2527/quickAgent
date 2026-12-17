#![allow(dead_code)]
//! Standalone multi-language AST code indexers, symbol query, code map, and syntax guard.

use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub mod index;
pub mod memory_types;

#[derive(Clone, Copy)]
pub struct HostHooks {
    pub init_db: fn(&Path) -> rusqlite::Result<Connection>,
    pub get_index_generated_at: fn(&Connection, &str, &str) -> Option<u64>,
    pub upsert_index_metadata: fn(&Connection, &str, &str, u64) -> rusqlite::Result<()>,
    pub check_source_access: fn(&Path) -> std::io::Result<()>,
    pub strip_verbatim_prefix: fn(&Path) -> PathBuf,
    pub workspace_path: fn(&Path, &str) -> anyhow::Result<PathBuf>,
}

static HOST_HOOKS: OnceLock<HostHooks> = OnceLock::new();

pub fn register_host_hooks(hooks: HostHooks) {
    let _ = HOST_HOOKS.set(hooks);
}

fn fallback_strip_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

fn fallback_workspace_path(root: &Path, raw: &str) -> anyhow::Result<PathBuf> {
    let root = fallback_strip_verbatim_prefix(&root.canonicalize()?);
    let candidate = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        root.join(raw)
    };
    let clean = fallback_strip_verbatim_prefix(&candidate.canonicalize().unwrap_or(candidate));
    if !clean.starts_with(&root) {
        anyhow::bail!("path escapes workspace root: {raw}");
    }
    Ok(clean)
}

fn fallback_init_db(workspace_root: &Path) -> rusqlite::Result<Connection> {
    let dir = workspace_root.join(".codex-workspace-mcp");
    let _ = std::fs::create_dir_all(&dir);
    let conn = Connection::open(dir.join("codex_state.db"))?;
    let _ = conn.busy_timeout(std::time::Duration::from_secs(30));
    index::symbol_index_state::schema(&conn)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS symbol_business_contexts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            workspace_root TEXT NOT NULL,
            symbol_id TEXT NOT NULL,
            symbol_name TEXT NOT NULL,
            language TEXT NOT NULL,
            file_path TEXT NOT NULL,
            belongs_to_area TEXT NOT NULL,
            business_role TEXT NOT NULL,
            common_tasks TEXT NOT NULL,
            read_when TEXT NOT NULL,
            avoid_when TEXT NOT NULL,
            risks TEXT NOT NULL,
            confidence REAL NOT NULL,
            updated_at_unix INTEGER NOT NULL,
            UNIQUE(workspace_root, symbol_id)
        );
        CREATE TABLE IF NOT EXISTS rust_symbols (
            id TEXT NOT NULL, workspace_root TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL,
            file_path TEXT NOT NULL, module_path TEXT NOT NULL, start_line INTEGER NOT NULL,
            end_line INTEGER NOT NULL, signature TEXT NOT NULL, docstring TEXT NOT NULL,
            visibility TEXT NOT NULL, impl_type TEXT, trait_name TEXT, calls_json TEXT NOT NULL,
            PRIMARY KEY (workspace_root, id)
        );
        CREATE TABLE IF NOT EXISTS go_symbols (
            id TEXT NOT NULL, workspace_root TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL,
            package_name TEXT NOT NULL, file_path TEXT NOT NULL, start_line INTEGER NOT NULL,
            end_line INTEGER NOT NULL, signature TEXT NOT NULL, docstring TEXT NOT NULL,
            receiver TEXT, receiver_name TEXT, receiver_type TEXT, calls_json TEXT NOT NULL,
            file_imports_json TEXT NOT NULL, PRIMARY KEY (workspace_root, id)
        );
        CREATE TABLE IF NOT EXISTS ts_symbols (
            id TEXT NOT NULL, workspace_root TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL,
            file_path TEXT NOT NULL, scope_path TEXT NOT NULL, parent_id TEXT,
            start_line INTEGER NOT NULL, end_line INTEGER NOT NULL, signature TEXT NOT NULL,
            docstring TEXT NOT NULL, export INTEGER NOT NULL, export_names_json TEXT NOT NULL,
            calls_json TEXT NOT NULL, import_bindings_json TEXT NOT NULL, imports_json TEXT NOT NULL,
            re_exports_json TEXT NOT NULL, PRIMARY KEY (workspace_root, id)
        );
        CREATE TABLE IF NOT EXISTS python_symbols (
            id TEXT NOT NULL, workspace_root TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL,
            file_path TEXT NOT NULL, class_name TEXT, start_line INTEGER NOT NULL,
            end_line INTEGER NOT NULL, signature TEXT NOT NULL, docstring TEXT NOT NULL,
            decorators_json TEXT NOT NULL, calls_json TEXT NOT NULL, file_imports_json TEXT NOT NULL,
            PRIMARY KEY (workspace_root, id)
        );
        CREATE TABLE IF NOT EXISTS index_metadata (
            workspace_root TEXT NOT NULL, lang TEXT NOT NULL, generated_at_unix INTEGER NOT NULL,
            PRIMARY KEY (workspace_root, lang)
        );",
    )?;
    index::symbol_description::schema(&conn)?;
    Ok(conn)
}

pub(crate) mod context {
    pub(crate) use crate::memory_types as memory;

    pub(crate) mod database {
        use super::super::{HOST_HOOKS, fallback_init_db};
        use rusqlite::{Connection, OptionalExtension, params};
        use std::path::Path;

        pub fn init_db(workspace_root: &Path) -> rusqlite::Result<Connection> {
            if let Some(h) = HOST_HOOKS.get() {
                return (h.init_db)(workspace_root);
            }
            fallback_init_db(workspace_root)
        }

        pub fn get_index_generated_at(
            conn: &Connection,
            workspace_root: &str,
            lang: &str,
        ) -> Option<u64> {
            if let Some(h) = HOST_HOOKS.get() {
                return (h.get_index_generated_at)(conn, workspace_root, lang);
            }
            conn.query_row(
                "SELECT generated_at_unix FROM index_metadata WHERE workspace_root = ? AND lang = ?",
                params![workspace_root, lang],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
            .map(|v| v as u64)
        }

        pub fn upsert_index_metadata(
            conn: &Connection,
            workspace_root: &str,
            lang: &str,
            generated_at_unix: u64,
        ) -> rusqlite::Result<()> {
            if let Some(h) = HOST_HOOKS.get() {
                return (h.upsert_index_metadata)(conn, workspace_root, lang, generated_at_unix);
            }
            conn.execute(
                "INSERT INTO index_metadata (workspace_root, lang, generated_at_unix) VALUES (?1, ?2, ?3)
                 ON CONFLICT(workspace_root, lang) DO UPDATE SET generated_at_unix = excluded.generated_at_unix",
                params![workspace_root, lang, generated_at_unix as i64],
            )?;
            Ok(())
        }

        pub fn check_source_access(path: &Path) -> std::io::Result<()> {
            if let Some(h) = HOST_HOOKS.get() {
                return (h.check_source_access)(path);
            }
            let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
            let state_dir = resolved
                .parent()
                .and_then(Path::file_name)
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(".codex-workspace-mcp"));
            let state_file = resolved
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| {
                    [
                        "codex_state.db",
                        "codex_state.db-wal",
                        "codex_state.db-shm",
                        "codex_state.db-journal",
                    ]
                    .iter()
                    .any(|r| n.eq_ignore_ascii_case(r))
                });
            if state_dir && state_file {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "cannot access internal SQLite state file",
                ));
            }
            Ok(())
        }
    }
}

pub(crate) mod tools {
    pub(crate) mod file_edit {
        use super::super::{HOST_HOOKS, fallback_strip_verbatim_prefix, fallback_workspace_path};
        use std::path::{Path, PathBuf};

        pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
            if let Some(h) = HOST_HOOKS.get() {
                return (h.strip_verbatim_prefix)(path);
            }
            fallback_strip_verbatim_prefix(path)
        }

        pub fn workspace_path(root: &Path, raw: &str) -> anyhow::Result<PathBuf> {
            if let Some(h) = HOST_HOOKS.get() {
                return (h.workspace_path)(root, raw);
            }
            fallback_workspace_path(root, raw)
        }
    }
}

pub(crate) mod server {
    pub(crate) mod agent_service {
        pub(crate) fn uuid_like() -> String {
            let mut bytes = [0u8; 16];
            let _ = getrandom::fill(&mut bytes);
            bytes[6] = (bytes[6] & 0x0f) | 0x40;
            bytes[8] = (bytes[8] & 0x3f) | 0x80;
            format!(
                "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
                bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
            )
        }
    }
}
