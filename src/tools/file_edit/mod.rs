//! UTF-8 edits with preconditions and byte-preserving replacements.
use crate::tools::{Result, ToolError};
use std::{
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

mod fuzzy_match;
pub mod hashline;
mod token_match;
#[cfg(test)]
mod tests;

pub use fuzzy_match::{text_edits_for_path, text_edits_with_ranges_replace_all};
pub use hashline::{format_hashed_line, line_hash, resolve_hash_anchor};
#[cfg(test)]
#[allow(unused_imports)]
use fuzzy_match::*;

static WRITES: OnceLock<Mutex<std::collections::HashMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();

pub fn file_lock(path: &Path) -> Arc<Mutex<()>> {
    #[cfg(windows)]
    let key = PathBuf::from(path.to_string_lossy().to_lowercase());
    #[cfg(not(windows))]
    let key = path.to_path_buf();
    let mut locks = WRITES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) { return lock; }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(key, Arc::downgrade(&lock));
    lock
}
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Strip Windows extended-length verbatim prefixes (`\\?\C:\...`, `\\?\UNC\...`,
/// or forward-slash `//?/C:/...`) for clean display, JSON output, and OS shell
/// boundaries. No-op on Linux and macOS.
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    crate::platform::strip_verbatim_prefix(path)
}

/// Format an absolute or OS path cleanly without Windows `\\?\` verbatim prefixes.
pub fn display_path(path: &Path) -> String {
    crate::platform::display_path(path)
}

/// Format a path relative to `root` using POSIX `/` separators on every OS
/// (Windows, Linux, macOS). Paths outside `root` return a clean OS path without
/// `\\?\` verbatim prefixes.
pub fn display_relative_or_abs(root: &Path, path: &Path) -> String {
    if let Ok(relative) = path.strip_prefix(root) {
        if relative.as_os_str().is_empty() {
            return ".".to_string();
        }
        return relative.to_string_lossy().replace('\\', "/");
    }
    let clean_root = strip_verbatim_prefix(root);
    let clean_path = strip_verbatim_prefix(path);
    if let Ok(relative) = clean_path.strip_prefix(&clean_root) {
        if relative.as_os_str().is_empty() {
            return ".".to_string();
        }
        return relative.to_string_lossy().replace('\\', "/");
    }
    clean_path.to_string_lossy().into_owned()
}

pub fn workspace_path(root: &Path, raw: &str) -> Result<PathBuf> {
    let root = root.canonicalize()?;
    #[cfg(windows)]
    let normalized_raw = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(raw)
        .replace('/', "\\");
    #[cfg(not(windows))]
    let normalized_raw = raw;
    let input = Path::new(&normalized_raw);
    if !input.is_absolute()
        && input
            .components()
            .any(|part| matches!(part, Component::Prefix(_) | Component::RootDir))
    {
        return Err(ToolError::AbsolutePath(raw.into()));
    }
    let candidate = if input.is_absolute() {
        input.to_path_buf()
    } else {
        let mut joined = root.clone();
        for part in input.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => return Err(ToolError::ParentTraversal(raw.into())),
                other => joined.push(other.as_os_str()),
            }
        }
        joined
    };
    if candidate
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(ToolError::ParentTraversal(raw.into()));
    }
    let mut ancestor = candidate.as_path();
    while !ancestor.exists() {
        // A dangling symlink must not be treated as a new regular destination.
        if fs::symlink_metadata(ancestor).is_ok() {
            return Err(ToolError::WriteConflict(
                "dangling link in destination".into(),
            ));
        }
        ancestor = ancestor
            .parent()
            .ok_or_else(|| ToolError::OutsideWorkspace(raw.into()))?;
    }
    let resolved = ancestor.canonicalize()?;
    if !resolved.starts_with(&root) {
        return Err(ToolError::OutsideWorkspace(raw.into()));
    }
    let suffix = candidate
        .strip_prefix(ancestor)
        .map_err(|_| ToolError::OutsideWorkspace(raw.into()))?;
    // Push suffix components individually so Windows `\\?\` verbatim paths
    // never contain `/` separators and never get a trailing separator on files.
    let mut path = resolved;
    for part in suffix.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => return Err(ToolError::ParentTraversal(raw.into())),
            other => path.push(other.as_os_str()),
        }
    }
    crate::context::database::check_source_access(&path)?;
    Ok(path)
}

