//! Private-network relay. No access to the Agent runtime, filesystem tools or sessions.
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

type Store = Arc<Mutex<Connection>>;
type Error = (StatusCode, Json<Value>);
type Result<T> = std::result::Result<T, Error>;

fn error(status: StatusCode, message: &str) -> Error {
    (status, Json(json!({"error":message})))
}
fn internal(e: impl std::fmt::Display) -> Error {
    tracing::error!("hub storage: {e}");
    error(StatusCode::INTERNAL_SERVER_ERROR, "通讯服务暂不可用")
}
fn random<const N: usize>() -> Result<String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(internal)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn hash(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}

mod auth;
mod groups;
mod meetings;
mod schema;
pub(crate) mod security;
mod session_relay;
mod voice;

pub(crate) use security::HubSecurityConfig;

pub(super) fn router(path: &Path) -> anyhow::Result<Router> {
    router_with_config(path, HubSecurityConfig::default())
}

pub(crate) fn router_with_config(path: &Path, config: HubSecurityConfig) -> anyhow::Result<Router> {
    let mut conn = Connection::open(path)?;
    schema::init(&mut conn)?;
    let security = security::HubSecurity::new(config.clone());
    let invite_required = security.invite_required();
    let api = Router::new()
        .route(
            "/info",
            get(move || async move {
                Json(json!({
                    "version": 2,
                    "invite_required": invite_required,
                    "features": ["relay-session-v1"],
                }))
            }),
        )
        .route("/register", post(auth::register))
        .route("/login", post(auth::login))
        .route("/upgrade", post(auth::upgrade))
        .route("/logout", post(auth::logout))
        .route("/meetings", post(meetings::create))
        .route("/meetings/invite", post(meetings::invite))
        .route("/meetings/preview", post(meetings::preview))
        .route("/meetings/accept", post(meetings::accept))
        .route("/meetings/decline", post(meetings::decline))
        .route("/meetings/close", post(meetings::close))
        .route("/groups/project", post(groups::project))
        .route("/groups/agent", post(groups::agent))
        .route("/voice/{room}", get(voice::connect))
        .route("/shares/{room}/host", get(session_relay::host_connect))
        .route(
            "/shares/{room}/join/{share_id}",
            get(session_relay::guest_connect),
        )
        .route("/messages", post(send))
        .route("/sync", post(sync))
        .layer(axum::Extension(voice::Calls::default()))
        .layer(axum::Extension(session_relay::ShareHub::default()))
        .layer(axum::Extension(security))
        .layer(axum::middleware::from_fn(security::security_headers))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(Arc::new(Mutex::new(conn)));
    let mut app = Router::new().nest("/agent/hub/v2", api);
    if let Some(cors) = security::build_cors_layer(&config.allowed_origins) {
        app = app.layer(cors);
    }
    Ok(app)
}

/// Standalone `--hub-only` public relay server: mounts ONLY `/healthz` and `/agent/hub/v2/*`.
/// Never initializes Agent runtime, workspaces, filesystem tools, or provider credentials.
pub(crate) async fn run_standalone(
    listener: tokio::net::TcpListener,
    path: &Path,
    config: HubSecurityConfig,
) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let invite_required = config.invite_required();
    let app = router_with_config(path, config)?
        .route(
            "/healthz",
            get(move || async move {
                Json(json!({
                    "ok": true,
                    "mode": "hub-only",
                    "version": 2,
                    "invite_required": invite_required,
                }))
            }),
        )
        .layer(axum::middleware::from_fn(security::security_headers));
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(super::shutdown_signal())
    .await?;
    Ok(())
}

async fn run(
    db: Store,
    headers: Option<HeaderMap>,
    op: impl FnOnce(&Connection, &str, i64) -> Result<Value> + std::marker::Send + 'static,
) -> Result<Json<Value>> {
    tokio::task::spawn_blocking(move || {
        let mut db = db.lock().map_err(internal)?;
        let tx = db.transaction().map_err(internal)?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut me = String::new();
        if let Some(headers) = headers {
            let token = auth::bearer(&headers)?;
            me = tx
                .query_row(
                    "SELECT account FROM sessions WHERE token_hash=?1 AND expires>?2",
                    params![token, now],
                    |r| r.get(0),
                )
                .optional()
                .map_err(internal)?
                .ok_or_else(auth::unauthorized)?;
            tx.execute(
                "UPDATE sessions SET seen=?1 WHERE token_hash=?2 AND seen<?1-5000",
                params![now, token],
            )
            .map_err(internal)?;
        }
        let out = op(&tx, &me, now)?;
        tx.commit().map_err(internal)?;
        Ok(Json(out))
    })
    .await
    .map_err(internal)?
}

