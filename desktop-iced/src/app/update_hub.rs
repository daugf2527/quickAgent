use super::*;
use crate::kernel::hub::{meeting_code, request, server_origin};
use crate::kernel::hub_voice::{self, Call, Control};
use HubAction as A;
use std::{collections::HashMap, fs, io::Write};

#[derive(Default)]
pub(crate) struct Hub {
    pub open: bool,
    pub device: Option<HubDevice>,
    legacy: Option<HubDevice>,
    pub server: String,
    pub name: String,
    pub password: String,
    pub invite_code: String,
    pub rooms: Vec<HubRoom>,
    pub invitations: Vec<HubMeeting>,
    pub active: Option<HubMeeting>,
    pub preview: Option<HubMeeting>,
    pub colleague: String,
    pub selected: String,
    pub mails: Vec<HubMail>,
    pub draft: String,
    pub editor: iced::widget::text_editor::Content,
    pub task: bool,
    pub project: String,
    pub agent_name: String,
    pub targets: HashMap<String, (String, bool)>,
    pub voice: Option<Call>,
    pub host_share: Option<HostShareSession>,
    pub guest_share: Option<GuestShareSession>,
    call_id: u64,
    pub code: String,
    pub notice: String,
    pub error: String,
    pub status: String,
    pub busy: bool,
    pub confirming: bool,
    pub panel_open: bool,
    pub panel_tab: HubPanelTab,
    pub inbox: quickagent_bridge::hub_inbox::HubInboxStore,
    pub policy: quickagent_bridge::hub_inbox::HubPolicyStore,
    pub policy_input: String,
    pub notifications: Vec<HubNotification>,
    pub msg_menu: Option<HubMsgContextMenu>,
    pub initial_sync_done: bool,
    polling: bool,
    serial: u64,
    cursor: i64,
    seen: HashMap<String, i64>,
    retry_id: Option<String>,
    drafts: HashMap<String, (String, bool, Option<String>)>,
    resume: Option<(String, String)>,
    deciding: Option<String>,
}

fn legacy_path() -> std::path::PathBuf {
    desktop_data_dir().join("hub-device-v1.json")
}

fn credentials() -> std::path::PathBuf {
    desktop_data_dir().join("hub-session-v2.json")
}

fn receipts() -> std::path::PathBuf {
    desktop_data_dir().join("hub-read-v2.json")
}

fn credentials_mirror() -> std::path::PathBuf {
    desktop_config_dir().join("hub-session-v2.json")
}

fn save_device(device: &HubDevice) -> std::io::Result<()> {
    fs::create_dir_all(desktop_data_dir())?;
    let payload = serde_json::to_vec(device)?;
    let write_secure = |path: &std::path::Path| -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut opts = fs::OpenOptions::new();
        opts.create(true).truncate(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(path)?;
        file.write_all(&payload)?;
        file.sync_all()
    };
    write_secure(&credentials())?;
    let _ = write_secure(&credentials_mirror());
    Ok(())
}

fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

