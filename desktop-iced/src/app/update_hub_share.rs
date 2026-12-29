//! Host & Guest live session sharing logic for QuickAgent Hub.

use super::*;
use crate::kernel::hub_share::{GuestShareConn, GuestShareEvent, HostShareConn, HostShareEvent};
use HubAction as A;
use quickagent_bridge::hub_inbox::redact_sensitive_text;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

pub(crate) struct HostShareSession {
    pub conn: Option<HostShareConn>,
    pub room_id: String,
    pub room_name: String,
    pub task_id: String,
    pub share_id: String,
    pub mode: HubShareMode,
    pub guests: Vec<HubShareGuest>,
    pub pending_requests: Vec<(String, String)>,
    pub remote_draft: Option<(String, String)>,
    pub last_snapshot_sig: u64,
    pub connected: bool,
}

pub(crate) struct GuestShareSession {
    pub conn: Option<GuestShareConn>,
    #[allow(dead_code)]
    pub room_id: String,
    pub share_id: String,
    pub host_name: String,
    pub title: String,
    pub workspace: String,
    pub mode: HubShareMode,
    pub can_control: bool,
    pub requested_control: bool,
    pub guests: Vec<HubShareGuest>,
    pub snapshot: HubShareSnapshot,
    pub remote_draft: Option<(String, String)>,
    pub draft: String,
    pub observe_draft: String,
    pub last_draft_sent: Option<Instant>,
    pub status_msg: String,
    pub connected: bool,
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn snapshot_signature(snap: &HubShareSnapshot) -> u64 {
    let mut hasher = DefaultHasher::new();
    snap.title.hash(&mut hasher);
    snap.workspace.hash(&mut hasher);
    snap.status.hash(&mut hasher);
    snap.host_draft.hash(&mut hasher);
    snap.blocks.len().hash(&mut hasher);
    for b in &snap.blocks {
        b.role.hash(&mut hasher);
        b.label.hash(&mut hasher);
        b.text.hash(&mut hasher);
        b.status.hash(&mut hasher);
        b.streaming.hash(&mut hasher);
    }
    hasher.finish()
}

impl QuickAgentApp {
    pub(super) fn build_host_share_snapshot(&self) -> HubShareSnapshot {
        let title = self
            .state
            .active_task_id
            .as_deref()
            .and_then(|id| self.state.tasks.iter().find(|t| t.task_id == id))
            .and_then(|t| t.title.as_deref())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or("主会话")
            .to_owned();
        let workspace = workspace_basename(&self.state.active_workspace()).to_owned();
        let status = if self.state.outside_approval().is_some() {
            "waiting_approval"
        } else if self.state.is_active_running() {
            "running"
        } else {
            "idle"
        }
        .to_owned();

        let total = self.state.transcript_blocks.len();
        let start = total.saturating_sub(60);
        let mut blocks = Vec::with_capacity(total - start);
        for blk in &self.state.transcript_blocks[start..] {
            match blk {
                TranscriptBlock::User {
                    text, interjection, ..
                } => {
                    blocks.push(HubShareBlock {
                        role: "user".into(),
                        label: if *interjection { "插话".into() } else { "用户".into() },
                        text: redact_sensitive_text(&truncate_str(text, 4000)),
                        status: String::new(),
                        streaming: false,
                    });
                }
                TranscriptBlock::Assistant {
                    text,
                    streaming,
                    tool_progress,
                    ..
                } => {
                    let body = if !text.trim().is_empty() {
                        truncate_str(text, 6000)
                    } else if let Some(tp) = tool_progress {
                        truncate_str(tp, 400)
                    } else if *streaming {
                        "正在思考并生成回复…".into()
                    } else {
                        continue;
                    };
                    blocks.push(HubShareBlock {
                        role: "assistant".into(),
                        label: "QuickAgent".into(),
                        text: redact_sensitive_text(&body),
                        status: if *streaming { "streaming".into() } else { "done".into() },
                        streaming: *streaming,
                    });
                }
                TranscriptBlock::Tool {
                    name,
                    status,
                    result_preview,
                    ..
                } => {
                    blocks.push(HubShareBlock {
                        role: "tool".into(),
                        label: truncate_str(name, 80),
                        text: redact_sensitive_text(&truncate_str(result_preview, 400)),
                        status: status.clone(),
                        streaming: status == "running",
                    });
                }
                TranscriptBlock::Subagent {
                    title,
                    status,
                    summary,
                    ..
                } => {
                    blocks.push(HubShareBlock {
                        role: "tool".into(),
                        label: format!("子任务 · {}", truncate_str(title, 60)),
                        text: truncate_str(summary, 300),
                        status: status.clone(),
                        streaming: status == "running",
                    });
                }
                TranscriptBlock::TurnError { message, .. } => {
                    blocks.push(HubShareBlock {
                        role: "error".into(),
                        label: "执行异常".into(),
                        text: truncate_str(message, 600),
                        status: "error".into(),
                        streaming: false,
                    });
                }
                TranscriptBlock::ObserverCard { .. } => {}
            }
        }

        HubShareSnapshot {
            title: truncate_str(&title, 80),
            workspace: truncate_str(&workspace, 80),
            status,
            host_draft: redact_sensitive_text(&truncate_str(&self.state.draft, 500)),
            blocks,
        }
    }

