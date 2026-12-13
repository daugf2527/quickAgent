use crate::model::*;
use crate::package::*;
use anyhow::{Context, Result, bail, ensure};
use roxmltree::{Document, Node};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Write},
    ops::Range,
    path::Path,
    sync::Arc,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const NOTES_MASTER: &str = "ppt/notesMasters/quickagentNotesMaster.xml";
const SEED_LAYOUT: &str = "ppt/slideLayouts/slideLayout1.xml";
const MIME: &str = "application/vnd.openxmlformats-officedocument.presentationml";
const TBL_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";

type Patches = Vec<(Range<usize>, String)>;

struct MediaCollector<'a> {
    zip: &'a Option<ZipArchive<Cursor<Arc<[u8]>>>>,
    binaries: &'a mut BTreeMap<String, Vec<u8>>,
    extensions: &'a mut BTreeSet<String>,
    counter: usize,
}

impl<'a> MediaCollector<'a> {
    fn register_image(&mut self, bytes: &[u8], ext: &str, links: &mut Vec<Link>) -> String {
        let clean_ext = match ext.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => "jpg",
            "webp" => "webp",
            "gif" => "gif",
            "bmp" => "bmp",
            _ => "png",
        };
        let path = loop {
            self.counter += 1;
            let p = format!("ppt/media/quickagentImg{}.{clean_ext}", self.counter);
            if !self.binaries.contains_key(&p)
                && self.zip.as_ref().is_none_or(|z| z.index_for_name(&p).is_none())
            {
                break p;
            }
        };
        self.binaries.insert(path.clone(), bytes.to_vec());
        self.extensions.insert(clean_ext.to_owned());
        let rid = rel_id(links);
        links.push(link(&rid, "image", &target(&path)));
        rid
    }
}

fn patch(s: &str, mut edits: Patches) -> String {
    let mut out = s.to_owned();
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    for (r, v) in edits.into_iter().rev() {
        out.replace_range(r, &v);
    }
    out
}

fn esc(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c < ' ' && !matches!(c, '\n' | '\t' | '\r')
                || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

fn inside(xml: &str, node: Node<'_, '_>) -> Option<Range<usize>> {
    let r = node.range();
    let tag = &xml[r.clone()];
    let local = opening_end(xml, node)? + 1;
    let close = r.start + tag.rfind("</")?;
    (local <= close).then_some(local..close)
}

fn opening_end(xml: &str, node: Node<'_, '_>) -> Option<usize> {
    let r = node.range();
    let tag = &xml[r.clone()];
    let mut quote = None;
    for (i, c) in tag.char_indices() {
        match (c, quote) {
            (c, Some(q)) if c == q => quote = None,
            ('\'' | '"', None) => quote = Some(c),
            ('>', None) => return Some(r.start + i),
            _ => {}
        }
    }
    None
}

fn attr_edit(
    xml: &str,
    node: Node<'_, '_>,
    name: &str,
    value: &str,
) -> Option<(Range<usize>, String)> {
    if let Some(a) = node
        .attributes()
        .find(|a| a.name() == name && a.namespace().is_none())
    {
        (a.value() != value).then(|| (a.range_value(), esc(value)))
    } else {
        let end = opening_end(xml, node)?;
        let at = end - usize::from(xml.as_bytes().get(end - 1) == Some(&b'/'));
        Some((at..at, format!(" {name}=\"{}\"", esc(value))))
    }
}

fn link(id: &str, kind: &str, target: &str) -> Link {
    Link {
        id: id.into(),
        kind: format!("{R}/{kind}"),
        target: target.into(),
        external: false,
    }
}

fn rel_xml(links: &[Link]) -> String {
    let mut out = format!("<Relationships xmlns=\"{RP}\">");
    for r in links {
        let mode = if r.external {
            " TargetMode=\"External\""
        } else {
            ""
        };
        out.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{mode}/>",
            esc(&r.id),
            esc(&r.kind),
            esc(&r.target)
        ));
    }
    out.push_str("</Relationships>");
    out
}

fn rel_id(links: &[Link]) -> String {
    (1..)
        .map(|i| format!("rIdQuickAgent{i}"))
        .find(|s| !links.iter().any(|r| &r.id == s))
        .expect("unused relationship ID")
}

fn target(path: &str) -> String {
    format!(
        "/{}",
        path.split('/')
            .map(|s| urlencoding::encode(s).into_owned())
            .collect::<Vec<_>>()
            .join("/")
    )
}

fn new_part(
    z: &Option<ZipArchive<Cursor<Arc<[u8]>>>>,
    parts: &BTreeMap<String, String>,
    dir: &str,
    kind: &str,
) -> String {
    (1..)
        .map(|i| format!("{dir}/quickagent{kind}{i}.xml"))
        .find(|p| {
            !parts.contains_key(p) && z.as_ref().is_none_or(|z| z.index_for_name(p).is_none())
        })
        .expect("unused part name")
}

fn point(v: f32, scale: f32) -> i64 {
    (v * scale).round().clamp(-272730423., 272730423.) as i64
}

