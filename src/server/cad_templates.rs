//! Zero-JS pure-Rust CAD template direct rendering endpoints + session `cad_out/` delete guard.
//!
//! Reads pre-baked pure Drawing JSON specs (`<workspace>/cad_templates/14ju/<id>.spec.json`),
//! or builds live parametric Bureau 14 specs (`cad_templates_param.rs`) when engineering parameters
//! such as `bolt_count`, `shotcrete_mm`, or `advance_m` are provided, applies structured
//! `title_block_slots` overrides from `catalog.json` (zero regex parsing), and invokes
//! `maiyulao-cad annotate --create -` + `annotate` (.dwg) + `render` (.jpg) + `audit`.

use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
    time::{Duration, Instant},
};

const MAX_CONCURRENT_CAD_RENDERS: usize = 2;
static RENDER_SEM: LazyLock<tokio::sync::Semaphore> =
    LazyLock::new(|| tokio::sync::Semaphore::new(MAX_CONCURRENT_CAD_RENDERS));

async fn cleanup_render_artifacts(paths: &[&Path]) {
    for p in paths {
        let _ = tokio::fs::remove_file(p).await;
    }
}

use anyhow::{Result, bail};
use axum::{
    Json,
    extract::{Path as AxumPath, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use crate::server::{
    agent_service::AgentServiceState,
    builtin_plugins::eng_14ju::resolve_cadpeek_bin,
    cad_templates_param::{RenderParams, build_parametric_spec, has_any_param, has_parametric_builder},
};

const TEMPLATE_SUBDIR: &str = "cad_templates/14ju";
const OUTPUT_SUBDIR: &str = "cad_out";
const DIRECT_SCOPE: &str = "direct";
const CMD_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_FIELD_CHARS: usize = 80;

#[derive(Deserialize)]
pub(crate) struct RenderTemplateRequest {
    id: String,
    #[serde(default)]
    fields: BTreeMap<String, String>,
    #[serde(default)]
    params: RenderParams,
    #[serde(default)]
    task_id: Option<String>,
}

#[derive(Deserialize, Clone)]
struct CatalogSlot {
    key: String,
    index: usize,
    #[serde(default)]
    default: String,
}

#[derive(Deserialize, Clone)]
struct CatalogEntry {
    id: String,
    title: String,
    #[serde(default)]
    title_block_slots: Vec<CatalogSlot>,
}

#[derive(Serialize)]
struct RenderTemplateResponse {
    ok: bool,
    id: String,
    title: String,
    dxf_path: String,
    dwg_path: String,
    jpg_path: String,
    preview_url: String,
    dxf_url: String,
    dwg_url: String,
    entities_created: u64,
    audit_ok: bool,
    dim_overridden: u64,
    elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    computed_metrics: Option<BTreeMap<String, Value>>,
}

pub(crate) fn sanitize_task_scope(task_id: &str) -> String {
    let cleaned: String = task_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "unknown".to_owned()
    } else {
        cleaned
    }
}

fn is_safe_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope.len() <= 64
        && scope != "."
        && scope != ".."
        && scope
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Hard P0 isolation guard invoked from `host_tools` before mutating workspace paths.
///
/// Enforces:
/// - Never delete or move `cad_out/` itself or `cad_templates/`.
/// - Never delete, move, or overwrite files inside another session's `cad_out/<other>/` folder.
/// - Never delete, move, or overwrite pre-existing flat files directly under `cad_out/<file>`.
/// - Always allow operations inside the caller's own `cad_out/<task_id>/` subfolder.
pub(crate) fn guard_cad_out_mutation(
    task_id: &str,
    ws_root: &Path,
    tool_name: &str,
    args: &Value,
) -> Result<()> {
    let checks: Vec<(&str, bool)> = match tool_name {
        "delete_path" => vec![("path", true)],
        "rename_path" => vec![("path", true), ("to", false)],
        "copy_path" => vec![("to", false)],
        "write_file" | "edit_file" | "replace_range" => vec![("path", false)],
        _ => return Ok(()),
    };
    let canon_root = ws_root
        .canonicalize()
        .unwrap_or_else(|_| ws_root.to_path_buf());
    let own_scope = sanitize_task_scope(task_id);
    for (field, is_delete_or_move_src) in checks {
        let Some(raw) = args.get(field).and_then(Value::as_str) else {
            continue;
        };
        let Ok(abs_target) = crate::tools::file_edit::workspace_path(ws_root, raw) else {
            continue;
        };
        let Ok(rel) = abs_target.strip_prefix(&canon_root) else {
            continue;
        };
        let comps: Vec<&str> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => s.to_str(),
                _ => None,
            })
            .collect();
        let Some(top) = comps.first().copied() else {
            continue;
        };
        if top == "cad_templates" {
            bail!(
                "CAD_TEMPLATES_PROTECTED: refusing to mutate template assets ('{}').",
                raw
            );
        }
        if top != OUTPUT_SUBDIR {
            continue;
        }
        if comps.len() == 1 {
            bail!(
                "CAD_OUT_DELETE_DENIED: refusing to delete or move the shared cad_out/ directory. Write outputs under 'cad_out/{own_scope}/' instead."
            );
        }
        let child = comps[1];
        if child == own_scope {
            continue;
        }
        if is_delete_or_move_src {
            bail!(
                "CAD_OUT_DELETE_DENIED: refusing to delete or move '{}' (outside your session folder 'cad_out/{own_scope}/'). Save new outputs into 'cad_out/{own_scope}/' or pick a new versioned filename (e.g. _v2.dxf).",
                raw
            );
        }
        if comps.len() >= 3 {
            bail!(
                "CAD_OUT_WRITE_DENIED: refusing to write into another session's folder ('{}'). Write into 'cad_out/{own_scope}/' instead.",
                raw
            );
        }
        if abs_target.exists() {
            bail!(
                "CAD_OUT_OVERWRITE_DENIED: refusing to overwrite existing shared file '{}'. Write into 'cad_out/{own_scope}/' or pick a new versioned filename.",
                raw
            );
        }
    }
    Ok(())
}

fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_safe_output_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 140 || name.contains("..") {
        return false;
    }
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(ext, "jpg" | "jpeg" | "dxf" | "dwg") && is_safe_stem(stem)
}

fn is_safe_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn sanitize_field_value(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    cleaned.trim().chars().take(MAX_FIELD_CHARS).collect()
}

fn apply_title_block_overrides(
    spec: &mut Value,
    slots: &[CatalogSlot],
    fields: &BTreeMap<String, String>,
    today_cn: &str,
) -> Result<(), String> {
    let entities = spec
        .get_mut("entities")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "template spec missing entities array".to_owned())?;
    for slot in slots {
        let Some(ent) = entities.get_mut(slot.index) else {
            return Err(format!(
                "title block slot '{}' index {} out of bounds ({})",
                slot.key,
                slot.index,
                entities.len()
            ));
        };
        if ent.get("type").and_then(Value::as_str) != Some("text") {
            return Err(format!(
                "title block slot '{}' index {} is not a text entity",
                slot.key, slot.index
            ));
        }
        let replacement = match fields.get(&slot.key) {
            Some(v) => {
                let s = sanitize_field_value(v);
                if s.is_empty() { None } else { Some(s) }
            }
            None if slot.key == "date" && slot.default == "<<日期>>" => {
                Some(today_cn.to_owned())
            }
            None => None,
        };
        if let Some(val) = replacement {
            ent["value"] = Value::String(val);
        }
    }
    Ok(())
}

fn json_err(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (
        status,
        Json(json!({ "ok": false, "error_code": code, "message": message.into() })),
    )
        .into_response()
}

async fn run_cad_cmd(
    bin: &Path,
    args: &[String],
    stdin_bytes: Option<&[u8]>,
) -> Result<Value, String> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn {}: {e}", bin.display()))?;
    if let Some(payload) = stdin_bytes {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "missing child stdin".to_owned())?;
        stdin
            .write_all(payload)
            .await
            .map_err(|e| format!("failed to write spec stdin: {e}"))?;
        drop(stdin);
    }
    let output = tokio::time::timeout(CMD_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| format!("maiyulao-cad timed out after {}s", CMD_TIMEOUT.as_secs()))?
        .map_err(|e| format!("failed waiting on maiyulao-cad: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "maiyulao-cad exit {:?}: {} {}",
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        ));
    }
    serde_json::from_slice::<Value>(&output.stdout)
        .map_err(|e| format!("invalid JSON from maiyulao-cad: {e}"))
}

