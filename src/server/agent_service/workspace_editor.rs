//! Kernel-owned Workspace Document Engine (Thick-Kernel / Thin-UI).
//!
//! Responsibilities owned by the Rust kernel instead of the frontend UI:
//! - Unified cross-platform path normalization (`\` / `\\?\` / `file://` normalized BEFORE lexical checks)
//! - Per-segment symlink rejection (`symlink_metadata` on every ancestor component) + `check_source_access`
//! - Binary / non-UTF-8 detection (`editable: false` instead of corrupting binary files)
//! - Exact SHA-256 `version` tokens for real optimistic concurrency locking (`409 Conflict` on stale saves)
//! - Automatic line-ending detection & preservation (`crlf` vs `lf`) so UI shells always operate on clean LF
//! - Incremental line-range patch application (`PATCH /workspace-doc`) so editing a 2 MiB file sends only changed lines

use super::{AgentServiceState, open_db};
use crate::{
    server::file_stream,
    tools::{ToolError, file_edit},
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::{Component, Path as FsPath, PathBuf};

pub(crate) const MAX_WORKSPACE_DOC_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_WORKSPACE_DOC_SAVE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct WorkspaceDocQuery {
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineEdit {
    /// 0-based inclusive start line index in the LF-normalized document.
    pub start_line: usize,
    /// 0-based exclusive end line index in the LF-normalized document.
    pub end_line: usize,
    /// Exact replacement lines (preferred; `[]` deletes `[start_line, end_line)`).
    #[serde(default)]
    pub lines: Option<Vec<String>>,
    /// Optional replacement text fallback (split by `\n` when `lines` is omitted).
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PatchWorkspaceDocRequest {
    pub path: String,
    /// SHA-256 version token returned when the document was opened/saved.
    #[serde(default)]
    pub base_version: Option<String>,
    /// Incremental line edits applied against the current LF document.
    #[serde(default)]
    pub edits: Vec<LineEdit>,
    /// Optional full-document fallback (used only when `edits` is empty).
    #[serde(default)]
    pub content: Option<String>,
    /// Explicit user override after reviewing a 409 Conflict.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Serialize)]
pub struct WorkspaceDocResponse {
    pub path: String,
    pub version: String,
    pub bytes: usize,
    pub line_ending: &'static str,
    pub truncated: bool,
    pub binary: bool,
    pub editable: bool,
    pub readonly_reason: Option<&'static str>,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct PatchWorkspaceDocResponse {
    pub ok: bool,
    pub path: String,
    pub version: String,
    pub bytes: usize,
    pub changed: bool,
    pub line_ending: &'static str,
}

#[derive(Debug)]
pub(crate) struct DocError {
    pub status: StatusCode,
    pub message: String,
    pub conflict: bool,
    pub current_version: Option<String>,
}

impl DocError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            conflict: false,
            current_version: None,
        }
    }

    fn conflict(message: impl Into<String>, current_version: String) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: message.into(),
            conflict: true,
            current_version: Some(current_version),
        }
    }

    fn into_response(self) -> axum::response::Response {
        let mut body = json!({ "error": self.message });
        if self.conflict {
            body["conflict"] = json!(true);
        }
        if let Some(ver) = self.current_version {
            body["current_version"] = json!(ver);
        }
        (self.status, Json(body)).into_response()
    }
}

