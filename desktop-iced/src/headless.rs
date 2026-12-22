//! Headless offscreen renderer & Playwright-like interactive runner for `quickagent-iced`.
//!
//! Uses `iced::advanced::renderer::Headless` (`iced_wgpu` GPU offscreen with automatic
//! `iced_tiny_skia` CPU fallback) + `iced_runtime::user_interface::UserInterface` to render
//! and interact with `QuickAgentApp` without creating any OS window or stealing desktop focus.
//!
//! Supported CLI modes:
//! - `quickagent-iced --headless [options]` — one-shot screenshot / tree dump / JSON action script
//! - `quickagent-iced --headless-repl [options]` — persistent stdin/stdout JSONL interactive session

use crate::QuickAgentApp;
use crate::kernel::KernelClient;
use crate::state::{ActiveDock, Message, ModalKind, ShortcutKey};
use crate::theme::PaperTone;
use crate::views::ui_font;
use anyhow::{Context, Result, anyhow, bail};
use iced::advanced::renderer::Headless as _;
use iced::advanced::widget::operation::{Focusable, Operation, Scrollable, TextInput};
use iced::keyboard::{self, Key, Location, Modifiers, key::Named};
use iced::mouse;
use iced::{Event, Pixels, Point, Rectangle, Size, Task, Vector};
use iced_runtime::Action;
use iced_runtime::futures::futures::StreamExt as _;
use iced_runtime::user_interface::{self, UserInterface};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const BUILTIN_PRESETS: &[&str] = &[
    "hero",
    "composer_multiline",
    "search",
    "chat_mode",
    "row_menu",
    "dark",
    "plan_open",
    "plan_chat",
    "flow",
    "flow_blueprint",
    "flow_many_turns",
    "perm_menu",
    "model_menu",
    "risk_confirm",
    "scroll_away",
    "right_changes",
    "right_preview",
    "tool_json_and_table",
    "shared_chat_main",
    "shared_chat_side",
    "chat_process_tool",
    "chat_process_reasoning",
    "chat_visual_reasoning",
    "chat_user_question",
    "chat_markdown_image",
    "right_markdown_image",
    "chat_history_prepend",
    "chat_disclosure_anchor",
    "user_attachment_message",
    "copied_file_reference",
    "queued_messages",
    "right_preview_tabs",
    "right_preview_image",
    "right_preview_editor",
    "right_large_diff",
    "settings_general",
    "settings_models",
    "settings_edit_provider",
    "settings_model_directory",
    "shell_setup",
    "settings_special",
    "history_modal",
    "history_dates",
    "image_lightbox",
    "workspace_modal",
    "observer",
    "observer_edge_tab",
    "code_chat_office",
    "blueprint",
    "blueprint_inspector",
    "blueprint_agent",
    "skill_workbench",
    "skill_workbench_diff",
    "git",
    "git_code_chat",
    "git_code_chat_sessions",
    "git_branches",
    "ssh",
    "ssh_terminal",
    "ssh_ai_terminal",
    "ssh_server_modal",
    "office",
    "db_studio",
    "db_studio_context",
    "interrupted",
    "office_g12",
    "warm_cotton",
    "plugins",
    "daily_report",
    "daily_report_picker",
    "daily_report_guide",
    "collapsed",
];

pub fn should_intercept(args: &[String]) -> bool {
    args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--headless" | "--headless-repl" | "--headless-help" | "--list-presets"
        )
    })
}

#[derive(Debug, Default)]
struct CliConfig {
    repl: bool,
    help: bool,
    list_presets: bool,
    size: Option<Size>,
    scale: f32,
    backend: Option<String>,
    kernel_url: Option<String>,
    live_kernel: bool,
    cached_sidebar: bool,
    state: Option<String>,
    dock: Option<String>,
    theme: Option<String>,
    out: Option<String>,
    crop: Option<[f32; 4]>,
    zoom: u32,
    dump_tree: bool,
    tree_filter: Option<String>,
    script_path: Option<String>,
    settle_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HeadlessAction {
    State {
        name: String,
    },
    Dock {
        name: String,
    },
    Theme {
        name: String,
    },
    Modal {
        name: Option<String>,
    },
    Resize {
        width: f32,
        height: f32,
    },
    Scale {
        factor: f32,
    },
    Move {
        x: f32,
        y: f32,
    },
    Click {
        x: f32,
        y: f32,
        #[serde(default)]
        button: Option<String>,
    },
    Drag {
        from_x: f32,
        from_y: f32,
        to_x: f32,
        to_y: f32,
    },
    ClickText {
        text: String,
        #[serde(default)]
        index: usize,
        #[serde(default)]
        exact: bool,
    },
    Scroll {
        x: f32,
        y: f32,
        #[serde(default)]
        dx: f32,
        dy: f32,
    },
    Type {
        text: String,
    },
    Key {
        key: String,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        alt: bool,
        #[serde(default)]
        logo: bool,
    },
    Wait {
        ms: u64,
    },
    DumpTree {
        #[serde(default)]
        filter: Option<String>,
        #[serde(default)]
        kind: Option<String>,
    },
    FindText {
        text: String,
        #[serde(default)]
        exact: bool,
    },
    Screenshot {
        out: String,
        #[serde(default)]
        crop: Option<[f32; 4]>,
        #[serde(default)]
        zoom: Option<u32>,
    },
    Info {},
    Quit {},
}

#[derive(Debug, Clone, Serialize)]
pub struct TreeNode {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub cx: f32,
    pub cy: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_y: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_height: Option<f32>,
}

struct TreeCollector {
    nodes: Vec<TreeNode>,
}

impl TreeCollector {
    fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    fn push_node(
        &mut self,
        kind: &'static str,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        text: Option<String>,
    ) {
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let round1 = |v: f32| (v * 10.0).round() / 10.0;
        self.nodes.push(TreeNode {
            kind,
            id: id.map(|v| format!("{v:?}")),
            text,
            x: round1(bounds.x),
            y: round1(bounds.y),
            width: round1(bounds.width),
            height: round1(bounds.height),
            cx: round1(bounds.x + bounds.width * 0.5),
            cy: round1(bounds.y + bounds.height * 0.5),
            scroll_y: None,
            content_height: None,
        });
    }
}

impl Operation<()> for TreeCollector {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&iced::widget::Id>, bounds: Rectangle) {
        if id.is_some() {
            self.push_node("container", id, bounds, None);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        let before = self.nodes.len();
        self.push_node("scrollable", id, bounds, None);
        if let Some(node) = self.nodes.get_mut(before) {
            node.scroll_y = Some(translation.y);
            node.content_height = Some(content_bounds.height);
        }
    }

    fn focusable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        _state: &mut dyn Focusable,
    ) {
        self.push_node("focusable", id, bounds, None);
    }

    fn text_input(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        _state: &mut dyn TextInput,
    ) {
        self.push_node("text_input", id, bounds, None);
    }

    fn text(&mut self, id: Option<&iced::widget::Id>, bounds: Rectangle, text: &str) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            self.push_node("text", id, bounds, Some(trimmed.to_owned()));
        }
    }
}

