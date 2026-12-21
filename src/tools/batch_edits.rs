//! Multi-file edits share the single-file edit locks and replacement semantics.
use crate::{
    tools::file_edit,
    tools::{TextEdit, Workspace},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs,
    path::{Path, PathBuf},
};

pub const NAME: &str = "apply_edits";
const MAX_FILES: usize = 32;
const MAX_BYTES_PER_FILE: usize = 2 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 24 * 1024 * 1024;

#[derive(Default, Deserialize)]
struct FileEdit {
    edits: Vec<TextEdit>,
    expected_code_hash: Option<String>,
    #[serde(default)]
    replace_all: bool,
}

#[cfg(windows)]
fn path_identity(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

#[cfg(not(windows))]
fn path_identity(path: &Path) -> PathBuf {
    path.to_path_buf()
}

fn resolve_paths(root: &Path, args: &Value) -> Result<Vec<PathBuf>> {
    let files = args["files"].as_array().context("files must be an array")?;
    ensure!(
        (1..=MAX_FILES).contains(&files.len()),
        "files must contain 1 to {MAX_FILES} entries"
    );
    files.iter().map(|file| {
        let path = file_edit::workspace_path(
            root,
            file["path"].as_str().context("edit path is required")?,
        )?;
        let rel = path.strip_prefix(root)?;
        ensure!(
            !rel.components().any(|c| c
                .as_os_str()
                .to_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(".git")
                    || s.eq_ignore_ascii_case(".codex-workspace-mcp"))),
            "cannot edit Git metadata or agent state"
        );
        Ok(path)
    }).collect()
}

fn unique_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    paths.iter().filter(|p| seen.insert(path_identity(p))).cloned().collect()
}

pub fn paths(root: &Path, args: &Value) -> Result<Vec<PathBuf>> {
    Ok(unique_paths(&resolve_paths(&root.canonicalize()?, args)?))
}

#[derive(Debug, Serialize)]
pub(crate) struct PreflightFailureItem {
    file_index: usize,
    path: String,
    edit_index: Option<usize>,
    error: String,
}

#[derive(Debug)]
pub(crate) struct PreflightFailure {
    pub failed_files: Vec<PreflightFailureItem>,
}

impl std::error::Error for PreflightFailure {}

impl fmt::Display for PreflightFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "batch preflight failed; no files changed: ")?;
        for (i, failure) in self.failed_files.iter().enumerate() {
            if i > 0 {
                write!(f, "\n")?;
            }
            write!(f, "file_index={}, path={}, edit_index={:?}: {}",
                failure.file_index, failure.path, failure.edit_index, failure.error)?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct EditGroup {
    request: FileEdit,
    // Original file index, path, and the range in the merged edit list.
    entries: Vec<(usize, String, std::ops::Range<usize>)>,
    merge_error: Option<anyhow::Error>,
}

impl EditGroup {
    fn push(&mut self, index: usize, file: &Value) {
        let start = self.request.edits.len();
        if let Err(error) = self.merge(file) {
            self.merge_error.get_or_insert(error);
        }
        self.entries.push((index, file["path"].as_str().unwrap().to_owned(), start..self.request.edits.len()));
    }

    fn merge(&mut self, file: &Value) -> Result<()> {
        let mut request: FileEdit = serde_json::from_value(file.clone()).context("invalid file edit")?;
        match (&self.request.expected_code_hash, request.expected_code_hash) {
            (Some(a), Some(b)) if a != &b => anyhow::bail!("conflicting expected_code_hash for {}", file["path"]),
            (None, Some(hash)) => self.request.expected_code_hash = Some(hash),
            _ => {}
        }
        if request.replace_all {
            for edit in &mut request.edits {
                edit.replace_all = true;
            }
        }
        self.request.edits.extend(request.edits);
        Ok(())
    }

    fn failures(&self, failed_edit: Option<usize>, error: &str) -> Vec<PreflightFailureItem> {
        self.entries.iter().map(|(file_index, path, edits)| PreflightFailureItem {
            file_index: *file_index,
            path: path.clone(),
            edit_index: failed_edit.filter(|i| edits.contains(i)).map(|i| i - edits.start),
            error: error.to_owned(),
        }).collect()
    }
}

fn edit_index(error: &anyhow::Error) -> Option<usize> {
    match error.downcast_ref::<crate::tools::ToolError>()? {
        crate::tools::ToolError::IndexedEdit { index, .. } => Some(*index),
        _ => None,
    }
}

struct Prepared {
    original: Vec<u8>,
    updated: Vec<u8>,
}
fn prepare(path: &Path, request: &FileEdit) -> Result<Prepared> {
    ensure!(
        (1..=128).contains(&request.edits.len()),
        "each file requires 1 to 128 edits"
    );
    let size = request
        .edits
        .iter()
        .map(|e| e.old_text.len().saturating_add(e.new_text.len()))
        .fold(0usize, usize::saturating_add);
    ensure!(size <= MAX_BYTES_PER_FILE, "edit text exceeds 2 MiB");
    let meta = fs::metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() <= MAX_BYTES_PER_FILE as u64,
        "requires an existing regular UTF-8 file of at most 2 MiB"
    );
    let original = fs::read(path)?;
    ensure!(original.len() <= MAX_BYTES_PER_FILE, "file exceeds 2 MiB");
    file_edit::check_hash(Some(&original), request.expected_code_hash.as_deref())?;
    let updated = file_edit::text_edits_for_path(
        Some(path),
        std::str::from_utf8(&original)?,
        &request.edits,
        request.replace_all,
    )?
    .0
    .into_bytes();
    ensure!(
        updated.len() <= MAX_BYTES_PER_FILE,
        "updated file exceeds 2 MiB"
    );
    Ok(Prepared { original, updated })
}

