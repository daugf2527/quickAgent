//! Hub identities are independent of Agent settings and OS devices.
use super::{security::HubSecurity, *};
use axum::{Extension, extract::ConnectInfo};
use ring::pbkdf2;
use std::{net::SocketAddr, num::NonZeroU32};

const COST: NonZeroU32 = NonZeroU32::new(600_000).unwrap();
const SESSION_MS: i64 = 90 * 24 * 60 * 60 * 1000;
static KDF_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);
// Dummy salt/digest for constant-time login failure when an account does not exist.
const DUMMY_SALT: &[u8] = b"quickagent-hub-dummy-salt-v2";
const DUMMY_DIGEST: [u8; 32] = [0xA5; 32];

#[derive(Deserialize)]
pub(super) struct Credentials {
    name: String,
    password: String,
    kind: String,
    #[serde(default)]
    invite_code: Option<String>,
}

pub(super) fn bearer(headers: &HeaderMap) -> Result<Vec<u8>> {
    let token = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .filter(|s| !s.is_empty())
        .ok_or_else(unauthorized)?;
    Ok(hash(token))
}

pub(super) fn unauthorized() -> Error {
    error(StatusCode::UNAUTHORIZED, "登录已失效，请重新登录")
}

fn issue(db: &Connection, id: &str, name: &str, kind: &str, now: i64) -> Result<Value> {
    let token = random::<32>()?;
    db.execute("DELETE FROM sessions WHERE expires<=?1", [now])
        .map_err(internal)?;
    db.execute(
        "INSERT INTO sessions(token_hash,account,kind,seen,expires) VALUES(?1,?2,?3,?4,?5)",
        params![hash(&token), id, kind, now, now + SESSION_MS],
    )
    .map_err(internal)?;
    Ok(json!({"id":id,"name":name,"token":token}))
}

// Never hold the shared SQL connection during a password derivation.
async fn authenticate(
    store: Store,
    security: HubSecurity,
    client_ip: String,
    input: Credentials,
    login: bool,
    legacy: Option<Vec<u8>>,
) -> Result<Json<Value>> {
    let name = input.name.trim().to_string();
    let kind = input.kind;
    if !matches!(kind.as_str(), "web" | "desktop" | "mobile")
        || !(1..=32).contains(&name.chars().count())
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "._-".contains(c))
        || !(8..=128).contains(&input.password.chars().count())
        || input.password.trim().is_empty()
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "账号为 1–32 个字母、数字、中文或 ._-，密码为 8–128 个字符",
        ));
    }
    if login {
        security.check_rate("auth_login", &client_ip, 15, 60)?;
        security.check_account_lockout(&name)?;
    } else if legacy.is_some() {
        security.check_rate("auth_upgrade", &client_ip, 8, 60)?;
    } else {
        security.check_rate("auth_register", &client_ip, 8, 60)?;
        security.verify_invite_code(input.invite_code.as_deref())?;
    }
    let _ip_kdf_guard = security.acquire_ip_kdf_guard(&client_ip)?;
    let permit = KDF_SLOTS
        .try_acquire()
        .map_err(|_| error(StatusCode::TOO_MANY_REQUESTS, "登录繁忙，请稍后重试"))?;
    let db = store.clone();
    let sec_for_kdf = security.clone();
    let (id, name, salt, digest) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let password = input.password.as_bytes();
        if login {
            let row: Option<(String, String, String, Vec<u8>)> = db
                .lock()
                .map_err(internal)?
                .query_row(
                    "SELECT id,name,salt,digest FROM accounts WHERE name=?1 AND digest IS NOT NULL",
                    [&name],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(internal)?;
            let invalid = || error(StatusCode::UNAUTHORIZED, "账号或密码错误");
            let Some((id, name, salt, digest)) = row else {
                // Equalize timing to prevent account enumeration.
                let _ = pbkdf2::verify(
                    pbkdf2::PBKDF2_HMAC_SHA256,
                    COST,
                    DUMMY_SALT,
                    password,
                    &DUMMY_DIGEST,
                );
                sec_for_kdf.record_login_failure(&name);
                return Err(invalid());
            };
            if pbkdf2::verify(
                pbkdf2::PBKDF2_HMAC_SHA256,
                COST,
                salt.as_bytes(),
                password,
                &digest,
            )
            .is_err()
            {
                sec_for_kdf.record_login_failure(&name);
                return Err(invalid());
            }
            sec_for_kdf.clear_login_failure(&name);
            Ok((id, name, salt, digest))
        } else {
            let salt = random::<16>()?;
            let mut digest = vec![0; 32];
            pbkdf2::derive(
                pbkdf2::PBKDF2_HMAC_SHA256,
                COST,
                salt.as_bytes(),
                password,
                &mut digest,
            );
            Ok((random::<16>()?, name, salt, digest))
        }
    })
    .await
    .map_err(internal)??;
    run(store, None, move |db, _, now| {
        if login {
            return issue(db, &id, &name, &kind, now);
        }
        let taken: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM accounts WHERE name=?1)",
                [&name],
                |r| r.get(0),
            )
            .map_err(internal)?;
        if taken {
            return Err(error(StatusCode::CONFLICT, "该账号已注册，请直接登录"));
        }
        let account = if let Some(old) = legacy {
            let account: String = db
                .query_row(
                    "SELECT id FROM accounts WHERE legacy_hash=?1 AND digest IS NULL",
                    [old],
                    |r| r.get(0),
                )
                .optional()
                .map_err(internal)?
                .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "旧凭据已失效或已升级"))?;
            db.execute(
                "UPDATE accounts SET name=?1,salt=?2,digest=?3,legacy_hash=NULL WHERE id=?4",
                params![name, salt, digest, account],
            )
            .map_err(internal)?;
            account
        } else {
            db.execute(
                "INSERT INTO accounts(id,name,salt,digest) VALUES(?1,?2,?3,?4)",
                params![id, name, salt, digest],
            )
            .map_err(internal)?;
            id
        };
        issue(db, &account, &name, &kind, now)
    })
    .await
}

pub(super) async fn register(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(input): Json<Credentials>,
) -> Result<Json<Value>> {
    let ip = security.client_ip(peer, &headers);
    authenticate(db, security, ip, input, false, None).await
}
pub(super) async fn login(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(input): Json<Credentials>,
) -> Result<Json<Value>> {
    let ip = security.client_ip(peer, &headers);
    authenticate(db, security, ip, input, true, None).await
}
pub(super) async fn upgrade(
    State(db): State<Store>,
    Extension(security): Extension<HubSecurity>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(input): Json<Credentials>,
) -> Result<Json<Value>> {
    let ip = security.client_ip(peer, &headers);
    authenticate(db, security, ip, input, false, Some(bearer(&headers)?)).await
}
pub(super) async fn logout(State(db): State<Store>, headers: HeaderMap) -> Result<Json<Value>> {
    let key = bearer(&headers)?;
    run(db, Some(headers), move |db, _, _| {
        db.execute("DELETE FROM sessions WHERE token_hash=?1", [key])
            .map_err(internal)?;
        Ok(json!({"ok":true}))
    })
    .await
}
