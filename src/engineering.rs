use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
mod capture;
pub mod archive;
#[cfg(test)]
mod tests;
pub use capture::capture_plan;

const FILE: &str = ".quickagent-engineering.json";
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
pub struct Ledger {
    pub rows: Vec<Record>,
    pub citations: Vec<Citation>,
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Location {
    pub path: String,
    pub sha256: String,
    pub quote: String,
    pub line: usize,
    pub locator: String,
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Citation {
    pub target: Location,
    pub evidence: Value,
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Record {
    pub part: String,
    pub name: String,
    pub value: String,
    pub unit: String,
    pub revision: String,
    pub source: Location,
    pub uses: Vec<Usage>,
    pub reason: String,
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Usage {
    pub kind: String,
    pub target: Location,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Point {
    path: String,
    quote: String,
    #[serde(default)]
    line: usize,
    #[serde(default)]
    locator: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UseInput {
    kind: String,
    target: Point,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    part: String,
    name: String,
    value: String,
    unit: String,
    revision: String,
    source: Point,
    #[serde(default)]
    uses: Vec<UseInput>,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    previous_revision: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RefInput {
    target: Point,
    evidence_id: String,
}
fn clean(p: &Path) -> Result<PathBuf> {
    Ok(crate::tools::file_edit::strip_verbatim_prefix(
        &fs::canonicalize(p)?,
    ))
}
pub fn resolve(root: &Path, path: &str) -> Result<PathBuf> {
    let root = clean(root)?;
    let normalized = path.replace('\\', "/");
    ensure!(
        !normalized.contains("..") && !normalized.starts_with('/') && !normalized.contains(':'),
        "请使用工作区相对路径"
    );
    let p = clean(&root.join(normalized))?;
    ensure!(
        p.starts_with(&root) && p.is_file() && p != root.join(FILE),
        "资料不在当前工作区"
    );
    Ok(p)
}
fn local_file(root: &Path, path: &str) -> Result<(PathBuf, Vec<u8>)> {
    let p = resolve(root, path)?;
    crate::context::database::check_source_access(&p)?;
    ensure!(
        p.metadata()?.len() <= 64 * 1024 * 1024,
        "文件超过 64 MB，请提供摘录文件"
    );
    Ok((p.clone(), fs::read(p)?))
}
impl Point {
    fn locate(self, root: &Path, source: bool) -> Result<Location> {
        ensure!(
            !self.quote.trim().is_empty() && self.quote.len() <= 16384,
            "缺少可核对的原文或摘录过长"
        );
        let (p, bytes) = local_file(root, &self.path)?;
        let path = p
            .strip_prefix(clean(root)?)?
            .to_string_lossy()
            .replace('\\', "/");
        let binary = matches!(
            p.extension()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str(),
            "dwg" | "dxf" | "pdf" | "xlsx" | "xls" | "docx" | "png" | "jpg" | "jpeg"
        );
        let line = if binary {
            ensure!(
                source && !self.locator.trim().is_empty(),
                "图纸或表格必须注明图号、页码或单元格，正文请使用文本稿"
            );
            0
        } else {
            let text = std::str::from_utf8(&bytes)?;
            let mut found = text
                .match_indices(&self.quote)
                .map(|(i, _)| 1 + text[..i].bytes().filter(|b| *b == b'\n').count())
                .filter(|i| self.line == 0 || *i == self.line);
            let pos = found.next().context("文件中找不到指定原文")?;
            ensure!(
                found.next().is_none(),
                "原文重复，请指定行号或提供更多上下文"
            );
            pos
        };
        Ok(Location {
            path,
            sha256: digest(&bytes),
            quote: self.quote,
            line,
            locator: self.locator,
        })
    }
}
impl Location {
    pub fn current(&self, root: &Path) -> bool {
        local_file(root, &self.path).is_ok_and(|(_, bytes)| digest(&bytes) == self.sha256)
    }
}
impl Record {
    pub fn previous<'a>(&self, rows: &'a [Record]) -> Option<&'a Record> {
        rows.iter()
            .take_while(|r| *r != self)
            .filter(|r| r.part == self.part && r.name == self.name)
            .last()
    }
    pub fn summary(&self, rows: &[Record]) -> String {
        let before = self
            .previous(rows)
            .map(|r| format!("{}{} ({}) → ", r.value, r.unit, r.revision))
            .unwrap_or_default();
        format!(
            "{} · {}　{}{}{} ({})",
            self.part, self.name, before, self.value, self.unit, self.revision
        )
    }
}
fn ledger_path(root: &Path) -> Result<PathBuf> {
    let path = clean(root)?.join(FILE);
    if let Ok(m) = fs::symlink_metadata(&path) {
        ensure!(m.is_file(), "台账路径无效");
    }
    Ok(path)
}
pub fn read(root: &Path) -> Result<Ledger> {
    let path = ledger_path(root)?;
    match fs::File::open(path) {
        Ok(f) => {
            ensure!(f.metadata()?.len() <= 16 * 1024 * 1024, "台账过大");
            Ok(serde_json::from_reader(f)?)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Ledger::default()),
        Err(e) => Err(e.into()),
    }
}
type Cache = VecDeque<(PathBuf, String, Value)>;
fn cache() -> &'static Mutex<Cache> {
    static HITS: OnceLock<Mutex<Cache>> = OnceLock::new();
    HITS.get_or_init(Default::default)
}
// Keep retrieved candidates in memory only. A citation requires a real target in a saved document.
pub(crate) fn remember(root: &Path, result: &mut Value) -> Result<()> {
    if result["ok"] != true || result["evidence_status"] == "blocked" {
        return Ok(());
    }
    let root = clean(root)?;
    let meta = json!({"ok":true,"base_url":result["base_url"],"evidence_status":result["evidence_status"],
        "verification_incomplete":result["verification_incomplete"],"block_auto_signoff":result["block_auto_signoff"]});
    let mut hits = cache().lock().unwrap_or_else(|e| e.into_inner());
    for item in result["text_matches"].as_array_mut().into_iter().flatten() {
        if item["retrieval_enabled"] == false
            || matches!(
                item["norm_status"].as_str(),
                Some("abolished" | "superseded")
            )
            || ["doc_id", "chunk_id", "snippet"]
                .iter()
                .any(|k| item[k].as_str().is_none_or(|s| s.trim().is_empty()))
        {
            continue;
        }
        let mut evidence = meta.clone();
        evidence["text_matches"] = json!([item]);
        let id = digest(&serde_json::to_vec(&evidence)?);
        hits.retain(|(p, k, _)| p != &root || k != &id);
        hits.push_back((root.clone(), id.clone(), evidence));
        item["evidence_id"] = json!(id);
        if hits.len() > 512 {
            hits.pop_front();
        }
    }
    Ok(())
}
fn snapshot(root: &Path, id: &str) -> Result<Value> {
    let root = clean(root)?;
    cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(p, k, _)| p == &root && k == id)
        .map(|(_, _, v)| v.clone())
        .context("依据未在当前工作区检索或已过期，请重新检索")
}
pub fn review(root: &Path, args: Value) -> Result<Value> {
    let action = args["action"].as_str().context("缺少 action")?;
    if action == "workflow" {
        return Ok(
            json!({"skill":include_str!("server/builtin_plugins/eng_14ju/design-change-review/SKILL.md")}),
        );
    }
    if action == "query" {
        let book = read(root)?;
        let q = args["query"].as_str().unwrap_or("").trim();
        let rows:Vec<_>=book.rows.iter().filter(|r|serde_json::to_string(r).is_ok_and(|s|s.contains(q))).map(|r|{
            let stale:Vec<_>=std::iter::once(&r.source).chain(r.uses.iter().map(|u|&u.target)).filter(|l|!l.current(root)).map(|l|&l.path).collect();
            let evidence:Vec<_>=book.citations.iter().filter(|c|r.uses.iter().any(|u|u.target==c.target)).collect();
            json!({"summary":r.summary(&book.rows),"record":r,"needs_recheck":stale,"evidence":evidence})
        }).collect();
        let refs: Vec<_> = book
            .citations
            .iter()
            .filter(|c| c.target.path.contains(q) || c.target.quote.contains(q))
            .collect();
        let archive=archive::load(root)?.query(root,q);
        return Ok(json!({"ok":true,"records":rows,"citations":refs,"archive":archive,"professionalApproval":false}));
    }
    ensure!(action == "record", "未知操作");
    let path = ledger_path(root)?;
    let lock = path.with_extension("lock");
    ensure!(!lock.is_symlink(), "台账锁路径无效");
    let guard = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock)?;
    guard.try_lock().map_err(std::io::Error::from)?;
    let mut book = read(root)?;
    let old = book.clone();
    let params: Vec<Input> =
        serde_json::from_value(args.get("parameters").cloned().unwrap_or(json!([])))?;
    let refs: Vec<RefInput> =
        serde_json::from_value(args.get("citations").cloned().unwrap_or(json!([])))?;
    ensure!(!params.is_empty() || !refs.is_empty(), "未提供参数或依据");
    let mut impacts = vec![];
    for c in refs {
        let target = c.target.locate(root, false)?;
        let evidence = snapshot(root, &c.evidence_id)?;
        let c = Citation { target, evidence };
        if !book.citations.contains(&c) {
            book.citations.push(c);
        }
    }
    for input in params {
        ensure!(
            [
                &input.part,
                &input.name,
                &input.revision,
                &input.value,
                &input.unit
            ]
            .iter()
            .all(|v| !v.trim().is_empty() && v.trim() == v.as_str()),
            "部位、名称、取值、单位和版本须明确"
        );
        let source = input.source.locate(root, true)?;
        ensure!(
            source.quote.match_indices(&input.value).any(|(i, _)| {
                let numeric = |ch: char| ch.is_ascii_digit() || ch == '.';
                !source.quote[..i].ends_with(numeric)
                    && !source.quote[i + input.value.len()..].starts_with(numeric)
            }),
            "来源摘录未包含完整参数值"
        );
        let mut uses = vec![];
        for u in input.uses {
            ensure!(
                matches!(
                    u.kind.as_str(),
                    "方案" | "计算书" | "图纸" | "交底" | "现场"
                ),
                "未知用途"
            );
            let target = u.target.locate(root, u.kind != "方案")?;
            let usage = Usage {
                kind: u.kind,
                target,
            };
            if !uses.contains(&usage) {
                uses.push(usage)
            }
        }
        let mut row = Record {
            part: input.part,
            name: input.name,
            value: input.value,
            unit: input.unit,
            revision: input.revision,
            reason: input.reason,
            source,
            uses,
        };
        let mut related = book
            .rows
            .iter()
            .rev()
            .filter(|r| r.part == row.part && r.name == row.name);
        if let Some(prev) = related.next() {
            if row.revision == prev.revision {
                ensure!(
                    row.value == prev.value && row.unit == prev.unit && row.source == prev.source,
                    "同版参数冲突，需核对来源并另登记版本"
                );
            } else {
                ensure!(
                    !related.any(|r| r.revision == row.revision),
                    "已有同名历史版本"
                );
                ensure!(
                    prev.revision == input.previous_revision && !row.reason.trim().is_empty(),
                    "须核对上一版并说明变更原因"
                );
            }
            for u in &prev.uses {
                if !row.uses.iter().any(|new| {
                    new.kind == u.kind
                        && new.target.path == u.target.path
                        && new.target.line == u.target.line
                        && new.target.locator == u.target.locator
                }) {
                    row.uses.push(u.clone());
                }
            }
            if row.revision == prev.revision {
                let last = book
                    .rows
                    .iter_mut()
                    .rev()
                    .find(|r| r.part == row.part && r.name == row.name)
                    .unwrap();
                for u in row.uses {
                    if !last.uses.contains(&u) {
                        last.uses.push(u);
                    }
                }
                continue;
            }
            impacts.push(json!({"change":row.summary(&book.rows),"review":row.uses,"recalculate":row.uses.iter().any(|u|u.kind=="计算书"),"missing_usage":row.uses.is_empty()}));
        } else if !input.previous_revision.is_empty() {
            bail!("未找到上一版，请先登记原图")
        }
        book.rows.push(row);
    }
    if book != old {
        let bytes = serde_json::to_vec_pretty(&book)?;
        ensure!(bytes.len() <= 16 * 1024 * 1024, "台账超过容量限制");
        let mut f = tempfile::NamedTempFile::new_in(root)?;
        std::io::Write::write_all(&mut f, &bytes)?;
        f.as_file().sync_all()?;
        f.persist(path)?;
    }
    Ok(
        json!({"ok":true,"added_citations":book.citations.len()-old.citations.len(),"added_versions":book.rows.len()-old.rows.len(),"impacts":impacts,"professionalApproval":false}),
    )
}
