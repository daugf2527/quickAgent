//! Cross-platform asset download manager (generated images, PPTX, Markdown, Word, Excel, PDF, etc.).

use super::{
    KernelClient, desktop_data_dir, parse_local_file_link, resolve_preview_image_path,
    strip_verbatim_prefix,
};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

impl DownloadAssetSource {
    pub(crate) fn image_address(&self, client: Option<&KernelClient>) -> String {
        match self {
            Self::LocalFile { path, .. } => strip_verbatim_prefix(&path.to_string_lossy()),
            Self::WorkspaceFile { workspace_root, path, .. } => {
                resolve_local_workspace_asset(workspace_root, path)
                    .and_then(|local| local.canonicalize().ok())
                    .map(|p| strip_verbatim_prefix(&p.to_string_lossy()))
                    .unwrap_or_else(|| strip_verbatim_prefix(path))
            }
            Self::VisualArtifact { task_id, artifact_id, .. } => {
                let base = client.map_or("", |c| c.base_url.trim_end_matches('/'));
                format!("{base}/agent/tasks/{task_id}/visual-artifacts/{artifact_id}/image")
            }
            Self::KernelUrl { url, .. } => url.clone(),
        }
    }
}

/// Describes any AI-generated or workspace asset that can be downloaded to the user's download folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadAssetSource {
    /// Already present on local disk (e.g. cached visual artifact, Office studio file, preview image).
    LocalFile {
        path: PathBuf,
        suggested_name: Option<String>,
    },
    /// Kernel visual artifact (`/agent/tasks/{task_id}/visual-artifacts/{artifact_id}/image`).
    VisualArtifact {
        task_id: String,
        artifact_id: String,
        suggested_name: Option<String>,
    },
    /// Workspace-relative or absolute file reference (copied locally when reachable, else fetched from kernel).
    WorkspaceFile {
        workspace_root: String,
        task_id: Option<String>,
        path: String,
        suggested_name: Option<String>,
    },
    /// Kernel-served relative/absolute URL (e.g. `/agent/tasks/{tid}/attachments/{aid}/download`).
    KernelUrl {
        url: String,
        suggested_name: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedAsset {
    pub saved_path: PathBuf,
    pub download_dir: PathBuf,
    pub file_name: String,
    pub already_in_dir: bool,
}

fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(strip_verbatim_prefix(&profile.to_string_lossy())));
        }
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(strip_verbatim_prefix(&home.to_string_lossy())));
    }
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_xdg_download_dir(home: &Path) -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("XDG_DOWNLOAD_DIR").filter(|v| !v.is_empty()) {
        let raw = explicit.to_string_lossy();
        let trimmed = raw.trim().trim_matches('"');
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let dirs_file = config_home.join("user-dirs.dirs");
    let content = std::fs::read_to_string(dirs_file).ok()?;
    parse_xdg_download_dir(&content, home)
}

fn parse_xdg_download_dir(content: &str, home: &Path) -> Option<PathBuf> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("XDG_DOWNLOAD_DIR=") else {
            continue;
        };
        let unquoted = rest.trim().trim_matches('"').trim_matches('\'');
        if unquoted.is_empty() {
            continue;
        }
        if let Some(suffix) = unquoted.strip_prefix("$HOME/") {
            return Some(home.join(suffix));
        }
        if unquoted == "$HOME" {
            return Some(home.to_path_buf());
        }
        let p = PathBuf::from(unquoted);
        if p.is_absolute() {
            return Some(p);
        }
    }
    None
}

/// Cross-platform OS default Downloads directory (Linux / macOS / Windows).
pub fn default_download_dir() -> PathBuf {
    if let Some(home) = user_home_dir() {
        #[cfg(all(unix, not(target_os = "macos")))]
        if let Some(xdg_dir) = linux_xdg_download_dir(&home) {
            return PathBuf::from(strip_verbatim_prefix(&xdg_dir.to_string_lossy()));
        }
        return PathBuf::from(strip_verbatim_prefix(
            &home.join("Downloads").to_string_lossy(),
        ));
    }
    PathBuf::from(strip_verbatim_prefix(
        &desktop_data_dir().join("downloads").to_string_lossy(),
    ))
}