fn position([x, y, w, h]: [f32; 4], deck: &PptDeck) -> [i64; 4] {
    [
        point(x, deck.width),
        point(y, deck.height),
        point(w, deck.width).max(1),
        point(h, deck.height).max(1),
    ]
}

fn xfrm(shape: &PptShape, deck: &PptDeck) -> String {
    let [x, y, w, h] = position(shape.xywh, deck);
    format!(
        "<a:xfrm xmlns:a=\"{A}\"><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm>"
    )
}

fn p_xfrm(shape: &PptShape, deck: &PptDeck) -> String {
    let [x, y, w, h] = position(shape.xywh, deck);
    format!(
        "<p:xfrm xmlns:p=\"{P}\" xmlns:a=\"{A}\"><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></p:xfrm>"
    )
}

#[allow(clippy::too_many_arguments)]
fn tx_inner(
    text: &str,
    size: f32,
    align: PptAlign,
    fg: u32,
    bold: bool,
    italic: bool,
    underline: bool,
    bullets: bool,
) -> String {
    let (sz, al, b) = ((size * 100.).round() as u32, align.xml(), u8::from(bold));
    let i_attr = if italic { " i=\"1\"" } else { "" };
    let u_attr = if underline { " u=\"sng\"" } else { "" };
    let bullet = if bullets {
        "<a:buChar char=\"•\"/>"
    } else {
        ""
    };
    text.split('\n')
        .map(|line| {
            format!(
                "<a:p xmlns:a=\"{A}\"><a:pPr algn=\"{al}\">{bullet}</a:pPr><a:r><a:rPr sz=\"{sz}\" b=\"{b}\"{i_attr}{u_attr}><a:solidFill><a:srgbClr val=\"{fg:06X}\"/></a:solidFill></a:rPr><a:t xml:space=\"preserve\">{}</a:t></a:r></a:p>",
                esc(line)
            )
        })
        .collect()
}

fn ln_xml(stroke: Option<u32>, width_pt: f32) -> String {
    if let Some(c) = stroke {
        let w = ((width_pt.max(0.5)) * 12_700.0).round() as i64;
        format!(
            "<a:ln xmlns:a=\"{A}\" w=\"{w}\"><a:solidFill><a:srgbClr val=\"{c:06X}\"/></a:solidFill></a:ln>"
        )
    } else {
        format!("<a:ln xmlns:a=\"{A}\"><a:noFill/></a:ln>")
    }
}

fn patch_text(
    xml: &str,
    body: Node<'_, '_>,
    now: &PptShape,
    old: &PptShape,
    edits: &mut Patches,
) {
    if now.valign != old.valign
        && let Some(bpr) = child(body, "bodyPr")
    {
        edits.extend(attr_edit(xml, bpr, "anchor", now.valign.xml()));
    }
    let text_changed = now.text != old.text;
    let align = (now.align != old.align).then(|| now.align.xml());
    let size = (now.size != old.size).then(|| ((now.size * 100.).round() as u32).to_string());
    let bold = (now.bold != old.bold).then_some(if now.bold { "1" } else { "0" });
    let style_rewrite = now.fg != old.fg
        || now.bullets != old.bullets
        || now.italic != old.italic
        || now.underline != old.underline;
    if !text_changed && align.is_none() && size.is_none() && bold.is_none() && !style_rewrite {
        return;
    }
    let pars: Vec<_> = body.children().filter(|n| named(*n, "p")).collect();
    let lines: Vec<_> = now.text.split('\n').collect();
    if style_rewrite
        || (text_changed
            && (lines.len() != pars.len()
                || pars.iter().any(|p| {
                    !p.children().any(|r| child(r, "t").is_some())
                        || p.children().any(|r| named(r, "br") || named(r, "fld"))
                })))
    {
        let replacement = tx_inner(
            &now.text,
            now.size,
            now.align,
            now.fg,
            now.bold,
            now.italic,
            now.underline,
            now.bullets,
        );
        if let (Some(first), Some(last)) = (pars.first(), pars.last()) {
            edits.push((first.range().start..last.range().end, replacement));
        } else if let Some(r) = inside(xml, body) {
            edits.push((r.end..r.end, replacement));
        }
        return;
    }
    for (i, p) in pars.into_iter().enumerate() {
        let Some(contents) = inside(xml, p) else {
            if align.is_some() || bold.is_some() {
                let range = p.range();
                let tag = xml[range.start + 1..range.end]
                    .split(|c: char| c.is_ascii_whitespace() || c == '/')
                    .next()
                    .unwrap();
                let mut inner = String::new();
                if let Some(align) = align {
                    inner.push_str(&format!("<a:pPr xmlns:a=\"{A}\" algn=\"{align}\"/>"));
                }
                if let Some(bold) = bold {
                    inner.push_str(&format!("<a:endParaRPr xmlns:a=\"{A}\" b=\"{bold}\"/>"));
                }
                edits.push((range.end - 2..range.end, format!(">{inner}</{tag}>")));
            }
            continue;
        };
        if let Some(align) = align {
            if let Some(props) = child(p, "pPr") {
                edits.extend(attr_edit(xml, props, "algn", align));
            } else {
                edits.push((
                    contents.start..contents.start,
                    format!("<a:pPr xmlns:a=\"{A}\" algn=\"{align}\"/>"),
                ));
            }
        }
        let mut first = true;
        for run in p.children().filter(|n| named(*n, "r") || named(*n, "fld")) {
            if let Some(t) = child(run, "t") {
                if text_changed {
                    let text = if first { lines[i] } else { "" };
                    if let Some(r) = inside(xml, t) {
                        edits.push((r, esc(text)));
                    } else {
                        edits.push((
                            t.range(),
                            format!(
                                "<a:t xmlns:a=\"{A}\" xml:space=\"preserve\">{}</a:t>",
                                esc(text)
                            ),
                        ));
                    }
                    first = false;
                }
                let attrs = [("sz", size.as_deref()), ("b", bold)];
                if let Some(props) = child(run, "rPr") {
                    for (name, value) in attrs {
                        if let Some(value) = value {
                            edits.extend(attr_edit(xml, props, name, value));
                        }
                    }
                } else if (size.is_some() || bold.is_some())
                    && let Some(r) = inside(xml, run)
                {
                    let mut props = format!("<a:rPr xmlns:a=\"{A}\"");
                    for (name, value) in attrs {
                        if let Some(value) = value {
                            props.push_str(&format!(" {name}=\"{value}\""));
                        }
                    }
                    props.push_str("/>");
                    edits.push((r.start..r.start, props));
                }
            }
        }
        if let Some(bold) = bold {
            if let Some(props) = child(p, "endParaRPr") {
                edits.extend(attr_edit(xml, props, "b", bold));
            } else if !p.children().any(|r| child(r, "t").is_some()) {
                edits.push((
                    contents.end..contents.end,
                    format!("<a:endParaRPr xmlns:a=\"{A}\" b=\"{bold}\"/>"),
                ));
            }
        }
    }
}

