use super::*;
use crate::{
    runtime::agent_program::{declarations, libraries},
    server::{
        agent_service::PermissionMode,
        builtin_plugins::ToolCatalog,
        plugin_runtime::{Plugin, PluginContext, PluginRuntime, ROOT},
        skill_packages,
    },
};
use image::{Rgba, RgbaImage};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(visual_artifacts::new_id());
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn window() -> Window {
    Window {
        window_id: "x1".into(),
        title: "WeChat - Demo".into(),
        app_class: "WeChat.exe".into(),
        x: 100,
        y: 80,
        width: 320,
        height: 220,
        active: true,
        visible: true,
        pid: Some(123),
    }
}

/// Draw a synthetic UI frame with two distinctive visual features:
/// - a green "Send" button with an inner white chevron centered at `send_center`
/// - a gold/blue "Emoji Landmark" icon centered at `landmark_center`
fn make_scene_png(
    w: u32,
    h: u32,
    send_center: Option<(u32, u32)>,
    landmark_center: Option<(u32, u32)>,
) -> Vec<u8> {
    let mut img = RgbaImage::from_pixel(w, h, Rgba([244, 245, 247, 255]));
    // Subtle sidebar divider
    for y in 0..h {
        if 60 < w {
            img.put_pixel(60, y, Rgba([210, 214, 220, 255]));
        }
    }
    if let Some((cx, cy)) = send_center {
        // 56x28 WeChat-green rounded-ish button with white inner glyph
        for dy in -14i32..=14 {
            for dx in -28i32..=28 {
                let px = cx as i32 + dx;
                let py = cy as i32 + dy;
                if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                    let is_border = dx.abs() == 28 || dy.abs() == 14;
                    let is_glyph = (dx.abs() <= 10 && dy.abs() <= 2)
                        || (dx >= 4 && dx <= 10 && (dy - (10 - dx)).abs() <= 1)
                        || (dx >= 4 && dx <= 10 && (dy + (10 - dx)).abs() <= 1)
                        || (dx == -14 && dy.abs() <= 6);
                    let color = if is_border {
                        Rgba([4, 150, 72, 255])
                    } else if is_glyph {
                        Rgba([255, 255, 255, 255])
                    } else {
                        Rgba([7, 193, 96, 255])
                    };
                    img.put_pixel(px as u32, py as u32, color);
                }
            }
        }
    }
    if let Some((cx, cy)) = landmark_center {
        // 24x24 distinctive golden-blue smiley landmark icon
        for dy in -12i32..=12 {
            for dx in -12i32..=12 {
                let px = cx as i32 + dx;
                let py = cy as i32 + dy;
                if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                    let r2 = dx * dx + dy * dy;
                    let color = if r2 <= 121 && r2 >= 81 {
                        Rgba([30, 90, 210, 255])
                    } else if r2 < 81 {
                        let is_eye = (dx == -4 || dx == 4) && (dy == -3 || dy == -2);
                        let is_smile = dy == 4 && dx.abs() <= 4;
                        if is_eye || is_smile {
                            Rgba([30, 40, 60, 255])
                        } else {
                            Rgba([250, 200, 50, 255])
                        }
                    } else {
                        Rgba([244, 245, 247, 255])
                    };
                    img.put_pixel(px as u32, py as u32, color);
                }
            }
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

#[derive(Clone)]
struct Mock {
    window: Arc<Mutex<Window>>,
    frames: Arc<Mutex<VecDeque<Vec<u8>>>>,
    default_frame: Arc<Mutex<Vec<u8>>>,
    clicks: Arc<Mutex<Vec<Point>>>,
    keys: Arc<Mutex<Vec<String>>>,
    clipboard: Arc<Mutex<String>>,
    cursor: Arc<Mutex<Point>>,
    restored_cursors: Arc<Mutex<Vec<Point>>>,
    inputs: Arc<AtomicUsize>,
    stops: Arc<AtomicUsize>,
    pause: Option<Arc<tokio::sync::Notify>>,
}

impl Mock {
    fn new() -> Self {
        Self {
            window: Arc::new(Mutex::new(window())),
            frames: Arc::new(Mutex::new(VecDeque::new())),
            default_frame: Arc::new(Mutex::new(make_scene_png(
                320,
                220,
                Some((240, 170)),
                Some((95, 115)),
            ))),
            clicks: Arc::new(Mutex::new(Vec::new())),
            keys: Arc::new(Mutex::new(Vec::new())),
            clipboard: Arc::new(Mutex::new("orig-clip".into())),
            cursor: Arc::new(Mutex::new(Point { x: 15, y: 25 })),
            restored_cursors: Arc::new(Mutex::new(Vec::new())),
            inputs: Arc::default(),
            stops: Arc::default(),
            pause: None,
        }
    }
}

impl DesktopBackend for Mock {
    fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
    async fn windows(&self) -> Result<Vec<Window>> {
        Ok(vec![self.window.lock().unwrap().clone()])
    }
    async fn screenshot(&self, _: Option<&Window>) -> Result<Vec<u8>> {
        if let Some(frame) = self.frames.lock().unwrap().pop_front() {
            return Ok(frame);
        }
        Ok(self.default_frame.lock().unwrap().clone())
    }
    async fn cursor_position(&self) -> Result<Option<Point>> {
        Ok(Some(*self.cursor.lock().unwrap()))
    }
    async fn restore_cursor(&self, point: Point) -> Result<()> {
        self.restored_cursors.lock().unwrap().push(point);
        Ok(())
    }
    async fn clipboard_read(&self) -> Result<String> {
        Ok(self.clipboard.lock().unwrap().clone())
    }
    async fn clipboard_write(&self, text: &str, cancel: &CancellationToken) -> Result<()> {
        guard::cancelled(cancel)?;
        *self.clipboard.lock().unwrap() = text.to_owned();
        Ok(())
    }
    async fn focus(&self, _: &Window, cancel: &CancellationToken) -> Result<()> {
        guard::cancelled(cancel)?;
        self.window.lock().unwrap().active = true;
        self.window.lock().unwrap().visible = true;
        Ok(())
    }
    async fn mouse(
        &self,
        _: &Window,
        point: Point,
        _: Pointer,
        cancel: &CancellationToken,
    ) -> Result<()> {
        if let Some(pause) = &self.pause {
            pause.notify_one();
            cancel.cancelled().await;
        }
        guard::cancelled(cancel)?;
        self.clicks.lock().unwrap().push(point);
        self.inputs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn keyboard(
        &self,
        _: &Window,
        input: &Keyboard,
        cancel: &CancellationToken,
    ) -> Result<()> {
        guard::cancelled(cancel)?;
        match input {
            Keyboard::Text(t) => self.keys.lock().unwrap().push(format!("text:{t}")),
            Keyboard::Key { modifiers, key } => self
                .keys
                .lock()
                .unwrap()
                .push(format!("key:{}+{key}", modifiers.join("+"))),
        }
        self.inputs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

struct Packages {
    catalog: Arc<ToolCatalog>,
    package: Package,
    enabled: Option<bool>,
}
impl Plugin for Packages {
    fn id(&self) -> &str {
        "skill-packages"
    }
    fn start(&self, ctx: &PluginContext<'_>) -> Result<()> {
        ctx.provide("tools", self.catalog.clone())?;
        ctx.provide("skill-packages", self.catalog.packages.clone())?;
        skill_packages::register_builtin(ctx, &self.catalog, self.package.clone(), self.enabled)
    }
}

fn install(mock: Mock, enabled: Option<bool>) -> (PluginRuntime, Arc<ToolCatalog>) {
    let runtime = PluginRuntime::new();
    let catalog = Arc::new(ToolCatalog::default());
    runtime
        .mount(
            ROOT,
            Packages {
                catalog: catalog.clone(),
                package: with_backend(mock).unwrap(),
                enabled,
            },
        )
        .unwrap();
    (runtime, catalog)
}

pub(crate) fn mock_catalog() -> (PluginRuntime, Arc<ToolCatalog>) {
    install(Mock::new(), Some(true))
}

fn vision(task: &str) -> VisualContext {
    VisualContext {
        identity: json!({"task_id":task,"runtime":"single_agent","request_id":1}),
        source_tool_call_id: "shot-call".into(),
        ..Default::default()
    }
}

fn workspace(root: &Path) -> Arc<crate::tools::Workspace> {
    Arc::new(crate::tools::Workspace::new(root).unwrap())
}

#[tokio::test]
async fn desktop_opt_in_mount_contracts_permissions_and_stop() -> Result<()> {
    let tmp = Scratch::new();
    let backend = Mock::new();
    let stops = backend.stops.clone();
    let (runtime, catalog) = install(backend, None);
    let registry = &catalog.packages;
    let namespace =
        || libraries::catalog(&registry.tools(&registry.enabled()), &registry.catalog());
    assert!(!catalog.contains("desktop__list_windows"));
    assert!(!namespace().contains_key("desktop"));
    assert_eq!(registry.catalog()[0]["enabled"], false);
    assert_eq!(registry.catalog()[0]["toggleable"], true);
    assert!(registry.skills().as_array().unwrap().is_empty());

    skill_packages::set_enabled(&runtime, registry, "desktop", true, false)?;
    let definitions = registry.tools(&registry.enabled());
    let libs = namespace();
    assert_eq!(libs["desktop"].len(), 9);
    // Legacy computer-use tools must be completely gone.
    for removed in [
        "desktop__read_tree",
        "desktop__invoke",
        "desktop__mouse",
        "desktop__keyboard",
        "desktop__screenshot_window",
        "desktop__focus_window",
    ] {
        assert!(!catalog.contains(removed), "legacy tool {removed} should be removed");
    }
    let decls = declarations::headers(&libs, &definitions);
    assert!(decls.contains("capture") && decls.contains("pin_anchor") && decls.contains("act"));
    let header = declarations::static_library_header(&libs);
    assert!(header.contains("desktop"));
    assert!(!header.contains("pin_anchor"));

    for tool in definitions {
        let name = tool["function"]["name"].as_str().unwrap();
        let execution = !matches!(
            name,
            "desktop__list_windows"
                | "desktop__capture"
                | "desktop__pin_anchor"
                | "desktop__locate_anchor"
                | "desktop__clipboard_read"
        );
        for (mode, allowed, approval) in [
            (PermissionMode::ReadOnly, !execution, false),
            (PermissionMode::WorkspaceWrite, !execution, false),
            (PermissionMode::Ask, true, execution),
            (PermissionMode::AutoReview, true, execution),
            (PermissionMode::FullAccess, true, false),
        ] {
            assert_eq!(registry.allows(name, mode, false), allowed, "{name}");
            assert_eq!(
                crate::tools::tool_approvals::needs_approval(mode, name, Some(&catalog), false),
                approval,
                "{name}"
            );
        }
        assert_eq!(
            registry.allows(name, PermissionMode::FullAccess, true),
            !execution
        );
    }

    let ws = workspace(&tmp.0);
    let raw = catalog
        .execute(ws.clone(), "desktop__list_windows", json!({}))
        .await
        .unwrap_err();
    assert!(raw.to_string().contains("DESKTOP_TASK_REQUIRED"));

    let handler = catalog.handler("desktop__list_windows")?;
    let filtered = scoped(
        vision("fixture"),
        CancellationToken::new(),
        handler(ws.clone(), "desktop__list_windows".into(), json!({"query":"wechat"})),
    )
    .await?;
    assert_eq!(filtered["windows"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["windows"][0]["window_id"], "x1");

    let empty = scoped(
        vision("fixture"),
        CancellationToken::new(),
        handler(ws.clone(), "desktop__list_windows".into(), json!({"query":"nonexistent"})),
    )
    .await?;
    assert!(empty["windows"].as_array().unwrap().is_empty());

    skill_packages::set_enabled(&runtime, registry, "desktop", false, false)?;
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert!(catalog.handler("desktop__list_windows").is_err());
    assert!(!namespace().contains_key("desktop"));

    skill_packages::set_enabled(&runtime, registry, "desktop", true, false)?;
    let stopped = scoped(
        vision("fixture"),
        CancellationToken::new(),
        handler(ws, "desktop__list_windows".into(), json!({})),
    )
    .await
    .unwrap_err();
    assert!(stopped.to_string().contains("stopped"));

    let (_, enabled) = install(Mock::new(), Some(true));
    assert!(enabled.contains("desktop__capture"));
    Ok(())
}

#[test]
fn desktop_blocks_sensitive_windows_dangerous_chords_and_untrusted_launch_targets() {
    for protected in [
        "PolKit",
        "pinentry-gtk",
        "GNOME Keyring",
        "1Password",
        "KeePassXC",
        "consent.exe",
        "CredentialUIBroker.exe",
        "Windows Security",
        "LockApp.exe",
    ] {
        for require_active in [false, true] {
            let w = Window {
                app_class: protected.into(),
                ..window()
            };
            assert!(
                guard::window(&[w], Some("x1"), require_active)
                    .unwrap_err()
                    .to_string()
                    .contains("SENSITIVE_WINDOW")
            );
        }
    }
    for keys in [
        json!(["CONTROL", "Alt", "Del"]),
        json!(["ctrl", "alt", "F12"]),
        json!(["ctrl+alt+Delete"]),
        json!(["ctrl", "alt", "BackSpace"]),
        json!(["super", "r"]),
    ] {
        assert!(guard::keyboard(&json!({"keys":keys})).is_err());
    }
    for i in 1..=12 {
        assert!(guard::keyboard(&json!({"keys":["Ctrl","Alt",format!("F{i}")]})).is_err());
    }
    assert!(guard::keyboard(&json!({"keys":["ctrl","s"]})).is_ok());
    assert!(guard::keyboard(&json!({"keys":["ctrl","comma"]})).is_ok());
    assert!(guard::keyboard(&json!({"keys":["ctrl","-"]})).is_ok());
    assert!(guard::keyboard(&json!({"keys":["ctrl","="]})).is_ok());
    assert!(guard::keyboard(&json!({"text":"two\nlines"})).is_err());
    assert!(guard::open_target("wechat").is_ok());
    assert!(guard::open_target("code").is_ok());
    assert!(guard::open_target("cloudmusic").is_ok());
    for target in [
        "javascript:alert(1)",
        "file:///tmp/app",
        "--help",
        "sh -c something",
        "foo.desktop",
        "https://a:b@example.org/",
        "http://localhost:3000/",
    ] {
        assert!(guard::open_target(target).is_err(), "{target}");
    }
    assert!(guard::open_target("https://example.org/path?q=one%20two").is_ok());
}

#[test]
fn desktop_enforces_relative_bounds_and_edge_prediction() {
    let w = window();
    assert_eq!(
        guard::rel_to_screen(&w, 5, 9).unwrap(),
        Point { x: 105, y: 89 }
    );
    assert!(guard::rel_to_screen(&w, -1, 5).is_err());
    assert!(guard::rel_to_screen(&w, 320, 5).is_err());
    assert!(guard::rel_to_screen(&w, 5, 220).is_err());

    // Bottom-right button preserves offset from right/bottom edges when resized
    let edge = vision_match::AnchorEdge::auto_for(240, 170, 320, 220);
    assert_eq!(edge, vision_match::AnchorEdge::BottomRight);
    let offset = edge.edge_offset(240, 170, 320, 220);
    assert_eq!(offset, (80, 50));
    assert_eq!(edge.predict(offset, 400, 280), (320, 230));
}

#[tokio::test(start_paused = true)]
async fn desktop_serializes_and_rate_limits_input_and_honors_cancel() -> Result<()> {
    let gate = guard::InputGate::default();
    let cancel = CancellationToken::new();
    let hold = gate.acquire(&cancel).await?;
    assert!(
        gate.acquire(&cancel)
            .await
            .unwrap_err()
            .to_string()
            .contains("RATE_LIMITED")
    );
    drop(hold);
    assert!(gate.acquire(&cancel).await.is_err());
    tokio::time::advance(std::time::Duration::from_millis(150)).await;
    drop(gate.acquire(&cancel).await?);
    cancel.cancel();
    assert!(
        gate.acquire(&cancel)
            .await
            .unwrap_err()
            .to_string()
            .contains("CANCELLED")
    );
    Ok(())
}

#[tokio::test]
async fn desktop_running_input_is_aborted_before_emitting_when_task_is_cancelled() -> Result<()> {
    let tmp = Scratch::new();
    let pause = Arc::new(tokio::sync::Notify::new());
    let mock = Mock {
        pause: Some(pause.clone()),
        ..Mock::new()
    };
    let inputs = mock.inputs.clone();
    let (_runtime, catalog) = install(mock, Some(true));
    let cancel = CancellationToken::new();
    let work = workspace(&tmp.0);
    let call = scoped(
        vision("fixture"),
        cancel.clone(),
        catalog.execute(
            work,
            "desktop__act",
            json!({
                "window_id": "x1",
                "actions": [{"op": "click", "x": 20, "y": 20}]
            }),
        ),
    );
    let (result, ()) = tokio::join!(call, async {
        pause.notified().await;
        cancel.cancel();
    });
    assert!(result.unwrap_err().to_string().contains("CANCELLED"));
    assert_eq!(inputs.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn desktop_ruler_capture_crop_zoom_and_ownership() -> Result<()> {
    let tmp = Scratch::new();
    let (_runtime, catalog) = install(Mock::new(), Some(true));
    let ctx = vision("fixture");
    let ws = workspace(&tmp.0);

    // 1. Full window capture with default ruler enabled
    let full = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(ws.clone(), "desktop__capture", json!({"window_id": "x1"})),
    )
    .await?;
    assert_eq!(full["ok"], true);
    assert_eq!(full["width"], 320);
    assert_eq!(full["height"], 220);
    assert_eq!(full["image_width"], 320 + ruler::RULER_LEFT);
    assert_eq!(full["image_height"], 220 + ruler::RULER_TOP);
    assert!(full["snapshot_id"].as_str().unwrap().starts_with("snap-"));
    let id = full["artifact_id"].as_str().unwrap();
    let (artifact, png) = visual_artifacts::read(&tmp.0, "fixture", id)?;
    visual_artifacts::authorize(&artifact, &ctx)?;
    assert!(visual_artifacts::read(&tmp.0, "other", id).is_err());
    let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)?.into_rgba8();
    assert_eq!(
        image.dimensions(),
        (320 + ruler::RULER_LEFT, 220 + ruler::RULER_TOP)
    );
    // Top-left ruler margin has dark slate background
    assert_eq!(image.get_pixel(2, 2).0, [22, 27, 34, 255]);

    // 2. Cropped + 2x zoomed capture preserves original coordinate ruler
    let zoomed = scoped(
        ctx,
        CancellationToken::new(),
        catalog.execute(
            ws,
            "desktop__capture",
            json!({"window_id": "x1", "crop": [200, 140, 80, 60], "zoom": 2}),
        ),
    )
    .await?;
    assert_eq!(zoomed["width"], 320);
    assert_eq!(zoomed["height"], 220);
    assert_eq!(zoomed["zoom"], 2);
    assert_eq!(zoomed["image_width"], 80 * 2 + ruler::RULER_LEFT);
    assert_eq!(zoomed["image_height"], 60 * 2 + ruler::RULER_TOP);
    Ok(())
}

#[tokio::test]
async fn desktop_anchor_tracks_window_drag_resize_and_landmark_offset_in_procedural_act()
-> Result<()> {
    let tmp = Scratch::new();
    let mock = Mock::new();
    let win_handle = mock.window.clone();
    let default_frame = mock.default_frame.clone();
    let clicks = mock.clicks.clone();
    let keys = mock.keys.clone();
    let clipboard = mock.clipboard.clone();
    let restored = mock.restored_cursors.clone();

    let (_runtime, catalog) = install(mock, Some(true));
    let ctx = vision("wechat-flow");
    let ws = workspace(&tmp.0);

    // Step 1: Capture initial window with ruler
    let cap = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(ws.clone(), "desktop__capture", json!({"window_id": "x1"})),
    )
    .await?;
    let snap_id = cap["snapshot_id"].as_str().unwrap().to_owned();

    // Step 2: Pin Send button anchor + Emoji landmark from snapshot (zero extra screenshot)
    let send_pin = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(
            ws.clone(),
            "desktop__pin_anchor",
            json!({"snapshot_id": snap_id, "name": "send_btn", "x": 240, "y": 170}),
        ),
    )
    .await?;
    assert_eq!(send_pin["ok"], true);
    assert_eq!(send_pin["edge"], "bottom_right");
    assert!(send_pin["contrast_score"].as_f64().unwrap() > 0.2);

    let landmark_pin = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(
            ws.clone(),
            "desktop__pin_anchor",
            json!({"snapshot_id": snap_id, "name": "emoji_icon", "x": 95, "y": 115, "width": 32, "height": 32}),
        ),
    )
    .await?;
    assert_eq!(landmark_pin["ok"], true);
    assert_eq!(landmark_pin["edge"], "bottom_left");

    // Step 3: User drags AND resizes WeChat window!
    // Window moves from (100,80) -> (420,260), resizes from 320x220 -> 400x280.
    // Send button shifts (+80, +60) to (320, 230); Emoji landmark shifts (+12, +8) to (107, 123).
    {
        let mut w = win_handle.lock().unwrap();
        w.x = 420;
        w.y = 260;
        w.width = 400;
        w.height = 280;
    }
    *default_frame.lock().unwrap() = make_scene_png(400, 280, Some((320, 230)), Some((107, 123)));

    // Step 4: Verify locate_anchor finds exact drift locally
    let loc = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(
            ws.clone(),
            "desktop__locate_anchor",
            json!({"anchor_id": "send_btn"}),
        ),
    )
    .await?;
    assert_eq!(loc["found"], true);
    assert_eq!(loc["x"], 320);
    assert_eq!(loc["y"], 230);
    assert_eq!(loc["dx"], 80);
    assert_eq!(loc["dy"], 60);
    assert_eq!(loc["window_resized"], true);
    assert!(loc["score"].as_f64().unwrap() > 0.95);

    // Step 5: Execute procedural batch in ONE desktop.act call!
    let act = scoped(
        ctx,
        CancellationToken::new(),
        catalog.execute(
            ws,
            "desktop__act",
            json!({
                "window_id": "x1",
                "restore_cursor": true,
                "actions": [
                    {"op": "click", "landmark": "emoji_icon", "offset_x": 0, "offset_y": 35},
                    {"op": "type", "text": "你好，测试成功", "paste": true},
                    {"op": "click", "anchor": "send_btn"}
                ]
            }),
        ),
    )
    .await?;
    assert_eq!(act["ok"], true, "{act}");
    assert_eq!(act["completed_steps"], 3);

    // Verify exact live screen coordinates after drag + resize!
    let recorded_clicks = clicks.lock().unwrap().clone();
    assert_eq!(
        recorded_clicks,
        vec![
            Point { x: 420 + 107, y: 260 + 123 + 35 },
            Point { x: 420 + 320, y: 260 + 230 },
        ]
    );
    // Paste mode sent Ctrl+V and restored original clipboard
    assert_eq!(keys.lock().unwrap().as_slice(), &["key:ctrl+v"]);
    assert_eq!(clipboard.lock().unwrap().as_str(), "orig-clip");
    // Cursor restored to original (15, 25)
    assert_eq!(restored.lock().unwrap().as_slice(), &[Point { x: 15, y: 25 }]);
    Ok(())
}

#[tokio::test]
async fn desktop_act_verify_snapshot_aborts_safely_when_obscured_and_captures_diagnostic()
-> Result<()> {
    let tmp = Scratch::new();
    let mock = Mock::new();
    let default_frame = mock.default_frame.clone();
    let clicks = mock.clicks.clone();
    let keys = mock.keys.clone();
    let (_runtime, catalog) = install(mock, Some(true));
    let ctx = vision("obscured-guard");
    let ws = workspace(&tmp.0);

    // Capture clean frame first
    let cap = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(ws.clone(), "desktop__capture", json!({"window_id": "x1"})),
    )
    .await?;
    let snap_id = cap["snapshot_id"].as_str().unwrap().to_owned();

    // Suddenly the Send button disappears (popup obscured it!)
    *default_frame.lock().unwrap() = make_scene_png(320, 220, None, Some((95, 115)));

    let res = scoped(
        ctx,
        CancellationToken::new(),
        catalog.execute(
            ws,
            "desktop__act",
            json!({
                "window_id": "x1",
                "actions": [
                    {"op": "click", "x": 240, "y": 170, "verify_snapshot": snap_id},
                    {"op": "type", "text": "must-not-run"}
                ]
            }),
        ),
    )
    .await?;
    assert_eq!(res["ok"], false);
    assert_eq!(res["error_code"], "ANCHOR_NOT_FOUND");
    assert_eq!(res["failed_step"], 0);
    assert_eq!(res["completed_steps"], 0);
    // Must not have fired any click or keystroke!
    assert!(clicks.lock().unwrap().is_empty());
    assert!(keys.lock().unwrap().is_empty());
    // Must attach a fresh diagnostic ruler screenshot for recovery
    assert!(res["failure_artifact_id"].as_str().unwrap().starts_with("visual-"));
    assert!(res["failure_snapshot_id"].as_str().unwrap().starts_with("snap-"));
    Ok(())
}

