//! Local file link parsing, clipboard media/file reading, repo listing, and Myers diff rendering.

use super::*;
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOpenKind {
    Image { is_svg: bool },
    Plugin { slot_id: &'static str },
    Code { is_markdown: bool },
}

fn normalized_file_ext(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    let without_hash = trimmed.split('#').next().unwrap_or(trimmed);
    without_hash
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(without_hash)
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn is_image_path(path: &str) -> bool {
    matches!(
        normalized_file_ext(path).as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "avif"
    )
}

pub fn is_svg_path(path: &str) -> bool {
    normalized_file_ext(path) == "svg"
}

pub fn office_plugin_slot_for_path(path: &str) -> Option<&'static str> {
    match normalized_file_ext(path).as_str() {
        "pdf" => Some("pdf"),
        "doc" | "docx" | "rtf" => Some("word"),
        "xls" | "xlsx" => Some("excel"),
        "ppt" | "pptx" => Some("ppt"),
        "sqlite" | "sqlite3" | "db" => Some("database"),
        _ => None,
    }
}

pub fn classify_file_open_kind(path: &str) -> FileOpenKind {
    let ext = normalized_file_ext(path);
    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "avif"
    ) {
        return FileOpenKind::Image {
            is_svg: ext == "svg",
        };
    }
    if let Some(slot_id) = office_plugin_slot_for_path(path) {
        return FileOpenKind::Plugin { slot_id };
    }
    FileOpenKind::Code {
        is_markdown: matches!(ext.as_str(), "md" | "markdown" | "mdx"),
    }
}

pub fn resolve_preview_image_path(workspace: Option<&str>, rel_path: &str) -> Option<PathBuf> {
    let clean = strip_verbatim_prefix(rel_path);
    let direct = PathBuf::from(&clean);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct);
    }
    let ws = strip_verbatim_prefix(workspace?);
    let joined = PathBuf::from(ws).join(&clean);
    joined.is_file().then_some(joined)
}

/// Parsed local file target with optional 1-based inclusive line range (`#L12`, `#L12-L30`, `:12-30`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFileLink {
    pub path: String,
    pub lines: Option<(usize, usize)>,
}

fn parse_line_fragment(frag: &str) -> Option<(usize, usize)> {
    let s = frag.trim();
    let rest = s.strip_prefix('L').or_else(|| s.strip_prefix('l'))?;
    if let Some((a, b)) = rest.split_once('-') {
        let start = a.parse::<usize>().ok().filter(|&n| n > 0)?;
        let b_clean = b.strip_prefix('L').or_else(|| b.strip_prefix('l')).unwrap_or(b);
        let end = b_clean.parse::<usize>().ok().filter(|&n| n > 0)?;
        Some((start.min(end), start.max(end)))
    } else {
        let line = rest.parse::<usize>().ok().filter(|&n| n > 0)?;
        Some((line, line))
    }
}

fn split_colon_line_range(raw: &str) -> (&str, Option<(usize, usize)>) {
    // Avoid mistaking Windows drive letter (`C:/...` or `C:\...`) for a `:line` suffix.
    let Some(idx) = raw.rfind(':') else {
        return (raw, None);
    };
    let head = &raw[..idx];
    let tail = &raw[idx + 1..];
    if head.len() <= 1 || tail.is_empty() {
        return (raw, None);
    }
    if !(head.contains('/') || head.contains('\\') || head.contains('.')) {
        return (raw, None);
    }
    if let Some((a, b)) = tail.split_once('-') {
        if let (Ok(s), Ok(e)) = (a.parse::<usize>(), b.parse::<usize>())
            && s > 0
            && e > 0
        {
            return (head, Some((s.min(e), s.max(e))));
        }
    } else if let Ok(line) = tail.parse::<usize>()
        && line > 0
    {
        // Support `path:line:col` by checking if head itself ends in `:line`
        if let Some(prev_idx) = head.rfind(':') {
            let head2 = &head[..prev_idx];
            let mid = &head[prev_idx + 1..];
            if head2.len() > 1
                && (head2.contains('/') || head2.contains('\\') || head2.contains('.'))
                && let Ok(l2) = mid.parse::<usize>()
                && l2 > 0
            {
                return (head2, Some((l2, l2)));
            }
        }
        return (head, Some((line, line)));
    }
    (raw, None)
}

fn has_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
}

/// Strip ANSI CSI / OSC escape codes for clean monospace terminal output rendering.
pub fn strip_ansi_escapes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    while let Some(nc) = chars.next() {
                        if ('@'..='~').contains(&nc) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(nc) = chars.next() {
                        if nc == '\x07' {
                            break;
                        }
                        if nc == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Normalize and join POSIX remote SFTP paths without leaking Windows backslashes.
pub fn join_remote_posix(base: &str, child: &str) -> String {
    let clean_base = base.replace('\\', "/");
    let clean_child = child.replace('\\', "/").trim_start_matches('/').to_string();
    if clean_child.is_empty() {
        return if clean_base.is_empty() { "/".into() } else { clean_base };
    }
    if clean_base.is_empty() || clean_base == "/" {
        format!("/{clean_child}")
    } else {
        format!("{}/{clean_child}", clean_base.trim_end_matches('/'))
    }
}

pub fn parent_remote_posix(path: &str) -> String {
    let clean = path.replace('\\', "/");
    let trimmed = clean.trim_end_matches('/');
    if let Some(idx) = trimmed.rfind('/') {
        if idx == 0 {
            "/".into()
        } else {
            trimmed[..idx].to_string()
        }
    } else {
        "/".into()
    }
}

/// Run a non-interactive one-shot remote command via the OS `ssh` binary (Windows `CREATE_NO_WINDOW`).
pub fn run_ssh_oneshot_command(
    host: &str,
    port: u16,
    username: &str,
    key_path: Option<&str>,
    command: &str,
) -> Result<(i32, String, String)> {
    let mut cmd = Command::new("ssh");
    cmd.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=8",
        "-o",
        "StrictHostKeyChecking=accept-new",
        "-p",
        &port.to_string(),
    ]);
    if let Some(kp) = key_path.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.args(["-i", &strip_verbatim_prefix(kp)]);
    }
    cmd.arg(format!("{username}@{host}"));
    cmd.arg(command);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd.output().context("无法启动本机 ssh 客户端")?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = strip_ansi_escapes(&String::from_utf8_lossy(&output.stdout));
    let stderr = strip_ansi_escapes(&String::from_utf8_lossy(&output.stderr));
    Ok((code, stdout, stderr))
}

