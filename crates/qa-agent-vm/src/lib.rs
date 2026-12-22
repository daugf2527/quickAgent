//! A resumable JavaScript runtime for executable orchestration.
//! SWC compiles it to serializable control flow; effects use the normal host tools.
mod builtins;
pub mod compiler;
mod heap;
mod js_collections;
mod js_date;
mod js_functions;
mod js_locale;
mod js_methods;
mod js_value;
pub mod libraries;
mod prelude;
mod promise;
mod resource_handle;
pub mod runtime;
#[cfg(test)]
mod conformance;
#[cfg(test)]
mod tests;
mod values;
mod vm_eval;

pub use compiler::{
    compile, compile_body, compile_body_with_scope, compile_entry, compile_segment,
    compile_with_libraries, uncalled_functions,
};
pub use runtime::{Action, Runtime, State, total_live_vm_bytes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Host-supplied hooks connecting the pure JS/TS VM to the host tool registry.
#[derive(Clone, Copy)]
pub struct HostHooks {
    pub builtin_libraries: fn() -> libraries::Libraries,
    pub qualified_hint: fn(&str) -> Option<String>,
}

static HOST_HOOKS: OnceLock<HostHooks> = OnceLock::new();

/// Register host tool-registry hooks (idempotent; first registration wins).
pub fn register_host_hooks(hooks: HostHooks) {
    let _ = HOST_HOOKS.set(hooks);
}

pub(crate) fn host_builtin_libraries() -> libraries::Libraries {
    if let Some(h) = HOST_HOOKS.get() {
        return (h.builtin_libraries)();
    }
    // Standalone test fallback when `qa-agent-vm` runs without `codex-workspace-mcp`.
    let mut libs = libraries::Libraries::new();
    for (lib, method, tool) in [
        ("process", "exec_command", "exec_command"),
        ("process", "write_stdin", "write_stdin"),
        ("process", "kill_session", "kill_session"),
        ("process", "install_dependencies", "install_dependencies"),
        ("process", "run_project_script", "run_project_script"),
        ("process", "get_project_process", "get_project_process"),
        ("process", "stop_project_process", "stop_project_process"),
        ("process", "run_program", "run_program"),
        ("io", "workspace_info", "workspace_info"),
        ("io", "list", "list_dir"),
        ("io", "stat", "stat_paths"),
        ("io", "copy", "copy_path"),
        ("io", "read", "read_file"),
        ("io", "read_lines", "read_file_lines"),
        ("io", "read_chunk", "read_file_chunk"),
        ("io", "search", "search_text"),
        ("io", "write", "write_file"),
        ("io", "replace", "replace_range"),
        ("io", "edit", "edit_file"),
        ("io", "delete", "delete_path"),
        ("io", "rename", "rename_path"),
        ("io", "mkdir", "create_dir"),
        ("io", "apply_edits", "apply_edits"),
        ("sys", "disk_space", "sys_disk_space"),
        ("sys", "which", "sys_which"),
        ("sys", "listening_ports", "sys_listening_ports"),
        ("sys", "processes", "sys_processes"),
        ("sys", "host_status", "sys_host_status"),
        ("git", "status", "git_status"),
        ("git", "diff", "git_diff"),
        ("git", "log", "git_log"),
        ("git", "blame", "git_blame"),
        ("git", "commit", "git_commit"),
        ("git", "restore", "git_restore"),
        ("verify", "check", "verify_check"),
        ("verify", "test", "verify_test"),
        ("plan", "set", "plan_set"),
        ("plan", "update", "plan_update"),
        ("plan", "add_substeps", "plan_add_substeps"),
        ("http", "probe", "http_probe"),
        ("http", "request", "http_request"),
        ("browser", "open", "browser_open"),
        ("browser", "read", "browser_read"),
        ("browser", "wait", "browser_wait"),
        ("browser", "diagnostics", "browser_diagnostics"),
        ("browser", "network", "browser_network"),
        ("browser", "tabs", "browser_tabs"),
        ("browser", "switch_tab", "browser_switch_tab"),
        ("browser", "hover", "browser_hover"),
        ("browser", "fill", "browser_fill"),
        ("browser", "set_viewport", "browser_set_viewport"),
        ("browser", "scroll", "browser_scroll"),
        ("browser", "click", "browser_click"),
        ("browser", "press_key", "browser_press_key"),
        ("browser", "upload", "browser_upload"),
        ("browser", "screenshot", "browser_screenshot"),
        ("browser", "close", "browser_close"),
        ("vision", "view_image", "view_image"),
        ("vision", "analyze_images", "analyze_images"),
        ("vision", "image_analysis_results", "image_analysis_results"),
        ("vision", "generate_image", "generate_image"),
        ("vision", "register_image", "register_image"),
        ("attachments", "read_attachment", "read_attachment"),
        ("session", "read_session_history", "read_session_history"),
        ("session", "list_sessions", "list_sessions"),
        ("session", "read_asset", "read_asset"),
        ("session", "snapshot", "snapshot"),
        ("session", "diagnostics", "session_diagnostics"),
        ("pricing", "list", "pricing_list"),
        ("pricing", "update", "pricing_update"),
        ("host", "contracts", "read_tool_contracts"),
        ("host", "find_methods", "find_library_methods"),
        ("host", "guide", "read_program_guide"),
        ("host", "list_skills", "list_skills"),
        ("host", "read_skill", "read_skill"),
        ("host", "ask_user", "ask_user"),
    ] {
        libs.entry(lib.to_owned())
            .or_default()
            .insert(method.to_owned(), tool.to_owned());
    }
    libs
}

pub(crate) fn host_qualified_hint(name: &str) -> Option<String> {
    if let Some(h) = HOST_HOOKS.get() {
        return (h.qualified_hint)(name);
    }
    let libs = host_builtin_libraries();
    let mut matches = Vec::new();
    for (lib, methods) in libs {
        for (method, tool) in methods {
            if method == name || tool == name {
                matches.push(format!("{lib}.{method}"));
            }
        }
    }
    matches.sort();
    matches.dedup();
    (matches.len() == 1).then(|| matches.pop().unwrap())
}

pub(crate) fn is_execution_tool(name: &str) -> bool {
    matches!(
        name,
        "run_program"
            | "install_dependencies"
            | "run_project_script"
            | "stop_project_process"
            | "exec_command"
            | "write_stdin"
            | "kill_session"
    )
}

pub(crate) fn uuid_like() -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

pub const VERSION: u32 = 14;
pub(crate) fn js_prototype_global(name: &str) -> bool {
    matches!(
        name,
        "Symbol"
            | "Object"
            | "Function"
            | "Array"
            | "String"
            | "Number"
            | "Boolean"
            | "Date"
            | "RegExp"
            | "Promise"
            | "Map"
            | "Set"
            | "WeakMap"
            | "WeakSet"
            | "URL"
            | "Buffer"
            | "globalThis"
    ) || vm_eval::ERROR_CLASSES.contains(&name)
}
/// Id of the function formed by a program's top-level statements. It is not
/// a JavaScript identifier, so no declared function can take it.
pub const ENTRY: &str = "<module>";
/// A module implementation's top-level statements. Each call of the
/// implementation runs them first, in its module scope, then its entry.
pub const MODULE_INIT: &str = "<module-init>";
// JavaScript has one number type; JSON tool schemas often require integer
// representations. Preserve integral values at the deterministic boundary.
fn number_value(value: f64) -> Value {
    if value.fract() == 0.0 && value >= 0.0 && value < (u64::MAX as f64) {
        json!(value as u64)
    } else if value.fract() == 0.0 && value < 0.0 && value >= (i64::MIN as f64) {
        json!(value as i64)
    } else {
        json!(value)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Location {
    pub line: usize,
    pub column: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Program {
    pub version: u32,
    pub source: String,
    #[serde(default)]
    pub prelude_hash: String,
    pub functions: BTreeMap<String, Function>,
    /// The source uses CommonJS `module` or `exports` without declaring them:
    /// the runtime provides both, as Node does for every module.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commonjs: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Function {
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub virtual_task: bool,
    /// A `@virtual` function that contains real executable JavaScript before
    /// its trailing AI fallback; enters its JS frame instead of short-circuiting.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial_virtual: bool,
    /// Host-resolved first virtual layer: author/reuse its code per contract.
    /// The @module source marker also sets this bit. The second layer
    /// runs a focused AI tool loop instead.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub module_task: bool,
    /// True only when the source explicitly used `@module` (never `@virtual`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub explicit_module: bool,
    /// Outer variables a virtual function's contract names with `@uses`: its
    /// closure, read in the scope where it is declared when it is called.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    /// Authorized tools for a second-layer virtual. First-layer declarations
    /// are resolved to code by the host rather than using this tool scope.
    #[serde(default)]
    pub leaf_tools: Option<Vec<String>>,
    /// The third-party libraries the source declaring a `@virtual` requires:
    /// their methods join its tools when it is called.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leaf_libraries: Vec<String>,
    /// The libraries a `@virtual` names with `@uses`: only their instructions
    /// come into its context.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    pub params: Vec<String>,
    /// Ordinary functions expose their actual call arguments through the
    /// array-like `arguments` binding. Arrows inherit the outer binding.
    #[serde(default)]
    pub arguments_object: bool,
    /// Index of the final rest parameter, if present.
    #[serde(default)]
    pub rest_parameter: Option<usize>,
    /// Non-simple parameters initialize in a separate environment.
    #[serde(default)]
    pub parameter_scope: bool,
    #[serde(default)]
    pub parameter_lexical: Vec<String>,
    /// Hoisted `var` names, undefined on entry.
    #[serde(default)]
    pub vars: Vec<String>,
    /// let/const names of the body's top level, in their dead zone on entry.
    #[serde(default)]
    pub lexical: Vec<String>,
    /// The top-level flow: its frame runs in the module environment itself.
    #[serde(default)]
    pub module: bool,
    #[serde(default)]
    pub is_async: bool,
    #[serde(default)]
    pub is_generator: bool,
    #[serde(default)]
    pub lexical_this: bool,
    #[serde(default)]
    pub length: usize,
    #[serde(default)]
    pub constructable: bool,
    /// A named function expression sees its own name inside its body.
    #[serde(default)]
    pub self_name: Option<String>,
    pub code: Vec<Instruction>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instruction {
    pub at: Location,
    pub op: Op,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Op {
    /// Assign a compiler temporary, or an existing variable through the scope chain.
    Set(String, Expr),
    /// Initialize a let/const/var binding and end its dead zone.
    Declare(String, Expr),
    /// Enter a block scope whose let/const names start in their dead zone.
    EnterScope(Vec<String>),
    /// Enter the body environment after non-simple parameter initialization.
    EnterFunctionBody,
    LeaveScope,
    /// Fresh per-iteration copy of the current scope for `for (let …)`.
    CopyScope,
    SetMember { object: Expr, key: Expr, value: Expr },
    Effect(Option<String>, Effect),
    Append {
        target: String,
        items: Vec<Expr>,
        destination: String,
    },
    Await { value: Expr, destination: String },
    /// Parameter initializers run at call time; the body starts on first next().
    GeneratorStart,
    Yield { value: Expr, destination: String, return_target: usize, delegated: bool },
    Return(Expr),
    Branch(Expr, usize),
    Jump(usize),
    ForNext {
        items: String,
        index: String,
        item: String,
        end: usize,
    },
    Catch {
        target: usize,
        name: String,
    },
    EndCatch,
    Throw(Expr),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Expr {
    Undefined,
    Value(Value),
    Utf16(Vec<u16>),
    Variable(String),
    Array(Vec<Expr>),
    Object(Vec<(String, Expr)>),
    Member(Box<Expr>, Box<Expr>),
    // Pure expressions are deterministic. Calls are lowered to durable effects.
    Binary(String, Box<Expr>, Box<Expr>),
    Unary(String, Box<Expr>),
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
    Stringify(Box<Expr>),
    StringMethod(Box<Expr>, String, Vec<Expr>),
    // Preserve the serialized variant name for existing program snapshots;
    // the built-ins are now implemented directly in Rust.
    NodeBuiltin(String, Vec<Expr>),
    Template(Vec<Expr>),
    ParseJson(Box<Expr>),
    RegExp(Vec<Expr>),
    /// A closure over the current scope for the function with this id.
    Function(String),
    /// A built-in function or tool as a value: "String", "Math.max", "tool:read_file".
    Native(String),
    Intrinsic(String),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Invocation {
    pub callee: Expr,
    pub receiver: Expr,
    pub args: Expr,
    #[serde(default)]
    pub label: Option<Expr>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Effect {
    /// A captured function reference plus its receiver, evaluated before args.
    Invoke(Box<Invocation>),
    Construct(Box<Invocation>),
    PromiseCreate { reject: bool, value: Expr },
    PromiseConstruct { executor: Expr },
    /// `require("ppt")`: the host links a library when this runs.
    Require(String),
    /// Dynamic `require(name)`: evaluate the name, then ask the host to link it.
    RequireValue(Expr),
    Tool(String, Vec<Expr>),
    ParallelReads(Vec<(String, Vec<Expr>)>),
    ParallelReadMap {
        name: String,
        items: Expr,
        parameter: String,
        args: Vec<Expr>,
    },
    Call(String, Vec<Expr>),
    Fork(String, Vec<Expr>),
    Join(Vec<Expr>),
    Task {
        name: String,
        description: String,
        input: Expr,
    },
    /// Call a function value: a closure, a built-in or a tool.
    Dynamic { callee: Expr, args: Vec<Expr> },
    /// Internal prelude call using an array of arguments.
    Apply { callee: Expr, args: Expr },
    /// A method call with a computed name and an array of arguments.
    DynamicMethodApply { receiver: Expr, name: Expr, args: Expr },
    /// A method call whose arguments are supplied in an array.
    MethodApply { receiver: Expr, name: String, args: Expr, #[serde(default)] ignore_property: bool },
    /// `receiver.name(args)`: a function-valued property, else a built-in method.
    Method {
        receiver: Expr,
        name: String,
        args: Vec<Expr>,
    },
}

#[cfg(test)]
pub const SKILL: &str = include_str!("../../../skills/task-program/SKILL.md");
/// Add a workaround only where an equivalent runtime operation is known.
fn unsupported_builtin(name: &str) -> String {
    let hint = match name {
        "TextEncoder.encodeInto" => " Use new TextEncoder().encode(text) to get a new UTF-8 byte array; in-place encoding is unavailable.",
        "TextDecoder" | "TextDecoder.decode" | "TextDecoderStream" => " UTF-8 decoding from byte arrays is unavailable; Buffer.from only encodes strings here.",
        "Buffer.alloc" | "Buffer.allocUnsafe" => " Buffer objects are unavailable; Buffer.from(text, 'utf8') produces a byte array from a string.",
        "URL.parse" | "URL.canParse" | "url.resolve" => " Use new URL(input, base) to parse or resolve a URL; invalid inputs throw.",
        name if name.starts_with("url.") => " For URL parsing, use new URL(input, base).",
        name if name.starts_with("path.") => " Supported path operations: join, resolve, relative, normalize, dirname, basename, extname, and isAbsolute.",
        "require" | "require.resolve" => " Use require(name) with one library name to load it dynamically.",
        _ => "",
    };
    format!("unsupported built-in {name} in the flow runtime.{hint}")
}
pub const CAPABILITIES: &str = include_str!("../../../prompts/flow_capabilities.md");
pub const BUILTIN_CONTRACTS: &str = include_str!("../../../prompts/flow_builtin_contracts.d.ts");
