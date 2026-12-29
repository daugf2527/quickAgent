use super::{security::HubSecurity, *};
use axum::Extension;

#[derive(Deserialize)]
pub(super) struct Code {
    code: String,
}
#[derive(Deserialize)]
pub(super) struct Decision {
    room_id: String,
    code: String,
}
#[derive(Deserialize)]
pub(super) struct Target {
    room_id: String,
    name: String,
}
#[derive(Deserialize)]
pub(super) struct Close {
    room_id: String,
}

fn missing() -> Error {
    error(StatusCode::NOT_FOUND, "会议号无效、已到期或已停止邀请")
}
fn display(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"room_id":r.get::<_,String>(0)?,"code":r.get::<_,String>(1)?,
        "host":r.get::<_,String>(2)?,"expires_at":r.get::<_,i64>(3)?,"project":r.get::<_,Option<String>>(4)?}),
    )
}
const INFO: &str = "SELECT r.id,r.code,a.name,r.expires,r.project FROM rooms r JOIN accounts a ON a.id=r.owner WHERE r.kind='meeting' AND r.expires>?1";
pub(super) fn active(db: &Connection, me: &str, now: i64) -> Result<Option<Value>> {
    db.query_row(&format!("{INFO} AND r.owner=?2"), params![now, me], display)
        .optional()
        .map_err(internal)
}
pub(super) fn pending(db: &Connection, me: &str, now: i64) -> Result<Vec<Value>> {
    let mut stmt = db
        .prepare(&format!(
            "{INFO} AND r.id IN (SELECT room FROM invites WHERE account=?2) ORDER BY expires"
        ))
        .map_err(internal)?;
    stmt.query_map(params![now, me], display)
        .map_err(internal)?
        .collect::<rusqlite::Result<_>>()
        .map_err(internal)
}

pub(super) async fn create(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("meetings_create", me, 10, 60)?;
        if let Some(current) = active(db, me, now)? {
            return Ok(current);
        }
        let room=random::<16>()?;
        let until=now+1_800_000;
        // A number is never reassigned, including after expiry.
        for _ in 0..5 {
            let mut bytes=[0;8];
            getrandom::fill(&mut bytes).map_err(internal)?;
            let code=format!("{:012}",u64::from_le_bytes(bytes)%1_000_000_000_000);
            if db.execute("INSERT INTO rooms(id,kind,owner,code,expires) VALUES(?1,'meeting',?2,?3,?4) ON CONFLICT(code) DO NOTHING",
                params![room,me,code,until]).map_err(internal)?==1 {
                db.execute("INSERT INTO members(room,account) VALUES(?1,?2)",params![room,me]).map_err(internal)?;
                return active(db,me,now)?.ok_or_else(missing);
            }
        }
        Err(error(StatusCode::SERVICE_UNAVAILABLE,"请重试生成会议号"))
    }).await
}
pub(super) async fn close(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<Close>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        if db
            .execute(
                "UPDATE rooms SET expires=0 WHERE id=?1 AND owner=?2 AND kind='meeting'",
                params![input.room_id, me],
            )
            .map_err(internal)?
            == 0
        {
            return Err(missing());
        }
        db.execute("DELETE FROM invites WHERE room=?1", [input.room_id])
            .map_err(internal)?;
        Ok(json!({"ok":true}))
    })
    .await
}
pub(super) async fn invite(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<Target>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("meetings_invite", me, 15, 60)?;
        if active(db, me, now)?.ok_or_else(missing)?["room_id"] != input.room_id {
            return Err(missing());
        }
        let peer: String = db
            .query_row(
                "SELECT id FROM accounts WHERE name=?1",
                [input.name.trim()],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "找不到该账号"))?;
        if member(db, &input.room_id, &peer)? {
            return Err(error(StatusCode::CONFLICT, "该账号已在会议中"));
        }
        db.execute(
            "INSERT OR IGNORE INTO invites VALUES(?1,?2)",
            params![input.room_id, peer],
        )
        .map_err(internal)?;
        Ok(json!({"ok":true}))
    })
    .await
}
pub(super) async fn preview(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    headers: HeaderMap,
    Json(input): Json<Code>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        security.check_rate("meetings_preview", me, 12, 60)?;
        db.query_row(
            &format!("{INFO} AND r.code=?2 AND r.owner<>?3"),
            params![now, input.code.trim(), me],
            display,
        )
        .optional()
        .map_err(internal)?
        .ok_or_else(missing)
    })
    .await
}

fn decide(db: &Connection, me: &str, now: i64, input: Decision, accept: bool) -> Result<Value> {
    let room = input.room_id;
    let host: String = db
        .query_row(
            "SELECT owner FROM rooms WHERE id=?1 AND code=?2 AND expires>?3 AND owner<>?4",
            params![room, input.code, now, me],
            |r| r.get(0),
        )
        .optional()
        .map_err(internal)?
        .ok_or_else(missing)?;
    db.execute(
        "DELETE FROM invites WHERE room=?1 AND account=?2",
        params![room, me],
    )
    .map_err(internal)?;
    if !accept {
        return Ok(json!({"ok":true}));
    }
    // Admission and creation of one private thread are one transaction. Rejoining never resets history.
    db.execute("INSERT OR IGNORE INTO members(room,account,after_seq) SELECT ?1,?2,COALESCE(MAX(seq),0) FROM posts",
        params![room,me]).map_err(internal)?;
    let (a, b) = if me < host.as_str() {
        (me, host.as_str())
    } else {
        (host.as_str(), me)
    };
    let direct = format!("dm:{a}:{b}");
    db.execute(
        "INSERT OR IGNORE INTO rooms(id,kind,owner,other) VALUES(?1,'direct',?2,?3)",
        params![direct, a, b],
    )
    .map_err(internal)?;
    db.execute(
        "INSERT OR IGNORE INTO members(room,account) VALUES(?1,?2),(?1,?3)",
        params![direct, a, b],
    )
    .map_err(internal)?;
    Ok(json!({"room_id":room}))
}
pub(super) async fn accept(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<Decision>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        decide(db, me, now, input, true)
    })
    .await
}
pub(super) async fn decline(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<Decision>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, now| {
        decide(db, me, now, input, false)
    })
    .await
}