/// Cross-platform parser for Markdown `file://` URIs, absolute paths (Linux/macOS/Windows/UNC/`\\?\`),
/// and workspace-relative paths with optional `#L10`, `#L10-L25`, or `:10-25` line ranges.
/// Returns `None` for external URLs (`http://`, `https://`, `mailto:`, etc.) or empty/anchor-only links.
pub fn parse_local_file_link(href: &str, workspace_root: &str) -> Option<ParsedFileLink> {
    let trimmed = href.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
        || lower.starts_with("javascript:")
        || lower.starts_with("data:")
    {
        return None;
    }

    let mut is_file_uri = false;
    let body = if let Some(rest) = trimmed
        .strip_prefix("file://")
        .or_else(|| trimmed.strip_prefix("FILE://"))
    {
        is_file_uri = true;
        rest.strip_prefix("localhost").unwrap_or(rest)
    } else {
        trimmed
    };

    // Split optional `#L...` fragment first
    let (raw_path, mut lines) = if let Some((p, frag)) = body.split_once('#') {
        (p, parse_line_fragment(frag))
    } else {
        (body, None)
    };

    let decoded = if is_file_uri {
        urlencoding::decode(raw_path)
            .map(|s| s.into_owned())
            .unwrap_or_else(|_| raw_path.to_owned())
    } else {
        raw_path.to_owned()
    };

    // If no `#L` fragment, also accept `:line` or `:start-end` on local paths
    let path_no_line = if lines.is_none() {
        let (p, parsed) = split_colon_line_range(&decoded);
        lines = parsed;
        p.to_owned()
    } else {
        decoded
    };

    // Strip Windows verbatim prefix `\\?\` and leading `/` before Windows drive (`/C:/...` -> `C:/...`)
    let raw = if is_file_uri && path_no_line.starts_with(r"/\\?\") {
        &path_no_line[1..]
    } else {
        &path_no_line
    };
    let mut clean = strip_verbatim_prefix(raw);
    if clean.starts_with('/') && has_windows_drive_prefix(&clean[1..]) {
        clean = clean[1..].to_owned();
    }
    let mut root = strip_verbatim_prefix(workspace_root.trim());
    if root.starts_with('/') && has_windows_drive_prefix(&root[1..]) {
        root = root[1..].to_owned();
    }

    let win_mode = has_windows_drive_prefix(&root)
        || has_windows_drive_prefix(&clean)
        || root.contains('\\')
        || clean.contains('\\');

    let mut posix_path = clean.replace('\\', "/");
    let posix_root = root.replace('\\', "/").trim_end_matches('/').to_owned();

    if !posix_root.is_empty() {
        let prefix = format!("{posix_root}/");
        let matches_root = if win_mode {
            posix_path
                .to_ascii_lowercase()
                .starts_with(&prefix.to_ascii_lowercase())
        } else {
            posix_path.starts_with(&prefix)
        };
        if matches_root {
            posix_path = posix_path[prefix.len()..].to_owned();
        }
    }

    while let Some(stripped) = posix_path.strip_prefix("./") {
        posix_path = stripped.to_owned();
    }

    let final_path = posix_path.trim().to_owned();
    if final_path.is_empty() {
        return None;
    }

    Some(ParsedFileLink {
        path: final_path,
        lines,
    })
}

/// QuickAgent's clipboard serializes a file chip as `[name](file;file:///absolute/path)`.
/// Only accept local URI targets; the existing preview resolver owns workspace checks.
fn copied_file_link_prefix(line: &str) -> Option<(&str, &str, &str)> {
    let rest = line.strip_prefix('[')?;
    let (name, dest) = rest.split_once("](file;")?;
    if name.is_empty() || name.contains(['[', ']']) {
        return None;
    }
    let (uri, suffix) = dest.split_once(')')?;
    let path = uri.strip_prefix("file://")?;
    if !(path.starts_with('/') || path.starts_with("localhost/")) {
        return None;
    }
    let decoded = urlencoding::decode(path).ok()?;
    if decoded.chars().any(char::is_control) {
        return None;
    }
    Some((&line[..line.len() - suffix.len()], uri, suffix))
}

pub fn copied_file_link(token: &str) -> Option<(&str, ParsedFileLink)> {
    let (_, uri, suffix) = copied_file_link_prefix(token)?;
    if !suffix.is_empty() {
        return None;
    }
    let parsed = parse_local_file_link(uri, "")?;
    Some((uri, parsed))
}

