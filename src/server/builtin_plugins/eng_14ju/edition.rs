use super::*;

#[test]
fn historical_purpose_does_not_grant_authorization() {
    for allowed in [None, Some(false), Some(true)] {
        let mut payload = serde_json::Map::new();
        apply_lifecycle_request_fields(
            &json!({"purpose":"历史复核","historical_authorized":allowed,"project_id":"历史复核"}),
            &mut payload,
        );
        assert_eq!(payload["purpose"], "historical_review");
        assert_eq!(payload["project_id"], "历史复核");
        assert_eq!(
            payload
                .get("historical_authorized")
                .and_then(Value::as_bool),
            allowed
        );
    }
}
use standard_retrieval::standard_edition::{EDITION, first, key};

pub(super) async fn execute(
    workspace: Arc<Workspace>,
    client: reqwest::Client,
    mut args: Value,
    graph: bool,
) -> Result<Value> {
    standard_retrieval::validate_categories(&args)?;
    let Some(mut req) = args
        .as_object_mut()
        .and_then(|o| o.remove("_edition_scope"))
    else {
        return if graph {
            execute_rag_v2_kg_query(workspace, client, args).await
        } else {
            execute_rag_v2_search(workspace, client, args).await
        };
    };
    ensure!(args.get("base_url").is_none(), "版本查询使用服务端配置");
    let base = rag_base_url(&args)?;
    let action = args["action"]
        .as_str()
        .unwrap_or(if graph { "query_graph" } else { "search" })
        .to_owned();
    let libs = if graph {
        json!([args["library_name"].as_str().unwrap_or("红线安全库")])
    } else {
        args["selected_libraries"].clone()
    };
    let selected = libs.as_array().context("请先指定授权库")?;
    ensure!(
        !selected.is_empty()
            && selected
                .iter()
                .all(|v| v.as_str().is_some_and(|s| !s.trim().is_empty())),
        "请选择授权库"
    );
    if let Ok(raw) = env::var("STANDARD_LIBRARIES") {
        let allowed: Vec<String> = serde_json::from_str(&raw)?;
        ensure!(
            selected.iter().all(|v| allowed.iter().any(|s| v == s)),
            "未授权的库"
        );
    }
    req["selected_libraries"] = libs;
    for field in ["project_id", "domain", "doc_ids", "standard_categories"] {
        if let Some(v) = args.get(field) {
            req[field] = v.clone()
        }
    }
    if let Some(id) = args.get("doc_id") {
        ensure!(
            args.get("doc_ids")
                .is_none_or(|a| a.as_array().is_some_and(|ids| ids.contains(id))),
            "原件范围冲突"
        );
        req["doc_ids"] = json!([id]);
    }
    if let Some(day) = args.get("as_of_date") {
        ensure!(*day == req["as_of_date"], "不得改变题设基准日期")
    }
    let passthrough = |mut a: Value, r: &Value| {
        if let Some(cats) = r.get("standard_categories") {
            a["standard_categories"] = cats.clone();
        }
        if let Some(day) = r.get("as_of_date").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            a["as_of_date"] = json!(day);
        }
        a
    };
    let allow_cross_check = req["mode"] == "COMPARE" || req["allow_cross_check"] == true;
    req.as_object_mut()
        .context("缺少版本请求")?
        .remove("allow_cross_check");
    let mut requested = BTreeSet::new();
    for k in [
        "message",
        "query",
        "direct_terms",
        "terms",
        "aliases",
        "anchors",
        "aspect_keywords",
    ] {
        let raw = args[k].to_string();
        for m in EDITION.find_iter(&raw) {
            if let Some(c) = first(m.as_str()) {
                requested.insert(c);
            }
        }
    }
    if requested.len() > 1 {
        if allow_cross_check {
            let forwarded = passthrough(args, &req);
            return if graph {
                execute_rag_v2_kg_query(workspace, client, forwarded).await
            } else {
                execute_rag_v2_search(workspace, client, forwarded).await
            };
        }
        anyhow::bail!("各版本须分别检索");
    }
    if let Some(code) = requested.first() {
        req["requested_code"] = json!(code)
    }
    if req["mode"] == "DISCOVER" && action != "catalog" {
        ensure!(
            req["require_selection"] != true,
            "请先用 catalog 列出版次，明确所需的历史版号"
        );
        // A title lookup may locate a registered edition whose current validity
        // is not confirmed. Require its full code and the original title on the
        // same request. This path is for reference reading only.
        if action == "standard" && !graph && req["title"].as_str().is_some_and(|s| !s.is_empty())
            && let Some(code) = requested.first()
        {
            req["mode"] = json!("EXACT");
            req["codes"] = json!([code]);
        } else {
            req["mode"] = json!("CURRENT");
        }
    }
    req.as_object_mut()
        .context("缺少版本请求")?
        .remove("require_selection");
    // In COMPARE or cross-standard/abolition/upper-law mode, never jail the LLM
    // behind a brittle single-code whitelist: let keyword searches, catalog lookups,
    // doc_ids reads, and cross-check lookups (e.g. GB 55003-2021 superseding
    // GB 50007-2011) flow through rag-go's normal lifecycle-guarded retrieval while
    // preserving category & date locks.
    let requested_in_codes = requested.first().is_some_and(|code| {
        req["codes"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|v| v.as_str().is_some_and(|s| key(s) == key(code))))
    });
    if allow_cross_check && (requested.is_empty() || !requested_in_codes || action == "catalog") {
        let forwarded = passthrough(args, &req);
        return if graph {
            execute_rag_v2_kg_query(workspace, client, forwarded).await
        } else {
            execute_rag_v2_search(workspace, client, forwarded).await
        };
    }
    let resp = kg_auth_header(
        client
            .post(format!("{base}/api/v1/standards/resolve"))
            .json(&req),
    )
    .timeout(Duration::from_secs(12))
    .send()
    .await?;
    if allow_cross_check && resp.status() == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
        let forwarded = passthrough(args, &req);
        return if graph {
            execute_rag_v2_kg_query(workspace, client, forwarded).await
        } else {
            execute_rag_v2_search(workspace, client, forwarded).await
        };
    }
    let status = resp.status();
    let body = resp.bytes().await?;
    if !status.is_success() {
        let detail = super::format_rag_error_body(status, &body);
        anyhow::bail!(
            "版本约束未通过，核对指定版（{}）、日期与授权库: {detail}",
            req["codes"]
        );
    }
    let data: Value = serde_json::from_slice(&body).context("invalid standards/resolve JSON")?;
    ensure!(
        data["ok"] == true
            && data["block_auto_signoff"] == true
            && data["scope"]["mode"] == req["mode"],
        "缺少版本核验回执"
    );
    let scope = &data["scope"];
    let docs = scope["documents"].as_array().context("原件范围为空")?;
    ensure!(!docs.is_empty() && docs.len() <= 100, "无唯一可用范围");
    let code = scope["standard_code"].as_str().context("缺少版号")?;
    ensure!(
        req["mode"] == "DISCOVER"
            || !code.is_empty() && requested.iter().all(|v| key(v) == key(code)),
        "返回版号与题设不符"
    );
    let mut ids = Vec::new();
    for d in docs {
        ensure!(
            standard_retrieval::category_matches(d, &req)
                && d["doc_id"].is_string()
                && req["selected_libraries"]
                    .as_array()
                    .unwrap()
                    .contains(&d["library_name"])
                && req
                    .get("doc_ids")
                    .is_none_or(|v| v.as_array().is_some_and(|a| a.contains(&d["doc_id"])))
                && (req["mode"] == "DISCOVER" || d["standard_code"] == code),
            "服务端返回范围不符"
        );
        ids.push(d["doc_id"].clone());
    }
    args["doc_ids"] = json!(ids);
    if req["mode"] == "DISCOVER" || action == "catalog" {
        return Ok(
            json!({"ok":true,"action":"catalog","candidates":docs,"total":docs.len(),"edition_scope":scope,"scope_request_id":data["request_id"],"reference_only":true,"block_auto_signoff":true}),
        );
    }
    let dated = req["as_of_date"].as_str().is_some_and(|s| !s.is_empty());
    // The graph reader is current-only. Date-bound requests use normal RAG
    // admission and never fabricate historical_review permission.
    let native = action == "search" || (dated && action == "standard");
    if native {
        let mut filter = req.clone();
        for k in ["selected_libraries", "project_id", "domain", "doc_ids"] {
            filter.as_object_mut().unwrap().remove(k);
        }
        args["_resolved_edition"] = filter;
        if dated {
            args["action"] = json!("search");
            args["as_of_date"] = req["as_of_date"].clone();
            if action == "standard" {
                let words = ["terms", "aliases"]
                    .iter()
                    .flat_map(|k| args[*k].as_array().into_iter().flatten())
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ");
                args["message"] = json!(format!(
                    "{} {words}",
                    args["message"].as_str().unwrap_or("")
                ));
                args["image_top_k"] = json!(0);
            }
        }
    }
    if action == "standard" && requested.is_empty() {
        args["message"] = json!(format!(
            "{} {}",
            code,
            args["message"].as_str().unwrap_or("")
        ))
    }
    if action == "explore" {
        ensure!(
            matches!(args["engine"].as_str(), Some("rag" | "image")),
            "该引擎不支持原件限制，请用 standard 或 rag/image"
        );
    }
    if graph {
        ensure!(action == "query_graph", "指定版仅支持 query_graph 原件检索");
        args["direct_terms"] = json!([code]);
        args["purpose"] = json!("reference_lookup");
    }
    ensure!(
        !dated || (native && !graph),
        "历史查阅请用 standard 或 search"
    );
    let active = scope["applicable_events"]
        .as_array()
        .context("缺少条款回执")?;
    if !active.is_empty() {
        ensure!(
            action == "standard" || action == "search" || graph,
            "修订版本须查经核对的正文"
        );
    }
    let mut result = if graph {
        execute_rag_v2_kg_query(workspace, client, args).await?
    } else {
        execute_rag_v2_search(workspace, client, args).await?
    };
    if native {
        ensure!(
            result["edition_scope"] == *scope,
            "原件范围或修订记录已变化，请重新查阅"
        );
    }
    for wrapper in ["data", "leads", ""] {
        let data = if wrapper.is_empty() {
            &mut result
        } else if let Some(v) = result.get_mut(wrapper) {
            v
        } else {
            continue;
        };
        for k in [
            "text_matches",
            "reference_edges",
            "image_matches",
            "chunks",
            "items",
        ] {
            if let Some(rows) = data.get_mut(k).and_then(Value::as_array_mut) {
                rows.retain(|r| {
                    docs.iter().any(|d| {
                        r["doc_id"] == d["doc_id"]
                            && r.get("standard_code").is_none_or(|v| v == code)
                            && r.get("library_name")
                                .is_none_or(|v| *v == d["library_name"])
                            && r.get("doc_version").is_none_or(|v| {
                                v.as_str()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| v.to_string())
                                    == d["doc_version"]
                            })
                    })
                });
            }
        }
    }
    if !active.is_empty() {
        // Only emit freshly verified data for amended originals. Hidden metadata,
        // stale surrounding context, images and unreviewed graph leads cannot leak in.
        // Preserve the target edition's resolved norm_status so clause-event notice rows
        // never create a false "same-edition status conflict" against an active original.
        let doc_status = docs[0]["norm_status"].as_str().unwrap_or("unverified");
        let mut rows = Vec::new();
        for e in active {
            rows.push(json!({"relation":"source","reference_only":true,"doc_id":e["source_doc"],"doc_version":e["source_revision"],"library_name":e["library_name"],"standard_code":code,"chunk_id":e["source_chunk"],"text":e["proof"],"clause_event":e,"applies_to_file":docs[0]["file_name"],"document_status":doc_status,"norm_status":doc_status}));
        }
        for r in result["text_matches"].as_array().into_iter().flatten() {
            if r["standard_code"] == code && r["snippet"].is_string() {
                rows.push(json!({"relation":"source","reference_only":true,"doc_id":r["doc_id"],"doc_version":r["doc_version"],"library_name":r["library_name"],"file_name":r["filename"],"standard_code":code,"chunk_id":r["chunk_id"],"text":r["snippet"],"norm_status":r["norm_status"]}));
            }
        }
        let edges = if graph {
            &result["data"]["reference_edges"]
        } else {
            &result["reference_edges"]
        };
        for r in edges.as_array().into_iter().flatten() {
            if r["relation"] == "source"
                && r["standard_code"] == code
                && r["text"].as_str().is_some_and(|t| {
                    !active
                        .iter()
                        .any(|e| t.contains(e["clause"].as_str().unwrap_or("")))
                })
            {
                rows.push(r.clone())
            }
        }
        result = json!({"ok":true,"action":"standard","reference_edges":rows,"needs_human_review":true,"notice":"先核对适用条款变更。废止条文不得沿用，过渡期待人工核对条件，修订只引用公告原文。"});
    }
    result["edition_scope"] = scope.clone();
    result["scope_request_id"] = data["request_id"].clone();
    result["reference_only"] = json!(true);
    result["block_auto_signoff"] = json!(true);
    Ok(result)
}

