//! Native built-in plugin integrating our pure-CPU 3x6 Smart Code Search & Continual
//! Dynamic Post-Training engine (`bert-simple` / `hermitCrab`) directly into QuickAgent.
//!
//! Multi-tier zero-friction transport (Linux / Windows / macOS):
//!   1. Fast path: localhost HTTP to running daemon (default `http://127.0.0.1:8765`, ~20 ms).
//!   2. Managed local daemon (auto-starts once, reaped on unmount & auto-exits via `--parent-pid`):
//!      - Bundled standalone binary `engines/smart_search/bin/smart-search-engine[.exe]` (zero Python).
//!      - Dev checkout `smart_search_engine_entry.py --serve` using repo `.venv` Python when present.
//!   3. One-shot CLI fallback (`smart-search-engine --cli` or dev Python CLI).

use crate::server::{
    builtin_plugins::ToolHandler,
    plugin_protocol::{NativeContributions, NativeTool, ToolPermission},
    skill_packages::Package,
};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::io::AsyncWriteExt;

const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:8765";
const STANDALONE_ENTRY_SCRIPT: &str = "smart_search_engine_entry.py";
const LEGACY_CLI_SCRIPT: &str = "code_blueprint_cli.py";
const SIBLING_REPO_NAMES: &[&str] = &["hermitCrab", "bert-simple"];

struct ManagedDaemon {
    key: String,
    endpoint: String,
    transport: &'static str,
    child: tokio::process::Child,
}

static MANAGED_DAEMON: OnceLock<tokio::sync::Mutex<Option<ManagedDaemon>>> = OnceLock::new();
static HTTP_CLIENT_LOOPBACK_FAST: OnceLock<reqwest::Client> = OnceLock::new();
static HTTP_CLIENT_EXTERNAL_FAST: OnceLock<reqwest::Client> = OnceLock::new();
static HTTP_CLIENT_MANAGED: OnceLock<reqwest::Client> = OnceLock::new();
static HTTP_CLIENT_HEALTH: OnceLock<reqwest::Client> = OnceLock::new();

#[derive(Debug, Clone, Default, Deserialize)]
struct SmartSearchConfig {
    endpoint: Option<String>,
    engine_bin: Option<String>,
    brain_dir: Option<String>,
    seed_dir: Option<String>,
    cli_script: Option<String>,
    python: Option<String>,
    repo_dir: Option<String>,
}

fn load_config(workspace_root: &Path) -> SmartSearchConfig {
    let cfg_path = workspace_root.join(".quickagent/smart-search.json");
    let mut cfg = std::fs::read_to_string(&cfg_path)
        .ok()
        .and_then(|s| serde_json::from_str::<SmartSearchConfig>(&s).ok())
        .unwrap_or_default();
    if let Ok(ep) = std::env::var("SMART_SEARCH_URL")
        && !ep.trim().is_empty()
    {
        cfg.endpoint = Some(ep.trim().to_owned());
    }
    if let Ok(bin) = std::env::var("SMART_SEARCH_BIN")
        && !bin.trim().is_empty()
    {
        cfg.engine_bin = Some(bin.trim().to_owned());
    }
    if let Ok(bd) = std::env::var("SMART_SEARCH_BRAIN_DIR")
        && !bd.trim().is_empty()
    {
        cfg.brain_dir = Some(bd.trim().to_owned());
    }
    if let Ok(sd) = std::env::var("SMART_SEARCH_SEED_DIR")
        && !sd.trim().is_empty()
    {
        cfg.seed_dir = Some(sd.trim().to_owned());
    }
    if let Ok(cli) = std::env::var("SMART_SEARCH_CLI")
        && !cli.trim().is_empty()
    {
        cfg.cli_script = Some(cli.trim().to_owned());
    }
    if let Ok(py) = std::env::var("SMART_SEARCH_PYTHON")
        && !py.trim().is_empty()
    {
        cfg.python = Some(py.trim().to_owned());
    }
    if let Ok(repo) = std::env::var("SMART_SEARCH_REPO")
        && !repo.trim().is_empty()
    {
        cfg.repo_dir = Some(repo.trim().to_owned());
    }
    cfg
}

pub(crate) fn engine_binary_name() -> &'static str {
    if cfg!(windows) {
        "smart-search-engine.exe"
    } else {
        "smart-search-engine"
    }
}

