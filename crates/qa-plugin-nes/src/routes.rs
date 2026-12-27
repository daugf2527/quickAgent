//! Axum HTTP + WebSocket routes for the Retro NES Console (`/agent/nes/*`).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::ws::{Message as WsMsg, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::console::NesConsole;
use crate::pad_html::MOBILE_PAD_HTML;

static NEXT_WS_PEER_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Deserialize)]
struct InputPayload {
    #[serde(default = "default_p1")]
    player: u8,
    #[serde(default = "default_source")]
    source: String,
    #[serde(default)]
    mask: u16,
}

fn default_p1() -> u8 {
    1
}
fn default_source() -> String {
    "local".into()
}

pub fn router() -> Router {
    Router::new().nest("/agent/nes", nes_router(crate::console::global_console().clone()))
}

pub fn nes_router(console: NesConsole) -> Router {
    let shared = Arc::new(console);
    Router::new()
        .route("/state", get(get_state))
        .route("/library", get(get_library))
        .route("/action", post(post_action))
        .route("/input", post(post_input))
        .route("/frame.png", get(get_frame_png))
        .route("/frame.rgba", get(get_frame_rgba))
        .route("/ram", get(get_ram))
        .route("/recording", get(get_recording))
        .route("/recordings", get(list_recordings))
        .route("/recordings/{name}", get(download_recording))
        .route("/pad", get(get_mobile_pad))
        .route("/ws", get(ws_netplay))
        .with_state(shared)
}

async fn get_state(State(console): State<Arc<NesConsole>>) -> Json<Value> {
    Json(serde_json::to_value(console.snapshot()).unwrap_or_else(|_| json!({})))
}

async fn get_library(State(console): State<Arc<NesConsole>>) -> Json<Value> {
    let lib = tokio::task::spawn_blocking(move || console.library_snapshot())
        .await
        .unwrap_or_default();
    Json(serde_json::to_value(lib).unwrap_or_else(|_| json!({ "dir": null, "roms": [] })))
}

async fn post_action(
    State(console): State<Arc<NesConsole>>,
    Json(payload): Json<Value>,
) -> Response {
    match tokio::task::spawn_blocking(move || console.apply_action(payload)).await {
        Ok(Ok(val)) => (StatusCode::OK, Json(val)).into_response(),
        Ok(Err(err)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err.to_string() }))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("nes worker error: {err}") })),
        )
            .into_response(),
    }
}

async fn post_input(
    State(console): State<Arc<NesConsole>>,
    Json(payload): Json<InputPayload>,
) -> Response {
    console.set_pad_source(payload.player, &payload.source, payload.mask);
    StatusCode::NO_CONTENT.into_response()
}

fn is_truthy_query(q: &HashMap<String, String>, key: &str) -> bool {
    q.get(key)
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

async fn get_frame_png(
    Query(q): Query<HashMap<String, String>>,
    State(console): State<Arc<NesConsole>>,
) -> Response {
    let native = is_truthy_query(&q, "native") || is_truthy_query(&q, "raw");
    let res = if native {
        console.render_native_frame_png()
    } else {
        console.render_frame_png()
    };
    match res {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "no-store"),
                (
                    header::HeaderName::from_static("x-nes-frame-native"),
                    if native { "1" } else { "0" },
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

async fn get_frame_rgba(
    Query(q): Query<HashMap<String, String>>,
    State(console): State<Arc<NesConsole>>,
) -> Response {
    let native = is_truthy_query(&q, "native") || is_truthy_query(&q, "raw");
    let (seq, width, height, rgba) = if native {
        console.latest_raw_frame_rgba()
    } else {
        console.latest_frame_rgba()
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (
                header::HeaderName::from_static("x-nes-frame-seq"),
                seq.to_string(),
            ),
            (
                header::HeaderName::from_static("x-nes-frame-width"),
                width.to_string(),
            ),
            (
                header::HeaderName::from_static("x-nes-frame-height"),
                height.to_string(),
            ),
            (
                header::HeaderName::from_static("x-nes-frame-native"),
                if native { "1" } else { "0" }.to_owned(),
            ),
        ],
        rgba.as_ref().clone(),
    )
        .into_response()
}

async fn get_ram(
    Query(q): Query<HashMap<String, String>>,
    State(console): State<Arc<NesConsole>>,
) -> Response {
    let offset = q
        .get("offset")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let len = q.get("len").and_then(|s| s.parse::<usize>().ok());
    let format = q
        .get("format")
        .cloned()
        .unwrap_or_else(|| "base64".to_owned());
    match tokio::task::spawn_blocking(move || {
        let mut payload = json!({
            "action": "read_ram",
            "offset": offset,
            "format": format,
        });
        if let Some(n) = len {
            payload["len"] = json!(n);
        }
        console.apply_action(payload)
    })
    .await
    {
        Ok(Ok(val)) => (StatusCode::OK, Json(val)).into_response(),
        Ok(Err(err)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("nes ram worker error: {err}") })),
        )
            .into_response(),
    }
}