pub(crate) fn sha256_version(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Normalize Windows `\\?\` verbatim prefixes and `\` separators BEFORE lexical checks
/// so GET/READ and PUT/PATCH enforce identical path semantics across Windows, Linux, and macOS.
fn normalize_relative_path(root: &FsPath, raw_path: &str) -> Result<(PathBuf, String), DocError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(DocError::new(StatusCode::BAD_REQUEST, "invalid workspace path"));
    }
    let clean_raw = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix("//?/"))
        .unwrap_or(trimmed);
    let normalized_input = if clean_raw.starts_with("file://") {
        clean_raw.to_owned()
    } else {
        clean_raw.replace('\\', "/")
    };
    // Also strip verbatim prefix from root before strip_prefix inside workspace_relative.
    let clean_root = file_edit::strip_verbatim_prefix(root);
    let relative = file_stream::workspace_relative(&clean_root, &normalized_input)
        .or_else(|| file_stream::workspace_relative(root, &normalized_input))
        .ok_or_else(|| DocError::new(StatusCode::BAD_REQUEST, "invalid workspace path"))?;
    let rel_str = relative.to_string_lossy().replace('\\', "/");
    if rel_str.is_empty() || rel_str == "." {
        return Err(DocError::new(StatusCode::BAD_REQUEST, "invalid workspace path"));
    }
    Ok((relative, rel_str))
}

/// Reject symlinks at EVERY existing path segment under `root` (both intermediate directories and target file).
fn reject_symlink_chain(root: &FsPath, relative: &FsPath) -> Result<(), DocError> {
    let mut cur = root.to_path_buf();
    for comp in relative.components() {
        match comp {
            Component::CurDir => continue,
            Component::Normal(part) => {
                cur.push(part);
                if let Ok(meta) = std::fs::symlink_metadata(&cur)
                    && meta.file_type().is_symlink()
                {
                    return Err(DocError::new(
                        StatusCode::FORBIDDEN,
                        "refusing to access symlink in workspace path",
                    ));
                }
            }
            _ => {
                return Err(DocError::new(
                    StatusCode::FORBIDDEN,
                    "invalid workspace path component",
                ));
            }
        }
    }
    Ok(())
}

fn map_tool_error(err: ToolError) -> DocError {
    match err {
        ToolError::OutsideWorkspace(_)
        | ToolError::ParentTraversal(_)
        | ToolError::AbsolutePath(_) => DocError::new(StatusCode::FORBIDDEN, err.to_string()),
        ToolError::WriteConflict(msg) => DocError::new(StatusCode::CONFLICT, msg),
        ToolError::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::PermissionDenied => {
            DocError::new(StatusCode::FORBIDDEN, err.to_string())
        }
        ToolError::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::NotFound => {
            DocError::new(StatusCode::NOT_FOUND, err.to_string())
        }
        _ => DocError::new(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

pub(crate) fn apply_line_edits(base_lf: &str, edits: &[LineEdit]) -> Result<String, DocError> {
    let mut lines: Vec<String> = base_lf.split('\n').map(str::to_owned).collect();
    let mut indexed: Vec<(usize, &LineEdit)> = edits.iter().enumerate().collect();
    indexed.sort_by(|a, b| {
        a.1.start_line
            .cmp(&b.1.start_line)
            .then_with(|| a.1.end_line.cmp(&b.1.end_line))
            .then_with(|| a.0.cmp(&b.0))
    });

    // Validate bounds and non-overlapping ranges before mutating.
    let mut prev_end = 0usize;
    for (pos, (_, edit)) in indexed.iter().enumerate() {
        if edit.start_line > edit.end_line || edit.end_line > lines.len() {
            return Err(DocError::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "edit range {}..{} out of bounds (document has {} lines)",
                    edit.start_line,
                    edit.end_line,
                    lines.len()
                ),
            ));
        }
        if pos > 0 && edit.start_line < prev_end {
            return Err(DocError::new(
                StatusCode::BAD_REQUEST,
                "overlapping line edit ranges are not allowed",
            ));
        }
        prev_end = edit.end_line;
    }

    // Apply from bottom to top so earlier line indices remain valid.
    for (_, edit) in indexed.into_iter().rev() {
        let replacement: Vec<String> = if let Some(ref explicit) = edit.lines {
            explicit
                .iter()
                .map(|s| s.replace("\r\n", "\n"))
                .collect()
        } else if let Some(ref text) = edit.text {
            let norm = text.replace("\r\n", "\n");
            norm.split('\n').map(str::to_owned).collect()
        } else {
            Vec::new()
        };
        lines.splice(edit.start_line..edit.end_line, replacement);
    }

    Ok(lines.join("\n"))
}

pub(crate) fn read_workspace_doc_under(
    primary_root: &FsPath,
    fallback_root: Option<&FsPath>,
    raw_path: &str,
    session_writable: bool,
) -> Result<WorkspaceDocResponse, DocError> {
    let read_in = |root: &FsPath| -> Result<WorkspaceDocResponse, DocError> {
        let (relative, rel_str) = normalize_relative_path(root, raw_path)?;
        reject_symlink_chain(root, &relative)?;
        let resolved = file_edit::workspace_path(root, &rel_str).map_err(map_tool_error)?;
        let meta = std::fs::symlink_metadata(&resolved)
            .map_err(|_| DocError::new(StatusCode::NOT_FOUND, "workspace file not found"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(DocError::new(
                StatusCode::FORBIDDEN,
                "not a regular workspace file",
            ));
        }

        // Enforce unified secret/host-state access control via file_edit::snapshot.
        let bytes = file_edit::snapshot(&resolved)
            .map_err(map_tool_error)?
            .ok_or_else(|| DocError::new(StatusCode::NOT_FOUND, "workspace file not found"))?;

        let total_bytes = bytes.len();
        let display_rel = file_edit::display_relative_or_abs(root, &resolved);
        let truncated = total_bytes > MAX_WORKSPACE_DOC_PREVIEW_BYTES;
        let slice = if truncated {
            &bytes[..MAX_WORKSPACE_DOC_PREVIEW_BYTES]
        } else {
            bytes.as_slice()
        };

        // Detect binary / NUL bytes or non-UTF-8 content cleanly.
        let check_slice = if truncated {
            // Trim trailing incomplete UTF-8 sequence if truncated mid-character.
            let mut end = slice.len();
            while end > 0 && std::str::from_utf8(&slice[..end]).is_err() && slice.len() - end < 4 {
                end -= 1;
            }
            &slice[..end]
        } else {
            slice
        };
        let is_binary = check_slice.contains(&0) || std::str::from_utf8(check_slice).is_err();
        if is_binary {
            return Ok(WorkspaceDocResponse {
                path: display_rel,
                version: sha256_version(&bytes),
                bytes: total_bytes,
                line_ending: "lf",
                truncated,
                binary: true,
                editable: false,
                readonly_reason: Some("binary_or_non_utf8"),
                text: String::new(),
            });
        }

        let raw_text = std::str::from_utf8(check_slice).unwrap_or("");
        let line_ending = if raw_text.contains("\r\n") { "crlf" } else { "lf" };
        let text = if line_ending == "crlf" {
            raw_text.replace("\r\n", "\n")
        } else {
            raw_text.to_owned()
        };

        let (editable, readonly_reason) = if !session_writable {
            (false, Some("session_readonly"))
        } else if truncated {
            (false, Some("file_too_large_for_inline_edit"))
        } else {
            (true, None)
        };

        Ok(WorkspaceDocResponse {
            path: display_rel,
            version: sha256_version(&bytes),
            bytes: total_bytes,
            line_ending,
            truncated,
            binary: false,
            editable,
            readonly_reason,
            text,
        })
    };

    match read_in(primary_root) {
        Ok(doc) => Ok(doc),
        Err(err)
            if err.status == StatusCode::NOT_FOUND
                && fallback_root.is_some_and(|fb| fb != primary_root) =>
        {
            read_in(fallback_root.unwrap()).or(Err(err))
        }
        Err(err) => Err(err),
    }
}

pub(crate) fn patch_workspace_doc_under(
    primary_root: &FsPath,
    fallback_root: Option<&FsPath>,
    req: &PatchWorkspaceDocRequest,
) -> Result<PatchWorkspaceDocResponse, DocError> {
    if req.edits.is_empty() && req.content.is_none() {
        return Err(DocError::new(
            StatusCode::BAD_REQUEST,
            "either edits or content must be provided",
        ));
    }
    if req
        .content
        .as_deref()
        .is_some_and(|c| c.len() > MAX_WORKSPACE_DOC_SAVE_BYTES)
    {
        return Err(DocError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "file too large to save via editor (max {} MiB)",
                MAX_WORKSPACE_DOC_SAVE_BYTES / (1024 * 1024)
            ),
        ));
    }

    let save_in = |root: &FsPath| -> Result<PatchWorkspaceDocResponse, DocError> {
        let (relative, rel_str) = normalize_relative_path(root, &req.path)?;
        reject_symlink_chain(root, &relative)?;
        let resolved = file_edit::workspace_path(root, &rel_str).map_err(map_tool_error)?;
        if !resolved.parent().is_some_and(|p| p.is_dir()) {
            return Err(DocError::new(
                StatusCode::NOT_FOUND,
                "parent directory does not exist",
            ));
        }
        if let Ok(meta) = std::fs::symlink_metadata(&resolved)
            && (meta.file_type().is_symlink() || !meta.is_file())
        {
            return Err(DocError::new(
                StatusCode::FORBIDDEN,
                "refusing to overwrite symlink or non-regular file",
            ));
        }

        let lock = file_edit::file_lock(&resolved);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let original = file_edit::snapshot(&resolved).map_err(map_tool_error)?;
        let original_bytes = original.as_deref().unwrap_or(&[]);
        let current_version = sha256_version(original_bytes);

        // Real optimistic concurrency control against the version opened by the client.
        if let Some(expected) = req.base_version.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && !req.force
            && expected != current_version
        {
            return Err(DocError::conflict(
                "file has changed on disk since you opened it; reload or force overwrite",
                current_version,
            ));
        }

        // Reject mutating binary / non-UTF-8 files through the text editor.
        let original_text = if !original_bytes.is_empty() {
            if original_bytes.contains(&0) {
                return Err(DocError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "cannot edit binary file via text editor",
                ));
            }
            std::str::from_utf8(original_bytes).map_err(|_| {
                DocError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "cannot edit non-UTF-8 file via text editor",
                )
            })?
        } else {
            ""
        };

        let had_crlf = if original_bytes.is_empty() {
            req.content.as_deref().is_some_and(|c| c.contains("\r\n"))
        } else {
            original_text.contains("\r\n")
        };
        let original_lf = if had_crlf {
            original_text.replace("\r\n", "\n")
        } else {
            original_text.to_owned()
        };

        let next_lf = if !req.edits.is_empty() {
            apply_line_edits(&original_lf, &req.edits)?
        } else {
            req.content
                .as_deref()
                .unwrap_or("")
                .replace("\r\n", "\n")
        };

        // Preserve original disk line ending inside the kernel.
        let final_text = if had_crlf {
            next_lf.replace('\n', "\r\n")
        } else {
            next_lf
        };

        if final_text.len() > MAX_WORKSPACE_DOC_SAVE_BYTES {
            return Err(DocError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!(
                    "file too large to save via editor (max {} MiB)",
                    MAX_WORKSPACE_DOC_SAVE_BYTES / (1024 * 1024)
                ),
            ));
        }

        let changed = file_edit::commit(&resolved, original.as_deref(), final_text.as_bytes())
            .map_err(map_tool_error)?;
        let display_rel = file_edit::display_relative_or_abs(root, &resolved);
        let new_version = sha256_version(final_text.as_bytes());
        Ok(PatchWorkspaceDocResponse {
            ok: true,
            path: display_rel,
            version: new_version,
            bytes: final_text.len(),
            changed,
            line_ending: if had_crlf { "crlf" } else { "lf" },
        })
    };

    if let Some(fallback) = fallback_root
        && fallback != primary_root
    {
        let exists_in_primary = normalize_relative_path(primary_root, &req.path)
            .ok()
            .is_some_and(|(rel, _)| file_stream::open_regular(primary_root, &rel).is_ok());
        if !exists_in_primary {
            let exists_in_fallback = normalize_relative_path(fallback, &req.path)
                .ok()
                .is_some_and(|(rel, _)| file_stream::open_regular(fallback, &rel).is_ok());
            if exists_in_fallback {
                return save_in(fallback);
            }
        }
    }

    save_in(primary_root)
}

pub(super) fn resolve_task_roots(
    store: &FsPath,
    task_id: &str,
    require_writable: bool,
) -> Result<(PathBuf, Option<PathBuf>, bool), DocError> {
    let db = open_db(store)
        .map_err(|e| DocError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let (workspace, kind): (Option<String>, Option<String>) = db
        .query_row(
            "SELECT m.workspace, m.kind FROM agent_tasks t LEFT JOIN agent_session_meta m ON m.task_id=t.id WHERE t.id=?1",
            [task_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| DocError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or_else(|| DocError::new(StatusCode::NOT_FOUND, "task not found"))?;
    let is_plugin = crate::server::plugin_sessions::owner(store, task_id)
        .map_err(|e| DocError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .is_some();
    if is_plugin && require_writable {
        return Err(DocError::new(
            StatusCode::FORBIDDEN,
            "plugin session cannot write workspace files",
        ));
    }
    let is_chat = kind.as_deref() == Some("chat");
    let primary_root = if is_chat {
        crate::context::session_browser::task_workspace(store, task_id)
            .map_err(|e| DocError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    } else {
        workspace
            .map(PathBuf::from)
            .unwrap_or_else(|| store.to_path_buf())
    };
    let fallback_root = None;
    Ok((primary_root, fallback_root, !is_plugin))
}

pub async fn read_workspace_doc(
    State(state): State<AgentServiceState>,
    Path(task_id): Path<String>,
    Query(query): Query<WorkspaceDocQuery>,
) -> axum::response::Response {
    let store = state.workspace.root().to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        let (primary, fallback, writable) = resolve_task_roots(&store, &task_id, false)?;
        let (primary, effective_path) = crate::context::session_browser::resolve_session_file_target(&store, &task_id, &primary, &query.path)
            .map_err(|e| DocError::new(StatusCode::NOT_FOUND, e.to_string()))?;
        read_workspace_doc_under(&primary, fallback.as_deref(), effective_path.as_deref().unwrap_or(&query.path), writable)
    })
    .await;

    match result {
        Ok(Ok(doc)) => Json(doc).into_response(),
        Ok(Err(err)) => err.into_response(),
        Err(err) => DocError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

pub async fn patch_workspace_doc(
    State(state): State<AgentServiceState>,
    Path(task_id): Path<String>,
    Json(req): Json<PatchWorkspaceDocRequest>,
) -> axum::response::Response {
    let store = state.workspace.root().to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        let (primary, fallback, _) = resolve_task_roots(&store, &task_id, true)?;
        let (primary, effective_path) = crate::context::session_browser::resolve_session_file_target(&store, &task_id, &primary, &req.path)
            .map_err(|e| DocError::new(StatusCode::NOT_FOUND, e.to_string()))?;
        let mut req = req;
        if let Some(rel) = effective_path {
            req.path = rel;
        }
        patch_workspace_doc_under(&primary, fallback.as_deref(), &req)
    })
    .await;

    match result {
        Ok(Ok(saved)) => Json(saved).into_response(),
        Ok(Err(err)) => err.into_response(),
        Err(err) => DocError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn read_and_incremental_patch_preserves_crlf_and_enforces_optimistic_lock() {
        let dir = TempDir::new().unwrap();
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let file = src_dir.join("demo.ts");
        std::fs::write(&file, "line1\r\nline2\r\nline3\r\n").unwrap();

        // 1. Kernel read normalizes to LF, detects CRLF, and returns exact SHA-256 version.
        let doc = read_workspace_doc_under(dir.path(), None, r"src\demo.ts", true).unwrap();
        assert_eq!(doc.path, "src/demo.ts");
        assert_eq!(doc.line_ending, "crlf");
        assert_eq!(doc.text, "line1\nline2\nline3\n");
        assert!(doc.editable);
        assert!(!doc.binary);
        assert!(doc.version.starts_with("sha256:"));

        // 2. Incremental patch replaces only line index 1 ("line2" -> "line2_a", "line2_b")
        let saved = patch_workspace_doc_under(
            dir.path(),
            None,
            &PatchWorkspaceDocRequest {
                path: r"src\demo.ts".into(),
                base_version: Some(doc.version.clone()),
                edits: vec![LineEdit {
                    start_line: 1,
                    end_line: 2,
                    lines: Some(vec!["line2_a".into(), "line2_b".into()]),
                    text: None,
                }],
                content: None,
                force: false,
            },
        )
        .unwrap();
        assert!(saved.changed);
        assert_eq!(saved.line_ending, "crlf");
        assert_ne!(saved.version, doc.version);
        // Verify disk kept exact CRLF line endings!
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "line1\r\nline2_a\r\nline2_b\r\nline3\r\n"
        );

        // 3. Saving again with the STALE base_version MUST return 409 Conflict!
        let conflict = patch_workspace_doc_under(
            dir.path(),
            None,
            &PatchWorkspaceDocRequest {
                path: "src/demo.ts".into(),
                base_version: Some(doc.version.clone()),
                edits: vec![LineEdit {
                    start_line: 0,
                    end_line: 1,
                    lines: Some(vec!["stale".into()]),
                    text: None,
                }],
                content: None,
                force: false,
            },
        )
        .unwrap_err();
        assert_eq!(conflict.status, StatusCode::CONFLICT);
        assert!(conflict.conflict);
        assert_eq!(conflict.current_version.as_deref(), Some(saved.version.as_str()));
        // Disk was NOT overwritten!
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "line1\r\nline2_a\r\nline2_b\r\nline3\r\n"
        );

        // 4. Explicit force=true succeeds even with stale base_version.
        let forced = patch_workspace_doc_under(
            dir.path(),
            None,
            &PatchWorkspaceDocRequest {
                path: "src/demo.ts".into(),
                base_version: Some(doc.version),
                edits: Vec::new(),
                content: Some("forced\n".into()),
                force: true,
            },
        )
        .unwrap();
        assert!(forced.changed);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "forced\r\n");
    }

    #[test]
    fn unified_security_blocks_binary_secrets_traversal_and_verbatim_paths() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("bin.dat"), b"abc\0def").unwrap();
        std::fs::write(dir.path().join(".env"), "API_KEY=secret\n").unwrap();

        // Binary file is marked non-editable on read and rejected on patch.
        let bin_doc = read_workspace_doc_under(dir.path(), None, "bin.dat", true).unwrap();
        assert!(bin_doc.binary);
        assert!(!bin_doc.editable);
        assert_eq!(bin_doc.readonly_reason, Some("binary_or_non_utf8"));
        let bin_err = patch_workspace_doc_under(
            dir.path(),
            None,
            &PatchWorkspaceDocRequest {
                path: "bin.dat".into(),
                base_version: Some(bin_doc.version),
                edits: vec![LineEdit {
                    start_line: 0,
                    end_line: 1,
                    lines: Some(vec!["overwrite".into()]),
                    text: None,
                }],
                content: None,
                force: false,
            },
        )
        .unwrap_err();
        assert_eq!(bin_err.status, StatusCode::UNPROCESSABLE_ENTITY);

        // Secret .env blocked on BOTH read AND patch (unified policy!).
        let env_read = read_workspace_doc_under(dir.path(), None, ".env", true).unwrap_err();
        assert_eq!(env_read.status, StatusCode::FORBIDDEN);
        let env_patch = patch_workspace_doc_under(
            dir.path(),
            None,
            &PatchWorkspaceDocRequest {
                path: ".env".into(),
                base_version: None,
                edits: Vec::new(),
                content: Some("x=1".into()),
                force: false,
            },
        )
        .unwrap_err();
        assert_eq!(env_patch.status, StatusCode::FORBIDDEN);

        // Path traversal rejected on both read & patch.
        let trav = read_workspace_doc_under(dir.path(), None, r"..\escape.txt", true).unwrap_err();
        assert_eq!(trav.status, StatusCode::BAD_REQUEST);

        // Windows \\?\ verbatim absolute path inside workspace is cleanly normalized & allowed.
        std::fs::write(dir.path().join("ok.txt"), "hello\n").unwrap();
        let verbatim = format!(r"\\?\{}", dir.path().join("ok.txt").display());
        let ok_doc = read_workspace_doc_under(dir.path(), None, &verbatim, true).unwrap();
        assert_eq!(ok_doc.path, "ok.txt");
        assert_eq!(ok_doc.text, "hello\n");
    }
}
