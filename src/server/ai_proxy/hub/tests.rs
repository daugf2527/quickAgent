use super::*;
use reqwest::Client;

async fn start(path: &Path) -> (String, tokio::task::JoinHandle<()>) {
    let app = router(path).unwrap();
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/agent/hub/v2", tcp.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(tcp, app).await.unwrap() });
    (base, task)
}
async fn post(base: &str, op: &str, token: &str, body: Value, status: u16) -> Value {
    // All test servers in this process share the production three-slot KDF limit.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
    let _permit = if matches!(op, "register" | "upgrade" | "login") {
        Some(SLOTS.acquire().await.unwrap())
    } else {
        None
    };
    let response = Client::new()
        .post(format!("{base}/{op}"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), status, "{op}");
    response.json().await.unwrap()
}
fn credentials(name: &str, kind: &str) -> Value {
    json!({"name":name,"password":"test-only-secret","kind":kind})
}
async fn account(url: &str, name: &str, kind: &str) -> String {
    post(url, "register", "", credentials(name, kind), 200).await["token"]
        .as_str()
        .unwrap()
        .to_owned()
}
async fn page(url: &str, token: &str) -> Value {
    post(url, "sync", token, json!({"after":0}), 200).await
}
fn message(room: &Value, client: &str) -> Value {
    json!({"room_id":room,"kind":"task","text":"检查构建","client_id":client})
}