fn member(db: &Connection, room: &str, me: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM members WHERE room=?1 AND account=?2)",
        params![room, me],
        |r| r.get(0),
    )
    .map_err(internal)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Outgoing {
    room_id: String,
    client_id: String,
    kind: String,
    text: String,
    agent_id: Option<String>,
}
async fn send(
    State(db): State<Store>,
    axum::Extension(security): axum::Extension<security::HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<Outgoing>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("messages", me, 90, 60)?;
        let Outgoing { room_id, client_id, kind, text, agent_id } = input;
        if !matches!(kind.as_str(), "text" | "task" | "mention" | "agent")
            || matches!(kind.as_str(), "mention" | "agent") != agent_id.is_some()
            || client_id.trim().is_empty() || client_id.len() > 100
            || text.trim().is_empty() || text.len() > 16_384 {
            return Err(error(StatusCode::BAD_REQUEST, "消息为空、超过 16 KiB 或格式无效"));
        }
        if !member(db, &room_id, me)? {
            return Err(error(StatusCode::FORBIDDEN, "你不是本会话成员"));
        }
        // A retry still acknowledges the original post after an Agent is withdrawn.
        if let Some((seq, same)) = db.query_row(
            "SELECT seq,room=?3 AND kind=?4 AND body=?5 AND agent IS ?6 FROM posts WHERE sender=?1 AND client_id=?2",
            params![me, client_id, room_id, kind, text, agent_id], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?))
        ).optional().map_err(internal)? {
            return if same { Ok(json!({"seq":seq})) } else { Err(error(StatusCode::CONFLICT, "消息编号已被使用")) };
        }
        if let Some(agent) = &agent_id {
            let owner: String = db.query_row("SELECT owner FROM agents WHERE id=?1 AND room=?2 AND enabled=1",
                params![agent,room_id], |r| r.get(0)).optional().map_err(internal)?
                .ok_or_else(|| error(StatusCode::NOT_FOUND,"Agent 不在本群，请重新选择"))?;
            if kind == "agent" && owner != me {
                return Err(error(StatusCode::FORBIDDEN,"只能以自己的 Agent 回复"));
            }
        }
        db.execute("INSERT INTO posts(room,sender,client_id,kind,body,created,agent) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![room_id,me,client_id,kind,text,now,agent_id]).map_err(internal)?;
        Ok(json!({"seq":db.last_insert_rowid()}))
    }).await
}

fn rooms(
    db: &Connection,
    me: &str,
    now: i64,
    calls: &voice::Calls,
    shares: &session_relay::ShareHub,
) -> Result<Vec<Value>> {
    let mut stmt=db.prepare("SELECT r.id,r.kind,
        CASE WHEN r.kind='direct' THEN COALESCE(a.name,a.legacy_label||'（待升级）') ELSE COALESCE(r.project,a.name||' 的会议 · '||substr(r.code,-4)) END,
        EXISTS(SELECT 1 FROM sessions s WHERE s.account=a.id AND s.seen>?2-30000 AND s.expires>?2),
        (SELECT COUNT(*) FROM members m WHERE m.room=r.id),r.owner=?1,r.project,
        (SELECT json_group_array(json_object('id',g.id,'name',g.name,'owner',g.owner,'account',a2.name))
         FROM agents g JOIN accounts a2 ON a2.id=g.owner WHERE g.room=r.id AND g.enabled=1)
        FROM members m JOIN rooms r ON r.id=m.room
        JOIN accounts a ON a.id=CASE WHEN r.kind='direct' AND r.owner=?1 THEN r.other ELSE r.owner END
        WHERE m.account=?1 ORDER BY r.rowid DESC").map_err(internal)?;
    stmt.query_map(params![me,now],|r|{
        let room_id: String = r.get(0)?;
        Ok(json!({"id":room_id,"kind":r.get::<_,String>(1)?,
            "name":r.get::<_,String>(2)?,"online":r.get::<_,bool>(3)?,"members":r.get::<_,i64>(4)?,"host":r.get::<_,bool>(5)?,
            "project":r.get::<_,Option<String>>(6)?,
            "agents":serde_json::from_str::<Value>(&r.get::<_,String>(7)?).map_err(|_| rusqlite::Error::InvalidQuery)?,
            "voice":calls.names(&room_id),
            "shares":shares.summaries_for_room(&room_id)}))
    }).map_err(internal)?.collect::<rusqlite::Result<_>>().map_err(internal)
}

#[derive(Deserialize)]
struct SyncRequest {
    after: i64,
}
async fn sync(
    axum::Extension(calls): axum::Extension<voice::Calls>,
    axum::Extension(shares): axum::Extension<session_relay::ShareHub>,
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<SyncRequest>,
) -> Result<Json<Value>> {
    run(db,Some(headers),move|db,me,now|{
        let mut stmt=db.prepare("SELECT p.seq,p.room,p.sender,COALESCE(a.name,a.legacy_label),p.kind,p.body,p.created,p.agent,g.name,g.owner
            FROM members m JOIN posts p ON p.room=m.room JOIN accounts a ON a.id=p.sender LEFT JOIN agents g ON g.id=p.agent
            WHERE m.account=?1 AND p.seq>m.after_seq AND p.seq>?2 ORDER BY p.seq LIMIT 101").map_err(internal)?;
        let mut messages=stmt.query_map(params![me,input.after],|r|{
            Ok(json!({"seq":r.get::<_,i64>(0)?,"room_id":r.get::<_,String>(1)?,"from":r.get::<_,String>(2)?,
                "sender":r.get::<_,String>(3)?,"kind":r.get::<_,String>(4)?,"text":r.get::<_,String>(5)?,"created_at":r.get::<_,i64>(6)?,
                "agent_id":r.get::<_,Option<String>>(7)?,"agent_name":r.get::<_,Option<String>>(8)?,
                "agent_owner":r.get::<_,Option<String>>(9)?}))
        }).map_err(internal)?.collect::<rusqlite::Result<Vec<_>>>().map_err(internal)?;
        let more=messages.len()>100;
        messages.truncate(100);
        let cursor=messages.last().and_then(|m|m["seq"].as_i64()).unwrap_or(input.after);
        Ok(json!({"rooms":rooms(db,me,now,&calls,&shares)?,"invitations":meetings::pending(db,me,now)?,"active":meetings::active(db,me,now)?,
                  "messages":messages,"cursor":cursor,"more":more}))
    }).await
}

#[cfg(test)]
mod tests;
