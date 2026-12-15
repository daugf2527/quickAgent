//! Custom storage root resolution, bootstrap pointer I/O, and safe data/DB/config migration.
//!
//! By default QuickAgent stores desktop state + SQLite DB under the OS user-data directory
//! (`%APPDATA%\com.grow.agent` on Windows) and kernel configuration (`providers.yml`,
//! `credentials.yaml`, skill packages) under `%APPDATA%\grow`.
//!
//! When a user sets a custom directory in General Settings (e.g. `D:\QuickAgentData`), a tiny
//! pointer file (`storage-root.json`) is kept in the OS default directory so future launches
//! locate the custom root immediately, while all SQLite databases, logs, configs, credentials,
//! skill packages, and desktop caches live inside the chosen folder:
//! - `<root>/workspace/.codex-workspace-mcp/codex_state.db`
//! - `<root>/config/{providers.yml, credentials.yaml, agent-generation.yml, ...}`
//! - `<root>/iced-prefs.json`, `sidebar-cache.json`, `downloads/`, `db-diagnostics/`

use super::strip_verbatim_prefix;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

const POINTER_FILE_NAME: &str = "storage-root.json";
const RUNTIME_PORT_FILE_NAME: &str = "runtime-port.json";
const ENV_DATA_DIR: &str = "QUICKAGENT_DATA_DIR";
const ENV_CONFIG_DIR: &str = "GROW_CONFIG_DIR";

static ACTIVE_DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct StoragePointerFile {
    #[serde(default)]
    data_dir: Option<String>,
}

/// Discovery metadata written by a running embedded QuickAgent desktop instance
/// so local MCP bridges and CLI helpers can find its ephemeral loopback port.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimePortFile {
    pub pid: u32,
    pub port: u16,
    pub base_url: String,
    pub workspace: String,
    pub started_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageMigrationOutcome {
    SwitchedToExisting { target: PathBuf },
    Migrated { target: PathBuf, files_copied: usize },
    ResetToDefault { default_dir: PathBuf },
}

/// Original OS-default QuickAgent desktop data directory (`com.grow.agent`).
pub fn default_desktop_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(appdata).join("com.grow.agent");
        }
        if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            return PathBuf::from(profile)
                .join("AppData")
                .join("Roaming")
                .join("com.grow.agent");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("com.grow.agent");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("com.grow.agent");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("com.grow.agent");
        }
    }
    std::env::temp_dir().join("com.grow.agent")
}

/// Original OS-default kernel configuration directory (`grow`).
pub fn default_kernel_config_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(appdata).join("grow");
        }
        if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            return PathBuf::from(profile)
                .join("AppData")
                .join("Roaming")
                .join("grow");
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("grow");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home).join(".config").join("grow");
        }
    }
    PathBuf::from(".config").join("grow")
}

/// Path to the small bootstrap pointer file in the OS default folder.
pub fn storage_pointer_path() -> PathBuf {
    default_desktop_data_dir().join(POINTER_FILE_NAME)
}

