#![allow(dead_code)]
//! Cross-platform Rust kernel connection & typed API client.
//!
//! Connects to the local `codex-workspace-mcp` / `grow-agent` Rust kernel over loopback:
//! - Reuses an already running local QuickAgent kernel if available, OR spawns one cleanly
//!   with `CREATE_NO_WINDOW` + Kill-on-Close Job Object on Windows and clean pipe drop on Unix.
//! - Shares the exact same SQLite session store & `.quickagent/blueprint/` as the Tauri React shell.

use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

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
            drop(child.stdin.take());
            #[cfg(unix)]
            {
                let pid = child.id() as i32;
                if pid > 0 {
                    unsafe extern "C" {
                        fn kill(pid: i32, sig: i32) -> i32;
                    }
                    unsafe {
                        // Terminate entire process group so grandchild processes do not leak.
                        kill(-pid, 15); // SIGTERM
                    }
                    std::thread::sleep(Duration::from_millis(80));
                    unsafe {
                        kill(-pid, 9); // SIGKILL
                    }
                }
            }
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
    http: Client,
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

    fn probe_ready(http: &Client, base_url: &str) -> bool {
        http.get(format!("{base_url}/agent/info"))
            .timeout(Duration::from_secs(2))
            .send()
            .ok()
            .and_then(|r| r.json::<Value>().ok())
            .is_some_and(|v| v["ready"].as_bool() == Some(true))
    }

    fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str, same_origin: bool) -> Result<T> {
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

    fn send_json<T: for<'de> Deserialize<'de>>(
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

    pub fn list_tasks(&self, limit: usize) -> Result<Vec<TaskItem>> {
        let res: TasksEnvelope = self.get_json(&format!("/agent/tasks?limit={limit}"), false)?;
        Ok(res.tasks)
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectItem>> {
        let res: ProjectsEnvelope = self.get_json("/agent/workspaces", false)?;
        Ok(res.projects)
    }

    pub fn add_project(&self, path: &str, title: Option<&str>) -> Result<ProjectItem> {
        let mut body = json!({ "path": path });
        if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
            body["title"] = json!(t);
        }
        self.send_json(reqwest::Method::POST, "/agent/workspaces", &body, false)
    }

    pub fn rename_project(&self, path: &str, title: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::PATCH,
            "/agent/workspaces",
            &json!({ "path": path, "title": title }),
            false,
        )?;
        Ok(())
    }

    pub fn remove_project(&self, path: &str) -> Result<()> {
        let resp = self
            .http
            .delete(format!("{}/agent/workspaces", self.base_url))
            .json(&json!({ "path": path }))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn search_workspace_files(&self, query: &str) -> Result<Vec<String>> {
        let q = urlencoding::encode(query);
        let raw: Value = self.get_json(&format!("/agent/workspace/files?q={q}"), false)?;
        Ok(raw["files"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v["path"].as_str().or_else(|| v.as_str()).map(str::to_owned))
                    .take(20)
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn list_slash_commands(&self) -> Result<Vec<(String, String)>> {
        let raw: Value = self.get_json("/agent/commands", false)?;
        Ok(raw["commands"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| {
                        let name = v["name"].as_str()?.to_owned();
                        let desc = v["description"].as_str().unwrap_or("").to_owned();
                        Some((name, desc))
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn probe_image_capability(
        &self,
        revision: &str,
        provider: &str,
        model: &str,
    ) -> Result<String> {
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/settings/probe-image",
            &json!({ "revision": revision, "provider": provider, "model": model }),
            false,
        )?;
        let ok = raw["probe"]["supports_images"].as_bool().unwrap_or(false)
            || raw["probe"]["ok"].as_bool().unwrap_or(false);
        let msg = raw["probe"]["message"]
            .as_str()
            .unwrap_or(if ok { "该模型支持图像理解" } else { "探测完成（可能不支持图像）" });
        Ok(msg.to_owned())
    }

    pub fn fetch_visual_artifact_cached(
        &self,
        task_id: &str,
        artifact_id: &str,
    ) -> Result<PathBuf> {
        let cache_dir = std::env::temp_dir().join("quickagent-iced-visuals");
        let _ = std::fs::create_dir_all(&cache_dir);
        let safe_id: String = artifact_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let target = cache_dir.join(format!("{safe_id}.png"));
        if target.is_file() {
            return Ok(target);
        }
        let url = format!(
            "{}/agent/tasks/{}/visual-artifacts/{}/image",
            self.base_url,
            urlencoding::encode(task_id),
            urlencoding::encode(artifact_id),
        );
        let resp = self.http.get(&url).send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        let bytes = resp.bytes()?;
        std::fs::write(&target, &bytes)?;
        Ok(target)
    }

    pub fn get_server_info(&self) -> Result<ServerInfo> {
        self.get_json("/agent/info", false)
    }

    pub fn update_session(&self, task_id: &str, body: Value) -> Result<()> {
        let id = urlencoding::encode(task_id);
        let _: Value = self.send_json(
            reqwest::Method::PATCH,
            &format!("/agent/sessions/{id}"),
            &body,
            false,
        )?;
        Ok(())
    }

    pub fn delete_session(&self, task_id: &str) -> Result<()> {
        let id = urlencoding::encode(task_id);
        let resp = self
            .http
            .delete(format!("{}/agent/sessions/{id}", self.base_url))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn decide_approval(&self, task_id: &str, call_id: &str, decision: &str) -> Result<()> {
        let id = urlencoding::encode(task_id);
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/approvals"),
            &json!({ "call_id": call_id, "decision": decision }),
            false,
        )?;
        Ok(())
    }

    pub fn get_task_events(&self, task_id: &str) -> Result<Vec<AgentEventItem>> {
        let id = urlencoding::encode(task_id);
        let res: EventsEnvelope = self.get_json(&format!("/agent/tasks/{id}/events"), false)?;
        Ok(res.events)
    }

    pub fn get_task_frames(&self, task_id: &str) -> Result<Vec<TaskFrameItem>> {
        let id = urlencoding::encode(task_id);
        let res: Value = self.get_json(&format!("/agent/tasks/{id}/frames"), false)?;
        let list = res["frames"].as_array().cloned().unwrap_or_default();
        Ok(list
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect())
    }

    pub fn search_sessions(&self, query: &str) -> Result<Vec<(String, String)>> {
        let q = urlencoding::encode(query.trim());
        let raw: Value = self.get_json(&format!("/agent/sessions/search?q={q}"), false)?;
        let matches = raw["matches"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| {
                        let tid = m["task_id"].as_str()?.to_owned();
                        let snippet = m["snippet"].as_str().unwrap_or("").to_owned();
                        Some((tid, snippet))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(matches)
    }

    pub fn get_task(&self, task_id: &str) -> Result<TaskItem> {
        let id = urlencoding::encode(task_id);
        self.get_json(&format!("/agent/tasks/{id}"), false)
    }

    pub fn update_task_generation(&self, task_id: &str, body: Value) -> Result<TaskItem> {
        let id = urlencoding::encode(task_id);
        self.send_json(
            reqwest::Method::PATCH,
            &format!("/agent/tasks/{id}"),
            &body,
            false,
        )
    }

    pub fn update_permission(&self, task_id: &str, mode: &str) -> Result<TaskItem> {
        let id = urlencoding::encode(task_id);
        self.send_json(
            reqwest::Method::PATCH,
            &format!("/agent/tasks/{id}"),
            &json!({"permission_mode": mode}),
            false,
        )
    }

    pub fn get_settings(&self) -> Result<SettingsSummary> {
        let raw: Value = self.get_json("/agent/settings/data", false)?;
        Ok(parse_settings_summary(&raw))
    }

    pub fn set_generation_options(
        &self,
        provider_id: Option<&str>,
        model_id: Option<&str>,
        reasoning_effort: Option<&str>,
        fast_mode: Option<bool>,
    ) -> Result<()> {
        let current: Value = self.get_json("/agent/settings/data", false)?;
        let revision = current["revision"].as_str().unwrap_or("").to_owned();
        let providers = current["providers"].as_array().cloned().unwrap_or_default();
        let next_provider = provider_id
            .map(str::to_owned)
            .unwrap_or_else(|| current["orchestrator_provider"].as_str().unwrap_or("").to_owned());
        let next_model = model_id
            .map(str::to_owned)
            .unwrap_or_else(|| current["orchestrator_model"].as_str().unwrap_or("").to_owned());
        let next_effort = reasoning_effort
            .map(str::to_owned)
            .unwrap_or_else(|| current["reasoning_effort"].as_str().unwrap_or("").to_owned());
        let next_fast = fast_mode.unwrap_or_else(|| current["fast_mode"].as_bool().unwrap_or(false));
        let mut payload = json!({
            "revision": revision,
            "providers": providers,
            "orchestrator_provider": if next_provider.is_empty() { Value::Null } else { json!(next_provider) },
            "orchestrator_model": if next_model.is_empty() { Value::Null } else { json!(next_model) },
            "reasoning_effort": next_effort,
            "fast_mode": next_fast,
        });
        for opt_key in [
            "bash_path",
            "pwsh_path",
            "web_search_provider",
            "visual_tool",
            "delegate_agent",
            "plugin_models",
        ] {
            if let Some(v) = current.get(opt_key)
                && !v.is_null()
            {
                payload[opt_key] = v.clone();
            }
        }
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            "/agent/settings/data",
            &payload,
            false,
        )?;
        Ok(())
    }

    /// Connect to `GET /agent/tasks/{id}/stream?since={since}` SSE stream (1:1 with `api.follow`).
    pub fn stream_task_events(
        &self,
        task_id: &str,
        since_seq: i64,
        stop: &std::sync::atomic::AtomicBool,
        mut on_event: impl FnMut(AgentEventItem),
    ) -> Result<()> {
        let id = urlencoding::encode(task_id);
        let url = format!("{}/agent/tasks/{id}/stream?since={since_seq}", self.base_url);
        let stream_client = Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        let resp = stream_client
            .get(&url)
            .header("Accept", "text/event-stream")
            .send()?;
        if !resp.status().is_success() {
            bail!("SSE HTTP {}", resp.status());
        }
        let mut reader = BufReader::new(resp);
        let mut line = String::new();
        let mut event_name = String::new();
        let mut data_buf = String::new();
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            line.clear();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                break;
            }
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            if trimmed.is_empty() {
                if !data_buf.is_empty()
                    && (event_name.is_empty() || event_name == "session/event")
                {
                    if let Ok(ev) = serde_json::from_str::<AgentEventItem>(&data_buf) {
                        on_event(ev);
                    }
                }
                event_name.clear();
                data_buf.clear();
                continue;
            }
            if let Some(ev_name) = trimmed.strip_prefix("event:") {
                event_name = ev_name.trim().to_owned();
            } else if let Some(data) = trimmed.strip_prefix("data:") {
                if !data_buf.is_empty() {
                    data_buf.push('\n');
                }
                data_buf.push_str(data.trim_start());
            }
        }
        Ok(())
    }

    pub fn create_session(&self, workspace: Option<&str>, kind: &str) -> Result<String> {
        let mut payload = json!({ "kind": kind });
        if let Some(ws) = workspace.filter(|s| !s.trim().is_empty()) {
            payload["workspace"] = json!(ws);
        }
        let res: Value = self.send_json(reqwest::Method::POST, "/agent/sessions", &payload, false)?;
        res["task_id"]
            .as_str()
            .map(str::to_owned)
            .context("missing task_id")
    }

    pub fn upload_attachment_binary(
        &self,
        task_id: &str,
        file_path: &std::path::Path,
    ) -> Result<String> {
        let name = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("attachment");
        let bytes = std::fs::read(file_path)?;
        let url = format!(
            "{}/api/session/uploadFileBinary?sessionId={}&name={}",
            self.base_url,
            urlencoding::encode(task_id),
            urlencoding::encode(name),
        );
        let resp = self
            .http
            .post(&url)
            .header("Content-Type", "application/octet-stream")
            .body(bytes)
            .send()?;
        let status = resp.status();
        let text = resp.text()?;
        let parsed: Value = serde_json::from_str(&text)
            .map_err(|_| anyhow!("HTTP {status}: {text}"))?;
        if !status.is_success() || parsed["ok"].as_bool() != Some(true) {
            let msg = parsed["error"]["message"]
                .as_str()
                .or_else(|| parsed["error"].as_str())
                .unwrap_or("附件上传失败");
            bail!("{msg}");
        }
        parsed["value"]["receiptId"]
            .as_str()
            .map(str::to_owned)
            .context("missing receiptId")
    }

    pub fn send_prompt_with_attachments(
        &self,
        task_id: &str,
        prompt: &str,
        permission_mode: Option<&str>,
        paths: &[String],
        generation: Option<&ChatGeneration>,
        request_id: &str,
    ) -> Result<SendReceipt> {
        let (prompt, content) = self.prepare_prompt_attachments(task_id, prompt, paths)?;
        self.send_prompt_request(task_id, prompt_payload(&prompt, permission_mode, content, generation, request_id))
    }

    fn prepare_prompt_attachments(&self, task_id: &str, prompt: &str, paths: &[String]) -> Result<(String, Vec<Value>)> {
        ensure!(paths.len() <= 20, "单条消息最多可发送 20 个附件");
        let mut prompt = prompt.to_owned();
        let mut content = Vec::with_capacity(paths.len());
        for path in paths {
            if copied_file_link(path).is_some() {
                // Keep the reference in the user message without uploading the file itself.
                if !prompt.is_empty() {
                    prompt.push_str("\n\n");
                }
                prompt.push_str(path);
                continue;
            }
            let receipt = self.upload_attachment_binary(task_id, Path::new(path))
                .with_context(|| format!("上传附件 {}", workspace_basename(path)))?;
            content.push(json!({"type":"file","receiptId":receipt}));
        }
        Ok((prompt, content))
    }

    pub fn fetch_user_attachment(&self, task_id: &str, attachment: &UserAttachmentInfo) -> Result<PathBuf> {
        let url = attachment.download_url(task_id).context("invalid attachment reference")?;
        self.fetch_media_url_cached(&url, &attachment.name)
    }

    pub fn send_prompt(
        &self,
        task_id: &str,
        prompt: &str,
        permission_mode: Option<&str>,
        content: Vec<Value>,
        reasoning_effort: Option<&str>,
        fast_mode: bool,
    ) -> Result<()> {
        let request_id = format!("iced-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        let generation = ChatGeneration {
            effort: reasoning_effort.unwrap_or_default().into(), fast: fast_mode,
            ..Default::default()
        };
        self.send_prompt_request(task_id, prompt_payload(prompt, permission_mode, content, Some(&generation), &request_id))
            .map(|_| ())
    }

    fn send_prompt_request(&self, task_id: &str, payload: Value) -> Result<SendReceipt> {
        let id = urlencoding::encode(task_id);
        self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/messages"),
            &payload,
            false,
        )
    }

    pub fn rewind_task(&self, task_id: &str, turn: usize) -> Result<String> {
        let id = urlencoding::encode(task_id);
        let res: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/rewind"),
            &json!({ "turn": turn }),
            false,
        )?;
        Ok(res["prompt"].as_str().unwrap_or("").to_owned())
    }

    pub fn add_project_note(&self, workspace: &str, note: &str) -> Result<String> {
        let res: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/notes",
            &json!({ "workspace": workspace, "note": note }),
            false,
        )?;
        Ok(res["content"].as_str().unwrap_or("").to_owned())
    }

    pub fn get_project_notes(&self, workspace: &str) -> Result<String> {
        let ws = urlencoding::encode(workspace);
        let res: Value = self.get_json(&format!("/agent/notes?workspace={ws}"), false)?;
        Ok(res["content"].as_str().unwrap_or("").to_owned())
    }

    pub fn save_project_notes(&self, workspace: &str, content: &str) -> Result<String> {
        let res: Value = self.send_json(
            reqwest::Method::PUT,
            "/agent/notes",
            &json!({ "workspace": workspace, "content": content }),
            false,
        )?;
        Ok(res["content"].as_str().unwrap_or("").to_owned())
    }

    pub fn list_memories(&self, workspace: &str) -> Result<Vec<MemoryEntry>> {
        let ws = urlencoding::encode(workspace);
        let raw: Value = self.get_json(&format!("/agent/memories?workspace={ws}"), false)?;
        Ok(parse_memories_value(&raw))
    }

    pub fn update_memory(
        &self,
        workspace: &str,
        kind: &str,
        id: i64,
        summary: &str,
    ) -> Result<Vec<MemoryEntry>> {
        let raw: Value = self.send_json(
            reqwest::Method::PATCH,
            &format!("/agent/memories/{kind}/{id}"),
            &json!({ "workspace": workspace, "summary": summary }),
            false,
        )?;
        Ok(parse_memories_value(&raw))
    }

    pub fn forget_memory(&self, workspace: &str, kind: &str, id: i64) -> Result<Vec<MemoryEntry>> {
        let ws = urlencoding::encode(workspace);
        let resp = self
            .http
            .delete(format!(
                "{}/agent/memories/{kind}/{id}?workspace={ws}",
                self.base_url
            ))
            .send()?;
        let text = resp.text()?;
        let raw: Value = serde_json::from_str(&text).unwrap_or_default();
        Ok(parse_memories_value(&raw))
    }

    pub fn search_history_messages(
        &self,
        task_id: Option<&str>,
        q: &str,
        date: Option<&str>,
    ) -> Result<Vec<HistoryMessageItem>> {
        let mut params = vec!["limit=60".to_owned()];
        if let Some(tid) = task_id.filter(|s| !s.is_empty()) {
            params.push(format!("task_id={}", urlencoding::encode(tid)));
        }
        if !q.trim().is_empty() {
            params.push(format!("q={}", urlencoding::encode(q.trim())));
        }
        if let Some(d) = date.filter(|s| !s.is_empty()) {
            params.push(format!("date={}", urlencoding::encode(d)));
        }
        let raw: Value = self.get_json(
            &format!("/agent/history/messages?{}", params.join("&")),
            false,
        )?;
        let items = raw["items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|it| HistoryMessageItem {
                        task_id: it["task_id"].as_str().unwrap_or("").to_owned(),
                        task_title: it["task_title"]
                            .as_str()
                            .or_else(|| it["title"].as_str())
                            .unwrap_or("会话")
                            .to_owned(),
                        role: it["role"].as_str().unwrap_or("assistant").to_owned(),
                        seq: it["seq"].as_i64().unwrap_or(0),
                        text: it["text"]
                            .as_str()
                            .or_else(|| it["snippet"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        time: it["time"].as_i64().unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    pub fn fetch_media_url_cached(&self, rel_url: &str, name_hint: &str) -> Result<PathBuf> {
        let full_url = if rel_url.starts_with("http://") || rel_url.starts_with("https://") {
            rel_url.to_owned()
        } else {
            format!("{}{}", self.base_url, rel_url)
        };
        let hash = compute_doc_version(full_url.as_bytes()).replace(':', "_");
        let ext = name_hint
            .rsplit_once('.')
            .map(|(_, e)| e.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect::<String>())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "png".into());
        let dir = std::env::temp_dir().join("quickagent-iced-media-cache");
        let _ = std::fs::create_dir_all(&dir);
        let out_path = dir.join(format!("{hash}.{ext}"));
        if out_path.is_file() {
            return Ok(out_path);
        }
        let resp = self.http.get(&full_url).send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        let bytes = resp.bytes()?;
        std::fs::write(&out_path, &bytes)?;
        Ok(out_path)
    }

    pub fn search_history_media(
        &self,
        task_id: Option<&str>,
        kind: &str,
        q: &str,
    ) -> Result<Vec<HistoryMediaItem>> {
        let mut params = vec![format!("kind={kind}"), "limit=60".to_owned()];
        if let Some(tid) = task_id.filter(|s| !s.is_empty()) {
            params.push(format!("task_id={}", urlencoding::encode(tid)));
        }
        if !q.trim().is_empty() {
            params.push(format!("q={}", urlencoding::encode(q.trim())));
        }
        let raw: Value = self.get_json(
            &format!("/agent/history/media?{}", params.join("&")),
            false,
        )?;
        let mut items: Vec<HistoryMediaItem> = raw["items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|it| {
                        let name = it["name"]
                            .as_str()
                            .or_else(|| it["path"].as_str())
                            .unwrap_or("媒体")
                            .to_owned();
                        let url = it["url"]
                            .as_str()
                            .or_else(|| it["download_url"].as_str())
                            .unwrap_or("")
                            .to_owned();
                        let thumb_url = it["thumb_url"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&url)
                            .to_owned();
                        HistoryMediaItem {
                            task_id: it["task_id"].as_str().unwrap_or("").to_owned(),
                            seq: it["seq"].as_i64().unwrap_or(0),
                            name,
                            url,
                            thumb_url,
                            path: it["path"].as_str().map(str::to_owned),
                            source: it["source"].as_str().unwrap_or("").to_owned(),
                            added: it["added"].as_u64().map(|v| v as usize),
                            deleted: it["deleted"].as_u64().map(|v| v as usize),
                            bytes: it["bytes"].as_u64().unwrap_or(0),
                            local_thumb_path: None,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        if kind == "images" {
            for item in items.iter_mut().take(24) {
                let target_url = if !item.thumb_url.is_empty() {
                    &item.thumb_url
                } else {
                    &item.url
                };
                if !target_url.is_empty()
                    && let Ok(p) = self.fetch_media_url_cached(target_url, &item.name)
                {
                    item.local_thumb_path = Some(p);
                }
            }
        }
        Ok(items)
    }

    pub fn get_history_dates(
        &self,
        task_id: Option<&str>,
        month: Option<&str>,
    ) -> Result<HistoryCalendarData> {
        let mut params = Vec::new();
        if let Some(tid) = task_id.filter(|s| !s.is_empty()) {
            params.push(format!("task_id={}", urlencoding::encode(tid)));
        }
        if let Some(m) = month.filter(|s| !s.is_empty()) {
            params.push(format!("month={}", urlencoding::encode(m)));
        }
        let qs = if params.is_empty() {
            String::new()
        } else {
            format!("?{}", params.join("&"))
        };
        let raw: Value = self.get_json(&format!("/agent/history/dates{qs}"), false)?;
        let mut days = Vec::new();
        if let Some(arr) = raw["days"].as_array().or_else(|| raw["dates"].as_array()) {
            for item in arr {
                if let Some(d) = item["date"].as_str() {
                    days.push((d.to_owned(), item["count"].as_u64().unwrap_or(1) as usize));
                } else if let Some(d) = item.as_str() {
                    days.push((d.to_owned(), 1));
                }
            }
        } else if let Some(obj) = raw["counts"].as_object().or_else(|| raw["days"].as_object()) {
            for (k, v) in obj {
                days.push((k.clone(), v.as_u64().unwrap_or(0) as usize));
            }
        }
        days.sort_by(|a, b| a.0.cmp(&b.0));
        let months: Vec<String> = raw["months"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let active_month = raw["month"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| months.last().cloned())
            .or_else(|| days.last().and_then(|(d, _)| d.get(..7).map(str::to_owned)))
            .unwrap_or_else(|| "2026-11".to_owned());
        Ok(HistoryCalendarData {
            month: active_month,
            months,
            days,
        })
    }

    pub fn get_full_settings(&self) -> Result<FullSettingsData> {
        let raw: Value = self.get_json("/agent/settings/data", false)?;
        Ok(parse_full_settings(raw))
    }

    pub fn save_full_settings(&self, payload: &Value) -> Result<FullSettingsData> {
        let raw: Value = self.send_json(
            reqwest::Method::PUT,
            "/agent/settings/data",
            payload,
            false,
        )?;
        Ok(parse_full_settings(raw))
    }

    pub fn discover_provider_models(
        &self,
        id: &str,
        url: &str,
        api_key: Option<&str>,
    ) -> Result<Vec<String>> {
        let mut body = json!({ "id": id, "url": url });
        if let Some(key) = api_key.filter(|s| !s.trim().is_empty()) {
            body["api_key"] = json!(key.trim());
        }
        let res: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/settings/discover",
            &body,
            false,
        )?;
        Ok(res["models"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn cancel_task(&self, task_id: &str) -> Result<()> {
        let id = urlencoding::encode(task_id);
        let _ = self
            .http
            .delete(format!("{}/agent/tasks/{id}", self.base_url))
            .send()?;
        Ok(())
    }

    pub fn read_workspace_doc(&self, task_id: &str, rel_path: &str) -> Result<WorkspaceDoc> {
        let id = urlencoding::encode(task_id);
        let normalized_rel = rel_path.replace('\\', "/");
        let path = urlencoding::encode(&normalized_rel);
        let url = format!("{}/agent/tasks/{id}/workspace-file?path={path}", self.base_url);
        let resp = self.http.get(&url).send()?;
        let status = resp.status();
        if !status.is_success() {
            let err_text = resp.text().unwrap_or_default();
            bail!("HTTP {status}: {err_text}");
        }
        let bytes = resp.bytes()?;
        let total_bytes = bytes.len();
        const MAX_PREVIEW_BYTES: usize = 512 * 1024;
        let truncated = total_bytes > MAX_PREVIEW_BYTES;
        let slice = if truncated {
            &bytes[..MAX_PREVIEW_BYTES]
        } else {
            &bytes[..]
        };
        let binary = slice.contains(&0) || std::str::from_utf8(slice).is_err();
        let text = if binary {
            String::new()
        } else {
            String::from_utf8_lossy(slice).into_owned()
        };
        let line_ending = if text.contains("\r\n") { "crlf" } else { "lf" }.to_owned();
        let version = compute_doc_version(&bytes);
        Ok(WorkspaceDoc {
            path: normalized_rel,
            version,
            bytes: total_bytes,
            line_ending,
            truncated,
            binary,
            editable: !binary && !truncated,
            text,
        })
    }

    /// Download a visual artifact image to a stable local cache path for `VisualEvidenceStrip` & `ImageLightbox`.
    pub fn download_visual_artifact_to_cache(
        &self,
        task_id: &str,
        artifact_id: &str,
    ) -> Result<PathBuf> {
        let dir = std::env::temp_dir().join("quickagent-visuals");
        let _ = std::fs::create_dir_all(&dir);
        let safe_tid: String = task_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let safe_aid: String = artifact_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let cache_path = dir.join(format!("{safe_tid}_{safe_aid}.png"));
        if cache_path.is_file() && std::fs::metadata(&cache_path).is_ok_and(|m| m.len() > 0) {
            return Ok(cache_path);
        }
        let tid = urlencoding::encode(task_id);
        let aid = urlencoding::encode(artifact_id);
        let url = format!(
            "{}/agent/tasks/{tid}/visual-artifacts/{aid}/image",
            self.base_url
        );
        let resp = self.http.get(&url).send()?;
        if !resp.status().is_success() {
            bail!("HTTP {} fetching visual artifact", resp.status());
        }
        let bytes = resp.bytes()?;
        if bytes.is_empty() {
            bail!("empty visual artifact");
        }
        std::fs::write(&cache_path, &bytes)?;
        Ok(cache_path)
    }

    pub fn patch_workspace_doc(
        &self,
        workspace_root: Option<&str>,
        rel_path: &str,
        base_version: &str,
        next_text: &str,
        force: bool,
    ) -> Result<PatchDocResponse> {
        let ws = workspace_root
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("当前会话未绑定工作区，无法保存文件")?;
        let target = resolve_workspace_file_within_root(ws, rel_path)?;
        if !force && !base_version.is_empty() && target.is_file() {
            let existing = std::fs::read(&target)?;
            let current_ver = compute_doc_version(&existing);
            if current_ver != base_version {
                bail!("409 Conflict: 文件已被外部修改（当前版本 {current_ver} != 基础版本 {base_version}）");
            }
        }
        let next_bytes = next_text.as_bytes();
        std::fs::write(&target, next_bytes)?;
        let line_ending = if next_text.contains("\r\n") { "crlf" } else { "lf" }.to_owned();
        Ok(PatchDocResponse {
            version: compute_doc_version(next_bytes),
            bytes: next_bytes.len(),
            line_ending,
        })
    }

    pub fn get_blueprint_kg(&self, workspace_root: &str) -> Result<BlueprintKgResponse> {
        let ws = urlencoding::encode(workspace_root);
        let kg_raw: Value = self.get_json(&format!("/api/blueprint/kg?workspace_root={ws}"), true)?;

        // Best-effort read of legacy graph coordinates so manually positioned legacy entities keep their layout.
        let mut primary_graph_id: Option<String> = None;
        let mut node_coords: std::collections::HashMap<String, (f32, f32)> =
            std::collections::HashMap::new();
        if let Ok(state) = self.get_json::<Value>(&format!("/api/blueprint/state?workspace_root={ws}"), true) {
            if let Some(graphs) = state["graphs"].as_array() {
                for g in graphs.iter().take(6) {
                    let Some(gid) = g["id"].as_str().filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    if primary_graph_id.is_none() {
                        primary_graph_id = Some(gid.to_owned());
                    }
                    let egid = urlencoding::encode(gid);
                    if let Ok(detail) = self.get_json::<Value>(
                        &format!("/api/blueprint/graph/{egid}?workspace_root={ws}"),
                        true,
                    ) {
                        if let Some(g_nodes) = detail["graph"]["nodes"]
                            .as_array()
                            .or_else(|| detail["nodes"].as_array())
                        {
                            for gn in g_nodes {
                                if let (Some(eid), Some(x), Some(y)) = (
                                    gn["entity_id"].as_str(),
                                    gn["x"].as_f64(),
                                    gn["y"].as_f64(),
                                ) {
                                    node_coords.entry(eid.to_owned()).or_insert((x as f32, y as f32));
                                }
                            }
                        }
                    }
                }
            }
        }

        Ok(parse_blueprint_kg_response(&kg_raw, &node_coords, primary_graph_id))
    }

    pub fn get_blueprint_source(
        &self,
        workspace_root: &str,
        file_path: &str,
        line_start: usize,
        line_end: usize,
    ) -> Result<String> {
        let ws = urlencoding::encode(workspace_root);
        let fp = urlencoding::encode(file_path);
        let ls = line_start.max(1);
        let le = line_end.max(ls).min(ls + 120);
        let val: Value = self.get_json(
            &format!(
                "/api/blueprint/source?workspace_root={ws}&file_path={fp}&line_start={ls}&line_end={le}&context_lines=4"
            ),
            true,
        )?;
        let lines = val["lines"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|l| {
                        let ln = l["line"].as_u64().unwrap_or(0);
                        let txt = l["text"].as_str().unwrap_or("");
                        format!("{ln:>4} | {txt}")
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if lines.is_empty() {
            Ok(serde_json::to_string_pretty(&val).unwrap_or_default())
        } else {
            Ok(lines)
        }
    }

    pub fn save_blueprint_graph_layout(
        &self,
        workspace_root: &str,
        graph_id: &str,
        nodes: &[(String, f32, f32)],
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let gid = urlencoding::encode(graph_id);
        let arr: Vec<Value> = nodes
            .iter()
            .map(|(eid, x, y)| json!({ "entity_id": eid, "x": (*x as f64).round(), "y": (*y as f64).round() }))
            .collect();
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/graph/{gid}/layout?workspace_root={ws}"),
            &json!({ "nodes": arr }),
            true,
        )?;
        Ok(())
    }

    pub fn upsert_blueprint_entity(
        &self,
        workspace_root: &str,
        id: &str,
        name: &str,
        kind: &str,
        file_path: Option<&str>,
        summary: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let entity = json!({
            "id": id,
            "name": name,
            "kind": kind,
            "traits": [],
            "file_path": file_path.filter(|s| !s.trim().is_empty()),
            "summary": summary,
            "properties": [],
            "ports": []
        });
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/entities?workspace_root={ws}"),
            &json!({ "entities": [entity] }),
            true,
        )?;
        Ok(())
    }

    pub fn delete_blueprint_entity(&self, workspace_root: &str, entity_id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let eid = urlencoding::encode(entity_id);
        let _: Value = self.send_json(
            reqwest::Method::DELETE,
            &format!("/api/blueprint/entities/{eid}?workspace_root={ws}"),
            &json!({}),
            true,
        )?;
        Ok(())
    }

    pub fn save_blueprint_module(
        &self,
        workspace_root: &str,
        namespace: &str,
        code: &str,
    ) -> Result<BlueprintModule> {
        let ws = urlencoding::encode(workspace_root);
        let raw: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/modules?workspace_root={ws}"),
            &json!({ "namespace": namespace, "code": code }),
            true,
        )?;
        Ok(parse_blueprint_module(&raw))
    }

    pub fn delete_blueprint_module(&self, workspace_root: &str, namespace: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let ns = urlencoding::encode(namespace);
        let _: Value = self.send_json(
            reqwest::Method::DELETE,
            &format!("/api/blueprint/modules?workspace_root={ws}&namespace={ns}"),
            &json!({}),
            true,
        )?;
        Ok(())
    }

    pub fn upsert_blueprint_relation(
        &self,
        workspace_root: &str,
        source_entity: &str,
        target_entity: &str,
        relation: &str,
        label: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let rel = if relation.trim().is_empty() {
            "calls"
        } else {
            relation.trim()
        };
        let id = format!(
            "rel-{}-{}-{}",
            source_entity.replace('.', "_"),
            rel,
            target_entity.replace('.', "_")
        );
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/relations?workspace_root={ws}"),
            &json!({
                "relations": [{
                    "id": id,
                    "source_entity": source_entity,
                    "target_entity": target_entity,
                    "relation": rel,
                    "label": if label.trim().is_empty() { rel } else { label.trim() },
                    "severity": "info"
                }],
                "replace_all": false
            }),
            true,
        )?;
        Ok(())
    }

    pub fn delete_blueprint_relation(&self, workspace_root: &str, id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let rid = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::DELETE,
            &format!("/api/blueprint/relations?workspace_root={ws}&id={rid}"),
            &json!({}),
            true,
        )?;
        Ok(())
    }

    pub fn get_observer_state(&self, watched_task_id: &str) -> Result<ObserverStateResponse> {
        let wid = urlencoding::encode(watched_task_id);
        self.get_json(&format!("/api/blueprint/observer/state?watched_task_id={wid}"), true)
    }

    pub fn patch_observer_config(&self, patch: Value) -> Result<ObserverConfig> {
        let res: ObserverConfigWrap = self.send_json(
            reqwest::Method::PUT,
            "/api/blueprint/observer/config",
            &patch,
            true,
        )?;
        Ok(res.config)
    }

    pub fn trigger_observer_inspect(&self, watched_task_id: &str, trigger_kind: &str) -> Result<String> {
        let res: Value = self.send_json(
            reqwest::Method::POST,
            "/api/blueprint/observer/inspect",
            &json!({ "watched_task_id": watched_task_id, "trigger_kind": trigger_kind }),
            true,
        )?;
        Ok(res["observer_task_id"].as_str().unwrap_or("").to_owned())
    }

    pub fn send_observer_chat(&self, watched_task_id: &str, prompt: &str) -> Result<String> {
        let res: Value = self.send_json(
            reqwest::Method::POST,
            "/api/blueprint/observer/chat",
            &json!({ "watched_task_id": watched_task_id, "message": prompt }),
            true,
        )?;
        Ok(res["observer_task_id"].as_str().unwrap_or("").to_owned())
    }

    pub fn dismiss_observer_suggestion(
        &self,
        watched_task_id: &str,
        suggestion_id: &str,
    ) -> Result<ObserverLink> {
        let res: Value = self.send_json(
            reqwest::Method::POST,
            "/api/blueprint/observer/dismiss",
            &json!({ "watched_task_id": watched_task_id, "suggestion_id": suggestion_id }),
            true,
        )?;
        Ok(serde_json::from_value(res["link"].clone()).unwrap_or_default())
    }

    pub fn reset_observer_session(&self, watched_task_id: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/blueprint/observer/reset",
            &json!({ "watched_task_id": watched_task_id }),
            true,
        )?;
        Ok(())
    }

    pub fn interject_task(&self, task_id: &str, text: &str) -> Result<()> {
        self.interject_with_attachments(task_id, text, &[], "").map(|_| ())
    }

    pub fn interject_with_attachments(
        &self, task_id: &str, text: &str, paths: &[String], request_id: &str,
    ) -> Result<SendReceipt> {
        let (text, content) = self.prepare_prompt_attachments(task_id, text, paths)?;
        let id = urlencoding::encode(task_id);
        let mut payload = json!({ "text": text, "content": content });
        if !request_id.is_empty() { payload["requestId"] = json!(request_id); }
        self.send_json(reqwest::Method::POST, &format!("/agent/tasks/{id}/interjections"), &payload, false)
    }

    pub fn get_change_diff(&self, task_id: &str, turn: usize, path: &str) -> Result<FileDiff> {
        let id = urlencoding::encode(task_id);
        let p = urlencoding::encode(path);
        self.get_json(
            &format!("/agent/tasks/{id}/changes/{turn}/files/0?path={p}"),
            false,
        )
    }

    pub fn undo_turn_changes(&self, task_id: &str, turn: usize) -> Result<()> {
        let id = urlencoding::encode(task_id);
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/changes/{turn}/undo"),
            &json!({}),
            false,
        )?;
        Ok(())
    }

    pub fn get_plugins_inventory(&self) -> Result<PluginsInventory> {
        let plugins_raw: Value = self.get_json("/agent/plugins", false).unwrap_or_default();
        let pkg_raw: Value = self
            .get_json("/agent/skill-packages", false)
            .unwrap_or_default();

        let plugins = plugins_raw["plugins"]
            .as_array()
            .map(|arr| {
                let str_vec = |v: &Value| -> Vec<String> {
                    v.as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| {
                                    x.as_str()
                                        .or_else(|| x["id"].as_str())
                                        .or_else(|| x["name"].as_str())
                                        .map(str::to_owned)
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                };
                arr.iter()
                    .map(|p| PluginSummary {
                        name: p["name"]
                            .as_str()
                            .or_else(|| p["id"].as_str())
                            .unwrap_or("plugin")
                            .to_owned(),
                        status: p["status"].as_str().unwrap_or("active").to_owned(),
                        description: p["description"].as_str().unwrap_or("").to_owned(),
                        dependencies: str_vec(
                            p.get("inject")
                                .or_else(|| p.get("dependencies"))
                                .or_else(|| p.get("requires"))
                                .unwrap_or(&Value::Null),
                        ),
                        provides: str_vec(p.get("provides").unwrap_or(&Value::Null)),
                        slots: str_vec(
                            p.get("slots")
                                .or_else(|| p.get("ui_slots"))
                                .unwrap_or(&Value::Null),
                        ),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mcp_servers = plugins_raw["mcp_servers"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|m| McpSummary {
                        id: m["id"]
                            .as_str()
                            .or_else(|| m["name"].as_str())
                            .unwrap_or("mcp")
                            .to_owned(),
                        name: m["name"].as_str().unwrap_or("mcp").to_owned(),
                        library: m["library"].as_str().unwrap_or("").to_owned(),
                        enabled: m["enabled"].as_bool().unwrap_or(true),
                        status: m["status"].as_str().unwrap_or("disconnected").to_owned(),
                        transport: m["transport"].as_str().unwrap_or("stdio").to_owned(),
                        tool_count: m["tool_count"].as_u64().unwrap_or(0) as usize,
                        last_error: m["last_error"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_owned),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let packages = pkg_raw["packages"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|pk| {
                        let id = pk["id"].as_str().unwrap_or("").to_owned();
                        let title = pk["title"]
                            .as_str()
                            .or_else(|| pk["name"].as_str())
                            .or_else(|| pk["id"].as_str())
                            .unwrap_or("skill")
                            .to_owned();
                        let tools = pk["tools"]
                            .as_array()
                            .map(|t| {
                                t.iter()
                                    .filter_map(|v| {
                                        v.as_str()
                                            .or_else(|| v["name"].as_str())
                                            .map(str::to_owned)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let pages = pk["pages"]
                            .as_array()
                            .map(|ps| {
                                ps.iter()
                                    .filter_map(|pg| {
                                        let pid = pg["id"].as_str()?.to_owned();
                                        Some(SkillPageInfo {
                                            id: pid.clone(),
                                            title: pg["title"]
                                                .as_str()
                                                .unwrap_or(&pid)
                                                .to_owned(),
                                            renderer: pg["renderer"]
                                                .as_str()
                                                .unwrap_or("html")
                                                .to_owned(),
                                            available: pg["available"].as_bool().unwrap_or(true),
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        SkillPackageSummary {
                            id: id.clone(),
                            name: pk["name"]
                                .as_str()
                                .or_else(|| pk["title"].as_str())
                                .unwrap_or(&id)
                                .to_owned(),
                            title,
                            description: pk["description"].as_str().unwrap_or("").to_owned(),
                            enabled: pk["enabled"].as_bool().unwrap_or(true),
                            origin: pk["origin"].as_str().unwrap_or("external").to_owned(),
                            scope: pk["scope"].as_u64(),
                            remote: pk["remote"].as_bool().unwrap_or(false),
                            mcp: pk["mcp"].as_bool().unwrap_or(false),
                            tools,
                            pages,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(PluginsInventory {
            plugins,
            mcp_servers,
            packages,
        })
    }

    pub fn plugin_session(&self, id: &str, payload: &Value) -> Result<Value> {
        let enc = urlencoding::encode(id);
        self.send_json(
            reqwest::Method::POST,
            &format!("/agent/skill-packages/{enc}/session"),
            payload,
            true,
        )
    }

    pub fn plugin_service(&self, id: &str, payload: &Value) -> Result<Value> {
        let enc = urlencoding::encode(id);
        self.send_json(
            reqwest::Method::POST,
            &format!("/agent/skill-packages/{enc}/service"),
            payload,
            true,
        )
    }

    pub fn call_skill_tool(&self, id: &str, tool_name: &str, payload: &Value) -> Result<Value> {
        let enc_id = urlencoding::encode(id);
        let enc_tool = urlencoding::encode(tool_name);
        self.send_json(
            reqwest::Method::POST,
            &format!("/agent/skill-packages/{enc_id}/tools/{enc_tool}"),
            payload,
            true,
        )
    }

    pub fn install_skill_package(&self, path: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/skill-packages",
            &json!({ "path": path }),
            false,
        )?;
        Ok(())
    }

    pub fn connect_remote_skill_package(&self, url: &str, token: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/skill-packages/remote",
            &json!({ "url": url, "token": token }),
            false,
        )?;
        Ok(())
    }

    pub fn set_skill_package_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let enc = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/skill-packages/{enc}/enabled"),
            &json!({ "enabled": enabled }),
            false,
        )?;
        Ok(())
    }

    pub fn reload_skill_package(&self, id: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/skill-packages/{enc}/reload"),
            &json!({}),
            false,
        )?;
        Ok(())
    }

    pub fn remove_skill_package(&self, id: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let resp = self
            .http
            .delete(format!("{}/agent/skill-packages/{enc}", self.base_url))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn list_recent_office_docs(&self, workspace: Option<&str>) -> Result<Vec<OfficeRecentDoc>> {
        let qs = workspace
            .filter(|s| !s.is_empty())
            .map(|ws| format!("?workspace={}", urlencoding::encode(ws)))
            .unwrap_or_default();
        let raw: Value = self.get_json(&format!("/agent/office/recent-docs{qs}"), false)?;
        let items = raw["items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|it| OfficeRecentDoc {
                        path: it["path"].as_str().unwrap_or("").to_owned(),
                        name: it["name"]
                            .as_str()
                            .or_else(|| it["filename"].as_str())
                            .unwrap_or("doc")
                            .to_owned(),
                        slot_id: it["slot_id"]
                            .as_str()
                            .or_else(|| it["slotId"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        file_url: it["url"]
                            .as_str()
                            .or_else(|| it["fileUrl"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    pub fn reveal_office_folder(&self, path: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/office/reveal-folder",
            &json!({ "path": path }),
            false,
        )?;
        Ok(())
    }

    pub fn open_plugin_native_ui(
        &self,
        owner: &str,
        page: Option<&str>,
        workspace: Option<&str>,
        file: Option<&str>,
        theme: &str,
    ) -> Result<Value> {
        let endpoint = format!(
            "/agent/skill-packages/{}/open-native-ui",
            urlencoding::encode(owner)
        );
        self.send_json(
            reqwest::Method::POST,
            &endpoint,
            &json!({
                "page": page,
                "workspace": workspace,
                "file": file,
                "theme": theme,
            }),
            false,
        )
    }

    pub fn list_studio_contexts(&self) -> Result<Vec<ExternalStudioContext>> {
        let raw: Value = self.get_json("/agent/skill-packages/studio-contexts", false)?;
        let mut items = Vec::new();
        if let Some(map) = raw["contexts"].as_object() {
            for (plugin_id, val) in map {
                let prompt_text = val["prompt_text"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                if prompt_text.is_empty() {
                    continue;
                }
                let badge = val["badge"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(plugin_id)
                    .to_owned();
                let detail = val["detail"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&badge)
                    .to_owned();
                let updated_at_ms = val["updated_at_ms"].as_u64().unwrap_or(0);
                items.push(ExternalStudioContext {
                    plugin_id: plugin_id.clone(),
                    badge,
                    detail,
                    prompt_text,
                    updated_at_ms,
                });
            }
        }
        items.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        Ok(items)
    }

    pub fn clear_studio_context(&self, plugin_id: &str) -> Result<()> {
        let endpoint = format!(
            "/agent/skill-packages/{}/studio-context",
            urlencoding::encode(plugin_id)
        );
        let _: Value = self.send_json(reqwest::Method::DELETE, &endpoint, &json!({}), false)?;
        Ok(())
    }

    pub fn list_ssh_servers(&self) -> Result<Vec<SshServerItem>> {
        self.get_json("/agent/ssh/servers", true)
    }

    pub fn create_ssh_server(&self, payload: &Value) -> Result<SshServerItem> {
        self.send_json(reqwest::Method::POST, "/agent/ssh/servers", payload, true)
    }

    pub fn delete_ssh_server(&self, id: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let resp = self
            .http
            .delete(format!("{}/agent/ssh/servers/{enc}", self.base_url))
            .header("Sec-Fetch-Site", "same-origin")
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn list_ssh_history(&self, id: &str) -> Result<Vec<SshUsageItem>> {
        let enc = urlencoding::encode(id);
        let raw: Value = self.get_json(&format!("/agent/ssh/servers/{enc}/history"), true)?;
        let list = raw["history"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|u| SshUsageItem {
                        action: u["action"].as_str().unwrap_or("").to_owned(),
                        summary: u["summary"].as_str().unwrap_or("").to_owned(),
                        remote_path: u["remote_path"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        task_id: u["task_id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        created_at: u["created_at"].as_str().unwrap_or("").to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(list)
    }

    pub fn list_ssh_ai_streams(&self) -> Result<Vec<SshAiStreamItem>> {
        let raw: Value = self.get_json("/agent/ssh/ai-streams", true)?;
        let mut list: Vec<SshAiStreamItem> = raw["streams"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|s| SshAiStreamItem {
                        task_id: s["task_id"].as_str().unwrap_or("").to_owned(),
                        server_id: s["server_id"].as_str().unwrap_or("").to_owned(),
                        touched: s["touched"].as_u64().unwrap_or(0),
                        buffered_bytes: s["buffered_bytes"].as_u64().unwrap_or(0) as usize,
                    })
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by(|a, b| b.touched.cmp(&a.touched));
        Ok(list)
    }

    pub fn exec_ssh_command(
        &self,
        id: &str,
        command: &str,
        cwd: Option<&str>,
        approved: bool,
    ) -> Result<(i32, String, String)> {
        let enc = urlencoding::encode(id);
        let mut body = serde_json::json!({
            "command": command,
            "approved": approved,
        });
        if let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
            body["cwd"] = Value::String(dir.to_owned());
        }
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/ssh/servers/{enc}/exec"),
            &body,
            true,
        )?;
        let code = raw["exit_code"].as_i64().unwrap_or(0) as i32;
        let stdout = raw["stdout"].as_str().unwrap_or("").to_owned();
        let stderr = raw["stderr"].as_str().unwrap_or("").to_owned();
        Ok((code, stdout, stderr))
    }

    pub fn get_ssh_ai_stream_tail(
        &self,
        task_id: &str,
        server_id: &str,
        max_lines: usize,
    ) -> Result<Vec<String>> {
        let enc_task = urlencoding::encode(task_id);
        let enc_srv = urlencoding::encode(server_id);
        let raw: Value = self.get_json(
            &format!("/agent/ssh/ai-streams/{enc_task}/{enc_srv}/tail?max_lines={max_lines}"),
            true,
        )?;
        Ok(raw["lines"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn list_ssh_sftp(&self, id: &str, path: &str) -> Result<(String, Vec<SshSftpEntry>)> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(path);
        let raw: Value =
            self.get_json(&format!("/agent/ssh/servers/{enc}/sftp/list?path={p}"), true)?;
        let resolved = raw["path"].as_str().unwrap_or(path).to_owned();
        let entries = raw["entries"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|e| SshSftpEntry {
                        name: e["name"].as_str().unwrap_or("").to_owned(),
                        kind: e["kind"].as_str().unwrap_or("file").to_owned(),
                        size: e["size"].as_u64(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok((resolved, entries))
    }

    pub fn preview_ssh_sftp(&self, id: &str, path: &str) -> Result<String> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(path);
        let raw: Value = self.get_json(
            &format!("/agent/ssh/servers/{enc}/sftp/preview?path={p}&approved=true"),
            true,
        )?;
        Ok(raw["text"].as_str().unwrap_or("").to_owned())
    }

    pub fn update_ssh_server(&self, id: &str, payload: &Value) -> Result<SshServerItem> {
        let enc = urlencoding::encode(id);
        self.send_json(
            reqwest::Method::PATCH,
            &format!("/agent/ssh/servers/{enc}"),
            payload,
            true,
        )
    }

    pub fn set_ssh_credential(&self, id: &str, value: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/ssh/servers/{enc}/credential"),
            &json!({ "value": value }),
            true,
        )?;
        Ok(())
    }

    pub fn ssh_sftp_mutate(
        &self,
        id: &str,
        operation: &str,
        path: &str,
        destination: Option<&str>,
    ) -> Result<()> {
        let enc = urlencoding::encode(id);
        let mut body = json!({
            "operation": operation,
            "path": path,
            "approved": true,
        });
        if let Some(dest) = destination {
            body["destination"] = json!(dest);
        }
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/ssh/servers/{enc}/sftp/mutate"),
            &body,
            true,
        )?;
        Ok(())
    }

    pub fn ssh_sftp_upload(
        &self,
        id: &str,
        remote_path: &str,
        local_path: &std::path::Path,
    ) -> Result<()> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(remote_path);
        let bytes = std::fs::read(local_path)?;
        let resp = self
            .http
            .put(format!(
                "{}/agent/ssh/servers/{enc}/sftp/upload?path={p}&approved=true",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .header("Content-Type", "application/octet-stream")
            .body(bytes)
            .send()?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            bail!("HTTP {status}: {text}");
        }
        Ok(())
    }

    pub fn ssh_sftp_download(&self, id: &str, remote_path: &str) -> Result<Vec<u8>> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(remote_path);
        let resp = self
            .http
            .get(format!(
                "{}/agent/ssh/servers/{enc}/sftp/download?path={p}&approved=true",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(resp.bytes()?.to_vec())
    }

    pub fn trust_ssh_host_key(
        &self,
        id: &str,
        trusted: Option<&str>,
        received: &str,
    ) -> Result<()> {
        let enc = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/ssh/servers/{enc}/host-key"),
            &json!({ "trusted": trusted, "received": received }),
            true,
        )?;
        Ok(())
    }

    pub fn test_ssh_server_checked(&self, id: &str) -> Result<Result<SshServerItem, (Option<String>, String)>> {
        let enc = urlencoding::encode(id);
        let resp = self
            .http
            .post(format!("{}/agent/ssh/servers/{enc}/test", self.base_url))
            .header("Sec-Fetch-Site", "same-origin")
            .json(&json!({}))
            .send()?;
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        if status.is_success() {
            let srv: SshServerItem = serde_json::from_str(&text)?;
            return Ok(Ok(srv));
        }
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            let received = v["received"]
                .as_str()
                .or_else(|| v["detail"]["received"].as_str())
                .map(str::to_owned);
            if let Some(rec) = received
                && !rec.is_empty()
            {
                let trusted = v["trusted"]
                    .as_str()
                    .or_else(|| v["detail"]["trusted"].as_str())
                    .map(str::to_owned);
                return Ok(Err((trusted, rec)));
            }
            let msg = v["error"]
                .as_str()
                .or_else(|| v["message"].as_str())
                .unwrap_or(&text);
            bail!("{msg}");
        }
        bail!("HTTP {status}: {text}")
    }

    pub fn get_blueprint_state(&self, workspace_root: &str) -> Result<BlueprintStateSummary> {
        let ws = urlencoding::encode(workspace_root);
        let raw: Value = self.get_json(&format!("/api/blueprint/state?workspace_root={ws}"), true)?;
        let graphs = raw["graphs"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|g| {
                        let id = g["id"].as_str()?.to_owned();
                        let title = g["title"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&id)
                            .to_owned();
                        Some((id, title))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let drifted_playbooks = raw["verify"]["drifted_playbooks"].as_u64().unwrap_or(0) as usize;
        let drifted_ports = raw["verify"]["drifted_ports"].as_u64().unwrap_or(0) as usize;
        let playbooks = raw["playbooks"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|pb| BlueprintPlaybookSummary {
                        id: pb["id"].as_str().unwrap_or("").to_owned(),
                        title: pb["title"]
                            .as_str()
                            .or_else(|| pb["id"].as_str())
                            .unwrap_or("Playbook")
                            .to_owned(),
                        trigger: pb["trigger"].as_str().unwrap_or("").to_owned(),
                        summary: pb["summary"]
                            .as_str()
                            .or_else(|| pb["goal"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        anchor_count: pb["anchor_count"]
                            .as_u64()
                            .map(|v| v as usize)
                            .or_else(|| pb["anchor_files"].as_array().map(|a| a.len()))
                            .unwrap_or(0),
                        pinned: pb["pinned"].as_bool().unwrap_or(false),
                        steps_count: pb["steps"].as_array().map(|a| a.len()).unwrap_or(0),
                        steps: pb["steps"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .enumerate()
                                    .map(|(si, st)| {
                                        if let Some(s) = st.as_str() {
                                            format!("{}. {s}", si + 1)
                                        } else {
                                            let title = st["title"]
                                                .as_str()
                                                .or_else(|| st["action"].as_str())
                                                .or_else(|| st["description"].as_str())
                                                .or_else(|| st["name"].as_str())
                                                .unwrap_or("步骤");
                                            let detail = st["target"]
                                                .as_str()
                                                .or_else(|| st["anchor"].as_str())
                                                .or_else(|| st["detail"].as_str())
                                                .unwrap_or("");
                                            if detail.is_empty() {
                                                format!("{}. {title}", si + 1)
                                            } else {
                                                format!("{}. {title} — {detail}", si + 1)
                                            }
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let str_list = |v: &Value| -> Vec<String> {
            v.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        let inbox = raw["inbox"]
            .as_array()
            .or_else(|| raw["observer_inbox"].as_array())
            .map(|arr| {
                arr.iter()
                    .map(|it| BlueprintInboxItem {
                        id: it["id"].as_str().unwrap_or("").to_owned(),
                        title: it["title"]
                            .as_str()
                            .or_else(|| it["summary"].as_str())
                            .unwrap_or("蓝图提案")
                            .to_owned(),
                        kind: it["kind"]
                            .as_str()
                            .or_else(|| it["category"].as_str())
                            .unwrap_or("blueprint")
                            .to_owned(),
                        trigger: it["trigger"]
                            .as_str()
                            .or_else(|| it["symptom"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        status: it["status"].as_str().unwrap_or("pending").to_owned(),
                        summary: it["summary"]
                            .as_str()
                            .or_else(|| it["reason"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        anchor_files: it["anchor_files"]
                            .as_array()
                            .or_else(|| it["files"].as_array())
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        source_task_id: it["source_task_id"]
                            .as_str()
                            .or_else(|| it["observer_task_id"].as_str())
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        source_task_title: it["source_task_title"]
                            .as_str()
                            .unwrap_or("")
                            .to_owned(),
                        created_at: it["created_at"].as_str().unwrap_or("").to_owned(),
                        merged_playbook_id: it["merged_playbook_id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        environment: str_list(&it["environment"]),
                        pitfalls: str_list(&it["pitfalls"]),
                        verify_commands: str_list(&it["verify_commands"]),
                        modules_count: it["modules"].as_array().map(|a| a.len()).unwrap_or(0),
                        relations_count: it["relations"].as_array().map(|a| a.len()).unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(BlueprintStateSummary {
            graphs,
            drifted_playbooks,
            drifted_ports,
            playbooks,
            inbox,
        })
    }

    pub fn create_blueprint_graph(&self, workspace_root: &str, id: &str, title: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/api/blueprint/graph?workspace_root={ws}"),
            &json!({
                "id": id,
                "title": title,
                "entry_kind": "manual",
                "entry_summary": "",
                "nodes": [],
                "edges": []
            }),
            true,
        )?;
        Ok(())
    }

    pub fn delete_blueprint_graph(&self, workspace_root: &str, id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let gid = urlencoding::encode(id);
        let resp = self
            .http
            .delete(format!(
                "{}/api/blueprint/graph/{gid}?workspace_root={ws}",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .header("Origin", &self.base_url)
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn add_blueprint_edge(
        &self,
        workspace_root: &str,
        graph_id: &str,
        source_entity: &str,
        target_entity: &str,
        relation: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let gid = urlencoding::encode(graph_id);
        let existing: Value = self
            .get_json(&format!("/api/blueprint/graph/{gid}?workspace_root={ws}"), true)
            .unwrap_or_else(|_| json!({}));
        let mut nodes = existing["graph"]["nodes"]
            .as_array()
            .cloned()
            .or_else(|| existing["nodes"].as_array().cloned())
            .unwrap_or_default();
        let ensure_node = |list: &mut Vec<Value>, eid: &str| {
            if !list.iter().any(|n| n["entity_id"].as_str() == Some(eid)) {
                list.push(json!({ "entity_id": eid }));
            }
        };
        ensure_node(&mut nodes, source_entity);
        ensure_node(&mut nodes, target_entity);
        let mut edges = existing["graph"]["edges"]
            .as_array()
            .cloned()
            .or_else(|| existing["edges"].as_array().cloned())
            .unwrap_or_default();
        let eid = format!("edge-{}-{}", source_entity, target_entity);
        edges.push(json!({
            "id": eid,
            "source_entity": source_entity,
            "source_port": "out",
            "target_entity": target_entity,
            "target_port": "in",
            "relation": if relation.trim().is_empty() { "calls" } else { relation.trim() },
            "label": relation.trim()
        }));
        let title = existing["graph"]["title"]
            .as_str()
            .or_else(|| existing["title"].as_str())
            .unwrap_or(graph_id)
            .to_owned();
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/graph/{gid}?workspace_root={ws}"),
            &json!({
                "id": graph_id,
                "title": title,
                "nodes": nodes,
                "edges": edges
            }),
            true,
        )?;
        Ok(())
    }

    pub fn get_blueprint_graph(&self, workspace_root: &str, graph_id: &str) -> Result<KgGraph> {
        let ws = urlencoding::encode(workspace_root);
        let gid = urlencoding::encode(graph_id);
        let raw: Value = self.get_json(&format!("/api/blueprint/graph/{gid}?workspace_root={ws}"), true)?;
        let graph = if raw.get("graph").is_some() {
            &raw["graph"]
        } else {
            &raw
        };
        let entities_map: std::collections::HashMap<String, &Value> = raw["entities"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e["id"].as_str().map(|id| (id.to_owned(), e)))
                    .collect()
            })
            .unwrap_or_default();
        let nodes: Vec<KgNode> = graph["nodes"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|n| {
                        let eid = n["entity_id"]
                            .as_str()
                            .or_else(|| n["id"].as_str())?
                            .to_owned();
                        let ent = entities_map.get(&eid).copied();
                        let name = ent
                            .and_then(|e| e["name"].as_str())
                            .unwrap_or(&eid)
                            .to_owned();
                        let namespace = ent
                            .and_then(|e| e["kind"].as_str())
                            .unwrap_or("graph")
                            .to_owned();
                        let anchors = ent
                            .and_then(|e| e["file_path"].as_str())
                            .map(|fp| vec![fp.to_owned()])
                            .unwrap_or_default();
                        let summary_text = ent
                            .and_then(|e| e["summary"].as_str())
                            .unwrap_or("")
                            .to_owned();
                        let rules = if summary_text.is_empty() {
                            Vec::new()
                        } else {
                            vec![summary_text.clone()]
                        };
                        Some(KgNode {
                            id: eid,
                            name,
                            namespace: namespace.clone(),
                            kind: namespace,
                            source_kind: "entity".to_owned(),
                            module_file: None,
                            extends: None,
                            summary: summary_text,
                            anchors,
                            rules,
                            properties: Vec::new(),
                            ports: Vec::new(),
                            x: n["x"].as_f64().map(|v| v as f32),
                            y: n["y"].as_f64().map(|v| v as f32),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let edges: Vec<KgEdge> = graph["edges"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| {
                        Some(KgEdge {
                            id: e["id"].as_str().unwrap_or("").to_owned(),
                            source_entity: e["source_entity"].as_str()?.to_owned(),
                            source_port: e["source_port"].as_str().unwrap_or("out").to_owned(),
                            target_entity: e["target_entity"].as_str()?.to_owned(),
                            target_port: e["target_port"].as_str().unwrap_or("in").to_owned(),
                            relation: e["relation"].as_str().unwrap_or("calls").to_owned(),
                            label: e["label"].as_str().unwrap_or("").to_owned(),
                            invariant: e["invariant"].as_str().map(ToOwned::to_owned),
                            severity: e["severity"].as_str().unwrap_or("info").to_owned(),
                            origin: "graph".to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(KgGraph {
            namespaces: Vec::new(),
            nodes,
            edges,
            similar_pairs: Vec::new(),
            module_count: 0,
            playbook_count: 0,
        })
    }

    pub fn remove_blueprint_edge(
        &self,
        workspace_root: &str,
        graph_id: &str,
        source_entity: &str,
        target_entity: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let gid = urlencoding::encode(graph_id);
        let existing: Value = self
            .get_json(&format!("/api/blueprint/graph/{gid}?workspace_root={ws}"), true)
            .unwrap_or_else(|_| json!({}));
        let nodes = existing["graph"]["nodes"]
            .as_array()
            .cloned()
            .or_else(|| existing["nodes"].as_array().cloned())
            .unwrap_or_default();
        let mut edges = existing["graph"]["edges"]
            .as_array()
            .cloned()
            .or_else(|| existing["edges"].as_array().cloned())
            .unwrap_or_default();
        edges.retain(|e| {
            !(e["source_entity"].as_str() == Some(source_entity)
                && e["target_entity"].as_str() == Some(target_entity))
        });
        let title = existing["graph"]["title"]
            .as_str()
            .or_else(|| existing["title"].as_str())
            .unwrap_or(graph_id)
            .to_owned();
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/graph/{gid}?workspace_root={ws}"),
            &json!({
                "id": graph_id,
                "title": title,
                "nodes": nodes,
                "edges": edges
            }),
            true,
        )?;
        Ok(())
    }

    pub fn upsert_blueprint_playbook(
        &self,
        workspace_root: &str,
        id: &str,
        title: &str,
        trigger: &str,
        summary: &str,
        code: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let pid = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/playbook/{pid}?workspace_root={ws}"),
            &json!({
                "id": id,
                "title": title,
                "trigger": trigger,
                "summary": summary,
                "code": code
            }),
            true,
        )?;
        Ok(())
    }

    pub fn delete_blueprint_playbook(&self, workspace_root: &str, id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let pid = urlencoding::encode(id);
        let resp = self
            .http
            .delete(format!(
                "{}/api/blueprint/playbook/{pid}?workspace_root={ws}",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .header("Origin", &self.base_url)
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn apply_all_blueprint_inbox(&self, workspace_root: &str) -> Result<usize> {
        let ws = urlencoding::encode(workspace_root);
        let res: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/api/blueprint/inbox/apply-all?workspace_root={ws}"),
            &json!({}),
            true,
        )?;
        Ok(res["applied"].as_u64().unwrap_or(0) as usize)
    }

    pub fn undo_blueprint_inbox(&self, workspace_root: &str, id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let eid = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/api/blueprint/inbox/{eid}/undo?workspace_root={ws}"),
            &json!({}),
            true,
        )?;
        Ok(())
    }

    pub fn update_blueprint_inbox_status(
        &self,
        workspace_root: &str,
        id: &str,
        status: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let eid = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/inbox/{eid}?workspace_root={ws}"),
            &json!({ "status": status }),
            true,
        )?;
        Ok(())
    }

    pub fn save_inbox_as_playbook(
        &self,
        workspace_root: &str,
        item: &BlueprintInboxItem,
    ) -> Result<String> {
        let ws = urlencoding::encode(workspace_root);
        let pb_id = format!(
            "pb-{}",
            item.id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .take(28)
                .collect::<String>()
        );
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/api/blueprint/playbook?workspace_root={ws}"),
            &json!({
                "id": pb_id,
                "title": item.title,
                "trigger": item.trigger,
                "summary": item.summary,
                "anchor_files": item.anchor_files,
                "environment": item.environment,
                "pitfalls": item.pitfalls,
                "verify_commands": item.verify_commands,
            }),
            true,
        )?;
        let eid = urlencoding::encode(&item.id);
        let _ = self.send_json::<Value>(
            reqwest::Method::PUT,
            &format!("/api/blueprint/inbox/{eid}?workspace_root={ws}"),
            &json!({ "status": "merged", "merged_playbook_id": pb_id }),
            true,
        );
        Ok(pb_id)
    }

    pub fn delete_blueprint_inbox(&self, workspace_root: &str, id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let eid = urlencoding::encode(id);
        let resp = self
            .http
            .delete(format!(
                "{}/api/blueprint/inbox/{eid}?workspace_root={ws}",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn create_workflow_draft(&self, task_id: &str) -> Result<String> {
        let id = urlencoding::encode(task_id);
        let res: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/workflow-drafts"),
            &json!({}),
            false,
        )?;
        Ok(res["title"]
            .as_str()
            .or_else(|| res["id"].as_str())
            .unwrap_or("草稿")
            .to_owned())
    }

    pub fn list_workflow_drafts(&self) -> Result<Vec<WorkflowDraftItem>> {
        let raw: Value = self.get_json("/agent/workflow-drafts", false)?;
        let list = raw["drafts"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|d| WorkflowDraftItem {
                        id: d["id"].as_str().unwrap_or("").to_owned(),
                        title: d["title"]
                            .as_str()
                            .or_else(|| d["name"].as_str())
                            .or_else(|| d["id"].as_str())
                            .unwrap_or("工作流草稿")
                            .to_owned(),
                        summary: d["summary"]
                            .as_str()
                            .or_else(|| d["goal"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        source_task: d["source_task"].as_str().unwrap_or("").to_owned(),
                        chat_task: d["chat_task"].as_str().map(str::to_owned),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(list)
    }

    pub fn get_workflow_draft_files(&self, draft_id: &str) -> Result<Vec<WorkflowDraftFile>> {
        let id = urlencoding::encode(draft_id);
        let raw: Value = self.get_json(&format!("/agent/workflow-drafts/{id}"), false)?;
        let files = raw["files"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|f| WorkflowDraftFile {
                        path: f["path"].as_str().unwrap_or("").to_owned(),
                        status: f["status"].as_str().unwrap_or("unchanged").to_owned(),
                        original: f["original"].as_str().map(str::to_owned),
                        current: f["current"].as_str().unwrap_or("").to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(files)
    }

    pub fn get_context_debug(&self, task_id: &str) -> Result<bool> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.get_json(&format!("/agent/tasks/{id}/context-debug"), false)?;
        Ok(raw["enabled"].as_bool().unwrap_or(false))
    }

    pub fn set_context_debug(&self, task_id: &str, enabled: bool) -> Result<bool> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/tasks/{id}/context-debug"),
            &json!({ "enabled": enabled }),
            false,
        )?;
        Ok(raw["enabled"].as_bool().unwrap_or(enabled))
    }

    pub fn list_request_contexts(&self, task_id: &str) -> Result<Vec<RequestContextMeta>> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.get_json(&format!("/agent/tasks/{id}/request-contexts"), false)?;
        let items = raw["items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|it| RequestContextMeta {
                        id: it["id"]
                            .as_i64()
                            .or_else(|| it["request_id"].as_i64())
                            .unwrap_or(0),
                        model: it["model"].as_str().unwrap_or("").to_owned(),
                        message_count: it["message_count"].as_u64().unwrap_or(0) as usize,
                        estimated_tokens: it["estimated_input_tokens"]
                            .as_u64()
                            .or_else(|| it["tokens"].as_u64())
                            .unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    pub fn get_request_context(&self, task_id: &str, req_id: i64) -> Result<String> {
        let id = urlencoding::encode(task_id);
        let raw: Value =
            self.get_json(&format!("/agent/tasks/{id}/request-contexts/{req_id}"), false)?;
        Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
    }

    pub fn get_session_programs(&self, task_id: &str) -> Result<Vec<(usize, String)>> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.get_json(&format!("/agent/tasks/{id}/programs"), false)?;
        let mut out = Vec::new();
        if let Some(turns) = raw["turns"].as_array() {
            for (idx, t) in turns.iter().enumerate() {
                let turn_no = t["turn"].as_u64().map(|n| n as usize).unwrap_or(idx + 1);
                let mut code_parts = Vec::new();
                if let Some(runs) = t["programs"].as_array().or_else(|| t["runs"].as_array()) {
                    for r in runs {
                        if let Some(src) = r["source"].as_str().or_else(|| r["code"].as_str())
                            && !src.trim().is_empty()
                        {
                            code_parts.push(src.to_owned());
                        }
                    }
                } else if let Some(src) = t["source"].as_str().or_else(|| t["code"].as_str()) {
                    code_parts.push(src.to_owned());
                }
                if !code_parts.is_empty() {
                    out.push((turn_no, code_parts.join("\n\n// ---\n\n")));
                }
            }
        }
        Ok(out)
    }

    pub fn open_workflow_draft_chat(&self, draft_id: &str) -> Result<String> {
        let id = urlencoding::encode(draft_id);
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/workflow-drafts/{id}/chat"),
            &json!({}),
            false,
        )?;
        raw["task_id"]
            .as_str()
            .map(str::to_owned)
            .context("missing task_id")
    }

    pub fn get_blueprint_impact(&self, workspace_root: &str, entity_id: &str) -> Result<String> {
        let ws = urlencoding::encode(workspace_root);
        let eid = urlencoding::encode(entity_id);
        let raw: Value = self.get_json(
            &format!("/api/blueprint/impact?workspace_root={ws}&entity_id={eid}"),
            true,
        )?;
        Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
    }

    pub fn verify_blueprint(&self, workspace_root: &str) -> Result<String> {
        let ws = urlencoding::encode(workspace_root);
        let raw: Value =
            self.get_json(&format!("/api/blueprint/verify?workspace_root={ws}"), true)?;
        Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
    }

    pub fn get_shell_status(&self) -> Result<ShellEnvStatus> {
        let raw: Value = self.get_json("/agent/settings/shell", false)?;
        Ok(parse_shell_status(&raw))
    }

    pub fn detect_shell(&self, path: Option<&str>) -> Result<ShellEnvStatus> {
        let body = match path.filter(|s| !s.trim().is_empty()) {
            Some(p) => json!({ "path": p }),
            None => json!({}),
        };
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/settings/shell/detect",
            &body,
            false,
        )?;
        Ok(parse_shell_status(&raw))
    }

    pub fn start_shell_install(&self) -> Result<String> {
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/settings/shell/install",
            &json!({}),
            false,
        )?;
        Ok(raw["status"].as_str().unwrap_or("已触发安装").to_owned())
    }

    pub fn get_shell_install_status(&self) -> Result<ShellInstallState> {
        let raw: Value = self.get_json("/agent/settings/shell/install", false)?;
        Ok(parse_shell_install_state(&raw))
    }

    pub fn cancel_shell_install(&self) -> Result<()> {
        let resp = self
            .http
            .delete(format!("{}/agent/settings/shell/install", self.base_url))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn save_session_as_skill(&self, task_id: &str) -> Result<(String, String)> {
        let id = urlencoding::encode(task_id);
        let draft: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/skill-draft"),
            &json!({}),
            false,
        )?;
        let mut save_payload = draft.clone();
        if let Some(obj) = save_payload.as_object_mut() {
            obj.insert("overwrite".into(), json!(true));
        }
        let saved: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/skills"),
            &save_payload,
            false,
        )?;
        let name = saved["name"]
            .as_str()
            .or_else(|| draft["name"].as_str())
            .unwrap_or("project-skill")
            .to_owned();
        let path = saved["path"].as_str().unwrap_or(".agents/skills").to_owned();
        Ok((name, path))
    }

    pub fn get_daily_report_snapshot(&self, workspace_root: &str) -> Result<DailyReportSnapshot> {
        let status: Value = self
            .get_json("/api/daily-report/status", false)
            .unwrap_or_default();
        let ws = urlencoding::encode(workspace_root);
        let today_act: Value = self
            .get_json(
                &format!("/api/daily-report/today-activity?workspace_root={ws}"),
                false,
            )
            .unwrap_or_default();
        let reports_raw: Value = self
            .get_json("/api/daily-report/reports", false)
            .unwrap_or_default();
        let projects_raw: Value = self
            .get_json("/api/daily-report/projects", false)
            .unwrap_or_default();
        let guide_raw: Value = self
            .get_json("/api/daily-report/guide", false)
            .unwrap_or_default();

        let sess = &status["session"];
        let draft = &status["draft"];
        let first_proj = &draft["projects"][0];
        let today_items = today_act["projects"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|p| {
                        let name = p["project"].as_str().unwrap_or("项目");
                        let sc = p["sessions"].as_array().map(|a| a.len()).unwrap_or(0);
                        let fc = p["files"].as_array().map(|a| a.len()).unwrap_or(0);
                        let cc = p["commits"].as_array().map(|a| a.len()).unwrap_or(0);
                        format!("{name} · {sc} 会话 · {fc} 文件 · {cc} 提交")
                    })
                    .collect()
            })
            .unwrap_or_default();

        let projects_catalog = projects_raw["projects"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| {
                        let name = p["project_name"]
                            .as_str()
                            .or_else(|| p["name"].as_str())?
                            .trim()
                            .to_owned();
                        if name.is_empty() {
                            return None;
                        }
                        let id = p["project_id"]
                            .as_i64()
                            .or_else(|| p["project_id"].as_str().and_then(|s| s.parse().ok()));
                        Some(DailyReportProjectOption { id, name })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let reports: Vec<DailyReportHistoryRow> = reports_raw["rows"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .take(60)
                    .map(|r| {
                        let id = r["id"]
                            .as_str()
                            .map(str::to_owned)
                            .or_else(|| r["id"].as_i64().map(|n| n.to_string()))
                            .unwrap_or_default();
                        let report_date = r["reportDate"]
                            .as_str()
                            .or_else(|| r["report_date"].as_str())
                            .unwrap_or("")
                            .to_owned();
                        let projects: Vec<(Option<i64>, String, String)> = r["projects"]
                            .as_array()
                            .map(|ps| {
                                ps.iter()
                                    .map(|p| {
                                        let pid = p["projectId"]
                                            .as_i64()
                                            .or_else(|| p["project_id"].as_i64())
                                            .or_else(|| {
                                                p["projectId"]
                                                    .as_str()
                                                    .and_then(|s| s.parse().ok())
                                            });
                                        let pname = p["projectName"]
                                            .as_str()
                                            .or_else(|| p["project_name"].as_str())
                                            .unwrap_or("")
                                            .to_owned();
                                        let work = p["workContent"]
                                            .as_str()
                                            .or_else(|| p["work_content"].as_str())
                                            .unwrap_or("")
                                            .to_owned();
                                        (pid, pname, work)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let summary = projects
                            .first()
                            .map(|(_, _, w)| w.clone())
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| r["remark"].as_str().map(str::to_owned))
                            .unwrap_or_default();
                        DailyReportHistoryRow {
                            id,
                            report_date,
                            projects,
                            problems: r["problems"].as_str().unwrap_or("").to_owned(),
                            remark: r["remark"].as_str().unwrap_or("").to_owned(),
                            overtime_hours: r["overtimeHours"]
                                .as_u64()
                                .or_else(|| r["overtime_hours"].as_u64())
                                .unwrap_or(0) as u32,
                            leave_hours: r["leaveHours"]
                                .as_u64()
                                .or_else(|| r["leave_hours"].as_u64())
                                .unwrap_or(0) as u32,
                            reimbursement: r["reimbursement"].as_f64().unwrap_or(0.0),
                            reimbursement_reason: r["reimbursementReason"]
                                .as_str()
                                .or_else(|| r["reimbursement_reason"].as_str())
                                .unwrap_or("")
                                .to_owned(),
                            summary,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let history_rows = reports
            .iter()
            .map(|r| (r.report_date.clone(), r.summary.clone()))
            .collect();

        Ok(DailyReportSnapshot {
            logged_in: sess["logged_in"].as_bool().unwrap_or(false),
            nick_name: sess["nick_name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| sess["user_name"].as_str())
                .unwrap_or("未登录")
                .to_owned(),
            base_url: sess["base_url"].as_str().unwrap_or("").to_owned(),
            draft_date: draft["report_date"]
                .as_str()
                .or_else(|| today_act["date"].as_str())
                .unwrap_or("")
                .to_owned(),
            draft_project: first_proj["project_name"].as_str().unwrap_or("").to_owned(),
            draft_work: first_proj["work_content"].as_str().unwrap_or("").to_owned(),
            draft_problems: draft["problems"].as_str().unwrap_or("").to_owned(),
            draft_remark: draft["remark"].as_str().unwrap_or("").to_owned(),
            draft_reimbursement: draft["reimbursement"].as_f64().unwrap_or(0.0),
            draft_reimbursement_reason: draft["reimbursement_reason"]
                .as_str()
                .unwrap_or("")
                .to_owned(),
            draft_action: draft["action"].as_str().unwrap_or("create").to_owned(),
            draft_report_id: draft["report_id"].as_str().map(str::to_owned),
            overtime_hours: draft["overtime_hours"].as_u64().unwrap_or(0) as u32,
            leave_hours: draft["leave_hours"].as_u64().unwrap_or(0) as u32,
            sessions_count: today_act["totals"]["sessions"].as_u64().unwrap_or(0) as usize,
            files_count: today_act["totals"]["files"].as_u64().unwrap_or(0) as usize,
            commits_count: today_act["totals"]["commits"].as_u64().unwrap_or(0) as usize,
            today_items,
            history_rows,
            reports,
            projects_catalog,
            guide_content: guide_raw["content"].as_str().unwrap_or("").to_owned(),
            guide_path: guide_raw["path"].as_str().unwrap_or("guide.md").to_owned(),
        })
    }

    pub fn daily_report_login(&self, base_url: &str, username: &str, password: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/login",
            &json!({ "base_url": base_url, "username": username, "password": password }),
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_login_token(&self, base_url: &str, token: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/login",
            &json!({ "base_url": base_url, "token": token }),
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_logout(&self) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/logout",
            &json!({}),
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_save_draft(&self, payload: &Value) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            "/api/daily-report/draft",
            payload,
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_submit(&self, payload: &Value) -> Result<()> {
        let is_update = payload["action"].as_str() == Some("update");
        let (method, path) = if is_update {
            (reqwest::Method::PUT, "/api/daily-report/reports/update")
        } else {
            (reqwest::Method::POST, "/api/daily-report/reports")
        };
        let _: Value = self.send_json(method, path, payload, false)?;
        Ok(())
    }

    pub fn daily_report_delete(&self, id: &str) -> Result<()> {
        let eid = urlencoding::encode(id);
        let resp = self
            .http
            .delete(format!("{}/api/daily-report/reports/{eid}", self.base_url))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn daily_report_save_guide(&self, content: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            "/api/daily-report/guide",
            &json!({ "content": content }),
            false,
        )?;
        Ok(())
    }

    pub fn fetch_attachment_cached(
        &self,
        task_id: &str,
        attachment_id: &str,
        filename: &str,
    ) -> Result<PathBuf> {
        let tid = urlencoding::encode(task_id);
        let aid = urlencoding::encode(attachment_id);
        let resp = self
            .http
            .get(format!(
                "{}/agent/tasks/{tid}/attachments/{aid}",
                self.base_url
            ))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        let bytes = resp.bytes()?;
        let dir = std::env::temp_dir().join("quickagent-iced-att-cache");
        let _ = std::fs::create_dir_all(&dir);
        let safe_name = filename.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
        let safe_id = attachment_id.replace(['/', '\\', ':'], "_");
        let out_path = dir.join(format!("{safe_id}_{safe_name}"));
        std::fs::write(&out_path, &bytes)?;
        Ok(out_path)
    }
}

/// Persisted desktop UI preferences stored in `desktop_data_dir()/iced-prefs.json`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UiPrefs {
    #[serde(default)]
    pub dark: bool,
    #[serde(default)]
    pub theme_choice: String,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default = "default_sidebar_w")]
    pub sidebar_width: f32,
    #[serde(default = "default_right_panel_w")]
    pub right_panel_width: f32,
    #[serde(default)]
    pub prefer_left_panel: bool,
    #[serde(default)]
    pub active_workspace: Option<String>,
    #[serde(default)]
    pub office_recent_local: Vec<String>,
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
}

fn default_true() -> bool {
    true
}

fn default_sidebar_w() -> f32 {
    crate::theme::DEFAULT_SIDEBAR_WIDTH
}

fn default_right_panel_w() -> f32 {
    crate::theme::DEFAULT_RIGHT_PANEL_WIDTH
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            dark: false,
            theme_choice: "light".into(),
            sidebar_collapsed: false,
            sidebar_width: default_sidebar_w(),
            right_panel_width: default_right_panel_w(),
            prefer_left_panel: false,
            active_workspace: None,
            office_recent_local: Vec::new(),
            notifications_enabled: true,
        }
    }
}

/// Cross-platform best-effort desktop notification + subtle sound cue (`useTaskNotifications` parity).
pub fn send_desktop_notification(title: &str, body: &str) {
    let title = title.to_owned();
    let body = body.to_owned();
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        {
            let script = format!(
                "display notification \"{}\" with title \"{}\" sound name \"Glass\"",
                body.replace('"', "'"),
                title.replace('"', "'")
            );
            let _ = Command::new("osascript").args(["-e", &script]).status();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = Command::new("notify-send")
                .args(["-a", "QuickAgent", &title, &body])
                .status();
            let sound_ok = Command::new("canberra-gtk-play")
                .args(["-i", "message-new-instant"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !sound_ok {
                let _ = Command::new("paplay")
                    .arg("/usr/share/sounds/freedesktop/stereo/message-new-instant.oga")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let script = format!(
                "[console]::beep(880,140); Add-Type -AssemblyName System.Windows.Forms; $n=New-Object System.Windows.Forms.NotifyIcon; $n.Icon=[System.Drawing.SystemIcons]::Information; $n.Visible=$true; $n.ShowBalloonTip(3500,'{}','{}','Info'); Start-Sleep -Milliseconds 3800; $n.Dispose()",
                title.replace('\'', "''"),
                body.replace('\'', "''")
            );
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script]);
            c.creation_flags(0x08000000);
            let _ = c.status();
        }
    });
}

/// Cross-platform native file picker dialog for Composer attachments (Linux / macOS / Windows).
pub fn pick_local_files_dialog() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        let script = r#"set chosen to choose file with prompt "选择要附加的文件" with multiple selections allowed
set out to ""
repeat with f in chosen
    set out to out & POSIX path of f & linefeed
end repeat
return out"#;
        if let Ok(out) = Command::new("osascript").args(["-e", script]).output() {
            if out.status.success() {
                return String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
        }
        return Vec::new();
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = Command::new("zenity")
            .args([
                "--file-selection",
                "--multiple",
                "--separator=\n",
                "--title=选择要附加的文件",
            ])
            .output()
        {
            if out.status.success() {
                return String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
        }
        if let Ok(out) = Command::new("kdialog")
            .args(["--getopenfilename", ".", "--multiple", "--separate-output"])
            .output()
        {
            if out.status.success() {
                return String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
        }
        return Vec::new();
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Multiselect = $true; $d.Title = 'Select files to attach'; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { $d.FileNames -join \"`n\" }";
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", script]);
        c.creation_flags(0x08000000);
        if let Ok(out) = c.output() {
            if out.status.success() {
                return String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
        }
        return Vec::new();
    }
    #[allow(unreachable_code)]
    Vec::new()
}

/// Cross-platform native folder picker dialog for Workspace creation (Linux / macOS / Windows).
pub fn pick_local_folder_dialog() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let script = r#"POSIX path of (choose folder with prompt "选择项目文件夹")"#;
        if let Ok(out) = Command::new("osascript").args(["-e", script]).output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = Command::new("zenity")
            .args(["--file-selection", "--directory", "--title=选择项目文件夹"])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        if let Ok(out) = Command::new("kdialog")
            .args(["--getexistingdirectory", "."])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = 'Select project folder'; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { $d.SelectedPath }";
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", script]);
        c.creation_flags(0x08000000);
        if let Ok(out) = c.output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        return None;
    }
    #[allow(unreachable_code)]
    None
}

fn ui_prefs_path() -> PathBuf {
    desktop_data_dir().join("iced-prefs.json")
}

pub fn load_ui_prefs() -> UiPrefs {
    let path = ui_prefs_path();
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<UiPrefs>(&s).ok())
        .map(|mut p| {
            p.sidebar_width = p.sidebar_width.clamp(200.0, 420.0);
            p.right_panel_width = p.right_panel_width.clamp(300.0, 960.0);
            p
        })
        .unwrap_or_default()
}

pub fn save_ui_prefs(prefs: &UiPrefs) {
    let path = ui_prefs_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(prefs) {
        let _ = std::fs::write(path, json);
    }
}

/// Studio view context attached by WebView plugins / Office Studio / SSH / Daily Report.
/// Wire-compatible with `frontend/src/plugins/studioContextText.ts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudioViewContext {
    pub plugin: String,
    pub id: String,
    pub badge: String,
    pub detail: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedStudioViewContext {
    pub label: String,
    pub text: String,
}

pub fn format_studio_view_context(ctx: &StudioViewContext) -> String {
    let raw_label = if ctx.detail.trim().is_empty() {
        ctx.badge.trim().to_owned()
    } else {
        format!("{} · {}", ctx.badge.trim(), ctx.detail.trim())
    };
    let label = raw_label.replace('"', "'");
    format!(
        "<studio-view-context label=\"{label}\">\n{}\n</studio-view-context>",
        ctx.text.trim()
    )
}

pub fn split_studio_view_context(raw: &str) -> (Option<ParsedStudioViewContext>, String) {
    let trimmed = raw.trim_start();
    if let Some(after_open) = trimmed.strip_prefix("<studio-view-context")
        && let Some(gt_idx) = after_open.find('>')
    {
        let attrs = &after_open[..gt_idx];
        let rest = &after_open[gt_idx + 1..];
        if let Some(close_idx) = rest.find("</studio-view-context>") {
            let label = attrs
                .split("label=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("工作台视图上下文")
                .to_owned();
            let ctx_text = rest[..close_idx].trim().to_owned();
            let after_close = &rest[close_idx + "</studio-view-context>".len()..];
            let body = after_close.trim().to_owned();
            return (
                Some(ParsedStudioViewContext {
                    label,
                    text: ctx_text,
                }),
                body,
            );
        }
    }
    // Legacy bracket headers persisted before `<studio-view-context>` unified serialization:
    // `[当前视图上下文：<label>]\n<ctx>\n\n<user>`
    // `[外部原生工作台上下文 · <label>]\n<ctx>\n\n<user>`
    // `[当前工作台视图上下文 — <label>]\n<ctx>\n\n<user>`
    for prefix in [
        "[当前视图上下文：",
        "[当前视图上下文:",
        "[外部原生工作台上下文 · ",
        "[外部原生工作台上下文·",
        "[当前工作台视图上下文 — ",
        "[当前工作台视图上下文—",
    ] {
        if let Some(after_prefix) = trimmed.strip_prefix(prefix)
            && let Some(end_bracket) = after_prefix.find(']')
        {
            let label = after_prefix[..end_bracket].trim();
            let after_header = &after_prefix[end_bracket + 1..];
            let Some(rest) = after_header
                .strip_prefix("\r\n")
                .or_else(|| after_header.strip_prefix('\n'))
            else {
                continue;
            };
            let normalized_label = if label.is_empty() {
                "工作台视图上下文".to_owned()
            } else {
                label.to_owned()
            };
            let split_sep = rest
                .find("\r\n\r\n")
                .map(|i| (i, 4usize))
                .or_else(|| rest.find("\n\n").map(|i| (i, 2usize)));
            let (ctx_text, body) = match split_sep {
                Some((sep_idx, sep_len)) => (
                    rest[..sep_idx].trim().to_owned(),
                    rest[sep_idx + sep_len..].trim().to_owned(),
                ),
                None => (rest.trim().to_owned(), String::new()),
            };
            return (
                Some(ParsedStudioViewContext {
                    label: normalized_label,
                    text: ctx_text,
                }),
                body,
            );
        }
    }
    (None, raw.to_owned())
}

/// Strip leading studio view context metadata (both `<studio-view-context>` and legacy bracket
/// formats) so session titles, search rows, and turn headers display only the user's actual text.
pub fn strip_studio_view_context(raw: &str) -> String {
    let (ctx, body) = split_studio_view_context(raw);
    if !body.trim().is_empty() {
        return body;
    }
    if let Some(parsed) = ctx {
        if !parsed.label.trim().is_empty() {
            return parsed.label;
        }
        return parsed.text;
    }
    raw.trim().to_owned()
}

/// Strip Windows verbatim prefix (`\\?\UNC\` or `\\?\`).
pub fn strip_verbatim_prefix(path: &str) -> String {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        path.to_owned()
    }
}

pub fn same_workspace_path(a: &str, b: &str) -> bool {
    !a.trim().is_empty() && normalize_workspace_key(a) == normalize_workspace_key(b)
}

/// Normalize workspace paths for cross-platform equality comparison:
/// strips `\\?\`, converts `\` -> `/`, trims trailing `/` (except root `/` or `c:/`),
/// and lowercases Windows drive letters (and Windows paths on Windows).
pub fn normalize_workspace_key(path: &str) -> String {
    let stripped = strip_verbatim_prefix(path.trim());
    let mut norm = stripped.replace('\\', "/");
    while norm.len() > 1 && norm.ends_with('/') {
        let bytes = norm.as_bytes();
        if norm.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            break;
        }
        norm.pop();
    }
    let bytes = norm.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        // Normalize Windows drive letter case on all platforms; full case-insensitivity on Windows.
        if cfg!(windows) {
            return norm.to_ascii_lowercase();
        }
        let drive = (bytes[0] as char).to_ascii_lowercase();
        return format!("{drive}{}", &norm[1..]);
    }
    norm
}

/// Parse a blueprint/code anchor (`path:line`, `path:line-end`, `C:\dir\file.rs:42`)
/// into its file path without truncating Windows drive letters.
pub fn parse_anchor_path(anchor: &str) -> &str {
    let trimmed = anchor.trim();
    if let Some((head, tail)) = trimmed.rsplit_once(':') {
        let looks_like_line = !tail.is_empty()
            && tail
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'-' || b == b'L' || b == b'l');
        let head_is_drive = head.len() == 1 && head.as_bytes()[0].is_ascii_alphabetic();
        if looks_like_line && !head_is_drive && !head.is_empty() {
            return head;
        }
    }
    trimmed
}

/// Parse an anchor like `src/app.rs:10-25` or `C:\proj\main.rs:42` into `(file_path, line_start, line_end)`.
pub fn parse_anchor_spec(anchor: &str) -> (String, usize, usize) {
    let trimmed = anchor.trim();
    let path = parse_anchor_path(trimmed);
    let mut start = 1usize;
    let mut end = 24usize;
    if path.len() < trimmed.len()
        && let Some(tail) = trimmed.strip_prefix(path).and_then(|s| s.strip_prefix(':'))
    {
        let clean = tail.trim_start_matches(['L', 'l']);
        if let Some((a, b)) = clean.split_once('-') {
            let a_num = a.trim_start_matches(['L', 'l']).parse::<usize>().ok();
            let b_num = b.trim_start_matches(['L', 'l']).parse::<usize>().ok();
            if let Some(s) = a_num.filter(|&v| v > 0) {
                start = s;
                end = b_num.unwrap_or(s).max(s);
            }
        } else if let Ok(s) = clean.parse::<usize>()
            && s > 0
        {
            start = s;
            end = s + 12;
        }
    }
    (path.replace('\\', "/"), start, end)
}

fn compute_doc_version(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("v1:{}:{hash:016x}", bytes.len())
}

fn resolve_workspace_file_within_root(workspace_root: &str, rel_path: &str) -> Result<PathBuf> {
    let root_clean = strip_verbatim_prefix(workspace_root);
    let root_canon = std::fs::canonicalize(&root_clean)
        .map(|p| PathBuf::from(strip_verbatim_prefix(&p.to_string_lossy())))
        .with_context(|| format!("工作区目录不存在：{root_clean}"))?;
    let rel_clean = strip_verbatim_prefix(rel_path);
    let candidate = if std::path::Path::new(&rel_clean).is_absolute() {
        PathBuf::from(&rel_clean)
    } else {
        root_canon.join(&rel_clean)
    };
    let target_canon = if candidate.exists() {
        std::fs::canonicalize(&candidate)
            .map(|p| PathBuf::from(strip_verbatim_prefix(&p.to_string_lossy())))?
    } else {
        let parent = candidate.parent().context("无效的目标文件路径")?;
        let file_name = candidate.file_name().context("无效的目标文件名")?;
        let parent_canon = std::fs::canonicalize(parent)
            .map(|p| PathBuf::from(strip_verbatim_prefix(&p.to_string_lossy())))?;
        parent_canon.join(file_name)
    };
    let root_key = normalize_workspace_key(&root_canon.to_string_lossy());
    let target_key = normalize_workspace_key(&target_canon.to_string_lossy());
    let in_bounds = target_key == root_key
        || target_key
            .strip_prefix(&root_key)
            .is_some_and(|rest| rest.starts_with('/'));
    if !in_bounds {
        bail!("安全限制：目标文件不在当前工作区目录内");
    }
    Ok(target_canon)
}

/// Exact React `reasoningEffort.ts` helper: selectable thinking levels declared by a model (excluding `none`).
pub fn available_efforts(supported: &[String]) -> Vec<String> {
    supported
        .iter()
        .filter(|lvl| !lvl.is_empty() && !lvl.eq_ignore_ascii_case("none"))
        .cloned()
        .collect()
}

/// Exact React `reasoningEffort.ts` helper: resolve valid effort for a model's declared capabilities.
pub fn resolve_effort(
    value: Option<&str>,
    supported: &[String],
    preferred: Option<&str>,
) -> String {
    let available = available_efforts(supported);
    if available.is_empty() {
        return String::new();
    }
    if let Some(v) = value
        && !v.is_empty()
        && available.iter().any(|l| l == v)
    {
        return v.to_owned();
    }
    if let Some(pref) = preferred
        && !pref.is_empty()
        && available.iter().any(|l| l == pref)
    {
        return pref.to_owned();
    }
    if available.iter().any(|l| l == "medium") {
        "medium".into()
    } else if available.iter().any(|l| l == "high") {
        "high".into()
    } else {
        available.first().cloned().unwrap_or_default()
    }
}

pub fn effort_word_zh(effort: &str) -> &str {
    match effort {
        "" => "默认",
        "none" => "关闭",
        "minimal" => "极简",
        "low" => "轻量",
        "medium" => "中等",
        "high" => "深度",
        "xhigh" => "超深度",
        "max" => "最大",
        other => other,
    }
}

pub fn effort_short_label(effort: &str) -> &str {
    match effort {
        "" => "",
        "none" => "Off",
        "minimal" => "Min",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "XHigh",
        "max" => "Max",
        other => other,
    }
}

pub fn parse_settings_summary(raw: &Value) -> SettingsSummary {
    let orchestrator_provider = raw["orchestrator_provider"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let orchestrator_model = raw["orchestrator_model"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let reasoning_effort = raw["reasoning_effort"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let fast_mode = raw["fast_mode"].as_bool().unwrap_or(false);
    let mut models = Vec::new();
    if let Some(providers) = raw["providers"].as_array() {
        for p in providers {
            let pid = p["id"].as_str().unwrap_or("").to_owned();
            let pname = p["display_name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| p["name"].as_str().filter(|s| !s.is_empty()))
                .unwrap_or(&pid)
                .to_owned();
            let caps_map = p.get("model_capabilities").and_then(|v| v.as_object());
            if let Some(arr) = p["models"].as_array() {
                for m in arr {
                    let mid = m
                        .as_str()
                        .or_else(|| m["id"].as_str())
                        .unwrap_or("")
                        .to_owned();
                    if !mid.is_empty() {
                        let cap = caps_map
                            .and_then(|map| map.get(&mid))
                            .or_else(|| m.get("capabilities"));
                        let reasoning_efforts: Vec<String> = cap
                            .and_then(|c| c.get("reasoning_efforts"))
                            .and_then(|v| v.as_array())
                            .map(|items| {
                                items
                                    .iter()
                                    .filter_map(|x| x.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let default_effort = cap
                            .and_then(|c| c.get("default_effort"))
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned);
                        let model_fast_mode = cap
                            .and_then(|c| c.get("fast_mode"))
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        models.push(ModelOption {
                            provider_id: pid.clone(),
                            provider_name: pname.clone(),
                            model_id: mid,
                            reasoning_efforts,
                            default_effort,
                            fast_mode: model_fast_mode,
                        });
                    }
                }
            }
        }
    }
    SettingsSummary {
        orchestrator_provider,
        orchestrator_model,
        reasoning_effort,
        fast_mode,
        models,
    }
}

/// Cross-platform OS file launcher (never flashes a console window on Windows).
pub fn open_path_in_os(path: &std::path::Path) -> Result<()> {
    let clean = strip_verbatim_prefix(&path.to_string_lossy());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let win_path = clean.replace('/', "\\");
        let mut cmd = Command::new("explorer");
        cmd.arg(win_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000);
        cmd.spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(&clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(&clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        return Ok(());
    }
}

/// Minimal O(N) contiguous line-range diff patch helper.
#[allow(dead_code)]
#[derive(Serialize)]
pub struct LineEdit {
    pub start_line: usize,
    pub end_line: usize,
    pub lines: Vec<String>,
}

#[allow(dead_code)]
pub fn compute_line_edits(base: &str, next: &str) -> Vec<LineEdit> {
    let base_lf = base.replace("\r\n", "\n");
    let next_lf = next.replace("\r\n", "\n");
    if base_lf == next_lf {
        return Vec::new();
    }
    let old_lines: Vec<&str> = base_lf.split('\n').collect();
    let new_lines: Vec<&str> = next_lf.split('\n').collect();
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
    vec![LineEdit {
        start_line: prefix,
        end_line: old_lines.len() - suffix,
        lines: new_lines[prefix..new_lines.len() - suffix]
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
    }]
}

// ============================================================================
// Wire DTOs
// ============================================================================

#[derive(Deserialize)]
struct TasksEnvelope {
    #[serde(default)]
    tasks: Vec<TaskItem>,
}

#[derive(Deserialize)]
struct ProjectsEnvelope {
    #[serde(default)]
    projects: Vec<ProjectItem>,
}

#[derive(Deserialize)]
struct EventsEnvelope {
    #[serde(default)]
    events: Vec<AgentEventItem>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ServerInfo {
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub default_model: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ModelOption {
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
    pub reasoning_efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub fast_mode: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatGeneration {
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub fast: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SettingsSummary {
    pub orchestrator_provider: String,
    pub orchestrator_model: String,
    pub reasoning_effort: String,
    pub fast_mode: bool,
    pub models: Vec<ModelOption>,
}

impl SettingsSummary {
    pub fn find_model(&self, provider_id: &str, model_id: &str) -> Option<&ModelOption> {
        if model_id.is_empty() {
            return None;
        }
        self.models
            .iter()
            .find(|m| m.provider_id == provider_id && m.model_id == model_id)
            .or_else(|| self.models.iter().find(|m| m.model_id == model_id))
    }

    pub fn active_model(&self) -> Option<&ModelOption> {
        self.find_model(&self.orchestrator_provider, &self.orchestrator_model)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProjectItem {
    pub path: String,
    pub title: String,
}

fn prompt_payload(
    prompt: &str, permission_mode: Option<&str>, content: Vec<Value>,
    generation: Option<&ChatGeneration>, request_id: &str,
) -> Value {
    let mut payload = json!({"prompt":prompt,"requestId":request_id});
    if let Some(generation) = generation {
        if !generation.model.is_empty() {
            payload["model"] = json!(generation.model);
            if !generation.provider.is_empty() {
                payload["provider"] = json!(generation.provider);
            }
            payload["reasoning_effort"] = json!(generation.effort);
        } else if !generation.effort.is_empty() {
            payload["reasoning_effort"] = json!(generation.effort);
        }
        payload["fast_mode"] = json!(generation.fast);
    }
    if let Some(mode) = permission_mode {
        payload["permission_mode"] = json!(mode);
    }
    if !content.is_empty() {
        payload["content"] = Value::Array(content);
    }
    payload
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskItem {
    pub task_id: String,
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub provider_name: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub fast_mode: bool,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub plugin_id: Option<String>,
    #[serde(default)]
    pub parent_task_id: Option<String>,
    #[serde(default)]
    pub awaiting_approval: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

pub fn workspace_basename(raw: &str) -> String {
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let normalized = stripped.replace('\\', "/");
    let trimmed = normalized.trim_end_matches('/');
    trimmed
        .rsplit('/')
        .next()
        .filter(|seg| !seg.is_empty())
        .unwrap_or(raw)
        .to_owned()
}

/// 1:1 port of `compactRelativeTime` from `frontend/src/sidebarModel.ts`.
pub fn compact_relative_time(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    let ms = if ts < 1_000_000_000_000 {
        ts.saturating_mul(1000)
    } else {
        ts
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let diff_sec = ((now_ms - ms) / 1000).max(0);
    if diff_sec < 60 {
        return "刚刚".to_owned();
    }
    let mins = diff_sec / 60;
    if mins < 60 {
        return format!("{mins}m");
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{hours}h");
    }
    let days = hours / 24;
    if days == 1 {
        return "昨天".to_owned();
    }
    if days < 7 {
        return format!("{days}d");
    }
    format!("{days}d")
}

impl TaskItem {
    pub fn display_title(&self) -> String {
        if let Some(t) = self.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return t.to_owned();
        }
        let first_line = self.prompt.lines().next().unwrap_or("").trim();
        if !first_line.is_empty() {
            return first_line.chars().take(60).collect();
        }
        "新会话".to_owned()
    }

    pub fn is_chat(&self) -> bool {
        self.plugin_id.as_deref().is_some_and(|s| !s.is_empty())
            || self.kind.as_deref() == Some("chat")
    }

    pub fn is_running(&self) -> bool {
        matches!(self.status.as_str(), "running" | "cancelling")
    }

    pub fn short_model(&self) -> String {
        let m = self.model.trim();
        if m.is_empty() {
            return String::new();
        }
        m.rsplit('/').next().unwrap_or(m).to_owned()
    }

    pub fn sub_status(&self) -> &'static str {
        if self.awaiting_approval {
            return "待确认";
        }
        match self.status.as_str() {
            "running" | "cancelling" => "进行中",
            "completed" => "已完成",
            "failed" => "失败",
            "interrupted" => "已中断",
            "cancelled" => "已取消",
            "max_steps" => "达步数上限",
            "draft" => "草稿",
            _ => "已完成",
        }
    }

    pub fn relative_time(&self) -> String {
        let ts = if self.updated_at > 0 {
            self.updated_at
        } else {
            self.created_at
        };
        compact_relative_time(ts)
    }

    #[allow(dead_code)]
    pub fn workspace_name(&self) -> String {
        self.workspace
            .as_deref()
            .map(workspace_basename)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "通用对话".to_owned())
    }
}

#[derive(Clone, Debug)]
pub struct ProjectGroup {
    pub path: String,
    pub title: String,
    pub tasks: Vec<TaskItem>,
}

/// 1:1 port of `visibleTasks` + `projectGroups` from `frontend/src/sidebarModel.ts`.
pub fn filter_and_sort_tasks(tasks: &[TaskItem], query: &str, archived: bool) -> Vec<TaskItem> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<TaskItem> = tasks
        .iter()
        .filter(|t| {
            t.archived == archived
                && t.parent_task_id.is_none()
                && !t.display_title().starts_with("[观察者]")
                && (!t.prompt.trim().is_empty() || t.is_running())
                && (q.is_empty() || t.display_title().to_lowercase().contains(&q))
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.task_id.cmp(&b.task_id))
    });
    out
}

pub fn group_projects(
    projects: &[ProjectItem],
    tasks: &[TaskItem],
    default_workspace: &str,
) -> (Vec<ProjectGroup>, Vec<TaskItem>) {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut unique: Vec<(&ProjectItem, String)> = Vec::new();
    for p in projects {
        let key = normalize_workspace_key(&p.path);
        if seen.insert(key.clone()) {
            unique.push((p, key));
        }
    }
    let groups: Vec<ProjectGroup> = unique
        .iter()
        .map(|(p, key)| {
            let group_tasks = tasks
                .iter()
                .filter(|t| {
                    !t.is_chat()
                        && normalize_workspace_key(
                            t.workspace.as_deref().unwrap_or(default_workspace),
                        ) == *key
                })
                .cloned()
                .collect();
            ProjectGroup {
                path: p.path.clone(),
                title: p.title.clone(),
                tasks: group_tasks,
            }
        })
        .collect();
    let ungrouped: Vec<TaskItem> = tasks
        .iter()
        .filter(|t| {
            !t.is_chat()
                && !seen.contains(&normalize_workspace_key(
                    t.workspace.as_deref().unwrap_or(default_workspace),
                ))
        })
        .cloned()
        .collect();
    (groups, ungrouped)
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct FileChangeEntry {
    pub path: String,
    pub added: usize,
    pub deleted: usize,
    pub reverted: bool,
}

#[derive(Clone, Debug)]
pub struct TurnChangeSummary {
    pub turn: usize,
    pub files: Vec<FileChangeEntry>,
    pub undo_available: bool,
}

pub fn show_finished_task_changes(status: &str) -> bool {
    matches!(status, "completed" | "failed" | "cancelled" | "interrupted" | "max_steps")
}

fn recorded_change_is_visible(path: &str) -> bool {
    // Historical events predate server-side filtering of generated paths.
    !path.is_empty() && !path.split(['/', '\\']).any(|part| {
        matches!(part, ".git" | ".codex-workspace-mcp" | "node_modules" | "target" | "dist" | "build" | ".venv" | "__pycache__")
    })
}

/// Extract per-turn file change summaries from task events (mirrors `frontend/src/changes.ts`).
type EventsCacheKey = (usize, usize, i64, i64, i64);

fn events_cache_key(events: &[AgentEventItem]) -> Option<EventsCacheKey> {
    if events.len() < 12 {
        return None;
    }
    let first = events.first().map(|e| e.seq).unwrap_or(-1);
    let (last, last_t) = events.last().map(|e| (e.seq, e.time)).unwrap_or((-1, 0));
    Some((events.as_ptr() as usize, events.len(), first, last, last_t))
}

pub fn extract_turn_changes(events: &[AgentEventItem]) -> Vec<TurnChangeSummary> {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(EventsCacheKey, Vec<TurnChangeSummary>)>> =
            const { std::cell::RefCell::new(None) };
    }
    if let Some(key) = events_cache_key(events) {
        if let Some(hit) = CACHE.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
        }) {
            return hit;
        }
        let val = extract_turn_changes_uncached(events);
        CACHE.with(|c| *c.borrow_mut() = Some((key, val.clone())));
        return val;
    }
    extract_turn_changes_uncached(events)
}

fn extract_turn_changes_uncached(events: &[AgentEventItem]) -> Vec<TurnChangeSummary> {
    let mut turns = std::collections::BTreeMap::new();
    let mut current_turn = 1usize;
    for ev in events {
        if ev.event_type == "turn/start" || ev.event_type == "user/message" {
            if let Some(t) = ev.data["turn"].as_u64() {
                current_turn = (t as usize).max(1);
            }
        }
        if matches!(ev.event_type.as_str(), "workspace/changes" | "changes/updated" | "turn/changes") {
            let turn = ev.data["turn"].as_u64().map(|v| (v as usize).max(1)).unwrap_or(current_turn);
            if let Some(arr) = ev.data["files"].as_array() {
                let files: Vec<_> = arr.iter().filter_map(|file| {
                    let path = file["path"].as_str()?;
                    recorded_change_is_visible(path).then(|| FileChangeEntry {
                        path: path.to_owned(),
                        added: file["added"].as_u64().unwrap_or(0) as usize,
                        deleted: file["deleted"].as_u64().unwrap_or(0) as usize,
                        reverted: file["reverted"].as_bool().unwrap_or(false),
                    })
                }).collect();
                if files.is_empty() {
                    turns.remove(&turn);
                } else {
                    let undo_available = ev.data["undo_available"].as_bool().unwrap_or(false);
                    turns.insert(turn, TurnChangeSummary { turn, files, undo_available });
                }
            }
        }
    }
    turns.into_values().collect()
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct TaskFrameItem {
    pub id: String,
    pub parent_id: Option<String>,
    pub caller_id: Option<String>,
    pub kind: String,
    pub turn: Option<usize>,
    pub title: String,
    pub function: Option<String>,
    pub description: Option<String>,
    pub status: String,
    pub concurrent: bool,
    pub error: Option<String>,
    pub tool_calls: i64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct AgentEventItem {
    pub seq: i64,
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default)]
    pub time: i64,
    #[serde(default)]
    pub data: Value,
}

/// Format duration in ms matching `formatDuration` in `frontend/src/model.ts`.
pub fn format_duration_ms(ms: i64) -> String {
    let sec = (ms.max(0) / 1000) as u64;
    if sec < 60 {
        return format!("{sec}s");
    }
    let m = sec / 60;
    let s = sec % 60;
    if m < 60 {
        return format!("{m}m {s}s");
    }
    let h = m / 60;
    let rem_m = m % 60;
    format!("{h}h {rem_m}m")
}

/// Compute latest turn duration (ms) from events, mirroring `useTaskDuration.ts`.
pub fn latest_turn_duration_ms(events: &[AgentEventItem], running: bool) -> Option<i64> {
    let start_ts = events
        .iter()
        .rev()
        .find(|e| e.event_type == "turn/start" || e.event_type == "user/message")
        .map(|e| e.time)
        .filter(|&t| t > 0)?;
    let end_ts = if running {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64
    } else {
        events
            .iter()
            .rev()
            .find(|e| e.time >= start_ts)
            .map(|e| e.time)
            .unwrap_or(start_ts)
    };
    let normalize = |ts: i64| if ts < 1_000_000_000_000 { ts * 1000 } else { ts };
    Some((normalize(end_ts) - normalize(start_ts)).max(0))
}

/// Normalize ``[`label`](url)`` -> `[label](url)` so markdown link renderers
/// do not emit overlapping inline-code and link spans on the same node.
#[allow(dead_code)]
pub fn sanitize_markdown_links(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'[' && i + 1 < bytes.len() && bytes[i + 1] == b'`' {
            if let Some(rel_end) = raw[i + 2..].find("`](") {
                let label = &raw[i + 2..i + 2 + rel_end];
                if !label.contains('\n') && !label.contains('`') {
                    out.push('[');
                    out.push_str(label);
                    out.push_str("](");
                    i += 2 + rel_end + 3;
                    continue;
                }
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

impl AgentEventItem {
    pub fn message_text(&self) -> String {
        if let Some(content) = self.data.get("message").and_then(|m| m.get("content")) {
            if let Some(s) = content.as_str() {
                return s.to_owned();
            }
            if let Some(arr) = content.as_array() {
                return arr
                    .iter()
                    .filter(|p| p["type"].as_str() != Some("reasoning"))
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("");
            }
        }
        self.data["text"].as_str().unwrap_or("").to_owned()
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
pub struct WorkspaceDoc {
    pub path: String,
    pub version: String,
    pub bytes: usize,
    pub line_ending: String,
    pub truncated: bool,
    pub binary: bool,
    pub editable: bool,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PatchDocResponse {
    pub version: String,
    pub bytes: usize,
    pub line_ending: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct BlueprintKgResponse {
    #[serde(default)]
    pub kg: KgGraph,
    #[serde(default)]
    pub modules: Vec<BlueprintModule>,
    #[serde(default)]
    pub module_errors: Vec<String>,
    #[serde(default)]
    pub primary_graph_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SimilarClassHint {
    #[serde(default)]
    pub a: String,
    #[serde(default)]
    pub b: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub shared_anchors: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct KgGraph {
    #[serde(default)]
    pub namespaces: Vec<String>,
    #[serde(default)]
    pub nodes: Vec<KgNode>,
    #[serde(default)]
    pub edges: Vec<KgEdge>,
    #[serde(default)]
    pub similar_pairs: Vec<SimilarClassHint>,
    #[serde(default)]
    pub module_count: usize,
    #[serde(default)]
    pub playbook_count: usize,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct KgProperty {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub class_ref: Option<String>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct KgPort {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub line_start: usize,
    #[serde(default)]
    pub line_end: usize,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct KgNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub source_kind: String,
    #[serde(default)]
    pub module_file: Option<String>,
    #[serde(default)]
    pub extends: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub anchors: Vec<String>,
    #[serde(default)]
    pub rules: Vec<String>,
    #[serde(default)]
    pub properties: Vec<KgProperty>,
    #[serde(default)]
    pub ports: Vec<KgPort>,
    #[serde(default)]
    pub x: Option<f32>,
    #[serde(default)]
    pub y: Option<f32>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct KgEdge {
    #[serde(default)]
    pub id: String,
    pub source_entity: String,
    #[serde(default)]
    pub source_port: String,
    pub target_entity: String,
    #[serde(default)]
    pub target_port: String,
    #[serde(default)]
    pub relation: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub invariant: Option<String>,
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub origin: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct BlueprintModule {
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub rel_file: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub class_names: Vec<String>,
}

pub fn parse_blueprint_module(raw: &Value) -> BlueprintModule {
    let namespace = raw["namespace"].as_str().unwrap_or("").to_owned();
    let rel_file = raw["rel_file"]
        .as_str()
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{}.js", namespace.replace('.', "/")));
    let code = raw["code"].as_str().unwrap_or("").to_owned();
    let class_names = raw["classes"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c["name"].as_str().map(ToOwned::to_owned))
                .collect()
        })
        .unwrap_or_default();
    BlueprintModule {
        namespace,
        rel_file,
        code,
        class_names,
    }
}

pub fn parse_blueprint_kg_response(
    raw: &Value,
    persisted_coords: &std::collections::HashMap<String, (f32, f32)>,
    primary_graph_id: Option<String>,
) -> BlueprintKgResponse {
    let kg_val = &raw["kg"];
    let str_vec = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(ToOwned::to_owned)).collect())
            .unwrap_or_default()
    };

    let namespaces = str_vec(&kg_val["namespaces"]);
    let mut nodes: Vec<KgNode> = kg_val["nodes"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|n| {
                    let id = n["id"].as_str().filter(|s| !s.is_empty())?.to_owned();
                    let name = n["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&id)
                        .to_owned();
                    let properties = n["properties"]
                        .as_array()
                        .map(|pa| {
                            pa.iter()
                                .map(|p| KgProperty {
                                    name: p["name"].as_str().unwrap_or("").to_owned(),
                                    kind: p["kind"].as_str().unwrap_or("value").to_owned(),
                                    value: p["value"].as_str().unwrap_or("").to_owned(),
                                    class_ref: p["class_ref"]
                                        .as_str()
                                        .filter(|s| !s.is_empty())
                                        .map(ToOwned::to_owned),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let ports = n["ports"]
                        .as_array()
                        .map(|pa| {
                            pa.iter()
                                .map(|pt| KgPort {
                                    id: pt["id"].as_str().unwrap_or("").to_owned(),
                                    name: pt["name"].as_str().unwrap_or("").to_owned(),
                                    direction: pt["direction"].as_str().unwrap_or("both").to_owned(),
                                    signature: pt["signature"].as_str().unwrap_or("").to_owned(),
                                    summary: pt["summary"].as_str().unwrap_or("").to_owned(),
                                    line_start: pt["line_start"].as_u64().unwrap_or(0) as usize,
                                    line_end: pt["line_end"].as_u64().unwrap_or(0) as usize,
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let coord = persisted_coords.get(&id).copied();
                    Some(KgNode {
                        id,
                        name,
                        namespace: n["namespace"].as_str().unwrap_or("").to_owned(),
                        kind: n["kind"].as_str().unwrap_or("service").to_owned(),
                        source_kind: n["source_kind"].as_str().unwrap_or("entity").to_owned(),
                        module_file: n["module_file"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        extends: n["extends"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        summary: n["summary"].as_str().unwrap_or("").to_owned(),
                        anchors: str_vec(&n["anchors"]),
                        rules: str_vec(&n["rules"]),
                        properties,
                        ports,
                        x: coord.map(|(x, _)| x),
                        y: coord.map(|(_, y)| y),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let edges: Vec<KgEdge> = kg_val["edges"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|e| {
                    let src = e["source_entity"].as_str().filter(|s| !s.is_empty())?.to_owned();
                    let dst = e["target_entity"].as_str().filter(|s| !s.is_empty())?.to_owned();
                    Some(KgEdge {
                        id: e["id"].as_str().unwrap_or("").to_owned(),
                        source_entity: src,
                        source_port: e["source_port"].as_str().unwrap_or("").to_owned(),
                        target_entity: dst,
                        target_port: e["target_port"].as_str().unwrap_or("").to_owned(),
                        relation: e["relation"].as_str().unwrap_or("calls").to_owned(),
                        label: e["label"].as_str().unwrap_or("").to_owned(),
                        invariant: e["invariant"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        severity: e["severity"].as_str().unwrap_or("info").to_owned(),
                        origin: e["origin"].as_str().unwrap_or("graph").to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    // Auto-layout any nodes missing persisted coordinates (including all JS class nodes).
    if nodes.iter().any(|n| n.x.is_none() || n.y.is_none()) {
        let layout = auto_layout_blueprint_nodes(&nodes, &edges);
        for n in &mut nodes {
            if n.x.is_none() || n.y.is_none() {
                if let Some(&(x, y)) = layout.get(&n.id) {
                    n.x = Some(x);
                    n.y = Some(y);
                }
            }
        }
    }

    let similar_pairs: Vec<SimilarClassHint> = kg_val["similar_pairs"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|sp| SimilarClassHint {
                    a: sp["a"].as_str().unwrap_or("").to_owned(),
                    b: sp["b"].as_str().unwrap_or("").to_owned(),
                    reason: sp["reason"].as_str().unwrap_or("").to_owned(),
                    shared_anchors: str_vec(&sp["shared_anchors"]),
                })
                .collect()
        })
        .unwrap_or_default();

    let modules: Vec<BlueprintModule> = raw["modules"]
        .as_array()
        .map(|arr| arr.iter().map(parse_blueprint_module).collect())
        .unwrap_or_default();
    let module_errors = str_vec(&raw["module_errors"]);

    let module_count = kg_val["module_count"]
        .as_u64()
        .map(|v| v as usize)
        .unwrap_or(modules.len());
    let playbook_count = kg_val["playbook_count"].as_u64().unwrap_or(0) as usize;

    BlueprintKgResponse {
        kg: KgGraph {
            namespaces,
            nodes,
            edges,
            similar_pairs,
            module_count,
            playbook_count,
        },
        modules,
        module_errors,
        primary_graph_id,
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ObserverConfig {
    pub enabled: bool,
    pub auto_inspect: bool,
    pub auto_apply_blueprint: bool,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub fast_mode: bool,
}

#[derive(Deserialize)]
struct ObserverConfigWrap {
    config: ObserverConfig,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ObserverSuggestion {
    pub id: String,
    pub should_interject: bool,
    pub severity: String,
    #[serde(default)]
    pub action: String,
    pub title: String,
    pub reason: String,
    pub interject: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ObserverLink {
    pub observer_task_id: Option<String>,
    pub last_apply_notice: Option<String>,
    pub latest_suggestion: Option<ObserverSuggestion>,
    #[serde(default, rename = "dismissed_ids", alias = "dismissed_suggestion_ids")]
    pub dismissed_suggestion_ids: Vec<String>,
    #[serde(default)]
    pub dismissed_titles: Vec<String>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct FileDiff {
    #[serde(default)]
    pub path: String,
    #[serde(default, rename = "oldText")]
    pub old_text: String,
    #[serde(default, rename = "newText")]
    pub new_text: Option<String>,
    #[serde(default)]
    pub binary: bool,
    #[serde(default)]
    pub unavailable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PluginSummary {
    pub name: String,
    pub status: String,
    pub description: String,
    pub dependencies: Vec<String>,
    pub provides: Vec<String>,
    pub slots: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct McpSummary {
    pub id: String,
    pub name: String,
    pub library: String,
    pub enabled: bool,
    pub status: String,
    pub transport: String,
    pub tool_count: usize,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalStudioContext {
    pub plugin_id: String,
    pub badge: String,
    pub detail: String,
    pub prompt_text: String,
    pub updated_at_ms: u64,
}

#[derive(Clone, Debug, Default)]
pub struct SkillPageInfo {
    pub id: String,
    pub title: String,
    pub renderer: String,
    pub available: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct SkillPackageSummary {
    pub id: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub enabled: bool,
    pub origin: String,
    pub scope: Option<u64>,
    pub remote: bool,
    pub mcp: bool,
    pub tools: Vec<String>,
    pub pages: Vec<SkillPageInfo>,
}

/// 1:1 port of `StudioModuleCard` & `buildStudioCatalog` from `frontend/src/officeStudio.ts`.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct StudioModuleCard {
    pub key: String,
    pub slot_id: String,
    pub owner: Option<String>,
    pub page: Option<String>,
    pub native_page: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub formats: Vec<&'static str>,
    pub accent: &'static str,
    pub ready: bool,
    pub tool_count: usize,
}

pub fn build_studio_catalog(packages: &[SkillPackageSummary]) -> Vec<StudioModuleCard> {
    struct SlotTpl {
        slot_id: &'static str,
        match_ids: &'static [&'static str],
        title: &'static str,
        subtitle: &'static str,
        formats: &'static [&'static str],
        accent: &'static str,
    }
    const SLOTS: &[SlotTpl] = &[
        SlotTpl {
            slot_id: "ppt",
            match_ids: &["ppt", "ppt-editor", "pptx", "ppt-master"],
            title: "PPT 演示文稿",
            subtitle: "Rust WASM 高精度幻灯片渲染、可视化编辑与 .pptx 导出工作台。",
            formats: &[".pptx"],
            accent: "ppt",
        },
        SlotTpl {
            slot_id: "word",
            match_ids: &["word", "word-editor", "docx", "docx-editor"],
            title: "Word 文档",
            subtitle: "OOXML 无损读写、A4 纸张流式编辑、大纲导航与结构化文档排版。",
            formats: &[".docx"],
            accent: "word",
        },
        SlotTpl {
            slot_id: "markdown",
            match_ids: &["markdown", "md", "md-editor", "markdown-editor"],
            title: "Markdown 编辑器",
            subtitle: "基于通用编辑器内核的轻量双栏写作台，支持实时预览、公式与流程图。",
            formats: &[".md"],
            accent: "markdown",
        },
        SlotTpl {
            slot_id: "excel",
            match_ids: &["excel", "sheet", "sheets", "xlsx", "excel-editor"],
            title: "Excel 表格",
            subtitle: "多工作表电子表格浏览、公式计算、选区分析与 .xlsx 导出。",
            formats: &[".xlsx"],
            accent: "excel",
        },
        SlotTpl {
            slot_id: "pdf",
            match_ids: &["pdf", "pdf-viewer", "pdf-editor", "pdf-reader"],
            title: "PDF 阅读与批注",
            subtitle: "高精度 PDF 预览、大纲跳转、高亮批注、页面合并拆分与文本/表格提取。",
            formats: &[".pdf"],
            accent: "pdf",
        },
    ];

    let candidates: Vec<&SkillPackageSummary> = packages
        .iter()
        .filter(|pkg| pkg.enabled && pkg.origin == "external" && !pkg.mcp && !pkg.pages.is_empty())
        .collect();
    let mut claimed = std::collections::HashSet::<String>::new();
    let mut cards = Vec::new();

    for slot in SLOTS {
        let matched = candidates.iter().copied().find(|pkg| {
            if claimed.contains(&pkg.id) {
                return false;
            }
            let id = pkg.id.to_lowercase();
            slot.match_ids.contains(&id.as_str()) || id.starts_with(&format!("{}-", slot.slot_id))
        });
        if let Some(pkg) = matched {
            claimed.insert(pkg.id.clone());
            let web_page = pkg.pages.iter().find(|p| p.renderer != "iced");
            let native_page = pkg
                .pages
                .iter()
                .find(|p| p.renderer == "iced" && p.available);
            let primary = web_page.unwrap_or(&pkg.pages[0]);
            cards.push(StudioModuleCard {
                key: format!("{}:{}", pkg.id, primary.id),
                slot_id: slot.slot_id.to_owned(),
                owner: Some(pkg.id.clone()),
                page: web_page.map(|p| p.id.clone()),
                native_page: native_page.map(|p| p.id.clone()),
                title: if !primary.title.is_empty() {
                    primary.title.clone()
                } else if !pkg.title.is_empty() {
                    pkg.title.clone()
                } else {
                    slot.title.to_owned()
                },
                subtitle: if !pkg.description.is_empty() {
                    pkg.description.clone()
                } else {
                    slot.subtitle.to_owned()
                },
                formats: slot.formats.to_vec(),
                accent: slot.accent,
                ready: true,
                tool_count: pkg.tools.len(),
            });
        } else {
            cards.push(StudioModuleCard {
                key: format!("slot:{}", slot.slot_id),
                slot_id: slot.slot_id.to_owned(),
                owner: None,
                page: None,
                native_page: None,
                title: slot.title.to_owned(),
                subtitle: slot.subtitle.to_owned(),
                formats: slot.formats.to_vec(),
                accent: slot.accent,
                ready: false,
                tool_count: 0,
            });
        }
    }

    for pkg in candidates {
        if claimed.contains(&pkg.id) {
            continue;
        }
        let web_page = pkg.pages.iter().find(|p| p.renderer != "iced");
        let native_page = pkg
            .pages
            .iter()
            .find(|p| p.renderer == "iced" && p.available);
        let primary = web_page.unwrap_or(&pkg.pages[0]);
        let lower = pkg.id.to_lowercase();
        let accent = if lower.contains("db") || lower.contains("sql") || lower.contains("database")
        {
            "database"
        } else {
            "default"
        };
        cards.push(StudioModuleCard {
            key: format!("{}:{}", pkg.id, primary.id),
            slot_id: pkg.id.clone(),
            owner: Some(pkg.id.clone()),
            page: web_page.map(|p| p.id.clone()),
            native_page: native_page.map(|p| p.id.clone()),
            title: if !primary.title.is_empty() {
                primary.title.clone()
            } else {
                pkg.title.clone()
            },
            subtitle: if !pkg.description.is_empty() {
                pkg.description.clone()
            } else {
                "已装配的独立扩展工作台模块。".to_owned()
            },
            formats: Vec::new(),
            accent,
            ready: true,
            tool_count: pkg.tools.len(),
        });
    }

    cards
}

/// Demo plugin catalog used by headless `--state office` verification when no live kernel is attached.
pub fn demo_office_studio_packages() -> Vec<SkillPackageSummary> {
    let mk = |id: &str, title: &str, desc: &str, native: bool| SkillPackageSummary {
        id: id.into(),
        name: id.into(),
        title: title.into(),
        description: desc.into(),
        enabled: true,
        origin: "external".into(),
        scope: Some(1),
        remote: false,
        mcp: false,
        tools: vec![format!("{id}__tool")],
        pages: if native {
            vec![
                SkillPageInfo {
                    id: "studio".into(),
                    title: title.into(),
                    renderer: "html".into(),
                    available: true,
                },
                SkillPageInfo {
                    id: "studio-iced".into(),
                    title: format!("{title}（原生）"),
                    renderer: "iced".into(),
                    available: true,
                },
            ]
        } else {
            vec![SkillPageInfo {
                id: "studio".into(),
                title: title.into(),
                renderer: "html".into(),
                available: true,
            }]
        },
    };
    vec![
        mk("ppt", "PPT 演示文稿", "原生 16:9 幻灯片画布、大纲与 .pptx 编辑导出。", true),
        mk("word", "Word 文档", "OOXML 无损结构化读写、A4 纸张流式排版与大纲。", true),
        mk("markdown", "Markdown 编辑器", "原生大纲、行号源码与双栏实时预览。", true),
        mk("excel", "Excel 表格", "多工作表虚拟网格、公式栏与 .xlsx 导出。", true),
        mk("pdf", "PDF 阅读与批注", "高清分页渲染、缩放旋转与批注工作台。", true),
        mk("db", "数据库", "多库连接、SQL 编辑、分页表格与 Explain。", true),
    ]
}

/// 1:1 port of `studioUrl` from `frontend/src/filePreview.ts`.
pub fn build_studio_url(
    base_url: &str,
    owner: &str,
    page: &str,
    mode: Option<&str>,
    file: Option<&str>,
    name: Option<&str>,
    theme: Option<&str>,
) -> String {
    let base = format!(
        "{}/agent/skill-packages/{}/pages/{}/index",
        base_url.trim_end_matches('/'),
        urlencoding::encode(owner),
        urlencoding::encode(page),
    );
    let mut query = Vec::new();
    if let Some(m) = mode {
        query.push(format!("mode={}", urlencoding::encode(m)));
    }
    if let Some(f) = file {
        query.push(format!("file={}", urlencoding::encode(f)));
    }
    if let Some(n) = name {
        query.push(format!("name={}", urlencoding::encode(n)));
    }
    if let Some(t) = theme {
        query.push(format!("theme={}", urlencoding::encode(t)));
    }
    if query.is_empty() {
        base
    } else {
        format!("{base}?{}", query.join("&"))
    }
}

/// 1:1 port of `previewModule` from `frontend/src/filePreview.ts`:
/// returns `(owner, page)` if a file (`.md`/`.pptx`/`.docx`/`.xlsx`/`.pdf`) has an enabled local HTML studio plugin.
pub fn find_preview_module(
    path: &str,
    packages: &[SkillPackageSummary],
) -> Option<(String, String)> {
    let ext = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())?;
    let slot = match ext.as_str() {
        "md" | "markdown" | "mdx" => "markdown",
        "pptx" => "ppt",
        "docx" => "word",
        "xlsx" => "excel",
        "pdf" => "pdf",
        _ => return None,
    };
    let catalog = build_studio_catalog(packages);
    let card = catalog.into_iter().find(|c| c.slot_id == slot && c.ready)?;
    let owner = card.owner?;
    let page = card.page?;
    let pkg = packages.iter().find(|p| p.id == owner)?;
    if pkg.remote
        || !pkg
            .pages
            .iter()
            .any(|pg| pg.id == page && (pg.renderer == "html" || pg.renderer == "react"))
    {
        return None;
    }
    Some((owner, page))
}

#[derive(Clone, Debug, Default)]
pub struct PluginsInventory {
    pub plugins: Vec<PluginSummary>,
    pub mcp_servers: Vec<McpSummary>,
    pub packages: Vec<SkillPackageSummary>,
}

#[derive(Clone, Debug, Default)]
pub struct GitStatusEntry {
    pub code: String,
    pub path: String,
    pub staged: bool,
    pub unstaged: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GitCommitEntry {
    pub full_hash: String,
    pub hash: String,
    pub parents: Vec<String>,
    pub refs: Vec<String>,
    pub subject: String,
    pub relative_time: String,
    pub author: String,
}

#[derive(Clone, Debug, Default)]
pub struct GitGraphRow {
    pub column: usize,
    pub width: usize,
    pub top: Vec<(usize, usize)>,
    pub bottom: Vec<(usize, usize)>,
}

#[derive(Clone, Debug, Default)]
pub struct GitCommitDetail {
    pub hash: String,
    pub author: String,
    pub date: String,
    pub message: String,
    pub files: Vec<(String, usize, usize)>,
}

/// 1:1 Rust port of `layoutGraph` from `frontend/src/builtin_plugins/git/graph.ts`.
pub fn layout_git_graph(commits: &[GitCommitEntry]) -> Vec<GitGraphRow> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    commits
        .iter()
        .map(|commit| {
            let key = if commit.full_hash.is_empty() {
                commit.hash.as_str()
            } else {
                commit.full_hash.as_str()
            };
            let column = if let Some(idx) = lanes.iter().position(|w| w.as_deref() == Some(key)) {
                idx
            } else if let Some(empty) = lanes.iter().position(|w| w.is_none()) {
                empty
            } else {
                lanes.push(None);
                lanes.len() - 1
            };

            let mut top = Vec::new();
            for (lane, waiting) in lanes.iter().enumerate() {
                if let Some(w) = waiting {
                    top.push((lane, if w == key { column } else { lane }));
                }
            }
            for waiting in lanes.iter_mut() {
                if waiting.as_deref() == Some(key) {
                    *waiting = None;
                }
            }

            let mut origin = std::collections::HashMap::<usize, usize>::new();
            if let Some((first, others)) = commit.parents.split_first() {
                if let Some(existing) = lanes.iter().position(|w| w.as_deref() == Some(first.as_str()))
                {
                    origin.insert(existing, column);
                } else {
                    if column >= lanes.len() {
                        lanes.resize(column + 1, None);
                    }
                    lanes[column] = Some(first.clone());
                    origin.insert(column, column);
                }
                for parent in others {
                    let lane = if let Some(existing) =
                        lanes.iter().position(|w| w.as_deref() == Some(parent.as_str()))
                    {
                        existing
                    } else if let Some(empty) =
                        lanes.iter().enumerate().find_map(|(i, w)| (w.is_none() && i != column).then_some(i))
                    {
                        lanes[empty] = Some(parent.clone());
                        empty
                    } else {
                        lanes.push(Some(parent.clone()));
                        lanes.len() - 1
                    };
                    origin.insert(lane, column);
                }
            }

            let mut bottom = Vec::new();
            for (lane, waiting) in lanes.iter().enumerate() {
                if waiting.is_some() {
                    bottom.push((*origin.get(&lane).unwrap_or(&lane), lane));
                }
            }
            while lanes.last().is_some_and(|w| w.is_none()) {
                lanes.pop();
            }
            let max_top = top.iter().flat_map(|(a, b)| [*a + 1, *b + 1]).max().unwrap_or(1);
            let max_bot = bottom.iter().flat_map(|(a, b)| [*a + 1, *b + 1]).max().unwrap_or(1);
            let width = (column + 1).max(max_top).max(max_bot);
            GitGraphRow {
                column,
                width,
                top,
                bottom,
            }
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStashEntry {
    pub index: String,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct GitSnapshot {
    pub branch: String,
    pub ahead: usize,
    pub behind: usize,
    pub branches: Vec<String>,
    pub status: Vec<GitStatusEntry>,
    pub commits: Vec<GitCommitEntry>,
    pub stashes: Vec<GitStashEntry>,
}

pub fn parse_ahead_behind(raw: &str) -> (usize, usize) {
    let mut parts = raw.split_whitespace();
    let behind = parts
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let ahead = parts
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    (ahead, behind)
}

pub fn parse_git_stash_list(raw: &str) -> Vec<GitStashEntry> {
    raw.lines()
        .filter_map(|line| {
            let (idx, msg) = line.split_once('\t')?;
            let index = idx.trim().to_owned();
            if index.is_empty() {
                return None;
            }
            Some(GitStashEntry {
                index,
                message: msg.trim().to_owned(),
            })
        })
        .collect()
}

/// Cross-platform `git` command helper with Windows `CREATE_NO_WINDOW`.
fn run_git_result(workspace: &str, args: &[&str]) -> Result<String> {
    let clean_ws = workspace.strip_prefix(r"\\?\").unwrap_or(workspace);
    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(clean_ws)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().context("无法启动 git 命令")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let detail = if !err.is_empty() { err } else { stdout };
        bail!(
            "{}",
            if detail.is_empty() {
                format!("git 退出码 {}", out.status)
            } else {
                detail
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run_git_text(workspace: &str, args: &[&str]) -> Option<String> {
    run_git_result(workspace, args).ok()
}

pub fn git_stage_file(workspace: &str, rel_path: &str) -> Result<()> {
    run_git_result(workspace, &["add", "--", rel_path])?;
    Ok(())
}

pub fn git_unstage_file(workspace: &str, rel_path: &str) -> Result<()> {
    run_git_result(workspace, &["reset", "HEAD", "--", rel_path])?;
    Ok(())
}

pub fn git_stage_all(workspace: &str) -> Result<()> {
    run_git_result(workspace, &["add", "-A"])?;
    Ok(())
}

pub fn git_commit(workspace: &str, message: &str) -> Result<String> {
    run_git_result(workspace, &["commit", "-m", message])
}

pub fn git_checkout_branch(workspace: &str, branch: &str) -> Result<()> {
    run_git_result(workspace, &["checkout", branch])?;
    Ok(())
}

pub fn git_fetch(workspace: &str) -> Result<String> {
    run_git_result(workspace, &["fetch", "--prune"])
}

pub fn git_push(workspace: &str) -> Result<String> {
    run_git_result(workspace, &["push"])
}

pub fn git_pull(workspace: &str) -> Result<String> {
    run_git_result(workspace, &["pull", "--ff-only"])
}

pub fn git_stash_push(workspace: &str, message: &str) -> Result<String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        run_git_result(workspace, &["stash", "push", "-u"])
    } else {
        run_git_result(workspace, &["stash", "push", "-u", "-m", trimmed])
    }
}

pub fn git_stash_apply(workspace: &str, stash_ref: &str) -> Result<String> {
    run_git_result(workspace, &["stash", "apply", stash_ref])
}

pub fn git_stash_pop(workspace: &str, stash_ref: &str) -> Result<String> {
    run_git_result(workspace, &["stash", "pop", stash_ref])
}

pub fn git_stash_drop(workspace: &str, stash_ref: &str) -> Result<String> {
    run_git_result(workspace, &["stash", "drop", stash_ref])
}

pub fn read_git_commit_detail(workspace: &str, hash: &str) -> Result<GitCommitDetail> {
    let meta = run_git_result(
        workspace,
        &["show", "-s", "--pretty=format:%H%x1f%an%x1f%ci%x1f%B", hash],
    )?;
    let mut parts = meta.split('\x1f');
    let full_hash = parts.next().unwrap_or(hash).trim().to_owned();
    let author = parts.next().unwrap_or("").trim().to_owned();
    let date = parts.next().unwrap_or("").trim().to_owned();
    let message = parts.next().unwrap_or("").trim().to_owned();
    let numstat = run_git_text(workspace, &["show", "--numstat", "--pretty=format:", hash])
        .unwrap_or_default();
    let files = numstat
        .lines()
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let added = cols.next()?.trim().parse::<usize>().unwrap_or(0);
            let deleted = cols.next()?.trim().parse::<usize>().unwrap_or(0);
            let path = cols.next()?.trim().to_owned();
            (!path.is_empty()).then_some((path, added, deleted))
        })
        .collect();
    Ok(GitCommitDetail {
        hash: full_hash,
        author,
        date,
        message,
        files,
    })
}

pub fn read_git_commit_file_diff(workspace: &str, hash: &str, rel_path: &str) -> String {
    run_git_text(workspace, &["show", "--format=", hash, "--", rel_path])
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "(该提交下此文件无文本 Diff)".to_owned())
}

pub fn read_git_file_diff_scoped(workspace: &str, rel_path: &str, staged: bool) -> String {
    if staged {
        run_git_text(workspace, &["diff", "--cached", "--", rel_path])
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "(该文件暂无已暂存 Diff)".to_owned())
    } else {
        run_git_text(workspace, &["diff", "--", rel_path])
            .filter(|s| !s.trim().is_empty())
            .or_else(|| run_git_text(workspace, &["diff", "--cached", "--", rel_path]))
            .unwrap_or_else(|| "(无工作区未暂存 Diff 或为未跟踪新文件)".to_owned())
    }
}

pub fn read_git_snapshot(workspace: &str) -> GitSnapshot {
    let branch = run_git_text(workspace, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|| "非 Git 仓库".to_owned());

    let branches = run_git_text(workspace, &["branch", "--format=%(refname:short)"])
        .map(|out| {
            out.lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(40)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let (ahead, behind) = run_git_text(
        workspace,
        &["rev-list", "--left-right", "--count", "@{u}...HEAD"],
    )
    .map(|raw| parse_ahead_behind(&raw))
    .unwrap_or((0, 0));

    let stashes = run_git_text(workspace, &["stash", "list", "--format=%gd%x09%gs"])
        .map(|raw| parse_git_stash_list(&raw))
        .unwrap_or_default();

    let status = run_git_text(workspace, &["status", "--porcelain"])
        .map(|out| {
            out.lines()
                .filter(|l| l.len() >= 4)
                .map(|l| {
                    let bytes = l.as_bytes();
                    let x = bytes[0] as char;
                    let y = bytes[1] as char;
                    let staged = x != ' ' && x != '?';
                    let unstaged = y != ' ' || x == '?';
                    GitStatusEntry {
                        code: l[..2].trim().to_owned(),
                        path: l[3..].trim().to_owned(),
                        staged,
                        unstaged,
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let commits = run_git_text(
        workspace,
        &[
            "log",
            "-n",
            "40",
            "--topo-order",
            "--pretty=format:%H\t%h\t%P\t%D\t%s\t%cr\t%an",
        ],
    )
    .map(|out| {
        out.lines()
            .filter_map(|line| {
                let mut cols = line.split('\t');
                let full_hash = cols.next()?.to_owned();
                let hash = cols.next()?.to_owned();
                let parents = cols
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                let refs = cols
                    .next()
                    .unwrap_or("")
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                Some(GitCommitEntry {
                    full_hash,
                    hash,
                    parents,
                    refs,
                    subject: cols.next()?.to_owned(),
                    relative_time: cols.next().unwrap_or("").to_owned(),
                    author: cols.next().unwrap_or("").to_owned(),
                })
            })
            .collect()
    })
    .unwrap_or_default();

    GitSnapshot {
        branch,
        ahead,
        behind,
        branches,
        status,
        commits,
        stashes,
    }
}

pub fn read_git_file_diff(workspace: &str, rel_path: &str) -> String {
    run_git_text(workspace, &["diff", "--", rel_path])
        .filter(|s| !s.trim().is_empty())
        .or_else(|| run_git_text(workspace, &["diff", "--cached", "--", rel_path]))
        .unwrap_or_else(|| "(无工作区 diff 或为未跟踪新文件)".to_owned())
}

#[derive(Clone, Debug)]
pub struct PendingApproval {
    pub call_id: String,
    pub tool: String,
    pub summary: String,
    pub allow_project: bool,
    pub once_only: bool,
    pub workdir: String,
    pub shell: String,
    pub unsandboxed: bool,
    pub outside_paths: Vec<String>,
    pub outside_write: bool,
    pub review_reason: String,
}

pub fn extract_pending_approvals(events: &[AgentEventItem]) -> Vec<PendingApproval> {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(EventsCacheKey, Vec<PendingApproval>)>> =
            const { std::cell::RefCell::new(None) };
    }
    if let Some(key) = events_cache_key(events) {
        if let Some(hit) = CACHE.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
        }) {
            return hit;
        }
        let val = extract_pending_approvals_uncached(events);
        CACHE.with(|c| *c.borrow_mut() = Some((key, val.clone())));
        return val;
    }
    extract_pending_approvals_uncached(events)
}

fn extract_pending_approvals_uncached(events: &[AgentEventItem]) -> Vec<PendingApproval> {
    let decided: std::collections::HashSet<&str> = events
        .iter()
        .filter(|e| e.event_type == "approval/decision")
        .filter_map(|e| e.data["call_id"].as_str())
        .collect();

    events
        .iter()
        .filter(|e| e.event_type == "approval/request")
        .filter_map(|e| {
            let call_id = e.data["call_id"].as_str()?.to_owned();
            if decided.contains(call_id.as_str()) {
                return None;
            }
            let tool = e.data["tool"].as_str().unwrap_or("tool").to_owned();
            let raw_args = e.data["arguments"].as_str().unwrap_or("");
            let parsed_args = serde_json::from_str::<Value>(raw_args)
                .ok()
                .or_else(|| e.data["full_arguments"].is_object().then(|| e.data["full_arguments"].clone()))
                .unwrap_or(Value::Null);
            let summary = parsed_args["cmd"]
                .as_str()
                .or_else(|| parsed_args["command"].as_str())
                .or_else(|| parsed_args["program"].as_str())
                .or_else(|| parsed_args["path"].as_str())
                .or_else(|| parsed_args["url"].as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| raw_args.chars().take(240).collect());
            let workdir = parsed_args["workdir"]
                .as_str()
                .or_else(|| parsed_args["cwd"].as_str())
                .or_else(|| parsed_args["workspace_root"].as_str())
                .unwrap_or("")
                .to_owned();
            let outside_paths = e.data["outside_paths"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            Some(PendingApproval {
                call_id,
                tool,
                summary,
                allow_project: e.data["project"].is_string(),
                once_only: e.data["once_only"].as_bool().unwrap_or(false),
                workdir,
                shell: e.data["shell"].as_str().unwrap_or("").to_owned(),
                unsandboxed: e.data["unsandboxed"].as_bool().unwrap_or(false),
                outside_paths,
                outside_write: e.data["outside_write"].as_bool().unwrap_or(false),
                review_reason: e.data["review_reason"].as_str().unwrap_or("").to_owned(),
            })
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct PlanStepItem {
    pub title: String,
    pub status: String,
    pub note: Option<String>,
    pub substeps: Vec<PlanStepItem>,
}

fn parse_plan_steps_array(arr: &[Value]) -> Vec<PlanStepItem> {
    let mut top: Vec<(String, PlanStepItem)> = Vec::new();
    let mut children: Vec<(String, PlanStepItem)> = Vec::new();

    for (idx, s) in arr.iter().enumerate() {
        let Some(title) = s["title"]
            .as_str()
            .or_else(|| s["step"].as_str())
            .or_else(|| s["label"].as_str())
            .map(str::trim)
            .filter(|t| !t.is_empty())
        else {
            continue;
        };
        let id = s["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("s{}", idx + 1));
        let status = s["status"].as_str().unwrap_or("pending").to_owned();
        let note = s["note"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned);
        let substeps = s["substeps"]
            .as_array()
            .or_else(|| s["children"].as_array())
            .or_else(|| s["items"].as_array())
            .map(|sub| parse_plan_steps_array(sub))
            .unwrap_or_default();
        let item = PlanStepItem {
            title: title.to_owned(),
            status,
            note,
            substeps,
        };
        if let Some(pid) = s["parent_id"]
            .as_str()
            .or_else(|| s["parentId"].as_str())
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            children.push((pid.to_owned(), item));
        } else {
            top.push((id, item));
        }
    }

    for (pid, child) in children {
        if let Some((_, parent)) = top.iter_mut().find(|(id, _)| id == &pid) {
            parent.substeps.push(child);
        } else {
            top.push((String::new(), child));
        }
    }

    top.into_iter().map(|(_, item)| item).collect()
}

pub fn extract_latest_plan(events: &[AgentEventItem]) -> Vec<PlanStepItem> {
    for ev in events.iter().rev() {
        if ev.event_type == "plan/updated" || ev.event_type == "task/plan" {
            let steps_arr = ev.data["steps"]
                .as_array()
                .or_else(|| ev.data["plan"]["steps"].as_array());
            if let Some(arr) = steps_arr {
                let items = parse_plan_steps_array(arr);
                if !items.is_empty() {
                    return items;
                }
            }
        }
    }
    Vec::new()
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct UserAttachmentInfo {
    pub name: String,
    pub attachment_id: String,
    pub is_image: bool,
    pub local_path: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct MemoryEntry {
    pub kind: String,
    pub id: i64,
    pub title: String,
    pub summary: String,
    pub details: String,
    pub time: i64,
}

fn parse_memories_value(raw: &Value) -> Vec<MemoryEntry> {
    let mut rows = Vec::new();
    if let Some(arr) = raw["work"].as_array() {
        for item in arr {
            let mut details = Vec::new();
            if let Some(ap) = item["applies_to"].as_str().filter(|s| !s.is_empty()) {
                details.push(format!("适用：{ap}"));
            }
            if let Some(rk) = item["risks"].as_str().filter(|s| !s.is_empty()) {
                details.push(format!("风险：{rk}"));
            }
            if let Some(files) = item["files"].as_array()
                && !files.is_empty()
            {
                let names: Vec<_> = files.iter().filter_map(|v| v.as_str()).collect();
                if !names.is_empty() {
                    details.push(format!("文件：{}", names.join("、")));
                }
            }
            rows.push(MemoryEntry {
                kind: "work".into(),
                id: item["id"].as_i64().unwrap_or(0),
                title: if item["kind"].as_str() == Some("observer") {
                    "复盘经验".into()
                } else {
                    "工作记录".into()
                },
                summary: item["summary"].as_str().unwrap_or("").to_owned(),
                details: details.join(" · "),
                time: item["time"].as_i64().unwrap_or(0),
            });
        }
    }
    if let Some(arr) = raw["architecture"].as_array() {
        for item in arr {
            let mut details = Vec::new();
            if let Some(bd) = item["boundaries"].as_str().filter(|s| !s.is_empty()) {
                details.push(format!("边界：{bd}"));
            }
            if let Some(rk) = item["risks"].as_str().filter(|s| !s.is_empty()) {
                details.push(format!("风险：{rk}"));
            }
            rows.push(MemoryEntry {
                kind: "architecture".into(),
                id: item["id"].as_i64().unwrap_or(0),
                title: format!("架构 · {}", item["area"].as_str().unwrap_or("")),
                summary: item["summary"].as_str().unwrap_or("").to_owned(),
                details: details.join(" · "),
                time: item["time"].as_i64().unwrap_or(0),
            });
        }
    }
    rows.sort_by(|a, b| b.time.cmp(&a.time));
    rows
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct HistoryMessageItem {
    pub task_id: String,
    pub task_title: String,
    pub role: String,
    pub seq: i64,
    pub text: String,
    pub time: i64,
}

#[derive(Clone, Debug, Default)]
pub struct HistoryCalendarData {
    pub month: String,
    pub months: Vec<String>,
    pub days: Vec<(String, usize)>,
}

#[derive(Clone, Debug)]
pub struct CalendarCell {
    pub date: String,
    pub day: u32,
    pub count: usize,
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Sakamoto's algorithm: returns 0 = Monday .. 6 = Sunday (matching `ChatHistoryModal.tsx`).
fn monday_first_weekday(year: i32, month: u32, day: u32) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let m = (month.clamp(1, 12) - 1) as usize;
    let sun0 = (y + y / 4 - y / 100 + y / 400 + T[m] + day as i32).rem_euclid(7) as usize;
    (sun0 + 6) % 7
}

pub fn shift_calendar_month(month_str: &str, delta: i32) -> String {
    let mut parts = month_str.split('-');
    let year = parts
        .next()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(2026);
    let month = parts
        .next()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(11);
    let total = year * 12 + (month - 1) + delta;
    let ny = total.div_euclid(12);
    let nm = total.rem_euclid(12) + 1;
    format!("{ny:04}-{nm:02}")
}

pub fn build_calendar_month_cells(
    month_str: &str,
    days: &[(String, usize)],
) -> Vec<CalendarCell> {
    let mut parts = month_str.split('-');
    let Some(year) = parts.next().and_then(|s| s.parse::<i32>().ok()) else {
        return Vec::new();
    };
    let Some(month) = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&m| (1..=12).contains(&m))
    else {
        return Vec::new();
    };
    let counts: std::collections::HashMap<&str, usize> =
        days.iter().map(|(d, c)| (d.as_str(), *c)).collect();
    let lead = monday_first_weekday(year, month, 1);
    let total = days_in_month(year, month);
    let mut cells = Vec::with_capacity(lead + total as usize);
    for _ in 0..lead {
        cells.push(CalendarCell {
            date: String::new(),
            day: 0,
            count: 0,
        });
    }
    for d in 1..=total {
        let date = format!("{year:04}-{month:02}-{d:02}");
        let count = counts.get(date.as_str()).copied().unwrap_or(0);
        cells.push(CalendarCell {
            date,
            day: d,
            count,
        });
    }
    cells
}

/// Case-insensitive UTF-8 safe byte ranges matching `needle` inside `haystack`.
pub fn find_highlight_ranges(haystack: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    let terms: Vec<String> = needle
        .split_whitespace()
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if terms.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    let chars: Vec<(usize, char)> = haystack.char_indices().collect();
    let lower_chars: Vec<char> = chars
        .iter()
        .map(|(_, c)| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for term in &terms {
        let t_chars: Vec<char> = term.chars().collect();
        if t_chars.is_empty() || t_chars.len() > lower_chars.len() {
            continue;
        }
        let mut i = 0;
        while i + t_chars.len() <= lower_chars.len() {
            if lower_chars[i..i + t_chars.len()] == t_chars[..] {
                let start = chars[i].0;
                let end = if i + t_chars.len() < chars.len() {
                    chars[i + t_chars.len()].0
                } else {
                    haystack.len()
                };
                ranges.push(start..end);
                i += t_chars.len();
            } else {
                i += 1;
            }
        }
    }
    ranges.sort_by_key(|r| (r.start, r.end));
    // Merge overlapping/adjacent ranges so StyledText highlights stay strictly non-overlapping & sorted
    let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
        } else {
            merged.push(r);
        }
    }
    merged
}

#[derive(Clone, Debug, Default)]
pub struct OfficeRecentDoc {
    pub path: String,
    pub name: String,
    pub slot_id: String,
    pub file_url: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct SshServerItem {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_type: String,
    pub env_tier: String,
    #[serde(default)]
    pub require_approval: bool,
    #[serde(default)]
    pub key_path: Option<String>,
    #[serde(default)]
    pub default_dir: Option<String>,
    #[serde(default)]
    pub host_key_fingerprint: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SshUsageItem {
    pub action: String,
    pub summary: String,
    pub remote_path: Option<String>,
    pub task_id: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, Default)]
pub struct SshAiStreamItem {
    pub task_id: String,
    pub server_id: String,
    pub touched: u64,
    pub buffered_bytes: usize,
}

#[derive(Clone, Debug, Default)]
pub struct SshSftpEntry {
    pub name: String,
    pub kind: String,
    pub size: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct BlueprintPlaybookSummary {
    pub id: String,
    pub title: String,
    pub trigger: String,
    pub summary: String,
    pub anchor_count: usize,
    pub pinned: bool,
    pub steps_count: usize,
    pub steps: Vec<String>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct BlueprintInboxItem {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub trigger: String,
    pub status: String,
    pub summary: String,
    pub anchor_files: Vec<String>,
    pub source_task_id: Option<String>,
    pub source_task_title: String,
    pub created_at: String,
    pub merged_playbook_id: Option<String>,
    pub environment: Vec<String>,
    pub pitfalls: Vec<String>,
    pub verify_commands: Vec<String>,
    pub modules_count: usize,
    pub relations_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct BlueprintStateSummary {
    pub graphs: Vec<(String, String)>,
    pub drifted_playbooks: usize,
    pub drifted_ports: usize,
    pub playbooks: Vec<BlueprintPlaybookSummary>,
    pub inbox: Vec<BlueprintInboxItem>,
}

/// Topological layered auto-layout for Blueprint Knowledge Graph nodes.
pub fn auto_layout_blueprint_nodes(
    nodes: &[KgNode],
    edges: &[KgEdge],
) -> std::collections::HashMap<String, (f32, f32)> {
    use std::collections::{HashMap, VecDeque};
    let mut name_to_id: HashMap<String, String> = HashMap::new();
    for n in nodes {
        name_to_id.insert(n.id.clone(), n.id.clone());
        name_to_id.insert(format!("{}.{}", n.namespace, n.name), n.id.clone());
        name_to_id.insert(n.name.clone(), n.id.clone());
    }
    let mut indeg: HashMap<String, usize> = nodes.iter().map(|n| (n.id.clone(), 0)).collect();
    let mut adj: HashMap<String, Vec<String>> = HashMap::new();
    for e in edges {
        let src_s = e.source_entity.rsplit('.').next().unwrap_or(&e.source_entity);
        let dst_s = e.target_entity.rsplit('.').next().unwrap_or(&e.target_entity);
        let src = name_to_id
            .get(&e.source_entity)
            .or_else(|| name_to_id.get(src_s))
            .cloned();
        let dst = name_to_id
            .get(&e.target_entity)
            .or_else(|| name_to_id.get(dst_s))
            .cloned();
        if let (Some(u), Some(v)) = (src, dst)
            && u != v
        {
            adj.entry(u).or_default().push(v.clone());
            *indeg.entry(v).or_insert(0) += 1;
        }
    }
    let mut layer: HashMap<String, usize> = HashMap::new();
    let mut q: VecDeque<String> = VecDeque::new();
    for n in nodes {
        if indeg.get(&n.id).copied().unwrap_or(0) == 0 {
            layer.insert(n.id.clone(), 0);
            q.push_back(n.id.clone());
        }
    }
    while let Some(u) = q.pop_front() {
        let lu = layer.get(&u).copied().unwrap_or(0);
        if let Some(nexts) = adj.get(&u) {
            for v in nexts {
                let lv = layer.entry(v.clone()).or_insert(0);
                if lu + 1 > *lv {
                    *lv = lu + 1;
                }
                if let Some(d) = indeg.get_mut(v) {
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        q.push_back(v.clone());
                    }
                }
            }
        }
    }
    let mut buckets: std::collections::BTreeMap<usize, Vec<String>> = std::collections::BTreeMap::new();
    for n in nodes {
        let l = layer.get(&n.id).copied().unwrap_or(0);
        buckets.entry(l).or_default().push(n.id.clone());
    }
    let mut out = HashMap::new();
    let card_w = 270.0_f32;
    let card_h = 128.0_f32;
    let gap_x = 52.0_f32;
    let gap_y = 56.0_f32;
    for (row, ids) in buckets {
        for (col, id) in ids.into_iter().enumerate() {
            out.insert(
                id,
                (
                    28.0 + (col as f32) * (card_w + gap_x),
                    28.0 + (row as f32) * (card_h + gap_y),
                ),
            );
        }
    }
    out
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct WorkflowDraftItem {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub source_task: String,
    pub chat_task: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct WorkflowDraftFile {
    pub path: String,
    pub status: String,
    pub original: Option<String>,
    pub current: String,
}

#[derive(Clone, Debug, Default)]
pub struct RequestContextMeta {
    pub id: i64,
    pub model: String,
    pub message_count: usize,
    pub estimated_tokens: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ShellEnvStatus {
    pub available: bool,
    pub os: String,
    pub executable: String,
    pub version: String,
    pub error: String,
}

#[derive(Clone, Debug, Default)]
pub struct ShellInstallState {
    pub running: bool,
    pub status: String,
    pub progress: u8,
    pub message: String,
    pub command: String,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
}

pub fn parse_shell_install_state(raw: &Value) -> ShellInstallState {
    let status = raw["status"]
        .as_str()
        .or_else(|| raw["state"].as_str())
        .unwrap_or("idle")
        .to_owned();
    let running = raw["running"].as_bool().unwrap_or_else(|| {
        matches!(
            status.as_str(),
            "running" | "downloading" | "installing" | "pending" | "starting" | "cancelling"
        )
    });
    let command = raw["command"].as_str().unwrap_or("").to_owned();
    let stdout = raw["stdout"].as_str().unwrap_or("").to_owned();
    let stderr = raw["stderr"].as_str().unwrap_or("").to_owned();
    let exit_code = raw["exit_code"].as_i64().map(|v| v as i32);
    let error = raw["error"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned);
    let progress = raw["progress"]
        .as_u64()
        .or_else(|| raw["percent"].as_u64())
        .unwrap_or(match status.as_str() {
            "done" | "completed" | "installed" | "succeeded" | "ok" => 100,
            "running" | "downloading" | "installing" | "starting" | "cancelling" => 50,
            _ => 0,
        })
        .min(100) as u8;
    let last_log_line = stderr
        .lines()
        .rev()
        .chain(stdout.lines().rev())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let message = raw["message"]
        .as_str()
        .or_else(|| raw["step"].as_str())
        .or(error.as_deref())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(if !last_log_line.is_empty() {
            last_log_line
        } else {
            command.as_str()
        })
        .to_owned();
    ShellInstallState {
        running,
        status,
        progress,
        message,
        command,
        stdout,
        stderr,
        exit_code,
        error,
    }
}

fn parse_shell_status(raw: &Value) -> ShellEnvStatus {
    ShellEnvStatus {
        available: raw["available"].as_bool().unwrap_or(false),
        os: raw["platform"]["os"].as_str().unwrap_or("").to_owned(),
        executable: raw["executable"].as_str().unwrap_or("").to_owned(),
        version: raw["version"].as_str().unwrap_or("").to_owned(),
        error: raw["error"].as_str().unwrap_or("").to_owned(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct DailyReportProjectOption {
    pub id: Option<i64>,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct DailyReportHistoryRow {
    pub id: String,
    pub report_date: String,
    pub projects: Vec<(Option<i64>, String, String)>,
    pub problems: String,
    pub remark: String,
    pub overtime_hours: u32,
    pub leave_hours: u32,
    pub reimbursement: f64,
    pub reimbursement_reason: String,
    pub summary: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct DailyReportSnapshot {
    pub logged_in: bool,
    pub nick_name: String,
    pub base_url: String,
    pub draft_date: String,
    pub draft_project: String,
    pub draft_work: String,
    pub draft_problems: String,
    pub draft_remark: String,
    pub draft_reimbursement: f64,
    pub draft_reimbursement_reason: String,
    pub draft_action: String,
    pub draft_report_id: Option<String>,
    pub overtime_hours: u32,
    pub leave_hours: u32,
    pub sessions_count: usize,
    pub files_count: usize,
    pub commits_count: usize,
    pub today_items: Vec<String>,
    pub history_rows: Vec<(String, String)>,
    pub reports: Vec<DailyReportHistoryRow>,
    pub projects_catalog: Vec<DailyReportProjectOption>,
    pub guide_content: String,
    pub guide_path: String,
}

pub fn format_structured_work_item(task: &str, done: &str, progress_pct: u8) -> String {
    let pct = progress_pct.min(100);
    format!(
        "1. 具体任务或功能：{}\n2. 今日完成工作：{}\n3. 进度：{}%",
        task.trim(),
        done.trim(),
        pct
    )
}

/// Unified file-click classification matching React `filePreview.ts`:
/// - Images -> display inline image / lightbox (raster or SVG)
/// - Office / PDF / SQLite -> launch matching Studio plugin
/// - Code / Text / Markdown -> open editable code editor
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
        use std::os::windows::process::CommandExt;
        let out_png_escaped = strip_verbatim_prefix(&temp_png.to_string_lossy()).replace('\'', "''");
        let ps_script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             if ([System.Windows.Forms.Clipboard]::ContainsFileDropList()) {{ \
                 [System.Windows.Forms.Clipboard]::GetFileDropList() | ForEach-Object {{ Write-Output $_ }} \
             }} elseif ([System.Windows.Forms.Clipboard]::ContainsImage()) {{ \
                 $img = [System.Windows.Forms.Clipboard]::GetImage(); \
                 if ($null -ne $img) {{ \
                     $img.Save('{out_png_escaped}', [System.Drawing.Imaging.ImageFormat]::Png); \
                     Write-Output '{out_png_escaped}' \
                 }} \
             }}"
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", &ps_script])
            .creation_flags(0x08000000)
            .output();
        if let Ok(out) = output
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
        use std::os::windows::process::CommandExt;
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-STA",
                "-Command",
                "Get-Clipboard -Raw",
            ])
            .creation_flags(0x08000000)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .filter(|s| !s.is_empty())
    }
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

fn preview_catalog_entry(depth: usize, name: &str, directory: bool) -> bool {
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

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct HistoryMediaItem {
    pub task_id: String,
    pub seq: i64,
    pub name: String,
    pub url: String,
    pub thumb_url: String,
    pub path: Option<String>,
    pub source: String,
    pub added: Option<usize>,
    pub deleted: Option<usize>,
    pub bytes: u64,
    pub local_thumb_path: Option<PathBuf>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct ProviderEntry {
    pub id: String,
    pub display_name: String,
    pub url: String,
    pub api_type: String,
    pub models: Vec<String>,
    pub has_api_key: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct FullSettingsData {
    pub revision: String,
    pub providers: Vec<ProviderEntry>,
    pub orchestrator_provider: String,
    pub orchestrator_model: String,
    pub reasoning_effort: String,
    pub fast_mode: bool,
    pub bash_path: String,
    pub pwsh_path: String,
    pub web_search_provider: String,
    pub visual_provider: String,
    pub visual_model: String,
    pub delegate_provider: String,
    pub delegate_model: String,
    pub raw: Value,
}

fn parse_full_settings(raw: Value) -> FullSettingsData {
    let providers = raw["providers"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|p| ProviderEntry {
                    id: p["id"].as_str().unwrap_or("").to_owned(),
                    display_name: p["display_name"]
                        .as_str()
                        .or_else(|| p["name"].as_str())
                        .or_else(|| p["id"].as_str())
                        .unwrap_or("")
                        .to_owned(),
                    url: p["url"].as_str().unwrap_or("").to_owned(),
                    api_type: p["api_type"].as_str().unwrap_or("openai_compatible").to_owned(),
                    models: p["models"]
                        .as_array()
                        .map(|ms| {
                            ms.iter()
                                .filter_map(|v| {
                                    v.as_str()
                                        .or_else(|| v["id"].as_str())
                                        .map(str::to_owned)
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    has_api_key: p["has_api_key"].as_bool().unwrap_or(false)
                        || p["api_key_set"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    FullSettingsData {
        revision: raw["revision"].as_str().unwrap_or("").to_owned(),
        providers,
        orchestrator_provider: raw["orchestrator_provider"].as_str().unwrap_or("").to_owned(),
        orchestrator_model: raw["orchestrator_model"].as_str().unwrap_or("").to_owned(),
        reasoning_effort: raw["reasoning_effort"].as_str().unwrap_or("").to_owned(),
        fast_mode: raw["fast_mode"].as_bool().unwrap_or(false),
        bash_path: raw["bash_path"].as_str().unwrap_or("").to_owned(),
        pwsh_path: raw["pwsh_path"].as_str().unwrap_or("").to_owned(),
        web_search_provider: raw["web_search_provider"].as_str().unwrap_or("").to_owned(),
        visual_provider: raw["visual_tool"]["provider"].as_str().unwrap_or("").to_owned(),
        visual_model: raw["visual_tool"]["model"].as_str().unwrap_or("").to_owned(),
        delegate_provider: raw["delegate_agent"]["provider"].as_str().unwrap_or("").to_owned(),
        delegate_model: raw["delegate_agent"]["model"].as_str().unwrap_or("").to_owned(),
        raw,
    }
}

#[derive(Clone, Debug)]
pub struct VisualEvidenceItem {
    pub task_id: String,
    pub artifact_id: String,
    pub tool: String,
    pub call_id: Option<String>,
}

/// 1:1 port of `visualEvidenceOf` from `frontend/src/visual.ts`.
pub fn extract_visual_evidence(events: &[AgentEventItem], default_task_id: &str) -> Vec<VisualEvidenceItem> {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(EventsCacheKey, String, Vec<VisualEvidenceItem>)>> =
            const { std::cell::RefCell::new(None) };
    }
    if let Some(key) = events_cache_key(events) {
        if let Some(hit) = CACHE.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|(k, tid, _)| *k == key && tid == default_task_id)
                .map(|(_, _, v)| v.clone())
        }) {
            return hit;
        }
        let val = extract_visual_evidence_uncached(events, default_task_id);
        CACHE.with(|c| *c.borrow_mut() = Some((key, default_task_id.to_owned(), val.clone())));
        return val;
    }
    extract_visual_evidence_uncached(events, default_task_id)
}

fn extract_visual_evidence_uncached(events: &[AgentEventItem], default_task_id: &str) -> Vec<VisualEvidenceItem> {
    let mut names_by_call: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for ev in events {
        if ev.event_type == "tool/call"
            && let Some(cid) = ev.data["callId"].as_str().or_else(|| ev.data["call_id"].as_str())
        {
            names_by_call.insert(cid, ev.data["name"].as_str().unwrap_or("tool"));
        }
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push_val = |v: &Value, tool: &str, call_id: Option<&str>| {
        if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            let key = format!("{default_task_id}/{s}");
            if !default_task_id.is_empty() && seen.insert(key) {
                out.push(VisualEvidenceItem {
                    task_id: default_task_id.to_owned(),
                    artifact_id: s.to_owned(),
                    tool: tool.to_owned(),
                    call_id: call_id.filter(|c| !c.is_empty()).map(str::to_owned),
                });
            }
        } else if let Some(obj) = v.as_object() {
            let aid = obj
                .get("artifact_id")
                .or_else(|| obj.get("id"))
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(id) = aid {
                let owner = obj
                    .get("task_id")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(default_task_id);
                let key = format!("{owner}/{id}");
                if !owner.is_empty() && seen.insert(key) {
                    out.push(VisualEvidenceItem {
                        task_id: owner.to_owned(),
                        artifact_id: id.to_owned(),
                        tool: tool.to_owned(),
                        call_id: call_id.filter(|c| !c.is_empty()).map(str::to_owned),
                    });
                }
            }
        }
    };
    for ev in events {
        if ev.event_type != "tool/result" {
            continue;
        }
        let cid = ev.data["callId"]
            .as_str()
            .or_else(|| ev.data["call_id"].as_str())
            .unwrap_or("");
        let tool = names_by_call.get(cid).copied().unwrap_or("visual");
        let raw_text = ev.data["content"]
            .as_str()
            .or_else(|| ev.data["output"].as_str())
            .or_else(|| ev.data["result"].as_str())
            .unwrap_or("");
        let parsed = serde_json::from_str::<Value>(raw_text)
            .ok()
            .or_else(|| ev.data["result"].is_object().then(|| ev.data["result"].clone()));
        if let Some(payload) = parsed {
            if let Some(v) = payload.get("visual_artifact") {
                push_val(v, tool, Some(cid));
            }
            if let Some(v) = payload.get("image_artifact_id") {
                push_val(v, tool, Some(cid));
            }
            if let Some(arr) = payload.get("artifact_ids").and_then(|x| x.as_array()) {
                for item in arr {
                    push_val(item, tool, Some(cid));
                }
            }
        }
    }
    out
}

impl UserAttachmentInfo {
    pub fn download_url(&self, task: &str) -> Option<String> {
        let id = self.attachment_id.as_str();
        if task.is_empty() || id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_')) {
            return None;
        }
        Some(format!("/agent/tasks/{}/attachments/{}", urlencoding::encode(task), urlencoding::encode(id)))
    }
}

/// Old desktop builds appended a final line of absolute `@` paths instead of uploading.
/// Keep ordinary @ mentions and unresolved references as text.
pub fn split_legacy_user_attachments(body: String) -> (String, Vec<UserAttachmentInfo>) {
    let (text, tail) = body.trim_end().rsplit_once('\n').unwrap_or(("", body.trim_end()));
    let Some(tail) = tail.strip_prefix('@') else { return (body, Vec::new()); };
    let mut attachments = Vec::new();
    for path in tail.split(" @") {
        let normalized = strip_verbatim_prefix(path);
        if !Path::new(&normalized).is_absolute() || !Path::new(&normalized).is_file() {
            return (body, Vec::new());
        }
        attachments.push(UserAttachmentInfo {
            name: workspace_basename(&normalized),
            is_image: is_image_path(&normalized),
            attachment_id: String::new(),
            local_path: Some(PathBuf::from(normalized)),
        });
    }
    (text.to_owned(), attachments)
}

pub fn extract_user_attachments(ev: &AgentEventItem) -> Vec<UserAttachmentInfo> {
    let mut out = Vec::new();
    let Some(parts) = ev.data["message"]["content"].as_array() else {
        return out;
    };
    for part in parts {
        let ptype = part["type"].as_str().unwrap_or("");
        if ptype == "image" || ptype == "file" {
            let att = &part["attachment"];
            let name = att["name"]
                .as_str()
                .or_else(|| part["name"].as_str())
                .unwrap_or("附件")
                .to_owned();
            let attachment_id = att["attachmentId"]
                .as_str()
                .or_else(|| att["attachment_id"].as_str())
                .unwrap_or("")
                .to_owned();
            out.push(UserAttachmentInfo {
                is_image: ptype == "image" || is_image_path(&name),
                name,
                attachment_id,
                local_path: None,
            });
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct NoteProposalItem {
    pub call_id: String,
    pub note: String,
    pub reason: String,
}

pub fn extract_note_proposals(events: &[AgentEventItem]) -> Vec<NoteProposalItem> {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(EventsCacheKey, Vec<NoteProposalItem>)>> =
            const { std::cell::RefCell::new(None) };
    }
    if let Some(key) = events_cache_key(events) {
        if let Some(hit) = CACHE.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
        }) {
            return hit;
        }
        let val = extract_note_proposals_uncached(events);
        CACHE.with(|c| *c.borrow_mut() = Some((key, val.clone())));
        return val;
    }
    extract_note_proposals_uncached(events)
}

fn extract_note_proposals_uncached(events: &[AgentEventItem]) -> Vec<NoteProposalItem> {
    let mut out = Vec::new();
    for ev in events {
        if ev.event_type != "tool/call" {
            continue;
        }
        if ev.data["name"].as_str() != Some("propose_project_note") {
            continue;
        }
        let call_id = ev.data["callId"]
            .as_str()
            .or_else(|| ev.data["call_id"].as_str())
            .unwrap_or("")
            .to_owned();
        if call_id.is_empty() {
            continue;
        }
        let parsed = if let Some(s) = ev.data["arguments"].as_str() {
            serde_json::from_str::<Value>(s).ok()
        } else if ev.data["arguments"].is_object() {
            Some(ev.data["arguments"].clone())
        } else {
            None
        };
        if let Some(v) = parsed
            && let Some(note) = v["note"].as_str().map(str::trim).filter(|s| !s.is_empty())
        {
            out.push(NoteProposalItem {
                call_id,
                note: note.to_owned(),
                reason: v["reason"].as_str().unwrap_or("").to_owned(),
            });
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ContextUsageSummary {
    pub used: u64,
    pub budget: u64,
    pub percent: u8,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_hit_rate: Option<u8>,
    pub cost_cny: f64,
    pub cost_usd: f64,
    pub latest_cost: Option<(&'static str, f64)>,
    pub turns_counted: usize,
}

pub fn format_usage_cost(currency: &str, amount: f64) -> String {
    let symbol = if currency.eq_ignore_ascii_case("CNY") {
        "¥"
    } else {
        "$"
    };
    if amount < 0.1 {
        format!("{symbol}{amount:.4}")
    } else {
        format!("{symbol}{amount:.2}")
    }
}

impl ContextUsageSummary {
    pub fn formatted_session_cost(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.cost_cny > 0.0 {
            parts.push(format_usage_cost("CNY", self.cost_cny));
        }
        if self.cost_usd > 0.0 {
            parts.push(format_usage_cost("USD", self.cost_usd));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" / "))
        }
    }

    pub fn formatted_latest_cost(&self) -> Option<String> {
        self.latest_cost
            .as_ref()
            .filter(|(_, amt)| *amt > 0.0)
            .map(|(cur, amt)| format_usage_cost(cur, *amt))
    }
}

pub fn extract_context_usage(events: &[AgentEventItem]) -> Option<ContextUsageSummary> {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(EventsCacheKey, Option<ContextUsageSummary>)>> =
            const { std::cell::RefCell::new(None) };
    }
    if let Some(key) = events_cache_key(events) {
        if let Some(hit) = CACHE.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
        }) {
            return hit;
        }
        let val = extract_context_usage_uncached(events);
        CACHE.with(|c| *c.borrow_mut() = Some((key, val.clone())));
        return val;
    }
    extract_context_usage_uncached(events)
}

fn extract_context_usage_uncached(events: &[AgentEventItem]) -> Option<ContextUsageSummary> {
    let mut actual: Option<(u64, u64)> = None;
    let mut estimate: Option<(u64, u64)> = None;
    let mut input_tokens = 0u64;
    let mut output_tokens = 0u64;
    let mut cache_read_tokens = 0u64;
    let mut cache_write_tokens = 0u64;
    let mut cost_cny = 0.0_f64;
    let mut cost_usd = 0.0_f64;
    let mut latest_cost: Option<(&'static str, f64)> = None;
    let mut turns_counted = 0usize;

    for ev in events {
        match ev.event_type.as_str() {
            "context/usage" => {
                let actor_ok =
                    ev.data["actor"].is_null() || ev.data["actor"].as_str() == Some("agent");
                let used = ev.data["estimated_input_tokens"]
                    .as_u64()
                    .or_else(|| ev.data["input_tokens"].as_u64());
                let budget = ev.data["input_budget"]
                    .as_u64()
                    .or_else(|| ev.data["context_window"].as_u64());
                if actor_ok
                    && let (Some(u), Some(b)) = (used, budget)
                    && b > 0
                {
                    if ev.data["source"].as_str() == Some("provider_usage") {
                        actual = Some((u, b));
                    } else {
                        estimate = Some((u, b));
                    }
                }
                if let Some(u) = ev.data.get("usage").filter(|v| v.is_object()) {
                    input_tokens += u["input_tokens"]
                        .as_u64()
                        .or_else(|| u["prompt_tokens"].as_u64())
                        .unwrap_or(0);
                    output_tokens += u["output_tokens"]
                        .as_u64()
                        .or_else(|| u["completion_tokens"].as_u64())
                        .unwrap_or(0);
                    cache_read_tokens += u["cache_read_input_tokens"]
                        .as_u64()
                        .or_else(|| u["cached_tokens"].as_u64())
                        .or_else(|| u["cache_read_tokens"].as_u64())
                        .unwrap_or(0);
                    cache_write_tokens += u["cache_creation_input_tokens"]
                        .as_u64()
                        .or_else(|| u["cache_write_tokens"].as_u64())
                        .unwrap_or(0);
                } else if ev.data["source"].as_str() == Some("provider_usage") {
                    input_tokens += ev.data["input_tokens"]
                        .as_u64()
                        .or_else(|| ev.data["uncached_input_tokens"].as_u64())
                        .unwrap_or(0);
                    output_tokens += ev.data["output_tokens"].as_u64().unwrap_or(0);
                    cache_read_tokens += ev.data["cache_read_tokens"]
                        .as_u64()
                        .or_else(|| ev.data["cached_tokens"].as_u64())
                        .unwrap_or(0);
                    cache_write_tokens += ev.data["cache_write_tokens"].as_u64().unwrap_or(0);
                }
                // Match React `contextUsage.ts`: prefer `cost_currency` + `cost_amount`, with legacy `cost_usd` fallback.
                if let (Some(cur), Some(amt)) = (
                    ev.data["cost_currency"].as_str(),
                    ev.data["cost_amount"]
                        .as_f64()
                        .filter(|v| v.is_finite() && *v >= 0.0),
                ) {
                    if cur.eq_ignore_ascii_case("CNY") {
                        cost_cny += amt;
                        latest_cost = Some(("CNY", amt));
                    } else if cur.eq_ignore_ascii_case("USD") {
                        cost_usd += amt;
                        latest_cost = Some(("USD", amt));
                    }
                } else if let Some(c) = ev.data["cost_usd"]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                {
                    cost_usd += c;
                    latest_cost = Some(("USD", c));
                }
            }
            "turn/end" => {
                turns_counted += 1;
                if let Some(u) = ev.data.get("usage").filter(|v| v.is_object()) {
                    if input_tokens == 0 {
                        input_tokens += u["input_tokens"]
                            .as_u64()
                            .or_else(|| u["prompt_tokens"].as_u64())
                            .unwrap_or(0);
                        output_tokens += u["output_tokens"]
                            .as_u64()
                            .or_else(|| u["completion_tokens"].as_u64())
                            .unwrap_or(0);
                        cache_read_tokens += u["cache_read_input_tokens"]
                            .as_u64()
                            .or_else(|| u["cached_tokens"].as_u64())
                            .unwrap_or(0);
                    }
                    if let Some(c) = u["cost_usd"]
                        .as_f64()
                        .filter(|v| v.is_finite() && *v >= 0.0)
                    {
                        cost_usd += c;
                        latest_cost = Some(("USD", c));
                    }
                }
                if let (Some(cur), Some(amt)) = (
                    ev.data["cost_currency"].as_str(),
                    ev.data["cost_amount"]
                        .as_f64()
                        .filter(|v| v.is_finite() && *v >= 0.0),
                ) {
                    if cur.eq_ignore_ascii_case("CNY") {
                        cost_cny += amt;
                        latest_cost = Some(("CNY", amt));
                    } else if cur.eq_ignore_ascii_case("USD") {
                        cost_usd += amt;
                        latest_cost = Some(("USD", amt));
                    }
                } else if let Some(c) = ev.data["cost_usd"]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                {
                    cost_usd += c;
                    latest_cost = Some(("USD", c));
                }
            }
            _ => {}
        }
    }
    let (used, budget) = actual.or(estimate)?;
    let pct = ((used.saturating_mul(100)) / budget).min(100) as u8;
    let total_in = input_tokens.max(used) + cache_read_tokens;
    let cache_hit_rate = if cache_read_tokens > 0 && total_in > 0 {
        Some(((cache_read_tokens.saturating_mul(100)) / total_in).min(100) as u8)
    } else {
        None
    };
    Some(ContextUsageSummary {
        used,
        budget,
        percent: pct,
        input_tokens: if input_tokens > 0 { input_tokens } else { used },
        output_tokens,
        cache_read_tokens,
        cache_write_tokens,
        cache_hit_rate,
        cost_cny,
        cost_usd,
        latest_cost,
        turns_counted,
    })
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
fn myers_line_edits(old: &[&str], new: &[&str], max_d: usize) -> Option<Vec<DiffLineKind>> {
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

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ObserverStateResponse {
    pub config: ObserverConfig,
    pub link: ObserverLink,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_line_edits_handles_unchanged_replace_insert_delete() {
        assert!(compute_line_edits("a\nb\n", "a\r\nb\r\n").is_empty());

        let replace = compute_line_edits("a\nb\nc", "a\nB\nc");
        assert_eq!(replace.len(), 1);
        assert_eq!(replace[0].start_line, 1);
        assert_eq!(replace[0].end_line, 2);
        assert_eq!(replace[0].lines, vec!["B".to_owned()]);

        let insert = compute_line_edits("a\nc", "a\nb1\nb2\nc");
        assert_eq!(insert[0].start_line, 1);
        assert_eq!(insert[0].end_line, 1);
        assert_eq!(insert[0].lines, vec!["b1".to_owned(), "b2".to_owned()]);

        let delete = compute_line_edits("a\nb\nc", "a\nc");
        assert_eq!(delete[0].start_line, 1);
        assert_eq!(delete[0].end_line, 2);
        assert!(delete[0].lines.is_empty());
    }

    #[test]
    fn resume_payload_does_not_override_saved_generation_but_first_send_includes_selection() {
        let resume = prompt_payload("follow up", None, vec![], None, "req-1");
        assert_eq!(resume, json!({"prompt":"follow up","requestId":"req-1"}));
        let pick = ChatGeneration {
            provider: "deepseek".into(), model: "deepseek-flash".into(), effort: String::new(), fast: false,
        };
        let initial = prompt_payload("first", Some("ask"), vec![], Some(&pick), "req-2");
        assert_eq!(initial, json!({"prompt":"first","requestId":"req-2","permission_mode":"ask",
            "provider":"deepseek","model":"deepseek-flash","reasoning_effort":"","fast_mode":false}));
    }

    #[test]
    fn workspace_name_is_cross_platform_for_windows_verbatim_and_posix() {
        let mk = |ws: Option<&str>| TaskItem {
            task_id: "t1".into(),
            permission_mode: None,
            title: None,
            prompt: "hello".into(),
            status: "completed".into(),
            model: "openai/gpt-6.2-sol".into(),
            provider_name: None,
            reasoning_effort: None,
            fast_mode: false,
            workspace: ws.map(str::to_owned),
            archived: false,
            pinned: false,
            kind: None,
            plugin_id: None,
            parent_task_id: None,
            awaiting_approval: false,
            created_at: 0,
            updated_at: 0,
        };
        assert_eq!(
            mk(Some(r"\\?\D:\enterpriseProject\codex-workspace-mcp\")).workspace_name(),
            "codex-workspace-mcp"
        );
        assert_eq!(
            mk(Some(r"C:\Users\dev\my-app")).workspace_name(),
            "my-app"
        );
        assert_eq!(
            mk(Some("/home/dev/project/")).workspace_name(),
            "project"
        );
        assert_eq!(mk(None).workspace_name(), "通用对话");
        assert_eq!(mk(None).short_model(), "gpt-6.2-sol");
    }

    #[test]
    fn agent_event_message_text_skips_reasoning_parts() {
        let ev = AgentEventItem {
            seq: 1,
            event_type: "assistant/message".into(),
            time: 0,
            data: json!({
                "message": {
                    "content": [
                        { "type": "reasoning", "text": "internal thought" },
                        { "type": "text", "text": "visible " },
                        { "type": "text", "text": "answer" }
                    ]
                }
            }),
        };
        assert_eq!(ev.message_text(), "visible answer");
    }

    #[test]
    fn sanitize_markdown_strips_backticks_inside_links() {
        let input = "- [`src/server/routes.rs`](file:///d:/a/routes.rs)：核心路由\n- `plain_code`";
        let output = sanitize_markdown_links(input);
        assert_eq!(
            output,
            "- [src/server/routes.rs](file:///d:/a/routes.rs)：核心路由\n- `plain_code`"
        );
        assert_eq!(format_duration_ms(45_000), "45s");
        assert_eq!(format_duration_ms(125_000), "2m 5s");
    }

    #[test]
    fn myers_keeps_distant_insertions_in_separate_hunks_of_a_large_file() {
        let old: Vec<_> = (1..=7200).map(|i| format!("original line {i}")).collect();
        let mut new = old.clone();
        new.splice(7197..7197, (1..=4).map(|i| format!("bottom insertion {i}")));
        new.splice(3..3, (1..=3).map(|i| format!("top insertion {i}")));
        let diff = compute_diff_render_lines(&old.join("\r\n"), &new.join("\n"));
        let hunks: Vec<_> = diff.iter().filter(|l| l.kind == DiffLineKind::HunkHeader).collect();
        assert_eq!(hunks.len(), 2);
        let added: Vec<_> = diff.iter().filter(|l| l.kind == DiffLineKind::Added).collect();
        assert_eq!(added.len(), 7);
        assert_eq!(added[0].new_no, Some(4));
        assert_eq!(added[6].new_no, Some(7204));
        assert!(!diff.iter().any(|l| l.kind == DiffLineKind::Deleted));
        assert_eq!(diff.len(), 2 + 7 + 12);
        assert!(!diff.iter().any(|l| l.text.contains('\r')));
    }

    #[test]
    fn myers_limit_uses_actual_edit_distance() {
        let old = ["old"; 1001];
        let new = ["new"; 1001];
        assert!(myers_line_edits(&old[..1000], &new[..1000], 2000).is_some());
        assert!(myers_line_edits(&old, &new, 2000).is_none());
        let diff = compute_diff_render_lines(&old.join("\n"), &new.join("\n"));
        // A single hunk covering both complete files has no synthetic header.
        assert_eq!(diff.len(), 2002);
        assert!(diff[..1001].iter().all(|l| l.kind == DiffLineKind::Deleted));
        assert!(diff[1001..].iter().all(|l| l.kind == DiffLineKind::Added));
    }

    #[test]
    fn compute_diff_render_lines_produces_context_del_add() {
        let lines = compute_diff_render_lines("a\nb\nc\nd", "a\nB\nc\nd");
        assert!(lines.iter().any(|l| l.kind == DiffLineKind::Deleted && l.text == "b"));
        assert!(lines.iter().any(|l| l.kind == DiffLineKind::Added && l.text == "B"));
        assert!(lines.iter().any(|l| l.kind == DiffLineKind::Context && l.text == "a"));
    }

    #[test]
    fn extract_pending_approvals_filters_decided_calls() {
        let events = vec![
            AgentEventItem {
                seq: 1,
                event_type: "approval/request".into(),
                time: 0,
                data: json!({
                    "call_id": "call-1",
                    "tool": "exec_command",
                    "arguments": "{\"cmd\":\"cargo test\",\"workdir\":\"D:/repo\"}",
                    "project": "D:/repo"
                }),
            },
            AgentEventItem {
                seq: 2,
                event_type: "approval/request".into(),
                time: 0,
                data: json!({
                    "call_id": "call-2",
                    "tool": "write_file",
                    "arguments": "{\"path\":\"src/main.rs\"}"
                }),
            },
            AgentEventItem {
                seq: 3,
                event_type: "approval/decision".into(),
                time: 0,
                data: json!({ "call_id": "call-1", "decision": "once" }),
            },
        ];
        let pending = extract_pending_approvals(&events);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].call_id, "call-2");
        assert_eq!(pending[0].tool, "write_file");
        assert_eq!(pending[0].summary, "src/main.rs");
    }

    #[test]
    fn extract_latest_plan_and_context_usage_work() {
        let events = vec![
            AgentEventItem {
                seq: 1,
                event_type: "plan/updated".into(),
                time: 0,
                data: json!({
                    "steps": [
                        { "title": "Inspect", "status": "completed" },
                        { "title": "Implement", "status": "in_progress" }
                    ]
                }),
            },
            AgentEventItem {
                seq: 2,
                event_type: "context/usage".into(),
                time: 0,
                data: json!({
                    "actor": "agent",
                    "source": "estimate",
                    "estimated_input_tokens": 20_000,
                    "input_budget": 100_000
                }),
            },
            AgentEventItem {
                seq: 3,
                event_type: "context/usage".into(),
                time: 0,
                data: json!({
                    "actor": "agent",
                    "source": "provider_usage",
                    "estimated_input_tokens": 45_000,
                    "input_budget": 100_000
                }),
            },
        ];
        let plan = extract_latest_plan(&events);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].title, "Inspect");
        assert_eq!(plan[1].status, "in_progress");

        let usage = extract_context_usage(&events).expect("usage");
        assert_eq!(usage.used, 45_000);
        assert_eq!(usage.budget, 100_000);
        assert_eq!(usage.percent, 45);
    }

    #[test]
    fn studio_catalog_url_and_preview_module_match_react() {
        let packages = vec![
            SkillPackageSummary {
                id: "markdown".into(),
                name: "markdown".into(),
                title: "Markdown Studio".into(),
                description: "MD editor".into(),
                enabled: true,
                origin: "external".into(),
                scope: Some(7),
                remote: false,
                mcp: false,
                tools: vec!["md_read".into()],
                pages: vec![
                    SkillPageInfo {
                        id: "editor".into(),
                        title: "Markdown 编辑器".into(),
                        renderer: "html".into(),
                        available: true,
                    },
                    SkillPageInfo {
                        id: "studio-iced".into(),
                        title: "Markdown 编辑器（原生）".into(),
                        renderer: "iced".into(),
                        available: true,
                    },
                ],
            },
            SkillPackageSummary {
                id: "db".into(),
                name: "db".into(),
                title: "DB Studio".into(),
                description: "SQLite / PG".into(),
                enabled: true,
                origin: "external".into(),
                scope: Some(7),
                remote: false,
                mcp: false,
                tools: vec!["db_query".into()],
                pages: vec![
                    SkillPageInfo {
                        id: "main".into(),
                        title: "DB Studio".into(),
                        renderer: "html".into(),
                        available: true,
                    },
                    SkillPageInfo {
                        id: "studio-iced".into(),
                        title: "DB Studio（原生）".into(),
                        renderer: "iced".into(),
                        available: false,
                    },
                ],
            },
        ];
        let catalog = build_studio_catalog(&packages);
        assert!(catalog.iter().any(|c| {
            c.slot_id == "markdown"
                && c.ready
                && c.page.as_deref() == Some("editor")
                && c.native_page.as_deref() == Some("studio-iced")
        }));
        assert!(catalog.iter().any(|c| {
            c.slot_id == "db"
                && c.ready
                && c.page.as_deref() == Some("main")
                && c.native_page.is_none()
        }));
        assert!(catalog.iter().any(|c| c.slot_id == "ppt" && !c.ready));

        let found = find_preview_module(r"docs\guide.md", &packages);
        assert_eq!(found, Some(("markdown".into(), "editor".into())));
        assert_eq!(find_preview_module("src/main.rs", &packages), None);

        let url = build_studio_url(
            "http://127.0.0.1:41234",
            "markdown",
            "editor",
            Some("edit"),
            Some("/agent/tasks/t1/workspace-file?path=README.md"),
            Some("README.md"),
            Some("light"),
        );
        assert!(url.starts_with("http://127.0.0.1:41234/agent/skill-packages/markdown/pages/editor/index?"));
        assert!(url.contains("mode=edit"));
        assert!(url.contains("theme=light"));
    }

    #[test]
    fn copied_file_chips_split_prose_and_keep_local_targets_only() {
        let win = r"[doc](file;file:///C:/Work/a%20b.md#L12-L15)";
        let verbatim = r"[doc](file;file:///%5C%5C%3F%5CD:%5CWork%5Cnotes.md)";
        let unix = "[doc](file;file:///home/dev/plan.md)";
        let remote = "[doc](file;file://remote/share/plan.md)";
        let escaped = "[doc](file;file:///home/dev/bad%00.md)";
        let fenced = format!("```md\n{unix}\n```");
        let source = format!("{win} 请核对\r\n{verbatim}\n{unix}\n{fenced}\n{remote}\n{escaped}");
        let (body, links) = split_copied_file_links(&source);
        assert_eq!(body, format!("请核对\r\n{fenced}\n{remote}\n{escaped}"));
        assert_eq!(links, [win, verbatim, unix]);
        assert_eq!(copied_file_link(win).unwrap().1, ParsedFileLink {
            path: "C:/Work/a b.md".into(), lines: Some((12, 15)),
        });
        assert_eq!(copied_file_link(verbatim).unwrap().1.path, "D:/Work/notes.md");
        assert_eq!(copied_file_link(unix).unwrap().1.path, "/home/dev/plan.md");
    }

    #[test]
    fn uploaded_attachments_use_scoped_urls_and_legacy_paths_stay_separate() {
        let ev = AgentEventItem { seq: 1, time: 0, event_type: "user/message".into(), data: json!({
            "message":{"content":[
                {"type":"text","text":"check these"},
                {"type":"image","attachment":{"attachmentId":"sha256:abc","name":"image.png"}},
                {"type":"file","attachment":{"attachment_id":"r-2","name":"review.md"}}
            ]}
        })};
        let parts = extract_user_attachments(&ev);
        assert_eq!(parts.len(), 2);
        assert_eq!(ev.message_text(), "check these");
        assert_eq!(parts[0].download_url("session 1").as_deref(), Some("/agent/tasks/session%201/attachments/sha256%3Aabc"));
        assert!(parts[0].is_image && !parts[1].is_image);
        let mut unsafe_ref = parts[1].clone();
        unsafe_ref.attachment_id = "../secret".into();
        assert!(unsafe_ref.download_url("session 1").is_none());

        let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../desktop/icons/icon.png");
        let body = format!("check this\n@{}", icon.display());
        let (text, legacy) = split_legacy_user_attachments(body);
        assert_eq!(text, "check this");
        assert_eq!(legacy[0].local_path.as_ref(), Some(&icon));
        assert!(legacy[0].is_image);
        let mention = "plain @mention\n@src/main.rs".to_owned();
        assert_eq!(split_legacy_user_attachments(mention.clone()).0, mention);
    }

    #[test]
    fn preview_catalog_filters_runtime_and_ignored_paths_before_applying_limit() {
        let workspace = std::env::temp_dir().join(format!(
            "qa-preview-catalog-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(workspace.join(".gitignore"), "/private/\n").unwrap();
        for file in ["agent.db", "agent.db-wal", ".codex-workspace-mcp/state.json", "logs/run.log",
            "private/hidden.txt", "src/Target/generated.rs", "src/nested/main.rs", "docs/logs/notes.md"]
        {
            let path = workspace.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "contents").unwrap();
        }
        let all = list_preview_files(workspace.to_str().unwrap(), 300);
        let limited = list_preview_files(workspace.to_str().unwrap(), 2);
        std::fs::remove_dir_all(&workspace).unwrap();
        assert_eq!(all, [".gitignore", "docs/logs/notes.md", "src/nested/main.rs"]);
        assert_eq!(limited, [".gitignore", "docs/logs/notes.md"]);
    }

    #[test]
    fn image_path_note_proposals_and_attachments_work_cross_platform() {
        assert!(is_image_path(r"\\?\D:\assets\logo.PNG"));
        assert!(is_image_path("docs/arch.svg"));
        assert!(!is_image_path("src/main.rs"));

        let events = vec![
            AgentEventItem {
                seq: 1,
                event_type: "user/message".into(),
                time: 0,
                data: json!({
                    "message": {
                        "content": [
                            { "type": "image", "attachment": { "attachmentId": "att-1", "name": "shot.png" } },
                            { "type": "text", "text": "看看这张图" }
                        ]
                    }
                }),
            },
            AgentEventItem {
                seq: 2,
                event_type: "tool/call".into(),
                time: 0,
                data: json!({
                    "callId": "note-1",
                    "name": "propose_project_note",
                    "arguments": "{\"note\":\"发布前必须跑完跨平台单测\",\"reason\":\"防止回归\"}"
                }),
            },
        ];
        let atts = extract_user_attachments(&events[0]);
        assert_eq!(atts.len(), 1);
        assert_eq!(atts[0].name, "shot.png");
        assert!(atts[0].is_image);

        let notes = extract_note_proposals(&events);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].call_id, "note-1");
        assert_eq!(notes[0].note, "发布前必须跑完跨平台单测");
    }

    #[test]
    fn visual_evidence_and_shell_status_parsing_work() {
        let events = vec![
            AgentEventItem {
                seq: 1,
                event_type: "tool/call".into(),
                time: 0,
                data: json!({ "callId": "v-1", "name": "browser_screenshot" }),
            },
            AgentEventItem {
                seq: 2,
                event_type: "tool/result".into(),
                time: 0,
                data: json!({
                    "callId": "v-1",
                    "content": "{\"visual_artifact\":{\"artifact_id\":\"art-01\"},\"artifact_ids\":[\"art-01\",{\"id\":\"art-02\",\"task_id\":\"task-sub\"}]}"
                }),
            },
        ];
        let items = extract_visual_evidence(&events, "task-main");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].task_id, "task-main");
        assert_eq!(items[0].artifact_id, "art-01");
        assert_eq!(items[0].tool, "browser_screenshot");
        assert_eq!(items[1].task_id, "task-sub");
        assert_eq!(items[1].artifact_id, "art-02");

        let sh = parse_shell_status(&json!({
            "available": true,
            "platform": { "os": "windows" },
            "executable": r"C:\Program Files\Git\bin\bash.exe",
            "version": "5.2.26"
        }));
        assert!(sh.available);
        assert_eq!(sh.os, "windows");
        assert!(sh.executable.ends_with("bash.exe"));
        assert_eq!(sh.version, "5.2.26");

        assert_eq!(
            workspace_basename(r"\\?\D:\enterpriseProject\codex-workspace-mcp\"),
            "codex-workspace-mcp"
        );
    }

    #[test]
    fn history_highlight_ranges_and_calendar_grid_work() {
        let s = "修复 WebSocket 断线重连和 websocket 心跳";
        let ranges = find_highlight_ranges(s, "websocket 重连");
        assert_eq!(ranges.len(), 3);
        assert_eq!(&s[ranges[0].clone()], "WebSocket");
        assert_eq!(&s[ranges[1].clone()], "重连");
        assert_eq!(&s[ranges[2].clone()], "websocket");

        assert_eq!(shift_calendar_month("2026-01", -1), "2025-12");
        assert_eq!(shift_calendar_month("2026-12", 1), "2027-01");

        let cells = build_calendar_month_cells("2024-02", &[("2024-02-29".into(), 5)]);
        assert_eq!(cells.iter().filter(|c| c.day > 0).count(), 29);
        assert_eq!(
            cells.iter().find(|c| c.date == "2024-02-29").map(|c| c.count),
            Some(5)
        );
    }

    #[test]
    fn edited_files_card_requires_a_terminal_task_and_filters_legacy_build_output() {
        for status in ["draft", "running", "cancelling", "queued", "in_progress", ""] {
            assert!(!show_finished_task_changes(status));
        }
        for status in ["completed", "cancelled", "interrupted", "failed", "max_steps"] {
            assert!(show_finished_task_changes(status));
        }
        let event = |seq, files| AgentEventItem {
            seq,
            event_type: "workspace/changes".into(),
            time: 0,
            data: json!({ "turn": 2, "files": files, "undo_available": true }),
        };
        let first = event(1, json!([
            {"path":"target/investigations/builds/debug/.cargo-build-lock","added":6805},
            {"path":r"frontend\node_modules\artifact.js","added":99},
            {"path":"src/lib.rs","added":3}
        ]));
        let changes = extract_turn_changes(std::slice::from_ref(&first));
        assert_eq!(changes[0].files.len(), 1);
        assert_eq!(changes[0].files[0].added, 3);
        assert!(changes[0].undo_available);
        assert!(extract_turn_changes(&[first, event(2, json!([]))]).is_empty());
    }

    #[test]
    fn cross_platform_paths_anchors_changes_and_shell_install_parse() {
        assert_eq!(strip_verbatim_prefix(r"\\?\C:\Users\dev\repo"), r"C:\Users\dev\repo");
        assert_eq!(strip_verbatim_prefix(r"\\?\UNC\srv\share\a"), r"\\srv\share\a");
        assert_eq!(
            normalize_workspace_key(r"\\?\C:\Users\dev\repo\"),
            normalize_workspace_key("c:/Users/dev/repo")
        );
        assert_eq!(
            normalize_workspace_key("/home/user/repo/"),
            "/home/user/repo"
        );

        // Anchor parsing must preserve Windows drive letters
        assert_eq!(parse_anchor_path(r"C:\proj\src\main.rs:42"), r"C:\proj\src\main.rs");
        assert_eq!(parse_anchor_path(r"C:\proj\src\main.rs:10-25"), r"C:\proj\src\main.rs");
        assert_eq!(parse_anchor_path(r"C:\proj\src\main.rs"), r"C:\proj\src\main.rs");
        assert_eq!(parse_anchor_path("src/app.rs:120"), "src/app.rs");

        // Workspace grouping matches across Windows verbatim/slash/drive-case variants
        let projects = vec![ProjectItem {
            path: r"C:\work\app".into(),
            title: "app".into(),
        }];
        let tasks = vec![TaskItem {
            task_id: "t1".into(),
            permission_mode: None,
            prompt: "hi".into(),
            kind: Some("code".into()),
            title: None,
            status: "completed".into(),
            workspace: Some(r"\\?\c:/work/app/".into()),
            pinned: false,
            archived: false,
            updated_at: 1,
            created_at: 1,
            model: String::new(),
            provider_name: None,
            reasoning_effort: None,
            fast_mode: false,
            plugin_id: None,
            parent_task_id: None,
            awaiting_approval: false,
        }];
        let (groups, ungrouped) = group_projects(&projects, &tasks, "/default");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].tasks.len(), 1);
        assert!(ungrouped.is_empty());

        // workspace/changes event extraction
        let events = vec![AgentEventItem {
            seq: 5,
            event_type: "workspace/changes".into(),
            time: 0,
            data: json!({
                "turn": 2,
                "files": [{ "path": "src/lib.rs", "added": 12, "deleted": 3, "reverted": false }]
            }),
        }];
        let changes = extract_turn_changes(&events);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].turn, 2);
        assert_eq!(changes[0].files[0].path, "src/lib.rs");
        assert_eq!(changes[0].files[0].added, 12);

        // Shell InstallState backend schema alignment
        let st = parse_shell_install_state(&json!({
            "running": true,
            "status": "installing",
            "command": "winget install Microsoft.PowerShell",
            "stdout": "Downloading...\nInstalling PowerShell 7...",
            "stderr": "",
            "exit_code": null,
            "error": null
        }));
        assert!(st.running);
        assert_eq!(st.progress, 50);
        assert_eq!(st.command, "winget install Microsoft.PowerShell");
        assert_eq!(st.message, "Installing PowerShell 7...");

        // Settings summary parser from /agent/settings/data
        let summary = parse_settings_summary(&json!({
            "orchestrator_provider": "openai",
            "orchestrator_model": "gpt-5",
            "providers": [{
                "id": "openai",
                "display_name": "OpenAI",
                "models": ["gpt-5", "gpt-5-mini"]
            }]
        }));
        assert_eq!(summary.orchestrator_provider, "openai");
        assert_eq!(summary.models.len(), 2);
        assert_eq!(summary.models[0].provider_name, "OpenAI");

        // StudioViewContext wire format round-trip
        let ctx = StudioViewContext {
            plugin: "excel".into(),
            id: "sheet1".into(),
            badge: "Excel".into(),
            detail: "Sheet1 · A1:C10".into(),
            text: "表格摘要内容".into(),
        };
        let encoded = format!("{}\n\n帮我汇总这一列", format_studio_view_context(&ctx));
        let (parsed, body) = split_studio_view_context(&encoded);
        let parsed = parsed.expect("studio context parsed");
        assert_eq!(parsed.label, "Excel · Sheet1 · A1:C10");
        assert_eq!(parsed.text, "表格摘要内容");
        assert_eq!(body, "帮我汇总这一列");
        assert_eq!(strip_studio_view_context(&encoded), "帮我汇总这一列");

        // Legacy bracket studio context formats also separate cleanly from user prose
        let legacy_ssh = "[当前视图上下文：SSH 运维]\n当前处于 SSH 运维页，选中服务器: 服务器3 A100 (root@10.10.10.201:22)，当前 SFTP 目录: /\n\n上这台服务器看看，rag-go 部署在哪？";
        let (parsed_ssh, ssh_body) = split_studio_view_context(legacy_ssh);
        let parsed_ssh = parsed_ssh.expect("legacy ssh context parsed");
        assert_eq!(parsed_ssh.label, "SSH 运维");
        assert!(parsed_ssh.text.contains("服务器3 A100"));
        assert_eq!(ssh_body, "上这台服务器看看，rag-go 部署在哪？");
        assert_eq!(
            strip_studio_view_context(legacy_ssh),
            "上这台服务器看看，rag-go 部署在哪？"
        );

        let legacy_ext = "[外部原生工作台上下文 · Word 编辑器]\n文档: report.docx\n\n帮我润色第 2 段";
        let (parsed_ext, ext_body) = split_studio_view_context(legacy_ext);
        assert_eq!(parsed_ext.unwrap().label, "Word 编辑器");
        assert_eq!(ext_body, "帮我润色第 2 段");

        let legacy_web = "[当前工作台视图上下文 — 数据库工作台]\n当前表: users\n\n统计活跃用户";
        let (parsed_web, web_body) = split_studio_view_context(legacy_web);
        assert_eq!(parsed_web.unwrap().label, "数据库工作台");
        assert_eq!(web_body, "统计活跃用户");

        // Multi-hunk diff separates distant edits with @@ hunk headers
        let old_doc = (1..=20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let new_doc = (1..=20)
            .map(|i| {
                if i == 2 {
                    "line 2 changed".to_owned()
                } else if i == 19 {
                    "line 19 changed".to_owned()
                } else {
                    format!("line {i}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let multi = compute_diff_render_lines(&old_doc, &new_doc);
        let hunks = multi
            .iter()
            .filter(|l| l.kind == DiffLineKind::HunkHeader)
            .count();
        assert_eq!(hunks, 2, "two distant edits must split into 2 hunks");
        assert!(
            multi.len() < 20,
            "unchanged middle lines must be omitted between hunks"
        );

        // Structured 3-part daily report formatting
        let formatted = format_structured_work_item("修复登录 Bug", "完成鉴权逻辑与回归测试", 100);
        assert!(formatted.contains("1. 具体任务或功能：修复登录 Bug"));
        assert!(formatted.contains("2. 今日完成工作：完成鉴权逻辑与回归测试"));
        assert!(formatted.contains("3. 进度：100%"));
    }

    #[test]
    fn git_graph_layout_anchor_spec_and_mcp_summary_work() {
        // Git commit graph with a merge commit branching into 2 lanes and converging
        let commits = vec![
            GitCommitEntry {
                full_hash: "c3".into(),
                hash: "c3".into(),
                parents: vec!["c2".into(), "b1".into()],
                refs: vec!["HEAD -> main".into()],
                subject: "Merge branch feat".into(),
                relative_time: "1m".into(),
                author: "dev".into(),
            },
            GitCommitEntry {
                full_hash: "b1".into(),
                hash: "b1".into(),
                parents: vec!["c1".into()],
                refs: vec!["feat".into()],
                subject: "Feature commit".into(),
                relative_time: "2m".into(),
                author: "dev".into(),
            },
            GitCommitEntry {
                full_hash: "c2".into(),
                hash: "c2".into(),
                parents: vec!["c1".into()],
                refs: vec![],
                subject: "Main commit".into(),
                relative_time: "3m".into(),
                author: "dev".into(),
            },
            GitCommitEntry {
                full_hash: "c1".into(),
                hash: "c1".into(),
                parents: vec![],
                refs: vec![],
                subject: "Initial".into(),
                relative_time: "4m".into(),
                author: "dev".into(),
            },
        ];
        let rows = layout_git_graph(&commits);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].column, 0);
        assert!(rows[0].width >= 2, "merge commit should allocate a second lane");
        assert_eq!(rows[1].column, 1, "side branch commit stays on lane 1");
        assert_eq!(rows[2].column, 0, "mainline commit stays on lane 0");
        assert!(
            rows[2].bottom.contains(&(0, 1)),
            "mainline commit should converge into existing parent lane"
        );
        assert_eq!(rows[3].column, 1, "base commit occupies converged lane");

        // Cross-platform anchor spec parsing
        assert_eq!(
            parse_anchor_spec(r"C:\work\src\main.rs:15-40"),
            ("C:/work/src/main.rs".to_owned(), 15, 40)
        );
        assert_eq!(
            parse_anchor_spec("src/app.rs:42"),
            ("src/app.rs".to_owned(), 42, 54)
        );
        assert_eq!(
            parse_anchor_spec("src/lib.rs"),
            ("src/lib.rs".to_owned(), 1, 24)
        );

        // McpSummary parsing
        let mcp: McpSummary = serde_json::from_value(json!({
            "id": "fs-server",
            "name": "Filesystem MCP",
            "enabled": true,
            "status": "connected",
            "library": "filesystem",
            "tool_count": 6,
            "last_error": null
        }))
        .expect("parse McpSummary");
        assert_eq!(mcp.id, "fs-server");
        assert!(mcp.enabled);
        assert_eq!(mcp.status, "connected");
        assert_eq!(mcp.tool_count, 6);

        // ContextUsageSummary cache hit rate + cost + nested plan substeps
        let ctx_events = vec![
            AgentEventItem {
                seq: 1,
                time: 0,
                event_type: "context/usage".into(),
                data: json!({
                    "actor": "agent",
                    "source": "provider_usage",
                    "estimated_input_tokens": 20000,
                    "input_budget": 100000,
                    "usage": {
                        "input_tokens": 10000,
                        "output_tokens": 1500,
                        "cache_read_input_tokens": 10000,
                        "cache_creation_input_tokens": 500
                    },
                    "cost_usd": 0.0125
                }),
            },
            AgentEventItem {
                seq: 2,
                time: 0,
                event_type: "plan/updated".into(),
                data: json!({
                    "steps": [{
                        "title": "阶段一",
                        "status": "in_progress",
                        "substeps": [
                            { "title": "子步骤 A", "status": "done" },
                            { "title": "子步骤 B", "status": "pending" }
                        ]
                    }]
                }),
            },
        ];
        let usage = extract_context_usage(&ctx_events).expect("usage summary");
        assert_eq!(usage.percent, 20);
        assert_eq!(usage.cache_read_tokens, 10000);
        assert_eq!(usage.cache_hit_rate, Some(33)); // 10000 / (20000 + 10000)
        assert!((usage.cost_usd - 0.0125).abs() < 1e-6);
        assert_eq!(usage.formatted_session_cost().as_deref(), Some("$0.0125"));

        // CNY provider billing (`cost_currency` + `cost_amount`) matching React `contextUsage.ts`
        let cny_events = vec![
            AgentEventItem {
                seq: 1,
                time: 0,
                event_type: "context/usage".into(),
                data: json!({
                    "actor": "agent",
                    "source": "provider_usage",
                    "estimated_input_tokens": 50000,
                    "input_budget": 200000,
                    "cached_tokens": 45000,
                    "uncached_input_tokens": 5000,
                    "output_tokens": 1200,
                    "cost_currency": "CNY",
                    "cost_amount": 0.145
                }),
            },
        ];
        let cny_usage = extract_context_usage(&cny_events).expect("cny usage");
        assert!((cny_usage.cost_cny - 0.145).abs() < 1e-6);
        assert_eq!(cny_usage.formatted_session_cost().as_deref(), Some("¥0.14"));
        assert_eq!(cny_usage.formatted_latest_cost().as_deref(), Some("¥0.14"));

        // Per-model reasoning_efforts & resolve_effort parity with React `reasoningEffort.ts`
        let raw_settings = json!({
            "orchestrator_provider": "deepseek",
            "orchestrator_model": "deepseek-flash",
            "reasoning_effort": "high",
            "fast_mode": false,
            "providers": [
                {
                    "id": "deepseek",
                    "display_name": "DeepSeek",
                    "models": ["deepseek-flash", "qwen-local"],
                    "model_capabilities": {
                        "deepseek-flash": {
                            "reasoning_efforts": ["none", "low", "high", "max"],
                            "default_effort": "high",
                            "fast_mode": false
                        },
                        "qwen-local": {
                            "reasoning_efforts": [],
                            "default_effort": null,
                            "fast_mode": false
                        }
                    }
                },
                {
                    "id": "openai",
                    "display_name": "OpenAI",
                    "models": ["gpt-6.2-sol"],
                    "model_capabilities": {
                        "gpt-6.2-sol": {
                            "reasoning_efforts": ["low", "medium", "high", "xhigh", "max"],
                            "default_effort": "medium",
                            "fast_mode": true
                        }
                    }
                }
            ]
        });
        let summary = parse_settings_summary(&raw_settings);
        let flash = summary.find_model("deepseek", "deepseek-flash").unwrap();
        assert_eq!(available_efforts(&flash.reasoning_efforts), vec!["low", "high", "max"]);
        assert_eq!(resolve_effort(Some("medium"), &flash.reasoning_efforts, flash.default_effort.as_deref()), "high");
        assert_eq!(resolve_effort(Some("max"), &flash.reasoning_efforts, flash.default_effort.as_deref()), "max");

        let sol = summary.find_model("openai", "gpt-6.2-sol").unwrap();
        assert_eq!(available_efforts(&sol.reasoning_efforts), vec!["low", "medium", "high", "xhigh", "max"]);
        assert!(sol.fast_mode);
        assert_eq!(resolve_effort(None, &sol.reasoning_efforts, sol.default_effort.as_deref()), "medium");

        let qwen = summary.find_model("deepseek", "qwen-local").unwrap();
        assert!(available_efforts(&qwen.reasoning_efforts).is_empty());
        assert_eq!(resolve_effort(Some("high"), &qwen.reasoning_efforts, qwen.default_effort.as_deref()), "");

        let plan = extract_latest_plan(&ctx_events);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].substeps.len(), 2);
        assert_eq!(plan[0].substeps[0].title, "子步骤 A");
    }

    #[test]
    fn blueprint_auto_layout_git_stash_ahead_behind_and_ui_prefs_work() {
        // 1. Topological layered auto-layout: A -> B -> C should place y(A) < y(B) < y(C)
        let mk_node = |id: &str| KgNode {
            id: id.into(),
            name: id.into(),
            namespace: "core".into(),
            ..Default::default()
        };
        let nodes = vec![mk_node("A"), mk_node("B"), mk_node("C")];
        let edges = vec![
            KgEdge {
                source_entity: "A".into(),
                source_port: "out".into(),
                target_entity: "B".into(),
                target_port: "in".into(),
                relation: "calls".into(),
                label: "calls".into(),
                ..Default::default()
            },
            KgEdge {
                source_entity: "B".into(),
                source_port: "out".into(),
                target_entity: "C".into(),
                target_port: "in".into(),
                relation: "calls".into(),
                label: "calls".into(),
                ..Default::default()
            },
        ];
        let pos = auto_layout_blueprint_nodes(&nodes, &edges);
        assert!(pos["A"].1 < pos["B"].1);
        assert!(pos["B"].1 < pos["C"].1);

        // 2. Git ahead/behind & stash list parsing
        assert_eq!(parse_ahead_behind("2\t5\n"), (5, 2));
        assert_eq!(parse_ahead_behind("0\t0"), (0, 0));
        let stashes = parse_git_stash_list(
            "stash@{0}\tWIP on main: abc123 fix\nstash@{1}\tOn feat: wip draft\n",
        );
        assert_eq!(stashes.len(), 2);
        assert_eq!(stashes[0].index, "stash@{0}");
        assert_eq!(stashes[1].message, "On feat: wip draft");

        // 3. UiPrefs JSON round-trip with Paper theme & local Office recents
        let prefs = UiPrefs {
            dark: false,
            theme_choice: "paper".into(),
            sidebar_collapsed: true,
            sidebar_width: 280.0,
            right_panel_width: 1040.0,
            prefer_left_panel: true,
            active_workspace: Some("C:/Projects/demo".into()),
            office_recent_local: vec!["/docs/plan.md".into(), "D:\\notes\\spec.docx".into()],
            notifications_enabled: false,
        };
        let encoded = serde_json::to_string(&prefs).expect("serialize UiPrefs");
        let decoded: UiPrefs = serde_json::from_str(&encoded).expect("deserialize UiPrefs");
        assert_eq!(decoded.theme_choice, "paper");
        assert_eq!(decoded.right_panel_width, 1040.0);
        assert!(decoded.prefer_left_panel);
        assert_eq!(decoded.office_recent_local.len(), 2);
        assert!(!decoded.notifications_enabled);
    }

    #[test]
    fn parse_local_file_link_handles_windows_posix_verbatim_and_line_ranges() {
        // Windows file:/// URI with uppercase/lowercase drive + #L range
        assert_eq!(
            parse_local_file_link(
                "file:///C:/Users/Admin/repo/src/views/right_panel.rs#L15-L22",
                r"\\?\c:\Users\Admin\repo"
            ),
            Some(ParsedFileLink {
                path: "src/views/right_panel.rs".into(),
                lines: Some((15, 22)),
            })
        );

        // Percent-encoded Windows file URI with spaces
        assert_eq!(
            parse_local_file_link(
                "file:///D:/my%20proj/docs/hello%20world.md#L8",
                r"D:\my proj\"
            ),
            Some(ParsedFileLink {
                path: "docs/hello world.md".into(),
                lines: Some((8, 8)),
            })
        );

        // POSIX file:// URI
        assert_eq!(
            parse_local_file_link("file:///home/dev/app/src/main.rs#L42", "/home/dev/app"),
            Some(ParsedFileLink {
                path: "src/main.rs".into(),
                lines: Some((42, 42)),
            })
        );

        // Relative POSIX & Windows backslash paths with #L and :line-line
        assert_eq!(
            parse_local_file_link("./src/main.rs#L10-L25", "/home/dev/app"),
            Some(ParsedFileLink {
                path: "src/main.rs".into(),
                lines: Some((10, 25)),
            })
        );
        assert_eq!(
            parse_local_file_link(r"src\views\chat.rs:30-45", r"C:\repo"),
            Some(ParsedFileLink {
                path: "src/views/chat.rs".into(),
                lines: Some((30, 45)),
            })
        );
        assert_eq!(
            parse_local_file_link(r"C:\other\dir\file.rs:12:4", r"D:\repo"),
            Some(ParsedFileLink {
                path: "C:/other/dir/file.rs".into(),
                lines: Some((12, 12)),
            })
        );

        // External URLs and pure hash anchors must return None
        assert_eq!(parse_local_file_link("https://example.com/a.rs#L1", "/repo"), None);
        assert_eq!(parse_local_file_link("http://localhost:8080", "/repo"), None);
        assert_eq!(parse_local_file_link("#section-1", "/repo"), None);

        // Clipboard file URI list parsing (Windows file:///, GNOME copy header, comments, raw paths)
        let uri_list = "copy\n# comment\nfile:///C:/Users/Admin/My%20Doc.pdf\nfile:///home/dev/shot.png\n\\\\?\\D:\\work\\notes.md\n";
        assert_eq!(
            parse_clipboard_file_uri_list(uri_list),
            vec![
                "C:/Users/Admin/My Doc.pdf".to_string(),
                "/home/dev/shot.png".to_string(),
                "D:/work/notes.md".to_string(),
            ]
        );

        // SSH ANSI escape stripping & POSIX remote path helpers
        assert_eq!(
            strip_ansi_escapes("\x1b[1;32mactive\x1b[0m\r\n\x1b]0;title\x07ok"),
            "active\nok"
        );
        assert_eq!(join_remote_posix("/var/log/", r"nginx\access.log"), "/var/log/nginx/access.log");
        assert_eq!(join_remote_posix("/", "etc"), "/etc");
        assert_eq!(parent_remote_posix("/var/log/nginx/"), "/var/log");
        assert_eq!(parent_remote_posix("/etc"), "/");
    }

    #[test]
    fn parse_blueprint_kg_extracts_js_classes_modules_and_auto_layout() {
        let raw = json!({
            "kg": {
                "namespaces": ["core.auth", "plugin.bp"],
                "nodes": [
                    {
                        "id": "core.auth.AuthService",
                        "namespace": "core.auth",
                        "name": "AuthService",
                        "kind": "service",
                        "source_kind": "js",
                        "module_file": "core/auth.js",
                        "extends": "BaseService",
                        "summary": "JWT token verification",
                        "anchors": ["src/auth.rs:10"],
                        "rules": ["Never log raw tokens"],
                        "properties": [
                            { "name": "store", "kind": "class_ref", "value": "new Store()", "class_ref": "Store" }
                        ],
                        "ports": [
                            { "id": "verify", "name": "verify", "direction": "in", "signature": "verify(tok)", "summary": "Verify JWT", "line_start": 5, "line_end": 12 }
                        ]
                    },
                    {
                        "id": "plugin.bp.Store",
                        "namespace": "plugin.bp",
                        "name": "Store",
                        "kind": "store",
                        "source_kind": "js",
                        "anchors": ["src/store.rs:1"],
                        "rules": []
                    }
                ],
                "edges": [
                    {
                        "id": "e1",
                        "source_entity": "core.auth.AuthService",
                        "target_entity": "plugin.bp.Store",
                        "relation": "composes",
                        "label": "store",
                        "origin": "ast"
                    }
                ],
                "similar_pairs": [
                    { "a": "A", "b": "B", "reason": "shared anchor", "shared_anchors": ["src/a.rs"] }
                ],
                "module_count": 1,
                "playbook_count": 2
            },
            "modules": [
                {
                    "namespace": "core.auth",
                    "rel_file": "core/auth.js",
                    "code": "export class AuthService {}",
                    "classes": [{ "name": "AuthService" }]
                }
            ],
            "module_errors": ["broken.js: syntax error"]
        });

        let parsed = parse_blueprint_kg_response(&raw, &std::collections::HashMap::new(), None);
        assert_eq!(parsed.kg.namespaces, vec!["core.auth", "plugin.bp"]);
        assert_eq!(parsed.kg.nodes.len(), 2);
        let auth = &parsed.kg.nodes[0];
        assert_eq!(auth.source_kind, "js");
        assert_eq!(auth.extends.as_deref(), Some("BaseService"));
        assert_eq!(auth.properties.len(), 1);
        assert_eq!(auth.properties[0].class_ref.as_deref(), Some("Store"));
        assert_eq!(auth.ports.len(), 1);
        assert!(auth.x.is_some() && auth.y.is_some());
        assert_eq!(parsed.kg.edges.len(), 1);
        assert_eq!(parsed.kg.edges[0].origin, "ast");
        assert_eq!(parsed.kg.similar_pairs.len(), 1);
        assert_eq!(parsed.modules.len(), 1);
        assert_eq!(parsed.modules[0].class_names, vec!["AuthService"]);
        assert_eq!(parsed.module_errors, vec!["broken.js: syntax error"]);
    }

    #[test]
    fn observer_link_deserializes_backend_dismissed_ids_field() {
        let raw = json!({
            "observer_task_id": "obs-1",
            "last_apply_notice": "已应用",
            "latest_suggestion": null,
            "dismissed_ids": ["sug-1", "sug-2"],
            "dismissed_titles": ["Old warning"]
        });
        let link: ObserverLink = serde_json::from_value(raw).expect("deserialize ObserverLink");
        assert_eq!(link.observer_task_id.as_deref(), Some("obs-1"));
        assert_eq!(link.dismissed_suggestion_ids, vec!["sug-1", "sug-2"]);
        assert_eq!(link.dismissed_titles, vec!["Old warning"]);
    }

    #[test]
    fn classify_file_open_kind_routes_code_images_and_office_plugins_cross_platform() {
        assert_eq!(
            classify_file_open_kind("desktop-iced/src/main.rs#L12-L20"),
            FileOpenKind::Code { is_markdown: false }
        );
        assert_eq!(
            classify_file_open_kind(r"C:\repo\docs\README.md"),
            FileOpenKind::Code { is_markdown: true }
        );
        assert_eq!(
            classify_file_open_kind("shots/hero.png"),
            FileOpenKind::Image { is_svg: false }
        );
        assert_eq!(
            classify_file_open_kind(r"\\?\D:\assets\logo.SVG"),
            FileOpenKind::Image { is_svg: true }
        );
        assert_eq!(
            classify_file_open_kind("docs/spec.PDF"),
            FileOpenKind::Plugin { slot_id: "pdf" }
        );
        assert_eq!(
            classify_file_open_kind("reports/q4.docx"),
            FileOpenKind::Plugin { slot_id: "word" }
        );
        assert_eq!(
            classify_file_open_kind("benchmarks/matrix.xlsx"),
            FileOpenKind::Plugin { slot_id: "excel" }
        );
        assert_eq!(
            classify_file_open_kind("slides/deck.pptx"),
            FileOpenKind::Plugin { slot_id: "ppt" }
        );
        assert_eq!(
            classify_file_open_kind("data/app.sqlite3"),
            FileOpenKind::Plugin { slot_id: "database" }
        );
    }
}
