use super::*;
use crate::ast::{Align, Block, BlockStyle, Cell, Document, Media, Page, Row, Run};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::{BTreeMap, HashSet};

pub fn parse(bytes: &[u8]) -> Result<Document> {
    let parts = package::read(bytes)?;
    let mut doc = decode(&parts)?.doc;
    doc.preserved_package_base64 = Some(STANDARD.encode(bytes));
    Ok(doc)
}

pub struct Source {
    pub doc: Document,
    pub root_range: std::ops::Range<usize>,
    pub sections: Option<std::ops::Range<usize>>,
    pub blocks: BTreeMap<String, std::ops::Range<usize>>,
    pub sdt_containers: BTreeMap<String, std::ops::Range<usize>>,
}

pub(crate) fn collect_block_nodes<'a, 'input>(
    container: Node<'a, 'input>,
    out: &mut Vec<Node<'a, 'input>>,
) {
    for item in container.children().filter(Node::is_element) {
        if w(item, "sdt") {
            if let Some(content) = child(item, "sdtContent") {
                collect_block_nodes(content, out);
            }
        } else if w(item, "customXml") {
            collect_block_nodes(item, out);
        } else {
            out.push(item);
        }
    }
}

pub fn decode(parts: &package::Parts) -> Result<Source> {
    ensure!(
        parts.contains_key(CONTENT_TYPES),
        "missing OPC content types"
    );
    let tree = xml(parts, DOC)?.context("missing word/document.xml")?;
    let root = tree.root_element();
    ensure!(
        w(root, "document"),
        "unsupported WordprocessingML namespace"
    );
    let body = child(root, "body").context("missing document body")?;
    let styles = xml(parts, STYLES)?;
    let numbering = xml(parts, NUM)?;
    let rels = xml(parts, DOC_RELS)?;
    let types = xml(parts, CONTENT_TYPES)?;
    let mut ctx = Reader {
        parts,
        styles: styles.as_ref(),
        numbering: numbering.as_ref(),
        rels: rels.as_ref(),
        types: types.as_ref(),
        media: BTreeMap::new(),
        block_styles: BTreeMap::new(),
        ids: HashSet::new(),
    };
    let sect = child(body, "sectPr");
    let mut blocks = Vec::new();
    let mut positions = BTreeMap::new();
    let mut sdt_containers = BTreeMap::new();
    for top in body.children().filter(Node::is_element) {
        if w(top, "sdt") || w(top, "customXml") {
            let mut inner_nodes = Vec::new();
            if w(top, "sdt") {
                if let Some(content) = child(top, "sdtContent") {
                    collect_block_nodes(content, &mut inner_nodes);
                }
            } else {
                collect_block_nodes(top, &mut inner_nodes);
            }
            for item in inner_nodes {
                let fallback = format!("b_{}", blocks.len() + 1);
                if let Some(block) = ctx.block(item, &fallback)? {
                    let bid = block.id().to_owned();
                    positions.insert(bid.clone(), item.range());
                    sdt_containers.insert(bid, top.range());
                    blocks.push(block);
                }
            }
        } else {
            let fallback = format!("b_{}", blocks.len() + 1);
            if let Some(block) = ctx.block(top, &fallback)? {
                positions.insert(block.id().to_owned(), top.range());
                blocks.push(block);
            }
        }
    }
    let core = xml(parts, CORE)?;
    let title = core
        .as_ref()
        .and_then(|x| {
            x.root_element()
                .children()
                .find(|n| n.has_tag_name((DC, "title")))
        })
        .map(|n| n.text().unwrap_or_default().to_owned())
        .unwrap_or_else(|| Document::default().title);
    Ok(Source {
        doc: Document {
            version: 1,
            title,
            page: sect.map(read_page).unwrap_or_default(),
            blocks,
            media: ctx.media,
            block_styles: ctx.block_styles,
            preserved_package_base64: None,
        },
        root_range: root.range(),
        sections: sect.map(|n| n.range()),
        blocks: positions,
        sdt_containers,
    })
}

