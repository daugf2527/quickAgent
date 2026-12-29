//! 14th Bureau Hydropower Engineering Special Toolkit built-in plugin (namespace: `十四局工程`):
//! - `检索知识库` (alias `rag_v2_search`): bridges `rag-go` v2 3D taxonomy retrieval + `/api/v1/documents/{id}/outline`
//! - `查询知识图谱` (alias `rag_v2_kg_query`): bridges `rag-go` v2 Knowledge Graph APIs (`/api/v1/kg/tools/*` + `/api/v1/kg/code/*`)
//! - `解析CAD图纸` (alias `cadpeek_extract`): talks directly to a persistent pure-Rust `maiyulao-cad mcp` stdio server (zero Python glue) with unified `{ok, mode, count, drawings}` output
//! - `识别扫描蓝图` (alias `scan_blueprint_extract`): bridges `scan_blueprint_parser.py` (native text fast-path + Bailian VLM + intranet PaddleOCR VL fallback)
//! - `方案合规审稿` (alias `shield_v3_review`): bridges `universal_shield_v3.py` for construction plan review + OOXML comments
//! - `生成十章方案` (alias `plan_build_and_deliver`): orchestrates 2.1.31 two-phase 10-chapter plan build + zero-Docker LibreOffice 3-round TOC + Shield V3 gate
//! - `check_word_server_guardrail`: blocks `word-server` from exporting/editing/annotating engineering `.docx`

mod edition;
use standard_retrieval::reference;
use crate::{
    server::plugin_protocol::{NativeContributions, NativeTool, ToolPermission},
    server::skill_packages::Package,
    tools::Workspace,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout},
    sync::Mutex as AsyncMutex,
};

const FALLBACK_MAIYULAO_BIN: &str = ".local/bin/maiyulao-cad";
const FALLBACK_CADPEEK_BIN: &str = ".local/bin/cadpeek-rs";
const DEFAULT_SHIELD_V3_SCRIPT: &str = "/home/sunsun/work/v2-landing/agent-v5/packages/14ju-excavation-plan/2.1.31/skills/v5-autonomous-engine/scripts/universal_shield_v3.py";
const DEFAULT_SCAN_BLUEPRINT_2131_SCRIPT: &str = "/home/sunsun/work/v2-landing/agent-v5/packages/14ju-excavation-plan/2.1.31/skills/v5-autonomous-engine/scripts/scan_blueprint_parser.py";
const DEFAULT_PACKAGE_2131_DIR: &str = "/home/sunsun/work/v2-landing/agent-v5/packages/14ju-excavation-plan/2.1.31";
const DEFAULT_DELIVERY_SCRIPT: &str = "/home/sunsun/work/v2-landing/agent-v5/skills/document-renderer/scripts/delivery.py";
const DEFAULT_TOKEN_CFG_REL: &str = ".config/14ju-qianwen-token-plan.json";
const DEFAULT_RAG_V2_URL: &str = "http://127.0.0.1:9100";

const DOCX_INSPECT_DEFAULT_TIMEOUT_SECS: u64 = 30;
const DOCX_INSPECT_MIN_TIMEOUT_SECS: u64 = 5;
const DOCX_INSPECT_MAX_TIMEOUT_SECS: u64 = 120;
const DOCX_INSPECT_DEFAULT_LIMIT: u64 = 300;
const DOCX_INSPECT_MAX_LIMIT: u64 = 500;
const DOCX_TRACK_CHANGES_DEFAULT_TIMEOUT_SECS: u64 = 120;
const DOCX_TRACK_CHANGES_MIN_TIMEOUT_SECS: u64 = 10;
const DOCX_TRACK_CHANGES_MAX_TIMEOUT_SECS: u64 = 300;
const RAG_RETRY_DEADLINE_SECS: u64 = 40;
const RAG_PER_ATTEMPT_TIMEOUT_SECS: u64 = 18;
const RAG_DEFAULT_TEXT_TOP_K: u64 = 8;
const RAG_MAX_TEXT_TOP_K: u64 = 20;
const RAG_DEFAULT_IMAGE_TOP_K: u64 = 3;
const RAG_MAX_IMAGE_TOP_K: u64 = 5;

const ENGINEERING_WORD_GUARDRAIL_MSG: &str = "ENGINEERING_WORD_GUARDRAIL: 严禁使用 word-server (office/crates/word-server) 编辑、导出或批注施工方案 .docx（不支持 comments.xml 批注、TOC 目录刷新及合并单元格表格）。请改走 Python OOXML 外置引擎（如 document-renderer）或调用 十四局工程.方案合规审稿 (universal_shield_v3.py)。";

fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

fn python_executable() -> String {
    if let Ok(py) = env::var("PYTHON_BIN")
        && !py.trim().is_empty()
    {
        return py;
    }
    if cfg!(windows) {
        "python".to_owned()
    } else {
        "python3".to_owned()
    }
}

fn shield_python_executable() -> String {
    for env_key in ["SHIELD_V3_PYTHON", "PYTHON_BIN"] {
        if let Ok(py) = env::var(env_key)
            && !py.trim().is_empty()
        {
            return py;
        }
    }
    let mut candidates = vec![PathBuf::from("/home/sunsun/work/14ju-lab/.venv-render/bin/python")];
    if let Some(home) = home_dir() {
        candidates.push(home.join(".venv-html-to-docx/bin/python3"));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    python_executable()
}

fn docx_track_changes_python_executable() -> String {
    if let Ok(py) = env::var("DOCX_TRACK_CHANGES_PYTHON")
        && !py.trim().is_empty()
    {
        return py;
    }
    shield_python_executable()
}

fn configure_subprocess(cmd: &mut tokio::process::Command) {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
}

fn resolve_input_path(workspace: &Workspace, raw: &str) -> Result<PathBuf> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "path must not be empty");
    let candidate = Path::new(trimmed);
    ensure!(
        !candidate
            .components()
            .any(|c| matches!(c, Component::ParentDir)),
        "parent traversal (`..`) is not allowed in path `{trimmed}`"
    );
    let ws_canon = workspace
        .root()
        .canonicalize()
        .unwrap_or_else(|_| workspace.root().to_path_buf());
    let resolved = if candidate.is_absolute() {
        crate::tools::file_edit::strip_verbatim_prefix(candidate)
    } else {
        workspace.root().join(trimmed)
    };
    // Canonicalize the deepest existing ancestor so both existing symlink escapes
    // and non-existent output_dir paths are strictly confined inside workspace.root().
    let resolved_canon = if resolved.exists() {
        resolved
            .canonicalize()
            .with_context(|| format!("failed to canonicalize path `{trimmed}`"))?
    } else {
        let mut ancestor = resolved.as_path();
        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        while !ancestor.exists() {
            if let Some(name) = ancestor.file_name() {
                tail.push(name.to_os_string());
            }
            match ancestor.parent() {
                Some(parent) => ancestor = parent,
                None => bail!("path `{trimmed}` escapes workspace root"),
            }
        }
        let mut base = ancestor
            .canonicalize()
            .with_context(|| format!("failed to canonicalize ancestor of `{trimmed}`"))?;
        for part in tail.into_iter().rev() {
            base.push(part);
        }
        base
    };
    ensure!(
        resolved_canon.starts_with(&ws_canon),
        "OUTSIDE_WORKSPACE: path `{trimmed}` resolves outside workspace root"
    );
    Ok(resolved_canon)
}

pub(crate) fn resolve_cadpeek_bin(explicit: Option<&str>) -> Result<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(raw));
    }
    for env_key in ["MAIYULAO_CAD_BIN", "CADPEEK_BIN", "CADPEEK_PATH"] {
        if let Ok(raw) = env::var(env_key)
            && !raw.trim().is_empty()
        {
            candidates.push(PathBuf::from(raw.trim()));
        }
    }
    if let Some(home) = home_dir() {
        candidates.push(home.join(FALLBACK_MAIYULAO_BIN));
        candidates.push(home.join(FALLBACK_CADPEEK_BIN));
    }
    for candidate in &candidates {
        if candidate.is_file() {
            return Ok(candidate.clone());
        }
    }
    let path_names: &[&str] = if cfg!(windows) {
        &["maiyulao-cad.exe", "cadpeek-rs.exe"]
    } else {
        &["maiyulao-cad", "cadpeek-rs"]
    };
    for bin_name in path_names {
        if let Some(found) = find_in_path(bin_name) {
            return Ok(found);
        }
    }
    bail!(
        "maiyulao-cad binary not found (checked MAIYULAO_CAD_BIN, CADPEEK_BIN, ~/.local/bin/maiyulao-cad, and PATH)"
    )
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    env::split_paths(&path_var)
        .map(|dir| dir.join(bin))
        .find(|p| p.is_file())
}

fn resolve_shield_script(explicit: Option<&str>) -> Result<PathBuf> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(raw);
        ensure!(path.is_file(), "shield_v3 script not found: {}", path.display());
        return Ok(path);
    }
    if let Ok(raw) = env::var("SHIELD_V3_SCRIPT")
        && !raw.trim().is_empty()
    {
        let path = PathBuf::from(raw.trim());
        ensure!(path.is_file(), "SHIELD_V3_SCRIPT not found: {}", path.display());
        return Ok(path);
    }
    let path = PathBuf::from(DEFAULT_SHIELD_V3_SCRIPT);
    if path.is_file() {
        return Ok(path);
    }
    bail!(
        "universal_shield_v3.py not found (checked SHIELD_V3_SCRIPT and {})",
        DEFAULT_SHIELD_V3_SCRIPT
    )
}

