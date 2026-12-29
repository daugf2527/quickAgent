//! Authenticated, transient voice relay. 16 kHz mono PCM16LE, one 20 ms packet per tick.
use super::*;
use axum::{
    Extension,
    extract::{
        Path as Param,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{Instant, MissedTickBehavior, interval, timeout},
};

const FRAME: usize = 640;
struct Peer {
    name: String,
    input: VecDeque<axum::body::Bytes>,
    output: mpsc::Sender<Vec<u8>>,
}
type Channel = HashMap<String, Peer>;
#[derive(Clone, Default)]
pub(super) struct Calls(Arc<Mutex<HashMap<String, Channel>>>);

impl Calls {
    pub(super) fn names(&self, room: &str) -> Vec<String> {
        self.0
            .lock()
            .ok()
            .and_then(|rooms| {
                rooms
                    .get(room)
                    .map(|c| c.values().map(|p| p.name.clone()).collect())
            })
            .unwrap_or_default()
    }
    fn join(&self, room: &str, id: &str, name: String) -> Option<mpsc::Receiver<Vec<u8>>> {
        let mut rooms = self.0.lock().ok()?;
        let channel = rooms.entry(room.to_owned()).or_default();
        if channel.len() >= 8 || channel.contains_key(id) {
            return None;
        }
        if channel.is_empty() {
            tokio::spawn(mixer(self.clone(), room.to_owned()));
        }
        let (output, rx) = mpsc::channel(5);
        channel.insert(
            id.to_owned(),
            Peer {
                name,
                output,
                input: VecDeque::new(),
            },
        );
        Some(rx)
    }
}

// A single room clock mixes all speakers, subtracting each listener's own samples.
async fn mixer(calls: Calls, room: String) {
    let mut tick = interval(Duration::from_millis(20));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let Ok(mut rooms) = calls.0.lock() else {
            return;
        };
        let Some(channel) = rooms.get_mut(&room) else {
            return;
        };
        channel.retain(|_, p| !p.output.is_closed());
        if channel.is_empty() {
            rooms.remove(&room);
            return;
        }
        let sample =
            |data: &[u8], i: usize| i16::from_le_bytes([data[2 * i], data[2 * i + 1]]) as i32;
        let mut sum = [0i32; FRAME / 2];
        let mut sources = 0;
        for p in channel.values() {
            if let Some(data) = p.input.front() {
                sources += 1;
                for (i, x) in sum.iter_mut().enumerate() {
                    *x += sample(data, i);
                }
            }
        }
        for p in channel.values_mut() {
            let own = p.input.pop_front();
            if sources == usize::from(own.is_some()) {
                continue;
            }
            let mut packet = Vec::with_capacity(FRAME);
            for (i, x) in sum.iter().enumerate() {
                let other = x - own.as_ref().map_or(0, |d| sample(d, i));
                packet.extend_from_slice(&(other.clamp(-32768, 32767) as i16).to_le_bytes());
            }
            let _ = p.output.try_send(packet);
        }
    }
}

async fn authorize(db: Store, headers: HeaderMap, room: String) -> Result<(String, String)> {
    let data = run(db, Some(headers), move |db, me, _| {
        if !member(db, &room, me)? {
            return Err(error(StatusCode::FORBIDDEN, "仅成员可以通话"));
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

pub(super) async fn connect(
    State(db): State<Store>,
    Extension(calls): Extension<Calls>,
    Param(room): Param<String>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let (id, name) = authorize(db.clone(), headers.clone(), room.clone()).await?;
    Ok(ws.max_message_size(FRAME).max_frame_size(FRAME).on_upgrade(move |mut socket| async move {
        let Some(mut rx) = calls.join(&room,&id,name) else {
            let _ = socket.send(Message::Text("本账号已加入或通话人数已达 8 人".into())).await;
            return;
        };
        if !send(&mut socket, Message::Text("ready".into())).await {return;}
        let mut check = interval(Duration::from_secs(5));
        let mut last = Instant::now();
        let mut window = last;
        let mut packets = 0;
        loop {
            tokio::select! {
                _ = check.tick() => {
                    if last.elapsed() > Duration::from_secs(18) || authorize(db.clone(),headers.clone(),room.clone()).await.is_err() {break;}
                    if !send(&mut socket,Message::Ping(Default::default())).await {break;}
                }
                Some(data) = rx.recv() => {
                    if !send(&mut socket,Message::Binary(data.into())).await {break;}
                }
                msg = socket.recv() => {
                    last = Instant::now();
                    if window.elapsed() >= Duration::from_secs(1) {window=last; packets=0;}
                    packets+=1;
                    if packets>90 {break;}
                    match msg {
                        Some(Ok(Message::Binary(data))) if data.len()==FRAME => {
                            let Ok(mut rooms) = calls.0.lock() else {break};
                            let Some(p) = rooms.get_mut(&room).and_then(|c| c.get_mut(&id)) else {break};
                            if p.input.len()>=5 {p.input.pop_front();}
                            p.input.push_back(data);
                        }
                        Some(Ok(Message::Pong(_) | Message::Ping(_))) => (),
                        _ => break,
                    }
                }
            }
        }
        // Dropping rx also removes a disconnected peer on the next mixer tick.
    }))
}
async fn send(socket: &mut WebSocket, message: Message) -> bool {
    matches!(
        timeout(Duration::from_secs(2), socket.send(message)).await,
        Ok(Ok(()))
    )
}
