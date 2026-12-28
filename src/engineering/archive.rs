use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
mod extract;

const INDEX: &str = ".quickagent-archive.json";
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Archive {
    pub files: Vec<Document>,
    pub issues: Vec<String>,
    pub links: Vec<Group>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Document {
    pub path: String,
    pub sha256: String,
    pub kind: String,
    pub number: String,
    pub revision: String,
    pub duplicate: String,
    pub facts: Vec<Fact>,
    pub warnings: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Fact {
    pub part: String,
    pub name: String,
    pub value: String,
    pub unit: String,
    pub quote: String,
    pub locator: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Group {
    pub part: String,
    pub name: String,
    pub members: Vec<(usize, usize)>,
    pub mismatch: bool,
}
#[derive(Default)]
pub struct Text {
    pub lines: Vec<(String, String)>,
    pub warnings: Vec<String>,
}
impl Text {
    pub fn push(&mut self, at: String, text: &str) -> Result<()> {
        ensure!(self.lines.len() < 100_000, "超过十万行，请拆分资料");
        if !text.trim().is_empty() {
            if text.len() > 8192 {
                if !self.warnings.iter().any(|w| w.contains("长行")) {
                    self.warnings.push("长行已跳过".into())
                }
            } else {
                self.lines.push((at, text.trim().to_owned()));
            }
        }
        Ok(())
    }
}
pub async fn cad_text(root: &Path, rel: &str) -> Result<Text> {
    let file = resolve(root, rel)?;
    let workspace = Arc::new(crate::tools::Workspace::new(root.to_path_buf())?);
    let result = crate::server::builtin_plugins::eng_14ju::execute_cadpeek_extract(
        workspace,
        json!({"path":crate::tools::file_edit::display_path(&file),"full":true,"timeout_secs":40}),
    )
    .await?;
    let drawing = &result["drawings"][0];
    let mut out = Text::default();
    for (key, label) in [
        ("drawing_no", "图号"),
        ("drawing_number", "图号"),
        ("revision", "版次"),
        ("version", "版次"),
        ("drawing_name", "图名"),
    ] {
        if let Some(s) = drawing["title_block"][key].as_str() {
            out.push("图签".into(), &format!("{label} {s}"))?;
        }
    }
    let mut primary = BTreeSet::new();
    for field in ["texts", "design_notes", "callout_clusters"] {
        for (i, t) in drawing[field].as_array().into_iter().flatten().enumerate() {
            if let Some(s) = t
                .as_str()
                .or_else(|| t["text"].as_str())
                .or_else(|| t["content"].as_str())
            {
                for line in s.lines().map(str::trim) {
                    if field == "texts" {
                        primary.insert(line.to_owned());
                        out.push(format!("图中文字 {}", i + 1), line)?;
                    } else if primary.insert(line.to_owned()) {
                        out.push(format!("图纸说明 {}", i + 1), line)?;
                    }
                }
            }
        }
    }
    if drawing["needs_oda_fallback"] == true || drawing["texts_truncated"] == true {
        out.warnings.push("CAD 内容未完全读取，请核对原图".into());
    }
    Ok(out)
}
fn index_path(root: &Path) -> Result<PathBuf> {
    let path = clean(root)?.join(INDEX);
    if let Ok(m) = fs::symlink_metadata(&path) {
        ensure!(m.is_file(), "建档文件路径异常");
    }
    Ok(path)
}
pub fn load(root: &Path) -> Result<Archive> {
    let path = index_path(root)?;
    match fs::File::open(path) {
        Ok(f) => {
            ensure!(f.metadata()?.len() <= 32 * 1024 * 1024, "建档文件过大");
            let a: Archive = serde_json::from_reader(f)?;
            for g in &a.links {
                for &(i, j) in &g.members {
                    ensure!(
                        a.files.get(i).and_then(|f| f.facts.get(j)).is_some(),
                        "建档关联已损坏"
                    );
                }
            }
            Ok(a)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Archive::default()),
        Err(e) => Err(e.into()),
    }
}
impl Archive {
    pub fn query(&self, root: &Path, q: &str) -> Value {
        let mut versions = BTreeMap::new();
        let mut current = |f: &Document| {
            *versions.entry(f.path.clone()).or_insert_with(|| {
                local_file(root, &f.path).is_ok_and(|(_, b)| digest(&b) == f.sha256)
            })
        };
        let mut groups = Vec::new();
        for g in &self.links {
            if g.name.contains(q)
                || g.part.contains(q)
                || g.members.iter().any(|&(i, j)| {
                    let file = &self.files[i];
                    let fact = &file.facts[j];
                    [&file.path, &file.number, &file.revision, &file.kind, &fact.quote, &fact.locator]
                        .iter().any(|field| field.contains(q))
                })
            {
                let uses:Vec<_>=g.members.iter().take(24).map(|&(i,j)|{
                    let f=&self.files[i];
                    json!({"path":f.path,"kind":f.kind,"drawing":f.number,"revision":f.revision,"sha256":f.sha256,"current":current(f),"excerpt":f.facts[j]})
                }).collect();
                groups.push(json!({"part":g.part,"parameter":g.name,"different_values":g.mismatch,"count":g.members.len(),"uses":uses}));
                if groups.len() == 25 {
                    break;
                }
            }
        }
        let files:Vec<_>=self.files.iter().filter(|f|f.matches(q)).take(40).map(|f|{
            json!({"path":f.path,"kind":f.kind,"drawing":f.number,"revision":f.revision,"current":current(f),"warnings":f.warnings})
        }).collect();
        json!({"status":"待核实","file_count":self.files.len(),"files":files,"groups":groups,"issues":self.issues.iter().take(30).collect::<Vec<_>>(),"issue_count":self.issues.len()})
    }
    fn assemble(&mut self) {
        self.files.sort_by(|a, b| {
            (&a.number, &a.revision, &a.path).cmp(&(&b.number, &b.revision, &b.path))
        });
        let mut versions = BTreeMap::new();
        let mut hashes = BTreeMap::new();
        let mut sets = BTreeMap::<(String, String), Vec<(usize, usize)>>::new();
        for (i, f) in self.files.iter_mut().enumerate() {
            if !f.sha256.is_empty() {
                let first = hashes
                    .entry((
                        f.sha256.clone(),
                        f.kind.clone(),
                        f.number.clone(),
                        f.revision.clone(),
                        f.facts.iter().map(|v| v.part.clone()).collect::<Vec<_>>(),
                    ))
                    .or_insert_with(|| f.path.clone());
                if first != &f.path {
                    f.duplicate = first.clone();
                }
            }
            if f.kind == "图纸" {
                if f.number.is_empty() || f.revision.is_empty() {
                    f.warnings.push("图号或版次缺失".into());
                } else if let Some((hash, path)) = versions.insert(
                    (f.number.clone(), f.revision.clone()),
                    (f.sha256.clone(), f.path.clone()),
                ) && hash != f.sha256
                {
                    self.issues.push(format!(
                        "同图号同版内容不同 · {} {} · {} 与 {}",
                        f.number, f.revision, path, f.path
                    ));
                }
            }
            for w in &f.warnings {
                self.issues.push(format!("{} · {w}", f.path));
            }
            if !f.duplicate.is_empty() {
                continue;
            }
            for (j, v) in f.facts.iter().enumerate() {
                if v.part.is_empty() {
                    continue;
                }
                sets.entry((v.part.clone(), v.name.clone()))
                    .or_default()
                    .push((i, j));
            }
        }
        for ((part, name), members) in sets {
            let values: BTreeSet<_> = members
                .iter()
                .map(|&(i, j)| {
                    let v = &self.files[i].facts[j];
                    (&v.value, &v.unit)
                })
                .collect();
            let mismatch = values.len() > 1;
            if mismatch {
                self.issues
                    .push(format!("{part} · {name} · 取值或单位不同，核对版次与工况"));
            }
            self.links.push(Group {
                part,
                name,
                members,
                mismatch,
            });
        }
    }
}
impl Document {
    pub fn matches(&self, q: &str) -> bool {
        [&self.path, &self.number, &self.revision, &self.kind]
            .iter()
            .any(|s| s.contains(q))
            || self
                .facts
                .iter()
                .any(|v| v.name.contains(q) || v.part.contains(q) || v.quote.contains(q))
    }
}

pub fn site_status(root: &Path) -> Result<Value> {
    let root = clean(root)?;
    if !index_path(&root)?.is_file() {
        return Ok(json!({"indexed":false,"changes":[],"files":[]}));
    }
    let archive = load(&root)?;
    let relevant = |path: &str| {
        [
            "施工日志",
            "施工日记",
            "现场记录",
            "监测",
            "月报",
            "周报",
            "日报",
            "巡检",
            "实测",
            "现场反馈",
        ]
        .iter()
        .any(|s| path.contains(s))
    };
    let mut known: BTreeMap<_, _> = archive
        .files
        .iter()
        .filter(|d| relevant(&d.path))
        .map(|d| (d.path.as_str(), d.sha256.as_str()))
        .collect();
    let mut changes = vec![];
    let mut files = vec![];
    let mut incomplete = false;
    let mut remaining = 64 * 1024 * 1024u64;
    let walk = ignore::WalkBuilder::new(&root)
        .standard_filters(false)
        .hidden(true)
        .follow_links(false)
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some("target" | "node_modules" | "__pycache__")
            ) && !e.file_name().to_string_lossy().starts_with("~$")
        })
        .build();
    for (i, item) in walk.enumerate() {
        if i >= 12000 || files.len() >= 300 {
            incomplete = true;
            break;
        }
        let Ok(entry) = item else {
            incomplete = true;
            continue;
        };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry
            .path()
            .strip_prefix(&root)?
            .to_string_lossy()
            .replace('\\', "/");
        if !relevant(&path) {
            continue;
        }
        let baseline = known.remove(path.as_str());
        if crate::context::database::check_source_access(entry.path()).is_err() {
            incomplete = true;
            continue;
        }
        files.push(path.clone());
        let status = match baseline {
            None => "新增",
            Some("") => {
                incomplete = true;
                continue;
            }
            Some(hash) => {
                let Ok(meta) = entry.metadata() else {
                    incomplete = true;
                    continue;
                };
                if meta.len() > remaining {
                    incomplete = true;
                    continue;
                }
                remaining -= meta.len();
                let Ok((_, raw)) = local_file(&root, &path) else {
                    incomplete = true;
                    continue;
                };
                if digest(&raw) == hash {
                    continue;
                }
                "已更新"
            }
        };
        changes.push(json!({"path":path,"status":status}));
    }
    if !incomplete {
        for path in known.keys() {
            changes.push(json!({"path":path,"status":"未找到"}))
        }
    }
    files.sort();
    changes.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(json!({"indexed":true,"files":files,"changes":changes,"incomplete":incomplete}))
}