pub(crate) fn default_user_brain_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA")
            && !appdata.trim().is_empty()
        {
            return crate::tools::file_edit::strip_verbatim_prefix(Path::new(&appdata))
                .join("QuickAgent")
                .join("smart_search_brain");
        }
        if let Ok(profile) = std::env::var("USERPROFILE")
            && !profile.trim().is_empty()
        {
            return crate::tools::file_edit::strip_verbatim_prefix(Path::new(&profile))
                .join(".quickagent")
                .join("smart_search_brain");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("QuickAgent")
                .join("smart_search_brain");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg)
                .join("quickagent")
                .join("smart_search_brain");
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("quickagent")
                .join("smart_search_brain");
        }
    }
    std::env::temp_dir().join("quickagent_smart_search_brain")
}

fn resolve_config_path(raw: &str, workspace_root: &Path) -> PathBuf {
    let trimmed = raw.trim();
    let stripped = crate::tools::file_edit::strip_verbatim_prefix(Path::new(trimmed));
    if stripped.is_absolute() {
        stripped
    } else {
        crate::tools::file_edit::strip_verbatim_prefix(&workspace_root.join(stripped))
    }
}

fn resolve_brain_dir(cfg: &SmartSearchConfig, workspace_root: &Path) -> PathBuf {
    cfg.brain_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| resolve_config_path(s, workspace_root))
        .unwrap_or_else(default_user_brain_dir)
}

fn find_bundled_engine_bin(cfg: &SmartSearchConfig, workspace_root: &Path) -> Option<PathBuf> {
    if let Some(explicit) = cfg.engine_bin.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let p = resolve_config_path(explicit, workspace_root);
        if p.is_file() {
            return Some(p);
        }
    }
    let bin_name = engine_binary_name();
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        roots.push(crate::tools::file_edit::strip_verbatim_prefix(dir));
    }
    roots.push(crate::tools::file_edit::strip_verbatim_prefix(&crate::resources::root()));

    for base in roots {
        let candidates = [
            base.join("engines").join("smart_search").join("bin").join(bin_name),
            base.join("bundled_plugins").join("smart_search").join("bin").join(bin_name),
            base.join(bin_name),
        ];
        for cand in candidates {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn find_seed_brain_dir(cfg: &SmartSearchConfig, workspace_root: &Path, engine_bin: &Path) -> Option<PathBuf> {
    if let Some(explicit) = cfg.seed_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let p = resolve_config_path(explicit, workspace_root);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Some(bin_dir) = engine_bin.parent() {
        if let Some(parent) = bin_dir.parent() {
            let sibling = parent.join("brain");
            if sibling.is_dir() {
                return Some(sibling);
            }
        }
        let nested = bin_dir.join("brain");
        if nested.is_dir() {
            return Some(nested);
        }
    }
    let res_seed = crate::tools::file_edit::strip_verbatim_prefix(&crate::resources::root())
        .join("engines")
        .join("smart_search")
        .join("brain");
    if res_seed.is_dir() {
        return Some(res_seed);
    }
    None
}

pub(crate) fn is_standalone_engine_script(path: &Path) -> bool {
    path.file_name().and_then(|s| s.to_str()) == Some(STANDALONE_ENTRY_SCRIPT)
}

fn candidate_dev_repos(cfg: &SmartSearchConfig, workspace_root: &Path) -> Vec<PathBuf> {
    let mut repos: Vec<PathBuf> = Vec::new();
    let mut push_unique = |p: PathBuf| {
        let clean = crate::tools::file_edit::strip_verbatim_prefix(&p);
        if !repos.iter().any(|existing| existing == &clean) {
            repos.push(clean);
        }
    };

    if let Some(explicit_repo) = cfg.repo_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        push_unique(resolve_config_path(explicit_repo, workspace_root));
    }

    let mut parent_bases: Vec<PathBuf> = Vec::new();
    if let Some(ws_parent) = workspace_root.parent() {
        parent_bases.push(crate::tools::file_edit::strip_verbatim_prefix(ws_parent));
    }
    let res_root = crate::tools::file_edit::strip_verbatim_prefix(&crate::resources::root());
    if let Some(res_parent) = res_root.parent() {
        let clean = crate::tools::file_edit::strip_verbatim_prefix(res_parent);
        if !parent_bases.iter().any(|b| b == &clean) {
            parent_bases.push(clean);
        }
    }

    for base in parent_bases {
        for name in SIBLING_REPO_NAMES {
            push_unique(base.join(name));
        }
    }

    #[cfg(windows)]
    {
        push_unique(PathBuf::from("D:/project/bert-simple"));
        push_unique(PathBuf::from("D:/project/hermitCrab"));
    }

    repos
}

fn find_dev_engine_script(cfg: &SmartSearchConfig, workspace_root: &Path) -> Option<PathBuf> {
    if let Some(explicit) = cfg.cli_script.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let p = resolve_config_path(explicit, workspace_root);
        return p.is_file().then_some(p);
    }

    for repo in candidate_dev_repos(cfg, workspace_root) {
        let standalone = repo.join("examples").join(STANDALONE_ENTRY_SCRIPT);
        if standalone.is_file() {
            return Some(standalone);
        }
        let legacy = repo.join("examples").join(LEGACY_CLI_SCRIPT);
        if legacy.is_file() {
            return Some(legacy);
        }
    }
    None
}