struct Reader<'a, 'input> {
    parts: &'input package::Parts,
    styles: Option<&'a roxmltree::Document<'input>>,
    numbering: Option<&'a roxmltree::Document<'input>>,
    rels: Option<&'a roxmltree::Document<'input>>,
    types: Option<&'a roxmltree::Document<'input>>,
    media: BTreeMap<String, Media>,
    block_styles: BTreeMap<String, BlockStyle>,
    ids: HashSet<String>,
}
impl Reader<'_, '_> {
    fn id(&mut self, n: Node<'_, '_>, fallback: &str) -> String {
        let preferred = n.attribute((DE, "id")).unwrap_or(fallback);
        if self.ids.insert(preferred.into()) {
            return preferred.into();
        }
        (1..)
            .map(|i| format!("{fallback}_{i}"))
            .find(|id| self.ids.insert(id.clone()))
            .unwrap()
    }
    fn block(&mut self, n: Node<'_, '_>, fallback: &str) -> Result<Option<Block>> {
        if w(n, "p") {
            let id = self.id(n, fallback);
            let runs = read_runs(n);
            if runs.iter().all(|r| r.text.is_empty()) {
                if let Some(image) = self.image(n, &id) {
                    return Ok(Some(image));
                }
                if n.descendants()
                    .any(|b| w(b, "br") && attr(b, "type") == Some("page"))
                {
                    return Ok(Some(Block::PageBreak { id }));
                }
            }
            let pr = child(n, "pPr");
            if let Some(style) = read_block_style(pr) {
                self.block_styles.insert(id.clone(), style);
            }
            let pstyle = pr.and_then(|n| child(n, "pStyle")).and_then(val);
            let style = pstyle.and_then(|s| {
                self.styles?
                    .root_element()
                    .children()
                    .find(|n| w(*n, "style") && attr(*n, "styleId") == Some(s))
            });
            let style_pr = style.and_then(|n| child(n, "pPr"));
            let align = pr
                .and_then(|n| child(n, "jc"))
                .or_else(|| style_pr.and_then(|n| child(n, "jc")))
                .and_then(val)
                .map(Align::from)
                .unwrap_or_default();
            let numbering = pr
                .and_then(|n| child(n, "numPr"))
                .or_else(|| style_pr.and_then(|n| child(n, "numPr")));
            if let Some(num) = numbering
                && let Some(num_id) = child(num, "numId").and_then(val).filter(|v| *v != "0")
            {
                let level = child(num, "ilvl")
                    .and_then(val)
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(0)
                    .min(8);
                return Ok(Some(Block::ListItem {
                    id,
                    level,
                    ordered: self.ordered(num_id, level),
                    runs,
                }));
            }
            let level = pr
                .and_then(|n| child(n, "outlineLvl"))
                .or_else(|| style_pr.and_then(|n| child(n, "outlineLvl")))
                .and_then(val)
                .and_then(|s| s.parse::<u8>().ok())
                .and_then(|v| v.checked_add(1))
                .or_else(|| {
                    pstyle.and_then(|s| heading_level(s)).or_else(|| {
                        style
                            .and_then(|s| child(s, "name"))
                            .and_then(val)
                            .and_then(heading_level)
                    })
                })
                .filter(|n| (1..=6).contains(n));
            return Ok(Some(if let Some(level) = level {
                Block::Heading {
                    id,
                    level,
                    align,
                    runs,
                }
            } else {
                Block::Paragraph { id, align, runs }
            }));
        }
        if w(n, "tbl") {
            let id = self.id(n, fallback);
            return Ok(Some(self.read_table(n, id)?));
        }
        Ok(None)
    }
    fn read_table(&mut self, n: Node<'_, '_>, id: String) -> Result<Block> {
        let mut rows = Vec::new();
        for (ri, row) in n.children().filter(|&n| w(n, "tr")).enumerate() {
            let row_id = self.id(row, &format!("{id}_r{ri}"));
            let mut cells = Vec::new();
            for (ci, cell) in row.children().filter(|&n| w(n, "tc")).enumerate() {
                let cell_id = self.id(cell, &format!("{row_id}_c{ci}"));
                let tc_pr = child(cell, "tcPr");
                let col_span = tc_pr
                    .and_then(|pr| child(pr, "gridSpan"))
                    .and_then(val)
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|&span| span > 1);
                let row_merge = tc_pr
                    .and_then(|pr| child(pr, "vMerge"))
                    .map(|vm| match val(vm) {
                        Some("restart") => "restart".to_owned(),
                        _ => "continue".to_owned(),
                    });
                let mut cell_nodes = Vec::new();
                collect_block_nodes(cell, &mut cell_nodes);
                let mut blocks = Vec::new();
                for (bi, node) in cell_nodes.into_iter().enumerate() {
                    if w(node, "p") {
                        let pid = self.id(node, &format!("{cell_id}_p{bi}"));
                        let align = child(node, "pPr")
                            .and_then(|n| child(n, "jc"))
                            .and_then(val)
                            .map(Align::from)
                            .unwrap_or_default();
                        blocks.push(Block::Paragraph {
                            id: pid,
                            align,
                            runs: read_runs(node),
                        });
                    } else if w(node, "tbl") {
                        let sub_id = self.id(node, &format!("{cell_id}_t{bi}"));
                        blocks.push(self.read_table(node, sub_id)?);
                    }
                }
                if blocks.is_empty() {
                    let pid = self.id(cell, &format!("{cell_id}_p0"));
                    blocks.push(Block::Paragraph {
                        id: pid,
                        align: Align::default(),
                        runs: Vec::new(),
                    });
                }
                cells.push(Cell {
                    id: cell_id,
                    blocks,
                    col_span,
                    row_merge,
                });
            }
            rows.push(Row { id: row_id, cells });
        }
        Ok(Block::Table { id, rows })
    }
    fn ordered(&self, num_id: &str, level: u8) -> bool {
        let Some(root) = self.numbering.map(|n| n.root_element()) else {
            return false;
        };
        let Some(num) = root
            .children()
            .find(|n| w(*n, "num") && attr(*n, "numId") == Some(num_id))
        else {
            return false;
        };
        let level = level.to_string();
        let abstract_id = child(num, "abstractNumId").and_then(val);
        let fmt = num
            .children()
            .find(|n| w(*n, "lvlOverride") && attr(*n, "ilvl") == Some(&level))
            .and_then(|n| child(n, "lvl"))
            .or_else(|| {
                root.children()
                    .find(|n| w(*n, "abstractNum") && attr(*n, "abstractNumId") == abstract_id)?
                    .children()
                    .find(|n| w(*n, "lvl") && attr(*n, "ilvl") == Some(&level))
            })
            .and_then(|n| child(n, "numFmt"))
            .and_then(val);
        !matches!(fmt, None | Some("bullet" | "none"))
    }
    fn image(&mut self, p: Node<'_, '_>, id: &str) -> Option<Block> {
        // Mixed text/drawings remain in their original XML; the AST exposes standalone pictures.
        let drawing = p.descendants().find(|n| w(*n, "drawing"))?;
        let blip = drawing
            .descendants()
            .find(|n| n.has_tag_name((A, "blip")))?;
        let rel_id = blip.attribute((R, "embed"))?;
        let rel = self.rels?.root_element().children().find(|n| {
            n.has_tag_name((REL, "Relationship"))
                && n.attribute("Id") == Some(rel_id)
                && n.attribute("Type").is_some_and(|t| t.ends_with("/image"))
        })?;
        if rel.attribute("TargetMode") == Some("External") {
            return None;
        }
        let target = rel.attribute("Target")?;
        let path = resolve_target(target)?;
        let bytes = self.parts.get(&path)?;
        let ext = path.rsplit_once('.')?.1;
        let mime = self
            .types
            .and_then(|types| {
                let key = format!("/{path}");
                let mut nodes = types.root_element().children();
                nodes
                    .clone()
                    .find(|n| {
                        n.has_tag_name((CT, "Override")) && n.attribute("PartName") == Some(&key)
                    })
                    .or_else(|| {
                        nodes.find(|n| {
                            n.has_tag_name((CT, "Default"))
                                && n.attribute("Extension")
                                    .is_some_and(|x| x.eq_ignore_ascii_case(ext))
                        })
                    })?
                    .attribute("ContentType")
            })
            .unwrap_or("application/octet-stream");
        let media_id = p.attribute((DE, "mediaId")).unwrap_or(rel_id).to_owned();
        self.media.entry(media_id.clone()).or_insert_with(|| Media {
            mime: mime.into(),
            data_base64: STANDARD.encode(bytes),
        });
        let extent = drawing
            .descendants()
            .find(|n| n.has_tag_name((WP, "extent")));
        let dim = |name| {
            extent
                .and_then(|n| n.attribute(name))
                .and_then(|s| s.parse::<f64>().ok())
                .map(|n| n / 9525.)
                .filter(|n| *n > 0.)
                .unwrap_or(120.)
        };
        let alt = drawing
            .descendants()
            .find(|n| n.has_tag_name((WP, "docPr")))
            .and_then(|n| n.attribute("descr"))
            .unwrap_or_default()
            .to_owned();
        Some(Block::Image {
            id: id.into(),
            media_id,
            width_px: p
                .attribute((DE, "widthPx"))
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(|| dim("cx")),
            height_px: p
                .attribute((DE, "heightPx"))
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(|| dim("cy")),
            alt,
        })
    }
}
fn resolve_target(target: &str) -> Option<String> {
    let mut path = if target.starts_with('/') {
        vec![]
    } else {
        vec!["word"]
    };
    for part in target.trim_start_matches('/').split('/') {
        match part {
            ".." => {
                path.pop()?;
            }
            "." => {}
            "" => return None,
            p => path.push(p),
        }
    }
    Some(path.join("/"))
}
fn heading_level(name: &str) -> Option<u8> {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let suffix = lower
        .strip_prefix("heading")
        .or_else(|| trimmed.strip_prefix("标题"))?;
    let s = suffix.trim();
    if let Ok(n) = s.parse::<u8>() {
        return Some(n);
    }
    match s {
        "１" | "一" => Some(1),
        "２" | "二" => Some(2),
        "３" | "三" => Some(3),
        "４" | "四" => Some(4),
        "５" | "五" => Some(5),
        "６" | "六" => Some(6),
        _ => None,
    }
}
fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '\u{2E80}'..='\u{9FFF}'
                | '\u{F900}'..='\u{FAFF}'
                | '\u{FF00}'..='\u{FFEF}'
                | '\u{20000}'..='\u{323AF}'
        )
    })
}
fn read_page(sect: Node<'_, '_>) -> Page {
    if let Some(page) = sect
        .attribute((DE, "page"))
        .and_then(|s| serde_json::from_str(s).ok())
    {
        return page;
    }
    let mut p = Page::default();
    let size = child(sect, "pgSz");
    let margins = child(sect, "pgMar");
    let mm = |n: Option<Node<'_, '_>>, name: &str, default: f64| {
        n.and_then(|n| attr(n, name))
            .and_then(|s| s.parse::<f64>().ok())
            .map(|n| (n * 25.4 / 14.4).round() / 100.)
            .unwrap_or(default)
    };
    p.width_mm = mm(size, "w", p.width_mm);
    p.height_mm = mm(size, "h", p.height_mm);
    p.margins_mm.top = mm(margins, "top", p.margins_mm.top);
    p.margins_mm.right = mm(margins, "right", p.margins_mm.right);
    p.margins_mm.bottom = mm(margins, "bottom", p.margins_mm.bottom);
    p.margins_mm.left = mm(margins, "left", p.margins_mm.left);
    p
}

