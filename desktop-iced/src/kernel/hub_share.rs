//! Outbound WebSocket relay clients for Hub live session sharing (Host & Guest).
//! Never opens local listening ports and never follows redirects with Hub credentials.

use super::hub::server_origin;
use crate::state::{HubDevice, HubShareGuest, HubShareMode, HubShareSnapshot};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

#[derive(Debug, Clone)]
pub enum HostShareEvent {
    Ready {
        share_id: String,
        mode: HubShareMode,
    },
    GuestsUpdated {
        mode: Option<HubShareMode>,
        guests: Vec<HubShareGuest>,
    },
    RequestControl {
        guest_id: String,
        guest_name: String,
    },
    RemoteDraft {
        guest_id: String,
        guest_name: String,
        text: String,
    },
    RemoteAction {
        req_id: String,
        guest_id: String,
        guest_name: String,
        actor: String,
        action: String,
        text: String,
    },
    Closed(String),
}

#[derive(Debug, Clone)]
pub enum GuestShareEvent {
    Ready {
        share_id: String,
        host_name: String,
        title: String,
        workspace: String,
        mode: HubShareMode,
        can_control: bool,
        guests: Vec<HubShareGuest>,
    },
    Snapshot(HubShareSnapshot),
    ControlUpdated {
        mode: HubShareMode,
        can_control: bool,
        guests: Vec<HubShareGuest>,
    },
    RemoteDraft {
        guest_name: String,
        text: String,
    },
    ActionAck {
        accepted: bool,
        reason: String,
    },
    Error(String),
    Ended(String),
}

pub struct HostShareConn {
    cmd_tx: mpsc::UnboundedSender<String>,
    events: Arc<Mutex<VecDeque<HostShareEvent>>>,
    stopped: Arc<AtomicBool>,
}

impl Drop for HostShareConn {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

impl HostShareConn {
    pub fn connect(
        device: HubDevice,
        room_id: String,
        mode: HubShareMode,
        title: String,
        workspace: String,
    ) -> Self {
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<String>();
        let events = Arc::new(Mutex::new(VecDeque::new()));
        let stopped = Arc::new(AtomicBool::new(false));
        let ev_clone = events.clone();
        let stop_clone = stopped.clone();

        tokio::spawn(async move {
            let push = |ev: HostShareEvent| {
                if let Ok(mut q) = ev_clone.lock() {
                    if q.len() >= 128 {
                        q.pop_front();
                    }
                    q.push_back(ev);
                }
            };
            let url = match build_host_url(&device.server, &room_id, mode, &title, &workspace) {
                Ok(u) => u,
                Err(e) => {
                    push(HostShareEvent::Closed(e));
                    return;
                }
            };
            let mut ws = match open_ws(url, &device.token).await {
                Ok(ws) => ws,
                Err(e) => {
                    push(HostShareEvent::Closed(e));
                    return;
                }
            };
            loop {
                if stop_clone.load(Ordering::Acquire) {
                    let _ = ws.close(None).await;
                    return;
                }
                tokio::select! {
                    maybe_cmd = cmd_rx.recv() => {
                        let Some(payload) = maybe_cmd else {
                            let _ = ws.close(None).await;
                            return;
                        };
                        if timeout(Duration::from_secs(3), ws.send(Message::Text(payload.into()))).await.is_err() {
                            push(HostShareEvent::Closed("共享连接发送超时".into()));
                            return;
                        }
                    }
                    incoming = ws.next() => {
                        match incoming {
                            Some(Ok(Message::Text(raw))) => {
                                if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                                    parse_host_event(&v, &push);
                                }
                            }
                            Some(Ok(Message::Ping(_))) => {
                                let _ = ws.flush().await;
                            }
                            Some(Ok(Message::Pong(_))) => {}
                            _ => {
                                if !stop_clone.load(Ordering::Acquire) {
                                    push(HostShareEvent::Closed("会话共享连接已断开".into()));
                                }
                                return;
                            }
                        }
                    }
                }
            }
        });

        Self {
            cmd_tx,
            events,
            stopped,
        }
    }

    pub fn send_snapshot(&self, snap: &HubShareSnapshot) {
        let mut val = serde_json::to_value(snap).unwrap_or_else(|_| json!({}));
        if let Some(obj) = val.as_object_mut() {
            obj.insert("type".into(), json!("snapshot"));
        }
        let _ = self.cmd_tx.send(val.to_string());
    }

    pub fn send_set_mode(&self, mode: HubShareMode) {
        let _ = self
            .cmd_tx
            .send(json!({"type": "set_mode", "mode": mode.as_str()}).to_string());
    }

    pub fn send_grant_control(&self, guest_id: &str, allowed: bool) {
        let _ = self.cmd_tx.send(
            json!({"type": "grant_control", "guest_id": guest_id, "allowed": allowed}).to_string(),
        );
    }