fn resolve_track_changes_script() -> Result<PathBuf> {
    if let Ok(raw) = env::var("DOCX_TRACK_CHANGES_SCRIPT")
        && !raw.trim().is_empty()
    {
        let path = PathBuf::from(raw.trim());
        ensure!(
            path.is_file(),
            "DOCX_TRACK_CHANGES_SCRIPT not found: {}",
            path.display()
        );
        return Ok(path);
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    candidates.push(
        crate::resources::root()
            .join("src/server/builtin_plugins/eng_14ju/docx_track_changes.py"),
    );
    candidates.push(PathBuf::from(
        "/home/sunsun/work/v2-landing/scripts/docx_track_changes.py",
    ));
    if let Ok(shield) = resolve_shield_script(None)
        && let Some(parent) = shield.parent()
    {
        candidates.push(parent.join("docx_track_changes.py"));
    }
    for path in &candidates {
        if path.is_file() {
            return Ok(path.clone());
        }
    }
    bail!(
        "docx_track_changes.py not found (checked DOCX_TRACK_CHANGES_SCRIPT and {:?})",
        candidates
    )
}

fn resolve_docx_inspect_script() -> Result<PathBuf> {
    if let Ok(raw) = env::var("DOCX_INSPECT_SCRIPT")
        && !raw.trim().is_empty()
    {
        let path = PathBuf::from(raw.trim());
        ensure!(
            path.is_file(),
            "DOCX_INSPECT_SCRIPT not found: {}",
            path.display()
        );
        return Ok(path);
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(shield) = resolve_shield_script(None)
        && let Some(parent) = shield.parent()
    {
        candidates.push(parent.join("docx_inspect.py"));
    }
    candidates.push(
        crate::resources::root()
            .join("src/server/builtin_plugins/eng_14ju/docx_inspect.py"),
    );
    candidates.push(PathBuf::from(
        "/home/sunsun/work/v2-landing/scripts/docx_inspect.py",
    ));
    for path in &candidates {
        if path.is_file() {
            return Ok(path.clone());
        }
    }
    bail!(
        "docx_inspect.py not found (checked DOCX_INSPECT_SCRIPT and {:?})",
        candidates
    )
}

async fn execute_docx_inspect(
    workspace: Arc<Workspace>,
    http: reqwest::Client,
    args: Value,
) -> Result<Value> {
    let raw_input = args["input_docx"]
        .as_str()
        .context("读取Word文档 requires `input_docx`")?;
    let input_docx = resolve_input_path(&workspace, raw_input)?;
    ensure!(
        input_docx.is_file(),
        "input_docx not found: {}",
        input_docx.display()
    );
    ensure!(
        input_docx
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("docx")),
        "input_docx must be a .docx file: {}",
        input_docx.display()
    );

    let mode = args["mode"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("detail")
        .to_ascii_lowercase();
    let is_overview = mode == "overview";
    let offset = args["offset"].as_u64().unwrap_or(0);
    let limit = args["limit"]
        .as_u64()
        .unwrap_or(DOCX_INSPECT_DEFAULT_LIMIT)
        .clamp(1, DOCX_INSPECT_MAX_LIMIT);
    let search = args["search"].as_str().unwrap_or("").trim().to_owned();
    let include_tables = args["include_tables"]
        .as_bool()
        .unwrap_or(!is_overview && (offset == 0 || !search.is_empty()));
    let include_text = args["include_text"].as_bool().unwrap_or(!is_overview);
    let check_standards = args["check_standards"]
        .as_bool()
        .unwrap_or(is_overview || offset == 0);
    let timeout_secs = args["timeout_secs"]
        .as_u64()
        .unwrap_or(DOCX_INSPECT_DEFAULT_TIMEOUT_SECS)
        .clamp(
            DOCX_INSPECT_MIN_TIMEOUT_SECS,
            DOCX_INSPECT_MAX_TIMEOUT_SECS,
        );

    let script = resolve_docx_inspect_script()?;
    let mut cmd = tokio::process::Command::new(shield_python_executable());
    configure_subprocess(&mut cmd);
    cmd.arg(&script)
        .arg(&input_docx)
        .arg("--mode")
        .arg(if is_overview { "overview" } else { "detail" })
        .arg("--offset")
        .arg(offset.to_string())
        .arg("--limit")
        .arg(limit.to_string())
        .arg("--include-tables")
        .arg(if include_tables { "true" } else { "false" })
        .arg("--include-text")
        .arg(if include_text { "true" } else { "false" });
    if !search.is_empty() {
        cmd.arg("--search").arg(&search);
    }
    if check_standards {
        cmd.arg("--with-std-texts");
    }

    let started = Instant::now();
    let output = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .context("读取Word文档 timed out")??;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        tracing::warn!(
            tool = "读取Word文档",
            input = %raw_input,
            elapsed_ms,
            exit_code = ?output.status.code(),
            stderr = %stderr.trim(),
            "docx_inspect failed"
        );
        bail!(
            "读取Word文档 failed (exit {:?}): {} {}",
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut report: Value = serde_json::from_str(stdout.trim())
        .with_context(|| format!("invalid JSON from docx_inspect.py: {}", stdout.trim()))?;

    let ws_root = workspace
        .root()
        .canonicalize()
        .unwrap_or_else(|_| workspace.root().to_path_buf());
    let input_canon = input_docx
        .canonicalize()
        .unwrap_or_else(|_| input_docx.clone());
    let rel_in = input_canon
        .strip_prefix(&ws_root)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"));
    report["path"] = json!(rel_in.as_deref().unwrap_or(raw_input));

    let std_texts = report
        .as_object_mut()
        .and_then(|obj| obj.remove("standard_scan_texts"));

    if check_standards {
        let texts = std_texts.unwrap_or_else(|| json!([]));
        match rag_base_url(&args) {
            Ok(base_url) => {
                let mut payload = json!({ "texts": texts });
                if let Some(libs) = args.get("selected_libraries").filter(|v| v.is_array()) {
                    payload["selected_libraries"] = libs.clone();
                }
                if let Some(day) = args["as_of_date"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    payload["as_of_date"] = json!(day);
                }
                let url = format!("{base_url}/api/v1/standards/check-batch");
                let req = rag_auth_header(http.post(&url).json(&payload));
                match read_rag(req).await {
                    Ok(ledger) => {
                        report["standard_ledger_ok"] = json!(true);
                        report["standard_ledger"] = ledger;
                    }
                    Err(err) => {
                        tracing::warn!(
                            tool = "读取Word文档",
                            input = %raw_input,
                            error = %err,
                            "check-batch ledger call failed"
                        );
                        report["standard_ledger_ok"] = json!(false);
                        report["standard_ledger_error"] = json!(err.to_string());
                    }
                }
            }
            Err(err) => {
                report["standard_ledger_ok"] = json!(false);
                report["standard_ledger_error"] = json!(err.to_string());
            }
        }
    }
    if !is_overview && offset == 0 && search.is_empty() {
        let total_p = report["stats"]["paragraphs"].as_u64().unwrap_or(0);
        if total_p > 600 {
            report["navigation_hint"] = json!(format!(
                "文档共 {total_p} 段，建议先调 mode=\"overview\" 拿章节目录/核心章节定位/表格索引，再用 search=\"关键词\" 或 offset/limit 精读核心段，勿逐页盲翻。"
            ));
        }
    }
    tracing::info!(
        tool = "读取Word文档",
        input = %raw_input,
        elapsed_ms,
        paragraphs = report["stats"]["paragraphs"].as_u64().unwrap_or(0),
        comments = report["stats"]["comments"].as_u64().unwrap_or(0),
        ledger_ok = report["standard_ledger_ok"].as_bool().unwrap_or(false),
        "docx_inspect completed"
    );

    Ok(report)
}

fn extract_lifecycle_violations(ledger: &Value) -> Vec<(String, Value)> {
    use standard_retrieval::standard_edition::key as std_key;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();

    if let Some(alerts) = ledger["abolished_alerts"].as_array() {
        for item in alerts {
            let status = item["status"]
                .as_str()
                .unwrap_or("abolished")
                .trim()
                .to_ascii_lowercase();
            if matches!(
                status.as_str(),
                "pending_abolish" | "transition_active" | "active"
            ) {
                continue;
            }
            let code = item["standard_code"].as_str().unwrap_or("").trim();
            if code.is_empty() {
                continue;
            }
            let dedup = format!("abolished|{}", std_key(code));
            if seen.insert(dedup.clone()) {
                out.push((
                    dedup,
                    json!({
                        "kind": "abolished",
                        "standard_code": code,
                        "status": status,
                        "replaced_by": item.get("replaced_by").cloned().unwrap_or(Value::Null),
                        "alert": item.get("alert").cloned().unwrap_or(Value::Null),
                    }),
                ));
            }
        }
    }

    if let Some(notices) = ledger["upcoming_notices"].as_array() {
        for item in notices {
            let status = item["status"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if status != "upcoming" {
                continue;
            }
            let code = item["upcoming_standard_code"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| item["standard_code"].as_str())
                .unwrap_or("")
                .trim();
            if code.is_empty() {
                continue;
            }
            let dedup = format!("upcoming|{}", std_key(code));
            if seen.insert(dedup.clone()) {
                out.push((
                    dedup,
                    json!({
                        "kind": "upcoming",
                        "standard_code": code,
                        "status": "upcoming",
                        "effective_date": item.get("effective_date").cloned().unwrap_or(Value::Null),
                        "notice": item.get("notice").cloned().unwrap_or(Value::Null),
                    }),
                ));
            }
        }
    }

    if let Some(records) = ledger["lifecycle_records"].as_array() {
        for item in records {
            if item["match_kind"].as_str() != Some("exact") {
                continue;
            }
            let status = item["norm_status"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let bucket = match status.as_str() {
                "upcoming" => "upcoming",
                "abolished" | "superseded" => "abolished",
                _ => continue,
            };
            let code = item["standard_code"].as_str().unwrap_or("").trim();
            if code.is_empty() {
                continue;
            }
            let dedup = format!("{bucket}|{}", std_key(code));
            if seen.insert(dedup.clone()) {
                out.push((
                    dedup,
                    json!({
                        "kind": bucket,
                        "standard_code": code,
                        "status": status,
                        "standard_name": item.get("standard_name").cloned().unwrap_or(Value::Null),
                        "effective_date": item.get("effective_date").cloned().unwrap_or(Value::Null),
                        "abolish_date": item.get("abolish_date").cloned().unwrap_or(Value::Null),
                        "superseded_by": item.get("superseded_by").cloned().unwrap_or(Value::Null),
                    }),
                ));
            }
        }
    }

    if let Some(titles) = ledger["old_title_alerts"].as_array() {
        for item in titles {
            let code = item["standard_code"].as_str().unwrap_or("").trim();
            let title = item["old_title"]
                .as_str()
                .or_else(|| item["matched_title"].as_str())
                .or_else(|| item["title"].as_str())
                .unwrap_or("")
                .trim();
            if code.is_empty() && title.is_empty() {
                continue;
            }
            let dedup = format!("old_title|{}|{}", std_key(code), std_key(title));
            if seen.insert(dedup.clone()) {
                out.push((
                    dedup,
                    json!({
                        "kind": "old_title",
                        "standard_code": code,
                        "old_title": title,
                        "detail": item.clone(),
                    }),
                ));
            }
        }
    }

    out
}

fn norm_std_title(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !"《》“”\"'()（）·—–-_:：,，;；、".contains(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Split an optional trailing `<YYYY>年版` marker so omitting the parenthetical
/// revision-year suffix on a standard's canonical title does not cause a false
/// mismatch (while an explicit *different* revision year still gets flagged).
fn split_title_edition_year(norm: &str) -> (&str, Option<&str>) {
    if let Some(stem) = norm.strip_suffix("年版")
        && stem.len() >= 4
    {
        let split_at = stem.len() - 4;
        if stem.is_char_boundary(split_at) {
            let year = &stem[split_at..];
            if year.bytes().all(|b| b.is_ascii_digit()) {
                return (&stem[..split_at], Some(year));
            }
        }
    }
    (norm, None)
}

/// Generic SSOT invariant check: when a revision writes `《title》（code）` or
/// `code《title》`, verify `title` matches `lifecycle_records[].standard_name`
/// from rag-go (catches cross-edition title swaps such as putting a 2026 title
/// on a 2011 standard code, with zero hardcoded standard numbers).
fn extract_title_code_mismatches(text: &str, ledger: &Value) -> Vec<(String, Value)> {
    use standard_retrieval::standard_edition::key as std_key;
    use std::sync::LazyLock;
    static TITLE_THEN_CODE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"《([^》]{2,60})》\s*[（(]\s*([A-Z]{2,6}(?:/[A-Z])?\s*\d+(?:\.\d+)?[-－—]\d{2,4})\s*[)）]",
        )
        .unwrap()
    });
    static CODE_THEN_TITLE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"([A-Z]{2,6}(?:/[A-Z])?\s*\d+(?:\.\d+)?[-－—]\d{2,4})\s*《([^》]{2,60})》",
        )
        .unwrap()
    });
    let mut name_by_code = std::collections::BTreeMap::<String, (String, String)>::new();
    if let Some(records) = ledger["lifecycle_records"].as_array() {
        for rec in records {
            let code = rec["standard_code"].as_str().unwrap_or("").trim();
            let name = rec["standard_name"].as_str().unwrap_or("").trim();
            if !code.is_empty() && !name.is_empty() {
                name_by_code
                    .entry(std_key(code))
                    .or_insert_with(|| (code.to_owned(), name.to_owned()));
            }
        }
    }
    if name_by_code.is_empty() {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut check_pair = |raw_title: &str, raw_code: &str| {
        let key = std_key(raw_code);
        let Some((canon_code, expected_name)) = name_by_code.get(&key) else {
            return;
        };
        let norm_actual = norm_std_title(raw_title);
        let norm_expected = norm_std_title(expected_name);
        let (base_actual, year_actual) = split_title_edition_year(&norm_actual);
        let (base_expected, year_expected) = split_title_edition_year(&norm_expected);
        if base_actual.is_empty() || base_expected.is_empty() {
            return;
        }
        let year_conflict = match (year_actual, year_expected) {
            (Some(a), Some(e)) => a != e,
            _ => false,
        };
        if base_actual == base_expected && !year_conflict {
            return;
        }
        let dedup = format!("title_code_mismatch|{key}|{norm_actual}");
        if seen.insert(dedup.clone()) {
            out.push((
                dedup,
                json!({
                    "kind": "title_code_mismatch",
                    "standard_code": canon_code,
                    "actual_title": raw_title.trim(),
                    "expected_title": expected_name,
                    "message": format!("标准编号 {canon_code} 对应的权威书名为《{expected_name}》，与修订文本所写《{}》不符（疑串用相邻版次书名）。", raw_title.trim()),
                }),
            ));
        }
    };
    for cap in TITLE_THEN_CODE.captures_iter(text) {
        check_pair(&cap[1], &cap[2]);
    }
    for cap in CODE_THEN_TITLE.captures_iter(text) {
        check_pair(&cap[2], &cap[1]);
    }
    out
}

async fn check_batch_texts(
    http: &reqwest::Client,
    base_url: &str,
    texts: &[String],
    as_of_date: Option<&str>,
) -> Result<Value> {
    let mut payload = json!({ "texts": texts });
    if let Some(day) = as_of_date {
        payload["as_of_date"] = json!(day);
    }
    let url = format!("{base_url}/api/v1/standards/check-batch");
    read_rag(rag_auth_header(http.post(&url).json(&payload))).await
}

enum LifecycleGateOutcome {
    Clean,
    Skipped(String),
    Violations(Vec<Value>),
}

async fn check_revisions_lifecycle(
    http: &reqwest::Client,
    args: &Value,
    revisions: &[Value],
) -> LifecycleGateOutcome {
    let edits: Vec<(usize, String, String)> = revisions
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let new_text = item["new"].as_str().map(str::trim).filter(|s| !s.is_empty())?;
            let old_text = item["old"].as_str().map(str::trim).unwrap_or("");
            Some((idx, old_text.to_owned(), new_text.to_owned()))
        })
        .collect();
    if edits.is_empty() {
        return LifecycleGateOutcome::Clean;
    }
    let base_url = match rag_base_url(args) {
        Ok(u) => u,
        Err(err) => return LifecycleGateOutcome::Skipped(err.to_string()),
    };
    let as_of_date = args["as_of_date"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let all_new: Vec<String> = edits.iter().map(|(_, _, n)| n.clone()).collect();
    let batch_ledger = match check_batch_texts(http, &base_url, &all_new, as_of_date).await {
        Ok(v) => v,
        Err(err) => return LifecycleGateOutcome::Skipped(err.to_string()),
    };
    if extract_lifecycle_violations(&batch_ledger).is_empty()
        && edits
            .iter()
            .all(|(_, _, n)| extract_title_code_mismatches(n, &batch_ledger).is_empty())
    {
        return LifecycleGateOutcome::Clean;
    }

    // Per-revision diff prevents an already-present legacy code in revision A
    // from masking a newly introduced violation in revision B.
    let mut introduced = Vec::new();
    for (idx, old_text, new_text) in edits {
        let rev_new_ledger =
            match check_batch_texts(http, &base_url, &[new_text.clone()], as_of_date).await {
                Ok(v) => v,
                Err(err) => return LifecycleGateOutcome::Skipped(err.to_string()),
            };
        let mut rev_new_violations = extract_lifecycle_violations(&rev_new_ledger);
        rev_new_violations.extend(extract_title_code_mismatches(&new_text, &rev_new_ledger));
        if rev_new_violations.is_empty() {
            continue;
        }
        let old_keys: BTreeSet<String> = if old_text.is_empty() {
            BTreeSet::new()
        } else {
            let rev_old_ledger =
                match check_batch_texts(http, &base_url, &[old_text.clone()], as_of_date).await {
                    Ok(v) => v,
                    Err(err) => return LifecycleGateOutcome::Skipped(err.to_string()),
                };
            let mut old_v = extract_lifecycle_violations(&rev_old_ledger);
            old_v.extend(extract_title_code_mismatches(&old_text, &rev_old_ledger));
            old_v.into_iter().map(|(k, _)| k).collect()
        };
        for (key, mut alert) in rev_new_violations {
            if !old_keys.contains(&key) {
                alert["revision_index"] = json!(idx);
                introduced.push(alert);
            }
        }
    }
    if introduced.is_empty() {
        LifecycleGateOutcome::Clean
    } else {
        LifecycleGateOutcome::Violations(introduced)
    }
}

async fn execute_docx_track_changes(
    workspace: Arc<Workspace>,
    http: reqwest::Client,
    args: Value,
) -> Result<Value> {
    let raw_input = args["input_docx"]
        .as_str()
        .context("修订Word文档 requires `input_docx`")?;
    let input_docx = resolve_input_path(&workspace, raw_input)?;
    ensure!(
        input_docx.is_file(),
        "input_docx not found: {}",
        input_docx.display()
    );
    ensure!(
        input_docx
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("docx")),
        "input_docx must be a .docx file: {}",
        input_docx.display()
    );

    let revisions = args["revisions"]
        .as_array()
        .filter(|arr| !arr.is_empty())
        .context("修订Word文档 requires non-empty `revisions` array")?;
    for (idx, item) in revisions.iter().enumerate() {
        let old = item["old"].as_str().map(str::trim).unwrap_or("");
        let comment = item["comment"].as_str().map(str::trim).unwrap_or("");
        ensure!(
            !old.is_empty() && !comment.is_empty(),
            "revisions[{idx}] requires non-empty `old` and `comment`"
        );
    }

    let dry_run = args["dry_run"].as_bool().unwrap_or(false);
    let allow_legacy_citation = args["allow_legacy_citation"].as_bool().unwrap_or(false);
    let lifecycle_outcome = check_revisions_lifecycle(&http, &args, revisions).await;
    match &lifecycle_outcome {
        LifecycleGateOutcome::Violations(alerts) if !dry_run && !allow_legacy_citation => {
            tracing::warn!(
                tool = "修订Word文档",
                input = %raw_input,
                violations = alerts.len(),
                "blocked docx_track_changes due to STANDARD_LIFECYCLE_VIOLATION"
            );
            bail!(
                "{}",
                json!({
                    "ok": false,
                    "code": "STANDARD_LIFECYCLE_VIOLATION",
                    "message": "修订内容新增引用了已废止、已替代、尚未生效的标准或旧书名，已拒绝落盘。如需法规新旧对照说明，请显式传入 allow_legacy_citation: true。",
                    "alerts": alerts,
                })
            );
        }
        LifecycleGateOutcome::Skipped(err) => {
            tracing::warn!(
                tool = "修订Word文档",
                input = %raw_input,
                error = %err,
                "lifecycle pre-write check skipped (rag-go check-batch unavailable)"
            );
        }
        _ => {}
    }

    let ws_root = workspace
        .root()
        .canonicalize()
        .unwrap_or_else(|_| workspace.root().to_path_buf());
    let input_canon = input_docx
        .canonicalize()
        .unwrap_or_else(|_| input_docx.clone());

    // Deterministic single canonical derived output path per source document:
    // prevents arbitrary `_v2`/`_v3` clones and structurally cannot overwrite input_docx.
    let stem = input_docx
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("scheme");
    let allow_derived_input = args["allow_derived_input"].as_bool().unwrap_or(false);
    if !allow_derived_input
        && (stem.ends_with("_专家审稿版") || stem.ends_with("_修订审稿版"))
    {
        bail!(
            "{}",
            json!({
                "ok": false,
                "code": "DERIVED_DOCX_INPUT_REJECTED",
                "message": "严禁将中间审稿版（_专家审稿版 / _修订审稿版）再次叠加传入 修订Word文档，请直接传入原始干净 .docx，确保只产出唯一 <原文件名>_修订审稿版.docx（确需链式修订请显式传 allow_derived_input: true）。",
                "input_docx": raw_input,
            })
        );
    }
    let clean_stem = stem
        .strip_suffix("_修订审稿版")
        .or_else(|| stem.strip_suffix("_专家审稿版"))
        .unwrap_or(stem);
    let canonical_name = format!("{clean_stem}_修订审稿版.docx");
    let out_dir = match args["output_dir"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => resolve_input_path(&workspace, raw)?,
        None => {
            if input_canon.starts_with(&ws_root) {
                input_docx
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| ws_root.clone())
            } else {
                ws_root.join("outputs")
            }
        }
    };
    let output_docx = out_dir.join(&canonical_name);
    let output_norm = if output_docx.exists() {
        output_docx
            .canonicalize()
            .unwrap_or_else(|_| output_docx.clone())
    } else {
        output_docx.clone()
    };
    ensure!(
        output_norm != input_canon,
        "output_docx must not overwrite input_docx in place"
    );
    if !dry_run {
        std::fs::create_dir_all(&out_dir)?;
    }

    let script = resolve_track_changes_script()?;
    let state_root = crate::context::database::resolve_state_root(workspace.root());
    let tmp_dir = state_root
        .join(".codex-workspace-mcp")
        .join("track_changes_tmp");
    std::fs::create_dir_all(&tmp_dir)?;
    let tmp_json = tmp_dir.join(format!("rev_{}.json", crate::server::agent_service::uuid_like()));
    std::fs::write(&tmp_json, serde_json::to_vec_pretty(revisions)?)?;

    let timeout_secs = args["timeout_secs"]
        .as_u64()
        .unwrap_or(DOCX_TRACK_CHANGES_DEFAULT_TIMEOUT_SECS)
        .clamp(
            DOCX_TRACK_CHANGES_MIN_TIMEOUT_SECS,
            DOCX_TRACK_CHANGES_MAX_TIMEOUT_SECS,
        );

    let mut cmd = tokio::process::Command::new(docx_track_changes_python_executable());
    configure_subprocess(&mut cmd);
    cmd.arg(&script)
        .arg(&input_docx)
        .arg(&output_docx)
        .arg(&tmp_json);
    if dry_run {
        cmd.arg("--dry-run");
    }

    let started = Instant::now();
    let run_res = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output()).await;
    let _ = std::fs::remove_file(&tmp_json);
    let output = run_res.context("修订Word文档 timed out")??;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        tracing::warn!(
            tool = "修订Word文档",
            input = %raw_input,
            dry_run,
            elapsed_ms,
            exit_code = ?output.status.code(),
            stderr = %stderr.trim(),
            "docx_track_changes failed"
        );
        bail!(
            "修订Word文档 failed (exit {:?}): {} {}",
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: Value = serde_json::from_str(stdout.trim())
        .with_context(|| format!("invalid JSON from docx_track_changes.py: {}", stdout.trim()))?;
    tracing::info!(
        tool = "修订Word文档",
        input = %raw_input,
        dry_run,
        elapsed_ms,
        engine = report["engine"].as_str().unwrap_or("unknown"),
        applied = report["applied_count"].as_u64().unwrap_or(0),
        skipped = report["skipped_count"].as_u64().unwrap_or(0),
        warnings = report["warnings"].as_array().map_or(0, Vec::len),
        dropped_comments = report["dropped_comments"].as_array().map_or(0, Vec::len),
        accept_ok = report["all_accept_ok"].as_bool().unwrap_or(false),
        reject_ok = report["all_reject_ok"].as_bool().unwrap_or(false),
        "docx_track_changes completed"
    );
    let rel_out = if dry_run {
        output_docx
            .strip_prefix(&ws_root)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
    } else {
        let output_canon = output_docx
            .canonicalize()
            .unwrap_or_else(|_| output_docx.clone());
        output_canon
            .strip_prefix(&ws_root)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
    };
    let mut summary = json!({
        "ok": true,
        "dry_run": dry_run,
        "elapsed_ms": elapsed_ms,
        "applied_count": report["applied_count"],
        "skipped_count": report["skipped_count"],
        "skipped": report["skipped"],
        "output_docx": rel_out.as_deref().unwrap_or_else(|| output_docx.to_str().unwrap_or("")),
        "bytes": report["bytes"],
        "xml_del_count": report["xml_del_count"],
        "xml_ins_count": report["xml_ins_count"],
        "xml_comment_count": report["xml_comment_count"],
        "track_revisions_enabled": report["track_revisions_enabled"],
        "all_accept_ok": report["all_accept_ok"],
        "all_reject_ok": report["all_reject_ok"],
    });
    if let Some(obj) = summary.as_object_mut() {
        for field in [
            "engine",
            "written",
            "duration_ms",
            "applied_items_count",
            "applied_occurrences_count",
            "deduped_comments",
            "deduped_comment_bubbles",
            "routed_to_fallback",
            "warnings",
            "dropped_comments",
            "adeu_skipped_details",
            "dup_ids",
            "dup_ids_fixed",
            "comment_id_overlaps",
            "comment_collisions_fixed",
            "strict_reject_mismatches",
            "verification_ok",
        ] {
            if let Some(val) = report.get(field) {
                obj.insert(field.into(), val.clone());
            }
        }
        match lifecycle_outcome {
            LifecycleGateOutcome::Clean => {
                obj.insert("lifecycle_ok".into(), json!(true));
            }
            LifecycleGateOutcome::Skipped(err) => {
                obj.insert("lifecycle_check_skipped".into(), json!(true));
                obj.insert("lifecycle_check_warning".into(), json!(err));
            }
            LifecycleGateOutcome::Violations(alerts) => {
                obj.insert("lifecycle_ok".into(), json!(false));
                if allow_legacy_citation {
                    obj.insert("allow_legacy_citation".into(), json!(true));
                    obj.insert("lifecycle_warnings".into(), json!(alerts));
                } else {
                    obj.insert("lifecycle_blockers".into(), json!(alerts));
                }
            }
        }
    }
    Ok(summary)
}

fn resolve_scan_blueprint_script(explicit: Option<&str>) -> Result<PathBuf> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(raw);
        ensure!(
            path.is_file(),
            "scan_blueprint_parser script not found: {}",
            path.display()
        );
        return Ok(path);
    }
    if let Ok(raw) = env::var("SCAN_BLUEPRINT_PARSER_SCRIPT")
        && !raw.trim().is_empty()
    {
        let path = PathBuf::from(raw.trim());
        ensure!(
            path.is_file(),
            "SCAN_BLUEPRINT_PARSER_SCRIPT not found: {}",
            path.display()
        );
        return Ok(path);
    }
    let builtin = crate::resources::root()
        .join("src/server/builtin_plugins/eng_14ju/scan_blueprint_parser.py");
    if builtin.is_file() {
        return Ok(builtin);
    }
    let fallback = PathBuf::from(DEFAULT_SCAN_BLUEPRINT_2131_SCRIPT);
    if fallback.is_file() {
        return Ok(fallback);
    }
    bail!(
        "scan_blueprint_parser.py not found (checked SCAN_BLUEPRINT_PARSER_SCRIPT, {}, and {})",
        builtin.display(),
        fallback.display()
    )
}

fn plan_orchestrator_bridge_path() -> Result<PathBuf> {
    let path = crate::resources::root()
        .join("src/server/builtin_plugins/eng_14ju/plan_orchestrator_bridge.py");
    ensure!(
        path.is_file(),
        "plan_orchestrator_bridge.py missing at {}",
        path.display()
    );
    Ok(path)
}

/// Guardrail blocking `office/crates/word-server` from exporting, editing, or
/// annotating engineering construction-plan `.docx` files.
pub(crate) fn check_word_server_guardrail(tool_name: &str, args: &Value) -> Result<()> {
    let normalized_tool = tool_name
        .rsplit_once("__")
        .filter(|(prefix, _)| prefix.starts_with("mcp_") && prefix.ends_with("word"))
        .map(|(_, rest)| format!("word__{rest}"))
        .unwrap_or_else(|| tool_name.to_owned());

    let is_word_tool = normalized_tool.starts_with("word__")
        || tool_name.eq_ignore_ascii_case("word-server");
    if !is_word_tool {
        return Ok(());
    }

    let is_readonly = matches!(
        normalized_tool.as_str(),
        "word__get_outline" | "word__read_blocks"
    );
    let lower_tool = normalized_tool.to_ascii_lowercase();
    let is_comment_or_export = lower_tool.contains("comment")
        || lower_tool.contains("annotate")
        || lower_tool.contains("export")
        || lower_tool.contains("review");

    if is_readonly && !is_comment_or_export {
        return Ok(());
    }

    let explicit_flag = args["engineering_docx"].as_bool() == Some(true)
        || env::var("QUICKAGENT_ENGINEERING_WORD_GUARD").as_deref() == Ok("1");
    let serialized = serde_json::to_string(args).unwrap_or_default();
    let lower_args = serialized.to_ascii_lowercase();
    let engineering_markers = [
        "施工方案",
        "专项方案",
        "施工组织",
        "施工工法",
        "施组",
        "危大",
        "专家审稿",
        "批注",
        "竖井",
        "斜井",
        "隧洞",
        "地下工程",
        "开挖",
        "支护",
        "爆破",
        "修订审稿版",
        "dl/t 5099",
        "dl/t 5407",
        "comment",
        "annotation",
        "review_opinion",
        "shield_v3",
    ];
    let matches_marker = engineering_markers
        .iter()
        .any(|marker| serialized.contains(marker) || lower_args.contains(marker));

    if is_comment_or_export || explicit_flag || matches_marker {
        bail!("{ENGINEERING_WORD_GUARDRAIL_MSG}");
    }
    Ok(())
}

struct PersistentCadMcp {
    bin: PathBuf,
    workspace_root: PathBuf,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    reader: Option<BufReader<ChildStdout>>,
    next_id: u64,
}

impl PersistentCadMcp {
    fn new(bin: PathBuf, workspace_root: PathBuf) -> Self {
        Self {
            bin,
            workspace_root,
            child: None,
            stdin: None,
            reader: None,
            next_id: 0,
        }
    }

