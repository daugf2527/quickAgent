use crate::model::*;
use anyhow::{Context, Result, ensure};
use roxmltree::{Document, Node};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::Arc,
};
use zip::ZipArchive;

pub(crate) const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub(crate) const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(crate) const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const RP: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
pub(crate) const PRES: &str = "ppt/presentation.xml";
const MAX_XML: u64 = 12 * 1024 * 1024;
const MAX_PACKAGE: u64 = 160 * 1024 * 1024;

impl PptDeck {
    pub fn open(path: &Path) -> Result<Self> {
        let f = File::open(path)?;
        ensure!(f.metadata()?.len() <= MAX_PACKAGE, "PPTX 文件超过 160 MiB 限制");
        let mut bytes = Vec::new();
        f.take(MAX_PACKAGE + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_PACKAGE, "PPTX 文件超过 160 MiB 限制");
        Self::read(bytes.into())
    }

    pub fn read(bytes: Arc<[u8]>) -> Result<Self> {
        let mut z = ZipArchive::new(Cursor::new(bytes.clone()))
            .context("不是有效的 PPTX ZIP 演示文稿")?;
        ensure!(z.len() <= 20_000, "PPTX ZIP 条目数超过上限");
        let main = xml(&mut z, PRES)?;
        let doc = Document::parse(&main)?;
        let root = doc.root_element();
        ensure!(
            root.tag_name().name() == "presentation",
            "缺少有效的 presentation 根节点"
        );
        let dims = child(root, "sldSz");
        let width = dims
            .and_then(|n| num(n, "cx"))
            .filter(|v| *v >= 1.)
            .unwrap_or(W);
        let height = dims
            .and_then(|n| num(n, "cy"))
            .filter(|v| *v >= 1.)
            .unwrap_or(H);
        let rel = relationships(&mut z, PRES)?;
        let mut slides = vec![];
        let mut items = vec![];
        let mut images = BTreeMap::<String, (Arc<[u8]>, String)>::new();
        let mut image_budget = 96 * 1024 * 1024u64;
        let ids = child(root, "sldIdLst").context("缺少幻灯片列表 sldIdLst")?;
        for n in ids.children().filter(|n| named(*n, "sldId")) {
            ensure!(slides.len() < 500, "暂不支持超过 500 页的演示文稿");
            let rid = rel_attr(n, "id").context("缺少幻灯片关系 ID")?;
            let r = rel
                .iter()
                .find(|r| r.id == rid && r.is("slide") && !r.external)
                .context("无法解析幻灯片关系目标")?;
            let path = part(PRES, &r.target).context("无效的幻灯片路径")?;
            let links = relationships(&mut z, &path)?;
            let data = xml(&mut z, &path)?;
            let doc = Document::parse(&data)?;
            let root = doc.root_element();
            let notes = links
                .iter()
                .find(|r| r.is("notesSlide") && !r.external)
                .and_then(|r| part(&path, &r.target));
            let note = notes
                .as_ref()
                .and_then(|p| xml(&mut z, p).ok())
                .and_then(|s| {
                    Document::parse(&s)
                        .ok()
                        .and_then(|d| notes_body(d.root_element()).map(text_of))
                })
                .unwrap_or_default();
            let layout = links
                .iter()
                .find(|r| r.is("slideLayout") && !r.external)
                .and_then(|r| part(&path, &r.target))
                .and_then(|p| xml(&mut z, &p).ok());
            let layout = layout.as_ref().and_then(|s| Document::parse(s).ok());
            let mut slide = PptSlide {
                source: Some(slides.len()),
                primary: true,
                shapes: vec![],
                background: 0xffffff,
                notes: note,
                unsupported: false,
            };
            if let Some(bg) = child(root, "cSld")
                .and_then(|c| child(c, "bg"))
                .and_then(|b| child(b, "bgPr"))
                .and_then(solid)
            {
                slide.background = bg;
            }
            if descendant(root, "timing").is_some() || descendant(root, "transition").is_some() {
                slide.unsupported = true;
            }
            if let Some(shapes) = tree(root) {
                for (i, node) in shapes.children().filter(Node::is_element).enumerate() {
                    let tag = node.tag_name().name();
                    if matches!(tag, "nvGrpSpPr" | "grpSpPr" | "extLst") {
                        continue;
                    }
                    let body = child(node, "txBody");
                    let txt = body.map(text_of).unwrap_or_default();
                    let placeholder = descendant(node, "ph");
                    let title = placeholder
                        .and_then(|p| p.attribute("type"))
                        .is_some_and(|t| matches!(t, "title" | "ctrTitle"));
                    let inherited = placeholder.and_then(|ph| {
                        layout
                            .as_ref()
                            .and_then(|d| tree(d.root_element()))
                            .and_then(|t| {
                                t.children().find(|q| {
                                    descendant(*q, "ph").is_some_and(|p| placeholder_matches(p, ph))
                                })
                            })
                    });
                    let props = child(node, "spPr");
                    let xf = props
                        .and_then(|s| child(s, "xfrm"))
                        .or_else(|| child(node, "xfrm"))
                        .or_else(|| {
                            inherited
                                .and_then(|n| child(n, "spPr"))
                                .and_then(|n| child(n, "xfrm"))
                        });
                    let xywh = xf
                        .and_then(|n| geometry(n, width, height))
                        .unwrap_or(if title {
                            [0.07, 0.075, 0.86, 0.18]
                        } else {
                            [0.10, 0.27, 0.80, 0.56]
                        });
                    let rpr = body.and_then(|b| descendant(b, "rPr"));
                    let ppr = body.and_then(|b| descendant(b, "pPr"));
                    let bpr = body.and_then(|b| child(b, "bodyPr"));
                    let size = rpr
                        .and_then(|n| num(n, "sz"))
                        .map(|s| s / 100.)
                        .filter(|s| (1. ..=400.).contains(s))
                        .unwrap_or(if title { 36. } else { 22. });
                    let fg = rpr
                        .and_then(solid)
                        .unwrap_or(if slide.background < 0x555555 {
                            0xffffff
                        } else {
                            0x182331
                        });
                    let fill = props.and_then(solid);
                    let ln = props.and_then(|p| child(p, "ln"));
                    let stroke = ln.and_then(solid);
                    let stroke_width_pt = ln
                        .and_then(|n| num(n, "w"))
                        .map(|w| (w / 12_700.0).clamp(0.5, 12.0))
                        .unwrap_or(if stroke.is_some() { 1.2 } else { 0.0 });
                    let geom = props
                        .and_then(|p| child(p, "prstGeom"))
                        .and_then(|n| n.attribute("prst"));
                    let visual = match tag {
                        "sp" if geom == Some("ellipse") => PptVisual::Oval,
                        "sp" if geom == Some("roundRect") => PptVisual::RoundRect,
                        "sp" if geom == Some("rightArrow") => PptVisual::Arrow,
                        "sp" | "cxnSp"
                            if matches!(geom, Some("line" | "straightConnector1")) =>
                        {
                            PptVisual::Line
                        }
                        "sp" if geom.is_none_or(|v| v == "rect")
                            && !props.is_some_and(|p| child(p, "custGeom").is_some()) =>
                        {
                            PptVisual::Rect
                        }
                        "pic" => {
                            let img_path = descendant(node, "blip")
                                .and_then(|n| rel_attr(n, "embed"))
                                .and_then(|id| links.iter().find(|r| r.id == id && !r.external))
                                .and_then(|r| part(&path, &r.target));
                            img_path
                                .and_then(|p| {
                                    if let Some((b, ext)) = images.get(&p) {
                                        return Some((b.clone(), ext.clone()));
                                    }
                                    let suffix = p.rsplit('.').next()?.to_ascii_lowercase();
                                    if !matches!(
                                        suffix.as_str(),
                                        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
                                    ) {
                                        return None;
                                    }
                                    let data = read_part(
                                        &mut z,
                                        &p,
                                        image_budget.min(16 * 1024 * 1024),
                                    )
                                    .ok()?;
                                    image_budget = image_budget.saturating_sub(data.len() as u64);
                                    let arc: Arc<[u8]> = data.into();
                                    images.insert(p, (arc.clone(), suffix.clone()));
                                    Some((arc, suffix))
                                })
                                .map_or(PptVisual::Unsupported, |(bytes, ext)| PptVisual::Image {
                                    bytes,
                                    ext,
                                })
                        }
                        "graphicFrame" => {
                            if let Some(tbl) = descendant(node, "tbl") {
                                parse_table_node(tbl)
                            } else {
                                PptVisual::Unsupported
                            }
                        }
                        _ => PptVisual::Unsupported,
                    };
                    slide.unsupported |= matches!(visual, PptVisual::Unsupported)
                        || xf.is_some_and(|n| {
                            ["rot", "flipH", "flipV"]
                                .iter()
                                .any(|a| n.attribute(*a).is_some())
                        });
                    let name = descendant(node, "cNvPr")
                        .and_then(|n| n.attribute("name"))
                        .unwrap_or(tag)
                        .to_owned();
                    let italic = rpr
                        .and_then(|r| r.attribute("i"))
                        .is_some_and(|v| matches!(v, "1" | "true"));
                    let underline = rpr
                        .and_then(|r| r.attribute("u"))
                        .is_some_and(|v| v != "none" && !v.is_empty());
                    slide.shapes.push(PptShape {
                        index: Some(i),
                        name,
                        text: txt,
                        xywh,
                        size,
                        align: PptAlign::read(ppr.and_then(|n| n.attribute("algn"))),
                        valign: PptVAlign::read(bpr.and_then(|n| n.attribute("anchor"))),
                        fg,
                        fill,
                        stroke,
                        stroke_width_pt,
                        bold: rpr
                            .and_then(|r| r.attribute("b"))
                            .or_else(|| {
                                body.and_then(|b| descendant(b, "endParaRPr")?.attribute("b"))
                            })
                            .or_else(|| ppr.and_then(|p| child(p, "defRPr")?.attribute("b")))
                            .map_or(title, |b| matches!(b, "1" | "true")),
                        italic,
                        underline,
                        visual,
                        text_box: body.is_some() && tag == "sp",
                        title,
                        bullets: ppr.is_some_and(|r| {
                            child(r, "buChar").is_some() || child(r, "buAutoNum").is_some()
                        }),
                    });
                }
            }
            slides.push(slide);
            items.push(SourceSlide {
                path,
                id: n.attribute("id").unwrap_or("256").to_owned(),
                rid: rid.to_owned(),
                notes,
                links,
            });
        }
        ensure!(!slides.is_empty(), "演示文稿不包含任何幻灯片");
        let footer_text = slides
            .first()
            .and_then(|s| {
                s.shapes
                    .iter()
                    .find(|sh| sh.name == "QA_Footer" || sh.name == "Footer")
                    .map(|sh| sh.text.clone())
            })
            .unwrap_or_default();
        let show_slide_numbers = slides.iter().any(|s| {
            s.shapes
                .iter()
                .any(|sh| sh.name == "QA_PageNum" || sh.name == "Page")
        });
        Ok(Self {
            width,
            height,
            footer_text,
            show_slide_numbers,
            source: Some(Arc::new(Source {
                bytes,
                slides: items,
                original: slides.clone(),
            })),
            slides,
        })
    }

