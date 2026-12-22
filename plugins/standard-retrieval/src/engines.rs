use super::*;
pub(super) async fn query(
    client: &reqwest::Client,
    base: &str,
    args: &Value,
    libs: &[&str],
) -> Result<Value> {
    validate_categories(args)?;
    let engine = args["engine"].as_str().context("choose engine")?;
    let message = args["message"].as_str().unwrap_or("").trim();
    let image = engine == "image";
    let rag = engine == "rag" || image;
    let common = [
        "action",
        "engine",
        "message",
        "question_ids",
        "selected_libraries",
    ];
    let filters = [
        "doc_ids",
        "as_of_date",
        "norm_status",
        "standard_categories",
        "project_id",
        "domain",
        "chapter_tags",
        "domain_tags",
        "tag_value_ids",
        "tag_match",
        "search_mode",
        "purpose",
        "text_top_k",
        "image_top_k",
        "enable_rerank",
        "include_superseded",
    ];
    let img = ["image_base64", "image_filename", "image_mime_type"];
    for k in args.as_object().unwrap().keys().map(String::as_str) {
        ensure!(
            common.contains(&k)
                || rag && filters.contains(&k)
                || image && img.contains(&k)
                || engine == "lightrag" && k == "mode",
            "engine cannot enforce {k}, preserve restrictions with rag/image"
        );
    }
    ensure!(
        !message.is_empty() || image && args["image_base64"].is_string(),
        "missing query"
    );
    let url = |p: &str| format!("{base}/api/v1/{p}");
    let data = if rag {
        let mut body = json!({"message":message,"selected_libraries":libs,"enable_rerank":true,"search_mode":"hybrid"});
        if args.get("doc_ids").is_some() {
            ensure!(
                !standard::list(args, "doc_ids", 100, 256)?.is_empty(),
                "empty doc filter"
            )
        }
        for k in filters.into_iter().chain(img) {
            if let Some(x) = args.get(k) {
                body[k] = x.clone();
            }
        }
        if image {
            body["query_mode"] = json!(if args.get("image_base64").is_none() {
                "text_to_image"
            } else if message.is_empty() {
                "image_to_image"
            } else {
                "multimodal"
            });
        }
        read_rag(rag_auth_header(client.post(url("retriever")).json(&body))).await?
    } else {
        ensure!(libs.len() == 1, "one library per graph call");
        let lib = libs[0];
        let req = match engine {
            "graph" => client
                .post(url("kg/tools/query-graph"))
                .json(&json!({"library_name":lib,"direct_terms":[message],"query":message})),
            "code_kg" => client
                .get(url("kg/code/search"))
                .query(&[("library_name", lib), ("q", message)]),
            "lightrag" => {
                let mode = args["mode"].as_str().unwrap_or("hybrid");
                ensure!(
                    matches!(mode, "local" | "global" | "hybrid" | "naive" | "mix"),
                    "unsupported mode"
                );
                client.post(url("kg/official-lightrag/query")).json(&json!({"library_name":lib,"query":message,"mode":mode,"only_need_context":true}))
            }
            _ => bail!("unknown retrieval engine"),
        };
        read_rag(kg_auth_header(req)).await?
    };
    ensure!(
        data["library_name"]
            .as_str()
            .is_none_or(|n| libs.contains(&n)),
        "library mismatch"
    );
    for field in ["text_matches", "image_matches", "chunks", "items"] {
        for hit in data[field].as_array().into_iter().flatten() {
            ensure!(
                hit["library_name"]
                    .as_str()
                    .is_none_or(|n| libs.contains(&n)),
                "unexpected library"
            );
            if let Some(docs) = args["doc_ids"].as_array() {
                ensure!(docs.contains(&hit["doc_id"]), "unexpected document")
            }
        }
    }
    Ok(
        json!({"ok":true,"action":"explore","engine":engine,"leads":data,"reference_only":true,"block_auto_signoff":true,"evidence":false}),
    )
}