fn publish(
    targets: &[PathBuf],
    prepared: &[Result<Prepared>],
    atomic: bool,
) -> Result<Vec<Result<bool>>> {
    let mut outcomes = Vec::with_capacity(targets.len());
    let mut committed: Vec<usize> = Vec::new();
    for (i, (path, edit)) in targets.iter().zip(prepared).enumerate() {
        let result = match edit {
            Ok(edit) => {
                file_edit::commit(path, Some(&edit.original), &edit.updated).map_err(Into::into)
            }
            Err(error) => Err(anyhow::anyhow!("{error:#}")),
        };
        match result {
            Ok(true) => committed.push(i),
            Err(error) if atomic => {
                let mut rollback_failures = Vec::new();
                for i in committed.into_iter().rev() {
                    let edit = prepared[i].as_ref().unwrap();
                    if let Err(rollback) =
                        file_edit::commit(&targets[i], Some(&edit.updated), &edit.original)
                    {
                        rollback_failures.push(format!("{}: {rollback}", targets[i].display()));
                    }
                }
                if !rollback_failures.is_empty() {
                    anyhow::bail!(
                        "batch write failed: {error}; rollback incomplete: {}",
                        rollback_failures.join("; ")
                    );
                }
                return Err(error).with_context(|| {
                    format!(
                        "batch write failed at {}; restored prior files",
                        path.display()
                    )
                });
            }
            _ => {}
        }
        outcomes.push(result);
    }
    Ok(outcomes)
}

