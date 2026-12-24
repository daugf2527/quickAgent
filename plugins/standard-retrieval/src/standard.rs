//! Read one edition at a time. The registry and the original are independent checks.
//! Keywords and aliases can refine the passage, never the authorized document set.
use super::{rag_auth_header, read_rag, reference};
use crate::standard_edition::{EDITION, first, key};
use anyhow::{Context, Result, ensure};
use futures::{StreamExt, stream};
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, time::Duration};
use tokio::time::{Instant, timeout_at};

pub(super) fn list<'a>(
    args: &'a Value,
    field: &str,
    max: usize,
    width: usize,
) -> Result<Vec<&'a str>> {
    let mut values = vec![];
    if let Some(raw) = args.get(field) {
        let items = raw.as_array().context("查询范围或关键词必须为数组")?;
        ensure!(items.len() <= max, "{field} 最多 {max} 项，请分批查");
        for item in items {
            let term = item.as_str().unwrap_or("").trim();
            ensure!(
                !term.is_empty() && term.chars().count() <= width,
                "请核对 {field}"
            );
            if !values.contains(&term) {
                values.push(term);
            }
        }
    }
    Ok(values)
}

fn contains(row: &Value, word: &str) -> bool {
    let text = row["text"].as_str().unwrap_or("");
    key(text).contains(&key(word))
}

async fn read(
    client: &reqwest::Client,
    base: &str,
    scope: &Map<String, Value>,
    term: &str,
    deadline: Instant,
    trace: &mut Vec<Value>,
    skip_libs: &mut BTreeSet<String>,
) -> Result<Vec<Value>> {
    let mut data = json!({});
    let expired = timeout_at(
        deadline,
        reference::supplement_with_skip(client, base, scope, &mut data, Some(term), skip_libs),
    )
    .await
    .is_err();
    ensure!(
        data["reference_conflict"] != true,
        "书名对应多版，请先确认编号和年份"
    );
    let hits = data["reference_edges"]
        .take()
        .as_array()
        .cloned()
        .unwrap_or_default();
    trace.push(
        json!({"term":term,"requests":data["reference_requests"],"count":hits.len(),
        "timed_out":expired,"incomplete":expired || !data["reference_error"].is_null()}),
    );
    Ok(hits)
}

