use super::{AgentServiceState, project_archive, workspace_editor::resolve_task_roots};
use crate::{engineering as eng, tools::file_edit};
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path as FsPath, PathBuf},
};

#[derive(Default, Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    notes: Vec<Value>,
    #[serde(default)]
    history: Vec<Value>,
    #[serde(default)]
    revision: u64,
}

fn safe_file(root: &FsPath, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    if let Ok(m) = path.symlink_metadata() {
        ensure!(m.is_file(), "审阅记录路径异常");
    }
    Ok(path)
}
fn book(root: &FsPath) -> Result<Book> {
    let path = safe_file(root, ".quickagent-review.json")?;
    if !path.exists() {
        return Ok(Book::default());
    }
    ensure!(path.metadata()?.len() <= 16 * 1024 * 1024, "审阅记录过大");
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
pub(crate) fn check_unreviewed_write(path: &FsPath) -> Result<()> {
    let absolute = file_edit::strip_verbatim_prefix(path);
    let name = absolute
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    ensure!(
        !name.to_ascii_lowercase().starts_with(".quickagent-review"),
        "审阅记录请通过审阅面板更新"
    );
    if !editable(
        &absolute
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_lowercase(),
    ) {
        return Ok(());
    }
    for root in absolute.ancestors().skip(1) {
        if !root.join(".quickagent-review.json").is_file() {
            continue;
        }
        let rel = file_edit::display_relative_or_abs(root, &absolute);
        let locked = book(root)?.notes.into_iter().any(|n| {
            let saved = n["path"].as_str().unwrap_or_default().replace('\\', "/");
            n["kind"] == "锁定"
                && n["done"] == false
                && (saved == rel || (cfg!(windows) && saved.eq_ignore_ascii_case(&rel)))
        });
        ensure!(
            !locked,
            "文档包含锁定内容，请通过审阅面板局部修改或先解除锁定"
        );
    }
    Ok(())
}
fn save(root: &FsPath, b: &mut Book) -> Result<()> {
    b.revision += 1;
    let data = serde_json::to_vec(b)?;
    ensure!(data.len() <= 16 * 1024 * 1024, "审阅记录过大");
    let tmp = tempfile::NamedTempFile::new_in(root)?;
    fs::write(tmp.path(), data)?;
    tmp.persist(safe_file(root, ".quickagent-review.json")?)?;
    Ok(())
}
fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|x| !x.trim().is_empty())
        .with_context(|| format!("缺少字段 {key}"))
}
fn document(root: &FsPath, path: &str) -> Result<(PathBuf, Vec<u8>, String)> {
    let clean = path.replace('\\', "/");
    ensure!(
        !clean
            .split('/')
            .any(|p| p.is_empty() || p == ".." || p == "." || p.starts_with(".quickagent-")),
        "文件路径无效"
    );
    let mut at = root.to_owned();
    for part in clean.split('/') {
        at.push(part);
        ensure!(!at.symlink_metadata()?.is_symlink(), "不支持符号链接");
    }
    let p = eng::resolve(root, &clean)?;
    crate::context::database::check_source_access(&p)?;
    ensure!(p.metadata()?.len() <= 64 * 1024 * 1024, "文件超过 64 MB");
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let bytes = fs::read(&p)?;
    Ok((p, bytes, ext))
}
fn lines(root: &FsPath, path: &str, ext: &str, bytes: &[u8]) -> Result<Vec<(String, String)>> {
    if matches!(ext, "xlsx" | "xls") {
        return Ok(cells(bytes, false)?.lines);
    }
    Ok(project_archive::extract(root, path, ext, bytes)?.lines)
}

