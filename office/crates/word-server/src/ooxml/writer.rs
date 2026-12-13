use super::{
    package::Parts,
    reader::{decode, direct_editable_run},
    *,
};
use crate::ast::{Block, BlockStyle, Cell, Document, Media, Page, Row, Run};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::{BTreeMap, HashSet},
    ops::Range,
};

pub fn export(doc: &Document) -> Result<Vec<u8>> {
    let original = doc
        .preserved_package_base64
        .as_ref()
        .map(|b64| STANDARD.decode(b64))
        .transpose()?;
    let mut parts = match &original {
        Some(b) => package::read(b)?,
        None => template::new_package(),
    };
    let before = original
        .as_ref()
        .map(|_| decode(&parts).map(|s| s.doc))
        .transpose()?;
    if let Some(old) = &before
        && doc.title == old.title
        && doc.page == old.page
        && doc.blocks == old.blocks
        && doc.media == old.media
        && doc.block_styles == old.block_styles
        && doc.comments == old.comments
    {
        return Ok(original.unwrap());
    }
    doc.validate()?;
    let mut ctx = Writer {
        list: [1, 2],
        heading_styles: Default::default(),
        images: BTreeMap::new(),
        drawing_id: 0,
    };
    prepare_parts(&mut parts, &mut ctx, doc, before.as_ref())?;
    let xml = edit_document(&parts, &mut ctx, doc, before.as_ref())?;
    parts.insert(DOC.into(), xml.into_bytes());
    if before.as_ref().is_none_or(|b| b.title != doc.title) {
        write_title(&mut parts, &doc.title)?;
    }
    if before.as_ref().is_none_or(|b| b.comments != doc.comments) {
        write_comments(&mut parts, &doc.comments)?;
    }
    // Validate generated XML before publishing, including any spliced fragments.
    for name in [DOC, DOC_RELS, CONTENT_TYPES, CORE, STYLES, NUM] {
        xml_check(&parts, name)?;
    }
    if parts.contains_key(COMMENTS) {
        xml_check(&parts, COMMENTS)?;
    }
    package::write(&parts)
}
fn xml_check(parts: &Parts, name: &str) -> Result<()> {
    xml(parts, name).with_context(|| format!("invalid output part {name}"))?;
    Ok(())
}