pub fn run_cli(args: &[String]) -> Result<()> {
    let cfg = parse_cli_args(args)?;
    if cfg.help {
        print_help();
        return Ok(());
    }
    if cfg.list_presets {
        println!("{}", serde_json::to_string_pretty(&BUILTIN_PRESETS)?);
        return Ok(());
    }

    let rt = quickagent_bridge::memory_trim::runtime_builder()
        .build()
        .context("create tokio runtime for headless iced")?;

    rt.block_on(async move {
        let size = cfg.size.unwrap_or(Size::new(1420.0, 880.0));
        let scale = cfg.scale.clamp(1.0, 3.0);
        let mut session = HeadlessSession::new(
            size,
            scale,
            cfg.backend.as_deref(),
            None,
            cfg.settle_ms,
        )
        .await?;

        let remote = cfg.kernel_url.or_else(|| cfg.live_kernel.then(crate::kernel_url_override).flatten());
        if cfg.live_kernel || cfg.cached_sidebar || remote.is_some() {
            let start = Instant::now();
            session.startup_started = Some(start);
            if remote.is_none() {
                session.app.restore_sidebar_cache();
            }
            session.startup = json!({
                "cached_projects": session.app.state.projects.len(),
                "cached_tasks": session.app.state.tasks.len(),
                "cache_ms": start.elapsed().as_secs_f64() * 1000.0,
            });
            if cfg.live_kernel || remote.is_some() {
                session.pump_task(QuickAgentApp::connect_kernel(remote), Duration::from_millis(cfg.settle_ms.max(3000))).await;
                if let Some(error) = &session.app.state.connect_error { bail!("kernel startup failed: {error}"); }
                anyhow::ensure!(session.startup["sidebar_ms"].is_number(), "live sidebar did not load within the headless startup budget");
            }
        }

        if let Some(ref state_name) = cfg.state {
            session
                .exec_action(HeadlessAction::State {
                    name: state_name.clone(),
                })
                .await?;
        }
        if let Some(ref dock_name) = cfg.dock {
            session
                .exec_action(HeadlessAction::Dock {
                    name: dock_name.clone(),
                })
                .await?;
        }
        if let Some(ref theme_name) = cfg.theme {
            session
                .exec_action(HeadlessAction::Theme {
                    name: theme_name.clone(),
                })
                .await?;
        }

        if let Some(ref script_path) = cfg.script_path {
            let raw = std::fs::read_to_string(script_path)
                .with_context(|| format!("read headless action script: {script_path}"))?;
            let actions = parse_action_script(&raw)?;
            let mut results = Vec::with_capacity(actions.len());
            for action in actions {
                if matches!(action, HeadlessAction::Quit {}) {
                    break;
                }
                let res = session.exec_action(action).await?;
                results.push(res);
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "ok": true,
                    "backend": session.backend_name(),
                    "size": [session.size.width, session.size.height],
                    "scale": session.scale,
                    "startup": session.startup,
                    "results": results,
                }))?
            );
            return Ok(());
        }

        if cfg.repl {
            run_repl(&mut session).await?;
            return Ok(());
        }

        let mut summary = json!({
            "ok": true,
            "backend": session.backend_name(),
            "size": [session.size.width, session.size.height],
            "scale": session.scale,
            "startup": session.startup,
        });

        if let Some(ref out) = cfg.out {
            let shot_res = session
                .exec_action(HeadlessAction::Screenshot {
                    out: out.clone(),
                    crop: cfg.crop,
                    zoom: (cfg.zoom > 1).then_some(cfg.zoom),
                })
                .await?;
            summary["screenshot"] = shot_res;
        }
        if cfg.dump_tree {
            let tree_res = session
                .exec_action(HeadlessAction::DumpTree {
                    filter: cfg.tree_filter.clone(),
                    kind: None,
                })
                .await?;
            summary["tree"] = tree_res;
        }
        if cfg.out.is_none() && !cfg.dump_tree {
            summary["info"] = session.exec_action(HeadlessAction::Info {}).await?;
        }

        println!("{}", serde_json::to_string_pretty(&summary)?);
        Ok(())
    })
}

async fn run_repl(session: &mut HeadlessSession) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    writeln!(
        stdout,
        "{}",
        json!({
            "ready": true,
            "backend": session.backend_name(),
            "size": [session.size.width, session.size.height],
            "scale": session.scale,
            "startup": session.startup,
        })
    )?;
    stdout.flush()?;
    drop(stdout);

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<HeadlessAction>(trimmed) {
            Ok(HeadlessAction::Quit {}) => {
                println!("{}", json!({ "ok": true, "op": "quit" }));
                break;
            }
            Ok(action) => match session.exec_action(action).await {
                Ok(val) => json!({ "ok": true, "result": val }),
                Err(err) => json!({ "ok": false, "error": format!("{err:#}") }),
            },
            Err(err) => json!({ "ok": false, "error": format!("invalid action JSON: {err}") }),
        };
        let mut out = std::io::stdout().lock();
        writeln!(out, "{response}")?;
        out.flush()?;
    }
    Ok(())
}

struct HeadlessSession {
    app: QuickAgentApp,
    renderer: iced::Renderer,
    ui_cache: Option<user_interface::Cache>,
    size: Size,
    scale: f32,
    cursor: mouse::Cursor,
    settle_ms: u64,
    backend: String,
    startup_started: Option<Instant>,
    startup: Value,
}

impl HeadlessSession {
    async fn new(
        size: Size,
        scale: f32,
        backend: Option<&str>,
        kernel_url: Option<&str>,
        settle_ms: u64,
    ) -> Result<Self> {
        let renderer = iced::Renderer::new(ui_font(), Pixels(16.0), backend)
            .await
            .ok_or_else(|| {
                anyhow!("failed to initialize headless iced renderer (backend={backend:?})")
            })?;
        let backend_name = renderer.name();

        let app = QuickAgentApp::boot_headless(size, scale);
        let mut session = Self {
            app,
            renderer,
            ui_cache: Some(user_interface::Cache::new()),
            size,
            scale,
            cursor: mouse::Cursor::Unavailable,
            settle_ms,
            backend: backend_name,
            startup_started: None,
            startup: Value::Null,
        };

        if let Some(url) = kernel_url {
            let url_owned = url.to_owned();
            let client = tokio::task::spawn_blocking(move || KernelClient::connect_url(&url_owned))
                .await
                .map_err(|e| anyhow!("join kernel connect: {e}"))??;
            let task = session.app.update(Message::KernelConnected(Ok(Arc::new(client))));
            session.pump_task(task, Duration::from_millis(settle_ms.max(1500))).await;
        }

        // Perform an initial layout pass so widgets/scrollables are primed.
        session.sync_ui_events(&[], Duration::from_millis(80)).await;
        Ok(session)
    }

    fn backend_name(&self) -> &str {
        &self.backend
    }

