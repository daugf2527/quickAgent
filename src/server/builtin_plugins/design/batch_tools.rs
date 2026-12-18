//! Batch script execution engine (`design__exec_batch`) for QuickAgent Design Studio.
//! Allows AI models to write Python/JS loops that emit hundreds or thousands of native
//! `rust-design` operations (`add_layer`, `paint_region`, `paint_stroke`, `record_step`, etc.)
//! into an `ops.json` file or inline array and execute the entire painting/prototype script
//! inside QuickAgent's native Rust brush & layer engine in ONE single tool call.

use super::{
    DesignVisualScope, dispatch_with_scope, handle_focus_view, proto_tools, relative_or_display,
    resolve_design_path,
};
use crate::tools::{Workspace, file_edit::display_path};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Map, Value, json};

const MAX_BATCH_OPS: usize = 2000;

fn normalize_tool_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "batch op missing `tool` / `op` name");
    let canonical = if let Some(rest) = trimmed.strip_prefix("design__") {
        format!("design__{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("design.") {
        format!("design__{rest}")
    } else {
        format!("design__{trimmed}")
    };
    ensure!(
        canonical != "design__exec_batch",
        "nested `design__exec_batch` is not allowed"
    );
    Ok(canonical)
}

fn extract_op_call(item: &Value, default_path: Option<&str>) -> Result<(String, Value)> {
    let obj = item
        .as_object()
        .ok_or_else(|| anyhow!("each batch op must be a JSON object"))?;
    let (raw_name, used_name_key) = if let Some(v) = obj.get("tool").and_then(Value::as_str) {
        (v, "tool")
    } else if let Some(v) = obj.get("op").and_then(Value::as_str) {
        (v, "op")
    } else if let Some(v) = obj.get("name").and_then(Value::as_str) {
        (v, "name")
    } else {
        bail!("batch op must have string `tool` or `op` field");
    };
    let tool_name = normalize_tool_name(raw_name)?;

    let mut params: Map<String, Value> = if let Some(nested) = obj.get("args").and_then(Value::as_object)
    {
        nested.clone()
    } else {
        let mut flat = obj.clone();
        flat.remove(used_name_key);
        flat
    };

    if !params.contains_key("path")
        && let Some(p) = default_path
    {
        params.insert("path".to_string(), Value::String(p.to_string()));
    }

    Ok((tool_name, Value::Object(params)))
}

