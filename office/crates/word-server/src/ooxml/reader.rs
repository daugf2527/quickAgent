use super::*;
use crate::ast::{Align, Block, BlockStyle, Cell, Comment, Document, Media, Page, Row, Run};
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
    for item in body.children().filter(Node::is_element) {
        let fallback = format!("b_{}", blocks.len() + 1);
        if let Some(block) = ctx.block(item, &fallback)? {
            positions.insert(block.id().to_owned(), item.range());
            blocks.push(block);
        }
    }
    let comments = read_comments(parts)?;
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
            comments,
            preserved_package_base64: None,
        },
        root_range: root.range(),
        sections: sect.map(|n| n.range()),
        blocks: positions,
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
                .filter(|n| (1..=4).contains(n));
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
            let mut rows = Vec::new();
            for (ri, row) in n.children().filter(|&n| w(n, "tr")).enumerate() {
                let row_id = self.id(row, &format!("{id}_r{ri}"));
                let mut cells = Vec::new();
                for (ci, cell) in row.children().filter(|&n| w(n, "tc")).enumerate() {
                    let cell_id = self.id(cell, &format!("{row_id}_c{ci}"));
                    let mut blocks = Vec::new();
                    for (pi, p) in cell.children().filter(|&n| w(n, "p")).enumerate() {
                        let id = self.id(p, &format!("{cell_id}_p{pi}"));
                        let align = child(p, "pPr")
                            .and_then(|n| child(n, "jc"))
                            .and_then(val)
                            .map(Align::from)
                            .unwrap_or_default();
                        blocks.push(Block::Paragraph {
                            id,
                            align,
                            runs: read_runs(p),
                        });
                    }
                    let tc_pr = child(cell, "tcPr");
                    let shading = tc_pr
                        .and_then(|p| child(p, "shd"))
                        .filter(|s| attr(*s, "val") != Some("nil"))
                        .and_then(|s| attr(s, "fill"))
                        .filter(|f| f.len() == 6 && f.bytes().all(|b| b.is_ascii_hexdigit()))
                        .map(|f| format!("#{f}"));
                    let col_span = tc_pr
                        .and_then(|p| child(p, "gridSpan"))
                        .and_then(val)
                        .and_then(|s| s.parse::<u8>().ok())
                        .filter(|v| *v > 1);
                    cells.push(Cell {
                        id: cell_id,
                        blocks,
                        shading,
                        col_span,
                    });
                }
                rows.push(Row { id: row_id, cells });
            }
            return Ok(Some(Block::Table { id, rows }));
        }
        Ok(None)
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
    name.to_ascii_lowercase()
        .strip_prefix("heading")?
        .trim()
        .parse()
        .ok()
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
                    .and_then(|n| attr(n, "ascii").or_else(|| attr(n, "eastAsia")))
                    .map(str::to_owned),
                vert_align: prop("vertAlign")
                    .and_then(val)
                    .filter(|v| matches!(*v, "superscript" | "subscript"))
                    .map(str::to_owned),
                link: n
                    .attribute((DE, "link"))
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            }
        })
        .collect()
}

fn read_comments(parts: &package::Parts) -> Result<Vec<Comment>> {
    let Some(tree) = xml(parts, COMMENTS)? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for node in tree.root_element().children().filter(|&n| w(n, "comment")) {
        let id = attr(node, "id").unwrap_or_default().to_owned();
        let author = attr(node, "author").unwrap_or("审阅者").to_owned();
        let created_at = attr(node, "date").unwrap_or_default().to_owned();
        let block_id = node
            .attribute((DE, "blockId"))
            .unwrap_or_default()
            .to_owned();
        let resolved = node.attribute((DE, "resolved")) == Some("1");
        let text = node
            .children()
            .filter(|&p| w(p, "p"))
            .map(|p| {
                read_runs(p)
                    .into_iter()
                    .map(|r| r.text)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !id.is_empty() && !text.trim().is_empty() {
            out.push(Comment {
                id,
                block_id,
                author,
                text,
                resolved,
                created_at,
            });
        }
    }
    Ok(out)
}

fn read_block_style(pr: Option<Node<'_, '_>>) -> Option<BlockStyle> {
    let pr = pr?;
    let spacing = child(pr, "spacing");
    let line_spacing = spacing
        .filter(|s| matches!(attr(*s, "lineRule"), None | Some("auto")))
        .and_then(|s| attr(s, "line"))
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|n| *n > 0.0)
        .map(|n| ((n / 240.0) * 100.0).round() / 100.0);
    let space_before_pt = spacing
        .and_then(|s| attr(s, "before"))
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .map(|v| (v / 20.0 * 10.0).round() / 10.0);
    let space_after_pt = spacing
        .and_then(|s| attr(s, "after"))
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .map(|v| (v / 20.0 * 10.0).round() / 10.0);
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
    let shading = child(pr, "shd")
        .filter(|s| attr(*s, "val") != Some("nil"))
        .and_then(|s| attr(s, "fill"))
        .filter(|f| f.len() == 6 && f.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|f| format!("#{f}"));
    let pbdr = child(pr, "pBdr");
    let color_of = |tag: &str| {
        pbdr.and_then(|b| child(b, tag))
            .filter(|e| val(*e) != Some("none"))
            .and_then(|e| attr(e, "color"))
            .filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(|c| format!("#{c}"))
    };
    let top_c = color_of("top");
    let bot_c = color_of("bottom");
    let left_c = color_of("left");
    let right_c = color_of("right");
    let border_box = if top_c.is_some() && bot_c.is_some() && left_c.is_some() && right_c.is_some()
    {
        top_c.clone()
    } else {
        None
    };
    let border_left = if border_box.is_none() {
        left_c
    } else {
        None
    };
    let divider = border_box.is_none() && border_left.is_none() && bot_c.is_some();
    let style = BlockStyle {
        line_spacing,
        first_line_indent_chars,
        indent_level,
        space_before_pt,
        space_after_pt,
        shading,
        border_left,
        border_box,
        divider,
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
