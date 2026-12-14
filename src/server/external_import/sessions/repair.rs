use super::*;

pub(super) fn eligible(db: &rusqlite::Connection, s: &Session) -> anyhow::Result<bool> {
    if !s.task.starts_with("import-codex-") {
        return Ok(false);
    }
    let valid:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM agent_tasks WHERE id=?1 AND status='completed' AND model='' AND event_high_water=(SELECT count(*) FROM agent_task_events WHERE task_id=?1) AND event_high_water BETWEEN 1 AND ?2)",params![s.task,s.messages.len().saturating_sub(1)],|r|r.get(0))?;
    if !valid {
        return Ok(false);
    }
    let mut stmt=db.prepare("SELECT seq,timestamp,kind,data,node_id,surface_op FROM agent_task_events WHERE task_id=?1 ORDER BY seq")?;
    let mut rows = stmt.query([&s.task])?;
    let mut turn = 0;
    let mut index = 0;
    let mut remaining = s.messages.iter();
    while let Some(row) = rows.next()? {
        index += 1;
        if row.get::<_, usize>(0)? != index
            || row.get_ref(4)? != rusqlite::types::ValueRef::Null
            || row.get_ref(5)? != rusqlite::types::ValueRef::Null
        {
            return Ok(false);
        }
        let at: i64 = row.get(1)?;
        let kind: String = row.get(2)?;
        let role = match kind.as_str() {
            "user/message" => {
                turn += 1;
                "user"
            }
            "assistant/message" => "assistant",
            _ => return Ok(false),
        };
        let data: Value = serde_json::from_str(&row.get::<_, String>(3)?)?;
        let Some(text) = data["message"]["content"].as_str() else {
            return Ok(false);
        };
        if data != json!({"turn":turn,"message":{"role":role,"content":text}}) {
            return Ok(false);
        }
        if !remaining.any(|(time, user, content)| {
            *user == (role == "user")
                && content.trim() == text.trim()
                && (*time == at
                    || s.replaced_input
                        .as_ref()
                        .is_some_and(|(old, body)| *old == at && body == text && *user))
        }) {
            return Ok(false);
        }
    }
    Ok(index > 0)
}