async fn get_recording(State(console): State<Arc<NesConsole>>) -> Json<Value> {
    Json(serde_json::to_value(console.recording_status()).unwrap_or_else(|_| json!({})))
}

async fn list_recordings(State(console): State<Arc<NesConsole>>) -> Json<Value> {
    let dir = console.recordings_dir();
    let status = console.video_recording_status();
    let recordings = tokio::task::spawn_blocking(move || console.list_video_recordings())
        .await
        .unwrap_or_default();
    Json(json!({
        "dir": dir.to_string_lossy().strip_prefix(r"\\?\").unwrap_or(&dir.to_string_lossy()),
        "status": status,
        "recordings": recordings,
    }))
}

async fn download_recording(
    AxumPath(name): AxumPath<String>,
    State(console): State<Arc<NesConsole>>,
) -> Response {
    let Some(path) = console.resolve_video_recording_path(&name) else {
        return (StatusCode::NOT_FOUND, "recording not found").into_response();
    };
    let safe_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("recording.mp4")
        .to_owned();
    let read_res = tokio::task::spawn_blocking(move || std::fs::read(&path)).await;
    match read_res {
        Ok(Ok(bytes)) => {
            let disp = format!("attachment; filename=\"{safe_name}\"");
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "video/mp4".to_owned()),
                    (header::CONTENT_DISPOSITION, disp),
                    (header::CACHE_CONTROL, "no-store".to_owned()),
                    (header::CONTENT_LENGTH, bytes.len().to_string()),
                ],
                bytes,
            )
                .into_response()
        }
        Ok(Err(err)) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("recording read worker error: {err}"),
        )
            .into_response(),
    }
}

async fn get_mobile_pad() -> Html<&'static str> {
    Html(MOBILE_PAD_HTML)
}

async fn ws_netplay(
    ws: WebSocketUpgrade,
    Query(q): Query<HashMap<String, String>>,
    State(console): State<Arc<NesConsole>>,
) -> Response {
    let player: u8 = q
        .get("player")
        .and_then(|s| s.parse::<u8>().ok())
        .map(|p| if p == 1 { 1 } else { 2 })
        .unwrap_or(2);
    ws.on_upgrade(move |socket| handle_ws_peer(socket, console, player))
}

async fn handle_ws_peer(socket: WebSocket, console: Arc<NesConsole>, initial_player: u8) {
    let peer_id = format!("ws:{}", NEXT_WS_PEER_ID.fetch_add(1, Ordering::Relaxed));
    let mut cur_player = initial_player;
    console.set_pad_source(cur_player, &peer_id, 0);

    let (mut sender, mut receiver) = socket.split();
    let mut rx_frames = console.subscribe_ws_frames();

    // Immediately push current frame so newly joined phone sees the game right away
    if let Ok(png) = console.render_frame_png() {
        let _ = sender.send(WsMsg::Binary(png.into())).await;
    }

    let send_task = tokio::spawn(async move {
        while let Ok(frame_png) = rx_frames.recv().await {
            if sender
                .send(WsMsg::Binary(frame_png.as_ref().clone().into()))
                .await
                .is_err()
            {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        match msg {
            WsMsg::Text(txt) => {
                if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                    let p = val["player"]
                        .as_u64()
                        .map(|n| if n == 1 { 1 } else { 2 })
                        .unwrap_or(cur_player);
                    if p != cur_player {
                        console.remove_pad_source(cur_player, &peer_id);
                        cur_player = p;
                    }
                    let mask = val["mask"].as_u64().unwrap_or(0) as u16;
                    console.set_pad_source(cur_player, &peer_id, mask);
                }
            }
            WsMsg::Close(_) => break,
            _ => {}
        }
    }

    send_task.abort();
    console.remove_pad_source(cur_player, &peer_id);
}