pub fn scan(
    root: &Path,
    selected: &Path,
    reader: impl Fn(&Path, &str, &str, &[u8]) -> Result<Text>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Archive> {
    let root = clean(root)?;
    let folder = clean(selected)?;
    ensure!(
        folder.starts_with(&root) && folder.is_dir(),
        "请先将该文件夹设为当前项目，或选择项目内的目录"
    );
    let path = index_path(&root)?;
    let lock = path.with_extension("lock");
    ensure!(!lock.is_symlink(), "建档锁路径异常");
    let guard = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock)?;
    guard
        .try_lock()
        .map_err(|_| anyhow::anyhow!("当前项目正在建档"))?;
    let old = load(&root)?;
    let check = || -> Result<()> {
        ensure!(
            !cancel.load(std::sync::atomic::Ordering::Relaxed),
            "已取消，原档案保留"
        );
        Ok(())
    };
    let mut archive = Archive::default();
    let walk = ignore::WalkBuilder::new(&folder)
        .standard_filters(false)
        .hidden(true)
        .follow_links(false)
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some("target" | "node_modules" | "__pycache__")
            ) && !e.file_name().to_string_lossy().starts_with("~$")
        })
        .build();
    for item in walk {
        check()?;
        let e = match item {
            Ok(e) => e,
            Err(err) => {
                archive.issues.push(format!("无法读取目录 · {err}"));
                continue;
            }
        };
        if !e.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        if e.file_name().to_string_lossy().starts_with(".quickagent-") {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(&root)?
            .to_string_lossy()
            .replace('\\', "/");
        let ext = e
            .path()
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut doc = Document {
            path: rel.clone(),
            ..Default::default()
        };
        let result = (|| -> Result<()> {
            ensure!(
                matches!(
                    ext.as_str(),
                    "docx" | "pdf" | "xlsx" | "xls" | "md" | "txt" | "dwg" | "dxf"
                ),
                "格式暂不支持"
            );
            let (_, bytes) = local_file(&root, &rel)?;
            doc.sha256 = digest(&bytes);
            let data = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                reader(&root, &rel, &ext, &bytes)
            }))
            .map_err(|_| anyhow::anyhow!("解析器异常"))??;
            ensure!(!data.lines.is_empty(), "未读到文字，请核对扫描件或图纸");
            extract::parse(&mut doc, data);
            Ok(())
        })();
        if let Err(err) = result {
            let msg = err.to_string();
            doc.warnings
                .push(if msg.chars().any(|c| ('一'..='龥').contains(&c)) {
                    msg
                } else {
                    match ext.as_str() {
                        "pdf" => "PDF 读取失败，请检查文件是否损坏或加密",
                        "dwg" | "dxf" => "CAD 读取失败，请核对图纸和解析器",
                        _ => "无法读取，请检查文件格式和权限",
                    }
                    .into()
                });
        }
        if doc.kind.is_empty() {
            doc.kind = extract::kind(&rel).into();
        }
        archive.files.push(doc);
        ensure!(
            archive.files.len() <= 10000,
            "超过一万份文件，请按资料目录分批建档"
        );
    }
    let prefix = folder.strip_prefix(&root)?;
    let existing: BTreeSet<_> = archive.files.iter().map(|d| d.path.clone()).collect();
    for mut f in old.files {
        if !Path::new(&f.path).starts_with(prefix) {
            f.duplicate.clear();
            f.warnings.retain(|w| w != "图号或版次缺失");
            archive.files.push(f);
        } else if !existing.contains(&f.path) {
            archive.issues.push(format!("原文件已移走 · {}", f.path));
        }
    }
    archive.assemble();
    let bytes = serde_json::to_vec(&archive)?;
    ensure!(bytes.len() <= 32 * 1024 * 1024, "建档结果过大，原档案保留");
    let mut tmp = tempfile::NamedTempFile::new_in(&root)?;
    std::io::Write::write_all(&mut tmp, &bytes)?;
    tmp.as_file().sync_all()?;
    check()?;
    tmp.persist(path)?;
    Ok(archive)
}
