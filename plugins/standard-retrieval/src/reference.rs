use super::{kg_auth_header, rag_auth_header, read_rag};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::LazyLock;

static CLAUSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+(?:\.[0-9]+){2,}").unwrap());

fn query(s: &str) -> Option<(String, String)> {
    let code = crate::standard_edition::first(s)?;
    let keyword = if let Some(n) = CLAUSE.find(s) {
        n.as_str()
    } else {
        s.split_whitespace()
            .filter(|t| t.chars().all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)))
            .max_by_key(|t| t.len())
            .unwrap_or("")
    };
    Some((code, keyword.into()))
}

// Reference lookups are independent of current-authoring matches. Never expand scope.
pub async fn supplement(
    client: &reqwest::Client,
    base: &str,
    request: &serde_json::Map<String, Value>,
    output: &mut Value,
    exact_term: Option<&str>,
) {
    let mut skip_libs = BTreeSet::new();
    supplement_with_skip(client, base, request, output, exact_term, &mut skip_libs).await;
}

pub async fn supplement_with_skip(
    client: &reqwest::Client,
    base: &str,
    request: &serde_json::Map<String, Value>,
    output: &mut Value,
    exact_term: Option<&str>,
    skip_libs: &mut BTreeSet<String>,
) {
    let Some(message) = request.get("message").and_then(Value::as_str) else {
        return;
    };
    let mut libs = request
        .get("selected_libraries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if (exact_term.is_none() && libs.len() > 4)
        || [
            "as_of_date",
            "include_superseded",
            "historical_authorized",
            "allow_future_preview",
            "norm_status",
            "tag_value_ids",
            "chapter_tags",
            "domain_tags",
        ]
        .iter()
        .any(|k| request.contains_key(*k))
        || request
            .get("purpose")
            .and_then(Value::as_str)
            .is_some_and(|p| !matches!(p, "current_authoring" | "reference_lookup"))
    {
        if query(message).is_some() || message.contains('《') {
            output["reference_notice"] = json!(
                "当前库数、日期、用途或筛选条件限制了同版查阅。须遵守用户和授权范围。若仅查指定版原文且用户未要求这些条件，请在授权库内按每批最多四库、仅传 message、selected_libraries、question_ids 重查，不自行添加日期或状态。"
            );
        }
        return;
    }
    if crate::standard_edition::EDITION.find_iter(message).count() > 1 {
        return;
    }
    let mut target = query(message);
    let by_title = target.is_none() && !libs.is_empty() && message.contains('《');
    if by_title {
        target = Some((String::new(), String::new()));
    }
    if libs.is_empty() || target.is_none() {
        let Some([id]) = request
            .get("doc_ids")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        else {
            return;
        };
        let Some(doc) = id.as_str().filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        }) else {
            return;
        };
        let url = format!("{base}/api/v1/documents/{doc}");
        let Ok(data) = read_rag(rag_auth_header(client.get(url))).await else {
            return;
        };
        let meta = &data["document"];
        let lib = &meta["library_name"];
        let Some(raw) = meta["standard_code"].as_str() else {
            return;
        };
        let Some((edition, _)) = query(raw) else {
            return;
        };
        if &meta["doc_id"] != id
            || !lib.as_str().is_some_and(|s| !s.is_empty())
            || (!libs.is_empty() && !libs.contains(lib))
            || target.as_ref().is_some_and(|(c, _)| *c != edition)
        {
            return;
        }
        libs = vec![lib.clone()];
        target = query(&format!("{edition} {message}"));
    }
    let Some((code, keyword)) = target else {
        return;
    };
    // A verified exact passage already satisfies the request. Do not downgrade it.
    if output["text_matches"].as_array().is_some_and(|hits| {
        hits.iter().any(|h| {
            h["standard_code"] == code
                && h["norm_status"] == "active"
                && h["version_status"] == "verified"
                && !keyword.is_empty()
                && ["snippet", "text", "content"]
                    .iter()
                    .any(|k| h[*k].as_str().is_some_and(|s| s.contains(&keyword)))
        })
    }) {
        return;
    }
    let mut terms = vec![keyword.as_str()];
    if !CLAUSE.is_match(message) {
        terms.extend(
            message
                .split_whitespace()
                .filter(|t| {
                    *t != keyword
                        && t.chars().count() >= 2
                        && t.chars().all(|c| ('一'..='鿿').contains(&c))
                })
                .take(2),
        );
    }
    if by_title {
        terms = vec![""];
    } else if !terms.contains(&"") {
        terms.push("");
    }
    if let Some(term) = exact_term {
        terms = vec![term];
    }
    let mut edges = vec![];
    let mut ids = vec![];
    for lib in &libs {
        let lib_name = lib.as_str().unwrap_or("");
        if !lib_name.is_empty() && skip_libs.contains(lib_name) {
            continue;
        }
        let mut payload = json!({"library_name":lib,"purpose":"reference_lookup","direct_terms":[code],"max_chunks":request.get("max_chunks").cloned().unwrap_or(json!(8))});
        if by_title {
            payload["direct_terms"] = json!([]);
        }
        payload["query"] = json!(message);
        for key in ["doc_ids", "project_id", "domain", "standard_categories"] {
            if let Some(v) = request.get(key) {
                payload[key] = v.clone()
            }
        }
        let before = edges.len();
        for keyword in &terms {
            if keyword.is_empty() && edges.len() > before {
                break;
            }
            payload["aspect_keywords"] = json!([]);
            if !keyword.is_empty() {
                payload["aspect_keywords"] = json!([keyword]);
            }
            let url = format!("{base}/api/v1/kg/tools/query-graph");
            let response = read_rag(kg_auth_header(
                client
                    .post(url)
                    .json(&payload)
                    .timeout(std::time::Duration::from_secs(6)),
            ))
            .await;
            let data = match response {
                Ok(data) => data,
                Err(err) => {
                    if exact_term.is_some() {
                        output["reference_error"] = json!(err.to_string());
                    }
                    // Edition/permission mismatch returns a typed 400/403/422 HTTP status;
                    // stop retrying remaining aspect keywords against the same library.
                    let stop = err
                        .downcast_ref::<crate::RagHttpError>()
                        .is_some_and(|e| matches!(e.status, 400 | 403 | 422));
                    if stop {
                        break;
                    }
                    continue;
                }
            };
            if data["purpose"] != "reference_lookup"
                || data["block_auto_signoff"] != true
                || &data["library_name"] != lib
            {
                continue;
            }
            if matches!(
                data["reason_code"].as_str(),
                Some("EDITION_NOT_IN_LIBRARY" | "EDITION_UPCOMING_ONLY")
            ) {
                if !lib_name.is_empty() {
                    skip_libs.insert(lib_name.to_owned());
                }
                break;
            }
            if let Some(id) = data["request_id"].as_str() {
                ids.push(id.to_owned())
            }
            let mut count = 0;
            for item in data["reference_edges"].as_array().into_iter().flatten() {
                if item["relation"] != "source"
                    || item["reference_only"] != true
                    || &item["library_name"] != lib
                    || if by_title {
                        !item["standard_code"].as_str().is_some_and(|c| {
                            crate::standard_edition::first(c).as_deref() == Some(c)
                        }) || item["standard_code"] != data["resolved_edition"]
                    } else {
                        item["standard_code"] != code
                    }
                {
                    continue;
                }
                if request
                    .get("doc_ids")
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.contains(&item["doc_id"]))
                {
                    continue;
                }
                if ["doc_id", "chunk_id", "text"]
                    .iter()
                    .all(|k| item[*k].as_str().is_some_and(|v| !v.trim().is_empty()))
                {
                    count += 1;
                    if !edges.iter().any(|e: &Value| {
                        e["chunk_id"] == item["chunk_id"] && e["doc_id"] == item["doc_id"]
                    }) {
                        edges.push(item.clone())
                    }
                }
            }
            if count > 0 && (terms.len() == 1 || edges.len() >= before + 8) {
                break;
            }
        }
    }
    if by_title
        && edges
            .iter()
            .any(|e| e["standard_code"] != edges[0]["standard_code"])
    {
        output["reference_conflict"] = json!(true);
        return;
    }
    if exact_term.is_some() {
        output["reference_requests"] = json!(ids);
    }
    if edges.is_empty() && !code.is_empty() {
        output["reference_notice"] = json!(
            "所选库未返回该版查阅原文。不得以其他标准替代。请核对获授权的专业原件库是否还有未查范围，限制在用户指定范围内。"
        );
    }
    if !edges.is_empty() {
        edges.sort_by_key(|e| {
            std::cmp::Reverse(
                terms
                    .iter()
                    .filter(|w| e["text"].as_str().unwrap_or("").contains(**w))
                    .count(),
            )
        });
        if exact_term.is_none() {
            edges.truncate(8);
        }
        // Keep the most relevant source visible in bounded tool output.
        let first = &edges[0];
        // Avoid mixing unrelated current-authoring hits into an exact-edition read.
        {
            for field in ["text_matches", "image_matches"] {
                if let Some(hits) = output.get_mut(field).and_then(Value::as_array_mut) {
                    hits.retain(|hit| edges.iter().any(|e| e["doc_id"] == hit["doc_id"]));
                }
            }
        }
        output["evidence_reference_only"] = json!({
            "notice":"仅供查阅，禁止自动签审。逐项读取 reference_edges 核对原文。",
            "standard_code":first["standard_code"],"doc_id":first["doc_id"],"chunk_id":first["chunk_id"],
            "status":first["document_status"],"library_name":first["library_name"],
            "excerpt":first["text"].as_str().unwrap_or_default().chars().take(400).collect::<String>()
        });
        output["reference_edges"] = Value::Array(edges);
        output["reference_requests"] = json!(ids);
        output["reference_notice"] = json!(
            "同版原文仅供查阅，逐条核对文档状态及片段。不得视为已核准的现行依据，未核实状态需明确说明。"
        );
        output["needs_human_review"] = json!(true);
        output["block_auto_signoff"] = json!(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edition_and_clause() {
        assert_eq!(
            query("复核 DL/T 5110—2013 第4.0.11条").unwrap(),
            ("DL/T 5110-2013".to_string(), "4.0.11".to_string())
        );
        assert_eq!(query("GB50007-2011 封面").unwrap().1, "封面");
        assert!(query("GB 50007").is_none());
    }

    #[tokio::test]
    async fn skip_libs_prunes_not_in_library_without_marking_error() {
        use axum::{Json, Router, routing::post};
        use std::sync::{Arc, Mutex};
        let calls = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = calls.clone();
        let app = Router::new().route(
            "/api/v1/kg/tools/query-graph",
            post(move |Json(body): Json<Value>| {
                let seen = seen.clone();
                async move {
                    let lib = body["library_name"].as_str().unwrap_or("").to_owned();
                    seen.lock().unwrap().push(lib.clone());
                    if lib == "B" || lib == "C" {
                        return Json(json!({
                            "purpose": "reference_lookup",
                            "library_name": lib,
                            "reason_code": "EDITION_NOT_IN_LIBRARY",
                            "evidence_status": "not_in_library",
                            "reference_edges": [],
                            "block_auto_signoff": true
                        }));
                    }
                    Json(json!({
                        "purpose": "reference_lookup",
                        "library_name": lib,
                        "resolved_edition": "GB 123-2010",
                        "reference_edges": [{
                            "standard_code": "GB 123-2010",
                            "relation": "source",
                            "library_name": lib,
                            "doc_id": "d1",
                            "chunk_id": "c1",
                            "text": "6.1.1 正文",
                            "reference_only": true,
                            "document_status": "active"
                        }],
                        "block_auto_signoff": true
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let req = json!({
            "message": "GB 123-2010 测试",
            "selected_libraries": ["B", "C", "A"]
        })
        .as_object()
        .unwrap()
        .clone();
        let mut skip = BTreeSet::new();
        let mut out1 = json!({});
        supplement_with_skip(&reqwest::Client::new(), &base, &req, &mut out1, Some("测试"), &mut skip).await;
        assert!(out1["reference_error"].is_null());
        assert_eq!(skip, BTreeSet::from(["B".to_owned(), "C".to_owned()]));
        assert_eq!(out1["reference_edges"].as_array().unwrap().len(), 1);
        let mut out2 = json!({});
        supplement_with_skip(&reqwest::Client::new(), &base, &req, &mut out2, Some("测试2"), &mut skip).await;
        server.abort();
        assert_eq!(*calls.lock().unwrap(), vec!["B", "C", "A", "A"]);
    }
}