    pub fn send_action_ack(&self, req_id: &str, guest_id: &str, accepted: bool, reason: &str) {
        let _ = self.cmd_tx.send(
            json!({
                "type": "action_ack",
                "req_id": req_id,
                "guest_id": guest_id,
                "accepted": accepted,
                "reason": reason,
            })
            .to_string(),
        );
    }

    pub fn drain_events(&self) -> Vec<HostShareEvent> {
        let Ok(mut q) = self.events.lock() else {
            return Vec::new();
        };
        q.drain(..).collect()
    }
}

pub struct GuestShareConn {
    cmd_tx: mpsc::UnboundedSender<String>,
    events: Arc<Mutex<VecDeque<GuestShareEvent>>>,
    stopped: Arc<AtomicBool>,
}

impl Drop for GuestShareConn {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

impl GuestShareConn {
    pub fn connect(device: HubDevice, room_id: String, share_id: String) -> Self {
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<String>();
        let events = Arc::new(Mutex::new(VecDeque::new()));
        let stopped = Arc::new(AtomicBool::new(false));
        let ev_clone = events.clone();
        let stop_clone = stopped.clone();

        tokio::spawn(async move {
            let push = |ev: GuestShareEvent| {
                if let Ok(mut q) = ev_clone.lock() {
                    if q.len() >= 128 {
                        q.pop_front();
                    }
                    q.push_back(ev);
                }
            };
            let url = match build_guest_url(&device.server, &room_id, &share_id) {
                Ok(u) => u,
                Err(e) => {
                    push(GuestShareEvent::Ended(e));
                    return;
                }
            };
            let mut ws = match open_ws(url, &device.token).await {
                Ok(ws) => ws,
                Err(e) => {
                    push(GuestShareEvent::Ended(e));
                    return;
                }
            };
            loop {
                if stop_clone.load(Ordering::Acquire) {
                    let _ = ws.close(None).await;
                    return;
                }
                tokio::select! {
                    maybe_cmd = cmd_rx.recv() => {
                        let Some(payload) = maybe_cmd else {
                            let _ = ws.close(None).await;
                            return;
                        };
                        if timeout(Duration::from_secs(3), ws.send(Message::Text(payload.into()))).await.is_err() {
                            push(GuestShareEvent::Ended("共享连接发送超时".into()));
                            return;
                        }
                    }
                    incoming = ws.next() => {
                        match incoming {
                            Some(Ok(Message::Text(raw))) => {
                                if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                                    if parse_guest_event(&v, &push) {
                                        return;
                                    }
                                }
                            }
                            Some(Ok(Message::Ping(_))) => {
                                let _ = ws.flush().await;
                            }
                            Some(Ok(Message::Pong(_))) => {}
                            _ => {
                                if !stop_clone.load(Ordering::Acquire) {
                                    push(GuestShareEvent::Ended("已与共享会话断开连接".into()));
                                }
                                return;
                            }
                        }
                    }
                }
            }
        });

        Self {
            cmd_tx,
            events,
            stopped,
        }
    }

    pub fn send_request_control(&self) {
        let _ = self
            .cmd_tx
            .send(json!({"type": "request_control"}).to_string());
    }

    pub fn send_draft(&self, text: &str) {
        let _ = self
            .cmd_tx
            .send(json!({"type": "draft", "text": text}).to_string());
    }

    pub fn send_action(&self, req_id: &str, action: &str, text: &str) {
        let _ = self.cmd_tx.send(
            json!({
                "type": "action",
                "req_id": req_id,
                "action": action,
                "text": text,
            })
            .to_string(),
        );
    }

    pub fn drain_events(&self) -> Vec<GuestShareEvent> {
        let Ok(mut q) = self.events.lock() else {
            return Vec::new();
        };
        q.drain(..).collect()
    }
}

fn build_host_url(
    server: &str,
    room: &str,
    mode: HubShareMode,
    title: &str,
    workspace: &str,
) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(&server_origin(server)?).map_err(|_| "无效的 Hub 地址")?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .map_err(|_| "无效的协议")?;
    url.path_segments_mut()
        .map_err(|_| "无效的地址")?
        .extend(["agent", "hub", "v2", "shares", room, "host"]);
    url.query_pairs_mut()
        .append_pair("mode", mode.as_str())
        .append_pair("title", title)
        .append_pair("workspace", workspace);
    Ok(url)
}

fn build_guest_url(server: &str, room: &str, share_id: &str) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(&server_origin(server)?).map_err(|_| "无效的 Hub 地址")?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .map_err(|_| "无效的协议")?;
    url.path_segments_mut()
        .map_err(|_| "无效的地址")?
        .extend(["agent", "hub", "v2", "shares", room, "join", share_id]);
    Ok(url)
}

