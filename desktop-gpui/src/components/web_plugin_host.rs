//! Cross-platform Web Plugin Host powered by `gpui-component`'s `wry` WebView
//! (WebView2 on Windows, WKWebView on macOS, WebKitGTK on Linux).
//!
//! 1:1 protocol parity with `frontend/src/plugins/html-page.tsx` + `host.ts`:
//! - Loads a same-origin host wrapper on `http://127.0.0.1:<port>/agent/info?__gpui_host=1`
//!   which immediately mounts the actual plugin page inside a full-bleed same-origin `<iframe>`.
//!   This preserves exact browser iframe semantics (`window.parent !== window`, `event.source === parent`,
//!   `event.origin === location.origin`) so ALL bundled & external QuickAgent Web plugins
//!   (Markdown / PPT / Word / Excel / PDF / DB / SSH / custom HTML skill pages) run 100% unmodified!
//! - Bridges `skill-package/request` (`tool`, `session`, `service`, `workspace`) through `wry` IPC
//!   to the local Rust kernel HTTP endpoints and posts `skill-package/response` back into the iframe.
//! - Syncs `quickagent:theme`, `quickagent:open-file`, and forwards `quickagent:ask-ai` back to GPUI.

use crate::kernel::{KernelClient, SkillPackageSummary};
use anyhow::Result;
use gpui::{App, AppContext as _, Entity, Window};
use gpui_component::{webview::WebView, wry::WebViewBuilder};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

const SESSION_METHODS: &[&str] = &[
    "models",
    "open",
    "create",
    "prompt",
    "events",
    "status",
    "cancel",
    "upload",
    "attachment",
    "tool_calls",
    "tool_result",
];

const SERVICE_METHODS: &[&str] = &["project", "task", "events", "resource"];

#[derive(Clone, Debug)]
pub enum WebPluginEvent {
    AskAi {
        plugin: String,
        prompt: Option<String>,
    },
    StudioContext {
        badge: String,
        detail: String,
    },
}

#[allow(dead_code)]
pub struct WebPluginHost {
    pub key: String,
    pub owner_id: String,
    pub page_id: String,
    pub title: String,
    pub current_plugin_url: String,
    pub webview: Entity<WebView>,
    visible: bool,
    last_dark: bool,
}

