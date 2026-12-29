//! Memory-only live session relay for QuickAgent Hub.
//!
//! Host (session owner) and Guests connect via outbound WebSockets authenticated with
//! Hub Bearer tokens. Session snapshots, live typing previews, and control actions
//! never touch disk and are immediately purged when the Host ends or disconnects.

use super::{Result, Store, error, internal, member, random, run, security::HubSecurity};
use axum::{
    Extension,
    extract::{
        ConnectInfo, Path as Param, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{Instant, interval, timeout},
};

const MAX_HOST_FRAME_BYTES: usize = 512 * 1024;
const MAX_GUEST_FRAME_BYTES: usize = 64 * 1024;
const MAX_GUESTS_PER_SHARE: usize = 8;
const MAX_ACTION_TEXT_BYTES: usize = 16 * 1024;
const MAX_DRAFT_CHARS: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShareMode {
    Observe,
    Control,
}

impl ShareMode {
    fn from_str(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("control") {
            Self::Control
        } else {
            Self::Observe
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Control => "control",
        }
    }
}

struct GuestPeer {
    name: String,
    can_control: bool,
    tx: mpsc::Sender<String>,
}

struct ShareEntry {
    share_id: String,
    room_id: String,
    host_id: String,
    host_name: String,
    title: String,
    workspace: String,
    mode: ShareMode,
    created_at: i64,
    last_snapshot: Option<Value>,
    host_tx: mpsc::Sender<String>,
    guests: HashMap<String, GuestPeer>,
}

impl ShareEntry {
    fn guest_summaries(&self) -> Vec<Value> {
        let mut list: Vec<(&String, &GuestPeer)> = self.guests.iter().collect();
        list.sort_by(|a, b| a.1.name.cmp(&b.1.name));
        list.into_iter()
            .map(|(id, g)| {
                json!({
                    "id": id,
                    "name": g.name,
                    "can_control": self.mode == ShareMode::Control && g.can_control,
                })
            })
            .collect()
    }

    fn summary(&self) -> Value {
        json!({
            "share_id": self.share_id,
            "room_id": self.room_id,
            "host_id": self.host_id,
            "host_name": self.host_name,
            "title": self.title,
            "workspace": self.workspace,
            "mode": self.mode.as_str(),
            "created_at": self.created_at,
            "guests": self.guest_summaries(),
        })
    }
}

#[derive(Clone, Default)]
pub(super) struct ShareHub(Arc<Mutex<HashMap<String, ShareEntry>>>);

impl ShareHub {
    pub(super) fn summaries_for_room(&self, room_id: &str) -> Vec<Value> {
        let Ok(map) = self.0.lock() else {
            return Vec::new();
        };
        let mut out: Vec<(i64, Value)> = map
            .values()
            .filter(|e| e.room_id == room_id && !e.host_tx.is_closed())
            .map(|e| (e.created_at, e.summary()))
            .collect();
        out.sort_by_key(|(ts, _)| *ts);
        out.into_iter().map(|(_, v)| v).collect()
    }

    fn register_host(
        &self,
        room_id: String,
        host_id: String,
        host_name: String,
        title: String,
        workspace: String,
        mode: ShareMode,
    ) -> Result<(String, mpsc::Receiver<String>)> {
        let share_id = format!("sh_{}", random::<12>()?);
        let (host_tx, host_rx) = mpsc::channel(64);
        let now = chrono::Utc::now().timestamp_millis();
        let mut map = self.0.lock().map_err(internal)?;
        // Drop any stale share owned by the same host in the same room.
        let stale_ids: Vec<String> = map
            .iter()
            .filter(|(_, e)| e.room_id == room_id && e.host_id == host_id)
            .map(|(k, _)| k.clone())
            .collect();
        for old_id in stale_ids {
            if let Some(old) = map.remove(&old_id) {
                let ended = json!({"type":"ended","reason":"分享方开启了新的共享会话"}).to_string();
                for g in old.guests.values() {
                    let _ = g.tx.try_send(ended.clone());
                }
            }
        }
        map.insert(
            share_id.clone(),
            ShareEntry {
                share_id: share_id.clone(),
                room_id,
                host_id,
                host_name,
                title,
                workspace,
                mode,
                created_at: now,
                last_snapshot: None,
                host_tx,
                guests: HashMap::new(),
            },
        );
        Ok((share_id, host_rx))
    }

    fn remove_host(&self, share_id: &str) {
        let Ok(mut map) = self.0.lock() else {
            return;
        };
        if let Some(entry) = map.remove(share_id) {
            let ended = json!({"type":"ended","reason":"分享方已结束共享"}).to_string();
            for g in entry.guests.values() {
                let _ = g.tx.try_send(ended.clone());
            }
        }
    }

    fn join_guest(
        &self,
        room_id: &str,
        share_id: &str,
        guest_id: &str,
        guest_name: String,
    ) -> std::result::Result<(mpsc::Receiver<String>, Value, Option<Value>), &'static str> {
        let Ok(mut map) = self.0.lock() else {
            return Err("共享服务暂不可用");
        };
        let Some(entry) = map.get_mut(share_id) else {
            return Err("该共享会话不存在或已结束");
        };
        if entry.room_id != room_id {
            return Err("共享会话不属于当前房间");
        }
        if entry.host_id == guest_id {
            return Err("不能以访客身份加入自己发起的共享");
        }
        if entry.guests.len() >= MAX_GUESTS_PER_SHARE && !entry.guests.contains_key(guest_id) {
            return Err("当前共享观看人数已达上限");
        }
        let can_control = entry.mode == ShareMode::Control;
        let (tx, rx) = mpsc::channel(64);
        entry.guests.insert(
            guest_id.to_owned(),
            GuestPeer {
                name: guest_name.clone(),
                can_control,
                tx,
            },
        );
        let joined_msg = json!({
            "type": "guest_joined",
            "guest_id": guest_id,
            "guest_name": guest_name,
            "can_control": can_control,
            "guests": entry.guest_summaries(),
        })
        .to_string();
        let _ = entry.host_tx.try_send(joined_msg);

        let ready = json!({
            "type": "ready",
            "share_id": entry.share_id,
            "room_id": entry.room_id,
            "host_id": entry.host_id,
            "host_name": entry.host_name,
            "title": entry.title,
            "workspace": entry.workspace,
            "mode": entry.mode.as_str(),
            "can_control": can_control,
            "guests": entry.guest_summaries(),
        });
        let snap = entry.last_snapshot.clone();
        Ok((rx, ready, snap))
    }

    fn remove_guest(&self, share_id: &str, guest_id: &str) {
        let Ok(mut map) = self.0.lock() else {
            return;
        };
        if let Some(entry) = map.get_mut(share_id)
            && let Some(removed) = entry.guests.remove(guest_id)
        {
            let msg = json!({
                "type": "guest_left",
                "guest_id": guest_id,
                "guest_name": removed.name,
                "guests": entry.guest_summaries(),
            })
            .to_string();
            let _ = entry.host_tx.try_send(msg);
        }
    }

    fn handle_host_frame(&self, share_id: &str, payload: Value) {
        let Ok(mut map) = self.0.lock() else {
            return;
        };
        let Some(entry) = map.get_mut(share_id) else {
            return;
        };
        let kind = payload.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "snapshot" => {
                if let Some(t) = payload.get("title").and_then(Value::as_str) {
                    entry.title = t.chars().take(80).collect();
                }
                if let Some(w) = payload.get("workspace").and_then(Value::as_str) {
                    entry.workspace = w.chars().take(80).collect();
                }
                entry.last_snapshot = Some(payload.clone());
                let text = payload.to_string();
                for g in entry.guests.values() {
                    let _ = g.tx.try_send(text.clone());
                }
            }
            "set_mode" => {
                let raw = payload
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("observe");
                let mode = ShareMode::from_str(raw);
                entry.mode = mode;
                for g in entry.guests.values_mut() {
                    g.can_control = mode == ShareMode::Control;
                }
                let guests = entry.guest_summaries();
                for g in entry.guests.values() {
                    let msg = json!({
                        "type": "control_updated",
                        "mode": mode.as_str(),
                        "can_control": g.can_control,
                        "guests": guests,
                    })
                    .to_string();
                    let _ = g.tx.try_send(msg);
                }
                let _ = entry.host_tx.try_send(
                    json!({
                        "type": "mode_updated",
                        "mode": mode.as_str(),
                        "guests": guests,
                    })
                    .to_string(),
                );
            }
            "grant_control" => {
                let Some(guest_id) = payload.get("guest_id").and_then(Value::as_str) else {
                    return;
                };
                let allowed = payload
                    .get("allowed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if allowed {
                    entry.mode = ShareMode::Control;
                }
                if let Some(g) = entry.guests.get_mut(guest_id) {
                    g.can_control = allowed;
                }
                let guests = entry.guest_summaries();
                if let Some(g) = entry.guests.get(guest_id) {
                    let msg = json!({
                        "type": "control_updated",
                        "mode": entry.mode.as_str(),
                        "can_control": allowed,
                        "guests": guests,
                    })
                    .to_string();
                    let _ = g.tx.try_send(msg);
                }
                let _ = entry.host_tx.try_send(
                    json!({
                        "type": "guests_updated",
                        "mode": entry.mode.as_str(),
                        "guests": guests,
                    })
                    .to_string(),
                );
            }
            "action_ack" => {
                if let Some(guest_id) = payload.get("guest_id").and_then(Value::as_str)
                    && let Some(g) = entry.guests.get(guest_id)
                {
                    let _ = g.tx.try_send(payload.to_string());
                }
            }
            _ => {}
        }
    }

    fn handle_guest_frame(
        &self,
        share_id: &str,
        guest_id: &str,
        guest_name: &str,
        payload: Value,
        security: &HubSecurity,
    ) -> Option<String> {
        let Ok(map) = self.0.lock() else {
            return Some(json!({"type":"error","message":"共享服务暂不可用"}).to_string());
        };
        let Some(entry) = map.get(share_id) else {
            return Some(json!({"type":"ended","reason":"共享会话已结束"}).to_string());
        };
        let Some(guest) = entry.guests.get(guest_id) else {
            return Some(json!({"type":"ended","reason":"连接已失效"}).to_string());
        };
        let kind = payload.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "request_control" => {
                if security
                    .check_rate("share_req_ctrl", guest_id, 6, 60)
                    .is_err()
                {
                    return Some(
                        json!({"type":"error","message":"申请操控过于频繁，请稍候"}).to_string(),
                    );
                }
                let msg = json!({
                    "type": "request_control",
                    "guest_id": guest_id,
                    "guest_name": guest_name,
                })
                .to_string();
                let _ = entry.host_tx.try_send(msg);
                None
            }
            "draft" => {
                if !(entry.mode == ShareMode::Control && guest.can_control) {
                    return None;
                }
                let text: String = payload
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(MAX_DRAFT_CHARS)
                    .collect();
                let msg = json!({
                    "type": "remote_draft",
                    "guest_id": guest_id,
                    "guest_name": guest_name,
                    "text": text,
                })
                .to_string();
                let _ = entry.host_tx.try_send(msg.clone());
                for (other_id, other) in &entry.guests {
                    if other_id != guest_id {
                        let _ = other.tx.try_send(msg.clone());
                    }
                }
                None
            }
            "action" => {
                if !(entry.mode == ShareMode::Control && guest.can_control) {
                    return Some(
                        json!({"type":"error","message":"尚未获得分享方操控授权"}).to_string(),
                    );
                }
                if security.check_rate("share_action", guest_id, 20, 60).is_err() {
                    return Some(
                        json!({"type":"error","message":"操作过于频繁，请稍候再试"}).to_string(),
                    );
                }
                let action = payload.get("action").and_then(Value::as_str).unwrap_or("");
                if !matches!(action, "send" | "interject" | "stop") {
                    return Some(json!({"type":"error","message":"不支持的操作类型"}).to_string());
                }
                let text = payload
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if action != "stop" && (text.is_empty() || text.len() > MAX_ACTION_TEXT_BYTES) {
                    return Some(
                        json!({"type":"error","message":"指令内容为空或超过 16 KiB"}).to_string(),
                    );
                }
                let req_id = payload
                    .get("req_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(64)
                    .collect::<String>();
                // Server stamps verified sender identity and actor kind so clients cannot spoof them.
                let msg = json!({
                    "type": "remote_action",
                    "req_id": req_id,
                    "guest_id": guest_id,
                    "guest_name": guest_name,
                    "actor": "human",
                    "action": action,
                    "text": text,
                })
                .to_string();
                let _ = entry.host_tx.try_send(msg);
                // Clear remote typing draft once an action is submitted.
                let clear = json!({
                    "type": "remote_draft",
                    "guest_id": guest_id,
                    "guest_name": guest_name,
                    "text": "",
                })
                .to_string();
                let _ = entry.host_tx.try_send(clear);
                None
            }
            _ => None,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct HostQuery {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    workspace: Option<String>,
}

async fn authorize_room(db: Store, headers: HeaderMap, room: String) -> Result<(String, String)> {
    let data = run(db, Some(headers), move |db, me, _| {
        if !member(db, &room, me)? {
            return Err(error(StatusCode::FORBIDDEN, "仅本会话成员可以使用会话共享"));
        }
        let name: String = db
            .query_row("SELECT name FROM accounts WHERE id=?1", [me], |r| r.get(0))
            .map_err(internal)?;
        Ok(json!([me, name]))
    })
    .await?
    .0;
    serde_json::from_value(data).map_err(internal)
}

async fn ws_send(socket: &mut WebSocket, msg: Message) -> bool {
    matches!(timeout(Duration::from_secs(3), socket.send(msg)).await, Ok(Ok(())))
}

struct HostCleanup {
    hub: ShareHub,
    share_id: String,
}
impl Drop for HostCleanup {
    fn drop(&mut self) {
        self.hub.remove_host(&self.share_id);
    }
}

struct GuestCleanup {
    hub: ShareHub,
    share_id: String,
    guest_id: String,
}
impl Drop for GuestCleanup {
    fn drop(&mut self) {
        self.hub.remove_guest(&self.share_id, &self.guest_id);
    }
}

pub(super) async fn host_connect(
    State(db): State<Store>,
    Extension(hub): Extension<ShareHub>,
    Extension(security): Extension<HubSecurity>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Param(room): Param<String>,
    Query(query): Query<HostQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let ip = security.client_ip(peer, &headers);
    security.check_rate("share_ws", &ip, 24, 60)?;
    let (host_id, host_name) = authorize_room(db.clone(), headers.clone(), room.clone()).await?;
    let mode = ShareMode::from_str(query.mode.as_deref().unwrap_or("observe"));
    let title: String = query
        .title
        .as_deref()
        .unwrap_or("共享会话")
        .trim()
        .chars()
        .take(80)
        .collect();
    let workspace: String = query
        .workspace
        .as_deref()
        .unwrap_or("")
        .trim()
        .chars()
        .take(80)
        .collect();
    let (share_id, mut rx) = hub.register_host(
        room.clone(),
        host_id,
        host_name,
        if title.is_empty() { "共享会话".into() } else { title },
        workspace,
        mode,
    )?;

    Ok(ws
        .max_message_size(MAX_HOST_FRAME_BYTES)
        .max_frame_size(MAX_HOST_FRAME_BYTES)
        .on_upgrade(move |mut socket| async move {
            let _cleanup = HostCleanup {
                hub: hub.clone(),
                share_id: share_id.clone(),
            };
            let ready = json!({
                "type": "ready",
                "share_id": share_id,
                "mode": mode.as_str(),
            })
            .to_string();
            if !ws_send(&mut socket, Message::Text(ready.into())).await {
                return;
            }
            let mut check = interval(Duration::from_secs(6));
            let mut last = Instant::now();
            loop {
                tokio::select! {
                    _ = check.tick() => {
                        if last.elapsed() > Duration::from_secs(30)
                            || authorize_room(db.clone(), headers.clone(), room.clone()).await.is_err()
                        {
                            break;
                        }
                        if !ws_send(&mut socket, Message::Ping(Default::default())).await {
                            break;
                        }
                    }
                    Some(outbound) = rx.recv() => {
                        if !ws_send(&mut socket, Message::Text(outbound.into())).await {
                            break;
                        }
                    }
                    incoming = socket.recv() => {
                        last = Instant::now();
                        match incoming {
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(val) = serde_json::from_str::<Value>(&text) {
                                    hub.handle_host_frame(&share_id, val);
                                }
                            }
                            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                            _ => break,
                        }
                    }
                }
            }
        }))
}

pub(super) async fn guest_connect(
    State(db): State<Store>,
    Extension(hub): Extension<ShareHub>,
    Extension(security): Extension<HubSecurity>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    Param((room, share_id)): Param<(String, String)>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let ip = security.client_ip(peer, &headers);
    security.check_rate("share_ws", &ip, 24, 60)?;
    let (guest_id, guest_name) = authorize_room(db.clone(), headers.clone(), room.clone()).await?;
    let (mut rx, ready, initial_snapshot) = hub
        .join_guest(&room, &share_id, &guest_id, guest_name.clone())
        .map_err(|msg| error(StatusCode::NOT_FOUND, msg))?;

    Ok(ws
        .max_message_size(MAX_GUEST_FRAME_BYTES)
        .max_frame_size(MAX_GUEST_FRAME_BYTES)
        .on_upgrade(move |mut socket| async move {
            let _cleanup = GuestCleanup {
                hub: hub.clone(),
                share_id: share_id.clone(),
                guest_id: guest_id.clone(),
            };
            if !ws_send(&mut socket, Message::Text(ready.to_string().into())).await {
                return;
            }
            if let Some(snap) = initial_snapshot
                && !ws_send(&mut socket, Message::Text(snap.to_string().into())).await
            {
                return;
            }
            let mut check = interval(Duration::from_secs(6));
            let mut last = Instant::now();
            loop {
                tokio::select! {
                    _ = check.tick() => {
                        if last.elapsed() > Duration::from_secs(30)
                            || authorize_room(db.clone(), headers.clone(), room.clone()).await.is_err()
                        {
                            break;
                        }
                        if !ws_send(&mut socket, Message::Ping(Default::default())).await {
                            break;
                        }
                    }
                    Some(outbound) = rx.recv() => {
                        let is_ended = outbound.contains("\"type\":\"ended\"");
                        if !ws_send(&mut socket, Message::Text(outbound.into())).await || is_ended {
                            break;
                        }
                    }
                    incoming = socket.recv() => {
                        last = Instant::now();
                        match incoming {
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(val) = serde_json::from_str::<Value>(&text)
                                    && let Some(reply) = hub.handle_guest_frame(
                                        &share_id,
                                        &guest_id,
                                        &guest_name,
                                        val,
                                        &security,
                                    )
                                {
                                    let _ = ws_send(&mut socket, Message::Text(reply.into())).await;
                                }
                            }
                            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                            _ => break,
                        }
                    }
                }
            }
        }))
}
