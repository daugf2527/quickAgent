//! Transport-independent host integration. Only the host can set the endpoint and access scope.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, env, time::Duration};
use tokio::time::Instant;
mod catalog;

pub fn validate_categories(args: &serde_json::Value) -> anyhow::Result<()> {
    if let Some(v) = args.get("standard_categories") {
        anyhow::ensure!(
            v.as_array().is_some_and(|a| !a.is_empty()
                && a.iter().all(|x| matches!(
                    x.as_str(),
                    Some("national" | "industry" | "local" | "group" | "enterprise")
                ))),
            "标准类别无效"
        );
    }
    Ok(())
}

pub fn category_matches(doc: &serde_json::Value, args: &serde_json::Value) -> bool {
    doc.get("standard_role").is_none_or(|r| r == "original")
        && args.get("standard_categories").is_none_or(|v| {
            v.as_array()
                .is_some_and(|a| a.contains(&doc["standard_category"]))
        })
}
mod engines;
pub mod reference;
mod standard;
pub mod standard_edition;
fn rag_auth_header(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    let key = env::var("RAG_V2_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            env::var("RAG_API_KEY")
                .ok()
                .filter(|s| !s.trim().is_empty())
        });
    match key {
        Some(token) => req.bearer_auth(token.trim()),
        None => req,
    }
}

#[derive(Debug)]
struct RagHttpError {
    status: u16,
    message: String,
}

impl std::fmt::Display for RagHttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RagHttpError {}

// Only replay read-only retrieval calls. Clone the prepared request so a retry
// cannot pick up another library, a newer local image, or a different query.
async fn read_rag(request: reqwest::RequestBuilder) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(40);
    let delays = [0, 350, 1200, 3500, 8000];
    for (attempt, delay) in delays.into_iter().enumerate() {
        ensure!(
            deadline.saturating_duration_since(Instant::now()) > Duration::from_millis(delay),
            "rag-go reconnect timed out"
        );
        tokio::time::sleep(Duration::from_millis(delay)).await;
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "rag-go reconnect timed out");
        let call = request
            .try_clone()
            .context("cannot replay knowledge request")?
            .timeout(remaining.min(Duration::from_secs(18)));
        let response = async { call.send().await?.error_for_status()?.bytes().await }.await;
        match response {
            Ok(body) => {
                let data: Value = serde_json::from_slice(&body).context("invalid rag-go JSON")?;
                ensure!(
                    data.is_object() && data["ok"] != false && data["error"].is_null(),
                    "rag-go returned a failed response"
                );
                if attempt > 0 {
                    eprintln!("rag-go read recovered on attempt {}", attempt + 1);
                }
                return Ok(data);
            }
            Err(error) => {
                let status = error.status().map(|s| s.as_u16());
                let transient = error.is_connect()
                    || error.is_timeout()
                    || error.is_body()
                    || matches!(status, Some(408 | 502 | 503 | 504));
                if !transient || attempt + 1 == delays.len() || Instant::now() >= deadline {
                    let clean = error.without_url();
                    if let Some(code) = status {
                        return Err(RagHttpError {
                            status: code,
                            message: clean.to_string(),
                        }
                        .into());
                    }
                    return Err(clean.into());
                }
                eprintln!(
                    "rag-go read temporarily unavailable on attempt {}",
                    attempt + 1
                );
            }
        }
    }
    bail!("rag-go unavailable")
}

