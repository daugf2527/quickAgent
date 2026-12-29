//! Hub Task Inbox, Digital Employee Whitelist (Human Confirm vs AI Auto-Review),
//! clickable in-app notifications, read-only observer messaging, and chat right-click AI handoff.

use super::*;
use HubAction as A;
use quickagent_bridge::hub_inbox::{
    DelegationPolicy, HubInboxStore, HubPolicyStore, InboxStatus, InboxTask, load_inbox_from,
    load_policy_from, redact_sensitive_text, save_inbox_to, save_policy_to,
};
use std::path::PathBuf;

pub(crate) fn desktop_inbox_path() -> PathBuf {
    desktop_config_dir().join("hub-inbox-v1.json")
}

pub(crate) fn desktop_policy_path() -> PathBuf {
    desktop_config_dir().join("hub-policy-v1.json")
}

pub(crate) fn load_desktop_inbox() -> HubInboxStore {
    load_inbox_from(&desktop_inbox_path())
}

pub(crate) fn load_desktop_policy() -> HubPolicyStore {
    load_policy_from(&desktop_policy_path())
}

pub(crate) fn save_desktop_inbox(store: &HubInboxStore) {
    let _ = save_inbox_to(&desktop_inbox_path(), store);
}

pub(crate) fn save_desktop_policy(store: &HubPolicyStore) {
    let _ = save_policy_to(&desktop_policy_path(), store);
}

