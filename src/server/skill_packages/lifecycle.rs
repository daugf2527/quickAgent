//! Plugin lifecycle (`PackagesPlugin`, `PackagePlugin`), local service process management, and install/reload/remove operations.

use super::{
    Package, Registry, command, load, register_builtin, reload_package,
    save_settings, save_settings_at, settings, settings_at,
};
use crate::server::builtin_plugins::{ToolCatalog, ToolHandler};
use crate::server::plugin_protocol::Origin;
use crate::server::plugin_runtime::{Plugin, PluginContext, PluginRuntime, ScopeId};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub(super) fn bundled_plugins_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("GROW_BUNDLED_PLUGINS_DIR") {
        return (!dir.is_empty()).then(|| PathBuf::from(dir));
    }
    if let Some(resources) = std::env::var_os("GROW_RESOURCES_DIR") {
        return (!resources.is_empty()).then(|| PathBuf::from(resources).join("bundled_plugins"));
    }
    #[cfg(not(test))]
    {
        Some(crate::resources::root().join("bundled_plugins"))
    }
    #[cfg(test)]
    {
        None
    }
}

pub(super) fn discover_bundled_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && path.join("plugin.json").is_file())
        .collect::<Vec<_>>();
    dirs.sort();
    dirs
}

pub(crate) fn resolve_native_ui_entry(root: &Path, entry: &str) -> Result<Option<PathBuf>> {
    resolve_native_ui_entry_inner(root, entry, cfg!(windows))
}

pub(super) fn resolve_native_ui_entry_inner(
    root: &Path,
    entry: &str,
    allow_exe_fallback: bool,
) -> Result<Option<PathBuf>> {
    ensure!(
        !entry.trim().is_empty() && !entry.contains('\0'),
        "invalid native UI entry"
    );
    let normalized = entry.replace('\\', "/");
    let exact = crate::tools::file_edit::workspace_path(root, &normalized)?;
    if exact.is_file() {
        return Ok(Some(crate::tools::file_edit::strip_verbatim_prefix(&exact)));
    }
    if allow_exe_fallback && !normalized.to_ascii_lowercase().ends_with(".exe") {
        let with_exe =
            crate::tools::file_edit::workspace_path(root, &format!("{normalized}.exe"))?;
        if with_exe.is_file() {
            return Ok(Some(crate::tools::file_edit::strip_verbatim_prefix(
                &with_exe,
            )));
        }
    }
    Ok(None)
}

pub(crate) fn resolve_package_executable(root: &Path, program: &str) -> Result<PathBuf> {
    if program.contains('/') || program.contains('\\') {
        let exact = crate::tools::file_edit::workspace_path(root, program)?;
        if exact.is_file() {
            return Ok(exact);
        }
        #[cfg(windows)]
        if !program.to_ascii_lowercase().ends_with(".exe") {
            let with_exe = crate::tools::file_edit::workspace_path(root, &format!("{program}.exe"))?;
            if with_exe.is_file() {
                return Ok(with_exe);
            }
        }
        Ok(exact)
    } else {
        Ok(program.into())
    }
}

#[cfg(windows)]
fn local_service_job() -> Option<std::os::windows::io::RawHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    static JOB: OnceLock<Option<OwnedHandle>> = OnceLock::new();
    JOB.get_or_init(|| unsafe {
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
        Some(owned)
    })
    .as_ref()
    .map(|h| h.as_raw_handle())
}

pub(super) fn spawn_local_service(
    root: &Path,
    service: &crate::server::plugin_protocol::LocalService,
) -> Result<(u16, std::process::Child)> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .context("allocating ephemeral port for plugin local service")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    let program = resolve_package_executable(root, &service.program)?;
    let mut command = std::process::Command::new(&program);
    command
        .args(&service.args)
        .current_dir(root)
        .env("PORT", port.to_string())
        .env("BIND", format!("127.0.0.1:{port}"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
        command.env("TOKIO_WORKER_THREADS", "2");
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let parent_pid = unsafe { libc::getpid() };
        // Ensure plugin subprocesses always receive SIGTERM if the backend dies
        // unexpectedly (crash, SIGKILL, or hard exit) instead of leaking to PID 1.
        unsafe {
            command.pre_exec(move || {
                let _ = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                if libc::getppid() != parent_pid {
                    libc::_exit(1);
                }
                Ok(())
            });
        }
    }
    crate::platform::configure_bg_command(&mut command);
    #[cfg(windows)]
    if std::env::var_os("HOME").is_none_or(|v| v.is_empty())
        && let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty())
    {
        command.env("HOME", profile);
    }
    let child = command
        .spawn()
        .with_context(|| format!("starting plugin local service {}", program.display()))?;
    #[cfg(windows)]
    if let Some(job) = local_service_job() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        unsafe {
            let _ = AssignProcessToJobObject(job, child.as_raw_handle());
        }
    }
    Ok((port, child))
}