impl WebPluginHost {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        key: String,
        owner: SkillPackageSummary,
        page_id: String,
        title: String,
        plugin_url: String,
        workspace_root: String,
        dark: bool,
        kernel: KernelClient,
        event_tx: mpsc::Sender<WebPluginEvent>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Self> {
        let host_url = format!(
            "{}/agent/info?__gpui_host=1",
            kernel.base_url.trim_end_matches('/')
        );
        let sandbox = if owner.remote {
            "allow-scripts"
        } else {
            "allow-scripts allow-same-origin allow-downloads allow-modals allow-popups"
        };
        let init_script = build_host_init_script(&plugin_url, sandbox);

        let (reply_tx, reply_rx) = mpsc::channel::<String>();
        let ipc_owner = owner.clone();
        let ipc_kernel = kernel.clone();
        let ipc_workspace = workspace_root;
        let ipc_reply_tx = reply_tx.clone();
        let ipc_event_tx = event_tx;

        let raw_webview = WebViewBuilder::new()
            .with_url(&host_url)
            .with_initialization_script(&init_script)
            .with_clipboard(true)
            .with_ipc_handler(move |req| {
                let body = req.body().clone();
                let owner_c = ipc_owner.clone();
                let kernel_c = ipc_kernel.clone();
                let ws_c = ipc_workspace.clone();
                let reply_c = ipc_reply_tx.clone();
                let event_c = ipc_event_tx.clone();
                std::thread::spawn(move || {
                    handle_ipc_message(&body, &owner_c, &kernel_c, &ws_c, &reply_c, &event_c);
                });
            })
            .build_as_child(&*window)?;

        let webview = cx.new(|cx| WebView::new(raw_webview, window, cx));

        // Pump IPC responses back into the WebView on the GPUI foreground thread.
        let rx_shared = Arc::new(Mutex::new(reply_rx));
        let weak_webview = webview.downgrade();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let mut batch = Vec::new();
                if let Ok(guard) = rx_shared.lock() {
                    while let Ok(item) = guard.try_recv() {
                        batch.push(item);
                    }
                }
                if batch.is_empty() {
                    if weak_webview.upgrade().is_none() {
                        break;
                    }
                    continue;
                }
                let Some(entity) = weak_webview.upgrade() else {
                    break;
                };
                let _ = cx.update(|cx| {
                    entity.update(cx, |wv, _| {
                        for payload_json in batch {
                            let script =
                                format!("window.__quickagentSendToFrame({payload_json});");
                            let _ = wv.evaluate_script(&script);
                        }
                    });
                });
            }
        })
        .detach();

        Ok(Self {
            key,
            owner_id: owner.id,
            page_id,
            title,
            current_plugin_url: plugin_url,
            webview,
            visible: true,
            last_dark: dark,
        })
    }

    /// Mounts a same-origin interactive SSH PTY terminal WebView connected to
    /// `POST /agent/ssh/servers/{id}/terminal-ticket` + `ws://.../agent/ssh/servers/{id}/terminal?ticket=...`.
    pub fn new_ssh_terminal(
        key: String,
        server_id: String,
        title: String,
        dark: bool,
        kernel: &KernelClient,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Self> {
        let host_url = format!(
            "{}/agent/info?__gpui_ssh_term=1&sid={}",
            kernel.base_url.trim_end_matches('/'),
            urlencoding::encode(&server_id),
        );
        let init_script = build_ssh_terminal_init_script(&server_id, &title, dark);
        let raw_webview = WebViewBuilder::new()
            .with_url(&host_url)
            .with_initialization_script(&init_script)
            .with_clipboard(true)
            .build_as_child(&*window)?;
        let webview = cx.new(|cx| WebView::new(raw_webview, window, cx));
        Ok(Self {
            key,
            owner_id: "ssh".into(),
            page_id: server_id,
            title,
            current_plugin_url: host_url,
            webview,
            visible: true,
            last_dark: dark,
        })
    }

    /// Mounts a same-origin live SSH AI execution stream WebView connected to
    /// `POST /agent/ssh/servers/{id}/ai-stream-ticket` + `ws://.../agent/ssh/servers/{id}/ai-stream?ticket=...`.
    pub fn new_ssh_ai_stream(
        key: String,
        server_id: String,
        task_id: String,
        title: String,
        dark: bool,
        kernel: &KernelClient,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Self> {
        let host_url = format!(
            "{}/agent/info?__gpui_ssh_ai=1&sid={}",
            kernel.base_url.trim_end_matches('/'),
            urlencoding::encode(&server_id),
        );
        let init_script = build_ssh_ai_stream_init_script(&server_id, &task_id, &title, dark);
        let raw_webview = WebViewBuilder::new()
            .with_url(&host_url)
            .with_initialization_script(&init_script)
            .with_clipboard(true)
            .build_as_child(&*window)?;
        let webview = cx.new(|cx| WebView::new(raw_webview, window, cx));
        Ok(Self {
            key,
            owner_id: "ssh-ai".into(),
            page_id: server_id,
            title,
            current_plugin_url: host_url,
            webview,
            visible: true,
            last_dark: dark,
        })
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut App) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.webview.update(cx, |wv, _| {
            if visible {
                wv.show();
            } else {
                wv.hide();
            }
        });
    }

    pub fn sync_theme(&mut self, dark: bool, cx: &mut App) {
        if self.last_dark == dark {
            return;
        }
        self.last_dark = dark;
        let theme = if dark { "dark" } else { "light" };
        let payload = json!({ "type": "quickagent:theme", "theme": theme });
        self.send_to_frame(&payload, cx);
    }

    pub fn open_file(&self, file_url: &str, filename: &str, cx: &mut App) {
        let payload = json!({
            "type": "quickagent:open-file",
            "file": file_url,
            "name": filename,
        });
        self.send_to_frame(&payload, cx);
    }

    pub fn navigate_plugin(&mut self, plugin_url: &str, cx: &mut App) {
        if self.current_plugin_url == plugin_url {
            return;
        }
        self.current_plugin_url = plugin_url.to_owned();
        if let Ok(url_js) = serde_json::to_string(plugin_url) {
            let script = format!("window.__quickagentNavigateFrame({url_js});");
            self.webview.update(cx, |wv, _| {
                let _ = wv.evaluate_script(&script);
            });
        }
    }

    pub fn reload(&self, cx: &mut App) {
        self.webview.update(cx, |wv, _| {
            let _ = wv.evaluate_script("window.__quickagentReloadFrame();");
        });
    }

    fn send_to_frame(&self, payload: &Value, cx: &mut App) {
        if let Ok(json_str) = serde_json::to_string(payload) {
            let script = format!("window.__quickagentSendToFrame({json_str});");
            self.webview.update(cx, |wv, _| {
                let _ = wv.evaluate_script(&script);
            });
        }
    }
}