pub(super) fn handle_exec_batch(
    workspace: &Workspace,
    args: &Value,
    visual_scope: Option<&DesignVisualScope>,
) -> Result<Value> {
    let default_path = args["path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let ops_vec: Vec<Value> = if let Some(arr) = args["ops"].as_array() {
        arr.clone()
    } else if let Some(ops_file_raw) = args["ops_file"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let ops_path = resolve_design_path(workspace, ops_file_raw, false)?;
        ensure!(ops_path.is_file(), "ops_file does not exist: {ops_file_raw}");
        let text = std::fs::read_to_string(&ops_path)
            .with_context(|| format!("failed to read ops_file `{}`", display_path(&ops_path)))?;
        let parsed: Value = serde_json::from_str(&text)
            .with_context(|| format!("invalid JSON in ops_file `{ops_file_raw}`"))?;
        if let Some(arr) = parsed.as_array() {
            arr.clone()
        } else if let Some(arr) = parsed.get("ops").and_then(Value::as_array) {
            arr.clone()
        } else {
            bail!("ops_file must contain a JSON array or an object with an `ops` array");
        }
    } else {
        bail!("either `ops` array or `ops_file` path must be provided");
    };

    ensure!(!ops_vec.is_empty(), "batch ops list must not be empty");
    ensure!(
        ops_vec.len() <= MAX_BATCH_OPS,
        "batch exceeds max {} ops (got {}); group multiple strokes per `paint_stroke` op",
        MAX_BATCH_OPS,
        ops_vec.len()
    );

    let stop_on_error = args["stop_on_error"].as_bool().unwrap_or(true);
    let auto_focus = args["auto_focus"].as_bool().unwrap_or(true);
    let note = args["note"].as_str().unwrap_or("").trim().to_string();

    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut errors: Vec<Value> = Vec::new();
    let mut executed_tools: Vec<String> = Vec::new();
    let mut last_result: Option<Value> = None;

    for (idx, item) in ops_vec.iter().enumerate() {
        let parsed = extract_op_call(item, default_path);
        match parsed {
            Ok((tool_name, op_args)) => {
                match dispatch_with_scope(workspace, &tool_name, &op_args, visual_scope) {
                    Ok(res) => {
                        succeeded += 1;
                        if executed_tools.len() < 40 {
                            executed_tools.push(tool_name);
                        }
                        last_result = Some(res);
                    }
                    Err(err) => {
                        failed += 1;
                        let msg = format!("{err:#}");
                        errors.push(json!({
                            "index": idx,
                            "tool": tool_name,
                            "error": msg,
                        }));
                        if stop_on_error {
                            bail!("batch failed at op #{idx} (`{tool_name}`): {msg}");
                        }
                    }
                }
            }
            Err(err) => {
                failed += 1;
                let msg = format!("{err:#}");
                errors.push(json!({
                    "index": idx,
                    "error": msg,
                }));
                if stop_on_error {
                    bail!("batch invalid op #{idx}: {msg}");
                }
            }
        }
    }

    // Optionally attach the generator source script right inside the `.qdesign` (Design-as-Code!)
    let mut attached_script: Option<Value> = None;
    if let Some(script_raw) = args["source_script_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(target_doc) = default_path
        && target_doc.to_ascii_lowercase().ends_with(".qdesign")
    {
        let attach_args = json!({
            "path": target_doc,
            "script_path": script_raw,
            "note": note,
        });
        if let Ok(v) = proto_tools::handle_attach_source_script(workspace, &attach_args) {
            attached_script = Some(v);
        }
    }

    // Focus the document in Design Studio (one-time auto-enter per task on desktop!)
    if auto_focus && let Some(target_doc) = default_path {
        let mut focus_args = json!({ "path": target_doc });
        if !note.is_empty() {
            focus_args["message"] = Value::String(note.clone());
        }
        let _ = handle_focus_view(workspace, &focus_args);
    }

    let resolved_abs = default_path
        .and_then(|p| resolve_design_path(workspace, p, false).ok());
    let resolved_path_display = resolved_abs
        .as_ref()
        .map(|abs| relative_or_display(workspace, abs).replace('\\', "/"));
    let abs_path_display = resolved_abs
        .as_ref()
        .map(|abs| display_path(abs).replace('\\', "/"));

    Ok(json!({
        "ok": failed == 0,
        "path": resolved_path_display,
        "abs_path": abs_path_display,
        "total_ops": ops_vec.len(),
        "succeeded": succeeded,
        "failed": failed,
        "executed_tools_sample": executed_tools,
        "errors": errors,
        "attached_script": attached_script,
        "note": note,
        "last_result": last_result,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::builtin_plugins::design::dispatch;
    use tempfile::tempdir;

    #[test]
    fn exec_batch_runs_ops_file_with_native_brushes_steps_and_source_script() {
        let tmp = tempdir().expect("tempdir");
        let ws = Workspace::new(tmp.path().to_path_buf()).expect("workspace");

        let script_path = tmp.path().join("gen_art.mjs");
        std::fs::write(&script_path, "export const brush = 'flat_painter';\n").unwrap();

        let ops = json!({
            "ops": [
                {
                    "tool": "create_document",
                    "width": 512,
                    "height": 512,
                    "name": "批量测试画稿",
                    "background": "#FFFBF5"
                },
                {
                    "op": "add_layer",
                    "kind": "rect",
                    "name": "底色色块",
                    "x": 40,
                    "y": 40,
                    "width": 432,
                    "height": 432,
                    "radius": 24,
                    "fill": "#1D9E75"
                },
                {
                    "tool": "design__paint_stroke",
                    "layer_name": "厚涂笔触层",
                    "brush": "flat_painter",
                    "blend_mode": "soft_light",
                    "strokes": [
                        {
                            "color": "#F59E0B",
                            "radius": 18,
                            "opacity": 0.8,
                            "points": [[80, 120], [220, 180], [360, 140]]
                        }
                    ]
                },
                {
                    "tool": "record_step",
                    "title": "01 厚涂起稿",
                    "principle": "用平头厚涂笔刷批量铺设大色块"
                }
            ]
        });
        let ops_file = tmp.path().join("batch_ops.json");
        std::fs::write(&ops_file, serde_json::to_string_pretty(&ops).unwrap()).unwrap();

        let out = dispatch(
            &ws,
            "design__exec_batch",
            &json!({
                "path": "demo.qdesign",
                "ops_file": "batch_ops.json",
                "source_script_path": "gen_art.mjs",
                "note": "通过循环脚本批量驱动原生 Rust 笔刷绘制"
            }),
        )
        .expect("exec_batch should succeed");

        assert_eq!(out["ok"], true);
        assert_eq!(out["succeeded"], 4);
        assert_eq!(out["failed"], 0);
        assert!(out["attached_script"]["attached"].as_bool().unwrap_or(false));

        let inspected = dispatch(&ws, "design__inspect", &json!({ "path": "demo.qdesign" }))
            .expect("inspect demo.qdesign");
        assert!(inspected["layer_count"].as_u64().unwrap() >= 2);
        assert_eq!(inspected["steps"].as_array().unwrap().len(), 1);
        assert_eq!(inspected["source_script"]["attached"], true);
        assert_eq!(inspected["source_script"]["language"], "js");
    }
}