impl Hub {
    pub fn load(persist: bool) -> Self {
        let mut hub = Self::default();
        if persist {
            hub.device = fs::read(credentials())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok());
            hub.legacy = fs::read(legacy_path())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok());
            hub.seen = fs::read(receipts())
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            hub.inbox = super::update_hub_inbox::load_desktop_inbox();
            hub.policy = super::update_hub_inbox::load_desktop_policy();
            if let Some(d) = hub.device.as_ref().or(hub.legacy.as_ref()) {
                hub.server = d.server.clone();
                hub.name = d.name.clone();
            }
            if let Some(d) = hub.device.as_ref() {
                let _ = save_device(d);
            }
            hub.status = "正在连接…".into();
        }
        hub
    }

    pub fn legacy_server(&self) -> Option<&str> {
        self.legacy.as_ref().map(|d| d.server.as_str())
    }

    pub fn can_upgrade(&self) -> bool {
        self.legacy_server()
            .and_then(|s| server_origin(s).ok())
            .is_some_and(|origin| server_origin(&self.server).ok().as_ref() == Some(&origin))
    }

    pub fn share_active(&self) -> bool {
        self.host_share.is_some() || self.guest_share.is_some()
    }

    pub(super) fn select_room_by_id(&mut self, id: String) {
        self.select(id);
    }

    pub(super) fn send_raw_message(
        &mut self,
        room_id: &str,
        client_id: &str,
        kind: &str,
        text: &str,
    ) -> Task<Message> {
        self.call(
            "messages",
            json!({
                "room_id": room_id,
                "client_id": client_id,
                "kind": kind,
                "text": text,
                "agent_id": null,
            }),
        )
    }

    fn key(&self, room: &str) -> String {
        self.device
            .as_ref()
            .map(|d| format!("{}:{}:{}", d.server, d.id, room))
            .unwrap_or_default()
    }

    pub fn unread(&self, room: &str) -> bool {
        let Some(d) = &self.device else { return false };
        let seen = self.seen.get(&self.key(room)).copied().unwrap_or(0);
        self.mails
            .iter()
            .rev()
            .any(|m| m.room_id == room && m.from != d.id && m.seq > seen)
            || (!self.seen.contains_key(&self.key(room))
                && self
                    .rooms
                    .iter()
                    .any(|r| r.id == room && r.kind == "meeting"))
    }

    fn read_selected(&mut self, persist: bool) {
        if self.open && !self.confirming && self.unread(&self.selected) {
            self.seen.insert(self.key(&self.selected), self.cursor);
            if persist {
                let _ = fs::write(
                    receipts(),
                    serde_json::to_vec(&self.seen).unwrap_or_default(),
                );
            }
        }
    }

    fn select(&mut self, id: String) {
        if id == self.selected {
            return;
        }
        if !self.selected.is_empty() {
            self.drafts.insert(
                self.selected.clone(),
                (
                    std::mem::take(&mut self.draft),
                    self.task,
                    self.retry_id.take(),
                ),
            );
        }
        self.voice = None;
        self.project.clear();
        self.agent_name.clear();
        self.selected = id;
        (self.draft, self.task, self.retry_id) =
            self.drafts.remove(&self.selected).unwrap_or_default();
        self.editor = iced::widget::text_editor::Content::with_text(&self.draft);
    }

    fn sign_out(&mut self, persist: bool, expired: bool) {
        let Some(d) = self.device.take() else { return };
        self.select(String::new());
        let mut next = Self {
            open: self.open,
            serial: self.serial,
            legacy: self.legacy.take(),
            server: d.server.clone(),
            name: d.name,
            seen: std::mem::take(&mut self.seen),
            ..Self::default()
        };
        if expired {
            next.resume = Some((d.server, d.id));
            next.drafts = std::mem::take(&mut self.drafts);
            next.error = "登录已过期，请重新登录".into();
        }
        if persist {
            let _ = fs::remove_file(credentials_mirror());
            if let Err(e) = fs::remove_file(credentials())
                && e.kind() != std::io::ErrorKind::NotFound
            {
                next.error = format!("本地会话文件清理失败：{e}");
            }
        }
        *self = next;
    }

    fn call(&mut self, op: &'static str, body: serde_json::Value) -> Task<Message> {
        let (server, token) = match op {
            "upgrade" if self.can_upgrade() => {
                let old = self.legacy.as_ref().unwrap();
                (old.server.clone(), Some(old.token.clone()))
            }
            "upgrade" => {
                self.error = "只能在原服务器升级".into();
                return Task::none();
            }
            "register" | "login" => (self.server.clone(), None),
            _ => {
                let Some(d) = &self.device else {
                    return Task::none();
                };
                (d.server.clone(), Some(d.token.clone()))
            }
        };
        // A foreground operation supersedes an outstanding read, never another write.
        self.serial += 1;
        let serial = self.serial;
        self.polling = op == "sync";
        self.busy = !self.polling;
        if self.busy {
            self.error.clear();
            self.notice.clear();
        }
        Task::perform(request(server, token, op, body), move |result| {
            Message::Hub(A::Finished { serial, op, result })
        })
    }

    fn sync(&mut self) -> Task<Message> {
        if self.device.is_none() || self.busy || self.polling || self.confirming {
            return Task::none();
        }
        self.call("sync", json!({"after": self.cursor}))
    }

    fn apply_page(&mut self, page: HubPage, persist: bool) -> bool {
        if page.cursor < self.cursor || (page.more && page.cursor == self.cursor) {
            self.status = "同步游标无效".into();
            return false;
        }
        self.rooms = page.rooms;
        self.invitations = page.invitations;
        if self.active != page.active {
            self.colleague.clear();
        }
        self.active = page.active;
        if self.selected.is_empty()
            && let Some(room) = self.rooms.first()
        {
            self.select(room.id.clone());
        }
        self.status = "已连接".into();
        self.cursor = page.cursor;
        self.mails.extend(page.messages);
        self.read_selected(persist);
        page.more
    }
}

