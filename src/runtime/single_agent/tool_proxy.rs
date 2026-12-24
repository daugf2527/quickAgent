//! Rust host-tool proxy for Context-as-Code v2:
//! dispatches JS host-library traps (`io.*`, `git.*`, `process.*`, `host.*`, `session.*`, ...)
//! into Rust `host_tools` and built-in handlers, records durable `tool/call` & `tool/result`
//! events, and automatically archives `> 24KB` material results into content-addressed assets.

use super::{Session, append_event, context_doc, host_tools, tool_executor::ToolExecutor};
use crate::runtime::agent_program;
use anyhow::{Result, ensure};
use serde_json::{Value, json};

/// Forwards only backend-native category and date filters without injecting `_edition_scope`.
/// Single-code `standards/resolve` locks caused deadlocks on multi-standard and out-of-library queries;
/// rag-go enforces abolished/upcoming/historical gating natively.
fn apply_edition_passthrough(tool_name: &str, policy: &Value, args: &mut Value) -> Result<(), &'static str> {
    if let Some(categories) = policy.get("standard_categories") {
        if !args.is_object()
            || args["action"] == "outline"
            || (matches!(tool_name, "查询知识图谱" | "rag_v2_kg_query")
                && policy.get("mode").is_none())
        {
            return Err("请用检索知识库按原题标准类别检索原件");
        }
        args["standard_categories"] = categories.clone();
    }
    if let Some(day) = policy
        .get("as_of_date")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        let is_graph = matches!(tool_name, "查询知识图谱" | "rag_v2_kg_query");
        let action = args.get("action").and_then(Value::as_str);
        let accepts_date = is_graph
            || action.is_none()
            || action == Some("search")
            || (action == Some("explore")
                && matches!(
                    args.get("engine").and_then(Value::as_str),
                    None | Some("rag" | "image")
                ));
        if accepts_date
            && args
                .get("as_of_date")
                .and_then(Value::as_str)
                .is_none_or(|cur| cur.trim().is_empty())
        {
            args["as_of_date"] = json!(day);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn proxy_rust_tool(
    s: &Session<'_>,
    libs: &agent_program::libraries::Libraries,
    node: &str,
    step: usize,
    call_id: &str,
    tool_name: &str,
    mut args: Value,
    allow_shell: bool,
) -> Result<(Value, bool)> {
    if tool_name == "list_dir" && s.plugin.is_none()
        && args["workspace_root"].is_null()
        && args["path"].as_str().is_some_and(is_chat_root_alias)
        && crate::context::session_browser::is_general_chat(s.state.workspace.root(), s.task)?
    {
        let root = crate::context::session_browser::task_workspace(s.state.workspace.root(), s.task)?;
        normalize_chat_listing(&root, &mut args);
    }
    if tool_name == "edit_file" {
        normalize_edit_file_args(&mut args);
    }
    let mut intercepted_comment_citations: Vec<String> = Vec::new();
    let edition_binding: Option<Value> = None;
    if matches!(tool_name, "检索知识库" | "查询知识图谱" | "rag_v2_search" | "rag_v2_kg_query") {
        match super::edition_policy::from_turn(s, &args) {
            Ok(Some(policy)) => {
                if let Err(msg) = apply_edition_passthrough(tool_name, &policy, &mut args) {
                    return Ok((json!({"error": msg, "block_auto_signoff": true}), true));
                }
            }
            Ok(None) => {}
            Err(e) => return Ok((json!({"error": e.to_string(),"block_auto_signoff":true}),true)),
        }
    }
    if matches!(tool_name, "修订Word文档" | "docx_track_changes") {
        let checks = match super::skill_review::load_checks(s, true) {
            Ok(rows) => rows,
            Err(err) => {
                tracing::error!(
                    task = %s.task,
                    turn = s.turn,
                    tool = tool_name,
                    error = %err,
                    "Failed to load engineering/check receipts; failing closed for docx comment citation guard"
                );
                return Ok((
                    json!({
                        "error": format!("CITATION_GUARD_DB_ERROR: {err:#}"),
                        "block_auto_signoff": true
                    }),
                    true,
                ));
            }
        };
        if let Some(revs) = args.get_mut("revisions").and_then(Value::as_array_mut) {
            for rev in revs.iter_mut() {
                if let Some(raw_c) = rev.get("comment").and_then(Value::as_str)
                    && !raw_c.is_empty()
                {
                    let mut comment = raw_c.to_owned();
                    let bad =
                        super::question_evidence::render_human_citations(&mut comment, &checks);
                    if !bad.is_empty() {
                        tracing::warn!(
                            task = %s.task,
                            turn = s.turn,
                            tool = tool_name,
                            count = bad.len(),
                            bad_ids = ?bad,
                            "Intercepted unverified chunk citations in docx revision comment"
                        );
                        intercepted_comment_citations.extend(bad);
                    }
                    if comment != raw_c {
                        rev["comment"] = json!(comment);
                    }
                }
            }
        }
    }
    let call_seq = append_event(
        s,
        "tool/call",
        json!({
            "actor": "agent",
            "turn": s.turn,
            "step": step,
            "flowNodeId": node,
            "callId": call_id,
            "name": tool_name,
            "arguments": args.to_string(),
        }),
        false,
    )
    .await?;

    let args_snapshot = args.clone();
    // Local provenance only. Never forward question numbers as backend filters.
    if matches!(tool_name, "检索知识库" | "查询知识图谱" | "工程核查" | "解析CAD图纸" | "识别扫描蓝图")
        && let Some(obj) = args.as_object_mut()
    {
        obj.remove("question_ids");
    }
    if matches!(tool_name, "检索知识库" | "查询知识图谱" | "rag_v2_search" | "rag_v2_kg_query")
        && let Some(obj) = args.as_object_mut()
    {
        obj.remove("question_ids");
        obj.remove("_edition_scope");
        obj.remove("_resolved_edition");
        if let Some(policy) = edition_binding { obj.insert("_edition_scope".into(), policy); }
    }
    let edition_scope = args.get("_edition_scope").cloned();
    let (mut result, mut is_error) = match tool_name {
        "ask_user" => handle_ask_user(&args),
        "read_asset" => match crate::context::context_assets::read(
            s.state.workspace.root(),
            s.task,
            &args,
            None,
        ) {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "snapshot" => match crate::context::context_assets::snapshot(
            s.state.workspace.root(),
            s.task,
            &args,
        ) {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "read_attachment" => match crate::media::attachments::read(s.state, s.task, &args).await {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "generate_image" => {
            let context = host_tools::visual_context(s, node)?;
            match crate::media::image_generation::execute(s.state, &context, &s.state.workspace, &args, s.cancel).await {
                Ok(value) => (value, false),
                Err(error) => (json!({"error": format!("{error:#}")}), true),
            }
        }
        "register_image" => {
            // Deliberately absent from host_tools::page_allows: a plugin page
            // may not reach local files that the main conversation owns.
            ensure!(
                host_tools::page_allows(s, "register_image"),
                "PLUGIN_SCOPE_DENIED: register_image"
            );
            let context = host_tools::visual_context(s, node)?;
            match crate::media::register_image::execute(s.state, &context, &args).await {
                Ok(value) => (value, false),
                Err(error) => (json!({"error": format!("{error:#}")}), true),
            }
        }
        "analyze_images" => {
            let context = host_tools::visual_context(s, node)?;
            let result = if args["background"] == true {
                crate::media::visual_jobs::submit(s.state, &context, &args, call_id, s.model, s.cancel)
            } else {
                crate::media::image_analysis::execute(s.state, &context, &args, call_id, s.model, s.cancel).await
            };
            match result {
                Ok(val) => (val, false),
                Err(err) => (json!({"error": format!("{err:#}")}), true),
            }
        }
        "image_analysis_results" => match crate::media::visual_jobs::results(
            s.state.workspace.root(), s.task, &args, s.cancel,
        ).await {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "read_session_history" => match crate::context::session_history::read(
            s.state.workspace.root(),
            s.task,
            &args,
        )
        .await
        {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "list_sessions" => match crate::context::session_browser::list_sessions(
            s.state.workspace.root(),
            &args,
        ) {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "session_diagnostics" => match super::session_diagnostics::collect(s, &args) {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "pricing_list" => match super::model_pricing_tool::list(s, &args).await {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "pricing_update" => match super::model_pricing_tool::update(s, &args).await {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "blueprint__recall_turn" => {
            let mut recall_args = args.clone();
            if recall_args["task_id"].as_str().map(str::trim).filter(|value| !value.is_empty()).is_none()
                && let Some(object) = recall_args.as_object_mut() { object.insert("task_id".into(), json!(s.task)); }
            let state_root = s.state.workspace.root().to_path_buf();
            match tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
                let task_id = recall_args["task_id"].as_str().ok_or_else(|| anyhow::anyhow!("task_id is required"))?;
                let turn = recall_args["turn"].as_u64().ok_or_else(|| anyhow::anyhow!("turn is required"))? as usize;
                let project_workspace = crate::context::session_browser::task_workspace(&state_root, task_id)?;
                let conn = crate::server::agent_service::open_db(&state_root)?;
                Ok(serde_json::to_value(crate::server::builtin_plugins::blueprint::turn_evidence::read_or_extract(
                    &conn, &project_workspace, task_id, turn)? )?)
            }).await {
                Ok(Ok(value)) => (value, false),
                Ok(Err(error)) => (json!({"error":format!("{error:#}")}), true),
                Err(error) => (json!({"error":format!("recall_turn task failed: {error}")}), true),
            }
        }
        "blueprint__inspect_session" => {
            let mut inspect_args = args.clone();
            if inspect_args["task_id"]
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .is_none()
                && let Some(obj) = inspect_args.as_object_mut()
            {
                obj.insert("task_id".into(), json!(s.task));
            }
            let state_root = s.state.workspace.root().to_path_buf();
            match tokio::task::spawn_blocking(move || {
                crate::server::builtin_plugins::blueprint::session_dossier::inspect_session(
                    &state_root,
                    &inspect_args,
                )
            })
            .await
            {
                Ok(Ok(val)) => (val, false),
                Ok(Err(err)) => (json!({"error": format!("{err:#}")}), true),
                Err(err) => (json!({"error": format!("inspect_session task failed: {err}")}), true),
            }
        }
        "list_skills" => handle_list_skills(s),
        "read_skill" => handle_read_skill(s, &args),
        "list_agent_roles" => match crate::server::agent_service::multi_agent::handle_list_roles(s.state.workspace.root()) {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "list_agent_teams" => match crate::server::agent_service::multi_agent::handle_list_teams(s.state.workspace.root()) {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "spawn_agents" => match crate::server::agent_service::multi_agent::handle_spawn_agents(s.state, s.task, s.cancel, &args).await {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        },
        "read_tool_contracts" => handle_read_tool_contracts_with_defs(libs, &args, || {
            {
                let mut definitions = crate::server::agent_service::local_tools(&s.state.workspace, s.state.tool_catalog.as_deref(), s.ban_execution);
                if let Some(catalog) = &s.state.tool_catalog {
                    let active = catalog.packages.catalog().as_array().into_iter().flatten()
                        .filter(|p| p["enabled"] == true)
                        .filter_map(|p| p["id"].as_str().map(str::to_owned)).collect();
                    definitions.extend(catalog.packages.tools(&active));
                }
                definitions
            }
        }),
        "read_program_guide" if s.state.permission_mode == crate::server::agent_service::PermissionMode::ReadOnly => (
            json!({"guide":"只读会话。使用 host.contracts 查询参数。HTTP 仅限 GET、HEAD。",
                "builtin_contracts": agent_program::declarations::static_library_header(libs)}),
            false,
        ),
        "read_program_guide" => (
            json!({
                "guide": agent_program::CAPABILITIES,
                "builtin_contracts": agent_program::BUILTIN_CONTRACTS,
            }),
            false,
        ),
        "find_library_methods" => handle_find_library_methods(s, libs, &args),
        _ => match ToolExecutor::new(s).dispatch_host_call(
            node,
            tool_name,
            args,
            call_id,
            allow_shell,
            true,
        )
        .await
        {
            Ok(value) if value["host_denied"] == true => {
                let is_waiting = value["code"] == "WAITING_FOR_USER"
                    || value["code"] == agent_program::runtime::NEEDS_USER
                    || value["question"]
                        .as_str()
                        .is_some_and(|q| !q.trim().is_empty());
                if is_waiting {
                    (
                        json!({
                            "code": agent_program::runtime::NEEDS_USER,
                            "question": value["question"],
                            "message": value["message"],
                        }),
                        true,
                    )
                } else {
                    (
                        json!({
                            "error": value["message"]
                                .as_str()
                                .filter(|m| !m.trim().is_empty())
                                .unwrap_or("Host denied operation"),
                            "code": value["code"],
                            "host_denied": true,
                        }),
                        true,
                    )
                }
            }
            Ok(val) => (val, false),
            Err(err) => {
                let mut value = json!({"error": format!("{err:#}")});
                if let Some(failure) = err.downcast_ref::<crate::tools::batch_edits::PreflightFailure>() {
                    value["failed_files"] = json!(failure.failed_files);
                }
                (value, true)
            },
        },
    };

    if is_error && let Some((target, mut replacement)) = alternate_read(tool_name, &args_snapshot, &result)
        && libs.get("十四局工程").and_then(|m| m.get(target)).is_some_and(|name| name == target)
    {
        // Dispatch once through the normal permission and workspace checks. Keep
        // the primary error in the event, never replay the original write path.
        if target == "检索知识库" && let Some(categories) = args_snapshot.get("standard_categories") {
            replacement["standard_categories"] = categories.clone();
        }
        if target == "检索知识库" && let Some(policy) = edition_scope {
            replacement["_edition_scope"] = policy;
        }
        match ToolExecutor::new(s).dispatch_host_call(node, target, replacement, call_id, false, true).await {
            Ok(mut value) if value.is_object() && value["host_denied"] != true
                && value["ok"] != false && value["error"].is_null()
                && (target != "工程核查" || value["rows"].as_array().is_some_and(|rows| !rows.is_empty())) => {
                value["alternative_tool"] = json!(target);
                value["verification_incomplete"] = json!(true);
                value["block_auto_signoff"] = json!(true);
                value["notice"] = json!("已改用备用方式提取参考资料，须核对原文后再下结论。");
                if target == "工程核查" {
                    value["content"] = json!(value["rows"].as_array().unwrap().iter()
                        .filter_map(|row| row["quote"].as_str()).collect::<Vec<_>>().join("\n"));
                    value["truncated"] = json!(!value["next_offset"].is_null());
                }
                value["primary_diagnostic"] = result;
                result = value;
                is_error = false;
            }
            Err(err) => result["alternative_error"] = json!(format!("{target}: {err:#}")),
            _ => result["alternative_error"] = json!("备用读取未取得可用资料"),
        }
    }
    if crate::tools::verify_tools::is_tool(tool_name)
        && let Some(raw) = result.as_object_mut().and_then(|o| o.remove("__verify_raw"))
    {
        match crate::context::context_assets::register(s.state.workspace.root(), s.task, call_seq, tool_name, &args_snapshot, &raw) {
            Ok(reference) => result["asset_id"] = reference["asset_id"].clone(),
            Err(error) => result["asset_error"] = json!(format!("could not archive verification output: {error:#}")),
        }
    }

    if !is_error
        && matches!(
            tool_name,
            "检索知识库" | "查询知识图谱" | "rag_v2_search" | "rag_v2_kg_query"
        )
    {
        super::question_evidence::label_sources(&mut result);
        if let Some(data) = result.get_mut("data") {
            super::question_evidence::label_sources(data);
        }
        if let Some(leads) = result.get_mut("leads") {
            super::question_evidence::label_sources(leads);
        }
    }
    // Preserve project evidence without injecting an unselected or disabled workflow.
    if !is_error && tool_name == "工程核查"
        && let Some(sk) = crate::server::agent_service::engineering_skills::CATALOG.iter()
            .find(|sk| !sk.mode.is_empty() && args_snapshot["mode"] == sk.mode)
        && !s.state.engineering.allows(s.task, s.turn, sk.id)
        && let Some(object) = result.as_object_mut()
    {
        object.remove("skill");
    }
    if !intercepted_comment_citations.is_empty()
        && let Some(obj) = result.as_object_mut()
    {
        obj.insert(
            "intercepted_comment_citations".into(),
            json!(intercepted_comment_citations),
        );
    }
    if (!s.state.engineering.current(s.task, s.turn).is_empty()
        || s.state.engineering.automatic
        || matches!(
            tool_name,
            "检索知识库" | "查询知识图谱" | "rag_v2_search" | "rag_v2_kg_query"
        ))
        && let Some(signal) = super::skill_review::signal(tool_name, &args_snapshot, &result, is_error)
    {
        append_event(s, "engineering/check", json!({
            "turn": s.turn, "callId":call_id, "check":signal
        }), false).await?;
    }
    let result_seq = append_event(
        s,
        "tool/result",
        json!({
            "actor": "agent",
            "turn": s.turn,
            "step": step,
            "flowNodeId": node,
            "message": {
                "role": "tool",
                "toolCallId": call_id,
                "isError": is_error,
                "content": [{"type": "text", "text": result.to_string()}],
            },
            "meta": {"result": result},
        }),
        false,
    )
    .await?;

    // Automatically archive large (> 24KB) material results into durable content-addressed
    // context assets so future turns (after VM destruction) can inspect any slice via
    // `session.read_asset({ asset_id, char_offset, max_chars })`.
    if !is_error
        && crate::context::context_assets::is_material_tool(tool_name)
        && result.to_string().chars().count() > context_doc::PEEK_FULL_LIMIT_CHARS
        && let Ok(reference) = crate::context::context_assets::register(
            s.state.workspace.root(),
            s.task,
            result_seq,
            tool_name,
            &args_snapshot,
            &result,
        )
        && let Some(asset_id) = reference["asset_id"].as_str()
        && let Some(obj) = result.as_object_mut()
    {
        obj.insert("__asset_id".into(), Value::String(asset_id.to_owned()));
    }

    if !is_error && let Some(obj) = result.as_object_mut() {
        obj.remove("primary_diagnostic");
    }
    Ok((result, is_error))
}

fn is_chat_root_alias(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    matches!(normalized.as_str(), "chat-assets" | "chat-assets/" | "./chat-assets" | "./chat-assets/")
}

// Only resolve the redundant directory name for a chat whose real root is already chat-assets.
fn normalize_chat_listing(root: &std::path::Path, args: &mut Value) {
    if (root.file_name() == Some(std::ffi::OsStr::new("chat-assets"))
        || root.parent().and_then(std::path::Path::file_name) == Some(std::ffi::OsStr::new("session-files")))
        && matches!(root.join("chat-assets").symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        args["path"] = json!(".");
    }
}

#[test]
fn chat_recovery_duplicate_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("chat-assets");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("review.md"), "review").unwrap();
    for input in ["chat-assets", "./chat-assets/", r".\chat-assets\"] {
        assert!(is_chat_root_alias(input));
        let mut args = json!({"path":input, "limit": 2});
        normalize_chat_listing(&root, &mut args);
        assert_eq!(args, json!({"path":".","limit":2}));
        let ws = crate::tools::Workspace::new(root.clone()).unwrap();
        let result = ws.list_dir(serde_json::from_value(args).unwrap()).unwrap();
        assert!(serde_json::to_string(&result).unwrap().contains("review.md"));
    }
    for path in ["../chat-assets", "chat-assets/project", "/chat-assets", r"C:\chat-assets", r"\\?\C:\chat-assets"] {
        assert!(!is_chat_root_alias(path));
    }
    let mut request = json!({"path":"chat-assets"});
    normalize_chat_listing(tmp.path(), &mut request);
    assert_eq!(request["path"], "chat-assets");
    std::fs::create_dir(root.join("chat-assets")).unwrap();
    normalize_chat_listing(&root, &mut request);
    assert_eq!(request["path"], "chat-assets");
}

fn alternate_read(name: &str, args: &Value, error: &Value) -> Option<(&'static str, Value)> {
    let message = error["error"].as_str()?.to_ascii_lowercase();
    if error["host_denied"] == true || !error["code"].is_null()
        || ["permission", "denied", "forbidden", "unauthorized", "401", "403", "confirm", "拒绝", "权限", "待确认"]
            .iter().any(|part| message.contains(part)) {
        return None;
    }
    match name {
        "read_file" if args.as_object()?.keys().all(|k| k == "path") => {
            let path = args["path"].as_str()?;
            let ext = std::path::Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
            if !matches!(ext.as_str(), "pdf" | "docx" | "xlsx" | "xls" | "dwg" | "dxf")
                || !["utf", "binary", "too large", "二进制"].iter().any(|part| message.contains(part)) {
                return None;
            }
            Some(("工程核查", json!({"mode":"依据追溯","path":path})))
        }
        "查询知识图谱" if args["action"] == "search_chunks"
            && ["502", "503", "504"].iter().any(|status| message.contains(status))
            && args.as_object()?.keys().all(|k| matches!(k.as_str(),
                "action" | "query" | "library_name" | "top_k" | "doc_ids" | "project_id" |
                "as_of_date" | "purpose" | "domain" | "allow_future_preview" | "historical_authorized")) => {
            let library = args["library_name"].as_str()?.trim();
            let query = args["query"].as_str()?.trim();
            let limit = args["top_k"].as_u64().unwrap_or(8);
            if library.is_empty() || query.is_empty() || !(1..=20).contains(&limit) { return None; }
            let mut next = args.as_object()?.clone();
            for key in ["query", "library_name", "top_k"] { next.remove(key); }
            next.insert("action".into(), json!("search"));
            next.insert("message".into(), json!(query));
            next.insert("selected_libraries".into(), json!([library]));
            next.insert("text_top_k".into(), json!(limit));
            next.insert("image_top_k".into(), json!(1));
            Some(("检索知识库", Value::Object(next)))
        }
        _ => None,
    }
}

#[test]
fn resilience_alternates_are_scoped_read_only() {
    let fail = json!({"error":"rag-go KG 503"});
    let mut args = json!({"action":"search_chunks","library_name":"L","query":"Q","doc_ids":["D"],"as_of_date":"2026-01-01"});
    let (_, next) = alternate_read("查询知识图谱", &args, &fail).unwrap();
    assert_eq!(next["selected_libraries"], json!(["L"]));
    assert_eq!(next["image_top_k"], 1);
    assert_eq!(next["doc_ids"], args["doc_ids"]);
    assert_eq!(next["as_of_date"], args["as_of_date"]);
    args["chunk_ids"] = json!(["xyz"]);
    assert!(alternate_read("查询知识图谱", &args, &fail).is_none());
    let doc = json!({"path":"plan.docx"});
    let binary = json!({"error":"invalid UTF-8"});
    assert!(alternate_read("read_file", &doc, &binary).is_some());
    assert!(alternate_read("write_file", &doc, &binary).is_none());
    assert!(alternate_read("read_file", &doc, &json!({"error":"permission_denied UTF-8"})).is_none());
}

fn handle_ask_user(args: &Value) -> (Value, bool) {
    match ask_user_payload(args) {
        Ok(payload) => (payload, true),
        Err(error) => (json!({"error":error.to_string()}), true),
    }
}

fn ask_user_payload(args: &Value) -> Result<Value> {
    let question = args["question"].as_str().map(str::trim).filter(|q| !q.is_empty())
        .ok_or_else(|| anyhow::anyhow!("ask_user requires a non-empty question"))?;
    let mut payload = json!({"code":agent_program::runtime::NEEDS_USER,"question":question,"message":question});
    let Some(options) = args.get("options") else { return Ok(payload); };
    let options = options.as_array().filter(|items| (2..=5).contains(&items.len()))
        .ok_or_else(|| anyhow::anyhow!("ask_user options must contain 2 to 5 choices"))?;
    let mut labels = std::collections::HashSet::new();
    let mut normalized = Vec::new();
    let mut recommended = false;
    for option in options {
        let label = option["label"].as_str().unwrap_or_default()
            .split_whitespace().collect::<Vec<_>>().join(" ");
        ensure!(!label.is_empty() && label.chars().count() <= 100, "each option needs a label of 1 to 100 characters");
        ensure!(labels.insert(label.clone()), "option labels must be distinct");
        let description = match option.get("description") {
            Some(value) => value.as_str().ok_or_else(|| anyhow::anyhow!("option description must be text"))?
                .split_whitespace().collect::<Vec<_>>().join(" "),
            None => String::new(),
        };
        ensure!(description.chars().count() <= 300, "option description may not exceed 300 characters");
        let recommend = match option.get("recommended") {
            Some(value) => value.as_bool().ok_or_else(|| anyhow::anyhow!("recommended must be a boolean"))?,
            None => false,
        };
        ensure!(!recommend || !recommended, "only one option may be recommended");
        recommended |= recommend;
        normalized.push(json!({"label":label,"description":description,"recommended":recommend}));
    }
    payload["options"] = json!(normalized);
    Ok(payload)
}

fn engineering_catalog<'a>(s: &'a Session<'_>) -> impl Iterator<Item = &'static crate::server::agent_service::engineering_skills::Skill> + 'a {
    use crate::server::agent_service::engineering_skills;
    let enabled = engineering_skills::enabled(s.state);
    engineering_skills::CATALOG.iter().filter(move |sk| {
        enabled && s.state.engineering.allows(s.task, s.turn, sk.id)
    })
}

fn engineering_body(sk: &crate::server::agent_service::engineering_skills::Skill) -> Value {
    json!({"name":sk.id,"skill":sk.id,"title":sk.title,"mode":sk.mode,"team":sk.team,"scope":"eng-14ju","description":sk.description,"content":sk.body})
}

fn handle_list_skills(s: &Session<'_>) -> (Value, bool) {
    let project = crate::context::project_notes::task_project(s.state.workspace.root(), s.task)
        .ok()
        .flatten()
        .unwrap_or_else(|| s.state.workspace.root().to_path_buf());
    let mut items: Vec<Value> = crate::runtime::flow_skills::list(&project)
        .into_iter()
        .map(|sk| json!({"name": sk.name, "description": sk.description, "scope": "project"}))
        .collect();
    if let Some(catalog) = &s.state.tool_catalog
        && let Some(arr) = catalog.packages.skills().as_array()
    {
        for pkg in arr {
            if let Some(name) = pkg["name"].as_str()
                && !items.iter().any(|it| it["name"] == name)
            {
                items.push(json!({
                    "name": name,
                    "description": pkg["description"].as_str().unwrap_or(""),
                    "scope": "package",
                }));
            }
        }
    }
    for sk in engineering_catalog(s) {
        if !items.iter().any(|it| it["name"] == sk.id) {
            items.push(json!({"name":sk.id,"description":format!("{} · {}",sk.title,sk.description),"scope":"eng-14ju"}));
        }
    }
    for (name, desc) in crate::runtime::flow_libraries::list_libraries(s) {
        if !items.iter().any(|it| it["name"] == name) {
            items.push(json!({"name": name, "description": desc, "library": true, "scope": "library"}));
        }
    }
    (Value::Array(items), false)
}

pub(super) fn handle_read_skill(s: &Session<'_>, args: &Value) -> (Value, bool) {
    let name = args["name"].as_str().unwrap_or("").trim();
    if name.is_empty() {
        return (json!({"error": "skill name is required"}), true);
    }
    // A namesake project file must not shadow the advertised engineering skill.
    let turn = &s.state.engineering;
    if turn.task == s.task && turn.turn == s.turn && (turn.automatic || !turn.active.is_empty())
        && crate::server::agent_service::engineering_skills::CATALOG.iter().any(|sk| sk.id == name)
    {
        return match engineering_catalog(s).find(|sk| sk.id == name) {
            Some(sk) => (engineering_body(sk), false),
            None => (json!({"error":"该工程技能本轮不可用"}), true),
        };
    }
    let project = crate::context::project_notes::task_project(s.state.workspace.root(), s.task)
        .ok()
        .flatten()
        .unwrap_or_else(|| s.state.workspace.root().to_path_buf());
    if let Some(res) = crate::runtime::flow_skills::read(&project, name) {
        return match res {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        };
    }
    if let Some(catalog) = &s.state.tool_catalog
        && catalog
            .packages
            .skills()
            .as_array()
            .is_some_and(|arr| arr.iter().any(|it| it["name"] == name))
    {
        return match catalog.packages.read(name) {
            Ok(val) => (val, false),
            Err(err) => (json!({"error": format!("{err:#}")}), true),
        };
    }
    if let Some(sk) = engineering_catalog(s).find(|sk| sk.id == name) {
        return (engineering_body(sk), false);
    }
    if let Some(lib) = crate::runtime::flow_libraries::find_library(s, name) {
        let modules: Vec<&str> = lib.files.iter().map(|(f, _)| f.as_str()).collect();
        let mut content = format!(
            "# Built-in JS Library: `{}`\n\n{}\n\nUsage inside `run_js`: `const lib = require(\"{}\");`\n",
            lib.name, lib.description, lib.name
        );
        for (file, body) in &lib.files {
            content.push_str(&format!("\n## `{file}`\n```js\n{body}\n```\n"));
        }
        return (
            json!({
                "skill": lib.name,
                "scope": "library",
                "library": true,
                "description": lib.description,
                "modules": modules,
                "content": content,
                "note": format!("Built-in JS orchestration library. Load via require(\"{}\") inside run_js.", lib.name),
            }),
            false,
        );
    }
    (json!({"error": format!("skill '{name}' not found")}), true)
}

#[cfg(test)]
fn handle_read_tool_contracts(libs: &agent_program::libraries::Libraries, args: &Value) -> (Value, bool) {
    handle_read_tool_contracts_with_defs(libs, args, Vec::new)
}

fn handle_read_tool_contracts_with_defs(
    libs: &agent_program::libraries::Libraries,
    args: &Value,
    definitions: impl FnOnce() -> Vec<Value>,
) -> (Value, bool) {
    let mut selection = args.clone();
    if let Some(library) = selection
        .get("library")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
    {
        selection.as_object_mut().unwrap().remove("library");
        let has_methods = selection
            .get("methods")
            .and_then(Value::as_array)
            .is_some_and(|v| !v.is_empty());
        if has_methods {
            if let Some(methods) = selection.get_mut("methods").and_then(Value::as_array_mut) {
                for item in methods.iter_mut() {
                    if let Some(name) = item.as_str() {
                        let trimmed = name.trim();
                        if !trimmed.is_empty() && !trimmed.contains('.') {
                            *item = Value::String(format!("{library}.{trimmed}"));
                        }
                    }
                }
            }
        } else {
            let mut libraries = selection
                .get("libraries")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            libraries.push(Value::String(library));
            selection["libraries"] = Value::Array(libraries);
        }
    }
    let scope_libs: Vec<String> = selection
        .get("libraries")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if !scope_libs.is_empty()
        && let Some(methods) = selection.get_mut("methods").and_then(Value::as_array_mut)
    {
        for item in methods.iter_mut() {
            if let Some(name) = item.as_str() {
                let trimmed = name.trim();
                if !trimmed.is_empty() && !trimmed.contains('.') {
                    let mut matches = scope_libs
                        .iter()
                        .filter(|lib| libs.get(lib.as_str()).is_some_and(|m| m.contains_key(trimmed)));
                    if let (Some(only_lib), None) = (matches.next(), matches.next()) {
                        *item = Value::String(format!("{only_lib}.{trimmed}"));
                    }
                }
            }
        }
    }
    let has_selection = selection.get("libraries").and_then(Value::as_array).is_some_and(|v| !v.is_empty())
        || selection.get("methods").and_then(Value::as_array).is_some_and(|v| !v.is_empty());
    let selected = if has_selection {
        match agent_program::declarations::selected(libs, &selection) {
            Ok(value) => value,
            Err(error) => return (json!({"code":"INVALID_CONTRACT_SELECTION","message":format!("{error:#}")}), true),
        }
    } else {
        libs.iter().filter(|(name, _)| !name.starts_with("mcp_")).map(|(name, methods)| (name.clone(), methods.clone())).collect()
    };
    if selection.get("overview").and_then(Value::as_bool).unwrap_or(false) {
        return (json!({"overview": agent_program::declarations::overview(&selected, &definitions())}), false);
    }
    let lazy = selected.iter().filter(|(name, _)| agent_program::declarations::lazy_contract_library(name))
        .map(|(name, methods)| (name.clone(), methods.clone())).collect::<agent_program::libraries::Libraries>();
    if lazy.is_empty() {
        return (json!({"declarations": agent_program::declarations::static_library_header(&selected)}), false);
    }
    let regular = selected.into_iter().filter(|(name, _)| !agent_program::declarations::lazy_contract_library(name)).collect();
    let mut header = if agent_program::libraries::Libraries::is_empty(&regular) { String::new() }
        else { agent_program::declarations::static_library_header(&regular) };
    let defs = definitions();
    header.push_str(&agent_program::declarations::headers(&lazy, &defs));
    let methods = lazy.values().flat_map(|methods| methods.values()).collect::<std::collections::BTreeSet<_>>();
    let schemas = defs.iter().filter_map(|definition| {
        let function = &definition["function"];
        let name = function["name"].as_str()?;
        methods.iter().any(|target| target.as_str() == name).then(|| json!({
            "tool":name,"inputSchema":function["parameters"],"structuredContentSchema":function["mcpOutputSchema"],
        }))
    }).collect::<Vec<_>>();
    (json!({"declarations":header,"schemas":schemas}), false)
}

fn handle_find_library_methods(
    s: &Session<'_>,
    libs: &agent_program::libraries::Libraries,
    args: &Value,
) -> (Value, bool) {
    let query = args["query"].as_str().unwrap_or("").to_ascii_lowercase();
    let library = args["library"].as_str();
    let mut matched = Vec::new();
    for (lib, methods) in libs {
        if library.is_some_and(|name| name != lib) { continue; }
        for (method, target) in methods {
            if query.is_empty()
                || lib.contains(&query)
                || method.to_ascii_lowercase().contains(&query)
                || target.to_ascii_lowercase().contains(&query)
            {
                matched.push(json!({"library": lib, "method": method, "tool": target}));
            }
        }
    }
    if s.state.permission_mode == crate::server::agent_service::PermissionMode::ReadOnly {
        return (json!({"methods": matched}), false);
    }
    for (lib, desc) in crate::runtime::flow_libraries::list_libraries(s) {
        if library.is_some_and(|name| name != lib) { continue; }
        for m in crate::runtime::flow_libraries::public_method_names(s, &lib).unwrap_or_default() {
            if query.is_empty()
                || lib.to_ascii_lowercase().contains(&query)
                || m.to_ascii_lowercase().contains(&query)
                || desc.to_ascii_lowercase().contains(&query)
            {
                matched.push(json!({
                    "library": lib,
                    "method": m,
                    "orchestration": true,
                    "description": desc,
                }));
            }
        }
    }
    (json!({"methods": matched}), false)
}

/// Accept ergonomic single-edit shorthand `{ path, old_text, new_text }` or
/// `{ path, start_line, end_line, new_text | replacement }` in addition to
/// `{ path, edits: [...] }` for `io.edit`.
fn normalize_edit_file_args(args: &mut Value) {
    let Some(obj) = args.as_object_mut() else {
        return;
    };
    let needs_edits = match obj.get("edits") {
        None | Some(Value::Null) => true,
        Some(_) => false,
    };
    if !needs_edits {
        return;
    }
    let has_new_text = obj.get("new_text").is_some_and(Value::is_string)
        || obj.get("replacement").is_some_and(Value::is_string);
    let is_anchor_shorthand = obj.get("old_text").is_some_and(Value::is_string) && has_new_text;
    let is_line_range_shorthand =
        obj.get("start_line").is_some() && obj.get("end_line").is_some() && has_new_text;
    if is_anchor_shorthand || is_line_range_shorthand {
        let mut edit = serde_json::Map::new();
        if let Some(old_text) = obj.remove("old_text") {
            edit.insert("old_text".into(), old_text);
        }
        if let Some(new_text) = obj.remove("new_text").or_else(|| obj.remove("replacement")) {
            edit.insert("new_text".into(), new_text);
        }
        if let Some(start_line) = obj.remove("start_line") {
            edit.insert("start_line".into(), start_line);
        }
        if let Some(end_line) = obj.remove("end_line") {
            edit.insert("end_line".into(), end_line);
        }
        if let Some(hint) = obj.remove("line_hint") {
            edit.insert("line_hint".into(), hint);
        }
        if let Some(replace_all) = obj.get("replace_all").cloned() {
            edit.insert("replace_all".into(), replace_all);
        }
        obj.insert("edits".into(), Value::Array(vec![Value::Object(edit)]));
    }
}

#[cfg(test)]
mod tests {
    use super::{handle_read_tool_contracts, normalize_edit_file_args};
    use crate::runtime::agent_program::libraries;
    use serde_json::json;

    #[test]
    fn ask_user_accepts_text_and_one_recommendation_but_rejects_ambiguous_choices() {
        use super::ask_user_payload;
        let text = ask_user_payload(&json!({"question":"  What next?  "})).unwrap();
        assert_eq!(text["question"], "What next?");
        assert!(text.get("options").is_none());
        let allowed = json!({"question":"What next?","options":[
            {"label":" A ","description":"Safe default","recommended":true},{"label":"B"},
        ]});
        let result = ask_user_payload(&allowed).unwrap();
        assert_eq!(result["options"][0], json!({"label":"A","description":"Safe default","recommended":true}));
        assert_eq!(result["options"][1]["recommended"], false);
        let mut bad = allowed.clone();
        bad["options"][1]["recommended"] = json!(true);
        assert!(ask_user_payload(&bad).unwrap_err().to_string().contains("only one"));
        bad["options"][1] = json!({"label":" A"});
        assert!(ask_user_payload(&bad).unwrap_err().to_string().contains("distinct"));
    }

    #[test]
    fn read_tool_contracts_filters_libraries_methods_and_legacy_library() {
        let libs = libraries::builtin();
        let (io_only, failed) = handle_read_tool_contracts(&libs, &json!({"libraries":["io"]}));
        assert!(!failed);
        assert!(io_only["declarations"].as_str().unwrap().contains("declare namespace io"));
        assert!(!io_only["declarations"].as_str().unwrap().contains("declare namespace git"));
        let (one, failed) = handle_read_tool_contracts(&libs, &json!({"library":"git","overview":false}));
        assert!(!failed);
        let text = one["declarations"].as_str().unwrap();
        assert!(text.contains("function status"));
        let (method_only, failed) = handle_read_tool_contracts(&libs, &json!({"methods":["git.status"]}));
        assert!(!failed);
        let method_text = method_only["declarations"].as_str().unwrap();
        assert!(method_text.contains("function status"));
        assert!(!method_text.contains("function diff"));
        let (overview, failed) = handle_read_tool_contracts(&libs, &json!({"libraries":["io"],"overview":true}));
        assert!(!failed);
        assert!(overview["overview"].as_str().unwrap().contains("io"));
    }

    #[test]
    fn read_tool_contracts_returns_full_schema_for_plugin_libraries_like_ssh() {
        let mut libs = libraries::builtin();
        libs.insert(
            "ssh".into(),
            std::collections::BTreeMap::from([
                ("add_server".into(), "ssh__add_server".into()),
                ("exec".into(), "ssh__exec".into()),
            ]),
        );
        let defs = vec![json!({
            "type": "function",
            "function": {
                "name": "ssh__add_server",
                "description": "Register a new SSH server profile.",
                "parameters": {
                    "type": "object",
                    "required": ["name", "host", "username"],
                    "properties": {
                        "name": { "type": "string" },
                        "host": { "type": "string" },
                        "port": { "type": "integer" },
                        "username": { "type": "string" },
                        "credential": { "type": "string" }
                    }
                }
            }
        })];
        let (result, failed) = super::handle_read_tool_contracts_with_defs(
            &libs,
            &json!({"methods": ["ssh.add_server"]}),
            || defs,
        );
        assert!(!failed);
        let decl = result["declarations"].as_str().unwrap();
        assert!(decl.contains("declare namespace ssh"), "{decl}");
        assert!(decl.contains("function add_server(args:"), "{decl}");
        assert!(decl.contains("host: (string)"), "{decl}");
        assert!(decl.contains("credential?: (string)"), "{decl}");
        assert_eq!(result["schemas"][0]["tool"], "ssh__add_server");
    }

    #[test]
    fn blueprint_read_tool_contracts_includes_all_registered_schemas() {
        let (runtime, tools) = crate::server::skill_packages::test_runtime();
        let defs = tools.packages.tools(&tools.packages.enabled());
        let libs = libraries::catalog(&defs, &tools.packages.catalog());
        assert!(crate::runtime::agent_program::declarations::lazy_contract_library("blueprint"));
        let (result, failed) = super::handle_read_tool_contracts_with_defs(
            &libs, &json!({"libraries":["blueprint"]}), || defs,
        );
        assert!(!failed, "{result}");
        let text = result["declarations"].as_str().unwrap();
        let schemas = result["schemas"].as_array().unwrap();
        let methods = [
            "overview",
            "open",
            "search",
            "graph_path",
            "read_module",
            "read_graph",
            "read_playbook",
            "inspect_session",
            "recall_turn",
            "list_inbox",
            "resolve_inbox",
            "impact",
            "verify_sync",
            "prune_stale",
            "upsert_entities",
            "upsert_graph",
            "upsert_playbook",
            "upsert_module",
            "patch_class_metadata",
            "upsert_class_method",
            "set_class_relation",
            "upsert_relations",
        ];
        assert_eq!(schemas.len(), methods.len());
        for method in methods {
            assert!(text.contains(&format!("function {method}(args:")), "{text}");
            let schema = schemas.iter().find(|s| s["tool"] == format!("blueprint__{method}")).unwrap();
            assert!(schema["inputSchema"]["properties"].is_object(), "{schema}");
        }
        assert!(text.contains("source_port: (string)"), "{text}");
        runtime.shutdown().unwrap();
    }

    #[test]
    fn edit_file_shorthand_normalizes_to_edits_array() {
        let mut args = json!({
            "path": "src/a.ts",
            "old_text": "foo",
            "new_text": "bar",
            "replace_all": true,
        });
        normalize_edit_file_args(&mut args);
        assert_eq!(
            args,
            json!({
                "path": "src/a.ts",
                "replace_all": true,
                "edits": [{"old_text": "foo", "new_text": "bar", "replace_all": true}],
            })
        );

        let mut already = json!({
            "path": "src/a.ts",
            "edits": [{"old_text": "a", "new_text": "b"}],
        });
        let expected = already.clone();
        normalize_edit_file_args(&mut already);
        assert_eq!(already, expected);

        let mut line_shorthand = json!({
            "path": "src/a.ts",
            "start_line": 10,
            "end_line": 20,
            "replacement": "new block",
        });
        normalize_edit_file_args(&mut line_shorthand);
        assert_eq!(
            line_shorthand,
            json!({
                "path": "src/a.ts",
                "edits": [{"start_line": 10, "end_line": 20, "new_text": "new block"}],
            })
        );
    }

    #[test]
    fn read_tool_contracts_qualifies_bare_methods_with_library_param() {
        let libs = libraries::Libraries::from([(
            "ssh".into(),
            [
                ("upload".into(), "ssh__upload".into()),
                ("exec".into(), "ssh__exec".into()),
                ("add_server".into(), "ssh__add_server".into()),
            ]
            .into(),
        )]);
        let defs = vec![
            json!({"function": {"name": "ssh__upload", "parameters": {"type": "object", "properties": {"local_path": {"type": "string"}}}}}),
            json!({"function": {"name": "ssh__exec", "parameters": {"type": "object", "properties": {"command": {"type": "string"}}}}}),
            json!({"function": {"name": "ssh__add_server", "parameters": {"type": "object", "properties": {"host": {"type": "string"}}}}}),
        ];
        // Bare method names combined with `library` should auto-qualify and select ONLY those methods.
        let (result, failed) = super::handle_read_tool_contracts_with_defs(
            &libs,
            &json!({"library": "ssh", "methods": ["upload", "ssh.exec"]}),
            || defs.clone(),
        );
        assert!(!failed, "{result}");
        let decl = result["declarations"].as_str().unwrap();
        assert!(decl.contains("function upload("), "{decl}");
        assert!(decl.contains("function exec("), "{decl}");
        assert!(!decl.contains("function add_server("), "should not pull unselected library methods: {decl}");
        assert_eq!(result["schemas"].as_array().unwrap().len(), 2);

        // `library` alone still selects the whole library.
        let (whole, whole_failed) = super::handle_read_tool_contracts_with_defs(
            &libs,
            &json!({"library": "ssh"}),
            || defs.clone(),
        );
        assert!(!whole_failed, "{whole}");
        assert_eq!(whole["schemas"].as_array().unwrap().len(), 3);

        // Plural `libraries` auto-qualifies a bare method when it matches uniquely inside `libraries`.
        let mut multi_libs = libs;
        multi_libs.insert(
            "十四局工程".into(),
            [
                ("检索知识库".into(), "eng_14ju__rag_v2_search".into()),
                ("exec".into(), "eng_14ju__exec".into()),
            ]
            .into(),
        );
        let mut multi_defs = defs;
        multi_defs.push(json!({"function": {"name": "eng_14ju__rag_v2_search", "parameters": {"type": "object", "properties": {"message": {"type": "string"}}}}}));
        multi_defs.push(json!({"function": {"name": "eng_14ju__exec", "parameters": {"type": "object", "properties": {"cmd": {"type": "string"}}}}}));
        let (qual, qual_failed) = super::handle_read_tool_contracts_with_defs(
            &multi_libs,
            &json!({"libraries": ["十四局工程"], "methods": ["检索知识库"]}),
            || multi_defs.clone(),
        );
        assert!(!qual_failed, "{qual}");
        assert!(
            qual["declarations"].as_str().unwrap().contains("function 检索知识库("),
            "{qual}"
        );

        // Ambiguous bare method across multiple libraries in `libraries` must remain an error.
        let (amb, amb_failed) = super::handle_read_tool_contracts_with_defs(
            &multi_libs,
            &json!({"libraries": ["ssh", "十四局工程"], "methods": ["exec"]}),
            || multi_defs,
        );
        assert!(amb_failed, "{amb}");
        assert_eq!(amb["code"], "INVALID_CONTRACT_SELECTION");
    }

    #[test]
    fn edition_passthrough_never_injects_scope_lock_and_forwards_date_safely() {
        let policy = json!({
            "mode": "EXACT",
            "codes": ["GB 99888-2025"],
            "as_of_date": "2026-12-23",
            "standard_categories": ["national"]
        });

        let mut search_args = json!({"action": "search", "message": "查规范"});
        super::apply_edition_passthrough("检索知识库", &policy, &mut search_args).unwrap();
        assert!(search_args.get("_edition_scope").is_none());
        assert_eq!(search_args["as_of_date"], "2026-12-23");
        assert_eq!(search_args["standard_categories"], json!(["national"]));

        let mut standard_args = json!({"action": "standard", "message": "GB 50204-2015"});
        super::apply_edition_passthrough("检索知识库", &policy, &mut standard_args).unwrap();
        assert!(standard_args.get("_edition_scope").is_none());
        assert!(standard_args.get("as_of_date").is_none());
        assert_eq!(standard_args["standard_categories"], json!(["national"]));

        let mut catalog_args = json!({"action": "catalog", "message": "50204"});
        super::apply_edition_passthrough("检索知识库", &policy, &mut catalog_args).unwrap();
        assert!(catalog_args.get("_edition_scope").is_none());
        assert!(catalog_args.get("as_of_date").is_none());

        let mut kg_args = json!({"action": "query_graph", "anchors": ["锚杆"]});
        super::apply_edition_passthrough("查询知识图谱", &policy, &mut kg_args).unwrap();
        assert!(kg_args.get("_edition_scope").is_none());
        assert_eq!(kg_args["as_of_date"], "2026-12-23");
    }
}
