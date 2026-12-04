use codex_workspace_mcp::EmbeddedKernelOptions;
use quickagent_bridge::Bridge;
use reqwest::Method;
use serde_json::{Value, json};

#[tokio::test]
async fn embedded_and_remote_share_state_even_without_a_provider() {
    let dir = tempfile::tempdir().unwrap();
    let mut options = EmbeddedKernelOptions::new(dir.path().to_path_buf());
    options.restore_external_plugins = false;
    options.config_path = Some(dir.path().join("config/providers.yml"));
    let embedded = Bridge::embedded(options).await.unwrap();
    let project = dir.path().join("a-project");
    std::fs::create_dir(&project).unwrap();
    let url = embedded.base_url.clone();
    tokio::task::spawn_blocking(move || {
        let remote = Bridge::remote_http(&url).unwrap();
        assert_eq!(remote.get_server_info().unwrap(), embedded.get_server_info().unwrap());
        let _: Value = remote.send_json(Method::POST, "/agent/workspaces", &json!({
            "path": project, "title": "temporary project",
        }), false).unwrap();
        assert_eq!(remote.list_projects().unwrap(), embedded.list_projects().unwrap());
        assert!(embedded.list_projects().unwrap().iter().any(|row| row["title"] == "temporary project"));
        assert_eq!(remote.list_tasks(10).unwrap(), embedded.list_tasks(10).unwrap());
        assert!(embedded.get_settings().unwrap().is_object());
        assert!(embedded.get_task_events("missing", None).unwrap().events.is_empty());
        assert!(remote.get_task_events("missing", None).unwrap().events.is_empty());
        assert!(embedded.send_message("missing", json!({"prompt": "hi"})).is_err());
        assert!(remote.send_message("missing", json!({"prompt": "hi"})).is_err());
        assert!(embedded.cancel_task("missing").is_ok());
        assert!(remote.cancel_task("missing").is_ok());
    }).await.unwrap();
}