    async fn reset(&mut self) {
        self.stdin = None;
        self.reader = None;
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill().await;
            let _ = ch.wait().await;
        }
    }

    async fn write_line(&mut self, msg: &Value) -> Result<()> {
        let stdin = self.stdin.as_mut().context("maiyulao-cad mcp stdin closed")?;
        let mut line = serde_json::to_string(msg)?;
        line.push('\n');
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }

    async fn read_response(&mut self, timeout: Duration) -> Result<Value> {
        let reader = self.reader.as_mut().context("maiyulao-cad mcp stdout closed")?;
        let mut line = String::new();
        let n = tokio::time::timeout(timeout, reader.read_line(&mut line))
            .await
            .context("maiyulao-cad mcp timed out reading response")??;
        ensure!(n > 0, "maiyulao-cad mcp closed stdout unexpectedly");
        let parsed: Value = serde_json::from_str(line.trim())
            .with_context(|| format!("invalid JSON-RPC line from maiyulao-cad mcp: {}", line.trim()))?;
        if let Some(err) = parsed.get("error") {
            bail!("maiyulao-cad mcp JSON-RPC error: {err}");
        }
        Ok(parsed)
    }

    async fn ensure_started(&mut self, timeout: Duration) -> Result<()> {
        if let Some(ch) = self.child.as_mut() {
            if ch.try_wait()?.is_none() && self.stdin.is_some() && self.reader.is_some() {
                return Ok(());
            }
            self.reset().await;
        }
        let mut cmd = tokio::process::Command::new(&self.bin);
        cmd.arg("mcp")
            .arg("--workspace")
            .arg(&self.workspace_root)
            .current_dir(&self.workspace_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn `{} mcp`", self.bin.display()))?;
        let stdin = child.stdin.take().context("missing child stdin")?;
        let stdout = child.stdout.take().context("missing child stdout")?;
        self.child = Some(child);
        self.stdin = Some(stdin);
        self.reader = Some(BufReader::with_capacity(256 * 1024, stdout));

        self.next_id += 1;
        let init_req = json!({
            "jsonrpc": "2.0",
            "id": self.next_id,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "QuickAgent-eng14ju", "version": env!("CARGO_PKG_VERSION")}
            }
        });
        if let Err(e) = self.write_line(&init_req).await {
            self.reset().await;
            return Err(e);
        }
        if let Err(e) = self.read_response(timeout.min(Duration::from_secs(20))).await {
            self.reset().await;
            return Err(e);
        }
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        });
        if let Err(e) = self.write_line(&notif).await {
            self.reset().await;
            return Err(e);
        }
        Ok(())
    }

    async fn call_inspect(&mut self, file_path: &Path, full: bool, timeout: Duration) -> Result<Value> {
        let mut last_err = None;
        for attempt in 0..2 {
            if let Err(e) = self.ensure_started(timeout).await {
                last_err = Some(e);
                self.reset().await;
                continue;
            }
            self.next_id += 1;
            let file_json = serde_json::to_string(&file_path.to_string_lossy())?;
            let opts_json = if full {
                json!({ "full": true, "max_texts": 8000 })
            } else {
                json!({ "full": false })
            };
            let js_code = format!(
                "const doc = cad.open({file_json}); return doc.inspect({opts_json});"
            );
            let req = json!({
                "jsonrpc": "2.0",
                "id": self.next_id,
                "method": "tools/call",
                "params": {
                    "name": "cad_eval",
                    "arguments": { "code": js_code }
                }
            });
            if let Err(e) = self.write_line(&req).await {
                self.reset().await;
                last_err = Some(e);
                if attempt == 0 {
                    continue;
                }
                break;
            }
            match self.read_response(timeout).await {
                Ok(resp) => {
                    let result = resp
                        .get("result")
                        .context("maiyulao-cad mcp missing `result`")?;
                    let text_out = result["content"]
                        .as_array()
                        .and_then(|arr| {
                            arr.iter()
                                .find_map(|item| item.get("text").and_then(Value::as_str))
                        })
                        .unwrap_or_default()
                        .trim();
                    if result["isError"].as_bool() == Some(true) {
                        bail!(
                            "maiyulao-cad mcp cad_eval error: {}",
                            if text_out.is_empty() {
                                "unknown error"
                            } else {
                                text_out
                            }
                        );
                    }
                    ensure!(!text_out.is_empty(), "maiyulao-cad mcp returned empty content");
                    let payload: Value = serde_json::from_str(text_out).with_context(|| {
                        format!("invalid JSON from maiyulao-cad mcp cad_eval: {text_out}")
                    })?;
                    return unwrap_cad_eval_inspect_payload(payload);
                }
                Err(e) => {
                    self.reset().await;
                    last_err = Some(e);
                    if attempt == 0 {
                        continue;
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("maiyulao-cad mcp call failed")))
    }
}

fn unwrap_cad_eval_inspect_payload(payload: Value) -> Result<Value> {
    if payload.get("ok").and_then(Value::as_bool) == Some(false) {
        let msg = payload
            .get("error")
            .and_then(Value::as_str)
            .or_else(|| payload.get("message").and_then(Value::as_str))
            .unwrap_or("cad_eval returned ok=false");
        bail!("maiyulao-cad mcp cad_eval failed: {msg}");
    }
    if let Some(inner) = payload.get("result").filter(|v| v.is_object()) {
        return Ok(inner.clone());
    }
    Ok(payload)
}

fn cad_mcp_pool() -> &'static AsyncMutex<BTreeMap<(PathBuf, PathBuf), Arc<AsyncMutex<PersistentCadMcp>>>> {
    static POOL: OnceLock<AsyncMutex<BTreeMap<(PathBuf, PathBuf), Arc<AsyncMutex<PersistentCadMcp>>>>> =
        OnceLock::new();
    POOL.get_or_init(|| AsyncMutex::new(BTreeMap::new()))
}

async fn call_native_cad_mcp_inspect(
    bin: &Path,
    workspace_root: &Path,
    file_path: &Path,
    full: bool,
    timeout: Duration,
) -> Result<Value> {
    let key = (bin.to_path_buf(), workspace_root.to_path_buf());
    let session = {
        let mut pool = cad_mcp_pool().lock().await;
        pool.entry(key.clone())
            .or_insert_with(|| {
                Arc::new(AsyncMutex::new(PersistentCadMcp::new(key.0, key.1)))
            })
            .clone()
    };
    let mut guard = session.lock().await;
    guard.call_inspect(file_path, full, timeout).await
}

fn collect_cad_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_cad_files_recursive(&path, out)?;
        } else if path.is_file() {
            let is_cad = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("dwg") || e.eq_ignore_ascii_case("dxf"));
            if is_cad {
                out.push(path);
            }
        }
    }
    Ok(())
}

fn normalize_mcp_drawing(file_path: &Path, raw: Value, elapsed_s: f64) -> Value {
    let data = raw
        .get("inspect")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or(raw);
    let filename = file_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut title_block = data.get("title_block").cloned().unwrap_or_else(|| json!({}));
    if let Some(tb) = title_block.as_object_mut()
        && !tb.contains_key("drawing_name")
        && let Some(dt) = tb.get("drawing_title").filter(|v| v.as_str().is_some_and(|s| !s.trim().is_empty())).cloned()
    {
        tb.insert("drawing_name".to_owned(), dt);
    }

    let native_tables = data
        .get("native_tables")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let grid_tables = data
        .get("grid_tables")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let ole_tables = data
        .get("ole_tables")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let native_tables_count = native_tables.len();
    let grid_tables_count = grid_tables.len();
    let ole_tables_count = ole_tables.len();
    let mut tables = Vec::with_capacity(native_tables_count + grid_tables_count + ole_tables_count);
    tables.extend(native_tables);
    tables.extend(grid_tables);
    tables.extend(ole_tables);
    for tbl in &mut tables {
        if let Some(obj) = tbl.as_object_mut() {
            let row_len = obj
                .get("rows")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            if row_len > 80 {
                if let Some(rows_arr) = obj.get_mut("rows").and_then(Value::as_array_mut) {
                    rows_arr.truncate(40);
                }
                if let Some(grid_arr) = obj.get_mut("grid").and_then(Value::as_array_mut)
                    && grid_arr.len() > 40
                {
                    grid_arr.truncate(40);
                }
                let tbl_bbox = obj.get("bbox").cloned().unwrap_or(Value::Null);
                obj.insert("rows_total".to_owned(), json!(row_len));
                obj.insert("rows_truncated".to_owned(), json!(true));
                obj.insert("table_bbox".to_owned(), tbl_bbox);
            }
        }
    }

    let callout_clusters = data
        .get("callout_clusters")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let diagram_callouts_count = callout_clusters
        .iter()
        .filter(|c| c.get("text").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()))
        .count();

    let design_notes = data
        .get("design_notes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let dims = data
        .get("dims")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let dims_total = data
        .get("dims_total")
        .and_then(Value::as_u64)
        .unwrap_or(dims.len() as u64);
    let texts = data
        .get("texts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let elapsed_rounded = (elapsed_s * 1000.0).round() / 1000.0;
    let entity_count = data
        .get("visible_entities")
        .or_else(|| data.get("entity_count"))
        .cloned()
        .unwrap_or(json!(0));
    let needs_oda_fallback = data
        .get("needs_oda_fallback")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let oda_fallback_warning = if needs_oda_fallback {
        let reason = data
            .get("oda_fallback_reason")
            .and_then(Value::as_str)
            .unwrap_or("含暂未完全解码的高级/自定义实体或超深块嵌套");
        Value::String(format!(
            "警告：图纸触发 ODA 回退提示（{reason}），切勿误判为空图，请结合 CAD 渲染图或 ODA 转换核对。"
        ))
    } else {
        Value::Null
    };

    let dims_truncated = data
        .get("dims_truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut out = json!({
        "file": file_path.to_string_lossy(),
        "filename": filename,
        "elapsed_sec": elapsed_rounded,
        "active_layout": data.get("active_layout").cloned().unwrap_or(Value::Null),
        "entity_count": entity_count,
        "visible_entities": entity_count,
        "bbox": data.get("bbox").cloned().unwrap_or(Value::Null),
        "frames": data.get("frames").cloned().unwrap_or(Value::Null),
        "title_block": title_block,
        "design_notes": design_notes,
        "callout_clusters": callout_clusters,
        "diagram_callouts_count": diagram_callouts_count,
        "tables": tables,
        "native_tables_count": native_tables_count,
        "grid_tables_count": grid_tables_count,
        "ole_tables_count": ole_tables_count,
        "dims": dims,
        "dims_total": dims_total,
        "dims_truncated": dims_truncated,
        "texts": texts,
        "texts_total": data.get("texts_total").cloned().unwrap_or_else(|| json!(texts.len())),
        "texts_truncated": data.get("texts_truncated").cloned().unwrap_or(json!(false)),
        "summary_mode": data.get("summary_mode").cloned().unwrap_or(json!(true)),
        "needs_oda_fallback": needs_oda_fallback,
        "oda_fallback_warning": oda_fallback_warning,
    });
    if let Some(sub_views) = data.get("sub_views").filter(|v| !v.is_null()).cloned() {
        out["sub_views"] = sub_views;
    }
    if let Some(hint) = data.get("hint").filter(|v| !v.is_null()).cloned() {
        out["hint"] = hint;
    }
    out
}

pub(crate) async fn execute_cadpeek_extract(workspace: Arc<Workspace>, args: Value) -> Result<Value> {
    let raw_path = args["path"]
        .as_str()
        .context("cadpeek_extract requires `path`")?;
    let target = resolve_input_path(&workspace, raw_path)?;
    ensure!(
        target.exists(),
        "CAD target does not exist: {}",
        target.display()
    );
    let cad_bin = resolve_cadpeek_bin(args["cadpeek_bin"].as_str())?;
    let full_mode = args["full"].as_bool().unwrap_or(false);
    let timeout_secs = args["timeout_secs"]
        .as_u64()
        .unwrap_or(120)
        .clamp(5, 600);
    let per_call_timeout = Duration::from_secs(timeout_secs);

    let result = if target.is_file() {
        let t0 = Instant::now();
        let raw = call_native_cad_mcp_inspect(&cad_bin, workspace.root(), &target, full_mode, per_call_timeout).await?;
        let single = normalize_mcp_drawing(&target, raw, t0.elapsed().as_secs_f64());
        // Single-file mode keeps unified `drawings: [single]` (1x payload, no 3x duplication)
        // plus lightweight top-level metadata for convenience.
        json!({
            "ok": true,
            "mode": "file",
            "transport": "maiyulao-cad-mcp",
            "count": 1,
            "file": single["file"],
            "filename": single["filename"],
            "elapsed_sec": single["elapsed_sec"],
            "entity_count": single["entity_count"],
            "needs_oda_fallback": single["needs_oda_fallback"],
            "oda_fallback_warning": single["oda_fallback_warning"],
            "title_block": single["title_block"],
            "drawings": [single],
        })
    } else {
        let mut files = Vec::new();
        collect_cad_files_recursive(&target, &mut files)?;
        let mut drawings = Vec::with_capacity(files.len());
        for f in &files {
            let t0 = Instant::now();
            match call_native_cad_mcp_inspect(&cad_bin, workspace.root(), f, full_mode, per_call_timeout).await {
                Ok(raw) => drawings.push(normalize_mcp_drawing(f, raw, t0.elapsed().as_secs_f64())),
                Err(e) => drawings.push(json!({
                    "file": f.to_string_lossy(),
                    "filename": f.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    "error": format!("{e:#}"),
                })),
            }
        }
        json!({
            "ok": true,
            "mode": "directory",
            "transport": "maiyulao-cad-mcp",
            "count": drawings.len(),
            "drawings": drawings,
        })
    };

    if let Some(out_raw) = args["out_json"].as_str().filter(|s| !s.trim().is_empty()) {
        let out_path = resolve_input_path(&workspace, out_raw)?;
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&out_path, serde_json::to_string_pretty(&result)?)?;
    }
    Ok(result)
}

fn pass_project_scope(cmd: &mut tokio::process::Command, args: &Value) -> Result<()> {
    cmd.env_remove("PLAN_PROJECT_SCOPE");
    if let Some(scope) = args.get("project_scope") {
        ensure!(scope.is_object(), "project_scope must be an object");
        cmd.arg("--project-scope").arg(serde_json::to_string(scope)?);
    }
    Ok(())
}

async fn execute_shield_v3_review(workspace: Arc<Workspace>, args: Value) -> Result<Value> {
    if args.get("project_scope").is_none() {
        return Ok(json!({"ok":false,"status":"awaiting_project_scope",
                         "required":["industry","risk_level","confirmed_by"]}));
    }
    let raw_docx = args["input_docx"]
        .as_str()
        .context("shield_v3_review requires `input_docx`")?;
    let input_docx = resolve_input_path(&workspace, raw_docx)?;
    ensure!(
        input_docx.is_file(),
        "input_docx not found: {}",
        input_docx.display()
    );
    ensure!(
        input_docx
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("docx")),
        "input_docx must be a .docx file: {}",
        input_docx.display()
    );

    let script = resolve_shield_script(args["script_path"].as_str())?;
    let state_root = crate::context::database::resolve_state_root(workspace.root());
    let out_dir = match args["out_dir"].as_str().filter(|s| !s.trim().is_empty()) {
        Some(raw) => resolve_input_path(&workspace, raw)?,
        None => state_root
            .join(".codex-workspace-mcp")
            .join("shield_v3_out")
            .join(format!("run_{}", crate::server::agent_service::uuid_like())),
    };
    std::fs::create_dir_all(&out_dir)?;

    let token_cfg = if let Some(raw) = args["token_cfg"].as_str().filter(|s| !s.trim().is_empty()) {
        Some(resolve_input_path(&workspace, raw)?)
    } else if let Ok(raw) = env::var("SHIELD_V3_TOKEN_CFG")
        && !raw.trim().is_empty()
    {
        Some(PathBuf::from(raw.trim()))
    } else {
        home_dir().map(|h| h.join(DEFAULT_TOKEN_CFG_REL))
    };
    if let Some(ref cfg_path) = token_cfg {
        ensure!(
            cfg_path.is_file(),
            "shield_v3_review token_cfg missing: {}",
            cfg_path.display()
        );
    }

    let timeout_secs = args["timeout_secs"]
        .as_u64()
        .unwrap_or(300)
        .clamp(10, 900);

    let mut cmd = tokio::process::Command::new(shield_python_executable());
    configure_subprocess(&mut cmd);
    cmd.arg(&script)
        .arg(&input_docx)
        .arg("--out-dir")
        .arg(&out_dir)
        .arg("--no-backup");
    pass_project_scope(&mut cmd, &args)?;

    if let Some(ref cfg_path) = token_cfg {
        cmd.arg("--token-cfg").arg(cfg_path);
    }
    if args["no_xiaozhi"].as_bool() == Some(true) {
        cmd.arg("--no-xiaozhi");
    } else if let Some(db) = args["xiaozhi_db"].as_str().filter(|s| !s.trim().is_empty()) {
        cmd.arg("--xiaozhi-db").arg(resolve_input_path(&workspace, db)?);
    }
    if let Some(v) = args["chunk_chars"].as_u64() {
        cmd.arg("--chunk-chars").arg(v.to_string());
    }
    if let Some(v) = args["max_chunks"].as_u64() {
        cmd.arg("--max-chunks").arg(v.to_string());
    }
    if let Some(v) = args["workers"].as_u64() {
        cmd.arg("--workers").arg(v.to_string());
    }
    if let Some(v) = args["max_comments"].as_u64() {
        cmd.arg("--max-comments").arg(v.to_string());
    }

    let output = tokio::time::timeout(Duration::from_secs(timeout_secs + 10), cmd.output())
        .await
        .context("shield_v3_review timed out")??;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        bail!(
            "shield_v3_review failed (exit {:?}): {} {}",
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        );
    }

    let ledger_path = out_dir.join("review_ledger.json");
    let ledger_raw = std::fs::read_to_string(&ledger_path)
        .with_context(|| format!("missing review_ledger.json at {}", ledger_path.display()))?;
    let ledger: Value = serde_json::from_str(&ledger_raw)
        .context("invalid JSON in shield_v3_review review_ledger.json")?;
    let doc = ledger["documents"]
        .as_array()
        .and_then(|arr| arr.first())
        .cloned()
        .context("shield_v3_review ledger missing documents[0]")?;

    Ok(json!({
        "ok": true,
        "engine": "universal_shield_v3",
        "review_ledger_path": crate::tools::file_edit::display_path(&ledger_path),
        "output_docx": doc["output_docx"],
        "source_docx": doc["source_docx"],
        "domain_classification": doc["domain_classification"],
        "project_scope": doc["project_scope"],
        "doc_stats": doc["doc_stats"],
        "counts": doc["counts"],
        "ooxml_verification": doc["ooxml_verification"],
        "timings_sec": doc["timings_sec"],
        "findings": doc["findings"],
    }))
}

const DEFAULT_FORBIDDEN_RAG_HOSTS: &[&str] = &["10.83.252.3"];

pub(crate) fn is_forbidden_rag_host(host: &str) -> bool {
    let target = host.trim();
    if target.is_empty() {
        return false;
    }
    if let Ok(raw) = env::var("RAG_FORBIDDEN_HOSTS") {
        let configured: Vec<&str> = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !configured.is_empty() {
            return configured
                .iter()
                .any(|entry| entry.eq_ignore_ascii_case(target));
        }
    }
    DEFAULT_FORBIDDEN_RAG_HOSTS
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(target))
}

fn rag_base_url(args: &Value) -> Result<String> {
    let raw = args["base_url"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            env::var("RAG_V2_BASE_URL")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| env::var("RAG_BASE_URL").ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| DEFAULT_RAG_V2_URL.to_owned());
    let parsed = reqwest::Url::parse(&raw).context("invalid rag_v2_search base_url")?;
    if let Some(host) = parsed.host_str() {
        ensure!(
            !is_forbidden_rag_host(host),
            "FORBIDDEN_TARGET: direct access to {host} is blocked by policy"
        );
    }
    Ok(raw.trim_end_matches('/').to_owned())
}