/// Pull leading file chips out of each prose line, leaving normal Markdown and fenced code intact.
pub fn split_copied_file_links(text: &str) -> (String, Vec<String>) {
    if !text.contains("](file;file://") {
        return (text.to_owned(), Vec::new());
    }
    let mut body = String::new();
    let mut links = Vec::new();
    let mut fence = None;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        let leading = line.trim_start_matches(' ');
        let ending = &raw[line.len()..];
        if line.len() - leading.len() < 4
            && let Some(marker @ ('`' | '~')) = leading.chars().next()
        {
            let count = leading.bytes().take_while(|&c| c == marker as u8).count();
            if count >= 3 {
                match fence {
                    None => fence = Some((marker, count)),
                    Some((start, min)) if start == marker && count >= min && leading[count..].trim().is_empty() => fence = None,
                    _ => {}
                }
                body.push_str(raw);
                continue;
            }
        }
        if fence.is_some() || line.len() - leading.len() >= 4 || line.starts_with('\t') {
            body.push_str(raw);
            continue;
        }
        let mut rest = leading;
        let mut found = false;
        while let Some((token, _, suffix)) = copied_file_link_prefix(rest) {
            if copied_file_link(token).is_none() {
                break;
            }
            links.push(token.to_owned());
            found = true;
            rest = suffix.trim_start();
        }
        if !found {
            body.push_str(raw);
        } else if !rest.is_empty() {
            body.push_str(rest);
            body.push_str(ending);
        }
    }
    (body, links)
}

/// Parse `text/uri-list` or newline-separated local file paths copied from an OS file manager.
pub fn parse_clipboard_file_uri_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "copy" || trimmed == "cut" {
            continue;
        }
        let candidate = if let Some(rest) = trimmed
            .strip_prefix("file://")
            .or_else(|| trimmed.strip_prefix("FILE://"))
        {
            let no_host = rest.strip_prefix("localhost").unwrap_or(rest);
            let decoded = urlencoding::decode(no_host)
                .map(|s| s.into_owned())
                .unwrap_or_else(|_| no_host.to_owned());
            let mut clean = strip_verbatim_prefix(&decoded);
            if clean.starts_with('/') && has_windows_drive_prefix(&clean[1..]) {
                clean = clean[1..].to_owned();
            }
            clean
        } else {
            strip_verbatim_prefix(trimmed)
        };
        let norm = candidate.replace('\\', "/");
        if !norm.is_empty() && !out.contains(&norm) {
            out.push(norm);
        }
    }
    out
}

/// Decode an uncompressed Windows clipboard DIB (`BITMAPINFOHEADER`, 24-bit BGR or 32-bit BGRA,
/// `BI_RGB` or `BI_BITFIELDS`, bottom-up or top-down) into tightly packed RGBA8 pixels.
pub(crate) fn decode_dib_to_rgba(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    if header_size < 40 || header_size > dib.len() {
        return None;
    }
    let width = i32::from_le_bytes(dib[4..8].try_into().ok()?);
    let height_raw = i32::from_le_bytes(dib[8..12].try_into().ok()?);
    let bit_count = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let clr_used = u32::from_le_bytes(dib[32..36].try_into().ok()?) as usize;

    if width <= 0 || height_raw == 0 || width > 16_384 || height_raw.unsigned_abs() > 16_384 {
        return None;
    }
    // BI_RGB = 0, BI_BITFIELDS = 3
    if compression != 0 && compression != 3 {
        return None;
    }
    if bit_count != 24 && bit_count != 32 {
        return None;
    }
    let w = width as usize;
    let h = height_raw.unsigned_abs() as usize;
    let top_down = height_raw < 0;

    let extra_masks = if header_size == 40 && compression == 3 {
        12usize
    } else {
        0usize
    };
    let palette_bytes = clr_used.checked_mul(4)?;
    let pixel_offset = header_size.checked_add(extra_masks)?.checked_add(palette_bytes)?;
    let bpp = (bit_count / 8) as usize;
    let src_stride = (w.checked_mul(bpp)? + 3) & !3;
    let needed = pixel_offset.checked_add(src_stride.checked_mul(h)?)?;
    if dib.len() < needed {
        return None;
    }

    let pixels = &dib[pixel_offset..needed];
    let mut rgba = vec![0u8; w.checked_mul(h)?.checked_mul(4)?];
    let mut any_nonzero_alpha = false;
    for y in 0..h {
        let src_y = if top_down { y } else { h - 1 - y };
        let src_row = &pixels[src_y * src_stride..(src_y + 1) * src_stride];
        let dst_row = &mut rgba[y * w * 4..(y + 1) * w * 4];
        if bpp == 4 {
            for x in 0..w {
                let s = x * 4;
                let a = src_row[s + 3];
                if a != 0 {
                    any_nonzero_alpha = true;
                }
                dst_row[s] = src_row[s + 2];
                dst_row[s + 1] = src_row[s + 1];
                dst_row[s + 2] = src_row[s];
                dst_row[s + 3] = a;
            }
        } else {
            for x in 0..w {
                let s = x * 3;
                let d = x * 4;
                dst_row[d] = src_row[s + 2];
                dst_row[d + 1] = src_row[s + 1];
                dst_row[d + 2] = src_row[s];
                dst_row[d + 3] = 255;
            }
            any_nonzero_alpha = true;
        }
    }
    // Many Windows apps (Snipping Tool / GDI BitBlt) leave alpha = 0 on 32-bit opaque DIBs.
    if bpp == 4 && !any_nonzero_alpha {
        for chunk in rgba.chunks_exact_mut(4) {
            chunk[3] = 255;
        }
    }
    Some((w as u32, h as u32, rgba))
}