#[tokio::test]
async fn hub_invitation_consent_multi_party_and_private_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite3");
    let (url, server) = start(&path).await;
    let a = &account(&url, "林工", "desktop").await;
    let b = &account(&url, "Bob", "web").await;
    let c = &account(&url, "钱工", "mobile").await;
    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    assert_eq!(post(&url, "meetings", a, json!({}), 200).await, meeting);
    assert_eq!(meeting["code"].as_str().unwrap().len(), 12);
    let room = &meeting["room_id"];
    let invite = json!({"room_id":room,"name":"bob"});
    post(&url, "meetings/invite", c, invite.clone(), 404).await;
    post(&url, "meetings/invite", a, invite.clone(), 200).await;
    let code = json!({"code":meeting["code"]});
    post(&url, "meetings/preview", a, code.clone(), 404).await;
    assert_eq!(
        post(&url, "meetings/preview", b, code.clone(), 200).await,
        meeting
    );
    let inbox = page(&url, b).await;
    assert_eq!(inbox["invitations"], json!([meeting]));
    assert_eq!(inbox["rooms"], json!([]));
    post(&url, "meetings/decline", b, meeting.clone(), 200).await;
    assert_eq!(page(&url, b).await["invitations"], json!([]));
    post(&url, "messages", b, message(room, "before"), 403).await;
    post(&url, "meetings/invite", a, invite, 200).await;
    post(
        &url,
        "meetings/accept",
        b,
        json!({"room_id":"mismatch","code":meeting["code"]}),
        404,
    )
    .await;
    for _ in 0..2 {
        post(&url, "meetings/accept", b, meeting.clone(), 200).await;
    }
    let joined = page(&url, b).await;
    assert_eq!(joined["rooms"].as_array().unwrap().len(), 2);
    assert_eq!(joined["invitations"], json!([]));
    let direct = &joined["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "direct")
        .unwrap()["id"];
    let mail = message(direct, "stable");
    let ack = post(&url, "messages", b, mail.clone(), 200).await;
    assert_eq!(ack, post(&url, "messages", b, mail, 200).await);
    post(&url, "messages", b, message(room, "stable"), 409).await;
    post(&url, "messages", a, message(room, "early"), 200).await;
    assert_eq!(page(&url, c).await["messages"], json!([]));
    post(&url, "meetings/accept", c, meeting.clone(), 200).await;
    post(&url, "messages", c, message(direct, "forbidden"), 403).await;
    post(&url, "messages", b, message(direct, "private"), 200).await;
    post(&url, "meetings/close", b, meeting.clone(), 404).await;
    post(&url, "meetings/close", a, meeting.clone(), 200).await;
    post(&url, "meetings/preview", c, code, 404).await;
    let seq = post(&url, "messages", b, message(room, "public"), 200).await;
    server.abort();
    let _ = server.await;
    let (url, server) = start(&path).await;
    let replay = page(&url, c).await;
    assert_eq!(replay["rooms"].as_array().unwrap().len(), 2);
    assert!(
        replay["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == *room && r["members"] == 3)
    );
    assert_eq!(replay["messages"].as_array().unwrap().len(), 1);
    assert_eq!(replay["messages"][0]["seq"], seq["seq"]);
    assert_eq!(replay["messages"][0]["sender"], "Bob");
    assert!(!replay.to_string().contains(b));
    server.abort();
}

#[tokio::test]
async fn hub_accounts_separate_sessions_and_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite3");
    let (url, server) = start(&path).await;
    let a = &account(&url, "Alice", "desktop").await;
    post(&url, "register", "", credentials("ALICE", "mobile"), 409).await;
    let mut bad = credentials("alice", "mobile");
    bad["password"] = json!("bad-password");
    post(&url, "login", "", bad, 401).await;
    let mobile = post(&url, "login", "", credentials("alice", "mobile"), 200).await;
    assert_eq!(mobile["name"], "Alice");
    let other = mobile["token"].as_str().unwrap();
    assert_ne!(other, a);
    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    assert_eq!(page(&url, other).await["active"], meeting);
    post(&url, "logout", a, json!({}), 200).await;
    post(&url, "sync", a, json!({"after":0}), 401).await;
    let b = &account(&url, "bob", "web").await;
    let db = Connection::open(path).unwrap();
    db.execute("UPDATE rooms SET expires=1", []).unwrap();
    post(&url, "meetings/accept", b, meeting.clone(), 404).await;
    let room = meeting["room_id"].as_str().unwrap();
    for (kind, text) in [
        ("exec", "id"),
        ("task", " "),
        ("text", &"x".repeat(16385)[..]),
    ] {
        post(
            &url,
            "messages",
            other,
            json!({"room_id":room,"kind":kind,"text":text,"client_id":"id"}),
            400,
        )
        .await;
    }
    db.execute("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<101)
        INSERT INTO posts(room,sender,client_id,kind,body,created) SELECT ?1,?2,x,'text','ok',0 FROM n",params![room,mobile["id"].as_str()]).unwrap();
    let first = page(&url, other).await;
    assert_eq!(first["more"], true);
    assert_eq!(first["cursor"], 100);
    let next = post(&url, "sync", other, json!({"after":100}), 200).await;
    assert_eq!(next["more"], false);
    assert_eq!(next["cursor"], 101);
    server.abort();
}

#[tokio::test]
async fn hub_old_device_can_be_claimed_only_once_and_preserves_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE devices(id TEXT PRIMARY KEY, name TEXT, token_hash BLOB);
        CREATE TABLE contacts(owner TEXT REFERENCES devices,peer TEXT REFERENCES devices);
        CREATE TABLE mail(seq INTEGER PRIMARY KEY,sender TEXT REFERENCES devices,recipient TEXT REFERENCES devices,client_id TEXT,kind TEXT,body TEXT,created INTEGER);").unwrap();
    db.execute(
        "INSERT INTO devices VALUES ('a','重复名称',?1),('b','重复名称',?2)",
        params![hash("old-a"), hash("old-b")],
    )
    .unwrap();
    db.execute_batch("INSERT INTO contacts VALUES('a','b'),('b','a'); INSERT INTO mail VALUES(7,'b','a','1','text','hello',123);").unwrap();
    let (url, server) = start(&path).await;
    post(&url, "sync", "old-a", json!({"after":0}), 401).await;
    let user = post(
        &url,
        "upgrade",
        "old-a",
        credentials("alice", "desktop"),
        200,
    )
    .await;
    post(&url, "upgrade", "old-a", credentials("again", "web"), 401).await;
    let token = user["token"].as_str().unwrap();
    let first = page(&url, token).await;
    assert_eq!(first["rooms"][0]["kind"], "direct");
    assert_eq!(first["messages"][0]["seq"], 7);
    assert_eq!(first["messages"][0]["text"], "hello");
    post(&url, "upgrade", "old-b", credentials("bob", "web"), 200).await;
    assert_eq!(page(&url, token).await["rooms"][0]["name"], "bob");
    server.abort();
}