impl QuickAgentApp {
    pub(super) fn update_hub(&mut self, action: A) -> Task<Message> {
        let persist = self.persist_ui_prefs;
        let h = &mut self.hub;
        match action {
            A::Open => {
                h.open = true;
                h.panel_open = h.rooms.is_empty()
                    || !h.invitations.is_empty()
                    || h.active.is_some()
                    || h.pending_inbox_count() > 0;
                h.read_selected(persist);
                if persist {
                    h.inbox = super::update_hub_inbox::load_desktop_inbox();
                }
                return h.sync();
            }
            A::Close => {
                h.voice = None;
                h.guest_share = None;
                h.msg_menu = None;
                h.open = false;
                h.password.clear();
                h.confirming = false;
            }
            A::NotifClick(_) | A::NotifDismiss(_) | A::InboxReload => {
                return self.update_hub_inbox(action);
            }
            A::SharePoll
            | A::ShareStop
            | A::ShareSetMode(_)
            | A::ShareGrantControl { .. }
            | A::ShareDismissRequest(_) => return self.update_hub_share(action),
            A::TogglePanel => {
                h.panel_open = !h.panel_open;
            }
            A::SetPanelTab(tab) => {
                h.panel_open = true;
                h.panel_tab = tab;
            }
            A::Tick => return h.sync(),
            A::VoiceLeave => {
                h.voice = None;
                h.notice = "已挂断".into();
            }
            A::VoiceMute => {
                if let Some(c) = &h.voice {
                    c.toggle();
                }
            }
            A::VoiceEnded(id, result) => {
                if h.call_id == id && h.voice.take().is_some() {
                    if let Err(e) = result {
                        h.error = e;
                    }
                }
            }
            A::Finished { serial, op, result } => {
                if serial != h.serial || !(h.busy || h.polling) {
                    return Task::none();
                }
                h.busy = false;
                h.polling = false;
                let deciding = h.deciding.take();
                match result {
                    Err(e) if op == "sync" => {
                        h.status = format!("{e} · 正在重试");
                        for room in &mut h.rooms {
                            room.online = false;
                        }
                    }
                    Err(e) => h.error = e,
                    Ok(HubReply::Expired) => h.sign_out(persist, op != "logout"),
                    Ok(HubReply::Synced(page)) => {
                        let new_mails = page.messages.clone();
                        let more = h.apply_page(page, persist);
                        let mut tasks = Vec::new();
                        if more {
                            tasks.push(self.hub.sync());
                        }
                        tasks.push(self.process_new_hub_messages(&new_mails));
                        return Task::batch(tasks);
                    }
                    Ok(HubReply::Done) if op == "logout" => h.sign_out(persist, false),
                    Ok(reply) => {
                        if let Some(id) = deciding {
                            h.invitations.retain(|m| m.room_id != id);
                            if h.preview.as_ref().is_some_and(|m| m.room_id == id) {
                                h.preview = None;
                                h.code.clear();
                            }
                        }
                        match reply {
                            HubReply::Session(device) => {
                                if h.resume.take()
                                    != Some((device.server.clone(), device.id.clone()))
                                {
                                    h.drafts.clear();
                                }
                                if persist && let Err(e) = save_device(&device) {
                                    h.error = format!("凭据未保存，仅本次有效：{e}");
                                }
                                if op == "upgrade" {
                                    h.legacy = None;
                                    if persist {
                                        let _ = fs::remove_file(legacy_path());
                                    }
                                }
                                h.device = Some(device);
                                h.status = "正在连接…".into();
                            }
                            HubReply::Created(m) => {
                                h.select(m.room_id.clone());
                                h.active = Some(m);
                                h.panel_open = true;
                                h.panel_tab = HubPanelTab::Meetings;
                            }
                            HubReply::Preview(m) => {
                                h.preview = Some(m);
                                h.panel_open = true;
                                h.panel_tab = HubPanelTab::Meetings;
                            }
                            HubReply::Joined(id) => h.select(id),
                            HubReply::Done if op == "meetings/close" => {
                                h.active = None;
                                h.colleague.clear();
                                h.notice = "已停止邀请，会议聊天仍可继续".into();
                            }
                            HubReply::Done if op == "meetings/invite" => {
                                h.colleague.clear();
                                h.notice = "邀请已发送".into();
                            }
                            HubReply::Done if op == "groups/project" => {
                                h.notice = "已更新项目群，未共享本地目录".into();
                                h.project.clear();
                            }
                            HubReply::Done if op == "groups/agent" => {
                                h.notice = "已更新我的 Agent 成员".into();
                                h.agent_name.clear();
                            }
                            HubReply::Done => h.notice = "已拒绝邀请".into(),
                            HubReply::Sent => {
                                h.targets.remove(&h.selected);
                                h.draft.clear();
                                h.editor = Default::default();
                                h.retry_id = None;
                                h.task = false;
                            }
                            HubReply::Synced(_) | HubReply::Expired => unreachable!(),
                        }
                        return h.sync();
                    }
                }
            }
            _ if h.busy || !h.open => {}
            A::Server(v) => {
                if v != h.server {
                    h.password.clear();
                }
                h.server = v;
            }
            A::Name(v) => h.name = v,
            A::Password(v) => h.password = v,
            A::InviteCode(v) => h.invite_code = v,
            A::Login | A::Register | A::Upgrade if h.device.is_none() => {
                if !valid_name(h.name.trim()) || !(8..=128).contains(&h.password.chars().count()) {
                    h.error = "账号限 1–32 个字母、汉字、数字或 ._-，密码限 8–128 个字符".into();
                    return Task::none();
                }
                let op = match action {
                    A::Upgrade => "upgrade",
                    A::Login => "login",
                    _ => "register",
                };
                let password = std::mem::take(&mut h.password);
                let mut payload = json!({
                    "name": h.name.trim(),
                    "password": password,
                    "kind": "desktop",
                });
                if op == "register" && !h.invite_code.trim().is_empty() {
                    payload["invite_code"] = json!(h.invite_code.trim());
                }
                return h.call(op, payload);
            }
            A::Login | A::Register | A::Upgrade => {}
            _ if h.device.is_none() => {}
            A::ConfirmLogout => h.confirming = true,
            A::CancelLogout => h.confirming = false,
            A::Logout if h.confirming => return h.call("logout", json!({})),
            A::Logout => {}
            _ if h.confirming => {}
            A::Create => return h.call("meetings", json!({})),
            A::Copy(link) => {
                if let (Some(m), Some(d)) = (&h.active, &h.device) {
                    let value = if link {
                        format!("{}/agent/#meeting={}", d.server, m.code)
                    } else {
                        m.code.clone()
                    };
                    h.notice = "已复制".into();
                    return iced::clipboard::write(value);
                }
            }
            A::Stop(id) => {
                if let Some(m) = &h.active
                    && m.room_id == id
                {
                    return h.call("meetings/close", json!({"room_id": m.room_id}));
                }
            }
            A::Colleague(v) => h.colleague = v,
            A::Invite(id) => {
                if !valid_name(h.colleague.trim()) {
                    h.error = "请输入有效的同事账号".into();
                } else if let Some(m) = &h.active
                    && m.room_id == id
                {
                    return h.call(
                        "meetings/invite",
                        json!({"room_id": m.room_id, "name": h.colleague.trim()}),
                    );
                }
            }
            A::Code(v) => {
                h.code = v;
                h.preview = None;
            }
            A::Preview => match meeting_code(&h.device.as_ref().unwrap().server, &h.code) {
                Ok(code) => return h.call("meetings/preview", json!({"code": code})),
                Err(e) => h.error = e,
            },
            A::Decide(m, accept) => {
                if h.preview.as_ref() == Some(&m) || h.invitations.contains(&m) {
                    h.deciding = Some(m.room_id.clone());
                    let op = if accept {
                        "meetings/accept"
                    } else {
                        "meetings/decline"
                    };
                    return h.call(op, json!({"code": m.code, "room_id": m.room_id}));
                }
            }
            A::Select(id) => {
                if h.rooms.iter().any(|r| r.id == id) {
                    h.select(id);
                    h.error.clear();
                    h.read_selected(persist);
                }
            }
            A::ShareStart { .. }
            | A::ShareJoin { .. }
            | A::ShareLeave
            | A::ShareRequestControl
            | A::ShareGuestDraft(_)
            | A::ShareGuestSend
            | A::ShareGuestStop => return self.update_hub_share(action),
            A::ShareObserveDraft(_)
            | A::ShareObserveSend
            | A::OpenMsgMenu(_)
            | A::CloseMsgMenu
            | A::HandToAi(_)
            | A::SaveMsgToInbox(_)
            | A::CopyMsg(_)
            | A::InboxExecute { .. }
            | A::InboxDismiss(_)
            | A::InboxReply(_)
            | A::PolicyColleagueInput(_)
            | A::PolicySet { .. }
            | A::PolicyRemove(_) => return self.update_hub_inbox(action),
            _ if !h.rooms.iter().any(|r| r.id == h.selected) => {}
            A::VoiceJoin => {
                if h.voice.is_none() {
                    let ctrl = std::sync::Arc::new(Control::default());
                    h.voice = Some(Call(ctrl.clone()));
                    h.error.clear();
                    h.notice.clear();
                    let id = uuid::Uuid::new_v4().as_u128() as u64;
                    h.call_id = id;
                    return Task::perform(
                        hub_voice::talk(h.device.clone().unwrap(), h.selected.clone(), ctrl),
                        move |r| Message::Hub(A::VoiceEnded(id, r)),
                    );
                }
            }
            A::Project(name) => h.project = name,
            A::AgentName(name) => h.agent_name = name,
            A::SetProject => {
                return h.call(
                    "groups/project",
                    json!({"room_id":h.selected,"name":h.project.trim()}),
                );
            }
            A::SetAgent(add) => {
                return h.call(
                    "groups/agent",
                    json!({"room_id":h.selected,"name":if add {h.agent_name.trim()}else{""}}),
                );
            }
            A::Mention(id) => {
                if h.rooms
                    .iter()
                    .any(|r| r.id == h.selected && r.agents.iter().any(|a| a.id == id))
                {
                    h.targets.insert(h.selected.clone(), (id, false));
                    h.task = false;
                    h.retry_id = None;
                }
            }
            A::Quote if h.draft.is_empty() => {
                let last = self
                    .state
                    .transcript_blocks
                    .iter()
                    .rev()
                    .find(|block| match block {
                        TranscriptBlock::Assistant { text, .. } => !text.trim().is_empty(),
                        TranscriptBlock::User { .. } => true,
                        _ => false,
                    });
                match last {
                    Some(TranscriptBlock::Assistant {
                        text,
                        streaming: false,
                        tool_progress: None,
                        ..
                    }) if self.state.active_task_id.is_some()
                        && !self.state.is_active_running() =>
                    {
                        h.task = false;
                        if let Some(a) = h.rooms.iter().find(|r| r.id == h.selected).and_then(|r| {
                            r.agents
                                .iter()
                                .find(|a| a.owner == h.device.as_ref().unwrap().id)
                        }) {
                            h.targets.insert(h.selected.clone(), (a.id.clone(), true));
                            h.draft = text.clone();
                        } else {
                            h.targets.remove(&h.selected);
                            h.draft = format!("【Agent 回复】\n{text}");
                        }
                        h.editor = iced::widget::text_editor::Content::with_text(&h.draft);
                        h.retry_id = None;
                        h.error.clear();
                    }
                    _ => h.error = "当前主会话没有可引用的已完成回复".into(),
                }
            }
            A::Quote => {}
            A::Draft(id, _) | A::Send(id) if id != h.selected => {}
            A::Draft(_, edit) => {
                h.editor.perform(edit);
                let next = h.editor.text();
                if next != h.draft {
                    h.draft = next;
                    h.retry_id = None;
                    h.error.clear();
                }
            }
            A::ToggleKind => {
                if h.targets.remove(&h.selected).is_some() {
                    h.task = false;
                } else {
                    h.task = !h.task;
                }
                h.retry_id = None;
            }
            A::Send(_) => {
                if h.draft.trim().is_empty() || h.selected.is_empty() {
                    return Task::none();
                }
                if h.draft.len() > 16_384 {
                    h.error = "单条消息不能超过 16 KiB".into();
                    return Task::none();
                }
                let room = h.rooms.iter().find(|r| r.id == h.selected).unwrap();
                let mut body = h.draft.as_str();
                let mut kind = if h.task { "task" } else { "text" };
                let mut agent_id = None;
                if let Some((target, as_author)) = h.targets.get(&h.selected) {
                    if !room.agents.iter().any(|a| a.id == *target) {
                        h.error = "该 Agent 已退出，请取消选择".into();
                        return Task::none();
                    }
                    kind = if *as_author { "agent" } else { "mention" };
                    agent_id = Some(target);
                } else if !h.task
                    && let Some(rest) = body.trim_start().strip_prefix('@')
                    && let Some((alias, question)) = rest.split_once(char::is_whitespace)
                    && let Some(a) = room
                        .agents
                        .iter()
                        .find(|a| a.name.eq_ignore_ascii_case(alias))
                {
                    kind = "mention";
                    agent_id = Some(&a.id);
                    body = question.trim_start();
                }
                let body = body.to_owned();
                let agent_id = agent_id.cloned();
                let id = h
                    .retry_id
                    .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
                    .clone();
                return h.call(
                    "messages",
                    json!({
                        "room_id": h.selected, "client_id": id,
                        "kind":kind, "text":body, "agent_id":agent_id
                    }),
                );
            }
            A::Stage(seq) => {
                let Some(device) = h.device.as_ref() else {
                    return Task::none();
                };
                let Some(mail) = h.mails.iter().find(|m| {
                    m.seq == seq
                        && h.rooms
                            .iter()
                            .find(|r| r.id == h.selected)
                            .is_some_and(|room| m.may_stage(&device.id, room))
                }) else {
                    return Task::none();
                };
                let text = mail.text.clone();
                let mode = self.state.sidebar_mode;
                let occupied = if self.state.active_task_id.is_none() {
                    !self.state.draft.is_empty() || !self.state.composer_attachments.is_empty()
                } else {
                    self.state
                        .session_drafts
                        .contains_key(&MainDraftKey::New(mode))
                };
                if occupied || self.state.sending {
                    h.error = "新会话已有草稿或正在发送，请先处理后再试".into();
                    return Task::none();
                }
                h.voice = None;
                h.open = false;
                self.state.editor_overview = false;
                let task = self.start_new_main_session(mode);
                self.state.set_draft(text);
                return task;
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrade_requires_original_origin() {
        let mut h = Hub::default();
        h.legacy = Some(HubDevice {
            server: "https://hub.local/agent/".into(),
            name: "旧账号".into(),
            token: String::new(),
            id: String::new(),
        });
        h.server = "https://HUB.local:443".into();
        assert!(h.can_upgrade());
        for server in [
            "http://hub.local",
            "https://hub.local:444",
            "https://hub.local.example",
        ] {
            h.server = server.into();
            assert!(!h.can_upgrade());
        }
    }

    #[test]
    fn switching_rooms_preserves_only_the_matching_draft_and_retry() {
        let mut h = Hub::default();
        h.select("private".into());
        h.draft = "私聊草稿".into();
        h.task = true;
        h.retry_id = Some("retry".into());
        h.select("meeting".into());
        assert!(h.draft.is_empty() && h.retry_id.is_none() && !h.task);
        h.draft = "会议草稿".into();
        h.select("private".into());
        assert_eq!(h.draft, "私聊草稿");
        assert_eq!(h.retry_id.as_deref(), Some("retry"));
        assert!(h.task);
    }

    #[test]
    fn panel_toggle_and_tab_switch_update_hub_drawer_state() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
        let _ = app.update_hub(A::Open);
        assert!(app.hub.open);
        assert!(app.hub.panel_open, "empty rooms should default panel open");

        let _ = app.update_hub(A::TogglePanel);
        assert!(!app.hub.panel_open);

        let _ = app.update_hub(A::SetPanelTab(HubPanelTab::Room));
        assert!(app.hub.panel_open);
        assert_eq!(app.hub.panel_tab, HubPanelTab::Room);

        let _ = app.update_hub(A::SetPanelTab(HubPanelTab::Meetings));
        assert_eq!(app.hub.panel_tab, HubPanelTab::Meetings);
    }

    #[test]
    fn host_share_mode_toggle_grant_and_stop_work_even_when_hub_closed() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
        app.hub.open = false;
        app.hub.host_share = Some(HostShareSession {
            conn: None,
            room_id: "r1".into(),
            room_name: "联调群".into(),
            task_id: "t1".into(),
            share_id: "sh_1".into(),
            mode: HubShareMode::Observe,
            guests: vec![HubShareGuest {
                id: "g1".into(),
                name: "李明".into(),
                can_control: false,
            }],
            pending_requests: vec![("g1".into(), "李明".into())],
            remote_draft: None,
            last_snapshot_sig: 0,
            connected: true,
        });

        let _ = app.update_hub(A::ShareGrantControl {
            guest_id: "g1".into(),
            allowed: true,
        });
        let host = app.hub.host_share.as_ref().unwrap();
        assert_eq!(host.mode, HubShareMode::Control);
        assert!(host.guests[0].can_control);
        assert!(host.pending_requests.is_empty());

        let _ = app.update_hub(A::ShareSetMode(HubShareMode::Observe));
        let host = app.hub.host_share.as_ref().unwrap();
        assert_eq!(host.mode, HubShareMode::Observe);
        assert!(!host.guests[0].can_control);

        let _ = app.update_hub(A::ShareStop);
        assert!(app.hub.host_share.is_none());
    }

    #[test]
    fn inbox_ingestion_policy_toggle_and_clickable_notification_routing() {
        use quickagent_bridge::hub_inbox::{DelegationPolicy, InboxStatus};

        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
        app.persist_ui_prefs = false;
        app.hub.open = false;
        app.hub.initial_sync_done = true;
        app.hub.device = Some(HubDevice {
            server: "https://hub.example.com".into(),
            name: "梁辰".into(),
            id: "u_me".into(),
            token: "tok".into(),
        });
        app.hub.rooms = vec![HubRoom {
            id: "r_proj".into(),
            name: "联调群".into(),
            kind: "meeting".into(),
            online: true,
            members: 2,
            host: true,
            project: Some("QA".into()),
            agents: vec![],
            voice: vec![],
            shares: vec![],
        }];

        // Default colleague policy -> HumanConfirm -> Pending + clickable notification.
        let mail_human = HubMail {
            seq: 10,
            from: "u_wang".into(),
            room_id: "r_proj".into(),
            sender: "王芳".into(),
            created_at: 1000,
            kind: "task".into(),
            text: "请帮我核对一下发布包哈希".into(),
            agent_id: None,
            agent_owner: None,
            agent_name: None,
        };
        let _ = app.process_new_hub_messages(&[mail_human]);
        assert_eq!(app.hub.inbox.tasks.len(), 1);
        assert_eq!(app.hub.inbox.tasks[0].status, InboxStatus::Pending);
        assert_eq!(app.hub.notifications.len(), 1);

        // Clicking notification opens Hub, selects room, switches to Inbox tab, and dismisses notif.
        let notif_id = app.hub.notifications[0].id.clone();
        let _ = app.update_hub(A::NotifClick(notif_id));
        assert!(app.hub.open);
        assert_eq!(app.hub.selected, "r_proj");
        assert_eq!(app.hub.panel_tab, HubPanelTab::Inbox);
        assert!(app.hub.notifications.is_empty());

        // Whitelist colleague for AI auto-review -> incoming task enters AiReviewing.
        let _ = app.update_hub(A::PolicySet {
            colleague: "李明".into(),
            ai_auto: true,
        });
        assert_eq!(
            app.hub.colleague_policy("李明"),
            DelegationPolicy::AiAutoReview
        );
        let mail_ai = HubMail {
            seq: 11,
            from: "u_li".into(),
            room_id: "r_proj".into(),
            sender: "李明".into(),
            created_at: 2000,
            kind: "task".into(),
            text: "帮我检查最近的单元测试日志".into(),
            agent_id: None,
            agent_owner: None,
            agent_name: None,
        };
        let _ = app.process_new_hub_messages(&[mail_ai]);
        assert_eq!(app.hub.inbox.tasks[0].status, InboxStatus::AiReviewing);
    }
}