pub fn apply(workspace: &Workspace, args: &Value) -> Result<Value> {
    let root = workspace.root().canonicalize()?;
    let resolved = resolve_paths(&root, args)?;
    let targets = unique_paths(&resolved);
    let atomic = args["atomic"].as_bool().unwrap_or(false);
    let files = args["files"].as_array().unwrap();
    let mut lock_paths = targets.clone();
    lock_paths.sort_by_key(|path| path_identity(path));
    let locks = lock_paths
        .iter()
        .map(|p| file_edit::file_lock(p))
        .collect::<Vec<_>>();
    let guards = locks
        .iter()
        .map(|l| l.lock().unwrap_or_else(|e| e.into_inner()))
        .collect::<Vec<_>>();
    ensure!(
        resolved == resolve_paths(&root, args)?,
        "batch file location changed while waiting for locks"
    );
    let index_by_path: BTreeMap<_, _> = targets.iter().enumerate()
        .map(|(slot, path)| (path_identity(path), slot)).collect();
    let mut groups: Vec<EditGroup> = targets.iter().map(|_| EditGroup::default()).collect();
    for (index, (path, file)) in resolved.iter().zip(files).enumerate() {
        groups[index_by_path[&path_identity(path)]].push(index, file);
    }
    let mut used = 0usize;
    let mut prepared = Vec::with_capacity(groups.len());
    for (path, group) in targets.iter().zip(&mut groups) {
        let edit = match group.merge_error.take() {
            Some(error) => Err(error),
            None => prepare(path, &group.request),
        }.and_then(|edit| {
            let next = used + edit.original.len() + edit.updated.len();
            ensure!(next <= MAX_TOTAL_BYTES, "batch exceeds 24 MiB combined content budget");
            used = next;
            Ok(edit)
        });
        prepared.push(edit);
    }
    if atomic {
        let mut failed_files = Vec::new();
        for ((path, group), edit) in targets.iter().zip(&groups).zip(&prepared) {
            match edit {
                Err(error) => failed_files.extend(group.failures(edit_index(error), &format!("{error:#}"))),
                Ok(edit) => {
                    let checked = file_edit::snapshot(path).and_then(|snapshot| {
                        if snapshot.as_deref() == Some(&edit.original) {
                            Ok(())
                        } else {
                            Err(crate::tools::ToolError::WriteConflict("file changed during batch preflight".into()))
                        }
                    });
                    if let Err(error) = checked {
                        failed_files.extend(group.failures(None, &error.to_string()));
                    }
                }
            }
        }
        if !failed_files.is_empty() {
            failed_files.sort_by_key(|item| item.file_index);
            return Err(PreflightFailure { failed_files }.into());
        }
    }
    let outcomes = publish(&targets, &prepared, atomic)?;
    drop(guards);
    let mut files = Vec::new();
    let mut changed = 0;
    let mut failed = 0;
    let mut failed_files = Vec::new();
    for (((path, group), edit), outcome) in targets.into_iter().zip(groups).zip(prepared).zip(outcomes) {
        let rel = file_edit::display_relative_or_abs(&root, &path);
        match outcome {
            Ok(wrote) => {
                let Prepared { original, updated } = edit.unwrap();
                changed += usize::from(wrote);
                let index = crate::tools::refresh_written_index_with_text(
                    &root, &path, wrote, Some(&original), std::str::from_utf8(&updated).ok(),
                );
                files.push(json!({"path":rel,"changed":wrote,"bytes_written":if wrote {updated.len()} else {0},"code_hash":crate::index::symbol_description::content_hash(&updated),"index_refresh":index}));
            }
            Err(error) => {
                failed += 1;
                let failures = group.failures(edit.as_ref().err().and_then(edit_index), &format!("{error:#}"));
                let site = failures.iter().find(|site| site.edit_index.is_some()).unwrap_or(&failures[0]);
                files.push(json!({"file_index":site.file_index,"path":rel,"edit_index":site.edit_index,"changed":false,"error":site.error}));
                failed_files.extend(failures);
            }
        }
    }
    failed_files.sort_by_key(|item| item.file_index);
    Ok(json!({"atomic":atomic,"changed":changed,"failed":failed,"files":files,"failed_files":failed_files}))
}