fn build_host_init_script(plugin_url: &str, sandbox: &str) -> String {
    let url_json = serde_json::to_string(plugin_url).unwrap_or_else(|_| "\"about:blank\"".into());
    let sandbox_json = serde_json::to_string(sandbox)
        .unwrap_or_else(|_| "\"allow-scripts allow-same-origin\"".into());
    format!(
        r#"(function() {{
  if (window !== window.top) return;
  if (location.pathname !== '/agent/info' || !location.search.includes('__gpui_host=1')) return;
  if (window.__quickagentGpuiHostReady) return;
  window.__quickagentGpuiHostReady = true;

  var targetUrl = {url_json};
  var sandboxAttr = {sandbox_json};
  var frameEl = null;
  var frameLoaded = false;
  var pendingOutbox = [];

  function flushOutbox() {{
    if (!frameLoaded || !frameEl || !frameEl.contentWindow) return;
    while (pendingOutbox.length > 0) {{
      var msg = pendingOutbox.shift();
      try {{
        frameEl.contentWindow.postMessage(msg, location.origin);
      }} catch (e) {{
        try {{ frameEl.contentWindow.postMessage(msg, '*'); }} catch (_) {{}}
      }}
    }}
  }}

  window.__quickagentSendToFrame = function(msg) {{
    if (frameLoaded && frameEl && frameEl.contentWindow) {{
      try {{
        frameEl.contentWindow.postMessage(msg, location.origin);
      }} catch (e) {{
        try {{ frameEl.contentWindow.postMessage(msg, '*'); }} catch (_) {{}}
      }}
    }} else {{
      pendingOutbox.push(msg);
    }}
  }};

  window.__quickagentNavigateFrame = function(nextUrl) {{
    targetUrl = nextUrl;
    if (frameEl) {{
      frameLoaded = false;
      frameEl.src = nextUrl;
    }}
  }};

  window.__quickagentReloadFrame = function() {{
    if (frameEl) {{
      frameLoaded = false;
      frameEl.src = targetUrl;
    }}
  }};

  window.addEventListener('message', function(event) {{
    if (!frameEl || event.source !== frameEl.contentWindow) return;
    var data = event.data;
    if (!data || typeof data !== 'object') return;
    if (
      data.type === 'skill-package/request' ||
      data.type === 'quickagent:studio-context' ||
      data.type === 'quickagent:ask-ai'
    ) {{
      try {{
        window.ipc.postMessage(JSON.stringify(data));
      }} catch (e) {{}}
    }}
  }});

  function mountHost() {{
    document.documentElement.innerHTML =
      '<head><meta charset="utf-8"><style>' +
      'html,body{{margin:0;padding:0;width:100%;height:100%;overflow:hidden;background:transparent;}}' +
      'iframe{{position:fixed;inset:0;width:100%;height:100%;border:0;display:block;}}' +
      '</style></head><body></body>';
    frameEl = document.createElement('iframe');
    frameEl.id = '__qa_plugin_frame';
    frameEl.setAttribute('sandbox', sandboxAttr);
    frameEl.addEventListener('load', function() {{
      frameLoaded = true;
      flushOutbox();
    }});
    frameEl.src = targetUrl;
    document.body.appendChild(frameEl);
  }}

  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', mountHost, {{ once: true }});
  }} else {{
    mountHost();
  }}
}})();"#,
    )
}