fn rag_auth_header(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    let req_id = format!("qa-{}", crate::server::agent_service::uuid_like());
    let req = req.header("X-Request-Id", req_id);
    let key = env::var("RAG_V2_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| env::var("RAG_API_KEY").ok().filter(|s| !s.trim().is_empty()));
    match key {
        Some(token) => req.bearer_auth(token.trim()),
        None => req,
    }
}

pub(super) fn format_rag_error_body(status: reqwest::StatusCode, body: &[u8]) -> String {
    let detail = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| {
            if let Some(s) = v["detail"].as_str().filter(|s| !s.trim().is_empty()) {
                return Some(s.trim().to_owned());
            }
            if let Some(arr) = v["detail"].as_array() {
                let parts: Vec<String> = arr
                    .iter()
                    .filter_map(|item| item["msg"].as_str().map(str::to_owned))
                    .collect();
                if !parts.is_empty() {
                    return Some(parts.join("; "));
                }
            }
            if let Some(s) = v["error"].as_str().filter(|s| !s.trim().is_empty()) {
                return Some(s.trim().to_owned());
            }
            if let Some(s) = v["error"]["message"].as_str().filter(|s| !s.trim().is_empty()) {
                return Some(s.trim().to_owned());
            }
            v["message"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            let text = std::str::from_utf8(body).ok()?.trim();
            if text.is_empty() || text.starts_with('<') {
                None
            } else {
                Some(text.to_owned())
            }
        });
    match detail {
        Some(msg) => {
            let clipped: String = msg.chars().take(400).collect();
            format!("rag-go HTTP {status}: {clipped}")
        }
        None => format!("rag-go HTTP {status}"),
    }
}

// Only replay read-only retrieval calls. Clone the prepared request so a retry
// cannot pick up another library, a newer local image, or a different query.
async fn read_rag(request: reqwest::RequestBuilder) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(RAG_RETRY_DEADLINE_SECS);
    let delays = [0, 350, 1200, 3500, 8000];
    for (attempt, delay) in delays.into_iter().enumerate() {
        ensure!(deadline.saturating_duration_since(Instant::now()) > Duration::from_millis(delay),
            "rag-go reconnect timed out");
        tokio::time::sleep(Duration::from_millis(delay)).await;
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "rag-go reconnect timed out");
        let call = request.try_clone().context("cannot replay knowledge request")?
            .timeout(remaining.min(Duration::from_secs(RAG_PER_ATTEMPT_TIMEOUT_SECS)));
        let trace_id = format!("qa-{}", crate::server::agent_service::uuid_like());
        let call = if attempt == 0 { call } else { call.header("X-Request-Id", &trace_id) };
        let sent = call.send().await;
        match sent {
            Ok(resp) => {
                let status = resp.status();
                let resp_req_id = resp
                    .headers()
                    .get("x-request-id")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_owned();
                match resp.bytes().await {
                    Ok(body) if status.is_success() => {
                        let data: Value = serde_json::from_slice(&body).context("invalid rag-go JSON")?;
                        ensure!(data.is_object() && data["ok"] != false && data["error"].is_null(),
                            "rag-go returned a failed response");
                        if attempt > 0 {
                            tracing::info!(attempt = attempt + 1, request_id = %resp_req_id, "rag-go read recovered");
                        }
                        return Ok(data);
                    }
                    Ok(body) => {
                        let transient = matches!(status.as_u16(), 408 | 502 | 503 | 504);
                        let err_msg = format_rag_error_body(status, &body);
                        tracing::warn!(
                            status = status.as_u16(),
                            attempt = attempt + 1,
                            transient = transient,
                            request_id = %resp_req_id,
                            detail = %err_msg,
                            "rag-go non-2xx response"
                        );
                        if !transient || attempt + 1 == delays.len() || Instant::now() >= deadline {
                            bail!("{err_msg}");
                        }
                    }
                    Err(error) => {
                        let transient = error.is_body() || error.is_timeout();
                        if !transient || attempt + 1 == delays.len() || Instant::now() >= deadline {
                            return Err(error.without_url().into());
                        }
                        tracing::warn!(attempt = attempt + 1, request_id = %resp_req_id, "rag-go read body failed, retrying");
                    }
                }
            }
            Err(error) => {
                let transient = error.is_connect() || error.is_timeout() || error.is_body()
                    || error.status().is_some_and(|s| matches!(s.as_u16(), 408 | 502 | 503 | 504));
                if !transient || attempt + 1 == delays.len() || Instant::now() >= deadline {
                    return Err(error.without_url().into());
                }
                tracing::warn!(attempt = attempt + 1, "rag-go read temporarily unavailable, retrying");
            }
        }
    }
    bail!("rag-go unavailable")
}

async fn fetch_rag_outline(
    client: &reqwest::Client,
    base_url: &str,
    doc_id: &str,
) -> Result<Value> {
    let trimmed = doc_id.trim();
    ensure!(!trimmed.is_empty(), "doc_id must not be empty");
    let url = format!("{base_url}/api/v1/documents/{trimmed}/outline");
    read_rag(rag_auth_header(client.get(&url))).await.context("rag-go outline")
}

fn apply_lifecycle_request_fields(args: &Value, payload: &mut serde_json::Map<String, Value>) {
    for str_key in ["as_of_date", "purpose", "project_id", "domain"] {
        if let Some(val) = args[str_key]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let canonical = match (str_key, val) {
                ("purpose", "历史复核" | "历史审查" | "历史审核") => "historical_review",
                _ => val,
            };
            payload.insert(str_key.into(), json!(canonical));
        }
    }
    for bool_key in ["allow_future_preview", "historical_authorized"] {
        if let Some(flag) = args[bool_key].as_bool() {
            payload.insert(bool_key.into(), json!(flag));
        }
    }
}

fn append_lifecycle_query(args: &Value, url: &mut reqwest::Url) {
    let mut fields = serde_json::Map::new();
    apply_lifecycle_request_fields(args, &mut fields);
    let mut query = url.query_pairs_mut();
    for (key, value) in fields {
        let text = value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string());
        query.append_pair(&key, &text);
    }
}

fn apply_lifecycle_response_guard(obj: &mut serde_json::Map<String, Value>) {
    let has_caps = obj
        .get("lifecycle_capabilities")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty());
    let evidence_status = obj
        .get("evidence_status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let needs_review = obj
        .get("needs_human_review")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let incomplete = !has_caps
        || needs_review
        || matches!(
            evidence_status.as_str(),
            "insufficient" | "blocked" | "unverified"
        );
    obj.insert("verification_incomplete".into(), json!(incomplete));
    if incomplete {
        obj.insert("block_auto_signoff".into(), json!(true));
    } else if !obj.contains_key("block_auto_signoff") {
        obj.insert("block_auto_signoff".into(), json!(false));
    }
}