fn shapes_reordered(now: &PptSlide) -> bool {
    let mut last: Option<usize> = None;
    for s in &now.shapes {
        if let Some(idx) = s.index {
            if let Some(prev) = last
                && idx < prev
            {
                return true;
            }
            last = Some(idx);
        }
    }
    false
}

fn edit_slide(
    xml: &str,
    now: &PptSlide,
    old: &PptSlide,
    deck: &PptDeck,
    links: &mut Vec<Link>,
    media: &mut MediaCollector<'_>,
) -> Result<(String, bool)> {
    // If Z-order changed and slide has no uneditable unsupported nodes, cleanly re-emit slide XML.
    if shapes_reordered(now) && !now.unsupported {
        return Ok((slide_xml(now, deck, links, media), true));
    }
    let mut added = now.shapes.iter().filter(|s| s.index.is_none()).peekable();
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    let Some(tree) = tree(root) else {
        ensure!(added.peek().is_none(), "Missing slide shape tree");
        return Ok((xml.into(), false));
    };
    let nodes: Vec<_> = tree.children().filter(Node::is_element).collect();
    let current: BTreeMap<_, _> = now
        .shapes
        .iter()
        .filter_map(|s| Some((s.index?, s)))
        .collect();
    let mut edits = vec![];
    let mut links_dirty = false;

    if now.background != old.background
        && let Some(csld) = child(root, "cSld")
    {
        let bg_xml = format!(
            "<p:bg xmlns:p=\"{P}\" xmlns:a=\"{A}\"><p:bgPr><a:solidFill><a:srgbClr val=\"{:06X}\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>",
            now.background
        );
        if let Some(bg) = child(csld, "bg") {
            edits.push((bg.range(), bg_xml));
        } else if let Some(r) = inside(xml, csld) {
            edits.push((r.start..r.start, bg_xml));
        }
    }

    for orig in &old.shapes {
        let Some(index) = orig.index else { continue };
        let Some(&n) = nodes.get(index) else {
            continue;
        };
        let Some(&shape) = current.get(&index) else {
            if !matches!(orig.visual, PptVisual::Unsupported) {
                edits.push((n.range(), String::new()));
            }
            continue;
        };
        // If a table's content or geometry changed, rewrite the whole graphicFrame cleanly.
        if matches!(shape.visual, PptVisual::Table { .. }) && shape != orig {
            let id = descendant(n, "cNvPr")
                .and_then(|c| c.attribute("id")?.parse::<u32>().ok())
                .unwrap_or((index as u32) + 2);
            edits.push((n.range(), shape_xml(shape, deck, id, links, media)));
            continue;
        }
        if shape.text_box
            && let Some(body) = child(n, "txBody")
        {
            patch_text(xml, body, shape, orig, &mut edits);
        }
        if shape.xywh != orig.xywh
            && let Some(props) = child(n, "spPr")
        {
            let [x, y, w, h] = position(shape.xywh, deck);
            if let Some(xf) = child(props, "xfrm")
                .filter(|n| child(*n, "off").is_some() && child(*n, "ext").is_some())
            {
                for (sub, a, b, v1, v2) in [("off", "x", "y", x, y), ("ext", "cx", "cy", w, h)] {
                    let sub = child(xf, sub).unwrap();
                    edits.extend(attr_edit(xml, sub, a, &v1.to_string()));
                    edits.extend(attr_edit(xml, sub, b, &v2.to_string()));
                }
            } else if let Some(xf) = child(props, "xfrm") {
                edits.push((xf.range(), xfrm(shape, deck)));
            } else if let Some(r) = inside(xml, props) {
                edits.push((r.start..r.start, xfrm(shape, deck)));
            } else {
                edits.push((
                    props.range(),
                    format!("<p:spPr xmlns:p=\"{P}\">{}</p:spPr>", xfrm(shape, deck)),
                ));
            }
        }
        if shape.fill != orig.fill
            && let Some(props) = child(n, "spPr")
        {
            let fill_xml = shape.fill.map_or_else(
                || format!("<a:noFill xmlns:a=\"{A}\"/>"),
                |c| {
                    format!(
                        "<a:solidFill xmlns:a=\"{A}\"><a:srgbClr val=\"{c:06X}\"/></a:solidFill>"
                    )
                },
            );
            if let Some(sf) = child(props, "solidFill").or_else(|| child(props, "noFill")) {
                edits.push((sf.range(), fill_xml));
            } else if let Some(ln) = child(props, "ln") {
                edits.push((ln.range().start..ln.range().start, fill_xml));
            } else if let Some(r) = inside(xml, props) {
                edits.push((r.end..r.end, fill_xml));
            }
        }
        if (shape.stroke != orig.stroke
            || (shape.stroke_width_pt - orig.stroke_width_pt).abs() > 0.05)
            && let Some(props) = child(n, "spPr")
        {
            let stroke_xml = ln_xml(shape.stroke, shape.stroke_width_pt);
            if let Some(ln) = child(props, "ln") {
                edits.push((ln.range(), stroke_xml));
            } else if let Some(r) = inside(xml, props) {
                edits.push((r.end..r.end, stroke_xml));
            }
        }
    }
    if added.peek().is_some() {
        let used: BTreeSet<u32> = doc
            .descendants()
            .filter(|n| named(*n, "cNvPr"))
            .filter_map(|n| n.attribute("id")?.parse().ok())
            .collect();
        let mut ids = (1..=u32::MAX).filter(|id| !used.contains(id));
        let mut shapes = String::new();
        let links_before = links.len();
        for shape in added {
            let id = ids.next().context("No unused shape ID")?;
            shapes.push_str(&shape_xml(shape, deck, id, links, media));
        }
        if links.len() != links_before {
            links_dirty = true;
        }
        let at = if let Some(ext) = child(tree, "extLst") {
            ext.range().start
        } else {
            inside(xml, tree).context("Invalid slide shape tree")?.end
        };
        edits.push((at..at, shapes));
    }
    Ok((patch(xml, edits), links_dirty))
}