#[tokio::test]
async fn desktop_act_wait_change_and_wait_anchor_succeed_locally() -> Result<()> {
    let tmp = Scratch::new();
    let mock = Mock::new();
    // Queue: baseline frame (no send button) -> unchanged frame -> updated frame (send button appears!)
    let frame_before = make_scene_png(320, 220, None, Some((95, 115)));
    let frame_after = make_scene_png(320, 220, Some((240, 170)), Some((95, 115)));
    *mock.default_frame.lock().unwrap() = frame_after.clone();
    let (_runtime, catalog) = install(mock.clone(), Some(true));
    let ctx = vision("wait-local");
    let ws = workspace(&tmp.0);

    // Pin send_btn while visible
    let cap = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(ws.clone(), "desktop__capture", json!({"window_id": "x1"})),
    )
    .await?;
    scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(
            ws.clone(),
            "desktop__pin_anchor",
            json!({"snapshot_id": cap["snapshot_id"], "name": "send_btn", "x": 240, "y": 170}),
        ),
    )
    .await?;

    // Now simulate: before click it's absent, first poll still absent, second poll appears!
    {
        let mut q = mock.frames.lock().unwrap();
        q.push_back(frame_before.clone()); // baseline before click
        q.push_back(frame_before.clone()); // first wait_change poll (unchanged)
        q.push_back(frame_after.clone()); // second wait_change poll (changed!)
        q.push_back(frame_before); // first wait_anchor poll (missing)
        q.push_back(frame_after); // second wait_anchor poll (found!)
    }

    let act = scoped(
        ctx,
        CancellationToken::new(),
        catalog.execute(
            ws,
            "desktop__act",
            json!({
                "window_id": "x1",
                "actions": [
                    {"op": "click", "x": 95, "y": 115},
                    {"op": "wait_change", "rect": [200, 140, 90, 60], "timeout_ms": 2000},
                    {"op": "wait_anchor", "anchor": "send_btn", "timeout_ms": 2000}
                ]
            }),
        ),
    )
    .await?;
    assert_eq!(act["ok"], true, "{act}");
    assert_eq!(act["completed_steps"], 3);
    assert!(act["results"][1]["diff"].as_f64().unwrap() >= 0.02);
    assert_eq!(act["results"][2]["x"], 240);
    assert_eq!(act["results"][2]["y"], 170);
    Ok(())
}

