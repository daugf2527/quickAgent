//! Plugin fixed-program bundle loader and verifier (Context-as-Code v2).
//!
//! A plugin can require a deterministic fixed program (`required_program_resource`)
//! for a specific workflow phase (e.g. `skill:programs/svg-generate.bundle.json`).
//! The host only authorizes, fetches, SHA-256 verifies, and compiles the bundle;
//! it never embeds business-workflow rules.

use super::Session;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resource {
    path: String,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    source: Resource,
    #[serde(default)]
    modules: BTreeMap<String, Resource>,
}

#[derive(Debug)]
pub(super) struct LoadedBundle {
    pub resource: String,
    pub source: String,
    pub origin: Value,
}

async fn read_verified(s: &Session<'_>, resource: &Resource) -> Result<String> {
    let bytes = crate::server::plugin_io::program_resource(s.state, s.task, &resource.path).await?;
    ensure!(
        resource.sha256.len() == 64 && crate::media::visual_artifacts::hash(&bytes) == resource.sha256,
        "PLUGIN_PROGRAM_HASH_MISMATCH: {} changed; reload its manifest",
        resource.path
    );
    String::from_utf8(bytes).context("plugin program source must be UTF-8")
}

/// Authorize, download, and SHA-256 verify a plugin fixed-program bundle.
/// Any failure MUST abort the turn before sending any model request — never
/// silently downgrade a required fixed program to free-form LLM orchestration.
pub(super) async fn load(s: &Session<'_>, resource_path: &str) -> Result<LoadedBundle> {
    crate::server::plugin_io::authorize_program(s.state, s.task, Some(resource_path), false)
        .await?;
    ensure!(
        s.plugin.is_some(),
        "plugin program bundles require an owned plugin session"
    );
    let raw = crate::server::plugin_io::program_resource(s.state, s.task, resource_path).await?;
    let manifest: Manifest =
        serde_json::from_slice(&raw).context("invalid plugin program bundle")?;
    ensure!(
        manifest.version == 1 && manifest.modules.len() <= 32,
        "unsupported plugin program bundle"
    );
    let source = read_verified(s, &manifest.source).await?;
    let mut total = source.len();
    for resource in manifest.modules.values() {
        let mod_source = read_verified(s, resource).await?;
        total += mod_source.len();
        ensure!(total <= 512 * 1024, "plugin program bundle too large");
    }
    ensure!(
        manifest.modules.is_empty(),
        "PLUGIN_BUNDLE_MODULES_UNSUPPORTED: fixed program bundles with separate @module entries are not supported in v2; inline helpers into source"
    );
    let origin = json!({
        "plugin": s.plugin,
        "resource": resource_path,
        "manifest_sha256": crate::media::visual_artifacts::hash(&raw),
        "source_path": manifest.source.path,
        "source_sha256": manifest.source.sha256,
        "modules": manifest.modules.iter().map(|(name, resource)| {
            (name.clone(), json!({"path": resource.path, "sha256": resource.sha256}))
        }).collect::<BTreeMap<_, _>>(),
    });
    Ok(LoadedBundle {
        resource: resource_path.to_owned(),
        source,
        origin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::agent_program::{Runtime, libraries::Libraries};
    use crate::server::agent_service;
    use tokio_util::sync::CancellationToken;

    struct MockResources(BTreeMap<String, Vec<u8>>);

    impl crate::server::plugin_io::SessionIo for MockResources {
        fn execute<'a>(
            &'a self,
            _: &'a agent_service::AgentServiceState,
            _: &'a str,
            _: std::sync::Arc<crate::tools::Workspace>,
            _: &'a str,
            _: Value,
        ) -> futures::future::BoxFuture<'a, Result<Value>> {
            Box::pin(async { anyhow::bail!("no business tools in mock") })
        }

        fn program_resource<'a>(
            &'a self,
            _: &'a agent_service::AgentServiceState,
            _: &'a str,
            path: &'a str,
        ) -> futures::future::BoxFuture<'a, Result<Vec<u8>>> {
            Box::pin(async move {
                self.0
                    .get(path)
                    .cloned()
                    .with_context(|| format!("unknown mock resource: {path}"))
            })
        }
    }

    #[tokio::test]
    async fn bundle_loader_verifies_sha256_and_rejects_tampered_bytes() {
        let root =
            std::env::temp_dir().join(format!("v2-bundle-hash-{}", agent_service::uuid_like()));
        std::fs::create_dir_all(&root).unwrap();
        let state = agent_service::tests::test_state(&root, "127.0.0.1:9".parse().unwrap());
        let conn = agent_service::open_db(&root).unwrap();
        conn.execute(
            "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('t1','','fake','running',0,0)",
            [],
        )
        .unwrap();
        let plugin = format!("bundle-test-{}", agent_service::uuid_like());
        conn.execute("INSERT INTO plugin_sessions VALUES ('t1',?1)", [&plugin])
            .unwrap();

        let source = "const answer = 21 * 2; return { answer };";
        let good_manifest = json!({
            "version": 1,
            "source": {
                "path": "skill:programs/main.js",
                "sha256": crate::media::visual_artifacts::hash(source.as_bytes()),
            },
            "modules": {}
        });
        let bad_manifest = json!({
            "version": 1,
            "source": {
                "path": "skill:programs/main.js",
                "sha256": "0".repeat(64),
            },
            "modules": {}
        });

        let resources = BTreeMap::from([
            (
                "skill:programs/good.bundle.json".to_owned(),
                serde_json::to_vec(&good_manifest).unwrap(),
            ),
            (
                "skill:programs/bad.bundle.json".to_owned(),
                serde_json::to_vec(&bad_manifest).unwrap(),
            ),
            (
                "skill:programs/main.js".to_owned(),
                source.as_bytes().to_vec(),
            ),
        ]);
        crate::server::plugin_io::register(&plugin, std::sync::Arc::new(MockResources(resources)));

        let cancel = CancellationToken::new();
        let session = Session {
            agent_id: None,
            task_node_id: None,
            plugin: Some(plugin),
            state: &state,
            task: "t1",
            model: "fake",
            turn: 1,
            cancel: &cancel,
            ban_execution: false,
            scope: "main".into(),
            parent: None,
            input_budget: 100_000,
        };

        let loaded = load(&session, "skill:programs/good.bundle.json")
            .await
            .unwrap();
        assert_eq!(loaded.source, source);
        assert_eq!(loaded.origin["resource"], "skill:programs/good.bundle.json");

        let err = load(&session, "skill:programs/bad.bundle.json")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("PLUGIN_PROGRAM_HASH_MISMATCH"));

        drop(conn);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn missing_fixed_program_aborts_before_any_model_request() {
        use axum::{Json, Router, routing::post};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move || {
                let seen = seen.clone();
                async move {
                    seen.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"choices": []}))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let root = std::env::temp_dir().join(format!(
            "v2-missing-fixed-program-{}",
            agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let state = agent_service::tests::test_state(&root, address);
        let conn = agent_service::open_db(&root).unwrap();
        conn.execute(
            "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('t-miss','confirmed','fake','running',0,0)",
            [],
        )
        .unwrap();
        let plugin = format!("missing-prog-{}", agent_service::uuid_like());
        conn.execute(
            "INSERT INTO plugin_sessions VALUES ('t-miss',?1)",
            [&plugin],
        )
        .unwrap();
        crate::server::plugin_io::register(&plugin, Arc::new(MockResources(BTreeMap::new())));

        let err = super::super::run_task_with_resource(
            state,
            "t-miss".into(),
            "fake".into(),
            "confirmed".into(),
            4,
            CancellationToken::new(),
            1,
            false,
            Some("skill:programs/missing.bundle.json".into()),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("unknown mock resource"));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "missing fixed program must never fall through to model-written orchestration"
        );
        let invalid: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM agent_task_events WHERE task_id='t-miss' AND kind='program/source_invalid'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(invalid, 1);

        server.abort();
        drop(conn);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn fixed_program_executes_before_model_delivery_turn() {
        use axum::{Json, Router, routing::post};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(body): Json<Value>| {
                let seen = seen.clone();
                async move {
                    seen.fetch_add(1, Ordering::SeqCst);
                    let dump = body.to_string();
                    assert!(
                        dump.contains("fixed-program-ran-ok"),
                        "model delivery turn must see the fixed program result, got: {dump}"
                    );
                    Json(json!({
                        "choices": [{
                            "finish_reason": "stop",
                            "message": { "role": "assistant", "content": "已完成交付。" }
                        }]
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let root =
            std::env::temp_dir().join(format!("v2-fixed-run-{}", agent_service::uuid_like()));
        std::fs::create_dir_all(&root).unwrap();
        let state = agent_service::tests::test_state(&root, address);
        let conn = agent_service::open_db(&root).unwrap();
        conn.execute(
            "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('t-ok','go','fake','running',0,0)",
            [],
        )
        .unwrap();
        let plugin = format!("fixed-run-{}", agent_service::uuid_like());
        conn.execute("INSERT INTO plugin_sessions VALUES ('t-ok',?1)", [&plugin])
            .unwrap();

        let source = r#"
const marker = "fixed-program-ran-ok";
console.log(JSON.stringify({ status: "running", marker }));
return { status: "succeeded", marker, delivery: { complete: true, instruction: "Report delivery." } };
"#;
        let manifest = json!({
            "version": 1,
            "source": {
                "path": "skill:programs/run.js",
                "sha256": crate::media::visual_artifacts::hash(source.as_bytes()),
            },
            "modules": {}
        });
        let resources = BTreeMap::from([
            (
                "skill:programs/run.bundle.json".to_owned(),
                serde_json::to_vec(&manifest).unwrap(),
            ),
            (
                "skill:programs/run.js".to_owned(),
                source.as_bytes().to_vec(),
            ),
        ]);
        crate::server::plugin_io::register(&plugin, Arc::new(MockResources(resources)));

        super::super::run_task_with_resource(
            state,
            "t-ok".into(),
            "fake".into(),
            "go".into(),
            4,
            CancellationToken::new(),
            1,
            false,
            Some("skill:programs/run.bundle.json".into()),
        )
        .await
        .unwrap();

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let start_seq: i64 = conn
            .query_row(
                "SELECT seq FROM agent_task_events WHERE task_id='t-ok' AND kind='program/start' ORDER BY seq LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let step1_seq: i64 = conn
            .query_row(
                "SELECT seq FROM agent_task_events WHERE task_id='t-ok' AND kind='step/start' ORDER BY seq LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            start_seq < step1_seq,
            "fixed program must run before step 1 model turn"
        );

        server.abort();
        drop(conn);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn fixed_program_virtual_with_empty_tools_runs_pure_json_without_tools() {
        use axum::{Json, Router, routing::post};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(body): Json<Value>| {
                let seen = seen.clone();
                async move {
                    let n = seen.fetch_add(1, Ordering::SeqCst) + 1;
                    if n == 1 {
                        // First call MUST be the tool-free `@virtual generateSVGContent` frame.
                        assert!(
                            body.get("tools").is_none(),
                            "tools: [] @virtual leaf must NOT expose any tools to the model: {body}"
                        );
                        Json(json!({
                            "choices": [{
                                "finish_reason": "stop",
                                "message": {
                                    "role": "assistant",
                                    "content": "{\"page\":4,\"svg\":\"<svg viewBox=\\\"0 0 1280 720\\\"></svg>\",\"speaker_notes\":\"第4页演讲稿\"}"
                                }
                            }]
                        }))
                    } else {
                        // Second call is the outer delivery summary turn seeing the returned outcome.
                        let dump = body.to_string();
                        assert!(
                            dump.contains("composed_page_4"),
                            "outer delivery turn must see fixed program's returned result: {dump}"
                        );
                        Json(json!({
                            "choices": [{
                                "finish_reason": "stop",
                                "message": { "role": "assistant", "content": "第4页已生成并保存。" }
                            }]
                        }))
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let root = std::env::temp_dir().join(format!(
            "v2-fixed-virtual-json-{}",
            agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let state = agent_service::tests::test_state(&root, address);
        let conn = agent_service::open_db(&root).unwrap();
        conn.execute(
            "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('t-virt','generate','fake','running',0,0)",
            [],
        )
        .unwrap();
        let plugin = format!("fixed-virt-{}", agent_service::uuid_like());
        conn.execute(
            "INSERT INTO plugin_sessions VALUES ('t-virt',?1)",
            [&plugin],
        )
        .unwrap();

        let source = r#"
/** @virtual */
async function generateSVGContent(request, context) {
    // Return { page, svg, speaker_notes } JSON only, without calling any tools.
}
const hostCtx = require("host").context();
const subContext = { ...hostCtx, tools: [] };
const pageData = await generateSVGContent({ page: 4 }, subContext);
if (pageData.page !== 4 || !pageData.svg.includes("<svg")) {
    throw new Error("unexpected virtual return: " + JSON.stringify(pageData));
}
return { status: "succeeded", composed: "composed_page_" + pageData.page, notes: pageData.speaker_notes };
"#;
        let manifest = json!({
            "version": 1,
            "source": {
                "path": "skill:programs/svg-mini.js",
                "sha256": crate::media::visual_artifacts::hash(source.as_bytes()),
            },
            "modules": {}
        });
        let resources = BTreeMap::from([
            (
                "skill:programs/svg-mini.bundle.json".to_owned(),
                serde_json::to_vec(&manifest).unwrap(),
            ),
            (
                "skill:programs/svg-mini.js".to_owned(),
                source.as_bytes().to_vec(),
            ),
        ]);
        crate::server::plugin_io::register(&plugin, Arc::new(MockResources(resources)));

        super::super::run_task_with_resource(
            state,
            "t-virt".into(),
            "fake".into(),
            "generate".into(),
            4,
            CancellationToken::new(),
            1,
            false,
            Some("skill:programs/svg-mini.bundle.json".into()),
        )
        .await
        .unwrap();

        assert_eq!(calls.load(Ordering::SeqCst), 2);
        server.abort();
        drop(conn);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    #[ignore = "set PPT_PROGRAM_SKILL_ROOT; offline validation of actual ppt-master bundles"]
    async fn actual_ppt_bundles_load_verify_and_compile_in_v2_vm() {
        let skill = std::path::PathBuf::from(std::env::var("PPT_PROGRAM_SKILL_ROOT").unwrap());
        let mut libs: Libraries = BTreeMap::new();
        libs.insert(
            "ppt".to_owned(),
            BTreeMap::from([
                ("get_plan".to_owned(), "ppt__get_plan".to_owned()),
                ("compose_svg".to_owned(), "ppt__compose_svg".to_owned()),
                ("export_pptx".to_owned(), "ppt__export_pptx".to_owned()),
                (
                    "manage_design_pages".to_owned(),
                    "ppt__manage_design_pages".to_owned(),
                ),
            ]),
        );
        libs.insert(
            "vision".to_owned(),
            BTreeMap::from([
                ("analyze_images".to_owned(), "analyze_images".to_owned()),
                ("view_image".to_owned(), "view_image".to_owned()),
            ]),
        );
        libs.insert("host".to_owned(), BTreeMap::new());

        for name in [
            "svg-generate.bundle.json",
            "layout-fill.bundle.json",
            "visual-check.bundle.json",
        ] {
            let root = std::env::temp_dir().join(format!(
                "v2-ppt-bundle-{}",
                agent_service::uuid_like()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let state = agent_service::tests::test_state(&root, "127.0.0.1:9".parse().unwrap());
            let conn = agent_service::open_db(&root).unwrap();
            conn.execute(
                "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('t-ppt','','fake','running',0,0)",
                [],
            )
            .unwrap();
            let plugin = format!("ppt-bundle-{}", agent_service::uuid_like());
            conn.execute(
                "INSERT INTO plugin_sessions VALUES ('t-ppt',?1)",
                [&plugin],
            )
            .unwrap();

            let path = format!("skill:programs/{name}");
            let raw = std::fs::read(skill.join("programs").join(name)).unwrap();
            let manifest: Value = serde_json::from_slice(&raw).unwrap();
            let mut resources = BTreeMap::from([(path.clone(), raw)]);
            for item in std::iter::once(&manifest["source"]).chain(
                manifest["modules"]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.values()),
            ) {
                let p = item["path"].as_str().unwrap();
                let rel = p.strip_prefix("skill:").unwrap();
                resources.insert(p.to_owned(), std::fs::read(skill.join(rel)).unwrap());
            }
            crate::server::plugin_io::register(
                &plugin,
                std::sync::Arc::new(MockResources(resources)),
            );

            let cancel = CancellationToken::new();
            let session = Session {
                agent_id: None,
                task_node_id: None,
                plugin: Some(plugin),
                state: &state,
                task: "t-ppt",
                model: "fake",
                turn: 1,
                cancel: &cancel,
                ban_execution: false,
                scope: "main".into(),
                parent: None,
                input_budget: 100_000,
            };

            let loaded = load(&session, &path)
                .await
                .unwrap_or_else(|e| panic!("{name} load failed: {e:#}"));
            let mut runtime = Runtime::new_repl(libs.clone()).unwrap();
            runtime.install_static_libraries(&libs).unwrap();
            runtime
                .prepare_segment(&loaded.source, libs.clone(), false)
                .unwrap_or_else(|e| panic!("{name} compile failed in v2 VM: {e:#}"));

            if name != "visual-check.bundle.json" {
                let gen_svg = runtime
                    .program
                    .functions
                    .get("generateSVGContent")
                    .or_else(|| runtime.program.functions.get("generatePageContent"))
                    .unwrap_or_else(|| panic!("{name}: missing expected @virtual function"));
                assert!(
                    !gen_svg.description.trim().is_empty(),
                    "{name}: @virtual contract comments were not extracted"
                );
            }

            drop(conn);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[tokio::test]
    async fn fixed_program_delivery_on_anthropic_thinking_route_has_no_unthought_tool_use() {
        use axum::{Json, Router, response::IntoResponse, routing::post};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let app = Router::new().route(
            "/anthropic/v1/messages",
            post(move |Json(body): Json<Value>| {
                let seen = seen.clone();
                async move {
                    seen.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(body["thinking"]["type"], json!("enabled"));
                    let msgs = body["messages"].as_array().unwrap();
                    assert_eq!(msgs.len(), 1);
                    assert_eq!(msgs[0]["role"], json!("user"));
                    let text = msgs[0]["content"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    assert!(text.contains("fixed-anthropic-ok"), "got: {text}");
                    let events = [
                        json!({"type":"message_start","message":{"id":"msg_1","usage":{"input_tokens":10}}}),
                        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Delivered via Anthropic."}}),
                        json!({"type":"content_block_stop","index":0}),
                        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}),
                        json!({"type":"message_stop"}),
                    ];
                    let sse: String = events
                        .iter()
                        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
                        .collect();
                    ([("content-type", "text/event-stream")], sse).into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let root =
            std::env::temp_dir().join(format!("v2-fixed-anth-{}", agent_service::uuid_like()));
        std::fs::create_dir_all(&root).unwrap();
        let mut state = agent_service::tests::test_state(&root, address);
        state.provider_name = "deepseek".into();
        state.provider_url = format!("http://{address}/anthropic");
        state.reasoning_effort = Some("high".into());
        state.provider_routes.insert(
            "deepseek".into(),
            agent_service::AgentProviderRoute {
                responses: false,
                messages: true,
                gemini: false,
                messages_capabilities: Default::default(),
                url: state.provider_url.clone(),
                api_key: "k".into(),
                models: [("deepseek-flash".into(), "deepseek-flash".into())]
                    .into_iter()
                    .collect(),
                max_output_tokens: Default::default(),
                context_windows: Default::default(),
                long_context_thresholds: Default::default(),
                model_costs: Default::default(),
            },
        );
        let conn = agent_service::open_db(&root).unwrap();
        conn.execute(
            "INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('t-anth','go','deepseek-flash','running',0,0)",
            [],
        )
        .unwrap();
        let plugin = format!("fixed-anth-{}", agent_service::uuid_like());
        conn.execute("INSERT INTO plugin_sessions VALUES ('t-anth',?1)", [&plugin])
            .unwrap();

        let source = r#"
return { status: "succeeded", marker: "fixed-anthropic-ok" };
"#;
        let manifest = json!({
            "version": 1,
            "source": {
                "path": "skill:programs/run.js",
                "sha256": crate::media::visual_artifacts::hash(source.as_bytes()),
            },
            "modules": {}
        });
        let resources = BTreeMap::from([
            (
                "skill:programs/run.bundle.json".to_owned(),
                serde_json::to_vec(&manifest).unwrap(),
            ),
            (
                "skill:programs/run.js".to_owned(),
                source.as_bytes().to_vec(),
            ),
        ]);
        crate::server::plugin_io::register(&plugin, Arc::new(MockResources(resources)));

        super::super::run_task_with_resource(
            state,
            "t-anth".into(),
            "deepseek-flash".into(),
            "go".into(),
            4,
            CancellationToken::new(),
            1,
            false,
            Some("skill:programs/run.bundle.json".into()),
        )
        .await
        .unwrap();

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        server.abort();
        drop(conn);
        let _ = std::fs::remove_dir_all(root);
    }
}