pub fn direct_editable_run(n: Node<'_, '_>) -> bool {
    w(n, "r")
        && n.children().any(|c| {
            w(c, "t")
                || w(c, "tab")
                || w(c, "cr")
                || (w(c, "br") && attr(c, "type") != Some("page"))
        })
}
pub fn read_runs(p: Node<'_, '_>) -> Vec<Run> {
    p.descendants()
        .filter(|n| {
            direct_editable_run(*n)
                && n.ancestors().skip(1).find(|a| w(*a, "p")) == Some(p)
                && !n.ancestors().any(|a| w(a, "del") || w(a, "moveFrom"))
        })
        .map(|n| {
            let pr = child(n, "rPr");
            let prop = |name| pr.and_then(|pr| child(pr, name));
            let on =
                |name| prop(name).map(|b| !matches!(val(b), Some("false" | "0" | "off" | "none")));
            let mut text = String::new();
            for sub in n.children() {
                if w(sub, "t") {
                    text.push_str(sub.text().unwrap_or_default());
                }
                if w(sub, "tab") {
                    text.push('\t');
                }
                if w(sub, "cr") || w(sub, "br") && attr(sub, "type") != Some("page") {
                    text.push('\n');
                }
            }
            let is_cjk = contains_cjk(&text);
            Run {
                text,
                bold: on("b"),
                italic: on("i"),
                underline: on("u"),
                strike: on("strike"),
                color: prop("color")
                    .and_then(val)
                    .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .map(|s| format!("#{s}")),
                highlight: read_highlight(pr),
                font_size_pt: prop("sz")
                    .and_then(val)
                    .and_then(|s| s.parse::<f64>().ok())
                    .map(|n| n / 2.),
                font_family: prop("rFonts")
                    .and_then(|n| {
                        if is_cjk {
                            attr(n, "eastAsia")
                                .or_else(|| attr(n, "ascii"))
                                .or_else(|| attr(n, "hAnsi"))
                        } else {
                            attr(n, "ascii")
                                .or_else(|| attr(n, "hAnsi"))
                                .or_else(|| attr(n, "eastAsia"))
                        }
                    })
                    .map(str::to_owned),
            }
        })
        .collect()
}