fn short_nonce() -> String {
    let mut buf = [0u8; 3];
    if getrandom::fill(&mut buf).is_err() {
        let nanos = Local::now().timestamp_subsec_nanos();
        buf = [
            (nanos & 0xff) as u8,
            ((nanos >> 8) & 0xff) as u8,
            ((nanos >> 16) & 0xff) as u8,
        ];
    }
    format!("{:02x}{:02x}{:02x}", buf[0], buf[1], buf[2])
}

fn count_dim_overridden(audit_json: &Value) -> u64 {
    audit_json
        .get("summary")
        .and_then(|s| s.get("overridden_dimensions"))
        .and_then(Value::as_u64)
        .or_else(|| {
            audit_json
                .get("overridden_dimensions")
                .and_then(Value::as_array)
                .map(|a| a.len() as u64)
        })
        .unwrap_or(0)
}

/// `POST /agent/cad-templates/render` — zero-JS pure-Rust direct template generation (<1s).
pub async fn render_template(
    State(state): State<AgentServiceState>,
    Json(req): Json<RenderTemplateRequest>,
) -> Response {
    let t0 = Instant::now();
    if !is_safe_id(&req.id) {
        return json_err(StatusCode::BAD_REQUEST, "INVALID_TEMPLATE_ID", "invalid template id");
    }
    let bin = match resolve_cadpeek_bin(None) {
        Ok(b) => b,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CAD_BIN_MISSING", e.to_string()),
    };
    let ws_root: PathBuf = state.workspace.root().to_path_buf();
    let tpl_dir = ws_root.join(TEMPLATE_SUBDIR);
    let catalog_path = tpl_dir.join("catalog.json");
    let catalog_raw = match tokio::fs::read(&catalog_path).await {
        Ok(b) => b,
        Err(e) => {
            return json_err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CATALOG_MISSING",
                format!("cannot read {}: {e}", catalog_path.display()),
            );
        }
    };
    let entries: Vec<CatalogEntry> = match serde_json::from_slice(&catalog_raw) {
        Ok(v) => v,
        Err(e) => {
            return json_err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CATALOG_INVALID",
                format!("invalid catalog.json: {e}"),
            );
        }
    };
    let Some(entry) = entries.into_iter().find(|e| e.id == req.id) else {
        return json_err(StatusCode::NOT_FOUND, "TEMPLATE_NOT_FOUND", format!("unknown template '{}'", req.id));
    };
    let now = Local::now();
    let today_cn = now.format("%Y年%m月%d日").to_string();
    let use_parametric = has_parametric_builder(&req.id);
    let _ = has_any_param(&req.params);
    let (spec_bytes, computed_metrics) = if use_parametric {
        let (spec, summary) =
            match build_parametric_spec(&req.id, &tpl_dir, &req.fields, &req.params, &today_cn) {
                Ok(pair) => pair,
                Err(e) => return json_err(StatusCode::BAD_REQUEST, "INVALID_PARAMS", e),
            };
        let bytes = match serde_json::to_vec(&spec) {
            Ok(b) => b,
            Err(e) => {
                return json_err(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "SPEC_ENCODE_FAILED",
                    e.to_string(),
                );
            }
        };
        (bytes, Some(summary.metrics))
    } else {
        if entry.title_block_slots.is_empty() {
            return json_err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "SLOTS_MISSING",
                format!("template '{}' missing title_block_slots metadata", req.id),
            );
        }
        let spec_path = tpl_dir.join(format!("{}.spec.json", req.id));
        let spec_raw = match tokio::fs::read(&spec_path).await {
            Ok(b) => b,
            Err(e) => {
                return json_err(
                    StatusCode::NOT_FOUND,
                    "SPEC_MISSING",
                    format!("cannot read {}: {e}", spec_path.display()),
                );
            }
        };
        let mut spec: Value = match serde_json::from_slice(&spec_raw) {
            Ok(v) => v,
            Err(e) => {
                return json_err(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "SPEC_INVALID",
                    format!("invalid spec json: {e}"),
                );
            }
        };
        if let Err(e) = apply_title_block_overrides(&mut spec, &entry.title_block_slots, &req.fields, &today_cn) {
            return json_err(StatusCode::INTERNAL_SERVER_ERROR, "SLOT_APPLY_FAILED", e);
        }
        let bytes = match serde_json::to_vec(&spec) {
            Ok(b) => b,
            Err(e) => {
                return json_err(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "SPEC_ENCODE_FAILED",
                    e.to_string(),
                );
            }
        };
        (bytes, None)
    };

    let scope = match req.task_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(tid) => {
            if !tid.starts_with("task_") {
                return json_err(
                    StatusCode::BAD_REQUEST,
                    "INVALID_TASK_SCOPE",
                    "task_id must start with task_",
                );
            }
            let exists = match crate::server::agent_service::open_db(&ws_root) {
                Ok(db) => db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM agent_tasks WHERE id=?1)",
                        [tid],
                        |r| r.get::<_, bool>(0),
                    )
                    .unwrap_or(false),
                Err(_) => false,
            };
            if !exists {
                return json_err(
                    StatusCode::NOT_FOUND,
                    "INVALID_TASK_SCOPE",
                    format!("unknown task_id '{tid}'"),
                );
            }
            sanitize_task_scope(tid)
        }
        None => DIRECT_SCOPE.to_owned(),
    };
    let out_dir = ws_root.join(OUTPUT_SUBDIR).join(&scope);
    if let Err(e) = tokio::fs::create_dir_all(&out_dir).await {
        return json_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "OUT_DIR_FAILED",
            format!("cannot create {}: {e}", out_dir.display()),
        );
    }
    let stem = format!("{}_{}_{}", req.id, now.format("%Y%m%d_%H%M%S"), short_nonce());
    let dxf_name = format!("{stem}.dxf");
    let dwg_name = format!("{stem}.dwg");
    let jpg_name = format!("{stem}.jpg");
    let dxf_abs = out_dir.join(&dxf_name);
    let dwg_abs = out_dir.join(&dwg_name);
    let jpg_abs = out_dir.join(&jpg_name);

    let dxf_s = dxf_abs.to_string_lossy().into_owned();
    let dwg_s = dwg_abs.to_string_lossy().into_owned();
    let jpg_s = jpg_abs.to_string_lossy().into_owned();

    let Ok(_render_permit) = RENDER_SEM.acquire().await else {
        return json_err(StatusCode::SERVICE_UNAVAILABLE, "RENDER_BUSY", "render queue closed");
    };
    let create_args = vec![
        "annotate".into(), "--create".into(), "-".into(),
        "-o".into(), dxf_s.clone(), "--json".into(),
    ];
    let create_json = match run_cad_cmd(&bin, &create_args, Some(&spec_bytes)).await {
        Ok(v) => v,
        Err(e) => {
            cleanup_render_artifacts(&[&dxf_abs, &dwg_abs, &jpg_abs]).await;
            return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CREATE_DXF_FAILED", e);
        }
    };
    let entities_created = create_json
        .get("entities_created")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let dwg_args = vec![
        "annotate".into(), dxf_s.clone(),
        "-o".into(), dwg_s.clone(), "--allow-lossy-dwg".into(), "--json".into(),
    ];
    if let Err(e) = run_cad_cmd(&bin, &dwg_args, None).await {
        cleanup_render_artifacts(&[&dxf_abs, &dwg_abs, &jpg_abs]).await;
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CONVERT_DWG_FAILED", e);
    }

    let render_args = vec![
        "render".into(), dxf_s.clone(),
        "-o".into(), jpg_s, "--theme".into(), "light".into(),
        "--max-px".into(), "1200".into(), "--max-kb".into(), "120".into(), "--json".into(),
    ];
    if let Err(e) = run_cad_cmd(&bin, &render_args, None).await {
        cleanup_render_artifacts(&[&dxf_abs, &dwg_abs, &jpg_abs]).await;
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, "RENDER_JPG_FAILED", e);
    }

    let audit_args = vec!["audit".into(), dxf_s, "--json".into()];
    let audit_json = match run_cad_cmd(&bin, &audit_args, None).await {
        Ok(v) => v,
        Err(e) => {
            cleanup_render_artifacts(&[&dxf_abs, &dwg_abs, &jpg_abs]).await;
            return json_err(StatusCode::INTERNAL_SERVER_ERROR, "AUDIT_FAILED", e);
        }
    };
    let audit_ok = audit_json.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let dim_overridden = count_dim_overridden(&audit_json);

    let resp = RenderTemplateResponse {
        ok: true,
        id: entry.id,
        title: entry.title,
        dxf_path: format!("{OUTPUT_SUBDIR}/{scope}/{dxf_name}"),
        dwg_path: format!("{OUTPUT_SUBDIR}/{scope}/{dwg_name}"),
        jpg_path: format!("{OUTPUT_SUBDIR}/{scope}/{jpg_name}"),
        preview_url: format!("/agent/cad-templates/output/{scope}/{jpg_name}"),
        dxf_url: format!("/agent/cad-templates/output/{scope}/{dxf_name}"),
        dwg_url: format!("/agent/cad-templates/output/{scope}/{dwg_name}"),
        entities_created,
        audit_ok,
        dim_overridden,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        computed_metrics,
    };
    (StatusCode::OK, Json(resp)).into_response()
}

