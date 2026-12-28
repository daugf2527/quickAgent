use super::*;
use crate::standard_edition::key;

fn listed(d: &Value, lib: &str, args: &Value) -> bool {
    category_matches(d, args)
        && d["library_name"] == lib
        && d["status"] == "ready"
        && d["retrieval_enabled"] == true
        && d["standard_code"]
            .as_str()
            .is_some_and(|v| !v.trim().is_empty())
        && d["doc_id"].as_str().is_some_and(|v| {
            !v.is_empty()
                && v.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        })
        && d["doc_version"] != Value::Null
        && d["project_id"].as_str().unwrap_or("").is_empty()
        && d["publication_pending"] != true
        && args
            .get("doc_ids")
            .is_none_or(|a| a.as_array().is_some_and(|ids| ids.contains(&d["doc_id"])))
}
pub(super) async fn search(
    client: &reqwest::Client,
    base: &str,
    args: &Value,
    libs: &[&str],
) -> Result<Value> {
    validate_categories(args)?;
    let bad_keys: Vec<&str> = args
        .as_object()
        .unwrap()
        .keys()
        .filter(|k| {
            !matches!(
                k.as_str(),
                "action"
                    | "selected_libraries"
                    | "message"
                    | "query"
                    | "doc_ids"
                    | "question_ids"
                    | "offset"
                    | "standard_categories"
                    | "year"
                    | "cover"
                    | "limit"
                    | "text_top_k"
            )
        })
        .map(String::as_str)
        .collect();
    ensure!(
        bad_keys.is_empty(),
        "unsupported catalog filter ({}), keep constraints in scoped search",
        bad_keys.join(", ")
    );
    let raw_msg = args["message"]
        .as_str()
        .or_else(|| args["query"].as_str())
        .unwrap_or("");
    let q = key(raw_msg).replace(['《', '》'], "");
    let year = match args.get("year") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(y) => Some(
            y.as_u64()
                .filter(|v| (1000..=9999).contains(v))
                .context("invalid edition year (expected 4-digit integer, e.g. 2024)")?,
        ),
    };
    let mut found = vec![];
    for lib in libs {
        let data = read_rag(rag_auth_header(
            client
                .get(format!("{base}/api/v1/documents"))
                .query(&[("library_name", lib)]),
        ))
        .await?;
        for d in data["documents"]
            .as_array()
            .context("missing manifest")?
            .iter()
            .filter(|d| listed(d, lib, args))
        {
            let code = d["standard_code"].as_str().unwrap();
            if year.is_some_and(|y| !key(code).ends_with(&format!("-{y}"))) {
                continue;
            }
            let fields = [
                "filename",
                "standard_code",
                "caption",
                "industry_code",
                "enterprise_name",
                "issuing_authority",
                "publisher",
                "standard_title",
                "aliases",
            ];
            if !q.is_empty()
                && !fields.iter().any(|k| {
                    d[*k].as_str().is_some_and(|s| key(s).contains(&q))
                        || d[*k].as_array().is_some_and(|a| {
                            a.iter()
                                .any(|v| v.as_str().is_some_and(|s| key(s).contains(&q)))
                        })
                })
            {
                continue;
            }
            let mut row = json!({});
            for k in fields.into_iter().chain([
                "library_name",
                "doc_id",
                "doc_version",
                "standard_category",
                "standard_role",
                "category_evidence",
                "scope_hint",
                "effective_date",
                "abolish_date",
                "superseded_by",
                "norm_status",
                "publish_date",
            ]) {
                if let Some(v) = d.get(k) {
                    row[k] = v.clone()
                }
            }
            found.push(row);
        }
    }
    let total = found.len();
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let max_page = budget("STANDARD_CATALOG_PAGE", 20, 100);
    let page_size = args
        .get("limit")
        .or_else(|| args.get("text_top_k"))
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, 100))
        .unwrap_or(max_page);
    let mut rows: Vec<_> = found
        .into_iter()
        .skip(offset)
        .take(page_size)
        .collect();
    if args["cover"] == true {
        ensure!(
            total == 1 && rows.len() == 1,
            "narrow to one document for cover"
        );
        let row = &mut rows[0];
        let id = row["doc_id"].as_str().unwrap();
        let data = read_rag(rag_auth_header(client.get(format!(
            "{base}/api/v1/documents/{id}/chunks?page=1&page_size=2"
        ))))
        .await?;
        let now = read_rag(rag_auth_header(
            client.get(format!("{base}/api/v1/documents/{id}")),
        ))
        .await?;
        let d = &now["document"];
        ensure!(
            listed(d, row["library_name"].as_str().unwrap(), args)
                && ["doc_id", "doc_version", "standard_code"]
                    .iter()
                    .all(|k| d[*k] == row[*k]),
            "manifest changed"
        );
        let excerpts:Vec<_>=data["chunks"].as_array().context("no cover")?.iter().filter(|c| c["doc_id"]==row["doc_id"] && c["retrieval_enabled"]==true && c["chunk_order"].as_u64().is_some_and(|o|o<2)).map(|c|json!({"chunk_id":c["chunk_id"],"text":c["content"].as_str().unwrap_or("").chars().take(700).collect::<String>()})).collect();
        row["opening_excerpts"] = json!(excerpts);
    }
    let next = offset.saturating_add(rows.len());
    Ok(
        json!({"ok":true,"action":"catalog","total":total,"next_offset":(next<total).then_some(next),"candidates":rows,"block_auto_signoff":true,"reference_only":true}),
    )
}
