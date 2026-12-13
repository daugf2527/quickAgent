//! Pure-Rust bounded ZIP32 reader and OOXML (DOCX / XLSX) structured parsers.

use super::{
    CACHE_VERSION, DocPictureMeta, DocSection, ExtractedDocPicture, MAX_DOC_TEXT_CHARS,
    MAX_MEDIA_EXTRACT_BYTES, MAX_XLSX_CELLS, MAX_XLSX_ROWS_PER_SHEET, MAX_ZIP_PARTS,
    MAX_ZIP_UNPACKED_BYTES, ParsedDocument, build_plain_text_doc, file_extension,
    parse_section_range, truncate_chars,
};
use anyhow::{Context, Result, bail, ensure};
use flate2::read::DeflateDecoder;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::Path;

// =========================================================================
// Bounded Pure-Rust ZIP32 Reader (zero extra crates, uses flate2 only)
// =========================================================================

fn u16_le(bytes: &[u8], i: usize) -> Result<usize> {
    let slice = bytes.get(i..i + 2).context("truncated ZIP header")?;
    Ok(u16::from_le_bytes(slice.try_into()?) as usize)
}

fn u32_le(bytes: &[u8], i: usize) -> Result<usize> {
    let slice = bytes.get(i..i + 4).context("truncated ZIP header")?;
    Ok(u32::from_le_bytes(slice.try_into()?) as usize)
}

pub(crate) fn read_zip_parts(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    let search_start = bytes.len().saturating_sub(65_557);
    let search_end = bytes.len().saturating_sub(21);
    let eocd = (search_start..search_end)
        .rev()
        .find(|&i| {
            bytes.get(i..i + 4) == Some(b"PK\x05\x06")
                && u16_le(bytes, i + 20).is_ok_and(|comment_len| i + 22 + comment_len == bytes.len())
        })
        .context("ZIP end-of-central-directory record not found")?;

    let count = u16_le(bytes, eocd + 10)?;
    let cd_size = u32_le(bytes, eocd + 12)?;
    let mut cd_pos = u32_le(bytes, eocd + 16)?;
    ensure!(
        count <= MAX_ZIP_PARTS && cd_pos.saturating_add(cd_size) <= eocd,
        "ZIP central directory out of bounds"
    );

    let mut parts = BTreeMap::new();
    let mut total_unpacked = 0usize;

    for _ in 0..count {
        ensure!(
            bytes.get(cd_pos..cd_pos + 4) == Some(b"PK\x01\x02"),
            "invalid ZIP central directory entry"
        );
        let method = u16_le(bytes, cd_pos + 10)?;
        let comp_size = u32_le(bytes, cd_pos + 20)?;
        let uncomp_size = u32_le(bytes, cd_pos + 24)?;
        let name_len = u16_le(bytes, cd_pos + 28)?;
        let extra_len = u16_le(bytes, cd_pos + 30)?;
        let comment_len = u16_le(bytes, cd_pos + 32)?;
        let local_off = u32_le(bytes, cd_pos + 42)?;

        let name_bytes = bytes
            .get(cd_pos + 46..cd_pos + 46 + name_len)
            .context("truncated ZIP entry name")?;
        let name = String::from_utf8_lossy(name_bytes)
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned();
        cd_pos += 46 + name_len + extra_len + comment_len;

        if name.is_empty() || name.ends_with('/') {
            continue;
        }
        // Skip heavy binary media payloads during XML text indexing while keeping names listed.
        let is_xml_or_rels = name.ends_with(".xml") || name.ends_with(".rels");
        if !is_xml_or_rels {
            parts.insert(name, Vec::new());
            continue;
        }

        ensure!(
            bytes.get(local_off..local_off + 4) == Some(b"PK\x03\x04"),
            "invalid ZIP local file header"
        );
        let local_name_len = u16_le(bytes, local_off + 26)?;
        let local_extra_len = u16_le(bytes, local_off + 28)?;
        let data_start = local_off + 30 + local_name_len + local_extra_len;
        let comp = bytes
            .get(data_start..data_start.saturating_add(comp_size))
            .context("truncated ZIP entry payload")?;

        ensure!(
            total_unpacked.saturating_add(uncomp_size) <= MAX_ZIP_UNPACKED_BYTES,
            "ZIP unpacked size exceeds safety limit"
        );
        let unpacked = match method {
            0 => comp.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(comp).take((MAX_ZIP_UNPACKED_BYTES - total_unpacked + 1) as u64);
                let mut buf = Vec::with_capacity(uncomp_size.min(1024 * 1024));
                dec.read_to_end(&mut buf)?;
                ensure!(
                    total_unpacked.saturating_add(buf.len()) <= MAX_ZIP_UNPACKED_BYTES,
                    "ZIP unpacked stream exceeds safety limit"
                );
                buf
            }
            other => bail!("unsupported ZIP compression method {other}"),
        };
        total_unpacked += unpacked.len();
        parts.insert(name, unpacked);
    }

    Ok(parts)
}