fn read_block_style(pr: Option<Node<'_, '_>>) -> Option<BlockStyle> {
    let pr = pr?;
    let line_spacing = child(pr, "spacing")
        .filter(|s| matches!(attr(*s, "lineRule"), None | Some("auto")))
        .and_then(|s| attr(s, "line"))
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|n| *n > 0.0)
        .map(|n| ((n / 240.0) * 100.0).round() / 100.0);
    let ind = child(pr, "ind");
    let first_line_indent_chars = ind.and_then(|n| {
        attr(n, "firstLineChars")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| *v > 0.0)
            .map(|v| ((v / 100.0) * 10.0).round() / 10.0)
            .or_else(|| {
                attr(n, "firstLine")
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|v| *v > 0.0)
                    .map(|v| ((v / 240.0) * 10.0).round() / 10.0)
            })
    });
    let indent_level = ind
        .and_then(|n| attr(n, "left"))
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .map(|v| ((v / 420.0).round() as u8).clamp(1, 6));
    let style = BlockStyle {
        line_spacing,
        first_line_indent_chars,
        indent_level,
    };
    (!style.is_empty()).then_some(style)
}

fn read_highlight(pr: Option<Node<'_, '_>>) -> Option<String> {
    let pr = pr?;
    if let Some(shd) = child(pr, "shd")
        && attr(shd, "val") != Some("nil")
        && let Some(fill) = attr(shd, "fill")
        && fill.len() == 6
        && fill.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Some(format!("#{fill}"));
    }
    child(pr, "highlight")
        .and_then(val)
        .and_then(|name| match name {
            "yellow" => Some("#FEF08A"),
            "green" => Some("#BBF7D0"),
            "cyan" => Some("#BAE6FD"),
            "magenta" => Some("#FBCFE8"),
            "lightGray" | "darkGray" => Some("#E5E7EB"),
            "red" => Some("#FECACA"),
            "blue" => Some("#BFDBFE"),
            _ => None,
        })
        .map(str::to_owned)
}
