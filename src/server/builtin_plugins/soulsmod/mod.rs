//! Built-in SoulsMod Studio (魂游 Mod AI 工坊) plugin.
//! Pure-Rust FromSoftware `regulation.bin`, `BND4/DCX`, `Paramdex`, HKS memory-slot auditor,
//! and ModEngine2 merge pipeline live in `qa-plugin-soulsmod`.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::Arc,
};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::server::{
    ai_proxy::push_studio_action,
    builtin_plugins::ToolHandler,
    plugin_protocol::{NativeContributions, NativeTool, ToolPermission},
    skill_packages::{self, Package},
};

pub mod routes {
    pub fn router() -> axum::Router {
        qa_plugin_soulsmod::routes::router()
    }
}

fn is_mutating_tool(name: &str) -> bool {
    matches!(
        name,
        "soulsmod__param_diff_merge"
            | "soulsmod__edit_param_row"
            | "soulsmod__param_csv"
            | "soulsmod__hks_merge_function"
            | "soulsmod__container_io"
            | "soulsmod__extract_flver_to_studio3d"
            | "soulsmod__generate_weapon_list_lua"
            | "soulsmod__build_pack"
    )
}

pub(super) fn package() -> Result<Package> {
    let handler: ToolHandler = Arc::new(|workspace, name, args| {
        Box::pin(async move {
            let root = workspace.root().to_path_buf();
            execute_tool(&root, &name, args).await
        })
    });
    let definitions: Vec<Value> = serde_json::from_str(include_str!("tools.json"))?;
    let tools = definitions
        .into_iter()
        .map(|definition| {
            let name = definition["name"]
                .as_str()
                .context("SoulsMod tool has no name")?
                .to_owned();
            let permission = if is_mutating_tool(&name) {
                ToolPermission::WorkspaceWrite
            } else {
                ToolPermission::ReadOnly
            };
            Ok((
                name,
                NativeTool {
                    definition,
                    handler: handler.clone(),
                    permission,
                },
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let root = crate::resources::root();
    skill_packages::load_builtin(
        &root.join("src/server/builtin_plugins/soulsmod"),
        Arc::new(NativeContributions {
            tools,
            frontend_entries: Vec::new(),
            on_unmount: None,
        }),
    )
}

fn resolve_path(workspace_root: &Path, raw: &str) -> String {
    let p = Path::new(raw);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        workspace_root.join(p)
    };
    qa_plugin_soulsmod::dcx::clean_path_display(&abs)
}

fn resolve_opt(workspace_root: &Path, args: &Value, key: &str) -> Option<String> {
    args[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(|s| resolve_path(workspace_root, s))
}

fn notify_ui(action: &str, focus: bool, extra: Value) {
    let rev = qa_plugin_soulsmod::global_workspace().snapshot().revision;
    let mut payload = match extra {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    payload.insert("revision".into(), json!(rev));
    payload.insert("focus".into(), json!(focus));
    push_studio_action("soulsmod", action, Value::Object(payload));
}

pub(crate) async fn execute_tool(
    workspace_root: &Path,
    name: &str,
    args: Value,
) -> Result<Value> {
    let ws = qa_plugin_soulsmod::global_workspace();
    let root = workspace_root.to_path_buf();

    match name {
        "soulsmod__get_state" => {
            let snap = tokio::task::spawn_blocking(|| ws.snapshot()).await?;
            Ok(serde_json::to_value(snap)?)
        }
        "soulsmod__configure_project" => {
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("configure"));
                for k in [
                    "vanilla_dir",
                    "mod_a_dir",
                    "mod_b_dir",
                    "output_dir",
                    "tools_dir",
                    "oo2core_dll",
                    "libzstd_dll",
                    "paramdex_path",
                ] {
                    if let Some(resolved) = resolve_opt(&root, &args, k) {
                        obj.insert(k.into(), json!(resolved));
                    }
                }
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__scan_registry" => {
            let res =
                tokio::task::spawn_blocking(move || ws.apply_action(json!({ "action": "scan" })))
                    .await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__inspect_regulation" => {
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("inspect_regulation"));
                if let Some(p) = resolve_opt(&root, &args, "path") {
                    obj.insert("path".into(), json!(p));
                }
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__edit_param_row" => {
            let op = args["op"].as_str().unwrap_or("edit").to_owned();
            let save_after = args["save_after"].as_bool().unwrap_or(false);
            let write_to = resolve_opt(&root, &args, "write_to");
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                let action_name = match op.as_str() {
                    "clone" => "param_clone_row",
                    "delete" => "param_delete_row",
                    "apply_side" => "param_apply_side",
                    "save" => "param_save",
                    _ => "param_edit_row",
                };
                obj.insert("action".into(), json!(action_name));
                if let Some(ref wt) = write_to {
                    obj.insert("write_to".into(), json!(wt));
                }
            }
            let res = tokio::task::spawn_blocking(move || {
                let mut r = ws.apply_action(payload)?;
                if save_after && op != "save" {
                    let save_res = ws.apply_action(json!({
                        "action": "param_save",
                        "write_to": write_to,
                    }))?;
                    if let Some(obj) = r.as_object_mut() {
                        obj.insert("saved".into(), save_res);
                    }
                }
                Ok::<Value, anyhow::Error>(r)
            })
            .await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__param_csv" => {
            let op = args["op"].as_str().unwrap_or("export");
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert(
                    "action".into(),
                    json!(if op == "import" { "param_import_csv" } else { "param_export_csv" }),
                );
                if let Some(p) = resolve_opt(&root, &args, "path") {
                    obj.insert("path".into(), json!(p));
                }
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__extract_flver_to_studio3d" => {
            let open_3d = args["open_in_studio3d"].as_bool().unwrap_or(true);
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("flver_export_obj"));
                if let Some(p) = resolve_opt(&root, &args, "container_path") {
                    obj.insert("container_path".into(), json!(p));
                }
                if let Some(p) = resolve_opt(&root, &args, "out_obj_path") {
                    obj.insert("out_obj_path".into(), json!(p));
                }
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", false, json!({ "source": name }));
            if open_3d {
                if let Some(obj_path) = res["output_obj_path"].as_str() {
                    push_studio_action(
                        "studio3d",
                        "import_asset",
                        json!({
                            "path": obj_path,
                            "focus": true,
                            "source": "soulsmod_flver",
                        }),
                    );
                }
            }
            Ok(res)
        }
        "soulsmod__param_diff_merge" => {
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("param_diff_merge"));
                for k in [
                    "vanilla_regulation",
                    "mod_a_regulation",
                    "mod_b_regulation",
                    "write_to",
                ] {
                    if let Some(p) = resolve_opt(&root, &args, k) {
                        obj.insert(k.into(), json!(p));
                    }
                }
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__hks_audit" => {
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("hks_audit"));
                for k in ["vanilla_hks", "mod_a_hks", "mod_b_hks"] {
                    if let Some(p) = resolve_opt(&root, &args, k) {
                        obj.insert(k.into(), json!(p));
                    }
                }
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__hks_merge_function" => {
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("hks_merge_function"));
                for k in ["target_hks", "write_to"] {
                    if let Some(p) = resolve_opt(&root, &args, k) {
                        obj.insert(k.into(), json!(p));
                    }
                }
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__container_io" => {
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("container_io"));
                for k in [
                    "container_path",
                    "out_dir",
                    "template_container",
                    "in_dir",
                    "out_container",
                ] {
                    if let Some(p) = resolve_opt(&root, &args, k) {
                        obj.insert(k.into(), json!(p));
                    }
                }
            }
            tokio::task::spawn_blocking(move || ws.apply_action(payload)).await?
        }
        "soulsmod__generate_weapon_list_lua" => {
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("generate_weapon_list_lua"));
                for k in ["regulation_path", "write_to"] {
                    if let Some(p) = resolve_opt(&root, &args, k) {
                        obj.insert(k.into(), json!(p));
                    }
                }
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", false, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__build_pack" => {
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("build_pack"));
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        "soulsmod__diagnose_pack" => {
            let mut payload = args.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("action".into(), json!("diagnose_pack"));
                for k in ["pack_dir", "vanilla_dir", "mod_a_dir"] {
                    if let Some(p) = resolve_opt(&root, &args, k) {
                        obj.insert(k.into(), json!(p));
                    }
                }
            }
            let res = tokio::task::spawn_blocking(move || ws.apply_action(payload)).await??;
            notify_ui("sync_state", true, json!({ "source": name }));
            Ok(res)
        }
        other => anyhow::bail!("Unknown soulsmod tool: {other}"),
    }
}