/// Decompress ONLY the requested binary entries (e.g. `word/media/image1.png`) from a ZIP32 archive.
pub(crate) fn read_zip_selected_entries(
    bytes: &[u8],
    targets: &HashSet<&str>,
) -> Result<HashMap<String, Vec<u8>>> {
    if targets.is_empty() {
        return Ok(HashMap::new());
    }
    let search_start = bytes.len().saturating_sub(65_557);
    let search_end = bytes.len().saturating_sub(21);
    let eocd = (search_start..search_end)
        .rev()
        .find(|&i| {
            bytes.get(i..i + 4) == Some(b"PK\x05\x06")
                && u16_le(bytes, i + 20).is_ok_and(|comment_len| i + 22 + comment_len == bytes.len())
        })
        .context("ZIP end-of-central-directory record not found")?;

    let count = u16_le(bytes, eocd + 10)?;
    let cd_size = u32_le(bytes, eocd + 12)?;
    let mut cd_pos = u32_le(bytes, eocd + 16)?;
    ensure!(
        count <= MAX_ZIP_PARTS && cd_pos.saturating_add(cd_size) <= eocd,
        "ZIP central directory out of bounds"
    );

    let mut out = HashMap::new();
    let mut total_unpacked = 0usize;

    for _ in 0..count {
        ensure!(
            bytes.get(cd_pos..cd_pos + 4) == Some(b"PK\x01\x02"),
            "invalid ZIP central directory entry"
        );
        let method = u16_le(bytes, cd_pos + 10)?;
        let comp_size = u32_le(bytes, cd_pos + 20)?;
        let uncomp_size = u32_le(bytes, cd_pos + 24)?;
        let name_len = u16_le(bytes, cd_pos + 28)?;
        let extra_len = u16_le(bytes, cd_pos + 30)?;
        let comment_len = u16_le(bytes, cd_pos + 32)?;
        let local_off = u32_le(bytes, cd_pos + 42)?;

        let name_bytes = bytes
            .get(cd_pos + 46..cd_pos + 46 + name_len)
            .context("truncated ZIP entry name")?;
        let name = String::from_utf8_lossy(name_bytes)
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned();
        cd_pos += 46 + name_len + extra_len + comment_len;

        if !targets.contains(name.as_str()) {
            continue;
        }
        ensure!(
            bytes.get(local_off..local_off + 4) == Some(b"PK\x03\x04"),
            "invalid ZIP local file header"
        );
        let local_name_len = u16_le(bytes, local_off + 26)?;
        let local_extra_len = u16_le(bytes, local_off + 28)?;
        let data_start = local_off + 30 + local_name_len + local_extra_len;
        let comp = bytes
            .get(data_start..data_start.saturating_add(comp_size))
            .context("truncated ZIP entry payload")?;

        ensure!(
            total_unpacked.saturating_add(uncomp_size) <= MAX_MEDIA_EXTRACT_BYTES,
            "extracted media total exceeds safety limit"
        );
        let unpacked = match method {
            0 => comp.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(comp)
                    .take((MAX_MEDIA_EXTRACT_BYTES - total_unpacked + 1) as u64);
                let mut buf = Vec::with_capacity(uncomp_size.min(4 * 1024 * 1024));
                dec.read_to_end(&mut buf)?;
                ensure!(
                    total_unpacked.saturating_add(buf.len()) <= MAX_MEDIA_EXTRACT_BYTES,
                    "extracted media stream exceeds safety limit"
                );
                buf
            }
            other => bail!("unsupported ZIP compression method {other}"),
        };
        total_unpacked += unpacked.len();
        out.insert(name, unpacked);
    }

    Ok(out)
}

// =========================================================================
// Minimal Streaming XML Tokenizer & Entity Unescaper
// =========================================================================

