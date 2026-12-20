//! Host bridge for out-of-crate builtin plugins (such as `qa-plugin-design`).
//! Keeping heavy domain plugins in sibling crates lets them depend on `codex-workspace-mcp`
//! and their own engine crates (e.g. `rust-design`) without forcing the core backend to
//! recompile whenever the painting/design engine changes.

use anyhow::{Result, bail};
use serde_json::Value;
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, OnceLock},
};
use tokio_util::sync::CancellationToken;

pub use crate::media::image_generation::{MaskedEditOutput, edit_with_mask};
pub use crate::media::visual_artifacts::{self, VisualContext};
pub use crate::server::agent_service::{AgentServiceState, PermissionMode};
pub use crate::server::builtin_plugins::{ToolCatalog, ToolHandler};
pub use crate::server::plugin_protocol::{NativeContributions, NativeTool, ToolPermission};
pub use crate::server::plugin_runtime::{Plugin, PluginContext, PluginRuntime, ROOT};
pub use crate::server::skill_packages::{Package, PackagePlugin};
pub use crate::tools::{Workspace, file_edit};

pub fn resources_root() -> PathBuf {
    crate::resources::root()
}

pub fn load_builtin_static(
    root: &Path,
    contributions: Arc<NativeContributions>,
) -> Result<Package> {
    crate::server::skill_packages::load_builtin(root, contributions)
}

pub fn poll_studio_actions(plugin_id: &str, after_seq: u64) -> (u64, Vec<Value>) {
    crate::server::ai_proxy::poll_studio_actions(plugin_id, after_seq)
}

pub fn agent_libraries_catalog(
    definitions: &[Value],
    packages_catalog: &Value,
) -> std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>> {
    crate::runtime::agent_program::libraries::catalog(definitions, packages_catalog)
}

#[derive(Clone)]
pub struct DesignVisualScope {
    pub state_root: PathBuf,
    pub visual: VisualContext,
}

tokio::task_local! {
    static DESIGN_VISUAL_SCOPE: DesignVisualScope;
}

pub fn is_design_tool(name: &str) -> bool {
    name.starts_with("design__")
}

pub async fn scoped_design_visual<F: Future>(
    state_root: PathBuf,
    visual: VisualContext,
    call: F,
) -> F::Output {
    DESIGN_VISUAL_SCOPE
        .scope(DesignVisualScope { state_root, visual }, call)
        .await
}

pub fn current_design_visual_scope() -> Option<DesignVisualScope> {
    DESIGN_VISUAL_SCOPE.try_with(Clone::clone).ok()
}

pub type DesignGenerativeFillFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>>;

pub type DesignGenerativeFillFn = for<'a> fn(
    &'a AgentServiceState,
    &'a Workspace,
    &'a Value,
    &'a CancellationToken,
) -> DesignGenerativeFillFuture<'a>;

#[derive(Clone, Copy)]
pub struct DesignPluginHooks {
    pub package: fn() -> Result<Package>,
    pub generative_fill: DesignGenerativeFillFn,
}

static DESIGN_HOOKS: OnceLock<DesignPluginHooks> = OnceLock::new();

/// Register the `qa-plugin-design` hooks once during desktop/bridge startup.
/// Subsequent calls are harmless no-ops.
pub fn register_design_plugin(hooks: DesignPluginHooks) {
    let _ = DESIGN_HOOKS.set(hooks);
}

pub(crate) fn design_plugin_hooks() -> Option<&'static DesignPluginHooks> {
    DESIGN_HOOKS.get()
}

pub(crate) async fn run_design_generative_fill(
    state: &AgentServiceState,
    workspace: &Workspace,
    args: &Value,
    cancel: &CancellationToken,
) -> Result<Value> {
    let Some(hooks) = design_plugin_hooks() else {
        bail!("design plugin is not registered in this host process");
    };
    (hooks.generative_fill)(state, workspace, args, cancel).await
}