#[cfg(windows)]
fn open_windows_clipboard() -> bool {
    use windows_sys::Win32::System::DataExchange::OpenClipboard;
    for attempt in 0..4 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        if attempt < 3 {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
    false
}

/// Cross-platform clipboard reader for pasted files or screenshot bitmaps (no console flash on Windows).
/// Returns local file paths ready to attach to the Composer; returns an empty Vec when clipboard holds plain text.
pub fn read_os_clipboard_files_or_image() -> Vec<String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let temp_png = std::env::temp_dir().join(format!("quickagent-paste-{ts}.png"));

    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            System::{
                DataExchange::{
                    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable,
                },
                Memory::{GlobalLock, GlobalSize, GlobalUnlock},
                Ole::{CF_DIB, CF_HDROP},
            },
            UI::Shell::{DragQueryFileW, HDROP},
        };
        if !open_windows_clipboard() {
            return Vec::new();
        }
        let mut out = Vec::new();
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP as u32) != 0 {
                let handle = GetClipboardData(CF_HDROP as u32);
                if !handle.is_null() {
                    let hdrop = handle as HDROP;
                    let count = DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
                    for idx in 0..count {
                        let len = DragQueryFileW(hdrop, idx, std::ptr::null_mut(), 0);
                        if len == 0 {
                            continue;
                        }
                        let mut buf = vec![0u16; len as usize + 1];
                        let written = DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), buf.len() as u32);
                        if written > 0 {
                            let raw = String::from_utf16_lossy(&buf[..written as usize]);
                            let clean = strip_verbatim_prefix(raw.trim());
                            if std::path::Path::new(&clean).is_file() {
                                out.push(clean);
                            }
                        }
                    }
                }
            } else if IsClipboardFormatAvailable(CF_DIB as u32) != 0 {
                let handle = GetClipboardData(CF_DIB as u32);
                if !handle.is_null() {
                    let ptr = GlobalLock(handle);
                    let size = GlobalSize(handle);
                    let dib_opt = if !ptr.is_null() && size >= 40 {
                        let bytes = std::slice::from_raw_parts(ptr as *const u8, size);
                        decode_dib_to_rgba(bytes)
                    } else {
                        None
                    };
                    if !ptr.is_null() {
                        let _ = GlobalUnlock(handle);
                    }
                    if let Some((w, h, rgba)) = dib_opt
                        && let Ok(file) = std::fs::File::create(&temp_png)
                    {
                        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
                        enc.set_color(png::ColorType::Rgba);
                        enc.set_depth(png::BitDepth::Eight);
                        if let Ok(mut writer) = enc.write_header()
                            && writer.write_image_data(&rgba).is_ok()
                        {
                            out.push(strip_verbatim_prefix(&temp_png.to_string_lossy()));
                        }
                    }
                }
            }
            let _ = CloseClipboard();
        }
        return out;
    }

    #[cfg(target_os = "macos")]
    {
        let out_png = temp_png.to_string_lossy().to_string();
        let script = format!(
            r#"try
set f to the clipboard as «class furl»
return POSIX path of f
on error
try
set pngData to the clipboard as «class PNGf»
set fh to open for access (POSIX file "{out_png}") with write permission
write pngData to fh
close access fh
return "{out_png}"
on error
return ""
end try
end try"#
        );
        if let Ok(out) = Command::new("osascript").args(["-e", &script]).output()
            && out.status.success()
        {
            let stdout = String::from_utf8_lossy(&out.stdout);
            return parse_clipboard_file_uri_list(&stdout)
                .into_iter()
                .filter(|p| std::path::Path::new(p).is_file())
                .collect();
        }
        return Vec::new();
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let try_uri = |cmd: &str, args: &[&str]| -> Vec<String> {
            Command::new(cmd)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| {
                    parse_clipboard_file_uri_list(&String::from_utf8_lossy(&o.stdout))
                        .into_iter()
                        .filter(|p| std::path::Path::new(p).is_file())
                        .collect()
                })
                .unwrap_or_default()
        };

        // On Wayland, inspect active MIME types first so plain text copy NEVER falls through
        // to a stale X11/XWayland screenshot PNG in `xclip`!
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            && let Ok(types_out) = Command::new("wl-paste").arg("--list-types").output()
            && types_out.status.success()
        {
            let types = String::from_utf8_lossy(&types_out.stdout);
            let has_type = |mime: &str| types.lines().any(|l| l.trim() == mime);
            for uri_mime in ["text/uri-list", "x-special/gnome-copied-files"] {
                if has_type(uri_mime) {
                    let files = try_uri("wl-paste", &["-n", "-t", uri_mime]);
                    if !files.is_empty() {
                        return files;
                    }
                }
            }
            let has_text = has_type("text/plain")
                || has_type("text/plain;charset=utf-8")
                || has_type("UTF8_STRING");
            if !has_text {
                for (mime, ext) in [
                    ("image/png", "png"),
                    ("image/jpeg", "jpg"),
                    ("image/webp", "webp"),
                ] {
                    if has_type(mime)
                        && let Ok(out) = Command::new("wl-paste").args(["-t", mime]).output()
                        && out.status.success()
                        && out.stdout.len() > 32
                    {
                        let img_file =
                            std::env::temp_dir().join(format!("quickagent-paste-{ts}.{ext}"));
                        if std::fs::write(&img_file, &out.stdout).is_ok() {
                            return vec![img_file.to_string_lossy().replace('\\', "/")];
                        }
                    }
                }
            }
            return Vec::new();
        }

        // X11 fallback: inspect TARGETS first to avoid grabbing stale images over plain text
        if let Ok(targets_out) = Command::new("xclip")
            .args(["-selection", "clipboard", "-t", "TARGETS", "-o"])
            .output()
            && targets_out.status.success()
        {
            let types = String::from_utf8_lossy(&targets_out.stdout);
            let has_type = |mime: &str| types.lines().any(|l| l.trim() == mime);
            for uri_mime in ["text/uri-list", "x-special/gnome-copied-files"] {
                if has_type(uri_mime) {
                    let files =
                        try_uri("xclip", &["-selection", "clipboard", "-t", uri_mime, "-o"]);
                    if !files.is_empty() {
                        return files;
                    }
                }
            }
            let has_text = has_type("UTF8_STRING")
                || has_type("text/plain;charset=utf-8")
                || has_type("text/plain");
            if !has_text {
                for (mime, ext) in [
                    ("image/png", "png"),
                    ("image/jpeg", "jpg"),
                    ("image/webp", "webp"),
                ] {
                    if has_type(mime)
                        && let Ok(out) = Command::new("xclip")
                            .args(["-selection", "clipboard", "-t", mime, "-o"])
                            .output()
                        && out.status.success()
                        && out.stdout.len() > 32
                    {
                        let img_file =
                            std::env::temp_dir().join(format!("quickagent-paste-{ts}.{ext}"));
                        if std::fs::write(&img_file, &out.stdout).is_ok() {
                            return vec![img_file.to_string_lossy().replace('\\', "/")];
                        }
                    }
                }
            }
        }
        let _ = &temp_png;
        Vec::new()
    }
}