fn group() -> &'static str {
    "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"
}

fn default_mapping() -> &'static str {
    "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>"
}

fn slide_xml(
    slide: &PptSlide,
    deck: &PptDeck,
    links: &mut Vec<Link>,
    media: &mut MediaCollector<'_>,
) -> String {
    let mut out = format!(
        "<p:sld xmlns:p=\"{P}\" xmlns:a=\"{A}\" xmlns:r=\"{R}\" showMasterSp=\"0\"><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"{:06X}\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree>{}",
        slide.background,
        group()
    );
    for (i, s) in slide.shapes.iter().enumerate() {
        out.push_str(&shape_xml(s, deck, i as u32 + 2, links, media));
    }
    out.push_str(&format!(
        "</p:spTree></p:cSld>{}</p:sld>",
        default_mapping()
    ));
    out
}

fn table_xml(
    s: &PptShape,
    rows: &[Vec<String>],
    header_fill: u32,
    deck: &PptDeck,
    id: u32,
) -> String {
    let [_, _, total_w, total_h] = position(s.xywh, deck);
    let r_cnt = rows.len().max(1);
    let c_cnt = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let col_w = (total_w / c_cnt as i64).max(100_000);
    let row_h = (total_h / r_cnt as i64).max(200_000);
    let mut grid = String::new();
    for _ in 0..c_cnt {
        grid.push_str(&format!("<a:gridCol w=\"{col_w}\"/>"));
    }
    let mut rows_xml = String::new();
    let border_hex = s.stroke.unwrap_or(0xcbd5e1);
    let border_ln = format!(
        "<a:solidFill><a:srgbClr val=\"{border_hex:06X}\"/></a:solidFill>"
    );
    for (ri, row) in rows.iter().enumerate() {
        rows_xml.push_str(&format!("<a:tr h=\"{row_h}\">"));
        for ci in 0..c_cnt {
            let cell_text = row.get(ci).map(String::as_str).unwrap_or("");
            let is_hdr = ri == 0;
            let bg_hex = if is_hdr {
                header_fill
            } else if ri % 2 == 1 {
                0xffffff
            } else {
                0xf8fafc
            };
            let fg_hex = if is_hdr { 0xffffff } else { s.fg };
            let tx = tx_inner(
                cell_text,
                s.size.clamp(10.0, 24.0),
                PptAlign::Left,
                fg_hex,
                is_hdr,
                false,
                false,
                false,
            );
            rows_xml.push_str(&format!(
                "<a:tc><a:txBody><a:bodyPr anchor=\"ctr\"/><a:lstStyle/>{tx}</a:txBody><a:tcPr anchor=\"ctr\"><a:lnL w=\"9525\">{border_ln}</a:lnL><a:lnR w=\"9525\">{border_ln}</a:lnR><a:lnT w=\"9525\">{border_ln}</a:lnT><a:lnB w=\"9525\">{border_ln}</a:lnB><a:solidFill><a:srgbClr val=\"{bg_hex:06X}\"/></a:solidFill></a:tcPr></a:tc>"
            ));
        }
        rows_xml.push_str("</a:tr>");
    }
    format!(
        "<p:graphicFrame xmlns:p=\"{P}\" xmlns:a=\"{A}\"><p:nvGraphicFramePr><p:cNvPr id=\"{id}\" name=\"{}\"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>{}<a:graphic><a:graphicData uri=\"{TBL_URI}\"><a:tbl><a:tblPr firstRow=\"1\" bandRow=\"1\"/><a:tblGrid>{grid}</a:tblGrid>{rows_xml}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>",
        esc(&s.name),
        p_xfrm(s, deck)
    )
}

