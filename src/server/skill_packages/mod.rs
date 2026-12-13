//! Rust skill/package contributions over the existing scoped plugin runtime.
//! Loading is explicit. No user-text classification or automatic tool selection.
use crate::server::builtin_plugins::ToolCatalog;
use crate::server::plugin_runtime::{PluginRuntime, ScopeId};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

pub(crate) mod command;
mod lifecycle;
mod mcp_client;
pub(crate) mod mcp_packages;
mod registry;
pub(crate) mod remote;
#[cfg(test)]
mod tests;

pub use lifecycle::{
    PackagePlugin, PackagesPlugin, call_tool, install, reload, remove, set_enabled,
};
pub(crate) use lifecycle::{current_native_mount, resolve_package_executable};
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use lifecycle::{mount_test_package, test_runtime};
#[cfg(test)]
#[allow(unused_imports)]
use lifecycle::*;
pub use registry::Registry;
pub(crate) use registry::register_builtin;
use crate::server::plugin_protocol::{Manifest, NativeBackend, Origin, PromptProfile, ToolPermission};

static ROOT_CATALOG: std::sync::OnceLock<RwLock<std::sync::Weak<ToolCatalog>>> =
    std::sync::OnceLock::new();
pub fn bind_root(catalog: &Arc<ToolCatalog>) {
    *ROOT_CATALOG.get_or_init(Default::default).write().unwrap() = Arc::downgrade(catalog);
}
pub fn root_catalog() -> Option<Arc<ToolCatalog>> {
    ROOT_CATALOG.get()?.read().unwrap().upgrade()
}
pub fn root_skills() -> Option<Value> {
    Some(root_catalog()?.packages.skills())
}
pub fn root_read(name: &str) -> Option<Result<Value>> {
    let catalog = root_catalog()?;
    if catalog.packages.entries.read().unwrap().contains_key(name) {
        Some(catalog.packages.read(name))
    } else {
        None
    }
}

#[derive(Clone)]
pub struct Package {
    pub root: PathBuf,
    pub manifest: Manifest,
    pub description: String,
    pub scope: Option<ScopeId>,
    pub origin: Origin,
    pub(super) native: Option<NativeBackend>,
    pub(super) remote: Option<Arc<remote::Connection>>,
    mcp: Option<Arc<mcp_client::Connection>>,
    pub(super) local_service_port: Option<u16>,
    pub(super) local_service_child: Option<Arc<Mutex<Option<std::process::Child>>>>,
}

impl Package {
    pub(super) fn available(&self) -> bool {
        self.scope.is_some() && self.mcp.as_ref().is_none_or(|c| c.connected())
    }
}
pub(super) fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
pub(super) fn load(root: &Path) -> Result<Package> {
    load_with(root, Origin::External, None)
}
pub(crate) fn load_builtin(root: &Path, native: NativeBackend) -> Result<Package> {
    load_with(root, Origin::Builtin, Some(native))
}
pub(super) fn reload_package(package: &Package) -> Result<Package> {
    if package.remote.is_some() || package.mcp.is_some() {
        return Ok(package.clone());
    }
    load_with(&package.root, package.origin, package.native.clone())
}
pub(super) fn strip_skill_frontmatter(raw: &str) -> &str {
    let trimmed = raw.trim_start_matches('\u{feff}');
    let Some(rest) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
    else {
        return raw;
    };
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        if line.trim_end_matches(&['\r', '\n'][..]) == "---" {
            return &rest[offset..];
        }
    }
    raw
}

