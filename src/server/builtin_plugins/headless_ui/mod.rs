//! Universal offscreen UI protocol plugin (`headless_ui`).
//!
//! Drives any desktop application executable that implements the `--headless-repl`
//! JSONL stdin/stdout protocol without creating OS windows or stealing desktop focus.
//!
//! Protocol summary:
//! - Startup: `<binary> --headless-repl [--size WxH] [--scale F] [--backend B] ...`
//! - Handshake (stdout JSON line): `{"ready": true, ...}`
//! - Request (stdin JSON line): `{"op": "<action>", ...}`
//! - Response (stdout JSON line): `{"ok": true, "result": ...}` or `{"ok": false, "error": "..."}`
//! - Presets query: `<binary> --list-presets` -> JSON array of preset names.

use crate::{
    media::visual_artifacts::{self, VisualContext},
    server::{
        builtin_plugins::ToolHandler,
        plugin_protocol::{NativeContributions, NativeTool, ToolPermission},
        skill_packages::Package,
    },
    tools::{
        Workspace,
        file_edit::{display_path, strip_verbatim_prefix, workspace_path},
    },
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex as StdMutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex as AsyncMutex,
    time::timeout,
};
use tokio_util::sync::CancellationToken;

const DEFAULT_SESSION_ID: &str = "default";
const DEFAULT_REPL_FLAG: &str = "--headless-repl";
const DEFAULT_PRESETS_FLAG: &str = "--list-presets";
const DEFAULT_OPEN_TIMEOUT_MS: u64 = 20_000;
const DEFAULT_ACT_TIMEOUT_MS: u64 = 15_000;
const DEFAULT_SHOT_TIMEOUT_MS: u64 = 20_000;
const DEFAULT_PRESETS_TIMEOUT_MS: u64 = 10_000;
const DEFAULT_MAX_TREE_NODES: usize = 200;
const MAX_STDERR_TAIL_BYTES: usize = 16 * 1024;
const MAX_STDOUT_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_SESSIONS_PER_SCOPE: usize = 8;
const IDLE_TTL: Duration = Duration::from_secs(10 * 60);
const PROJECT_CONFIG_PATH: &str = ".quickagent/headless-ui.json";

#[derive(Clone)]
struct TaskScope {
    state_root: Option<PathBuf>,
    visual: VisualContext,
    cancel: CancellationToken,
}

tokio::task_local! {
    static TASK: TaskScope;
}

pub(crate) fn is_tool(name: &str) -> bool {
    name.starts_with("headless_ui__")
}

pub(crate) fn permission(name: &str) -> Option<ToolPermission> {
    use ToolPermission::*;
    Some(match name {
        "headless_ui__open" | "headless_ui__act" | "headless_ui__presets" => Execution,
        "headless_ui__screenshot"
        | "headless_ui__dump_tree"
        | "headless_ui__find_text"
        | "headless_ui__sessions"
        | "headless_ui__close" => ReadOnly,
        _ => return None,
    })
}

pub(crate) async fn scoped<F: Future<Output = Result<Value>>>(
    state_root: PathBuf,
    visual: VisualContext,
    cancel: CancellationToken,
    call: F,
) -> Result<Value> {
    TASK.scope(
        TaskScope {
            state_root: Some(state_root),
            visual,
            cancel: cancel.clone(),
        },
        async {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => bail!("headless_ui tool call cancelled"),
                result = call => result,
            }
        },
    )
    .await
}

fn current_task_scope() -> Option<TaskScope> {
    TASK.try_with(Clone::clone).ok()
}

fn current_task_id() -> String {
    current_task_scope()
        .map(|t| t.visual.task_id().to_owned())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| "standalone".to_owned())
}

#[derive(Debug, Default, Deserialize)]
struct ProjectHeadlessConfig {
    #[serde(default)]
    binary: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    binary_windows: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    binary_linux: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    binary_macos: Option<String>,
    #[serde(default)]
    repl_flag: Option<String>,
    #[serde(default)]
    presets_flag: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    size: Option<[f64; 2]>,
    #[serde(default)]
    scale: Option<f64>,
    #[serde(default)]
    backend: Option<String>,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    settle_ms: Option<u64>,
}