fn resolve_python_for_script(cfg: &SmartSearchConfig, workspace_root: &Path, script: &Path) -> PathBuf {
    if let Some(explicit) = cfg.python.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let looks_like_path = explicit.contains('/') || explicit.contains('\\') || explicit.as_bytes().get(1) == Some(&b':');
        if looks_like_path {
            return resolve_config_path(explicit, workspace_root);
        }
        return PathBuf::from(explicit);
    }

    if let Some(repo_root) = script.parent().and_then(Path::parent) {
        #[cfg(windows)]
        let rel_candidates = [
            Path::new(".venv").join("Scripts").join("python.exe"),
            Path::new("venv").join("Scripts").join("python.exe"),
        ];
        #[cfg(not(windows))]
        let rel_candidates = [
            Path::new(".venv").join("bin").join("python3"),
            Path::new(".venv").join("bin").join("python"),
            Path::new("venv").join("bin").join("python3"),
            Path::new("venv").join("bin").join("python"),
        ];
        for rel in rel_candidates {
            let cand = repo_root.join(rel);
            if cand.is_file() {
                return crate::tools::file_edit::strip_verbatim_prefix(&cand);
            }
        }
    }

    if cfg!(windows) {
        PathBuf::from("python")
    } else {
        PathBuf::from("python3")
    }
}

fn find_dev_seed_dir(cfg: &SmartSearchConfig, workspace_root: &Path, script: &Path) -> Option<PathBuf> {
    if let Some(explicit) = cfg.seed_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let p = resolve_config_path(explicit, workspace_root);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Some(repo_root) = script.parent().and_then(Path::parent) {
        let out_tree = repo_root.join("outputs").join("big_chinese_tree");
        if out_tree.is_dir() {
            return Some(out_tree);
        }
    }
    let res_seed = crate::tools::file_edit::strip_verbatim_prefix(&crate::resources::root())
        .join("engines")
        .join("smart_search")
        .join("brain");
    if res_seed.is_dir() {
        return Some(res_seed);
    }
    None
}

enum ManagedEngineSpec {
    BundledBinary {
        bin: PathBuf,
        seed_dir: Option<PathBuf>,
    },
    PythonStandalone {
        python: PathBuf,
        script: PathBuf,
        seed_dir: Option<PathBuf>,
    },
}

fn resolve_managed_engine_spec(cfg: &SmartSearchConfig, workspace_root: &Path) -> Option<ManagedEngineSpec> {
    if let Some(bin) = find_bundled_engine_bin(cfg, workspace_root) {
        let seed_dir = find_seed_brain_dir(cfg, workspace_root, &bin);
        return Some(ManagedEngineSpec::BundledBinary { bin, seed_dir });
    }
    if let Some(script) = find_dev_engine_script(cfg, workspace_root)
        && is_standalone_engine_script(&script)
    {
        let python = resolve_python_for_script(cfg, workspace_root, &script);
        let seed_dir = find_dev_seed_dir(cfg, workspace_root, &script);
        return Some(ManagedEngineSpec::PythonStandalone {
            python,
            script,
            seed_dir,
        });
    }
    None
}

pub(crate) fn normalize_workspace_root(workspace: &crate::tools::Workspace, requested: Option<&str>) -> Result<PathBuf> {
    let raw = match requested.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => {
            let pb = PathBuf::from(p);
            if pb.is_absolute() { pb } else { workspace.root().join(pb) }
        }
        None => workspace.root().to_owned(),
    };
    let canon = raw.canonicalize().unwrap_or(raw);
    Ok(crate::tools::file_edit::strip_verbatim_prefix(&canon))
}