    async fn exec_action(&mut self, action: HeadlessAction) -> Result<Value> {
        match action {
            HeadlessAction::State { name } => {
                let task = self.app.apply_preset(&name);
                // Rebuild widget tree cleanly after preset swap.
                self.ui_cache = Some(user_interface::Cache::new());
                self.pump_task(task, Duration::from_millis(self.settle_ms)).await;
                self.sync_ui_events(&[], Duration::from_millis(40)).await;
                Ok(json!({ "op": "state", "name": name }))
            }
            HeadlessAction::Dock { name } => {
                let dock = parse_dock(&name)?;
                let task = self.app.update(Message::SelectDock(dock));
                self.pump_task(task, Duration::from_millis(self.settle_ms)).await;
                self.sync_ui_events(&[], Duration::from_millis(40)).await;
                Ok(json!({ "op": "dock", "name": name }))
            }
            HeadlessAction::Theme { name } => {
                let tone = parse_tone(&name)?;
                let task = self.app.update(Message::SetTone(tone));
                self.pump_task(task, Duration::from_millis(self.settle_ms)).await;
                Ok(json!({ "op": "theme", "name": name }))
            }
            HeadlessAction::Modal { name } => {
                let task = match name.as_deref().map(str::trim) {
                    None | Some("") | Some("none") | Some("close") => {
                        self.app.update(Message::CloseModal)
                    }
                    Some(m) => {
                        let kind = parse_modal(m)?;
                        self.app.update(Message::OpenModal(kind))
                    }
                };
                self.pump_task(task, Duration::from_millis(self.settle_ms)).await;
                self.sync_ui_events(&[], Duration::from_millis(40)).await;
                Ok(json!({ "op": "modal", "name": name }))
            }
            HeadlessAction::Resize { width, height } => {
                self.size = Size::new(width.max(320.0), height.max(240.0));
                let task = self
                    .app
                    .update(Message::WindowResized(self.size.width, self.size.height));
                self.pump_task(task, Duration::from_millis(80)).await;
                self.sync_ui_events(&[], Duration::from_millis(40)).await;
                Ok(json!({ "op": "resize", "width": self.size.width, "height": self.size.height }))
            }
            HeadlessAction::Scale { factor } => {
                self.scale = factor.clamp(1.0, 3.0);
                let task = self.app.update(Message::WindowRescaled(self.scale));
                self.pump_task(task, Duration::from_millis(80)).await;
                Ok(json!({ "op": "scale", "factor": self.scale }))
            }
            HeadlessAction::Move { x, y } => {
                let pos = Point::new(x, y);
                self.cursor = mouse::Cursor::Available(pos);
                let ev = Event::Mouse(mouse::Event::CursorMoved { position: pos });
                self.sync_ui_events(&[ev], Duration::from_millis(self.settle_ms))
                    .await;
                Ok(json!({ "op": "move", "x": x, "y": y }))
            }
            HeadlessAction::Click { x, y, button } => {
                let btn = match button.as_deref().unwrap_or("left").to_ascii_lowercase().as_str() {
                    "right" => mouse::Button::Right,
                    "middle" => mouse::Button::Middle,
                    _ => mouse::Button::Left,
                };
                self.perform_click(Point::new(x, y), btn).await;
                Ok(json!({ "op": "click", "x": x, "y": y }))
            }
            HeadlessAction::Drag { from_x, from_y, to_x, to_y } => {
                let from = Point::new(from_x, from_y);
                self.cursor = mouse::Cursor::Available(from);
                self.sync_ui_events(&[Event::Mouse(mouse::Event::CursorMoved { position: from })], Duration::ZERO).await;
                self.sync_ui_events(&[Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))], Duration::ZERO).await;
                for i in 1..=6 {
                    let t = i as f32 / 6.0;
                    let position = Point::new(from_x + (to_x - from_x) * t, from_y + (to_y - from_y) * t);
                    self.cursor = mouse::Cursor::Available(position);
                    self.sync_ui_events(&[Event::Mouse(mouse::Event::CursorMoved { position })], Duration::ZERO).await;
                }
                self.sync_ui_events(&[Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))], Duration::ZERO).await;
                Ok(json!({ "op": "drag", "x": to_x, "y": to_y }))
            }
            HeadlessAction::ClickText { text, index, exact } => {
                let matches = self.find_text_nodes(&text, exact);
                let target = matches.get(index).ok_or_else(|| {
                    anyhow!(
                        "click_text({text:?}, index={index}) found {} matching node(s)",
                        matches.len()
                    )
                })?;
                let pt = Point::new(target.cx, target.cy);
                let clicked = target.clone();
                self.perform_click(pt, mouse::Button::Left).await;
                Ok(json!({
                    "op": "click_text",
                    "matched": clicked,
                    "total_matches": matches.len(),
                }))
            }
            HeadlessAction::Scroll { x, y, dx, dy } => {
                let pos = Point::new(x, y);
                self.cursor = mouse::Cursor::Available(pos);
                let events = [
                    Event::Mouse(mouse::Event::CursorMoved { position: pos }),
                    Event::Mouse(mouse::Event::WheelScrolled {
                        delta: mouse::ScrollDelta::Pixels { x: dx, y: dy },
                    }),
                ];
                self.sync_ui_events(&events, Duration::from_millis(self.settle_ms))
                    .await;
                Ok(json!({ "op": "scroll", "x": x, "y": y, "dx": dx, "dy": dy }))
            }
            HeadlessAction::Type { text } => {
                let mut events = Vec::with_capacity(text.chars().count() * 2);
                for ch in text.chars() {
                    let s: iced::advanced::graphics::core::SmolStr = ch.to_string().into();
                    events.push(Event::Keyboard(keyboard::Event::KeyPressed {
                        key: Key::Character(s.clone()),
                        modified_key: Key::Character(s.clone()),
                        physical_key: keyboard::key::Physical::Unidentified(
                            keyboard::key::NativeCode::Unidentified,
                        ),
                        location: Location::Standard,
                        modifiers: Modifiers::empty(),
                        text: Some(s.clone()),
                        repeat: false,
                    }));
                    events.push(Event::Keyboard(keyboard::Event::KeyReleased {
                        key: Key::Character(s.clone()),
                        modified_key: Key::Character(s),
                        physical_key: keyboard::key::Physical::Unidentified(
                            keyboard::key::NativeCode::Unidentified,
                        ),
                        location: Location::Standard,
                        modifiers: Modifiers::empty(),
                    }));
                }
                self.sync_ui_events(&events, Duration::from_millis(self.settle_ms))
                    .await;
                Ok(json!({ "op": "type", "chars": text.chars().count() }))
            }
            HeadlessAction::Key {
                key,
                ctrl,
                shift,
                alt,
                logo,
            } => {
                let mut mods = Modifiers::empty();
                if ctrl {
                    mods |= Modifiers::CTRL;
                }
                if shift {
                    mods |= Modifiers::SHIFT;
                }
                if alt {
                    mods |= Modifiers::ALT;
                }
                if logo {
                    mods |= Modifiers::LOGO;
                }
                let parsed_key = parse_key(&key);
                // Mirror app-level subscription shortcuts when modifiers are set.
                if let Some(shortcut) = match_app_shortcut(&parsed_key, mods) {
                    let task = self.app.update(Message::KeyShortcut(shortcut));
                    self.pump_task(task, Duration::from_millis(self.settle_ms)).await;
                }
                let text = match &parsed_key {
                    Key::Character(c) if !ctrl && !alt && !logo => Some(c.clone()),
                    Key::Named(Named::Space) if !ctrl && !alt && !logo => Some(" ".into()),
                    _ => None,
                };
                let events = [
                    Event::Keyboard(keyboard::Event::ModifiersChanged(mods)),
                    Event::Keyboard(keyboard::Event::KeyPressed {
                        key: parsed_key.clone(),
                        modified_key: parsed_key.clone(),
                        physical_key: keyboard::key::Physical::Unidentified(
                            keyboard::key::NativeCode::Unidentified,
                        ),
                        location: Location::Standard,
                        modifiers: mods,
                        text,
                        repeat: false,
                    }),
                    Event::Keyboard(keyboard::Event::KeyReleased {
                        key: parsed_key.clone(),
                        modified_key: parsed_key,
                        physical_key: keyboard::key::Physical::Unidentified(
                            keyboard::key::NativeCode::Unidentified,
                        ),
                        location: Location::Standard,
                        modifiers: mods,
                    }),
                ];
                self.sync_ui_events(&events, Duration::from_millis(self.settle_ms))
                    .await;
                Ok(json!({ "op": "key", "key": key }))
            }
            HeadlessAction::Wait { ms } => {
                tokio::time::sleep(Duration::from_millis(ms.min(10_000))).await;
                self.sync_ui_events(&[], Duration::from_millis(40)).await;
                Ok(json!({ "op": "wait", "ms": ms }))
            }
            HeadlessAction::DumpTree { filter, kind } => {
                let mut nodes = self.collect_tree();
                if let Some(ref k) = kind {
                    let kl = k.to_ascii_lowercase();
                    nodes.retain(|n| n.kind == kl);
                }
                if let Some(ref f) = filter {
                    let fl = f.to_ascii_lowercase();
                    nodes.retain(|n| {
                        n.text
                            .as_deref()
                            .is_some_and(|t| t.to_ascii_lowercase().contains(&fl))
                            || n.id
                                .as_deref()
                                .is_some_and(|id| id.to_ascii_lowercase().contains(&fl))
                    });
                }
                Ok(json!({
                    "count": nodes.len(),
                    "nodes": nodes,
                }))
            }
            HeadlessAction::FindText { text, exact } => {
                let nodes = self.find_text_nodes(&text, exact);
                Ok(json!({
                    "query": text,
                    "count": nodes.len(),
                    "matches": nodes,
                }))
            }
            HeadlessAction::Screenshot { out, crop, zoom } => {
                let (w, h, bytes) = self.capture_png(&out, crop, zoom.unwrap_or(1))?;
                Ok(json!({
                    "op": "screenshot",
                    "out": out,
                    "pixel_width": w,
                    "pixel_height": h,
                    "bytes": bytes,
                    "scale": self.scale,
                    "backend": self.backend,
                }))
            }
            HeadlessAction::Info {} => Ok(json!({
                "backend": self.backend,
                "size": [self.size.width, self.size.height],
                "scale": self.scale,
                "tone": format!("{:?}", self.app.state.tone),
                "active_dock": format!("{:?}", self.app.state.active_dock),
                "right_open": self.app.state.right_open,
                "active_modal": self.app.state.active_modal.map(|m| format!("{m:?}")),
                "kernel_connected": self.app.state.client.is_some(),
            })),
            HeadlessAction::Quit {} => Ok(json!({ "op": "quit" })),
        }
    }

    async fn perform_click(&mut self, pos: Point, button: mouse::Button) {
        self.cursor = mouse::Cursor::Available(pos);
        // Move first so hover/overlay state settles, then press & release.
        let move_ev = [Event::Mouse(mouse::Event::CursorMoved { position: pos })];
        self.sync_ui_events(&move_ev, Duration::from_millis(20)).await;
        let click_evs = [
            Event::Mouse(mouse::Event::ButtonPressed(button)),
            Event::Mouse(mouse::Event::ButtonReleased(button)),
        ];
        self.sync_ui_events(&click_evs, Duration::from_millis(self.settle_ms))
            .await;
    }

    async fn sync_ui_events(&mut self, events: &[Event], task_budget: Duration) {
        let mut clipboard = iced_runtime::core::clipboard::Null;
        let cache = self
            .ui_cache
            .take()
            .unwrap_or_else(user_interface::Cache::new);
        let mut ui = UserInterface::build(self.app.view(), self.size, cache, &mut self.renderer);
        let mut messages = Vec::new();
        let _ = ui.update(
            events,
            self.cursor,
            &mut self.renderer,
            &mut clipboard,
            &mut messages,
        );
        self.ui_cache = Some(ui.into_cache());

        let mut tasks = Vec::new();
        for msg in messages {
            tasks.push(self.app.update(msg));
        }
        // The headless runner does not install the native window event subscription.
        for event in events {
            if self.app.state.active_dock == ActiveDock::Database
                && let Some(message) = QuickAgentApp::db_window_event(event)
            {
                tasks.push(self.app.update(message));
            }
            if self.app.state.resizing_side.is_some()
                && let Some(message) = QuickAgentApp::panel_drag_event(event)
            {
                tasks.push(self.app.update(message));
            }
        }
        if !tasks.is_empty() {
            self.pump_task(Task::batch(tasks), task_budget).await;
        }
    }

    async fn pump_task(&mut self, initial: Task<Message>, budget: Duration) {
        let mut queue: VecDeque<Task<Message>> = VecDeque::new();
        queue.push_back(initial);
        let deadline = Instant::now() + budget;
        let mut steps = 0usize;

        while let Some(task) = queue.pop_front() {
            if steps >= 64 || Instant::now() >= deadline {
                break;
            }
            let Some(mut stream) = iced_runtime::task::into_stream(task) else {
                continue;
            };
            while steps < 64 {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let next_item = tokio::time::timeout(remaining, stream.next()).await;
                let Ok(Some(action)) = next_item else {
                    break;
                };
                steps += 1;
                match action {
                    Action::Output(msg) => {
                        let sidebar_ready = matches!(&msg, Message::StartupSidebar(Ok(_)));
                        let follow = self.app.update(msg);
                        if sidebar_ready && let Some(start) = self.startup_started.take() {
                            self.startup["sidebar_ms"] = json!(start.elapsed().as_secs_f64() * 1000.0);
                            self.startup["projects"] = json!(self.app.state.projects.len());
                            self.startup["tasks"] = json!(self.app.state.tasks.len());
                        }
                        queue.push_back(follow);
                    }
                    Action::Widget(mut op) => {
                        let cache = self
                            .ui_cache
                            .take()
                            .unwrap_or_else(user_interface::Cache::new);
                        let mut ui = UserInterface::build(
                            self.app.view(),
                            self.size,
                            cache,
                            &mut self.renderer,
                        );
                        ui.operate(&self.renderer, op.as_mut());
                        // Complete query operations (e.g. the measured position of a review note).
                        let _ = op.finish();
                        self.ui_cache = Some(ui.into_cache());
                    }
                    Action::Reload => {
                        self.ui_cache = Some(user_interface::Cache::new());
                    }
                    Action::Exit => return,
                    _ => {}
                }
            }
        }
    }

    fn collect_tree(&mut self) -> Vec<TreeNode> {
        let mut clipboard = iced_runtime::core::clipboard::Null;
        let cache = self
            .ui_cache
            .take()
            .unwrap_or_else(user_interface::Cache::new);
        let mut ui = UserInterface::build(self.app.view(), self.size, cache, &mut self.renderer);
        let mut ignored = Vec::new();
        let _ = ui.update(
            &[],
            self.cursor,
            &mut self.renderer,
            &mut clipboard,
            &mut ignored,
        );
        let mut collector = TreeCollector::new();
        ui.operate(&self.renderer, &mut collector);
        self.ui_cache = Some(ui.into_cache());
        collector.nodes
    }

    fn find_text_nodes(&mut self, query: &str, exact: bool) -> Vec<TreeNode> {
        let all = self.collect_tree();
        let q = query.trim();
        let ql = q.to_ascii_lowercase();
        let mut exact_hits = Vec::new();
        let mut partial_hits = Vec::new();
        for node in all {
            if node.kind != "text" {
                continue;
            }
            let Some(ref t) = node.text else {
                continue;
            };
            if t == q {
                exact_hits.push(node);
            } else if !exact && t.to_ascii_lowercase().contains(&ql) {
                partial_hits.push(node);
            }
        }
        if !exact_hits.is_empty() {
            exact_hits
        } else {
            partial_hits
        }
    }

    fn capture_png(
        &mut self,
        out_path: &str,
        crop_logical: Option<[f32; 4]>,
        zoom: u32,
    ) -> Result<(u32, u32, usize)> {
        let mut clipboard = iced_runtime::core::clipboard::Null;
        let palette = self.app.state.tone.palette();
        let theme = self.app.theme();

        let phys_w = (self.size.width * self.scale).round().max(1.0) as u32;
        let phys_h = (self.size.height * self.scale).round().max(1.0) as u32;

        // Two-pass offscreen draw ensures lazy disk-backed image handles (`Handle::from_path`)
        // finish decoding & uploading into the WGPU image atlas before the final readback.
        for pass in 0..2 {
            let cache = self
                .ui_cache
                .take()
                .unwrap_or_else(user_interface::Cache::new);
            let mut ui =
                UserInterface::build(self.app.view(), self.size, cache, &mut self.renderer);
            let mut ignored = Vec::new();
            let _ = ui.update(
                &[],
                self.cursor,
                &mut self.renderer,
                &mut clipboard,
                &mut ignored,
            );
            ui.draw(
                &mut self.renderer,
                &theme,
                &iced::advanced::renderer::Style {
                    text_color: crate::theme::rgba(palette.ink_1),
                },
                self.cursor,
            );
            self.ui_cache = Some(ui.into_cache());
            if pass == 0 {
                let _ = self.renderer.screenshot(
                    Size::new(phys_w.min(64), phys_h.min(64)),
                    self.scale,
                    palette.bg_paper,
                );
            }
        }

        let raw_rgba = self
            .renderer
            .screenshot(Size::new(phys_w, phys_h), self.scale, palette.bg_paper);

        let (mut w, mut h, mut rgba) = (phys_w, phys_h, raw_rgba);
        if let Some([cx, cy, cw, ch]) = crop_logical {
            let px = (cx * self.scale).round().max(0.0) as u32;
            let py = (cy * self.scale).round().max(0.0) as u32;
            let pw = (cw * self.scale).round().max(1.0) as u32;
            let ph = (ch * self.scale).round().max(1.0) as u32;
            (w, h, rgba) = crop_rgba(&rgba, w, h, px, py, pw, ph);
        }
        let zoom_clamped = zoom.clamp(1, 8);
        if zoom_clamped > 1 {
            (w, h, rgba) = zoom_rgba_nearest(&rgba, w, h, zoom_clamped);
        }

        let path = Path::new(out_path);
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create parent dirs for {}", path.display()))?;
        }
        let mut encoded = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut encoded, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().context("write PNG header")?;
            writer.write_image_data(&rgba).context("write PNG data")?;
        }
        std::fs::write(path, &encoded)
            .with_context(|| format!("write screenshot PNG to {}", path.display()))?;
        Ok((w, h, encoded.len()))
    }
}

