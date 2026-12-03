#![allow(dead_code)]
//! Cross-platform Rust kernel connection & typed API client.
//!
//! Connects to the local `codex-workspace-mcp` / `grow-agent` Rust kernel over loopback:
//! - Reuses an already running local QuickAgent kernel if available, OR spawns one cleanly
//!   with `CREATE_NO_WINDOW` + Kill-on-Close Job Object on Windows and clean pipe drop on Unix.
//! - Shares the exact same SQLite session store & `.quickagent/blueprint/` as the Tauri React shell.

use anyhow::{Context, Result, anyhow, bail};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};


mod client_chat;
mod client_workbenches;
mod db;
mod extractors;
mod git;
mod links_and_diff;
mod memory;
mod os_and_paths;
mod types_and_parsers;
#[cfg(test)]
mod tests;

pub use db::*;
pub use extractors::*;
pub use git::*;
pub use links_and_diff::*;
pub use memory::*;
pub use os_and_paths::*;
pub use types_and_parsers::*;

pub struct KernelProcess {
    child: Mutex<Option<Child>>,
    #[cfg(windows)]
    _job: Option<std::os::windows::io::OwnedHandle>,
}

#[cfg(windows)]
fn attach_kill_on_close_job(child: &Child) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if handle.is_null() {
            return None;
        }
        let owned = OwnedHandle::from_raw_handle(handle);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of_val(&info) as u32,
        ) == 0
        {
            return None;
        }
        if AssignProcessToJobObject(handle, child.as_raw_handle()) == 0 {
            return None;
        }
        Some(owned)
    }
}

