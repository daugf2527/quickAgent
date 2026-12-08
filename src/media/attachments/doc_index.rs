//! Fast content-addressed structured document parser & cache for `attachments.read_attachment`.
//!
//! Zero external crate bloat (uses only `flate2` + stdlib already in root `Cargo.toml`):
//! - `.docx`  : Pure-Rust ZIP32 + XML parser (headings via styles/outlineLvl, paragraphs, Markdown tables).
//! - `.xlsx`  : Pure-Rust ZIP32 + XML parser (worksheets, sharedStrings, inlineStr, Markdown tables).
//! - `.md`    : Pure-Rust ATX heading outline + UTF-8 fast path (GB18030 Python fallback only on non-UTF-8).
//! - `.txt`/code: Pure-Rust UTF-8 fast path + line-aligned chunk index.
//! - `.pdf`   : Preserves high-accuracy Chinese extraction (`pdftotext`/`PyMuPDF`), cached per page by sha256,
//!              flagging low-text scanned pages (`needs_vision: true`).
//! - `.pptx`  : Caches structured slide extraction by sha256 for instant `outline`/`search`/`range` slicing.

use anyhow::{Context, Result, bail, ensure};
use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const CACHE_VERSION: u32 = 2;
const MAX_ZIP_PARTS: usize = 8192;
const MAX_ZIP_UNPACKED_BYTES: usize = 64 * 1024 * 1024;
const MAX_MEDIA_EXTRACT_BYTES: usize = 64 * 1024 * 1024;
const MAX_DOC_TEXT_CHARS: usize = 4_000_000;
const MAX_XLSX_CELLS: usize = 120_000;
const MAX_XLSX_ROWS_PER_SHEET: usize = 2_000;
const TEXT_CHUNK_TARGET_CHARS: usize = 4_000;