impl ProjectHeadlessConfig {
    fn platform_binary(&self) -> Option<&str> {
        #[cfg(target_os = "windows")]
        if let Some(ref b) = self.binary_windows {
            if !b.trim().is_empty() {
                return Some(b.as_str());
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(ref b) = self.binary_macos {
            if !b.trim().is_empty() {
                return Some(b.as_str());
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(ref b) = self.binary_linux {
            if !b.trim().is_empty() {
                return Some(b.as_str());
            }
        }
        self.binary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

fn load_project_config(root: &Path) -> Result<Option<ProjectHeadlessConfig>> {
    let path = root.join(PROJECT_CONFIG_PATH);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("read {}", display_path(&path)))?;
    let cfg: ProjectHeadlessConfig = serde_json::from_str(&raw)
        .with_context(|| format!("parse {}", display_path(&path)))?;
    Ok(Some(cfg))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SessionKey {
    root: String,
    task_id: String,
    session_id: String,
}

struct LiveSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr_tail: Arc<StdMutex<VecDeque<u8>>>,
    stderr_task: tokio::task::JoinHandle<()>,
    binary_display: String,
    binary_canonical: PathBuf,
    pid: Option<u32>,
    ready: Value,
    last_used: Instant,
    shot_seq: u64,
}

impl LiveSession {
    fn stderr_string(&self) -> String {
        let guard = self.stderr_tail.lock().unwrap();
        let bytes: Vec<u8> = guard.iter().copied().collect();
        String::from_utf8_lossy(&bytes).trim().to_owned()
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    async fn send_action(
        &mut self,
        action: &Value,
        action_timeout: Duration,
        cancel: Option<&CancellationToken>,
    ) -> Result<Value> {
        if let Ok(Some(status)) = self.child.try_wait() {
            let tail = self.stderr_string();
            bail!(
                "headless UI process already exited ({status}){}",
                format_stderr_suffix(&tail)
            );
        }
        let mut line = serde_json::to_string(action)?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .context("write JSONL action to headless UI stdin")?;
        self.stdin
            .flush()
            .await
            .context("flush JSONL action to headless UI stdin")?;

        let response = read_json_line_bounded(
            &mut self.stdout,
            action_timeout,
            cancel,
            |v| v.is_object() && v.get("ok").is_some(),
        )
        .await;
        self.last_used = Instant::now();
        match response {
            Ok((val, _skipped)) => Ok(val),
            Err(err) => {
                let tail = self.stderr_string();
                Err(anyhow!(
                    "{err:#}{}",
                    format_stderr_suffix(&tail)
                ))
            }
        }
    }

    async fn shutdown(mut self) {
        let _ = self.stdin.write_all(b"{\"op\":\"quit\"}\n").await;
        let _ = self.stdin.flush().await;
        let exited = timeout(Duration::from_millis(1500), self.child.wait()).await;
        if !matches!(exited, Ok(Ok(_))) {
            let _ = self.child.kill().await;
            let _ = timeout(Duration::from_millis(500), self.child.wait()).await;
        }
        self.stderr_task.abort();
    }
}

impl Drop for LiveSession {
    fn drop(&mut self) {
        self.stderr_task.abort();
        let _ = self.child.start_kill();
    }
}

type SessionHandle = Arc<AsyncMutex<LiveSession>>;

#[derive(Default)]
struct SessionPool {
    sessions: AsyncMutex<HashMap<SessionKey, SessionHandle>>,
}

static POOL: OnceLock<Arc<SessionPool>> = OnceLock::new();

fn pool() -> Arc<SessionPool> {
    POOL.get_or_init(|| Arc::new(SessionPool::default())).clone()
}

impl SessionPool {
    async fn sweep_idle(&self) {
        let mut expired = Vec::new();
        {
            let mut map = self.sessions.lock().await;
            let keys: Vec<SessionKey> = map.keys().cloned().collect();
            for key in keys {
                let stale = map
                    .get(&key)
                    .and_then(|handle| handle.try_lock().ok())
                    .is_some_and(|mut guard| {
                        !guard.is_alive() || guard.last_used.elapsed() > IDLE_TTL
                    });
                if stale {
                    if let Some(removed) = map.remove(&key) {
                        expired.push(removed);
                    }
                }
            }
        }
        for handle in expired {
            shutdown_handle(handle).await;
        }
    }

    async fn close_all(&self) -> usize {
        let drained: Vec<SessionHandle> = {
            let mut map = self.sessions.lock().await;
            map.drain().map(|(_, h)| h).collect()
        };
        let count = drained.len();
        for handle in drained {
            shutdown_handle(handle).await;
        }
        count
    }

    async fn close_task(&self, root: &Path, task_id: &str) -> usize {
        let root_key = canonical_root_key(root);
        let removed: Vec<SessionHandle> = {
            let mut map = self.sessions.lock().await;
            let keys: Vec<SessionKey> = map
                .keys()
                .filter(|k| k.root == root_key && k.task_id == task_id)
                .cloned()
                .collect();
            keys.into_iter().filter_map(|k| map.remove(&k)).collect()
        };
        let count = removed.len();
        for handle in removed {
            shutdown_handle(handle).await;
        }
        count
    }

    async fn remove(&self, key: &SessionKey) -> Option<SessionHandle> {
        self.sessions.lock().await.remove(key)
    }

    async fn get(&self, key: &SessionKey) -> Option<SessionHandle> {
        self.sessions.lock().await.get(key).cloned()
    }
}

async fn shutdown_handle(handle: SessionHandle) {
    match Arc::try_unwrap(handle) {
        Ok(mutex) => mutex.into_inner().shutdown().await,
        Err(shared) => {
            let mut guard = shared.lock().await;
            let _ = guard.stdin.write_all(b"{\"op\":\"quit\"}\n").await;
            let _ = guard.stdin.flush().await;
            let _ = guard.child.start_kill();
            guard.stderr_task.abort();
        }
    }
}

pub(crate) async fn cleanup_task(root: &Path, task_id: &str) {
    let _ = pool().close_task(root, task_id).await;
}

fn canonical_root_key(root: &Path) -> String {
    let canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    display_path(&canon)
}

fn relative_posix(root: &Path, target: &Path) -> String {
    let clean_root = strip_verbatim_prefix(&root.canonicalize().unwrap_or_else(|_| root.to_path_buf()));
    let clean_target = strip_verbatim_prefix(target);
    if let Ok(rel) = clean_target.strip_prefix(&clean_root) {
        return rel.to_string_lossy().replace('\\', "/");
    }
    display_path(&clean_target)
}

fn sanitize_session_id(raw: Option<&str>) -> Result<String> {
    let id = raw.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(DEFAULT_SESSION_ID);
    ensure!(
        id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        "invalid session_id `{id}`: use 1-64 ASCII letters, digits, `-`, `_`, or `.`"
    );
    Ok(id.to_owned())
}

fn validate_flag(flag: &str, label: &str) -> Result<String> {
    let f = flag.trim();
    ensure!(
        f.starts_with('-')
            && f.len() <= 64
            && !f.bytes().any(|b| b.is_ascii_whitespace() || b == 0),
        "invalid {label} `{flag}`: must be a single CLI flag starting with `-`"
    );
    Ok(f.to_owned())
}

fn validate_loopback_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let parsed = reqwest::Url::parse(trimmed)
        .with_context(|| format!("invalid kernel_url `{trimmed}`"))?;
    ensure!(
        parsed.scheme() == "http",
        "kernel_url must use http:// on loopback (got `{}`)",
        parsed.scheme()
    );
    ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        "kernel_url must not contain credentials"
    );
    let host = parsed.host_str().unwrap_or("");
    ensure!(
        matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1"),
        "kernel_url must target loopback (127.0.0.1 / localhost / [::1]), got `{host}`"
    );
    ensure!(parsed.port().is_some(), "kernel_url must include an explicit port");
    Ok(trimmed.to_owned())
}

fn apply_no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

fn resolve_binary_path(
    root: &Path,
    explicit: Option<&str>,
    cfg: Option<&ProjectHeadlessConfig>,
) -> Result<(PathBuf, String)> {
    let raw = explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| cfg.and_then(ProjectHeadlessConfig::platform_binary))
        .ok_or_else(|| {
            anyhow!(
                "missing `binary`: pass a workspace-relative executable path or configure `{PROJECT_CONFIG_PATH}`"
            )
        })?;

    let mut candidate = workspace_path(root, raw)
        .with_context(|| format!("resolve headless UI binary `{raw}` inside workspace"))?;
    candidate = strip_verbatim_prefix(&candidate);

    if !candidate.is_file() {
        #[cfg(windows)]
        {
            let with_exe = if candidate
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                None
            } else {
                let mut p = candidate.clone().into_os_string();
                p.push(".exe");
                Some(PathBuf::from(p))
            };
            if let Some(exe_path) = with_exe {
                if exe_path.is_file() {
                    candidate = strip_verbatim_prefix(&exe_path);
                }
            }
        }
    }

    ensure!(
        candidate.is_file(),
        "headless UI binary not found at `{}` (build the target first before calling headless_ui.open)",
        relative_posix(root, &candidate)
    );
    let canonical = strip_verbatim_prefix(
        &candidate
            .canonicalize()
            .unwrap_or_else(|_| candidate.clone()),
    );
    let clean_root = strip_verbatim_prefix(&root.canonicalize()?);
    ensure!(
        canonical.starts_with(&clean_root),
        "headless UI binary `{}` escapes workspace root",
        display_path(&canonical)
    );
    let rel = relative_posix(root, &canonical);
    Ok((canonical, rel))
}

fn resolve_cwd(
    root: &Path,
    explicit: Option<&str>,
    cfg: Option<&ProjectHeadlessConfig>,
) -> Result<PathBuf> {
    let raw = explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| cfg.and_then(|c| c.cwd.as_deref()).map(str::trim).filter(|s| !s.is_empty()));
    let dir = match raw {
        Some(path) => strip_verbatim_prefix(&workspace_path(root, path)?),
        None => strip_verbatim_prefix(&root.canonicalize()?),
    };
    ensure!(dir.is_dir(), "cwd `{}` is not a directory", display_path(&dir));
    Ok(dir)
}

fn format_stderr_suffix(tail: &str) -> String {
    if tail.is_empty() {
        String::new()
    } else {
        format!("\n--- headless stderr ---\n{tail}")
    }
}

async fn read_json_line_bounded<F>(
    reader: &mut BufReader<ChildStdout>,
    wait: Duration,
    cancel: Option<&CancellationToken>,
    predicate: F,
) -> Result<(Value, Vec<String>)>
where
    F: Fn(&Value) -> bool,
{
    let deadline = Instant::now() + wait;
    let mut skipped = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| anyhow!("timed out after {}ms waiting for JSONL response", wait.as_millis()))?;

