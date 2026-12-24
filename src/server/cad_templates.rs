//! Zero-JS pure-Rust CAD template direct rendering endpoints.
//!
//! Reads pre-baked pure Drawing JSON specs (`<workspace>/cad_templates/14ju/<id>.spec.json`),
//! applies structured `title_block_slots` overrides from `catalog.json` (zero regex parsing),
//! and invokes `maiyulao-cad annotate --create -` + `annotate` (.dwg) + `render` (.jpg) + `audit`.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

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
};

const TEMPLATE_SUBDIR: &str = "cad_templates/14ju";
const OUTPUT_SUBDIR: &str = "cad_out";
const CMD_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_FIELD_CHARS: usize = 80;

#[derive(Deserialize)]
pub(crate) struct RenderTemplateRequest {
    id: String,
    #[serde(default)]
    fields: BTreeMap<String, String>,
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

    let now = Local::now();
    let today_cn = now.format("%Y年%m月%d日").to_string();
    if let Err(e) = apply_title_block_overrides(&mut spec, &entry.title_block_slots, &req.fields, &today_cn) {
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, "SLOT_APPLY_FAILED", e);
    }
    let spec_bytes = match serde_json::to_vec(&spec) {
        Ok(b) => b,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "SPEC_ENCODE_FAILED", e.to_string()),
    };

    let out_dir = ws_root.join(OUTPUT_SUBDIR);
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

    let create_args = vec![
        "annotate".into(), "--create".into(), "-".into(),
        "-o".into(), dxf_s.clone(), "--json".into(),
    ];
    let create_json = match run_cad_cmd(&bin, &create_args, Some(&spec_bytes)).await {
        Ok(v) => v,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CREATE_DXF_FAILED", e),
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
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, "CONVERT_DWG_FAILED", e);
    }

    let render_args = vec![
        "render".into(), dxf_s.clone(),
        "-o".into(), jpg_s, "--theme".into(), "light".into(),
        "--max-px".into(), "1200".into(), "--max-kb".into(), "120".into(), "--json".into(),
    ];
    if let Err(e) = run_cad_cmd(&bin, &render_args, None).await {
        return json_err(StatusCode::INTERNAL_SERVER_ERROR, "RENDER_JPG_FAILED", e);
    }

    let audit_args = vec!["audit".into(), dxf_s, "--json".into()];
    let audit_json = match run_cad_cmd(&bin, &audit_args, None).await {
        Ok(v) => v,
        Err(e) => return json_err(StatusCode::INTERNAL_SERVER_ERROR, "AUDIT_FAILED", e),
    };
    let audit_ok = audit_json.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let dim_overridden = count_dim_overridden(&audit_json);

    let resp = RenderTemplateResponse {
        ok: true,
        id: entry.id,
        title: entry.title,
        dxf_path: format!("{OUTPUT_SUBDIR}/{dxf_name}"),
        dwg_path: format!("{OUTPUT_SUBDIR}/{dwg_name}"),
        jpg_path: format!("{OUTPUT_SUBDIR}/{jpg_name}"),
        preview_url: format!("/agent/cad-templates/output/{jpg_name}"),
        dxf_url: format!("/agent/cad-templates/output/{dxf_name}"),
        dwg_url: format!("/agent/cad-templates/output/{dwg_name}"),
        entities_created,
        audit_ok,
        dim_overridden,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    };
    (StatusCode::OK, Json(resp)).into_response()
}

/// `GET /agent/cad-templates/output/{name}` — serve generated template output strictly from `cad_out/`.
pub async fn get_output_file(
    State(state): State<AgentServiceState>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    if !is_safe_output_name(&name) {
        return json_err(StatusCode::BAD_REQUEST, "INVALID_FILE_NAME", "invalid output file name");
    }
    let out_dir = state.workspace.root().join(OUTPUT_SUBDIR);
    let Ok(canon_dir) = tokio::fs::canonicalize(&out_dir).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(canon_file) = tokio::fs::canonicalize(canon_dir.join(&name)).await else {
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
}