#[tokio::test]
async fn hub_project_identity_mentions_and_retirement() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("project.sqlite")).await;
    let a = &account(&url, "A", "desktop").await;
    let b = &account(&url, "B", "mobile").await;
    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    let room = &meeting["room_id"];
    let change = json!({"room_id":room,"name":"财务助手"});
    post(&url, "groups/agent", b, change.clone(), 403).await;
    post(
        &url,
        "groups/project",
        a,
        json!({"room_id":room,"name":"/private/x"}),
        400,
    )
    .await;
    post(
        &url,
        "groups/project",
        a,
        json!({"room_id":room,"name":"支付项目"}),
        200,
    )
    .await;
    post(&url, "meetings/accept", b, meeting.clone(), 200).await;
    post(&url, "groups/project", b, change.clone(), 403).await;
    post(&url, "groups/agent", b, change.clone(), 200).await;
    post(&url, "groups/agent", a, change.clone(), 409).await;
    let page_a = page(&url, a).await;
    let rooms = page_a["rooms"].as_array().unwrap();
    let group = rooms.iter().find(|v| v["id"] == *room).unwrap();
    assert_eq!(group["project"], "支付项目");
    let agent = &group["agents"][0];
    assert_eq!(agent["account"], "B");
    let mut msg = json!({"room_id":room,"agent_id":agent["id"],"client_id":"1","kind":"mention","text":"检查接口"});
    let ack = post(&url, "messages", a, msg.clone(), 200).await;
    let mut reply = msg.clone();
    reply["kind"] = json!("agent");
    reply["client_id"] = json!("2");
    post(&url, "messages", a, reply.clone(), 403).await;
    post(&url, "messages", b, reply, 200).await;
    let mut cross = msg.clone();
    cross["room_id"] = rooms.iter().find(|v| v["kind"] == "direct").unwrap()["id"].clone();
    cross["client_id"] = json!("cross");
    post(&url, "messages", a, cross, 404).await;
    post(
        &url,
        "groups/agent",
        b,
        json!({"room_id":room,"name":""}),
        200,
    )
    .await;
    assert_eq!(post(&url, "messages", a, msg.clone(), 200).await, ack);
    msg["client_id"] = json!("3");
    post(&url, "messages", a, msg, 404).await;
    post(&url, "groups/agent", a, change, 409).await;
    let history = page(&url, b).await;
    assert_eq!(history["messages"][0]["agent_owner"], agent["owner"]);
    assert_eq!(history["messages"][1]["agent_name"], "财务助手");
    server.abort();
}

