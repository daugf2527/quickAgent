//! Cross-platform Rust kernel connection & typed API client.
//!
//! Connects to the local `codex-workspace-mcp` / `grow-agent` Rust kernel over loopback:
//! - Reuses an already running local QuickAgent kernel if available, OR spawns one cleanly
//!   with `CREATE_NO_WINDOW` + Kill-on-Close Job Object on Windows and clean pipe drop on Unix.
//! - Shares the exact same SQLite session store & `.quickagent/blueprint/` as the Tauri React shell.

use anyhow::{Context, Result, anyhow, bail};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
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

impl KernelClient {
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
        let cache_dir = std::env::temp_dir().join("quickagent-gpui-visuals");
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

    pub fn get_settings(&self) -> Result<SettingsSummary> {
        let raw: Value = self.get_json("/api/settings", false)?;
        let orchestrator_provider = raw["orchestrator_provider"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let orchestrator_model = raw["orchestrator_model"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let mut models = Vec::new();
        if let Some(providers) = raw["providers"].as_array() {
            for p in providers {
                let pid = p["id"].as_str().unwrap_or("").to_owned();
                let pname = p["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&pid)
                    .to_owned();
                if let Some(arr) = p["models"].as_array() {
                    for m in arr {
                        let mid = m
                            .as_str()
                            .or_else(|| m["id"].as_str())
                            .unwrap_or("")
                            .to_owned();
                        if !mid.is_empty() {
                            models.push(ModelOption {
                                provider_id: pid.clone(),
                                provider_name: pname.clone(),
                                model_id: mid,
                            });
                        }
                    }
                }
            }
        }
        Ok(SettingsSummary {
            orchestrator_provider,
            orchestrator_model,
            models,
        })
    }

    pub fn set_orchestrator_model(&self, provider_id: &str, model_id: &str) -> Result<()> {
        let payload = json!({
            "orchestrator_provider": provider_id,
            "orchestrator_model": model_id,
        });
        let _: Value = self.send_json(reqwest::Method::PATCH, "/api/settings", &payload, false)?;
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

    pub fn send_prompt(
        &self,
        task_id: &str,
        prompt: &str,
        permission_mode: &str,
        content: Vec<Value>,
        reasoning_effort: Option<&str>,
        fast_mode: bool,
    ) -> Result<()> {
        let id = urlencoding::encode(task_id);
        let mut payload = json!({
            "prompt": prompt,
            "permission_mode": permission_mode,
            "permissionMode": permission_mode,
            "fast_mode": fast_mode,
            "requestId": format!("gpui-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()),
        });
        if !content.is_empty() {
            payload["content"] = Value::Array(content);
        }
        if let Some(eff) = reasoning_effort.filter(|s| !s.is_empty()) {
            payload["reasoning_effort"] = json!(eff);
        }
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/messages"),
            &payload,
            false,
        )?;
        Ok(())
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
        let items = raw["items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|it| HistoryMediaItem {
                        task_id: it["task_id"].as_str().unwrap_or("").to_owned(),
                        name: it["name"]
                            .as_str()
                            .or_else(|| it["path"].as_str())
                            .unwrap_or("媒体")
                            .to_owned(),
                        url: it["url"].as_str().unwrap_or("").to_owned(),
                        path: it["path"].as_str().map(str::to_owned),
                        bytes: it["bytes"].as_u64().unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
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

    #[allow(dead_code)]
    pub fn list_workspace_files(&self, task_id: &str) -> Result<Vec<String>> {
        let id = urlencoding::encode(task_id);
        let res: Value = self.get_json(&format!("/agent/workspace/files?task_id={id}&limit=120"), false)?;
        let files = res["files"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().or_else(|| v["path"].as_str()).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Ok(files)
    }

    pub fn read_workspace_doc(&self, task_id: &str, rel_path: &str) -> Result<WorkspaceDoc> {
        let id = urlencoding::encode(task_id);
        let path = urlencoding::encode(rel_path);
        self.get_json(&format!("/agent/tasks/{id}/workspace-doc?path={path}"), false)
    }

    pub fn patch_workspace_doc(
        &self,
        task_id: &str,
        rel_path: &str,
        base_version: &str,
        base_text: &str,
        next_text: &str,
        force: bool,
    ) -> Result<PatchDocResponse> {
        let id = urlencoding::encode(task_id);
        let body = if force {
            json!({
                "path": rel_path,
                "base_version": base_version,
                "content": next_text,
                "force": true,
            })
        } else {
            let edits = compute_line_edits(base_text, next_text);
            json!({
                "path": rel_path,
                "base_version": base_version,
                "edits": edits,
                "force": false,
            })
        };
        self.send_json(
            reqwest::Method::PATCH,
            &format!("/agent/tasks/{id}/workspace-doc"),
            &body,
            false,
        )
    }

    pub fn get_blueprint_kg(&self, workspace_root: &str) -> Result<BlueprintKgResponse> {
        let ws = urlencoding::encode(workspace_root);
        self.get_json(&format!("/api/blueprint/kg?workspace_root={ws}"), true)
    }

    pub fn save_blueprint_module(&self, workspace_root: &str, namespace: &str, code: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/modules?workspace_root={ws}"),
            &json!({ "namespace": namespace, "code": code }),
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
            &json!({ "watched_task_id": watched_task_id, "prompt": prompt }),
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
        let id = urlencoding::encode(task_id);
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/interjections"),
            &json!({ "text": text }),
            false,
        )?;
        Ok(())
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
                arr.iter()
                    .map(|p| PluginSummary {
                        name: p["name"]
                            .as_str()
                            .or_else(|| p["id"].as_str())
                            .unwrap_or("plugin")
                            .to_owned(),
                        status: p["status"].as_str().unwrap_or("active").to_owned(),
                        description: p["description"].as_str().unwrap_or("").to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mcp_servers = plugins_raw["mcp_servers"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|m| McpSummary {
                        name: m["name"].as_str().unwrap_or("mcp").to_owned(),
                        transport: m["transport"].as_str().unwrap_or("stdio").to_owned(),
                        tool_count: m["tool_count"].as_u64().unwrap_or(0) as usize,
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
                            scope: pk["scope"].as_str().unwrap_or("").to_owned(),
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

    pub fn list_ssh_servers(&self) -> Result<Vec<SshServerItem>> {
        self.get_json("/agent/ssh/servers", false)
    }

    pub fn create_ssh_server(&self, payload: &Value) -> Result<SshServerItem> {
        self.send_json(reqwest::Method::POST, "/agent/ssh/servers", payload, false)
    }

    pub fn delete_ssh_server(&self, id: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let resp = self
            .http
            .delete(format!("{}/agent/ssh/servers/{enc}", self.base_url))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn list_ssh_history(&self, id: &str) -> Result<Vec<SshUsageItem>> {
        let enc = urlencoding::encode(id);
        let raw: Value = self.get_json(&format!("/agent/ssh/servers/{enc}/history"), false)?;
        let list = raw["history"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|u| SshUsageItem {
                        action: u["action"].as_str().unwrap_or("").to_owned(),
                        summary: u["summary"].as_str().unwrap_or("").to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(list)
    }

    pub fn list_ssh_sftp(&self, id: &str, path: &str) -> Result<(String, Vec<SshSftpEntry>)> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(path);
        let raw: Value =
            self.get_json(&format!("/agent/ssh/servers/{enc}/sftp/list?path={p}"), false)?;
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
            false,
        )?;
        Ok(raw["text"].as_str().unwrap_or("").to_owned())
    }

    pub fn update_ssh_server(&self, id: &str, payload: &Value) -> Result<SshServerItem> {
        let enc = urlencoding::encode(id);
        self.send_json(
            reqwest::Method::PATCH,
            &format!("/agent/ssh/servers/{enc}"),
            payload,
            false,
        )
    }

    pub fn set_ssh_credential(&self, id: &str, value: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/ssh/servers/{enc}/credential"),
            &json!({ "value": value }),
            false,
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
            false,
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
            false,
        )?;
        Ok(())
    }

    pub fn test_ssh_server_checked(&self, id: &str) -> Result<Result<SshServerItem, (Option<String>, String)>> {
        let enc = urlencoding::encode(id);
        let resp = self
            .http
            .post(format!("{}/agent/ssh/servers/{enc}/test", self.base_url))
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
        let raw: Value = self.get_json(&format!("/api/blueprint/state?workspace_root={ws}"), false)?;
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
                        summary: pb["summary"]
                            .as_str()
                            .or_else(|| pb["goal"].as_str())
                            .unwrap_or("")
                            .to_owned(),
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
                        status: it["status"].as_str().unwrap_or("pending").to_owned(),
                        summary: it["summary"]
                            .as_str()
                            .or_else(|| it["reason"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(BlueprintStateSummary { playbooks, inbox })
    }

    pub fn apply_all_blueprint_inbox(&self, workspace_root: &str) -> Result<usize> {
        let ws = urlencoding::encode(workspace_root);
        let res: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/api/blueprint/inbox/apply-all?workspace_root={ws}"),
            &json!({}),
            false,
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
            false,
        )?;
        Ok(())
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
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(list)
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
            false,
        )?;
        Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
    }

    pub fn verify_blueprint(&self, workspace_root: &str) -> Result<String> {
        let ws = urlencoding::encode(workspace_root);
        let raw: Value =
            self.get_json(&format!("/api/blueprint/verify?workspace_root={ws}"), false)?;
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
        let status = raw["status"]
            .as_str()
            .or_else(|| raw["state"].as_str())
            .unwrap_or("idle")
            .to_owned();
        let running = raw["running"].as_bool().unwrap_or_else(|| {
            matches!(status.as_str(), "running" | "downloading" | "installing" | "pending")
        });
        let progress = raw["progress"]
            .as_u64()
            .or_else(|| raw["percent"].as_u64())
            .unwrap_or(if status == "done" || status == "completed" { 100 } else { 0 })
            .min(100) as u8;
        let message = raw["message"]
            .as_str()
            .or_else(|| raw["step"].as_str())
            .or_else(|| raw["error"].as_str())
            .unwrap_or("")
            .to_owned();
        Ok(ShellInstallState {
            running,
            status,
            progress,
            message,
        })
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
        let status: Value = self.get_json("/api/daily-report/status", false).unwrap_or_default();
        let ws = urlencoding::encode(workspace_root);
        let today_act: Value = self
            .get_json(&format!("/api/daily-report/today-activity?workspace_root={ws}"), false)
            .unwrap_or_default();
        let reports: Value = self.get_json("/api/daily-report/reports", false).unwrap_or_default();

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
        let history_rows = reports["rows"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .take(20)
                    .map(|r| {
                        let date = r["reportDate"].as_str().unwrap_or("").to_owned();
                        let summary = r["projects"]
                            .as_array()
                            .and_then(|ps| ps.first())
                            .and_then(|p| p["workContent"].as_str())
                            .or_else(|| r["remark"].as_str())
                            .unwrap_or("")
                            .to_owned();
                        (date, summary)
                    })
                    .collect()
            })
            .unwrap_or_default();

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
            overtime_hours: draft["overtime_hours"].as_u64().unwrap_or(0) as u32,
            leave_hours: draft["leave_hours"].as_u64().unwrap_or(0) as u32,
            sessions_count: today_act["totals"]["sessions"].as_u64().unwrap_or(0) as usize,
            files_count: today_act["totals"]["files"].as_u64().unwrap_or(0) as usize,
            commits_count: today_act["totals"]["commits"].as_u64().unwrap_or(0) as usize,
            today_items,
            history_rows,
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
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/reports",
            payload,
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
        let dir = std::env::temp_dir().join("quickagent-gpui-att-cache");
        let _ = std::fs::create_dir_all(&dir);
        let safe_name = filename.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
        let safe_id = attachment_id.replace(['/', '\\', ':'], "_");
        let out_path = dir.join(format!("{safe_id}_{safe_name}"));
        std::fs::write(&out_path, &bytes)?;
        Ok(out_path)
    }
}

/// Cross-platform OS file launcher (never flashes a console window on Windows).
pub fn open_path_in_os(path: &std::path::Path) -> Result<()> {
    let raw = path.to_string_lossy();
    let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("explorer");
        cmd.arg(clean)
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
            .arg(clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        return Ok(());
    }
}

/// Minimal O(N) contiguous line-range diff patch for `PATCH /workspace-doc`.
#[derive(Serialize)]
pub struct LineEdit {
    pub start_line: usize,
    pub end_line: usize,
    pub lines: Vec<String>,
}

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
}

#[derive(Clone, Debug, Default)]
pub struct SettingsSummary {
    pub orchestrator_provider: String,
    pub orchestrator_model: String,
    pub models: Vec<ModelOption>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProjectItem {
    pub path: String,
    pub title: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
pub struct TaskItem {
    pub task_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub model: String,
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
    let mut seen = std::collections::HashSet::new();
    let mut unique: Vec<&ProjectItem> = Vec::new();
    for p in projects {
        if seen.insert(p.path.as_str()) {
            unique.push(p);
        }
    }
    let groups: Vec<ProjectGroup> = unique
        .iter()
        .map(|p| {
            let group_tasks = tasks
                .iter()
                .filter(|t| {
                    !t.is_chat()
                        && t.workspace.as_deref().unwrap_or(default_workspace) == p.path.as_str()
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
            !t.is_chat() && !seen.contains(t.workspace.as_deref().unwrap_or(default_workspace))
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
}

/// Extract per-turn file change summaries from task events (mirrors `frontend/src/changes.ts`).
pub fn extract_turn_changes(events: &[AgentEventItem]) -> Vec<TurnChangeSummary> {
    let mut turns: std::collections::BTreeMap<usize, Vec<FileChangeEntry>> =
        std::collections::BTreeMap::new();
    let mut current_turn = 1usize;
    for ev in events {
        if ev.event_type == "turn/start" || ev.event_type == "user/message" {
            if let Some(t) = ev.data["turn"].as_u64() {
                current_turn = (t as usize).max(1);
            }
        }
        if ev.event_type == "changes/updated" || ev.event_type == "turn/changes" {
            let turn_no = ev.data["turn"]
                .as_u64()
                .map(|v| (v as usize).max(1))
                .unwrap_or(current_turn);
            if let Some(arr) = ev.data["files"].as_array() {
                let mut entries = Vec::new();
                for f in arr {
                    let path = f["path"].as_str().unwrap_or("").to_owned();
                    if path.is_empty() {
                        continue;
                    }
                    entries.push(FileChangeEntry {
                        path,
                        added: f["added"].as_u64().unwrap_or(0) as usize,
                        deleted: f["deleted"].as_u64().unwrap_or(0) as usize,
                        reverted: f["reverted"].as_bool().unwrap_or(false),
                    });
                }
                if !entries.is_empty() {
                    turns.insert(turn_no, entries);
                }
            }
        }
    }
    turns
        .into_iter()
        .map(|(turn, files)| TurnChangeSummary { turn, files })
        .collect()
}

#[derive(Clone, Debug, Deserialize)]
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

/// Normalize ``[`label`](url)`` -> `[label](url)` so `gpui-component` `TextView::markdown`
/// does not emit overlapping `(0..len)` `InlineCode` + `Link` highlights on the same node.
#[allow(dead_code)]
pub fn sanitize_markdown_for_gpui(raw: &str) -> String {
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

#[derive(Clone, Debug, Deserialize)]
pub struct BlueprintKgResponse {
    #[serde(default)]
    pub kg: KgGraph,
    #[serde(default)]
    pub modules: Vec<BlueprintModule>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct KgGraph {
    #[serde(default)]
    pub nodes: Vec<KgNode>,
    #[serde(default)]
    pub edges: Vec<KgEdge>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
pub struct KgNode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub extends: Option<String>,
    #[serde(default)]
    pub anchors: Vec<String>,
    #[serde(default)]
    pub rules: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct KgEdge {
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
}

#[derive(Clone, Debug, Deserialize)]
pub struct BlueprintModule {
    pub namespace: String,
    pub rel_file: String,
    pub code: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ObserverConfig {
    pub enabled: bool,
    pub auto_inspect: bool,
    pub auto_apply_blueprint: bool,
    #[serde(default)]
    pub model: Option<String>,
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
    pub title: String,
    pub reason: String,
    pub interject: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ObserverLink {
    pub observer_task_id: Option<String>,
    pub last_apply_notice: Option<String>,
    pub latest_suggestion: Option<ObserverSuggestion>,
    #[serde(default)]
    pub dismissed_suggestion_ids: Vec<String>,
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
}

#[derive(Clone, Debug, Default)]
pub struct McpSummary {
    pub name: String,
    pub transport: String,
    pub tool_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct SkillPageInfo {
    pub id: String,
    pub title: String,
    pub renderer: String,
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
    pub scope: String,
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
            let primary = &pkg.pages[0];
            cards.push(StudioModuleCard {
                key: format!("{}:{}", pkg.id, primary.id),
                slot_id: slot.slot_id.to_owned(),
                owner: Some(pkg.id.clone()),
                page: Some(primary.id.clone()),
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
        let primary = &pkg.pages[0];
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
            page: Some(primary.id.clone()),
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
    if pkg.remote || !pkg.pages.iter().any(|pg| pg.id == page && pg.renderer == "html") {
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
    pub hash: String,
    pub subject: String,
    pub relative_time: String,
    pub author: String,
}

#[derive(Clone, Debug, Default)]
pub struct GitSnapshot {
    pub branch: String,
    pub branches: Vec<String>,
    pub status: Vec<GitStatusEntry>,
    pub commits: Vec<GitCommitEntry>,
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

pub fn git_push(workspace: &str) -> Result<String> {
    run_git_result(workspace, &["push"])
}

pub fn git_pull(workspace: &str) -> Result<String> {
    run_git_result(workspace, &["pull", "--ff-only"])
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
                .take(12)
                .map(str::to_owned)
                .collect()
        })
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
        &["log", "-n", "25", "--pretty=format:%h\t%s\t%cr\t%an"],
    )
    .map(|out| {
        out.lines()
            .filter_map(|line| {
                let mut cols = line.split('\t');
                Some(GitCommitEntry {
                    hash: cols.next()?.to_owned(),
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
        branches,
        status,
        commits,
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
}

pub fn extract_latest_plan(events: &[AgentEventItem]) -> Vec<PlanStepItem> {
    for ev in events.iter().rev() {
        if ev.event_type == "plan/updated" || ev.event_type == "task/plan" {
            let steps_arr = ev.data["steps"]
                .as_array()
                .or_else(|| ev.data["plan"]["steps"].as_array());
            if let Some(arr) = steps_arr {
                let items: Vec<PlanStepItem> = arr
                    .iter()
                    .filter_map(|s| {
                        let title = s["title"].as_str().or_else(|| s["step"].as_str())?.trim();
                        if title.is_empty() {
                            return None;
                        }
                        let status = s["status"].as_str().unwrap_or("pending").to_owned();
                        Some(PlanStepItem {
                            title: title.to_owned(),
                            status,
                        })
                    })
                    .collect();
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

/// Case-insensitive UTF-8 safe byte ranges matching `needle` inside `haystack` (for `gpui::StyledText`).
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
    pub summary: String,
    pub steps_count: usize,
    pub steps: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct BlueprintInboxItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub summary: String,
}

#[derive(Clone, Debug, Default)]
pub struct BlueprintStateSummary {
    pub playbooks: Vec<BlueprintPlaybookSummary>,
    pub inbox: Vec<BlueprintInboxItem>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct WorkflowDraftItem {
    pub id: String,
    pub title: String,
    pub summary: String,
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
    pub overtime_hours: u32,
    pub leave_hours: u32,
    pub sessions_count: usize,
    pub files_count: usize,
    pub commits_count: usize,
    pub today_items: Vec<String>,
    pub history_rows: Vec<(String, String)>,
}

pub fn is_image_path(path: &str) -> bool {
    let ext = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico"
    )
}

pub fn resolve_preview_image_path(workspace: Option<&str>, rel_path: &str) -> Option<PathBuf> {
    let clean = rel_path.strip_prefix(r"\\?\").unwrap_or(rel_path);
    let direct = PathBuf::from(clean);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct);
    }
    let ws = workspace?.strip_prefix(r"\\?\").unwrap_or(workspace?);
    let joined = PathBuf::from(ws).join(clean);
    joined.is_file().then_some(joined)
}

/// Cross-platform workspace file walker for the Git Repository File Tree (normalizes to POSIX `/`).
pub fn list_repo_files(workspace: &str, limit: usize) -> Vec<String> {
    let clean_ws = workspace.strip_prefix(r"\\?\").unwrap_or(workspace);
    let root = PathBuf::from(clean_ws);
    if !root.is_dir() {
        return Vec::new();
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
    pub name: String,
    pub url: String,
    pub path: Option<String>,
    pub bytes: u64,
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
}

/// 1:1 port of `visualEvidenceOf` from `frontend/src/visual.ts`.
pub fn extract_visual_evidence(events: &[AgentEventItem], default_task_id: &str) -> Vec<VisualEvidenceItem> {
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
    let mut push_val = |v: &Value, tool: &str| {
        if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            let key = format!("{default_task_id}/{s}");
            if !default_task_id.is_empty() && seen.insert(key) {
                out.push(VisualEvidenceItem {
                    task_id: default_task_id.to_owned(),
                    artifact_id: s.to_owned(),
                    tool: tool.to_owned(),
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
                push_val(v, tool);
            }
            if let Some(v) = payload.get("image_artifact_id") {
                push_val(v, tool);
            }
            if let Some(arr) = payload.get("artifact_ids").and_then(|x| x.as_array()) {
                for item in arr {
                    push_val(item, tool);
                }
            }
        }
    }
    out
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
                name,
                attachment_id,
                is_image: ptype == "image",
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

#[derive(Clone, Copy, Debug)]
pub struct ContextUsageSummary {
    pub used: u64,
    pub budget: u64,
    pub percent: u8,
}

pub fn extract_context_usage(events: &[AgentEventItem]) -> Option<ContextUsageSummary> {
    let mut actual: Option<(u64, u64)> = None;
    let mut estimate: Option<(u64, u64)> = None;
    for ev in events {
        if ev.event_type != "context/usage" {
            continue;
        }
        let actor_ok = ev.data["actor"].is_null() || ev.data["actor"].as_str() == Some("agent");
        let used = ev.data["estimated_input_tokens"].as_u64();
        let budget = ev.data["input_budget"].as_u64();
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
    }
    let (used, budget) = actual.or(estimate)?;
    let pct = ((used.saturating_mul(100)) / budget).min(100) as u8;
    Some(ContextUsageSummary {
        used,
        budget,
        percent: pct,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLineKind {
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

/// Compact contiguous-hunk diff for native right-panel Diff preview.
pub fn compute_diff_render_lines(old_text: &str, new_text: &str) -> Vec<DiffRenderLine> {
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
    let ctx_before_start = prefix.saturating_sub(3);
    let mut out = Vec::new();
    for i in ctx_before_start..prefix {
        out.push(DiffRenderLine {
            kind: DiffLineKind::Context,
            old_no: Some(i + 1),
            new_no: Some(i + 1),
            text: old_lines[i].to_owned(),
        });
    }
    for (idx, line) in old_lines[prefix..old_lines.len() - suffix].iter().enumerate() {
        out.push(DiffRenderLine {
            kind: DiffLineKind::Deleted,
            old_no: Some(prefix + idx + 1),
            new_no: None,
            text: (*line).to_owned(),
        });
    }
    for (idx, line) in new_lines[prefix..new_lines.len() - suffix].iter().enumerate() {
        out.push(DiffRenderLine {
            kind: DiffLineKind::Added,
            old_no: None,
            new_no: Some(prefix + idx + 1),
            text: (*line).to_owned(),
        });
    }
    let ctx_after_count = suffix.min(3);
    let old_tail_start = old_lines.len() - suffix;
    let new_tail_start = new_lines.len() - suffix;
    for i in 0..ctx_after_count {
        out.push(DiffRenderLine {
            kind: DiffLineKind::Context,
            old_no: Some(old_tail_start + i + 1),
            new_no: Some(new_tail_start + i + 1),
            text: old_lines[old_tail_start + i].to_owned(),
        });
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
    fn workspace_name_is_cross_platform_for_windows_verbatim_and_posix() {
        let mk = |ws: Option<&str>| TaskItem {
            task_id: "t1".into(),
            title: None,
            prompt: "hello".into(),
            status: "completed".into(),
            model: "openai/gpt-6.2-sol".into(),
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
        let output = sanitize_markdown_for_gpui(input);
        assert_eq!(
            output,
            "- [src/server/routes.rs](file:///d:/a/routes.rs)：核心路由\n- `plain_code`"
        );
        assert_eq!(format_duration_ms(45_000), "45s");
        assert_eq!(format_duration_ms(125_000), "2m 5s");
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
                scope: "bundled".into(),
                remote: false,
                mcp: false,
                tools: vec!["md_read".into()],
                pages: vec![SkillPageInfo {
                    id: "editor".into(),
                    title: "Markdown 编辑器".into(),
                    renderer: "html".into(),
                }],
            },
            SkillPackageSummary {
                id: "db".into(),
                name: "db".into(),
                title: "DB Studio".into(),
                description: "SQLite / PG".into(),
                enabled: true,
                origin: "external".into(),
                scope: "bundled".into(),
                remote: false,
                mcp: false,
                tools: vec!["db_query".into()],
                pages: vec![SkillPageInfo {
                    id: "main".into(),
                    title: "DB Studio".into(),
                    renderer: "html".into(),
                }],
            },
        ];
        let catalog = build_studio_catalog(&packages);
        assert!(catalog.iter().any(|c| c.slot_id == "markdown" && c.ready));
        assert!(catalog.iter().any(|c| c.slot_id == "db" && c.ready));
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
}