fn cells(bytes: &[u8], with_formulas: bool) -> Result<eng::archive::Text> {
    let mut data = eng::archive::Text::default();
    {
        use calamine::Reader;
        let mut book = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(bytes))?;
        for name in book.sheet_names() {
            let sheet = book.worksheet_range(&name)?;
            let formulas = if with_formulas {
                Some(book.worksheet_formula(&name)?)
            } else {
                None
            };
            let address = |row: u32, col: u32| {
                let mut x = col as usize + 1;
                let mut label = String::new();
                while x > 0 {
                    x -= 1;
                    label.insert(0, (b'A' + (x % 26) as u8) as char);
                    x /= 26;
                }
                format!("{name}!{label}{}", row + 1)
            };
            for (r, c, val) in sheet.used_cells() {
                let (row, col) = sheet.start().unwrap_or_default();
                let pos = (row + r as u32, col + c as u32);
                if formulas
                    .as_ref()
                    .and_then(|f| f.get_value(pos))
                    .is_some_and(|s| !s.is_empty())
                {
                    continue;
                }
                data.push(address(pos.0, pos.1), &val.to_string())?;
            }
            if let Some(f) = formulas {
                let (row, col) = f.start().unwrap_or_default();
                for (r, c, expr) in f.used_cells() {
                    let pos = (row + r as u32, col + c as u32);
                    let cached = sheet
                        .get_value(pos)
                        .map(ToString::to_string)
                        .unwrap_or_default();
                    let saved = if cached.is_empty() { "无" } else { &cached };
                    data.push(
                        address(pos.0, pos.1),
                        &format!("公式 {expr} · 缓存值 {saved}（未复算）"),
                    )?;
                }
            }
        }
    }
    Ok(data)
}
pub(crate) fn inspect(root: &FsPath, a: Value) -> Result<Value> {
    let mode = string(&a, "mode")?;
    let skill = super::engineering_skills::CATALOG.iter()
        .find(|skill| !skill.mode.is_empty() && skill.mode == mode).context("未知工程核查任务")?.body;
    let query = a["query"].as_str().unwrap_or("").trim();
    let mut result = if let Some(path) = a.get("path") {
        let path = path.as_str().context("需要相对路径")?;
        let (_, bytes, ext) = document(root, path)?;
        ensure!(
            matches!(
                ext.as_str(),
                "md" | "txt" | "markdown" | "mdx" | "pdf" | "docx" | "dwg" | "dxf" | "xls" | "xlsx"
            ),
            "不支持该文件格式"
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let text = if matches!(ext.as_str(), "xlsx" | "xls") {
            cells(&bytes, true)?
        } else {
            project_archive::extract(root, path, &ext, &bytes)?
        };
        let mut matches = text
            .lines
            .iter()
            .filter(|(at, s)| at.contains(query) || s.contains(query))
            .skip(offset)
            .peekable();
        let mut rows = Vec::new();
        let mut size = 0;
        while let Some((at, s)) = matches.peek() {
            if rows.len() >= 60 || size + s.len() > 24576 {
                break;
            }
            size += s.len();
            rows.push(json!({"locator":at,"quote":s}));
            matches.next();
        }
        let next = matches.peek().map(|_| offset + rows.len());
        json!({"ok":true,"path":path,"version":eng::digest(&bytes),"rows":rows,"warnings":text.warnings,"next_offset":next})
    } else {
        eng::review(root, json!({"action":"query","query":query}))?
    };
    result["mode"] = json!(mode);
    if mode == "现场核查" && a.get("path").is_none() {
        result["site"] = eng::archive::site_status(root)?;
    }
    result["skill"] = json!(skill);
    result["professionalApproval"] = json!(false);
    Ok(result)
}

fn editable(ext: &str) -> bool {
    matches!(ext, "md" | "txt" | "markdown" | "mdx" | "docx")
}
fn change(raw: &[u8], ext: &str, old: &str, new: &str) -> Result<Vec<u8>> {
    ensure!(editable(ext), "该格式仅支持审阅和引用");
    ensure!(
        !old.trim().is_empty() && old != new && new.len() <= 65536,
        "修改内容无效"
    );
    if ext == "docx" {
        let mut doc = rust_docx::ooxml::parse(raw)?;
        ensure!(
            rust_docx::ops::replace(&mut doc, old, new, true, false)? == 1,
            "Word 原文不唯一或跨段，需重新选择"
        );
        return rust_docx::ooxml::export(&doc);
    }
    let body = std::str::from_utf8(raw)?;
    let adjust = |s: &str| {
        if body.contains("\r\n") {
            s.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            s.to_owned()
        }
    };
    let target = adjust(old);
    ensure!(
        body.matches(&target).count() == 1,
        "原文已变化或重复，请扩大选择范围"
    );
    Ok(body.replacen(&target, &adjust(new), 1).into_bytes())
}
fn backup(root: &FsPath, data: &[u8]) -> Result<String> {
    let key = eng::digest(data);
    let path = safe_file(root, &format!(".quickagent-review-{key}.bak"))?;
    if !path.exists() {
        let tmp = tempfile::NamedTempFile::new_in(root)?;
        fs::write(tmp.path(), data)?;
        tmp.persist_noclobber(path)?;
    }
    Ok(key)
}
fn previous(root: &FsPath, key: &str) -> Result<Vec<u8>> {
    ensure!(
        key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()),
        "历史版本无效"
    );
    let raw = fs::read(safe_file(root, &format!(".quickagent-review-{key}.bak"))?)?;
    ensure!(eng::digest(&raw) == key, "历史文件校验失败");
    Ok(raw)
}
fn run(store: &FsPath, id: &str, a: Value) -> Result<Value> {
    let (root, _, allowed) =
        resolve_task_roots(store, id, true).map_err(|e| anyhow::anyhow!("{}", e.message))?;
    ensure!(allowed, "无权访问");
    let root = file_edit::strip_verbatim_prefix(&root.canonicalize()?);
    let action = string(&a, "action")?;
    match action {
        "inspect" => return inspect(&root, a),
        "site_status" => return eng::archive::site_status(&root),
        "query" | "record" | "workflow" => return eng::review(&root, a),
        "capture" => return eng::capture_plan(&root, &root),
        "source" => return tokio::runtime::Handle::current().block_on(source(&a)),
        "read" => {
            let path = string(&a, "path")?;
            let (_, bytes, ext) = document(&root, path)?;
            let rows = lines(&root, path, &ext, &bytes)?;
            ensure!(
                serde_json::to_vec(&rows)?.len() <= 16 * 1024 * 1024,
                "摘录过大，请拆分文件"
            );
            return Ok(
                json!({"version":eng::digest(&bytes),"rows":rows,"editable":editable(&ext)}),
            );
        }
        "search" => {
            let q = string(&a, "query")?;
            let archive = eng::archive::load(&root)?;
            let mut paths: std::collections::BTreeSet<_> =
                archive.files.into_iter().map(|d| d.path).collect();
            for s in a["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                paths.insert(s.to_string());
            }
            let mut matches = vec![];
            let mut skipped = vec![];
            for path in paths {
                if matches.len() >= 300 {
                    break;
                }
                let result =
                    document(&root, &path).and_then(|(_, b, ext)| lines(&root, &path, &ext, &b));
                match result {
                    Ok(rows) => {
                        for (locator, quote) in rows {
                            if quote.contains(q) {
                                matches.push(json!({"path":path,"locator":locator,"quote":quote}));
                                if matches.len() == 300 {
                                    break;
                                }
                            }
                        }
                    }
                    Err(_) => skipped.push(path),
                }
            }
            return Ok(json!({"hits":matches,"skipped":skipped,"limited":matches.len()==300}));
        }
        _ => {}
    }
    let guard = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(safe_file(&root, ".quickagent-review.lock")?)?;
    guard
        .try_lock()
        .map_err(|_| anyhow::anyhow!("其他人正在保存，请稍后刷新"))?;
    let mut b = book(&root)?;
    if action == "list" {
        return Ok(serde_json::to_value(b)?);
    }
    ensure!(
        a["revision"].as_u64() == Some(b.revision),
        "审阅记录已更新，请刷新后重试"
    );
    if action == "note" {
        let mut note = a["note"].clone();
        note["path"] = json!(string(&note, "path")?.replace('\\', "/"));
        let path = string(&note, "path")?;
        let quote = string(&note, "quote")?;
        ensure!(quote.len() <= 16384, "请选择较短的片段");
        let (resolved, bytes, ext) = document(&root, path)?;
        let write_lock = file_edit::file_lock(&resolved);
        let _write_guard = write_lock.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            eng::digest(&fs::read(&resolved)?) == eng::digest(&bytes),
            "文件已变化，请重新选取"
        );
        ensure!(
            note["version"] == eng::digest(&bytes),
            "文件已变化，请重新选取"
        );
        let found = if editable(&ext) && ext != "docx" {
            std::str::from_utf8(&bytes)?
                .replace("\r\n", "\n")
                .contains(quote)
        } else {
            lines(&root, path, &ext, &bytes)?
                .iter()
                .any(|(_, s)| s.contains(quote))
        };
        ensure!(found, "原文不匹配，请从审阅文本中重新选择");
        ensure!(
            matches!(string(&note, "kind")?, "批注" | "锁定" | "待办" | "建议"),
            "未知审阅类型"
        );
        if note["kind"] == "锁定" {
            ensure!(editable(&ext), "只读文件无需锁定");
        }
        note["id"] = json!(super::uuid_like());
        note["done"] = json!(false);
        b.notes.push(note);
        save(&root, &mut b)?;
        return Ok(serde_json::to_value(b)?);
    } else {
        let key = string(&a, "id")?;
        if action == "status" || action == "edit" {
            let n = b
                .notes
                .iter_mut()
                .find(|n| n["id"] == key)
                .context("未找到意见")?;
            if action == "edit" {
                n["body"] = json!(string(&a, "body")?);
            } else {
                n["done"] = json!(a["done"].as_bool().context("缺少状态")?);
            }
        } else if action == "apply" || action == "undo" {
            let undo = action == "undo";
            let item = if undo {
                b.history.iter().find(|n| n["id"] == key)
            } else {
                b.notes
                    .iter()
                    .find(|n| n["id"] == key && n["done"] == false && n["kind"] != "锁定")
            }
            .context("建议已处理或版本不存在")?
            .clone();
            let path = string(&item, "path")?;
            let (p, bytes, ext) = document(&root, path)?;
            ensure!(editable(&ext), "文件仅支持审阅");
            let base = eng::digest(&bytes);
            let expected = if undo {
                &item["after"]
            } else {
                &item["version"]
            };
            ensure!(*expected == base, "原件已更新，不能覆盖，请重新核对");
            let new = if undo {
                previous(&root, string(&item, "before")?)?
            } else {
                change(
                    &bytes,
                    &ext,
                    string(&item, "quote")?,
                    a["replacement"].as_str().context("缺少修订")?,
                )?
            };
            let next = eng::digest(&new);
            let locked = |n: &Value| n["path"] == path && n["kind"] == "锁定" && n["done"] == false;
            for n in b.notes.iter().filter(|n| locked(n)) {
                ensure!(
                    n["version"] == base && !undo,
                    "文件有锁定内容，请核对后解除锁定"
                );
                let q = string(n, "quote")?;
                let old = string(&item, "quote")?;
                ensure!(!old.contains(q) && !q.contains(old), "选区包含锁定内容");
                let count = |buf: &[u8]| -> Result<usize> {
                    Ok(lines(&root, path, &ext, buf)?
                        .iter()
                        .map(|(_, s)| s.matches(q).count())
                        .sum())
                };
                let c = count(&bytes)?;
                ensure!(c > 0 && c == count(&new)?, "修改会影响锁定内容");
            }
            ensure!(backup(&root, &bytes)? == base, "备份失败");
            let log = json!({"id":super::uuid_like(),"path":path,"before":base,"after":next,"old":if undo{&item["new"]}else{&item["quote"]},"new":if undo{&item["old"]}else{&a["replacement"]},"time":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis()});
            for n in &mut b.notes {
                if n["id"] == key {
                    n["done"] = json!(true)
                } else if n["path"] == path && n["version"] == base && n["done"] == false {
                    let q = string(n, "quote")?;
                    if locked(n)
                        || lines(&root, path, &ext, &new)?
                            .iter()
                            .filter(|(_, s)| s.contains(q))
                            .count()
                            == 1
                    {
                        n["version"] = json!(next)
                    }
                }
            }
            b.history.push(log);
            let lock = file_edit::file_lock(&p);
            let _held = lock.lock().map_err(|_| anyhow::anyhow!("文件正忙"))?;
            file_edit::commit_reviewed(&p, Some(&bytes), &new)?;
            if let Err(err) = save(&root, &mut b) {
                file_edit::commit_reviewed(&p, Some(&new), &bytes)
                    .context("保存记录失败，需核对文件和备份")?;
                return Err(err);
            }
            return Ok(serde_json::to_value(b)?);
        } else {
            bail!("未知操作")
        }
    }
    save(&root, &mut b)?;
    Ok(serde_json::to_value(b)?)
}
async fn source(a: &Value) -> Result<Value> {
    let base = ["RAG_V2_BASE_URL", "RAG_BASE_URL"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:9100".into());
    let base = base.trim_end_matches('/');
    ensure!(
        string(a, "base_url")?.trim_end_matches('/') == base,
        "知识库与记录不一致，仅显示快照"
    );
    let mut url = reqwest::Url::parse(base)?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url
                .host_str()
                .is_none_or(|h| !crate::server::builtin_plugins::eng_14ju::is_forbidden_rag_host(h))
            && url.username().is_empty()
            && url.password().is_none(),
        "知识库地址不可用"
    );
    let doc = string(a, "doc_id")?;
    let chunk = string(a, "chunk_id")?;
    for k in [doc, chunk] {
        ensure!(
            !matches!(k, "." | "..") && !k.contains(['/', '\\', '?', '#', '%']),
            "资料编号无效"
        );
    }
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("地址无效"))?
        .pop_if_empty()
        .extend(["api", "v1", "documents", doc, "chunks", chunk]);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut req = client.get(url);
    if let Some(k) = ["RAG_V2_API_KEY", "RAG_API_KEY"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|s| !s.trim().is_empty())
    {
        req = req.bearer_auth(k.trim())
    }
    let mut response = req
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("知识库连接失败，仅显示快照"))?
        .error_for_status()
        .context("知识库未返回可用原文")?;
    let mut raw = vec![];
    while let Some(bytes) = response.chunk().await? {
        ensure!(raw.len() + bytes.len() <= 4 * 1024 * 1024, "原文过大");
        raw.extend_from_slice(&bytes);
    }
    let data: Value = serde_json::from_slice(&raw)?;
    ensure!(
        data["doc_id"] == doc && data["chunk_id"] == chunk && data["retrieval_enabled"] == true,
        "片段不匹配或已停用"
    );
    Ok(
        json!({"text":string(&data,"content")?,"version":data["content_version"],"page":data["page_start"],"hash":data["content_hash"]}),
    )
}
pub async fn handle(
    State(state): State<AgentServiceState>,
    Path(id): Path<String>,
    Json(a): Json<Value>,
) -> Response {
    let store = state.workspace.root().to_owned();
    match tokio::task::spawn_blocking(move || run(&store, &id, a)).await {
        Ok(Ok(data)) => Json(data).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":e.to_string()})),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":"审阅中断，请刷新核对"})),
        )
            .into_response(),
    }
}