fn handle_ipc_message(
    raw: &str,
    owner: &SkillPackageSummary,
    kernel: &KernelClient,
    workspace_root: &str,
    reply_tx: &mpsc::Sender<String>,
    event_tx: &mpsc::Sender<WebPluginEvent>,
) {
    let Ok(msg) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let msg_type = msg["type"].as_str().unwrap_or("");
    match msg_type {
        "quickagent:ask-ai" => {
            if !owner.remote {
                let prompt = msg["prompt"].as_str().map(str::to_owned);
                let _ = event_tx.send(WebPluginEvent::AskAi {
                    plugin: owner.id.clone(),
                    prompt,
                });
            }
        }
        "quickagent:studio-context" => {
            if !owner.remote
                && let Some(ctx) = msg["context"].as_object()
                && let Some(badge) = ctx.get("badge").and_then(|v| v.as_str())
            {
                let detail = ctx
                    .get("detail")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned();
                let _ = event_tx.send(WebPluginEvent::StudioContext {
                    badge: badge.to_owned(),
                    detail,
                });
            }
        }
        "skill-package/request" => {
            let Some(id) = msg["id"].as_str() else {
                return;
            };
            if id.len() > 128 {
                return;
            }
            let send_reply = |result: Option<Value>, error: Option<String>| {
                let payload = json!({
                    "type": "skill-package/response",
                    "id": id,
                    "result": result,
                    "error": error,
                });
                if let Ok(s) = serde_json::to_string(&payload) {
                    let _ = reply_tx.send(s);
                }
            };

            let method = msg["method"].as_str().unwrap_or("");
            match method {
                "workspace" if !owner.remote => {
                    send_reply(Some(json!({ "workspace_root": workspace_root })), None);
                }
                "session" => {
                    let Some(op) = msg["operation"].as_str() else {
                        send_reply(None, Some("请求格式错误。".into()));
                        return;
                    };
                    if !SESSION_METHODS.contains(&op) {
                        send_reply(None, Some("插件会话方法不可用。".into()));
                        return;
                    }
                    let mut payload = msg["arguments"]
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    payload.insert("method".into(), json!(op));
                    if !owner.scope.is_empty() {
                        payload.insert("package_scope".into(), json!(owner.scope));
                    }
                    match kernel.plugin_session(&owner.id, &Value::Object(payload)) {
                        Ok(val) => send_reply(Some(val), None),
                        Err(e) => send_reply(None, Some(e.to_string())),
                    }
                }
                "service" => {
                    let Some(op) = msg["operation"].as_str() else {
                        send_reply(None, Some("请求格式错误。".into()));
                        return;
                    };
                    if !SERVICE_METHODS.contains(&op) {
                        send_reply(None, Some("插件服务方法不可用。".into()));
                        return;
                    }
                    let args = msg["arguments"].clone();
                    let payload = json!({
                        "method": op,
                        "arguments": if args.is_object() { args } else { json!({}) },
                        "package_scope": owner.scope,
                    });
                    match kernel.plugin_service(&owner.id, &payload) {
                        Ok(val) => send_reply(Some(val), None),
                        Err(e) => send_reply(None, Some(e.to_string())),
                    }
                }
                "tool" => {
                    let Some(name) = msg["name"].as_str() else {
                        send_reply(None, Some("该页面只能调用所属插件声明的工具。".into()));
                        return;
                    };
                    if !owner.enabled || !owner.tools.iter().any(|t| t == name) {
                        send_reply(None, Some("该页面只能调用所属插件声明的工具。".into()));
                        return;
                    }
                    let Some(args_obj) = msg["arguments"].as_object() else {
                        send_reply(None, Some("该页面只能调用所属插件声明的工具。".into()));
                        return;
                    };
                    let mut payload = args_obj.clone();
                    if !owner.remote && !payload.contains_key("workspace_root") {
                        payload.insert("workspace_root".into(), json!(workspace_root));
                    }
                    match kernel.call_skill_tool(&owner.id, name, &Value::Object(payload)) {
                        Ok(val) => send_reply(Some(val), None),
                        Err(e) => send_reply(None, Some(e.to_string())),
                    }
                }
                _ => {
                    send_reply(None, Some("不支持的插件宿主请求类型。".into()));
                }
            }
        }
        _ => {}
    }
}