fn crop_rgba(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> (u32, u32, Vec<u8>) {
    if src_w == 0 || src_h == 0 || src.len() < (src_w as usize * src_h as usize * 4) {
        return (1, 1, vec![0, 0, 0, 0]);
    }
    let x0 = x.min(src_w.saturating_sub(1));
    let y0 = y.min(src_h.saturating_sub(1));
    let cw = w.min(src_w - x0).max(1);
    let ch = h.min(src_h - y0).max(1);
    let mut dst = vec![0u8; cw as usize * ch as usize * 4];
    for row in 0..ch as usize {
        let src_start = ((y0 as usize + row) * src_w as usize + x0 as usize) * 4;
        let dst_start = row * cw as usize * 4;
        dst[dst_start..dst_start + cw as usize * 4]
            .copy_from_slice(&src[src_start..src_start + cw as usize * 4]);
    }
    (cw, ch, dst)
}

fn zoom_rgba_nearest(src: &[u8], src_w: u32, src_h: u32, factor: u32) -> (u32, u32, Vec<u8>) {
    let f = factor.max(1) as usize;
    let dst_w = src_w as usize * f;
    let dst_h = src_h as usize * f;
    let mut dst = vec![0u8; dst_w * dst_h * 4];
    for sy in 0..src_h as usize {
        for sx in 0..src_w as usize {
            let s_idx = (sy * src_w as usize + sx) * 4;
            let px = &src[s_idx..s_idx + 4];
            for dy in 0..f {
                let row_off = (sy * f + dy) * dst_w;
                for dx in 0..f {
                    let d_idx = (row_off + sx * f + dx) * 4;
                    dst[d_idx..d_idx + 4].copy_from_slice(px);
                }
            }
        }
    }
    (dst_w as u32, dst_h as u32, dst)
}

fn parse_size(raw: &str) -> Result<Size> {
    let clean = raw.trim().to_ascii_lowercase();
    let (w, h) = clean
        .split_once('x')
        .or_else(|| clean.split_once(','))
        .ok_or_else(|| anyhow!("invalid --size `{raw}`, expected WxH e.g. 1420x880"))?;
    let width: f32 = w.trim().parse().context("parse width")?;
    let height: f32 = h.trim().parse().context("parse height")?;
    Ok(Size::new(width.max(320.0), height.max(240.0)))
}

fn parse_crop(raw: &str) -> Result<[f32; 4]> {
    let parts: Vec<f32> = raw
        .split(',')
        .map(|p| p.trim().parse::<f32>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("invalid --crop `{raw}`, expected x,y,w,h"))?;
    if parts.len() != 4 {
        bail!("invalid --crop `{raw}`, expected 4 numbers: x,y,w,h");
    }
    Ok([parts[0], parts[1], parts[2], parts[3]])
}

fn parse_dock(raw: &str) -> Result<ActiveDock> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "home" | "chat" => Ok(ActiveDock::Home),
        "workbench" | "blueprint" | "flow" => Ok(ActiveDock::Workbench),
        "git" => Ok(ActiveDock::Git),
        "ssh" | "terminal" => Ok(ActiveDock::Ssh),
        "office" | "studio" => Ok(ActiveDock::Office),
        "plugins" | "skills" => Ok(ActiveDock::Plugins),
        "db" | "database" => Ok(ActiveDock::Database),
        "md" | "markdown" => Ok(ActiveDock::Markdown),
        "word" | "docx" => Ok(ActiveDock::Word),
        "excel" | "xlsx" => Ok(ActiveDock::Excel),
        "pdf" => Ok(ActiveDock::Pdf),
        "ppt" | "pptx" => Ok(ActiveDock::Ppt),
        other => bail!("unknown dock `{other}` (expected home|workbench|git|ssh|office|plugins)"),
    }
}

