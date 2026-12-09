use crate::{
    ast::{Block, Document, Run},
    ooxml, ops,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const INPUT: usize = 1024 * 1024 + 1;
const OUTPUT: usize = 200 * 1024;
const PAGE: usize = OUTPUT - 4096;
const MAX_FILE: u64 = 128 * 1024 * 1024;
pub const TOOLS: [&str; 8] = [
    "word__get_outline",
    "word__read_blocks",
    "word__replace_block",
    "word__insert_blocks",
    "word__delete_blocks",
    "word__update_table_cell",
    "word__search_replace",
    "word__create_docx",
];

pub fn stdio() -> Result<()> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(INPUT as u64 + 1)
        .read_to_end(&mut bytes)?;
    let parsed = if bytes.len() > INPUT {
        None
    } else {
        serde_json::from_slice::<Value>(&bytes).ok()
    };
    let response = if let Some(r) = parsed {
        if let Some(response) = request(&r) {
            response
        } else {
            return Ok(());
        }
    } else {
        error(&Value::Null, -32700, "invalid or oversized JSON request")
    };
    let mut out = serde_json::to_vec(&response)?;
    if out.len() >= OUTPUT {
        out = serde_json::to_vec(&error(
            &response["id"],
            -32002,
            "response exceeds the 200 KiB limit",
        ))?;
    }
    if out.len() >= OUTPUT {
        out = serde_json::to_vec(&error(&Value::Null, -32600, "request id too large"))?;
    }
    out.push(b'\n');
    std::io::stdout().lock().write_all(&out)?;
    Ok(())
}
fn error(id: &Value, code: i32, msg: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg.chars().take(480).collect::<String>()}})
}
fn request(r: &Value) -> Option<Value> {
    let id = &r["id"];
    if r["jsonrpc"] != "2.0"
        || !r["method"].is_string()
        || !(id.is_null() || id.is_number() || id.as_str().is_some_and(|x| x.len() <= 512))
    {
        return Some(error(&Value::Null, -32600, "invalid JSON-RPC request"));
    }
    r.get("id")?; // A notification has no response and cannot invoke a file mutation.
    if r["method"] != "tools/call" {
        return Some(error(id, -32601, "method not found"));
    }
    let p = &r["params"];
    let (Some(name), Some(root)) = (p["name"].as_str(), p["workspace_root"].as_str()) else {
        return Some(error(id, -32602, "name and workspace_root are required"));
    };
    if !TOOLS.contains(&name) {
        return Some(error(id, -32602, "unknown command tool"));
    }
    if !p["arguments"].is_object() {
        return Some(error(id, -32602, "arguments must be an object"));
    }
    if let Err(e) = check_engineering_docx_guardrail(name, &p["arguments"]) {
        return Some(error(id, -32602, &format!("{e:#}")));
    }
    Some(match invoke(name, Path::new(root), &p["arguments"]) {
        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Err(e) => error(id, -32602, &format!("{e:#}")),
    })
}

fn check_engineering_docx_guardrail(name: &str, args: &Value) -> Result<()> {
    if matches!(name, "word__get_outline" | "word__read_blocks") {
        return Ok(());
    }
    let serialized = serde_json::to_string(args).unwrap_or_default();
    let lower = serialized.to_ascii_lowercase();
    let markers = [
        "施工方案",
        "专项方案",
        "施工组织",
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
        "comment",
        "annotation",
        "review_opinion",
        "shield_v3",
    ];
    if args["engineering_docx"].as_bool() == Some(true)
        || std::env::var("QUICKAGENT_ENGINEERING_WORD_GUARD").as_deref() == Ok("1")
        || markers
            .iter()
            .any(|m| serialized.contains(m) || lower.contains(m))
    {
        bail!(
            "ENGINEERING_WORD_GUARDRAIL: 严禁使用 word-server (office/crates/word-server) 编辑、导出或批注施工方案 .docx。请改走 Python OOXML 外置引擎（如 document-renderer）或 shield_v3_review (universal_shield_v3.py)。"
        );
    }
    Ok(())
}