        let read_fut = reader.read_until(b'\n', &mut buf);
        let n = match cancel {
            Some(tok) => tokio::select! {
                biased;
                _ = tok.cancelled() => bail!("cancelled while waiting for headless UI response"),
                res = timeout(remaining, read_fut) => res
                    .map_err(|_| anyhow!("timed out after {}ms waiting for JSONL response", wait.as_millis()))??,
            },
            None => timeout(remaining, read_fut)
                .await
                .map_err(|_| anyhow!("timed out after {}ms waiting for JSONL response", wait.as_millis()))??,
        };

        if n == 0 {
            let extra = if skipped.is_empty() {
                String::new()
            } else {
                format!("; non-JSON stdout before EOF: {}", skipped.join(" | "))
            };
            bail!("headless UI process closed stdout (EOF) before sending a valid JSONL response{extra}");
        }
        ensure!(
            buf.len() <= MAX_STDOUT_LINE_BYTES,
            "headless UI stdout line exceeded {} bytes",
            MAX_STDOUT_LINE_BYTES
        );
        let line = String::from_utf8_lossy(&buf).trim().to_owned();
        if line.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(&line) {
            if predicate(&val) {
                return Ok((val, skipped));
            }
        }
        if skipped.len() < 16 {
            skipped.push(line.chars().take(240).collect());
        }
    }
}