pub fn snapshot(path: &Path) -> Result<Option<Vec<u8>>> {
    crate::context::database::check_source_access(path)?;
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn check_hash(original: Option<&[u8]>, expected: Option<&str>) -> Result<()> {
    if let Some(expected) = expected {
        let actual = original.map(crate::index::symbol_description::content_hash);
        if actual.as_deref() != Some(expected) {
            return Err(ToolError::WriteConflict(format!(
                "expected_code_hash={expected}, current_code_hash={}; retrieve current source before retrying",
                actual.as_deref().unwrap_or("missing")
            )));
        }
    }
    Ok(())
}

pub fn commit(path: &Path, original: Option<&[u8]>, content: &[u8]) -> Result<bool> {
    if original != Some(content) {
        crate::server::agent_service::project_review::check_unreviewed_write(path)
            .map_err(|e| ToolError::WriteConflict(e.to_string()))?;
    }
    commit_reviewed(path, original, content)
}

pub(crate) fn commit_reviewed(path: &Path, original: Option<&[u8]>, content: &[u8]) -> Result<bool> {
    if snapshot(path)?.as_deref() != original {
        return Err(ToolError::WriteConflict(
            "file changed since it was read; no edit was applied".into(),
        ));
    }
    if original == Some(content) {
        return Ok(false);
    }
    if path.file_name().is_none() {
        return Err(ToolError::NotFile(path.display().to_string()));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_file_name(format!(
        ".agent-write-{}-{stamp}-{}.tmp",
        std::process::id(),
        TEMP_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let mut created = false;
    let outcome = (|| -> Result<()> {
        let permissions = fs::metadata(path).ok().map(|meta| meta.permissions());
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        created = true;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        if let Some(permissions) = permissions {
            fs::set_permissions(&tmp, permissions)?;
        }
        // The per-file write lock covers direct MCP and Agent writes. Also
        // reject external changes observed before replacing the destination.
        if snapshot(path)?.as_deref() != original {
            return Err(ToolError::WriteConflict(
                "file changed before commit; no edit was applied".into(),
            ));
        }
        if original.is_none() {
            // Publishing a new file must not overwrite an external creator.
            publish_new(&tmp, path).map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    ToolError::WriteConflict(
                        "destination was created before commit; no edit was applied".into(),
                    )
                } else {
                    error.into()
                }
            })?;
        } else {
            rename_with_retry(&tmp, path)?;
        }
        Ok(())
    })();
    if outcome.is_err() && created {
        #[cfg(windows)]
        if let Ok(meta) = fs::metadata(&tmp) {
            let mut permissions = meta.permissions();
            permissions.set_readonly(false);
            let _ = fs::set_permissions(&tmp, permissions);
        }
        let _ = fs::remove_file(&tmp);
    }
    outcome?;
    crate::index::source_read::invalidate(path);
    Ok(true)
}

/// Rename with a short backoff for Windows file locks, preserving `fs::rename` semantics.
pub(crate) fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        retry_rename(|| fs::rename(from, to), is_transient_rename_error, std::thread::sleep)
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to)
    }
}

#[cfg(windows)]
fn is_transient_rename_error(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
    };

    matches!(error.kind(), ErrorKind::PermissionDenied | ErrorKind::ResourceBusy)
        || matches!(
            error.raw_os_error().map(|code| code as u32),
            Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
        )
}

#[cfg(any(windows, test))]
fn retry_rename(
    mut attempt: impl FnMut() -> std::io::Result<()>,
    is_transient: impl Fn(&std::io::Error) -> bool,
    mut sleep: impl FnMut(std::time::Duration),
) -> std::io::Result<()> {
    let mut delay_ms = 20;
    for _ in 0..7 {
        match attempt() {
            Err(error) if is_transient(&error) => {
                sleep(std::time::Duration::from_millis(delay_ms));
                delay_ms = (delay_ms * 2).min(200);
            }
            result => return result,
        }
    }
    attempt()
}