async fn execute_rag_v2_search(
    workspace: Arc<Workspace>,
    client: reqwest::Client,
    args: Value,
) -> Result<Value> {
    let base_url = rag_base_url(&args)?;
    let action = args["action"].as_str().unwrap_or("search");
    let kg_plugin_endpoint = format!("{base_url}/kg-plugin");

    match action {
        "libraries" => {
            let url = format!("{base_url}/api/v1/libraries");
            let data = read_rag(rag_auth_header(client.get(&url))).await.context("rag-go libraries")?;
            Ok(json!({
                "ok": true,
                "action": "libraries",
                "base_url": base_url,
                "kg_plugin_endpoint": kg_plugin_endpoint,
                "data": data,
            }))
        }
        "outline" => {
            let doc_id = args["doc_id"]
                .as_str()
                .context("rag_v2_search action=outline requires `doc_id`")?;
            let outline = fetch_rag_outline(&client, &base_url, doc_id).await?;
            Ok(json!({
                "ok": true,
                "action": "outline",
                "base_url": base_url,
                "kg_plugin_endpoint": kg_plugin_endpoint,
                "doc_id": doc_id,
                "outline": outline,
            }))
        }
        "standard" | "catalog" | "explore" => standard_retrieval::run(&client, &base_url, &args).await,
        "check_ledger" => {
            let mut texts = Vec::new();
            for key in ["texts", "codes"] {
                if let Some(arr) = args.get(key).and_then(Value::as_array) {
                    for v in arr {
                        if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                            texts.push(s.to_owned());
                        }
                    }
                }
            }
            if texts.is_empty() {
                for key in ["message", "query", "question"] {
                    if let Some(s) = args[key].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        texts.push(s.to_owned());
                        break;
                    }
                }
            }
            ensure!(
                !texts.is_empty(),
                "rag_v2_search action=check_ledger requires `texts`, `codes`, or `message`"
            );
            let as_of_date = args["as_of_date"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let ledger = check_batch_texts(&client, &base_url, &texts, as_of_date)
                .await
                .context("rag-go check-batch")?;
            let mut out = serde_json::Map::new();
            out.insert("ok".into(), json!(true));
            out.insert("action".into(), json!("check_ledger"));
            out.insert("route".into(), json!("/api/v1/standards/check-batch"));
            out.insert("base_url".into(), json!(base_url));
            if let Some(lobj) = ledger.as_object() {
                for (k, v) in lobj {
                    out.insert(k.clone(), v.clone());
                }
            }
            out.insert("standard_ledger".into(), ledger);
            Ok(Value::Object(out))
        }
        "search" => {
            let message = args["message"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| args["query"].as_str().map(str::trim).filter(|s| !s.is_empty()))
                .or_else(|| args["question"].as_str().map(str::trim).filter(|s| !s.is_empty()))
                .unwrap_or("");
            let mut image_b64 = args["image_base64"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let mut image_filename = args["image_filename"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let mut image_mime = args["image_mime_type"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if image_b64.is_none()
                && let Some(raw_img_path) = args["image_path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                let resolved = resolve_input_path(&workspace, raw_img_path)?;
                let bytes = tokio::fs::read(&resolved).await.with_context(|| {
                    format!("reading query image_path {}", resolved.display())
                })?;
                use base64::Engine as _;
                image_b64 = Some(base64::engine::general_purpose::STANDARD.encode(&bytes));
                if image_filename.is_none() {
                    image_filename = resolved
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(str::to_owned);
                }
                if image_mime.is_none() {
                    let ext = resolved
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    image_mime = Some(
                        match ext.as_str() {
                            "png" => "image/png",
                            "webp" => "image/webp",
                            "bmp" => "image/bmp",
                            _ => "image/jpeg",
                        }
                        .to_owned(),
                    );
                }
            }
            ensure!(
                !message.is_empty() || image_b64.is_some(),
                "rag_v2_search action=search requires non-empty `message` or `image_path`/`image_base64`"
            );
            let selected_libraries = args["selected_libraries"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let doc_ids = args["doc_ids"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            ensure!(
                !selected_libraries.is_empty() || !doc_ids.is_empty(),
                "rag_v2_search requires explicit `selected_libraries` (or `doc_ids`). 请先用 action=libraries 核对可用库，再传入具体库名和原 message 重试。"
            );

            let mut payload = serde_json::Map::new();
            payload.insert("message".into(), json!(message));
            if let Some(b64) = image_b64 {
                payload.insert("image_base64".into(), json!(b64));
                if let Some(fname) = image_filename {
                    payload.insert("image_filename".into(), json!(fname));
                }
                if let Some(mime) = image_mime {
                    payload.insert("image_mime_type".into(), json!(mime));
                }
            }
            if !selected_libraries.is_empty() {
                payload.insert("selected_libraries".into(), json!(selected_libraries));
            }
            if !doc_ids.is_empty() {
                payload.insert("doc_ids".into(), json!(doc_ids));
            }
            payload.insert(
                "text_top_k".into(),
                json!(args["text_top_k"].as_u64().unwrap_or(RAG_DEFAULT_TEXT_TOP_K).clamp(1, RAG_MAX_TEXT_TOP_K)),
            );
            payload.insert(
                "image_top_k".into(),
                json!(args["image_top_k"].as_u64().unwrap_or(RAG_DEFAULT_IMAGE_TOP_K).clamp(1, RAG_MAX_IMAGE_TOP_K)),
            );
            payload.insert(
                "search_mode".into(),
                json!(args["search_mode"].as_str().unwrap_or("hybrid")),
            );
            if let Some(rerank) = args["enable_rerank"].as_bool() {
                payload.insert("enable_rerank".into(), json!(rerank));
            }
            if let Some(domain) = args["domain"].as_str().filter(|s| !s.trim().is_empty()) {
                payload.insert("domain".into(), json!(domain.trim()));
            }
            standard_retrieval::validate_categories(&args)?;
            for key in ["chapter_tags", "domain_tags", "tag_value_ids", "standard_categories"] {
                if let Some(arr) = args.get(key).filter(|v| v.is_array()) {
                    payload.insert(key.into(), arr.clone());
                }
            }
            let norm_status_values: Vec<String> = args["norm_status"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if !norm_status_values.is_empty() {
                payload.insert("norm_status".into(), json!(norm_status_values));
            }
            let norm_status_includes_legacy = norm_status_values.iter().any(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "superseded" | "abolished"
                )
            });
            if let Some(include_superseded) = args["include_superseded"].as_bool() {
                payload.insert(
                    "include_superseded".into(),
                    json!(include_superseded || norm_status_includes_legacy),
                );
            } else if norm_status_includes_legacy {
                payload.insert("include_superseded".into(), json!(true));
            }
            if let Some(project_id) = args["project_id"].as_str().filter(|s| !s.trim().is_empty()) {
                payload.insert("project_id".into(), json!(project_id.trim()));
            }
            if let Some(tag_match) = args["tag_match"].as_str().filter(|s| !s.trim().is_empty()) {
                payload.insert("tag_match".into(), json!(tag_match.trim()));
            }
            apply_lifecycle_request_fields(&args, &mut payload);

            if let Some(scope) = args.get("_resolved_edition") {
                payload.insert("edition_scope".into(), scope.clone());
            }
            let url = format!("{base_url}/api/v1/retriever");
            let mut result = read_rag(rag_auth_header(client.post(&url).json(&payload)))
                .await.context("rag-go retriever")?;

            if tokio::time::timeout(Duration::from_secs(8),
                reference::supplement(&client, &base_url, &payload, &mut result, None)
            ).await.is_err() {
                result["reference_notice"] = json!("同版原文补查超时，请单独核实。");
            }
            let mut outlines = serde_json::Map::new();
            if args["include_outline"].as_bool() == Some(true) {
                let mut matched_doc_ids = BTreeSet::new();
                for bucket in ["text_matches", "image_matches"] {
                    for item in result[bucket].as_array().into_iter().flatten() {
                        if let Some(id) = item["doc_id"]
                            .as_str()
                            .or_else(|| item["docId"].as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            matched_doc_ids.insert(id.to_owned());
                        }
                    }
                }
                for id in matched_doc_ids.into_iter().take(5) {
                    match fetch_rag_outline(&client, &base_url, &id).await {
                        Ok(outline) => {
                            outlines.insert(id, outline);
                        }
                        Err(err) => {
                            outlines.insert(id, json!({"error": format!("{err:#}")}));
                        }
                    }
                }
            }

            let tag_filter_mode = result
                .get("tag_filter_mode")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if let Some(obj) = result.as_object_mut() {
                let mut evidence_image_count = 0usize;
                let mut neighbor_enriched_count = 0usize;
                if let Some(arr) = obj.get_mut("text_matches").and_then(Value::as_array_mut) {
                    for item in arr.iter_mut() {
                        if let Some(m) = item.as_object_mut() {
                            if let Some(ev) = m.get("evidence_image_url").and_then(Value::as_str) {
                                let ev = ev.trim().to_owned();
                                if !ev.is_empty() {
                                    evidence_image_count += 1;
                                    if ev.starts_with('/') {
                                        m.insert(
                                            "evidence_image_url".into(),
                                            json!(format!("{base_url}{ev}")),
                                        );
                                    }
                                }
                            }
                            if m.get("prev_snippet").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
                                || m.get("next_snippet").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
                            {
                                neighbor_enriched_count += 1;
                            }
                        }
                    }
                }
                let mut image_match_count = 0usize;
                if let Some(arr) = obj.get_mut("image_matches").and_then(Value::as_array_mut) {
                    image_match_count = arr.len();
                    for item in arr.iter_mut() {
                        if let Some(m) = item.as_object_mut()
                            && let Some(iu) = m.get("image_url").and_then(Value::as_str)
                        {
                            let iu = iu.trim().to_owned();
                            if iu.starts_with('/') {
                                m.insert("image_url".into(), json!(format!("{base_url}{iu}")));
                            }
                        }
                    }
                }
                obj.insert("ok".into(), json!(true));
                obj.insert("action".into(), json!("search"));
                obj.insert("base_url".into(), json!(base_url));
                obj.insert("kg_plugin_endpoint".into(), json!(kg_plugin_endpoint));
                obj.insert("evidence_image_count".into(), json!(evidence_image_count));
                obj.insert(
                    "neighbor_enriched_count".into(),
                    json!(neighbor_enriched_count),
                );
                obj.insert("image_match_count".into(), json!(image_match_count));
                if let Some(mode) = tag_filter_mode {
                    obj.insert("tag_filter_mode".into(), json!(mode));
                }
                if !outlines.is_empty() {
                    obj.insert("outlines".into(), Value::Object(outlines));
                }
                apply_lifecycle_response_guard(obj);
            }
            crate::engineering::remember(workspace.root(), &mut result)?;
            Ok(result)
        }
        other => bail!("unsupported rag_v2_search action `{other}`"),
    }
}

fn kg_auth_header(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    let key = env::var("KG_PLUGIN_TOKEN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| env::var("RAG_V2_KG_TOKEN").ok().filter(|s| !s.trim().is_empty()))
        .or_else(|| env::var("RAG_V2_API_KEY").ok().filter(|s| !s.trim().is_empty()))
        .or_else(|| env::var("RAG_API_KEY").ok().filter(|s| !s.trim().is_empty()));
    match key {
        Some(token) => req.bearer_auth(token.trim()),
        None => req,
    }
}

async fn execute_scan_blueprint_extract(workspace: Arc<Workspace>, args: Value) -> Result<Value> {
    let raw_pdf = args["pdf_path"]
        .as_str()
        .context("scan_blueprint_extract requires `pdf_path`")?;
    let pdf_path = resolve_input_path(&workspace, raw_pdf)?;
    ensure!(
        pdf_path.is_file(),
        "blueprint PDF not found: {}",
        pdf_path.display()
    );
    ensure!(
        pdf_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
        "pdf_path must be a .pdf file: {}",
        pdf_path.display()
    );

    let script = resolve_scan_blueprint_script(args["script_path"].as_str())?;
    let state_root = crate::context::database::resolve_state_root(workspace.root());
    let work_dir = state_root
        .join(".codex-workspace-mcp")
        .join("scan_blueprint_work")
        .join(format!("run_{}", crate::server::agent_service::uuid_like()));
    std::fs::create_dir_all(&work_dir)?;

    let timeout_secs = args["timeout_secs"]
        .as_u64()
        .unwrap_or(180)
        .clamp(15, 600);
    let backend = args["backend"].as_str().unwrap_or("auto");

    let mut cmd = tokio::process::Command::new(python_executable());
    configure_subprocess(&mut cmd);
    cmd.env("PYTHONDONTWRITEBYTECODE", "1")
        .arg("-B")
        .arg(&script)
        .arg("--pdf")
        .arg(&pdf_path)
        .arg("--work-dir")
        .arg(&work_dir)
        .arg("--backend")
        .arg(backend)
        .arg("--timeout")
        .arg(timeout_secs.to_string())
        .arg("--stdout-json");

    if let Some(pages_str) = args["pages"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        cmd.arg("--pages").arg(pages_str);
    } else if let Some(pages_arr) = args["pages"].as_array() {
        let page_tokens: Vec<String> = pages_arr
            .iter()
            .filter_map(|v| {
                v.as_u64()
                    .map(|n| n.to_string())
                    .or_else(|| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned))
            })
            .collect();
        if !page_tokens.is_empty() {
            cmd.arg("--pages");
            for tok in page_tokens {
                cmd.arg(tok);
            }
        }
    }

    if let Some(models) = args["models"].as_array() {
        let model_names: Vec<&str> = models
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !model_names.is_empty() {
            cmd.arg("--models");
            for m in model_names {
                cmd.arg(m);
            }
        }
    }

    if let Some(ocr_url) = args["ocr_api_url"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cmd.arg("--ocr-api-url").arg(ocr_url);
    } else if let Some(env_ocr) = ["GLM_OCR_BASE_URL", "ANYDOC_GLM_BASE_URL", "OCR_API_URL"]
        .into_iter()
        .find_map(|k| env::var(k).ok().filter(|v| !v.trim().is_empty()))
    {
        cmd.arg("--ocr-api-url").arg(env_ocr.trim());
    }

    if let Some(cfg_raw) = args["token_cfg"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let cfg_path = resolve_input_path(&workspace, cfg_raw)?;
        ensure!(
            cfg_path.is_file(),
            "scan_blueprint_extract token_cfg missing: {}",
            cfg_path.display()
        );
        cmd.arg("--config").arg(cfg_path);
    }

    if args["force_ocr"].as_bool() == Some(true) {
        cmd.arg("--force-ocr");
    }

    if let Some(out_raw) = args["out_json"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let out_path = resolve_input_path(&workspace, out_raw)?;
        cmd.arg("--out-json").arg(out_path);
    }

    let output = tokio::time::timeout(Duration::from_secs(timeout_secs + 15), cmd.output())
        .await
        .context("scan_blueprint_extract timed out")??;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if !output.status.success() {
        bail!(
            "scan_blueprint_extract failed (exit {:?}): {} {}",
            output.status.code(),
            stderr,
            stdout
        );
    }
    let parsed: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("invalid JSON from scan_blueprint_parser: {stdout}"))?;
    Ok(parsed)
}

async fn execute_rag_v2_kg_query(
    _workspace: Arc<Workspace>,
    client: reqwest::Client,
    args: Value,
) -> Result<Value> {
    let base_url = rag_base_url(&args)?;
    let action = args["action"].as_str().unwrap_or("query_graph").trim();
    let library_name = args["library_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("红线安全库")
        .to_owned();

    let (route, request) = match action {
        "query_graph" => {
            let mut payload = serde_json::Map::new();
            payload.insert("library_name".into(), json!(library_name));
            for key in ["anchors", "aspect_keywords", "direct_terms", "doc_ids"] {
                if let Some(arr) = args.get(key).filter(|v| v.is_array()) {
                    payload.insert(key.into(), arr.clone());
                }
            }
            if let Some(mode) = args["relation_mode"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                payload.insert("relation_mode".into(), json!(mode));
            }
            if let Some(v) = args["max_entries"].as_u64() {
                payload.insert("max_entries".into(), json!(v.clamp(1, 30)));
            }
            if let Some(v) = args["max_chunks"].as_u64() {
                payload.insert("max_chunks".into(), json!(v.clamp(1, 16)));
            }
            apply_lifecycle_request_fields(&args, &mut payload);
            let route = "/api/v1/kg/tools/query-graph";
            let url = format!("{base_url}{route}");
            let r = kg_auth_header(client.post(&url).json(&Value::Object(payload)));
            (route, r)
        }
        "search_subjects" => {
            let query = args["query"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("rag_v2_kg_query action=search_subjects requires non-empty `query`")?;
            let mut payload = serde_json::Map::new();
            payload.insert("library_name".into(), json!(library_name));
            payload.insert("query".into(), json!(query));
            if let Some(limit) = args["limit"].as_u64() {
                payload.insert("limit".into(), json!(limit.clamp(1, 100)));
            }
            apply_lifecycle_request_fields(&args, &mut payload);
            let route = "/api/v1/kg/tools/search-subjects";
            let url = format!("{base_url}{route}");
            let r = kg_auth_header(client.post(&url).json(&Value::Object(payload)));
            (route, r)
        }
        "subject_entries" => {
            let subject_name = args["subject_name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("rag_v2_kg_query action=subject_entries requires non-empty `subject_name`")?;
            let mut payload = serde_json::Map::new();
            payload.insert("library_name".into(), json!(library_name));
            payload.insert("subject_name".into(), json!(subject_name));
            if let Some(role) = args["role"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                payload.insert("role".into(), json!(role));
            }
            if let Some(q) = args["query"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                payload.insert("query".into(), json!(q));
            }
            if let Some(arr) = args.get("doc_ids").filter(|v| v.is_array()) {
                payload.insert("doc_ids".into(), arr.clone());
            }
            if let Some(limit) = args["limit"].as_u64() {
                payload.insert("limit".into(), json!(limit.clamp(1, 100)));
            }
            apply_lifecycle_request_fields(&args, &mut payload);
            let route = "/api/v1/kg/tools/subject-entries";
            let url = format!("{base_url}{route}");
            let r = kg_auth_header(client.post(&url).json(&Value::Object(payload)));
            (route, r)
        }
        "search_chunks" => {
            let query = args["query"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let chunks = args.get("chunk_ids").and_then(Value::as_array);
            ensure!(
                query.is_some() || chunks.is_some_and(|c| !c.is_empty()),
                "rag_v2_kg_query action=search_chunks requires `query` or `chunk_ids`"
            );
            let mut payload = serde_json::Map::new();
            payload.insert("library_name".into(), json!(library_name));
            if let Some(q) = query {
                payload.insert("query".into(), json!(q));
            }
            if let Some(arr) = chunks {
                payload.insert("chunk_ids".into(), Value::Array(arr.clone()));
            }
            if let Some(arr) = args.get("doc_ids").filter(|v| v.is_array()) {
                payload.insert("doc_ids".into(), arr.clone());
            }
            if let Some(top_k) = args["top_k"].as_u64() {
                payload.insert("top_k".into(), json!(top_k.clamp(1, 100)));
            }
            apply_lifecycle_request_fields(&args, &mut payload);
            let route = "/api/v1/kg/tools/search-chunks";
            let url = format!("{base_url}{route}");
            let r = kg_auth_header(client.post(&url).json(&Value::Object(payload)));
            (route, r)
        }
        "find_classes" => {
            let query = args["query"].as_str().map(str::trim).filter(|s| !s.is_empty());
            let subjects = args.get("subjects").and_then(Value::as_array);
            ensure!(
                query.is_some() || subjects.is_some_and(|s| !s.is_empty()),
                "rag_v2_kg_query action=find_classes requires `query` or `subjects`"
            );
            let mut payload = serde_json::Map::new();
            let multi_libs: Vec<String> = args
                .get("library_names")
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
            if !multi_libs.is_empty() {
                payload.insert("library_names".into(), json!(multi_libs));
            } else {
                payload.insert("library_name".into(), json!(library_name));
            }
            if let Some(q) = query {
                payload.insert("query".into(), json!(q));
            }
            if let Some(arr) = subjects {
                payload.insert("subjects".into(), Value::Array(arr.clone()));
            }
            if let Some(limit) = args["limit"].as_u64() {
                payload.insert("limit".into(), json!(limit.clamp(1, 8)));
            }
            apply_lifecycle_request_fields(&args, &mut payload);
            let route = "/api/v1/kg/tools/find-classes";
            let url = format!("{base_url}{route}");
            let r = kg_auth_header(client.post(&url).json(&Value::Object(payload)));
            (route, r)
        }
        "set_algebra" => {
            let op = args["op"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("rag_v2_kg_query action=set_algebra requires `op` (intersect|diff|rank_neighbors)")?;
            ensure!(
                matches!(op, "intersect" | "diff" | "rank_neighbors"),
                "rag_v2_kg_query action=set_algebra `op` must be intersect, diff, or rank_neighbors"
            );
            let subject_a = args["subject_a"]
                .as_str()
                .or_else(|| args["subject_name"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("rag_v2_kg_query action=set_algebra requires `subject_a` (or `subject_name`)")?;
            let subject_b = args["subject_b"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if matches!(op, "intersect" | "diff") {
                ensure!(
                    subject_b.is_some(),
                    "rag_v2_kg_query action=set_algebra op={op} requires `subject_b`"
                );
            }
            let mut payload = serde_json::Map::new();
            payload.insert("library_name".into(), json!(library_name));
            payload.insert("op".into(), json!(op));
            payload.insert("subject_a".into(), json!(subject_a));
            if let Some(sb) = subject_b {
                payload.insert("subject_b".into(), json!(sb));
            }
            if let Some(role) = args["role"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                payload.insert("role".into(), json!(role));
            }
            if let Some(limit) = args["limit"].as_u64() {
                payload.insert("limit".into(), json!(limit.clamp(1, 200)));
            }
            apply_lifecycle_request_fields(&args, &mut payload);
            let route = "/api/v1/kg/tools/set-algebra";
            let url = format!("{base_url}{route}");
            let r = kg_auth_header(client.post(&url).json(&Value::Object(payload)));
            (route, r)
        }
        "code_search" => {
            let query = args["query"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("rag_v2_kg_query action=code_search requires non-empty `query`")?;
            let route = "/api/v1/kg/code/search";
            let mut url = reqwest::Url::parse(&format!("{base_url}{route}"))?;
            append_lifecycle_query(&args, &mut url);
            {
                let mut qp = url.query_pairs_mut();
                let multi_libs: Vec<&str> = args
                    .get("library_names")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                if !multi_libs.is_empty() {
                    qp.append_pair("library_names", &multi_libs.join(","));
                } else {
                    qp.append_pair("library_name", &library_name);
                }
                qp.append_pair("q", query);
                let subj_list: Vec<&str> = args
                    .get("subjects")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                if !subj_list.is_empty() {
                    qp.append_pair("subjects", &subj_list.join(","));
                }
                if let Some(limit) = args["limit"].as_u64() {
                    qp.append_pair("limit", &limit.clamp(1, 50).to_string());
                }
            }
            let r = kg_auth_header(client.get(url.clone()));
            (route, r)
        }
        "code_class" => {
            let subject_name = args["subject_name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("rag_v2_kg_query action=code_class requires non-empty `subject_name`")?;
            let workspace_param = args["workspace"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("prod");
            let route = "/api/v1/kg/code/class";
            let mut url = reqwest::Url::parse(&format!("{base_url}{route}"))?;
            append_lifecycle_query(&args, &mut url);
            {
                let mut qp = url.query_pairs_mut();
                qp.append_pair("library_name", &library_name);
                qp.append_pair("subject_name", subject_name);
                qp.append_pair("workspace", workspace_param);
            }
            let r = kg_auth_header(client.get(url.clone()));
            (route, r)
        }
        other => bail!("unsupported rag_v2_kg_query action `{other}`"),
    };

    let mut data = read_rag(request).await.with_context(|| format!("rag-go KG {route}"))?;
    if let Some(date) = args["as_of_date"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        ensure!(data["as_of_date"].as_str() == Some(date), "图谱没有确认指定的审查日期，停止引用。");
    }
    let mut envelope = serde_json::Map::new();
    envelope.insert("ok".into(), json!(true));
    envelope.insert("action".into(), json!(action));
    envelope.insert("route".into(), json!(route));
    envelope.insert("base_url".into(), json!(base_url));
    envelope.insert("library_name".into(), json!(library_name));
    if let Some(dobj) = data.as_object_mut() {
        for trace_key in [
            "as_of_date",
            "purpose",
            "evidence_status",
            "request_id",
            "audit_id",
            "lifecycle_capabilities",
            "aging_notices",
            "clause_conflict_alerts",
            "needs_human_review",
            "explicit_codes_unmatched",
            "explicit_codes",
            "abolished_alerts",
            "redline_override_notices",
            "upcoming_notices",
            "lifecycle_records",
            "malformed_code_alerts",
            "old_title_alerts",
            "used_libraries",
            "shared_subjects",
        ] {
            if let Some(v) = dobj.get(trace_key) {
                envelope.insert(trace_key.into(), v.clone());
            }
        }
    }
    apply_lifecycle_response_guard(&mut envelope);
    envelope.insert("data".into(), data);
    Ok(Value::Object(envelope))
}

async fn execute_plan_build_and_deliver(workspace: Arc<Workspace>, args: Value) -> Result<Value> {
    let plan_ws = match args["workspace_dir"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => resolve_input_path(&workspace, raw)?,
        None => workspace.root().to_path_buf(),
    };
    std::fs::create_dir_all(plan_ws.join("work"))?;

    let stage = args["stage"].as_str().unwrap_or("full").trim();
    ensure!(
        matches!(
            stage,
            "check" | "phase1" | "review" | "apply_confirm" | "approve" | "phase2" | "deliver" | "full"
        ),
        "unsupported plan_build_and_deliver stage `{stage}`"
    );

    let bridge = plan_orchestrator_bridge_path()?;
    let timeout_secs = args["timeout_secs"]
        .as_u64()
        .unwrap_or(600)
        .clamp(30, 1800);
    let toc_rounds = args["toc_rounds"].as_u64().unwrap_or(3).clamp(1, 5);

    ensure!(
        args["overrides_json"].is_null() || args["overrides"].is_null(),
        "pass only one review request"
    );
    let inline_request;
    let overrides_path: Option<PathBuf> = if let Some(raw) = args["overrides_json"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = resolve_input_path(&workspace, raw)?;
        ensure!(p.is_file(), "overrides_json not found: {}", p.display());
        Some(p)
    } else if let Some(obj) = args.get("overrides").filter(|v| v.is_object()) {
        inline_request = tempfile::NamedTempFile::new_in(plan_ws.join("work"))?;
        serde_json::to_writer(inline_request.as_file(), obj)?;
        Some(inline_request.path().to_path_buf())
    } else {
        None
    };

    let mut cmd = tokio::process::Command::new(shield_python_executable());
    configure_subprocess(&mut cmd);
    cmd.env("PYTHONDONTWRITEBYTECODE", "1")
        .arg("-B")
        .arg(&bridge)
        .arg("--workspace")
        .arg(&plan_ws)
        .arg("--stage")
        .arg(stage)
        .arg("--toc-rounds")
        .arg(toc_rounds.to_string())
        .arg("--timeout")
        .arg(timeout_secs.to_string());

    if let Some(pkg) = args["package_dir"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cmd.arg("--package-dir").arg(resolve_input_path(&workspace, pkg)?);
    } else if let Ok(env_pkg) = env::var("ENG_14JU_PACKAGE_DIR")
        && !env_pkg.trim().is_empty()
    {
        cmd.arg("--package-dir").arg(env_pkg.trim());
    } else if Path::new(DEFAULT_PACKAGE_2131_DIR).is_dir() {
        cmd.arg("--package-dir").arg(DEFAULT_PACKAGE_2131_DIR);
    }

    if let Some(ds) = args["delivery_script"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cmd.arg("--delivery-script").arg(resolve_input_path(&workspace, ds)?);
    } else if let Ok(env_ds) = env::var("DOCUMENT_RENDERER_SCRIPT")
        && !env_ds.trim().is_empty()
    {
        cmd.arg("--delivery-script").arg(env_ds.trim());
    } else if Path::new(DEFAULT_DELIVERY_SCRIPT).is_file() {
        cmd.arg("--delivery-script").arg(DEFAULT_DELIVERY_SCRIPT);
    }

    pass_project_scope(&mut cmd, &args)?;
    if let Some(ref ov_path) = overrides_path {
        cmd.arg("--overrides-json").arg(ov_path);
    }
    if args["skip_toc_refresh"].as_bool() == Some(true) {
        cmd.arg("--skip-toc-refresh");
    }

    let output = tokio::time::timeout(Duration::from_secs(timeout_secs + 30), cmd.output())
        .await
        .context("plan_build_and_deliver timed out")??;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if !output.status.success() {
        bail!(
            "plan_build_and_deliver failed (exit {:?}): {} {}",
            output.status.code(),
            stderr,
            stdout
        );
    }
    let mut parsed: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("invalid JSON from plan_orchestrator_bridge: {stdout}"))?;
    if matches!(stage,"phase1"|"phase2"|"full"|"apply_confirm"|"review") && parsed["ok"]==true {
        parsed["citation_capture"] = tokio::task::spawn_blocking(move ||
            crate::engineering::capture_plan(workspace.root(), &plan_ws)
        ).await?.unwrap_or_else(|e|json!({"ok":false,"warning":e.to_string()}));
    }
    Ok(parsed)
}

pub fn package() -> Result<Package> {
    let definitions: Vec<Value> = serde_json::from_str(include_str!("tools.json"))?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    let mut tools = BTreeMap::new();
    for definition in definitions {
        let name = definition["name"]
            .as_str()
            .context("eng_14ju tool name missing")?
            .to_owned();
        let (handler, permission): (crate::server::builtin_plugins::ToolHandler, ToolPermission) =
            match name.as_str() {
                "查公开资料" => {
                    let local = reqwest::Client::builder()
                        .no_proxy()
                        .redirect(reqwest::redirect::Policy::none())
                        .timeout(Duration::from_secs(22))
                        .build()?;
                    (
                        Arc::new(move |_, _, args| {
                            let client = local.clone();
                            Box::pin(async move {
                                let response = client.post("http://127.0.0.1:18471/refs")
                                    .json(&args).send().await.context("公开资料服务连接失败")?;
                                let status = response.status();
                                let value = response.json::<Value>().await?;
                                ensure!(status.is_success(), "公开资料查询失败 {status} {value}");
                                Ok(value)
                            })
                        }),
                        ToolPermission::ReadOnly,
                    )
                }
                "解析CAD图纸" | "cadpeek_extract" => (
                    Arc::new(|workspace, _, args| {
                        Box::pin(async move { execute_cadpeek_extract(workspace, args).await })
                    }),
                    ToolPermission::ReadOnly,
                ),
                "方案合规审稿" | "shield_v3_review" => (
                    Arc::new(|workspace, _, args| {
                        Box::pin(async move { execute_shield_v3_review(workspace, args).await })
                    }),
                    ToolPermission::WorkspaceWrite,
                ),
                "读取Word文档" | "docx_inspect" => {
                    let client = http.clone();
                    (
                        Arc::new(move |workspace, _, args| {
                            let client = client.clone();
                            Box::pin(async move {
                                execute_docx_inspect(workspace, client, args).await
                            })
                        }),
                        ToolPermission::ReadOnly,
                    )
                }
                "修订Word文档" | "docx_track_changes" => {
                    let client = http.clone();
                    (
                        Arc::new(move |workspace, _, args| {
                            let client = client.clone();
                            Box::pin(async move {
                                execute_docx_track_changes(workspace, client, args).await
                            })
                        }),
                        ToolPermission::WorkspaceWrite,
                    )
                }
                "检索知识库" | "rag_v2_search" => {
                    let client = http.clone();
                    (
                        Arc::new(move |workspace, _, args| {
                            let client = client.clone();
                            Box::pin(async move {
                                edition::execute(workspace, client, args, false).await
                            })
                        }),
                        ToolPermission::ReadOnly,
                    )
                }
                "识别扫描蓝图" | "scan_blueprint_extract" => (
                    Arc::new(|workspace, _, args| {
                        Box::pin(async move { execute_scan_blueprint_extract(workspace, args).await })
                    }),
                    ToolPermission::ReadOnly,
                ),
                "查询知识图谱" | "rag_v2_kg_query" => {
                    let client = http.clone();
                    (
                        Arc::new(move |workspace, _, args| {
                            let client = client.clone();
                            Box::pin(async move {
                                edition::execute(workspace, client, args, true).await
                            })
                        }),
                        ToolPermission::ReadOnly,
                    )
                }
                "生成十章方案" | "plan_build_and_deliver" => (
                    Arc::new(|workspace, _, args| {
                        Box::pin(async move { execute_plan_build_and_deliver(workspace, args).await })
                    }),
                    ToolPermission::WorkspaceWrite,
                ),
                "工程核查" => (
                    Arc::new(|workspace, _, args| Box::pin(async move {
                        tokio::task::spawn_blocking(move || crate::server::agent_service::project_review::inspect(workspace.root(), args)).await?
                    })),
                    ToolPermission::ReadOnly,
                ),
                "更新资料索引" => (
                    Arc::new(|workspace, _, _| Box::pin(async move {
                        tokio::task::spawn_blocking(move || crate::server::agent_service::project_archive::refresh(workspace.root())).await?
                    })),
                    ToolPermission::WorkspaceWrite,
                ),
                "设计变更复核" => (
                    Arc::new(|workspace, _, args| Box::pin(async move {
                        tokio::task::spawn_blocking(move || crate::engineering::review(workspace.root(), args)).await?
                    })),
                    ToolPermission::WorkspaceWrite,
                ),
                other => bail!("unknown eng_14ju tool `{other}`"),
            };
        tools.insert(
            name,
            NativeTool {
                definition,
                handler,
                permission,
            },
        );
    }
    let root = crate::resources::root();
    crate::server::skill_packages::load_builtin(
        &root.join("src/server/builtin_plugins/eng_14ju"),
        Arc::new(NativeContributions {
            tools,
            frontend_entries: vec![],
            on_unmount: None,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        extract::{Path as AxumPath, State},
        routing::{get, post},
    };
    use std::sync::Mutex;
    use tokio::net::TcpListener;

    #[test]
    fn builtin_package_registers_14ju_tools_under_chinese_library() {
        let pkg = package().expect("eng-14ju builtin plugin must load");
        assert_eq!(pkg.manifest.id, "eng-14ju");
        assert_eq!(pkg.manifest.title, "十四局工程工具集");
        assert_eq!(pkg.manifest.library.as_deref(), Some("十四局工程"));
        assert_eq!(
            pkg.manifest.tools,
            vec![
                "查公开资料",
                "检索知识库",
                "查询知识图谱",
                "解析CAD图纸",
                "识别扫描蓝图",
                "方案合规审稿",
                "读取Word文档",
                "修订Word文档",
                "生成十章方案",
                "设计变更复核",
                "工程核查",
                "更新资料索引",
            ]
        );

        let catalog = Arc::new(crate::server::builtin_plugins::ToolCatalog::default());
        let runtime = crate::server::plugin_runtime::PluginRuntime::new();
        let scope = runtime
            .mount(
                crate::server::plugin_runtime::ROOT,
                crate::server::builtin_plugins::DiagnosticsPlugin,
            )
            .unwrap();
        let _ = scope;
        struct ToolsProvider(Arc<crate::server::builtin_plugins::ToolCatalog>);
        impl crate::server::plugin_runtime::Plugin for ToolsProvider {
            fn id(&self) -> &str {
                "test-tools"
            }
            fn start(
                &self,
                ctx: &crate::server::plugin_runtime::PluginContext<'_>,
            ) -> anyhow::Result<()> {
                ctx.provide("tools", self.0.clone())?;
                ctx.provide("skill-packages", self.0.packages.clone())
            }
        }
        let s = runtime
            .mount(
                crate::server::plugin_runtime::ROOT,
                ToolsProvider(catalog.clone()),
            )
            .unwrap();
        runtime
            .mount(s, crate::server::skill_packages::PackagePlugin(pkg))
            .unwrap();
        let defs = catalog.packages.tools(&catalog.packages.enabled());
        let libs =
            crate::runtime::agent_program::libraries::catalog(&defs, &catalog.packages.catalog());
        for tool in [
            "检索知识库",
            "查询知识图谱",
            "解析CAD图纸",
            "识别扫描蓝图",
            "方案合规审稿",
            "读取Word文档",
            "修订Word文档",
            "生成十章方案",
            "设计变更复核",
            "工程核查",
            "更新资料索引",
        ] {
            assert_eq!(libs["十四局工程"][tool], tool);
        }
        let dir = crate::runtime::agent_program::declarations::directory(&libs);
        assert!(dir.contains("十四局工程"), "directory missing 十四局工程: {dir}");
        assert!(dir.contains("检索知识库"), "directory missing 检索知识库: {dir}");
        let headers = crate::runtime::agent_program::declarations::headers(&libs, &defs);
        assert!(headers.contains("declare namespace 十四局工程"), "headers missing Chinese namespace: {headers}");
        assert!(headers.contains("function 检索知识库("), "headers missing 检索知识库: {headers}");
        assert!(headers.contains("function 解析CAD图纸("), "headers missing 解析CAD图纸: {headers}");
        runtime.shutdown().unwrap();
    }

    #[test]
    fn js_vm_compiles_and_invokes_chinese_namespace_require_and_import() {
        use crate::runtime::agent_program::{Runtime, State, libraries::Libraries, runtime::ActionKind};

        let mut libs: Libraries = BTreeMap::new();
        libs.insert(
            "十四局工程".to_owned(),
            BTreeMap::from([
                ("检索知识库".to_owned(), "检索知识库".to_owned()),
                ("查询知识图谱".to_owned(), "查询知识图谱".to_owned()),
                ("解析CAD图纸".to_owned(), "解析CAD图纸".to_owned()),
                ("识别扫描蓝图".to_owned(), "识别扫描蓝图".to_owned()),
                ("方案合规审稿".to_owned(), "方案合规审稿".to_owned()),
                ("修订Word文档".to_owned(), "修订Word文档".to_owned()),
                ("生成十章方案".to_owned(), "生成十章方案".to_owned()),
            ]),
        );

        // 1. Direct pre-injected Chinese namespace call: 十四局工程.检索知识库(...)
        let mut run = Runtime::new_repl_with_scope(libs.clone(), BTreeMap::new()).unwrap();
        run.install_static_libraries(&libs).unwrap();
        run.prepare_segment(
            r#"const res = 十四局工程.检索知识库({
                message: "深竖井提升规范",
                selected_libraries: ["现行规范库", "红线安全库"]
            });
            return res.hit;"#,
            libs.clone(),
            false,
        )
        .unwrap();
        match run.next() {
            State::Action(action) => match action.kind {
                ActionKind::Tool { name, args } => {
                    assert_eq!(name, "检索知识库");
                    assert_eq!(args["selected_libraries"], json!(["现行规范库", "红线安全库"]));
                }
                other => panic!("expected Tool action, got {other:?}"),
            },
            other => panic!("expected Action, got {other:?}"),
        }
        run.resume(json!({"hit": "DL/T 5407-2019"}), false).unwrap();
        assert!(matches!(run.next(), State::Returned(v) if v == json!("DL/T 5407-2019")));

        // 2. require("十四局工程") + Chinese method invocation
        let mut req_run = Runtime::new_repl_with_scope(libs.clone(), BTreeMap::new()).unwrap();
        req_run.install_static_libraries(&libs).unwrap();
        req_run
            .prepare_segment(
                r#"const eng = require("十四局工程");
                const kg = eng.查询知识图谱({ anchors: ["钢爬梯"] });
                return kg.lib;"#,
                libs.clone(),
                false,
            )
            .unwrap();
        match req_run.next() {
            State::Action(action) => match action.kind {
                ActionKind::Require { library } => {
                    assert_eq!(library, "十四局工程");
                }
                other => panic!("expected Require action, got {other:?}"),
            },
            other => panic!("expected Action, got {other:?}"),
        }
        req_run
            .resume(json!({"methods": libs["十四局工程"]}), false)
            .unwrap();
        match req_run.next() {
            State::Action(action) => match action.kind {
                ActionKind::Tool { name, args } => {
                    assert_eq!(name, "查询知识图谱");
                    assert_eq!(args["anchors"], json!(["钢爬梯"]));
                }
                other => panic!("expected Tool action after require, got {other:?}"),
            },
            other => panic!("expected Action after require, got {other:?}"),
        }
        req_run.resume(json!({"lib": "红线安全库"}), false).unwrap();
        assert!(matches!(req_run.next(), State::Returned(v) if v == json!("红线安全库")));

        // 3. Static ES import + async /promises require with Chinese identifiers
        let mut imp_run = Runtime::new_repl_with_scope(libs.clone(), BTreeMap::new()).unwrap();
        imp_run.install_static_libraries(&libs).unwrap();
        imp_run
            .prepare_segment(
                r#"import { 解析CAD图纸 } from "十四局工程";
                const cad = 解析CAD图纸({ path: "断面图.dxf" });
                const asyncEng = require("十四局工程/promises");
                const bp = await asyncEng.识别扫描蓝图({ pdf_path: "蓝图.pdf" });
                return [cad.count, bp.ok];"#,
                libs.clone(),
                false,
            )
            .unwrap();
        match imp_run.next() {
            State::Action(action) => match action.kind {
                ActionKind::Tool { name, .. } => assert_eq!(name, "解析CAD图纸"),
                other => panic!("expected 解析CAD图纸 Tool, got {other:?}"),
            },
            other => panic!("expected Action, got {other:?}"),
        }
        imp_run.resume(json!({"count": 1}), false).unwrap();
        match imp_run.next() {
            State::Action(action) => match action.kind {
                ActionKind::Require { library } => assert_eq!(library, "十四局工程/promises"),
                other => panic!("expected Require /promises, got {other:?}"),
            },
            other => panic!("expected Action, got {other:?}"),
        }
        imp_run
            .resume(json!({"methods": libs["十四局工程"]}), false)
            .unwrap();
        match imp_run.next() {
            State::Action(action) => match action.kind {
                ActionKind::Tool { name, .. } => assert_eq!(name, "识别扫描蓝图"),
                other => panic!("expected 识别扫描蓝图 Tool, got {other:?}"),
            },
            other => panic!("expected Action, got {other:?}"),
        }
        imp_run.resume(json!({"ok": true}), false).unwrap();
        assert!(matches!(imp_run.next(), State::Returned(v) if v == json!([1, true])));
    }

    #[tokio::test]
    async fn http_route_invokes_percent_encoded_chinese_tool_names() {
        let mock_rag = Router::new()
            .route(
                "/api/v1/retriever",
                post(|Json(body): Json<Value>| async move {
                    Json(json!({
                        "used_libraries": body["selected_libraries"],
                        "tag_filter_mode": "tag_priority",
                        "text_matches": [{"doc_id": "d1", "content": "命中现行规范库"}],
                        "image_matches": []
                    }))
                }),
            )
            .route(
                "/api/v1/kg/tools/query-graph",
                post(|Json(body): Json<Value>| async move {
                    Json(json!({
                        "library_name": body["library_name"],
                        "entries": [{"entry_id": "kg-1", "summary": "红线默认库命中"}]
                    }))
                }),
            );
        let rag_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rag_addr = rag_listener.local_addr().unwrap();
        let rag_server = tokio::spawn(async move {
            let _ = axum::serve(rag_listener, mock_rag).await;
        });

        let catalog = Arc::new(crate::server::builtin_plugins::ToolCatalog::default());
        let runtime = crate::server::plugin_runtime::PluginRuntime::new();
        struct ToolsProvider(Arc<crate::server::builtin_plugins::ToolCatalog>);
        impl crate::server::plugin_runtime::Plugin for ToolsProvider {
            fn id(&self) -> &str {
                "test-http-tools"
            }
            fn start(
                &self,
                ctx: &crate::server::plugin_runtime::PluginContext<'_>,
            ) -> anyhow::Result<()> {
                ctx.provide("tools", self.0.clone())?;
                ctx.provide("skill-packages", self.0.packages.clone())
            }
        }
        let s = runtime
            .mount(
                crate::server::plugin_runtime::ROOT,
                ToolsProvider(catalog.clone()),
            )
            .unwrap();
        runtime
            .mount(s, crate::server::skill_packages::PackagePlugin(package().unwrap()))
            .unwrap();

        let ws_root = env::temp_dir().join(format!(
            "qa_eng14ju_http_{}",
            crate::server::agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&ws_root).unwrap();
        let mut agent_state =
            crate::server::agent_service::tests::test_state(&ws_root, rag_addr);
        agent_state.tool_catalog = Some(catalog.clone());

        let app = Router::new()
            .route(
                "/agent/skill-packages/{id}/tools/{name}",
                post(crate::server::skill_packages::call_tool),
            )
            .with_state(agent_state);
        let api_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_addr = api_listener.local_addr().unwrap();
        let api_server = tokio::spawn(async move {
            let _ = axum::serve(api_listener, app).await;
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let rag_base = format!("http://{rag_addr}");

        // Percent-encoded "检索知识库"
        let resp1 = client
            .post(format!(
                "http://{api_addr}/agent/skill-packages/eng-14ju/tools/%E6%A3%80%E7%B4%A2%E7%9F%A5%E8%AF%86%E5%BA%93"
            ))
            .json(&json!({
                "base_url": rag_base,
                "message": "竖井提升",
                "selected_libraries": ["现行规范库"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp1.status(), reqwest::StatusCode::OK);
        let body1: Value = resp1.json().await.unwrap();
        assert_eq!(body1["ok"], true);
        assert_eq!(body1["used_libraries"], json!(["现行规范库"]));

        // Percent-encoded "查询知识图谱" without explicit library_name -> defaults to "红线安全库"
        let resp2 = client
            .post(format!(
                "http://{api_addr}/agent/skill-packages/eng-14ju/tools/%E6%9F%A5%E8%AF%A2%E7%9F%A5%E8%AF%86%E5%9B%BE%E8%B0%B1"
            ))
            .json(&json!({
                "base_url": rag_base,
                "anchors": ["深竖井"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp2.status(), reqwest::StatusCode::OK);
        let body2: Value = resp2.json().await.unwrap();
        assert_eq!(body2["ok"], true);
        assert_eq!(body2["library_name"], "红线安全库");
        assert_eq!(body2["data"]["library_name"], "红线安全库");

        api_server.abort();
        rag_server.abort();
        runtime.shutdown().unwrap();
    }

    #[tokio::test]
    async fn cadpeek_extract_returns_unified_structure_for_file_and_directory() {
        let tmp_dir = env::temp_dir().join(format!(
            "qa_cadpeek_unified_{}",
            crate::server::agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let dxf1 = tmp_dir.join("section_a.dxf");
        let dxf2 = tmp_dir.join("section_b.dxf");
        std::fs::write(&dxf1, "0\nEOF\n").unwrap();
        std::fs::write(&dxf2, "0\nEOF\n").unwrap();

        // Pure-stdio mock MCP server simulating `maiyulao-cad mcp`
        let fake_bin = tmp_dir.join("fake_maiyulao_cad");
        std::fs::write(
            &fake_bin,
            r#"#!/usr/bin/env python3
import json, sys
from pathlib import Path
if len(sys.argv) < 2 or sys.argv[1] != "mcp":
    sys.exit(2)
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    m = req.get("method")
    if m == "initialize":
        resp = {"jsonrpc": "2.0", "id": req["id"], "result": {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "mock-maiyulao", "version": "9.0.0"}}}
        print(json.dumps(resp), flush=True)
    elif m == "tools/call":
        args = req["params"]["arguments"]
        if "file" in args:
            f = Path(args["file"])
        else:
            import re
            assert req["params"]["name"] == "cad_eval", f"unexpected tool: {req['params']['name']}"
            m_open = re.search(r'cad\.open\(("(?:[^"\\]|\\.)*")\)', args["code"])
            assert m_open, f"missing cad.open(...) in code: {args['code']}"
            f = Path(json.loads(m_open.group(1)))
        payload = {
            "ok": True,
            "active_layout": "Model",
            "visible_entities": 42,
            "title_block": {"drawing_title": f"图名-{f.stem}", "drawing_no": "202E63-01"},
            "design_notes": [{"text": "1. 锚杆间距1.5m"}],
            "callout_clusters": [{"text": "7#变配电站 （630KVA）", "has_leader_bar": True}],
            "native_tables": [{"bbox": [0.0, 0.0, 100.0, 500.0], "rows": [f"row-{i}" for i in range(90)]}],
            "grid_tables": [],
            "ole_tables": [],
            "dims": [{"shown": f"11.{i}m"} for i in range(75)],
            "dims_total": 75,
            "dims_truncated": False,
            "texts": [{"text": f"全文内容 {f.name}", "x": 0.0, "y": 0.0}],
            "frames": {"frame_count": 1, "frames": [{"index": 0, "bbox": [0.0, 0.0, 420.0, 297.0]}]},
        }
        resp = {"jsonrpc": "2.0", "id": req["id"], "result": {"content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}], "isError": False}}
        print(json.dumps(resp), flush=True)
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&fake_bin).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&fake_bin, perms).unwrap();
        }

        let ws = Arc::new(Workspace::new(tmp_dir.clone()).unwrap());
        let file_res = execute_cadpeek_extract(
            ws.clone(),
            json!({
                "path": "section_a.dxf",
                "cadpeek_bin": fake_bin.to_string_lossy()
            }),
        )
        .await
        .unwrap();

        assert_eq!(file_res["ok"], true);
        assert_eq!(file_res["mode"], "file");
        assert_eq!(file_res["transport"], "maiyulao-cad-mcp");
        assert_eq!(file_res["count"], 1);
        assert_eq!(file_res["drawings"].as_array().unwrap().len(), 1);
        assert_eq!(file_res["drawings"][0]["filename"], "section_a.dxf");
        assert_eq!(file_res["drawings"][0]["title_block"]["drawing_name"], "图名-section_a");
        assert_eq!(file_res["drawings"][0]["callout_clusters"][0]["text"], "7#变配电站 （630KVA）");
        // Compact top-level metadata without full_text_preview duplication or silent 60-dim truncation
        assert!(file_res.get("drawing").is_none());
        assert!(file_res["drawings"][0].get("full_text_preview").is_none());
        assert!(file_res["drawings"][0].get("context_compacted").is_none());
        assert!(file_res["drawings"][0].get("native_tables").is_none());
        assert_eq!(file_res["drawings"][0]["native_tables_count"], 1);
        assert_eq!(file_res["drawings"][0]["tables"][0]["rows"].as_array().unwrap().len(), 40);
        assert_eq!(file_res["drawings"][0]["tables"][0]["rows_total"], 90);
        assert_eq!(file_res["drawings"][0]["tables"][0]["rows_truncated"], true);
        assert_eq!(file_res["drawings"][0]["tables"][0]["table_bbox"], json!([0.0, 0.0, 100.0, 500.0]));
        assert_eq!(file_res["drawings"][0]["dims"].as_array().unwrap().len(), 75);
        assert_eq!(file_res["entity_count"], 42);
        assert!(file_res["elapsed_sec"].is_number());
        assert_eq!(file_res["filename"], "section_a.dxf");
        assert_eq!(file_res["title_block"]["drawing_name"], "图名-section_a");

        let dir_res = execute_cadpeek_extract(
            ws,
            json!({
                "path": ".",
                "cadpeek_bin": fake_bin.to_string_lossy()
            }),
        )
        .await
        .unwrap();

        assert_eq!(dir_res["ok"], true);
        assert_eq!(dir_res["mode"], "directory");
        assert_eq!(dir_res["transport"], "maiyulao-cad-mcp");
        assert_eq!(dir_res["count"], 2);
        assert_eq!(dir_res["drawings"].as_array().unwrap().len(), 2);
        assert_eq!(dir_res["drawings"][0]["filename"], "section_a.dxf");
        assert_eq!(dir_res["drawings"][1]["filename"], "section_b.dxf");
    }

    #[test]
    fn word_server_guardrail_blocks_construction_plan_and_allows_plain_readonly() {
        // Read-only inspection remains permitted.
        assert!(check_word_server_guardrail(
            "word__get_outline",
            &json!({"path": "434m竖井专项施工方案.docx"})
        )
        .is_ok());

        // Plain non-engineering note docx edit is not flagged.
        assert!(check_word_server_guardrail(
            "word__replace_block",
            &json!({"path": "meeting_notes.docx", "block_id": "p1", "text": "hello"})
        )
        .is_ok());

        // Mutating/exporting/annotating engineering construction plan .docx MUST be blocked.
        for (tool, args) in [
            (
                "word__create_docx",
                json!({"path": "导流洞专项施工方案.docx", "blocks": []}),
            ),
            (
                "word__replace_block",
                json!({"path": "out.docx", "text": "补充批注：深竖井禁止爬钢梯"}),
            ),
            (
                "mcp_word__word__update_table_cell",
                json!({"path": "施工组织设计.docx", "table_id": "t1", "row": 0, "col": 0, "text": "x"}),
            ),
            (
                "word__add_comment",
                json!({"path": "any.docx", "comment": "review"}),
            ),
        ] {
            let err = check_word_server_guardrail(tool, &args)
                .expect_err("engineering .docx mutation/annotation must be blocked");
            assert!(
                err.to_string().contains("ENGINEERING_WORD_GUARDRAIL"),
                "unexpected error for {tool}: {err}"
            );
            assert!(err.to_string().contains("方案合规审稿"));
        }
    }

    #[tokio::test]
    async fn resilience_rechecks_original_query_and_stops_on_denial() {
        use axum::http::StatusCode;
        let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
        let seen = calls.clone();
        let app = Router::new().route("/api/v1/retriever", post(move |Json(body): Json<Value>| {
            let seen = seen.clone();
            async move {
                let mut log = seen.lock().unwrap();
                log.push(body.clone());
                let status = if body["message"] == "deny" { StatusCode::FORBIDDEN }
                    else if log.len() == 1 { StatusCode::SERVICE_UNAVAILABLE }
                    else { StatusCode::OK };
                (status, Json(json!({"text_matches":[],"image_matches":[],"request_id":"after-reconnect"})))
            }
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::tempdir().unwrap();
        let work = Arc::new(Workspace::new(root.path()).unwrap());
        let mut args = json!({"base_url":format!("http://{addr}"),"selected_libraries":["A"],"doc_ids":["d"],"message":"query","as_of_date":"2026-01-01","image_top_k":0});
        let result = execute_rag_v2_search(work.clone(), reqwest::Client::new(), args.clone()).await.unwrap();
        assert_eq!(result["request_id"], "after-reconnect");
        assert_eq!(result["block_auto_signoff"], true);
        args["message"] = json!("deny");
        assert!(execute_rag_v2_search(work, reqwest::Client::new(), args).await.is_err());
        let log = calls.lock().unwrap();
        assert_eq!(log.len(), 3);
        assert_eq!(log[0]["image_top_k"], 1);
        assert_eq!(log[0], log[1]);
        server.abort();
    }

    #[tokio::test]
    async fn rag_v2_search_forwards_3d_tags_and_fetches_outline() {
        #[derive(Clone, Default)]
        struct MockState {
            retriever_payloads: Arc<Mutex<Vec<Value>>>,
            outline_calls: Arc<Mutex<Vec<String>>>,
        }

        let state = MockState::default();
        let app = Router::new()
            .route(
                "/api/v1/retriever",
                post(
                    |State(st): State<MockState>, Json(body): Json<Value>| async move {
                        let mode = if body.get("doc_ids").is_some() {
                            "fallback_widened"
                        } else {
                            "tag_priority"
                        };
                        st.retriever_payloads.lock().unwrap().push(body);
                        Json(json!({
                            "used_libraries": ["hydropower-std"],
                            "tag_filter_mode": mode,
                            "text_matches": [
                                {"doc_id": "doc-5099-2026", "chunk_id": "c1", "content": "DL/T 5099-2026 条文"}
                            ],
                            "image_matches": []
                        }))
                    },
                ),
            )
            .route(
                "/api/v1/documents/{doc_id}/outline",
                get(
                    |State(st): State<MockState>, AxumPath(doc_id): AxumPath<String>| async move {
                        st.outline_calls.lock().unwrap().push(doc_id.clone());
                        Json(json!({
                            "doc_id": doc_id,
                            "standard_code": "DL/T 5099-2026",
                            "norm_status": "active",
                            "sections": [{"section_id": "s-0001", "title": "第一章 总则", "level": 1}]
                        }))
                    },
                ),
            )
            .with_state(state.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base_url = format!("http://{addr}");
        let ws = Arc::new(Workspace::new(env::current_dir().unwrap()).unwrap());
        let client = reqwest::Client::new();

        // Missing selected_libraries and doc_ids must fail loudly.
        let missing = execute_rag_v2_search(
            ws.clone(),
            client.clone(),
            json!({"base_url": base_url, "message": "竖井提升"}),
        )
        .await
        .unwrap_err();
        assert!(missing.to_string().contains("selected_libraries"));

        let res = execute_rag_v2_search(
            ws.clone(),
            client.clone(),
            json!({
                "base_url": base_url,
                "message": "深竖井人员提升与钢爬梯限制",
                "selected_libraries": ["hydropower-std"],
                "domain": "hydropower",
                "chapter_tags": ["ch5_construction_method"],
                "domain_tags": ["shaft", "vertical_transport"],
                "standard_categories": ["industry"],
                "norm_status": ["active"],
                "project_id": "proj-14ju-test",
                "enable_rerank": true,
                "include_outline": true
            }),
        )
        .await
        .unwrap();

        assert_eq!(res["ok"], true);
        assert_eq!(res["tag_filter_mode"], "tag_priority");
        assert_eq!(res["kg_plugin_endpoint"], format!("{base_url}/kg-plugin"));
        assert_eq!(
            res["outlines"]["doc-5099-2026"]["standard_code"],
            "DL/T 5099-2026"
        );
        {
            let payloads = state.retriever_payloads.lock().unwrap();
            assert_eq!(payloads.len(), 1);
            assert_eq!(payloads[0]["chapter_tags"], json!(["ch5_construction_method"]));
            assert_eq!(payloads[0]["standard_categories"], json!(["industry"]));
            assert_eq!(payloads[0]["domain_tags"], json!(["shaft", "vertical_transport"]));
            assert_eq!(payloads[0]["norm_status"], json!(["active"]));
            assert!(payloads[0].get("include_superseded").is_none());
            assert_eq!(payloads[0]["project_id"], "proj-14ju-test");
            assert_eq!(payloads[0]["enable_rerank"], true);
        }

        // doc_ids without selected_libraries + superseded norm_status auto-sets include_superseded=true
        let doc_only_res = execute_rag_v2_search(
            ws.clone(),
            client.clone(),
            json!({
                "base_url": base_url,
                "message": "废止版本对比",
                "doc_ids": ["doc-5099-2011"],
                "norm_status": ["active", "superseded"]
            }),
        )
        .await
        .unwrap();
        assert_eq!(doc_only_res["ok"], true);
        assert_eq!(doc_only_res["tag_filter_mode"], "fallback_widened");

        // explicit include_superseded=true without norm_status is forwarded
        let explicit_superseded = execute_rag_v2_search(
            ws.clone(),
            client.clone(),
            json!({
                "base_url": base_url,
                "message": "历史标准",
                "selected_libraries": ["hydropower-std"],
                "include_superseded": true
            }),
        )
        .await
        .unwrap();
        assert_eq!(explicit_superseded["tag_filter_mode"], "tag_priority");

        // norm_status=["abolished"] auto-enables include_superseded=true even if false was passed
        let _abolished_res = execute_rag_v2_search(
            ws.clone(),
            client.clone(),
            json!({
                "base_url": base_url,
                "message": "已废止规范",
                "selected_libraries": ["hydropower-std"],
                "norm_status": ["abolished"],
                "include_superseded": false
            }),
        )
        .await
        .unwrap();

        // explicit include_superseded=false with active norm_status forwards false
        let _active_only_res = execute_rag_v2_search(
            ws.clone(),
            client.clone(),
            json!({
                "base_url": base_url,
                "message": "仅现行规范",
                "selected_libraries": ["hydropower-std"],
                "norm_status": ["active"],
                "include_superseded": false
            }),
        )
        .await
        .unwrap();

        {
            let payloads = state.retriever_payloads.lock().unwrap();
            assert_eq!(payloads.len(), 5);
            assert!(payloads[1].get("selected_libraries").is_none());
            assert_eq!(payloads[1]["doc_ids"], json!(["doc-5099-2011"]));
            assert_eq!(payloads[1]["norm_status"], json!(["active", "superseded"]));
            assert_eq!(payloads[1]["include_superseded"], true);
            assert_eq!(payloads[2]["include_superseded"], true);
            assert_eq!(payloads[3]["norm_status"], json!(["abolished"]));
            assert_eq!(payloads[3]["include_superseded"], true);
            assert_eq!(payloads[4]["norm_status"], json!(["active"]));
            assert_eq!(payloads[4]["include_superseded"], false);
        }

        let outline_res = execute_rag_v2_search(
            ws,
            client,
            json!({
                "base_url": base_url,
                "action": "outline",
                "doc_id": "doc-5407-2019"
            }),
        )
        .await
        .unwrap();
        assert_eq!(outline_res["outline"]["doc_id"], "doc-5407-2019");
        assert_eq!(state.outline_calls.lock().unwrap().len(), 2);

        server.abort();
    }

    #[tokio::test]
    async fn rag_v2_kg_query_routes_to_exact_rag_go_kg_endpoints() {
        use axum::extract::Query;

        #[derive(Clone, Default)]
        struct KgMockState {
            calls: Arc<Mutex<Vec<(String, Value)>>>,
        }

        let state = KgMockState::default();
        let app = Router::new()
            .route(
                "/api/v1/kg/tools/query-graph",
                post(|State(st): State<KgMockState>, Json(body): Json<Value>| async move {
                    st.calls.lock().unwrap().push(("query-graph".into(), body.clone()));
                    Json(json!({
                        "library_name": body["library_name"],
                        "entries": [{"entry_id": "e1", "summary": "深竖井>40m禁止使用钢爬梯作常规或主要逃生通道"}],
                        "chunks": [{"chunk_id": "c-5407", "content": "DL/T 5407-2019 强条"}]
                    }))
                }),
            )
            .route(
                "/api/v1/kg/tools/search-subjects",
                post(|State(st): State<KgMockState>, Json(body): Json<Value>| async move {
                    st.calls.lock().unwrap().push(("search-subjects".into(), body));
                    Json(json!({"subjects": [{"subject_name": "深竖井提升红线"}]}))
                }),
            )
            .route(
                "/api/v1/kg/tools/subject-entries",
                post(|State(st): State<KgMockState>, Json(body): Json<Value>| async move {
                    st.calls.lock().unwrap().push(("subject-entries".into(), body));
                    Json(json!({"entries": [{"entry_id": "e-sub-1"}]}))
                }),
            )
            .route(
                "/api/v1/kg/tools/search-chunks",
                post(|State(st): State<KgMockState>, Json(body): Json<Value>| async move {
                    st.calls.lock().unwrap().push(("search-chunks".into(), body));
                    Json(json!({"chunks": [{"chunk_id": "ck1", "text": "九条禁令"}]}))
                }),
            )
            .route(
                "/api/v1/kg/code/search",
                get(|State(st): State<KgMockState>, Query(q): Query<BTreeMap<String, String>>| async move {
                    st.calls.lock().unwrap().push(("code-search".into(), json!(q)));
                    Json(json!({"matches": [{"subject_name": "DL/T 5099-2026"}]}))
                }),
            )
            .route(
                "/api/v1/kg/code/class",
                get(|State(st): State<KgMockState>, Query(q): Query<BTreeMap<String, String>>| async move {
                    st.calls.lock().unwrap().push(("code-class".into(), json!(q)));
                    Json(json!({"subject_name": q.get("subject_name"), "workspace": q.get("workspace")}))
                }),
            )
            .with_state(state.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base_url = format!("http://{addr}");
        let ws = Arc::new(Workspace::new(env::current_dir().unwrap()).unwrap());
        let client = reqwest::Client::new();

        // Blocked IP policy must apply to KG queries too.
        let blocked = execute_rag_v2_kg_query(
            ws.clone(),
            client.clone(),
            json!({"base_url": "http://10.83.252.3:8082", "action": "query_graph", "anchors": ["竖井"]}),
        )
        .await
        .unwrap_err();
        assert!(blocked.to_string().contains("FORBIDDEN_TARGET"));

        // Omitting library_name must default to "红线安全库".
        let qg_default = execute_rag_v2_kg_query(
            ws.clone(),
            client.clone(),
            json!({
                "base_url": base_url,
                "action": "query_graph",
                "anchors": ["深竖井"]
            }),
        )
        .await
        .unwrap();
        assert_eq!(qg_default["library_name"], "红线安全库");
        assert_eq!(qg_default["data"]["library_name"], "红线安全库");

        let qg = execute_rag_v2_kg_query(
            ws.clone(),
            client.clone(),
            json!({
                "base_url": base_url,
                "action": "query_graph",
                "library_name": "现行规范库",
                "anchors": ["深竖井", "钢爬梯"],
                "relation_mode": "both",
                "aspect_keywords": ["逃生通道", "红线"],
                "max_entries": 10,
                "max_chunks": 6
            }),
        )
        .await
        .unwrap();
        assert_eq!(qg["ok"], true);
        assert_eq!(qg["route"], "/api/v1/kg/tools/query-graph");
        assert_eq!(qg["data"]["entries"][0]["entry_id"], "e1");

        let ss = execute_rag_v2_kg_query(
            ws.clone(),
            client.clone(),
            json!({"base_url": base_url, "action": "search_subjects", "library_name": "14ju-standards", "query": "深竖井"}),
        )
        .await
        .unwrap();
        assert_eq!(ss["data"]["subjects"][0]["subject_name"], "深竖井提升红线");

        let se = execute_rag_v2_kg_query(
            ws.clone(),
            client.clone(),
            json!({"base_url": base_url, "action": "subject_entries", "library_name": "14ju-standards", "subject_name": "深竖井提升红线", "role": "primary"}),
        )
        .await
        .unwrap();
        assert_eq!(se["data"]["entries"][0]["entry_id"], "e-sub-1");

        let sc = execute_rag_v2_kg_query(
            ws.clone(),
            client.clone(),
            json!({"base_url": base_url, "action": "search_chunks", "library_name": "14ju-standards", "chunk_ids": ["ck1"]}),
        )
        .await
        .unwrap();
        assert_eq!(sc["data"]["chunks"][0]["chunk_id"], "ck1");

        let cs = execute_rag_v2_kg_query(
            ws.clone(),
            client.clone(),
            json!({"base_url": base_url, "action": "code_search", "library_name": "14ju-standards", "query": "5099", "limit": 5}),
        )
        .await
        .unwrap();
        assert_eq!(cs["route"], "/api/v1/kg/code/search");
        assert_eq!(cs["data"]["matches"][0]["subject_name"], "DL/T 5099-2026");

        let cc = execute_rag_v2_kg_query(
            ws,
            client,
            json!({"base_url": base_url, "action": "code_class", "library_name": "14ju-standards", "subject_name": "DL/T 5099-2026", "workspace": "prod"}),
        )
        .await
        .unwrap();
        assert_eq!(cc["data"]["workspace"], "prod");
        assert_eq!(state.calls.lock().unwrap().len(), 7);

        server.abort();
    }

    #[tokio::test]
    async fn scan_blueprint_extract_invokes_parser_and_parses_structured_json() {
        let tmp_dir = env::temp_dir().join(format!(
            "qa_scan_bp_test_{}",
            crate::server::agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let fake_pdf = tmp_dir.join("tailrace_blueprint.pdf");
        std::fs::write(&fake_pdf, b"%PDF-1.4\n%%EOF\n").unwrap();

        let mock_script = tmp_dir.join("mock_scan_parser.py");
        std::fs::write(
            &mock_script,
            r#"import argparse, json
p = argparse.ArgumentParser()
p.add_argument("--pdf", required=True)
p.add_argument("--work-dir", required=True)
p.add_argument("--backend", default="auto")
p.add_argument("--pages", nargs="*", default=None)
p.add_argument("--ocr-api-url", default=None)
p.add_argument("--force-ocr", action="store_true")
p.add_argument("--timeout", default="120")
p.add_argument("--stdout-json", action="store_true")
a = p.parse_args()
print(json.dumps({
    "ok": True,
    "pdf_path": a.pdf,
    "backend_requested": a.backend,
    "force_ocr": a.force_ocr,
    "pages_arg": a.pages,
    "ocr_api_url": a.ocr_api_url,
    "processed_pages": [{
        "page": 1,
        "parsed": {
            "drawing_title": "尾水主洞开挖支护图",
            "drawing_no": "202E63-04-06-04R",
            "cavern_dimensions": {"width_m": "11.6", "height_m": "11.6", "area_m2": "108.6"},
            "support_params": [{"section_name": "III类围岩", "bolt_spec": "Φ25 L=4.5m @1.5×1.5m"}],
            "raw_text": "尾水主洞断面 11.6m×11.6m"
        }
    }]
}, ensure_ascii=False))
"#,
        )
        .unwrap();

        let ws = Arc::new(Workspace::new(tmp_dir.clone()).unwrap());
        let res = execute_scan_blueprint_extract(
            ws.clone(),
            json!({
                "pdf_path": "tailrace_blueprint.pdf",
                "pages": "1-2",
                "backend": "ocr",
                "ocr_api_url": "http://10.83.252.2:18071",
                "script_path": mock_script.to_string_lossy()
            }),
        )
        .await
        .unwrap();

        assert_eq!(res["ok"], true);
        assert_eq!(res["backend_requested"], "ocr");
        assert_eq!(res["force_ocr"], false);
        assert_eq!(res["pages_arg"], json!(["1-2"]));
        assert_eq!(res["ocr_api_url"], "http://10.83.252.2:18071");
        assert_eq!(
            res["processed_pages"][0]["parsed"]["drawing_title"],
            "尾水主洞开挖支护图"
        );
        assert_eq!(
            res["processed_pages"][0]["parsed"]["cavern_dimensions"]["width_m"],
            "11.6"
        );

        let forced = execute_scan_blueprint_extract(
            ws,
            json!({
                "pdf_path": "tailrace_blueprint.pdf",
                "force_ocr": true,
                "script_path": mock_script.to_string_lossy()
            }),
        )
        .await
        .unwrap();
        assert_eq!(forced["force_ocr"], true);
    }

    #[tokio::test]
    async fn plan_build_and_deliver_check_stage_verifies_all_13_units() {
        let pkg_dir = Path::new(DEFAULT_PACKAGE_2131_DIR);
        if !pkg_dir.is_dir() {
            return;
        }
        let tmp_ws = env::temp_dir().join(format!(
            "qa_plan_check_{}",
            crate::server::agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&tmp_ws).unwrap();
        let ws = Arc::new(Workspace::new(tmp_ws.clone()).unwrap());
        let res = execute_plan_build_and_deliver(
            ws,
            json!({
                "workspace_dir": tmp_ws.to_string_lossy(),
                "stage": "check",
                "overrides": {"width_m": 11.6, "height_m": 11.6}
            }),
        )
        .await
        .unwrap();

        assert_eq!(res["ok"], true);
        assert_eq!(res["stage"], "check");
        assert_eq!(res["units_checked"], 13);
        assert!(!tmp_ws.join("work/quickagent_overrides.json").exists());
        let chapters = tmp_ws.join("output/chapters");
        std::fs::create_dir_all(&chapters).unwrap();
        for name in ["overview.md", "basis.md", "construction-plan.md"] {
            std::fs::write(chapters.join(name), "current draft").unwrap();
        }
        std::fs::write(tmp_ws.join("work/spec.json"), "{}").unwrap();
        std::fs::write(tmp_ws.join("output/v5-ssot-bundle.json"), r#"{"spec":{}}"#).unwrap();
        std::fs::write(
            tmp_ws.join("output/confirm-card.json"),
            r#"{"schema":"v5.confirm-card.v2","entries":[{"key":"example","required":true}]}"#,
        )
        .unwrap();
        let ws = Arc::new(Workspace::new(tmp_ws.clone()).unwrap());
        let query = json!({"stage":"review","project_scope":{
            "industry":"municipal","risk_level":"high","confirmed_by":"engineer"
        }});
        let initial = execute_plan_build_and_deliver(ws.clone(), query.clone()).await.unwrap();
        assert_eq!(initial["project_scope"]["industry"], "municipal");
        assert_eq!(initial["project_scope"]["risk_level"], "high");
        let edit = json!({"stage":"review","overrides":{
            "revision":initial["review"]["revision"], "reviewer":"test",
            "chapter":2, "quote":"current draft", "comment":"verify source",
            "replacement":"edited draft"
        }});
        execute_plan_build_and_deliver(ws.clone(), edit).await.unwrap();
        let saved = execute_plan_build_and_deliver(ws, query).await.unwrap();
        assert_eq!(saved["review"]["notes"][0]["comment"], "verify source");
        assert_eq!(saved["status"], "awaiting_human_confirmation");
        assert_eq!(std::fs::read_to_string(chapters.join("basis.md")).unwrap(), "edited draft");
    }

    #[test]
    fn rag_v2_lifecycle_passthrough_and_old_server_guard() {
        // 1. Request forwarding (zero sockets)
        let args = json!({
            "as_of_date": "2026-12-12",
            "purpose": "historical_audit",
            "project_id": "proj-14ju-01",
            "domain": "SHIELD_TBM",
            "allow_future_preview": false,
            "historical_authorized": true
        });
        let mut req_payload = serde_json::Map::new();
        apply_lifecycle_request_fields(&args, &mut req_payload);
        assert_eq!(req_payload["as_of_date"], "2026-12-12");
        assert_eq!(req_payload["purpose"], "historical_audit");
        assert_eq!(req_payload["project_id"], "proj-14ju-01");
        assert_eq!(req_payload["domain"], "SHIELD_TBM");
        assert_eq!(req_payload["allow_future_preview"], false);
        assert_eq!(req_payload["historical_authorized"], true);

        // 2. Old server missing lifecycle_capabilities -> fail-closed verification_incomplete + block_auto_signoff
        let mut old_resp = serde_json::Map::new();
        old_resp.insert("text_matches".into(), json!([]));
        apply_lifecycle_response_guard(&mut old_resp);
        assert_eq!(old_resp["verification_incomplete"], true);
        assert_eq!(old_resp["block_auto_signoff"], true);

        // 3. Modern v2 server with capabilities & sufficient evidence -> allows signoff
        let mut v2_resp = serde_json::Map::new();
        v2_resp.insert("evidence_status".into(), json!("sufficient"));
        v2_resp.insert("request_id".into(), json!("req-r2-001"));
        v2_resp.insert("audit_id".into(), json!("aud-r2-001"));
        v2_resp.insert(
            "lifecycle_capabilities".into(),
            json!({"unified_admission": true, "bitemporal_filter": true}),
        );
        apply_lifecycle_response_guard(&mut v2_resp);
        assert_eq!(v2_resp["verification_incomplete"], false);
        assert_eq!(v2_resp["block_auto_signoff"], false);
        assert_eq!(v2_resp["request_id"], "req-r2-001");
        assert_eq!(v2_resp["audit_id"], "aud-r2-001");

        // 4. Modern v2 server with needs_human_review -> blocks auto signoff
        let mut conflict_resp = v2_resp.clone();
        conflict_resp.insert("needs_human_review".into(), json!(true));
        apply_lifecycle_response_guard(&mut conflict_resp);
        assert_eq!(conflict_resp["verification_incomplete"], true);
        assert_eq!(conflict_resp["block_auto_signoff"], true);
    }

    #[tokio::test]
    async fn docx_inspect_reads_accepted_view_and_calls_check_batch() {
        let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured_srv = captured.clone();
        let mock_rag = Router::new().route(
            "/api/v1/standards/check-batch",
            post(move |Json(body): Json<Value>| {
                let captured_srv = captured_srv.clone();
                async move {
                    captured_srv.lock().unwrap().push(body);
                    Json(json!({
                        "ok": true,
                        "extracted_codes": ["AQ2004-2005", "GB50017-2003"],
                        "abolished_alerts": [{"standard_code": "GB 50017-2003"}],
                        "unmatched_codes": ["AQ2004-2005"]
                    }))
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, mock_rag).await;
        });

        let ws_root = env::temp_dir().join(format!(
            "eng14ju_docx_inspect_{}",
            crate::server::agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&ws_root).unwrap();
        let sample_docx = ws_root.join("sample.docx");
        let build_script = r#"
import sys, zipfile
p = sys.argv[1]
doc = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:t>依据 </w:t></w:r>
      <w:del w:id="1" w:author="a"><w:r><w:delText>OLD_STD_9999</w:delText></w:r></w:del>
      <w:ins w:id="2" w:author="a"><w:r><w:t>GB 50017-2003</w:t></w:r></w:ins>
    </w:p>
    <w:tbl><w:tr><w:tc><w:p><w:r><w:t>AQ 2004-2005</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
  </w:body>
</w:document>'''
hdr = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:p><w:r><w:t>Header DL/T 5099-2011</w:t></w:r></w:p>
</w:hdr>'''
with zipfile.ZipFile(p, 'w') as zf:
    zf.writestr('word/document.xml', doc)
    zf.writestr('word/header1.xml', hdr)
"#;
        let py = shield_python_executable();
        let status = std::process::Command::new(&py)
            .args(["-c", build_script, sample_docx.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(status.success());

        let ws = Arc::new(Workspace::new(ws_root.clone()).unwrap());
        let client = reqwest::Client::new();
        let res = execute_docx_inspect(
            ws.clone(),
            client.clone(),
            json!({
                "input_docx": "sample.docx",
                "base_url": format!("http://{addr}"),
                "check_standards": true
            }),
        )
        .await
        .unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(res["standard_ledger_ok"], true);
        assert!(res.get("standard_scan_texts").is_none());
        assert_eq!(res["stats"]["paragraphs"], 1);
        assert_eq!(res["stats"]["tables"], 1);
        assert_eq!(res["stats"]["headers"], 1);
        assert_eq!(res["stats"]["existing_ins"], 1);
        assert_eq!(res["stats"]["existing_del"], 1);
        assert_eq!(res["paragraphs"][0]["text"], "依据 GB 50017-2003");
        assert_eq!(res["standard_ledger"]["extracted_codes"][1], "GB50017-2003");

        let sent = captured.lock().unwrap();
        assert_eq!(sent.len(), 1);
        let texts = sent[0]["texts"].as_array().unwrap();
        assert!(texts.iter().any(|v| v == "依据 GB 50017-2003"));
        assert!(texts.iter().any(|v| v == "AQ 2004-2005"));
        assert!(texts.iter().any(|v| v == "Header DL/T 5099-2011"));
        assert!(!texts.iter().any(|v| v.as_str().unwrap_or("").contains("OLD_STD_9999")));

        // Offline/unreachable rag-go must report standard_ledger_ok=false honestly.
        let offline_res = execute_docx_inspect(
            ws,
            client,
            json!({
                "input_docx": "sample.docx",
                "base_url": "http://127.0.0.1:1",
                "check_standards": true,
                "timeout_secs": 10
            }),
        )
        .await
        .unwrap();
        assert_eq!(offline_res["ok"], true);
        assert_eq!(offline_res["standard_ledger_ok"], false);
        assert!(offline_res["standard_ledger_error"].as_str().is_some_and(|s| !s.is_empty()));

        srv.abort();
        let _ = std::fs::remove_dir_all(&ws_root);
    }

    #[tokio::test]
    async fn docx_track_changes_gates_new_lifecycle_violations_and_forwards_adeu_fields() {
        let mock_rag = Router::new().route(
            "/api/v1/standards/check-batch",
            post(|Json(body): Json<Value>| async move {
                let joined = body["texts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut abolished = vec![];
                let mut upcoming = vec![];
                let mut lifecycle = vec![];
                let mut old_titles = vec![];
                if joined.contains("JGJ 46-2005") {
                    abolished.push(json!({
                        "standard_code": "JGJ 46-2005",
                        "status": "superseded",
                        "replaced_by": ["JGJ/T 46-2024"],
                    }));
                    lifecycle.push(json!({
                        "standard_code": "JGJ 46-2005",
                        "norm_status": "superseded",
                        "match_kind": "exact",
                    }));
                }
                if joined.contains("DL/T 5099-2026") {
                    upcoming.push(json!({
                        "upcoming_standard_code": "DL/T 5099-2026",
                        "effective_date": "2026-12-26",
                        "status": "upcoming",
                    }));
                }
                if joined.contains("DL/T 5099-2011") {
                    upcoming.push(json!({
                        "standard_code": "DL/T 5099-2011",
                        "upcoming_standard_code": "DL/T 5099-2026",
                        "status": "transition_active",
                    }));
                    lifecycle.push(json!({
                        "standard_code": "DL/T 5099-2011",
                        "norm_status": "active",
                        "match_kind": "exact",
                    }));
                }
                if joined.contains("建筑施工场界环境噪声排放标准") {
                    old_titles.push(json!({
                        "standard_code": "GB 12523-2011",
                        "old_title": "建筑施工场界环境噪声排放标准",
                    }));
                }
                Json(json!({
                    "ok": true,
                    "abolished_alerts": abolished,
                    "upcoming_notices": upcoming,
                    "lifecycle_records": lifecycle,
                    "old_title_alerts": old_titles,
                }))
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, mock_rag).await;
        });

        let ws_root = env::temp_dir().join(format!(
            "eng14ju_docx_tc_gate_{}",
            crate::server::agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&ws_root).unwrap();
        let sample_docx = ws_root.join("plan.docx");
        std::fs::write(&sample_docx, b"placeholder").unwrap();

        // Point DOCX_TRACK_CHANGES_SCRIPT at a tiny stub emitter so we test Rust passthrough
        // deterministically without touching docx_track_changes.py or requiring adeu in unit tests.
        let stub_py = ws_root.join("stub_tc.py");
        std::fs::write(
            &stub_py,
            r#"import json, sys
print(json.dumps({
  "applied_count": 1,
  "skipped_count": 0,
  "skipped": [],
  "bytes": 123,
  "xml_del_count": 1,
  "xml_ins_count": 1,
  "xml_comment_count": 1,
  "track_revisions_enabled": True,
  "all_accept_ok": True,
  "all_reject_ok": True,
  "engine": "adeu-4.2.2",
  "warnings": ["para_hint ambiguous"],
  "dropped_comments": [{"story": "header"}],
  "adeu_skipped_details": [{"index": 0, "reason": "header_comment_dropped"}],
  "dup_ids_fixed": 2,
  "comment_collisions_fixed": 1,
  "strict_reject_mismatches": [],
  "verification_ok": False
}))
"#,
        )
        .unwrap();
        unsafe {
            env::set_var("DOCX_TRACK_CHANGES_SCRIPT", &stub_py);
        }
        let ws = Arc::new(Workspace::new(ws_root.clone()).unwrap());
        let client = reqwest::Client::new();
        let base_url = format!("http://{addr}");

        // 1. Newly introducing superseded JGJ 46-2005 with dry_run=false is blocked before invoking Python.
        let err = execute_docx_track_changes(
            ws.clone(),
            client.clone(),
            json!({
                "input_docx": "plan.docx",
                "base_url": base_url,
                "dry_run": false,
                "revisions": [
                    {"old": "DL/T 5099-2011", "new": "DL/T 5099-2011（现行）", "comment": "保留过渡期现行标"},
                    {"old": "按国家标准执行", "new": "按 JGJ 46-2005 执行", "comment": "错误写入废止号"}
                ]
            }),
        )
        .await
        .unwrap_err()
        .to_string();
        let err_json: Value = serde_json::from_str(&err).unwrap();
        assert_eq!(err_json["code"], "STANDARD_LIFECYCLE_VIOLATION");
        assert_eq!(err_json["alerts"][0]["standard_code"], "JGJ 46-2005");
        assert_eq!(err_json["alerts"][0]["revision_index"], 1);

        // 2. Old-title alert and upcoming edition are blocked too.
        let err_up = execute_docx_track_changes(
            ws.clone(),
            client.clone(),
            json!({
                "input_docx": "plan.docx",
                "base_url": base_url,
                "dry_run": false,
                "revisions": [
                    {"old": "依据 DL/T 5099-2011", "new": "依据 DL/T 5099-2026 与《建筑施工场界环境噪声排放标准》", "comment": "提前切新标+旧书名"}
                ]
            }),
        )
        .await
        .unwrap_err()
        .to_string();
        let err_up_json: Value = serde_json::from_str(&err_up).unwrap();
        assert_eq!(err_up_json["code"], "STANDARD_LIFECYCLE_VIOLATION");
        let kinds: BTreeSet<&str> = err_up_json["alerts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["kind"].as_str())
            .collect();
        assert!(kinds.contains("upcoming") && kinds.contains("old_title"), "{err_up_json}");

        // 3. dry_run=true returns lifecycle_blockers AND forwards all adeu diagnostic fields.
        let dry = execute_docx_track_changes(
            ws.clone(),
            client.clone(),
            json!({
                "input_docx": "plan.docx",
                "base_url": base_url,
                "dry_run": true,
                "revisions": [{"old": "按国家标准", "new": "按 JGJ 46-2005", "comment": "precheck"}]
            }),
        )
        .await
        .unwrap();
        assert_eq!(dry["ok"], true);
        assert_eq!(dry["lifecycle_ok"], false);
        assert_eq!(dry["lifecycle_blockers"][0]["standard_code"], "JGJ 46-2005");
        assert_eq!(dry["engine"], "adeu-4.2.2");
        assert_eq!(dry["warnings"], json!(["para_hint ambiguous"]));
        assert_eq!(dry["dropped_comments"], json!([{"story": "header"}]));
        assert_eq!(dry["adeu_skipped_details"][0]["reason"], "header_comment_dropped");
        assert_eq!(dry["dup_ids_fixed"], 2);
        assert_eq!(dry["comment_collisions_fixed"], 1);
        assert_eq!(dry["strict_reject_mismatches"], json!([]));
        assert_eq!(dry["verification_ok"], false);

        // 4. allow_legacy_citation=true permits write with lifecycle_warnings.
        let legacy = execute_docx_track_changes(
            ws.clone(),
            client.clone(),
            json!({
                "input_docx": "plan.docx",
                "base_url": base_url,
                "dry_run": false,
                "allow_legacy_citation": true,
                "revisions": [{"old": "按国家标准", "new": "按 JGJ 46-2005 对照", "comment": "法规对照"}]
            }),
        )
        .await
        .unwrap();
        assert_eq!(legacy["ok"], true);
        assert_eq!(legacy["allow_legacy_citation"], true);
        assert_eq!(legacy["lifecycle_warnings"][0]["standard_code"], "JGJ 46-2005");

        // 5. Transition-active DL/T 5099-2011 passes cleanly (NOT falsely blocked).
        let clean = execute_docx_track_changes(
            ws,
            client,
            json!({
                "input_docx": "plan.docx",
                "base_url": base_url,
                "dry_run": false,
                "revisions": [{"old": "DL/T 5099-2011", "new": "DL/T 5099-2011（现行过渡期）", "comment": "补充说明"}]
            }),
        )
        .await
        .unwrap();
        assert_eq!(clean["ok"], true);
        assert_eq!(clean["lifecycle_ok"], true);
        assert!(clean.get("lifecycle_blockers").is_none());

        unsafe {
            env::remove_var("DOCX_TRACK_CHANGES_SCRIPT");
        }
        srv.abort();
        let _ = std::fs::remove_dir_all(&ws_root);
    }

    #[test]
    fn resolve_input_path_blocks_absolute_and_symlink_escapes() {
        let base = env::temp_dir().join(format!(
            "eng14ju_path_guard_{}",
            crate::server::agent_service::uuid_like()
        ));
        let ws_root = base.join("ws");
        let outside = base.join("outside");
        std::fs::create_dir_all(&ws_root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let secret = outside.join("secret.docx");
        std::fs::write(&secret, b"nope").unwrap();
        let ws = Workspace::new(ws_root.clone()).unwrap();

        assert!(resolve_input_path(&ws, "ok/doc.docx").is_ok());
        assert!(resolve_input_path(&ws, "../outside/secret.docx").is_err());
        assert!(
            resolve_input_path(&ws, secret.to_str().unwrap())
                .unwrap_err()
                .to_string()
                .contains("OUTSIDE_WORKSPACE")
        );
        #[cfg(unix)]
        {
            let link = ws_root.join("escape.docx");
            std::os::unix::fs::symlink(&secret, &link).unwrap();
            assert!(
                resolve_input_path(&ws, "escape.docx")
                    .unwrap_err()
                    .to_string()
                    .contains("OUTSIDE_WORKSPACE")
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn format_rag_error_body_preserves_detail_and_validation_messages() {
        let msg = format_rag_error_body(
            reqwest::StatusCode::BAD_REQUEST,
            r#"{"detail":"doc_id=doc-1 所属逻辑库 红线安全库 不在本次查询范围内"}"#.as_bytes(),
        );
        assert!(msg.contains("400 Bad Request"), "{msg}");
        assert!(msg.contains("红线安全库"), "{msg}");

        let val = format_rag_error_body(
            reqwest::StatusCode::UNPROCESSABLE_ENTITY,
            br#"{"detail":[{"msg":"String should have at least 1 character"}]}"#,
        );
        assert!(val.contains("422"), "{val}");
        assert!(val.contains("at least 1 character"), "{val}");
    }

    #[test]
    fn title_code_mismatch_catches_swapped_edition_and_respects_edition_suffix() {
        let ledger = json!({
            "lifecycle_records": [
                {
                    "standard_code": "DL/T 5099-2011",
                    "standard_name": "水工建筑物地下开挖工程施工技术规范"
                },
                {
                    "standard_code": "DL/T 5099-2026",
                    "standard_name": "水工建筑物地下工程开挖施工技术规范"
                },
                {
                    "standard_code": "GB 50213-2010",
                    "standard_name": "煤矿井巷工程质量验收规范（2022年版）"
                }
            ]
        });
        // 2026 title wrongly pasted onto 2011 code -> blocked.
        let swapped = extract_title_code_mismatches(
            "依据《水工建筑物地下工程开挖施工技术规范》（DL/T 5099-2011）执行",
            &ledger,
        );
        assert_eq!(swapped.len(), 1, "{swapped:?}");
        assert_eq!(swapped[0].1["kind"], "title_code_mismatch");
        assert_eq!(swapped[0].1["standard_code"], "DL/T 5099-2011");

        // Code-then-title form also caught.
        let swapped_rev = extract_title_code_mismatches(
            "DL/T 5099-2011《水工建筑物地下工程开挖施工技术规范》",
            &ledger,
        );
        assert_eq!(swapped_rev.len(), 1, "{swapped_rev:?}");

        // Exact matches (both 2011 and 2026) -> clean.
        assert!(extract_title_code_mismatches(
            "《水工建筑物地下开挖工程施工技术规范》（DL/T 5099-2011）和《水工建筑物地下工程开挖施工技术规范》（DL/T 5099-2026）",
            &ledger,
        )
        .is_empty());

        // Core title without optional （2022年版） suffix -> clean; wrong year -> blocked.
        assert!(extract_title_code_mismatches(
            "《煤矿井巷工程质量验收规范》（GB 50213-2010）",
            &ledger,
        )
        .is_empty());
        let bad_year = extract_title_code_mismatches(
            "《煤矿井巷工程质量验收规范（2025年版）》（GB 50213-2010）",
            &ledger,
        );
        assert_eq!(bad_year.len(), 1, "{bad_year:?}");
    }

    #[tokio::test]
    async fn docx_track_changes_rejects_derived_review_input_unless_allowed() {
        let ws_root = env::temp_dir().join(format!(
            "eng14ju_derived_guard_{}",
            crate::server::agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&ws_root).unwrap();
        std::fs::write(ws_root.join("plan_专家审稿版.docx"), b"stub").unwrap();
        std::fs::write(ws_root.join("plan_修订审稿版.docx"), b"stub").unwrap();
        let ws = Arc::new(Workspace::new(ws_root.clone()).unwrap());
        let client = reqwest::Client::new();

        for bad_name in ["plan_专家审稿版.docx", "plan_修订审稿版.docx"] {
            let err = execute_docx_track_changes(
                ws.clone(),
                client.clone(),
                json!({
                    "input_docx": bad_name,
                    "dry_run": true,
                    "revisions": [{"old": "a", "new": "b", "comment": "c"}]
                }),
            )
            .await
            .unwrap_err()
            .to_string();
            let err_json: Value = serde_json::from_str(&err).unwrap();
            assert_eq!(err_json["code"], "DERIVED_DOCX_INPUT_REJECTED", "{bad_name}: {err_json}");
        }
        let _ = std::fs::remove_dir_all(&ws_root);
    }

    #[tokio::test]
    async fn rag_v2_check_ledger_set_algebra_and_warning_forwarding() {
        let app = Router::new()
            .route(
                "/api/v1/standards/check-batch",
                post(|Json(body): Json<Value>| async move {
                    Json(json!({
                        "ok": true,
                        "eval_day": "2026-12-24",
                        "extracted_codes": body["texts"],
                        "abolished_alerts": [{"standard_code": "GB 50017-2003", "replaced_by": ["GB 50017-2017"]}]
                    }))
                }),
            )
            .route(
                "/api/v1/kg/tools/set-algebra",
                post(|Json(body): Json<Value>| async move {
                    Json(json!({
                        "library_name": body["library_name"],
                        "op": body["op"],
                        "count": 2,
                        "common": [{"n": "低预应力锚杆", "w": 28}],
                        "explicit_codes_unmatched": true,
                        "explicit_codes": ["GB99888-2025"],
                        "abolished_alerts": [{"standard_code": "GB 50017-2003"}]
                    }))
                }),
            )
            .route(
                "/api/v1/kg/tools/find-classes",
                post(|Json(body): Json<Value>| async move {
                    Json(json!({
                        "library_names_echo": body["library_names"],
                        "explicit_codes_unmatched": true,
                        "explicit_codes": ["GB99888-2025"],
                        "count": 0
                    }))
                }),
            )
            .route(
                "/api/v1/kg/code/search",
                get(|axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>| async move {
                    Json(json!({
                        "library_names_echo": q.get("library_names"),
                        "subjects_echo": q.get("subjects"),
                        "count": 0
                    }))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base_url = format!("http://{addr}");
        let ws = Arc::new(Workspace::new(std::env::temp_dir()).unwrap());
        let client = reqwest::Client::new();

        let ledger = execute_rag_v2_search(
            ws.clone(),
            client.clone(),
            json!({"base_url": base_url, "action": "check_ledger", "codes": ["GB 50017-2003"], "as_of_date": "2026-12-24"}),
        )
        .await
        .unwrap();
        assert_eq!(ledger["ok"], true);
        assert_eq!(ledger["action"], "check_ledger");
        assert_eq!(ledger["abolished_alerts"][0]["standard_code"], "GB 50017-2003");
        assert_eq!(ledger["standard_ledger"]["eval_day"], "2026-12-24");

        let sa = execute_rag_v2_kg_query(
            ws.clone(),
            client.clone(),
            json!({"base_url": base_url, "action": "set_algebra", "library_name": "现行规范库", "op": "intersect", "subject_a": "GB 50086—2015", "subject_b": "中空注浆锚杆"}),
        )
        .await
        .unwrap();
        assert_eq!(sa["route"], "/api/v1/kg/tools/set-algebra");
        assert_eq!(sa["explicit_codes_unmatched"], true);
        assert_eq!(sa["explicit_codes"][0], "GB99888-2025");
        assert_eq!(sa["abolished_alerts"][0]["standard_code"], "GB 50017-2003");

        let fc = execute_rag_v2_kg_query(
            ws.clone(),
            client.clone(),
            json!({"base_url": base_url, "action": "find_classes", "library_names": ["现行规范库", "红线安全库"], "query": "GB 99888-2025"}),
        )
        .await
        .unwrap();
        assert_eq!(fc["data"]["library_names_echo"], json!(["现行规范库", "红线安全库"]));
        assert_eq!(fc["explicit_codes_unmatched"], true);

        let cs = execute_rag_v2_kg_query(
            ws,
            client,
            json!({"base_url": base_url, "action": "code_search", "library_names": ["现行规范库", "红线安全库"], "subjects": ["锚杆", "注浆"], "query": "锚杆"}),
        )
        .await
        .unwrap();
        assert_eq!(cs["data"]["library_names_echo"], "现行规范库,红线安全库");
        assert_eq!(cs["data"]["subjects_echo"], "锚杆,注浆");

        server.abort();
    }

    #[test]
    fn unwrap_cad_eval_inspect_handles_v13_envelope_and_errors() {
        let wrapped = json!({
            "ok": true,
            "result": {"active_layout": "Model", "visible_entities": 42},
            "logs": [],
            "stats": {}
        });
        assert_eq!(
            unwrap_cad_eval_inspect_payload(wrapped).unwrap(),
            json!({"active_layout": "Model", "visible_entities": 42})
        );

        let flat = json!({"active_layout": "Model", "visible_entities": 7});
        assert_eq!(
            unwrap_cad_eval_inspect_payload(flat.clone()).unwrap(),
            flat
        );

        let failed = json!({"ok": false, "error": "open failed"});
        let err = unwrap_cad_eval_inspect_payload(failed).unwrap_err().to_string();
        assert!(err.contains("open failed"), "unexpected error: {err}");
    }
}