pub(crate) fn normalize_rel_posix(path: &str) -> String {
    let clean = path.trim().replace('\\', "/");
    clean.strip_prefix("./").unwrap_or(&clean).to_owned()
}

fn endpoint_for_method(base: &str, method: &str) -> Result<String> {
    let b = base.trim_end_matches('/');
    let suffix = match method {
        "locate" => "/api/code_blueprint",
        "feedback" => "/api/code_feedback",
        "learn" => "/api/smart_search/learn",
        "train_from_blueprint" => "/api/smart_search/train_from_blueprint",
        "index" => "/api/code_index_repo",
        "status" => "/api/smart_search/status",
        _ => bail!("unknown smart_search method: {method}"),
    };
    Ok(format!("{b}{suffix}"))
}

fn is_loopback_endpoint(endpoint: &str) -> bool {
    let lower = endpoint.trim().to_ascii_lowercase();
    lower.starts_with("http://127.0.0.1")
        || lower.starts_with("https://127.0.0.1")
        || lower.starts_with("http://localhost")
        || lower.starts_with("https://localhost")
        || lower.starts_with("http://[::1]")
        || lower.starts_with("https://[::1]")
}

fn http_client_for(endpoint: &str, managed: bool) -> &'static reqwest::Client {
    if managed {
        return HTTP_CLIENT_MANAGED.get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_millis(800))
                .timeout(Duration::from_secs(25))
                .build()
                .expect("smart_search managed http client")
        });
    }
    if is_loopback_endpoint(endpoint) {
        HTTP_CLIENT_LOOPBACK_FAST.get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_millis(350))
                .timeout(Duration::from_secs(25))
                .build()
                .expect("smart_search loopback http client")
        })
    } else {
        HTTP_CLIENT_EXTERNAL_FAST.get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_millis(350))
                .timeout(Duration::from_secs(25))
                .build()
                .expect("smart_search external http client")
        })
    }
}

fn health_http_client() -> &'static reqwest::Client {
    HTTP_CLIENT_HEALTH.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_millis(300))
            .timeout(Duration::from_millis(600))
            .build()
            .expect("smart_search health http client")
    })
}

async fn try_http_call(endpoint: &str, method: &str, payload: &Value, managed: bool) -> Result<Value> {
    let url = endpoint_for_method(endpoint, method)?;
    let client = http_client_for(endpoint, managed);
    let resp = client.post(&url).json(payload).send().await?;
    if !resp.status().is_success() {
        bail!("smart_search HTTP {} from {}", resp.status(), url);
    }
    let body: Value = resp.json().await?;
    Ok(body)
}

async fn check_health(endpoint: &str) -> bool {
    let url = format!("{}/api/health", endpoint.trim_end_matches('/'));
    match health_http_client().get(&url).send().await {
        Ok(resp) => resp.status().is_success(),
        Err(_) => false,
    }
}

pub(crate) fn shutdown_managed_daemon() {
    let Some(lock) = MANAGED_DAEMON.get() else {
        return;
    };
    if let Ok(mut guard) = lock.try_lock() {
        if let Some(mut d) = guard.take() {
            let _ = d.child.start_kill();
        }
    } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async move {
            let mut guard = lock.lock().await;
            if let Some(mut d) = guard.take() {
                let _ = d.child.start_kill();
                let _ = d.child.wait().await;
            }
        });
    }
}