/// Resolve user-configured download directory (supporting `~` expansion and Windows `\\?\` stripping),
/// falling back to `default_download_dir()` when blank.
pub fn effective_download_dir(configured: Option<&str>) -> PathBuf {
    let raw = configured.map(str::trim).unwrap_or("");
    if raw.is_empty() {
        return default_download_dir();
    }
    let clean = strip_verbatim_prefix(raw);
    if let Some(home) = user_home_dir() {
        if clean == "~" {
            return home;
        }
        if let Some(rest) = clean.strip_prefix("~/").or_else(|| clean.strip_prefix("~\\")) {
            let joined = home.join(rest.replace('\\', "/"));
            return PathBuf::from(strip_verbatim_prefix(&joined.to_string_lossy()));
        }
    }
    PathBuf::from(clean)
}

/// Detect standard image file extension from magic bytes (PNG / JPEG / WebP / GIF / BMP / SVG).
pub fn detect_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("png");
    }
    if bytes.len() >= 3 && bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Some("gif");
    }
    if bytes.len() >= 2 && bytes.starts_with(b"BM") {
        return Some("bmp");
    }
    let head_len = bytes.len().min(512);
    if let Ok(head) = std::str::from_utf8(&bytes[..head_len]) {
        let lower = head.trim_start().to_ascii_lowercase();
        if lower.starts_with("<svg") || (lower.starts_with("<?xml") && lower.contains("<svg")) {
            return Some("svg");
        }
    }
    None
}

/// Sanitize a candidate filename across Windows / macOS / Linux.
pub fn sanitize_download_filename(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = if without_fragment.contains("://")
        || without_fragment.starts_with('/')
        || without_fragment.split_once('?').is_some_and(|(_, q)| q.contains('='))
    {
        without_fragment.split('?').next().unwrap_or(without_fragment)
    } else {
        without_fragment
    };
    let leaf = without_query
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim();

    let mut out = String::with_capacity(leaf.len());
    for ch in leaf.chars() {
        let forbidden = matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || ch.is_control();
        out.push(if forbidden { '_' } else { ch });
    }
    let cleaned = out.trim().trim_end_matches(['.', ' ']).to_owned();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        fallback.to_owned()
    } else {
        cleaned
    }
}

fn is_generic_image_label(name: &str) -> bool {
    matches!(
        name.trim(),
        "" | "图片" | "图片预览" | "生成的图片" | "image" | "Image" | "screenshot"
    )
}

fn ensure_extension(filename: String, fallback_ext: Option<&str>) -> String {
    let has_ext = Path::new(&filename)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| !e.is_empty() && e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()));
    if has_ext {
        return filename;
    }
    if let Some(ext) = fallback_ext.filter(|e| !e.is_empty()) {
        format!("{filename}.{ext}")
    } else {
        filename
    }
}

/// Compute a collision-free destination path inside `dir` (`foo.png` -> `foo (1).png` -> `foo (2).png`).
pub fn unique_destination_path(dir: &Path, filename: &str) -> PathBuf {
    let safe = sanitize_download_filename(filename, "asset");
    let first = dir.join(&safe);
    if !first.exists() {
        return first;
    }
    let path = Path::new(&safe);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&safe);
    let ext = path.extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty());

    for n in 1..=9999u32 {
        let candidate_name = match ext {
            Some(e) => format!("{stem} ({n}).{e}"),
            None => format!("{stem} ({n})"),
        };
        let candidate = dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    match ext {
        Some(e) => dir.join(format!("{stem}_{ts}.{e}")),
        None => dir.join(format!("{stem}_{ts}")),
    }
}

fn same_canonical_dir(a: &Path, b: &Path) -> bool {
    let ca = a.canonicalize().unwrap_or_else(|_| a.to_path_buf());
    let cb = b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
    let sa = strip_verbatim_prefix(&ca.to_string_lossy()).replace('\\', "/");
    let sb = strip_verbatim_prefix(&cb.to_string_lossy()).replace('\\', "/");
    if cfg!(windows) {
        sa.eq_ignore_ascii_case(&sb)
    } else {
        sa == sb
    }
}