    pub(super) fn update_hub_share(&mut self, action: A) -> Task<Message> {
        match action {
            A::ShareStart { room_id, mode } => {
                let Some(device) = self.hub.device.clone() else {
                    self.hub.error = "请先登录 Hub".into();
                    return Task::none();
                };
                let Some(task_id) = self.state.active_task_id.clone() else {
                    self.hub.error = "请先在主界面打开或发起一个会话再共享".into();
                    return Task::none();
                };
                let Some(room) = self.hub.rooms.iter().find(|r| r.id == room_id) else {
                    self.hub.error = "目标 Hub 房间不存在".into();
                    return Task::none();
                };
                let room_name = room.name.clone();
                let snap = self.build_host_share_snapshot();
                let conn = HostShareConn::connect(
                    device,
                    room_id.clone(),
                    mode,
                    snap.title.clone(),
                    snap.workspace.clone(),
                );
                let sig = snapshot_signature(&snap);
                conn.send_snapshot(&snap);
                self.hub.host_share = Some(HostShareSession {
                    conn: Some(conn),
                    room_id,
                    room_name: room_name.clone(),
                    task_id,
                    share_id: String::new(),
                    mode,
                    guests: Vec::new(),
                    pending_requests: Vec::new(),
                    remote_draft: None,
                    last_snapshot_sig: sig,
                    connected: false,
                });
                self.hub.error.clear();
                self.hub.notice = format!(
                    "已向「{room_name}」共享当前会话（{}）",
                    if mode == HubShareMode::Control {
                        "协作操控"
                    } else {
                        "仅观看"
                    }
                );
                self.notify_toast(self.hub.notice.clone(), false)
            }
            A::ShareStop => {
                if self.hub.host_share.take().is_some() {
                    self.hub.notice = "已结束实时会话共享".into();
                    return self.notify_toast("已结束实时会话共享", false);
                }
                Task::none()
            }
            A::ShareSetMode(mode) => {
                if let Some(host) = self.hub.host_share.as_mut() {
                    host.mode = mode;
                    if mode == HubShareMode::Observe {
                        host.remote_draft = None;
                        for g in &mut host.guests {
                            g.can_control = false;
                        }
                    } else {
                        for g in &mut host.guests {
                            g.can_control = true;
                        }
                    }
                    if let Some(conn) = &host.conn {
                        conn.send_set_mode(mode);
                    }
                    let msg = if mode == HubShareMode::Control {
                        "已切换为协作操控模式"
                    } else {
                        "已切回仅观看模式（已收回远端操控权）"
                    };
                    self.hub.notice = msg.into();
                    return self.notify_toast(msg, false);
                }
                Task::none()
            }
            A::ShareGrantControl { guest_id, allowed } => {
                if let Some(host) = self.hub.host_share.as_mut() {
                    host.pending_requests.retain(|(id, _)| id != &guest_id);
                    if allowed {
                        host.mode = HubShareMode::Control;
                    }
                    if let Some(g) = host.guests.iter_mut().find(|g| g.id == guest_id) {
                        g.can_control = allowed;
                    }
                    if !allowed
                        && host
                            .remote_draft
                            .as_ref()
                            .is_some_and(|(id, _)| id == &guest_id)
                    {
                        host.remote_draft = None;
                    }
                    if let Some(conn) = &host.conn {
                        conn.send_grant_control(&guest_id, allowed);
                    }
                    let msg = if allowed {
                        "已同意对方协作操控当前会话"
                    } else {
                        "已收回对方操控权限"
                    };
                    return self.notify_toast(msg, false);
                }
                Task::none()
            }
            A::ShareDismissRequest(guest_id) => {
                if let Some(host) = self.hub.host_share.as_mut() {
                    host.pending_requests.retain(|(id, _)| id != &guest_id);
                    if let Some(conn) = &host.conn {
                        conn.send_grant_control(&guest_id, false);
                    }
                }
                Task::none()
            }
            A::ShareJoin { room_id, share_id } => {
                let Some(device) = self.hub.device.clone() else {
                    return Task::none();
                };
                if let Some(room) = self.hub.rooms.iter().find(|r| r.id == room_id)
                    && let Some(summary) = room.shares.iter().find(|s| s.share_id == share_id)
                {
                    if summary.host_id == device.id {
                        self.hub.error = "这是你本人发起的共享，请在主界面顶部状态条管理".into();
                        return Task::none();
                    }
                    let conn = GuestShareConn::connect(device, room_id.clone(), share_id.clone());
                    self.hub.guest_share = Some(GuestShareSession {
                        conn: Some(conn),
                        room_id,
                        share_id,
                        host_name: summary.host_name.clone(),
                        title: summary.title.clone(),
                        workspace: summary.workspace.clone(),
                        mode: summary.mode,
                        can_control: summary.mode == HubShareMode::Control,
                        requested_control: false,
                        guests: summary.guests.clone(),
                        snapshot: HubShareSnapshot {
                            title: summary.title.clone(),
                            workspace: summary.workspace.clone(),
                            status: "connecting".into(),
                            host_draft: String::new(),
                            blocks: Vec::new(),
                        },
                        remote_draft: None,
                        draft: String::new(),
                        observe_draft: String::new(),
                        last_draft_sent: None,
                        status_msg: "正在连接共享会话…".into(),
                        connected: false,
                    });
                    self.hub.error.clear();
                }
                Task::none()
            }
            A::ShareLeave => {
                self.hub.guest_share = None;
                Task::none()
            }
            A::ShareRequestControl => {
                if let Some(guest) = self.hub.guest_share.as_mut() {
                    if !guest.can_control {
                        guest.requested_control = true;
                        guest.status_msg = "已向分享方发送操控申请，等待对方同意…".into();
                        if let Some(conn) = &guest.conn {
                            conn.send_request_control();
                        }
                    }
                }
                Task::none()
            }
            A::ShareGuestDraft(text) => {
                if let Some(guest) = self.hub.guest_share.as_mut() {
                    guest.draft = text;
                    if guest.can_control {
                        let should_send = guest
                            .last_draft_sent
                            .is_none_or(|t| t.elapsed() >= Duration::from_millis(100))
                            || guest.draft.is_empty();
                        if should_send {
                            guest.last_draft_sent = Some(Instant::now());
                            if let Some(conn) = &guest.conn {
                                conn.send_draft(&guest.draft);
                            }
                        }
                    }
                }
                Task::none()
            }
            A::ShareGuestSend => {
                if let Some(guest) = self.hub.guest_share.as_mut() {
                    if !guest.can_control {
                        self.hub.error = "当前为仅观看模式，请先申请操控授权".into();
                        return Task::none();
                    }
                    let text = guest.draft.trim().to_owned();
                    if text.is_empty() {
                        return Task::none();
                    }
                    let req_id = uuid::Uuid::new_v4().to_string();
                    let action = if guest.snapshot.status == "running" {
                        "interject"
                    } else {
                        "send"
                    };
                    if let Some(conn) = &guest.conn {
                        conn.send_action(&req_id, action, &text);
                    }
                    guest.draft.clear();
                    guest.last_draft_sent = Some(Instant::now());
                    guest.status_msg = "已发送至对方会话执行…".into();
                }
                Task::none()
            }
            A::ShareGuestStop => {
                if let Some(guest) = self.hub.guest_share.as_mut() {
                    if !guest.can_control {
                        return Task::none();
                    }
                    let req_id = uuid::Uuid::new_v4().to_string();
                    if let Some(conn) = &guest.conn {
                        conn.send_action(&req_id, "stop", "");
                    }
                    guest.status_msg = "已请求停止对方当前轮次…".into();
                }
                Task::none()
            }
            A::SharePoll => self.poll_hub_share(),
            _ => Task::none(),
        }
    }