fn spawn_stderr_drainer(
    mut stderr: tokio::process::ChildStderr,
    tail: Arc<StdMutex<VecDeque<u8>>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut chunk = [0u8; 4096];
        while let Ok(n) = stderr.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            let mut guard = tail.lock().unwrap();
            for &b in &chunk[..n] {
                if guard.len() >= MAX_STDERR_TAIL_BYTES {
                    guard.pop_front();
                }
                guard.push_back(b);
            }
        }
    })
}

fn default_screenshot_path(root: &Path, task_id: &str, session_id: &str, seq: u64) -> Result<PathBuf> {
    let safe_task: String = task_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .take(32)
        .collect();
    let rel = format!(".codex-workspace-mcp/headless-ui/{safe_task}-{session_id}-{seq}.png");
    let path = strip_verbatim_prefix(&workspace_path(root, &rel)?);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(path)
}

fn resolve_screenshot_out(
    root: &Path,
    raw_out: Option<&str>,
    task_id: &str,
    session_id: &str,
    seq: u64,
) -> Result<PathBuf> {
    let path = match raw_out.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let p = strip_verbatim_prefix(&workspace_path(root, raw)?);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            p
        }
        None => default_screenshot_path(root, task_id, session_id, seq)?,
    };
    Ok(path)
}

async fn register_screenshot_artifact(
    root: &Path,
    png_path: &Path,
    session_id: &str,
    binary_display: &str,
    crop: Option<&Value>,
    zoom: Option<u64>,
) -> Result<Option<Value>> {
    let Some(scope) = current_task_scope() else {
        return Ok(None);
    };
    if scope.visual.task_id().is_empty() {
        return Ok(None);
    }
    let artifact_root = scope.state_root.unwrap_or_else(|| root.to_path_buf());
    let png_path = png_path.to_path_buf();
    let visual = scope.visual.clone();
    let session_id = session_id.to_owned();
    let binary_display = binary_display.to_owned();
    let crop = crop.cloned();
    let artifact = tokio::task::spawn_blocking(move || -> Result<Value> {
        let bytes = std::fs::read(&png_path)
            .with_context(|| format!("read screenshot {}", display_path(&png_path)))?;
        let meta = json!({
            "source": "headless_ui.screenshot",
            "session_id": session_id,
            "binary": binary_display,
            "crop": crop,
            "zoom": zoom,
        });
        visual_artifacts::save(&artifact_root, &visual, meta, &bytes)
    })
    .await??;
    Ok(Some(artifact))
}

fn apply_extra_env(cmd: &mut Command, args: &Value) -> Result<()> {
    let Some(map) = args.get("env").and_then(Value::as_object) else {
        return Ok(());
    };
    ensure!(map.len() <= 32, "too many env entries (max 32)");
    for (k, v) in map {
        ensure!(
            !k.is_empty()
                && k.len() <= 128
                && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "invalid env var name `{k}`"
        );
        let upper = k.to_ascii_uppercase();
        ensure!(
            !matches!(
                upper.as_str(),
                "LD_PRELOAD"
                    | "LD_LIBRARY_PATH"
                    | "DYLD_INSERT_LIBRARIES"
                    | "DYLD_LIBRARY_PATH"
                    | "PATH"
            ),
            "env var `{k}` is not allowed"
        );
        let val = v.as_str().with_context(|| format!("env `{k}` must be a string"))?;
        ensure!(val.len() <= 4096 && !val.contains('\0'), "invalid env value for `{k}`");
        cmd.env(k, val);
    }
    Ok(())
}