struct Writer {
    list: [u32; 2],
    heading_styles: [String; 4],
    images: BTreeMap<String, String>,
    drawing_id: u32,
}
const PREFIXES: [(&str, &str); 7] = [
    ("w", W),
    ("r", R),
    ("wp", WP),
    ("a", A),
    ("pic", PIC),
    ("mc", MC),
    ("de", DE),
];
fn edit_document(
    parts: &Parts,
    ctx: &mut Writer,
    doc: &Document,
    before: Option<&Document>,
) -> Result<String> {
    let sections;
    let Some(old) = before else {
        let mut ns = String::new();
        for (p, url) in PREFIXES {
            ns += &format!(r#" xmlns:{p}="{url}""#);
        }
        let mut body = String::new();
        for block in &doc.blocks {
            body += &render_block(block, doc.block_styles.get(block.id()), ctx)?;
        }
        sections = render_section(&doc.page)?;
        return Ok(format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document{ns} mc:Ignorable="de"><w:body>{body}{sections}</w:body></w:document>"#
        ));
    };
    let source = decode(parts)?;
    let raw = std::str::from_utf8(&parts[DOC])?;
    let tree = roxmltree::Document::parse(raw)?;
    let root = tree.root_element();
    let body = child(root, "body").unwrap();
    let mut ns = String::new();
    for (p, url) in PREFIXES {
        if let Some(existing) = root.lookup_namespace_uri(Some(p)) {
            ensure!(existing == url, "conflicting OOXML prefix {p}");
        } else {
            ns += &format!(r#" xmlns:{p}="{url}""#);
        }
        ensure!(
            body.lookup_namespace_uri(Some(p)).is_none_or(|s| s == url),
            "conflicting body prefix {p}"
        );
    }
    let mut edits = Vec::new();
    let ignorable = root
        .attributes()
        .find(|a| a.namespace() == Some(MC) && a.name() == "Ignorable");
    if let Some(a) = ignorable {
        if !a.value().split_whitespace().any(|p| p == "de") {
            edits.push((a.range_value(), format!("{} de", esc(a.value()))));
        }
    } else {
        ns += r#" mc:Ignorable="de""#;
    }
    edits.push((
        name_end(raw, source.root_range.start)..name_end(raw, source.root_range.start),
        ns,
    ));
    if old.blocks != doc.blocks || old.media != doc.media || old.block_styles != doc.block_styles {
        let span = inner(raw, body)?;
        let old_nodes: BTreeMap<_, _> = body
            .children()
            .filter(Node::is_element)
            .map(|n| (n.range().start, n))
            .collect();
        let mut anchors = BTreeMap::new();
        for (i, b) in old.blocks.iter().enumerate() {
            let range = &source.blocks[b.id()];
            anchors.insert(b.id(), (i, b, old_nodes[&range.start]));
        }
        let items = doc.blocks.iter().enumerate().map(|(i,b)| -> Result<_> {
            let new_style = doc.block_styles.get(b.id());
            if let Some(&(was,old_b,n)) = anchors.get(b.id()) {
                let old_style = old.block_styles.get(b.id());
                let image_changed = matches!(b, Block::Image {media_id,..} if old.media.get(media_id)!=doc.media.get(media_id));
                if b == old_b && !image_changed && old_style == new_style { return Ok((Some(n), if was==i { raw[n.range()].into() } else { ensure_id(raw,n,b.id()) })); }
                Ok((Some(n), patch_block(raw,n,old_b,b,old_style,new_style,ctx)?))
            } else { Ok((None,render_block(b,new_style,ctx)?)) }
        }).collect::<Result<Vec<_>>>()?;
        let mut after = weave(
            raw,
            span.clone(),
            anchors.values().map(|x| x.2),
            items,
            source.sections.as_ref().map(|r| r.start),
        );
        if old.page != doc.page || source.sections.is_none() {
            let section = child(body, "sectPr");
            let updated = section.map_or_else(
                || render_section(&doc.page),
                |s| patch_section(raw, s, &doc.page),
            )?;
            if let Some(range) = &source.sections {
                // The section node is always in the unchanged tail.
                let end = after.len() - (span.end - range.end);
                after.replace_range(end - range.len()..end, &updated);
            } else {
                after.push_str(&updated);
            }
        }
        edits.push((span, after));
    } else if old.page != doc.page {
        if let Some(n) = child(body, "sectPr") {
            edits.push((n.range(), patch_section(raw, n, &doc.page)?));
        } else {
            let span = inner(raw, body)?;
            edits.push((span.end..span.end, render_section(&doc.page)?));
        }
    }
    Ok(apply(raw, 0..raw.len(), edits))
}

fn name_end(s: &str, start: usize) -> usize {
    start
        + 1
        + s[start + 1..]
            .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
            .unwrap()
}
fn tag_end(s: &str, start: usize) -> usize {
    let mut quote = 0;
    for (i, b) in s.as_bytes().iter().copied().enumerate().skip(start + 1) {
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'\'' || b == b'"' {
            quote = b;
        } else if b == b'>' {
            return i;
        }
    }
    unreachable!("well-formed XML")
}
fn inner(raw: &str, n: Node<'_, '_>) -> Result<Range<usize>> {
    let r = n.range();
    let end = tag_end(raw, r.start);
    ensure!(
        raw.as_bytes()[end - 1] != b'/',
        "cannot edit self-closing container {}",
        n.tag_name().name()
    );
    Ok(end + 1
        ..(r.start
            + raw[r.clone()]
                .rfind("</")
                .context("missing XML close tag")?))
}
fn apply(raw: &str, span: Range<usize>, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by(|a, b| a.0.start.cmp(&b.0.start).then(a.0.end.cmp(&b.0.end)));
    let mut at = span.start;
    let mut out = String::new();
    for (r, into) in edits {
        out.push_str(&raw[at..r.start]);
        out.push_str(&into);
        at = r.end;
    }
    out.push_str(&raw[at..span.end]);
    out
}
// Keep every unmodeled byte in its original gap; deleted nodes never take their surrounding XML with them.
fn weave<'a, 'b>(
    raw: &str,
    span: Range<usize>,
    nodes: impl IntoIterator<Item = Node<'a, 'b>>,
    items: Vec<(Option<Node<'a, 'b>>, String)>,
    tail_start: Option<usize>,
) -> String {
    let mut nodes: Vec<_> = nodes.into_iter().collect();
    nodes.sort_by_key(|n| n.range().start);
    let surviving: HashSet<_> = items
        .iter()
        .filter_map(|(n, _)| n.map(|n| n.range().start))
        .collect();
    let mut cursor = nodes.first().map_or(span.start, |n| n.range().start);
    let mut out = raw[span.start..cursor].to_owned();
    let mut gap = String::new();
    let mut gaps = BTreeMap::new();
    for n in nodes {
        let r = n.range();
        gap += &raw[cursor..r.start];
        cursor = r.end;
        if surviving.contains(&r.start) {
            gaps.insert(r.start, std::mem::take(&mut gap));
        }
    }
    let tail = tail_start.unwrap_or(span.end);
    if surviving.is_empty() && cursor <= tail {
        gap += &raw[cursor..tail];
        out.push_str(&gap);
        gap.clear();
        cursor = tail;
    }
    for (n, text) in items {
        if let Some(n) = n
            && let Some(leading) = gaps.remove(&n.range().start)
        {
            out += &leading;
        }
        out += &text;
    }
    out += &gap;
    out += &raw[cursor..span.end];
    out
}
fn ensure_id(raw: &str, n: Node<'_, '_>, id: &str) -> String {
    let r = n.range();
    if n.attribute((DE, "id")) == Some(id) {
        return raw[r].into();
    }
    let at = name_end(raw, r.start);
    let edits = if let Some(a) = n
        .attributes()
        .find(|a| a.namespace() == Some(DE) && a.name() == "id")
    {
        vec![(a.range_value(), esc(id).into_owned())]
    } else {
        vec![(at..at, format!(r#" de:id="{}""#, esc(id)))]
    };
    apply(raw, r, edits)
}
fn container(raw: &str, n: Node<'_, '_>, id: Option<&str>, new_inner: String) -> Result<String> {
    let range = n.range();
    let end = tag_end(raw, range.start);
    if raw.as_bytes()[end - 1] == b'/' {
        let name = &raw[range.start + 1..name_end(raw, range.start)];
        let mut start = id.map_or_else(|| raw[range.clone()].into(), |s| ensure_id(raw, n, s));
        start.truncate(start.len() - 2);
        return Ok(format!("{start}>{new_inner}</{name}>"));
    }
    let inner = inner(raw, n)?;
    let mut original = id.map_or_else(|| raw[range.clone()].into(), |s| ensure_id(raw, n, s));
    let offset = original.len() as isize - range.len() as isize;
    original.replace_range(
        (inner.start - range.start).saturating_add_signed(offset)
            ..(inner.end - range.start).saturating_add_signed(offset),
        &new_inner,
    );
    Ok(original)
}

fn render_section(p: &Page) -> Result<String> {
    Ok(format!(
        r#"<w:sectPr de:page="{}">{}{}</w:sectPr>"#,
        esc(&serde_json::to_string(p)?),
        page_size(p),
        page_margins(p, None)
    ))
}
fn twip(mm: f64) -> i64 {
    (mm * 1440. / 25.4).round() as i64
}
fn page_size(p: &Page) -> String {
    format!(
        r#"<w:pgSz w:w="{}" w:h="{}"{}/ >"#,
        twip(p.width_mm),
        twip(p.height_mm),
        if p.width_mm > p.height_mm {
            r#" w:orient="landscape""#
        } else {
            ""
        }
    )
    .replace("/ >", "/>")
}
fn page_margins(p: &Page, old: Option<Node<'_, '_>>) -> String {
    let m = &p.margins_mm;
    let extra = |name, default: &'static str| old.and_then(|n| attr(n, name)).unwrap_or(default);
    format!(
        r#"<w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="{}" w:footer="{}" w:gutter="{}"/>"#,
        twip(m.top),
        twip(m.right),
        twip(m.bottom),
        twip(m.left),
        esc(extra("header", "720")),
        esc(extra("footer", "720")),
        esc(extra("gutter", "0"))
    )
}
fn patch_section(raw: &str, n: Node<'_, '_>, p: &Page) -> Result<String> {
    let span = inner(raw, n)?;
    let size = child(n, "pgSz");
    let margins = child(n, "pgMar");
    let anchor = n
        .children()
        .find(|c| {
            c.is_element()
                && !matches!(
                    c.tag_name().name(),
                    "headerReference" | "footerReference" | "footnotePr" | "endnotePr" | "type"
                )
        })
        .map_or(span.end, |c| c.range().start);
    let mk = |node: Option<Node<'_, '_>>, at| node.map_or(at..at, |n| n.range());
    let page = serde_json::to_string(p)?;
    let at = name_end(raw, n.range().start);
    let attr = if let Some(a) = n
        .attributes()
        .find(|a| a.namespace() == Some(DE) && a.name() == "page")
    {
        (a.range_value(), esc(&page).into_owned())
    } else {
        (at..at, format!(r#" de:page="{}""#, esc(&page)))
    };
    Ok(apply(
        raw,
        n.range(),
        vec![
            attr,
            (
                mk(size, margins.map_or(anchor, |v| v.range().start)),
                page_size(p),
            ),
            (
                mk(margins, size.map_or(anchor, |v| v.range().end)),
                page_margins(p, margins),
            ),
        ],
    ))
}

fn p_properties(
    b: &Block,
    style: Option<&BlockStyle>,
    ctx: &Writer,
) -> Vec<(&'static str, String)> {
    let mut props = Vec::new();
    let align = match b {
        Block::Heading { level, align, .. } => {
            props.push((
                "pStyle",
                format!(
                    r#"<w:pStyle w:val="{}"/>"#,
                    esc(&ctx.heading_styles[*level as usize - 1])
                ),
            ));
            Some(*align)
        }
        Block::Paragraph { align, .. } => Some(*align),
        Block::ListItem { ordered, level, .. } => {
            props.push((
                "numPr",
                format!(
                    r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{}"/></w:numPr>"#,
                    ctx.list[*ordered as usize]
                ),
            ));
            None
        }
        _ => None,
    };
    if let Some(style) = style {
        if let Some(hex) = style.border_box.as_deref().and_then(|c| c.strip_prefix('#'))
            && hex.len() == 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            props.push((
                "pBdr",
                format!(
                    r#"<w:pBdr><w:top w:val="single" w:sz="6" w:space="6" w:color="{hex}"/><w:left w:val="single" w:sz="6" w:space="8" w:color="{hex}"/><w:bottom w:val="single" w:sz="6" w:space="6" w:color="{hex}"/><w:right w:val="single" w:sz="6" w:space="8" w:color="{hex}"/></w:pBdr>"#
                ),
            ));
        } else if let Some(hex) = style.border_left.as_deref().and_then(|c| c.strip_prefix('#'))
            && hex.len() == 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            props.push((
                "pBdr",
                format!(
                    r#"<w:pBdr><w:left w:val="single" w:sz="18" w:space="8" w:color="{hex}"/></w:pBdr>"#
                ),
            ));
        } else if style.divider {
            props.push((
                "pBdr",
                r#"<w:pBdr><w:bottom w:val="single" w:sz="12" w:space="1" w:color="CBD5E1"/></w:pBdr>"#.into(),
            ));
        }
        if let Some(hex) = style.shading.as_deref().and_then(|c| c.strip_prefix('#'))
            && hex.len() == 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            props.push((
                "shd",
                format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{hex}"/>"#),
            ));
        }
        let mut sp_attrs = String::new();
        if let Some(before) = style.space_before_pt.filter(|v| *v > 0.0) {
            sp_attrs += &format!(r#" w:before="{}""#, (before * 20.0).round() as u32);
        }
        if let Some(after) = style.space_after_pt.filter(|v| *v > 0.0) {
            sp_attrs += &format!(r#" w:after="{}""#, (after * 20.0).round() as u32);
        }
        if let Some(mult) = style.line_spacing {
            let line = (mult * 240.0).round().clamp(120.0, 2400.0) as u32;
            sp_attrs += &format!(r#" w:line="{line}" w:lineRule="auto""#);
        }
        if !sp_attrs.is_empty() {
            props.push(("spacing", format!(r#"<w:spacing{sp_attrs}/>"#)));
        }
        let mut ind_attrs = String::new();
        if let Some(lvl) = style.indent_level.filter(|l| *l > 0) {
            let left = (lvl.min(6) as u32) * 420;
            ind_attrs += &format!(r#" w:left="{left}""#);
        }
        if let Some(chars) = style.first_line_indent_chars.filter(|c| *c > 0.0) {
            let fl_chars = (chars * 100.0).round().clamp(10.0, 2000.0) as u32;
            let fl_twips = (chars * 240.0).round().clamp(24.0, 4800.0) as u32;
            ind_attrs += &format!(r#" w:firstLine="{fl_twips}" w:firstLineChars="{fl_chars}""#);
        }
        if !ind_attrs.is_empty() {
            props.push(("ind", format!(r#"<w:ind{ind_attrs}/>"#)));
        }
    }
    if let Some(align) = align {
        props.push(("jc", format!(r#"<w:jc w:val="{}"/>"#, align.xml())));
    }
    if let Block::Heading { level, .. } = b {
        props.push((
            "outlineLvl",
            format!(r#"<w:outlineLvl w:val="{}"/>"#, level - 1),
        ));
    }
    props
}
fn run_properties(r: &Run) -> Result<Vec<(&'static str, String)>> {
    let mut props = Vec::new();
    if let Some(family) = &r.font_family {
        let f = esc(family);
        props.push((
            "rFonts",
            format!(r#"<w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:eastAsia="{f}" w:cs="{f}"/>"#),
        ));
    }
    for (tag, value) in [("b", r.bold), ("i", r.italic), ("strike", r.strike)] {
        if let Some(v) = value {
            props.push((tag, format!(r#"<w:{tag} w:val="{}"/>"#, v as u8)));
        }
    }
    if let Some(color) = &r.color {
        let hex = color.strip_prefix('#').context("color must be #RRGGBB")?;
        ensure!(
            hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid run color"
        );
        props.push(("color", format!(r#"<w:color w:val="{hex}"/>"#)));
    }
    if let Some(size) = r.font_size_pt {
        ensure!(
            (1. ..=1638.).contains(&size) && (size * 2.).fract() == 0.,
            "font size must be a half-point increment"
        );
        props.push(("sz", format!(r#"<w:sz w:val="{}"/>"#, size * 2.)));
    }
    if let Some(u) = r.underline {
        props.push((
            "u",
            format!(r#"<w:u w:val="{}"/>"#, if u { "single" } else { "none" }),
        ));
    }
    if let Some(highlight) = &r.highlight {
        let hex = highlight
            .strip_prefix('#')
            .context("highlight must be #RRGGBB")?;
        ensure!(
            hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid run highlight"
        );
        props.push((
            "shd",
            format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{hex}"/>"#),
        ));
    }
    if let Some(va) = r.vert_align.as_deref()
        && matches!(va, "superscript" | "subscript")
    {
        props.push(("vertAlign", format!(r#"<w:vertAlign w:val="{va}"/>"#)));
    }
    Ok(props)
}
fn run_text(s: &str) -> Result<String> {
    let mut out = String::new();
    let mut start = 0;
    let text = |s: &str| format!(r#"<w:t xml:space="preserve">{}</w:t>"#, esc(s));
    for (i, c) in s.char_indices() {
        ensure!(
            !matches!(c,'\0'..='\x08'|'\x0b'..='\x0c'|'\x0e'..='\x1f'|'\u{fffe}'|'\u{ffff}'),
            "invalid XML text character"
        );
        if matches!(c, '\n' | '\t' | '\r') {
            if start < i {
                out += &text(&s[start..i]);
            }
            out += if c == '\t' { "<w:tab/>" } else { "<w:br/>" };
            start = i + 1;
        }
    }
    if start < s.len() || s.is_empty() {
        out += &text(&s[start..]);
    }
    Ok(out)
}
fn wrap(tag: &str, props: Vec<(&str, String)>) -> String {
    if props.is_empty() {
        String::new()
    } else {
        format!(
            "<w:{tag}>{}</w:{tag}>",
            props.into_iter().map(|(_, v)| v).collect::<String>()
        )
    }
}
fn render_run(r: &Run) -> Result<String> {
    let link_attr = r
        .link
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|u| format!(r#" de:link="{}""#, esc(u)))
        .unwrap_or_default();
    Ok(format!(
        "<w:r{link_attr}>{}{}</w:r>",
        wrap("rPr", run_properties(r)?),
        run_text(&r.text)?
    ))
}
fn render_block(b: &Block, style: Option<&BlockStyle>, ctx: &mut Writer) -> Result<String> {
    let id = esc(b.id());
    Ok(match b {
        Block::Table { rows, .. } => {
            let mut tbl = format!(
                r#"<w:tbl de:id="{id}"><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblBorders><w:top w:val="single"/><w:left w:val="single"/><w:bottom w:val="single"/><w:right w:val="single"/><w:insideH w:val="single"/><w:insideV w:val="single"/></w:tblBorders></w:tblPr>{}"#,
                grid(rows)
            );
            for row in rows {
                tbl += &render_row(row, ctx)?;
            }
            tbl + "</w:tbl>"
        }
        Block::Image {
            media_id,
            width_px,
            height_px,
            alt,
            ..
        } => {
            let rel = ctx
                .images
                .get(media_id)
                .context("missing image relationship")?;
            let (cx, cy) = (
                (width_px * 9525.).round() as u64,
                (height_px * 9525.).round() as u64,
            );
            ctx.drawing_id = ctx
                .drawing_id
                .checked_add(1)
                .context("drawing ID overflow")?;
            let drawing = ctx.drawing_id;
            let alt = esc(alt);
            let media = esc(media_id);
            format!(
                r#"<w:p de:id="{id}" de:mediaId="{media}" de:widthPx="{width_px}" de:heightPx="{height_px}"><w:r><w:drawing><wp:inline><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{drawing}" name="Picture {drawing}" descr="{alt}"/><a:graphic><a:graphicData uri="{PIC}"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="Picture"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rel}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
            )
        }
        Block::PageBreak { .. } => {
            format!(r#"<w:p de:id="{id}"><w:r><w:br w:type="page"/></w:r></w:p>"#)
        }
        _ => {
            let mut p = format!(
                r#"<w:p de:id="{id}">{}"#,
                wrap("pPr", p_properties(b, style, ctx))
            );
            for r in b.runs().unwrap() {
                p += &render_run(r)?;
            }
            p + "</w:p>"
        }
    })
}
fn grid(rows: &[Row]) -> String {
    format!(
        "<w:tblGrid>{}</w:tblGrid>",
        "<w:gridCol w:w=\"2000\"/>".repeat(rows.iter().map(|r| r.cells.len()).max().unwrap_or(1))
    )
}
fn render_row(r: &Row, ctx: &mut Writer) -> Result<String> {
    let mut out = format!(r#"<w:tr de:id="{}">"#, esc(&r.id));
    for c in &r.cells {
        out += &render_cell(c, ctx)?;
    }
    Ok(out + "</w:tr>")
}
fn cell_pr_xml(c: &Cell) -> String {
    let mut inner = String::new();
    if let Some(span) = c.col_span.filter(|&s| s > 1) {
        inner += &format!(r#"<w:gridSpan w:val="{span}"/>"#);
    }
    if let Some(hex) = c.shading.as_deref().and_then(|s| s.strip_prefix('#'))
        && hex.len() == 6
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        inner += &format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{hex}"/>"#);
    }
    if inner.is_empty() {
        String::new()
    } else {
        format!("<w:tcPr>{inner}</w:tcPr>")
    }
}
fn render_cell(c: &Cell, ctx: &mut Writer) -> Result<String> {
    let mut out = format!(r#"<w:tc de:id="{}">{}"#, esc(&c.id), cell_pr_xml(c));
    for b in &c.blocks {
        out += &render_block(b, None, ctx)?;
    }
    Ok(out + "</w:tc>")
}

fn patch_block(
    raw: &str,
    n: Node<'_, '_>,
    old: &Block,
    new: &Block,
    old_style: Option<&BlockStyle>,
    new_style: Option<&BlockStyle>,
    ctx: &mut Writer,
) -> Result<String> {
    match (old, new) {
        (Block::Table { rows: before, .. }, Block::Table { rows: after, .. }) => {
            let cols = |rows: &[Row]| rows.iter().map(|r| r.cells.len()).max();
            if before
                .iter()
                .map(|r| r.cells.len())
                .ne(after.iter().map(|r| r.cells.len()))
            {
                ensure!(
                    !n.descendants().any(|c| w(c, "gridSpan")
                        || w(c, "vMerge")
                        || w(c, "hMerge")
                        || w(c, "gridBefore")
                        || w(c, "gridAfter")),
                    "cannot restructure a merged or irregular OOXML table"
                );
            }
            let xml_rows = n.children().filter(|&x| w(x, "tr")).collect::<Vec<_>>();
            let mut children = after
                .iter()
                .map(|row| {
                    if let Some(i) = before.iter().position(|r| r.id == row.id) {
                        let e = xml_rows[i];
                        Ok((Some(e), patch_row(raw, e, &before[i], row, ctx)?))
                    } else {
                        Ok((None, render_row(row, ctx)?))
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            let mut tracked = xml_rows;
            if cols(before) != cols(after) {
                if let Some(e) = child(n, "tblGrid") {
                    tracked.push(e);
                    children.insert(0, (Some(e), grid(after)));
                } else {
                    children.insert(0, (None, grid(after)));
                }
            }
            container(
                raw,
                n,
                Some(new.id()),
                weave(raw, inner(raw, n)?, tracked, children, None),
            )
        }
        _ if old.runs().is_some() && new.runs().is_some() => {
            patch_paragraph(raw, n, old, new, old_style, new_style, ctx)
        }
        _ => {
            ensure!(
                std::mem::discriminant(old) == std::mem::discriminant(new),
                "cannot convert a drawing, page break or table in place"
            );
            render_block(new, new_style, ctx)
        }
    }
}
fn patch_row(raw: &str, n: Node<'_, '_>, old: &Row, new: &Row, ctx: &mut Writer) -> Result<String> {
    if old == new {
        return Ok(ensure_id(raw, n, &new.id));
    }
    let xml_cells = n.children().filter(|&x| w(x, "tc")).collect::<Vec<_>>();
    let parts = new
        .cells
        .iter()
        .map(|c| {
            if let Some(i) = old.cells.iter().position(|p| p.id == c.id) {
                let e = xml_cells[i];
                Ok((Some(e), patch_cell(raw, e, &old.cells[i], c, ctx)?))
            } else {
                Ok((None, render_cell(c, ctx)?))
            }
        })
        .collect::<Result<Vec<_>>>()?;
    container(
        raw,
        n,
        Some(&new.id),
        weave(raw, inner(raw, n)?, xml_cells, parts, None),
    )
}
fn patch_cell(
    raw: &str,
    n: Node<'_, '_>,
    old: &Cell,
    new: &Cell,
    ctx: &mut Writer,
) -> Result<String> {
    if old == new {
        return Ok(ensure_id(raw, n, &new.id));
    }
    if old.shading != new.shading || old.col_span != new.col_span {
        return render_cell(new, ctx);
    }
    let xml_ps = n.children().filter(|&x| w(x, "p")).collect::<Vec<_>>();
    let parts = new
        .blocks
        .iter()
        .map(|p| {
            if let Some(i) = old.blocks.iter().position(|b| b.id() == p.id()) {
                let e = xml_ps[i];
                Ok((
                    Some(e),
                    if &old.blocks[i] == p {
                        ensure_id(raw, e, p.id())
                    } else {
                        patch_paragraph(raw, e, &old.blocks[i], p, None, None, ctx)?
                    },
                ))
            } else {
                Ok((None, render_block(p, None, ctx)?))
            }
        })
        .collect::<Result<Vec<_>>>()?;
    container(
        raw,
        n,
        Some(&new.id),
        weave(raw, inner(raw, n)?, xml_ps, parts, None),
    )
}
fn patch_paragraph(
    raw: &str,
    n: Node<'_, '_>,
    old: &Block,
    new: &Block,
    old_style: Option<&BlockStyle>,
    new_style: Option<&BlockStyle>,
    ctx: &mut Writer,
) -> Result<String> {
    let p = child(n, "pPr");
    let mut tracked = Vec::new();
    let mut items = Vec::new();
    let (a, b) = (old.runs().unwrap(), new.runs().unwrap());
    let mut change = p_properties(new, new_style, ctx);
    let previous = p_properties(old, old_style, ctx);
    let managed: Vec<_> = ["pStyle", "numPr", "pBdr", "shd", "spacing", "ind", "jc", "outlineLvl"]
        .into_iter()
        .filter(|tag| previous.iter().find(|v| v.0 == *tag) != change.iter().find(|v| v.0 == *tag))
        .collect();
    change.retain(|v| managed.contains(&v.0));
    let mut leading = String::new();
    if let Some(e) = p {
        tracked.push(e);
        items.push((
            Some(e),
            patch_props(raw, e, change, &managed, P_PROP_ORDER)?,
        ));
    } else if !managed.is_empty() {
        leading = wrap("pPr", change);
    }
    if a != b {
        let xml_runs: Vec<_> = n.children().filter(|&r| direct_editable_run(r)).collect();
        ensure!(
            xml_runs.len() == a.len(),
            "paragraph contains nested editable runs (e.g. a hyperlink or tracked change); refusing to rewrite its text"
        );
        let same_len = a.len() == b.len();
        let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        let suffix = a[prefix..]
            .iter()
            .rev()
            .zip(b[prefix..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        for (i, r) in b.iter().enumerate() {
            let original = if same_len || i < prefix {
                Some(i)
            } else if i >= b.len() - suffix {
                Some(a.len() - (b.len() - i))
            } else if i == prefix && prefix < a.len() - suffix {
                Some(prefix)
            } else {
                None
            };
            if let Some(j) = original {
                let e = xml_runs[j];
                items.push((
                    Some(e),
                    if &a[j] == r {
                        raw[e.range()].into()
                    } else {
                        patch_run(raw, e, &a[j], r)?
                    },
                ));
            } else {
                items.push((None, render_run(r)?));
            }
        }
        for e in &xml_runs {
            if !items.iter().any(|(n, _)| *n == Some(*e)) {
                ensure!(
                    e.children()
                        .filter(Node::is_element)
                        .all(|x| w(x, "rPr") || textual(x)),
                    "cannot remove a run containing drawings or fields"
                );
            }
        }
        tracked.extend(xml_runs);
    }
    let inner_text = if let Ok(span) = inner(raw, n) {
        weave(raw, span, tracked, items, None)
    } else {
        items.into_iter().map(|(_, s)| s).collect()
    };
    container(raw, n, Some(new.id()), leading + &inner_text)
}
const P_PROP_ORDER: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "rPr",
    "sectPr",
    "pPrChange",
];
const R_PROP_ORDER: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
    "rPrChange",
];
fn patch_props(
    raw: &str,
    p: Node<'_, '_>,
    new: Vec<(&str, String)>,
    managed: &[&str],
    order: &[&str],
) -> Result<String> {
    if managed.is_empty() {
        return Ok(raw[p.range()].into());
    }
    let Ok(span) = inner(raw, p) else {
        return container(raw, p, None, new.into_iter().map(|(_, s)| s).collect());
    };
    let mut edits = Vec::new();
    for name in managed {
        let replacement = new
            .iter()
            .find(|(tag, _)| tag == name)
            .map(|(_, xml)| xml.clone())
            .unwrap_or_default();
        if let Some(pr) = child(p, name) {
            edits.push((pr.range(), replacement));
        } else if !replacement.is_empty() {
            let rank = |tag| order.iter().position(|&s| s == tag).unwrap_or(order.len());
            let at = p
                .children()
                .find(|q| q.is_element() && rank(q.tag_name().name()) > rank(name))
                .map_or(span.end, |q| q.range().start);
            edits.push((at..at, replacement));
        }
    }
    container(raw, p, None, apply(raw, span, edits))
}
fn textual(n: Node<'_, '_>) -> bool {
    w(n, "t") || w(n, "tab") || w(n, "cr") || w(n, "br") && attr(n, "type") != Some("page")
}
fn patch_run(raw: &str, n: Node<'_, '_>, old: &Run, new: &Run) -> Result<String> {
    let span = inner(raw, n)?;
    let old_props = run_properties(old)?;
    let mut new_props = run_properties(new)?;
    let managed: Vec<_> = R_PROP_ORDER
        .iter()
        .copied()
        .filter(|tag| {
            old_props.iter().find(|p| p.0 == *tag) != new_props.iter().find(|p| p.0 == *tag)
        })
        .collect();
    new_props.retain(|p| managed.contains(&p.0));
    let mut edits = Vec::new();
    if let Some(pr) = child(n, "rPr") {
        edits.push((
            pr.range(),
            patch_props(raw, pr, new_props, &managed, R_PROP_ORDER)?,
        ));
    } else if !managed.is_empty() {
        edits.push((span.start..span.start, wrap("rPr", new_props)));
    }
    if old.text != new.text {
        let mut content = n.children().filter(|&q| textual(q));
        let first = content.next().context("missing run content")?;
        edits.push((first.range(), run_text(&new.text)?));
        edits.extend(content.map(|q| (q.range(), String::new())));
    }
    if old.link != new.link {
        return render_run(new);
    }
    container(raw, n, None, apply(raw, span, edits))
}

fn write_comments(parts: &mut Parts, comments: &[crate::ast::Comment]) -> Result<()> {
    if comments.is_empty() {
        parts.remove(COMMENTS);
        return Ok(());
    }
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="{W}" xmlns:de="{DE}">"#
    );
    for c in comments {
        let res = if c.resolved { "1" } else { "0" };
        let date_attr = if c.created_at.is_empty() {
            String::new()
        } else {
            format!(r#" w:date="{}""#, esc(&c.created_at))
        };
        out += &format!(
            r#"<w:comment w:id="{}" w:author="{}"{date_attr} de:blockId="{}" de:resolved="{res}"><w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p></w:comment>"#,
            esc(&c.id),
            esc(&c.author),
            esc(&c.block_id),
            esc(&c.text),
        );
    }
    out += "</w:comments>";
    let existed = parts.contains_key(COMMENTS);
    parts.insert(COMMENTS.into(), out.into_bytes());
    if !existed {
        let has_rel = xml(parts, DOC_RELS)?.is_some_and(|d| {
            d.root_element()
                .children()
                .any(|n| n.attribute("Target") == Some("comments.xml"))
        });
        if !has_rel {
            attach_doc_part(parts, COMMENTS, "comments")?;
        }
    }
    Ok(())
}

fn child_xml(
    parts: &mut Parts,
    part: &str,
    ns: &str,
    tag: &str,
    fragment: &str,
    before_tag: Option<(&str, &str)>,
) -> Result<()> {
    let s = if let Some(raw) = parts.get(part) {
        std::str::from_utf8(raw)?.to_owned()
    } else {
        format!(r#"<{tag} xmlns="{ns}"></{tag}>"#)
    };
    let tree = roxmltree::Document::parse(&s)?;
    let root = tree.root_element();
    ensure!(root.has_tag_name((ns, tag)), "unexpected root for {part}");
    let updated = if let Ok(span) = inner(&s, root) {
        let at = before_tag
            .and_then(|tag| root.children().find(|n| n.has_tag_name(tag)))
            .map_or(span.end, |n| n.range().start);
        apply(&s, 0..s.len(), vec![(at..at, fragment.into())])
    } else {
        container(&s, root, None, fragment.into())?
    };
    parts.insert(part.into(), updated.into_bytes());
    Ok(())
}
fn relationship(parts: &mut Parts, source: &str, target: &str, kind: &str, id: &str) -> Result<()> {
    child_xml(
        parts,
        source,
        REL,
        "Relationships",
        &format!(
            r#"<Relationship xmlns="{REL}" Id="{id}" Type="{kind}" Target="{}"/>"#,
            esc(target)
        ),
        None,
    )
}
fn next_rel(parts: &Parts, part: &str) -> Result<String> {
    let tree = xml(parts, part)?;
    let taken: HashSet<_> = tree
        .iter()
        .flat_map(|d| {
            d.root_element()
                .children()
                .filter_map(|n| n.attribute("Id"))
        })
        .collect();
    Ok((1..)
        .map(|i| format!("rId{i}"))
        .find(|s| !taken.contains(s.as_str()))
        .unwrap())
}
fn override_type(parts: &mut Parts, part: &str, mime: &str) -> Result<()> {
    let path = format!("/{part}");
    if xml(parts, CONTENT_TYPES)?.is_some_and(|t| {
        t.root_element()
            .children()
            .any(|n| n.attribute("PartName") == Some(&path))
    }) {
        return Ok(());
    }
    child_xml(
        parts,
        CONTENT_TYPES,
        CT,
        "Types",
        &format!(
            r#"<Override xmlns="{CT}" PartName="{}" ContentType="{}"/>"#,
            esc(&path),
            esc(mime)
        ),
        None,
    )
}
fn attach_doc_part(parts: &mut Parts, part: &str, kind: &str) -> Result<()> {
    let id = next_rel(parts, DOC_RELS)?;
    relationship(
        parts,
        DOC_RELS,
        part.strip_prefix("word/").unwrap(),
        &format!("{R}/{kind}"),
        &id,
    )?;
    override_type(
        parts,
        part,
        &format!("application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"),
    )
}
fn write_title(parts: &mut Parts, title: &str) -> Result<()> {
    let replacement = format!(r#"<dc:title xmlns:dc="{DC}">{}</dc:title>"#, esc(title));
    if let Some(tree) = xml(parts, CORE)? {
        if let Some(n) = tree
            .root_element()
            .children()
            .find(|n| n.has_tag_name((DC, "title")))
        {
            let src = std::str::from_utf8(&parts[CORE])?;
            let new = apply(src, 0..src.len(), vec![(n.range(), replacement)]);
            parts.insert(CORE.into(), new.into_bytes());
        } else {
            child_xml(parts, CORE, CP, "coreProperties", &replacement, None)?;
        }
    } else {
        let id = next_rel(parts, "_rels/.rels")?;
        if !xml(parts, "_rels/.rels")?.is_some_and(|d| {
            d.root_element()
                .children()
                .any(|n| n.attribute("Target") == Some(CORE))
        }) {
            relationship(
                parts,
                "_rels/.rels",
                CORE,
                &format!("{REL}/metadata/core-properties"),
                &id,
            )?;
        }
        override_type(
            parts,
            CORE,
            "application/vnd.openxmlformats-package.core-properties+xml",
        )?;
        parts.insert(
            CORE.into(),
            format!(r#"<cp:coreProperties xmlns:cp="{CP}">{replacement}</cp:coreProperties>"#)
                .into_bytes(),
        );
    }
    Ok(())
}
fn semantics_change(old: &Block, new: &Block) -> bool {
    match (old, new) {
        (Block::Heading { level: a, .. }, Block::Heading { level: b, .. }) => a != b,
        (
            Block::ListItem {
                ordered: a,
                level: x,
                ..
            },
            Block::ListItem {
                ordered: b,
                level: y,
                ..
            },
        ) => a != b || x != y,
        _ => std::mem::discriminant(old) != std::mem::discriminant(new),
    }
}
fn prepare_parts(
    parts: &mut Parts,
    ctx: &mut Writer,
    doc: &Document,
    old: Option<&Document>,
) -> Result<()> {
    let prior: BTreeMap<_, _> = old
        .into_iter()
        .flat_map(|d| d.blocks.iter())
        .map(|b| (b.id(), b))
        .collect();
    let need = |b: &Block| prior.get(b.id()).is_none_or(|o| semantics_change(o, b));
    ctx.heading_styles = std::array::from_fn(|i| format!("Heading{}", i + 1));
    if old.is_some()
        && doc
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Heading { .. }) && need(b))
    {
        if !parts.contains_key(STYLES) {
            parts.insert(STYLES.into(), template::styles().into_bytes());
            attach_doc_part(parts, STYLES, "styles")?;
        } else {
            let template = template::styles();
            let tree = roxmltree::Document::parse(&template)?;
            let extra = {
                let before = xml(parts, STYLES)?.unwrap();
                tree.root_element()
                    .children()
                    .filter(|&n| {
                        w(n, "style")
                            && attr(n, "styleId") != Some("Normal")
                            && !before
                                .root_element()
                                .children()
                                .any(|b| w(b, "style") && attr(b, "styleId") == attr(n, "styleId"))
                    })
                    .map(|n| {
                        template[n.range()].replacen(
                            "<w:style",
                            &format!(r#"<w:style xmlns:w="{W}""#),
                            1,
                        )
                    })
                    .collect::<String>()
            };
            if !extra.is_empty() {
                child_xml(parts, STYLES, W, "styles", &extra, None)?;
            }
        }
    }
    if old.is_some()
        && doc
            .blocks
            .iter()
            .any(|b| matches!(b, Block::ListItem { .. }) && need(b))
    {
        if let Some(tree) = xml(parts, NUM)? {
            let root = tree.root_element();
            let max = |tag, prop| {
                root.children()
                    .filter(|&n| w(n, tag))
                    .filter_map(|n| attr(n, prop)?.parse::<u32>().ok())
                    .max()
                    .unwrap_or(0)
            };
            let a = max("abstractNum", "abstractNumId")
                .checked_add(1)
                .context("numbering overflow")?;
            let n = max("num", "numId")
                .checked_add(1)
                .context("numbering overflow")?;
            let a2 = a.checked_add(1).context("numbering overflow")?;
            let n2 = n.checked_add(1).context("numbering overflow")?;
            ctx.list = [n, n2];
            let template = template::numbering(a, a2, n, n2);
            let tree = roxmltree::Document::parse(&template)?;
            let group = |tag| {
                tree.root_element()
                    .children()
                    .filter(|&node| w(node, tag))
                    .map(|node| {
                        template[node.range()].replacen(
                            &format!("<w:{tag}"),
                            &format!(r#"<w:{tag} xmlns:w="{W}""#),
                            1,
                        )
                    })
                    .collect::<String>()
            };
            child_xml(
                parts,
                NUM,
                W,
                "numbering",
                &group("abstractNum"),
                Some((W, "num")),
            )?;
            child_xml(
                parts,
                NUM,
                W,
                "numbering",
                &group("num"),
                Some((W, "numIdMacAtCleanup")),
            )?;
        } else {
            parts.insert(NUM.into(), template::numbering(0, 1, 1, 2).into_bytes());
            attach_doc_part(parts, NUM, "numbering")?;
        }
    }
    ctx.drawing_id = xml(parts, DOC)?.map_or(0, |d| {
        d.descendants()
            .filter(|n| n.has_tag_name((WP, "docPr")))
            .filter_map(|n| n.attribute("id")?.parse().ok())
            .max()
            .unwrap_or(0)
    });
    for b in &doc.blocks {
        if let Block::Image { media_id, .. } = b {
            let m = &doc.media[media_id];
            if prior.get(b.id()).is_some_and(|v| *v == b)
                && old.and_then(|o| o.media.get(media_id)) == Some(m)
            {
                continue;
            }
            if !ctx.images.contains_key(media_id) {
                let rel = add_image(parts, m)?;
                ctx.images.insert(media_id.clone(), rel);
            }
        }
    }
    Ok(())
}
fn add_image(parts: &mut Parts, m: &Media) -> Result<String> {
    let bytes = STANDARD.decode(&m.data_base64)?;
    let ext = match m.mime.as_str() {
        "image/png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "png",
        "image/jpeg" if bytes.starts_with(b"\xff\xd8\xff") => "jpeg",
        "image/gif" if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") => "gif",
        "image/bmp" if bytes.starts_with(b"BM") => "bmp",
        "image/tiff" if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") => "tiff",
        _ => bail!("unsupported or invalid image type {}", m.mime),
    };
    let part = (1..)
        .map(|n| format!("word/media/editor-{n}.{ext}"))
        .find(|p| !parts.contains_key(p))
        .unwrap();
    let id = next_rel(parts, DOC_RELS)?;
    relationship(
        parts,
        DOC_RELS,
        part.strip_prefix("word/").unwrap(),
        &format!("{R}/image"),
        &id,
    )?;
    override_type(parts, &part, &m.mime)?;
    parts.insert(part, bytes);
    Ok(id)
}
