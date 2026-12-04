//! Bounded, best-effort sidebar snapshot. Never read or write it for a remote kernel.

use crate::kernel::{ProjectItem, TaskItem};
use iced::Task;
use serde::{Deserialize, Serialize};
use std::{io::{Read, Write}, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}};

const MAX_BYTES: u64 = 512 * 1024;
pub(super) const TASK_LIMIT: usize = 120;

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct SidebarSnapshot {
    pub projects: Vec<ProjectItem>,
    pub tasks: Vec<TaskItem>,
}

pub(crate) struct SidebarCache {
    path: PathBuf,
    last: Option<Vec<u8>>,
    writes: Arc<WriteOrder>,
}

#[derive(Default)]
struct WriteOrder {
    generation: AtomicU64,
    lock: Mutex<()>,
}

impl SidebarCache {
    pub(crate) fn load(dir: &Path) -> (Self, SidebarSnapshot) {
        let path = dir.join("iced-sidebar-v1.json");
        let mut bytes = Vec::new();
        let snapshot = std::fs::File::open(&path).ok().and_then(|file| {
            file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
            if bytes.len() as u64 > MAX_BYTES { return None; }
            serde_json::from_slice(&bytes).ok()
        });
        let last = snapshot.as_ref().map(|_| bytes);
        (Self { path, last, writes: Arc::default() }, snapshot.unwrap_or_default())
    }

    pub(crate) fn save(&mut self, projects: &[ProjectItem], tasks: &[TaskItem]) -> Task<()> {
        // Keep only what the sidebar needs, not complete prompts or transcripts.
        let snapshot = SidebarSnapshot {
            projects: projects.to_vec(),
            tasks: tasks.iter().take(TASK_LIMIT).map(|task| TaskItem {
                task_id: task.task_id.clone(),
                title: task.title.as_ref().map(|title| title.chars().take(160).collect()),
                prompt: task.prompt.chars().take(160).collect(),
                model: task.model.clone(),
                workspace: task.workspace.clone(),
                status: task.status.clone(),
                kind: task.kind.clone(),
                parent_task_id: task.parent_task_id.clone(),
                plugin_id: task.plugin_id.clone(),
                pinned: task.pinned,
                archived: task.archived,
                created_at: task.created_at,
                updated_at: task.updated_at,
                ..TaskItem::default()
            }).collect(),
        };
        let Ok(data) = serde_json::to_vec(&snapshot) else { return Task::none(); };
        if data.len() as u64 > MAX_BYTES || self.last.as_ref() == Some(&data) { return Task::none(); }
        self.last = Some(data.clone());
        let generation = self.writes.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let writes = self.writes.clone();
        let path = self.path.clone();
        Task::future(async move {
            let _ = tokio::task::spawn_blocking(move || {
                let Ok(_guard) = writes.lock.lock() else { return; };
                if writes.generation.load(Ordering::SeqCst) == generation {
                    let _ = persist(&path, &data);
                }
            }).await;
        })
    }
}

fn persist(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().expect("sidebar cache has a parent directory");
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(data)?;
    temp.persist(path)?;
    Ok(())
}