#[cfg(windows)]
fn publish_new(tmp: &Path, path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let from = tmp
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let to = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    // No REPLACE_EXISTING flag: an external creator must cause a conflict.
    retry_rename(
        || {
            if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 8) } == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        },
        is_transient_rename_error,
        std::thread::sleep,
    )
}
#[cfg(not(windows))]
fn publish_new(tmp: &Path, path: &Path) -> std::io::Result<()> {
    fs::hard_link(tmp, path)?;
    if let Err(error) = fs::remove_file(tmp) {
        tracing::warn!(%error,"new file saved; temporary hard link could not be removed");
    }
    Ok(())
}

pub(super) fn newline(source: &str) -> &'static str {
    match source.find('\n') {
        Some(index) if index > 0 && source.as_bytes()[index - 1] == b'\r' => "\r\n",
        _ => "\n",
    }
}
pub(super) fn normalize(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}
pub(super) fn line_range_span_and_body(
    source: &str,
    start: usize,
    end: usize,
    replacement: &str,
    expected: Option<&str>,
) -> Result<(usize, usize, String)> {
    let spans = source
        .split_inclusive('\n')
        .scan(0, |offset, line| {
            let begin = *offset;
            *offset += line.len();
            Some((begin, *offset))
        })
        .collect::<Vec<_>>();
    let pure_insert = start >= 1 && end == start - 1 && end <= spans.len();
    if !pure_insert && (start == 0 || end < start || end > spans.len()) {
        return Err(ToolError::InvalidLineRange { start, end });
    }
    let (begin, finish) = if pure_insert {
        let offset = if start <= spans.len() {
            spans[start - 1].0
        } else {
            source.len()
        };
        (offset, offset)
    } else {
        (spans[start - 1].0, spans[end - 1].1)
    };
    let selected = &source[begin..finish];
    let selected_text = normalize(selected);
    if let Some(expected) = expected {
        let expected = normalize(expected);
        let expected_trimmed = expected.strip_suffix('\n').unwrap_or(&expected);
        let selected_trimmed = selected_text.strip_suffix('\n').unwrap_or(&selected_text);
        if expected_trimmed != selected_trimmed {
            let detail = expected_mismatch_detail(source, start, end, expected_trimmed);
            return Err(ToolError::ExpectedTextMismatch(detail));
        }
    }
    let ending = newline(if selected.contains('\n') {
        selected
    } else {
        source
    });
    let mut inserted = normalize(replacement).replace('\n', ending);
    if pure_insert {
        if !inserted.is_empty() {
            if begin == source.len()
                && !source.is_empty()
                && !source.ends_with('\n')
                && !inserted.starts_with('\n')
                && !inserted.starts_with("\r\n")
            {
                inserted.insert_str(0, ending);
            }
            if !inserted.ends_with('\n') && (finish < source.len() || source.ends_with('\n')) {
                inserted.push_str(ending);
            }
        }
    } else if !inserted.is_empty()
        && !inserted.ends_with('\n')
        && (finish < source.len() || selected.ends_with('\n'))
    {
        inserted.push_str(ending);
    }
    Ok((begin, finish, inserted))
}

pub fn line_replacement(
    source: &str,
    start: usize,
    end: usize,
    replacement: &str,
    expected: Option<&str>,
) -> Result<String> {
    let (begin, finish, inserted) =
        line_range_span_and_body(source, start, end, replacement, expected)?;
    let mut output = String::with_capacity(source.len() + inserted.len());
    output.push_str(&source[..begin]);
    output.push_str(&inserted);
    output.push_str(&source[finish..]);
    Ok(output)
}

