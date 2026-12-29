//! Outbound only. Never reuse the Agent kernel's credentials or follow redirects.
use crate::state::{HubDevice, HubReply};
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::IpAddr;
use std::time::Duration;

fn is_private_or_local_host(host: &str) -> bool {
    let lower = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".local") || lower.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                let [a, b, ..] = v4.octets();
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    // CGNAT / Tailscale / WireGuard RFC6598 100.64.0.0/10
                    || (a == 100 && (64..=127).contains(&b))
            }
            IpAddr::V6(v6) => {
                let seg0 = v6.segments()[0];
                v6.is_loopback()
                    || (seg0 & 0xfe00) == 0xfc00 // ULA fc00::/7
                    || (seg0 & 0xffc0) == 0xfe80 // link-local fe80::/10
            }
        };
    }
    false
}

pub fn server_origin(raw: &str) -> Result<String, String> {
    let invalid = "请输入云端地址，例如 https://hub.example.com 或内网 http://10.8.0.1:41201";
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| invalid)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "/" | "/agent/" | "/agent")
    {
        return Err(invalid.into());
    }
    if url.scheme() == "http" {
        let host = url.host_str().unwrap_or("");
        if !is_private_or_local_host(host) {
            return Err("公网服务器必须使用 https:// 加密连接（仅内网或 VPN 地址允许 http://）".into());
        }
    }
    Ok(url.origin().ascii_serialization())
}

pub fn meeting_code(server: &str, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let invalid = "请输入 12 位会议号或本服务器的会议链接";
    let digits = |s: &str| s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit());
    if digits(raw) {
        return Ok(raw.to_owned());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| invalid)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.origin().ascii_serialization() != server_origin(server)?
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/agent/"
        || url.query().is_some()
        || raw.chars().any(char::is_whitespace)
    {
        return Err(invalid.into());
    }
    url.fragment()
        .and_then(|s| s.strip_prefix("meeting="))
        .filter(|s| digits(s))
        .map(String::from)
        .ok_or_else(|| invalid.into())
}

#[derive(Deserialize)]
struct Registered {
    id: String,
    name: String,
    token: String,
}

#[derive(Deserialize)]
struct Sent {
    seq: i64,
}

pub async fn request(
    server: String,
    token: Option<String>,
    op: &'static str,
    body: Value,
) -> Result<HubReply, String> {
    let server = server_origin(&server)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;
    let base = format!("{server}/agent/hub/v2");
    let authenticating = matches!(op, "login" | "register" | "upgrade");
    if authenticating {
        let info = client
            .get(format!("{base}/info"))
            .send()
            .await
            .map_err(|_| "无法连接 Hub，请检查地址和网络")?;
        if !info.status().is_success()
            || info
                .json::<Value>()
                .await
                .map_err(|_| "无法确认 Hub 版本")?["version"]
                != 2
        {
            return Err("请确认服务器以 --hub-only 或 --cloud 启动并支持 Hub v2".into());
        }
    }
    let mut req = client.post(format!("{base}/{op}")).json(&body);
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    let mut response = req
        .send()
        .await
        .map_err(|_| "无法连接 Hub，请检查地址和网络")?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED && !authenticating {
        return Ok(HubReply::Expired);
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Hub 连接中断")? {
        if data.len() + chunk.len() > 10 * 1024 * 1024 {
            return Err("Hub 响应过大".into());
        }
        data.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&data).unwrap_or(json!({}));
        return Err(err["error"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| format!("Hub HTTP {status} · 请确认服务器以 --cloud 启动")));
    }
    let invalid = |_: serde_json::Error| "Hub 响应格式错误";
    Ok(match op {
        "register" | "login" | "upgrade" => {
            let Registered { id, name, token } = serde_json::from_slice(&data).map_err(invalid)?;
            if id.is_empty() || name.is_empty() || token.is_empty() {
                return Err("Hub 登录回执无效".into());
            }
            HubReply::Session(HubDevice {
                server,
                id,
                name,
                token,
            })
        }
        "meetings" => HubReply::Created(serde_json::from_slice(&data).map_err(invalid)?),
        "meetings/preview" => HubReply::Preview(serde_json::from_slice(&data).map_err(invalid)?),
        "meetings/accept" => {
            let value: Value = serde_json::from_slice(&data).map_err(invalid)?;
            let room = value["room_id"].as_str().ok_or("会议回执无效")?;
            if room.is_empty() || value["room_id"] != body["room_id"] {
                return Err("会议回执不匹配".into());
            }
            HubReply::Joined(room.to_owned())
        }
        "groups/agent" | "groups/project" | "logout" | "meetings/close" | "meetings/invite"
        | "meetings/decline" => {
            if serde_json::from_slice::<Value>(&data).map_err(invalid)?["ok"] != true {
                return Err("Hub 操作未确认".into());
            }
            HubReply::Done
        }
        "messages" => {
            let Sent { seq } = serde_json::from_slice(&data).map_err(invalid)?;
            if seq <= 0 {
                return Err("Hub 消息回执无效".into());
            }
            HubReply::Sent
        }
        "sync" => HubReply::Synced(serde_json::from_slice(&data).map_err(invalid)?),
        _ => return Err("未知通讯操作".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hub_restricts_server_and_credentials() {
        assert_eq!(
            server_origin("http://10.8.0.1:41201/agent/").unwrap(),
            "http://10.8.0.1:41201"
        );
        assert_eq!(
            server_origin("http://100.64.1.2:41201").unwrap(),
            "http://100.64.1.2:41201"
        );
        assert_eq!(
            server_origin("https://hub.example.com/").unwrap(),
            "https://hub.example.com"
        );
        for url in [
            "file:///a",
            "https://name:pass@host",
            "https://host/command",
            "http://host/?token=x",
            "http://hub.example.com:41201",
            "http://8.8.8.8:41201",
        ] {
            assert!(server_origin(url).is_err(), "should reject {url}");
        }
    }

    #[test]
    fn hub_meeting_links_are_origin_bound() {
        let server = "https://Example.com:443/agent/";
        let code = "000123456789";
        for raw in [code, " https://example.com/agent/#meeting=000123456789 "] {
            assert_eq!(meeting_code(server, raw).unwrap(), code);
        }
        for raw in [
            "12345678901",
            "0001234567890",
            "00012345678x",
            "https://example.com.evil/agent/#meeting=000123456789",
            "https://user@example.com/agent/#meeting=000123456789",
            "https://example.com:444/agent/#meeting=000123456789",
            "http://example.com/agent/#meeting=000123456789",
            "https://example.com/agent/?foo#meeting=000123456789",
            "https://example.com/#meeting=000123456789",
            "https://example.com/agent/#meeting=000123456789&x",
        ] {
            assert!(meeting_code(server, raw).is_err());
        }
    }
}