fn resolve_local_workspace_asset(workspace_root: &str, raw_path: &str) -> Option<PathBuf> {
    let parsed = parse_local_file_link(raw_path, workspace_root);
    let clean_rel = parsed
        .as_ref()
        .map(|p| p.path.as_str())
        .unwrap_or(raw_path.trim());
    let clean_rel = strip_verbatim_prefix(clean_rel);
    let direct = PathBuf::from(&clean_rel);
    if direct.is_file() {
        return Some(direct);
    }
    if !workspace_root.trim().is_empty() {
        let joined = PathBuf::from(strip_verbatim_prefix(workspace_root.trim())).join(&clean_rel);
        if joined.is_file() {
            return Some(joined);
        }
    }
    resolve_preview_image_path(
        (!workspace_root.trim().is_empty()).then_some(workspace_root),
        &clean_rel,
    )
    .filter(|p| p.is_file())
}

fn copy_local_file_to_dir(
    src_path: &Path,
    target_dir: &Path,
    suggested_name: Option<&str>,
) -> Result<DownloadedAsset> {
    if !src_path.is_file() {
        bail!(
            "源文件不存在或无法读取：{}",
            strip_verbatim_prefix(&src_path.to_string_lossy())
        );
    }
    std::fs::create_dir_all(target_dir)
        .with_context(|| format!("创建下载目录失败：{}", target_dir.display()))?;

    let src_name = src_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("asset");
    let src_ext = src_path.extension().and_then(|e| e.to_str());
    let detected_ext = if src_ext.is_none() {
        std::fs::read(src_path)
            .ok()
            .and_then(|b| detect_image_ext(&b))
    } else {
        None
    };

    let raw_name = suggested_name
        .map(str::trim)
        .filter(|s| !s.is_empty() && !is_generic_image_label(s))
        .unwrap_or(src_name);
    let safe_name = ensure_extension(
        sanitize_download_filename(raw_name, src_name),
        src_ext.or(detected_ext),
    );

    if let Some(src_parent) = src_path.parent()
        && same_canonical_dir(src_parent, target_dir)
        && src_name == safe_name
    {
        let saved_path = PathBuf::from(strip_verbatim_prefix(&src_path.to_string_lossy()));
        return Ok(DownloadedAsset {
            saved_path,
            download_dir: PathBuf::from(strip_verbatim_prefix(&target_dir.to_string_lossy())),
            file_name: safe_name,
            already_in_dir: true,
        });
    }

    let dest = unique_destination_path(target_dir, &safe_name);
    std::fs::copy(src_path, &dest)
        .with_context(|| format!("复制文件到 {} 失败", dest.display()))?;
    let final_name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&safe_name)
        .to_owned();
    Ok(DownloadedAsset {
        saved_path: PathBuf::from(strip_verbatim_prefix(&dest.to_string_lossy())),
        download_dir: PathBuf::from(strip_verbatim_prefix(&target_dir.to_string_lossy())),
        file_name: final_name,
        already_in_dir: false,
    })
}

fn write_bytes_to_dir(
    bytes: &[u8],
    target_dir: &Path,
    candidate_name: &str,
    fallback_ext: Option<&str>,
) -> Result<DownloadedAsset> {
    if bytes.is_empty() {
        bail!("下载内容为空");
    }
    std::fs::create_dir_all(target_dir)
        .with_context(|| format!("创建下载目录失败：{}", target_dir.display()))?;
    let detected = detect_image_ext(bytes);
    let safe_name = ensure_extension(
        sanitize_download_filename(candidate_name, "asset"),
        detected.or(fallback_ext),
    );
    let dest = unique_destination_path(target_dir, &safe_name);
    std::fs::write(&dest, bytes)
        .with_context(|| format!("写入下载文件 {} 失败", dest.display()))?;
    let final_name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&safe_name)
        .to_owned();
    Ok(DownloadedAsset {
        saved_path: PathBuf::from(strip_verbatim_prefix(&dest.to_string_lossy())),
        download_dir: PathBuf::from(strip_verbatim_prefix(&target_dir.to_string_lossy())),
        file_name: final_name,
        already_in_dir: false,
    })
}