impl Drop for KernelProcess {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.child.lock()
            && let Some(mut child) = guard.take()
        {
            #[cfg(unix)]
            {
                let pid = child.id() as i32;
                if pid > 0 {
                    unsafe {
                        // Ask the kernel process group to shut down gracefully first
                        // so `runtime.shutdown()` cleanly reaps plugin subprocesses.
                        libc::kill(-pid, libc::SIGTERM);
                    }
                    drop(child.stdin.take());
                    let deadline = std::time::Instant::now() + Duration::from_millis(500);
                    let mut exited = false;
                    while std::time::Instant::now() < deadline {
                        if matches!(child.try_wait(), Ok(Some(_))) {
                            exited = true;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    if !exited {
                        unsafe {
                            libc::kill(-pid, libc::SIGKILL);
                        }
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    return;
                }
            }
            drop(child.stdin.take());
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Cross-platform QuickAgent desktop data directory (`com.grow.agent`).
pub fn desktop_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("com.grow.agent");
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(profile)
                .join("AppData")
                .join("Roaming")
                .join("com.grow.agent");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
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
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("com.grow.agent");
        }
    }
    std::env::temp_dir().join("com.grow.agent")
}

fn find_kernel_binary() -> Result<PathBuf> {
    if let Some(env_bin) = std::env::var_os("QUICKAGENT_KERNEL_BIN").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(env_bin);
        if p.is_file() {
            return Ok(p);
        }
    }
    let exe_name = if cfg!(windows) {
        "codex-workspace-mcp.exe"
    } else {
        "codex-workspace-mcp"
    };
    let sidecar_name = if cfg!(windows) {
        "grow-agent.exe"
    } else {
        "grow-agent"
    };
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().unwrap_or(&manifest_dir);
    let mut candidates = Vec::new();
    if let Ok(cur_exe) = std::env::current_exe()
        && let Some(dir) = cur_exe.parent()
    {
        candidates.push(dir.join(sidecar_name));
        candidates.push(dir.join(exe_name));
        // macOS `.app/Contents/MacOS/quickagent-iced` -> `../Resources/`
        if let Some(contents_dir) = dir.parent() {
            let res_dir = contents_dir.join("Resources");
            candidates.push(res_dir.join(sidecar_name));
            candidates.push(res_dir.join(exe_name));
        }
    }
    candidates.push(repo_root.join("target").join("release").join(exe_name));
    candidates.push(repo_root.join("desktop").join("target").join("release").join(sidecar_name));
    candidates.push(repo_root.join("target").join("debug").join(exe_name));

    for path in &candidates {
        if path.is_file() {
            return Ok(path.clone());
        }
    }
    bail!(
        "找不到本地 Rust 内核二进制（已检查 {} 等路径）；请先在仓库根目录编译 `cargo build --release --bin codex-workspace-mcp`",
        candidates[0].display()
    )
}

fn resolve_resources_dir() -> PathBuf {
    if let Ok(cur_exe) = std::env::current_exe()
        && let Some(exe_dir) = cur_exe.parent()
    {
        if exe_dir.join("bundled_plugins").is_dir()
            || exe_dir
                .join("src")
                .join("server")
                .join("builtin_plugins")
                .is_dir()
        {
            return exe_dir.to_path_buf();
        }
        if let Some(contents_dir) = exe_dir.parent() {
            let mac_res = contents_dir.join("Resources");
            if mac_res.join("bundled_plugins").is_dir() || mac_res.join("skills").is_dir() {
                return mac_res;
            }
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir.parent().unwrap_or(&manifest_dir).to_path_buf()
}

#[derive(Clone)]
pub struct KernelClient {
    pub base_url: String,
    pub(super) http: Client,
    pub _process: Option<Arc<KernelProcess>>,
}

impl std::fmt::Debug for KernelClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KernelClient")
            .field("base_url", &self.base_url)
            .finish()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SendReceipt {
    pub turn: Option<u64>,
    pub seq: Option<i64>,
}

impl KernelClient {
    /// Connect strictly to an explicit QuickAgent kernel URL (e.g. an `--isolated` instance)
    /// without touching the live desktop port file or spawning a new process.
    #[cfg(test)]
    pub(crate) fn test_client() -> Self {
        std::thread::spawn(|| Self {
            base_url: "http://127.0.0.1:1".into(),
            http: Client::builder().no_proxy().build().unwrap(),
            _process: None,
        }).join().unwrap()
    }

    pub fn connect_url(url: &str) -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .no_proxy()
            .build()?;
        let trimmed = url.trim().trim_end_matches('/').to_owned();
        if trimmed.is_empty() {
            bail!("kernel URL is empty");
        }
        if !Self::probe_ready(&http, &trimmed) {
            bail!("kernel at {trimmed} is not ready");
        }
        Ok(Self {
            base_url: trimmed,
            http,
            _process: None,
        })
    }

    /// Attach to an already-running local QuickAgent kernel or spawn one cleanly.
    pub fn connect_or_spawn() -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .no_proxy()
            .build()?;

        // 1. Explicit override URL (e.g. `QUICKAGENT_KERNEL_URL=http://127.0.0.1:41201`)
        if let Some(url) = std::env::var("QUICKAGENT_KERNEL_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            let trimmed = url.trim_end_matches('/').to_owned();
            if Self::probe_ready(&http, &trimmed) {
                return Ok(Self {
                    base_url: trimmed,
                    http,
                    _process: None,
                });
            }
        }

        // 2. Check saved desktop port first so we seamlessly share a live desktop kernel.
        let data_dir = desktop_data_dir();
        let workspace = data_dir.join("workspace");
        let _ = std::fs::create_dir_all(&workspace);

        let port_file = data_dir.join("port");
        if let Ok(raw) = std::fs::read_to_string(&port_file)
            && let Ok(saved_port) = raw.trim().parse::<u16>()
            && saved_port > 0
        {
            let candidate = format!("http://127.0.0.1:{saved_port}");
            if Self::probe_ready(&http, &candidate) {
                return Ok(Self {
                    base_url: candidate,
                    http,
                    _process: None,
                });
            }
        }

        // 3. Pick a free local loopback port and spawn the Rust kernel sidecar cleanly.
        let socket = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = socket.local_addr()?.port();
        drop(socket);

        let bin = find_kernel_binary()?;
        let resources = resolve_resources_dir();

        let mut cmd = Command::new(&bin);
        cmd.arg("--desktop-agent")
            .env("WORKSPACE_ROOT", &workspace)
            .env("AGENT_WEB_DIR", resources.join("frontend").join("dist"))
            .env("GROW_RESOURCES_DIR", &resources)
            .env("GROW_DESKTOP_BIND", format!("127.0.0.1:{port}"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Ok(cur_exe) = std::env::current_exe()
            && let Some(exe_dir) = cur_exe.parent()
        {
            let rg_name = if cfg!(windows) { "rg.exe" } else { "rg" };
            let rg_beside = exe_dir.join(rg_name);
            if rg_beside.is_file() {
                let path_var = std::env::var_os("PATH").unwrap_or_default();
                let mut paths = vec![exe_dir.to_path_buf()];
                paths.extend(std::env::split_paths(&path_var));
                if let Ok(joined) = std::env::join_paths(paths) {
                    cmd.env("PATH", joined);
                }
            }
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
            // Note: Do NOT set Linux `PR_SET_PDEATHSIG` here! `connect_or_spawn()` runs inside a
            // Tokio `spawn_blocking` worker thread whose idle timeout (~10s) exits the thread and
            // would spuriously SIGTERM the live backend while `quickagent-iced` is still running.
            // Process-level orphan cleanup is handled cleanly via the piped `stdin` EOF watcher in
            // `codex-workspace-mcp --desktop-agent` (OS closes all FDs even on SIGKILL/crash).
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("启动 Rust 内核失败: {}", bin.display()))?;
        #[cfg(windows)]
        let job = attach_kill_on_close_job(&child);

        let stdout = child.stdout.take().context("内核 stdout 不可用")?;
        let (tx, rx) = mpsc::sync_channel::<u16>(1);
        std::thread::spawn(move || {
            let mut tx = Some(tx);
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(val) = line.strip_prefix("GROW_DESKTOP_PORT=")
                    && let Ok(p) = val.trim().parse::<u16>()
                    && let Some(sender) = tx.take()
                {
                    let _ = sender.send(p);
                }
            }
        });

        let bound_port = rx
            .recv_timeout(Duration::from_secs(15))
            .unwrap_or(port);
        let base_url = format!("http://127.0.0.1:{bound_port}");

        for _ in 0..40 {
            if Self::probe_ready(&http, &base_url) {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }

        Ok(Self {
            base_url,
            http,
            _process: Some(Arc::new(KernelProcess {
                child: Mutex::new(Some(child)),
                #[cfg(windows)]
                _job: job,
            })),
        })
    }

    pub(super) fn probe_ready(http: &Client, base_url: &str) -> bool {
        http.get(format!("{base_url}/agent/info"))
            .timeout(Duration::from_secs(2))
            .send()
            .ok()
            .and_then(|r| r.json::<Value>().ok())
            .is_some_and(|v| v["ready"].as_bool() == Some(true))
    }

    pub(super) fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str, same_origin: bool) -> Result<T> {
        let mut req = self.http.get(format!("{}{path}", self.base_url));
        if same_origin {
            req = req.header("Sec-Fetch-Site", "same-origin");
        }
        let resp = req.send()?;
        let status = resp.status();
        let text = resp.text()?;
        if !status.is_success() {
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_owned))
                .unwrap_or_else(|| format!("HTTP {status}: {text}"));
            return Err(anyhow!(msg));
        }
        Ok(serde_json::from_str(&text)?)
    }

    pub(super) fn send_json<T: for<'de> Deserialize<'de>>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &impl Serialize,
        same_origin: bool,
    ) -> Result<T> {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base_url))
            .json(body);
        if same_origin {
            req = req.header("Sec-Fetch-Site", "same-origin");
        }
        let resp = req.send()?;
        let status = resp.status();
        let text = resp.text()?;
        if !status.is_success() {
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_owned))
                .unwrap_or_else(|| format!("HTTP {status}: {text}"));
            return Err(anyhow!("{status}::{msg}"));
        }
        Ok(serde_json::from_str(&text)?)
    }

}