    pub fn export(&self, path: &Path, replace: bool) -> Result<()> {
        crate::write::export(self, path, replace)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        crate::write::to_bytes(self)
    }
}

fn parse_table_node(tbl: Node<'_, '_>) -> PptVisual {
    let mut rows = Vec::new();
    let mut header_fill = 0x087164;
    for (r_idx, tr) in tbl.children().filter(|n| named(*n, "tr")).enumerate() {
        let mut cells = Vec::new();
        for (c_idx, tc) in tr.children().filter(|n| named(*n, "tc")).enumerate() {
            if r_idx == 0
                && c_idx == 0
                && let Some(fill) = child(tc, "tcPr").and_then(solid)
            {
                header_fill = fill;
            }
            let text = child(tc, "txBody").map(text_of).unwrap_or_default();
            cells.push(text);
        }
        if !cells.is_empty() {
            rows.push(cells);
        }
    }
    if rows.is_empty() {
        return PptVisual::Unsupported;
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1);
    for r in &mut rows {
        while r.len() < cols {
            r.push(String::new());
        }
    }
    PptVisual::Table { rows, header_fill }
}

pub(crate) fn named(n: Node<'_, '_>, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

pub(crate) fn child<'a, 'd>(n: Node<'a, 'd>, name: &str) -> Option<Node<'a, 'd>> {
    n.children().find(|n| named(*n, name))
}

pub(crate) fn descendant<'a, 'd>(n: Node<'a, 'd>, name: &str) -> Option<Node<'a, 'd>> {
    n.descendants().find(|n| named(*n, name))
}

pub(crate) fn tree<'a, 'd>(n: Node<'a, 'd>) -> Option<Node<'a, 'd>> {
    child(child(n, "cSld")?, "spTree")
}

pub(crate) fn notes_body<'a, 'd>(n: Node<'a, 'd>) -> Option<Node<'a, 'd>> {
    tree(n)?
        .children()
        .find(|q| descendant(*q, "ph").is_some_and(|p| p.attribute("type") == Some("body")))
        .and_then(|n| child(n, "txBody"))
}

pub(crate) fn text_of(n: Node<'_, '_>) -> String {
    n.children()
        .filter(|p| named(*p, "p"))
        .map(|p| {
            p.children()
                .filter_map(|r| {
                    if named(r, "br") {
                        Some("\n")
                    } else {
                        child(r, "t").and_then(|n| n.text())
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn num(n: Node<'_, '_>, key: &str) -> Option<f32> {
    n.attribute(key)?
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn geometry(n: Node<'_, '_>, w: f32, h: f32) -> Option<[f32; 4]> {
    let o = child(n, "off")?;
    let e = child(n, "ext")?;
    Some([
        num(o, "x")? / w,
        num(o, "y")? / h,
        num(e, "cx")? / w,
        num(e, "cy")? / h,
    ])
}

fn placeholder_matches(p: Node<'_, '_>, q: Node<'_, '_>) -> bool {
    p.attribute("idx").unwrap_or("0") == q.attribute("idx").unwrap_or("0")
        && p.attribute("type").unwrap_or("obj") == q.attribute("type").unwrap_or("obj")
}

fn solid(n: Node<'_, '_>) -> Option<u32> {
    let f = child(n, "solidFill")?;
    let color = child(f, "srgbClr")?;
    u32::from_str_radix(color.attribute("val")?, 16)
        .ok()
        .filter(|v| *v <= 0xffffff)
}

pub(crate) fn rel_attr<'a>(node: Node<'a, '_>, key: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| {
            a.name() == key
                && a.namespace()
                    .is_some_and(|ns| ns.ends_with("/relationships"))
        })
        .map(|a| a.value())
}

pub(crate) fn rel_name(owner: &str) -> String {
    let (dir, name) = owner.rsplit_once('/').unwrap_or(("", owner));
    if dir.is_empty() {
        format!("_rels/{name}.rels")
    } else {
        format!("{dir}/_rels/{name}.rels")
    }
}

pub(crate) fn part(owner: &str, target: &str) -> Option<String> {
    if target.contains(['\\', '\0', '?', '#']) || target.starts_with("//") {
        return None;
    }
    let target = urlencoding::decode(target).ok()?;
    if target.contains(['\\', '\0', ':', '?', '#']) {
        return None;
    }
    let mut out: Vec<&str> = if target.starts_with('/') {
        vec![]
    } else {
        owner
            .rsplit_once('/')
            .map_or_else(Vec::new, |(dir, _)| dir.split('/').collect())
    };
    for s in target.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            _ => out.push(s),
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

pub(crate) fn relationships(
    z: &mut ZipArchive<Cursor<Arc<[u8]>>>,
    owner: &str,
) -> Result<Vec<Link>> {
    let name = rel_name(owner);
    if z.index_for_name(&name).is_none() {
        return Ok(vec![]);
    }
    let doc = xml(z, &name)?;
    let doc = Document::parse(&doc)?;
    Ok(doc
        .root_element()
        .children()
        .filter(|n| named(*n, "Relationship"))
        .filter_map(|n| {
            Some(Link {
                id: n.attribute("Id")?.into(),
                kind: n.attribute("Type")?.into(),
                target: n.attribute("Target")?.into(),
                external: n.attribute("TargetMode") == Some("External"),
            })
        })
        .collect())
}

pub(crate) fn read_part(
    z: &mut ZipArchive<Cursor<Arc<[u8]>>>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>> {
    let f = z
        .by_name(name)
        .with_context(|| format!("缺少演示文稿部件 {name}"))?;
    ensure!(f.size() <= limit, "部件体积超出限制: {name}");
    let mut data = Vec::new();
    f.take(limit + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= limit, "部件体积超出限制: {name}");
    Ok(data)
}

pub(crate) fn xml(z: &mut ZipArchive<Cursor<Arc<[u8]>>>, name: &str) -> Result<String> {
    Ok(String::from_utf8(read_part(z, name, MAX_XML)?)?)
}

/// Cross-platform relative path validation for newly created `.pptx` files.
pub fn normalize_new_ppt_relpath(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入演示文稿路径，例如 decks/q3-review.pptx".to_string());
    }
    let stripped = trimmed
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| trimmed.strip_prefix(r"\\?\"))
        .unwrap_or(trimmed);
    if stripped.starts_with('/') || stripped.starts_with('\\') {
        return Err("新建路径必须位于当前工作区内（请使用相对路径）".to_string());
    }
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err("新建路径不能使用绝对盘符（请使用工作区相对路径）".to_string());
    }
    let normalized = stripped.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err("路径不能包含上级目录跳转（..）".to_string());
        }
        if seg.contains('\0') {
            return Err("路径包含非法字符".to_string());
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err("请输入有效文件名".to_string());
    }
    let mut rel = parts.join("/");
    if !rel.to_ascii_lowercase().ends_with(".pptx") {
        rel.push_str(".pptx");
    }
    Ok(rel)
}

/// Strip Windows verbatim `\\?\` prefix for display and path comparisons.
pub fn strip_verbatim_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}