pub struct PackagesPlugin;
impl Plugin for PackagesPlugin {
    fn id(&self) -> &str {
        "skill-packages"
    }
    fn requires(&self) -> Vec<String> {
        ["tools"].into_iter().map(str::to_owned).collect()
    }
    fn start(&self, ctx: &PluginContext<'_>) -> Result<()> {
        let tools = ctx.require::<ToolCatalog>("tools")?;
        ctx.provide("skill-packages", tools.packages.clone())?;
        let registry = tools.packages.clone();
        ctx.effect(move || registry.entries.write().unwrap().clear());
        let config = settings()?;
        // Required built-ins stay mounted; opt-in built-ins remain visible in settings.
        for package in crate::server::builtin_plugins::packages()? {
            let enabled = config.enabled.get(&package.manifest.id).copied();
            register_builtin(ctx, &tools, package, enabled)?;
        }
        let mut seen = std::collections::BTreeSet::new();
        // Auto-discover modular bundled plugins shipped alongside the app resources;
        // once bundled, they activate automatically unless explicitly disabled/removed.
        if let Some(bundled_root) = bundled_plugins_dir() {
            for path in discover_bundled_dirs(&bundled_root) {
                let Ok(canonical) = path.canonicalize() else {
                    continue;
                };
                if !seen.insert(canonical.clone()) {
                    continue;
                }
                match load(&path) {
                    Ok(package) => {
                        let id = package.manifest.id.clone();
                        if config.removed.contains(&id)
                            || tools.packages.entries.read().unwrap().contains_key(&id)
                        {
                            continue;
                        }
                        let should_enable = config
                            .enabled
                            .get(&id)
                            .copied()
                            .unwrap_or(package.manifest.enabled_by_default);
                        tools
                            .packages
                            .entries
                            .write()
                            .unwrap()
                            .insert(id.clone(), package.clone());
                        if should_enable {
                            if let Err(error) = ctx.mount(PackagePlugin(package)) {
                                tracing::warn!(plugin = %id, %error, "failed to mount bundled plugin");
                            }
                        }
                    }
                    Err(error) => {
                        tracing::warn!(path = %path.display(), %error, "ignoring invalid bundled plugin");
                    }
                }
            }
        }
        let mut paths = config.packages;
        if let Some(path) = std::env::var_os("DSH_SKILL_PACKAGES_DIR") {
            for entry in std::fs::read_dir(path)? {
                let path = entry?.path();
                if path.join("plugin.json").is_file() {
                    paths.push(path);
                }
            }
        }
        for path in paths {
            let canonical = path.canonicalize()?;
            if !seen.insert(canonical.clone()) {
                continue;
            }
            if tools
                .packages
                .entries
                .read()
                .unwrap()
                .values()
                .any(|package| package.origin == Origin::Builtin && package.root == canonical)
            {
                continue;
            }
            let package = load(&path)?;
            let id = package.manifest.id.clone();
            if config.removed.contains(&id) {
                continue;
            }
            ensure!(
                !tools.packages.entries.read().unwrap().contains_key(&id),
                "duplicate package ID: {id}"
            );
            let should_enable = config
                .enabled
                .get(&id)
                .copied()
                .unwrap_or(package.manifest.enabled_by_default);
            tools
                .packages
                .entries
                .write()
                .unwrap()
                .insert(id.clone(), package.clone());
            if should_enable {
                ctx.mount(PackagePlugin(package))?;
            }
        }
        Ok(())
    }
}
tokio::task_local! { static NATIVE_MOUNT: ScopeId; }
pub(crate) fn current_native_mount() -> Option<ScopeId> {
    NATIVE_MOUNT.try_with(|mount| *mount).ok()
}