fn same_revision(meta: &Value, row: &Value) -> bool {
    let rev = |v: &Value| {
        v.as_u64()
            .map(|n| n.to_string())
            .or_else(|| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
    };
    meta["doc_id"] == row["doc_id"]
        && meta["library_name"] == row["library_name"]
        && meta["standard_code"] == row["standard_code"]
        && meta["status"] == "ready"
        && meta["retrieval_enabled"] == true
        && rev(&meta["doc_version"]).is_some()
        && rev(&meta["doc_version"]) == rev(&row["doc_version"])
}

pub(super) async fn lookup(client: &reqwest::Client, base: &str, args: &Value) -> Result<Value> {
    crate::validate_categories(args)?;
    let mut scope = args.as_object().context("缺少查询参数")?.clone();
    let bad_keys: Vec<&str> = scope
        .keys()
        .filter(|k| {
            !matches!(
                k.as_str(),
                "action"
                    | "base_url"
                    | "message"
                    | "terms"
                    | "aliases"
                    | "question_ids"
                    | "selected_libraries"
                    | "doc_ids"
                    | "project_id"
                    | "standard_categories"
                    | "domain"
                    | "text_top_k"
                    | "top_k"
                    | "include_superseded"
            )
        })
        .map(String::as_str)
        .collect();
    ensure!(
        bad_keys.is_empty(),
        "standard 仅查指定原文，不支持限定词 ({})；日期、状态、标签、用途和图片等条件须用 search 并保留全部限定",
        bad_keys.join(", ")
    );
    let include_superseded_ignored = scope.remove("include_superseded").is_some();
    let mut libs = list(args, "selected_libraries", 128, 256)?;
    let docs = list(args, "doc_ids", 100, 256)?;
    ensure!(
        !libs.is_empty() && (args.get("doc_ids").is_none() || !docs.is_empty()),
        "请先用 libraries 核实授权库，禁止空范围"
    );
    for k in ["project_id", "domain"] {
        if let Some(v) = args.get(k) {
            ensure!(
                v.as_str().is_some_and(|s| !s.trim().is_empty()),
                "请核对 {k}"
            );
        }
    }
    let message = args["message"].as_str().unwrap_or("").trim();
    let mut code = first(message);
    ensure!(
        !message.is_empty(),
        "action=standard 缺少必填的 message（请填写条款关键词或单个标准号，勿留空）"
    );
    ensure!(
        message.len() <= 1200
            && EDITION.find_iter(message).count() <= 1
            && message.matches('《').count() <= 1,
        "每次仅查一个标准，请分开查各版"
    );
    if code.is_none() {
        ensure!(
            !scope.contains_key("project_id") && !scope.contains_key("domain"),
            "resolve exact edition in scoped search"
        );
        let title = message
            .split_once('《')
            .and_then(|(_, rest)| rest.split_once('》'))
            .map(|(t, _)| t)
            .unwrap_or(message);
        let mut req = json!({"message":title});
        if let Some(v) = args.get("standard_categories") {
            req["standard_categories"] = v.clone();
        }
        if !docs.is_empty() {
            req["doc_ids"] = json!(docs);
        }
        let years = regex::Regex::new(r"(?:19|20)[0-9]{2}")?
            .find_iter(message)
            .map(|m| m.as_str().parse::<u64>())
            .collect::<Result<Vec<_>, _>>()?;
        ensure!(years.len() <= 1, "ambiguous edition year");
        if let Some(year) = years.first() {
            req["year"] = json!(year)
        }
        let data = crate::catalog::search(client, base, &req, &libs).await?;
        let candidates = data["candidates"].as_array().context("catalog missing")?;
        if data["total"] != 1 || candidates.len() != 1 {
            let total = data["total"].as_u64().unwrap_or(candidates.len() as u64);
            let preview: Vec<Value> = candidates.iter().take(8).cloned().collect();
            let hint = if total == 0 {
                format!(
                    "所选库中未收录与“{message}”匹配的规范原件（0 命中）。请改用 action=\"catalog\" 放宽关键词或库范围核实，或用 action=\"search\" 检索相关条文与替代公告；禁止猜测未核实的条号。"
                )
            } else {
                format!(
                    "“{message}”在所选库中命中 {total} 个候选版次，请从 candidates 中选定精确编号（含年份）或 doc_id 后重试 action=\"standard\"。"
                )
            };
            return Ok(json!({
                "ok": true,
                "action": "standard",
                "matched": 0,
                "total_candidates": total,
                "candidates": preview,
                "reference_edges": [],
                "reference_only": true,
                "block_auto_signoff": true,
                "needs_human_review": true,
                "hint": hint,
            }));
        }
        let doc = &candidates[0];
        code = first(doc["standard_code"].as_str().unwrap_or_default());
        ensure!(code.is_some(), "check edition in catalog");
        scope.insert("doc_ids".into(), json!([doc["doc_id"]]));
        libs.retain(|n| doc["library_name"] == *n);
    }
    let limit = crate::budget("STANDARD_MAX_TERMS", 32, 128);
    let terms = list(args, "terms", limit, 80)?;
    let aliases = list(args, "aliases", limit, 80)?;
    let aspects = terms.len() + aliases.len();
    let cap = crate::budget("STANDARD_MAX_PASSAGES", 20, 64);
    let req_k = args
        .get("text_top_k")
        .or_else(|| args.get("top_k"))
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, cap));
    let depth = req_k.unwrap_or_else(|| (aspects.saturating_mul(2) + 4).min(cap));
    scope.insert("max_chunks".into(), json!(depth.min(16)));
    scope.remove("text_top_k");
    scope.remove("top_k");
    scope.insert("selected_libraries".into(), json!(libs));
    if !docs.is_empty() && !scope.contains_key("doc_ids") {
        scope.insert("doc_ids".into(), json!(docs));
    }
    let deadline = Instant::now()
        + Duration::from_secs((10 + 3 * (aspects + libs.len()) as u64).min(crate::budget(
            "STANDARD_TIMEOUT_SECONDS",
            60,
            300,
        ) as u64));
    let mut trace = vec![];
    // The first read resolves the title and year across all selected libraries.
    // Keep numbers in keywords out of the title resolver.
    if code.is_some() {
        scope.insert(
            "message".into(),
            json!(format!(
                "{} {message} {}",
                if first(message).is_some() {
                    ""
                } else {
                    code.as_deref().unwrap_or("")
                },
                terms.join(" ")
            )),
        );
    }
    let mut skip_libs = BTreeSet::new();
    let mut rows = read(client, base, &scope, "", deadline, &mut trace, &mut skip_libs).await?;
    if rows.is_empty() && skip_libs.len() < libs.len() {
        for term in terms.iter().chain(&aliases) {
            if Instant::now() >= deadline || skip_libs.len() >= libs.len() {
                break;
            }
            rows = read(client, base, &scope, term, deadline, &mut trace, &mut skip_libs).await?;
            if !rows.is_empty() {
                break;
            }
        }
    }
    if rows.is_empty()
        && args.get("domain").is_none()
        && args.get("project_id").is_none()
        && trace.iter().all(|t| t["incomplete"] == false)
        && !terms.is_empty()
    {
        if let Some(code) = code.as_deref() {
            let mut request = json!({"message":code});
            if let Some(v) = args.get("standard_categories") {
                request["standard_categories"] = v.clone();
            }
            if let Some(ids) = scope.get("doc_ids") {
                request["doc_ids"] = ids.clone();
            }
            let manifest = crate::catalog::search(client, base, &request, &libs).await?;
            if manifest["total"] == 1 {
                let d = &manifest["candidates"][0];
                let raw = d["standard_code"]
                    .as_str()
                    .context("missing standard code")?;
                if key(raw) == key(code)
                    && matches!(
                        d["norm_status"].as_str(),
                        Some("active" | "unverified" | "abolished" | "superseded")
                    )
                {
                    let id = d["doc_id"].as_str().context("missing document id")?;
                    let pages = crate::budget("STANDARD_MAX_PAGES", 4, 20);
                    for page in 1..=pages {
                        if Instant::now() >= deadline {
                            break;
                        }
                        let url = format!(
                            "{base}/api/v1/documents/{id}/chunks?page={page}&page_size=200"
                        );
                        let data = read_rag(rag_auth_header(client.get(url))).await?;
                        ensure!(data["doc_id"] == id, "document mismatch");
                        for c in data["chunks"].as_array().context("missing chunks")? {
                            if c["doc_id"] != id || c["retrieval_enabled"] != true {
                                continue;
                            }
                            let text = c["content"].as_str().unwrap_or_default();
                            let Some(pos) = terms
                                .iter()
                                .chain(&aliases)
                                .filter_map(|t| text.find(t))
                                .min()
                            else {
                                continue;
                            };
                            let offset = text[..pos].chars().count().saturating_sub(180);
                            let window: String = text.chars().skip(offset).take(1400).collect();
                            rows.push(json!({"doc_id":id,"doc_version":d["doc_version"],"file_name":d["filename"],
                             "library_name":d["library_name"],"standard_code":raw,"chunk_id":c["chunk_id"],"text":window,
                             "reference_only":true,"relation":"source","norm_status":d["norm_status"],"document_status":d["norm_status"],"source_path":"manifest"}));
                            if rows.len() >= cap {
                                break;
                            }
                        }
                        trace.push(json!({"backend":"manifest","page":page,"count":rows.len(),"term":"","incomplete":false}));
                        if page * 200 >= data["total"].as_u64().unwrap_or(0) as usize
                            || rows.len() >= cap
                        {
                            break;
                        }
                    }
                }
            }
        }
    }
    let mut documents = vec![];
    let mut rejected = BTreeSet::new();
    let mut accepted = BTreeSet::new();
    let mut targeted = vec![];
    if let Some(initial) = rows.first() {
        let edition = initial["standard_code"]
            .as_str()
            .context("返回缺少编号")?
            .to_owned();
        ensure!(
            code.as_ref().is_none_or(|v| key(v) == key(&edition)),
            "原文版本不符"
        );
        let mut checked = BTreeSet::new();
        for row in &rows {
            let id = row["doc_id"].as_str().unwrap_or("");
            if !checked.insert(id) {
                continue;
            }
            if !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
                || checked.len() > cap
            {
                rejected.insert(id.to_owned());
                continue;
            }
            let meta = timeout_at(
                deadline.min(Instant::now() + Duration::from_secs(3)),
                read_rag(rag_auth_header(
                    client.get(format!("{base}/api/v1/documents/{id}")),
                )),
            )
            .await;
            let Ok(Ok(response)) = meta else {
                rejected.insert(id.to_owned());
                continue;
            };
            let doc = &response["document"];
            if doc["publication_pending"] == true
                || !crate::category_matches(doc, args)
                || !same_revision(doc, row)
                || doc["project_id"]
                    .as_str()
                    .is_some_and(|p| !p.is_empty() && doc["project_id"] != args["project_id"])
            {
                rejected.insert(id.to_owned());
                continue;
            }
            accepted.insert(id.to_owned());
            documents.push(json!({"doc_id":id,"doc_version":row["doc_version"],"library_name":row["library_name"],
              "standard_category":doc["standard_category"], "standard_role":doc["standard_role"], "scope_hint":doc["scope_hint"], "category_evidence":doc["category_evidence"],
              "standard_code":edition,"file_name":row["file_name"],"effective_date":doc["effective_date"],
              "abolish_date":doc["abolish_date"],"superseded_by":doc["superseded_by"],"norm_status":row["norm_status"],
              "document_status":doc["norm_status"],"registry_unconfirmed":row["source_path"]=="manifest","status_conflict":doc["norm_status"]!=row["norm_status"] || doc["norm_status"]!=row["document_status"]}));
        }
        let approved = |row: &Value| {
            documents.iter().any(|d| {
                [
                    "doc_id",
                    "doc_version",
                    "library_name",
                    "standard_code",
                    "file_name",
                    "norm_status",
                ]
                .iter()
                .all(|k| d[*k] == row[*k])
            })
        };
        rows.retain(&approved);
        scope.insert("doc_ids".into(), json!(accepted));
        scope.insert(
            "selected_libraries".into(),
            json!(
                documents
                    .iter()
                    .map(|d| &d["library_name"])
                    .collect::<Vec<_>>()
            ),
        );
        if !rows.is_empty() {
            for (i, term) in terms.iter().chain(&aliases).enumerate() {
                if Instant::now() >= deadline {
                    break;
                }
                let covered = |t: &str| targeted.iter().chain(&rows).any(|r| contains(r, t));
                if i >= terms.len() && !terms.is_empty() && terms.iter().all(|t| covered(t)) {
                    break;
                }
                if covered(term) && !term.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    continue;
                }
                scope.insert("message".into(), json!(format!("{edition} {term}")));
                let extra = read(client, base, &scope, term, deadline, &mut trace, &mut skip_libs).await?;
                targeted.extend(extra.into_iter().filter(&approved).take(depth));
            }
        }
    }
    // Reserve a passage per aspect before filling the remaining context budget.
    targeted.extend(rows);
    targeted.sort_by_key(|r| std::cmp::Reverse(terms.iter().filter(|t| contains(r, t)).count()));
    let mut selected = vec![];
    let mut emitted = BTreeSet::new();
    let candidates = terms
        .iter()
        .chain(&aliases)
        .filter_map(|word| targeted.iter().find(|r| contains(r, word)))
        .chain(&targeted);
    for row in candidates {
        // A long chunk may yield different windows for separate terms.
        if emitted.insert((
            row["doc_id"].as_str(),
            row["chunk_id"].as_str(),
            row["text"].as_str(),
        )) {
            selected.push(row.clone());
            if selected.len() == depth {
                break;
            }
        }
    }
    let before = selected.len();
    attach_locations(client, base, &mut selected, deadline).await;
    selected.retain(|r| r["source_verified"] == true);
    let rejected_chunks = before - selected.len();
    let missing: Vec<_> = terms
        .iter()
        .filter(|t| !selected.iter().any(|r| contains(r, t)))
        .collect();
    let next = if selected.is_empty() {
        "未取得已对版的原文。核对库、书名及年份，用 search 查候选或核对原件，禁止以其他版替代。"
    } else if !missing.is_empty() {
        "未命中全部字面关键词。先对照同义词和已返回原文，再按缺项换词、查相邻条款或表注。"
    } else {
        "对照每个子问核实上下文、适用条件和例外。逐项引用 citation，不能据关键词命中认定结论。"
    };
    let notice = if include_superseded_ignored {
        "仅供查阅，不能据此签审。日期空表示本次无数据，状态冲突须复核。已忽略 include_superseded：action=standard 按单版原文查阅，本就涵盖现行、替代与废止版原件。"
    } else {
        "仅供查阅，不能据此签审。日期空表示本次无数据，状态冲突须复核。"
    };
    Ok(
        json!({"ok":true,"action":"standard","reference_only":true,"block_auto_signoff":true,"needs_human_review":true,
        "verification_incomplete":true,"standard_check":{"documents":documents,"verified_passages":selected.len(),"unverified_passages":rejected_chunks,"passage_limit":depth,"missing_terms":missing,"next":next,
        "unverified_documents":rejected.len(),"trace":trace,"notice":notice},
        "reference_edges":selected}),
    )
}