async fn serve_cad_out_file(state: &AgentServiceState, rel_parts: &[&str], name: &str) -> Response {
    if !is_safe_output_name(name) {
        return json_err(StatusCode::BAD_REQUEST, "INVALID_FILE_NAME", "invalid output file name");
    }
    let out_dir = state.workspace.root().join(OUTPUT_SUBDIR);
    let Ok(canon_dir) = tokio::fs::canonicalize(&out_dir).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut target = canon_dir.clone();
    for part in rel_parts {
        target.push(part);
    }
    target.push(name);
    let Ok(canon_file) = tokio::fs::canonicalize(&target).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !canon_file.starts_with(&canon_dir) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(bytes) = tokio::fs::read(&canon_file).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let content_type = match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "dxf" => "application/dxf",
        "dwg" => "application/octet-stream",
        _ => "application/octet-stream",
    };
    if ext == "dxf" || ext == "dwg" {
        let disp = format!("attachment; filename=\"{name}\"");
        return (
            [
                (header::CONTENT_TYPE, content_type.to_owned()),
                (header::CONTENT_DISPOSITION, disp),
                (header::CACHE_CONTROL, "private, max-age=3600".to_owned()),
            ],
            bytes,
        )
            .into_response();
    }
    (
        [
            (header::CONTENT_TYPE, content_type.to_owned()),
            (header::CACHE_CONTROL, "private, max-age=3600".to_owned()),
        ],
        bytes,
    )
        .into_response()
}