#[cfg(test)]
#[tokio::test]
#[ignore = "run with the local Go TestEditionAgentHTTP fixture"]
async fn sqlite_edition_roundtrip() {
    let url = env::var("RAG_V2_BASE_URL").unwrap();
    assert!(url.starts_with("http://127.0.0.1:"));
    let tmp = tempfile::tempdir().unwrap();
    let ws = Arc::new(Workspace::new(tmp.path()).unwrap());
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut a = json!({"action":"standard","message":"测试原条款","terms":["原条款"],"selected_libraries":["标准库"],
        "search_mode":"vector","purpose":"historical_review","historical_authorized":true,
        "_edition_scope":{"mode":"EXACT","codes":["GB 123-2011"],"as_of_date":"2019-12-31"}});
    let call = |args| execute(ws.clone(), client.clone(), args, false);
    let old = call(a.clone()).await.unwrap();
    eprintln!("dated {old}");
    assert_eq!(old["text_matches"][0]["doc_id"], "old");
    assert_eq!(old["text_matches"].as_array().unwrap().len(), 1);
    a["message"] = json!("GB 123-2025");
    assert!(call(a.clone()).await.is_err());
    a["message"] = json!("查相邻要求");
    a["historical_authorized"] = json!(false);
    let denied = call(a.clone()).await.unwrap();
    assert_eq!(denied["text_matches"], json!([]));
    a["historical_authorized"] = json!(true);
    a["_edition_scope"] = json!({"mode":"AS_OF","codes":["GB 123"],"as_of_date":"2021-01-01"});
    let changed = call(a.clone()).await.unwrap();
    eprintln!("amended {changed}");
    assert_eq!(changed["reference_edges"][0]["doc_id"], "notice");
    assert!(!changed.to_string().contains("旧版失效段落"));
    assert!(changed.to_string().contains("相邻要求"));
    a["action"] = json!("search");
    a["purpose"] = json!("current_authoring");
    a["historical_authorized"] = json!(false);
    a["_edition_scope"] =
        json!({"mode":"COMPARE","codes":["GB 123-2011","GB 123-2025"],"as_of_date":""});
    a["message"] = json!("GB 123-2025");
    let new = call(a.clone()).await.unwrap();
    eprintln!("compare {new}");
    assert_eq!(new["text_matches"][0]["doc_id"], "new");
    assert_eq!(new["text_matches"].as_array().unwrap().len(), 1);
    a["doc_ids"] = json!(["old"]);
    assert!(call(a).await.is_err());
}