#[tokio::test]
async fn desktop_vector_matcher_handles_cross_dpi_scaling_and_scales_landmark_offset()
-> Result<()> {
    let tmp = Scratch::new();
    let mock = Mock::new();
    let win_handle = mock.window.clone();
    let default_frame = mock.default_frame.clone();
    let clicks = mock.clicks.clone();
    let (_runtime, catalog) = install(mock, Some(true));
    let ctx = vision("dpi-scale");
    let ws = workspace(&tmp.0);

    // 1. Capture & pin on 100% DPI (320x220)
    let cap = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(ws.clone(), "desktop__capture", json!({"window_id": "x1"})),
    )
    .await?;
    let snap_id = cap["snapshot_id"].as_str().unwrap().to_owned();
    scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(
            ws.clone(),
            "desktop__pin_anchor",
            json!({"snapshot_id": snap_id, "name": "send_btn", "x": 240, "y": 170}),
        ),
    )
    .await?;
    scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(
            ws.clone(),
            "desktop__pin_anchor",
            json!({"snapshot_id": snap_id, "name": "emoji_icon", "x": 95, "y": 115, "width": 32, "height": 32}),
        ),
    )
    .await?;

    // 2. Drag window to a 150% DPI monitor (entire frame scales 1.5x: 320x220 -> 480x330)
    let orig_img = image::load_from_memory_with_format(
        &default_frame.lock().unwrap(),
        image::ImageFormat::Png,
    )?;
    let scaled_img = orig_img.resize_exact(480, 330, image::imageops::FilterType::Triangle);
    let mut scaled_png = std::io::Cursor::new(Vec::new());
    scaled_img.write_to(&mut scaled_png, image::ImageFormat::Png)?;
    *default_frame.lock().unwrap() = scaled_png.into_inner();
    {
        let mut w = win_handle.lock().unwrap();
        w.x = 1920;
        w.y = 100;
        w.width = 480;
        w.height = 330;
    }

    // 3. locate_anchor automatically detects 1.5x scale and exact scaled position (~360, ~255)
    let loc = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(
            ws.clone(),
            "desktop__locate_anchor",
            json!({"anchor_id": "send_btn"}),
        ),
    )
    .await?;
    assert_eq!(loc["found"], true, "{loc}");
    assert!((loc["scale"].as_f64().unwrap() - 1.5).abs() < 0.01, "{loc}");
    assert!((loc["x"].as_i64().unwrap() - 360).abs() <= 2, "{loc}");
    assert!((loc["y"].as_i64().unwrap() - 255).abs() <= 2, "{loc}");
    assert!(loc["grad_cosine"].as_f64().unwrap() > 0.85, "{loc}");

    // 4. Landmark + offset in desktop.act automatically scales offset_y (30 * 1.5 = 45)
    let act = scoped(
        ctx,
        CancellationToken::new(),
        catalog.execute(
            ws,
            "desktop__act",
            json!({
                "window_id": "x1",
                "actions": [
                    {"op": "click", "landmark": "emoji_icon", "offset_x": 0, "offset_y": 30}
                ]
            }),
        ),
    )
    .await?;
    assert_eq!(act["ok"], true, "{act}");
    let clicked = clicks.lock().unwrap()[0];
    // Expected: x ≈ 1920 + 95*1.5 (2063), y ≈ 100 + 115*1.5 + 30*1.5 (318)
    assert!((clicked.x - 2063).abs() <= 3, "clicked={clicked:?}");
    assert!((clicked.y - 318).abs() <= 3, "clicked={clicked:?}");
    Ok(())
}