fn shape_xml(
    s: &PptShape,
    deck: &PptDeck,
    id: u32,
    links: &mut Vec<Link>,
    media: &mut MediaCollector<'_>,
) -> String {
    match &s.visual {
        PptVisual::Image { bytes, ext } => {
            let rid = media.register_image(bytes, ext, links);
            return format!(
                "<p:pic xmlns:p=\"{P}\" xmlns:a=\"{A}\" xmlns:r=\"{R}\"><p:nvPicPr><p:cNvPr id=\"{id}\" name=\"{}\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>{}</p:spPr></p:pic>",
                esc(&s.name),
                xfrm(s, deck),
                ln_xml(s.stroke, s.stroke_width_pt),
            );
        }
        PptVisual::Table { rows, header_fill } => {
            return table_xml(s, rows, *header_fill, deck, id);
        }
        _ => {}
    }

    let ph = if s.title {
        "<p:ph type=\"title\"/>"
    } else {
        ""
    };
    let fill = s.fill.map_or_else(
        || "<a:noFill/>".into(),
        |c| format!("<a:solidFill><a:srgbClr val=\"{c:06X}\"/></a:solidFill>"),
    );
    let geom = match s.visual {
        PptVisual::Oval => "ellipse",
        PptVisual::RoundRect => "roundRect",
        PptVisual::Arrow => "rightArrow",
        PptVisual::Line => "line",
        _ => "rect",
    };
    let stroke = ln_xml(s.stroke, s.stroke_width_pt);
    let mut out = format!(
        "<p:sp xmlns:p=\"{P}\" xmlns:a=\"{A}\"><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{}\"/><p:cNvSpPr txBox=\"{}\"/><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr>{}<a:prstGeom prst=\"{geom}\"><a:avLst/></a:prstGeom>{fill}{stroke}</p:spPr>",
        esc(&s.name),
        u8::from(s.text_box),
        xfrm(s, deck)
    );
    if s.text_box {
        out.push_str(&format!(
            "<p:txBody><a:bodyPr anchor=\"{}\" lIns=\"0\" rIns=\"0\" tIns=\"0\" bIns=\"0\"/><a:lstStyle/>{}</p:txBody>",
            s.valign.xml(),
            tx_inner(&s.text, s.size, s.align, s.fg, s.bold, s.italic, s.underline, s.bullets)
        ));
    }
    out.push_str("</p:sp>");
    out
}

fn notes_shape(s: &str) -> String {
    format!(
        "<p:sp xmlns:p=\"{P}\" xmlns:a=\"{A}\"><p:nvSpPr><p:cNvPr id=\"2000000000\" name=\"Notes Body\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{}</p:txBody></p:sp>",
        tx_inner(s, 12., PptAlign::Left, 0x222222, false, false, false, false)
    )
}

fn notes_xml(s: &str) -> String {
    format!(
        "<p:notes xmlns:p=\"{P}\" xmlns:a=\"{A}\"><p:cSld><p:spTree>{}{}</p:spTree></p:cSld>{}</p:notes>",
        group(),
        notes_shape(s),
        default_mapping()
    )
}

fn edit_notes(xml: &str, s: &str) -> Result<String> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    if let Some(body) = notes_body(root) {
        let orig = text_of(body);
        let mut old = make_shape("Notes", &orig, [0.; 4], 12., 0x222222, None, false, false);
        old.bullets = descendant(body, "buChar").is_some();
        let mut now = old.clone();
        now.text = s.into();
        let mut edits = vec![];
        patch_text(xml, body, &now, &old, &mut edits);
        return Ok(patch(xml, edits));
    }
    let r = tree(root)
        .and_then(|t| inside(xml, t))
        .context("Missing notes shape tree")?;
    Ok(patch(xml, vec![(r.end..r.end, notes_shape(s))]))
}