pub struct PackagePlugin(pub Package);
impl Plugin for PackagePlugin {
    fn id(&self) -> &str {
        &self.0.manifest.id
    }
    fn requires(&self) -> Vec<String> {
        [
            vec!["tools".into(), "skill-packages".into()],
            self.0.manifest.inject.clone(),
        ]
        .concat()
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
    }
    fn start(&self, ctx: &PluginContext<'_>) -> Result<()> {
        let tools = ctx.require::<ToolCatalog>("tools")?;
        ensure!(
            !tools
                .packages
                .entries
                .read()
                .unwrap()
                .values()
                .any(|package| package.manifest.id != self.0.manifest.id
                    && package.manifest.tools.iter().any(|name| self
                        .0
                        .manifest
                        .tools
                        .contains(name))),
            "tool name belongs to another installed plugin"
        );
        let library = self
            .0
            .manifest
            .library
            .clone()
            .unwrap_or_else(|| crate::runtime::agent_program::libraries::namespace(&self.0.manifest.id));
        ensure!(
            crate::runtime::agent_program::libraries::valid_namespace(&library)
                || (self.0.origin == Origin::Builtin && crate::runtime::agent_program::libraries::builtin().contains_key(&library)),
            "invalid or reserved plugin library namespace"
        );
        ensure!(
            !tools
                .packages
                .entries
                .read()
                .unwrap()
                .values()
                .any(|p| p.manifest.id != self.0.manifest.id
                    && p.manifest.library.clone().unwrap_or_else(|| {
                        crate::runtime::agent_program::libraries::namespace(&p.manifest.id)
                    }) == library),
            "plugin library namespace already belongs to another installed plugin"
        );
        ensure!(
            self.0.mcp.is_some() || (!library.starts_with("mcp_")
                && !self.0.manifest.id.starts_with("mcp-")
                && !self.0.manifest.tools.iter().any(|name| crate::runtime::agent_program::libraries::mcp_tool_name(name))),
            "MCP namespaces and tool names are reserved for configured servers"
        );
        let names = self
            .0
            .manifest
            .tools
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let root = self.0.root.clone();
        let commands = self.0.manifest.command_tools.clone();
        let native = self.0.native.clone();
        let cancel = tokio_util::sync::CancellationToken::new();
        let stop = cancel.clone();
        if let Some(connection) = self.0.mcp.clone() {
            ctx.effect(move || connection.stop());
        }
        if let Some(cleanup) = native.as_ref().and_then(|backend| backend.on_unmount.clone()) {
            ctx.effect(move || cleanup());
        }
        ctx.effect(move || stop.cancel());
        let ctx_scope = ctx.scope();
        let handler: ToolHandler = Arc::new(move |workspace, name, args| {
            let root = root.clone();
            let commands = commands.clone();
            let native = native.clone();
            let cancel = cancel.clone();
            Box::pin(async move {
                ensure!(!cancel.is_cancelled(), "skill package is stopped");
                if let Some(tool) = commands.iter().find(|tool| tool.name == name) {
                    return command::execute(&root, workspace.root(), tool, args, &cancel).await;
                }
                let tool = native
                    .as_ref()
                    .and_then(|backend| backend.tools.get(&name))
                    .context("native contribution unavailable")?;
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(anyhow::anyhow!("plugin stopped during native tool execution")),
                    result = NATIVE_MOUNT.scope(ctx_scope, (tool.handler)(workspace, name, args)) => result,
                }
            })
        });
        tools.register(&names, handler)?;
        let unregister = tools.clone();
        let owned = self.0.manifest.tools.clone();
        ctx.effect(move || {
            unregister.unregister(&owned.iter().map(String::as_str).collect::<Vec<_>>())
        });
        ctx.provide(&format!("plugin:{}", self.0.manifest.id), Arc::new(()))?;
        let mut current = self.0.clone();
        if let Some(service) = &self.0.manifest.local_service {
            let (port, child) = spawn_local_service(&self.0.root, service)?;
            current.local_service_port = Some(port);
            let child = Arc::new(Mutex::new(Some(child)));
            current.local_service_child = Some(Arc::clone(&child));
            ctx.effect(move || {
                if let Some(mut process) = child.lock().unwrap().take() {
                    let _ = process.kill();
                    let _ = process.wait();
                }
            });
        }
        current.scope = Some(ctx.scope());
        tools
            .packages
            .entries
            .write()
            .unwrap()
            .insert(current.manifest.id.clone(), current);
        let registry = tools.packages.clone();
        let id = self.0.manifest.id.clone();
        let scope = ctx.scope();
        ctx.effect(move || {
            if let Some(package) = registry.entries.write().unwrap().get_mut(&id)
                && package.scope == Some(scope)
            {
                if package.remote.is_some() {
                    crate::server::external_models::registry().unbind(&id);
                }
                package.scope = None;
                package.local_service_port = None;
                package.local_service_child = None;
            }
            crate::server::mcp::notify_tools_changed();
        });
        crate::server::mcp::notify_tools_changed();
        Ok(())
    }
}