/// Normalize a user-provided directory string (strips `\\?\` prefix & trailing separators).
pub fn normalize_storage_dir_input(raw: &str) -> Option<PathBuf> {
    let cleaned = strip_verbatim_prefix(raw.trim());
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Preserve drive root like `D:\` or Unix root `/`, strip extra trailing slashes elsewhere.
    let stripped = if trimmed.len() > 1 {
        let s = trimmed.trim_end_matches(['/', '\\']);
        if s.len() == 2 && s.as_bytes()[1] == b':' {
            format!("{s}\\")
        } else if s.is_empty() {
            trimmed.to_owned()
        } else {
            s.to_owned()
        }
    } else {
        trimmed.to_owned()
    };
    Some(PathBuf::from(stripped))
}

fn read_pointer_file(pointer_path: &Path) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(pointer_path).ok()?;
    let parsed: StoragePointerFile = serde_json::from_str(&raw).ok()?;
    parsed.data_dir.as_deref().and_then(normalize_storage_dir_input)
}

fn write_pointer_file(pointer_path: &Path, dir: Option<&Path>) -> Result<()> {
    if let Some(parent) = pointer_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建引导配置目录失败: {}", parent.display()))?;
    }
    match dir {
        Some(target) => {
            let display = strip_verbatim_prefix(&target.to_string_lossy());
            let body = serde_json::to_string_pretty(&StoragePointerFile {
                data_dir: Some(display),
            })?;
            let tmp = pointer_path.with_extension("json.tmp");
            std::fs::write(&tmp, body)
                .with_context(|| format!("写入存储路径配置失败: {}", tmp.display()))?;
            if let Err(err) = std::fs::rename(&tmp, pointer_path) {
                let _ = std::fs::remove_file(pointer_path);
                std::fs::rename(&tmp, pointer_path)
                    .with_context(|| format!("保存存储路径配置失败: {err}"))?;
            }
        }
        None => {
            if pointer_path.exists() {
                std::fs::remove_file(pointer_path)
                    .with_context(|| format!("清除自定义存储路径配置失败: {}", pointer_path.display()))?;
            }
        }
    }
    Ok(())
}

/// Read the currently saved custom data directory from `storage-root.json` (if any).
pub fn configured_custom_data_dir() -> Option<PathBuf> {
    read_pointer_file(&storage_pointer_path())
}

/// Active desktop data directory for this running process (locked once on first access so
/// all files stay consistent within a session until restart).
pub fn desktop_data_dir() -> PathBuf {
    ACTIVE_DATA_DIR
        .get_or_init(|| {
            if let Some(env_val) = std::env::var(ENV_DATA_DIR)
                .ok()
                .and_then(|s| normalize_storage_dir_input(&s))
            {
                return env_val;
            }
            if let Some(custom) = configured_custom_data_dir() {
                return custom;
            }
            default_desktop_data_dir()
        })
        .clone()
}

/// Cross-platform folder for general-chat (`kind == "chat"`) generated assets.
/// Honors `GROW_CHAT_ASSETS_DIR`; defaults to `<desktop_data_dir>/workspace/chat-assets`.
pub fn chat_assets_dir() -> PathBuf {
    std::env::var_os("GROW_CHAT_ASSETS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| desktop_data_dir().join("workspace").join("chat-assets"))
}

/// Cross-platform persistent folder for imported Krita (`.bundle`/`.kpp`/`.gbr`/`.gih`)
/// and Photoshop (`.abr`) brush packs: `<desktop_data_dir>/design-brushes`.
pub fn design_brushes_dir() -> PathBuf {
    desktop_data_dir().join("design-brushes")
}

/// Active kernel configuration directory (`providers.yml`, `credentials.yaml`, skill packages).
///
/// - If `GROW_CONFIG_DIR` is explicitly set, honors it.
/// - If a custom `desktop_data_dir()` is active, places config in `<data_dir>/config`.
/// - Otherwise preserves the legacy default `<APPDATA>/grow` (or `~/.config/grow`).
pub fn desktop_config_dir() -> PathBuf {
    if let Some(env_val) = std::env::var(ENV_CONFIG_DIR)
        .ok()
        .and_then(|s| normalize_storage_dir_input(&s))
    {
        return env_val;
    }
    let active = desktop_data_dir();
    let default_dir = default_desktop_data_dir();
    if !paths_equivalent(&active, &default_dir) {
        return active.join("config");
    }
    default_kernel_config_dir()
}

/// Initialize process-level storage routing once at startup (MUST be called on the main thread
/// before spawning background threads or starting the embedded kernel).
pub fn init_process_storage_env() {
    let active = desktop_data_dir();
    let default_dir = default_desktop_data_dir();
    if !paths_equivalent(&active, &default_dir)
        && std::env::var_os(ENV_CONFIG_DIR)
            .filter(|v| !v.is_empty())
            .is_none()
    {
        let cfg = active.join("config");
        let _ = std::fs::create_dir_all(&cfg);
        // SAFETY: Called once at the very start of `main()` before any worker threads are spawned.
        unsafe {
            std::env::set_var(ENV_CONFIG_DIR, &cfg);
        }
    }
}

/// Clean display string for a path (strips Windows `\\?\` prefix).
pub fn display_storage_path(path: &Path) -> String {
    strip_verbatim_prefix(&path.to_string_lossy())
}

fn extract_port_from_base_url(base_url: &str) -> Option<u16> {
    let without_scheme = base_url
        .trim()
        .strip_prefix("http://")
        .or_else(|| base_url.trim().strip_prefix("https://"))
        .unwrap_or(base_url.trim());
    let authority = without_scheme.split('/').next()?;
    let port_str = if let Some(rest) = authority.strip_prefix('[') {
        rest.split_once("]:")?.1
    } else {
        authority.rsplit_once(':')?.1
    };
    port_str.parse::<u16>().ok().filter(|p| *p > 0)
}

fn write_runtime_port_to_path(path: &Path, info: &RuntimePortFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建运行端口目录失败: {}", parent.display()))?;
    }
    let body = serde_json::to_string_pretty(info)?;
    let tmp = path.with_extension(format!("json.{}.tmp", info.pid));
    std::fs::write(&tmp, body)
        .with_context(|| format!("写入运行端口文件失败: {}", tmp.display()))?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path)
            .with_context(|| format!("保存运行端口文件失败: {err}"))?;
    }
    Ok(())
}

fn remove_runtime_port_at_path_if_owned(path: &Path, owner_pid: u32) {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(parsed) = serde_json::from_str::<RuntimePortFile>(&raw) else {
        return;
    };
    if parsed.pid == owner_pid {
        let _ = std::fs::remove_file(path);
    }
}

/// Publish the running embedded kernel's loopback URL to `runtime-port.json`
/// so local MCP servers (e.g. Antigravity's `quickagent` bridge) can auto-discover it.
pub fn write_runtime_port_file(base_url: &str, workspace: &Path) {
    let Some(port) = extract_port_from_base_url(base_url) else {
        return;
    };
    let started_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let info = RuntimePortFile {
        pid: std::process::id(),
        port,
        base_url: base_url.trim_end_matches('/').to_owned(),
        workspace: display_storage_path(workspace),
        started_at,
    };
    let active = desktop_data_dir();
    let _ = write_runtime_port_to_path(&active.join(RUNTIME_PORT_FILE_NAME), &info);
    // Keep a mirror in the default OS data dir when the user migrated to a custom root
    // (skip when QUICKAGENT_DATA_DIR is explicitly overridden for isolated test instances).
    if std::env::var_os(ENV_DATA_DIR)
        .filter(|v| !v.is_empty())
        .is_none()
    {
        let default_dir = default_desktop_data_dir();
        if !paths_equivalent(&active, &default_dir) {
            let _ = write_runtime_port_to_path(&default_dir.join(RUNTIME_PORT_FILE_NAME), &info);
        }
    }
}

/// Remove `runtime-port.json` on clean exit if it still belongs to this process.
pub fn remove_runtime_port_file_if_owned() {
    let pid = std::process::id();
    let active = desktop_data_dir();
    remove_runtime_port_at_path_if_owned(&active.join(RUNTIME_PORT_FILE_NAME), pid);
    if std::env::var_os(ENV_DATA_DIR)
        .filter(|v| !v.is_empty())
        .is_none()
    {
        let default_dir = default_desktop_data_dir();
        if !paths_equivalent(&active, &default_dir) {
            remove_runtime_port_at_path_if_owned(&default_dir.join(RUNTIME_PORT_FILE_NAME), pid);
        }
    }
}

fn canonical_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let cleaned = strip_verbatim_prefix(&resolved.to_string_lossy());
    let mut normalized = cleaned.replace('\\', "/");
    while normalized.len() > 1 && normalized.ends_with('/') {
        if normalized.len() == 3 && normalized.as_bytes()[1] == b':' {
            break;
        }
        normalized.pop();
    }
    if cfg!(windows) {
        normalized.to_ascii_lowercase()
    } else {
        normalized
    }
}

pub(crate) fn paths_equivalent(a: &Path, b: &Path) -> bool {
    canonical_key(a) == canonical_key(b)
}

fn is_nested_path(parent: &Path, child: &Path) -> bool {
    let p = canonical_key(parent);
    let c = canonical_key(child);
    if p == c {
        return false;
    }
    let prefix = if p.ends_with('/') {
        p
    } else {
        format!("{p}/")
    };
    c.starts_with(&prefix)
}

fn is_absolute_user_path(path: &Path) -> bool {
    if path.is_absolute() {
        return true;
    }
    // Also recognize cross-platform Windows drive paths during tests on any OS.
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn has_existing_quickagent_data(dir: &Path) -> bool {
    dir.join("workspace")
        .join(".codex-workspace-mcp")
        .join("codex_state.db")
        .is_file()
        || dir.join("config").join("providers.yml").is_file()
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<usize> {
    if !src.exists() {
        return Ok(0);
    }
    std::fs::create_dir_all(dst)
        .with_context(|| format!("创建目标子目录失败: {}", dst.display()))?;
    let mut copied = 0usize;
    for entry in std::fs::read_dir(src)
        .with_context(|| format!("读取源目录失败: {}", src.display()))?
    {
        let Ok(entry) = entry else {
            continue;
        };
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();
        // Skip ephemeral lock / temp files and the bootstrap pointer itself.
        if name_str == POINTER_FILE_NAME
            || name_str.ends_with(".tmp")
            || name_str.ends_with(".lock")
        {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&file_name);
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            copied += copy_dir_recursive(&src_path, &dst_path)?;
        } else if meta.is_file() {
            if let Some(parent) = dst_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::copy(&src_path, &dst_path).is_ok() {
                copied += 1;
            }
        }
    }
    Ok(copied)
}

fn verify_writable_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("无法创建目标目录: {}", dir.display()))?;
    let probe = dir.join(".quickagent-write-probe.tmp");
    std::fs::write(&probe, b"ok")
        .with_context(|| format!("目标目录不可写: {}", dir.display()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// Core testable migration routine with explicit source/config/pointer paths.
pub(crate) fn apply_custom_data_dir_with(
    raw_target: &str,
    current_data_dir: &Path,
    current_config_dir: &Path,
    pointer_path: &Path,
) -> Result<StorageMigrationOutcome> {
    let Some(target) = normalize_storage_dir_input(raw_target) else {
        bail!("请输入有效的存储目录路径");
    };
    if !is_absolute_user_path(&target) {
        bail!("请填写绝对路径（例如 D:\\QuickAgentData）");
    }
    if target.components().any(|c| matches!(c, Component::ParentDir)) {
        bail!("目录路径不能包含相对跳转 `..`");
    }
    if paths_equivalent(&target, current_data_dir) {
        bail!("目标目录已是当前生效的数据目录");
    }
    if is_nested_path(current_data_dir, &target) || is_nested_path(&target, current_data_dir) {
        bail!("目标目录不能与当前数据目录互相嵌套");
    }
    if is_nested_path(current_config_dir, &target) || is_nested_path(&target, current_config_dir) {
        bail!("目标目录不能与当前配置目录互相嵌套");
    }

    verify_writable_dir(&target)?;

    if has_existing_quickagent_data(&target) {
        write_pointer_file(pointer_path, Some(&target))?;
        return Ok(StorageMigrationOutcome::SwitchedToExisting { target });
    }

    let mut files_copied = 0usize;
    // 1. Copy SQLite DB, logs, and runtime workspace state
    files_copied += copy_dir_recursive(&current_data_dir.join("workspace"), &target.join("workspace"))?;
    // 2. Copy providers.yml, credentials.yaml, agent-generation.yml, and installed skill packages
    files_copied += copy_dir_recursive(current_config_dir, &target.join("config"))?;
    // 3. Copy desktop preferences, sidebar fast-start cache, and diagnostics
    for fname in ["iced-prefs.json", "sidebar-cache.json"] {
        let src = current_data_dir.join(fname);
        if src.is_file() && std::fs::copy(&src, target.join(fname)).is_ok() {
            files_copied += 1;
        }
    }
    files_copied += copy_dir_recursive(
        &current_data_dir.join("db-diagnostics"),
        &target.join("db-diagnostics"),
    )?;

    write_pointer_file(pointer_path, Some(&target))?;
    Ok(StorageMigrationOutcome::Migrated {
        target,
        files_copied,
    })
}

/// Apply a user-selected custom data directory, migrating existing DB + config + prefs safely.
pub fn apply_custom_data_dir(raw_target: &str) -> Result<StorageMigrationOutcome> {
    let active_data = desktop_data_dir();
    let active_config = desktop_config_dir();
    let pointer = storage_pointer_path();
    apply_custom_data_dir_with(raw_target, &active_data, &active_config, &pointer)
}

/// Clear the custom storage root pointer so future launches use the OS default directory again.
/// Existing data in the custom folder is preserved untouched.
pub fn reset_custom_data_dir() -> Result<StorageMigrationOutcome> {
    write_pointer_file(&storage_pointer_path(), None)?;
    Ok(StorageMigrationOutcome::ResetToDefault {
        default_dir: default_desktop_data_dir(),
    })
}

/// Relaunch the current `quickagent-iced` binary so a newly applied storage root takes effect.
pub fn relaunch_current_app() -> Result<()> {
    let exe = std::env::current_exe().context("无法定位当前可执行文件路径")?;
    let mut cmd = std::process::Command::new(exe);
    // Clear inherited process-level override so the relaunched process reads the new storage-root.json.
    cmd.env_remove(ENV_CONFIG_DIR);
    crate::gpu_guard::reset_command(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.spawn().context("重新启动 QuickAgent 失败")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_storage_dir_handles_verbatim_windows_and_slashes() {
        let p1 = normalize_storage_dir_input(r"\\?\D:\QuickAgentData\").unwrap();
        assert_eq!(p1, PathBuf::from(r"D:\QuickAgentData"));

        let p2 = normalize_storage_dir_input("  D:/QuickAgent/Data/  ").unwrap();
        assert_eq!(p2, PathBuf::from("D:/QuickAgent/Data"));

        let root = normalize_storage_dir_input(r"D:\").unwrap();
        assert_eq!(root, PathBuf::from(r"D:\"));

        assert!(normalize_storage_dir_input("   ").is_none());
    }

    #[test]
    fn migration_copies_db_config_and_prefs_and_writes_pointer() {
        let tmp = tempfile::tempdir().unwrap();
        let src_data = tmp.path().join("old_data");
        let src_cfg = tmp.path().join("old_cfg");
        let dst_data = tmp.path().join("new_data");
        let pointer = tmp.path().join("bootstrap").join(POINTER_FILE_NAME);

        std::fs::create_dir_all(src_data.join("workspace").join(".codex-workspace-mcp")).unwrap();
        std::fs::write(
            src_data
                .join("workspace")
                .join(".codex-workspace-mcp")
                .join("codex_state.db"),
            b"sqlite-bytes",
        )
        .unwrap();
        std::fs::write(src_data.join("iced-prefs.json"), b"{\"dark\":true}").unwrap();
        std::fs::create_dir_all(&src_cfg).unwrap();
        std::fs::write(src_cfg.join("providers.yml"), b"providers: []").unwrap();
        std::fs::write(src_cfg.join("credentials.yaml"), b"keys: {}").unwrap();

        let outcome = apply_custom_data_dir_with(
            &dst_data.to_string_lossy(),
            &src_data,
            &src_cfg,
            &pointer,
        )
        .unwrap();

        match outcome {
            StorageMigrationOutcome::Migrated {
                target,
                files_copied,
            } => {
                assert_eq!(target, dst_data);
                assert!(files_copied >= 4);
            }
            other => panic!("expected Migrated, got {other:?}"),
        }

        assert_eq!(
            std::fs::read(
                dst_data
                    .join("workspace")
                    .join(".codex-workspace-mcp")
                    .join("codex_state.db")
            )
            .unwrap(),
            b"sqlite-bytes"
        );
        assert_eq!(
            std::fs::read(dst_data.join("config").join("providers.yml")).unwrap(),
            b"providers: []"
        );
        assert_eq!(
            std::fs::read(dst_data.join("config").join("credentials.yaml")).unwrap(),
            b"keys: {}"
        );
        assert_eq!(
            std::fs::read(dst_data.join("iced-prefs.json")).unwrap(),
            b"{\"dark\":true}"
        );
        assert_eq!(read_pointer_file(&pointer), Some(dst_data));
    }

    #[test]
    fn switching_to_existing_data_dir_does_not_overwrite() {
        let tmp = tempfile::tempdir().unwrap();
        let src_data = tmp.path().join("old_data");
        let src_cfg = tmp.path().join("old_cfg");
        let existing = tmp.path().join("existing_data");
        let pointer = tmp.path().join("bootstrap").join(POINTER_FILE_NAME);

        std::fs::create_dir_all(&src_data).unwrap();
        std::fs::create_dir_all(&src_cfg).unwrap();
        std::fs::write(src_cfg.join("providers.yml"), b"OLD").unwrap();

        std::fs::create_dir_all(existing.join("config")).unwrap();
        std::fs::write(existing.join("config").join("providers.yml"), b"KEEP_ME").unwrap();

        let outcome = apply_custom_data_dir_with(
            &existing.to_string_lossy(),
            &src_data,
            &src_cfg,
            &pointer,
        )
        .unwrap();

        assert_eq!(
            outcome,
            StorageMigrationOutcome::SwitchedToExisting {
                target: existing.clone()
            }
        );
        assert_eq!(
            std::fs::read(existing.join("config").join("providers.yml")).unwrap(),
            b"KEEP_ME"
        );
        assert_eq!(read_pointer_file(&pointer), Some(existing));
    }

    #[test]
    fn rejects_nested_or_identical_target_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let src_data = tmp.path().join("cur_data");
        let src_cfg = tmp.path().join("cur_cfg");
        let pointer = tmp.path().join("bootstrap").join(POINTER_FILE_NAME);
        std::fs::create_dir_all(&src_data).unwrap();
        std::fs::create_dir_all(&src_cfg).unwrap();

        let same_err = apply_custom_data_dir_with(
            &src_data.to_string_lossy(),
            &src_data,
            &src_cfg,
            &pointer,
        )
        .unwrap_err();
        assert!(same_err.to_string().contains("已是当前生效"));

        let nested = src_data.join("sub");
        let nested_err = apply_custom_data_dir_with(
            &nested.to_string_lossy(),
            &src_data,
            &src_cfg,
            &pointer,
        )
        .unwrap_err();
        assert!(nested_err.to_string().contains("嵌套"));
    }

    #[test]
    fn extract_port_from_base_url_parses_loopback_urls() {
        assert_eq!(extract_port_from_base_url("http://127.0.0.1:41235"), Some(41235));
        assert_eq!(extract_port_from_base_url("http://localhost:8080/"), Some(8080));
        assert_eq!(extract_port_from_base_url("http://[::1]:55123/agent"), Some(55123));
        assert_eq!(extract_port_from_base_url("http://127.0.0.1:0"), None);
        assert_eq!(extract_port_from_base_url("invalid"), None);
    }

    #[test]
    fn runtime_port_file_write_and_owned_cleanup() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(RUNTIME_PORT_FILE_NAME);
        let info = RuntimePortFile {
            pid: 4242,
            port: 39123,
            base_url: "http://127.0.0.1:39123".to_owned(),
            workspace: display_storage_path(Path::new(r"\\?\C:\QuickAgent\workspace")),
            started_at: 1_797_000_000,
        };
        write_runtime_port_to_path(&path, &info).unwrap();
        let loaded: RuntimePortFile =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded, info);
        assert_eq!(loaded.workspace, r"C:\QuickAgent\workspace");

        // Another PID must not delete our port file.
        remove_runtime_port_at_path_if_owned(&path, 9999);
        assert!(path.exists());

        // Our own PID cleans it up.
        remove_runtime_port_at_path_if_owned(&path, 4242);
        assert!(!path.exists());
    }
}