fn kg_auth_header(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    let key = env::var("KG_PLUGIN_TOKEN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            env::var("RAG_V2_KG_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| {
            env::var("RAG_V2_API_KEY")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| {
            env::var("RAG_API_KEY")
                .ok()
                .filter(|s| !s.trim().is_empty())
        });
    match key {
        Some(token) => req.bearer_auth(token.trim()),
        None => req,
    }
}

fn budget(key: &str, default: usize, max: usize) -> usize {
    env::var(key)
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(default)
        .clamp(1, max)
}
pub async fn run(client: &reqwest::Client, base: &str, args: &Value) -> Result<Value> {
    let endpoint = reqwest::Url::parse(base)?;
    ensure!(
        matches!(endpoint.scheme(), "https" | "http")
            && endpoint.host_str().is_some()
            && endpoint.query().is_none()
            && endpoint.fragment().is_none(),
        "invalid endpoint"
    );
    let base = base.trim_end_matches('/');
    ensure!(
        args.is_object() && args.get("base_url").is_none(),
        "endpoint is host-controlled"
    );
    let action = args["action"].as_str().unwrap_or("standard");
    let configured = env::var("STANDARD_LIBRARIES").ok();
    let allowed = if let Some(value) = configured {
        let names: Vec<String> = serde_json::from_str(&value)?;
        ensure!(!names.is_empty(), "no authorized libraries");
        Some(names)
    } else {
        None
    };
    let data = read_rag(rag_auth_header(
        client.get(format!("{base}/api/v1/libraries")),
    ))
    .await?;
    let available = data
        .pointer("/libraries/libraries")
        .or_else(|| data.get("libraries"))
        .and_then(Value::as_array)
        .context("library manifest unavailable")?;
    let scope: BTreeSet<&str> = available
        .iter()
        .filter_map(|v| v.as_str().or_else(|| v["name"].as_str()))
        .filter(|n| {
            !n.trim().is_empty() && allowed.as_ref().is_none_or(|a| a.iter().any(|s| s == n))
        })
        .collect();
    if action == "libraries" {
        return Ok(json!({"ok":true,"action":action,"libraries":scope}));
    }
    let libs: Vec<&str> = if matches!(action, "catalog" | "standard" | "explore")
        && args.get("selected_libraries").is_none()
    {
        scope.iter().copied().collect()
    } else {
        let selected = standard::list(args, "selected_libraries", scope.len(), 256)?;
        ensure!(
            !selected.is_empty() && selected.iter().all(|lib| scope.contains(lib)),
            "select authorized libraries first (authorized: {:?})",
            scope
        );
        selected
    };
    let mut effective_args = args.clone();
    if args.get("selected_libraries").is_none() {
        effective_args["selected_libraries"] = json!(libs);
    }
    let deadline = Duration::from_secs(budget("STANDARD_TIMEOUT_SECONDS", 60, 300) as u64);
    tokio::time::timeout(deadline, async {
        match action {
            "standard" => standard::lookup(client, base, &effective_args).await,
            "catalog" => catalog::search(client, base, &effective_args, &libs).await,
            "explore" => engines::query(client, base, &effective_args, &libs).await,
            _ => bail!("unknown action"),
        }
    })
    .await
    .context("retrieval deadline exceeded, narrow the query")?
}
#[cfg(test)]
mod integration {
    use super::*;
    use axum::{Json, Router, routing::get};
    #[tokio::test]
    async fn enforces_library_and_backend_scope() {
        let app = Router::new().route(
            "/api/v1/libraries",
            get(|| async { Json(json!({"libraries":{"libraries":["A"]}})) }),
        );
        let sock = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", sock.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(sock, app).await.unwrap() });
        let client = reqwest::Client::new();
        for (req, reason) in [
            (
                json!({"action":"catalog","selected_libraries":["B"]}),
                "authorized",
            ),
            (
                json!({"action":"explore","engine":"lightrag","selected_libraries":["A"],"message":"x","doc_ids":["d"]}),
                "cannot enforce",
            ),
            (
                json!({"action":"explore","engine":"code_kg","selected_libraries":["A"],"message":"x","as_of_date":"2020-01-01"}),
                "cannot enforce",
            ),
            (
                json!({"action":"standard","selected_libraries":["A"],"base_url":"https://example.org"}),
                "host-controlled",
            ),
        ] {
            assert!(
                run(&client, &base, &req)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains(reason)
            );
        }
        task.abort()
    }

    #[tokio::test]
    async fn catalog_defaults_scope_and_accepts_query_alias_and_standard_top_k() {
        let app = Router::new()
            .route(
                "/api/v1/libraries",
                get(|| async { Json(json!({"libraries":{"libraries":["现行规范库"]}})) }),
            )
            .route(
                "/api/v1/documents",
                get(|| async {
                    Json(json!({"documents":[
                        {"doc_id":"d1","library_name":"现行规范库","status":"ready","retrieval_enabled":true,"standard_code":"GB/T 5224-2014","doc_version":1,"filename":"GB5224-2014.pdf","project_id":""},
                        {"doc_id":"d2","library_name":"现行规范库","status":"ready","retrieval_enabled":true,"standard_code":"GB/T 5224-2023","doc_version":1,"filename":"GB5224-2023.pdf","project_id":""}
                    ]}))
                }),
            );
        let sock = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", sock.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(sock, app).await.unwrap() });
        let client = reqwest::Client::new();

        // Omitted selected_libraries on catalog defaults cleanly to authorized scope, and accepts `query` alias + empty year.
        let cat = run(
            &client,
            &base,
            &json!({"action":"catalog","query":"5224","year":""}),
        )
        .await
        .unwrap();
        assert_eq!(cat["total"], 2);

        // Explicit empty selected_libraries on standard still errors with authorized list.
        let err = run(
            &client,
            &base,
            &json!({"action":"standard","selected_libraries":[],"message":"GB/T 5224-2023"}),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("现行规范库"), "missing authorized list in: {err}");

        // Ambiguous bare standard code returns structured ok=true, matched=0 with candidate editions and hint.
        let amb = run(
            &client,
            &base,
            &json!({"action":"standard","message":"GB/T 5224","text_top_k":5,"include_superseded":false}),
        )
        .await
        .unwrap();
        assert_eq!(amb["ok"], true);
        assert_eq!(amb["matched"], 0);
        assert_eq!(amb["total_candidates"], 2);
        assert!(amb["hint"].as_str().is_some_and(|h| !h.is_empty()));
        let amb_json = amb["candidates"].to_string();
        assert!(
            amb_json.contains("GB/T 5224-2014") && amb_json.contains("GB/T 5224-2023"),
            "missing candidates in: {amb}"
        );

        // Unknown title with 0 hits also returns ok=true, matched=0 instead of erroring.
        let zero = run(
            &client,
            &base,
            &json!({"action":"standard","message":"CECS 22:2005","include_superseded":true}),
        )
        .await
        .unwrap();
        assert_eq!(zero["ok"], true);
        assert_eq!(zero["matched"], 0);
        assert_eq!(zero["total_candidates"], 0);
        assert_eq!(zero["candidates"], json!([]));
        assert!(zero["hint"].as_str().is_some_and(|h| !h.is_empty()));

        // Catalog accepts `limit` / `text_top_k` as page size.
        let cat_lim = run(
            &client,
            &base,
            &json!({"action":"catalog","query":"5224","limit":1}),
        )
        .await
        .unwrap();
        assert_eq!(cat_lim["total"], 2);
        assert_eq!(cat_lim["candidates"].as_array().unwrap().len(), 1);
        assert_eq!(cat_lim["next_offset"], 1);

        // Unknown catalog key names the offending key.
        let err = run(
            &client,
            &base,
            &json!({"action":"catalog","selected_libraries":["现行规范库"],"bogus_filter":"x"}),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("bogus_filter"), "missing key name in: {err}");
        task.abort()
    }

    #[tokio::test]
    async fn explore_rag_defaults_scope_and_forwards_top_k_filters() {
        use axum::routing::post;
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let seen_srv = seen.clone();
        let app = Router::new()
            .route(
                "/api/v1/libraries",
                get(|| async { Json(json!({"libraries":{"libraries":["现行规范库"]}})) }),
            )
            .route(
                "/api/v1/retriever",
                post(move |Json(body): Json<Value>| {
                    let seen_srv = seen_srv.clone();
                    async move {
                        seen_srv.lock().unwrap().push(body);
                        Json(json!({"ok":true,"text_matches":[]}))
                    }
                }),
            );
        let sock = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", sock.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(sock, app).await.unwrap() });
        let client = reqwest::Client::new();

        let res = run(
            &client,
            &base,
            &json!({
                "action": "explore",
                "engine": "rag",
                "message": "地下洞室通风",
                "text_top_k": 6,
                "image_top_k": 2,
                "enable_rerank": false,
                "include_superseded": false,
                "tag_match": "any"
            }),
        )
        .await
        .unwrap();
        assert_eq!(res["ok"], true);
        let body = seen.lock().unwrap().pop().unwrap();
        assert_eq!(body["selected_libraries"], json!(["现行规范库"]));
        assert_eq!(body["text_top_k"], 6);
        assert_eq!(body["image_top_k"], 2);
        assert_eq!(body["enable_rerank"], false);
        assert_eq!(body["include_superseded"], false);
        assert_eq!(body["tag_match"], "any");

        // Non-rag engines must still reject text_top_k.
        let err = run(
            &client,
            &base,
            &json!({"action":"explore","engine":"lightrag","message":"x","text_top_k":4}),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("cannot enforce text_top_k"), "{err}");
        task.abort();
    }
}

#[test]
fn restricted_category_requires_an_original_with_matching_metadata() {
    let args = serde_json::json!({"standard_categories":["industry","group"]});
    for (role, cat, ok) in [
        ("original", "national", false),
        ("original", "group", true),
        ("reference", "industry", false),
    ] {
        assert_eq!(
            category_matches(
                &serde_json::json!({"standard_role":role,"standard_category":cat}),
                &args
            ),
            ok
        );
    }
    assert!(validate_categories(&serde_json::json!({"standard_categories":[]})).is_err());
    assert!(validate_categories(&serde_json::json!({"standard_categories":["unlisted"]})).is_err());
}
