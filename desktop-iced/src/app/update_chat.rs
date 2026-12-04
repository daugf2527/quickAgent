//! Main chat transcript, composer, paste/attachments, model & permission pickers, queue, and streaming handlers.

use crate::QuickAgentApp;
use crate::{views, widgets};
use crate::kernel::*;
use crate::state::*;
use iced::widget::{operation, scrollable, text_editor};
use iced::{Task, clipboard};
use serde_json::json;
use std::sync::Arc;

impl QuickAgentApp {
    pub(super) fn update_chat(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::SelectTask(task_id) => {
                if self.state.active_task_id.as_deref() != Some(&task_id) {
                    self.detach_new_send(PermissionTarget::Main);
                }
                let mode = self.state.tasks.iter().find(|task| task.task_id == task_id)
                    .map(|task| if task.is_chat() { SidebarMode::Chat } else { SidebarMode::Code })
                    .unwrap_or(self.state.sidebar_mode);

                self.state.active_dock = ActiveDock::Home;
                self.state.hero_mode = false;
                self.state.open_row_menu = None;
                self.state.workspace_menu_open = false;
                if self.state.active_task_id.as_deref() != Some(&task_id) {
                    self.state.expanded_process.clear();
                }
                self.state.switch_main_draft(mode, Some(task_id.clone()));
                // Instant clear + loading state (0ms UI blocking — prevents GPUI-style waterfall freeze!)
                self.state.loading_task = true;
                self.state.reset_chat_history();
                self.state.chat_history_start = None;
                self.state.plan_expanded = None;
                self.state.chat_scrolled_away = false;
                self.state.observer.state = None;
                self.state.observer.blocks.clear();
                self.state.observer.cached_context = None;
                self.state.observer.loading = false;
                self.state.observer.sending = false;
                self.state.observer.model_menu_open = false;
                if !self.state.observer_enabled_for_active() {
                    self.state.observer.open = false;
                    if self.state.inspector_tab == InspectorTab::Observer {
                        self.state.inspector_tab = InspectorTab::Preview;
                        self.state.right_open = false;
                    }
                }
                self.state.active_diff = None;
                self.state.selected_diff_path.clear();

                let load_files = self.ensure_preview_catalog();
                let Some(client) = self.state.client.clone() else {
                    if self.state.connect_error.is_some() {
                        self.state.loading_task = false;
                    }
                    return load_files;
                };
                let load_permission = self.load_permission_task(task_id.clone());
                let obs_client = client.clone();
                let obs_tid = task_id.clone();
                let load_events = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let events = client.get_task_events(&task_id).unwrap_or_default();
                            (task_id, events)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(task_id, events)| Message::TaskEventsLoaded { task_id, events },
                );
                let load_obs = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            obs_client
                                .get_observer_state(&obs_tid)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ObserverStateLoaded,
                );
                Task::batch([load_events, load_obs, load_permission, load_files])
            }
            Message::TaskEventsLoaded { task_id, events } => {
                if self.state.active_task_id.as_deref() != Some(task_id.as_str()) {
                    return Task::none();
                }
                self.state.loading_task = false;
                self.state.reconcile_pending(&task_id, &events);
                self.state.apply_chat_events(events);
                let max_seq = self.state.events.tail.unwrap_or(-1);
                self.state.ssh.record_history_baseline(&task_id, max_seq);
                let blocks_snapshot = self.state.transcript_blocks.clone();
                let ssh_act = self.state.mirror_ssh_blocks_to_terminal(&task_id, &blocks_snapshot);
                let mut tasks: Vec<Task<Message>> =
                    vec![operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START)];
                tasks.extend(self.apply_ssh_follow_action(&task_id, ssh_act));
                tasks.extend(self.fetch_missing_visual_artifacts());
                tasks.extend(self.fetch_user_images(&task_id, false));
                if self.state.selected_diff_path.is_empty() {
                    if let Some((turn, path)) = self
                        .state
                        .cached_changes
                        .last()
                        .and_then(|tc| tc.files.first().map(|f| (tc.turn, f.path.clone())))
                    {
                        self.state.selected_diff_path = path.clone();
                        if let Some(client) = self.state.client.clone() {
                            tasks.push(Task::perform(
                                async move {
                                    let p2 = path.clone();
                                    let res = tokio::task::spawn_blocking(move || {
                                        client
                                            .get_change_diff(&task_id, turn, &p2)
                                            .map_err(|e| format!("{e:#}"))
                                    })
                                    .await
                                    .unwrap_or_else(|e| Err(format!("{e}")));
                                    (path, res)
                                },
                                |(p, r)| Message::DiffLoaded(p, r),
                            ));
                        }
                    }
                }
                Task::batch(tasks)
            }
            Message::TaskPolled {
                task_id,
                task,
                events,
            } => {
                if self.state.active_task_id.as_deref() != Some(task_id.as_str()) {
                    return Task::none();
                }
                if let Some(mut t) = task {
                    self.state.retain_newer_generation(&mut t);
                    if let Some(slot) = self.state.tasks.iter_mut().find(|x| x.task_id == task_id) {
                        *slot = t;
                    } else {
                        self.state.tasks.push(t);
                    }
                }
                let Some(events) = events else { return Task::none(); };
                let old_tail = self.state.events.tail;
                let new_tail = events.last().map(|event| event.seq);
                if new_tail < old_tail {
                    return Task::none();
                }
                self.state.reconcile_pending(&task_id, &events);
                if !self.state.apply_chat_events(events) {
                    return Task::none();
                }
                self.state
                    .ssh
                    .record_history_baseline(&task_id, old_tail.unwrap_or(-1));
                let blocks_snapshot = self.state.transcript_blocks.clone();
                let ssh_act = self.state.mirror_ssh_blocks_to_terminal(&task_id, &blocks_snapshot);
                if self.state.code_chat.open
                    && self.state.code_chat.task_id.as_deref() == Some(task_id.as_str())
                {
                    self.state.code_chat.events = self.state.events.clone();
                    self.state.code_chat.transcript_cursor = self.state.transcript_cursor.clone();
                    self.state.code_chat.blocks = blocks_snapshot;
                    self.state.code_chat.cached_context = self.state.cached_context.clone();
                }
                let mut batch = self.fetch_missing_visual_artifacts();
                batch.extend(self.apply_ssh_follow_action(&task_id, ssh_act));
                batch.extend(self.fetch_user_images(&task_id, false));
                if new_tail > old_tail && !self.state.chat_scrolled_away {
                    batch.push(operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START));
                }
                Task::batch(batch)
            }
            Message::TaskEventsDelta {
                task_id,
                task,
                events,
                reset,
                high_water,
            } => {
                if self.state.active_task_id.as_deref() != Some(task_id.as_str()) {
                    return Task::none();
                }
                if let Some(mut t) = task {
                    self.state.retain_newer_generation(&mut t);
                    if let Some(slot) = self.state.tasks.iter_mut().find(|x| x.task_id == task_id) {
                        *slot = t;
                    } else {
                        self.state.tasks.push(t);
                    }
                }
                let old_tail = self.state.events.tail;
                self.state.reconcile_pending(&task_id, &events);
                if !self.state.apply_chat_events_delta(events, reset, high_water) {
                    return Task::none();
                }
                let new_tail = self.state.events.tail;
                self.state
                    .ssh
                    .record_history_baseline(&task_id, old_tail.unwrap_or(-1));
                let blocks_snapshot = self.state.transcript_blocks.clone();
                let ssh_act = self.state.mirror_ssh_blocks_to_terminal(&task_id, &blocks_snapshot);
                if self.state.code_chat.open
                    && self.state.code_chat.task_id.as_deref() == Some(task_id.as_str())
                {
                    self.state.code_chat.events = self.state.events.clone();
                    self.state.code_chat.transcript_cursor = self.state.transcript_cursor.clone();
                    self.state.code_chat.blocks = blocks_snapshot;
                    self.state.code_chat.cached_context = self.state.cached_context.clone();
                }
                let mut batch = self.fetch_missing_visual_artifacts();
                batch.extend(self.apply_ssh_follow_action(&task_id, ssh_act));
                batch.extend(self.fetch_user_images(&task_id, false));
                if new_tail > old_tail && !self.state.chat_scrolled_away {
                    batch.push(operation::snap_to(
                        views::chat::chat_scroll_id(),
                        scrollable::RelativeOffset::START,
                    ));
                }
                Task::batch(batch)
            }
            Message::TaskStreamEnded(task_id) => {
                if self.state.active_task_id.as_deref() != Some(task_id.as_str()) {
                    return Task::none();
                }
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let refresh_tasks = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.list_tasks(120).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::TasksRefreshed,
                );
                Task::batch([self.poll_main_chat(task_id), refresh_tasks])
            }
            Message::PinTask(tid, pinned) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let _ = client.update_session(&tid, json!({ "pinned": pinned }));
                            client.list_tasks(120).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::TasksRefreshed,
                )
            }
            Message::ArchiveTask(tid, archived) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let _ = client.update_session(&tid, json!({ "archived": archived }));
                            client.list_tasks(120).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::TasksRefreshed,
                )
            }
            Message::NewProjectPathChanged(v) => {
                self.state.new_project_path = v;
                Task::none()
            }
            Message::NewProjectTitleChanged(v) => {
                self.state.new_project_title = v;
                Task::none()
            }
            Message::AddProjectSubmit => {
                let path = self.state.new_project_path.trim().to_string();
                let title = self.state.new_project_title.trim().to_string();
                if path.is_empty() {
                    return Task::none();
                }
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.new_project_path.clear();
                self.state.new_project_title.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let t = if title.is_empty() {
                                None
                            } else {
                                Some(title.as_str())
                            };
                            let _ = client.add_project(&path, t);
                            client.list_projects().unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::ProjectsRefreshed,
                )
            }

            // Transcript interactions
            Message::ToggleToolExpand(seq) => {
                self.state.chat_disclosure_revision = self.state.chat_disclosure_revision.wrapping_add(1);
                if self.state.expanded_tools.remove(&seq) {
                    self.state.tool_details.remove(&seq);
                    self.state.pending_tool_details.remove(&seq);
                    let prefix = format!("{seq}.");
                    self.state.toggled_json_paths.retain(|path| !path.starts_with(&prefix));
                    return Task::none();
                }
                self.state.expanded_tools.insert(seq);
                let Some(detail_seq) = self.state.transcript_blocks.iter().find_map(|block| match block {
                    TranscriptBlock::Tool { seq: id, detail_seq, .. } if *id == seq => *detail_seq,
                    _ => None,
                }) else { return Task::none(); };
                let (Some(client), Some(task_id)) = (self.state.client.clone(), self.state.active_task_id.clone()) else {
                    return Task::none();
                };
                self.state.pending_tool_details.insert(seq);
                Task::perform(async move {
                    let requested_task = task_id.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        client.get_task_event(&requested_task, detail_seq)
                            .map(|ev| compact_tool_result(&ev))
                            .map_err(|e| e.to_string())
                    }).await.unwrap_or_else(|e| Err(e.to_string()));
                    (task_id, seq, detail_seq, result)
                }, |(task_id, seq, detail_seq, result)| Message::ToolDetailLoaded {
                    task_id, seq, detail_seq, result,
                })
            }
            Message::ToolDetailLoaded { task_id, seq, detail_seq, result } => {
                if self.state.active_task_id.as_deref() != Some(&task_id)
                    || !self.state.expanded_tools.contains(&seq)
                    || !self.state.transcript_blocks.iter().any(|block| matches!(block,
                        TranscriptBlock::Tool { seq: id, detail_seq: Some(source), .. }
                            if *id == seq && *source == detail_seq))
                    || !self.state.pending_tool_details.remove(&seq)
                {
                    return Task::none();
                }
                match result {
                    Ok(text) => { self.state.tool_details.insert(seq, text); }
                    Err(err) => return self.notify_toast(format!("加载完整工具输出失败: {err}"), true),
                }
                Task::none()
            }
            Message::ToggleJsonNode(path_key) => {
                self.state.chat_disclosure_revision = self.state.chat_disclosure_revision.wrapping_add(1);
                if !self.state.toggled_json_paths.remove(&path_key) {
                    self.state.toggled_json_paths.insert(path_key);
                }
                Task::none()
            }
            Message::OpenUserAttachment { task_id, attachment } => {
                let path = attachment.local_path.clone().or_else(|| {
                    self.state.user_attachment_paths.get(&attachment.download_url(&task_id)?).cloned().flatten()
                }).filter(|path| path.is_file());
                if let Some(path) = path {
                    if attachment.is_image {
                        return self.update(Message::OpenLightbox { index: 0, items: vec![LightboxItem {
                            title: attachment.name, subtitle: "消息附件图片".into(), path, task_id: Some(task_id),
                        }] });
                    }
                    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("").to_ascii_lowercase();
                    let displayable = matches!(extension.as_str(), "txt" | "md" | "csv" | "json" | "pdf" | "docx" | "xlsx" | "pptx");
                    let target = if displayable { path.as_path() } else { path.parent().unwrap_or(path.as_path()) };
                    if let Err(error) = open_path_in_os(target) {
                        return self.notify_toast(format!("无法打开附件：{error}"), true);
                    }
                    return Task::none();
                }
                if self.state.client.is_none() || attachment.download_url(&task_id).is_none() {
                    return self.notify_toast("附件当前不可用", true);
                }
                self.user_attachment_task(task_id, attachment, true)
            }
            Message::UserAttachmentLoaded { key, task_id, attachment, open, result } => {
                match result {
                    Ok(path) => {
                        self.state.pending_thumbnail_paths.remove(&key);
                        self.state.user_attachment_paths.insert(key, Some(path));
                        if open {
                            return self.update(Message::OpenUserAttachment { task_id, attachment });
                        }
                    }
                    Err(error) if open => return self.notify_toast(format!("读取附件失败：{error}"), true),
                    Err(_) => {}
                }
                Task::none()
            }
            Message::VisualArtifactCached { key, revision, path } => {
                self.state.pending_visual_downloads.remove(&key);
                if let Some(path) = path {
                    self.state.failed_visual_downloads.remove(&key);
                    self.state.visual_cache_paths.insert(key, path);
                } else {
                    self.state.failed_visual_downloads.insert(key, revision);
                }
                Task::batch(self.fetch_missing_visual_artifacts())
            }
            Message::ToggleProcessExpand(seq) => {
                self.state.chat_disclosure_revision = self.state.chat_disclosure_revision.wrapping_add(1);
                if !self.state.expanded_process.remove(&seq) {
                    self.state.expanded_process.insert(seq);
                }
                Task::none()
            }
            Message::TogglePlanExpand => {
                let all_done = !self.state.cached_plan.is_empty()
                    && self
                        .state
                        .cached_plan
                        .iter()
                        .all(|s| matches!(s.status.as_str(), "done" | "completed"));
                let current = self.state.plan_expanded.unwrap_or(!all_done);
                self.state.plan_expanded = Some(!current);
                Task::none()
            }
            Message::SelectEditorAction(action) => {
                // Keep transcript read-only while allowing full selection, cursor movement & scroll!
                if !action.is_edit() {
                    self.state.select_editor.perform(action);
                }
                Task::none()
            }
            Message::ChatScrolled { distance_from_bottom } => {
                self.state.chat_scrolled_away = distance_from_bottom > 72.0;
                Task::none()
            }
            Message::ChatScrollUp { near_top } => {
                // Freeze the loaded window when the user begins reading back, never on a redraw.
                self.state.chat_history_start = Some(self.state.chat_history_start());
                if near_top {
                    return self.update(Message::LoadEarlierChat);
                }
                Task::none()
            }
            Message::LoadEarlierChat => {
                let start = self.state.chat_history_start();
                if self.state.chat_history_start.is_none() && self.state.chat_scrolled_away {
                    self.state.chat_history_start = Some(start);
                }
                if start == 0 {
                    return Task::none();
                }
                self.state.chat_history_start = Some(earlier_chat_start(&self.state.transcript_blocks, start, 0));
                // The viewport is anchored to the bottom: prepending doesn't move existing rows.
                if let Some(task_id) = self.state.active_task_id.clone() {
                    return Task::batch(self.fetch_user_images(&task_id, false));
                }
                Task::none()
            }
            Message::ScrollChatToBottom => {
                self.state.chat_scrolled_away = false;
                operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START)
            }
            Message::DecideApproval { call_id, decision } => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .decide_approval(&tid, &call_id, &decision)
                                .map(|_| format!("已提交审批：{decision}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ApprovalDecided,
                )
            }
            Message::ApprovalDecided(res) => match res {
                Ok(msg) => {
                    let mut batch = vec![
                        self.notify_toast(msg, false),
                        self.update(Message::RefreshTick),
                    ];
                    // RefreshTick skips non-running tasks, but actions like UndoTurnChanges
                    // mutate completed/cancelled sessions and emit a new `workspace/changes` event.
                    if let Some(tid) = self.state.active_task_id.clone()
                        && !self.state.is_active_running()
                    {
                        batch.push(self.poll_main_chat(tid));
                    }
                    Task::batch(batch)
                }
                Err(e) => self.notify_toast(e, true),
            },
            Message::RewindToTurn(turn) => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .rewind_task(&tid, turn)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::RewindDone,
                )
            }
            Message::RewindDone(Ok(prefill)) => {
                if !prefill.is_empty() {
                    self.state.set_draft(prefill);
                }
                let t = self.notify_toast("已回退至该轮次", false);
                if let Some(tid) = self.state.active_task_id.clone() {
                    return Task::batch([t, self.update(Message::SelectTask(tid))]);
                }
                t
            }
            Message::RewindDone(Err(e)) => self.notify_toast(e, true),
            Message::AcceptNoteProposal(call_id, note) => {
                self.state.dismissed_notes.insert(call_id);
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .add_project_note(&ws, &note)
                                .map(|_| "已写入 AGENTS.md 项目笔记".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ApprovalDecided,
                )
            }
            Message::DismissNoteProposal(call_id) => {
                self.state.dismissed_notes.insert(call_id);
                Task::none()
            }

            // Composer
            Message::DraftEditorAction(action) => {
                self.state.draft_editor.perform(action);
                let txt = self.state.draft_editor.text();
                let changed = txt != self.state.draft;
                self.state.draft = txt.clone();
                if changed {
                    self.trigger_draft_autocomplete(&txt)
                } else {
                    Task::none()
                }
            }
            Message::ComposerPaste => {
                let main_draft = (!(self.state.supports_code_chat_dock() && self.state.code_chat.open))
                    .then(|| self.state.main_draft_key());
                let read_files = Task::perform(
                    async {
                        tokio::task::spawn_blocking(read_os_clipboard_files_or_image)
                            .await
                            .unwrap_or_default()
                    },
                    move |files| Message::ComposerPasteResolved {
                        main_draft: main_draft.clone(),
                        files,
                        fallback_text: None,
                    },
                );
                read_files
            }
            Message::ComposerPasteResolved {
                main_draft,
                files,
                fallback_text,
            } => {
                if let Some(key) = main_draft.as_ref()
                    && *key != self.state.main_draft_key()
                    && (!files.is_empty() || fallback_text.is_some())
                {
                    let draft = self.state.session_drafts.entry(key.clone()).or_default();
                    let (text, paths) = if files.is_empty() {
                        split_copied_file_links(fallback_text.as_deref().unwrap_or_default())
                    } else {
                        (String::new(), files)
                    };
                    if !text.is_empty() {
                        if !draft.text.is_empty() {
                            draft.text.push('\n');
                        }
                        draft.text.push_str(&text);
                    }
                    for path in paths {
                        if !draft.attachments.contains(&path) {
                            draft.attachments.push(path);
                        }
                    }
                    return Task::none();
                }
                let to_code_chat = main_draft.is_none();
                if !files.is_empty() {
                    let mut added = 0usize;
                    let target = if to_code_chat {
                        &mut self.state.code_chat.attachments
                    } else {
                        &mut self.state.composer_attachments
                    };
                    for f in files {
                        if !target.contains(&f) {
                            target.push(f);
                            added += 1;
                        }
                    }
                    if added > 0 {
                        return self.notify_toast(format!("已从剪贴板粘贴 {added} 个文件/图片"), false);
                    }
                    return Task::none();
                }
                if let Some(resolved) = fallback_text {
                    let (resolved, references) = split_copied_file_links(&resolved);
                    let target = if to_code_chat {
                        &mut self.state.code_chat.attachments
                    } else {
                        &mut self.state.composer_attachments
                    };
                    for token in references {
                        if !target.contains(&token) {
                            target.push(token);
                        }
                    }
                    if !resolved.is_empty() {
                        if to_code_chat {
                            self.state
                                .code_chat
                                .draft_editor
                                .perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                                    Arc::new(resolved),
                                )));
                            self.state.code_chat.draft = self.state.code_chat.draft_editor.text();
                            return Task::none();
                        }
                        self.state.draft_editor.perform(text_editor::Action::Edit(
                            text_editor::Edit::Paste(Arc::new(resolved)),
                        ));
                        let next = self.state.draft_editor.text();
                        self.state.draft = next.clone();
                        return self.trigger_draft_autocomplete(&next);
                    }
                    return Task::none();
                }
                // No files/image on clipboard -> read plain text via iced clipboard, falling back
                // off-thread so Windows PowerShell clipboard reads never stall the UI thread.
                clipboard::read().then(move |opt| {
                    let txt = opt.unwrap_or_default();
                    if !txt.is_empty() {
                        Task::done(Message::ComposerPasteResolved {
                            main_draft: main_draft.clone(),
                            files: Vec::new(),
                            fallback_text: Some(txt),
                        })
                    } else {
                        let main_draft = main_draft.clone();
                        Task::perform(
                            async {
                                tokio::task::spawn_blocking(|| {
                                    read_os_clipboard_text_fallback()
                                        .or_else(widgets::recent_internal_clipboard_copy)
                                        .unwrap_or_default()
                                })
                                .await
                                .unwrap_or_default()
                            },
                            move |resolved| Message::ComposerPasteResolved {
                                main_draft: main_draft.clone(),
                                files: Vec::new(),
                                fallback_text: Some(resolved),
                            },
                        )
                    }
                })
            }
            Message::ToggleWorkspaceMenu => {
                if self.state.sidebar_mode != SidebarMode::Code {
                    return Task::none();
                }
                self.state.workspace_menu_open = !self.state.workspace_menu_open;
                if self.state.workspace_menu_open {
                    self.state.model_menu_open = false;
                    self.state.perm_menu_open = false;
                }
                Task::none()
            }
            Message::WorkspaceFileMatches(key, query, files) => {
                if self.state.sidebar_mode == SidebarMode::Code
                    && self.state.main_draft_key() == key
                    && self.state.draft.split_whitespace().last().and_then(|word| word.strip_prefix('@'))
                        == Some(query.as_str())
                {
                    self.state.file_suggestions = files;
                }
                Task::none()
            }
            Message::ApplyAutocomplete(insert) => {
                let mut words: Vec<&str> = self.state.draft.split_whitespace().collect();
                if !words.is_empty() {
                    words.pop();
                }
                let mut rebuilt = words.join(" ");
                if !rebuilt.is_empty() {
                    rebuilt.push(' ');
                }
                rebuilt.push_str(&insert);
                self.state.set_draft(rebuilt);
                self.state.file_suggestions.clear();
                Task::none()
            }
            Message::OpenModelPicker(target) => {
                if self.state.model_picker.target == Some(target) {
                    self.state.model_picker.target = None;
                    self.state.model_menu_open = false;
                    self.state.code_chat.model_menu_open = false;
                    self.state.observer.model_menu_open = false;
                    return Task::none();
                }
                self.state.perm_menu_open = false;
                self.state.workspace_menu_open = false;
                self.state.code_chat.perm_menu_open = false;
                self.state.model_menu_open = target == ModelPickerTarget::Main;
                self.state.code_chat.model_menu_open = target == ModelPickerTarget::CodeChat;
                self.state.observer.model_menu_open = target == ModelPickerTarget::Observer;
                let initial_focus = match target {
                    ModelPickerTarget::Main | ModelPickerTarget::CodeChat => {
                        let target = if target == ModelPickerTarget::Main { PermissionTarget::Main } else { PermissionTarget::CodeChat };
                        let active = self.state.composer_generation(target);
                        (!active.model.is_empty()).then_some((active.provider, active.model))
                    }
                    ModelPickerTarget::Observer => {
                        let (prov, model, _, _) = self.state.resolved_observer_model_and_effort();
                        if !model.is_empty() {
                            Some((prov, model))
                        } else {
                            None
                        }
                    }
                };
                self.state.model_picker = ModelPickerPopoverState {
                    target: Some(target),
                    focused_model: initial_focus,
                };
                Task::none()
            }
            Message::CloseModelPicker => {
                self.state.model_picker.target = None;
                self.state.model_menu_open = false;
                self.state.code_chat.model_menu_open = false;
                self.state.observer.model_menu_open = false;
                Task::none()
            }
            Message::FocusModelInPicker(provider, model) => {
                self.state.model_picker.focused_model = Some((provider, model));
                Task::none()
            }
            Message::CommitModelSelection {
                target,
                provider,
                model,
                effort,
            } => {
                self.state.model_picker.target = None;
                self.state.model_menu_open = false;
                self.state.code_chat.model_menu_open = false;
                self.state.observer.model_menu_open = false;

                match target {
                    ModelPickerTarget::Main | ModelPickerTarget::CodeChat => {
                        let target = if target == ModelPickerTarget::Main { PermissionTarget::Main } else { PermissionTarget::CodeChat };
                        let current = self.state.composer_generation(target);
                        let pick = self.with_model_selection(current, provider, model, effort);
                        self.save_chat_generation(target, pick, true)
                    }
                    ModelPickerTarget::Observer => {
                        let follow_main = model.is_empty();
                        let (next_p, next_m, next_eff) = if follow_main {
                            (None, None, None)
                        } else {
                            let resolved = if let Some(opt) = self
                                .state
                                .settings_summary
                                .as_ref()
                                .and_then(|s| s.find_model(&provider, &model))
                            {
                                resolve_effort(
                                    (!effort.is_empty()).then_some(effort.as_str()),
                                    &opt.reasoning_efforts,
                                    opt.default_effort.as_deref(),
                                )
                            } else {
                                effort.clone()
                            };
                            (
                                (!provider.is_empty()).then_some(provider),
                                Some(model),
                                (!resolved.is_empty()).then_some(resolved),
                            )
                        };
                        if let Some(st) = &mut self.state.observer.state {
                            st.config.provider = next_p.clone();
                            st.config.model = next_m.clone();
                            st.config.reasoning_effort = next_eff.clone();
                        }
                        let Some(client) = self.state.client.clone() else {
                            return Task::none();
                        };
                        let label = match (&next_m, &next_eff) {
                            (None, _) => "跟随主会话模型".to_string(),
                            (Some(m), Some(e)) => format!("{m} · {}", effort_word_zh(e)),
                            (Some(m), None) => m.clone(),
                        };
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    client
                                        .patch_observer_config(json!({
                                            "provider": next_p,
                                            "model": next_m,
                                            "reasoning_effort": next_eff,
                                        }))
                                        .map(|_| format!("已切换观察者模型：{label}"))
                                        .map_err(|e| format!("{e:#}"))
                                })
                                .await
                                .unwrap_or_else(|e| Err(format!("{e}")))
                            },
                            Message::ObserverActionDone,
                        )
                    }
                }
            }
            Message::ToggleFastMode(target) => {
                match target {
                    ModelPickerTarget::Main | ModelPickerTarget::CodeChat => {
                        let target = if target == ModelPickerTarget::Main { PermissionTarget::Main } else { PermissionTarget::CodeChat };
                        let mut pick = self.state.composer_generation(target);
                        if !self.state.generation_capability(&pick).is_some_and(|model| model.fast_mode) {
                            return Task::none();
                        }
                        pick.fast = !pick.fast;
                        self.save_chat_generation(target, pick, false)
                    }
                    ModelPickerTarget::Observer => {
                        let next = !self
                            .state
                            .observer
                            .state
                            .as_ref()
                            .map(|s| s.config.fast_mode)
                            .unwrap_or(false);
                        if let Some(st) = &mut self.state.observer.state {
                            st.config.fast_mode = next;
                        }
                        let Some(client) = self.state.client.clone() else {
                            return Task::none();
                        };
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    client
                                        .patch_observer_config(json!({ "fast_mode": next }))
                                        .map(|_| {
                                            if next {
                                                "已开启观察者请求加速".into()
                                            } else {
                                                "已关闭观察者请求加速".into()
                                            }
                                        })
                                        .map_err(|e| format!("{e:#}"))
                                })
                                .await
                                .unwrap_or_else(|e| Err(format!("{e}")))
                            },
                            Message::ObserverActionDone,
                        )
                    }
                }
            }
            Message::SelectModel(provider, model) => {
                let mut pick = ChatGeneration::default();
                if let Some(settings) = &self.state.settings_summary {
                    pick.effort.clone_from(&settings.reasoning_effort);
                    pick.fast = settings.fast_mode;
                }
                let effort = std::mem::take(&mut pick.effort);
                let pick = self.with_model_selection(pick, provider, model, effort);
                self.save_generation_defaults(pick, true)
            }
            Message::ModelSaved { task_id, result } => {
                self.state.saving_models.remove(&task_id);
                match result {
                    Ok(task) => {
                        let message = format!("会话模型设置已保存：{}", task.model);
                        self.state.apply_saved_generation(task);
                        Task::batch([
                            self.notify_toast(message, false),
                            self.dispatch_queued(PermissionTarget::Main, 0, false),
                            self.dispatch_queued(PermissionTarget::CodeChat, 0, false),
                        ])
                    }
                    Err(err) => self.notify_toast(format!("无法保存会话模型设置：{err}"), true),
                }
            }
            Message::TogglePermMenu => {
                self.state.perm_menu_open = !self.state.perm_menu_open;
                if self.state.perm_menu_open {
                    self.state.model_menu_open = false;
                    self.state.workspace_menu_open = false;
                }
                Task::none()
            }
            Message::SelectPermissionMode(target, next) => {
                self.state.perm_menu_open = false;
                self.state.code_chat.perm_menu_open = false;
                if !known_permission_mode(&next) || self.state.permission_saving(target) {
                    return Task::none();
                }
                if next == "full_access" && self.state.permission_mode(target) != "full_access" {
                    self.state.risk_acknowledged = false;
                    self.state.risk_confirm_target = Some((
                        target,
                        self.state.permission_task(target).map(str::to_owned),
                    ));
                    return Task::none();
                }
                self.save_permission_mode(target, next)
            }
            Message::PermissionSaved { task_id, result } => {
                self.state.saving_permissions.remove(&task_id);
                let feedback = match result {
                    Ok(task) => {
                        let full_access = task.permission_mode.as_deref() == Some("full_access");
                        self.state.upsert_permission_task(task, true);
                        if full_access {
                            self.notify_toast("已切换到完全权限", false)
                        } else {
                            Task::none()
                        }
                    }
                    Err(err) => return self.notify_toast(format!("无法保存会话权限：{err}"), true),
                };
                Task::batch([
                    feedback,
                    self.dispatch_queued(PermissionTarget::Main, 0, false),
                    self.dispatch_queued(PermissionTarget::CodeChat, 0, false),
                ])
            }
            Message::PermissionTaskLoaded(task) => {
                if let Some(task) = task {
                    if !task.model.is_empty() && self.state.tasks.iter().any(|slot| slot.task_id == task.task_id) {
                        self.state.apply_saved_generation(task.clone());
                    }
                    self.state.upsert_permission_task(task, false);
                }
                Task::none()
            }
            Message::ToggleRiskAcknowledge => {
                self.state.risk_acknowledged = !self.state.risk_acknowledged;
                Task::none()
            }
            Message::CancelRiskConfirm => {
                self.state.risk_confirm_target = None;
                self.state.risk_acknowledged = false;
                Task::none()
            }
            Message::ConfirmFullAccess => {
                if std::mem::take(&mut self.state.risk_acknowledged)
                    && let Some((target, task_id)) = self.state.risk_confirm_target.take()
                    && self.state.permission_task(target) == task_id.as_deref()
                {
                    return self.save_permission_mode(target, "full_access".into());
                }
                Task::none()
            }
            Message::PickAttachment => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                Message::AttachmentsPicked,
            ),
            Message::AttachmentsPicked(paths) => {
                let target = if self.state.supports_code_chat_dock() && self.state.code_chat.open {
                    &mut self.state.code_chat.attachments
                } else {
                    &mut self.state.composer_attachments
                };
                for p in paths {
                    if !target.contains(&p) {
                        target.push(p);
                    }
                }
                Task::none()
            }
            Message::RemoveAttachment(idx) => {
                if idx < self.state.composer_attachments.len() {
                    self.state.composer_attachments.remove(idx);
                }
                Task::none()
            }
            Message::QueuePrompt => self.enqueue_composer(PermissionTarget::Main),
            Message::SendStarterPrompt(prompt) => {
                self.state.set_draft(prompt);
                self.update(Message::SendPrompt)
            }
            Message::AnswerQuestion(target, session, seq, index) => {
                if self.state.permission_task(target) != Some(session.as_str())
                    || self.composer_busy(target) || self.composer_running(target)
                    || self.state.permission_saving(target) || self.state.model_saving(target)
                    || self.state.visible_pending(target).next().is_some()
                    || !self.state.composer_task(target).is_some_and(|task| task.status == "completed" && task.parent_task_id.is_none())
                {
                    return Task::none();
                }
                let Some((latest, question)) = self.state.latest_question(target) else { return Task::none(); };
                let Some(option) = question.options.get(index).filter(|_| latest == seq) else { return Task::none(); };
                let item = QueuedPrompt { text: option.label.clone(), attachments: vec![], context: None };
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                self.dispatch_composer(target, client, Some(session), item, None, false)
            }
            Message::SendPrompt => self.send_composer(PermissionTarget::Main),
            Message::ResumeInterruptedTask => {
                if self.state.draft.trim().is_empty() && self.state.composer_attachments.is_empty() {
                    self.state.set_draft("继续完成剩余步骤");
                }
                self.send_composer(PermissionTarget::Main)
            }
            Message::QueueAction(target, action) => {
                let session = self.state.permission_task(target).map(str::to_owned);
                if let QueueAction::Send(index) = action {
                    return self.dispatch_queued(target, index, true);
                }
                let queue = self.state.prompt_queue_mut(target, session.as_deref());
                match action {
                    QueueAction::Edit(index) if index < queue.items.len() => {
                        let item = queue.items.remove(index);
                        self.state.recall_prompt(target, item);
                        self.notify_toast("已撤回至输入框", false)
                    }
                    QueueAction::Delete(index) if index < queue.items.len() => {
                        queue.items.remove(index);
                        Task::none()
                    }
                    QueueAction::Toggle => {
                        queue.collapsed = !queue.collapsed;
                        Task::none()
                    }
                    _ => Task::none(),
                }
            }
            Message::ComposerSent { target, session, task_id, request_id, item, queue_index, result } => {
                match target {
                    PermissionTarget::Main => self.state.sending = false,
                    PermissionTarget::CodeChat => self.state.code_chat.sending = false,
                }
                let still_selected = self.state.permission_task(target) == session.as_deref()
                    && !self.state.pending_user_messages.iter().any(|p| p.request_id == request_id && p.detached);
                let receipt = match result {
                    Ok(receipt) => receipt,
                    Err(error) => {
                        self.state.pending_user_messages.retain(|p| p.request_id != request_id);
                        if let Some(index) = queue_index {
                            let queue = self.state.prompt_queue_mut(target, session.as_deref());
                            queue.items.insert(index.min(queue.items.len()), item);
                            queue.paused = true;
                            queue.collapsed = false;
                        } else if still_selected {
                            self.state.recall_prompt(target, item);
                            if target == PermissionTarget::Main && session.is_none() {
                                self.state.hero_mode = true;
                            }
                        } else {
                            let queue = self.state.prompt_queue_mut(target, session.as_deref());
                            queue.items.push(item);
                            queue.paused = true;
                            queue.collapsed = false;
                        }
                        return self.notify_toast(error, true);
                    }
                };
                if let Some(pending) = self.state.pending_user_messages.iter_mut().find(|p| p.request_id == request_id) {
                    pending.session = Some(task_id.clone());
                    pending.receipt = Some(receipt);
                    pending.detached = false;
                }
                if !still_selected { return Task::none(); }
                if session.is_none() {
                    // The draft is already showing as a chat. Adopt the new session without
                    // re-selecting it or replacing the pane with a loading screen.
                    match target {
                        PermissionTarget::Main => {
                            self.state.active_task_id = Some(task_id.clone());
                            self.state.ssh.mark_locally_launched(&task_id);
                        }
                        PermissionTarget::CodeChat => self.state.code_chat.task_id = Some(task_id.clone()),
                    }
                } else if target == PermissionTarget::Main {
                    self.state.ssh.reset_auto_open_for_new_turn(&task_id);
                }
                match target {
                    PermissionTarget::Main => self.poll_main_chat(task_id),
                    PermissionTarget::CodeChat => Task::batch([
                        self.load_permission_task(task_id.clone()),
                        self.poll_code_chat(task_id),
                    ]),
                }
            }
            Message::CancelRunningTask => {
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .cancel_task(&tid)
                                .map(|_| "已发送停止信号".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::ApprovalDecided,
                )
            }

            // Right Inspector
            Message::SelectDiffFile(turn, path) => {
                self.state.right_open = true;
                self.state.inspector_tab = InspectorTab::Changes;
                self.state.selected_diff_path = path.clone();
                let (Some(client), Some(tid)) =
                    (self.state.client.clone(), self.state.active_task_id.clone())
                else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let p2 = path.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            client
                                .get_change_diff(&tid, turn, &p2)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")));
                        (path, res)
                    },
                    |(p, r)| Message::DiffLoaded(p, r),
                )
            }
            Message::DiffLoaded(_path, Ok(diff)) => {
                self.state.active_diff = Some(diff);
                Task::none()
            }
            Message::DiffLoaded(_, Err(e)) => self.notify_toast(e, true),
            _ => unreachable!("message routed to wrong domain handler"),
        }
    }

    pub(super) fn user_attachment_task(&self, task_id: String, attachment: UserAttachmentInfo, open: bool) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let Some(key) = attachment.download_url(&task_id) else {
            return Task::none();
        };
        let remote = attachment.clone();
        let task = task_id.clone();
        Task::perform(async move {
            tokio::task::spawn_blocking(move || client.fetch_user_attachment(&task, &remote).map_err(|e| format!("{e:#}")))
                .await.unwrap_or_else(|e| Err(e.to_string()))
        }, move |result| Message::UserAttachmentLoaded {
            key: key.clone(), task_id: task_id.clone(), attachment: attachment.clone(), open, result,
        })
    }

    pub(super) fn fetch_user_images(&mut self, task_id: &str, companion: bool) -> Vec<Task<Message>> {
        let blocks = if companion { &self.state.code_chat.blocks } else { &self.state.transcript_blocks };
        let start = if companion { blocks.len().saturating_sub(36) } else { self.state.chat_history_start() };
        if self.state.client.is_none() {
            return Vec::new();
        }
        let mut pending = Vec::new();
        for block in blocks[start..].iter().rev() {
            if let TranscriptBlock::User { attachments, .. } = block {
                for attachment in attachments.iter().filter(|a| a.is_image) {
                    if let Some(key) = attachment.download_url(task_id)
                        && let std::collections::hash_map::Entry::Vacant(entry) = self.state.user_attachment_paths.entry(key)
                    {
                        entry.insert(None);
                        pending.push(attachment.clone());
                    }
                }
            }
        }
        pending.into_iter().map(|attachment| self.user_attachment_task(task_id.to_owned(), attachment, false)).collect()
    }

    pub(super) fn fetch_missing_visual_artifacts(&mut self) -> Vec<Task<Message>> {
        let Some(client) = self.state.client.clone() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let revision = self.state.events.fingerprint();
        for item in self.state.cached_visuals.iter().rev() {
            if self.state.pending_visual_downloads.len() >= 4 {
                break;
            }
            let key = format!("{}/{}", item.task_id, item.artifact_id);
            if self.state.visual_cache_paths.contains_key(&key)
                || self.state.failed_visual_downloads.get(&key) == Some(&revision)
                || std::path::Path::new(&item.artifact_id).is_file()
                || !self.state.pending_visual_downloads.insert(key.clone())
            {
                continue;
            }
            let client = client.clone();
            let task = item.task_id.clone();
            let artifact = item.artifact_id.clone();
            out.push(Task::perform(
                async move {
                    let path = tokio::task::spawn_blocking(move || {
                        client.download_visual_artifact_to_cache(&task, &artifact).ok()
                    }).await.ok().flatten();
                    (key, revision, path)
                },
                |(key, revision, path)| Message::VisualArtifactCached { key, revision, path },
            ));
        }
        out
    }

    pub(super) fn trigger_draft_autocomplete(&mut self, text: &str) -> Task<Message> {
        self.state.file_suggestions.clear();
        if self.state.sidebar_mode != SidebarMode::Code {
            return Task::none();
        }
        if let Some(last) = text.split_whitespace().last() {
            if let Some(q) = last.strip_prefix('@') {
                if let Some(client) = self.state.client.clone() {
                    let q_owned = q.to_string();
                    let query = q_owned.clone();
                    let key = self.state.main_draft_key();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                client.search_workspace_files(&q_owned).unwrap_or_default()
                            })
                            .await
                            .unwrap_or_default()
                        },
                        move |files| Message::WorkspaceFileMatches(key.clone(), query.clone(), files),
                    );
                }
            }
        }
        Task::none()
    }

    pub(super) fn composer_busy(&self, target: PermissionTarget) -> bool {
        match target {
            PermissionTarget::Main => self.state.sending || self.state.loading_task,
            PermissionTarget::CodeChat => self.state.code_chat.sending,
        }
    }

    pub(super) fn composer_running(&self, target: PermissionTarget) -> bool {
        match target {
            PermissionTarget::Main => self.state.is_active_running(),
            PermissionTarget::CodeChat => self.state.code_chat_is_running(),
        }
    }

    pub(super) fn enqueue_composer(&mut self, target: PermissionTarget) -> Task<Message> {
        if !self.state.composer_has_content(target) {
            return Task::none();
        }
        if self.state.permission_task(target).is_none() {
            return self.send_composer(target);
        }
        let item = self.state.take_composer(target);
        let session = self.state.permission_task(target).map(str::to_owned);
        let queue = self.state.prompt_queue_mut(target, session.as_deref());
        queue.items.push(item);
        queue.paused = false;
        queue.collapsed = false;
        self.dispatch_queued(target, 0, false)
    }

    pub(super) fn dispatch_queued(&mut self, target: PermissionTarget, index: usize, explicit: bool) -> Task<Message> {
        if self.composer_busy(target) || self.state.permission_saving(target) || self.state.model_saving(target) {
            return Task::none();
        }
        let running = self.composer_running(target);
        let Some(session) = self.state.permission_task(target).map(str::to_owned) else { return Task::none(); };
        if !explicit && (running || (target == PermissionTarget::CodeChat && !self.state.code_chat.open)) {
            return Task::none();
        }
        let Some(queue) = self.state.prompt_queue(target) else { return Task::none(); };
        if index >= queue.items.len() || (!explicit && queue.paused) {
            return Task::none();
        }
        let Some(client) = self.state.client.clone() else {
            return if explicit { self.notify_toast("本地内核尚未连接", true) } else { Task::none() };
        };
        let queue = self.state.prompt_queue_mut(target, Some(&session));
        queue.paused = false;
        let item = queue.items.remove(index);
        self.dispatch_composer(target, client, Some(session), item, Some(index), running)
    }

    pub(super) fn send_composer(&mut self, target: PermissionTarget) -> Task<Message> {
        if self.composer_busy(target) || !self.state.composer_has_content(target) {
            return Task::none();
        }
        if self.state.permission_saving(target) {
            return self.notify_toast("正在保存会话权限，请稍后再发送", false);
        }
        if self.state.model_saving(target) {
            return self.notify_toast("正在保存会话模型，请稍后再发送", false);
        }
        let Some(client) = self.state.client.clone() else {
            return self.notify_toast("本地内核尚未连接", true);
        };
        let session = self.state.permission_task(target).map(str::to_owned);
        let running = self.composer_running(target);
        let item = self.state.take_composer(target);
        self.dispatch_composer(target, client, session, item, None, running)
    }

    pub(super) fn detach_new_send(&mut self, target: PermissionTarget) {
        for pending in &mut self.state.pending_user_messages {
            if pending.target == target && pending.session.is_none() { pending.detached = true; }
        }
    }

    pub(super) fn dispatch_composer(
        &mut self, target: PermissionTarget, client: Arc<KernelClient>, session: Option<String>,
        item: QueuedPrompt, queue_index: Option<usize>, interject: bool,
    ) -> Task<Message> {
        let sidebar_mode = match target {
            PermissionTarget::Main => {
                self.state.sending = true;
                self.state.hero_mode = false;
                self.state.workspace_menu_open = false;
                self.state.model_menu_open = false;
                self.state.perm_menu_open = false;
                self.state.sidebar_mode
            }
            PermissionTarget::CodeChat => {
                self.state.code_chat.sending = true;
                self.state.code_chat.perm_menu_open = false;
                self.state.code_chat.model_menu_open = false;
                self.state.code_chat.mode.unwrap_or(SidebarMode::Code)
            }
        };
        let ws = (sidebar_mode == SidebarMode::Code).then(|| self.state.active_workspace());
        let perm = session.is_none().then(|| self.state.permission_mode(target).to_owned());
        let generation = self.state.new_turn_generation(target);
        let mode = if sidebar_mode == SidebarMode::Chat { "chat" } else { "code" };
        let existing = session.clone();
        let prompt = format!("{}{}", item.context.as_deref().unwrap_or_default(), item.text.trim());
        let paths = item.attachments.clone();
        static SEND_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let serial = SEND_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let request_id = format!("iced-{stamp}-{serial}");
        if target == PermissionTarget::Main && self.state.chat_history_start.is_none() {
            self.state.chat_history_start = Some(self.state.chat_history_start());
        }
        self.state.pending_user_messages.push(PendingUserMessage::new(
            request_id.clone(), target, session.clone(), &prompt, &paths,
        ));
        let follow = if target == PermissionTarget::Main && (queue_index.is_none() || !self.state.chat_scrolled_away) {
            self.state.chat_scrolled_away = false;
            operation::snap_to(views::chat::chat_scroll_id(), scrollable::RelativeOffset::START)
        } else { Task::none() };
        let wire_id = request_id.clone();
        let send = Task::perform(
            async move {
                let (task_id, result) = tokio::task::spawn_blocking(move || {
                    let task_id = match existing {
                        Some(id) => id,
                        None => match client.create_session(ws.as_deref(), mode) {
                            Ok(id) => id,
                            Err(e) => return (String::new(), Err(format!("创建会话失败: {e:#}"))),
                        },
                    };
                    let result = if interject {
                        client.interject_with_attachments(&task_id, &prompt, &paths, &wire_id)
                            .map_err(|e| format!("插话失败: {e:#}"))
                    } else {
                        client.send_prompt_with_attachments(&task_id, &prompt, perm.as_deref(), &paths, generation.as_ref(), &wire_id)
                            .map_err(|e| format!("发送失败: {e:#}"))
                    };
                    (task_id, result)
                }).await.unwrap_or_else(|e| (String::new(), Err(e.to_string())));
                Message::ComposerSent { target, session, task_id, request_id, item, queue_index, result }
            },
            |message| message,
        );
        Task::batch([follow, send])
    }

    pub(super) fn poll_main_chat(&self, task_id: String) -> Task<Message> {
        let Some(client) = self.state.client.clone() else { return Task::none(); };
        let after_seq = if self.state.active_task_id.as_deref() == Some(task_id.as_str()) {
            self.state.events.cursor()
        } else {
            None
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let task = client.get_task(&task_id).ok();
                    let page = client.get_task_events_after(&task_id, after_seq).ok();
                    (task_id, task, page)
                }).await.unwrap_or_default()
            },
            |(task_id, task, page)| match page {
                Some(page) => Message::TaskEventsDelta {
                    task_id,
                    task,
                    events: page.events,
                    reset: page.reset,
                    high_water: page.high_water,
                },
                None => Message::TaskPolled {
                    task_id,
                    task,
                    events: None,
                },
            },
        )
    }

    pub(super) fn poll_code_chat(&self, task_id: String) -> Task<Message> {
        let Some(client) = self.state.client.clone() else { return Task::none(); };
        let after_seq = if self.state.code_chat.task_id.as_deref() == Some(task_id.as_str()) {
            self.state.code_chat.events.cursor()
        } else {
            None
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client
                        .get_task_events_after(&task_id, after_seq)
                        .ok()
                        .map(|page| (task_id, page))
                })
                .await
                .ok()
                .flatten()
            },
            |res| match res {
                Some((task_id, page)) => Message::CodeChatEventsDelta {
                    task_id,
                    events: page.events,
                    reset: page.reset,
                    high_water: page.high_water,
                },
                None => Message::CodeChatEventsDelta {
                    task_id: String::new(),
                    events: Vec::new(),
                    reset: false,
                    high_water: None,
                },
            },
        )
    }

}
