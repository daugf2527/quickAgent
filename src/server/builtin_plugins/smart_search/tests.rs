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
    let found_bin = find_bundled_engine_bin(&cfg).expect("finds configured engine bin");
    assert!(!found_bin.to_string_lossy().starts_with(r"\\?\"));
    let found_seed = find_seed_brain_dir(&cfg, &found_bin).expect("finds sibling brain seed dir");
    assert_eq!(found_seed.file_name().and_then(|s| s.to_str()), Some("brain"));

    let user_brain = default_user_brain_dir();
    assert!(!user_brain.to_string_lossy().starts_with(r"\\?\"));
    assert!(user_brain.to_string_lossy().contains("smart_search_brain"));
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