async fn ensure_managed_daemon(cfg: &SmartSearchConfig, workspace_root: &Path) -> Result<(String, &'static str)> {
    let spec = resolve_managed_engine_spec(cfg, workspace_root)
        .context("no bundled smart-search-engine binary or standalone Python engine script found")?;
    let brain_dir = resolve_brain_dir(cfg, workspace_root);
    let (daemon_key, transport_label, seed_dir) = match &spec {
        ManagedEngineSpec::BundledBinary { bin, seed_dir } => (
            format!(
                "bin|{}|{}|{}",
                bin.display(),
                brain_dir.display(),
                seed_dir.as_deref().map(|p| p.display().to_string()).unwrap_or_default()
            ),
            "bundled-daemon",
            seed_dir.clone(),
        ),
        ManagedEngineSpec::PythonStandalone {
            python,
            script,
            seed_dir,
        } => (
            format!(
                "py|{}|{}|{}|{}",
                python.display(),
                script.display(),
                brain_dir.display(),
                seed_dir.as_deref().map(|p| p.display().to_string()).unwrap_or_default()
            ),
            "python-daemon",
            seed_dir.clone(),
        ),
    };

    let lock = MANAGED_DAEMON.get_or_init(|| tokio::sync::Mutex::new(None));
    let mut guard = lock.lock().await;

    if let Some(existing) = guard.as_mut() {
        let still_running = matches!(existing.child.try_wait(), Ok(None));
        if existing.key == daemon_key && still_running && check_health(&existing.endpoint).await {
            return Ok((existing.endpoint.clone(), existing.transport));
        }
        if let Some(mut stale) = guard.take() {
            let _ = stale.child.start_kill();
            let _ = stale.child.wait().await;
        }
    }

    let listener = std::net::TcpListener::bind("127.0.0.1:0").context("failed to pick free local port")?;
    let port = listener.local_addr()?.port();
    drop(listener);

    let (mut cmd, display_target) = match &spec {
        ManagedEngineSpec::BundledBinary { bin, .. } => (
            tokio::process::Command::new(bin),
            crate::tools::file_edit::display_path(bin),
        ),
        ManagedEngineSpec::PythonStandalone { python, script, .. } => {
            let mut c = tokio::process::Command::new(python);
            c.arg(script);
            (c, crate::tools::file_edit::display_path(script))
        }
    };

    cmd.arg("--serve")
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--brain-dir")
        .arg(&brain_dir)
        .arg("--parent-pid")
        .arg(std::process::id().to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(sd) = &seed_dir {
        cmd.arg("--seed-dir").arg(sd);
    }
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW: never flash a console window!

    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn smart-search daemon at {display_target}"))?;

    let ep = format!("http://127.0.0.1:{port}");
    for _ in 0..55 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if let Ok(Some(status)) = child.try_wait() {
            bail!("smart-search daemon at {display_target} exited early with {status}");
        }
        if check_health(&ep).await {
            *guard = Some(ManagedDaemon {
                key: daemon_key,
                endpoint: ep.clone(),
                transport: transport_label,
                child,
            });
            return Ok((ep, transport_label));
        }
    }
    let _ = child.start_kill();
    let _ = child.wait().await;
    bail!("smart-search daemon at {display_target} did not become healthy within 8s on {ep}")
}

async fn run_cli_fallback(
    cfg: &SmartSearchConfig,
    workspace_root: &Path,
    method: &str,
    payload: &Value,
) -> Result<(Value, &'static str)> {
    let brain_dir = resolve_brain_dir(cfg, workspace_root);
    let (mut cmd, transport_label) = if let Some(engine_bin) = find_bundled_engine_bin(cfg, workspace_root) {
        let mut c = tokio::process::Command::new(&engine_bin);
        c.arg("--cli").arg("--brain-dir").arg(&brain_dir);
        if let Some(sd) = find_seed_brain_dir(cfg, workspace_root, &engine_bin) {
            c.arg("--seed-dir").arg(sd);
        }
        (c, "bundled-cli")
    } else if let Some(cli_path) = find_dev_engine_script(cfg, workspace_root) {
        let python_bin = resolve_python_for_script(cfg, workspace_root, &cli_path);
        let mut c = tokio::process::Command::new(&python_bin);
        c.arg(&cli_path);
        if is_standalone_engine_script(&cli_path) {
            c.arg("--cli").arg("--brain-dir").arg(&brain_dir);
            if let Some(sd) = find_dev_seed_dir(cfg, workspace_root, &cli_path) {
                c.arg("--seed-dir").arg(sd);
            }
        }
        (c, "python-cli-fallback")
    } else {
        let hint = cfg
            .cli_script
            .as_deref()
            .unwrap_or("sibling hermitCrab/bert-simple repo or .quickagent/smart-search.json");
        bail!(
            "smart_search daemon unreachable, bundled engine not found, and dev Python engine script not found (checked: {hint})"
        );
    };

    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW: never flash a console window!

    let mut child = cmd
        .spawn()
        .context("failed to spawn smart_search CLI fallback process")?;

    let req_bytes = serde_json::to_vec(&json!({ "action": method, "args": payload }))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&req_bytes).await?;
        stdin.shutdown().await?;
    }

    let output = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output())
        .await
        .context("smart_search CLI fallback timed out")??;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        bail!("smart_search CLI fallback failed: {}", err.trim());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim())
        .with_context(|| format!("invalid JSON from smart_search CLI: {}", stdout.trim()))?;
    Ok((parsed, transport_label))
}

