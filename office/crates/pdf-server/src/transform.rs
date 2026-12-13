use crate::inspect::{inherited, rotation};
use anyhow::{ensure, Context, Result};
use lopdf::{dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PageOp {
    pub page: u32,
    #[serde(default)]
    pub rotation: i64,
}

fn root(doc: &Document) -> Result<ObjectId> {
    Ok(doc.catalog()?.get(b"Pages")?.as_reference()?)
}

fn materialize(doc: &mut Document, id: ObjectId) -> Result<()> {
    for key in [b"Resources".as_slice(), b"MediaBox", b"CropBox", b"Rotate"] {
        if let Some(value) = inherited(doc, id, key) {
            doc.get_dictionary_mut(id)?.set(key, value);
        }
    }
    Ok(())
}

fn set_pages(doc: &mut Document, ids: &[ObjectId]) -> Result<()> {
    let root = root(doc)?;
    let retained: HashSet<_> = ids.iter().copied().collect();
    let removed: HashSet<_> = doc
        .get_pages()
        .into_values()
        .filter(|id| !retained.contains(id))
        .collect();
    for &id in ids {
        doc.get_dictionary_mut(id)?.set("Parent", root);
    }
    doc.set_object(root,dictionary! {"Type"=>"Pages","Count"=>ids.len() as i64,"Kids"=>ids.iter().copied().map(Object::Reference).collect::<Vec<_>>()});
    if !removed.is_empty() {
        // A bookmark or link must not keep a removed page and its streams in the output.
        let is_removed =
            |value: &Object| value.as_reference().is_ok_and(|id| removed.contains(&id));
        doc.traverse_objects(|object| {
            if let Object::Dictionary(dict) = object {
                for key in [b"Dest".as_slice(), b"D"] {
                    if dict
                        .get(key)
                        .ok()
                        .and_then(|v| v.as_array().ok()?.first())
                        .is_some_and(is_removed)
                    {
                        dict.remove(key);
                    }
                }
            } else if is_removed(object) {
                *object = Object::Null;
            }
        });
    }
    doc.prune_objects();
    Ok(())
}

pub fn modify(doc: &mut Document, ops: &[PageOp]) -> Result<()> {
    let all = doc.get_pages();
    let mut seen = HashSet::new();
    let mut ids = Vec::with_capacity(ops.len());
    ensure!(!ops.is_empty(), "at least one page must remain");
    for op in ops {
        ensure!(seen.insert(op.page), "duplicate page {}", op.page);
        ensure!(
            matches!(op.rotation, 0 | 90 | 180 | 270 | -90 | -180 | -270),
            "rotation must be a quarter turn"
        );
        let &id = all
            .get(&op.page)
            .with_context(|| format!("invalid page {}", op.page))?;
        ids.push(id);
    }
    for (&id, op) in ids.iter().zip(ops) {
        let angle = (rotation(doc, id) + op.rotation).rem_euclid(360);
        materialize(doc, id)?;
        doc.get_dictionary_mut(id)?.set("Rotate", angle);
    }
    set_pages(doc, &ids)
}

pub fn parse_ranges(input: &str, count: u32) -> Result<Vec<u32>> {
    let mut pages = Vec::new();
    let mut seen = HashSet::new();
    for part in input.split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        let first: u32 = first.trim().parse().context("invalid start page")?;
        let last: u32 = last.trim().parse().context("invalid end page")?;
        ensure!(
            first > 0 && first <= last && last <= count,
            "page range out of bounds"
        );
        for page in first..=last {
            ensure!(seen.insert(page), "duplicate page {page}");
            pages.push(page);
        }
    }
    Ok(pages)
}

pub fn split(doc: &mut Document, ranges: &str) -> Result<()> {
    let ops: Vec<_> = parse_ranges(ranges, doc.get_pages().len() as u32)?
        .into_iter()
        .map(|page| PageOp { page, rotation: 0 })
        .collect();
    modify(doc, &ops)
}

pub fn merge(mut docs: Vec<Document>) -> Result<Document> {
    ensure!(docs.len() >= 2, "provide at least two PDFs to merge");
    let mut base = docs.remove(0);
    let mut ids: Vec<_> = base.get_pages().into_values().collect();
    for &id in &ids {
        materialize(&mut base, id)?;
    }
    for mut doc in docs {
        if doc.version > base.version {
            base.version.clone_from(&doc.version);
        }
        doc.renumber_objects_with(base.max_id.checked_add(1).context("object ID overflow")?);
        for id in doc.get_pages().into_values() {
            materialize(&mut doc, id)?;
            ids.push(id);
        }
        base.max_id = doc.max_id;
        base.objects.extend(doc.objects);
    }
    set_pages(&mut base, &ids)?;
    Ok(base)
}

/// Update PDF `/Info` metadata dictionary (Title, Author, Subject, Keywords).
pub fn set_metadata(
    doc: &mut Document,
    title: Option<&str>,
    author: Option<&str>,
    subject: Option<&str>,
    keywords: Option<&str>,
) -> Result<()> {
    let info_id = if let Ok(id) = doc.trailer.get(b"Info").and_then(Object::as_reference) {
        id
    } else {
        let id = doc.add_object(dictionary! {});
        doc.trailer.set("Info", id);
        id
    };
    let dict = doc.get_dictionary_mut(info_id)?;
    for (key, val) in [
        ("Title", title),
        ("Author", author),
        ("Subject", subject),
        ("Keywords", keywords),
    ] {
        if let Some(v) = val {
            if v.trim().is_empty() {
                dict.remove(key.as_bytes());
            } else {
                // Encode UTF-16BE with BOM for full Unicode/CJK metadata compatibility in PDF viewers
                let mut utf16 = vec![0xFEu8, 0xFFu8];
                for u in v.encode_utf16() {
                    utf16.extend_from_slice(&u.to_be_bytes());
                }
                dict.set(key, Object::String(utf16, lopdf::StringFormat::Literal));
            }
        }
    }
    Ok(())
}
