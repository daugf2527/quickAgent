use super::*;
use futures::StreamExt;
use serde_json::json;
use std::time::Duration;

#[tokio::test]
async fn direct_operations_and_broadcast_work_without_binding_http() {
    let dir = tempfile::tempdir().unwrap();
    let mut options = EmbeddedKernelOptions::new(dir.path().to_path_buf());
    options.restore_external_plugins = false;
    options.config_path = Some(dir.path().join("config/providers.yml"));
    let kernel = EmbeddedKernel::start(options).await.unwrap();
    assert!(!kernel.0.loopback.initialized());
    assert_eq!(kernel.get_server_info().await["ready"], false);
    assert!(kernel.get_settings().await.unwrap().is_object());

    let root = kernel.0.services.agent.workspace.root();
    let conn = agent_service::open_db(root).unwrap();
    conn.execute("UPDATE agent_projects SET title='sample project'", []).unwrap();
    conn.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES ('task','sample chat','','running',1,1)", []).unwrap();
    drop(conn);
    let (projects, tasks) = tokio::join!(kernel.list_projects(), kernel.list_tasks(20));
    assert_eq!(projects.unwrap()[0]["title"], "sample project");
    assert_eq!(tasks.unwrap()[0]["task_id"], "task");
    let mut events = kernel.subscribe_task_events("task", -1);
    let message = agent_service::emit(root, "task", "turn/start", json!({"turn": 1}),);
    let next = tokio::time::timeout(Duration::from_secs(1), events.next());
    let (write, received) = tokio::join!(message, next);
    write.unwrap();
    let event = received.unwrap().unwrap();
    assert_eq!(event.kind, "turn/start");
    let page = kernel.get_task_events("task", None).await.unwrap();
    assert_eq!(page.high_water, Some(event.seq));
    assert_eq!(page.events[0].kind, event.kind);
    assert!(kernel.get_task_events("task", Some(event.seq)).await.unwrap().events.is_empty());
    assert!(kernel.send_message("task", json!({"prompt":"hi"})).await.is_err());
    kernel.cancel_task("task").await.unwrap();
    kernel.cancel_task("task").await.unwrap();
    assert_eq!(kernel.list_tasks(20).await.unwrap()[0]["status"], "cancelled");
    assert!(!kernel.0.loopback.initialized());
}

#[tokio::test]
async fn orphan_recovery_does_not_compact_terminal_history_before_start_returns() {
    let dir = tempfile::tempdir().unwrap();
    let conn = agent_service::open_db(dir.path()).unwrap();
    for (task, status) in [("orphan", "running"), ("terminal", "completed")] {
        conn.execute("INSERT INTO agent_tasks(id,prompt,model,status,created_at,updated_at) VALUES (?1,'chat','',?2,1,1)", [task, status]).unwrap();
    }
    conn.execute("INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data) VALUES ('terminal',0,1,'assistant/delta','{}')", []).unwrap();
    drop(conn);
    let lock = agent_service::acquire_service_lock_and_recover(dir.path()).await.unwrap();
    assert!(lock.is_some());
    let conn = agent_service::open_db(dir.path()).unwrap();
    let status: String = conn.query_row("SELECT status FROM agent_tasks WHERE id='orphan'", [], |r| r.get(0)).unwrap();
    assert_eq!(status, "interrupted");
    let remaining: i64 = conn.query_row("SELECT COUNT(*) FROM agent_task_events WHERE task_id='terminal'", [], |r| r.get(0)).unwrap();
    assert_eq!(remaining, 1);
}