/// Download any supported asset source into `target_dir`.
pub fn download_asset(
    client: Option<&KernelClient>,
    target_dir: &Path,
    source: &DownloadAssetSource,
) -> Result<DownloadedAsset> {
    match source {
        DownloadAssetSource::LocalFile {
            path,
            suggested_name,
        } => {
            let clean = PathBuf::from(strip_verbatim_prefix(&path.to_string_lossy()));
            copy_local_file_to_dir(&clean, target_dir, suggested_name.as_deref())
        }
        DownloadAssetSource::VisualArtifact {
            task_id,
            artifact_id,
            suggested_name,
        } => {
            let direct = PathBuf::from(strip_verbatim_prefix(artifact_id));
            if direct.is_file() {
                return copy_local_file_to_dir(&direct, target_dir, suggested_name.as_deref());
            }
            let client = client.context("服务未连接，无法下载生成的图片")?;
            let cached = client.download_visual_artifact_to_cache(task_id, artifact_id)?;
            let bytes = std::fs::read(&cached)?;
            let ext = detect_image_ext(&bytes).unwrap_or("png");
            let base = suggested_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_generic_image_label(s))
                .unwrap_or(artifact_id.as_str());
            write_bytes_to_dir(&bytes, target_dir, base, Some(ext))
        }
        DownloadAssetSource::WorkspaceFile {
            workspace_root,
            task_id,
            path,
            suggested_name,
        } => {
            if let Some(local) = resolve_local_workspace_asset(workspace_root, path) {
                return copy_local_file_to_dir(&local, target_dir, suggested_name.as_deref());
            }
            let client = client.context("文件不在本地工作区且服务未连接，无法下载")?;
            let tid = task_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .context("无法定位文件：请先打开对应会话")?;
            let parsed = parse_local_file_link(path, workspace_root);
            let rel = parsed.as_ref().map(|p| p.path.as_str()).unwrap_or(path.as_str());
            let bytes = client.download_workspace_file_bytes(tid, rel)?;
            let fallback_name = Path::new(rel)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("file");
            let name = suggested_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_name);
            let fallback_ext = Path::new(rel).extension().and_then(|e| e.to_str());
            write_bytes_to_dir(&bytes, target_dir, name, fallback_ext)
        }
        DownloadAssetSource::KernelUrl {
            url,
            suggested_name,
        } => {
            let client = client.context("服务未连接，无法下载该文件")?;
            let bytes = client.download_kernel_url_bytes(url)?;
            let fallback_name = url
                .rsplit('/')
                .next()
                .and_then(|seg| seg.split('?').next())
                .filter(|s| !s.is_empty() && *s != "download" && *s != "image")
                .unwrap_or("asset");
            let name = suggested_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_generic_image_label(s))
                .unwrap_or(fallback_name);
            write_bytes_to_dir(&bytes, target_dir, name, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_menu_addresses_keep_paths_and_visual_routes_distinct() {
        let local = DownloadAssetSource::LocalFile {
            path: PathBuf::from(r"\\?\D:\预览\icon.png"), suggested_name: None,
        };
        assert_eq!(local.image_address(None), r"D:\预览\icon.png");
        let remote = DownloadAssetSource::VisualArtifact {
            task_id: "task-a".into(), artifact_id: "visual-b".into(), suggested_name: None,
        };
        assert_eq!(remote.image_address(None), "/agent/tasks/task-a/visual-artifacts/visual-b/image");
    }

    #[test]
    fn sanitize_and_deduplicate_filenames_cross_platform() {
        assert_eq!(
            sanitize_download_filename(r"C:\tmp\report:v1?.pptx#L10", "fallback.pptx"),
            "report_v1_.pptx"
        );
        assert_eq!(sanitize_download_filename("   ...  ", "asset.png"), "asset.png");
        assert_eq!(
            sanitize_download_filename("目录/产品方案.md", "doc.md"),
            "产品方案.md"
        );

        let dir = tempfile::tempdir().unwrap();
        let first = unique_destination_path(dir.path(), "deck.pptx");
        assert_eq!(first.file_name().and_then(|s| s.to_str()), Some("deck.pptx"));
        std::fs::write(&first, b"v1").unwrap();

        let second = unique_destination_path(dir.path(), "deck.pptx");
        assert_eq!(
            second.file_name().and_then(|s| s.to_str()),
            Some("deck (1).pptx")
        );
        std::fs::write(&second, b"v2").unwrap();

        let third = unique_destination_path(dir.path(), "deck.pptx");
        assert_eq!(
            third.file_name().and_then(|s| s.to_str()),
            Some("deck (2).pptx")
        );
    }

    #[test]
    fn detect_image_extensions_from_magic_bytes() {
        assert_eq!(
            detect_image_ext(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00]),
            Some("png")
        );
        assert_eq!(detect_image_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(detect_image_ext(b"RIFF1234WEBP...."), Some("webp"));
        assert_eq!(detect_image_ext(b"GIF89a..."), Some("gif"));
        assert_eq!(detect_image_ext(b"<svg xmlns='http://www.w3.org/2000/svg'></svg>"), Some("svg"));
        assert_eq!(detect_image_ext(b"# plain markdown"), None);
    }

    #[test]
    fn effective_download_dir_strips_windows_verbatim_and_parses_xdg() {
        let dir = effective_download_dir(Some(r"\\?\C:\Users\demo\Exports"));
        assert!(!dir.to_string_lossy().starts_with(r"\\?\"));
        assert!(dir.to_string_lossy().contains("Exports"));

        let parsed = parse_xdg_download_dir(
            "# comment\nXDG_DOWNLOAD_DIR=\"$HOME/下载\"\n",
            Path::new("/home/alice"),
        );
        assert_eq!(parsed, Some(PathBuf::from("/home/alice/下载")));
    }

    #[test]
    fn download_local_and_workspace_assets_preserve_bytes_and_skip_self_copy() {
        let ws = tempfile::tempdir().unwrap();
        let dl = tempfile::tempdir().unwrap();

        let ppt = ws.path().join("slides").join("q4.pptx");
        std::fs::create_dir_all(ppt.parent().unwrap()).unwrap();
        std::fs::write(&ppt, b"PK\x03\x04dummy-pptx-bytes").unwrap();

        let md = ws.path().join("docs").join("summary.md");
        std::fs::create_dir_all(md.parent().unwrap()).unwrap();
        std::fs::write(&md, "# Report\nDone.\n").unwrap();

        // Download PPT via workspace relative path with Windows slashes
        let r1 = download_asset(
            None,
            dl.path(),
            &DownloadAssetSource::WorkspaceFile {
                workspace_root: ws.path().to_string_lossy().into_owned(),
                task_id: None,
                path: r"slides\q4.pptx".into(),
                suggested_name: None,
            },
        )
        .unwrap();
        assert!(!r1.already_in_dir);
        assert_eq!(r1.file_name, "q4.pptx");
        assert_eq!(std::fs::read(&r1.saved_path).unwrap(), b"PK\x03\x04dummy-pptx-bytes");

        // Second download of same asset deduplicates cleanly instead of clobbering
        let r2 = download_asset(
            None,
            dl.path(),
            &DownloadAssetSource::WorkspaceFile {
                workspace_root: ws.path().to_string_lossy().into_owned(),
                task_id: None,
                path: "slides/q4.pptx".into(),
                suggested_name: None,
            },
        )
        .unwrap();
        assert_eq!(r2.file_name, "q4 (1).pptx");

        // Downloading a file already sitting in target_dir detects same dir and does not duplicate
        let r3 = download_asset(
            None,
            dl.path(),
            &DownloadAssetSource::LocalFile {
                path: r1.saved_path.clone(),
                suggested_name: None,
            },
        )
        .unwrap();
        assert!(r3.already_in_dir);
        assert_eq!(r3.saved_path, r1.saved_path);

        // Download Markdown with #L1-L5 line fragment
        let r4 = download_asset(
            None,
            dl.path(),
            &DownloadAssetSource::WorkspaceFile {
                workspace_root: ws.path().to_string_lossy().into_owned(),
                task_id: None,
                path: "docs/summary.md#L1-L5".into(),
                suggested_name: None,
            },
        )
        .unwrap();
        assert_eq!(r4.file_name, "summary.md");
        assert_eq!(std::fs::read_to_string(&r4.saved_path).unwrap(), "# Report\nDone.\n");
    }
}
