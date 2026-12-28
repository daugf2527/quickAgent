//! Hub-only audio. The transport is not an Agent command channel.
use super::hub::server_origin;
use crate::state::HubDevice;
use futures::{SinkExt, StreamExt};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

#[cfg(any(windows, target_os = "macos"))]
mod native;
#[cfg(target_os = "linux")]
mod pulse;
const FRAME: usize = 640;
type Audio = Vec<u8>;
#[derive(Default)]
pub struct Control {
    pub muted: AtomicBool,
    pub connected: AtomicBool,
    stopped: AtomicBool,
}
pub struct Call(pub Arc<Control>);
impl Drop for Call {
    fn drop(&mut self) {
        self.0.stopped.store(true, Ordering::Release);
    }
}
impl Call {
    pub fn muted(&self) -> bool {
        self.0.muted.load(Ordering::Relaxed)
    }
    pub fn connected(&self) -> bool {
        self.0.connected.load(Ordering::Relaxed)
    }
    pub fn toggle(&self) {
        self.0.muted.fetch_xor(true, Ordering::Relaxed);
    }
}
struct Guard(Arc<Control>);
impl Drop for Guard {
    fn drop(&mut self) {
        self.0.stopped.store(true, Ordering::Release);
    }
}
fn endpoint(server: &str, room: &str) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(&server_origin(server)?).map_err(|_| "无效的 Hub 地址")?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .map_err(|_| "无效的协议")?;
    url.path_segments_mut()
        .map_err(|_| "无效的地址")?
        .extend(["agent", "hub", "v2", "voice", room]);
    Ok(url)
}

pub async fn talk(device: HubDevice, room: String, ctrl: Arc<Control>) -> Result<(), String> {
    let _guard = Guard(ctrl.clone());
    let url = endpoint(&device.server, &room)?;
    let host = url.host_str().ok_or("缺少主机名")?;
    let port = url.port_or_known_default().ok_or("缺少端口")?;
    let mut req = url
        .as_str()
        .into_client_request()
        .map_err(|_| "语音地址无效")?;
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {}", device.token)
            .parse()
            .map_err(|_| "令牌无效")?,
    );
    // Do not follow redirects carrying the session credential.
    let mut ws = timeout(Duration::from_secs(10), async {
        let tcp = tokio::net::TcpStream::connect((host, port))
            .await
            .map_err(|_| "无法连接语音服务")?;
        let _ = tcp.set_nodelay(true);
        let (mut ws, _) = tokio_tungstenite::client_async_tls(req, tcp)
            .await
            .map_err(|_| "语音握手失败，请检查登录状态及服务器版本")?;
        match ws.next().await {
            Some(Ok(Message::Text(value))) if value == "ready" => Ok(ws),
            _ => Err("无法加入，可能已在其他设备通话或房间已满"),
        }
    })
    .await
    .map_err(|_| "语音连接超时")??;
    if ctrl.stopped.load(Ordering::Acquire) {
        return Ok(());
    }
    let (tx, mut input) = mpsc::channel::<Audio>(5);
    let (output, rx) = mpsc::channel::<Audio>(5);
    let (fail, mut errors) = mpsc::unbounded_channel::<String>();
    #[cfg(target_os = "linux")]
    pulse::start(ctrl.clone(), tx, rx, fail)?;
    #[cfg(any(windows, target_os = "macos"))]
    native::start(ctrl.clone(), tx, rx, fail)?;
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    return Err("此平台暂不支持语音".into());
    ctrl.connected.store(true, Ordering::Release);
    let mut timer = tokio::time::interval(Duration::from_millis(50));
    let mut last = tokio::time::Instant::now();
    loop {
        if ctrl.stopped.load(Ordering::Acquire) {
            return Ok(());
        }
        tokio::select! {
            _=timer.tick()=>if last.elapsed()>Duration::from_secs(18) {return Err("语音连接已超时".into());},
            Some(e)=errors.recv()=>return Err(e),
            Some(packet)=input.recv()=>{
                if !ctrl.muted.load(Ordering::Relaxed) {
                    timeout(Duration::from_secs(2),ws.send(Message::Binary(packet.into()))).await
                        .map_err(|_|"语音发送超时")?.map_err(|_|"语音发送中断")?;
                }
            }
            next=ws.next()=>{
                last=tokio::time::Instant::now();
                match next {
                    Some(Ok(Message::Binary(bytes))) if bytes.len()==FRAME=>{let _=output.try_send(bytes.to_vec());}
                    Some(Ok(Message::Ping(_)))=>{
                        timeout(Duration::from_secs(2),ws.flush()).await.map_err(|_|"连接超时")?.map_err(|_|"语音连接中断")?;
                    }
                    Some(Ok(Message::Pong(_)))=>(),
                    _=>return Err("语音已断开".into()),
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_endpoint_and_stop() {
        assert_eq!(
            endpoint("https://hub.local/agent/", "dm:a:b")
                .unwrap()
                .as_str(),
            "wss://hub.local/agent/hub/v2/voice/dm:a:b"
        );
        assert!(endpoint("http://me@host", "x").is_err());
        let ctrl = Arc::new(Control::default());
        let call = Call(ctrl.clone());
        call.toggle();
        assert!(call.muted());
        drop(call);
        assert!(ctrl.stopped.load(Ordering::Acquire));
    }
}