/// Explain a `replace_range` `expected_old_text` mismatch with the actual lines
/// currently at `start..=end` and (when found) the exact shifted line range.
fn expected_mismatch_detail(
    source: &str,
    start: usize,
    end: usize,
    expected_trimmed: &str,
) -> String {
    let normalized = normalize(source);
    let source_lines: Vec<&str> = normalized
        .split_inclusive('\n')
        .map(|line| line.strip_suffix('\n').unwrap_or(line))
        .collect();
    let expected_lines: Vec<&str> = if expected_trimmed.is_empty() {
        vec![""]
    } else {
        expected_trimmed.split('\n').collect()
    };
    let mut matches = Vec::new();
    let window = expected_lines.len();
    if window > 0 && window <= source_lines.len() {
        for idx in 0..=source_lines.len() - window {
            if source_lines[idx..idx + window] == expected_lines[..] {
                matches.push((idx + 1, idx + window));
            }
        }
    }
    let mut out = format!(" ({start}-{end})");
    if matches.len() == 1 {
        let (hit_start, hit_end) = matches[0];
        out.push_str(&format!(
            "; exact expected_old_text is now at lines {hit_start}-{hit_end}"
        ));
    } else if matches.len() > 1 {
        let &(hit_start, hit_end) = matches
            .iter()
            .min_by_key(|(hit_start, _)| hit_start.abs_diff(start))
            .unwrap();
        out.push_str(&format!(
            "; nearest exact match is at lines {hit_start}-{hit_end} ({} matches total)",
            matches.len()
        ));
    }
    if end < start {
        out.push_str(&format!(
            ". Requested range is an empty insertion before line {start} (expected_old_text must be omitted or empty)."
        ));
        return out;
    }
    out.push_str(". Actual lines at requested range:\n");
    let max_lines = 12usize;
    let preview_end = end.min(start + max_lines - 1).min(source_lines.len());
    let mut chars = 0usize;
    for line_no in start..=preview_end {
        let line = source_lines[line_no - 1];
        let rendered = format!("{line_no}|{line}");
        if chars + rendered.len() > 800 && line_no > start {
            out.push_str("…\n");
            break;
        }
        chars += rendered.len() + 1;
        out.push_str(&rendered);
        out.push('\n');
    }
    if preview_end < end {
        out.push_str(&format!("… ({} more lines in selected range)\n", end - preview_end));
    }
    out.trim_end_matches('\n').to_owned()
}

/// Render compact, line-numbered context around changed regions in the updated file.
/// Ranges are 1-based inclusive line ranges and overlapping context windows merge.
pub fn preview_for_line_ranges(content: &str, ranges: &[(usize, usize)]) -> String {
    if ranges.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return String::new();
    }
    let mut windows = ranges
        .iter()
        .map(|&(start, end)| {
            let clamped = start.max(1).min(lines.len());
            let start = clamped.saturating_sub(5).max(1);
            let end = end.max(clamped).saturating_add(5).min(lines.len());
            (start, end)
        })
        .collect::<Vec<_>>();
    windows.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in windows {
        if let Some((_, previous_end)) = merged.last_mut() {
            if start <= *previous_end + 1 {
                *previous_end = (*previous_end).max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    let mut output = String::new();
    for (window_index, (start, end)) in merged.into_iter().enumerate() {
        if window_index > 0 {
            output.push_str("\n…\n");
        }
        for line_number in start..=end {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&format!("L{line_number}|{}", lines[line_number - 1]));
            if output.chars().count() >= 4000 {
                output = output.chars().take(3999).collect();
                output.push('…');
                return output;
            }
        }
    }
    output
}

pub(super) fn line_number_at(content: &str, byte_offset: usize) -> usize {
    content.as_bytes()[..byte_offset.min(content.len())]
        .iter()
        .copied()
        .filter(|&byte| byte == b'\n')
        .count()
        + 1
}

/// Convert byte spans in the updated file into line ranges for `preview_for_line_ranges`.
pub fn preview_for_byte_ranges(content: &str, ranges: &[(usize, usize)]) -> String {
    let line_ranges = ranges
        .iter()
        .map(|&(start, end)| {
            let first = line_number_at(content, start);
            let last = line_number_at(content, end.saturating_sub(1).max(start));
            (first, last.max(first))
        })
        .collect::<Vec<_>>();
    preview_for_line_ranges(content, &line_ranges)
}

/// The file's lines from `first` (0-based), numbered as the file numbers them.
fn numbered(lines: &[&str], first: usize, count: usize) -> String {
    lines.iter().enumerate().skip(first).take(count).map(|(i, line)| {
        let mut text: String = line.chars().take(200).collect();
        if line.chars().count() > 200 {
            text.push('…');
        }
        format!("{}|{}", i + 1, text)
    }).collect::<Vec<_>>().join("\n")
}

/// Where a missing old_text most nearly is: the start line that most of its
/// lines agree on, ignoring indentation; for a single line with a small
/// difference, the line sharing the most words with it. None when nothing
/// in the file resembles it.
/// Convert a 1-based inclusive line range into byte offsets `(start_byte, end_byte)` in `source`.
pub(super) fn line_range_bytes(source: &str, start_line: usize, end_line: usize) -> Option<(usize, usize)> {
    if start_line == 0 || end_line < start_line {
        return None;
    }
    let spans: Vec<(usize, usize)> = source
        .split_inclusive('\n')
        .scan(0usize, |offset, line| {
            let begin = *offset;
            *offset += line.len();
            Some((begin, *offset))
        })
        .collect();
    if end_line > spans.len() {
        return None;
    }
    Some((spans[start_line - 1].0, spans[end_line - 1].1))
}

pub(super) fn closest_lines_with_start(source: &str, old_text: &str) -> Option<(usize, String)> {
    let lines: Vec<&str> = source.lines().collect();
    let old: Vec<&str> = old_text.lines().collect();
    let mut at = std::collections::HashMap::<&str, Vec<usize>>::new();
    for (i, line) in lines.iter().enumerate() {
        at.entry(line.trim()).or_default().push(i);
    }
    let mut votes = std::collections::HashMap::<usize, usize>::new();
    for (j, line) in old.iter().enumerate() {
        if line.trim().len() < 4 {
            continue;
        }
        for &i in at.get(line.trim()).into_iter().flatten() {
            if i >= j {
                *votes.entry(i - j).or_default() += 1;
            }
        }
    }
    let words = |text: &str| -> std::collections::HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).map(str::to_owned).collect()
    };
    let start = votes.into_iter().max_by_key(|&(start, n)| (n, std::cmp::Reverse(start))).map(|(start, _)| start).or_else(|| {
        let (j, longest) = old.iter().enumerate().max_by_key(|(_, line)| line.trim().len())?;
        let wanted = words(longest);
        let (best, shared) = lines.iter().enumerate().map(|(i, line)| (i, words(line).intersection(&wanted).count()))
            .max_by_key(|&(i, n)| (n, std::cmp::Reverse(i)))?;
        (shared >= 2).then(|| best.saturating_sub(j))
    })?;
    let first = start.saturating_sub(1);
    let count = (old.len() + 2).min(30);
    Some((
        start + 1,
        format!("lines in the file now are {}-{}:\n{}", first + 1, (first + count).min(lines.len()), numbered(&lines, first, count)),
    ))
}

