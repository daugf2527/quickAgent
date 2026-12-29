//! A project is a permanent meeting with a shared label, never a remote filesystem path.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    room_id: String,
    name: String,
}

pub(super) async fn project(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<Change>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let name = input.name.trim();
        if !(1..=60).contains(&name.chars().count())
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
        {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "请输入 1–60 字的项目名称，不要填写路径",
            ));
        }
        if db
            .execute(
                "UPDATE rooms SET project=?1 WHERE id=?2 AND owner=?3 AND kind='meeting'",
                params![name, input.room_id, me],
            )
            .map_err(internal)?
            != 1
        {
            return Err(error(StatusCode::FORBIDDEN, "只有群主能设置项目群"));
        }
        Ok(json!({"ok":true}))
    })
    .await
}

pub(super) async fn agent(
    State(db): State<Store>,
    headers: HeaderMap,
    Json(input): Json<Change>,
) -> Result<Json<Value>> {
    run(db, Some(headers), move |db, me, _| {
        let room = &input.room_id;
        let name = input.name.trim();
        if !member(db, room, me)?
            || !db
                .query_row(
                    "SELECT kind='meeting' FROM rooms WHERE id=?1",
                    [room],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(internal)?
        {
            return Err(error(StatusCode::FORBIDDEN, "仅群成员可以添加自己的 Agent"));
        }
        if name.chars().count() > 24
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "._-".contains(c))
        {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "Agent 名限 24 个字母、汉字、数字或 ._-",
            ));
        }
        db.execute(
            "UPDATE agents SET enabled=0 WHERE room=?1 AND owner=?2 AND enabled=1",
            params![room, me],
        )
        .map_err(internal)?;
        // Retain retired aliases so history and pending @mentions never change owners.
        if !name.is_empty()
            && db
                .execute(
                    "INSERT INTO agents(id,room,owner,name) VALUES(?1,?2,?3,?4)
            ON CONFLICT(room,name) DO UPDATE SET enabled=1 WHERE owner=excluded.owner",
                    params![random::<16>()?, room, me, name],
                )
                .map_err(internal)?
                == 0
        {
            return Err(error(StatusCode::CONFLICT, "此 Agent 名在本群已被使用"));
        }
        Ok(json!({"ok":true}))
    })
    .await
}