/// Cross-platform OS plain-text clipboard reader used as fallback when `iced::clipboard::read()`
/// returns empty (e.g. Linux Wayland self-owned clipboard reads).
pub fn read_os_clipboard_text_fallback() -> Option<String> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            && let Ok(out) = Command::new("wl-paste").arg("-n").output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).into_owned();
            if !s.is_empty() {
                return Some(s);
            }
        }
        if let Ok(out) = Command::new("xclip")
            .args(["-selection", "clipboard", "-o"])
            .output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).into_owned();
            if !s.is_empty() {
                return Some(s);
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("pbpaste")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .filter(|s| !s.is_empty())
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::{
            DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::CF_UNICODETEXT,
        };
        if !open_windows_clipboard() {
            return None;
        }
        let mut result = None;
        unsafe {
            if IsClipboardFormatAvailable(CF_UNICODETEXT as u32) != 0 {
                let handle = GetClipboardData(CF_UNICODETEXT as u32);
                if !handle.is_null() {
                    let ptr = GlobalLock(handle);
                    let byte_len = GlobalSize(handle);
                    if !ptr.is_null() && byte_len >= 2 {
                        let units =
                            std::slice::from_raw_parts(ptr as *const u16, byte_len / 2);
                        let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
                        let text = String::from_utf16_lossy(&units[..end]);
                        if !text.is_empty() {
                            result = Some(text);
                        }
                    }
                    if !ptr.is_null() {
                        let _ = GlobalUnlock(handle);
                    }
                }
            }
            let _ = CloseClipboard();
        }
        result
    }
}

/// Pure-Rust decoder for Win32 `CF_DIB` / `CF_DIBV5` clipboard bitmaps (24-bit BGR and 32-bit BGRA/BI_BITFIELDS).
pub(crate) fn decode_win32_dib_to_rgba(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    if header_size < 40 || header_size > dib.len() {
        return None;
    }
    let width_i = i32::from_le_bytes(dib[4..8].try_into().ok()?);
    let height_i = i32::from_le_bytes(dib[8..12].try_into().ok()?);
    let bit_count = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let clr_used = u32::from_le_bytes(dib[32..36].try_into().ok()?) as usize;

    if width_i <= 0 || height_i == 0 {
        return None;
    }
    let width = width_i as u32;
    let height = height_i.unsigned_abs();
    let top_down = height_i < 0;
    if width > 16_384 || height > 16_384 {
        return None;
    }
    if !matches!(bit_count, 24 | 32) || !matches!(compression, 0 | 3) {
        return None;
    }

    let (r_mask, g_mask, b_mask, a_mask, extra_masks_bytes) = if compression == 3 {
        let mask_off = if header_size == 40 { 40 } else { 40 };
        if dib.len() < mask_off + 12 {
            return None;
        }
        let r = u32::from_le_bytes(dib[mask_off..mask_off + 4].try_into().ok()?);
        let g = u32::from_le_bytes(dib[mask_off + 4..mask_off + 8].try_into().ok()?);
        let b = u32::from_le_bytes(dib[mask_off + 8..mask_off + 12].try_into().ok()?);
        let a = if header_size >= 56 && dib.len() >= 56 {
            u32::from_le_bytes(dib[52..56].try_into().ok()?)
        } else {
            0
        };
        (r, g, b, a, if header_size == 40 { 12 } else { 0 })
    } else {
        (0x00FF_0000u32, 0x0000_FF00u32, 0x0000_00FFu32, 0xFF00_0000u32, 0usize)
    };

    let pixel_offset = header_size
        .checked_add(extra_masks_bytes)?
        .checked_add(clr_used.checked_mul(4)?)?;
    let bytes_per_pixel = (bit_count / 8) as usize;
    let row_stride = ((width as usize).checked_mul(bytes_per_pixel)? + 3) & !3;
    let required = pixel_offset.checked_add(row_stride.checked_mul(height as usize)?)?;
    if dib.len() < required {
        return None;
    }

    let pixels = &dib[pixel_offset..];
    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    let mut any_non_zero_alpha = false;

    let extract_channel = |px: u32, mask: u32| -> u8 {
        if mask == 0 {
            return 0;
        }
        let shift = mask.trailing_zeros();
        let max_val = mask >> shift;
        if max_val == 0 {
            0
        } else if max_val == 255 {
            ((px & mask) >> shift) as u8
        } else {
            ((((px & mask) >> shift) as u64 * 255) / (max_val as u64)) as u8
        }
    };

    for y in 0..height as usize {
        let src_y = if top_down { y } else { (height as usize - 1) - y };
        let src_row = &pixels[src_y * row_stride..src_y * row_stride + (width as usize) * bytes_per_pixel];
        let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
        if bit_count == 24 {
            for x in 0..width as usize {
                dst_row[x * 4] = src_row[x * 3 + 2];
                dst_row[x * 4 + 1] = src_row[x * 3 + 1];
                dst_row[x * 4 + 2] = src_row[x * 3];
                dst_row[x * 4 + 3] = 255;
            }
            any_non_zero_alpha = true;
        } else {
            for x in 0..width as usize {
                let px = u32::from_le_bytes(src_row[x * 4..x * 4 + 4].try_into().ok()?);
                dst_row[x * 4] = extract_channel(px, r_mask);
                dst_row[x * 4 + 1] = extract_channel(px, g_mask);
                dst_row[x * 4 + 2] = extract_channel(px, b_mask);
                let a = if a_mask != 0 { extract_channel(px, a_mask) } else { 255 };
                if a != 0 {
                    any_non_zero_alpha = true;
                }
                dst_row[x * 4 + 3] = a;
            }
        }
    }

    // Standard Win32 XRGB screenshots leave alpha=0 on every pixel; promote to opaque.
    if !any_non_zero_alpha {
        for chunk in rgba.chunks_exact_mut(4) {
            chunk[3] = 255;
        }
    }
    Some((width, height, rgba))
}