fn content_type(p: &str, kind: &str) -> String {
    let ext = if kind == "presentation" {
        "main+xml"
    } else {
        "xml"
    };
    format!(
        "<Override xmlns=\"{CT}\" PartName=\"{}\" ContentType=\"{MIME}.{kind}.{ext}\"/>",
        esc(&target(p))
    )
}

fn image_default_ct(ext: &str) -> (&'static str, &'static str) {
    match ext {
        "jpg" | "jpeg" => ("jpg", "image/jpeg"),
        "webp" => ("webp", "image/webp"),
        "gif" => ("gif", "image/gif"),
        "bmp" => ("bmp", "image/bmp"),
        _ => ("png", "image/png"),
    }
}

fn seed(deck: &PptDeck, parts: &mut BTreeMap<String, String>) -> (String, Vec<Link>, String) {
    const MASTER: &str = "ppt/slideMasters/slideMaster1.xml";
    const THEME: &str = "ppt/theme/theme1.xml";
    parts.insert(
        "_rels/.rels".into(),
        rel_xml(&[link("rId1", "officeDocument", "ppt/presentation.xml")]),
    );
    parts.insert(
        rel_name(MASTER),
        rel_xml(&[
            link("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
            link("rId2", "theme", "../theme/theme1.xml"),
        ]),
    );
    parts.insert(
        rel_name(SEED_LAYOUT),
        rel_xml(&[link(
            "rId1",
            "slideMaster",
            "../slideMasters/slideMaster1.xml",
        )]),
    );
    parts.insert(
        MASTER.into(),
        format!(
            "<p:sldMaster xmlns:p=\"{P}\" xmlns:a=\"{A}\" xmlns:r=\"{R}\"><p:cSld><p:spTree>{}</p:spTree></p:cSld>{}<p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle/><p:bodyStyle/><p:otherStyle/></p:txStyles></p:sldMaster>",
            group(),
            color_map()
        ),
    );
    parts.insert(
        SEED_LAYOUT.into(),
        format!(
            "<p:sldLayout xmlns:p=\"{P}\" xmlns:a=\"{A}\" type=\"blank\" preserve=\"1\"><p:cSld name=\"Blank\"><p:spTree>{}</p:spTree></p:cSld>{}</p:sldLayout>",
            group(),
            default_mapping()
        ),
    );
    parts.insert(THEME.into(), theme_xml());
    let ct = format!(
        "<Types xmlns=\"{CT}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>{}{}{}<Override PartName=\"/{THEME}\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/></Types>",
        content_type(PRES, "presentation"),
        content_type(MASTER, "slideMaster"),
        content_type(SEED_LAYOUT, "slideLayout")
    );
    let pres = format!(
        "<p:presentation xmlns:p=\"{P}\" xmlns:r=\"{R}\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst><p:sldIdLst></p:sldIdLst><p:sldSz cx=\"{}\" cy=\"{}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/></p:presentation>",
        deck.width as i64, deck.height as i64
    );
    (
        pres,
        vec![link("rId1", "slideMaster", "slideMasters/slideMaster1.xml")],
        ct,
    )
}

fn color_map() -> &'static str {
    "<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>"
}

fn theme_xml() -> String {
    let colors = [
        ("dk1", "172F47"),
        ("lt1", "FFFFFF"),
        ("dk2", "304455"),
        ("lt2", "F8FCFA"),
        ("accent1", "087164"),
        ("accent2", "23575C"),
        ("accent3", "C2914D"),
        ("accent4", "40599D"),
        ("accent5", "7C586C"),
        ("accent6", "6E794D"),
        ("hlink", "0758A0"),
        ("folHlink", "7B4B82"),
    ];
    let colors: String = colors
        .iter()
        .map(|(k, v)| format!("<a:{k}><a:srgbClr val=\"{v}\"/></a:{k}>"))
        .collect();
    let font = "<a:latin typeface=\"Aptos\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/>";
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>";
    let line = format!("<a:ln w=\"9525\">{fill}<a:prstDash val=\"solid\"/></a:ln>");
    format!(
        "<a:theme xmlns:a=\"{A}\" name=\"QuickAgent\"><a:themeElements><a:clrScheme name=\"Fieldnotes\">{colors}</a:clrScheme><a:fontScheme name=\"Default\"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name=\"Default\"><a:fillStyleLst>{fill}{fill}{fill}</a:fillStyleLst><a:lnStyleLst>{line}{line}{line}</a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst>{fill}{fill}{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"
    )
}

