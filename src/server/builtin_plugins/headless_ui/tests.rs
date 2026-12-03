use super::*;
use crate::tools::Workspace;
use serde_json::json;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "quickagent-headless-ui-{prefix}-{}",
            crate::server::agent_service::uuid_like()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn package_loads_all_tools_and_permissions() {
    let pkg = package().expect("headless-ui builtin package loads");
    assert_eq!(pkg.manifest.id, "headless-ui");
    assert_eq!(pkg.manifest.library.as_deref(), Some("headless_ui"));
    assert_eq!(pkg.manifest.tools.len(), 8);
    for tool_name in &pkg.manifest.tools {
        assert!(is_tool(tool_name), "is_tool rejected {tool_name}");
        assert!(permission(tool_name).is_some(), "missing permission for {tool_name}");
    }
}

#[test]
fn security_validators_block_unsafe_inputs() {
    assert!(sanitize_session_id(None).unwrap() == "default");
    assert!(sanitize_session_id(Some("dark_1.25")).is_ok());
    assert!(sanitize_session_id(Some("../escape")).is_err());
    assert!(sanitize_session_id(Some("bad id")).is_err());

    assert!(validate_flag("--headless-repl", "repl_flag").is_ok());
    assert!(validate_flag("not-a-flag", "repl_flag").is_err());
    assert!(validate_flag("--bad flag", "repl_flag").is_err());

    assert!(validate_loopback_url("http://127.0.0.1:8787").is_ok());
    assert!(validate_loopback_url("http://localhost:9001").is_ok());
    assert!(validate_loopback_url("http://[::1]:8787").is_ok());
    assert!(validate_loopback_url("https://127.0.0.1:8787").is_err());
    assert!(validate_loopback_url("http://127.0.0.1").is_err());
    assert!(validate_loopback_url("http://example.com:8080").is_err());
    assert!(validate_loopback_url("http://user:pass@127.0.0.1:8080").is_err());
}

#[test]
fn binary_resolution_enforces_workspace_boundary_and_project_config() {
    let temp = TempDir::new("resolve");
    let bin_dir = temp.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let bin_file = bin_dir.join("mock-app");
    std::fs::write(&bin_file, b"stub").unwrap();

    // Explicit relative path succeeds and normalizes to POSIX '/'
    let (canon, rel) = resolve_binary_path(temp.path(), Some("bin/mock-app"), None).unwrap();
    assert!(canon.is_file());
    assert_eq!(rel, "bin/mock-app");

    // Traversal outside workspace must fail
    assert!(resolve_binary_path(temp.path(), Some("../outside"), None).is_err());

    // Project config fallback works when explicit binary is omitted
    let cfg_dir = temp.path().join(".quickagent");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("headless-ui.json"),
        r#"{ "binary": "bin/mock-app", "scale": 1.25 }"#,
    )
    .unwrap();
    let cfg = load_project_config(temp.path()).unwrap().unwrap();
    let (_, rel_from_cfg) = resolve_binary_path(temp.path(), None, Some(&cfg)).unwrap();
    assert_eq!(rel_from_cfg, "bin/mock-app");

    // Relative POSIX path handles Windows-style backslash separators cleanly
    let fake_nested = temp.path().join("a").join("b");
    let rel_posix = relative_posix(temp.path(), &fake_nested);
    assert!(!rel_posix.contains('\\'));
}

#[cfg(unix)]
#[tokio::test]
async fn end_to_end_repl_open_act_screenshot_dump_tree_presets_and_close() {
    use std::os::unix::fs::PermissionsExt;

    // Require python3 for deterministic JSONL + PNG writing in test subprocess
    let has_python3 = std::process::Command::new("python3")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !has_python3 {
        return;
    }

    let temp = TempDir::new("e2e");
    let script_path = temp.path().join("mock_ui.py");
    let script = r#"#!/usr/bin/env python3
import base64, json, sys

PNG_1X1 = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
)

if "--list-presets" in sys.argv:
    print(json.dumps(["hero", "dark", "right_preview_tabs"]))
    sys.exit(0)

# Emit a noisy non-JSON graphics driver line before ready handshake
print("MESA-INTEL: simulated driver notice", flush=True)
print(json.dumps({"ready": True, "backend": "mock", "size": [1280, 720], "scale": 1.25}), flush=True)

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    op = req.get("op")
    if op == "quit":
        print(json.dumps({"ok": True, "op": "quit"}), flush=True)
        break
    elif op == "dump_tree":
        nodes = [
            {"kind": "text", "text": f"Item {i}", "x": 10.0, "y": float(i * 20), "width": 80.0, "height": 18.0, "cx": 50.0, "cy": float(i * 20 + 9)}
            for i in range(5)
        ]
        print(json.dumps({"ok": True, "result": {"count": len(nodes), "nodes": nodes}}), flush=True)
    elif op == "find_text":
        print(json.dumps({"ok": True, "result": {"matches": [{"kind": "text", "text": req["text"], "cx": 42.0, "cy": 24.0}]}}), flush=True)
    elif op == "screenshot":
        out = req["out"]
        with open(out, "wb") as f:
            f.write(PNG_1X1)
        print(json.dumps({"ok": True, "result": {"out": out, "width": 1, "height": 1}}), flush=True)
    else:
        print(json.dumps({"ok": True, "result": {"echo_op": op}}), flush=True)