    pub(super) fn poll_hub_share(&mut self) -> Task<Message> {
        let mut tasks: Vec<Task<Message>> = Vec::new();

        // 1. Drain Host relay events & push snapshot delta if main session changed.
        let mut host_events = Vec::new();
        if let Some(host) = self.hub.host_share.as_ref()
            && let Some(conn) = &host.conn
        {
            host_events = conn.drain_events();
        }
        let mut close_host_reason: Option<String> = None;
        let mut pending_actions = Vec::new();
        for ev in host_events {
            match ev {
                HostShareEvent::Ready { share_id, mode } => {
                    if let Some(host) = self.hub.host_share.as_mut() {
                        host.share_id = share_id;
                        host.mode = mode;
                        host.connected = true;
                        host.last_snapshot_sig = 0; // force initial push after ready
                    }
                }
                HostShareEvent::GuestsUpdated { mode, guests } => {
                    if let Some(host) = self.hub.host_share.as_mut() {
                        if let Some(m) = mode {
                            host.mode = m;
                        }
                        let active_ids: std::collections::HashSet<&str> =
                            guests.iter().map(|g| g.id.as_str()).collect();
                        host.pending_requests
                            .retain(|(id, _)| active_ids.contains(id.as_str()));
                        if let Some((draft_id, _)) = &host.remote_draft
                            && !active_ids.contains(draft_id.as_str())
                        {
                            host.remote_draft = None;
                        }
                        host.guests = guests;
                    }
                }
                HostShareEvent::RequestControl {
                    guest_id,
                    guest_name,
                } => {
                    if let Some(host) = self.hub.host_share.as_mut() {
                        if !host.pending_requests.iter().any(|(id, _)| id == &guest_id) {
                            host.pending_requests
                                .push((guest_id.clone(), guest_name.clone()));
                        }
                        let room_id = host.room_id.clone();
                        self.hub.push_notification(HubNotification {
                            id: format!("ctrl:{guest_id}"),
                            title: format!("协作操控申请 · {guest_name}"),
                            body: "对方申请直接向你当前共享的会话发送指令".into(),
                            room_id,
                            open_inbox: false,
                            control_request: Some((guest_id, guest_name.clone())),
                        });
                        tasks.push(self.notify_toast(
                            format!("「{guest_name}」申请协作操控当前共享会话"),
                            false,
                        ));
                    }
                }
                HostShareEvent::RemoteDraft {
                    guest_id,
                    guest_name,
                    text,
                } => {
                    if let Some(host) = self.hub.host_share.as_mut() {
                        if text.trim().is_empty() {
                            if host
                                .remote_draft
                                .as_ref()
                                .is_some_and(|(id, _)| id == &guest_id)
                            {
                                host.remote_draft = None;
                            }
                        } else {
                            host.remote_draft = Some((guest_id, format!("{guest_name} 正在输入：{text}")));
                        }
                    }
                }
                HostShareEvent::RemoteAction {
                    req_id,
                    guest_id,
                    guest_name,
                    actor,
                    action,
                    text,
                } => {
                    pending_actions.push((req_id, guest_id, guest_name, actor, action, text));
                }
                HostShareEvent::Closed(reason) => {
                    close_host_reason = Some(reason);
                }
            }
        }
        if let Some(reason) = close_host_reason {
            self.hub.host_share = None;
            tasks.push(self.notify_toast(reason, true));
        }

        // Execute verified remote actions strictly against the shared task_id.
        for (req_id, guest_id, guest_name, _actor, action, text) in pending_actions {
            let Some(host) = self.hub.host_share.as_ref() else {
                continue;
            };
            let allowed = host.mode == HubShareMode::Control
                && host
                    .guests
                    .iter()
                    .any(|g| g.id == guest_id && g.can_control);
            if !allowed {
                if let Some(conn) = &host.conn {
                    conn.send_action_ack(&req_id, &guest_id, false, "操控权限已收回");
                }
                continue;
            }
            if self.state.active_task_id.as_deref() != Some(host.task_id.as_str()) {
                if let Some(conn) = &host.conn {
                    conn.send_action_ack(
                        &req_id,
                        &guest_id,
                        false,
                        "分享方当前已切换到其他会话，暂未执行",
                    );
                }
                continue;
            }
            let shared_task_id = host.task_id.clone();
            if action == "stop" {
                if let Some(conn) = &host.conn {
                    conn.send_action_ack(&req_id, &guest_id, true, "已发送停止信号");
                }
                tasks.push(self.update(Message::CancelRunningTask));
                tasks.push(self.notify_toast(format!("同事「{guest_name}」停止了当前轮次"), false));
            } else if matches!(action.as_str(), "send" | "interject") && !text.trim().is_empty() {
                if let Some(client) = self.state.client.clone() {
                    if let Some(conn) = &host.conn {
                        conn.send_action_ack(&req_id, &guest_id, true, "已提交执行");
                    }
                    let running = self.composer_running(PermissionTarget::Main);
                    let tagged = format!("[协作 · {guest_name}] {}", text.trim());
                    tasks.push(self.dispatch_composer(
                        PermissionTarget::Main,
                        client,
                        Some(shared_task_id),
                        QueuedPrompt {
                            text: tagged,
                            attachments: Vec::new(),
                            context: None,
                        },
                        None,
                        running || action == "interject",
                    ));
                    tasks.push(self.notify_toast(
                        format!("同事「{guest_name}」发送了协作指令"),
                        false,
                    ));
                } else if let Some(conn) = &host.conn {
                    conn.send_action_ack(&req_id, &guest_id, false, "分享方本地内核未就绪");
                }
            }
        }

        // Push fresh Host snapshot whenever the shared task is active and changed.
        if let Some(host) = self.hub.host_share.as_ref()
            && host.connected
            && self.state.active_task_id.as_deref() == Some(host.task_id.as_str())
        {
            let snap = self.build_host_share_snapshot();
            let sig = snapshot_signature(&snap);
            if sig != host.last_snapshot_sig
                && let Some(host_mut) = self.hub.host_share.as_mut()
            {
                host_mut.last_snapshot_sig = sig;
                if let Some(conn) = &host_mut.conn {
                    conn.send_snapshot(&snap);
                }
            }
        }

        // 2. Drain Guest relay events.
        let mut guest_events = Vec::new();
        if let Some(guest) = self.hub.guest_share.as_ref()
            && let Some(conn) = &guest.conn
        {
            guest_events = conn.drain_events();
        }
        let mut ended_reason: Option<String> = None;
        for ev in guest_events {
            match ev {
                GuestShareEvent::Ready {
                    share_id,
                    host_name,
                    title,
                    workspace,
                    mode,
                    can_control,
                    guests,
                } => {
                    if let Some(g) = self.hub.guest_share.as_mut() {
                        g.share_id = share_id;
                        g.host_name = host_name;
                        g.title = title;
                        g.workspace = workspace;
                        g.mode = mode;
                        g.can_control = can_control;
                        g.guests = guests;
                        g.connected = true;
                        g.status_msg = if can_control {
                            "已连接 · 可协作操控".into()
                        } else {
                            "已连接 · 仅观看".into()
                        };
                    }
                }
                GuestShareEvent::Snapshot(snap) => {
                    if let Some(g) = self.hub.guest_share.as_mut() {
                        if !snap.title.is_empty() {
                            g.title = snap.title.clone();
                        }
                        if !snap.workspace.is_empty() {
                            g.workspace = snap.workspace.clone();
                        }
                        g.snapshot = snap;
                    }
                }
                GuestShareEvent::ControlUpdated {
                    mode,
                    can_control,
                    guests,
                } => {
                    if let Some(g) = self.hub.guest_share.as_mut() {
                        g.mode = mode;
                        g.can_control = can_control;
                        g.guests = guests;
                        if can_control {
                            g.requested_control = false;
                            g.status_msg = "分享方已授权你协作操控此会话".into();
                        } else {
                            g.requested_control = false;
                            g.status_msg = "当前为仅观看模式".into();
                        }
                    }
                }
                GuestShareEvent::RemoteDraft { guest_name, text } => {
                    if let Some(g) = self.hub.guest_share.as_mut() {
                        if text.trim().is_empty() {
                            g.remote_draft = None;
                        } else {
                            g.remote_draft = Some((guest_name, text));
                        }
                    }
                }
                GuestShareEvent::ActionAck { accepted, reason } => {
                    if let Some(g) = self.hub.guest_share.as_mut() {
                        g.status_msg = if reason.is_empty() {
                            if accepted { "对方已接收并执行".into() } else { "操作被拒绝".into() }
                        } else {
                            reason
                        };
                    }
                }
                GuestShareEvent::Error(err) => {
                    self.hub.error = err;
                }
                GuestShareEvent::Ended(reason) => {
                    ended_reason = Some(reason);
                }
            }
        }
        if let Some(reason) = ended_reason {
            self.hub.guest_share = None;
            self.hub.notice = reason.clone();
            tasks.push(self.notify_toast(reason, false));
        }

        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }
}
