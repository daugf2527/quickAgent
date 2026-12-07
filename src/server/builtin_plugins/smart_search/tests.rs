use super::*;
use serde_json::json;

#[test]
fn smart_search_package_registers_all_five_tools_in_read_only_mode() {
    let pkg = package().expect("smart_search builtin package loads");
    assert_eq!(pkg.manifest.id, "smart-search");
    assert_eq!(pkg.manifest.library.as_deref(), Some("smart_search"));
    assert_eq!(pkg.manifest.tools.len(), 6);
    assert!(pkg.manifest.tools.iter().any(|t| t == "smart_search__locate"));
    assert!(pkg.manifest.tools.iter().any(|t| t == "smart_search__feedback"));
    assert!(pkg.manifest.tools.iter().any(|t| t == "smart_search__learn"));
    assert!(pkg.manifest.tools.iter().any(|t| t == "smart_search__train_from_blueprint"));
    assert!(pkg.manifest.tools.iter().any(|t| t == "smart_search__index"));
    assert!(pkg.manifest.tools.iter().any(|t| t == "smart_search__status"));
}

#[test]
fn path_normalization_strips_windows_verbatim_and_backslashes() {
    assert_eq!(
        normalize_rel_posix(r".\desktop-iced\src\views\chat\composer_popups.rs"),
        "desktop-iced/src/views/chat/composer_popups.rs"
    );
    let stripped = crate::tools::file_edit::strip_verbatim_prefix(Path::new(r"\\?\D:\enterpriseProject\codex-workspace-mcp"));
    assert!(!stripped.to_string_lossy().starts_with(r"\\?\"));
}

#[test]
fn endpoint_routing_maps_all_methods_cleanly() {
    assert_eq!(endpoint_for_method("http://127.0.0.1:8765/", "locate").unwrap(), "http://127.0.0.1:8765/api/code_blueprint");
    assert_eq!(endpoint_for_method("http://127.0.0.1:8765", "feedback").unwrap(), "http://127.0.0.1:8765/api/code_feedback");
    assert_eq!(endpoint_for_method("http://127.0.0.1:8765", "learn").unwrap(), "http://127.0.0.1:8765/api/smart_search/learn");
    assert_eq!(endpoint_for_method("http://127.0.0.1:8765", "train_from_blueprint").unwrap(), "http://127.0.0.1:8765/api/smart_search/train_from_blueprint");
    assert_eq!(endpoint_for_method("http://127.0.0.1:8765", "index").unwrap(), "http://127.0.0.1:8765/api/code_index_repo");
    assert_eq!(endpoint_for_method("http://127.0.0.1:8765", "status").unwrap(), "http://127.0.0.1:8765/api/smart_search/status");
    assert!(endpoint_for_method("http://127.0.0.1:8765", "bad_method").is_err());
}

#[test]
fn bundled_engine_and_seed_discovery_works_cross_platform() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin_dir = tmp.path().join("engines").join("smart_search").join("bin");
    let brain_dir = tmp.path().join("engines").join("smart_search").join("brain");
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::create_dir_all(&brain_dir).unwrap();
    let fake_bin = bin_dir.join(engine_binary_name());
    std::fs::write(&fake_bin, b"stub").unwrap();

    let cfg = SmartSearchConfig {
        engine_bin: Some(fake_bin.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let found_bin = find_bundled_engine_bin(&cfg, tmp.path()).expect("finds configured engine bin");
    assert!(!found_bin.to_string_lossy().starts_with(r"\\?\"));
    let found_seed = find_seed_brain_dir(&cfg, tmp.path(), &found_bin).expect("finds sibling brain seed dir");
    assert_eq!(found_seed.file_name().and_then(|s| s.to_str()), Some("brain"));

    let user_brain = default_user_brain_dir();
    assert!(!user_brain.to_string_lossy().starts_with(r"\\?\"));
    assert!(user_brain.to_string_lossy().contains("smart_search_brain"));
}

#[test]
fn dev_repo_and_venv_python_discovery_works_cross_platform() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workspace_dir = tmp.path().join("codex-workspace-mcp");
    let sibling_repo = tmp.path().join("hermitCrab");
    let examples_dir = sibling_repo.join("examples");
    #[cfg(windows)]
    let venv_python = sibling_repo.join(".venv").join("Scripts").join("python.exe");
    #[cfg(not(windows))]
    let venv_python = sibling_repo.join(".venv").join("bin").join("python3");

    std::fs::create_dir_all(&workspace_dir).unwrap();
    std::fs::create_dir_all(&examples_dir).unwrap();
    std::fs::create_dir_all(venv_python.parent().unwrap()).unwrap();

    let standalone = examples_dir.join(STANDALONE_ENTRY_SCRIPT);
    let legacy = examples_dir.join(LEGACY_CLI_SCRIPT);
    std::fs::write(&legacy, b"# legacy").unwrap();
    std::fs::write(&standalone, b"# standalone").unwrap();
    std::fs::write(&venv_python, b"stub").unwrap();

    let cfg = SmartSearchConfig::default();
    let script = find_dev_engine_script(&cfg, &workspace_dir).expect("discovers sibling hermitCrab engine");
    assert_eq!(script, crate::tools::file_edit::strip_verbatim_prefix(&standalone));
    assert!(is_standalone_engine_script(&script));

    let py = resolve_python_for_script(&cfg, &workspace_dir, &script);
    assert_eq!(py, crate::tools::file_edit::strip_verbatim_prefix(&venv_python));

    // Explicit relative cli_script and repo_dir resolve cleanly against workspace_root.
    let rel_cfg = SmartSearchConfig {
        cli_script: Some("../hermitCrab/examples/code_blueprint_cli.py".to_owned()),
        python: Some("python3".to_owned()),
        ..Default::default()
    };
    let rel_script = find_dev_engine_script(&rel_cfg, &workspace_dir).expect("resolves relative cli_script");
    assert!(!is_standalone_engine_script(&rel_script));
    assert_eq!(resolve_python_for_script(&rel_cfg, &workspace_dir, &rel_script), PathBuf::from("python3"));
}

#[test]
fn loopback_endpoint_detection_handles_v4_v6_and_remote_hosts() {
    assert!(is_loopback_endpoint("http://127.0.0.1:8765"));
    assert!(is_loopback_endpoint("http://LOCALHOST:18765/"));
    assert!(is_loopback_endpoint("http://[::1]:8765"));
    assert!(!is_loopback_endpoint("http://10.0.0.8:8765"));
    assert!(!is_loopback_endpoint("https://search.example.com"));
}

#[tokio::test]
async fn smart_search_plugin_mounts_cleanly_into_tool_catalog() {
    use crate::server::plugin_runtime::{Plugin, PluginContext, PluginRuntime, ROOT};
    struct Services(Arc<crate::server::builtin_plugins::ToolCatalog>);
    impl Plugin for Services {
        fn id(&self) -> &str { "smart-search-test-services" }
        fn start(&self, ctx: &PluginContext<'_>) -> Result<()> {
            ctx.provide("tools", self.0.clone())?;
            ctx.provide("skill-packages", self.0.packages.clone())
        }
    }
    let runtime = PluginRuntime::new();
    let catalog = Arc::new(crate::server::builtin_plugins::ToolCatalog::default());
    let parent = runtime.mount(ROOT, Services(catalog.clone())).unwrap();
    runtime
        .mount(parent, crate::server::skill_packages::PackagePlugin(package().unwrap()))
        .unwrap();
    let definitions = catalog.packages.tools(&catalog.packages.enabled());
    let libraries = crate::runtime::agent_program::libraries::catalog(&definitions, &catalog.packages.catalog());
    assert_eq!(libraries["smart_search"]["locate"], "smart_search__locate");
    assert_eq!(libraries["smart_search"]["feedback"], "smart_search__feedback");
    assert_eq!(libraries["smart_search"]["learn"], "smart_search__learn");
    assert_eq!(libraries["smart_search"]["train_from_blueprint"], "smart_search__train_from_blueprint");
    assert_eq!(libraries["smart_search"].len(), 6);
    assert!(catalog.packages.allows(
        "smart_search__locate",
        crate::server::agent_service::PermissionMode::ReadOnly,
        false
    ));
    assert!(catalog.packages.allows(
        "smart_search__feedback",
        crate::server::agent_service::PermissionMode::ReadOnly,
        false
    ));
    let _ = json!({"ok": true});
}

#[tokio::test]
#[ignore = "requires local sibling hermitCrab/bert-simple checkout with numpy & jieba"]
async fn live_end_to_end_managed_python_daemon_status_index_and_locate() {
    let ws_root = crate::resources::root();
    let cfg_dir = tempfile::tempdir().expect("temp brain dir");
    let cfg = SmartSearchConfig {
        brain_dir: Some(cfg_dir.path().to_string_lossy().into_owned()),
        ..Default::default()
    };

    let (status_res, transport_1) = dispatch_to_engine(
        &cfg,
        &ws_root,
        "status",
        &json!({ "workspace_root": crate::tools::file_edit::display_path(&ws_root) }),
    )
    .await
    .expect("smart_search status succeeds");
    assert_eq!(transport_1, "python-daemon");
    assert_eq!(status_res["engine"], "smart-search-standalone");

    // Index a small real Rust subtree (src/server/builtin_plugins/smart_search) to keep the live test fast.
    let sub_root = ws_root.join("src/server/builtin_plugins/smart_search");
    let sub_display = crate::tools::file_edit::display_path(&sub_root);
    let (index_res, transport_2) = dispatch_to_engine(
        &cfg,
        &ws_root,
        "index",
        &json!({ "workspace_root": sub_display, "repo_id": "smart-search-selfcheck" }),
    )
    .await
    .expect("smart_search index succeeds");
    assert_eq!(transport_2, "python-daemon");
    assert_eq!(index_res["ok"], true);
    assert!(index_res["total_chunks"].as_u64().unwrap_or(0) > 0);

    let (locate_res, transport_3) = dispatch_to_engine(
        &cfg,
        &ws_root,
        "locate",
        &json!({
            "query": "ensure_managed_daemon python fallback loopback",
            "workspace_root": sub_display,
            "repo_id": "smart-search-selfcheck",
            "top_k": 3
        }),
    )
    .await
    .expect("smart_search locate succeeds");
    assert_eq!(transport_3, "python-daemon");
    assert_eq!(locate_res["ok"], true);
    let results = locate_res["results"].as_array().expect("results array");
    assert!(!results.is_empty(), "locate should return at least one result: {locate_res}");
    assert!(
        results.iter().any(|item| item["file_path"].as_str() == Some("mod.rs")),
        "expected mod.rs in top results: {locate_res}"
    );

    let (fb_res, transport_4) = dispatch_to_engine(
        &cfg,
        &ws_root,
        "feedback",
        &json!({
            "query": "ensure_managed_daemon python fallback loopback",
            "workspace_root": sub_display,
            "repo_id": "smart-search-selfcheck",
            "hit_file": "mod.rs",
            "hit_symbol": "ensure_managed_daemon",
            "lesson": "managed python daemon spawns smart_search_engine_entry.py"
        }),
    )
    .await
    .expect("smart_search feedback succeeds");
    assert_eq!(transport_4, "python-daemon");
    assert_eq!(fb_res["ok"], true);

    shutdown_managed_daemon();
}