async fn dispatch_to_engine(
    cfg: &SmartSearchConfig,
    workspace_root: &Path,
    method: &str,
    payload: &Value,
) -> Result<(Value, &'static str)> {
    // 1. Try external / user-configured HTTP daemon (fast 350 ms connect check)
    let endpoint = cfg.endpoint.as_deref().unwrap_or(DEFAULT_ENDPOINT);
    if let Ok(res) = try_http_call(endpoint, method, payload, false).await {
        return Ok((res, "http-fastpath"));
    }

    // 2. Try managed local daemon (bundled standalone binary or dev smart_search_engine_entry.py --serve)
    if let Ok((managed_ep, transport)) = ensure_managed_daemon(cfg, workspace_root).await
        && let Ok(res) = try_http_call(&managed_ep, method, payload, true).await
    {
        return Ok((res, transport));
    }

    // 3. Fallback to one-shot bundled CLI or dev Python CLI
    run_cli_fallback(cfg, workspace_root, method, payload).await
}

async fn execute(workspace: Arc<crate::tools::Workspace>, method: String, mut args: Value) -> Result<Value> {
    let root = normalize_workspace_root(&workspace, args["workspace_root"].as_str())?;
    let root_display = crate::tools::file_edit::display_path(&root);
    let cfg = load_config(&root);

    let obj = args
        .as_object_mut()
        .context("smart_search arguments must be a JSON object")?;
    obj.insert("workspace_root".to_owned(), Value::String(root_display));
    if method == "locate" && !obj.contains_key("auto_refresh") {
        obj.insert("auto_refresh".to_owned(), Value::Bool(true));
    }
    if let Some(hf) = obj.get("hit_file").and_then(Value::as_str).map(normalize_rel_posix) {
        obj.insert("hit_file".to_owned(), Value::String(hf));
    }

    let (mut res, transport) = dispatch_to_engine(&cfg, &root, &method, &args).await?;
    if let Some(map) = res.as_object_mut() {
        map.insert("transport".to_owned(), Value::String(transport.to_owned()));
    }
    Ok(res)
}

/// Fire-and-forget background hook invoked when `.quickagent/blueprint/` is updated so
/// newly archived blueprint classes/rules automatically reverse-train the 3x6 Smart Search brain.
#[cfg(not(test))]
pub(crate) fn spawn_background_blueprint_train(workspace_root: PathBuf) {
    tokio::spawn(async move {
        let canon = workspace_root.canonicalize().unwrap_or(workspace_root);
        let root = crate::tools::file_edit::strip_verbatim_prefix(&canon);
        let cfg = load_config(&root);
        let payload = json!({
            "workspace_root": crate::tools::file_edit::display_path(&root)
        });
        let _ = dispatch_to_engine(&cfg, &root, "train_from_blueprint", &payload).await;
    });
}

pub fn package() -> Result<Package> {
    let definitions: Vec<Value> = serde_json::from_str(include_str!("tools.json"))?;
    let mut tools = BTreeMap::new();
    for definition in definitions {
        let name = definition["name"].as_str().context("tool name missing")?.to_owned();
        let handler: ToolHandler = Arc::new(|workspace, name, args| {
            Box::pin(async move {
                let method = name
                    .strip_prefix("smart_search__")
                    .context("invalid smart_search method")?
                    .to_owned();
                execute(workspace, method, args).await
            })
        });
        // ReadOnly permission: never modifies project source files (updates only local brain SQLite & 0.32KB npz).
        tools.insert(
            name,
            NativeTool {
                definition,
                handler,
                permission: ToolPermission::ReadOnly,
            },
        );
    }
    let root = crate::resources::root();
    crate::server::skill_packages::load_builtin(
        &root.join("src/server/builtin_plugins/smart_search"),
        Arc::new(NativeContributions {
            tools,
            frontend_entries: vec![],
            on_unmount: Some(Arc::new(shutdown_managed_daemon)),
        }),
    )
}

#[cfg(test)]
mod tests;