fn parse_tone(raw: &str) -> Result<PaperTone> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "light" | "white" | "pure_white" => Ok(PaperTone::PureWhite),
        "paper" | "warm" | "warm_cotton" => Ok(PaperTone::WarmCotton),
        "dark" | "flat_ink" => Ok(PaperTone::FlatInk),
        other => bail!("unknown theme `{other}` (expected light|paper|dark)"),
    }
}

fn parse_modal(raw: &str) -> Result<ModalKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "settings" => Ok(ModalKind::Settings),
        "history" => Ok(ModalKind::History),
        "add_project" | "workspace" => Ok(ModalKind::Workspace),
        "shell_setup" | "shell" => Ok(ModalKind::ShellSetup),
        other => bail!("unknown modal `{other}` (expected settings|history|workspace|shell_setup)"),
    }
}

fn parse_key(raw: &str) -> Key {
    match raw.trim().to_ascii_lowercase().as_str() {
        "enter" | "return" => Key::Named(Named::Enter),
        "escape" | "esc" => Key::Named(Named::Escape),
        "tab" => Key::Named(Named::Tab),
        "backspace" => Key::Named(Named::Backspace),
        "delete" | "del" => Key::Named(Named::Delete),
        "space" => Key::Named(Named::Space),
        "up" | "arrowup" => Key::Named(Named::ArrowUp),
        "down" | "arrowdown" => Key::Named(Named::ArrowDown),
        "left" | "arrowleft" => Key::Named(Named::ArrowLeft),
        "right" | "arrowright" => Key::Named(Named::ArrowRight),
        "home" => Key::Named(Named::Home),
        "end" => Key::Named(Named::End),
        "pageup" => Key::Named(Named::PageUp),
        "pagedown" => Key::Named(Named::PageDown),
        _ => Key::Character(raw.into()),
    }
}

fn match_app_shortcut(key: &Key, mods: Modifiers) -> Option<ShortcutKey> {
    match key {
        Key::Named(Named::Escape) => Some(ShortcutKey::Escape),
        Key::Character(c) if mods.command() && c.eq_ignore_ascii_case("k") => {
            Some(ShortcutKey::FocusSearch)
        }
        Key::Character(c) if mods.command() && c.eq_ignore_ascii_case("f") => {
            Some(ShortcutKey::OpenHistory)
        }
        _ => None,
    }
}

fn parse_action_script(raw: &str) -> Result<Vec<HeadlessAction>> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<HeadlessAction>>(trimmed).context("parse JSON array script")
    } else if trimmed.starts_with('{') {
        if let Ok(obj) = serde_json::from_str::<Value>(trimmed)
            && let Some(arr) = obj.get("actions")
        {
            return serde_json::from_value::<Vec<HeadlessAction>>(arr.clone())
                .context("parse `actions` array from script object");
        }
        // Fallback: JSONL (one action object per line)
        let mut out = Vec::new();
        for (idx, line) in trimmed.lines().enumerate() {
            let l = line.trim();
            if l.is_empty() || l.starts_with("//") {
                continue;
            }
            let act: HeadlessAction = serde_json::from_str(l)
                .with_context(|| format!("parse JSONL action on line {}", idx + 1))?;
            out.push(act);
        }
        Ok(out)
    } else {
        bail!("headless script must be a JSON array, `{{\"actions\": [...]}}`, or JSONL")
    }
}

fn parse_cli_args(args: &[String]) -> Result<CliConfig> {
    let mut cfg = CliConfig {
        scale: 1.25,
        zoom: 1,
        settle_ms: 220,
        ..CliConfig::default()
    };
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let next_val = |idx: &mut usize, name: &str| -> Result<String> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| anyhow!("missing value for {name}"))
        };
        match flag {
            "--headless" => {}
            "--headless-repl" => cfg.repl = true,
            "--headless-help" | "-h" | "--help" => cfg.help = true,
            "--list-presets" => cfg.list_presets = true,
            "--size" => cfg.size = Some(parse_size(&next_val(&mut i, "--size")?)?),
            "--scale" => {
                let s = next_val(&mut i, "--scale")?;
                cfg.scale = s.parse::<f32>().with_context(|| format!("parse --scale `{s}`"))?;
            }
            "--backend" => cfg.backend = Some(next_val(&mut i, "--backend")?),
            "--kernel-url" => cfg.kernel_url = Some(next_val(&mut i, "--kernel-url")?),
            "--live-kernel" => cfg.live_kernel = true,
            "--cached-sidebar" => cfg.cached_sidebar = true,
            "--state" => cfg.state = Some(next_val(&mut i, "--state")?),
            "--dock" => cfg.dock = Some(next_val(&mut i, "--dock")?),
            "--theme" => cfg.theme = Some(next_val(&mut i, "--theme")?),
            "--out" => cfg.out = Some(next_val(&mut i, "--out")?),
            "--crop" => cfg.crop = Some(parse_crop(&next_val(&mut i, "--crop")?)?),
            "--zoom" => {
                let z = next_val(&mut i, "--zoom")?;
                cfg.zoom = z.parse::<u32>().with_context(|| format!("parse --zoom `{z}`"))?;
            }
            "--dump-tree" => cfg.dump_tree = true,
            "--tree-filter" => cfg.tree_filter = Some(next_val(&mut i, "--tree-filter")?),
            "--script" => cfg.script_path = Some(next_val(&mut i, "--script")?),
            "--settle-ms" => {
                let ms = next_val(&mut i, "--settle-ms")?;
                cfg.settle_ms = ms
                    .parse::<u64>()
                    .with_context(|| format!("parse --settle-ms `{ms}`"))?;
            }
            other => bail!("unknown headless flag `{other}` (run with --headless-help)"),
        }
        i += 1;
    }
    Ok(cfg)
}