fn preview_line(s: &str, max_chars: usize) -> String {
    let clean = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (i, ch) in clean.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

impl Hub {
    pub fn pending_inbox_count(&self) -> usize {
        self.inbox
            .tasks
            .iter()
            .filter(|t| {
                matches!(
                    t.status,
                    InboxStatus::Pending | InboxStatus::NeedsHuman | InboxStatus::AiReviewing
                )
            })
            .count()
    }

    pub fn push_notification(&mut self, notif: HubNotification) {
        self.notifications.retain(|n| n.id != notif.id);
        self.notifications.insert(0, notif);
        if self.notifications.len() > 6 {
            self.notifications.truncate(6);
        }
    }

    pub fn colleague_policy(&self, sender_name: &str) -> DelegationPolicy {
        let key = sender_name.trim().to_ascii_lowercase();
        self.policy
            .colleagues
            .get(&key)
            .copied()
            .unwrap_or(DelegationPolicy::HumanConfirm)
    }

    pub fn build_room_context(&self, room_id: &str, anchor_seq: Option<i64>) -> String {
        let room_mails: Vec<&HubMail> = self
            .mails
            .iter()
            .filter(|m| m.room_id == room_id)
            .collect();
        let end_idx = match anchor_seq {
            Some(seq) => room_mails
                .iter()
                .position(|m| m.seq == seq)
                .map(|i| (i + 3).min(room_mails.len()))
                .unwrap_or(room_mails.len()),
            None => room_mails.len(),
        };
        let start_idx = end_idx.saturating_sub(15);
        room_mails[start_idx..end_idx]
            .iter()
            .map(|m| {
                let tag = match m.kind.as_str() {
                    "task" => "[任务] ",
                    "mention" => "[@Agent] ",
                    "agent" => "[Agent回复] ",
                    _ => "",
                };
                let marker = if anchor_seq == Some(m.seq) { "★ " } else { "" };
                format!("{marker}{}{}: {tag}{}", m.sender, if m.agent_name.is_some() { "" } else { "" }, m.text)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl QuickAgentApp {
    /// Called after applying a Hub `/sync` page to ingest new incoming messages into
    /// clickable notifications, the Task Inbox, and (for whitelisted colleagues) AI auto-review.
    pub(super) fn process_new_hub_messages(&mut self, new_mails: &[HubMail]) -> Task<Message> {
        let Some(me) = self.hub.device.as_ref().map(|d| d.id.clone()) else {
            return Task::none();
        };
        if !self.hub.initial_sync_done {
            self.hub.initial_sync_done = true;
            return Task::none();
        }
        let mut tasks = Vec::new();
        let mut inbox_dirty = false;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;

        for mail in new_mails {
            if mail.from == me {
                continue;
            }
            let room_name = self
                .hub
                .rooms
                .iter()
                .find(|r| r.id == mail.room_id)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| "Hub 会话".into());

            let is_my_mention = mail.kind == "mention"
                && mail.agent_owner.as_deref() == Some(me.as_str());
            let is_observe_note = mail.text.starts_with("[旁观建议]");
            let is_delegated = mail.kind == "task" || is_my_mention || is_observe_note;

            if is_delegated {
                let id = format!("hub:{}:{}", mail.room_id, mail.seq);
                if !self.hub.inbox.tasks.iter().any(|t| t.id == id) {
                    let context = self.hub.build_room_context(&mail.room_id, Some(mail.seq));
                    let policy = self.hub.colleague_policy(&mail.sender);
                    let ai_auto = policy == DelegationPolicy::AiAutoReview && !is_observe_note;
                    let item = InboxTask {
                        id: id.clone(),
                        room_id: mail.room_id.clone(),
                        room_name: room_name.clone(),
                        sender_id: mail.from.clone(),
                        sender_name: mail.sender.clone(),
                        from_ai: mail.kind == "agent",
                        kind: if is_observe_note {
                            "observe_note".into()
                        } else {
                            mail.kind.clone()
                        },
                        text: mail.text.clone(),
                        context,
                        status: if ai_auto {
                            InboxStatus::AiReviewing
                        } else {
                            InboxStatus::Pending
                        },
                        created_at: if mail.created_at > 0 { mail.created_at } else { now },
                        updated_at: now,
                        local_task_id: None,
                        result_summary: None,
                        replied: false,
                    };
                    self.hub.inbox.tasks.insert(0, item.clone());
                    inbox_dirty = true;

                    if ai_auto {
                        self.hub.push_notification(HubNotification {
                            id: format!("inbox:{id}"),
                            title: format!("数字员工审阅中 · {}", mail.sender),
                            body: preview_line(&mail.text, 72),
                            room_id: mail.room_id.clone(),
                            open_inbox: true,
                            control_request: None,
                        });
                        tasks.push(self.spawn_background_ai_review(item));
                    } else {
                        self.hub.push_notification(HubNotification {
                            id: format!("inbox:{id}"),
                            title: if is_observe_note {
                                format!("旁观建议 · {}", mail.sender)
                            } else {
                                format!("新待确认任务 · {}", mail.sender)
                            },
                            body: preview_line(&mail.text, 72),
                            room_id: mail.room_id.clone(),
                            open_inbox: !is_observe_note,
                            control_request: None,
                        });
                    }
                }
            } else if !self.hub.open || self.hub.selected != mail.room_id {
                // Clickable notification when Hub is closed or user is viewing another room.
                self.hub.push_notification(HubNotification {
                    id: format!("msg:{}:{}", mail.room_id, mail.seq),
                    title: format!("{} · {}", mail.sender, room_name),
                    body: preview_line(&mail.text, 72),
                    room_id: mail.room_id.clone(),
                    open_inbox: false,
                    control_request: None,
                });
            }
        }

        if inbox_dirty && self.persist_ui_prefs {
            save_desktop_inbox(&self.hub.inbox);
        }
        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }

    /// Launches an independent background QuickAgent session so a Digital Employee can review
    /// a whitelisted colleague's inbox task without disturbing the owner's active chat.
    fn spawn_background_ai_review(&self, item: InboxTask) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let ws = self.state.active_workspace();
        let prompt = format!(
            "【Hub 数字员工自动审阅任务】\n\
            - 任务 ID: {}\n\
            - 来源同事: {}（所在房间: {} / room_id={}）\n\
            - 任务内容:\n{}\n\n\
            - 相关聊天上下文:\n{}\n\n\
            请你先独立审阅该任务的安全性与明确度：\n\
            1. 如果任务清晰、合理且无破坏性风险，请在当前工作区完成分析/执行，完成后务必调用 `hub.inbox_update({{ id: \"{}\", status: \"completed\", result_summary: \"简明结论\" }})`，并调用 `hub.reply_room({{ room_id: \"{}\", text: \"简明结果回复\", inbox_id: \"{}\" }})` 回传结果。\n\
            2. 如果涉及高危操作、信息不明确或超出预期范围，请勿冒险执行，立即调用 `hub.inbox_update({{ id: \"{}\", status: \"needs_human\", result_summary: \"需要主人人工确认的原因\" }})` 退回人工确认。",
            item.id,
            item.sender_name,
            item.room_name,
            item.room_id,
            item.text,
            item.context,
            item.id,
            item.room_id,
            item.id,
            item.id,
        );
        let inbox_id = item.id.clone();
        Task::perform(
            async move {
                let res = tokio::task::spawn_blocking(move || -> Result<String, String> {
                    let task_id = client
                        .create_session(Some(&ws), "code")
                        .map_err(|e| e.to_string())?;
                    let wire_id = uuid::Uuid::new_v4().to_string();
                    client
                        .send_prompt_with_attachments(
                            &task_id,
                            &prompt,
                            Some("ask"),
                            &[],
                            None,
                            &wire_id,
                        )
                        .map_err(|e| e.to_string())?;
                    Ok(task_id)
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                (inbox_id, res)
            },
            |(id, res)| {
                if let Ok(tid) = res {
                    let path = desktop_inbox_path();
                    let mut store = load_inbox_from(&path);
                    if let Some(t) = store.tasks.iter_mut().find(|t| t.id == id) {
                        t.local_task_id = Some(tid);
                        t.status = InboxStatus::Running;
                        let _ = save_inbox_to(&path, &store);
                    }
                }
                Message::Hub(A::InboxReload)
            },
        )
    }

    pub(super) fn update_hub_inbox(&mut self, action: A) -> Task<Message> {
        match action {
            A::NotifClick(id) => {
                if let Some(pos) = self.hub.notifications.iter().position(|n| n.id == id) {
                    let notif = self.hub.notifications.remove(pos);
                    self.hub.open = true;
                    if !notif.room_id.is_empty()
                        && self.hub.rooms.iter().any(|r| r.id == notif.room_id)
                    {
                        self.hub.select_room_by_id(notif.room_id);
                    }
                    if notif.open_inbox {
                        self.hub.panel_open = true;
                        self.hub.panel_tab = HubPanelTab::Inbox;
                    }
                    return self.update_hub(A::InboxReload);
                }
                Task::none()
            }
            A::NotifDismiss(id) => {
                self.hub.notifications.retain(|n| n.id != id);
                Task::none()
            }
            A::ShareObserveDraft(text) => {
                if let Some(g) = self.hub.guest_share.as_mut() {
                    g.observe_draft = text;
                }
                Task::none()
            }
            A::ShareObserveSend => {
                let payload = self.hub.guest_share.as_mut().and_then(|g| {
                    let trimmed = g.observe_draft.trim().to_owned();
                    if trimmed.is_empty() {
                        return None;
                    }
                    g.observe_draft.clear();
                    g.status_msg = "已发送旁观建议，对方将收到应用内通知弹窗".into();
                    Some((g.room_id.clone(), format!("[旁观建议] {trimmed}")))
                });
                let Some((room_id, text)) = payload else {
                    return Task::none();
                };
                let client_id = uuid::Uuid::new_v4().to_string();
                return self.hub.send_raw_message(&room_id, &client_id, "text", &text);
            }
            A::OpenMsgMenu(seq) => {
                if let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq) {
                    self.hub.msg_menu = Some(HubMsgContextMenu {
                        seq,
                        room_id: mail.room_id.clone(),
                        anchor: self.state.image_menu_anchor,
                    });
                }
                Task::none()
            }
            A::CloseMsgMenu => {
                self.hub.msg_menu = None;
                Task::none()
            }
            A::CopyMsg(seq) => {
                self.hub.msg_menu = None;
                if let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq) {
                    let text = mail.text.clone();
                    return Task::batch([
                        iced::clipboard::write(text),
                        self.notify_toast("已复制聊天消息", false),
                    ]);
                }
                Task::none()
            }
            A::SaveMsgToInbox(seq) => {
                self.hub.msg_menu = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let id = format!("hub:{}:{}", mail.room_id, mail.seq);
                if !self.hub.inbox.tasks.iter().any(|t| t.id == id) {
                    let room_name = self
                        .hub
                        .rooms
                        .iter()
                        .find(|r| r.id == mail.room_id)
                        .map(|r| r.name.clone())
                        .unwrap_or_else(|| "Hub 会话".into());
                    let context = self.hub.build_room_context(&mail.room_id, Some(mail.seq));
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as i64;
                    self.hub.inbox.tasks.insert(
                        0,
                        InboxTask {
                            id,
                            room_id: mail.room_id,
                            room_name,
                            sender_id: mail.from,
                            sender_name: mail.sender,
                            from_ai: mail.kind == "agent",
                            kind: "manual".into(),
                            text: mail.text,
                            context,
                            status: InboxStatus::Pending,
                            created_at: now,
                            updated_at: now,
                            local_task_id: None,
                            result_summary: None,
                            replied: false,
                        },
                    );
                    if self.persist_ui_prefs {
                        save_desktop_inbox(&self.hub.inbox);
                    }
                }
                self.hub.panel_open = true;
                self.hub.panel_tab = HubPanelTab::Inbox;
                self.notify_toast("已加入任务收件箱", false)
            }
            A::HandToAi(seq) => {
                self.hub.msg_menu = None;
                let Some(mail) = self.hub.mails.iter().find(|m| m.seq == seq).cloned() else {
                    return Task::none();
                };
                let room_name = self
                    .hub
                    .rooms
                    .iter()
                    .find(|r| r.id == mail.room_id)
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| "Hub 聊天".into());
                let context = self.hub.build_room_context(&mail.room_id, Some(mail.seq));
                let prompt = format!(
                    "请结合以下 Hub 聊天上下文（房间「{room_name}」，room_id={}），分析并处理「{}」发来的这条消息：\n\n\
                    【目标消息】\n{}\n\n\
                    【最近聊天上下文】\n{}\n\n\
                    请先自主判断你需要做什么（查代码、排查问题、修改或起草回复）；完成后如需回发到该聊天室，可调用 `hub.reply_room`。",
                    mail.room_id, mail.sender, mail.text, context
                );
                self.hub.open = false;
                self.hub.guest_share = None;
                self.state.editor_overview = false;
                let mode = self.state.sidebar_mode;
                let mut tasks = vec![self.start_new_main_session(mode)];
                self.state.set_draft(prompt);
                if let Some(client) = self.state.client.clone() {
                    let item = self.state.take_composer(PermissionTarget::Main);
                    tasks.push(self.dispatch_composer(
                        PermissionTarget::Main,
                        client,
                        None,
                        item,
                        None,
                        false,
                    ));
                }
                Task::batch(tasks)
            }
            A::InboxExecute { id, auto_send } => {
                let Some(idx) = self.hub.inbox.tasks.iter().position(|t| t.id == id) else {
                    return Task::none();
                };
                let item = self.hub.inbox.tasks[idx].clone();
                let prompt = format!(
                    "【来自 Hub 任务收件箱】\n\
                    - 任务 ID: {}\n\
                    - 来源: {}（房间「{}」，room_id={}）\n\
                    - 任务内容:\n{}\n\n\
                    - 聊天上下文:\n{}\n\n\
                    请先分析需要执行的操作并完成任务；完成后可调用 `hub.inbox_update({{ id: \"{}\", status: \"completed\", result_summary: \"...\" }})` 记录结果，必要时调用 `hub.reply_room` 回复对方。",
                    item.id,
                    item.sender_name,
                    item.room_name,
                    item.room_id,
                    item.text,
                    item.context,
                    item.id
                );
                self.hub.inbox.tasks[idx].status = InboxStatus::Running;
                if self.persist_ui_prefs {
                    save_desktop_inbox(&self.hub.inbox);
                }
                self.hub.open = false;
                self.hub.guest_share = None;
                self.state.editor_overview = false;
                let mode = self.state.sidebar_mode;
                let mut tasks = vec![self.start_new_main_session(mode)];
                self.state.set_draft(prompt);
                if auto_send
                    && let Some(client) = self.state.client.clone()
                {
                    let queued = self.state.take_composer(PermissionTarget::Main);
                    tasks.push(self.dispatch_composer(
                        PermissionTarget::Main,
                        client,
                        None,
                        queued,
                        None,
                        false,
                    ));
                }
                Task::batch(tasks)
            }
            A::InboxDismiss(id) => {
                if let Some(t) = self.hub.inbox.tasks.iter_mut().find(|t| t.id == id) {
                    t.status = InboxStatus::Dismissed;
                    if self.persist_ui_prefs {
                        save_desktop_inbox(&self.hub.inbox);
                    }
                }
                Task::none()
            }
            A::InboxReply(id) => {
                let Some(item) = self.hub.inbox.tasks.iter().find(|t| t.id == id).cloned() else {
                    return Task::none();
                };
                let summary = item
                    .result_summary
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("已收到并处理完成");
                let body = redact_sensitive_text(&format!(
                    "【任务已完成 · {}】\n{}",
                    preview_line(&item.text, 36),
                    summary
                ));
                if let Some(t) = self.hub.inbox.tasks.iter_mut().find(|t| t.id == id) {
                    t.replied = true;
                    t.status = InboxStatus::Completed;
                    if self.persist_ui_prefs {
                        save_desktop_inbox(&self.hub.inbox);
                    }
                }
                let client_id = uuid::Uuid::new_v4().to_string();
                self.hub.send_raw_message(&item.room_id, &client_id, "text", &body)
            }
            A::InboxReload => {
                if self.persist_ui_prefs {
                    self.hub.inbox = load_desktop_inbox();
                }
                Task::none()
            }
            A::PolicyColleagueInput(v) => {
                self.hub.policy_input = v;
                Task::none()
            }
            A::PolicySet { colleague, ai_auto } => {
                let key = colleague.trim().to_ascii_lowercase();
                if key.is_empty() {
                    return Task::none();
                }
                self.hub.policy.colleagues.insert(
                    key,
                    if ai_auto {
                        DelegationPolicy::AiAutoReview
                    } else {
                        DelegationPolicy::HumanConfirm
                    },
                );
                self.hub.policy_input.clear();
                if self.persist_ui_prefs {
                    save_desktop_policy(&self.hub.policy);
                }
                let msg = if ai_auto {
                    format!("已授权「{}」走 AI 审阅自动接单", colleague.trim())
                } else {
                    format!("已将「{}」设为人工确认", colleague.trim())
                };
                self.notify_toast(msg, false)
            }
            A::PolicyRemove(colleague) => {
                let key = colleague.trim().to_ascii_lowercase();
                self.hub.policy.colleagues.remove(&key);
                if self.persist_ui_prefs {
                    save_desktop_policy(&self.hub.policy);
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }
}