async fn open_ws(
    url: reqwest::Url,
    token: &str,
) -> Result<tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>, String>
{
    let host = url.host_str().ok_or("缺少主机名")?.to_owned();
    let port = url.port_or_known_default().ok_or("缺少端口")?;
    let mut req = url
        .as_str()
        .into_client_request()
        .map_err(|_| "共享地址无效")?;
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {token}")
            .parse()
            .map_err(|_| "令牌无效")?,
    );
    timeout(Duration::from_secs(10), async {
        let tcp = tokio::net::TcpStream::connect((host.as_str(), port))
            .await
            .map_err(|_| "无法连接会话共享服务")?;
        let _ = tcp.set_nodelay(true);
        let (ws, _) = tokio_tungstenite::client_async_tls(req, tcp)
            .await
            .map_err(|_| "会话共享握手失败，请确认登录状态与 Hub 版本")?;
        Ok(ws)
    })
    .await
    .map_err(|_| "会话共享连接超时")?
}

fn parse_guests(v: &Value) -> Vec<HubShareGuest> {
    v.get("guests")
        .and_then(|g| serde_json::from_value(g.clone()).ok())
        .unwrap_or_default()
}

fn parse_host_event(v: &Value, push: &impl Fn(HostShareEvent)) {
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "ready" => {
            let share_id = v
                .get("share_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let mode = HubShareMode::from_str(
                v.get("mode").and_then(Value::as_str).unwrap_or("observe"),
            );
            push(HostShareEvent::Ready { share_id, mode });
        }
        "guest_joined" | "guest_left" | "guests_updated" | "mode_updated" => {
            let mode = v
                .get("mode")
                .and_then(Value::as_str)
                .map(HubShareMode::from_str);
            push(HostShareEvent::GuestsUpdated {
                mode,
                guests: parse_guests(v),
            });
        }
        "request_control" => {
            let guest_id = v
                .get("guest_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let guest_name = v
                .get("guest_name")
                .and_then(Value::as_str)
                .unwrap_or("同事")
                .to_owned();
            if !guest_id.is_empty() {
                push(HostShareEvent::RequestControl {
                    guest_id,
                    guest_name,
                });
            }
        }
        "remote_draft" => {
            let guest_id = v
                .get("guest_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let guest_name = v
                .get("guest_name")
                .and_then(Value::as_str)
                .unwrap_or("同事")
                .to_owned();
            let text = v
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            push(HostShareEvent::RemoteDraft {
                guest_id,
                guest_name,
                text,
            });
        }
        "remote_action" => {
            let req_id = v
                .get("req_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let guest_id = v
                .get("guest_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let guest_name = v
                .get("guest_name")
                .and_then(Value::as_str)
                .unwrap_or("同事")
                .to_owned();
            let actor = v
                .get("actor")
                .and_then(Value::as_str)
                .unwrap_or("human")
                .to_owned();
            let action = v
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let text = v
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            push(HostShareEvent::RemoteAction {
                req_id,
                guest_id,
                guest_name,
                actor,
                action,
                text,
            });
        }
        _ => {}
    }
}

fn parse_guest_event(v: &Value, push: &impl Fn(GuestShareEvent)) -> bool {
    match v.get("type").and_then(Value::as_str).unwrap_or("") {
        "ready" => {
            push(GuestShareEvent::Ready {
                share_id: v
                    .get("share_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                host_name: v
                    .get("host_name")
                    .and_then(Value::as_str)
                    .unwrap_or("分享方")
                    .to_owned(),
                title: v
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("共享会话")
                    .to_owned(),
                workspace: v
                    .get("workspace")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                mode: HubShareMode::from_str(
                    v.get("mode").and_then(Value::as_str).unwrap_or("observe"),
                ),
                can_control: v
                    .get("can_control")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                guests: parse_guests(v),
            });
            false
        }
        "snapshot" => {
            if let Ok(snap) = serde_json::from_value::<HubShareSnapshot>(v.clone()) {
                push(GuestShareEvent::Snapshot(snap));
            }
            false
        }
        "control_updated" => {
            push(GuestShareEvent::ControlUpdated {
                mode: HubShareMode::from_str(
                    v.get("mode").and_then(Value::as_str).unwrap_or("observe"),
                ),
                can_control: v
                    .get("can_control")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                guests: parse_guests(v),
            });
            false
        }
        "remote_draft" => {
            push(GuestShareEvent::RemoteDraft {
                guest_name: v
                    .get("guest_name")
                    .and_then(Value::as_str)
                    .unwrap_or("协作者")
                    .to_owned(),
                text: v
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            });
            false
        }
        "action_ack" => {
            push(GuestShareEvent::ActionAck {
                accepted: v
                    .get("accepted")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                reason: v
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            });
            false
        }
        "error" => {
            push(GuestShareEvent::Error(
                v.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("共享操作失败")
                    .to_owned(),
            ));
            false
        }
        "ended" => {
            push(GuestShareEvent::Ended(
                v.get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("共享会话已结束")
                    .to_owned(),
            ));
            true
        }
        _ => false,
    }
}