static INFLIGHT_PREWARMS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DocPictureMeta {
    pub id: String,
    pub media_path: String,
    pub name: String,
    #[serde(default)]
    pub alt: String,
    pub format: String,
    pub section_index: usize,
    #[serde(default)]
    pub section_title: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ExtractedDocPicture {
    pub meta: DocPictureMeta,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ParsedDocument {
    pub version: u32,
    pub format: String,
    pub parser: String,
    pub total_chars: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub sections: Vec<DocSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<DocPictureMeta>,
    pub full_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DocSection {
    pub index: usize,
    pub kind: String,
    pub level: u8,
    pub title: String,
    pub char_offset: usize,
    pub char_len: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

pub(crate) fn file_extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty() && e.len() <= 16 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_default()
}

pub(crate) fn is_pure_rust_fast_ext(ext: &str) -> bool {
    matches!(
        ext,
        "docx"
            | "xlsx"
            | "md"
            | "markdown"
            | "txt"
            | "csv"
            | "json"
            | "xml"
            | "html"
            | "css"
            | "js"
            | "ts"
            | "tsx"
            | "jsx"
            | "py"
            | "rs"
            | "go"
            | "yaml"
            | "yml"
            | "toml"
            | "sql"
            | "svg"
    )
}

pub(crate) fn is_indexable_document(ext: &str, media: &str) -> bool {
    if media.starts_with("image/") {
        return false;
    }
    is_pure_rust_fast_ext(ext) || matches!(ext, "pdf" | "pptx")
}

pub(crate) fn cache_path(root: &Path, attachment_id: &str, ext: &str) -> Result<PathBuf> {
    let hash = attachment_id
        .strip_prefix("sha256:")
        .context("invalid attachment reference")?;
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid attachment reference"
    );
    let safe_ext = if ext.is_empty() { "bin" } else { ext };
    Ok(root
        .join(".codex-workspace-mcp/attachments/cache/v1")
        .join(format!("{hash}.{safe_ext}.json")))
}

pub(crate) fn load_cached(root: &Path, attachment_id: &str, ext: &str) -> Option<ParsedDocument> {
    let cp = cache_path(root, attachment_id, ext).ok()?;
    let bytes = std::fs::read(&cp).ok()?;
    let doc: ParsedDocument = serde_json::from_slice(&bytes).ok()?;
    (doc.version == CACHE_VERSION).then_some(doc)
}

fn save_cached(root: &Path, attachment_id: &str, ext: &str, doc: &ParsedDocument) {
    let Ok(cp) = cache_path(root, attachment_id, ext) else {
        return;
    };
    if let Some(parent) = cp.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(encoded) = serde_json::to_vec(doc) else {
        return;
    };
    let tmp = cp.with_extension(format!(
        "json.tmp.{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    if std::fs::write(&tmp, &encoded).is_ok() {
        if std::fs::rename(&tmp, &cp).is_err() {
            // Windows rename may fail if target already exists from a concurrent writer.
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

/// Fire-and-forget background pre-warm triggered right after attachment upload.
pub(crate) fn spawn_prewarm(root: &Path, attachment_id: &str, name: &str, media: &str) {
    let ext = file_extension(name);
    if !is_indexable_document(&ext, media) {
        return;
    }
    let Ok(cp) = cache_path(root, attachment_id, &ext) else {
        return;
    };
    if cp.is_file() {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let inflight = INFLIGHT_PREWARMS.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = inflight.lock() {
        if !guard.insert(cp.clone()) {
            return;
        }
    }
    let root = root.to_path_buf();
    let id = attachment_id.to_owned();
    let name = name.to_owned();
    handle.spawn_blocking(move || {
        let _ = load_or_parse_attachment(&root, &id, &name);
        if let Some(set) = INFLIGHT_PREWARMS.get()
            && let Ok(mut guard) = set.lock()
        {
            guard.remove(&cp);
        }
    });
}

/// Non-blocking compact structural preview for `model_content`.
/// Reads disk cache if ready, or parses instantly for pure-Rust formats (`.md`/`.txt`/`.docx`/`.xlsx`)
/// without ever spawning slow external Python processes during message admission.
pub(crate) fn try_compact_preview(root: &Path, attachment_id: &str, name: &str) -> Option<Value> {
    let ext = file_extension(name);
    if let Some(doc) = load_cached(root, attachment_id, &ext) {
        return Some(compact_outline_summary(&doc, 12));
    }
    if !is_pure_rust_fast_ext(&ext) {
        return None;
    }
    let blob = super::path(root, attachment_id).ok()?;
    let meta = std::fs::metadata(&blob).ok()?;
    // Avoid blocking model_content on very large files; background pre-warm handles them.
    if meta.len() > 8 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(&blob).ok()?;
    let doc = parse_fast_rust_bytes(&bytes, &ext).ok()??;
    save_cached(root, attachment_id, &ext, &doc);
    Some(compact_outline_summary(&doc, 12))
}

pub(crate) fn compact_outline_summary(doc: &ParsedDocument, limit: usize) -> Value {
    let items: Vec<Value> = doc
        .sections
        .iter()
        .take(limit)
        .map(|s| {
            let mut item = json!({
                "index": s.index,
                "kind": s.kind,
                "title": truncate_chars(&s.title, 72),
                "chars": s.char_len,
            });
            if s.kind == "heading" {
                item["level"] = json!(s.level);
            }
            if let Some(m) = &s.meta {
                item["meta"] = m.clone();
            }
            item
        })
        .collect();
    let mut summary = json!({
        "format": doc.format,
        "total_chars": doc.total_chars,
        "section_count": doc.sections.len(),
        "truncated": doc.sections.len() > limit,
        "sections": items,
    });
    if !doc.pictures.is_empty() {
        summary["picture_count"] = json!(doc.pictures.len());
        summary["picture_ids"] = json!(
            doc.pictures
                .iter()
                .take(12)
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>()
        );
    }
    summary
}

/// Load a parsed document from sha256 cache or parse and cache it now.
pub(crate) fn load_or_parse_attachment(
    root: &Path,
    attachment_id: &str,
    name: &str,
) -> Result<(ParsedDocument, bool)> {
    let ext = file_extension(name);
    if let Some(cached) = load_cached(root, attachment_id, &ext) {
        return Ok((cached, true));
    }
    let blob = super::path(root, attachment_id)?;
    let doc = parse_from_disk(&blob, name, &ext)?;
    save_cached(root, attachment_id, &ext, &doc);
    Ok((doc, false))
}

fn parse_from_disk(blob: &Path, name: &str, ext: &str) -> Result<ParsedDocument> {
    if ext == "pptx" {
        return parse_pptx_via_script(blob);
    }
    if ext == "pdf" {
        return parse_pdf_via_script(blob, name);
    }
    if is_pure_rust_fast_ext(ext) {
        let bytes = std::fs::read(blob).context("failed to read attachment bytes")?;
        if let Some(doc) = parse_fast_rust_bytes(&bytes, ext)? {
            return Ok(doc);
        }
    }
    parse_generic_via_python(blob, name, ext)
}

fn parse_fast_rust_bytes(bytes: &[u8], ext: &str) -> Result<Option<ParsedDocument>> {
    match ext {
        "docx" => Ok(Some(parse_docx(bytes)?)),
        "xlsx" => Ok(Some(parse_xlsx(bytes)?)),
        "md" | "markdown" => match decode_utf8_text(bytes) {
            Some(text) => Ok(Some(build_markdown_doc(text, "rust-markdown", vec![]))),
            None => Ok(None),
        },
        ext if is_pure_rust_fast_ext(ext) => match decode_utf8_text(bytes) {
            Some(text) => Ok(Some(build_plain_text_doc(text, ext, "rust-text", vec![]))),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

fn decode_utf8_text(bytes: &[u8]) -> Option<String> {
    let sliced = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let s = std::str::from_utf8(sliced).ok()?;
    Some(s.replace("\r\n", "\n").replace('\r', "\n"))
}

fn parse_pdf_via_script(blob: &Path, name: &str) -> Result<ParsedDocument> {
    let output = super::python_command()
        .arg("-c")
        .arg(include_str!("read_document.py"))
        .arg(blob)
        .arg(name)
        .output()?;
    ensure!(
        output.status.success(),
        "附件解析失败：{}",
        String::from_utf8_lossy(&output.stderr)
            .chars()
            .take(400)
            .collect::<String>()
    );
    ensure!(output.stdout.len() <= 16 * 1024 * 1024, "附件提取文本过大");
    let extracted: Value = serde_json::from_slice(&output.stdout)?;
    let raw_text = extracted["text"]
        .as_str()
        .context("missing extracted text")?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let warnings = extract_warnings(&extracted);
    Ok(build_pdf_doc(&raw_text, warnings))
}

fn parse_pptx_via_script(blob: &Path) -> Result<ParsedDocument> {
    let extracted = super::run_pptx_script(&blob.to_path_buf(), "text", None)?;
    let raw_text = extracted["text"]
        .as_str()
        .context("missing extracted text")?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let warnings = extract_warnings(&extracted);
    Ok(build_pptx_doc(&raw_text, warnings))
}

fn parse_generic_via_python(blob: &Path, name: &str, ext: &str) -> Result<ParsedDocument> {
    let output = super::python_command()
        .arg("-c")
        .arg(include_str!("read_document.py"))
        .arg(blob)
        .arg(name)
        .output()?;
    ensure!(
        output.status.success(),
        "附件解析失败：{}",
        String::from_utf8_lossy(&output.stderr)
            .chars()
            .take(400)
            .collect::<String>()
    );
    ensure!(output.stdout.len() <= 16 * 1024 * 1024, "附件提取文本过大");
    let extracted: Value = serde_json::from_slice(&output.stdout)?;
    let raw_text = extracted["text"]
        .as_str()
        .context("missing extracted text")?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let warnings = extract_warnings(&extracted);
    if matches!(ext, "md" | "markdown") {
        Ok(build_markdown_doc(raw_text, "python-gb18030-markdown", warnings))
    } else {
        Ok(build_plain_text_doc(raw_text, ext, "python-text", warnings))
    }
}

fn extract_warnings(extracted: &Value) -> Vec<String> {
    extracted["warnings"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

// =========================================================================
// Structured Query / Mode Execution (outline | search | read + range/offset)
// =========================================================================

pub(crate) fn query_document(
    doc: &ParsedDocument,
    cached: bool,
    args: &Value,
    reference: Value,
    remote: Option<String>,
) -> Result<Value> {
    let mode = args["mode"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("read")
        .to_ascii_lowercase();

    match mode.as_str() {
        "outline" => {
            let outline: Vec<Value> = doc
                .sections
                .iter()
                .map(|s| {
                    let mut obj = json!({
                        "index": s.index,
                        "kind": s.kind,
                        "title": s.title,
                        "char_offset": s.char_offset,
                        "char_len": s.char_len,
                    });
                    if s.kind == "heading" {
                        obj["level"] = json!(s.level);
                    }
                    if let Some(m) = &s.meta {
                        obj["meta"] = m.clone();
                    }
                    obj
                })
                .collect();
            let mut out = json!({
                "attachment": reference,
                "remote_path": remote,
                "mode": "outline",
                "format": doc.format,
                "parser": doc.parser,
                "cached": cached,
                "total_chars": doc.total_chars,
                "section_count": doc.sections.len(),
                "outline": outline,
                "warnings": doc.warnings,
                "next": "Call read_attachment({ attachment_id, range: \"1-3\" }) to read specific sections/pages/slides/sheets, or read_attachment({ attachment_id, mode: \"search\", query: \"keyword\" }) to locate relevant parts.",
            });
            if !doc.pictures.is_empty() {
                out["picture_count"] = json!(doc.pictures.len());
                out["pictures"] = json!(
                    doc.pictures
                        .iter()
                        .map(|pic| json!({
                            "id": pic.id,
                            "name": pic.name,
                            "alt": pic.alt,
                            "format": pic.format,
                            "section_index": pic.section_index,
                            "section_title": pic.section_title,
                        }))
                        .collect::<Vec<_>>()
                );
            }
            if doc.format == "pptx" {
                out["source_kind"] = json!("converted_from_pptx");
            }
            Ok(out)
        }
        "search" => {
            let query = args["query"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("mode='search' requires a non-empty `query` string")?;
            let max_hits = args["max_hits"].as_u64().unwrap_or(10).clamp(1, 30) as usize;
            let hits = search_sections(doc, query, max_hits);
            let mut out = json!({
                "attachment": reference,
                "remote_path": remote,
                "mode": "search",
                "query": query,
                "format": doc.format,
                "parser": doc.parser,
                "cached": cached,
                "total_chars": doc.total_chars,
                "section_count": doc.sections.len(),
                "hit_count": hits.len(),
                "hits": hits,
                "warnings": doc.warnings,
            });
            if !doc.pictures.is_empty() {
                out["picture_count"] = json!(doc.pictures.len());
                out["pictures"] = json!(
                    doc.pictures
                        .iter()
                        .map(|pic| json!({
                            "id": pic.id,
                            "name": pic.name,
                            "alt": pic.alt,
                            "format": pic.format,
                            "section_index": pic.section_index,
                            "section_title": pic.section_title,
                        }))
                        .collect::<Vec<_>>()
                );
            }
            if doc.format == "pptx" {
                out["source_kind"] = json!("converted_from_pptx");
            }
            Ok(out)
        }
        "read" => {
            let max_chars = args["max_chars"].as_u64().unwrap_or(24_000).min(48_000) as usize;
            if let Some(range_str) = args["range"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                let selected_indices = parse_section_range(range_str, doc.sections.len())?;
                let mut combined = String::new();
                let mut included = Vec::new();
                let chars: Vec<char> = doc.full_text.chars().collect();
                for idx in selected_indices {
                    if let Some(sec) = doc.sections.iter().find(|s| s.index == idx) {
                        let start = sec.char_offset.min(chars.len());
                        let end = (sec.char_offset + sec.char_len).min(chars.len());
                        let slice: String = chars[start..end].iter().collect();
                        if !combined.is_empty() {
                            combined.push_str("\n\n");
                        }
                        combined.push_str(slice.trim_end());
                        included.push(json!({
                            "index": sec.index,
                            "kind": sec.kind,
                            "title": sec.title,
                            "char_len": sec.char_len,
                        }));
                    }
                }
                let offset = args["char_offset"].as_u64().unwrap_or(0) as usize;
                let total_range_chars = combined.chars().count();
                let content: String = combined.chars().skip(offset).take(max_chars).collect();
                let end = offset + content.chars().count();
                let mut out = json!({
                    "attachment": reference,
                    "remote_path": remote,
                    "mode": "read",
                    "range": range_str,
                    "format": doc.format,
                    "parser": doc.parser,
                    "cached": cached,
                    "sections": included,
                    "content": content,
                    "char_offset": offset,
                    "total_chars": total_range_chars,
                    "document_total_chars": doc.total_chars,
                    "section_count": doc.sections.len(),
                    "next_char_offset": if end < total_range_chars { Some(end) } else { None },
                    "warnings": doc.warnings,
                });
                if doc.format == "pptx" {
                    out["source_kind"] = json!("converted_from_pptx");
                    out["notice"] = json!("以下内容及样式摘要由用户上传的 PPTX 转化提取；传 page_index（从 1 开始）可将该页渲染为整页截图以供 vision.analyze_images 查看原页面视觉样式。");
                }
                return Ok(out);
            }

            let offset = args["char_offset"].as_u64().unwrap_or(0) as usize;
            let count = doc.total_chars;
            let content: String = doc.full_text.chars().skip(offset).take(max_chars).collect();
            let end = offset + content.chars().count();
            let mut out = json!({
                "attachment": reference,
                "remote_path": remote,
                "format": doc.format,
                "parser": doc.parser,
                "cached": cached,
                "content": content,
                "char_offset": offset,
                "total_chars": count,
                "section_count": doc.sections.len(),
                "next_char_offset": if end < count { Some(end) } else { None },
                "warnings": doc.warnings,
            });
            // When returning the first chunk of a large document, include a compact outline
            // right away so the AI can jump via `range` or `mode: "search"` instead of linear paging.
            if offset == 0 && end < count && doc.sections.len() > 1 {
                out["outline_preview"] = compact_outline_summary(doc, 24);
            }
            if !doc.pictures.is_empty() {
                out["picture_count"] = json!(doc.pictures.len());
                out["pictures"] = json!(
                    doc.pictures
                        .iter()
                        .take(24)
                        .map(|pic| json!({
                            "id": pic.id,
                            "name": pic.name,
                            "alt": pic.alt,
                            "format": pic.format,
                            "section_index": pic.section_index,
                            "section_title": pic.section_title,
                        }))
                        .collect::<Vec<_>>()
                );
            }
            if doc.format == "pptx" {
                out["source_kind"] = json!("converted_from_pptx");
                out["notice"] = json!("以下内容及样式摘要由用户上传的 PPTX 转化提取；传 page_index（从 1 开始）可将该页渲染为整页截图以供 vision.analyze_images 查看原页面视觉样式。");
            }
            Ok(out)
        }
        "pictures" => {
            if doc.format == "docx" {
                bail!("DOCX has no extractable embedded pictures or picture lookup requires file storage");
            }
            if doc.format == "pptx" {
                bail!("PPTX 图片提取需要传入 slide（从 1 开始的页码）或 picture（图片编号，如 \"s1p1\"）");
            }
            bail!(
                "embedded picture extraction is only supported for .docx and .pptx attachments (format `{}` has no extractable embedded pictures)",
                doc.format
            );
        }
        other => bail!("unsupported mode `{other}`; expected \"read\", \"outline\", \"search\", or \"pictures\""),
    }
}

pub(crate) fn parse_section_range(spec: &str, max_index: usize) -> Result<Vec<usize>> {
    ensure!(max_index > 0, "document has no indexed sections");
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw_part in spec.split([',', '，', ';']) {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-').or_else(|| part.split_once('~')) {
            let start: usize = a
                .trim()
                .parse()
                .with_context(|| format!("invalid range start in `{spec}`"))?;
            let end: usize = b
                .trim()
                .parse()
                .with_context(|| format!("invalid range end in `{spec}`"))?;
            ensure!(start >= 1 && end >= start, "invalid range `{part}`");
            let clamped_end = end.min(max_index);
            for i in start..=clamped_end {
                if seen.insert(i) {
                    out.push(i);
                }
            }
        } else {
            let idx: usize = part
                .parse()
                .with_context(|| format!("invalid section index `{part}` in `{spec}`"))?;
            ensure!(idx >= 1, "section index must be >= 1");
            if idx <= max_index && seen.insert(idx) {
                out.push(idx);
            }
        }
    }
    ensure!(
        !out.is_empty(),
        "range `{spec}` did not match any section (valid: 1..={max_index})"
    );
    Ok(out)
}

fn search_sections(doc: &ParsedDocument, query: &str, max_hits: usize) -> Vec<Value> {
    let q_lower = query.to_ascii_lowercase();
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = doc.full_text.chars().collect();
    let mut scored: Vec<(usize, usize, Value)> = Vec::new();

    for sec in &doc.sections {
        let start = sec.char_offset.min(chars.len());
        let end = (sec.char_offset + sec.char_len).min(chars.len());
        let body: String = chars[start..end].iter().collect();
        let body_lower = body.to_ascii_lowercase();
        let title_lower = sec.title.to_ascii_lowercase();

        let exact_count = body_lower.matches(&q_lower).count()
            + title_lower.matches(&q_lower).count() * 3;
        let mut term_hits = 0usize;
        let mut matched_terms = 0usize;
        let mut first_pos: Option<usize> = body_lower.find(&q_lower);
        for t in &terms {
            let cnt = body_lower.matches(t.as_str()).count()
                + title_lower.matches(t.as_str()).count() * 2;
            if cnt > 0 {
                matched_terms += 1;
                term_hits += cnt;
                if first_pos.is_none() {
                    first_pos = body_lower.find(t.as_str());
                }
            }
        }
        let score = exact_count * 10 + matched_terms * 5 + term_hits;
        if score == 0 {
            continue;
        }
        let snippet = build_snippet(&body, first_pos.unwrap_or(0), 180);
        let mut hit = json!({
            "index": sec.index,
            "kind": sec.kind,
            "title": sec.title,
            "matches": exact_count.max(term_hits),
            "snippet": snippet,
            "char_offset": sec.char_offset,
            "char_len": sec.char_len,
        });
        if let Some(m) = &sec.meta {
            hit["meta"] = m.clone();
        }
        scored.push((score, sec.index, hit));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(max_hits).map(|(_, _, v)| v).collect()
}

fn build_snippet(body: &str, byte_pos: usize, radius_chars: usize) -> String {
    let clamped_byte = body.floor_char_boundary(byte_pos.min(body.len()));
    let prefix_chars = body[..clamped_byte].chars().count();
    let all_chars: Vec<char> = body.chars().collect();
    let start = prefix_chars.saturating_sub(radius_chars / 2);
    let end = (start + radius_chars).min(all_chars.len());
    let mut s: String = all_chars[start..end].iter().collect();
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 {
        s.insert_str(0, "…");
    }
    if end < all_chars.len() {
        s.push('…');
    }
    s
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut chars = s.chars();
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

// =========================================================================
// Pure-Rust Document Builders (Markdown / Text / PDF / PPTX)
// =========================================================================

fn build_markdown_doc(text: String, parser: &str, warnings: Vec<String>) -> ParsedDocument {
    let mut sections = Vec::new();
    let mut in_fence = false;
    let mut fence_marker = "";
    let mut current_start: Option<usize> = None;
    let mut current_title = String::new();
    let mut current_level: u8 = 1;
    let mut char_pos = 0usize;

    let push_sec = |sections: &mut Vec<DocSection>,
                        start: usize,
                        end: usize,
                        level: u8,
                        title: String| {
        if end > start {
            let index = sections.len() + 1;
            sections.push(DocSection {
                index,
                kind: "heading".into(),
                level,
                title,
                char_offset: start,
                char_len: end - start,
                meta: None,
            });
        }
    };

    for line in text.split_inclusive('\n') {
        let line_chars = line.chars().count();
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = if trimmed.starts_with("```") { "```" } else { "~~~" };
            if !in_fence {
                in_fence = true;
                fence_marker = marker;
            } else if marker == fence_marker {
                in_fence = false;
            }
        } else if !in_fence && let Some((level, title)) = parse_atx_heading(trimmed) {
            if let Some(prev_start) = current_start {
                push_sec(
                    &mut sections,
                    prev_start,
                    char_pos,
                    current_level,
                    std::mem::take(&mut current_title),
                );
            } else if char_pos > 0 {
                push_sec(&mut sections, 0, char_pos, 1, "导言".into());
            }
            current_start = Some(char_pos);
            current_level = level;
            current_title = title.to_owned();
        }
        char_pos += line_chars;
    }

    if let Some(prev_start) = current_start {
        push_sec(
            &mut sections,
            prev_start,
            char_pos,
            current_level,
            current_title,
        );
    }

    if sections.is_empty() {
        return build_plain_text_doc(text, "markdown", parser, warnings);
    }

    ParsedDocument {
        version: CACHE_VERSION,
        format: "markdown".into(),
        parser: parser.into(),
        total_chars: char_pos,
        warnings,
        sections,
        pictures: Vec::new(),
        full_text: text,
    }
}

fn parse_atx_heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = line[hashes..].strip_prefix(' ')?.trim();
    let clean = rest.trim_end_matches('#').trim();
    (!clean.is_empty()).then_some((hashes as u8, clean))
}

fn build_plain_text_doc(
    text: String,
    format: &str,
    parser: &str,
    warnings: Vec<String>,
) -> ParsedDocument {
    let mut sections = Vec::new();
    let mut char_pos = 0usize;
    let mut chunk_start = 0usize;
    let mut chunk_start_line = 1usize;
    let mut line_no = 0usize;

    for line in text.split_inclusive('\n') {
        line_no += 1;
        char_pos += line.chars().count();
        if char_pos - chunk_start >= TEXT_CHUNK_TARGET_CHARS {
            let index = sections.len() + 1;
            sections.push(DocSection {
                index,
                kind: "chunk".into(),
                level: 1,
                title: format!("第 {index} 段（L{chunk_start_line}-L{line_no}）"),
                char_offset: chunk_start,
                char_len: char_pos - chunk_start,
                meta: Some(json!({ "start_line": chunk_start_line, "end_line": line_no })),
            });
            chunk_start = char_pos;
            chunk_start_line = line_no + 1;
        }
    }
    if char_pos > chunk_start || sections.is_empty() {
        let index = sections.len() + 1;
        let end_line = line_no.max(chunk_start_line);
        sections.push(DocSection {
            index,
            kind: "chunk".into(),
            level: 1,
            title: format!("第 {index} 段（L{chunk_start_line}-L{end_line}）"),
            char_offset: chunk_start,
            char_len: char_pos.saturating_sub(chunk_start),
            meta: Some(json!({ "start_line": chunk_start_line, "end_line": end_line })),
        });
    }
    ParsedDocument {
        version: CACHE_VERSION,
        format: if format.is_empty() { "text".into() } else { format.into() },
        parser: parser.into(),
        total_chars: char_pos,
        warnings,
        sections,
        pictures: Vec::new(),
        full_text: text,
    }
}

fn build_pdf_doc(raw_text: &str, mut warnings: Vec<String>) -> ParsedDocument {
    let mut full_text = String::new();
    let mut sections = Vec::new();
    let mut char_pos = 0usize;
    let mut low_text_pages = 0usize;

    let raw_pages: Vec<&str> = raw_text.split('\x0c').collect();
    // pdftotext often appends a trailing empty segment after the final form feed.
    let page_count = if raw_pages.len() > 1 && raw_pages.last().is_some_and(|p| p.trim().is_empty())
    {
        raw_pages.len() - 1
    } else {
        raw_pages.len()
    };

    for (idx, page_raw) in raw_pages.into_iter().take(page_count).enumerate() {
        let page_num = idx + 1;
        let trimmed = page_raw.trim();
        let needs_vision = trimmed.chars().count() < 30;
        if needs_vision {
            low_text_pages += 1;
        }
        let first_line = trimmed
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| truncate_chars(l, 48))
            .unwrap_or_else(|| "（扫描页/低文字页）".into());
        let block = if trimmed.is_empty() {
            format!("=== 第 {page_num} 页 ===\n（本页无提取文字，建议传 page_index: {page_num} 渲染截图做视觉分析）\n")
        } else {
            format!("=== 第 {page_num} 页 ===\n{trimmed}\n")
        };
        let block_chars = block.chars().count();
        sections.push(DocSection {
            index: page_num,
            kind: "page".into(),
            level: 1,
            title: format!("第 {page_num} 页 · {first_line}"),
            char_offset: char_pos,
            char_len: block_chars,
            meta: Some(json!({ "page": page_num, "needs_vision": needs_vision })),
        });
        full_text.push_str(&block);
        full_text.push('\n');
        char_pos += block_chars + 1;
    }

    if low_text_pages > 0 {
        warnings.push(format!(
            "检测到 {low_text_pages}/{page_count} 页文字较少（可能为扫描件或整页图表），可传 page_index 渲染为图片给 vision.analyze_images 查看。"
        ));
    }

    ParsedDocument {
        version: CACHE_VERSION,
        format: "pdf".into(),
        parser: "python-pdf-cached".into(),
        total_chars: full_text.chars().count(),
        warnings,
        sections,
        pictures: Vec::new(),
        full_text,
    }
}

fn build_pptx_doc(raw_text: &str, warnings: Vec<String>) -> ParsedDocument {
    let mut sections = Vec::new();
    let mut char_pos = 0usize;
    let mut slide_start: Option<usize> = None;
    let mut slide_num: usize = 0;
    let mut slide_title = String::new();
    let mut waiting_title_line = false;

    for line in raw_text.split_inclusive('\n') {
        let line_chars = line.chars().count();
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("## 第 ")
            && let Some((num_str, _)) = rest.split_once(" 页")
            && let Ok(parsed_no) = num_str.trim().parse::<usize>()
        {
            if let Some(prev_start) = slide_start {
                sections.push(DocSection {
                    index: if slide_num > 0 { slide_num } else { sections.len() + 1 },
                    kind: "slide".into(),
                    level: 1,
                    title: slide_title.clone(),
                    char_offset: prev_start,
                    char_len: char_pos - prev_start,
                    meta: Some(json!({ "slide": slide_num })),
                });
            }
            slide_start = Some(char_pos);
            slide_num = parsed_no;
            slide_title = trimmed.trim_start_matches('#').trim().to_owned();
            waiting_title_line = true;
        } else if waiting_title_line
            && !trimmed.is_empty()
            && !trimmed.starts_with('[')
            && !trimmed.starts_with('（')
        {
            let clean = trimmed
                .trim_start_matches(['-', '*', '•', ' '])
                .trim();
            if !clean.is_empty() {
                slide_title = format!("第 {slide_num} 页 · {}", truncate_chars(clean, 50));
                waiting_title_line = false;
            }
        }
        char_pos += line_chars;
    }

    if let Some(prev_start) = slide_start {
        sections.push(DocSection {
            index: if slide_num > 0 { slide_num } else { sections.len() + 1 },
            kind: "slide".into(),
            level: 1,
            title: slide_title,
            char_offset: prev_start,
            char_len: char_pos - prev_start,
            meta: Some(json!({ "slide": slide_num })),
        });
    }

    if sections.is_empty() {
        return build_plain_text_doc(raw_text.to_owned(), "pptx", "python-pptx-cached", warnings);
    }

    ParsedDocument {
        version: CACHE_VERSION,
        format: "pptx".into(),
        parser: "python-pptx-cached".into(),
        total_chars: char_pos,
        warnings,
        sections,
        pictures: Vec::new(),
        full_text: raw_text.to_owned(),
    }
}

// =========================================================================
// Bounded Pure-Rust ZIP32 Reader (zero extra crates, uses flate2 only)
// =========================================================================

fn u16_le(bytes: &[u8], i: usize) -> Result<usize> {
    let slice = bytes.get(i..i + 2).context("truncated ZIP header")?;
    Ok(u16::from_le_bytes(slice.try_into()?) as usize)
}

fn u32_le(bytes: &[u8], i: usize) -> Result<usize> {
    let slice = bytes.get(i..i + 4).context("truncated ZIP header")?;
    Ok(u32::from_le_bytes(slice.try_into()?) as usize)
}

pub(crate) fn read_zip_parts(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    let search_start = bytes.len().saturating_sub(65_557);
    let search_end = bytes.len().saturating_sub(21);
    let eocd = (search_start..search_end)
        .rev()
        .find(|&i| {
            bytes.get(i..i + 4) == Some(b"PK\x05\x06")
                && u16_le(bytes, i + 20).is_ok_and(|comment_len| i + 22 + comment_len == bytes.len())
        })
        .context("ZIP end-of-central-directory record not found")?;

    let count = u16_le(bytes, eocd + 10)?;
    let cd_size = u32_le(bytes, eocd + 12)?;
    let mut cd_pos = u32_le(bytes, eocd + 16)?;
    ensure!(
        count <= MAX_ZIP_PARTS && cd_pos.saturating_add(cd_size) <= eocd,
        "ZIP central directory out of bounds"
    );

    let mut parts = BTreeMap::new();
    let mut total_unpacked = 0usize;

    for _ in 0..count {
        ensure!(
            bytes.get(cd_pos..cd_pos + 4) == Some(b"PK\x01\x02"),
            "invalid ZIP central directory entry"
        );
        let method = u16_le(bytes, cd_pos + 10)?;
        let comp_size = u32_le(bytes, cd_pos + 20)?;
        let uncomp_size = u32_le(bytes, cd_pos + 24)?;
        let name_len = u16_le(bytes, cd_pos + 28)?;
        let extra_len = u16_le(bytes, cd_pos + 30)?;
        let comment_len = u16_le(bytes, cd_pos + 32)?;
        let local_off = u32_le(bytes, cd_pos + 42)?;

        let name_bytes = bytes
            .get(cd_pos + 46..cd_pos + 46 + name_len)
            .context("truncated ZIP entry name")?;
        let name = String::from_utf8_lossy(name_bytes)
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned();
        cd_pos += 46 + name_len + extra_len + comment_len;

        if name.is_empty() || name.ends_with('/') {
            continue;
        }
        // Skip heavy binary media payloads during XML text indexing while keeping names listed.
        let is_xml_or_rels = name.ends_with(".xml") || name.ends_with(".rels");
        if !is_xml_or_rels {
            parts.insert(name, Vec::new());
            continue;
        }

        ensure!(
            bytes.get(local_off..local_off + 4) == Some(b"PK\x03\x04"),
            "invalid ZIP local file header"
        );
        let local_name_len = u16_le(bytes, local_off + 26)?;
        let local_extra_len = u16_le(bytes, local_off + 28)?;
        let data_start = local_off + 30 + local_name_len + local_extra_len;
        let comp = bytes
            .get(data_start..data_start.saturating_add(comp_size))
            .context("truncated ZIP entry payload")?;

        ensure!(
            total_unpacked.saturating_add(uncomp_size) <= MAX_ZIP_UNPACKED_BYTES,
            "ZIP unpacked size exceeds safety limit"
        );
        let unpacked = match method {
            0 => comp.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(comp).take((MAX_ZIP_UNPACKED_BYTES - total_unpacked + 1) as u64);
                let mut buf = Vec::with_capacity(uncomp_size.min(1024 * 1024));
                dec.read_to_end(&mut buf)?;
                ensure!(
                    total_unpacked.saturating_add(buf.len()) <= MAX_ZIP_UNPACKED_BYTES,
                    "ZIP unpacked stream exceeds safety limit"
                );
                buf
            }
            other => bail!("unsupported ZIP compression method {other}"),
        };
        total_unpacked += unpacked.len();
        parts.insert(name, unpacked);
    }

    Ok(parts)
}

/// Decompress ONLY the requested binary entries (e.g. `word/media/image1.png`) from a ZIP32 archive.
pub(crate) fn read_zip_selected_entries(
    bytes: &[u8],
    targets: &HashSet<&str>,
) -> Result<HashMap<String, Vec<u8>>> {
    if targets.is_empty() {
        return Ok(HashMap::new());
    }
    let search_start = bytes.len().saturating_sub(65_557);
    let search_end = bytes.len().saturating_sub(21);
    let eocd = (search_start..search_end)
        .rev()
        .find(|&i| {
            bytes.get(i..i + 4) == Some(b"PK\x05\x06")
                && u16_le(bytes, i + 20).is_ok_and(|comment_len| i + 22 + comment_len == bytes.len())
        })
        .context("ZIP end-of-central-directory record not found")?;

    let count = u16_le(bytes, eocd + 10)?;
    let cd_size = u32_le(bytes, eocd + 12)?;
    let mut cd_pos = u32_le(bytes, eocd + 16)?;
    ensure!(
        count <= MAX_ZIP_PARTS && cd_pos.saturating_add(cd_size) <= eocd,
        "ZIP central directory out of bounds"
    );

    let mut out = HashMap::new();
    let mut total_unpacked = 0usize;

    for _ in 0..count {
        ensure!(
            bytes.get(cd_pos..cd_pos + 4) == Some(b"PK\x01\x02"),
            "invalid ZIP central directory entry"
        );
        let method = u16_le(bytes, cd_pos + 10)?;
        let comp_size = u32_le(bytes, cd_pos + 20)?;
        let uncomp_size = u32_le(bytes, cd_pos + 24)?;
        let name_len = u16_le(bytes, cd_pos + 28)?;
        let extra_len = u16_le(bytes, cd_pos + 30)?;
        let comment_len = u16_le(bytes, cd_pos + 32)?;
        let local_off = u32_le(bytes, cd_pos + 42)?;

        let name_bytes = bytes
            .get(cd_pos + 46..cd_pos + 46 + name_len)
            .context("truncated ZIP entry name")?;
        let name = String::from_utf8_lossy(name_bytes)
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned();
        cd_pos += 46 + name_len + extra_len + comment_len;

        if !targets.contains(name.as_str()) {
            continue;
        }
        ensure!(
            bytes.get(local_off..local_off + 4) == Some(b"PK\x03\x04"),
            "invalid ZIP local file header"
        );
        let local_name_len = u16_le(bytes, local_off + 26)?;
        let local_extra_len = u16_le(bytes, local_off + 28)?;
        let data_start = local_off + 30 + local_name_len + local_extra_len;
        let comp = bytes
            .get(data_start..data_start.saturating_add(comp_size))
            .context("truncated ZIP entry payload")?;

        ensure!(
            total_unpacked.saturating_add(uncomp_size) <= MAX_MEDIA_EXTRACT_BYTES,
            "extracted media total exceeds safety limit"
        );
        let unpacked = match method {
            0 => comp.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(comp)
                    .take((MAX_MEDIA_EXTRACT_BYTES - total_unpacked + 1) as u64);
                let mut buf = Vec::with_capacity(uncomp_size.min(4 * 1024 * 1024));
                dec.read_to_end(&mut buf)?;
                ensure!(
                    total_unpacked.saturating_add(buf.len()) <= MAX_MEDIA_EXTRACT_BYTES,
                    "extracted media stream exceeds safety limit"
                );
                buf
            }
            other => bail!("unsupported ZIP compression method {other}"),
        };
        total_unpacked += unpacked.len();
        out.insert(name, unpacked);
    }

    Ok(out)
}

// =========================================================================
// Minimal Streaming XML Tokenizer & Entity Unescaper
// =========================================================================

#[derive(Debug, Clone)]
enum XmlToken<'a> {
    Start {
        name: &'a str,
        attrs_raw: &'a str,
        empty: bool,
    },
    End(&'a str),
    Text(&'a str),
}

fn tokenize_xml(src: &str) -> Vec<XmlToken<'_>> {
    let mut tokens = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if src[i..].starts_with("<!--") {
                if let Some(end) = src[i + 4..].find("-->") {
                    i = i + 4 + end + 3;
                } else {
                    break;
                }
                continue;
            }
            if src[i..].starts_with("<![CDATA[") {
                if let Some(end) = src[i + 9..].find("]]>") {
                    tokens.push(XmlToken::Text(&src[i + 9..i + 9 + end]));
                    i = i + 9 + end + 3;
                } else {
                    break;
                }
                continue;
            }
            if src[i..].starts_with("<?") {
                if let Some(end) = src[i + 2..].find("?>") {
                    i = i + 2 + end + 2;
                } else {
                    break;
                }
                continue;
            }
            if src[i..].starts_with("<!") {
                if let Some(end) = src[i + 2..].find('>') {
                    i = i + 2 + end + 1;
                } else {
                    break;
                }
                continue;
            }
            // Scan to closing `>` respecting quoted attribute values.
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            while j < bytes.len() {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
            let inner = src[i + 1..j].trim();
            i = j + 1;
            if let Some(end_name) = inner.strip_prefix('/') {
                let tag = end_name.split_whitespace().next().unwrap_or("");
                tokens.push(XmlToken::End(xml_local_name(tag)));
            } else {
                let empty = inner.ends_with('/');
                let body = if empty {
                    inner[..inner.len() - 1].trim_end()
                } else {
                    inner
                };
                let split_at = body
                    .find(|c: char| c.is_ascii_whitespace())
                    .unwrap_or(body.len());
                let name = xml_local_name(&body[..split_at]);
                let attrs_raw = body[split_at..].trim();
                tokens.push(XmlToken::Start {
                    name,
                    attrs_raw,
                    empty,
                });
            }
        } else {
            let next_lt = src[i..].find('<').map(|off| i + off).unwrap_or(bytes.len());
            tokens.push(XmlToken::Text(&src[i..next_lt]));
            i = next_lt;
        }
    }
    tokens
}

fn xml_local_name(name: &str) -> &str {
    name.rsplit_once(':').map(|(_, local)| local).unwrap_or(name)
}

fn xml_attr<'a>(attrs_raw: &'a str, target_local: &str) -> Option<String> {
    let bytes = attrs_raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name = &attrs_raw[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            break;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            break;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let val = &attrs_raw[val_start..i];
        if i < bytes.len() {
            i += 1;
        }
        if xml_local_name(name) == target_local {
            return Some(unescape_xml(val));
        }
    }
    None
}

fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if let Some(rel_amp) = s[i..].find('&') {
            out.push_str(&s[i..i + rel_amp]);
            let amp_start = i + rel_amp;
            if let Some(rel_semi) = s[amp_start + 1..].find(';')
                && rel_semi <= 12
            {
                let ent = &s[amp_start + 1..amp_start + 1 + rel_semi];
                let decoded = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                    }
                    _ if ent.starts_with('#') => {
                        ent[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i = amp_start + 1 + rel_semi + 1;
                    continue;
                }
            }
            out.push('&');
            i = amp_start + 1;
        } else {
            out.push_str(&s[i..]);
            break;
        }
    }
    out
}

// =========================================================================
// Pure-Rust `.docx` Parser (Headings + Paragraphs + Markdown Tables)
// =========================================================================

fn parse_docx_heading_styles(styles_xml: &str) -> HashMap<String, u8> {
    let mut map = HashMap::new();
    let tokens = tokenize_xml(styles_xml);
    let mut in_style = false;
    let mut cur_id = String::new();
    let mut cur_name = String::new();
    let mut cur_outline: Option<u8> = None;

    for tok in tokens {
        match tok {
            XmlToken::Start { name: "style", attrs_raw, empty: false } => {
                in_style = true;
                cur_id = xml_attr(attrs_raw, "styleId").unwrap_or_default();
                cur_name.clear();
                cur_outline = None;
            }
            XmlToken::Start { name: "name", attrs_raw, .. } if in_style => {
                if let Some(v) = xml_attr(attrs_raw, "val") {
                    cur_name = v;
                }
            }
            XmlToken::Start { name: "outlineLvl", attrs_raw, .. } if in_style => {
                if let Some(v) = xml_attr(attrs_raw, "val")
                    && let Ok(lvl) = v.parse::<u8>()
                    && lvl < 6
                {
                    cur_outline = Some(lvl + 1);
                }
            }
            XmlToken::End("style") if in_style => {
                if !cur_id.is_empty() {
                    let level = cur_outline
                        .or_else(|| infer_heading_level_from_name(&cur_name))
                        .or_else(|| infer_heading_level_from_name(&cur_id));
                    if let Some(lvl) = level {
                        map.insert(cur_id.clone(), lvl);
                    }
                }
                in_style = false;
            }
            _ => {}
        }
    }
    map
}

fn infer_heading_level_from_name(name: &str) -> Option<u8> {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["heading ", "heading", "标题 ", "标题"] {
        if let Some(rest) = lower.strip_prefix(prefix).or_else(|| trimmed.strip_prefix(prefix)) {
            if let Ok(n) = rest.trim().parse::<u8>()
                && (1..=6).contains(&n)
            {
                return Some(n);
            }
        }
    }
    None
}

fn parse_docx_rels(xml: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for tok in tokenize_xml(xml) {
        if let XmlToken::Start { name: "Relationship", attrs_raw, .. } = tok
            && let (Some(id), Some(target)) = (xml_attr(attrs_raw, "Id"), xml_attr(attrs_raw, "Target"))
        {
            if xml_attr(attrs_raw, "TargetMode")
                .is_some_and(|m| m.eq_ignore_ascii_case("External"))
            {
                continue;
            }
            let norm = target.replace('\\', "/");
            let full = if let Some(abs) = norm.strip_prefix('/') {
                abs.to_owned()
            } else if norm.starts_with("word/") {
                norm
            } else {
                format!("word/{}", norm.trim_start_matches("./"))
            };
            map.insert(id, full);
        }
    }
    map
}

fn parse_docx(bytes: &[u8]) -> Result<ParsedDocument> {
    let parts = read_zip_parts(bytes)?;
    let doc_bytes = parts
        .get("word/document.xml")
        .context("DOCX 缺少 word/document.xml")?;
    let doc_xml = std::str::from_utf8(doc_bytes).context("word/document.xml UTF-8 无效")?;
    let heading_styles = parts
        .get("word/styles.xml")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_docx_heading_styles)
        .unwrap_or_default();
    let rels = parts
        .get("word/_rels/document.xml.rels")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_docx_rels)
        .unwrap_or_default();

    enum DocBlock {
        Heading { level: u8, text: String },
        Paragraph(String),
        Picture {
            media_path: String,
            name: String,
            alt: String,
        },
        Table(Vec<Vec<String>>),
    }

    let tokens = tokenize_xml(doc_xml);
    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut in_body = false;
    let mut tbl_depth = 0usize;
    let mut cur_table: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_cell_paras: Vec<String> = Vec::new();
    let mut in_cell = false;

    let mut p_depth = 0usize;
    let mut in_t = false;
    let mut p_text = String::new();
    let mut p_heading: Option<u8> = None;
    let mut p_pics: Vec<(String, String, String)> = Vec::new();
    let mut pending_pic_name = String::new();
    let mut pending_pic_alt = String::new();

    for tok in tokens {
        match tok {
            XmlToken::Start { name: "body", empty: false, .. } => in_body = true,
            XmlToken::End("body") => in_body = false,
            _ if !in_body => {}
            XmlToken::Start { name: "tbl", empty: false, .. } => {
                tbl_depth += 1;
                if tbl_depth == 1 {
                    cur_table.clear();
                }
            }
            XmlToken::End("tbl") => {
                if tbl_depth == 1 && !cur_table.is_empty() {
                    blocks.push(DocBlock::Table(std::mem::take(&mut cur_table)));
                }
                tbl_depth = tbl_depth.saturating_sub(1);
            }
            XmlToken::Start { name: "tr", empty: false, .. } if tbl_depth == 1 => {
                cur_row.clear();
            }
            XmlToken::End("tr") if tbl_depth == 1 => {
                if !cur_row.is_empty() {
                    cur_table.push(std::mem::take(&mut cur_row));
                }
            }
            XmlToken::Start { name: "tc", empty: false, .. } if tbl_depth == 1 => {
                in_cell = true;
                cur_cell_paras.clear();
            }
            XmlToken::End("tc") if tbl_depth == 1 => {
                in_cell = false;
                let joined = cur_cell_paras
                    .drain(..)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                cur_row.push(joined);
            }
            XmlToken::Start { name: "p", empty: false, .. } => {
                if p_depth == 0 {
                    p_text.clear();
                    p_heading = None;
                    p_pics.clear();
                    pending_pic_name.clear();
                    pending_pic_alt.clear();
                } else if !p_text.is_empty() && !p_text.ends_with(['\n', ' ']) {
                    p_text.push(' ');
                }
                p_depth += 1;
            }
            XmlToken::Start { name: "pStyle", attrs_raw, .. } if p_depth == 1 && tbl_depth == 0 => {
                if let Some(style_id) = xml_attr(attrs_raw, "val") {
                    if let Some(&lvl) = heading_styles.get(&style_id) {
                        p_heading = Some(lvl);
                    } else if let Some(lvl) = infer_heading_level_from_name(&style_id) {
                        p_heading = Some(lvl);
                    }
                }
            }
            XmlToken::Start { name: "outlineLvl", attrs_raw, .. } if p_depth == 1 && tbl_depth == 0 => {
                if let Some(v) = xml_attr(attrs_raw, "val")
                    && let Ok(lvl) = v.parse::<u8>()
                    && lvl < 6
                {
                    p_heading = Some(lvl + 1);
                }
            }
            XmlToken::Start { name: "docPr" | "cNvPr", attrs_raw, .. } if p_depth > 0 => {
                if let Some(n) = xml_attr(attrs_raw, "name").filter(|s| !s.trim().is_empty()) {
                    pending_pic_name = n;
                }
                if let Some(d) = xml_attr(attrs_raw, "descr").filter(|s| !s.trim().is_empty()) {
                    pending_pic_alt = d;
                } else if let Some(t) = xml_attr(attrs_raw, "title").filter(|s| !s.trim().is_empty())
                    && pending_pic_alt.is_empty()
                {
                    pending_pic_alt = t;
                }
            }
            XmlToken::Start { name: "blip", attrs_raw, .. } if p_depth > 0 => {
                if let Some(rid) = xml_attr(attrs_raw, "embed").or_else(|| xml_attr(attrs_raw, "link"))
                    && let Some(target) = rels.get(&rid)
                    && parts.contains_key(target)
                {
                    p_pics.push((
                        target.clone(),
                        std::mem::take(&mut pending_pic_name),
                        std::mem::take(&mut pending_pic_alt),
                    ));
                }
            }
            XmlToken::Start { name: "imagedata", attrs_raw, .. } if p_depth > 0 => {
                if let Some(rid) = xml_attr(attrs_raw, "id")
                    && let Some(target) = rels.get(&rid)
                    && parts.contains_key(target)
                {
                    let title = xml_attr(attrs_raw, "title").unwrap_or_default();
                    p_pics.push((
                        target.clone(),
                        if !pending_pic_name.is_empty() {
                            std::mem::take(&mut pending_pic_name)
                        } else {
                            title
                        },
                        std::mem::take(&mut pending_pic_alt),
                    ));
                }
            }
            XmlToken::Start { name: "t", empty: false, .. } if p_depth > 0 => {
                in_t = true;
            }
            XmlToken::End("t") => {
                in_t = false;
            }
            XmlToken::Start { name: "tab", .. } if p_depth > 0 => {
                p_text.push('\t');
            }
            XmlToken::Start { name: "br" | "cr", .. } if p_depth > 0 => {
                p_text.push('\n');
            }
            XmlToken::Text(txt) if in_t && p_depth > 0 => {
                p_text.push_str(&unescape_xml(txt));
            }
            XmlToken::End("p") if p_depth > 0 => {
                in_t = false;
                p_depth -= 1;
                if p_depth > 0 {
                    continue;
                }
                let clean = p_text.trim().to_owned();
                let pics = std::mem::take(&mut p_pics);
                if tbl_depth > 0 {
                    if in_cell && !clean.is_empty() {
                        cur_cell_paras.push(clean);
                    }
                    for (media_path, name, alt) in pics {
                        blocks.push(DocBlock::Picture {
                            media_path,
                            name,
                            alt,
                        });
                    }
                } else {
                    if !clean.is_empty() {
                        if let Some(level) = p_heading {
                            blocks.push(DocBlock::Heading { level, text: clean });
                        } else {
                            blocks.push(DocBlock::Paragraph(clean));
                        }
                    }
                    for (media_path, name, alt) in pics {
                        blocks.push(DocBlock::Picture {
                            media_path,
                            name,
                            alt,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    let mut full_text = String::new();
    let mut sections = Vec::new();
    let mut pictures: Vec<DocPictureMeta> = Vec::new();
    let mut seen_media: HashMap<String, String> = HashMap::new();
    let mut cur_sec_start: Option<usize> = None;
    let mut cur_sec_level: u8 = 1;
    let mut cur_sec_title = String::new();
    let mut char_pos = 0usize;

    for blk in blocks {
        match blk {
            DocBlock::Heading { level, text } => {
                if let Some(start) = cur_sec_start {
                    let index = sections.len() + 1;
                    sections.push(DocSection {
                        index,
                        kind: "heading".into(),
                        level: cur_sec_level,
                        title: std::mem::take(&mut cur_sec_title),
                        char_offset: start,
                        char_len: char_pos.saturating_sub(start),
                        meta: None,
                    });
                } else if char_pos > 0 {
                    sections.push(DocSection {
                        index: 1,
                        kind: "heading".into(),
                        level: 1,
                        title: "导言".into(),
                        char_offset: 0,
                        char_len: char_pos,
                        meta: None,
                    });
                }
                cur_sec_start = Some(char_pos);
                cur_sec_level = level;
                cur_sec_title = text.clone();
                let line = format!("{} {}\n\n", "#".repeat(level as usize), text);
                char_pos += line.chars().count();
                full_text.push_str(&line);
            }
            DocBlock::Paragraph(text) => {
                let line = format!("{text}\n\n");
                char_pos += line.chars().count();
                full_text.push_str(&line);
            }
            DocBlock::Picture {
                media_path,
                name,
                alt,
            } => {
                let sec_idx = if cur_sec_start.is_some() {
                    sections.len() + 1
                } else {
                    1
                };
                let sec_title = if cur_sec_title.is_empty() {
                    "导言".to_owned()
                } else {
                    cur_sec_title.clone()
                };
                let pic_id = if let Some(existing_id) = seen_media.get(&media_path) {
                    existing_id.clone()
                } else {
                    let id = format!("img{}", pictures.len() + 1);
                    let leaf_name = media_path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&media_path)
                        .to_owned();
                    let fmt = file_extension(&leaf_name);
                    let display_name = if name.trim().is_empty() {
                        leaf_name
                    } else {
                        name.trim().to_owned()
                    };
                    pictures.push(DocPictureMeta {
                        id: id.clone(),
                        media_path: media_path.clone(),
                        name: display_name,
                        alt: alt.trim().to_owned(),
                        format: fmt,
                        section_index: sec_idx,
                        section_title: sec_title,
                    });
                    seen_media.insert(media_path, id.clone());
                    id
                };
                let label = pictures
                    .iter()
                    .find(|p| p.id == pic_id)
                    .map(|p| {
                        if !p.alt.is_empty() && p.alt != p.name {
                            format!("{}（{}）", p.name, truncate_chars(&p.alt, 48))
                        } else {
                            p.name.clone()
                        }
                    })
                    .unwrap_or_else(|| pic_id.clone());
                let marker = format!("[内嵌图片 {pic_id}: {label}]\n\n");
                char_pos += marker.chars().count();
                full_text.push_str(&marker);
            }
            DocBlock::Table(rows) => {
                let md_table = render_markdown_table(&rows);
                if !md_table.is_empty() {
                    let block = format!("{md_table}\n\n");
                    char_pos += block.chars().count();
                    full_text.push_str(&block);
                }
            }
        }
        if char_pos > MAX_DOC_TEXT_CHARS {
            break;
        }
    }

    if let Some(start) = cur_sec_start {
        let index = sections.len() + 1;
        sections.push(DocSection {
            index,
            kind: "heading".into(),
            level: cur_sec_level,
            title: cur_sec_title,
            char_offset: start,
            char_len: char_pos.saturating_sub(start),
            meta: None,
        });
    }

    // Include any unreferenced media files under `word/media/` (e.g. headers/footers/diagrams)
    for key in parts.keys().filter(|k| k.starts_with("word/media/")) {
        if seen_media.contains_key(key) {
            continue;
        }
        let leaf_name = key.rsplit('/').next().unwrap_or(key).to_owned();
        let fmt = file_extension(&leaf_name);
        if fmt.is_empty() {
            continue;
        }
        let id = format!("img{}", pictures.len() + 1);
        pictures.push(DocPictureMeta {
            id,
            media_path: key.clone(),
            name: leaf_name,
            alt: String::new(),
            format: fmt,
            section_index: 0,
            section_title: String::new(),
        });
    }

    let mut warnings = Vec::new();
    if !pictures.is_empty() {
        warnings.push(format!(
            "文档含 {} 张内嵌图片（{}）；调用 read_attachment({{ attachment_id, picture: \"{}\" }}) 或 picture: \"all\" 可提取图片用于视觉分析或直接插入 PPT。",
            pictures.len(),
            pictures
                .iter()
                .take(6)
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            pictures[0].id
        ));
    }

    if sections.is_empty() {
        let mut plain = build_plain_text_doc(full_text, "docx", "rust-ooxml-docx", warnings);
        plain.pictures = pictures;
        return Ok(plain);
    }

    Ok(ParsedDocument {
        version: CACHE_VERSION,
        format: "docx".into(),
        parser: "rust-ooxml-docx".into(),
        total_chars: char_pos,
        warnings,
        sections,
        pictures,
        full_text,
    })
}

/// Extract selected embedded pictures from a `.docx` archive using pure-Rust ZIP decompression.
/// Returns `(extracted_pictures, total_matched_before_limit)`.
pub(crate) fn extract_docx_pictures(
    blob: &Path,
    doc: &ParsedDocument,
    picture_selector: Option<&str>,
    range_spec: Option<&str>,
    max_pictures: usize,
) -> Result<(Vec<ExtractedDocPicture>, usize)> {
    ensure!(doc.format == "docx", "picture extraction requires a DOCX attachment");
    if doc.pictures.is_empty() {
        return Ok((Vec::new(), 0));
    }

    let section_filter: Option<HashSet<usize>> = match range_spec.map(str::trim).filter(|s| !s.is_empty()) {
        Some(spec) if !doc.sections.is_empty() => {
            Some(parse_section_range(spec, doc.sections.len())?.into_iter().collect())
        }
        _ => None,
    };

    let selector = picture_selector.map(str::trim).unwrap_or("all");
    let select_all = selector.is_empty()
        || selector.eq_ignore_ascii_case("all")
        || selector == "*";

    let wanted_tokens: Vec<String> = if select_all {
        Vec::new()
    } else {
        selector
            .split([',', '，', ';'])
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    };

    let matched: Vec<&DocPictureMeta> = doc
        .pictures
        .iter()
        .filter(|pic| {
            if let Some(secs) = &section_filter
                && !secs.contains(&pic.section_index)
            {
                return false;
            }
            if select_all {
                return true;
            }
            let id_low = pic.id.to_ascii_lowercase();
            let name_low = pic.name.to_ascii_lowercase();
            let leaf_low = pic
                .media_path
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            wanted_tokens.iter().any(|tok| {
                tok == &id_low
                    || tok == &name_low
                    || tok == &leaf_low
                    || tok
                        .parse::<usize>()
                        .ok()
                        .is_some_and(|n| format!("img{n}") == id_low)
            })
        })
        .collect();

    let total_matched = matched.len();
    if matched.is_empty() {
        let available = doc
            .pictures
            .iter()
            .take(12)
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        bail!("未匹配到指定的 DOCX 图片（可用编号：{available}）");
    }

    let selected: Vec<&DocPictureMeta> = matched.into_iter().take(max_pictures).collect();
    let targets: HashSet<&str> = selected.iter().map(|p| p.media_path.as_str()).collect();
    let zip_bytes = std::fs::read(blob).context("failed to read DOCX bytes")?;
    let media_map = read_zip_selected_entries(&zip_bytes, &targets)?;

    let mut extracted = Vec::with_capacity(selected.len());
    for pic in selected {
        if let Some(data) = media_map.get(&pic.media_path) {
            extracted.push(ExtractedDocPicture {
                meta: pic.clone(),
                data: data.clone(),
            });
        }
    }
    Ok((extracted, total_matched))
}

fn render_markdown_table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 || rows.is_empty() {
        return String::new();
    }
    let clean_cell = |s: &str| {
        s.replace('\n', " ")
            .replace('|', "\\|")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut out = String::new();
    for (r_idx, row) in rows.iter().enumerate() {
        out.push('|');
        for c in 0..cols {
            let cell = row.get(c).map(|s| clean_cell(s)).unwrap_or_default();
            out.push(' ');
            out.push_str(&cell);
            out.push_str(" |");
        }
        out.push('\n');
        if r_idx == 0 {
            out.push('|');
            for _ in 0..cols {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out.trim_end().to_owned()
}

// =========================================================================
// Pure-Rust `.xlsx` Parser (Workbook + SharedStrings + Sheet Markdown Tables)
// =========================================================================

fn parse_xlsx_shared_strings(xml: &str) -> Vec<String> {
    let tokens = tokenize_xml(xml);
    let mut strings = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut in_rph = false;
    let mut buf = String::new();

    for tok in tokens {
        match tok {
            XmlToken::Start { name: "si", empty: false, .. } => {
                in_si = true;
                buf.clear();
            }
            XmlToken::End("si") if in_si => {
                in_si = false;
                strings.push(std::mem::take(&mut buf));
            }
            XmlToken::Start { name: "rPh", empty: false, .. } if in_si => in_rph = true,
            XmlToken::End("rPh") => in_rph = false,
            XmlToken::Start { name: "t", empty: false, .. } if in_si && !in_rph => in_t = true,
            XmlToken::End("t") => in_t = false,
            XmlToken::Text(t) if in_si && in_t && !in_rph => buf.push_str(&unescape_xml(t)),
            _ => {}
        }
    }
    strings
}

fn parse_xlsx_rels(xml: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for tok in tokenize_xml(xml) {
        if let XmlToken::Start { name: "Relationship", attrs_raw, .. } = tok
            && let (Some(id), Some(target)) = (xml_attr(attrs_raw, "Id"), xml_attr(attrs_raw, "Target"))
        {
            let norm = target.replace('\\', "/");
            let full = if let Some(abs) = norm.strip_prefix('/') {
                abs.to_owned()
            } else if norm.starts_with("xl/") {
                norm
            } else {
                format!("xl/{}", norm.trim_start_matches("./"))
            };
            map.insert(id, full);
        }
    }
    map
}

fn parse_xlsx_sheets_meta(xml: &str) -> Vec<(String, String)> {
    let mut sheets = Vec::new();
    for tok in tokenize_xml(xml) {
        if let XmlToken::Start { name: "sheet", attrs_raw, .. } = tok
            && let (Some(name), Some(rid)) = (xml_attr(attrs_raw, "name"), xml_attr(attrs_raw, "id"))
        {
            sheets.push((name, rid));
        }
    }
    sheets
}

fn col_letters_to_index(cell_ref: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut saw_letter = false;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            saw_letter = true;
            col = col
                .checked_mul(26)?
                .checked_add((b.to_ascii_uppercase() - b'A') as usize + 1)?;
        } else {
            break;
        }
    }
    saw_letter.then(|| col - 1)
}

fn parse_xlsx_sheet_rows(
    xml: &str,
    shared_strings: &[String],
    remaining_cells: &mut usize,
) -> (Vec<Vec<String>>, bool) {
    let tokens = tokenize_xml(xml);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;

    let mut in_row = false;
    let mut cur_row: Vec<String> = Vec::new();
    let mut in_cell = false;
    let mut cell_type = String::new();
    let mut cell_col: Option<usize> = None;
    let mut in_v = false;
    let mut in_t = false;
    let mut val_buf = String::new();

    for tok in tokens {
        match tok {
            XmlToken::Start { name: "row", empty: false, .. } => {
                if rows.len() >= MAX_XLSX_ROWS_PER_SHEET || *remaining_cells == 0 {
                    truncated = true;
                    break;
                }
                in_row = true;
                cur_row.clear();
            }
            XmlToken::End("row") if in_row => {
                in_row = false;
                while cur_row.last().is_some_and(|s| s.trim().is_empty()) {
                    cur_row.pop();
                }
                if !cur_row.is_empty() {
                    rows.push(std::mem::take(&mut cur_row));
                }
            }
            XmlToken::Start { name: "c", attrs_raw, empty } if in_row => {
                if *remaining_cells == 0 {
                    truncated = true;
                    continue;
                }
                *remaining_cells = remaining_cells.saturating_sub(1);
                cell_type = xml_attr(attrs_raw, "t").unwrap_or_default();
                cell_col = xml_attr(attrs_raw, "r").and_then(|r| col_letters_to_index(&r));
                val_buf.clear();
                in_cell = !empty;
                in_v = false;
                in_t = false;
            }
            XmlToken::Start { name: "v", empty: false, .. } if in_cell => in_v = true,
            XmlToken::End("v") => in_v = false,
            XmlToken::Start { name: "t", empty: false, .. } if in_cell => in_t = true,
            XmlToken::End("t") => in_t = false,
            XmlToken::Text(txt) if in_cell && (in_v || in_t) => {
                val_buf.push_str(&unescape_xml(txt));
            }
            XmlToken::End("c") if in_cell => {
                in_cell = false;
                in_v = false;
                in_t = false;
                let value = match cell_type.as_str() {
                    "s" => val_buf
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| shared_strings.get(idx))
                        .cloned()
                        .unwrap_or_default(),
                    "b" => if val_buf.trim() == "1" { "TRUE" } else { "FALSE" }.to_owned(),
                    _ => val_buf.trim().to_owned(),
                };
                if let Some(col_idx) = cell_col {
                    if col_idx < 128 {
                        if cur_row.len() <= col_idx {
                            cur_row.resize(col_idx + 1, String::new());
                        }
                        cur_row[col_idx] = value;
                    }
                } else {
                    cur_row.push(value);
                }
            }
            _ => {}
        }
    }
    (rows, truncated)
}

fn parse_xlsx(bytes: &[u8]) -> Result<ParsedDocument> {
    let parts = read_zip_parts(bytes)?;
    let wb_xml = parts
        .get("xl/workbook.xml")
        .and_then(|b| std::str::from_utf8(b).ok())
        .context("XLSX 缺少 xl/workbook.xml")?;
    let rels = parts
        .get("xl/_rels/workbook.xml.rels")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_xlsx_rels)
        .unwrap_or_default();
    let shared_strings = parts
        .get("xl/sharedStrings.xml")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_xlsx_shared_strings)
        .unwrap_or_default();

    let sheet_metas = parse_xlsx_sheets_meta(wb_xml);
    let mut full_text = String::new();
    let mut sections = Vec::new();
    let mut warnings = Vec::new();
    let mut remaining_cells = MAX_XLSX_CELLS;
    let mut char_pos = 0usize;

    for (idx, (sheet_name, rid)) in sheet_metas.into_iter().enumerate() {
        let Some(target) = rels.get(&rid) else {
            continue;
        };
        let Some(sheet_bytes) = parts.get(target) else {
            continue;
        };
        let Ok(sheet_xml) = std::str::from_utf8(sheet_bytes) else {
            continue;
        };
        let (rows, truncated) = parse_xlsx_sheet_rows(sheet_xml, &shared_strings, &mut remaining_cells);
        let row_count = rows.len();
        let col_count = rows.iter().map(Vec::len).max().unwrap_or(0);
        let headers: Vec<String> = rows
            .first()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(12)
            .collect();
        if truncated {
            warnings.push(format!(
                "工作表 `{sheet_name}` 行数/单元格数超过快速预览上限，已截断至前 {row_count} 行。"
            ));
        }

        let table = render_markdown_table(&rows);
        let section_body = if table.is_empty() {
            format!("## 工作表 {}：{sheet_name}\n（空工作表）\n\n", idx + 1)
        } else {
            format!(
                "## 工作表 {}：{sheet_name}（{row_count} 行 × {col_count} 列）\n{table}\n\n",
                idx + 1
            )
        };
        let block_chars = section_body.chars().count();
        sections.push(DocSection {
            index: idx + 1,
            kind: "sheet".into(),
            level: 1,
            title: format!("{sheet_name}（{row_count}×{col_count}）"),
            char_offset: char_pos,
            char_len: block_chars,
            meta: Some(json!({
                "sheet": sheet_name,
                "rows": row_count,
                "cols": col_count,
                "headers": headers,
                "truncated": truncated,
            })),
        });
        full_text.push_str(&section_body);
        char_pos += block_chars;
    }

    ensure!(!sections.is_empty(), "XLSX 未解析到任何有效工作表");

    Ok(ParsedDocument {
        version: CACHE_VERSION,
        format: "xlsx".into(),
        parser: "rust-ooxml-xlsx".into(),
        total_chars: char_pos,
        warnings,
        sections,
        pictures: Vec::new(),
        full_text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;

    fn build_test_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in entries {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(data).unwrap();
            let comp = enc.finish().unwrap();
            let local_off = out.len() as u32;
            let name_bytes = name.as_bytes();
            // Local file header
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes()); // Deflate
            out.extend_from_slice(&0u32.to_le_bytes()); // time+date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc
            out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&comp);

            // Central directory entry
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&8u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&cd);
        // EOCD
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn pure_rust_docx_extracts_headings_markdown_tables_and_supports_search_and_range() {
        let styles = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>
  <w:style w:type="paragraph" w:styleId="2"><w:name w:val="heading 2"/></w:style>
</w:styles>"#;
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>一、总体架构</w:t></w:r></w:p>
    <w:p><w:r><w:t>自研轻量多模态知识图谱采用&amp;高效检索引擎。</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="2"/></w:pPr><w:r><w:t>性能指标对比</w:t></w:r></w:p>
    <w:tbl>
      <w:tr><w:tc><w:p><w:r><w:t>方案</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>耗时</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:p><w:r><w:t>旧方案</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>450ms</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:p><w:r><w:t>新方案</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>12ms</w:t></w:r></w:p></w:tc></w:tr>
    </w:tbl>
  </w:body>
</w:document>"#.as_bytes();
        let docx = build_test_zip(&[
            ("word/styles.xml", styles),
            ("word/document.xml", doc_xml),
            ("word/media/chart1.png", b"png"),
        ]);
        let parsed = parse_docx(&docx).expect("parse docx");
        assert_eq!(parsed.format, "docx");
        assert_eq!(parsed.parser, "rust-ooxml-docx");
        assert_eq!(parsed.sections.len(), 2);
        assert_eq!(parsed.sections[0].title, "一、总体架构");
        assert_eq!(parsed.sections[1].title, "性能指标对比");
        assert!(parsed.full_text.contains("| 方案 | 耗时 |"));
        assert!(parsed.full_text.contains("| 新方案 | 12ms |"));
        assert!(parsed.full_text.contains("&高效检索引擎"));
        assert_eq!(parsed.pictures.len(), 1);
        assert_eq!(parsed.pictures[0].id, "img1");
        assert!(parsed.warnings.iter().any(|w| w.contains("文档含 1 张内嵌图片")));

        let search_res = query_document(
            &parsed,
            true,
            &json!({"mode": "search", "query": "12ms"}),
            json!({"name": "spec.docx"}),
            None,
        )
        .unwrap();
        assert_eq!(search_res["hit_count"], 1);
        assert_eq!(search_res["hits"][0]["index"], 2);

        let range_res = query_document(
            &parsed,
            true,
            &json!({"mode": "read", "range": "2"}),
            json!({"name": "spec.docx"}),
            None,
        )
        .unwrap();
        let content = range_res["content"].as_str().unwrap();
        assert!(content.contains("性能指标对比"));
        assert!(!content.contains("总体架构"));
    }

    #[test]
    fn pure_rust_xlsx_parses_shared_strings_and_multiple_sheets() {
        let workbook = r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="发电量汇总" sheetId="1" r:id="rId1"/>
    <sheet name="机组状态" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#.as_bytes();
        let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Target="/xl/worksheets/sheet2.xml"/>
</Relationships>"#;
        let sst = r#"<?xml version="1.0" encoding="UTF-8"?>
<sst><si><t>月份</t></si><si><t>发电量(万kWh)</t></si><si><t>2026-11</t></si><si><t>1号机组</t></si><si><t>运行中</t></si></sst>"#.as_bytes();
        let sheet1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet><sheetData>
  <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
  <row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2"><v>9850</v></c></row>
</sheetData></worksheet>"#;
        let sheet2 = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet><sheetData>
  <row r="1"><c r="A1" t="s"><v>3</v></c><c r="B1" t="s"><v>4</v></c></row>
</sheetData></worksheet>"#;
        let xlsx = build_test_zip(&[
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", rels),
            ("xl/sharedStrings.xml", sst),
            ("xl/worksheets/sheet1.xml", sheet1),
            ("xl/worksheets/sheet2.xml", sheet2),
        ]);
        let parsed = parse_xlsx(&xlsx).expect("parse xlsx");
        assert_eq!(parsed.format, "xlsx");
        assert_eq!(parsed.sections.len(), 2);
        assert!(parsed.sections[0].title.contains("发电量汇总"));
        assert!(parsed.full_text.contains("| 2026-11 | 9850 |"));
        assert!(parsed.full_text.contains("| 1号机组 | 运行中 |"));
    }

    #[test]
    fn markdown_outline_ignores_fenced_code_and_parses_ranges() {
        let md = "# 封面\n简介\n```bash\n# not a heading\n```\n## 核心架构\n图谱细节\n## 总结\n结论\n";
        let doc = build_markdown_doc(md.into(), "rust-markdown", vec![]);
        assert_eq!(doc.sections.len(), 3);
        assert_eq!(doc.sections[0].title, "封面");
        assert_eq!(doc.sections[1].title, "核心架构");
        assert_eq!(doc.sections[2].title, "总结");
        assert_eq!(parse_section_range("1, 3", 3).unwrap(), vec![1, 3]);
        assert_eq!(parse_section_range("1-2", 3).unwrap(), vec![1, 2]);
    }

    #[test]
    fn pdf_builder_splits_pages_and_flags_scanned_pages() {
        let raw = "第一页有足够多的正文文字内容，超过三十个字符用来验证正常文本页不会被误标。\x0c   \x0c第三页也有很多正文文字内容，用于确认页码切分和检索准确无误。\x0c";
        let doc = build_pdf_doc(raw, vec![]);
        assert_eq!(doc.sections.len(), 3);
        assert_eq!(doc.sections[0].meta.as_ref().unwrap()["needs_vision"], false);
        assert_eq!(doc.sections[1].meta.as_ref().unwrap()["needs_vision"], true);
        assert_eq!(doc.sections[2].meta.as_ref().unwrap()["needs_vision"], false);
    }

    #[test]
    fn pure_rust_docx_preserves_outer_paragraph_and_pictures_across_nested_textbox() {
        let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Target="media/diag.png"/>
</Relationships>"#;
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p>
      <w:pPr><w:outlineLvl w:val="0"/></w:pPr>
      <w:r><w:t>一、核心架构</w:t></w:r>
      <w:r><w:drawing><wp:inline><wp:docPr id="1" name="架构图"/><a:graphic><a:graphicData><w:txbxContent><w:p><w:r><w:t>框内标注</w:t></w:r></w:p></w:txbxContent><a:blip r:embed="rId1"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>
    </w:p>
  </w:body>
</w:document>"#.as_bytes();
        let docx = build_test_zip(&[
            ("word/_rels/document.xml.rels", rels),
            ("word/document.xml", doc_xml),
            ("word/media/diag.png", b"pngbytes"),
        ]);
        let parsed = parse_docx(&docx).expect("parse docx with nested textbox");
        assert_eq!(parsed.sections.len(), 1);
        assert!(parsed.sections[0].title.contains("一、核心架构"));
        assert!(parsed.full_text.contains("框内标注"));
        assert_eq!(parsed.pictures.len(), 1);
        assert!(parsed.full_text.contains("[内嵌图片 img1: 架构图]"));

        let err_md = query_document(
            &build_markdown_doc("# Title\nBody\n".into(), "rust-markdown", vec![]),
            false,
            &json!({"mode": "pictures"}),
            json!({"name": "a.md"}),
            None,
        )
        .unwrap_err();
        assert!(err_md.to_string().contains("only supported for .docx and .pptx"));
    }
}