pub fn install(runtime: &PluginRuntime, registry: &Registry, path: &Path) -> Result<Value> {
    let _transition = registry.transition.lock().unwrap();
    let package = load(path)?;
    let id = package.manifest.id.clone();
    ensure!(
        !registry.entries.read().unwrap().contains_key(&id),
        "package already installed; use reload"
    );
    let mut config = settings()?;
    let parent = runtime
        .snapshot()
        .into_iter()
        .find(|p| p.id == "skill-packages")
        .context("package service unavailable")?
        .scope;
    let root = package.root.clone();
    let scope = runtime.mount(parent, PackagePlugin(package))?;
    if !config.packages.contains(&root) {
        config.packages.push(root);
    }
    config.enabled.insert(id.clone(), true);
    config.removed.remove(&id);
    if let Err(error) = save_settings(&config) {
        runtime.unmount(scope)?;
        registry.entries.write().unwrap().remove(&id);
        return Err(error);
    }
    Ok(registry.catalog())
}

pub fn reload(runtime: &PluginRuntime, registry: &Registry, id: &str) -> Result<Value> {
    let _transition = registry.transition.lock().unwrap();
    let old = registry
        .entries
        .read()
        .unwrap()
        .get(id)
        .cloned()
        .context("package not found")?;
    let current = reload_package(&old)?;
    ensure!(current.manifest.id == id, "reload cannot change package ID");
    if let Some(scope) = old.scope {
        let parent = runtime
            .snapshot()
            .into_iter()
            .find(|p| p.id == "skill-packages")
            .context("package service unavailable")?
            .scope;
        runtime.unmount(scope)?;
        if let Err(error) = runtime.mount(parent, PackagePlugin(current)) {
            // Restore the last known working contributions, even if on-disk files are invalid now.
            runtime.mount(parent, PackagePlugin(old))?;
            return Err(error);
        }
    } else {
        registry
            .entries
            .write()
            .unwrap()
            .insert(id.to_owned(), current);
    }
    Ok(registry.catalog())
}

pub fn remove(runtime: &PluginRuntime, registry: &Registry, id: &str) -> Result<Value> {
    let _transition = registry.transition.lock().unwrap();
    let old = registry
        .entries
        .read()
        .unwrap()
        .get(id)
        .cloned()
        .context("package not found")?;
    ensure!(
        old.origin == Origin::External,
        "project-owned plugins can be disabled, not removed from the installed package roster"
    );
    let path = registry.settings_path();
    let mut config = settings_at(&path)?;
    config
        .packages
        .retain(|path| path.canonicalize().ok().as_ref() != Some(&old.root));
    config.enabled.remove(id);
    config.remotes.remove(id);
    config.removed.insert(id.to_owned());
    let parent = runtime
        .snapshot()
        .into_iter()
        .find(|p| p.id == "skill-packages")
        .context("package service unavailable")?
        .scope;
    if let Some(scope) = old.scope {
        runtime.unmount(scope)?;
    }
    if let Err(error) = save_settings_at(&path, &config) {
        if old.scope.is_some() {
            runtime.mount(parent, PackagePlugin(old))?;
        }
        return Err(error);
    }
    registry.entries.write().unwrap().remove(id);
    Ok(registry.catalog())
}

