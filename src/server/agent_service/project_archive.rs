use super::{AgentServiceState, workspace_editor::resolve_task_roots};
use crate::engineering::archive::{self, Text};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use calamine::Reader;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Cursor,
    path::{Path as FsPath, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scan {
    folder: String,
}

fn folder(root: &FsPath, rel: &str) -> Result<PathBuf> {
    let mut dir = root.to_owned();
    if rel.is_empty() {
        return Ok(dir);
    }
    for name in rel.split(['\\', '/']) {
        ensure!(
            !name.is_empty()
                && !name.starts_with('.')
                && !name.contains(':')
                && !matches!(name, "target" | "node_modules" | "__pycache__"),
            "请选择项目内的资料目录"
        );
        dir.push(name);
        ensure!(dir.symlink_metadata()?.is_dir(), "目录不可用");
    }
    Ok(dir)
}
fn word(block: &rust_docx::ast::Block) -> String {
    match block {
        rust_docx::ast::Block::Table { rows, .. } => rows
            .iter()
            .map(|r| {
                r.cells
                    .iter()
                    .map(|c| c.blocks.iter().map(word).collect::<Vec<_>>().join(" "))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => block.runs().map(rust_docx::ops::text).unwrap_or_default(),
    }
}
fn workbook(bytes: &[u8], out: &mut Text) -> Result<()> {
    let mut book = calamine::open_workbook_auto_from_rs(Cursor::new(bytes))?;
    for sheet in book.sheet_names() {
        let data = book.worksheet_range(&sheet)?;
        let formulas = book.worksheet_formula(&sheet)?;
        let (r0, c0) = data.start().unwrap_or_default();
        let mut headers = BTreeMap::<usize, String>::new();
        for (row, cells) in data.rows().enumerate() {
            let r = r0 + row as u32;
            let values: BTreeMap<_, _> = cells
                .iter()
                .enumerate()
                .filter_map(|(c, v)| {
                    if formulas
                        .get_value((r, c0 + c as u32))
                        .is_some_and(|f| !f.is_empty())
                    {
                        return None;
                    }
                    let val = v.to_string().trim().to_owned();
                    (!val.is_empty()).then_some((c, val))
                })
                .collect();
            if values.is_empty() {
                continue;
            }
            let is_part = |s: &String| {
                matches!(
                    s.as_str(),
                    "部位" | "工区" | "工程部位" | "施工部位" | "项目"
                )
            };
            if values.values().any(is_part) {
                headers = values;
                continue;
            }
            out.push(
                format!("{sheet} · 第 {} 行", r + 1),
                &values.values().cloned().collect::<Vec<_>>().join(" "),
            )?;
            let Some(part) = headers
                .iter()
                .find(|(_, s)| is_part(s))
                .and_then(|(c, _)| values.get(c))
            else {
                continue;
            };
            for (c, v) in &values {
                let Some((name, u)) = headers.get(c).and_then(|h| h.split_once(['(', '（']))
                else {
                    continue;
                };
                if v.parse::<f64>().is_err() {
                    continue;
                }
                let unit = u.trim_end_matches([')', '）']);
                out.push(
                    format!("{sheet} · 第 {} 行第 {} 列", r + 1, c0 + *c as u32 + 1),
                    &format!("部位：{part} {name} {v}{unit}"),
                )?;
            }
        }
    }
    Ok(())
}
// Poppler preserves runs that otherwise split a quantity across font changes.
// Feed the exact bytes hashed by the scanner, never a user-provided command path.
async fn pdf_layout(bytes: &[u8]) -> Result<Text> {
    use std::{process::Stdio, time::Duration};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut child = tokio::process::Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().context("PDF 输入不可用")?;
    let mut output = child
        .stdout
        .take()
        .context("PDF 输出不可用")?
        .take(16 * 1024 * 1024 + 1);
    let mut text = String::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        tokio::try_join!(
            async move { input.write_all(bytes).await },
            output.read_to_string(&mut text)
        )?;
        ensure!(text.len() <= 16 * 1024 * 1024, "PDF 文字过多");
        ensure!(child.wait().await?.success(), "PDF 文字提取失败");
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let mut out = Text::default();
    for (index, page) in text.split_terminator('\u{c}').enumerate() {
        let page_no = index + 1;
        if page.trim().is_empty() {
            out.warnings
                .push(format!("第 {page_no} 页没有可读文字，请核对扫描件"));
        }
        for line in page.lines() {
            out.push(format!("第 {page_no} 页"), line)?;
        }
    }
    ensure!(!out.lines.is_empty(), "PDF 没有文字层");
    Ok(out)
}

pub(super) fn extract(root: &FsPath, rel: &str, ext: &str, bytes: &[u8]) -> Result<Text> {
    let mut out = Text::default();
    match ext {
        "dxf" | "dwg" => {
            return tokio::runtime::Handle::current().block_on(archive::cad_text(root, rel));
        }
        "xlsx" | "xls" => workbook(bytes, &mut out)?,
        "pdf" => {
            if let Ok(layout) = tokio::runtime::Handle::current().block_on(pdf_layout(bytes)) {
                return Ok(layout);
            }
            let doc = lopdf::Document::load_mem(bytes)?;
            for page in doc.get_pages().into_keys() {
                match doc.extract_text(&[page]) {
                    Ok(s) if !s.trim().is_empty() => {
                        for l in s.lines() {
                            out.push(format!("第 {page} 页"), l)?
                        }
                    }
                    _ => out
                        .warnings
                        .push(format!("第 {page} 页没有可读文字，请核对扫描件")),
                }
            }
        }
        "docx" => {
            let doc = rust_docx::ooxml::parse(bytes)?;
            for (i, block) in doc.blocks.iter().enumerate() {
                for l in word(block).lines() {
                    out.push(format!("正文第 {} 段", i + 1), l)?;
                }
            }
        }
        _ => {
            for (i, l) in std::str::from_utf8(bytes)?.lines().enumerate() {
                out.push(format!("第 {} 行", i + 1), l)?;
            }
        }
    }
    Ok(out)
}

pub(crate) fn refresh(root: &FsPath) -> Result<Value> {
    let archive = archive::scan(root, root, extract, &AtomicBool::new(false))?;
    Ok(json!({"ok":true,"archive":archive.query(root,""),"professionalApproval":false}))
}

fn run(store: &FsPath, id: &str, request: Option<Scan>) -> Result<Value> {
    let (root, _, allowed) =
        resolve_task_roots(store, id, true).map_err(|e| anyhow::anyhow!("{}", e.message))?;
    ensure!(allowed, "当前会话无法访问工程资料");
    let path = crate::tools::file_edit::display_path(&root);
    let data = match request {
        None => archive::load(&root)?,
        Some(input) => {
            let dir = folder(&root, input.folder.trim()).context("请输入项目内有效的相对目录")?;
            archive::scan(&root, &dir, extract, &AtomicBool::new(false))?
        }
    };
    Ok(json!({"root":path,"archive":data}))
}
async fn respond(state: AgentServiceState, id: String, request: Option<Scan>) -> Response {
    let store = state.workspace.root().to_path_buf();
    match tokio::task::spawn_blocking(move || run(&store, &id, request)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":e.to_string()})),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":"建档中断，请重新扫描"})),
        )
            .into_response(),
    }
}
pub async fn load(State(state): State<AgentServiceState>, Path(id): Path<String>) -> Response {
    respond(state, id, None).await
}
pub async fn scan(
    State(state): State<AgentServiceState>,
    Path(id): Path<String>,
    Json(request): Json<Scan>,
) -> Response {
    respond(state, id, Some(request)).await
}