fn build_ssh_terminal_init_script(server_id: &str, title: &str, dark: bool) -> String {
    let sid_json = serde_json::to_string(server_id).unwrap_or_else(|_| "\"\"".into());
    let title_json = serde_json::to_string(title).unwrap_or_else(|_| "\"SSH Terminal\"".into());
    let theme_json = if dark { "\"dark\"" } else { "\"light\"" };
    format!(
        r#"(function() {{
  if (window !== window.top) return;
  if (location.pathname !== '/agent/info' || !location.search.includes('__gpui_ssh_term=1')) return;
  if (window.__quickagentSshTermReady) return;
  window.__quickagentSshTermReady = true;

  var serverId = {sid_json};
  var serverTitle = {title_json};
  var currentTheme = {theme_json};
  var socket = null;
  var ready = false;
  var decoder = new TextDecoder('utf-8');
  var encoder = new TextEncoder();

  function applyTheme(t) {{
    currentTheme = t === 'dark' ? 'dark' : 'light';
    var dark = currentTheme === 'dark';
    document.documentElement.style.background = dark ? '#0d1117' : '#f8fafc';
    if (document.body) {{
      document.body.style.background = dark ? '#0d1117' : '#f8fafc';
      document.body.style.color = dark ? '#e6edf3' : '#1f2328';
    }}
    var bar = document.getElementById('qa-ssh-bar');
    if (bar) {{
      bar.style.background = dark ? '#161b22' : '#eef2f6';
      bar.style.borderColor = dark ? '#30363d' : '#d0d7de';
      bar.style.color = dark ? '#c9d1d9' : '#24292f';
    }}
  }}

  window.__quickagentSendToFrame = function(msg) {{
    if (msg && msg.type === 'quickagent:theme') applyTheme(msg.theme);
  }};
  window.__quickagentReloadFrame = function() {{
    connect();
  }};

  var ANSI_COLORS = [
    '#1f2328','#cf222e','#1a7f37','#9a6700','#0969da','#8250df','#1b7c83','#57606a',
    '#6e7781','#ff7b72','#3fb950','#d29922','#58a6ff','#bc8cff','#39c5cf','#f0f6fc'
  ];

  var fg = null, bold = false, dim = false, underline = false;
  var ansiBuf = '';

  function appendStyled(outEl, text) {{
    if (!text) return;
    var span = document.createElement('span');
    if (fg) span.style.color = fg;
    if (bold) span.style.fontWeight = '600';
    if (dim) span.style.opacity = '0.7';
    if (underline) span.style.textDecoration = 'underline';
    span.textContent = text;
    outEl.appendChild(span);
  }}

  function writeTerminalText(raw) {{
    var outEl = document.getElementById('qa-ssh-out');
    if (!outEl) return;
    var text = ansiBuf + raw;
    ansiBuf = '';
    var i = 0, plain = '';
    while (i < text.length) {{
      var ch = text.charCodeAt(i);
      if (ch === 27) {{
        if (plain) {{ appendStyled(outEl, plain); plain = ''; }}
        if (i + 1 >= text.length) {{ ansiBuf = text.slice(i); break; }}
        var next = text[i + 1];
        if (next === '[') {{
          var j = i + 2;
          while (j < text.length && !((text.charCodeAt(j) >= 64 && text.charCodeAt(j) <= 126))) j++;
          if (j >= text.length) {{ ansiBuf = text.slice(i); break; }}
          var code = text[j];
          var params = text.slice(i + 2, j).split(';').map(function(n) {{ return parseInt(n || '0', 10); }});
          if (code === 'm') {{
            for (var k = 0; k < params.length; k++) {{
              var p = params[k];
              if (p === 0) {{ fg = null; bold = false; dim = false; underline = false; }}
              else if (p === 1) bold = true;
              else if (p === 2) dim = true;
              else if (p === 4) underline = true;
              else if (p === 22) {{ bold = false; dim = false; }}
              else if (p === 24) underline = false;
              else if (p >= 30 && p <= 37) fg = ANSI_COLORS[p - 30];
              else if (p >= 90 && p <= 97) fg = ANSI_COLORS[p - 90 + 8];
              else if (p === 39) fg = null;
            }}
          }} else if (code === 'J' && (params[0] === 2 || params[0] === 3)) {{
            outEl.textContent = '';
          }}
          i = j + 1;
          continue;
        }} else if (next === ']') {{
          var bel = text.indexOf('\x07', i + 2);
          var st = text.indexOf('\x1b\\', i + 2);
          var endOsc = bel >= 0 ? bel + 1 : (st >= 0 ? st + 2 : -1);
          if (endOsc < 0) {{ ansiBuf = text.slice(i); break; }}
          i = endOsc;
          continue;
        }}
        i += 2;
        continue;
      }} else if (ch === 8) {{
        if (plain) {{ plain = plain.slice(0, -1); }}
        else if (outEl.lastChild && outEl.lastChild.textContent) {{
          outEl.lastChild.textContent = outEl.lastChild.textContent.slice(0, -1);
        }}
        i++;
        continue;
      }} else if (ch === 13) {{
        if (i + 1 < text.length && text.charCodeAt(i + 1) === 10) {{
          plain += '\n';
          i += 2;
          continue;
        }}
        i++;
        continue;
      }}
      plain += text[i++];
    }}
    if (plain) appendStyled(outEl, plain);
    while (outEl.childNodes.length > 4000) outEl.removeChild(outEl.firstChild);
    var sc = document.getElementById('qa-ssh-scroll');
    if (sc) sc.scrollTop = sc.scrollHeight;
  }}

  function setStatus(txt, color) {{
    var el = document.getElementById('qa-ssh-status');
    if (el) {{ el.textContent = txt; el.style.color = color || '#3fb950'; }}
  }}

  function sendBytes(str) {{
    if (!ready || !socket || socket.readyState !== WebSocket.OPEN) return;
    socket.send(encoder.encode(str));
  }}

  function sendResize() {{
    if (!ready || !socket || socket.readyState !== WebSocket.OPEN) return;
    var sc = document.getElementById('qa-ssh-scroll');
    if (!sc) return;
    var cols = Math.max(40, Math.floor((sc.clientWidth - 24) / 7.8));
    var rows = Math.max(12, Math.floor((sc.clientHeight - 24) / 18));
    socket.send(JSON.stringify({{ type: 'resize', cols: cols, rows: rows }}));
  }}

  function connect() {{
    ready = false;
    if (socket) {{ try {{ socket.close(); }} catch (_) {{}} socket = null; }}
    setStatus('连接中…', '#d29922');
    fetch('/agent/ssh/servers/' + encodeURIComponent(serverId) + '/terminal-ticket', {{
      method: 'POST',
      headers: {{ 'Content-Type': 'application/json' }},
      body: JSON.stringify({{ approved: true }})
    }})
      .then(function(r) {{ if (!r.ok) throw new Error('HTTP ' + r.status); return r.json(); }})
      .then(function(data) {{
        var proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
        var wsUrl = proto + '//' + location.host + '/agent/ssh/servers/' + encodeURIComponent(serverId) + '/terminal?ticket=' + encodeURIComponent(data.ticket);
        socket = new WebSocket(wsUrl);
        socket.binaryType = 'arraybuffer';
        socket.onmessage = function(ev) {{
          if (ev.data instanceof ArrayBuffer) {{
            writeTerminalText(decoder.decode(new Uint8Array(ev.data), {{ stream: true }}));
            return;
          }}
          try {{
            var ctrl = JSON.parse(String(ev.data));
            if (ctrl.type === 'ready') {{
              ready = true;
              setStatus('已连接 (PTY)', '#3fb950');
              sendResize();
            }} else if (ctrl.type === 'error') {{
              setStatus('连接失败', '#f85149');
              writeTerminalText('\n[错误] ' + JSON.stringify(ctrl.detail || ctrl) + '\n');
            }} else if (ctrl.type === 'exit') {{
              setStatus('已退出 (' + ctrl.code + ')', '#8b949e');
              writeTerminalText('\n[会话已退出，状态码 ' + ctrl.code + ']\n');
            }}
          }} catch (_) {{}}
        }};
        socket.onclose = function() {{ ready = false; setStatus('已断开', '#8b949e'); }};
        socket.onerror = function() {{ ready = false; setStatus('连接失败', '#f85149'); }};
      }})
      .catch(function(err) {{
        setStatus('获取票据失败', '#f85149');
        writeTerminalText('\n[无法启动 SSH 终端] ' + String(err) + '\n');
      }});
  }}

  function mount() {{
    document.documentElement.innerHTML =
      '<head><meta charset="utf-8"><style>' +
      'html,body{{margin:0;padding:0;width:100%;height:100%;overflow:hidden;font-family:ui-monospace,Cascadia Code,Consolas,monospace;}}' +
      '#qa-ssh-root{{display:flex;flex-direction:column;width:100%;height:100%;}}' +
      '#qa-ssh-bar{{display:flex;align-items:center;justify-content:space-between;padding:6px 12px;border-bottom:1px solid #30363d;font-size:12px;user-select:none;}}' +
      '#qa-ssh-scroll{{flex:1;overflow:auto;padding:12px;cursor:text;outline:none;}}' +
      '#qa-ssh-out{{margin:0;white-space:pre-wrap;word-break:break-all;font-size:13px;line-height:1.38;}}' +
      'button{{cursor:pointer;border:1px solid rgba(128,128,128,.35);background:transparent;color:inherit;border-radius:5px;padding:2px 8px;font-size:11px;}}' +
      '</style></head>' +
      '<body><div id="qa-ssh-root">' +
      '<div id="qa-ssh-bar"><div><b>' + serverTitle + '</b> · <span id="qa-ssh-status">初始化…</span></div>' +
      '<div style="display:flex;gap:6px;"><button id="qa-ssh-clear">清屏</button><button id="qa-ssh-reconn">重连</button></div></div>' +
      '<div id="qa-ssh-scroll" tabindex="0"><pre id="qa-ssh-out"></pre></div>' +
      '</div></body>';
    applyTheme(currentTheme);
    var sc = document.getElementById('qa-ssh-scroll');
    document.getElementById('qa-ssh-clear').onclick = function() {{
      document.getElementById('qa-ssh-out').textContent = '';
      sc.focus();
    }};
    document.getElementById('qa-ssh-reconn').onclick = function() {{ connect(); sc.focus(); }};
    sc.addEventListener('keydown', function(e) {{
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'c') {{
        var sel = window.getSelection().toString();
        if (sel) navigator.clipboard.writeText(sel);
        e.preventDefault(); return;
      }}
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'v') {{
        navigator.clipboard.readText().then(function(t) {{ if (t) sendBytes(t); }});
        e.preventDefault(); return;
      }}
      if (e.ctrlKey && e.key.length === 1) {{
        var c = e.key.toUpperCase().charCodeAt(0) - 64;
        if (c >= 1 && c <= 26) {{ sendBytes(String.fromCharCode(c)); e.preventDefault(); return; }}
      }}
      var map = {{ Enter:'\r', Backspace:'\x7f', Tab:'\t', Escape:'\x1b', ArrowUp:'\x1b[A', ArrowDown:'\x1b[B', ArrowRight:'\x1b[C', ArrowLeft:'\x1b[D', Home:'\x1b[H', End:'\x1b[F', Delete:'\x1b[3~' }};
      if (map[e.key]) {{ sendBytes(map[e.key]); e.preventDefault(); return; }}
      if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {{
        sendBytes(e.key);
        e.preventDefault();
      }}
    }});
    sc.addEventListener('paste', function(e) {{
      var t = (e.clipboardData || window.clipboardData).getData('text');
      if (t) {{ sendBytes(t); e.preventDefault(); }}
    }});
    window.addEventListener('resize', sendResize);
    sc.focus();
    connect();
  }}

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount);
  else mount();
}})();"#
    )
}