pub fn set_enabled(
    runtime: &PluginRuntime,
    registry: &Registry,
    id: &str,
    enabled: bool,
    persist: bool,
) -> Result<Value> {
    let _transition = registry.transition.lock().unwrap();
    let package = registry
        .entries
        .read()
        .unwrap()
        .get(id)
        .cloned()
        .context("package not found")?;
    ensure!(
        enabled || package.origin != Origin::Builtin || !package.manifest.enabled_by_default,
        "内置插件是 Agent 的核心部分，随 Agent 启动，不能停用：{id}"
    );
    let parent = runtime
        .snapshot()
        .into_iter()
        .find(|plugin| plugin.id == "skill-packages")
        .context("skill packages service is not mounted")?
        .scope;
    let mut config = if persist { Some(settings()?) } else { None };
    if enabled && package.scope.is_none() {
        runtime.mount(parent, PackagePlugin(reload_package(&package)?))?;
    }
    if !enabled && let Some(scope) = package.scope {
        runtime.unmount(scope)?;
    }
    if let Some(config) = config.as_mut() {
        config.enabled.insert(id.to_owned(), enabled);
        if let Err(error) = save_settings(config) {
            if enabled && package.scope.is_none() {
                let scope = {
                    registry
                        .entries
                        .read()
                        .unwrap()
                        .get(id)
                        .and_then(|package| package.scope)
                };
                if let Some(scope) = scope {
                    runtime.unmount(scope)?;
                }
            }
            if !enabled && package.scope.is_some() {
                runtime.mount(parent, PackagePlugin(package))?;
            }
            return Err(error.into());
        }
    }
    Ok(registry.catalog())
}

pub async fn call_tool(
    axum::extract::State(state): axum::extract::State<crate::server::agent_service::AgentServiceState>,
    axum::extract::Path((id, name)): axum::extract::Path<(String, String)>,
    axum::Json(args): axum::Json<Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let result = async {
        let catalog = state.tool_catalog.context("tool registry unavailable")?;
        ensure!(crate::server::builtin_plugins::desktop::permission(&name).is_none(), "DESKTOP_TASK_REQUIRED: use an Agent task");
        ensure!(!catalog.packages.is_mcp(&id), "MCP tools must run in an Agent task with its permission policy");
        ensure!(
            catalog.packages.owns_tool(&id, &name),
            "package tool is unavailable"
        );
        ensure!(
            catalog.packages.allows(&name, state.permission_mode, false),
            "permission_denied: {name}"
        );
        catalog.execute(state.workspace, &name, args).await
    }
    .await;
    match result {
        Ok(value) => axum::Json(value).into_response(),
        Err(error) => (
            axum::http::StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":format!("{error:#}")})),
        )
            .into_response(),
    }
}
#[cfg(test)]
pub(crate) fn mount_test_package(runtime: &PluginRuntime, root: &Path) -> Result<ScopeId> {
    let parent = runtime.snapshot().into_iter().find(|p| p.id == "skill-packages")
        .context("package service unavailable")?.scope;
    runtime.mount(parent, PackagePlugin(load(root)?))
}

#[cfg(test)]
pub(crate) fn test_runtime() -> (Arc<PluginRuntime>, Arc<ToolCatalog>) {
    struct Services(Arc<ToolCatalog>);
    impl Plugin for Services {
        fn id(&self) -> &str {
            "skill-packages"
        }
        fn start(&self, ctx: &PluginContext<'_>) -> Result<()> {
            ctx.provide("tools", self.0.clone())?;
            ctx.provide("skill-packages", self.0.packages.clone())
        }
    }
    let runtime = Arc::new(PluginRuntime::new());
    let tools = Arc::new(ToolCatalog::default());
    let parent = runtime
        .mount(crate::server::plugin_runtime::ROOT, Services(tools.clone()))
        .unwrap();
    runtime
        .mount(
            parent,
            PackagePlugin(crate::server::builtin_plugins::packages().unwrap().remove(0)),
        )
        .unwrap();
    (runtime, tools)
}