#[derive(Debug, Clone)]
pub(super) enum XmlToken<'a> {
    Start {
        name: &'a str,
        attrs_raw: &'a str,
        empty: bool,
    },
    End(&'a str),
    Text(&'a str),
}

pub(super) fn tokenize_xml(src: &str) -> Vec<XmlToken<'_>> {
    let mut tokens = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if src[i..].starts_with("<!--") {
                if let Some(end) = src[i + 4..].find("-->") {
                    i = i + 4 + end + 3;
                } else {
                    break;
                }
                continue;
            }
            if src[i..].starts_with("<![CDATA[") {
                if let Some(end) = src[i + 9..].find("]]>") {
                    tokens.push(XmlToken::Text(&src[i + 9..i + 9 + end]));
                    i = i + 9 + end + 3;
                } else {
                    break;
                }
                continue;
            }
            if src[i..].starts_with("<?") {
                if let Some(end) = src[i + 2..].find("?>") {
                    i = i + 2 + end + 2;
                } else {
                    break;
                }
                continue;
            }
            if src[i..].starts_with("<!") {
                if let Some(end) = src[i + 2..].find('>') {
                    i = i + 2 + end + 1;
                } else {
                    break;
                }
                continue;
            }
            // Scan to closing `>` respecting quoted attribute values.
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            while j < bytes.len() {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
            let inner = src[i + 1..j].trim();
            i = j + 1;
            if let Some(end_name) = inner.strip_prefix('/') {
                let tag = end_name.split_whitespace().next().unwrap_or("");
                tokens.push(XmlToken::End(xml_local_name(tag)));
            } else {
                let empty = inner.ends_with('/');
                let body = if empty {
                    inner[..inner.len() - 1].trim_end()
                } else {
                    inner
                };
                let split_at = body
                    .find(|c: char| c.is_ascii_whitespace())
                    .unwrap_or(body.len());
                let name = xml_local_name(&body[..split_at]);
                let attrs_raw = body[split_at..].trim();
                tokens.push(XmlToken::Start {
                    name,
                    attrs_raw,
                    empty,
                });
            }
        } else {
            let next_lt = src[i..].find('<').map(|off| i + off).unwrap_or(bytes.len());
            tokens.push(XmlToken::Text(&src[i..next_lt]));
            i = next_lt;
        }
    }
    tokens
}

fn xml_local_name(name: &str) -> &str {
    name.rsplit_once(':').map(|(_, local)| local).unwrap_or(name)
}

fn xml_attr<'a>(attrs_raw: &'a str, target_local: &str) -> Option<String> {
    let bytes = attrs_raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name = &attrs_raw[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            break;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            break;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let val = &attrs_raw[val_start..i];
        if i < bytes.len() {
            i += 1;
        }
        if xml_local_name(name) == target_local {
            return Some(unescape_xml(val));
        }
    }
    None
}

pub(super) fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if let Some(rel_amp) = s[i..].find('&') {
            out.push_str(&s[i..i + rel_amp]);
            let amp_start = i + rel_amp;
            if let Some(rel_semi) = s[amp_start + 1..].find(';')
                && rel_semi <= 12
            {
                let ent = &s[amp_start + 1..amp_start + 1 + rel_semi];
                let decoded = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                    }
                    _ if ent.starts_with('#') => {
                        ent[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i = amp_start + 1 + rel_semi + 1;
                    continue;
                }
            }
            out.push('&');
            i = amp_start + 1;
        } else {
            out.push_str(&s[i..]);
            break;
        }
    }
    out
}

// =========================================================================
// Pure-Rust `.docx` Parser (Headings + Paragraphs + Markdown Tables)
// =========================================================================

fn parse_docx_heading_styles(styles_xml: &str) -> HashMap<String, u8> {
    let mut map = HashMap::new();
    let tokens = tokenize_xml(styles_xml);
    let mut in_style = false;
    let mut cur_id = String::new();
    let mut cur_name = String::new();
    let mut cur_outline: Option<u8> = None;

    for tok in tokens {
        match tok {
            XmlToken::Start { name: "style", attrs_raw, empty: false } => {
                in_style = true;
                cur_id = xml_attr(attrs_raw, "styleId").unwrap_or_default();
                cur_name.clear();
                cur_outline = None;
            }
            XmlToken::Start { name: "name", attrs_raw, .. } if in_style => {
                if let Some(v) = xml_attr(attrs_raw, "val") {
                    cur_name = v;
                }
            }
            XmlToken::Start { name: "outlineLvl", attrs_raw, .. } if in_style => {
                if let Some(v) = xml_attr(attrs_raw, "val")
                    && let Ok(lvl) = v.parse::<u8>()
                    && lvl < 6
                {
                    cur_outline = Some(lvl + 1);
                }
            }
            XmlToken::End("style") if in_style => {
                if !cur_id.is_empty() {
                    let level = cur_outline
                        .or_else(|| infer_heading_level_from_name(&cur_name))
                        .or_else(|| infer_heading_level_from_name(&cur_id));
                    if let Some(lvl) = level {
                        map.insert(cur_id.clone(), lvl);
                    }
                }
                in_style = false;
            }
            _ => {}
        }
    }
    map
}

fn infer_heading_level_from_name(name: &str) -> Option<u8> {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["heading ", "heading", "标题 ", "标题"] {
        if let Some(rest) = lower.strip_prefix(prefix).or_else(|| trimmed.strip_prefix(prefix)) {
            if let Ok(n) = rest.trim().parse::<u8>()
                && (1..=6).contains(&n)
            {
                return Some(n);
            }
        }
    }
    None
}

fn parse_docx_rels(xml: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for tok in tokenize_xml(xml) {
        if let XmlToken::Start { name: "Relationship", attrs_raw, .. } = tok
            && let (Some(id), Some(target)) = (xml_attr(attrs_raw, "Id"), xml_attr(attrs_raw, "Target"))
        {
            if xml_attr(attrs_raw, "TargetMode")
                .is_some_and(|m| m.eq_ignore_ascii_case("External"))
            {
                continue;
            }
            let norm = target.replace('\\', "/");
            let full = if let Some(abs) = norm.strip_prefix('/') {
                abs.to_owned()
            } else if norm.starts_with("word/") {
                norm
            } else {
                format!("word/{}", norm.trim_start_matches("./"))
            };
            map.insert(id, full);
        }
    }
    map
}