/// `GET /agent/cad-templates/output/{name}` — backward-compatible flat `cad_out/` serving.
pub async fn get_output_file(
    State(state): State<AgentServiceState>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    serve_cad_out_file(&state, &[], &name).await
}

/// `GET /agent/cad-templates/output/{scope}/{name}` — serve session-scoped `cad_out/<scope>/` outputs.
pub async fn get_output_file_scoped(
    State(state): State<AgentServiceState>,
    AxumPath((scope, name)): AxumPath<(String, String)>,
) -> Response {
    if !is_safe_scope(&scope) {
        return json_err(StatusCode::BAD_REQUEST, "INVALID_SCOPE", "invalid output scope");
    }
    serve_cad_out_file(&state, &[scope.as_str()], &name).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ids_and_output_names_strictly() {
        assert!(is_safe_id("a3_blank_1to75"));
        assert!(!is_safe_id("../etc/passwd"));
        assert!(!is_safe_id("A3_UPPER"));
        assert!(!is_safe_id(""));

        assert!(is_safe_output_name("tunnel_arch_support_20261224_073000_ab12cd.dwg"));
        assert!(is_safe_output_name("tunnel_arch_support_20261224_073000_ab12cd.jpg"));
        assert!(!is_safe_output_name("../secret.dxf"));
        assert!(!is_safe_output_name("a/b.jpg"));
        assert!(!is_safe_output_name("run.sh"));
    }

    #[test]
    fn applies_title_block_overrides_and_auto_date() {
        let mut spec = json!({
            "entities": [
                { "type": "line", "from": [0, 0], "to": [10, 0] },
                { "type": "text", "value": "<<工程名称>>" },
                { "type": "text", "value": "<<日期>>" }
            ]
        });
        let slots = vec![
            CatalogSlot { key: "project".into(), index: 1, default: "<<工程名称>>".into() },
            CatalogSlot { key: "date".into(), index: 2, default: "<<日期>>".into() },
        ];
        let mut fields = BTreeMap::new();
        fields.insert("project".into(), "富民抽水蓄能\n一标".into());
        apply_title_block_overrides(&mut spec, &slots, &fields, "2026年12月24日").unwrap();
        assert_eq!(spec["entities"][1]["value"], "富民抽水蓄能 一标");
        assert_eq!(spec["entities"][2]["value"], "2026年12月24日");
    }

    #[test]
    fn guard_cad_out_blocks_cross_session_and_shared_deletes() {
        let ws = std::env::temp_dir().join(format!("cad_guard_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ws);
        std::fs::create_dir_all(ws.join("cad_out/task_a")).unwrap();
        std::fs::create_dir_all(ws.join("cad_out/task_b")).unwrap();
        std::fs::create_dir_all(ws.join("cad_templates/14ju")).unwrap();
        std::fs::write(ws.join("cad_out/shared.dxf"), b"x").unwrap();
        std::fs::write(ws.join("cad_out/task_a/r1.dxf"), b"a").unwrap();
        std::fs::write(ws.join("cad_out/task_b/draft.dxf"), b"b").unwrap();

        // Blocked: deleting cad_out root, other session, flat shared file, cad_templates
        assert!(guard_cad_out_mutation("task_b", &ws, "delete_path", &json!({"path": "cad_out", "recursive": true})).is_err());
        assert!(guard_cad_out_mutation("task_b", &ws, "delete_path", &json!({"path": "cad_out/task_a/r1.dxf"})).is_err());
        assert!(guard_cad_out_mutation("task_b", &ws, "delete_path", &json!({"path": "cad_out/task_a", "recursive": true})).is_err());
        assert!(guard_cad_out_mutation("task_b", &ws, "delete_path", &json!({"path": "cad_out/shared.dxf"})).is_err());
        assert!(guard_cad_out_mutation("task_b", &ws, "delete_path", &json!({"path": "cad_templates/14ju/a3_blank_1to75.dxf"})).is_err());
        assert!(guard_cad_out_mutation("task_b", &ws, "write_file", &json!({"path": "cad_templates/14ju/evil.spec.json", "content": "{}"})).is_err());
        assert!(guard_cad_out_mutation("task_b", &ws, "copy_path", &json!({"from": "a", "to": "cad_templates/14ju/x.dxf"})).is_err());
        assert!(guard_cad_out_mutation("task_b", &ws, "rename_path", &json!({"path": "cad_out/task_a/r1.dxf", "to": "cad_out/task_b/stolen.dxf"})).is_err());
        assert!(guard_cad_out_mutation("task_b", &ws, "write_file", &json!({"path": "cad_out/task_a/overwrite.dxf", "content": "x"})).is_err());
        assert!(guard_cad_out_mutation("task_b", &ws, "copy_path", &json!({"from": "a", "to": "cad_out/shared.dxf"})).is_err());

        // Allowed: deleting/writing inside own session folder, creating brand-new temp file outside cad_out
        assert!(guard_cad_out_mutation("task_b", &ws, "delete_path", &json!({"path": "cad_out/task_b/draft.dxf"})).is_ok());
        assert!(guard_cad_out_mutation("task_b", &ws, "write_file", &json!({"path": "cad_out/task_b/new.dxf", "content": "ok"})).is_ok());
        assert!(guard_cad_out_mutation("task_b", &ws, "delete_path", &json!({"path": "tmp_note.txt"})).is_ok());
        // Allowed: non-existing flat file write for backward compat
        assert!(guard_cad_out_mutation("task_b", &ws, "write_file", &json!({"path": "cad_out/brand_new_flat.dxf", "content": "ok"})).is_ok());

        let _ = std::fs::remove_dir_all(&ws);
    }
}
