//! Cross-platform file URI & UTF-16 LSP coordinate helpers (Linux / macOS / Windows).

use std::path::{Path, PathBuf};

/// Strip Windows extended-length verbatim path prefixes (`\\?\` and `\\?\UNC\`).
pub fn strip_verbatim_prefix(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        path.to_owned()
    }
}

/// Normalize a path string into forward-slash POSIX separators while stripping `\\?\`.
pub fn normalize_slashes(path: &str) -> String {
    strip_verbatim_prefix(path).replace('\\', "/")
}

/// Convert an absolute filesystem path into a standards-compliant `file://` URI.
/// Handles Linux/macOS (`/home/...`), Windows (`C:\Users\...`), and `\\?\C:\...`.
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = normalize_slashes(&path.to_string_lossy());
    let mut out = String::from("file://");
    let bytes = raw.as_bytes();
    let is_windows_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if is_windows_drive {
        out.push('/');
        // Preserve uppercase drive letter + unencoded colon (`file:///C:/...` or `%3A` both valid;
        // `file:///C:/...` is accepted universally by rust-analyzer, tsserver, pyright, gopls).
        out.push(bytes[0].to_ascii_uppercase() as char);
        out.push(':');
        for seg in raw[2..].split('/') {
            if seg.is_empty() {
                continue;
            }
            out.push('/');
            out.push_str(&urlencoding::encode(seg));
        }
        if raw.len() == 2 || raw.ends_with('/') {
            out.push('/');
        }
    } else {
        let starts_slash = raw.starts_with('/');
        if starts_slash {
            out.push('/');
        }
        let trimmed = raw.trim_start_matches('/');
        for (i, seg) in trimmed.split('/').enumerate() {
            if i > 0 {
                out.push('/');
            }
            out.push_str(&urlencoding::encode(seg));
        }
    }
    out
}

/// Decode a `file://` URI back into a normalized filesystem path (`/` separators, no `\\?\`).
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .strip_prefix("file://localhost")
        .or_else(|| uri.strip_prefix("file://"))?;
    let decoded = urlencoding::decode(rest).ok()?.into_owned();
    let bytes = decoded.as_bytes();
    // Handle Windows drive URI `/C:/foo/bar` -> `C:/foo/bar`
    if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        let drive = bytes[1].to_ascii_uppercase() as char;
        let tail = &decoded[2..];
        return Some(PathBuf::from(format!("{drive}{tail}")));
    }
    Some(PathBuf::from(decoded))
}

/// Compute a workspace-relative POSIX path (`a/b/c.rs`) from a `file://` URI, if inside `workspace`.
/// Case-insensitive on Windows drive letters and handles `\\?\` prefixes on both sides.
pub fn uri_to_relative_posix(uri: &str, workspace: &Path) -> Option<String> {
    let abs = file_uri_to_path(uri)?;
    let abs_norm = normalize_slashes(&abs.to_string_lossy());
    let ws_norm = normalize_slashes(&workspace.to_string_lossy())
        .trim_end_matches('/')
        .to_owned();
    if ws_norm.is_empty() {
        return None;
    }
    let prefix = format!("{ws_norm}/");
    if let Some(rel) = abs_norm.strip_prefix(&prefix) {
        return Some(rel.to_owned());
    }
    // Windows case-insensitive drive/path fallback
    let abs_low = abs_norm.to_ascii_lowercase();
    let pref_low = prefix.to_ascii_lowercase();
    if abs_low.starts_with(&pref_low) && abs_norm.is_char_boundary(prefix.len()) {
        return Some(abs_norm[prefix.len()..].to_owned());
    }
    None
}

/// Convert a 0-based Rust char column on `line` into an LSP UTF-16 code-unit column.
pub fn char_col_to_utf16(line: &str, char_col: usize) -> u32 {
    line.chars()
        .take(char_col)
        .map(|c| c.len_utf16() as u32)
        .sum()
}

/// Convert an LSP UTF-16 code-unit column on `line` into a 0-based Rust char column.
pub fn utf16_col_to_char(line: &str, utf16_col: u32) -> usize {
    let mut units = 0u32;
    for (idx, ch) in line.chars().enumerate() {
        if units >= utf16_col {
            return idx;
        }
        units += ch.len_utf16() as u32;
    }
    line.chars().count()
}

/// Convert an LSP `(line_0based, utf16_col)` position into a UTF-8 byte offset in `text`.
pub fn position_to_byte_offset(text: &str, line_0based: u32, utf16_col: u32) -> usize {
    let mut offset = 0usize;
    let mut cur_line = 0u32;
    for segment in text.split_inclusive('\n') {
        if cur_line == line_0based {
            let clean = segment.trim_end_matches(['\r', '\n']);
            let mut units = 0u32;
            for (byte_i, ch) in clean.char_indices() {
                if units >= utf16_col {
                    return offset + byte_i;
                }
                units += ch.len_utf16() as u32;
            }
            return offset + clean.len();
        }
        offset += segment.len();
        cur_line += 1;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_unix_and_windows_uris() {
        let unix = Path::new("/home/user/my project/src/主程序.rs");
        let uri = path_to_file_uri(unix);
        assert!(uri.starts_with("file:///home/user/my%20project/"));
        assert_eq!(file_uri_to_path(&uri).unwrap(), unix);

        let win_verbatim = Path::new(r"\\?\C:\Users\Alice\My Repo\src\lib.rs");
        let win_uri = path_to_file_uri(win_verbatim);
        assert_eq!(win_uri, "file:///C:/Users/Alice/My%20Repo/src/lib.rs");
        assert_eq!(
            normalize_slashes(&file_uri_to_path(&win_uri).unwrap().to_string_lossy()),
            "C:/Users/Alice/My Repo/src/lib.rs"
        );
        // Case-insensitive drive matching for workspace relative paths
        let rel = uri_to_relative_posix(&win_uri, Path::new(r"\\?\c:\Users\Alice\My Repo"));
        assert_eq!(rel.as_deref(), Some("src/lib.rs"));
    }

    #[test]
    fn utf16_column_conversion_handles_cjk_and_emoji() {
        let line = "let s = \"🦀中文\";";
        // "let s = \"" = 9 ASCII chars (9 utf16), '🦀' = 1 char (2 utf16), '中' = 1 char (1 utf16)
        assert_eq!(char_col_to_utf16(line, 10), 11);
        assert_eq!(utf16_col_to_char(line, 11), 10);
        assert_eq!(char_col_to_utf16(line, 11), 12);
        assert_eq!(utf16_col_to_char(line, 12), 11);
    }
}
