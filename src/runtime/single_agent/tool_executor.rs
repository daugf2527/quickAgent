//! Runtime boundary for VM tool traps and permission-checked host calls.

use super::{Session, Window, host_tools, tool_proxy};
use crate::runtime::agent_program::{self, libraries::Libraries};
use anyhow::Result;
use serde_json::Value;

pub(super) struct ToolExecutor<'s, 'a> {
    session: &'s Session<'a>,
}

impl<'s, 'a> ToolExecutor<'s, 'a> {
    pub(super) fn new(session: &'s Session<'a>) -> Self {
        Self { session }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn proxy_vm_tool(
        &self,
        libs: &Libraries,
        node: &str,
        step: usize,
        call_id: &str,
        name: &str,
        args: Value,
        allow_shell: bool,
    ) -> Result<(Value, bool)> {
        tool_proxy::proxy_rust_tool(
            self.session,
            libs,
            node,
            step,
            call_id,
            name,
            args,
            allow_shell,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn dispatch_host_call(
        &self,
        node: &str,
        name: &str,
        args: Value,
        call_id: &str,
        allow_shell: bool,
        program_read: bool,
    ) -> Result<Value> {
        host_tools::business_tool_inner(
            self.session,
            node,
            name,
            args,
            call_id,
            allow_shell,
            program_read,
        )
        .await
    }
}

/// Static host library scope available to a compiled JS program / flow library.
pub(crate) fn library_compile_scope(
    s: &Session<'_>,
    w: &Window,
) -> agent_program::libraries::Libraries {
    let allow_shell = s.plugin.is_none()
        && !s.ban_execution
        && s.state.permission_mode != crate::server::agent_service::PermissionMode::ReadOnly
        && w.program_task
            .as_ref()
            .is_none_or(|t| t["role"].as_str() != Some("leaf"));
    let mut libs = agent_program::libraries::builtin();
    if !allow_shell {
        libs.remove("process");
    }
    if let Some(owner) = s.plugin.as_deref() {
        let slim = s.prompt_profile() == crate::server::plugin_protocol::PromptProfile::Slim;
        if slim {
            // Slim profile exposes only `"host"`, `"session"`, and any built-in host
            // libraries explicitly allowed for this plugin alongside its own tool library.
            let extra = s
                .state
                .tool_catalog
                .as_ref()
                .map(|catalog| catalog.packages.host_libraries(owner))
                .unwrap_or_default();
            libs.retain(|name, _| {
                matches!(name.as_str(), "host" | "session") || extra.contains(name.as_str())
            });
        }
        for methods in libs.values_mut() {
            methods.retain(|_, tool| host_tools::page_allows(s, tool));
        }
        libs.retain(|_, methods| !methods.is_empty());
    }
    if let Some(catalog) = s.state.tool_catalog.as_ref() {
        let mut packages = catalog.packages.catalog();
        if let Some(owner) = s.plugin.as_deref() {
            if let Some(entries) = packages.as_array_mut() {
                entries.retain(|package| package["id"] == owner);
            }
        }
        let active = packages
            .as_array()
            .into_iter()
            .flatten()
            .filter(|package| package["enabled"] == true)
            .filter_map(|package| package["id"].as_str().map(str::to_owned))
            .collect::<std::collections::BTreeSet<_>>();
        let plugin_definitions = catalog.packages.tools(&active);
        for (name, methods) in agent_program::libraries::catalog(&plugin_definitions, &packages) {
            if !libs.contains_key(&name) {
                libs.insert(name, methods);
            }
        }
    }
    let mode = s.state.permission_mode;
    if mode == crate::server::agent_service::PermissionMode::ReadOnly {
        // The same map feeds JS imports, SDK declarations, discovery and contracts.
        libs.retain(|_, methods| {
            methods.retain(|_, name| {
                mode.allows(name)
                    && s.state.tool_catalog.as_ref().is_none_or(|catalog| {
                        catalog.packages.allows(name, mode, s.ban_execution)
                    })
            });
            !methods.is_empty()
        });
    }
    if crate::server::builtin_plugins::blueprint::observer::is_observer_session(
        s.state.workspace.root(), &s.scope, s.task,
    ) {
        crate::server::builtin_plugins::blueprint::observer::filter_libraries(&mut libs);
    } else if crate::server::builtin_plugins::blueprint::archivist::is_archivist_session(
        s.state.workspace.root(), &s.scope, s.task,
    ) {
        crate::server::builtin_plugins::blueprint::archivist::filter_libraries(&mut libs);
    }
    libs
}