fn write_zip<W: Write + std::io::Seek>(deck: &PptDeck, sink: W) -> Result<()> {
    ensure!(!deck.slides.is_empty(), "请至少保留 1 页幻灯片");
    let mut writer = ZipWriter::new(sink);
    let mut parts = BTreeMap::new();
    let mut binaries = BTreeMap::<String, Vec<u8>>::new();
    let mut img_exts = BTreeSet::<String>::new();
    let mut zip = deck
        .source
        .as_ref()
        .map(|s| ZipArchive::new(Cursor::new(s.bytes.clone())))
        .transpose()?;
    let (presentation, mut pres_links, types) = if let Some(z) = zip.as_mut() {
        (
            xml(z, PRES)?,
            relationships(z, PRES)?,
            xml(z, "[Content_Types].xml")?,
        )
    } else {
        seed(deck, &mut parts)
    };
    let doc = Document::parse(&presentation)?;
    let root = doc.root_element();
    let ids = child(root, "sldIdLst").context("Missing slide list")?;
    let old_ids: Vec<_> = ids.children().filter(|n| named(*n, "sldId")).collect();
    let original_ids = old_ids
        .iter()
        .map(|n| n.attribute("id"))
        .collect::<Vec<_>>();
    let structural = deck.slides.len() != old_ids.len()
        || deck
            .slides
            .iter()
            .enumerate()
            .any(|(i, s)| !s.primary || s.source != Some(i));
    let mut id_list = String::new();
    let mut additions = String::new();
    let mut note_master = pres_links
        .iter()
        .find(|l| l.is("notesMaster") && !l.external)
        .and_then(|l| part(PRES, &l.target));
    let mut master_xml = None;
    let mut allocate_id = 256_u32;
    let fallback_layout = deck
        .source
        .as_ref()
        .and_then(|s| {
            s.slides.iter().find_map(|q| {
                q.links
                    .iter()
                    .find(|l| l.is("slideLayout") && !l.external)
                    .and_then(|l| part(&q.path, &l.target))
            })
        })
        .unwrap_or_else(|| SEED_LAYOUT.into());
    let mut media_counter = 0usize;

    for slide in &deck.slides {
        let src = slide
            .source
            .and_then(|i| deck.source.as_ref().map(|s| (&s.slides[i], &s.original[i])));
        let original = src.filter(|_| slide.primary);
        let part_path = if let Some((s, _)) = original {
            s.path.clone()
        } else {
            let dir = src
                .and_then(|(s, _)| s.path.rsplit_once('/').map(|(d, _)| d))
                .unwrap_or("ppt/slides");
            new_part(&zip, &parts, dir, "Slide")
        };
        if let Some((s, _)) = original {
            let n = old_ids
                .iter()
                .find(|n| rel_attr(**n, "id") == Some(&s.rid) && n.attribute("id") == Some(&s.id))
                .context("Missing original slide ID")?;
            id_list.push_str(&presentation[n.range()]);
        } else {
            while original_ids
                .iter()
                .flatten()
                .any(|i| i.parse::<u32>().ok() == Some(allocate_id))
            {
                allocate_id += 1;
            }
            let rid = rel_id(&pres_links);
            pres_links.push(link(&rid, "slide", &target(&part_path)));
            id_list.push_str(&format!(
                "<p:sldId xmlns:p=\"{}\" xmlns:r=\"{R}\" id=\"{allocate_id}\" r:id=\"{rid}\"/>",
                ids.tag_name().namespace().unwrap_or(P)
            ));
            allocate_id += 1;
            additions.push_str(&content_type(&part_path, "slide"));
        }
        let mut links = src
            .map(|(s, _)| s.links.clone())
            .unwrap_or_else(|| vec![link("rId1", "slideLayout", &target(&fallback_layout))]);
        let mut links_dirty = false;
        if let Some((s, old)) = src {
            let data = {
                let z = zip.as_mut().expect("source ZIP");
                xml(z, &s.path)?
            };
            let mut media = MediaCollector {
                zip: &zip,
                binaries: &mut binaries,
                extensions: &mut img_exts,
                counter: media_counter,
            };
            let (updated, ldirty) = edit_slide(&data, slide, old, deck, &mut links, &mut media)?;
            media_counter = media.counter;
            links_dirty |= ldirty;
            if !slide.primary || data != updated {
                parts.insert(part_path.clone(), updated);
            }
        } else {
            let mut media = MediaCollector {
                zip: &zip,
                binaries: &mut binaries,
                extensions: &mut img_exts,
                counter: media_counter,
            };
            let built = slide_xml(slide, deck, &mut links, &mut media);
            media_counter = media.counter;
            parts.insert(part_path.clone(), built);
            links_dirty = true;
        }
        let note_src = src.and_then(|(s, _)| s.notes.as_ref());
        let note_changed = src.is_none_or(|(_, s)| slide.notes != s.notes);
        let copy_note = !slide.primary && note_src.is_some();
        let add_note = note_src.is_none() && !slide.notes.is_empty();
        if let Some(n) = note_src.filter(|_| slide.primary && note_changed) {
            let data = xml(zip.as_mut().expect("source ZIP"), n)?;
            parts.insert(n.clone(), edit_notes(&data, &slide.notes)?);
        } else if copy_note || add_note {
            let dir = note_src
                .and_then(|p| p.rsplit_once('/').map(|(d, _)| d))
                .unwrap_or("ppt/notesSlides");
            let n = new_part(&zip, &parts, dir, "Notes");
            let nxml = if let Some(src) = note_src {
                let data = xml(zip.as_mut().expect("source ZIP"), src)?;
                if note_changed {
                    edit_notes(&data, &slide.notes)?
                } else {
                    data
                }
            } else {
                notes_xml(&slide.notes)
            };
            parts.insert(n.clone(), nxml);
            additions.push_str(&content_type(&n, "notesSlide"));
            let mut note_links = match (note_src, zip.as_mut()) {
                (Some(p), Some(z)) => relationships(z, p)?,
                _ => vec![],
            };
            if let Some(l) = note_links.iter_mut().find(|l| l.is("slide")) {
                l.target = target(&part_path);
            } else {
                note_links.push(link(&rel_id(&note_links), "slide", &target(&part_path)));
            }
            if !note_links.iter().any(|l| l.is("notesMaster")) {
                if note_master.is_none() {
                    let theme = "ppt/theme/quickagentNotesTheme.xml";
                    let notes = format!(
                        "<p:notesMaster xmlns:p=\"{P}\" xmlns:a=\"{A}\"><p:cSld><p:spTree>{}{}</p:spTree></p:cSld>{}<p:notesStyle/></p:notesMaster>",
                        group(),
                        notes_shape(""),
                        color_map()
                    );
                    parts.insert(NOTES_MASTER.into(), notes);
                    parts.insert(theme.into(), theme_xml());
                    parts.insert(
                        rel_name(NOTES_MASTER),
                        rel_xml(&[link("rId1", "theme", &target(theme))]),
                    );
                    additions.push_str(&content_type(NOTES_MASTER, "notesMaster"));
                    additions.push_str(&format!(
                        "<Override xmlns=\"{CT}\" PartName=\"/{theme}\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>"
                    ));
                    let rid = rel_id(&pres_links);
                    pres_links.push(link(&rid, "notesMaster", &target(NOTES_MASTER)));
                    master_xml = Some(format!(
                        "<p:notesMasterIdLst xmlns:p=\"{P}\" xmlns:r=\"{R}\"><p:notesMasterId r:id=\"{rid}\"/></p:notesMasterIdLst>"
                    ));
                    note_master = Some(NOTES_MASTER.into());
                }
                let rid = rel_id(&note_links);
                note_links.push(link(
                    &rid,
                    "notesMaster",
                    &target(note_master.as_deref().unwrap()),
                ));
            }
            parts.insert(rel_name(&n), rel_xml(&note_links));
            if let Some(l) = links.iter_mut().find(|l| l.is("notesSlide")) {
                l.target = target(&n);
            } else {
                let rid = rel_id(&links);
                links.push(link(&rid, "notesSlide", &target(&n)));
            }
            links_dirty = true;
        }
        if !slide.primary || add_note || links_dirty {
            parts.insert(rel_name(&part_path), rel_xml(&links));
        }
    }
    if structural || master_xml.is_some() {
        let mut p = vec![];
        if structural {
            p.push((
                inside(&presentation, ids).context("Unsupported slide list syntax")?,
                id_list,
            ));
        }
        if let Some(m) = master_xml {
            let at = child(root, "sldMasterIdLst").map_or(ids.range().start, |n| n.range().end);
            p.push((at..at, m));
        }
        parts.insert(PRES.into(), patch(&presentation, p));
        parts.insert(rel_name(PRES), rel_xml(&pres_links));
    }
    // Add Default content types for newly embedded image extensions if missing from [Content_Types].xml
    for ext in &img_exts {
        let (e, mime) = image_default_ct(ext);
        let needle = format!("Extension=\"{e}\"");
        if !types.contains(&needle) {
            additions.push_str(&format!(
                "<Default xmlns=\"{CT}\" Extension=\"{e}\" ContentType=\"{mime}\"/>"
            ));
        }
    }
    if !additions.is_empty() || zip.is_none() {
        let at = types.rfind("</").context("Invalid content types")?;
        parts.insert(
            "[Content_Types].xml".into(),
            patch(&types, vec![(at..at, additions)]),
        );
    }
    if let Some(z) = zip.as_mut() {
        for i in 0..z.len() {
            let part = z.by_index_raw(i)?;
            if !parts.contains_key(part.name()) && !binaries.contains_key(part.name()) {
                writer.raw_copy_file(part)?;
            }
        }
    }
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (p, xml) in parts {
        Document::parse(&xml).with_context(|| format!("Invalid generated XML: {p}"))?;
        writer.start_file(p, opt)?;
        writer.write_all(xml.as_bytes())?;
    }
    for (p, bytes) in binaries {
        writer.start_file(p, opt)?;
        writer.write_all(&bytes)?;
    }
    writer.finish()?;
    Ok(())
}

pub fn to_bytes(deck: &PptDeck) -> Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    write_zip(deck, &mut buf)?;
    Ok(buf.into_inner())
}

pub fn export(deck: &PptDeck, path: &Path, replace: bool) -> Result<()> {
    ensure!(!deck.slides.is_empty(), "请至少保留 1 页幻灯片");
    if replace && path.exists() {
        ensure!(
            path.symlink_metadata()?.file_type().is_file(),
            "保存目标必须是普通文件"
        );
    }
    let parent = path.parent().context("导出路径缺少父目录")?;
    std::fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    write_zip(deck, file.as_file_mut())?;
    file.as_file().sync_all()?;
    if replace {
        file.persist(path).context("无法覆盖保存演示文稿")?;
    } else if let Err(e) = file.persist_noclobber(path) {
        bail!("目标文件已存在，无法覆盖导出: {}", e.error);
    }
    Ok(())
}
