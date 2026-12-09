use anyhow::{bail, ensure, Context, Result};
use lopdf::{Document, Object, ObjectId};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

pub(crate) fn inherited(doc: &Document, mut id: ObjectId, key: &[u8]) -> Option<Object> {
    for _ in 0..128 {
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(value) = dict.get(key) {
            return Some(value.clone());
        }
        id = dict.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

pub(crate) fn resolve<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Object> {
    doc.dereference(obj).ok().map(|(_, object)| object)
}

pub(crate) fn rotation(doc: &Document, id: ObjectId) -> i64 {
    inherited(doc, id, b"Rotate")
        .and_then(|v| resolve(doc, &v)?.as_i64().ok())
        .unwrap_or(0)
        .rem_euclid(360)
}

pub(crate) fn decode(obj: &Object) -> Option<String> {
    lopdf::decode_text_string(obj).ok()
}

#[derive(Debug, Serialize)]
pub struct PageInfo {
    pub page: u32,
    pub width: f32,
    pub height: f32,
    pub rotation: i64,
}
#[derive(Debug, Serialize)]
pub struct Outline {
    pub title: String,
    pub page: Option<u32>,
    pub children: Vec<Outline>,
}
#[derive(Debug, Serialize)]
pub struct Inspection {
    pub page_count: u32,
    pub title: Option<String>,
    pub author: Option<String>,
    pub pages: Vec<PageInfo>,
    pub outline: Vec<Outline>,
}

fn outline_chain(
    doc: &Document,
    mut link: Option<ObjectId>,
    pages: &HashMap<ObjectId, u32>,
    names: &HashMap<Vec<u8>, ObjectId>,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
) -> Vec<Outline> {
    let mut output = vec![];
    while let Some(id) = link {
        if depth >= 64 || !seen.insert(id) {
            break;
        }
        let Ok(item) = doc.get_dictionary(id) else {
            break;
        };
        let dest = item
            .get(b"Dest")
            .ok()
            .or_else(|| {
                item.get_deref(b"A", doc)
                    .ok()?
                    .as_dict()
                    .ok()?
                    .get(b"D")
                    .ok()
            })
            .and_then(|v| resolve(doc, v));
        let page = dest
            .and_then(|v| match v {
                Object::Array(a) => a.first()?.as_reference().ok(),
                Object::Name(key) | Object::String(key, _) => names.get(key).copied(),
                _ => None,
            })
            .and_then(|id| pages.get(&id).copied());
        let children = outline_chain(
            doc,
            item.get(b"First").ok().and_then(|v| v.as_reference().ok()),
            pages,
            names,
            seen,
            depth + 1,
        );
        output.push(Outline {
            title: item
                .get_deref(b"Title", doc)
                .ok()
                .and_then(decode)
                .unwrap_or_default(),
            page,
            children,
        });
        link = item.get(b"Next").ok().and_then(|v| v.as_reference().ok());
    }
    output
}

fn named_pages(doc: &Document) -> HashMap<Vec<u8>, ObjectId> {
    fn target(doc: &Document, value: &Object) -> Option<ObjectId> {
        let value = resolve(doc, value)?;
        let a = if let Ok(d) = value.as_dict() {
            d.get_deref(b"D", doc).ok()?.as_array().ok()?
        } else {
            value.as_array().ok()?
        };
        a.first()?.as_reference().ok()
    }
    let mut out = HashMap::new();
    let Ok(catalog) = doc.catalog() else {
        return out;
    };
    if let Ok(legacy) = catalog.get_deref(b"Dests", doc).and_then(Object::as_dict) {
        for (key, value) in legacy.iter() {
            if let Some(id) = target(doc, value) {
                out.insert(key.clone(), id);
            }
        }
    }
    let tree = catalog
        .get_deref(b"Names", doc)
        .ok()
        .and_then(|n| n.as_dict().ok()?.get(b"Dests").ok());
    let mut pending: Vec<_> = tree.into_iter().collect();
    let mut seen = HashSet::new();
    while let Some(item) = pending.pop() {
        if let Object::Reference(id) = item {
            if !seen.insert(*id) {
                continue;
            }
        }
        let Some(node) = resolve(doc, item).and_then(|v| v.as_dict().ok()) else {
            continue;
        };
        if let Ok(kids) = node.get_deref(b"Kids", doc).and_then(Object::as_array) {
            pending.extend(kids);
        }
        if let Ok(names) = node.get_deref(b"Names", doc).and_then(Object::as_array) {
            for pair in names.chunks_exact(2) {
                if let (Ok(key), Some(id)) = (pair[0].as_str(), target(doc, &pair[1])) {
                    out.insert(key.to_vec(), id);
                }
            }
        }
    }
    out
}

pub fn inspect(doc: &Document) -> Inspection {
    let pages = doc.get_pages();
    let info = |key| {
        doc.trailer
            .get_deref(b"Info", doc)
            .ok()?
            .as_dict()
            .ok()?
            .get_deref(key, doc)
            .ok()
            .and_then(decode)
    };
    let names = named_pages(doc);
    let first = doc
        .catalog()
        .ok()
        .and_then(|d| d.get_deref(b"Outlines", doc).ok())
        .and_then(|v| v.as_dict().ok())
        .and_then(|d| d.get(b"First").ok()?.as_reference().ok());
    let outline = outline_chain(
        doc,
        first,
        &pages.iter().map(|(&n, &id)| (id, n)).collect(),
        &names,
        &mut HashSet::new(),
        0,
    );
    let page_info = pages
        .iter()
        .map(|(&page, &id)| {
            let box_dims = |key| -> Option<(f32, f32)> {
                let value = inherited(doc, id, key)?;
                let v = resolve(doc, &value)?.as_array().ok()?;
                let coord = |i: usize| resolve(doc, v.get(i)?)?.as_float().ok();
                Some(((coord(2)? - coord(0)?).abs(), (coord(3)? - coord(1)?).abs()))
            };
            let (width, height) = box_dims(b"CropBox")
                .or_else(|| box_dims(b"MediaBox"))
                .unwrap_or_default();
            PageInfo {
                page,
                width,
                height,
                rotation: rotation(doc, id),
            }
        })
        .collect();
    Inspection {
        page_count: pages.len() as u32,
        title: info(b"Title"),
        author: info(b"Author"),
        pages: page_info,
        outline,
    }
}

#[derive(Debug, Serialize)]
pub struct TextPage {
    pub page: u32,
    pub text: String,
}
#[derive(Debug, Serialize)]
pub struct Reading {
    pub pages: Vec<TextPage>,
    pub next_page: Option<u32>,
    pub next_char_offset: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn pdftotext_page(pdf_path: &Path, page: u32) -> Option<String> {
    let page_str = page.to_string();
    let out = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8", "-f", &page_str, "-l", &page_str])
        .arg(pdf_path)
        .arg("-")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn pymupdf_page(pdf_path: &Path, page: u32) -> Option<String> {
    let script = "import fitz,sys; d=fitz.open(sys.argv[1]); print(d[int(sys.argv[2])-1].get_text('text'), end='')";
    for py in ["python3", "python"] {
        if let Ok(out) = Command::new(py)
            .args(["-c", script])
            .arg(pdf_path)
            .arg(page.to_string())
            .output()
        {
            if out.status.success() {
                return Some(String::from_utf8_lossy(&out.stdout).into_owned());
            }
        }
    }
    None
}

/// Extract text for a single 1-based page with resilient fallback when AutoCAD/Chinese
/// PDFs carry malformed `/ToUnicode` CMap streams that `lopdf` rejects.
pub(crate) fn extract_page_text_resilient(
    doc: &Document,
    pdf_path: Option<&Path>,
    page: u32,
) -> (String, Option<String>) {
    match doc.extract_text(&[page]) {
        Ok(text) => (text, None),
        Err(err) => {
            if let Some(path) = pdf_path {
                if let Some(text) = pdftotext_page(path, page) {
                    return (
                        text,
                        Some(format!(
                            "第 {page} 页字体 ToUnicode CMap 解析异常，已自动降级使用 pdftotext 提取。"
                        )),
                    );
                }
                if let Some(text) = pymupdf_page(path, page) {
                    return (
                        text,
                        Some(format!(
                            "第 {page} 页字体 ToUnicode CMap 解析异常，已自动降级使用 PyMuPDF 提取。"
                        )),
                    );
                }
            }
            (
                String::new(),
                Some(format!(
                    "第 {page} 页字体编码(ToUnicode CMap)无法解析（{err}）；文本层不可读，建议调用 pdf__render_pages 渲染为图片后进行视觉读取。"
                )),
            )
        }
    }
}

pub fn read_pages(
    doc: &Document,
    start: u32,
    end: Option<u32>,
    offset: usize,
    max_chars: usize,
) -> Result<Reading> {
    read_pages_with_path(doc, None, start, end, offset, max_chars)
}

pub fn read_pages_with_path(
    doc: &Document,
    pdf_path: Option<&Path>,
    start: u32,
    end: Option<u32>,
    offset: usize,
    max_chars: usize,
) -> Result<Reading> {
    let count = doc.get_pages().len() as u32;
    read_pages_core(count, start, end, offset, max_chars, |page| {
        extract_page_text_resilient(doc, pdf_path, page)
    })
}

pub fn read_pages_poppler(
    pdf_path: &Path,
    start: u32,
    end: Option<u32>,
    offset: usize,
    max_chars: usize,
) -> Result<Reading> {
    let count = poppler_page_count(pdf_path)?;
    read_pages_core(count, start, end, offset, max_chars, |page| {
        match pdftotext_page(pdf_path, page).or_else(|| pymupdf_page(pdf_path, page)) {
            Some(t) => (t, None),
            None => (
                String::new(),
                Some(format!(
                    "第 {page} 页文本提取失败，建议调用 pdf__render_pages 渲染为图片进行视觉读取。"
                )),
            ),
        }
    })
}

fn read_pages_core(
    count: u32,
    start: u32,
    end: Option<u32>,
    offset: usize,
    max_chars: usize,
    mut extractor: impl FnMut(u32) -> (String, Option<String>),
) -> Result<Reading> {
    let end = end.unwrap_or(count);
    ensure!(
        start >= 1 && start <= end && end <= count,
        "invalid page interval"
    );
    ensure!(max_chars > 0, "max_chars must be positive");
    let mut budget = max_chars.min(30_000);
    let mut result = Reading {
        pages: vec![],
        next_page: None,
        next_char_offset: 0,
        warnings: vec![],
    };
    for page in start..=end {
        if budget == 0 || result.pages.len() == 100 {
            result.next_page = Some(page);
            break;
        }
        let (text, warning) = extractor(page);
        if let Some(w) = warning {
            result.warnings.push(w);
        }
        let skip = if page == start { offset } else { 0 };
        let mut tail = text.chars().skip(skip);
        let piece: String = tail.by_ref().take(budget).collect();
        let consumed = piece.chars().count();
        budget -= consumed;
        result.pages.push(TextPage { page, text: piece });
        if tail.next().is_some() {
            result.next_page = Some(page);
            result.next_char_offset = skip + consumed;
            break;
        }
    }
    Ok(result)
}

#[derive(Debug, Serialize)]
pub struct Match {
    pub page: u32,
    pub excerpt: String,
    pub char_offset: usize,
}
#[derive(Debug, Serialize)]
pub struct Search {
    pub matches: Vec<Match>,
    pub next_page: Option<u32>,
    pub next_char_offset: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

pub fn search(
    doc: &Document,
    query: &str,
    sensitive: bool,
    start: u32,
    offset: usize,
    limit: usize,
) -> Result<Search> {
    search_with_path(doc, None, query, sensitive, start, offset, limit)
}

pub fn search_with_path(
    doc: &Document,
    pdf_path: Option<&Path>,
    query: &str,
    sensitive: bool,
    start: u32,
    offset: usize,
    limit: usize,
) -> Result<Search> {
    let count = doc.get_pages().len() as u32;
    search_core(count, query, sensitive, start, offset, limit, |page| {
        extract_page_text_resilient(doc, pdf_path, page)
    })
}

pub fn search_poppler(
    pdf_path: &Path,
    query: &str,
    sensitive: bool,
    start: u32,
    offset: usize,
    limit: usize,
) -> Result<Search> {
    let count = poppler_page_count(pdf_path)?;
    search_core(count, query, sensitive, start, offset, limit, |page| {
        match pdftotext_page(pdf_path, page).or_else(|| pymupdf_page(pdf_path, page)) {
            Some(t) => (t, None),
            None => (String::new(), None),
        }
    })
}

fn search_core(
    count: u32,
    query: &str,
    sensitive: bool,
    start: u32,
    offset: usize,
    limit: usize,
    mut extractor: impl FnMut(u32) -> (String, Option<String>),
) -> Result<Search> {
    ensure!(
        !query.trim().is_empty() && query.chars().count() <= 256,
        "query must contain 1–256 characters"
    );
    ensure!(
        start >= 1 && start <= count && limit > 0,
        "invalid search pagination"
    );
    let needle: String = if sensitive {
        query.to_owned()
    } else {
        query.chars().flat_map(char::to_lowercase).collect()
    };
    let mut result = Search {
        matches: vec![],
        next_page: None,
        next_char_offset: 0,
        warnings: vec![],
    };
    for page in start..=count {
        if page - start >= 100 {
            result.next_page = Some(page);
            break;
        }
        let (text, warning) = extractor(page);
        if let Some(w) = warning {
            result.warnings.push(w);
        }
        let mut hay = String::new();
        let mut map = Vec::new();
        let chars: Vec<_> = text.chars().collect();
        for (i, &c) in chars
            .iter()
            .enumerate()
            .skip(if page == start { offset } else { 0 })
        {
            if sensitive {
                map.resize(map.len() + c.len_utf8(), i);
                hay.push(c);
            } else {
                for folded in c.to_lowercase() {
                    map.resize(map.len() + folded.len_utf8(), i);
                    hay.push(folded);
                }
            }
        }
        for (pos, matched) in hay.match_indices(&needle) {
            let first = map[pos];
            if result.matches.len() >= limit.min(100) {
                result.next_page = Some(page);
                result.next_char_offset = first;
                return Ok(result);
            }
            let last = map[pos + matched.len() - 1];
            let excerpt = chars[first.saturating_sub(36)..(last + 37).min(chars.len())]
                .iter()
                .collect();
            result.matches.push(Match {
                page,
                excerpt,
                char_offset: first,
            });
        }
    }
    Ok(result)
}

fn poppler_info(pdf_path: &Path, range: Option<(u32, u32)>) -> Result<String> {
    let mut cmd = Command::new("pdfinfo");
    if let Some((f, l)) = range {
        cmd.args(["-f", &f.to_string(), "-l", &l.to_string()]);
    }
    let out = cmd
        .arg(pdf_path)
        .output()
        .context("cannot run pdfinfo; install poppler-utils")?;
    ensure!(out.status.success(), "pdfinfo failed to read PDF");
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn poppler_page_count(pdf_path: &Path) -> Result<u32> {
    let data = poppler_info(pdf_path, None)?;
    let count = data
        .lines()
        .find_map(|line| line.strip_prefix("Pages:")?.trim().parse::<u32>().ok())
        .context("cannot determine PDF page count")?;
    ensure!(count > 0, "PDF has no readable pages");
    Ok(count)
}

pub fn inspect_poppler_range(pdf_path: &Path, start: u32) -> Result<Inspection> {
    let meta_text = poppler_info(pdf_path, None)?;
    let mut count = None;
    let mut title = None;
    let mut author = None;
    for line in meta_text.lines() {
        if let Some(rest) = line.strip_prefix("Pages:") {
            count = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix("Title:") {
            let t = rest.trim();
            if !t.is_empty() {
                title = Some(t.to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("Author:") {
            let a = rest.trim();
            if !a.is_empty() {
                author = Some(a.to_owned());
            }
        }
    }
    let page_count = count.context("cannot determine PDF page count")?;
    ensure!(page_count > 0, "PDF has no readable pages");
    ensure!(start >= 1 && start <= page_count, "invalid start page");

    let end = start.saturating_add(499).min(page_count);
    let range_text = poppler_info(pdf_path, Some((start, end)))?;
    let mut page_dims: HashMap<u32, (f32, f32)> = HashMap::new();
    let mut page_rots: HashMap<u32, i64> = HashMap::new();
    for line in range_text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Page ") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(num_str) = parts.next() else {
            continue;
        };
        let Ok(pnum) = num_str.parse::<u32>() else {
            continue;
        };
        let Some(kind) = parts.next() else {
            continue;
        };
        if kind == "size:" {
            if let (Some(w_s), Some(_x), Some(h_s)) = (parts.next(), parts.next(), parts.next()) {
                if let (Ok(w), Ok(h)) = (w_s.parse::<f32>(), h_s.parse::<f32>()) {
                    page_dims.insert(pnum, (w, h));
                }
            }
        } else if kind == "rot:" {
            if let Some(r_s) = parts.next() {
                if let Ok(r) = r_s.parse::<i64>() {
                    page_rots.insert(pnum, r.rem_euclid(360));
                }
            }
        }
    }
    let pages = (start..=end)
        .map(|p| {
            let (width, height) = page_dims.get(&p).copied().unwrap_or_default();
            let rotation = page_rots.get(&p).copied().unwrap_or(0);
            PageInfo {
                page: p,
                width,
                height,
                rotation,
            }
        })
        .collect();
    if end > page_count {
        bail!("invalid page range");
    }
    Ok(Inspection {
        page_count,
        title,
        author,
        pages,
        outline: Vec::new(),
    })
}