fn print_help() {
    println!(
        r#"QuickAgent Iced Headless Renderer (zero-window offscreen UI inspector)

USAGE:
  quickagent-iced --headless [OPTIONS]
  quickagent-iced --headless-repl [OPTIONS]

OPTIONS:
  --state <preset>       Load a built-in UI state preset (see --list-presets)
  --dock <name>          Switch dock: home | workbench | git | ssh | office | plugins
  --theme <name>         Switch theme: light | paper | dark
  --size <WxH>           Logical viewport size (default: 1420x880)
  --scale <f32>          Device scale factor / DPI (default: 1.25)
  --backend <name>       Renderer backend: wgpu | tiny-skia (default: auto)
  --live-kernel      Start the desktop kernel (honors QUICKAGENT_KERNEL_URL)
  --cached-sidebar   Render the local cached sidebar without connecting
  --kernel-url <url>     Connect to an isolated QuickAgent kernel URL (optional)
  --out <path.png>       Save offscreen screenshot PNG
  --crop <x,y,w,h>       Optional logical crop rectangle for --out
  --zoom <N>             Optional nearest-neighbor zoom factor 1..8 (default: 1)
  --dump-tree            Output visible widget/text bounding boxes as JSON
  --tree-filter <text>   Filter --dump-tree output by text/id substring
  --script <file.json>   Execute a JSON array / JSONL script of UI actions
  --settle-ms <ms>       Async task settle budget per action (default: 220)
  --list-presets         List all built-in --state presets as JSON
  --headless-repl        Start persistent stdin/stdout JSONL interactive mode
  --headless-help        Show this help text

REPL / SCRIPT ACTIONS (JSON):
  {{"op":"state","name":"tool_json_and_table"}}
  {{"op":"dock","name":"workbench"}}
  {{"op":"theme","name":"dark"}}
  {{"op":"modal","name":"settings"}}
  {{"op":"resize","width":1280,"height":800}}
  {{"op":"scale","factor":1.5}}
  {{"op":"move","x":120,"y":60}}
  {{"op":"click","x":120,"y":60}}
  {{"op":"click_text","text":"模型设置"}}
  {{"op":"scroll","x":700,"y":400,"dy":-240}}
  {{"op":"type","text":"hello"}}
  {{"op":"key","key":"Escape"}}
  {{"op":"dump_tree","filter":"模型"}}
  {{"op":"find_text","text":"新会话"}}
  {{"op":"screenshot","out":"shot.png","crop":[0,0,400,300],"zoom":2}}
  {{"op":"quit"}}"#
    );
}

#[cfg(test)]
mod tests {
    use super::*;



    #[test]
    fn settings_model_cards_discover_and_save_only_selected_models() {
        use crate::state::{ModelDiscovery, ProviderField};
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let _ui = UI_TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for (expected, response) in [
                ("POST /agent/settings/discover", json!({"models":["gpt-4.1", "not-picked", "gpt-4.1"]})),
                ("PUT /agent/settings/data", json!(null)),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                assert!(header.starts_with(expected));
                let mut length = 0;
                loop {
                    header.clear();
                    assert_ne!(reader.read_line(&mut header).unwrap(), 0);
                    if header == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                let response = if response.is_null() {
                    assert_eq!(body["providers"][0]["models"], json!(["gpt-4o", "gpt-4.1"]));
                    assert_eq!(body["orchestrator_model"], "gpt-4o");
                    body
                } else {
                    assert_eq!(body, json!({
                        "id":"example", "url":"https://changed.example.test/v1", "api_key":"test-key",
                    }));
                    response
                }.to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
            }
        });

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let mut session = HeadlessSession::new(Size::new(1200.0, 950.0), 1.0, Some("tiny-skia"), None, 2000).await.unwrap();
            session.exec_action(HeadlessAction::State { name: "settings_model_directory".into() }).await.unwrap();
            let client = KernelClient::test_client_at(&base_url);
            session.app.state.client = Some(Arc::new(client));

