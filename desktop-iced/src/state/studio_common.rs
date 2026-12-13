//! Shared workspace-safe path normalization and bounded undo/redo helpers
//! reused across Excel, Word, PDF, and Markdown Studio states.

/// Validate and normalize a new studio relative path inside the workspace.
/// - Converts Windows `\` separators to POSIX `/`.
/// - Strips leading `./` (and optional outer `/` when `trim_outer_slashes` is set).
/// - Rejects empty paths, absolute paths, Windows drive prefixes (`:`), and `.`/`..` segments.
/// - Appends `default_ext` when the filename does not already end with one of `valid_exts`.
pub fn normalize_new_studio_relpath(
    raw: &str,
    valid_exts: &[&str],
    default_ext: &str,
    empty_err: &str,
    trim_outer_slashes: bool,
) -> Result<String, String> {
    let trimmed = raw.trim().replace('\\', "/");
    let stripped = if trim_outer_slashes {
        trimmed.trim_start_matches("./").trim_matches('/')
    } else {
        trimmed.trim_start_matches("./")
    };
    if stripped.is_empty() {
        return Err(empty_err.to_owned());
    }
    if stripped.starts_with('/') || stripped.contains(':') {
        return Err("请填写工作区内的相对路径，不能使用绝对路径或盘符".into());
    }
    if stripped
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err("路径不能包含 `..` 或空目录段".into());
    }
    let lower = stripped.to_ascii_lowercase();
    if valid_exts.iter().any(|ext| lower.ends_with(ext)) {
        Ok(stripped.to_owned())
    } else {
        Ok(format!("{stripped}{default_ext}"))
    }
}

/// Push a snapshot onto a bounded undo stack and clear redo history.
pub fn push_undo_snapshot<T>(
    undo_stack: &mut Vec<T>,
    redo_stack: &mut Vec<T>,
    snapshot: T,
    max_undo: usize,
) {
    undo_stack.push(snapshot);
    if undo_stack.len() > max_undo {
        undo_stack.remove(0);
    }
    redo_stack.clear();
}

/// Pop the previous snapshot from `undo_stack` and push `current` onto `redo_stack`.
pub fn pop_undo_snapshot<T>(
    undo_stack: &mut Vec<T>,
    redo_stack: &mut Vec<T>,
    current: T,
) -> Option<T> {
    let prev = undo_stack.pop()?;
    redo_stack.push(current);
    Some(prev)
}

/// Pop the next snapshot from `redo_stack` and push `current` onto `undo_stack`.
pub fn pop_redo_snapshot<T>(
    undo_stack: &mut Vec<T>,
    redo_stack: &mut Vec<T>,
    current: T,
) -> Option<T> {
    let next = redo_stack.pop()?;
    undo_stack.push(current);
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_relpath_normalizer_handles_windows_slashes_and_rejects_escapes() {
        assert_eq!(
            normalize_new_studio_relpath(r"reports\q1", &[".xlsx"], ".xlsx", "empty", false).unwrap(),
            "reports/q1.xlsx"
        );
        assert_eq!(
            normalize_new_studio_relpath("./docs/spec.DOCX", &[".docx"], ".docx", "empty", false).unwrap(),
            "docs/spec.DOCX"
        );
        assert!(normalize_new_studio_relpath(r"C:\evil\a.xlsx", &[".xlsx"], ".xlsx", "empty", false).is_err());
        assert!(normalize_new_studio_relpath("../escape.pdf", &[".pdf"], ".pdf", "empty", false).is_err());
        assert!(normalize_new_studio_relpath("/abs/path.md", &[".md"], ".md", "empty", false).is_err());
    }

    #[test]
    fn undo_redo_helpers_bound_history_and_roundtrip() {
        let mut undo = Vec::new();
        let mut redo = Vec::new();
        for i in 0..5 {
            push_undo_snapshot(&mut undo, &mut redo, i, 3);
        }
        assert_eq!(undo, vec![2, 3, 4]);
        let cur = pop_undo_snapshot(&mut undo, &mut redo, 99).unwrap();
        assert_eq!(cur, 4);
        assert_eq!(redo, vec![99]);
        let cur2 = pop_redo_snapshot(&mut undo, &mut redo, cur).unwrap();
        assert_eq!(cur2, 99);
        assert_eq!(undo, vec![2, 3, 4]);
    }
}