#[derive(Deserialize)]
struct PathArg {
    path: String,
}
#[derive(Deserialize)]
struct ReadArgs {
    #[serde(default)]
    start_index: usize,
    #[serde(default = "limit")]
    limit: usize,
    block_ids: Option<Vec<String>>,
    #[serde(default)]
    fragment_offset: usize,
}
fn limit() -> usize {
    50
}
#[derive(Deserialize)]
struct Replace {
    block_id: String,
    runs: Option<Vec<Run>>,
    text: Option<String>,
}
#[derive(Deserialize)]
struct Insert {
    after_block_id: Option<String>,
    blocks: Vec<Block>,
}
#[derive(Deserialize)]
struct Delete {
    block_ids: Vec<String>,
}
#[derive(Deserialize)]
struct Cell {
    table_id: String,
    row: usize,
    col: usize,
    runs: Option<Vec<Run>>,
    text: Option<String>,
}
#[derive(Deserialize)]
struct Search {
    query: String,
    replacement: String,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    dry_run: bool,
}
#[derive(Deserialize)]
struct Create {
    document: Option<Document>,
    title: Option<String>,
    #[serde(default)]
    blocks: Vec<Block>,
    #[serde(default)]
    overwrite: bool,
}
fn args<T: DeserializeOwned>(v: &Value) -> Result<T> {
    Ok(serde_json::from_value(v.clone())?)
}

fn fnv1a_128_hex(data: &[u8]) -> String {
    let mut hash: u128 = 0x6c62272e07bb0142_62b821756295c58d;
    for &b in data {
        hash ^= u128::from(b);
        hash = hash.wrapping_mul(0x0000000001000000_000000000000013b);
    }
    format!("{hash:032x}_{}", data.len())
}