#[cfg(windows)]
struct Win32ClipboardGuard;

#[cfg(windows)]
impl Win32ClipboardGuard {
    fn open() -> Option<Self> {
        use windows_sys::Win32::System::DataExchange::OpenClipboard;
        for _ in 0..5 {
            // SAFETY: null HWND opens the clipboard associated with the current task.
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Some(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }
}

#[cfg(windows)]
impl Drop for Win32ClipboardGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::System::DataExchange::CloseClipboard;
        // SAFETY: paired with successful OpenClipboard in Self::open.
        unsafe {
            CloseClipboard();
        }
    }
}

#[cfg(windows)]
fn read_win32_clipboard_bytes(format: u32) -> Option<Vec<u8>> {
    use windows_sys::Win32::System::{
        DataExchange::GetClipboardData,
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    };
    // SAFETY: caller holds Win32ClipboardGuard; GlobalLock/GlobalUnlock bracket slice copy.
    unsafe {
        let handle = GetClipboardData(format);
        if handle.is_null() {
            return None;
        }
        let size = GlobalSize(handle);
        if size == 0 {
            return None;
        }
        let ptr = GlobalLock(handle) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        GlobalUnlock(handle);
        Some(bytes)
    }
}

#[cfg(windows)]
fn read_win32_clipboard_text() -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    let _guard = Win32ClipboardGuard::open()?;
    let bytes = read_win32_clipboard_bytes(CF_UNICODETEXT)?;
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    let text = String::from_utf16_lossy(&units);
    (!text.is_empty()).then_some(text)
}

#[cfg(windows)]
fn read_win32_clipboard_files_or_image(temp_png: &Path) -> Vec<String> {
    use windows_sys::Win32::{
        System::DataExchange::{GetClipboardData, RegisterClipboardFormatW},
        UI::Shell::{DragQueryFileW, HDROP},
    };
    const CF_DIB: u32 = 8;
    const CF_HDROP: u32 = 15;
    const CF_DIBV5: u32 = 17;

    let Some(_guard) = Win32ClipboardGuard::open() else {
        return Vec::new();
    };

    // 1. Pasted local files (`CF_HDROP`) — full UTF-16 Unicode paths, zero PowerShell.
    // SAFETY: clipboard is open; DragQueryFileW reads wide-string paths from HDROP.
    let hdrop = unsafe { GetClipboardData(CF_HDROP) };
    if !hdrop.is_null() {
        let hdrop = hdrop as HDROP;
        let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, std::ptr::null_mut(), 0) };
        let mut files = Vec::new();
        for idx in 0..count {
            let len = unsafe { DragQueryFileW(hdrop, idx, std::ptr::null_mut(), 0) };
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; len as usize + 1];
            let written = unsafe { DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), buf.len() as u32) };
            if written > 0 {
                let raw = String::from_utf16_lossy(&buf[..written as usize]);
                let cleaned = strip_verbatim_prefix(&raw);
                if Path::new(&cleaned).is_file() {
                    files.push(cleaned);
                }
            }
        }
        if !files.is_empty() {
            return files;
        }
    }

    // 2. Native `"PNG"` clipboard payload (browsers / Snipping Tool).
    let png_name: Vec<u16> = "PNG\0".encode_utf16().collect();
    let png_fmt = unsafe { RegisterClipboardFormatW(png_name.as_ptr()) };
    if png_fmt != 0
        && let Some(bytes) = read_win32_clipboard_bytes(png_fmt)
        && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && std::fs::write(temp_png, &bytes).is_ok()
    {
        return vec![strip_verbatim_prefix(&temp_png.to_string_lossy())];
    }

    // 3. Raw Windows bitmap (`CF_DIBV5` / `CF_DIB`) encoded to PNG in-process.
    for fmt in [CF_DIBV5, CF_DIB] {
        if let Some(dib) = read_win32_clipboard_bytes(fmt)
            && let Some((w, h, rgba)) = decode_win32_dib_to_rgba(&dib)
            && write_rgba_png(temp_png, w, h, &rgba).is_ok()
        {
            return vec![strip_verbatim_prefix(&temp_png.to_string_lossy())];
        }
    }

    Vec::new()
}