pub fn definitions() -> Vec<Value> {
    vec![
        json!({"name":NAME,"description":"Apply text edits across files. By default each file is atomic and successful files are kept. Use failed_files to retry unsuccessful files. Set atomic=true for cross-file all-or-nothing edits.","inputSchema":{"type":"object","required":["files"],"properties":{
        "atomic":{"type":"boolean","default":false,"description":"Default false: commit each file independently and report failed_files. Set true only when all files must succeed together."},"files":{"type":"array","minItems":1,"maxItems":MAX_FILES,"items":{
            "type":"object","required":["path","edits"],"properties":{"path":{"type":"string"},"expected_code_hash":{"type":"string"},"replace_all":{"type":"boolean","default":false,"description":"Replace all occurrences of every edit's old_text in this file"},"edits":{"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","required":["old_text","new_text"],"properties":{"old_text":{"type":"string"},"new_text":{"type":"string"},"line_hint":{"type":"integer","minimum":1,"description":"Disambiguate nearby old_text matches using a 1-based start line"},"replace_all":{"type":"boolean","default":false}}}}}}}}}}),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (PathBuf, Workspace) {
        let root =
            std::env::temp_dir().join(format!("batch-{}", crate::server::agent_service::uuid_like()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "old A\r\n").unwrap();
        fs::write(root.join("b.txt"), "old B\n").unwrap();
        let workspace = Workspace::new(&root).unwrap();
        (root, workspace)
    }

    #[test]
    fn syntax_guard_reports_after_atomic_publication_without_counting_as_failed_write() {
        let (root, work) = fixture();
        fs::write(root.join("a.cpp"), "int x = 1;\n").unwrap();
        fs::write(root.join("b.json"), "{\"a\":1}\n").unwrap();
        let value = apply(&work, &json!({"atomic":true,"files":[
            {"path":"a.cpp","edits":[{"old_text":"1;","new_text":"1"}]},
            {"path":"b.json","edits":[{"old_text":"1}","new_text":"1,}"}]}
        ]})).unwrap();
        assert_eq!(value["changed"], 2);
        assert_eq!(value["failed"], 0);
        for file in value["files"].as_array().unwrap() {
            assert_eq!(file["index_refresh"]["status"], "syntax_error", "{file}");
        }
        assert_eq!(value["files"][0]["index_refresh"]["new_errors_only"], true);
        assert_eq!(fs::read_to_string(root.join("a.cpp")).unwrap(), "int x = 1\n");
        assert_eq!(fs::read_to_string(root.join("b.json")).unwrap(), "{\"a\":1,}\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn default_non_atomic_commits_valid_files_and_reports_only_failed_file() {
        let (root, work) = fixture();
        let args = json!({"files":[{"path":"a.txt","edits":[{"old_text":"old A","new_text":"new A"}]},{"path":"b.txt","edits":[{"old_text":"missing","new_text":"new B"}]}]});
        let value = apply(&work, &args).unwrap();
        assert_eq!(value["atomic"], false);
        assert_eq!(value["changed"], 1);
        assert_eq!(value["failed"], 1);
        assert_eq!(value["failed_files"].as_array().unwrap().len(), 1);
        assert_eq!(value["failed_files"][0]["file_index"], 1);
        assert_eq!(value["failed_files"][0]["path"], "b.txt");
        assert_eq!(value["failed_files"][0]["edit_index"], 0);
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"new A\r\n");
        assert_eq!(fs::read(root.join("b.txt")).unwrap(), b"old B\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_atomic_true_writes_nothing_and_collects_all_preflight_failures() {
        let (root, work) = fixture();
        fs::write(root.join("c.txt"), "old C\n").unwrap();
        let args = json!({"atomic":true,"files":[
            {"path":"a.txt","edits":[{"old_text":"old A","new_text":"new A"}]},
            {"path":"b.txt","edits":[{"old_text":"old B\nmissing B","new_text":"new B"}]},
            {"path":"c.txt","edits":[{"old_text":"old C","new_text":"new C"},
                                     {"old_text":"new C\nmissing C","new_text":"unexpected"}]}
        ]});
        let error = apply(&work, &args).unwrap_err();
        let failures = &error.downcast_ref::<PreflightFailure>().unwrap().failed_files;
        assert_eq!(failures.len(), 2);
        assert_eq!((failures[0].file_index, failures[0].path.as_str(), failures[0].edit_index), (1, "b.txt", Some(0)));
        assert_eq!((failures[1].file_index, failures[1].path.as_str(), failures[1].edit_index), (2, "c.txt", Some(1)));
        let message = error.to_string();
        assert!(message.starts_with("batch preflight failed; no files changed"));
        assert_eq!(message.matches("The closest lines").count(), 2, "{message}");
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"old A\r\n");
        assert_eq!(fs::read(root.join("b.txt")).unwrap(), b"old B\n");
        assert_eq!(fs::read(root.join("c.txt")).unwrap(), b"old C\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn single_file_remains_atomic_when_second_edit_in_same_file_fails() {
        let (root, work) = fixture();
        let args = json!({"files":[{"path":"a.txt","edits":[
            {"old_text":"old A","new_text":"new A"}, {"old_text":"missing","new_text":"never"}
        ]}]});
        let value = apply(&work, &args).unwrap();
        assert_eq!(value["changed"], 0);
        assert_eq!(value["failed"], 1);
        assert_eq!(value["failed_files"][0]["edit_index"], 1);
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"old A\r\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_duplicate_entries_keep_original_indices_and_retry_together() {
        let (root, work) = fixture();
        let mut args = json!({"files":[
            {"path":"a.txt","edits":[{"old_text":"old A","new_text":"new A"}]},
            {"path":"b.txt","edits":[{"old_text":"old B","new_text":"new B"}]},
            {"path":"./a.txt","edits":[{"old_text":"missing","new_text":"final A"}]}
        ]});
        let value = apply(&work, &args).unwrap();
        assert_eq!(value["changed"], 1);
        assert_eq!(value["failed"], 1);
        let failures = value["failed_files"].as_array().unwrap();
        assert_eq!(failures.len(), 2);
        assert_eq!(failures[0]["file_index"], 0);
        assert!(failures[0]["edit_index"].is_null());
        assert_eq!(failures[1]["file_index"], 2);
        assert_eq!(failures[1]["edit_index"], 0);
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"old A\r\n");
        assert_eq!(fs::read(root.join("b.txt")).unwrap(), b"new B\n");
        args["files"][2]["edits"][0]["old_text"] = json!("new A");
        let retry: Vec<_> = failures.iter().map(|item| {
            args["files"][item["file_index"].as_u64().unwrap() as usize].clone()
        }).collect();
        assert_eq!(apply(&work, &json!({"files":retry})).unwrap()["changed"], 1);
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"final A\r\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn publication_failure_rolls_back_prior_file_without_overwriting_external_change() {
        let (root, _) = fixture();
        let paths = vec![root.join("a.txt"), root.join("b.txt")];
        let prepared = vec![
            Ok(Prepared {
                original: b"old A\r\n".to_vec(),
                updated: b"new A\r\n".to_vec(),
            }),
            Ok(Prepared {
                original: b"old B\n".to_vec(),
                updated: b"new B\n".to_vec(),
            }),
        ];
        fs::write(&paths[1], "external").unwrap();
        let err = publish(&paths, &prepared, true).unwrap_err().to_string();
        assert!(err.contains("restored prior files"), "{err}");
        assert_eq!(fs::read(&paths[0]).unwrap(), b"old A\r\n");
        assert_eq!(fs::read(&paths[1]).unwrap(), b"external");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn duplicate_file_entries_merge_sequentially_in_order() {
        let (root, work) = fixture();
        fs::write(root.join("a.txt"), "line 1\nline 2\nline 3\n").unwrap();
        let args = json!({
            "files": [
                {"path": "a.txt", "edits": [{"old_text": "line 1\nline 2", "new_text": "LINE 1\nline 2"}]},
                {"path": "b.txt", "edits": [{"old_text": "old B", "new_text": "new B"}]},
                {"path": "a.txt", "edits": [{"old_text": "line 2\nline 3", "new_text": "LINE 2\nLINE 3"}]}
            ]
        });
        let value = apply(&work, &args).unwrap();
        assert_eq!(value["changed"], 2);
        assert_eq!(value["failed"], 0);
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "LINE 1\nLINE 2\nLINE 3\n");
        assert_eq!(fs::read_to_string(root.join("b.txt")).unwrap(), "new B\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn file_level_replace_all_updates_every_match() {
        let (root, work) = fixture();
        fs::write(root.join("a.txt"), "dup\nmid\ndup\n").unwrap();
        let args = json!({
            "files": [
                {"path": "a.txt", "replace_all": true, "edits": [{"old_text": "dup", "new_text": "DUP"}]}
            ]
        });
        let value = apply(&work, &args).unwrap();
        assert_eq!(value["changed"], 1);
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "DUP\nmid\nDUP\n");
        fs::remove_dir_all(root).unwrap();
    }
}