fn frontmatter(raw: &str) -> Result<Value> {
    let normalized = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let front = normalized
        .strip_prefix("---\n")
        .and_then(|text| text.split_once("\n---"))
        .context("skill requires YAML frontmatter")?
        .0;
    Ok(serde_yaml::from_str(front)?)
}
/// A plugin may omit a skill, but a declared skill must exist and be usable.
pub(super) fn optional_instructions(root: &Path, entry: &str) -> Result<Option<(PathBuf, String)>> {
    if entry.trim().is_empty() {
        return Ok(None);
    }
    let path = crate::tools::file_edit::workspace_path(root, entry)?;
    match std::fs::read_to_string(&path) {
        Ok(body) => {
            ensure!(body.len() <= 128000, "skill body too large");
            ensure!(!body.trim().is_empty(), "declared skill is empty: {entry}");
            Ok(Some((path, body)))
        }
        Err(error) => Err(error).with_context(|| format!("declared skill is unavailable: {entry}")),
    }
}
fn load_with(root: &Path, origin: Origin, native: Option<NativeBackend>) -> Result<Package> {
    let root = root.canonicalize()?;
    let manifest: Manifest = serde_json::from_slice(&std::fs::read(root.join("plugin.json"))?)?;
    ensure!(
        !manifest.id.starts_with("mcp-")
            && manifest.library.as_deref().is_none_or(|lib| !lib.starts_with("mcp_"))
            && !manifest.tools.iter().any(|name| crate::runtime::agent_program::libraries::mcp_tool_name(name)),
        "MCP namespaces and tool names are reserved for configured servers"
    );
    ensure!(
        manifest
            .library
            .as_deref()
        .is_none_or(|library| crate::runtime::agent_program::libraries::valid_namespace(library)
            || (origin == Origin::Builtin && crate::runtime::agent_program::libraries::builtin().contains_key(library))),
        "invalid or reserved plugin library namespace"
    );
    ensure!(
        manifest.version == 1 && identifier(&manifest.id),
        "invalid skill package version or ID"
    );
    let description = if let Some((_, raw)) = optional_instructions(&root, &manifest.skill)? {
        let fields = frontmatter(&raw)?;
        ensure!(
            fields["name"] == manifest.id,
            "skill name must equal package ID"
        );
        fields["description"]
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .context("skill description required")?
            .to_owned()
    } else {
        manifest.title.clone()
    };
    let mut ids = std::collections::BTreeSet::new();
    for page in &manifest.pages {
        ensure!(
            identifier(&page.id) && ids.insert(&page.id),
            "invalid or duplicate page ID"
        );
        ensure!(
            matches!(page.renderer.as_str(), "react" | "html" | "iced"),
            "unsupported page renderer"
        );
        if page.renderer == "iced" {
            ensure!(
                !page.entry.trim().is_empty() && !page.entry.contains('\0'),
                "invalid native UI entry"
            );
            // Validate path stays within package root without failing load if the optional
            // platform binary has not been built/synced yet (soft degradation to Web UI).
            let normalized = page.entry.replace('\\', "/");
            let _ = crate::tools::file_edit::workspace_path(&root, &normalized)?;
        } else if page.renderer == "react" && origin == Origin::Builtin {
            ensure!(
                native
                    .as_ref()
                    .is_some_and(|backend| backend.frontend_entries.contains(&page.entry)),
                "unregistered frontend entry"
            );
        } else {
            if page.renderer == "react" {
                ensure!(
                    matches!(
                        Path::new(&page.entry)
                            .extension()
                            .and_then(|extension| extension.to_str()),
                        Some("js" | "mjs")
                    ),
                    "external frontend entry must be a built JavaScript module"
                );
            }
            ensure!(
                crate::tools::file_edit::workspace_path(&root, &page.entry)?.is_file(),
                "page entry missing"
            );
        }
    }
    ensure!(
        manifest
            .tools
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == manifest.tools.len(),
        "duplicate package tool"
    );
    let commands = manifest
        .command_tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    ensure!(
        commands.len() == manifest.command_tools.len(),
        "duplicate command tool"
    );
    for tool in &manifest.command_tools {
        tool.validate(&root)?;
        ensure!(
            manifest.tools.contains(&tool.name),
            "command tool missing from tools declaration"
        );
        ensure!(
            !crate::server::mcp::tool_definitions()
                .as_array()
                .unwrap()
                .iter()
                .any(|definition| definition["name"] == tool.name),
            "command tool shadows a host tool"
        );
    }
    let prefix = format!("{}__", manifest.id.replace('-', "_"));
    let methods = manifest
        .tools
        .iter()
        .map(|name| name.strip_prefix(&prefix).unwrap_or(name))
        .collect::<std::collections::BTreeSet<_>>();
    ensure!(
        methods.len() == manifest.tools.len(),
        "plugin tools collide after source method normalization"
    );
    ensure!(
        methods
            .iter()
            .all(|method| crate::runtime::agent_program::libraries::identifier(method)),
        "invalid source library method"
    );
    ensure!(
        !manifest
            .tools
            .iter()
            .any(|name| name == crate::runtime::agent_program::declarations::CALL),
        "tool name reserved for library transport"
    );
    for name in &manifest.tools {
        if commands.contains(name.as_str()) {
            continue;
        }
        let tool = native
            .as_ref()
            .and_then(|backend| backend.tools.get(name))
            .context("tool has no registered implementation")?;
        ensure!(
            tool.definition["name"] == *name && tool.definition["inputSchema"]["type"] == "object",
            "invalid native tool definition"
        );
    }
    if let Some(native) = &native {
        ensure!(
            native
                .tools
                .keys()
                .all(|name| manifest.tools.contains(name)),
            "native tool missing from manifest"
        );
    }
    ensure!(
        manifest.inject.iter().all(|key| !key.trim().is_empty())
            && manifest
                .inject
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == manifest.inject.len(),
        "invalid or duplicate service dependency"
    );
    if let Some(service) = &manifest.local_service {
        ensure!(
            !service.program.is_empty()
                && !service.program.contains('\0')
                && service.args.len() <= 64
                && service.args.iter().all(|arg| !arg.contains('\0')),
            "invalid local service configuration"
        );
        if service.program.contains('/') || service.program.contains('\\') {
            ensure!(
                resolve_package_executable(&root, &service.program)?.is_file(),
                "local service executable missing"
            );
        }
    }
    Ok(Package {
        root,
        manifest,
        description,
        scope: None,
        origin,
        native,
        remote: None,
        mcp: None,
        local_service_port: None,
        local_service_child: None,
    })
}
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Settings {
    pub(super) packages: Vec<PathBuf>,
    pub(super) enabled: BTreeMap<String, bool>,
    pub(super) removed: std::collections::BTreeSet<String>,
    pub(super) remotes: BTreeMap<String, remote::Config>,
    /// Optional host-level capability profile override per plugin ID (`"full"` or `"slim"`).
    /// When set to `"slim"`, acts as a hard ceiling that external plugin requests cannot escalate.
    pub(super) prompt_profiles: BTreeMap<String, PromptProfile>,
    /// Optional host-level built-in library allowlist per plugin ID when running in `"slim"` mode
    /// (always combined with `"host"` and `"session"`, and filtered by `page_allows`).
    pub(super) host_libraries: BTreeMap<String, Vec<String>>,
}
pub(super) fn settings_path() -> PathBuf {
    crate::server::ai_proxy::config_path().with_file_name("skill-packages.json")
}
pub(super) fn settings() -> Result<Settings> {
    settings_at(&settings_path())
}
pub(super) fn settings_at(path: &Path) -> Result<Settings> {
    if !path.exists() {
        return Ok(Settings::default());
    }
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

pub(super) fn save_settings(config: &Settings) -> Result<()> {
    save_settings_at(&settings_path(), config)
}
pub(super) fn save_settings_at(path: &Path, config: &Settings) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("settings directory missing")?)?;
    let original = crate::tools::file_edit::snapshot(path)?;
    crate::tools::file_edit::commit(
        path,
        original.as_deref(),
        &serde_json::to_vec_pretty(config)?,
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}