"#;
    std::fs::write(&script_path, script).unwrap();
    let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).unwrap();

    // Configure via .quickagent/headless-ui.json so callers can omit `binary`
    std::fs::create_dir_all(temp.path().join(".quickagent")).unwrap();
    std::fs::write(
        temp.path().join(".quickagent/headless-ui.json"),
        r#"{ "binary": "mock_ui.py", "scale": 1.25 }"#,
    )
    .unwrap();

    let ws = Workspace::new(temp.path().to_path_buf()).unwrap();

    // 1. Presets query
    let presets = execute(&ws, "headless_ui__presets", json!({})).await.unwrap();
    assert_eq!(presets["ok"], true);
    assert_eq!(presets["count"], 3);

    // 2. Open session (verifies noisy stdout skipped & handshake captured)
    let opened = execute(&ws, "headless_ui__open", json!({ "session_id": "test1" }))
        .await
        .unwrap();
    assert_eq!(opened["ok"], true);
    assert_eq!(opened["reused"], false);
    assert_eq!(opened["ready"]["backend"], "mock");

    // 3. Reuse same session without restarting
    let reused = execute(&ws, "headless_ui__open", json!({ "session_id": "test1" }))
        .await
        .unwrap();
    assert_eq!(reused["reused"], true);

    // 4. dump_tree respects max_nodes truncation
    let tree = execute(
        &ws,
        "headless_ui__dump_tree",
        json!({ "session_id": "test1", "max_nodes": 2 }),
    )
    .await
    .unwrap();
    assert_eq!(tree["ok"], true);
    assert_eq!(tree["result"]["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(tree["result"]["total_nodes"], 5);
    assert_eq!(tree["result"]["truncated"], true);

    // 5. find_text
    let found = execute(
        &ws,
        "headless_ui__find_text",
        json!({ "session_id": "test1", "text": "设置" }),
    )
    .await
    .unwrap();
    assert_eq!(found["ok"], true);
    assert_eq!(found["result"]["matches"][0]["cx"], 42.0);

    // 6. Batch act including auto-path screenshot
    let batch = execute(
        &ws,
        "headless_ui__act",
        json!({
            "session_id": "test1",
            "actions": [
                { "op": "click_text", "text": "设置" },
                { "op": "screenshot" }
            ]
        }),
    )
    .await
    .unwrap();
    assert_eq!(batch["ok"], true);
    assert_eq!(batch["completed"], 2);
    let rel_shot = batch["results"][1]["path"].as_str().unwrap();
    assert!(rel_shot.starts_with(".codex-workspace-mcp/headless-ui/"));
    assert!(temp.path().join(rel_shot).is_file());

    // 7. Scoped screenshot registers a real visual_artifact in the host state_root
    // (NOT the project workspace root) so `vision.analyze_images` finds it immediately
    // even when desktop state_root != project tool_workspace.
    let state_dir = tempfile::tempdir().unwrap();
    let visual = VisualContext {
        identity: json!({"task_id": "headless-test-task", "runtime": "single_agent", "request_id": 1}),
        source_tool_call_id: "call-shot-1".into(),
        ..Default::default()
    };
    let cancel = CancellationToken::new();
    let scoped_shot = scoped(state_dir.path().to_path_buf(), visual, cancel, async {
        let _ = execute(&ws, "headless_ui__open", json!({ "session_id": "vis" })).await?;
        let shot = execute(&ws, "headless_ui__screenshot", json!({ "session_id": "vis" })).await?;
        let _ = execute(&ws, "headless_ui__close", json!({ "session_id": "vis" })).await?;
        Ok(shot)
    })
    .await
    .unwrap();
    assert_eq!(scoped_shot["ok"], true);
    let artifact_id = scoped_shot["artifact_id"].as_str().expect("artifact_id registered");
    assert!(!artifact_id.is_empty());
    assert_eq!(scoped_shot["width"], 1);
    assert_eq!(scoped_shot["height"], 1);
    let (meta, bytes) =
        crate::media::visual_artifacts::read(state_dir.path(), "headless-test-task", artifact_id)
            .expect("artifact must be readable from host state_root");
    assert_eq!(meta["source"], "headless_ui.screenshot");
    assert!(!bytes.is_empty());
    assert!(
        crate::media::visual_artifacts::metadata(ws.root(), "headless-test-task", artifact_id)
            .is_err(),
        "artifact must not be written into the project workspace DB when state_root differs"
    );

    // 8. Sessions list shows active session
    let list = execute(&ws, "headless_ui__sessions", json!({})).await.unwrap();
    assert_eq!(list["count"], 1);
    assert_eq!(list["sessions"][0]["alive"], true);

    // 9. Close cleanly
    let closed = execute(&ws, "headless_ui__close", json!({ "session_id": "test1" }))
        .await
        .unwrap();
    assert_eq!(closed["closed"], true);
    let after = execute(&ws, "headless_ui__sessions", json!({})).await.unwrap();
    assert_eq!(after["count"], 0);
}
