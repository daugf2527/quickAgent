//! In-memory package and MCP server registry, catalog projections, and host policy lookups.

use super::lifecycle::{resolve_native_ui_entry, spawn_local_service};
use super::{
    Package, PackagePlugin, mcp_packages, optional_instructions, reload_package, remote,
    settings_at, settings_path, strip_skill_frontmatter,
};
use crate::server::builtin_plugins::ToolCatalog;
use crate::server::plugin_protocol::{Origin, PromptProfile, ToolPermission};
use crate::server::plugin_runtime::{PluginContext, ScopeId};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
#[cfg(test)]
use super::load;
#[cfg(test)]
use std::path::Path;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};

#[derive(Default)]
pub struct Registry {
    pub(super) entries: RwLock<BTreeMap<String, Package>>,
    pub(super) mcp_servers: RwLock<BTreeMap<String, Arc<mcp_packages::Server>>>,
    pub transition: Mutex<()>,
    #[cfg(test)]
    test_settings_path: std::sync::OnceLock<PathBuf>,
}
impl Registry {
    pub(super) fn settings_path(&self) -> PathBuf {
        #[cfg(test)]
        if let Some(path) = self.test_settings_path.get() {
            return path.clone();
        }
        settings_path()
    }

    #[cfg(test)]
    pub(crate) fn use_test_settings_path(&self, path: PathBuf) {
        self.test_settings_path.set(path).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn mount_test_manifest(&self, path: &Path) -> String {
        let mut package = load(path).unwrap();
        package.scope = Some(99);
        let id = package.manifest.id.clone();
        self.entries.write().unwrap().insert(id.clone(), package);
        id
    }

    pub fn is_remote(&self, id: &str) -> bool {
        self.entries
            .read()
            .unwrap()
            .get(id)
            .is_some_and(|p| p.remote.is_some())
    }
    pub fn declares_tool(&self, name: &str) -> bool {
        self.entries
            .read()
            .unwrap()
            .values()
            .any(|package| package.manifest.tools.iter().any(|tool| tool == name))
    }
    pub fn skills(&self) -> Value {
        json!(
            self.entries
                .read()
                .unwrap()
                .values()
                .filter(|package| package.scope.is_some() && package.mcp.is_none())
                .map(
                    |package| json!({"name":package.manifest.id,"description":package.description})
                )
                .collect::<Vec<_>>()
        )
    }
    pub fn owns_tool(&self, id: &str, name: &str) -> bool {
        self.entries.read().unwrap().get(id).is_some_and(|package| {
            package.scope.is_some() && package.manifest.tools.iter().any(|tool| tool == name)
        })
    }
    /// Return the exact enabled plugin ID that declares `name` (handles IDs containing `_` cleanly).
    pub fn tool_owner(&self, name: &str) -> Option<String> {
        self.entries.read().unwrap().values().find_map(|package| {
            (package.scope.is_some() && package.manifest.tools.iter().any(|tool| tool == name))
                .then(|| package.manifest.id.clone())
        })
    }
    pub fn builtin_tool(&self, name: &str) -> bool {
        self.entries.read().unwrap().values().any(|package| package.scope.is_some()
            && package.origin == Origin::Builtin && package.manifest.tools.iter().any(|tool| tool == name))
    }
    /// When an enabled plugin declares `name` with `"executor": "page"`, the
    /// name its page knows the tool by (without the host's `plugin_id__` prefix):
    /// the plugin's page runs it, not the host or the plugin's service.
    pub fn page_tool(&self, name: &str) -> Option<String> {
        self.entries.read().unwrap().values().find_map(|package| {
            let declared = package.scope.is_some()
                && package.native.as_ref().is_some_and(|native| {
                    native
                        .tools
                        .get(name)
                        .is_some_and(|tool| tool.definition["executor"] == "page")
                });
            declared.then(|| {
                let prefix = format!("{}__", package.manifest.id.replace('-', "_"));
                name.strip_prefix(&prefix).unwrap_or(name).to_owned()
            })
        })
    }
    pub fn host_prompt_profile(&self, id: &str) -> Option<PromptProfile> {
        settings_at(&self.settings_path())
            .ok()
            .and_then(|s| s.prompt_profiles.get(id).copied())
    }

    pub fn manifest_prompt_profile(&self, id: &str) -> Option<PromptProfile> {
        self.entries
            .read()
            .unwrap()
            .get(id)
            .and_then(|package| package.manifest.prompt_profile)
    }

    pub fn host_libraries(&self, id: &str) -> std::collections::BTreeSet<String> {
        let host = settings_at(&self.settings_path())
            .ok()
            .and_then(|s| s.host_libraries.get(id).cloned());
        let manifest = self
            .entries
            .read()
            .unwrap()
            .get(id)
            .and_then(|package| package.manifest.host_libraries.clone());
        host.or(manifest).unwrap_or_default().into_iter().collect()
    }

    /// Resolve effective capability profile for a plugin session.
    /// Precedence:
    /// 1. Host `skill-packages.json` `"slim"` lock (hard ceiling: plugin requests cannot escalate to `"full"`).
    /// 2. Explicit `create` request override (`requested`, when not blocked by host `"slim"` lock).
    /// 3. Host `skill-packages.json` `"full"` override.
    /// 4. Plugin manifest `prompt_profile` declaration.
    /// 5. Default `PromptProfile::Full` (zero breaking change).
    pub fn resolve_prompt_profile(
        &self,
        id: &str,
        requested: Option<PromptProfile>,
    ) -> PromptProfile {
        let host = self.host_prompt_profile(id);
        if host == Some(PromptProfile::Slim) {
            return PromptProfile::Slim;
        }
        if let Some(req) = requested {
            return req;
        }
        if let Some(host_profile) = host {
            return host_profile;
        }
        self.manifest_prompt_profile(id).unwrap_or(PromptProfile::Full)
    }

    /// Read a plugin's `SKILL.md` body for inlining into a `"slim"` session's pinned system prompt.
    pub fn inline_skill_body(&self, id: &str) -> Option<String> {
        let package = self.entries.read().unwrap().get(id).cloned()?;
        if !package.available() || package.mcp.is_some() {
            return None;
        }
        let raw = if let Some(remote) = &package.remote {
            remote.skill.clone()
        } else {
            optional_instructions(&package.root, &package.manifest.skill)
                .ok()
                .flatten()
                .map(|(_, body)| body)?
        };
        let body = strip_skill_frontmatter(&raw).trim();
        (!body.is_empty()).then(|| body.to_owned())
    }

    pub fn catalog(&self) -> Value {
        json!(self.entries.read().unwrap().values().map(|package|{
            let pages: Vec<Value> = package.manifest.pages.iter().map(|page| {
                let available = if page.renderer == "iced" {
                    resolve_native_ui_entry(&package.root, &page.entry)
                        .ok()
                        .flatten()
                        .is_some()
                } else {
                    true
                };
                json!({
                    "id": page.id,
                    "title": page.title,
                    "entry": page.entry,
                    "renderer": page.renderer,
                    "available": available,
                })
            }).collect();
            json!({
                "id":package.manifest.id,"name":package.manifest.id,"title":package.manifest.title,"library":package.manifest.library,
                "description":package.description,"enabled":package.available(),"toggleable":package.origin != Origin::Builtin || !package.manifest.enabled_by_default,"scope":package.scope,"has_skill":!package.manifest.skill.trim().is_empty(),
                "prompt_profile":self.resolve_prompt_profile(&package.manifest.id, None),
                "host_libraries":self.host_libraries(&package.manifest.id),
                "tools":package.manifest.tools,"mcp":package.mcp.is_some(),"pages":pages,"package_root":package.root,"origin":package.origin,"inject":package.manifest.inject,"remote":package.remote.is_some(),
            })
        }).collect::<Vec<_>>())
    }
    pub fn read(&self, name: &str) -> Result<Value> {
        let package = self
            .entries
            .read()
            .unwrap()
            .get(name)
            .cloned()
            .context("skill package not found")?;
        ensure!(package.mcp.is_none(), "MCP tools are available only in Agent tasks");
        ensure!(package.scope.is_some(), "skill package is disabled");
        if let Some(remote) = &package.remote {
            return Ok(
                json!({"skill":name,"content":remote.skill,"tools":package.manifest.tools,"activation_scope":"conversation","package_scope":package.scope}),
            );
        }
        let current = reload_package(&package)?;
        ensure!(
            serde_json::to_value(&current.manifest)? == serde_json::to_value(&package.manifest)?,
            "package manifest changed; reload it before loading"
        );
        let instructions = optional_instructions(&package.root, &package.manifest.skill)?;
        let (source, content) = instructions
            .map(|(path, body)| (Some(path), body))
            .unwrap_or_default();
        Ok(
            json!({"skill":name,"content":content,"tools":package.manifest.tools,"source":source,
            "content_hash":crate::index::symbol_description::content_hash(content.as_bytes()),"activation_scope":"conversation","package_scope":package.scope}),
        )
    }

    pub fn attachment_extensions(&self, name: &str) -> Result<Vec<String>> {
        let entries = self.entries.read().unwrap();
        let package = entries.get(name).context("plugin unavailable")?;
        ensure!(package.scope.is_some(), "plugin disabled");
        Ok(package
            .manifest
            .attachment_extensions
            .clone()
            .unwrap_or_default())
    }
    /// Packages whose tools are available: every enabled one.
    #[cfg(test)]
    pub fn enabled(&self) -> std::collections::BTreeSet<String> {
        self.entries
            .read()
            .unwrap()
            .values()
            .filter(|package| package.scope.is_some())
            .map(|package| package.manifest.id.clone())
            .collect()
    }
    pub fn tools(&self, active: &std::collections::BTreeSet<String>) -> Vec<Value> {
        let installed = self.entries.read().unwrap();
        active.iter().filter_map(|id|installed.get(id)).filter(|package|package.available())
            .flat_map(Self::definitions)
            .map(|tool|json!({"type":"function","function":{"name":tool["name"],"description":tool["description"],"parameters":tool["inputSchema"],"outputSchema":tool["outputSchema"],"mcpOutputSchema":tool["mcpOutputSchema"]}})).collect()
    }
    fn definitions(package: &Package) -> Vec<Value> {
        package
            .manifest
            .tools
            .iter()
            .filter_map(|name| {
                if let Some(tool) = package
                    .manifest
                    .command_tools
                    .iter()
                    .find(|tool| &tool.name == name)
                {
                    Some(tool.definition())
                } else {
                    package
                        .native
                        .as_ref()?
                        .tools
                        .get(name)
                        .map(|tool| tool.definition.clone())
                }
            })
            .collect()
    }
    pub fn allows(
        &self,
        name: &str,
        mode: crate::server::agent_service::PermissionMode,
        ban_execution: bool,
    ) -> bool {
        let entries = self.entries.read().unwrap();
        for package in entries.values() {
            if package
                .manifest
                .command_tools
                .iter()
                .any(|tool| tool.name == name)
            {
                return ToolPermission::Execution.allows(mode, ban_execution);
            }
            if let Some(tool) = package
                .native
                .as_ref()
                .and_then(|backend| backend.tools.get(name))
            {
                return tool.permission.allows(mode, ban_execution);
            }
        }
        mode.allows(name)
    }
    pub fn scopes(&self, active: &std::collections::BTreeSet<String>) -> BTreeMap<String, ScopeId> {
        let entries = self.entries.read().unwrap();
        active
            .iter()
            .filter_map(|id| Some((id.clone(), entries.get(id)?.scope?)))
            .collect()
    }
    pub fn valid_active(
        &self,
        active: &std::collections::BTreeSet<String>,
        scopes: &BTreeMap<String, ScopeId>,
    ) -> std::collections::BTreeSet<String> {
        let current = self.scopes(active);
        active
            .iter()
            .filter(|id| current.get(*id).is_some() && current.get(*id) == scopes.get(*id))
            .cloned()
            .collect()
    }
    pub fn page(&self, id: &str, page_id: &str, resource: Option<&str>) -> Result<PathBuf> {
        let package = self
            .entries
            .read()
            .unwrap()
            .get(id)
            .cloned()
            .context("package not found")?;
        ensure!(package.scope.is_some(), "package is disabled");
        let page = package
            .manifest
            .pages
            .iter()
            .find(|page| page.id == page_id)
            .context("page not found")?;
        ensure!(
            page.renderer != "iced",
            "native Iced pages are launched via open-native-ui, not served over HTTP"
        );
        ensure!(
            page.renderer == "html" || package.origin == Origin::External,
            "project frontend contributions are served by the shared frontend build"
        );
        let entry = crate::tools::file_edit::workspace_path(&package.root, &page.entry)?;
        if let Some(resource) = resource {
            Ok(crate::tools::file_edit::workspace_path(
                entry.parent().context("page has no directory")?,
                resource,
            )?)
        } else {
            Ok(entry)
        }
    }
    pub fn remote(&self, id: &str) -> Result<Arc<remote::Connection>> {
        let entries = self.entries.read().unwrap();
        let package = entries.get(id).context("plugin not found")?;
        ensure!(package.scope.is_some(), "plugin disabled");
        package.remote.clone().context("not a remote plugin")
    }
    #[cfg(test)]
    pub(crate) fn set_test_local_service_port(&self, id: &str, port: u16) {
        self.entries.write().unwrap().get_mut(id).unwrap().local_service_port = Some(port);
    }

    pub fn local_service_port(&self, id: &str) -> Result<u16> {
        let needs_respawn = {
            let entries = self.entries.read().unwrap();
            let package = entries.get(id).context("plugin not found")?;
            ensure!(package.scope.is_some(), "plugin disabled");
            if let Some(child_arc) = &package.local_service_child {
                let mut guard = child_arc.lock().unwrap_or_else(|e| e.into_inner());
                let exited = match guard.as_mut() {
                    Some(child) => child.try_wait().ok().flatten().is_some(),
                    None => true,
                };
                if !exited {
                    return package
                        .local_service_port
                        .context("plugin has no running local service");
                }
                true
            } else {
                return package
                    .local_service_port
                    .context("plugin has no running local service");
            }
        };
        if needs_respawn {
            let mut entries = self.entries.write().unwrap();
            let package = entries.get_mut(id).context("plugin not found")?;
            ensure!(package.scope.is_some(), "plugin disabled");
            if let Some(child_arc) = &package.local_service_child {
                let mut guard = child_arc.lock().unwrap_or_else(|e| e.into_inner());
                let exited = match guard.as_mut() {
                    Some(child) => child.try_wait().ok().flatten().is_some(),
                    None => true,
                };
                if exited {
                    let service = package
                        .manifest
                        .local_service
                        .as_ref()
                        .context("plugin has no local service configuration")?;
                    let (port, child) = spawn_local_service(&package.root, service)?;
                    *guard = Some(child);
                    package.local_service_port = Some(port);
                    tracing::info!(plugin = id, port, "respawned exited plugin local service");
                }
            }
            return package
                .local_service_port
                .context("plugin has no running local service");
        }
        unreachable!()
    }
    /// Return `(plugin_id, pid, port)` for all live managed plugin local-service subprocesses.
    pub fn running_local_services(&self) -> Vec<(String, u32, Option<u16>)> {
        let entries = self.entries.read().unwrap();
        let mut out = Vec::new();
        for (id, package) in entries.iter() {
            if package.scope.is_none() {
                continue;
            }
            let Some(child_arc) = &package.local_service_child else {
                continue;
            };
            let mut guard = child_arc.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(child) = guard.as_mut() {
                if child.try_wait().ok().flatten().is_none() {
                    out.push((id.clone(), child.id(), package.local_service_port));
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn remote_page(
        &self,
        id: &str,
        page: &str,
    ) -> Result<Option<(Arc<remote::Connection>, String)>> {
        let entries = self.entries.read().unwrap();
        let package = entries.get(id).context("plugin not found")?;
        ensure!(package.scope.is_some(), "plugin disabled");
        let entry = package
            .manifest
            .pages
            .iter()
            .find(|p| p.id == page)
            .context("page not found")?;
        Ok(package
            .remote
            .clone()
            .map(|remote| (remote, entry.entry.clone())))
    }

    /// Resolve the package root and executable path for an enabled plugin's `renderer: "iced"` page.
    pub fn native_ui_program(&self, id: &str, page_id: Option<&str>) -> Result<(PathBuf, PathBuf)> {
        let entries = self.entries.read().unwrap();
        let package = entries.get(id).context("plugin not found")?;
        ensure!(package.scope.is_some(), "plugin disabled");
        let page = package
            .manifest
            .pages
            .iter()
            .find(|p| p.renderer == "iced" && page_id.is_none_or(|wanted| p.id == wanted))
            .context("native Iced UI page not found")?;
        let program = resolve_native_ui_entry(&package.root, &page.entry)?
            .with_context(|| format!("native Iced UI binary missing: {}", page.entry))?;
        Ok((
            crate::tools::file_edit::strip_verbatim_prefix(&package.root),
            program,
        ))
    }
}

pub(crate) fn register_builtin(ctx: &PluginContext<'_>, tools: &ToolCatalog, package: Package, enabled: Option<bool>) -> Result<()> {
    let mount = package.manifest.enabled_by_default || enabled == Some(true);
    tools.packages.entries.write().unwrap().insert(package.manifest.id.clone(), package.clone());
    if mount { ctx.mount(PackagePlugin(package))?; }
    Ok(())
}