// Resolve physical adjacency using the manifest, never vector rank or an LLM guess.
// A location may be unavailable on an older service. Never infer it from the list index.
async fn attach_locations(
    client: &reqwest::Client,
    base: &str,
    selected: &mut Vec<Value>,
    deadline: Instant,
) {
    let until = deadline.min(Instant::now() + Duration::from_secs(3));
    let keys: BTreeSet<_> = selected
        .iter()
        .filter_map(|r| {
            let chunk = r["chunk_id"].as_str()?;
            if !chunk
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
            {
                return None;
            }
            Some((r["doc_id"].as_str()?.to_owned(), chunk.to_owned()))
        })
        .collect();
    let mut calls = stream::iter(keys)
        .map(|(doc, chunk)| async move {
            let url = format!("{base}/api/v1/documents/{doc}/chunks/{chunk}");
            (doc, chunk, read_rag(rag_auth_header(client.get(url))).await)
        })
        .buffer_unordered(3);
    for r in selected.iter_mut() {
        if let Some(obj) = r.as_object_mut() {
            obj.remove("chunk_order");
            obj.remove("source_verified");
        }
    }
    while let Ok(Some((doc, chunk, result))) = timeout_at(until, calls.next()).await {
        let Ok(data) = result else { continue };
        let matches = |r: &Value| r["doc_id"] == doc && r["chunk_id"] == chunk;
        if !matches(&data) || data["retrieval_enabled"] != true {
            selected.retain(|r| !matches(r));
            continue;
        }
        let Some(order) = data["chunk_order"].as_u64() else {
            continue;
        };
        let original = data["content"]
            .as_str()
            .unwrap_or("")
            .split_whitespace()
            .collect::<String>();
        for r in selected.iter_mut().filter(|r| matches(r)) {
            let quote = r["text"]
                .as_str()
                .unwrap_or("")
                .trim_matches('…')
                .split_whitespace()
                .collect::<String>();
            if quote.is_empty() || !original.contains(&quote) {
                continue;
            }
            r["source_verified"] = json!(true);
            r["chunk_order"] = json!(order);
            for k in ["page_start", "page_end"] {
                if data[k].as_u64().is_some() {
                    r[k] = data[k].clone();
                }
            }
            r["at_start"] = json!(original.starts_with(&quote));
            r["at_end"] = json!(original.ends_with(&quote));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        routing::{get, post},
    };
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn lookup_does_not_relax_scope_or_dates() {
        let client = reqwest::Client::new();
        for invalid in [
            json!({"as_of_date":"2022-02-01"}),
            json!({"norm_status":["active"]}),
            json!({"doc_ids":[]}),
            json!({"selected_libraries":[]}),
            json!({"message":"GB 123-2010 GB 123-2021"}),
            json!({"domain_tags":["abc"]}),
        ] {
            let mut args = json!({"message":"GB 123-2010","selected_libraries":["A"]});
            args.as_object_mut()
                .unwrap()
                .extend(invalid.as_object().unwrap().clone());
            assert!(lookup(&client, "http://127.0.0.1:1", &args).await.is_err());
        }
    }

    #[tokio::test]
    async fn title_and_synonym_read_only_bound_revision() {
        let history = Arc::new(Mutex::new(Vec::new()));
        let calls = history.clone();
        let app=Router::new()
         .route("/api/v1/kg/tools/query-graph",post(move |Json(body):Json<Value>| {
            let calls=calls.clone();
            async move {
                calls.lock().unwrap().push(body.clone());
                let term=body["aspect_keywords"][0].as_str().unwrap_or("");
                let mut sources=vec![];
                for (doc,text) in [("d1","6.2.1 水温"),("d2","过时条文")] {
                    if term=="温控" {continue;}
                    sources.push(json!({"standard_code":"GB 123-2010","relation":"source","doc_id":doc,
                    "library_name":body["library_name"],"chunk_id":format!("chunk-{doc}-{}",term.len()),"doc_version":"1",
                    "document_status":"unverified","norm_status":"unverified","reference_only":true,
                    "file_name":"示例技术规范.md","text":if term=="降温" {"6.2.2 降温措施"} else {text}}));
                }
                Json(json!({"purpose":"reference_lookup","resolved_edition":"GB 123-2010","block_auto_signoff":true,
                    "library_name":body["library_name"],"request_id":format!("req-{term}"),"reference_edges":sources}))
            }
         }))
         .route("/api/v1/documents",get(||async {Json(json!({"documents":[{"doc_id":"d1","doc_version":1,"standard_code":"GB 123-2010","filename":"示例技术规范.md","library_name":"A","status":"ready","retrieval_enabled":true}]}))}))
         .route("/api/v1/documents/{doc}/chunks/{chunk}",get(|axum::extract::Path((doc,chunk)):axum::extract::Path<(String,String)>|async move{
             Json(json!({"doc_id":doc,"chunk_id":chunk,"retrieval_enabled":true,"chunk_order":1,"content":"6.2.1 水温 6.2.2 降温措施"}))
         }))
         .route("/api/v1/documents/{id}",get(|axum::extract::Path(id):axum::extract::Path<String>|async move{
            Json(json!({"document":{"doc_id":id,"standard_code":"GB 123-2010","library_name":"A",
            "status":"ready","doc_version":if id=="d1"{1}else{2},"norm_status":"unverified","retrieval_enabled":true,"effective_date":"2011-02-01"}}))
         }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let args = json!({"action":"standard","message":"《示例技术规范》2010版","selected_libraries":["A"],"terms":["水温","温控"],"aliases":["降温"]});
        let result = lookup(&reqwest::Client::new(), &url, &args).await.unwrap();
        server.abort();
        assert_eq!(result["block_auto_signoff"], true);
        assert_eq!(
            result["standard_check"]["documents"][0]["effective_date"],
            "2011-02-01"
        );
        assert_eq!(result["standard_check"]["unverified_documents"], 0);
        assert_eq!(result["standard_check"]["missing_terms"], json!(["温控"]));
        assert_eq!(result["reference_edges"].as_array().unwrap().len(), 2);
        assert_eq!(result["reference_edges"][1]["text"], "6.2.2 降温措施");
        let log = history.lock().unwrap();
        assert_eq!(log.len(), 3);
        for call in &log[1..] {
            assert_eq!(call["doc_ids"], json!(["d1"]));
            assert_eq!(call["direct_terms"], json!(["GB 123-2010"]));
        }
    }
}