#[cfg(windows)]
fn write_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> std::io::Result<()> {
    let file = std::fs::File::create(path)?;
    let writer = std::io::BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder
        .write_header()
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    png_writer
        .write_image_data(rgba)
        .map_err(|e| std::io::Error::other(e.to_string()))
}

/// Preview needs actual files in the active workspace, not composer @-suggestions.
pub fn list_preview_files(workspace: &str, limit: usize) -> Vec<String> {
    let root = Path::new(workspace);
    if !root.is_dir() || limit == 0 {
        return Vec::new();
    }

    ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .sort_by_file_name(|left, right| left.cmp(right))
        .filter_entry(|entry| {
            let Some(kind) = entry.file_type() else { return true };
            preview_catalog_entry(entry.depth(), &entry.file_name().to_string_lossy(), kind.is_dir())
        })
        .build()
        .skip(1)
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let relative = entry.path().strip_prefix(root).ok()?;
            Some(relative.to_string_lossy().replace('\\', "/"))
        })
        .take(limit)
        .collect()
}

pub(super) fn preview_catalog_entry(depth: usize, name: &str, directory: bool) -> bool {
    let matches_name = |names: &[&str]| names.iter().any(|candidate| name.eq_ignore_ascii_case(candidate));
    if depth == 0 {
        return true;
    }
    if directory {
        return !matches_name(&[
            ".git", ".codex-workspace-mcp", "node_modules", "target", "dist", ".next", "__pycache__",
        ]) && !(depth == 1 && matches_name(&["logs"]));
    }
    !(depth == 1 && matches_name(&["agent.db", "agent.db-wal", "agent.db-shm", "agent.db-journal"]))
}

/// Cross-platform workspace file walker for the Git Repository File Tree (normalizes to POSIX `/`).
/// Uses `git ls-files` first for fast 20k-file enumeration respecting `.gitignore`, with filesystem fallback.
pub fn list_repo_files(workspace: &str, limit: usize) -> Vec<String> {
    let clean_ws = workspace.strip_prefix(r"\\?\").unwrap_or(workspace);
    let root = PathBuf::from(clean_ws);
    if !root.is_dir() {
        return Vec::new();
    }
    if let Some(git_out) = run_git_text(
        clean_ws,
        &["ls-files", "--cached", "--others", "--exclude-standard"],
    ) {
        let mut files: Vec<String> = git_out
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.replace('\\', "/"))
            .take(limit)
            .collect();
        if !files.is_empty() {
            files.sort();
            files.dedup();
            return files;
        }
    }
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        children.sort_by_key(|e| e.file_name());
        for entry in children {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if matches!(
                name_str.as_ref(),
                ".git" | "node_modules" | "target" | "dist" | ".next" | ".quickagent"
            ) {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                if let Ok(rel) = path.strip_prefix(&root) {
                    let posix = rel.to_string_lossy().replace('\\', "/");
                    out.push(posix);
                    if out.len() >= limit {
                        out.sort();
                        return out;
                    }
                }
            }
        }
    }
    out.sort();
    out
}

