//! Thin host facade over the extracted `qa-agent-vm` crate.
//! Registers `ToolRegistry` hooks lazily so the 30k-line JS/TS VM compiles and caches independently.

pub(crate) mod declarations;

#[allow(unused_imports)]
pub use qa_agent_vm::{
    Action, BUILTIN_CONTRACTS, CAPABILITIES, ENTRY, Effect, Expr, Function, Instruction,
    Invocation, Location, MODULE_INIT, Op, Program, Runtime, State, VERSION, runtime,
};

#[allow(unused_imports)]
pub(crate) use serde_json::{Value, json};
#[allow(unused_imports)]
pub(crate) use std::collections::BTreeMap;

pub(crate) fn ensure_host_hooks() {
    qa_agent_vm::register_host_hooks(qa_agent_vm::HostHooks {
        builtin_libraries: crate::tools::tool_registry::ToolRegistry::builtin_libraries,
        qualified_hint: crate::tools::tool_registry::ToolRegistry::qualified_hint,
    });
}

#[allow(dead_code)]
pub fn compile(source: &str) -> anyhow::Result<Program> {
    ensure_host_hooks();
    qa_agent_vm::compile(source)
}

#[allow(dead_code)]
pub fn compile_body(source: &str, entry: &str) -> anyhow::Result<Program> {
    ensure_host_hooks();
    qa_agent_vm::compile_body(source, entry)
}

#[allow(dead_code)]
pub fn compile_entry(source: &str, entry: &str) -> anyhow::Result<Program> {
    ensure_host_hooks();
    qa_agent_vm::compile_entry(source, entry)
}

#[allow(dead_code)]
pub fn compile_with_libraries(
    source: &str,
    libraries: libraries::Libraries,
) -> anyhow::Result<Program> {
    ensure_host_hooks();
    qa_agent_vm::compile_with_libraries(source, libraries)
}

#[allow(dead_code)]
pub fn compile_body_with_scope(
    source: &str,
    entry: &str,
    libraries: libraries::Libraries,
    scope: std::collections::BTreeSet<String>,
) -> anyhow::Result<Program> {
    ensure_host_hooks();
    qa_agent_vm::compile_body_with_scope(source, entry, libraries, scope)
}

#[allow(dead_code)]
pub fn compile_segment(
    source: &str,
    entry: &str,
    libraries: libraries::Libraries,
    scope: std::collections::BTreeSet<String>,
) -> anyhow::Result<Program> {
    ensure_host_hooks();
    qa_agent_vm::compile_segment(source, entry, libraries, scope)
}

#[allow(dead_code)]
pub fn uncalled_functions(source: &str, entry: Option<&str>) -> anyhow::Result<()> {
    ensure_host_hooks();
    qa_agent_vm::uncalled_functions(source, entry)
}

pub(crate) mod libraries {
    #[allow(unused_imports)]
    pub use qa_agent_vm::libraries::{
        Libraries, allows_delegation, catalog, identifier, mcp_tool_name, namespace, public_name,
        reserved, target, valid_namespace,
    };

    pub fn builtin() -> Libraries {
        super::ensure_host_hooks();
        qa_agent_vm::libraries::builtin()
    }
}
