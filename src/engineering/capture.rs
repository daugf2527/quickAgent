use super::*;
use std::collections::BTreeMap;

// Only verbatim passages from the chapter generator's input are eligible.
// A shared number, a title, or a semantic match is never sufficient.
pub fn capture_plan(root: &Path, plan: &Path) -> Result<Value> {
    let base = clean(root)?;
    let plan = clean(plan)?;
    ensure!(plan.starts_with(&base), "方案不在当前工作区");
    let mut index = Value::Null;
    for dir in [
        "materials",
        "input/materials",
        "input",
        "work",
        "work/auto_ingest",
    ] {
        let p = plan.join(dir).join("online-knowledge-index.json");
        if p.is_file() {
            let rel = p.strip_prefix(&base)?.to_string_lossy();
            let (_, bytes) = local_file(&base, &rel)?;
            index = serde_json::from_slice(&bytes)?;
            break;
        }
    }
    let mut candidates = BTreeMap::<String, Vec<Value>>::new();
    for c in index["chunks"].as_array().into_iter().flatten() {
        let mut item = c.clone();
        if item["chunk_id"].is_null() {
            item["chunk_id"] = c["cid"].clone();
        }
        if item["snippet"].is_null() {
            item["snippet"] = c["text"].clone();
        }
        let quote = item["snippet"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if quote.chars().count() < 12 || quote.len() > 16384 {
            continue;
        }
        let group = candidates.entry(quote).or_default();
        if !group.contains(&item) {
            group.push(item);
        }
    }
    let mut refs = vec![];
    let mut ambiguous = 0;
    let folder = plan.join("output/chapters");
    if !candidates.is_empty() && folder.is_dir() {
        ensure!(clean(&folder)?.starts_with(&base), "章节目录越界");
        for f in fs::read_dir(folder)? {
            let p = f?.path();
            if p.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            let path = p.strip_prefix(&base)?.to_string_lossy().replace('\\', "/");
            let (_, bytes) = local_file(&base, &path)?;
            let text = std::str::from_utf8(&bytes)?;
            for (quote, items) in &candidates {
                let mut hits = text.match_indices(quote);
                let Some((idx, _)) = hits.next() else {
                    continue;
                };
                if items.len() != 1 || hits.next().is_some() {
                    ambiguous += 1;
                    continue;
                }
                let mut evidence = json!({"ok":true,"base_url":index["base_url"],"text_matches":items,
                    "evidence_status":"unverified","verification_incomplete":true,"block_auto_signoff":true});
                remember(&base, &mut evidence)?;
                if let Some(id) = evidence["text_matches"][0]["evidence_id"].as_str() {
                    refs.push(json!({"target":{"path":path,"quote":quote,"line":text[..idx].matches('\n').count()+1},"evidence_id":id}));
                }
            }
        }
    }
    let mut result = if refs.is_empty() {
        json!({"ok":true,"added_citations":0})
    } else {
        review(&base, json!({"action":"record","citations":refs}))?
    };
    result["ambiguous"] = json!(ambiguous);
    result["indexed_passages"] = json!(candidates.len());
    Ok(result)
}