pub fn read_repo_file_text(workspace: &str, rel_path: &str) -> String {
    let clean_ws = workspace.strip_prefix(r"\\?\").unwrap_or(workspace);
    let full = PathBuf::from(clean_ws).join(rel_path);
    match std::fs::read(&full) {
        Ok(bytes) => {
            if bytes.len() > 256 * 1024 {
                let s = String::from_utf8_lossy(&bytes[..256 * 1024]);
                format!("{s}\n\n…（文件超过 256 KB，已截断预览）")
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            }
        }
        Err(e) => format!("无法读取文件：{e}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLineKind {
    HunkHeader,
    Context,
    Added,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRenderLine {
    pub kind: DiffLineKind,
    pub old_no: Option<usize>,
    pub new_no: Option<usize>,
    pub text: String,
}

/// Shortest insert/delete path up to `max_d`. Store only the reachable shell
/// at each distance, so the traceback costs O(D²) space independent of file length.
pub(super) fn myers_line_edits(old: &[&str], new: &[&str], max_d: usize) -> Option<Vec<DiffLineKind>> {
    if old.len().abs_diff(new.len()) > max_d {
        return None;
    }
    let limit = max_d.min(old.len() + new.len());
    let mut trace: Vec<Vec<isize>> = Vec::with_capacity(limit + 1);
    let (m, n) = (old.len() as isize, new.len() as isize);
    // For distance d, slot i represents diagonal k = 2i - d.
    let predecessor = |prev: &[isize], i: usize| {
        i == 0 || (i < prev.len() && prev[i - 1] < prev[i])
    };
    for d in 0..=limit {
        let mut shell = vec![0; d + 1];
        for (i, endpoint) in shell.iter_mut().enumerate() {
            let diagonal = 2 * i as isize - d as isize;
            let mut x = match trace.last() {
                None => 0,
                Some(prev) if predecessor(prev, i) => prev[i],
                Some(prev) => prev[i - 1] + 1,
            };
            let mut y = x - diagonal;
            while x < m && y < n && old[x as usize] == new[y as usize] {
                x += 1;
                y += 1;
            }
            *endpoint = x;
            if x == m && y == n {
                let mut edits = Vec::with_capacity(old.len() + new.len());
                let mut slot = i;
                for (depth, prev) in trace.iter().enumerate().rev() {
                    let add = predecessor(prev, slot);
                    if !add {
                        slot -= 1;
                    }
                    let prev_x = prev[slot];
                    let prev_y = prev_x - (2 * slot as isize - depth as isize);
                    while x > prev_x && y > prev_y {
                        edits.push(DiffLineKind::Context);
                        x -= 1;
                        y -= 1;
                    }
                    edits.push(if add { DiffLineKind::Added } else { DiffLineKind::Deleted });
                    (x, y) = (prev_x, prev_y);
                }
                edits.extend(std::iter::repeat_n(DiffLineKind::Context, x as usize));
                edits.reverse();
                return Some(edits);
            }
        }
        trace.push(shell);
    }
    None
}

/// Multi-hunk line diff with three lines of context. Large rewrites beyond
/// the Myers search budget are rendered as one replacement of the changed span.
pub fn compute_diff_render_lines(old_text: &str, new_text: &str) -> Vec<DiffRenderLine> {
    const CTX: usize = 3;
    const MAX_D: usize = 2000;

    let old_norm = old_text.replace("\r\n", "\n");
    let new_norm = new_text.replace("\r\n", "\n");
    let old_lines: Vec<&str> = if old_norm.is_empty() {
        Vec::new()
    } else {
        old_norm.split('\n').collect()
    };
    let new_lines: Vec<&str> = if new_norm.is_empty() {
        Vec::new()
    } else {
        new_norm.split('\n').collect()
    };

    let min_len = old_lines.len().min(new_lines.len());
    let mut prefix = 0usize;
    while prefix < min_len && old_lines[prefix] == new_lines[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < min_len - prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    if prefix + suffix == old_lines.len() && prefix + suffix == new_lines.len() {
        return Vec::new();
    }

    let old_mid = &old_lines[prefix..old_lines.len() - suffix];
    let new_mid = &new_lines[prefix..new_lines.len() - suffix];

    // Build full edit ops across the entire file: (DiffLineKind, old_no, new_no, text)
    let mut all_ops: Vec<DiffRenderLine> = Vec::with_capacity(old_lines.len() + new_lines.len());
    for (i, line) in old_lines.iter().take(prefix).enumerate() {
        all_ops.push(DiffRenderLine {
            kind: DiffLineKind::Context,
            old_no: Some(i + 1),
            new_no: Some(i + 1),
            text: (*line).to_owned(),
        });
    }

    let ops = myers_line_edits(old_mid, new_mid, MAX_D).unwrap_or_else(|| {
        std::iter::repeat_n(DiffLineKind::Deleted, old_mid.len())
            .chain(std::iter::repeat_n(DiffLineKind::Added, new_mid.len()))
            .collect()
    });
    let (mut i, mut j) = (0, 0);
    for kind in ops {
        let (old_no, new_no, text) = match kind {
            DiffLineKind::Context => {
                i += 1;
                j += 1;
                (Some(prefix + i), Some(prefix + j), old_mid[i - 1])
            }
            DiffLineKind::Deleted => {
                i += 1;
                (Some(prefix + i), None, old_mid[i - 1])
            }
            DiffLineKind::Added => {
                j += 1;
                (None, Some(prefix + j), new_mid[j - 1])
            }
            DiffLineKind::HunkHeader => unreachable!("edit scripts do not contain hunk headers"),
        };
        all_ops.push(DiffRenderLine { kind, old_no, new_no, text: text.to_owned() });
    }

    let old_tail_start = old_lines.len() - suffix;
    let new_tail_start = new_lines.len() - suffix;
    for i in 0..suffix {
        all_ops.push(DiffRenderLine {
            kind: DiffLineKind::Context,
            old_no: Some(old_tail_start + i + 1),
            new_no: Some(new_tail_start + i + 1),
            text: old_lines[old_tail_start + i].to_owned(),
        });
    }

    // Group non-context edits into hunks separated by > 2*CTX context lines
    let changed_indices: Vec<usize> = all_ops
        .iter()
        .enumerate()
        .filter_map(|(idx, op)| (op.kind != DiffLineKind::Context).then_some(idx))
        .collect();
    if changed_indices.is_empty() {
        return Vec::new();
    }

    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for ci in changed_indices {
        let start = ci.saturating_sub(CTX);
        let end = (ci + CTX + 1).min(all_ops.len());
        if let Some(last) = ranges.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
            continue;
        }
        ranges.push((start, end));
    }

    let mut out = Vec::new();
    let multi_hunk = ranges.len() > 1;
    for (start, end) in ranges {
        let slice = &all_ops[start..end];
        if multi_hunk {
            let old_start = slice.iter().find_map(|l| l.old_no).unwrap_or(1);
            let new_start = slice.iter().find_map(|l| l.new_no).unwrap_or(1);
            let old_cnt = slice.iter().filter(|l| l.old_no.is_some()).count();
            let new_cnt = slice.iter().filter(|l| l.new_no.is_some()).count();
            out.push(DiffRenderLine {
                kind: DiffLineKind::HunkHeader,
                old_no: None,
                new_no: None,
                text: format!("@@ -{old_start},{old_cnt} +{new_start},{new_cnt} @@"),
            });
        }
        out.extend(slice.iter().cloned());
    }
    out
}
