//! Native built-in plugin integrating our pure-CPU 3x6 Smart Code Search & Continual
//! Dynamic Post-Training engine (`bert-simple`) directly into QuickAgent.
//!
//! Multi-tier zero-friction transport (Linux / Windows / macOS):
//!   1. Fast path: localhost HTTP to running `bert-simple` daemon (default `http://127.0.0.1:8765`, ~20 ms).
//!   2. Bundled standalone executable daemon: auto-discovers `engines/smart_search/bin/smart-search-engine[.exe]`
//!      next to `quickagent-iced`, silently launches `--serve --parent-pid <PID>` (with `CREATE_NO_WINDOW`
//!      on Windows, zero Python required), seeds pretrained `3x6` weights (`0.97 KB`) into the user's
//!      writable AppData directory, and exits automatically when QuickAgent closes.
//!   3. Bundled standalone CLI fallback (`smart-search-engine --cli`).
//!   4. Dev Python CLI fallback (`code_blueprint_cli.py`) when running from a source checkout.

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
const DEFAULT_CLI_SCRIPT: &str = "D:/project/bert-simple/examples/code_blueprint_cli.py";

static MANAGED_DAEMON: OnceLock<tokio::sync::Mutex<Option<String>>> = OnceLock::new();

#[derive(Debug, Clone, Default, Deserialize)]
struct SmartSearchConfig {
    endpoint: Option<String>,
    engine_bin: Option<String>,
    brain_dir: Option<String>,
    seed_dir: Option<String>,
    cli_script: Option<String>,
    python: Option<String>,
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

fn find_bundled_engine_bin(cfg: &SmartSearchConfig) -> Option<PathBuf> {
    if let Some(explicit) = cfg.engine_bin.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let p = crate::tools::file_edit::strip_verbatim_prefix(Path::new(explicit));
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

fn find_seed_brain_dir(cfg: &SmartSearchConfig, engine_bin: &Path) -> Option<PathBuf> {
    if let Some(explicit) = cfg.seed_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let p = crate::tools::file_edit::strip_verbatim_prefix(Path::new(explicit));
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

async fn try_http_call(endpoint: &str, method: &str, payload: &Value, connect_ms: u64) -> Result<Value> {
    let url = endpoint_for_method(endpoint, method)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(connect_ms))
        .timeout(Duration::from_secs(25))
        .build()?;
    let resp = client.post(&url).json(payload).send().await?;
    if !resp.status().is_success() {
        bail!("smart_search HTTP {} from {}", resp.status(), url);
    }
    let body: Value = resp.json().await?;
    Ok(body)
}

async fn check_health(endpoint: &str) -> bool {
    let url = format!("{}/api/health", endpoint.trim_end_matches('/'));
    let Ok(client) = reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(300))
        .timeout(Duration::from_millis(600))
        .build()
    else {
        return false;
    };
    match client.get(&url).send().await {
        Ok(resp) => resp.status().is_success(),
        Err(_) => false,
    }
}

async fn ensure_managed_bundled_daemon(cfg: &SmartSearchConfig) -> Result<String> {
    let lock = MANAGED_DAEMON.get_or_init(|| tokio::sync::Mutex::new(None));
    let mut guard = lock.lock().await;

    if let Some(ep) = guard.as_deref()
        && check_health(ep).await
    {
        return Ok(ep.to_owned());
    }

    let engine_bin = find_bundled_engine_bin(cfg).context("bundled smart-search-engine executable not found")?;
    let brain_dir = cfg
        .brain_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| crate::tools::file_edit::strip_verbatim_prefix(Path::new(s)))
        .unwrap_or_else(default_user_brain_dir);
    let seed_dir = find_seed_brain_dir(cfg, &engine_bin);

    let listener = std::net::TcpListener::bind("127.0.0.1:0").context("failed to pick free local port")?;
    let port = listener.local_addr()?.port();
    drop(listener);

    let mut cmd = tokio::process::Command::new(&engine_bin);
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
        .stderr(std::process::Stdio::null());
    if let Some(sd) = &seed_dir {
        cmd.arg("--seed-dir").arg(sd);
    }
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW: never flash a console window!

    let _child = cmd.spawn().with_context(|| {
        format!(
            "failed to spawn bundled smart-search daemon at {}",
            crate::tools::file_edit::display_path(&engine_bin)
        )
    })?;

    let ep = format!("http://127.0.0.1:{port}");
    for _ in 0..55 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if check_health(&ep).await {
            *guard = Some(ep.clone());
            return Ok(ep);
        }
    }
    bail!("bundled smart-search daemon did not become healthy within 8s on {ep}")
}

async fn run_cli_fallback(cfg: &SmartSearchConfig, method: &str, payload: &Value) -> Result<(Value, &'static str)> {
    let (mut cmd, transport_label) = if let Some(engine_bin) = find_bundled_engine_bin(cfg) {
        let brain_dir = cfg
            .brain_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| crate::tools::file_edit::strip_verbatim_prefix(Path::new(s)))
            .unwrap_or_else(default_user_brain_dir);
        let mut c = tokio::process::Command::new(&engine_bin);
        c.arg("--cli").arg("--brain-dir").arg(&brain_dir);
        if let Some(sd) = find_seed_brain_dir(cfg, &engine_bin) {
            c.arg("--seed-dir").arg(sd);
        }
        (c, "bundled-cli")
    } else {
        let cli_path = PathBuf::from(cfg.cli_script.as_deref().unwrap_or(DEFAULT_CLI_SCRIPT));
        if !cli_path.is_file() {
            bail!(
                "smart_search daemon unreachable, bundled engine not found, and dev CLI bridge missing at {}",
                crate::tools::file_edit::display_path(&cli_path)
            );
        }
        let python_bin = cfg.python.clone().unwrap_or_else(|| {
            if cfg!(windows) {
                "python".to_owned()
            } else {
                "python3".to_owned()
            }
        });
        let mut c = tokio::process::Command::new(&python_bin);
        c.arg(&cli_path);
        (c, "python-cli-fallback")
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

async fn dispatch_to_engine(cfg: &SmartSearchConfig, method: &str, payload: &Value) -> Result<(Value, &'static str)> {
    // 1. Try external / user-configured HTTP daemon (fast 350 ms connect check)
    let endpoint = cfg.endpoint.as_deref().unwrap_or(DEFAULT_ENDPOINT);
    if let Ok(res) = try_http_call(endpoint, method, payload, 350).await {
        return Ok((res, "http-fastpath"));
    }

    // 2. Try managed bundled standalone `smart-search-engine.exe --serve` daemon (auto-starts once!)
    if let Ok(managed_ep) = ensure_managed_bundled_daemon(cfg).await
        && let Ok(res) = try_http_call(&managed_ep, method, payload, 800).await
    {
        return Ok((res, "bundled-daemon"));
    }

    // 3. Fallback to bundled one-shot CLI or dev Python CLI
    run_cli_fallback(cfg, method, payload).await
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

    let (mut res, transport) = dispatch_to_engine(&cfg, &method, &args).await?;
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
        let _ = dispatch_to_engine(&cfg, "train_from_blueprint", &payload).await;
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
            on_unmount: None,
        }),
    )
}

#[cfg(test)]
mod tests;