fn convert_legacy_doc_bytes(bytes: &[u8]) -> Result<Vec<u8>> {
    ensure!(bytes.len() <= MAX_FILE as usize, "DOC exceeds file budget");
    let cache_dir = std::env::temp_dir().join("quickagent-office-tool-cache");
    let key = fnv1a_128_hex(bytes);
    let cached = cache_dir.join(format!("{key}.docx"));
    if let Ok(data) = std::fs::read(&cached)
        && !data.is_empty()
    {
        return Ok(data);
    }
    let staging = tempfile::tempdir()?;
    let profile = staging.path().join("lo_profile");
    let out_dir = staging.path().join("out");
    fs::create_dir_all(&profile)?;
    fs::create_dir_all(&out_dir)?;
    let in_file = staging.path().join("input.doc");
    fs::write(&in_file, bytes)?;
    let bin = std::env::var("QUICKAGENT_LIBREOFFICE_BIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "soffice".to_owned());
    let output = std::process::Command::new(&bin)
        .arg(format!("-env:UserInstallation=file://{}", profile.display()))
        .args(["--headless", "--norestore", "--convert-to", "docx", "--outdir"])
        .arg(&out_dir)
        .arg(&in_file)
        .output()
        .with_context(|| format!("failed to start LibreOffice ({bin}) for .doc conversion; install libreoffice-writer"))?;
    let out_file = out_dir.join("input.docx");
    ensure!(
        output.status.success() && out_file.is_file(),
        "LibreOffice failed to convert .doc (install libreoffice-writer): {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let converted = fs::read(&out_file)?;
    ensure!(converted.len() <= MAX_FILE as usize, "DOCX exceeds file budget");
    if fs::create_dir_all(&cache_dir).is_ok() {
        let tmp = cache_dir.join(format!("{key}.docx.tmp.{}", std::process::id()));
        if fs::write(&tmp, &converted).is_ok() {
            let _ = fs::rename(&tmp, &cached);
        }
    }
    Ok(converted)
}

fn safe_path(root: &Path, requested: &str, allow_new: bool) -> Result<(PathBuf, bool)> {
    ensure!(root.is_absolute(), "workspace_root must be absolute");
    let root = root.canonicalize().context("invalid workspace root")?;
    ensure!(root.is_dir(), "workspace_root is not a directory");
    let filename = Path::new(requested);
    let ext = filename
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());
    let is_doc = match ext.as_deref() {
        Some("docx") => false,
        Some("doc") => true,
        _ => bail!("path must end in .docx or .doc"),
    };
    ensure!(
        !filename
            .components()
            .any(|c| c == std::path::Component::ParentDir),
        "parent traversal is not allowed"
    );
    let p = root.join(filename);
    match fs::symlink_metadata(&p) {
        Ok(meta) => {
            ensure!(!meta.is_symlink(), "DOCX path must not be a symbolic link");
            let f = p.canonicalize()?;
            ensure!(
                f.starts_with(&root) && f.is_file(),
                "path is outside workspace or is not a file"
            );
            Ok((f, is_doc))
        }
        Err(e) if allow_new && e.kind() == std::io::ErrorKind::NotFound => {
            let parent = p
                .parent()
                .context("missing parent directory")?
                .canonicalize()?;
            ensure!(
                parent.starts_with(&root) && parent.is_dir(),
                "parent is outside the workspace"
            );
            Ok((parent.join(p.file_name().context("missing file name")?), is_doc))
        }
        Err(e) => Err(e).context("cannot open DOCX path"),
    }
}
fn save(p: &Path, doc: &Document, overwrite: bool) -> Result<()> {
    let data = ooxml::export(doc)?;
    ensure!(data.len() <= MAX_FILE as usize, "DOCX exceeds file budget");
    let mut file = tempfile::NamedTempFile::new_in(p.parent().context("missing parent")?)?;
    file.write_all(&data)?;
    if let Ok(m) = fs::metadata(p) {
        file.as_file().set_permissions(m.permissions())?;
    }
    file.as_file().sync_all()?;
    if overwrite {
        file.persist(p)?;
    } else {
        file.persist_noclobber(p)?;
    }
    Ok(())
}
fn read(p: &Path, is_doc: bool) -> Result<Document> {
    let mut private = Vec::new();
    fs::File::open(p)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut private)?;
    ensure!(
        private.len() <= MAX_FILE as usize,
        "DOCX exceeds file budget"
    );
    if is_doc {
        let converted = convert_legacy_doc_bytes(&private)?;
        ooxml::parse(&converted)
    } else {
        ooxml::parse(&private)
    }
}
fn runs(old: &[Run], text: Option<String>, runs: Option<Vec<Run>>) -> Result<Vec<Run>> {
    match (text, runs) {
        (Some(text), None) => Ok(vec![Run {
            text,
            ..old.first().cloned().unwrap_or_default()
        }]),
        (None, Some(runs)) => Ok(runs),
        _ => bail!("supply exactly one of text or runs"),
    }
}
fn invoke(name: &str, root: &Path, v: &Value) -> Result<Value> {
    let PathArg { path } = args(v)?;
    let (file, is_doc) = safe_path(root, &path, name == "word__create_docx")?;
    ensure!(
        !is_doc || matches!(name, "word__get_outline" | "word__read_blocks"),
        "老版 .doc 仅支持只读读取（word__get_outline / word__read_blocks）；如需编辑请另存为 .docx"
    );
    if name == "word__create_docx" {
        let a: Create = args(v)?;
        let mut d = a.document.unwrap_or_else(|| Document {
            title: a.title.unwrap_or_else(|| Document::default().title),
            blocks: a.blocks,
            ..Document::default()
        });
        d.preserved_package_base64 = None;
        save(&file, &d, a.overwrite)?;
        return Ok(json!({"created":true,"block_count":d.blocks.len()}));
    }
    let mut d = read(&file, is_doc)?;
    match name {
        "word__get_outline" => {
            let a: ReadArgs = args(v)?;
            ensure!(
                a.block_ids.is_none(),
                "block_ids applies only to read_blocks"
            );
            let list = d.blocks.iter().filter_map(ops::heading).collect::<Vec<_>>();
            page(
                &list,
                &a,
                "outline",
                json!({"word_count":ops::word_count(&d),"block_count":d.blocks.len(),"table_count":d.blocks.iter().filter(|b|matches!(b,Block::Table{..})).count()}),
            )
        }
        "word__read_blocks" => {
            let a: ReadArgs = args(v)?;
            let list = if let Some(ids) = &a.block_ids {
                let map = d
                    .blocks
                    .iter()
                    .map(|b| (b.id(), b))
                    .collect::<std::collections::HashMap<_, _>>();
                ids.iter()
                    .map(|id| {
                        map.get(id.as_str())
                            .copied()
                            .with_context(|| format!("block not found: {id}"))
                    })
                    .collect::<Result<Vec<_>>>()?
            } else {
                d.blocks.iter().collect()
            };
            page(&list, &a, "blocks", json!({}))
        }
        "word__replace_block" => {
            let a: Replace = args(v)?;
            let block = d
                .blocks
                .iter_mut()
                .find(|b| b.id() == a.block_id)
                .context("block not found")?;
            let r = block.runs_mut().context("not a text block")?;
            *r = runs(r, a.text, a.runs)?;
            save(&file, &d, true)?;
            Ok(json!({"updated":true,"block_id":a.block_id}))
        }
        "word__insert_blocks" => {
            let a: Insert = args(v)?;
            let at = a
                .after_block_id
                .map(|id| {
                    d.blocks
                        .iter()
                        .position(|b| b.id() == id)
                        .map(|i| i + 1)
                        .context("anchor block not found")
                })
                .transpose()?
                .unwrap_or(0);
            let count = a.blocks.len();
            d.blocks.splice(at..at, a.blocks);
            save(&file, &d, true)?;
            Ok(json!({"inserted":count}))
        }
        "word__delete_blocks" => {
            let a: Delete = args(v)?;
            let ids: HashSet<_> = a.block_ids.iter().map(String::as_str).collect();
            let count = d.blocks.iter().filter(|b| ids.contains(b.id())).count();
            ensure!(count == ids.len(), "one or more block IDs were not found");
            d.blocks.retain(|b| !ids.contains(b.id()));
            save(&file, &d, true)?;
            Ok(json!({"deleted":count}))
        }
        "word__update_table_cell" => {
            let a: Cell = args(v)?;
            let blocks = ops::table_cell(&mut d, &a.table_id, a.row, a.col)?;
            let first = blocks
                .first_mut()
                .and_then(Block::runs_mut)
                .context("no editable paragraph in cell")?;
            *first = runs(first, a.text, a.runs)?;
            save(&file, &d, true)?;
            Ok(json!({"updated":true}))
        }
        "word__search_replace" => {
            let a: Search = args(v)?;
            let count = ops::replace(
                &mut d,
                &a.query,
                &a.replacement,
                a.case_sensitive,
                a.dry_run,
            )?;
            if count > 0 && !a.dry_run {
                save(&file, &d, true)?;
            }
            Ok(json!({"matches":count,"dry_run":a.dry_run}))
        }
        _ => unreachable!(),
    }
}
fn page<T: Serialize>(items: &[T], a: &ReadArgs, key: &str, mut data: Value) -> Result<Value> {
    let start = a.start_index;
    let count = items.len();
    ensure!(
        a.limit > 0 && a.limit <= 500 && start <= count,
        "invalid page range (limit 1..500)"
    );
    let mut array = Vec::new();
    let mut size = 0;
    let mut next = start;
    data["total"] = json!(count);
    data["fragment"] = Value::Null;
    for item in items.iter().skip(start).take(a.limit) {
        let serialized = serde_json::to_string(item)?;
        if array.is_empty() && (serialized.len() + 2 > PAGE || a.fragment_offset > 0) {
            let from = a.fragment_offset;
            ensure!(
                from < serialized.len() && serialized.is_char_boundary(from),
                "invalid fragment_offset"
            );
            let mut end = (from + PAGE / 3).min(serialized.len());
            while !serialized.is_char_boundary(end) {
                end -= 1;
            }
            data["fragment"] = json!({"index":start,"encoding":"json-text","offset":from,"text":&serialized[from..end]});
            if end < serialized.len() {
                data["next_fragment_offset"] = json!(end);
            } else {
                next += 1;
            }
            break;
        }
        if size + serialized.len() + 2 > PAGE {
            break;
        }
        size += serialized.len() + 2;
        array.push(serde_json::from_str(&serialized)?);
        next += 1;
    }
    ensure!(
        start < count || a.fragment_offset == 0,
        "fragment_offset has no item"
    );
    data[key] = Value::Array(array);
    data["next_index"] = if next < count {
        json!(next)
    } else {
        Value::Null
    };
    Ok(data)
}
