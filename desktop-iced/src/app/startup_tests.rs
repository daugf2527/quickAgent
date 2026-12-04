use super::*;

#[tokio::test]
async fn startup_project_and_task_reads_run_concurrently() {
    use std::sync::mpsc;
    let (projects_started, p) = mpsc::channel();
    let (tasks_started, t) = mpsc::channel();
    let (projects, tasks) = load_sidebar(
        move || {
            projects_started.send(())?;
            t.recv_timeout(Duration::from_secs(2))?;
            Ok(vec![ProjectItem { path: "repo".into(), title: "Project".into() }])
        },
        move || {
            tasks_started.send(())?;
            p.recv_timeout(Duration::from_secs(2))?;
            Ok(vec![TaskItem { task_id: "task".into(), ..TaskItem::default() }])
        },
    ).await.unwrap();
    assert_eq!(projects[0].title, "Project");
    assert_eq!(tasks[0].task_id, "task");
}

#[test]
fn startup_sidebar_does_not_wait_for_settings_or_erase_cache_on_error() {
    let mut app = QuickAgentApp::boot_headless(iced::Size::new(1000.0, 700.0), 1.0);
    app.state.tasks.push(TaskItem { task_id: "cached".into(), ..TaskItem::default() });
    let _ = app.update(Message::StartupSidebar(Err("backend busy".into())));
    assert_eq!(app.state.tasks[0].task_id, "cached");
    let _ = app.update(Message::StartupSidebar(Ok((vec![], vec![TaskItem {
        task_id: "fresh".into(), ..TaskItem::default()
    }]))));
    assert_eq!(app.state.tasks[0].task_id, "fresh");
    assert!(app.state.settings_summary.is_none());
    assert!(app.state.plugins_inventory.is_none());
}