            let _ = session.app.update(Message::SettingsProviderField(0, ProviderField::Url, "https://changed.example.test/v1".into()));
            let _ = session.app.update(Message::SettingsProviderField(0, ProviderField::ApiKey, "test-key".into()));
            let _ = session.app.update(Message::SettingsModelsDiscovered(0, 0, Ok(vec!["stale".into()])));
            assert!(matches!(session.app.state.settings_draft.providers[0].model_discovery, ModelDiscovery::Idle));
            session.exec_action(HeadlessAction::ClickText { text: "从端点拉取".into(), index: 0, exact: true }).await.unwrap();
            assert!(matches!(&session.app.state.settings_draft.providers[0].model_discovery, ModelDiscovery::Ready(ids) if ids == &["gpt-4.1", "not-picked"]));
            session.exec_action(HeadlessAction::ClickText { text: "gpt-4.1".into(), index: 0, exact: true }).await.unwrap();
            assert_eq!(session.app.state.settings_draft.providers[0].models, ["gpt-4o", "gpt-4.1"]);
            session.exec_action(HeadlessAction::ClickText { text: "保存设置".into(), index: 0, exact: true }).await.unwrap();
            assert!(!session.app.state.settings_draft.dirty);
        });
        server.join().unwrap();
    }

    #[test]
    fn git_workbench_resizes_and_opens_diff_only_for_a_file() {
        use crate::kernel::{GitCommitDetail, GitCommitEntry, GitSnapshot};

        let _ui = UI_TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let mut session = HeadlessSession::new(
                Size::new(1440.0, 900.0), 1.0, Some("tiny-skia"), None, 0,
            ).await.unwrap();
            let state = &mut session.app.state;
            state.active_dock = ActiveDock::Git;
            state.git.workspace = state.active_workspace();
            state.git.snapshot = Some(GitSnapshot {
                branch: "main".into(),
                commits: vec![GitCommitEntry {
                    full_hash: "abc123456".into(),
                    hash: "abc1234".into(),
                    subject: "提交标题".into(),
                    message: "提交标题\n\n完整提交说明".into(),
                    on_upstream: true,
                    ..GitCommitEntry::default()
                }],
                ..GitSnapshot::default()
            });
            fn node(session: &mut HeadlessSession, id: &str) -> Option<TreeNode> {
                session.collect_tree().into_iter().find(|n| n.id.as_deref().is_some_and(|actual| actual.contains(id)))
            }
            assert!(node(&mut session, "git-close-diff").is_none());
            let working = node(&mut session, "git-working-changes").unwrap();
            let history = node(&mut session, "git-commit-history").unwrap();
            let grip_y = (working.y + working.height + history.y) / 2.0;
            session.exec_action(HeadlessAction::Drag {
                from_x: working.cx, from_y: grip_y, to_x: working.cx, to_y: grip_y + 60.0,
            }).await.unwrap();
            assert!(node(&mut session, "git-working-changes").unwrap().height > working.height + 40.0);
            assert!(node(&mut session, "git-commit-history").unwrap().height < history.height - 40.0);

            let revision = session.app.state.git.selection_revision;
            let ws = session.app.state.active_workspace();
            let _ = session.app.update(Message::GitCommitDetailLoaded(revision, ws.clone(), Ok(GitCommitDetail {
                hash: "abc123456".into(),
                files: vec![("changed.txt".into(), 1, 0)],
                ..GitCommitDetail::default()
            })));
            assert!(node(&mut session, "git-close-diff").is_none());
            assert!(session.app.state.git.selected_commit.is_some());
            session.exec_action(HeadlessAction::ClickText {
                text: "changed.txt".into(), index: 0, exact: true,
            }).await.unwrap();
            let close = node(&mut session, "git-close-diff").unwrap();
            let revision = session.app.state.git.selection_revision;
            session.exec_action(HeadlessAction::Click { x: close.cx, y: close.cy, button: None }).await.unwrap();
            let _ = session.app.update(Message::GitDiffLoaded(revision, ws, "+stale result".into()));
            assert!(node(&mut session, "git-close-diff").is_none());
            assert!(session.app.state.git.active_diff_text.is_empty());
        });
    }

    #[test]
    fn db_studio_drags_selects_copies_and_previews() {
        let _ui = UI_TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            use crate::state::{DbSelection, DbTabKind};

            let mut session = HeadlessSession::new(
                Size::new(1440.0, 900.0), 1.0, Some("tiny-skia"), None, 0,
            ).await.unwrap();
            session.exec_action(HeadlessAction::State { name: "db_studio".into() }).await.unwrap();
            fn node(session: &mut HeadlessSession, id: &str) -> TreeNode {
                session.collect_tree().into_iter().find(|n| n.id.as_deref()
                    .is_some_and(|actual| actual.contains(id))).unwrap_or_else(|| panic!("missing {id}"))
            }
            async fn click(session: &mut HeadlessSession, text: &str, index: usize) {
                session.exec_action(HeadlessAction::ClickText { text: text.into(), index, exact: true }).await.unwrap();
            }
            async fn drag(session: &mut HeadlessSession, x: f32, y: f32, dx: f32, dy: f32) {
                session.exec_action(HeadlessAction::Drag {
                    from_x: x, from_y: y, to_x: x + dx, to_y: y + dy,
                }).await.unwrap();
            }
            let grip = node(&mut session, "db-col-handle-1");
            let before = session.app.state.db.tab().unwrap().grid.col_widths[1];
            drag(&mut session, grip.cx, grip.cy, 55.0, 0.0).await;
            assert_eq!(session.app.state.db.tab().unwrap().grid.col_widths[1], before + 55.0);
            let grip = node(&mut session, "db-row-handle-0");
            drag(&mut session, grip.cx, grip.cy, 0.0, 18.0).await;
            assert_eq!(session.app.state.db.tab().unwrap().grid.row_height, 50.0);
            click(&mut session, "宽松 48", 0).await;
            assert_eq!(session.app.state.db.tab().unwrap().grid.row_height, 48.0);

            let label = session.find_text_nodes("QuickAgent", true).into_iter().next().unwrap();
            // The ASCII sample has ten glyphs; stop at the fifth glyph boundary.
            drag(&mut session, label.x + 0.5, label.cy, label.width * 0.49, 0.0).await;
            session.exec_action(HeadlessAction::Key {
                key: "c".into(), ctrl: !cfg!(target_os = "macos"), logo: cfg!(target_os = "macos"),
                shift: false, alt: false,
            }).await.unwrap();
            assert_eq!(crate::widgets::recent_internal_clipboard_copy().as_deref(), Some("Quick"));
            assert_eq!(session.app.state.db.tab().unwrap().grid.selection, Some(DbSelection::Cell(1, 2)));

            let header = node(&mut session, "db-col-handle-1");
            let body = node(&mut session, "db-vertical-1");
            session.exec_action(HeadlessAction::Scroll {
                x: body.x + 50.0, y: body.y + 50.0, dx: 0.0, dy: -210.0,
            }).await.unwrap();
            assert!(node(&mut session, "db-vertical-1").scroll_y.unwrap() > 0.0);
            assert_eq!(node(&mut session, "db-col-handle-1").y, header.y);

            click(&mut session, "SQL 查询", 0).await;
            assert_eq!(session.app.state.db.tab().unwrap().kind, DbTabKind::Sql);
            assert!(session.app.state.db.tab().unwrap().sql.text().contains("ORDER BY config_id"));
            click(&mut session, "sys_config · 结构", 0).await;
            assert_eq!(session.app.state.db.tab().unwrap().kind, DbTabKind::Structure);
            assert!(!session.find_text_nodes("建表 DDL", true).is_empty());
            click(&mut session, "sys_config", 1).await;
            assert_eq!(session.app.state.db.tab().unwrap().kind, DbTabKind::Table);
            click(&mut session, "编辑值", 0).await;
            assert!(session.app.state.db.tab().unwrap().grid.editing.is_some());
            click(&mut session, "设为 NULL", 0).await;
            click(&mut session, "提交更改 (1)", 0).await;
            assert!(!session.find_text_nodes("事务预览", true).is_empty());
            let commit = session.app.state.db.commit.as_ref().unwrap();
            assert!(commit.prod && !commit.confirmed);
            assert_eq!(commit.patches.len(), 1);
            let patch = &commit.patches[0];
            assert_eq!(patch.keys["config_id"], serde_json::json!(2));
            assert_eq!(patch.column, "config_value");
            assert_eq!(patch.previous, serde_json::json!("QuickAgent"));
            assert!(patch.value.is_null());
        });
    }

    #[test]
    fn visual_reasoning_renders_markdown_and_opens_one_thumbnail() {
        let _ui = UI_TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let mut session = HeadlessSession::new(
                Size::new(1440.0, 900.0), 1.0, Some("tiny-skia"), None, 0,
            ).await.unwrap();
            session.exec_action(HeadlessAction::State { name: "chat_visual_reasoning".into() })
                .await.unwrap();
            let nodes = session.collect_tree();
            let find = |label| nodes.iter().find(|node| node.text.as_deref() == Some(label)).unwrap();
            assert!(find("Inspecting UI API content").y < find("Searching response handlers").y);
            assert!(!nodes.iter().any(|node| node.text.as_deref() == Some("加载图片…")));
            let thumbnail = |node: &&TreeNode| node.id.as_deref()
                .is_some_and(|id| id.contains("visual-evidence-thumbnail"));
            let thumbs: Vec<_> = nodes.iter().filter(thumbnail).collect();
            assert_eq!(thumbs.len(), 1);
            assert!(thumbs[0].y > find("分析了图片").y);
            session.exec_action(HeadlessAction::Click {
                x: thumbs[0].cx, y: thumbs[0].cy, button: None,
            }).await.unwrap();
            let lightbox = session.app.state.lightbox.take().expect("thumbnail opens lightbox");
            assert_eq!(lightbox.items[0].title, "preview.png");
            let _ = session.app.update(Message::ToggleProcessExpand(2));
            assert_eq!(session.collect_tree().iter().filter(thumbnail).count(), 1);
        });
    }

    #[test]
    fn settings_modal_blocks_clicks_on_covered_thumbnail() {
        let _ui = UI_TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut session = HeadlessSession::new(
                Size::new(1440.0, 900.0), 1.0, Some("tiny-skia"), None, 80,
            ).await.unwrap();
            session.exec_action(HeadlessAction::State { name: "chat_visual_reasoning".into() })
                .await.unwrap();
            let thumb = session.collect_tree().into_iter().find(|node| {
                node.id.as_deref().is_some_and(|id| id.contains("visual-evidence-thumbnail"))
            }).expect("fixture thumbnail");

            session.exec_action(HeadlessAction::Modal { name: Some("settings".into()) })
                .await.unwrap();
            session.perform_click(Point::new(thumb.cx, thumb.cy), mouse::Button::Left).await;
            assert_eq!(session.app.state.active_modal, Some(ModalKind::Settings));
            assert!(session.app.state.lightbox.is_none(), "click reached the covered thumbnail");

            session.exec_action(HeadlessAction::ClickText {
                text: "模型与提供商".into(), index: 0, exact: true,
            }).await.unwrap();
            assert!(session.app.state.settings_tab == crate::state::SettingsTab::Models);

            session.exec_action(HeadlessAction::Modal { name: None }).await.unwrap();
            session.perform_click(Point::new(thumb.cx, thumb.cy), mouse::Button::Left).await;
            assert_eq!(session.app.state.lightbox.as_ref().unwrap().items[0].title, "preview.png");
        });
    }

    // Headless sessions share the process-wide text selection and clipboard mirror.
    pub(super) static UI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn ssh_ai_terminal_drags_and_copies_colored_output_across_lines() {
        let _ui = UI_TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let mut session = HeadlessSession::new(
                Size::new(1440.0, 900.0), 1.0, Some("tiny-skia"), None, 0,
            ).await.unwrap();
            session.exec_action(HeadlessAction::State { name: "ssh_ai_terminal".into() }).await.unwrap();
            let nodes = session.collect_tree();
            assert!(nodes.iter().any(|n| n.text.as_deref() == Some("➜ prod-gpu-201 /srv/rag-go git:(main) ✗ ❯")));
            let script = nodes.iter().find(|n| {
                n.text.as_deref().is_some_and(|s| s.starts_with("target=notes.txt\nif"))
            }).unwrap();
            session.exec_action(HeadlessAction::Drag {
                from_x: script.x + 18.0,
                from_y: script.y + script.height - 8.0,
                to_x: script.x + 0.5,
                to_y: script.y + 8.0,
            }).await.unwrap();
            session.exec_action(HeadlessAction::Key {
                key: "c".into(), ctrl: !cfg!(target_os = "macos"), logo: cfg!(target_os = "macos"),
                shift: false, alt: false,
            }).await.unwrap();
            assert_eq!(crate::widgets::recent_internal_clipboard_copy().as_deref(), script.text.as_deref(), "{script:?}");
            let output = nodes.iter().find(|n| {
                n.text.as_deref().is_some_and(|s| s.starts_with("M src/main.rs"))
            }).unwrap();
            session.exec_action(HeadlessAction::Drag {
                from_x: output.x + 0.5,
                from_y: output.y + 8.0,
                to_x: output.x + output.width - 0.5,
                to_y: output.y + output.height - 8.0,
            }).await.unwrap();
            session.exec_action(HeadlessAction::Key {
                key: "c".into(), ctrl: !cfg!(target_os = "macos"), logo: cfg!(target_os = "macos"),
                shift: false, alt: false,
            }).await.unwrap();
            assert_eq!(
                crate::widgets::recent_internal_clipboard_copy().as_deref(),
                Some(" M src/main.rs\n\n?? notes.txt\nwarning: sample output"),
            );
            session.exec_action(HeadlessAction::ClickText {
                text: "✦ 彩色提示符已启用".into(), index: 0, exact: true,
            }).await.unwrap();
            assert!(session.collect_tree().iter().any(|n| n.text.as_deref() == Some("prod-gpu-201:/srv/rag-go$")));
        });
    }

    #[test]
    fn parses_cli_flags_and_action_scripts() {
        let args: Vec<String> = vec![
            "--headless",
            "--state",
            "tool_json_and_table",
            "--theme",
            "dark",
            "--size",
            "1280x720",
            "--scale",
            "1.5",
            "--crop",
            "10,20,300,200",
            "--zoom",
            "2",
            "--out",
            "out.png",
            "--dump-tree",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert!(should_intercept(&args));
        let cfg = parse_cli_args(&args).unwrap();
        assert_eq!(cfg.state.as_deref(), Some("tool_json_and_table"));
        assert_eq!(cfg.theme.as_deref(), Some("dark"));
        assert_eq!(cfg.size, Some(Size::new(1280.0, 720.0)));
        assert!((cfg.scale - 1.5).abs() < 0.001);
        assert_eq!(cfg.crop, Some([10.0, 20.0, 300.0, 200.0]));
        assert_eq!(cfg.zoom, 2);
        assert!(cfg.dump_tree);

        let json_arr = r#"[
            {"op":"state","name":"hero"},
            {"op":"click_text","text":"新会话"},
            {"op":"screenshot","out":"hero.png","zoom":2}
        ]"#;
        let parsed = parse_action_script(json_arr).unwrap();
        assert_eq!(parsed.len(), 3);

        let jsonl = "{\"op\":\"dock\",\"name\":\"git\"}\n{\"op\":\"dump_tree\"}\n";
        let parsed_jsonl = parse_action_script(jsonl).unwrap();
        assert_eq!(parsed_jsonl.len(), 2);
    }

    #[test]
    fn crop_and_zoom_rgba_preserve_exact_pixels() {
        // 2x2 image: TL=red, TR=green, BL=blue, BR=white
        let src = vec![
            255, 0, 0, 255, 0, 255, 0, 255, // row 0
            0, 0, 255, 255, 255, 255, 255, 255, // row 1
        ];
        let (cw, ch, cropped) = crop_rgba(&src, 2, 2, 1, 0, 1, 2);
        assert_eq!((cw, ch), (1, 2));
        assert_eq!(&cropped[0..4], &[0, 255, 0, 255]);
        assert_eq!(&cropped[4..8], &[255, 255, 255, 255]);

        let (zw, zh, zoomed) = zoom_rgba_nearest(&cropped, cw, ch, 2);
        assert_eq!((zw, zh), (2, 4));
        // Top-left 2x2 block is green
        assert_eq!(&zoomed[0..4], &[0, 255, 0, 255]);
        assert_eq!(&zoomed[4..8], &[0, 255, 0, 255]);
        // Bottom-right pixel is white
        let last = zoomed.len() - 4;
        assert_eq!(&zoomed[last..], &[255, 255, 255, 255]);
    }

    #[test]
    fn disclosure_preserves_the_reading_offset_and_only_upward_scroll_loads_history() {
        let _ui = UI_TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let mut session = HeadlessSession::new(
                Size::new(1320.0, 800.0), 1.0, Some("tiny-skia"), None, 220,
            ).await.unwrap();
            async fn reset(session: &mut HeadlessSession) {
                session.exec_action(HeadlessAction::State { name: "chat_disclosure_anchor".into() }).await.unwrap();
            }
            fn layout(session: &mut HeadlessSession) -> (TreeNode, TreeNode) {
                let nodes = session.collect_tree();
                let by_id = |id: &str| nodes.iter().find(|node| {
                    node.id.as_deref().is_some_and(|value| value.contains(id))
                }).unwrap().clone();
                (by_id("chat_stream_scroll"), by_id("chat-process-21"))
            }
            async fn wheel(session: &mut HeadlessSession, dy: f32) {
                let (pane, _) = layout(session);
                session.exec_action(HeadlessAction::Scroll { x: pane.x + 90.0, y: pane.y + 240.0, dx: 0.0, dy }).await.unwrap();
            }
            async fn assert_toggle_cycle(session: &mut HeadlessSession) {
                let (pane, header) = layout(session);
                let top = pane.scroll_y.unwrap();
                let anchor_y = header.cy - top;
                let initial_height = pane.content_height.unwrap();
                let history_start = session.app.state.chat_history_start;
                for expanded in [true, false] {
                    session.perform_click(Point::new(header.cx, anchor_y), mouse::Button::Left).await;
                    let (pane, header) = layout(session);
                    assert_eq!(pane.scroll_y, Some(top));
                    assert!((header.cy - top - anchor_y).abs() < 0.5);
                    if expanded {
                        assert!(pane.content_height.unwrap() > initial_height + 1000.0);
                    } else {
                        assert_eq!(pane.content_height, Some(initial_height));
                    }
                    assert_eq!(session.app.state.chat_history_start, history_start);
                }
            }

            reset(&mut session).await;
            assert_eq!(session.app.state.chat_history_start, Some(16));
            assert_toggle_cycle(&mut session).await;
            wheel(&mut session, -200.0).await;
            assert_eq!(session.app.state.chat_history_start, Some(16));
            assert_toggle_cycle(&mut session).await;
            wheel(&mut session, 160.0).await;
            assert!(session.app.state.chat_history_start.unwrap() < 16);

            reset(&mut session).await;
            assert_eq!(layout(&mut session).0.scroll_y, Some(0.0));
            wheel(&mut session, 40.0).await;
            assert!(session.app.state.chat_history_start.unwrap() < 16);
        });
    }

    #[test]
    fn follow_up_is_appended_before_the_network_task_runs() {
        let _ui = UI_TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            use crate::state::{PermissionTarget, TranscriptBlock};
            let mut session = HeadlessSession::new(
                Size::new(1320.0, 800.0), 1.0, Some("tiny-skia"), None, 80,
            ).await.unwrap();
            session.app.state.active_task_id = Some("existing".into());
            session.app.state.hero_mode = false;
            let old = crate::kernel::AgentEventItem { seq: 1, time: 0,
                event_type: "user/message".into(), data: json!({"text":"An earlier message"}) };
            session.app.state.apply_chat_events(vec![old.clone()]);
            // Seed a local client without ever polling the returned send task.
            let client = Arc::new(KernelClient::test_client());
            session.app.state.client = Some(client);
            session.app.state.set_draft("Instant follow-up");
            let _send = session.app.update(Message::SendPrompt);
            assert!(session.app.state.draft.is_empty());
            assert!(session.app.state.sending);
            assert_eq!(session.app.state.events.fingerprint().0, 1);
            fn bubbles(session: &mut HeadlessSession) -> Vec<TreeNode> {
                session.collect_tree().into_iter().filter(|node| {
                    node.kind == "container" && node.id.as_deref().is_some_and(|id| id.contains("chat-user-"))
                }).collect()
            }
            let immediate = bubbles(&mut session);
            assert_eq!(immediate.len(), 2);
            assert!(immediate[0].id.as_deref().unwrap().contains("chat-user-1"));
            assert!(immediate[1].id.as_deref().unwrap().contains("chat-user-pending-"));
            assert!(immediate[1].y > immediate[0].y);
            let request_id = session.app.state.visible_pending(PermissionTarget::Main).next().unwrap().request_id.clone();
            let accepted = crate::kernel::AgentEventItem { seq: 2, time: 0,
                event_type: "user/message".into(), data: json!({"text":"Instant follow-up", "requestId":request_id}) };
            let _poll = session.app.update(Message::TaskPolled {
                task_id: "existing".into(), task: None, events: Some(vec![old, accepted]),
            });
            assert!(session.app.state.visible_pending(PermissionTarget::Main).next().is_none());
            assert!(matches!(session.app.state.transcript_blocks.last(), Some(TranscriptBlock::User { seq: 2, .. })));
            let confirmed = bubbles(&mut session);
            assert_eq!(confirmed.len(), 2);
            assert!(confirmed[1].id.as_deref().unwrap().contains("chat-user-2"));
            assert_eq!((immediate[0].y, immediate[1].y), (confirmed[0].y, confirmed[1].y));
        });
    }

    #[test]
    fn headless_offscreen_render_produces_valid_png_and_widget_tree() {
        let _ui = UI_TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            // Use tiny-skia in unit tests so it runs deterministically even on headless CI without GPU.
            let mut session = HeadlessSession::new(
                Size::new(960.0, 640.0),
                1.0,
                Some("tiny-skia"),
                None,
                80,
            )
            .await
            .expect("headless tiny-skia session");

            let nodes = session.find_text_nodes("新会话", false);
            assert!(!nodes.is_empty(), "expected sidebar button text `新会话` in widget tree");

            let out = std::env::temp_dir().join("quickagent_iced_headless_smoke.png");
            let out_str = out.to_string_lossy().into_owned();
            let (w, h, bytes) = session.capture_png(&out_str, None, 1).unwrap();
            assert_eq!((w, h), (960, 640));
            assert!(bytes > 1024);
            let _ = std::fs::remove_file(&out);
        });
    }
}

#[cfg(test)]
#[path = "headless_word_test.rs"]
mod word_tests;

#[cfg(test)]
#[path = "headless_preview_test.rs"]
mod preview_tests;