pub(super) fn parse_docx(bytes: &[u8]) -> Result<ParsedDocument> {
    let parts = read_zip_parts(bytes)?;
    let doc_bytes = parts
        .get("word/document.xml")
        .context("DOCX 缺少 word/document.xml")?;
    let doc_xml = std::str::from_utf8(doc_bytes).context("word/document.xml UTF-8 无效")?;
    let heading_styles = parts
        .get("word/styles.xml")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_docx_heading_styles)
        .unwrap_or_default();
    let rels = parts
        .get("word/_rels/document.xml.rels")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_docx_rels)
        .unwrap_or_default();

    enum DocBlock {
        Heading { level: u8, text: String },
        Paragraph(String),
        Picture {
            media_path: String,
            name: String,
            alt: String,
        },
        Table(Vec<Vec<String>>),
    }

    let tokens = tokenize_xml(doc_xml);
    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut in_body = false;
    let mut tbl_depth = 0usize;
    let mut cur_table: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_cell_paras: Vec<String> = Vec::new();
    let mut in_cell = false;

    let mut p_depth = 0usize;
    let mut in_t = false;
    let mut p_text = String::new();
    let mut p_heading: Option<u8> = None;
    let mut p_pics: Vec<(String, String, String)> = Vec::new();
    let mut pending_pic_name = String::new();
    let mut pending_pic_alt = String::new();

    for tok in tokens {
        match tok {
            XmlToken::Start { name: "body", empty: false, .. } => in_body = true,
            XmlToken::End("body") => in_body = false,
            _ if !in_body => {}
            XmlToken::Start { name: "tbl", empty: false, .. } => {
                tbl_depth += 1;
                if tbl_depth == 1 {
                    cur_table.clear();
                }
            }
            XmlToken::End("tbl") => {
                if tbl_depth == 1 && !cur_table.is_empty() {
                    blocks.push(DocBlock::Table(std::mem::take(&mut cur_table)));
                }
                tbl_depth = tbl_depth.saturating_sub(1);
            }
            XmlToken::Start { name: "tr", empty: false, .. } if tbl_depth == 1 => {
                cur_row.clear();
            }
            XmlToken::End("tr") if tbl_depth == 1 => {
                if !cur_row.is_empty() {
                    cur_table.push(std::mem::take(&mut cur_row));
                }
            }
            XmlToken::Start { name: "tc", empty: false, .. } if tbl_depth == 1 => {
                in_cell = true;
                cur_cell_paras.clear();
            }
            XmlToken::End("tc") if tbl_depth == 1 => {
                in_cell = false;
                let joined = cur_cell_paras
                    .drain(..)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                cur_row.push(joined);
            }
            XmlToken::Start { name: "p", empty: false, .. } => {
                if p_depth == 0 {
                    p_text.clear();
                    p_heading = None;
                    p_pics.clear();
                    pending_pic_name.clear();
                    pending_pic_alt.clear();
                } else if !p_text.is_empty() && !p_text.ends_with(['\n', ' ']) {
                    p_text.push(' ');
                }
                p_depth += 1;
            }
            XmlToken::Start { name: "pStyle", attrs_raw, .. } if p_depth == 1 && tbl_depth == 0 => {
                if let Some(style_id) = xml_attr(attrs_raw, "val") {
                    if let Some(&lvl) = heading_styles.get(&style_id) {
                        p_heading = Some(lvl);
                    } else if let Some(lvl) = infer_heading_level_from_name(&style_id) {
                        p_heading = Some(lvl);
                    }
                }
            }
            XmlToken::Start { name: "outlineLvl", attrs_raw, .. } if p_depth == 1 && tbl_depth == 0 => {
                if let Some(v) = xml_attr(attrs_raw, "val")
                    && let Ok(lvl) = v.parse::<u8>()
                    && lvl < 6
                {
                    p_heading = Some(lvl + 1);
                }
            }
            XmlToken::Start { name: "docPr" | "cNvPr", attrs_raw, .. } if p_depth > 0 => {
                if let Some(n) = xml_attr(attrs_raw, "name").filter(|s| !s.trim().is_empty()) {
                    pending_pic_name = n;
                }
                if let Some(d) = xml_attr(attrs_raw, "descr").filter(|s| !s.trim().is_empty()) {
                    pending_pic_alt = d;
                } else if let Some(t) = xml_attr(attrs_raw, "title").filter(|s| !s.trim().is_empty())
                    && pending_pic_alt.is_empty()
                {
                    pending_pic_alt = t;
                }
            }
            XmlToken::Start { name: "blip", attrs_raw, .. } if p_depth > 0 => {
                if let Some(rid) = xml_attr(attrs_raw, "embed").or_else(|| xml_attr(attrs_raw, "link"))
                    && let Some(target) = rels.get(&rid)
                    && parts.contains_key(target)
                {
                    p_pics.push((
                        target.clone(),
                        std::mem::take(&mut pending_pic_name),
                        std::mem::take(&mut pending_pic_alt),
                    ));
                }
            }
            XmlToken::Start { name: "imagedata", attrs_raw, .. } if p_depth > 0 => {
                if let Some(rid) = xml_attr(attrs_raw, "id")
                    && let Some(target) = rels.get(&rid)
                    && parts.contains_key(target)
                {
                    let title = xml_attr(attrs_raw, "title").unwrap_or_default();
                    p_pics.push((
                        target.clone(),
                        if !pending_pic_name.is_empty() {
                            std::mem::take(&mut pending_pic_name)
                        } else {
                            title
                        },
                        std::mem::take(&mut pending_pic_alt),
                    ));
                }
            }
            XmlToken::Start { name: "t", empty: false, .. } if p_depth > 0 => {
                in_t = true;
            }
            XmlToken::End("t") => {
                in_t = false;
            }
            XmlToken::Start { name: "tab", .. } if p_depth > 0 => {
                p_text.push('\t');
            }
            XmlToken::Start { name: "br" | "cr", .. } if p_depth > 0 => {
                p_text.push('\n');
            }
            XmlToken::Text(txt) if in_t && p_depth > 0 => {
                p_text.push_str(&unescape_xml(txt));
            }
            XmlToken::End("p") if p_depth > 0 => {
                in_t = false;
                p_depth -= 1;
                if p_depth > 0 {
                    continue;
                }
                let clean = p_text.trim().to_owned();
                let pics = std::mem::take(&mut p_pics);
                if tbl_depth > 0 {
                    if in_cell && !clean.is_empty() {
                        cur_cell_paras.push(clean);
                    }
                    for (media_path, name, alt) in pics {
                        blocks.push(DocBlock::Picture {
                            media_path,
                            name,
                            alt,
                        });
                    }
                } else {
                    if !clean.is_empty() {
                        if let Some(level) = p_heading {
                            blocks.push(DocBlock::Heading { level, text: clean });
                        } else {
                            blocks.push(DocBlock::Paragraph(clean));
                        }
                    }
                    for (media_path, name, alt) in pics {
                        blocks.push(DocBlock::Picture {
                            media_path,
                            name,
                            alt,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    let mut full_text = String::new();
    let mut sections = Vec::new();
    let mut pictures: Vec<DocPictureMeta> = Vec::new();
    let mut seen_media: HashMap<String, String> = HashMap::new();
    let mut cur_sec_start: Option<usize> = None;
    let mut cur_sec_level: u8 = 1;
    let mut cur_sec_title = String::new();
    let mut char_pos = 0usize;

    for blk in blocks {
        match blk {
            DocBlock::Heading { level, text } => {
                if let Some(start) = cur_sec_start {
                    let index = sections.len() + 1;
                    sections.push(DocSection {
                        index,
                        kind: "heading".into(),
                        level: cur_sec_level,
                        title: std::mem::take(&mut cur_sec_title),
                        char_offset: start,
                        char_len: char_pos.saturating_sub(start),
                        meta: None,
                    });
                } else if char_pos > 0 {
                    sections.push(DocSection {
                        index: 1,
                        kind: "heading".into(),
                        level: 1,
                        title: "导言".into(),
                        char_offset: 0,
                        char_len: char_pos,
                        meta: None,
                    });
                }
                cur_sec_start = Some(char_pos);
                cur_sec_level = level;
                cur_sec_title = text.clone();
                let line = format!("{} {}\n\n", "#".repeat(level as usize), text);
                char_pos += line.chars().count();
                full_text.push_str(&line);
            }
            DocBlock::Paragraph(text) => {
                let line = format!("{text}\n\n");
                char_pos += line.chars().count();
                full_text.push_str(&line);
            }
            DocBlock::Picture {
                media_path,
                name,
                alt,
            } => {
                let sec_idx = if cur_sec_start.is_some() {
                    sections.len() + 1
                } else {
                    1
                };
                let sec_title = if cur_sec_title.is_empty() {
                    "导言".to_owned()
                } else {
                    cur_sec_title.clone()
                };
                let pic_id = if let Some(existing_id) = seen_media.get(&media_path) {
                    existing_id.clone()
                } else {
                    let id = format!("img{}", pictures.len() + 1);
                    let leaf_name = media_path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&media_path)
                        .to_owned();
                    let fmt = file_extension(&leaf_name);
                    let display_name = if name.trim().is_empty() {
                        leaf_name
                    } else {
                        name.trim().to_owned()
                    };
                    pictures.push(DocPictureMeta {
                        id: id.clone(),
                        media_path: media_path.clone(),
                        name: display_name,
                        alt: alt.trim().to_owned(),
                        format: fmt,
                        section_index: sec_idx,
                        section_title: sec_title,
                    });
                    seen_media.insert(media_path, id.clone());
                    id
                };
                let label = pictures
                    .iter()
                    .find(|p| p.id == pic_id)
                    .map(|p| {
                        if !p.alt.is_empty() && p.alt != p.name {
                            format!("{}（{}）", p.name, truncate_chars(&p.alt, 48))
                        } else {
                            p.name.clone()
                        }
                    })
                    .unwrap_or_else(|| pic_id.clone());
                let marker = format!("[内嵌图片 {pic_id}: {label}]\n\n");
                char_pos += marker.chars().count();
                full_text.push_str(&marker);
            }
            DocBlock::Table(rows) => {
                let md_table = render_markdown_table(&rows);
                if !md_table.is_empty() {
                    let block = format!("{md_table}\n\n");
                    char_pos += block.chars().count();
                    full_text.push_str(&block);
                }
            }
        }
        if char_pos > MAX_DOC_TEXT_CHARS {
            break;
        }
    }

    if let Some(start) = cur_sec_start {
        let index = sections.len() + 1;
        sections.push(DocSection {
            index,
            kind: "heading".into(),
            level: cur_sec_level,
            title: cur_sec_title,
            char_offset: start,
            char_len: char_pos.saturating_sub(start),
            meta: None,
        });
    }

    // Include any unreferenced media files under `word/media/` (e.g. headers/footers/diagrams)
    for key in parts.keys().filter(|k| k.starts_with("word/media/")) {
        if seen_media.contains_key(key) {
            continue;
        }
        let leaf_name = key.rsplit('/').next().unwrap_or(key).to_owned();
        let fmt = file_extension(&leaf_name);
        if fmt.is_empty() {
            continue;
        }
        let id = format!("img{}", pictures.len() + 1);
        pictures.push(DocPictureMeta {
            id,
            media_path: key.clone(),
            name: leaf_name,
            alt: String::new(),
            format: fmt,
            section_index: 0,
            section_title: String::new(),
        });
    }

    let mut warnings = Vec::new();
    if !pictures.is_empty() {
        warnings.push(format!(
            "文档含 {} 张内嵌图片（{}）；调用 read_attachment({{ attachment_id, picture: \"{}\" }}) 或 picture: \"all\" 可提取图片用于视觉分析或直接插入 PPT。",
            pictures.len(),
            pictures
                .iter()
                .take(6)
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            pictures[0].id
        ));
    }

    if sections.is_empty() {
        let mut plain = build_plain_text_doc(full_text, "docx", "rust-ooxml-docx", warnings);
        plain.pictures = pictures;
        return Ok(plain);
    }

    Ok(ParsedDocument {
        version: CACHE_VERSION,
        format: "docx".into(),
        parser: "rust-ooxml-docx".into(),
        total_chars: char_pos,
        warnings,
        sections,
        pictures,
        full_text,
    })
}

/// Extract selected embedded pictures from a `.docx` archive using pure-Rust ZIP decompression.
/// Returns `(extracted_pictures, total_matched_before_limit)`.
pub(crate) fn extract_docx_pictures(
    blob: &Path,
    doc: &ParsedDocument,
    picture_selector: Option<&str>,
    range_spec: Option<&str>,
    max_pictures: usize,
) -> Result<(Vec<ExtractedDocPicture>, usize)> {
    ensure!(doc.format == "docx", "picture extraction requires a DOCX attachment");
    if doc.pictures.is_empty() {
        return Ok((Vec::new(), 0));
    }

    let section_filter: Option<HashSet<usize>> = match range_spec.map(str::trim).filter(|s| !s.is_empty()) {
        Some(spec) if !doc.sections.is_empty() => {
            Some(parse_section_range(spec, doc.sections.len())?.into_iter().collect())
        }
        _ => None,
    };

    let selector = picture_selector.map(str::trim).unwrap_or("all");
    let select_all = selector.is_empty()
        || selector.eq_ignore_ascii_case("all")
        || selector == "*";

    let wanted_tokens: Vec<String> = if select_all {
        Vec::new()
    } else {
        selector
            .split([',', '，', ';'])
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    };

    let matched: Vec<&DocPictureMeta> = doc
        .pictures
        .iter()
        .filter(|pic| {
            if let Some(secs) = &section_filter
                && !secs.contains(&pic.section_index)
            {
                return false;
            }
            if select_all {
                return true;
            }
            let id_low = pic.id.to_ascii_lowercase();
            let name_low = pic.name.to_ascii_lowercase();
            let leaf_low = pic
                .media_path
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            wanted_tokens.iter().any(|tok| {
                tok == &id_low
                    || tok == &name_low
                    || tok == &leaf_low
                    || tok
                        .parse::<usize>()
                        .ok()
                        .is_some_and(|n| format!("img{n}") == id_low)
            })
        })
        .collect();

    let total_matched = matched.len();
    if matched.is_empty() {
        let available = doc
            .pictures
            .iter()
            .take(12)
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        bail!("未匹配到指定的 DOCX 图片（可用编号：{available}）");
    }

    let selected: Vec<&DocPictureMeta> = matched.into_iter().take(max_pictures).collect();
    let targets: HashSet<&str> = selected.iter().map(|p| p.media_path.as_str()).collect();
    let zip_bytes = std::fs::read(blob).context("failed to read DOCX bytes")?;
    let media_map = read_zip_selected_entries(&zip_bytes, &targets)?;

    let mut extracted = Vec::with_capacity(selected.len());
    for pic in selected {
        if let Some(data) = media_map.get(&pic.media_path) {
            extracted.push(ExtractedDocPicture {
                meta: pic.clone(),
                data: data.clone(),
            });
        }
    }
    Ok((extracted, total_matched))
}

pub(super) fn render_markdown_table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 || rows.is_empty() {
        return String::new();
    }
    let clean_cell = |s: &str| {
        s.replace('\n', " ")
            .replace('|', "\\|")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut out = String::new();
    for (r_idx, row) in rows.iter().enumerate() {
        out.push('|');
        for c in 0..cols {
            let cell = row.get(c).map(|s| clean_cell(s)).unwrap_or_default();
            out.push(' ');
            out.push_str(&cell);
            out.push_str(" |");
        }
        out.push('\n');
        if r_idx == 0 {
            out.push('|');
            for _ in 0..cols {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out.trim_end().to_owned()
}

// =========================================================================
// Pure-Rust `.xlsx` Parser (Workbook + SharedStrings + Sheet Markdown Tables)
// =========================================================================

fn parse_xlsx_shared_strings(xml: &str) -> Vec<String> {
    let tokens = tokenize_xml(xml);
    let mut strings = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut in_rph = false;
    let mut buf = String::new();

    for tok in tokens {
        match tok {
            XmlToken::Start { name: "si", empty: false, .. } => {
                in_si = true;
                buf.clear();
            }
            XmlToken::End("si") if in_si => {
                in_si = false;
                strings.push(std::mem::take(&mut buf));
            }
            XmlToken::Start { name: "rPh", empty: false, .. } if in_si => in_rph = true,
            XmlToken::End("rPh") => in_rph = false,
            XmlToken::Start { name: "t", empty: false, .. } if in_si && !in_rph => in_t = true,
            XmlToken::End("t") => in_t = false,
            XmlToken::Text(t) if in_si && in_t && !in_rph => buf.push_str(&unescape_xml(t)),
            _ => {}
        }
    }
    strings
}

fn parse_xlsx_rels(xml: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for tok in tokenize_xml(xml) {
        if let XmlToken::Start { name: "Relationship", attrs_raw, .. } = tok
            && let (Some(id), Some(target)) = (xml_attr(attrs_raw, "Id"), xml_attr(attrs_raw, "Target"))
        {
            let norm = target.replace('\\', "/");
            let full = if let Some(abs) = norm.strip_prefix('/') {
                abs.to_owned()
            } else if norm.starts_with("xl/") {
                norm
            } else {
                format!("xl/{}", norm.trim_start_matches("./"))
            };
            map.insert(id, full);
        }
    }
    map
}

fn parse_xlsx_sheets_meta(xml: &str) -> Vec<(String, String)> {
    let mut sheets = Vec::new();
    for tok in tokenize_xml(xml) {
        if let XmlToken::Start { name: "sheet", attrs_raw, .. } = tok
            && let (Some(name), Some(rid)) = (xml_attr(attrs_raw, "name"), xml_attr(attrs_raw, "id"))
        {
            sheets.push((name, rid));
        }
    }
    sheets
}

pub(super) fn col_letters_to_index(cell_ref: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut saw_letter = false;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            saw_letter = true;
            col = col
                .checked_mul(26)?
                .checked_add((b.to_ascii_uppercase() - b'A') as usize + 1)?;
        } else {
            break;
        }
    }
    saw_letter.then(|| col - 1)
}

fn parse_xlsx_sheet_rows(
    xml: &str,
    shared_strings: &[String],
    remaining_cells: &mut usize,
) -> (Vec<Vec<String>>, bool) {
    let tokens = tokenize_xml(xml);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;

    let mut in_row = false;
    let mut cur_row: Vec<String> = Vec::new();
    let mut in_cell = false;
    let mut cell_type = String::new();
    let mut cell_col: Option<usize> = None;
    let mut in_v = false;
    let mut in_t = false;
    let mut val_buf = String::new();

    for tok in tokens {
        match tok {
            XmlToken::Start { name: "row", empty: false, .. } => {
                if rows.len() >= MAX_XLSX_ROWS_PER_SHEET || *remaining_cells == 0 {
                    truncated = true;
                    break;
                }
                in_row = true;
                cur_row.clear();
            }
            XmlToken::End("row") if in_row => {
                in_row = false;
                while cur_row.last().is_some_and(|s| s.trim().is_empty()) {
                    cur_row.pop();
                }
                if !cur_row.is_empty() {
                    rows.push(std::mem::take(&mut cur_row));
                }
            }
            XmlToken::Start { name: "c", attrs_raw, empty } if in_row => {
                if *remaining_cells == 0 {
                    truncated = true;
                    continue;
                }
                *remaining_cells = remaining_cells.saturating_sub(1);
                cell_type = xml_attr(attrs_raw, "t").unwrap_or_default();
                cell_col = xml_attr(attrs_raw, "r").and_then(|r| col_letters_to_index(&r));
                val_buf.clear();
                in_cell = !empty;
                in_v = false;
                in_t = false;
            }
            XmlToken::Start { name: "v", empty: false, .. } if in_cell => in_v = true,
            XmlToken::End("v") => in_v = false,
            XmlToken::Start { name: "t", empty: false, .. } if in_cell => in_t = true,
            XmlToken::End("t") => in_t = false,
            XmlToken::Text(txt) if in_cell && (in_v || in_t) => {
                val_buf.push_str(&unescape_xml(txt));
            }
            XmlToken::End("c") if in_cell => {
                in_cell = false;
                in_v = false;
                in_t = false;
                let value = match cell_type.as_str() {
                    "s" => val_buf
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| shared_strings.get(idx))
                        .cloned()
                        .unwrap_or_default(),
                    "b" => if val_buf.trim() == "1" { "TRUE" } else { "FALSE" }.to_owned(),
                    _ => val_buf.trim().to_owned(),
                };
                if let Some(col_idx) = cell_col {
                    if col_idx < 128 {
                        if cur_row.len() <= col_idx {
                            cur_row.resize(col_idx + 1, String::new());
                        }
                        cur_row[col_idx] = value;
                    }
                } else {
                    cur_row.push(value);
                }
            }
            _ => {}
        }
    }
    (rows, truncated)
}

pub(super) fn parse_xlsx(bytes: &[u8]) -> Result<ParsedDocument> {
    let parts = read_zip_parts(bytes)?;
    let wb_xml = parts
        .get("xl/workbook.xml")
        .and_then(|b| std::str::from_utf8(b).ok())
        .context("XLSX 缺少 xl/workbook.xml")?;
    let rels = parts
        .get("xl/_rels/workbook.xml.rels")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_xlsx_rels)
        .unwrap_or_default();
    let shared_strings = parts
        .get("xl/sharedStrings.xml")
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(parse_xlsx_shared_strings)
        .unwrap_or_default();

    let sheet_metas = parse_xlsx_sheets_meta(wb_xml);
    let mut full_text = String::new();
    let mut sections = Vec::new();
    let mut warnings = Vec::new();
    let mut remaining_cells = MAX_XLSX_CELLS;
    let mut char_pos = 0usize;

    for (idx, (sheet_name, rid)) in sheet_metas.into_iter().enumerate() {
        let Some(target) = rels.get(&rid) else {
            continue;
        };
        let Some(sheet_bytes) = parts.get(target) else {
            continue;
        };
        let Ok(sheet_xml) = std::str::from_utf8(sheet_bytes) else {
            continue;
        };
        let (rows, truncated) = parse_xlsx_sheet_rows(sheet_xml, &shared_strings, &mut remaining_cells);
        let row_count = rows.len();
        let col_count = rows.iter().map(Vec::len).max().unwrap_or(0);
        let headers: Vec<String> = rows
            .first()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(12)
            .collect();
        if truncated {
            warnings.push(format!(
                "工作表 `{sheet_name}` 行数/单元格数超过快速预览上限，已截断至前 {row_count} 行。"
            ));
        }

        let table = render_markdown_table(&rows);
        let section_body = if table.is_empty() {
            format!("## 工作表 {}：{sheet_name}\n（空工作表）\n\n", idx + 1)
        } else {
            format!(
                "## 工作表 {}：{sheet_name}（{row_count} 行 × {col_count} 列）\n{table}\n\n",
                idx + 1
            )
        };
        let block_chars = section_body.chars().count();
        sections.push(DocSection {
            index: idx + 1,
            kind: "sheet".into(),
            level: 1,
            title: format!("{sheet_name}（{row_count}×{col_count}）"),
            char_offset: char_pos,
            char_len: block_chars,
            meta: Some(json!({
                "sheet": sheet_name,
                "rows": row_count,
                "cols": col_count,
                "headers": headers,
                "truncated": truncated,
            })),
        });
        full_text.push_str(&section_body);
        char_pos += block_chars;
    }

    ensure!(!sections.is_empty(), "XLSX 未解析到任何有效工作表");

    Ok(ParsedDocument {
        version: CACHE_VERSION,
        format: "xlsx".into(),
        parser: "rust-ooxml-xlsx".into(),
        total_chars: char_pos,
        warnings,
        sections,
        pictures: Vec::new(),
        full_text,
    })
}