#[cfg(test)]
pub(super) fn closest_lines(source: &str, old_text: &str) -> Option<String> {
    closest_lines_with_start(source, old_text).map(|(_, msg)| msg)
}

pub(super) fn select_anchor(source: &str, anchor: &str, hint: Option<usize>) -> std::result::Result<usize, String> {
    let (mut from, mut previous, mut line) = (0, 0, 1usize);
    let stride = anchor.chars().next().unwrap().len_utf8();
    let mut best = (usize::MAX, 0);
    let mut second = usize::MAX;
    let mut lines = Vec::new();
    let mut count = 0;
    while let Some(found) = source[from..].find(anchor) {
        let at = from + found;
        from = at + stride; // Count overlapping occurrences, too.
        line += source.as_bytes()[previous..at].iter().filter(|&&b| b == b'\n').count();
        previous = at;
        count += 1;
        if lines.len() < 10 && lines.last() != Some(&line) { lines.push(line); }
        let distance = hint.map_or(0, |hint| hint.abs_diff(line));
        if count == 1 || distance < best.0 {
            second = best.0;
            best = (distance, at);
        } else {
            second = second.min(distance);
        }
    }
    if count == 1
        || (hint.is_some_and(|hint| hint > 0)
            && ((best.0 == 0 && second > 0) || (best.0 <= 30 && second >= best.0 + 10)))
    {
        return Ok(best.1);
    }
    let list = lines.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
    let suffix = if count > 10 && lines.len() == 10 { ", ..." } else { "" };
    Err(format!("old_text is ambiguous: it occurs {count} times, at {} {list}{suffix}; supply more surrounding text or a 1-based line_hint near a clearly separated match; no edits applied", if lines.len() == 1 { "line" } else { "lines" }))
}

pub fn text_edits(source: &str, edits: &[crate::tools::TextEdit]) -> Result<String> {
    text_edits_with_ranges(source, edits).map(|(output, _)| output)
}

/// Apply text edits and return byte spans of their replacements in the updated file.
pub fn text_edits_with_ranges(source: &str, edits: &[crate::tools::TextEdit]) -> Result<(String, Vec<(usize, usize)>)> {
    text_edits_with_ranges_replace_all(source, edits, false)
}