async fn handle_open(root: &Path, args: &Value) -> Result<Value> {
    let pool = pool();
    pool.sweep_idle().await;

    let cfg = load_project_config(root)?;
    let session_id = sanitize_session_id(args["session_id"].as_str())?;
    let task_id = current_task_id();
    let key = SessionKey {
        root: canonical_root_key(root),
        task_id: task_id.clone(),
        session_id: session_id.clone(),
    };
    let (binary_canonical, binary_display) =
        resolve_binary_path(root, args["binary"].as_str(), cfg.as_ref())?;
    let restart = args["restart"].as_bool().unwrap_or(false);

    if let Some(existing) = pool.get(&key).await {
        let mut reuse_payload = None;
        if !restart {
            let mut guard = existing.lock().await;
            if guard.is_alive() && guard.binary_canonical == binary_canonical {
                guard.last_used = Instant::now();
                reuse_payload = Some(json!({
                    "ok": true,
                    "reused": true,
                    "session_id": session_id,
                    "binary": guard.binary_display,
                    "pid": guard.pid,
                    "ready": guard.ready,
                }));
            }
        }
        if let Some(payload) = reuse_payload {
            return Ok(payload);
        }
        if let Some(old) = pool.remove(&key).await {
            shutdown_handle(old).await;
        }
    }

    // Enforce per-scope session cap so runaway loops cannot spawn unbounded children.
    {
        let map = pool.sessions.lock().await;
        let active_in_scope = map
            .keys()
            .filter(|k| k.root == key.root && k.task_id == key.task_id)
            .count();
        ensure!(
            active_in_scope < MAX_SESSIONS_PER_SCOPE,
            "too many open headless_ui sessions ({active_in_scope}/{MAX_SESSIONS_PER_SCOPE}); close one with headless_ui.close first"
        );
    }

    let repl_flag = validate_flag(
        args["repl_flag"]
            .as_str()
            .or_else(|| cfg.as_ref().and_then(|c| c.repl_flag.as_deref()))
            .unwrap_or(DEFAULT_REPL_FLAG),
        "repl_flag",
    )?;
    let cwd = resolve_cwd(root, args["cwd"].as_str(), cfg.as_ref())?;

    let mut argv = vec![repl_flag];

    // Extra args from config, then call overrides
    if let Some(ref c) = cfg {
        for a in &c.args {
            ensure!(a.len() <= 1024 && !a.contains('\0'), "invalid config arg");
            argv.push(a.clone());
        }
    }
    if let Some(extra) = args.get("args").and_then(Value::as_array) {
        ensure!(extra.len() <= 64, "too many args (max 64)");
        for item in extra {
            let s = item.as_str().context("every entry in `args` must be a string")?;
            ensure!(s.len() <= 1024 && !s.contains('\0'), "invalid arg value");
            argv.push(s.to_owned());
        }
    }

    let size = args
        .get("size")
        .and_then(Value::as_array)
        .and_then(|a| {
            (a.len() == 2)
                .then(|| Some([a[0].as_f64()?, a[1].as_f64()?]))
                .flatten()
        })
        .or_else(|| cfg.as_ref().and_then(|c| c.size));
    if let Some([w, h]) = size {
        ensure!(
            w.is_finite() && h.is_finite() && (100.0..=8192.0).contains(&w) && (100.0..=8192.0).contains(&h),
            "size must be within [100..8192, 100..8192]"
        );
        argv.push("--size".to_owned());
        argv.push(format!("{}x{}", w.round() as u32, h.round() as u32));
    }

    if let Some(scale) = args["scale"]
        .as_f64()
        .or_else(|| cfg.as_ref().and_then(|c| c.scale))
    {
        ensure!(scale.is_finite() && (0.5..=4.0).contains(&scale), "scale must be in 0.5..=4.0");
        argv.push("--scale".to_owned());
        argv.push(format!("{scale}"));
    }

    if let Some(backend) = args["backend"]
        .as_str()
        .or_else(|| cfg.as_ref().and_then(|c| c.backend.as_deref()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        argv.push("--backend".to_owned());
        argv.push(backend.to_owned());
    }

    if let Some(state) = args["state"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        argv.push("--state".to_owned());
        argv.push(state.to_owned());
    }
    if let Some(dock) = args["dock"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        argv.push("--dock".to_owned());
        argv.push(dock.to_owned());
    }
    if let Some(theme) = args["theme"]
        .as_str()
        .or_else(|| cfg.as_ref().and_then(|c| c.theme.as_deref()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        argv.push("--theme".to_owned());
        argv.push(theme.to_owned());
    }
    if let Some(kernel_url) = args["kernel_url"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let validated = validate_loopback_url(kernel_url)?;
        argv.push("--kernel-url".to_owned());
        argv.push(validated);
    }
    if let Some(settle_ms) = args["settle_ms"]
        .as_u64()
        .or_else(|| cfg.as_ref().and_then(|c| c.settle_ms))
    {
        argv.push("--settle-ms".to_owned());
        argv.push(settle_ms.clamp(0, 30_000).to_string());
    }

    let mut cmd = Command::new(&binary_canonical);
    cmd.args(&argv)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_no_window(&mut cmd);
    apply_extra_env(&mut cmd, args)?;

    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawn headless UI binary `{binary_display}`"))?;
    let pid = child.id();
    let stdin = child.stdin.take().context("capture headless UI stdin")?;
    let stdout = BufReader::new(child.stdout.take().context("capture headless UI stdout")?);
    let stderr = child.stderr.take().context("capture headless UI stderr")?;

    let stderr_tail = Arc::new(StdMutex::new(VecDeque::new()));
    let stderr_task = spawn_stderr_drainer(stderr, stderr_tail.clone());

    let mut session = LiveSession {
        child,
        stdin,
        stdout,
        stderr_tail,
        stderr_task,
        binary_display: binary_display.clone(),
        binary_canonical,
        pid,
        ready: Value::Null,
        last_used: Instant::now(),
        shot_seq: 0,
    };

    let open_timeout = Duration::from_millis(
        args["timeout_ms"]
            .as_u64()
            .unwrap_or(DEFAULT_OPEN_TIMEOUT_MS)
            .clamp(1000, 120_000),
    );
    let cancel = current_task_scope().map(|t| t.cancel);
    let (ready, skipped_lines) = match read_json_line_bounded(
        &mut session.stdout,
        open_timeout,
        cancel.as_ref(),
        |v| v.get("ready").and_then(Value::as_bool) == Some(true),
    )
    .await
    {
        Ok(ok) => ok,
        Err(err) => {
            let tail = session.stderr_string();
            session.shutdown().await;
            return Err(anyhow!(
                "headless UI `{binary_display}` failed handshake: {err:#}{}",
                format_stderr_suffix(&tail)
            ));
        }
    };
    session.ready = ready.clone();
    session.last_used = Instant::now();

    pool.sessions
        .lock()
        .await
        .insert(key, Arc::new(AsyncMutex::new(session)));

    let mut out = json!({
        "ok": true,
        "reused": false,
        "session_id": session_id,
        "binary": binary_display,
        "pid": pid,
        "ready": ready,
    });
    if !skipped_lines.is_empty() {
        out["startup_stdout_skipped"] = json!(skipped_lines);
    }
    Ok(out)
}

async fn get_session(root: &Path, args: &Value) -> Result<(SessionKey, SessionHandle)> {
    let pool = pool();
    pool.sweep_idle().await;
    let session_id = sanitize_session_id(args["session_id"].as_str())?;
    let key = SessionKey {
        root: canonical_root_key(root),
        task_id: current_task_id(),
        session_id: session_id.clone(),
    };
    let handle = pool.get(&key).await.ok_or_else(|| {
        anyhow!(
            "headless_ui session `{session_id}` is not open; call headless_ui.open({{ ... }}) first"
        )
    })?;
    Ok((key, handle))
}

async fn exec_one_action(
    root: &Path,
    key: &SessionKey,
    session: &mut LiveSession,
    raw_action: &Value,
    action_timeout: Duration,
    cancel: Option<&CancellationToken>,
) -> Result<Value> {
    let mut obj = raw_action
        .as_object()
        .cloned()
        .context("each headless UI action must be a JSON object")?;
    let op = obj
        .get("op")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .context("headless UI action missing string `op`")?
        .to_owned();
    ensure!(
        op != "quit",
        "use headless_ui.close to terminate a session instead of sending `quit` in act"
    );

    let mut shot_path: Option<PathBuf> = None;
    if op == "screenshot" {
        session.shot_seq += 1;
        let out_path = resolve_screenshot_out(
            root,
            obj.get("out").and_then(Value::as_str),
            &key.task_id,
            &key.session_id,
            session.shot_seq,
        )?;
        obj.insert(
            "out".to_owned(),
            Value::String(display_path(&out_path)),
        );
        shot_path = Some(out_path);
    }

    let wire_action = Value::Object(obj.clone());
    let resp = session.send_action(&wire_action, action_timeout, cancel).await?;
    let ok = resp.get("ok").and_then(Value::as_bool).unwrap_or(false);

    let mut entry = Map::new();
    entry.insert("op".to_owned(), Value::String(op.clone()));
    entry.insert("ok".to_owned(), Value::Bool(ok));
    if let Some(res) = resp.get("result") {
        entry.insert("result".to_owned(), res.clone());
    }
    if let Some(err) = resp.get("error") {
        entry.insert("error".to_owned(), err.clone());
    }

    if ok {
        if let Some(png_path) = shot_path {
            entry.insert(
                "path".to_owned(),
                Value::String(relative_posix(root, &png_path)),
            );
            let crop = obj.get("crop");
            let zoom = obj.get("zoom").and_then(Value::as_u64);
            if let Ok(Some(artifact)) = register_screenshot_artifact(
                root,
                &png_path,
                &key.session_id,
                &session.binary_display,
                crop,
                zoom,
            )
            .await
            {
                if let Some(id) = artifact.get("artifact_id") {
                    entry.insert("artifact_id".to_owned(), id.clone());
                }
                if let Some(w) = artifact.get("width") {
                    entry.insert("width".to_owned(), w.clone());
                }
                if let Some(h) = artifact.get("height") {
                    entry.insert("height".to_owned(), h.clone());
                }
                entry.insert("visual_artifact".to_owned(), artifact);
            }
        }
    }

    Ok(Value::Object(entry))
}

async fn handle_act(root: &Path, args: &Value) -> Result<Value> {
    let single = args.get("action");
    let batch = args.get("actions").and_then(Value::as_array);
    ensure!(
        single.is_some() ^ batch.is_some(),
        "provide exactly one of `action` or `actions`"
    );

    let (key, handle) = get_session(root, args).await?;
    let stop_on_error = args["stop_on_error"].as_bool().unwrap_or(true);
    let action_timeout = Duration::from_millis(
        args["timeout_ms"]
            .as_u64()
            .unwrap_or(DEFAULT_ACT_TIMEOUT_MS)
            .clamp(500, 120_000),
    );
    let cancel = current_task_scope().map(|t| t.cancel);

    if let Some(action) = single {
        let mut guard = handle.lock().await;
        match exec_one_action(root, &key, &mut guard, action, action_timeout, cancel.as_ref()).await
        {
            Ok(mut res) => {
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("session_id".to_owned(), Value::String(key.session_id));
                }
                Ok(res)
            }
            Err(err) => {
                drop(guard);
                if let Some(dead) = pool().remove(&key).await {
                    shutdown_handle(dead).await;
                }
                Err(err)
            }
        }
    } else {
        let actions = batch.unwrap();
        ensure!(!actions.is_empty() && actions.len() <= 100, "`actions` must contain 1..=100 items");
        let mut results = Vec::with_capacity(actions.len());
        let mut all_ok = true;
        let mut guard = handle.lock().await;
        for action in actions {
            match exec_one_action(root, &key, &mut guard, action, action_timeout, cancel.as_ref()).await
            {
                Ok(item) => {
                    let step_ok = item["ok"].as_bool().unwrap_or(false);
                    results.push(item);
                    if !step_ok {
                        all_ok = false;
                        if stop_on_error {
                            break;
                        }
                    }
                }
                Err(err) => {
                    drop(guard);
                    if let Some(dead) = pool().remove(&key).await {
                        shutdown_handle(dead).await;
                    }
                    return Err(err);
                }
            }
        }
        Ok(json!({
            "ok": all_ok,
            "session_id": key.session_id,
            "completed": results.len(),
            "total": actions.len(),
            "results": results,
        }))
    }
}

async fn handle_screenshot(root: &Path, args: &Value) -> Result<Value> {
    let mut action = Map::new();
    action.insert("op".to_owned(), Value::String("screenshot".to_owned()));
    if let Some(out) = args.get("out").and_then(Value::as_str) {
        action.insert("out".to_owned(), Value::String(out.to_owned()));
    }
    if let Some(crop) = args.get("crop") {
        action.insert("crop".to_owned(), crop.clone());
    }
    if let Some(zoom) = args.get("zoom") {
        action.insert("zoom".to_owned(), zoom.clone());
    }
    let act_args = json!({
        "session_id": args.get("session_id").cloned().unwrap_or(Value::Null),
        "action": Value::Object(action),
        "timeout_ms": args["timeout_ms"].as_u64().unwrap_or(DEFAULT_SHOT_TIMEOUT_MS),
    });
    handle_act(root, &act_args).await
}

async fn handle_dump_tree(root: &Path, args: &Value) -> Result<Value> {
    let max_nodes = args["max_nodes"]
        .as_u64()
        .unwrap_or(DEFAULT_MAX_TREE_NODES as u64)
        .clamp(1, 1000) as usize;
    let mut action = Map::new();
    action.insert("op".to_owned(), Value::String("dump_tree".to_owned()));
    if let Some(filter) = args.get("filter").and_then(Value::as_str) {
        action.insert("filter".to_owned(), Value::String(filter.to_owned()));
    }
    if let Some(kind) = args.get("kind").and_then(Value::as_str) {
        action.insert("kind".to_owned(), Value::String(kind.to_owned()));
    }
    let act_args = json!({
        "session_id": args.get("session_id").cloned().unwrap_or(Value::Null),
        "action": Value::Object(action),
        "timeout_ms": args["timeout_ms"].as_u64().unwrap_or(DEFAULT_ACT_TIMEOUT_MS),
    });
    let mut res = handle_act(root, &act_args).await?;
    if let Some(nodes) = res
        .pointer_mut("/result/nodes")
        .and_then(Value::as_array_mut)
    {
        let total = nodes.len();
        if total > max_nodes {
            nodes.truncate(max_nodes);
            if let Some(result_obj) = res.get_mut("result").and_then(Value::as_object_mut) {
                result_obj.insert("total_nodes".to_owned(), json!(total));
                result_obj.insert("truncated".to_owned(), json!(true));
            }
        }
    }
    Ok(res)
}

async fn handle_find_text(root: &Path, args: &Value) -> Result<Value> {
    let text = args["text"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("`text` is required")?;
    let mut action = Map::new();
    action.insert("op".to_owned(), Value::String("find_text".to_owned()));
    action.insert("text".to_owned(), Value::String(text.to_owned()));
    if let Some(exact) = args.get("exact").and_then(Value::as_bool) {
        action.insert("exact".to_owned(), Value::Bool(exact));
    }
    let act_args = json!({
        "session_id": args.get("session_id").cloned().unwrap_or(Value::Null),
        "action": Value::Object(action),
        "timeout_ms": args["timeout_ms"].as_u64().unwrap_or(DEFAULT_ACT_TIMEOUT_MS),
    });
    handle_act(root, &act_args).await
}

async fn handle_presets(root: &Path, args: &Value) -> Result<Value> {
    let cfg = load_project_config(root)?;
    let (binary_canonical, binary_display) =
        resolve_binary_path(root, args["binary"].as_str(), cfg.as_ref())?;
    let presets_flag = validate_flag(
        args["presets_flag"]
            .as_str()
            .or_else(|| cfg.as_ref().and_then(|c| c.presets_flag.as_deref()))
            .unwrap_or(DEFAULT_PRESETS_FLAG),
        "presets_flag",
    )?;
    let cwd = resolve_cwd(root, None, cfg.as_ref())?;
    let wait = Duration::from_millis(
        args["timeout_ms"]
            .as_u64()
            .unwrap_or(DEFAULT_PRESETS_TIMEOUT_MS)
            .clamp(1000, 60_000),
    );

    let mut cmd = Command::new(&binary_canonical);
    cmd.arg(&presets_flag)
        .current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_no_window(&mut cmd);

    let output = timeout(wait, cmd.output())
        .await
        .map_err(|_| anyhow!("`{binary_display} {presets_flag}` timed out after {}ms", wait.as_millis()))?
        .with_context(|| format!("run `{binary_display} {presets_flag}`"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "`{binary_display} {presets_flag}` exited with {}: {}",
            output.status,
            stderr.trim()
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    let presets: Value = serde_json::from_str(trimmed).with_context(|| {
        format!(
            "`{binary_display} {presets_flag}` did not output valid JSON (got: {})",
            trimmed.chars().take(200).collect::<String>()
        )
    })?;
    let count = presets.as_array().map(|a| a.len()).unwrap_or(0);
    Ok(json!({
        "ok": true,
        "binary": binary_display,
        "count": count,
        "presets": presets,
    }))
}

async fn handle_sessions(root: &Path) -> Result<Value> {
    let pool = pool();
    pool.sweep_idle().await;
    let root_key = canonical_root_key(root);
    let task_id = current_task_id();
    let handles: Vec<(String, SessionHandle)> = {
        let map = pool.sessions.lock().await;
        map.iter()
            .filter(|(k, _)| k.root == root_key && k.task_id == task_id)
            .map(|(k, h)| (k.session_id.clone(), h.clone()))
            .collect()
    };
    let mut items = Vec::with_capacity(handles.len());
    for (session_id, handle) in handles {
        let mut guard = handle.lock().await;
        items.push(json!({
            "session_id": session_id,
            "binary": guard.binary_display,
            "pid": guard.pid,
            "alive": guard.is_alive(),
            "idle_ms": guard.last_used.elapsed().as_millis() as u64,
            "ready": guard.ready,
        }));
    }
    Ok(json!({
        "ok": true,
        "count": items.len(),
        "sessions": items,
    }))
}

async fn handle_close(root: &Path, args: &Value) -> Result<Value> {
    let pool = pool();
    let task_id = current_task_id();
    if args["all"].as_bool().unwrap_or(false) {
        let closed = pool.close_task(root, &task_id).await;
        return Ok(json!({ "ok": true, "closed_count": closed }));
    }
    let session_id = sanitize_session_id(args["session_id"].as_str())?;
    let key = SessionKey {
        root: canonical_root_key(root),
        task_id,
        session_id: session_id.clone(),
    };
    if let Some(handle) = pool.remove(&key).await {
        shutdown_handle(handle).await;
        Ok(json!({ "ok": true, "session_id": session_id, "closed": true }))
    } else {
        Ok(json!({ "ok": true, "session_id": session_id, "closed": false }))
    }
}

async fn execute(workspace: &Workspace, name: &str, args: Value) -> Result<Value> {
    let root = workspace.root();
    match name {
        "headless_ui__open" => handle_open(root, &args).await,
        "headless_ui__act" => handle_act(root, &args).await,
        "headless_ui__screenshot" => handle_screenshot(root, &args).await,
        "headless_ui__dump_tree" => handle_dump_tree(root, &args).await,
        "headless_ui__find_text" => handle_find_text(root, &args).await,
        "headless_ui__presets" => handle_presets(root, &args).await,
        "headless_ui__sessions" => handle_sessions(root).await,
        "headless_ui__close" => handle_close(root, &args).await,
        _ => bail!("unknown headless_ui tool `{name}`"),
    }
}

pub fn package() -> Result<Package> {
    let definitions: Vec<Value> = serde_json::from_str(include_str!("tools.json"))?;
    let mut tools = BTreeMap::new();
    for definition in definitions {
        let name = definition["name"]
            .as_str()
            .context("headless_ui tool name missing")?
            .to_owned();
        let perm = permission(&name)
            .with_context(|| format!("headless_ui tool `{name}` has no permission policy"))?;
        let handler: ToolHandler = Arc::new(|workspace, name, args| {
            Box::pin(async move { execute(&workspace, &name, args).await })
        });
        tools.insert(
            name,
            NativeTool {
                definition,
                handler,
                permission: perm,
            },
        );
    }

    let on_unmount = Arc::new(|| {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async {
                let _ = pool().close_all().await;
            });
        }
    });

    let root = std::env::var_os("GROW_RESOURCES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    crate::server::skill_packages::load_builtin(
        &root.join("src/server/builtin_plugins/headless_ui"),
        Arc::new(NativeContributions {
            tools,
            frontend_entries: vec![],
            on_unmount: Some(on_unmount),
        }),
    )
}

#[cfg(test)]
mod tests;