#[tokio::test]
async fn hub_voice_membership_pcm_and_no_echo() {
    use futures::{SinkExt, StreamExt};
    use tokio::time::{Duration, timeout};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    };
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = start(&dir.path().join("voice.sqlite")).await;
    let a = &account(&url, "Caller", "desktop").await;
    let b = &account(&url, "Peer", "mobile").await;
    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    let ws = format!(
        "{}/voice/{}",
        url.replacen("http", "ws", 1),
        meeting["room_id"].as_str().unwrap()
    );
    let open = |token: &str| {
        let mut req = ws.as_str().into_client_request().unwrap();
        req.headers_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        connect_async(req)
    };
    assert!(open(b).await.is_err());
    assert!(open("invalid").await.is_err());
    post(&url, "meetings/accept", b, meeting, 200).await;
    let (mut left, _) = open(a).await.unwrap();
    let (mut right, _) = open(b).await.unwrap();
    for peer in [&mut left, &mut right] {
        assert_eq!(
            peer.next().await.unwrap().unwrap().into_text().unwrap(),
            "ready"
        );
    }
    let data = vec![37; 640];
    left.send(Message::Binary(data.clone().into()))
        .await
        .unwrap();
    let received = timeout(Duration::from_secs(2), async {
        while let Some(Ok(msg)) = right.next().await {
            if let Message::Binary(b) = msg {
                return b;
            }
        }
        panic!("no audio");
    })
    .await
    .unwrap();
    assert_eq!(received.as_ref(), data.as_slice());
    assert!(
        timeout(Duration::from_millis(90), async {
            while let Some(Ok(msg)) = left.next().await {
                if msg.is_binary() {
                    return;
                }
            }
        })
        .await
        .is_err()
    );
    assert!(
        page(&url, b).await["messages"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test]
async fn hub_invite_code_gate_security_headers_and_login_lockout() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub-public.sqlite3");
    let app = router_with_config(
        &path,
        HubSecurityConfig {
            invite_code: Some("QA-PUBLIC-2026".into()),
            trust_proxy: false,
            allowed_origins: vec![],
            rate_limits_enabled: true,
        },
    )
    .unwrap();
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", tcp.local_addr().unwrap());
    let url = format!("{origin}/agent/hub/v2");
    let server = tokio::spawn(async move {
        axum::serve(
            tcp,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap()
    });

    // Pure hub router must NOT expose Agent/Workspace routes and must set security headers.
    let client = Client::new();
    let info_resp = client.get(format!("{url}/info")).send().await.unwrap();
    assert_eq!(info_resp.status(), StatusCode::OK);
    assert_eq!(
        info_resp.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(info_resp.headers().get("x-frame-options").unwrap(), "DENY");
    let info: Value = info_resp.json().await.unwrap();
    assert_eq!(info["invite_required"], json!(true));
    assert_eq!(
        client
            .get(format!("{origin}/agent/workspaces"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    // Registration rejects missing or wrong invite code.
    post(&url, "register", "", credentials("Alice", "desktop"), 403).await;
    post(
        &url,
        "register",
        "",
        json!({"name":"Alice","password":"test-only-secret","kind":"desktop","invite_code":"wrong"}),
        403,
    )
    .await;
    // Correct invite code registers successfully.
    let reg = post(
        &url,
        "register",
        "",
        json!({"name":"Alice","password":"test-only-secret","kind":"desktop","invite_code":"QA-PUBLIC-2026"}),
        200,
    )
    .await;
    assert!(!reg["token"].as_str().unwrap().is_empty());

    // Login does NOT require invite code.
    post(&url, "login", "", credentials("Alice", "test-only-secret"), 400).await;
    post(&url, "login", "", credentials("Alice", "desktop"), 200).await;

    // Repeated bad password triggers account lockout (429).
    for _ in 0..8 {
        post(
            &url,
            "login",
            "",
            json!({"name":"Alice","password":"wrong-password-1","kind":"desktop"}),
            401,
        )
        .await;
    }
    post(
        &url,
        "login",
        "",
        json!({"name":"Alice","password":"test-only-secret","kind":"desktop"}),
        429,
    )
    .await;

    server.abort();
}

#[tokio::test]
async fn hub_live_session_relay_enforces_observe_consent_control_and_cleanup() {
    use futures::{SinkExt, StreamExt};
    use tokio::time::{Duration, timeout};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub-relay.sqlite3");
    let (url, server) = start(&path).await;
    let a = &account(&url, "梁辰", "desktop").await;
    let b = &account(&url, "李明", "desktop").await;
    let c = &account(&url, "路人", "desktop").await;

    let meeting = post(&url, "meetings", a, json!({}), 200).await;
    let room = meeting["room_id"].as_str().unwrap().to_owned();
    post(&url, "meetings/accept", b, meeting, 200).await;

    let ws_open = |token: &str, suffix: &str| {
        let mut req = format!("{}{suffix}", url.replacen("http://", "ws://", 1))
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        connect_async(req)
    };
    async fn next_json(
        ws: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) -> Value {
        timeout(Duration::from_secs(3), async {
            while let Some(Ok(msg)) = ws.next().await {
                if let Message::Text(t) = msg {
                    return serde_json::from_str::<Value>(&t).unwrap();
                }
            }
            panic!("ws closed unexpectedly");
        })
        .await
        .unwrap()
    }

    // Host starts an observe-only live session share.
    let (mut host_ws, _) = ws_open(
        a,
        &format!("/shares/{room}/host?mode=observe&title=DebugSession&workspace=demo"),
    )
    .await
    .unwrap();
    let host_ready = next_json(&mut host_ws).await;
    assert_eq!(host_ready["type"], "ready");
    let share_id = host_ready["share_id"].as_str().unwrap().to_owned();

    // Host pushes initial snapshot.
    host_ws
        .send(Message::Text(
            json!({
                "type": "snapshot",
                "title": "DebugSession",
                "workspace": "demo",
                "status": "idle",
                "blocks": [{"role": "user", "text": "帮我看下构建日志"}]
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

    // Room sync exposes the live share; non-member C cannot join.
    let b_sync = page(&url, b).await;
    let room_entry = b_sync["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == room)
        .unwrap();
    assert_eq!(room_entry["shares"][0]["share_id"], share_id);
    assert_eq!(room_entry["shares"][0]["mode"], "observe");
    assert!(
        ws_open(c, &format!("/shares/{room}/join/{share_id}"))
            .await
            .is_err()
    );

    // Guest B joins and immediately receives ready (can_control=false) + cached snapshot.
    let (mut guest_ws, _) = ws_open(b, &format!("/shares/{room}/join/{share_id}"))
        .await
        .unwrap();
    let guest_ready = next_json(&mut guest_ws).await;
    assert_eq!(guest_ready["type"], "ready");
    assert_eq!(guest_ready["can_control"], json!(false));
    let guest_snap = next_json(&mut guest_ws).await;
    assert_eq!(guest_snap["type"], "snapshot");
    assert_eq!(guest_snap["blocks"][0]["text"], "帮我看下构建日志");

    let host_joined = next_json(&mut host_ws).await;
    assert_eq!(host_joined["type"], "guest_joined");
    let guest_id = host_joined["guest_id"].as_str().unwrap().to_owned();

    // Unauthorized guest action is rejected at the relay server.
    guest_ws
        .send(Message::Text(
            json!({"type":"action","req_id":"r1","action":"send","text":"偷偷执行"})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let denied = next_json(&mut guest_ws).await;
    assert_eq!(denied["type"], "error");

    // Guest requests control -> Host receives verified request -> Host grants control.
    guest_ws
        .send(Message::Text(json!({"type":"request_control"}).to_string().into()))
        .await
        .unwrap();
    let req_ctrl = next_json(&mut host_ws).await;
    assert_eq!(req_ctrl["type"], "request_control");
    assert_eq!(req_ctrl["guest_name"], "李明");

    host_ws
        .send(Message::Text(
            json!({"type":"grant_control","guest_id":guest_id,"allowed":true})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let ctrl_up = next_json(&mut guest_ws).await;
    assert_eq!(ctrl_up["type"], "control_updated");
    assert_eq!(ctrl_up["can_control"], json!(true));
    let _host_guests_up = next_json(&mut host_ws).await;

    // Guest live typing draft + action now flow through with server-stamped identity.
    guest_ws
        .send(Message::Text(
            json!({"type":"draft","text":"我来查一下依赖"}).to_string().into(),
        ))
        .await
        .unwrap();
    let draft_ev = next_json(&mut host_ws).await;
    assert_eq!(draft_ev["type"], "remote_draft");
    assert_eq!(draft_ev["guest_name"], "李明");
    assert_eq!(draft_ev["text"], "我来查一下依赖");

    guest_ws
        .send(Message::Text(
            json!({"type":"action","req_id":"r2","action":"send","text":"运行 cargo check"})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let action_ev = next_json(&mut host_ws).await;
    assert_eq!(action_ev["type"], "remote_action");
    assert_eq!(action_ev["actor"], "human");
    assert_eq!(action_ev["guest_name"], "李明");
    assert_eq!(action_ev["text"], "运行 cargo check");
    let _clear_draft = next_json(&mut host_ws).await;

    // Host instantly revokes control back to observe-only.
    host_ws
        .send(Message::Text(
            json!({"type":"set_mode","mode":"observe"}).to_string().into(),
        ))
        .await
        .unwrap();
    let revoked = next_json(&mut guest_ws).await;
    assert_eq!(revoked["type"], "control_updated");
    assert_eq!(revoked["can_control"], json!(false));

    // Closing Host ends share and purges it from sync.
    drop(host_ws);
    let ended = next_json(&mut guest_ws).await;
    assert_eq!(ended["type"], "ended");
    tokio::time::sleep(Duration::from_millis(40)).await;
    let after_sync = page(&url, b).await;
    let room_after = after_sync["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == room)
        .unwrap();
    assert_eq!(room_after["shares"], json!([]));

    server.abort();
}