#[tokio::test]
async fn desktop_vector_matcher_supports_theme_shift_and_guards_color_state() -> Result<()> {
    let tmp = Scratch::new();
    let mock = Mock::new();
    let default_frame = mock.default_frame.clone();
    let (_runtime, catalog) = install(mock, Some(true));
    let ctx = vision("theme-shift");
    let ws = workspace(&tmp.0);

    let cap = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(ws.clone(), "desktop__capture", json!({"window_id": "x1"})),
    )
    .await?;
    scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(
            ws.clone(),
            "desktop__pin_anchor",
            json!({"snapshot_id": cap["snapshot_id"], "name": "emoji_icon", "x": 95, "y": 115, "width": 32, "height": 32}),
        ),
    )
    .await?;

    // Invert entire frame (simulate Light -> Dark mode polarity flip)
    let mut inv = image::load_from_memory_with_format(
        &default_frame.lock().unwrap(),
        image::ImageFormat::Png,
    )?
    .into_rgba8();
    for px in inv.pixels_mut() {
        px.0[0] = 255 - px.0[0];
        px.0[1] = 255 - px.0[1];
        px.0[2] = 255 - px.0[2];
    }
    let mut inv_png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(inv).write_to(&mut inv_png, image::ImageFormat::Png)?;
    *default_frame.lock().unwrap() = inv_png.into_inner();

    // Default strict mode rejects inverted color state
    let strict = scoped(
        ctx.clone(),
        CancellationToken::new(),
        catalog.execute(
            ws.clone(),
            "desktop__locate_anchor",
            json!({"anchor_id": "emoji_icon", "multi_scale": false}),
        ),
    )
    .await?;
    assert_eq!(strict["found"], false, "{strict}");

    // Theme-shift mode recovers via polarity-invariant Sobel edge-gradient cosine
    let themed = scoped(
        ctx,
        CancellationToken::new(),
        catalog.execute(
            ws,
            "desktop__locate_anchor",
            json!({"anchor_id": "emoji_icon", "allow_theme_shift": true, "multi_scale": false}),
        ),
    )
    .await?;
    assert_eq!(themed["found"], true, "{themed}");
    assert_eq!(themed["x"], 95);
    assert_eq!(themed["y"], 115);
    assert!(themed["score"].as_f64().unwrap() > 0.95, "{themed}");
    Ok(())
}