fn build_ssh_ai_stream_init_script(server_id: &str, task_id: &str, title: &str, dark: bool) -> String {
    let sid_json = serde_json::to_string(server_id).unwrap_or_else(|_| "\"\"".into());
    let tid_json = serde_json::to_string(task_id).unwrap_or_else(|_| "\"\"".into());
    let title_json = serde_json::to_string(title).unwrap_or_else(|_| "\"AI Stream\"".into());
    let theme_json = if dark { "\"dark\"" } else { "\"light\"" };
    format!(
        r#"(function() {{
  if (window !== window.top) return;
  if (location.pathname !== '/agent/info' || !location.search.includes('__gpui_ssh_ai=1')) return;
  if (window.__quickagentSshAiReady) return;
  window.__quickagentSshAiReady = true;

  var serverId = {sid_json};
  var taskId = {tid_json};
  var title = {title_json};
  var currentTheme = {theme_json};
  var socket = null;
  var decoder = new TextDecoder('utf-8');

  function applyTheme(t) {{
    currentTheme = t === 'dark' ? 'dark' : 'light';
    var dark = currentTheme === 'dark';
    document.documentElement.style.background = dark ? '#0d1117' : '#f8fafc';
    if (document.body) {{
      document.body.style.background = dark ? '#0d1117' : '#f8fafc';
      document.body.style.color = dark ? '#e6edf3' : '#1f2328';
    }}
    var bar = document.getElementById('qa-ai-bar');
    if (bar) {{
      bar.style.background = dark ? '#161b22' : '#eef2f6';
      bar.style.borderColor = dark ? '#30363d' : '#d0d7de';
      bar.style.color = dark ? '#c9d1d9' : '#24292f';
    }}
  }}

  window.__quickagentSendToFrame = function(msg) {{
    if (msg && msg.type === 'quickagent:theme') applyTheme(msg.theme);
  }};
  window.__quickagentReloadFrame = function() {{ connect(); }};

  function setStatus(txt, color) {{
    var el = document.getElementById('qa-ai-status');
    if (el) {{ el.textContent = txt; el.style.color = color || '#3fb950'; }}
  }}

  function appendLine(text, color) {{
    var out = document.getElementById('qa-ai-out');
    if (!out) return;
    var span = document.createElement('span');
    if (color) span.style.color = color;
    span.textContent = text;
    out.appendChild(span);
    var sc = document.getElementById('qa-ai-scroll');
    if (sc) sc.scrollTop = sc.scrollHeight;
  }}

  function connect() {{
    if (socket) {{ try {{ socket.close(); }} catch (_) {{}} socket = null; }}
    setStatus('连接 AI 实况流…', '#d29922');
    var body = taskId ? {{ task_id: taskId }} : {{}};
    fetch('/agent/ssh/servers/' + encodeURIComponent(serverId) + '/ai-stream-ticket', {{
      method: 'POST',
      headers: {{ 'Content-Type': 'application/json' }},
      body: JSON.stringify(body)
    }})
      .then(function(r) {{ if (!r.ok) throw new Error('HTTP ' + r.status); return r.json(); }})
      .then(function(data) {{
        var proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
        var wsUrl = proto + '//' + location.host + '/agent/ssh/servers/' + encodeURIComponent(serverId) + '/ai-stream?ticket=' + encodeURIComponent(data.ticket);
        socket = new WebSocket(wsUrl);
        socket.binaryType = 'arraybuffer';
        socket.onopen = function() {{ setStatus('实时监听中', '#3fb950'); }};
        socket.onmessage = function(ev) {{
          if (ev.data instanceof ArrayBuffer) {{
            var clean = decoder.decode(new Uint8Array(ev.data), {{ stream: true }}).replace(/\x1b\[[0-9;]*[A-Za-z]/g, '');
            appendLine(clean);
            return;
          }}
          try {{
            var ctrl = JSON.parse(String(ev.data));
            if (ctrl.type === 'ready') setStatus('实时监听中', '#3fb950');
            else if (ctrl.type === 'command_start') appendLine('\n$ [' + (ctrl.cwd || '~') + '] ' + (ctrl.command || '') + '\n', '#3fb950');
            else if (ctrl.type === 'command_exit') appendLine('\n[退出码 ' + ctrl.code + ']\n', ctrl.code === 0 ? '#3fb950' : '#f85149');
            else if (ctrl.type === 'error') {{ setStatus('连接失败', '#f85149'); appendLine('\n[错误] ' + JSON.stringify(ctrl) + '\n', '#f85149'); }}
          }} catch (_) {{ appendLine(String(ev.data)); }}
        }};
        socket.onclose = function() {{ setStatus('已断开', '#8b949e'); }};
        socket.onerror = function() {{ setStatus('流错误', '#f85149'); }};
      }})
      .catch(function(err) {{
        setStatus('等待 AI 远程任务', '#8b949e');
        appendLine('当前会话暂无活跃的 SSH AI 执行流：' + String(err) + '\n', '#8b949e');
      }});
  }}

  function mount() {{
    document.documentElement.innerHTML =
      '<head><meta charset="utf-8"><style>' +
      'html,body{{margin:0;padding:0;width:100%;height:100%;overflow:hidden;font-family:ui-monospace,Cascadia Code,Consolas,monospace;}}' +
      '#qa-ai-root{{display:flex;flex-direction:column;width:100%;height:100%;}}' +
      '#qa-ai-bar{{display:flex;align-items:center;justify-content:space-between;padding:6px 12px;border-bottom:1px solid #30363d;font-size:12px;}}' +
      '#qa-ai-scroll{{flex:1;overflow:auto;padding:12px;}}' +
      '#qa-ai-out{{margin:0;white-space:pre-wrap;word-break:break-all;font-size:12.5px;line-height:1.45;}}' +
      'button{{cursor:pointer;border:1px solid rgba(128,128,128,.35);background:transparent;color:inherit;border-radius:5px;padding:2px 8px;font-size:11px;}}' +
      '</style></head>' +
      '<body><div id="qa-ai-root">' +
      '<div id="qa-ai-bar"><div><b>AI 远程执行实况 · ' + title + '</b> · <span id="qa-ai-status">初始化…</span></div>' +
      '<div style="display:flex;gap:6px;"><button id="qa-ai-clear">清空</button><button id="qa-ai-reconn">重连</button></div></div>' +
      '<div id="qa-ai-scroll"><pre id="qa-ai-out"></pre></div>' +
      '</div></body>';
    applyTheme(currentTheme);
    document.getElementById('qa-ai-clear').onclick = function() {{ document.getElementById('qa-ai-out').textContent = ''; }};
    document.getElementById('qa-ai-reconn').onclick = function() {{ connect(); }};
    connect();
  }}

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount);
  else mount();
}})();"#
    )
}
