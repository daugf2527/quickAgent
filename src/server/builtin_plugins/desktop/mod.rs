//! Task-scoped visual-ruler + anchor-tracking + procedural desktop control plugin.
//! Replaces legacy accessibility-tree single-step computer use with:
//! 1. Offscreen precision pixel rulers & crop/zoom (`desktop__capture`)
//! 2. Local button/landmark patch pinning & millisecond drift matching (`desktop__pin_anchor` / `desktop__locate_anchor`)
//! 3. Procedural multi-step batch execution with live window tracking & visual verification (`desktop__act`)
use crate::{
    media::visual_artifacts::{self, VisualContext},
    server::{
        plugin_protocol::{NativeContributions, NativeTool, ToolPermission},
        skill_packages::Package,
    },
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

mod guard;
#[cfg(target_os = "linux")]
mod kwin;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "macos")]
mod macos;
mod ruler;
#[cfg(test)]
pub(crate) mod tests;
mod vision_match;
#[cfg(target_os = "windows")]
mod windows;

const MAX_SNAPSHOTS: usize = 12;
const SNAPSHOT_TTL: Duration = Duration::from_secs(300);
const MAX_ANCHORS: usize = 64;
const ANCHOR_TTL: Duration = Duration::from_secs(1800);
const MAX_ACT_STEPS: usize = 32;

pub(crate) fn permission(name: &str) -> Option<ToolPermission> {
    use ToolPermission::*;
    Some(match name {
        "desktop__list_windows"
        | "desktop__capture"
        | "desktop__pin_anchor"
        | "desktop__locate_anchor"
        | "desktop__clipboard_read" => ReadOnly,
        "desktop__act"
        | "desktop__clipboard_write"
        | "desktop__notify"
        | "desktop__open_app" => Execution,
        _ => return None,
    })
}

pub(crate) fn requires_confirmation(name: &str) -> bool {
    matches!(permission(name), Some(ToolPermission::Execution))
}

struct Task {
    visual: VisualContext,
    cancel: CancellationToken,
}
tokio::task_local! { static TASK: Task; }

pub(crate) async fn scoped<F: Future<Output = Result<Value>>>(
    visual: VisualContext,
    cancel: CancellationToken,
    call: F,
) -> Result<Value> {
    ensure!(!visual.task_id().is_empty(), "DESKTOP_TASK_REQUIRED");
    TASK.scope(
        Task {
            visual,
            cancel: cancel.clone(),
        },
        async {
            tokio::select! { biased;
                _ = cancel.cancelled() => Err(fault("CANCELLED", "desktop task cancelled")),
                result = call => result,
            }
        },
    )
    .await
}

#[derive(Debug, thiserror::Error)]
#[error("{code}: {message}")]
struct Fault {
    code: &'static str,
    message: String,
}
fn fault(code: &'static str, message: impl Into<String>) -> anyhow::Error {
    Fault {
        code,
        message: message.into(),
    }
    .into()
}
fn failure(error: anyhow::Error) -> Result<Value> {
    match error.downcast::<Fault>() {
        Ok(error) => Ok(json!({"ok":false,"error_code":error.code,"reason":error.message})),
        Err(error) => Err(error),
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
struct Window {
    window_id: String,
    title: String,
    app_class: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    active: bool,
    visible: bool,
    pid: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Point {
    x: i32,
    y: i32,
}

#[derive(Clone, Copy, Debug)]
enum Pointer {
    Click(u8),
    DoubleClick,
    Move,
    Drag(Point),
    Scroll(i32),
}

#[derive(Debug)]
enum Keyboard {
    Text(String),
    Key {
        modifiers: Vec<&'static str>,
        key: String,
    },
}

#[allow(dead_code)] // Unsupported platforms use the default degradation for each capability.
trait DesktopBackend: Send + Sync + 'static {
    fn stop(&self) {}
    fn windows(&self) -> impl Future<Output = Result<Vec<Window>>> + Send {
        async { Err(unavailable()) }
    }
    fn screenshot(&self, _window: Option<&Window>) -> impl Future<Output = Result<Vec<u8>>> + Send {
        async { Err(unavailable()) }
    }
    fn cursor_position(&self) -> impl Future<Output = Result<Option<Point>>> + Send {
        async { Ok(None) }
    }
    fn restore_cursor(&self, _point: Point) -> impl Future<Output = Result<()>> + Send {
        async { Ok(()) }
    }
    fn clipboard_read(&self) -> impl Future<Output = Result<String>> + Send {
        async { Err(unavailable()) }
    }
    fn focus_target(&self, id: &str) -> impl Future<Output = Result<Window>> + Send {
        async move { guard::window(&self.windows().await?, Some(id), false) }
    }
    fn focus(
        &self,
        _window: &Window,
        _cancel: &CancellationToken,
    ) -> impl Future<Output = Result<()>> + Send {
        async { Err(unavailable()) }
    }
    fn clipboard_write(
        &self,
        _text: &str,
        _cancel: &CancellationToken,
    ) -> impl Future<Output = Result<()>> + Send {
        async { Err(unavailable()) }
    }
    fn notify(
        &self,
        _title: &str,
        _body: &str,
        _cancel: &CancellationToken,
    ) -> impl Future<Output = Result<()>> + Send {
        async { Err(unavailable()) }
    }
    fn open(
        &self,
        _target: &guard::OpenTarget,
        _cancel: &CancellationToken,
    ) -> impl Future<Output = Result<()>> + Send {
        async { Err(unavailable()) }
    }
    fn mouse(
        &self,
        _window: &Window,
        _point: Point,
        _action: Pointer,
        _cancel: &CancellationToken,
    ) -> impl Future<Output = Result<()>> + Send {
        async { Err(unavailable()) }
    }
    fn keyboard(
        &self,
        _window: &Window,
        _input: &Keyboard,
        _cancel: &CancellationToken,
    ) -> impl Future<Output = Result<()>> + Send {
        async { Err(unavailable()) }
    }
}

fn unavailable() -> anyhow::Error {
    fault(
        "DEPENDENCY_MISSING",
        "Requires a supported local Linux, Windows, or macOS desktop session and its helper tools",
    )
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
struct Unsupported;
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
impl DesktopBackend for Unsupported {}

#[derive(Clone)]
struct ScopeKey {
    root: PathBuf,
    task: String,
    mount: Option<crate::server::plugin_runtime::ScopeId>,
}

impl ScopeKey {
    fn current(root: &Path, task: &Task) -> Self {
        Self {
            root: root.to_owned(),
            task: task.visual.task_id().to_owned(),
            mount: crate::server::skill_packages::current_native_mount(),
        }
    }

    fn matches(&self, other: &Self) -> bool {
        self.mount == other.mount && self.root == other.root && self.task == other.task
    }
}

#[derive(Clone)]
struct StoredSnapshot {
    id: String,
    scope: ScopeKey,
    window: Option<Window>,
    raw: Arc<vision_match::RawCapture>,
    expires: Instant,
}

#[derive(Clone)]
struct StoredAnchor {
    id: String,
    scope: ScopeKey,
    window_id: String,
    app_class: String,
    pid: Option<u32>,
    orig_window_w: u32,
    orig_window_h: u32,
    orig_x: u32,
    orig_y: u32,
    edge: vision_match::AnchorEdge,
    edge_offset: (i32, i32),
    patch: Arc<vision_match::Patch>,
    expires: Instant,
}

struct Desktop<B> {
    backend: B,
    snapshots: Mutex<VecDeque<StoredSnapshot>>,
    anchors: Mutex<VecDeque<StoredAnchor>>,
    input: guard::InputGate,
}

impl<B: DesktopBackend> Desktop<B> {
    fn new(backend: B) -> Self {
        Self {
            backend,
            snapshots: Mutex::default(),
            anchors: Mutex::default(),
            input: guard::InputGate::default(),
        }
    }

    fn store_snapshot(
        &self,
        scope: ScopeKey,
        window: Option<Window>,
        raw: Arc<vision_match::RawCapture>,
    ) -> String {
        let id = format!("snap-{}", visual_artifacts::new_id());
        let mut snaps = self.snapshots.lock().unwrap();
        let now = Instant::now();
        snaps.retain(|s| s.expires > now);
        while snaps.len() >= MAX_SNAPSHOTS {
            snaps.pop_front();
        }
        snaps.push_back(StoredSnapshot {
            id: id.clone(),
            scope,
            window,
            raw,
            expires: now + SNAPSHOT_TTL,
        });
        id
    }

    fn get_snapshot(&self, scope: &ScopeKey, id: &str) -> Result<StoredSnapshot> {
        let now = Instant::now();
        let snaps = self.snapshots.lock().unwrap();
        snaps
            .iter()
            .rev()
            .find(|s| s.id == id && s.scope.matches(scope) && s.expires > now)
            .cloned()
            .ok_or_else(|| {
                fault(
                    "SNAPSHOT_EXPIRED",
                    format!("snapshot '{id}' not found or expired; call desktop.capture again"),
                )
            })
    }

    fn store_anchor(&self, anchor: StoredAnchor) {
        let mut list = self.anchors.lock().unwrap();
        let now = Instant::now();
        list.retain(|a| {
            a.expires > now && !(a.id == anchor.id && a.scope.matches(&anchor.scope))
        });
        while list.len() >= MAX_ANCHORS {
            list.pop_front();
        }
        list.push_back(anchor);
    }

    fn get_anchor(&self, scope: &ScopeKey, id: &str) -> Result<StoredAnchor> {
        let now = Instant::now();
        let list = self.anchors.lock().unwrap();
        list.iter()
            .rev()
            .find(|a| a.id == id && a.scope.matches(scope) && a.expires > now)
            .cloned()
            .ok_or_else(|| {
                fault(
                    "ANCHOR_NOT_FOUND",
                    format!("anchor '{id}' not found or expired; call desktop.pin_anchor again"),
                )
            })
    }

    async fn capture_raw(&self, window: Option<&Window>) -> Result<Arc<vision_match::RawCapture>> {
        let bytes = self.backend.screenshot(window).await?;
        let raw = tokio::task::spawn_blocking(move || {
            let rgba = ruler::decode_png(&bytes)?;
            Ok::<_, anyhow::Error>(Arc::new(vision_match::RawCapture::from_rgba(&rgba)))
        })
        .await??;
        Ok(raw)
    }

    async fn capture_and_render(
        &self,
        root: &Path,
        task: &Task,
        scope: &ScopeKey,
        window: Option<Window>,
        opts: ruler::RenderOptions,
        source_tag: &'static str,
    ) -> Result<Value> {
        let raw = self.capture_raw(window.as_ref()).await?;
        let snapshot_id = self.store_snapshot(scope.clone(), window.clone(), raw.clone());
        let context = task.visual.clone();
        let root_owned = root.to_owned();
        let win_clone = window.clone();
        let snap_id_clone = snapshot_id.clone();

        tokio::task::spawn_blocking(move || {
            let rgba = raw.to_rgba();
            let rendered = ruler::render(&rgba, opts)?;
            let meta = json!({
                "source": source_tag,
                "snapshot_id": snap_id_clone,
                "window_id": win_clone.as_ref().map(|w| &w.window_id),
                "ruler": rendered.ruler,
                "step_px": rendered.step_px,
                "zoom": rendered.zoom,
                "crop": [rendered.crop.x, rendered.crop.y, rendered.crop.width, rendered.crop.height],
                "orig_width": rendered.orig_width,
                "orig_height": rendered.orig_height,
                "ruler_margin": if rendered.ruler {
                    json!({"left": ruler::RULER_LEFT, "top": ruler::RULER_TOP})
                } else {
                    json!({"left": 0, "top": 0})
                },
            });
            let artifact = visual_artifacts::save(&root_owned, &context, meta, &rendered.png_bytes)?;
            Ok(json!({
                "ok": true,
                "snapshot_id": snapshot_id,
                "artifact_id": artifact["artifact_id"],
                "window_id": win_clone.as_ref().map(|w| &w.window_id),
                "window_rect": win_clone.as_ref().map(|w| json!({"x": w.x, "y": w.y, "width": w.width, "height": w.height})),
                "width": rendered.orig_width,
                "height": rendered.orig_height,
                "image_width": rendered.image_width,
                "image_height": rendered.image_height,
                "crop": [rendered.crop.x, rendered.crop.y, rendered.crop.width, rendered.crop.height],
                "zoom": rendered.zoom,
                "ruler": rendered.ruler,
                "step_px": rendered.step_px,
                "visual_artifact": artifact,
            }))
        })
        .await?
    }

    async fn resolve_live_window(
        &self,
        window_id: Option<&str>,
        require_active: bool,
    ) -> Result<Window> {
        guard::window(&self.backend.windows().await?, window_id, require_active)
    }

    async fn ensure_focused(
        &self,
        window_id: Option<&str>,
        auto_focus: bool,
        cancel: &CancellationToken,
    ) -> Result<Window> {
        let windows = self.backend.windows().await?;
        let current = match window_id {
            Some(id) => guard::focus_window(&windows, id)?,
            None => guard::window(&windows, None, true)?,
        };
        if current.active && current.visible {
            return Ok(current);
        }
        if !auto_focus {
            return Err(fault(
                "WINDOW_UNAVAILABLE",
                "target window is not foreground; set auto_focus:true or add a focus step",
            ));
        }
        let target = self.backend.focus_target(&current.window_id).await?;
        self.backend.focus(&target, cancel).await?;
        let mut last_err = None;
        for delay_ms in [40u64, 50, 60, 60] {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            guard::cancelled(cancel)?;
            let refreshed = self.backend.windows().await?;
            match guard::window(&refreshed, Some(&current.window_id), true) {
                Ok(win) => return Ok(win),
                Err(err) => last_err = Some(err),
            }
        }
        Err(last_err.unwrap_or_else(|| {
            fault(
                "WINDOW_UNAVAILABLE",
                "target window did not become active after focus",
            )
        }))
    }

    async fn locate_stored_anchor(
        &self,
        anchor: &StoredAnchor,
        live_window: &Window,
        live_raw: Option<Arc<vision_match::RawCapture>>,
        opts: vision_match::MatchOptions,
    ) -> Result<(vision_match::MatchResult, Arc<vision_match::RawCapture>)> {
        if live_window.window_id == anchor.window_id
            && (live_window.pid != anchor.pid || live_window.app_class != anchor.app_class)
        {
            return Err(fault(
                "WINDOW_CHANGED",
                format!(
                    "window '{}' identity changed since anchor '{}' was pinned",
                    anchor.window_id, anchor.id
                ),
            ));
        }
        let raw = match live_raw {
            Some(r) => r,
            None => self.capture_raw(Some(live_window)).await?,
        };
        let (exp_x, exp_y) = anchor.edge.predict(anchor.edge_offset, raw.width, raw.height);
        let patch = anchor.patch.clone();
        let raw_clone = raw.clone();
        let m = tokio::task::spawn_blocking(move || {
            vision_match::locate_patch(&raw_clone, &patch, exp_x, exp_y, opts)
        })
        .await?;
        Ok((m, raw))
    }

    fn parse_match_options(args: &Value) -> vision_match::MatchOptions {
        vision_match::MatchOptions {
            min_score: args["min_score"]
                .as_f64()
                .map(|v| (v as f32).clamp(0.4, 0.99))
                .unwrap_or(vision_match::DEFAULT_MIN_SCORE),
            search_radius: args["search_radius"]
                .as_u64()
                .map(|v| v.clamp(24, 2000) as u32)
                .unwrap_or(vision_match::DEFAULT_SEARCH_RADIUS),
            full_window: args["full_window"].as_bool().unwrap_or(false),
            multi_scale: args["multi_scale"].as_bool().unwrap_or(true),
            allow_theme_shift: args["allow_theme_shift"].as_bool().unwrap_or(false),
        }
    }

    /// Resolve a step's window-relative `(rx, ry)` coordinate using one of three modes:
    /// 1. `anchor`: locate pinned target button patch in live window (verifies & drift-corrects)
    /// 2. `landmark` + `offset_x/y`: locate distinctive nearby icon, then apply DPI-scaled relative offset
    /// 3. Direct `(x, y)` + optional `verify_snapshot`: live window-relative coordinate,
    ///    optionally auto-slicing a verify patch from `verify_snapshot` to track drift & guard against occlusion.
    async fn resolve_step_point(
        &self,
        scope: &ScopeKey,
        live_window: &Window,
        step: &Value,
    ) -> Result<(i32, i32, Value)> {
        let match_opts = Self::parse_match_options(step);

        if let Some(anchor_id) = guard::optional_key(step, "anchor")? {
            let anchor = self.get_anchor(scope, anchor_id)?;
            let (m, _) = self
                .locate_stored_anchor(&anchor, live_window, None, match_opts)
                .await?;
            if !m.found {
                return Err(fault(
                    "ANCHOR_NOT_FOUND",
                    format!(
                        "anchor '{anchor_id}' not matched on live window (score={:.3} < min_score={:.3})",
                        m.score, match_opts.min_score
                    ),
                ));
            }
            let ox = step["offset_x"].as_i64().unwrap_or(0) as i32;
            let oy = step["offset_y"].as_i64().unwrap_or(0) as i32;
            let scaled_ox = ((ox as f32) * m.scale).round() as i32;
            let scaled_oy = ((oy as f32) * m.scale).round() as i32;
            let rx = m.x as i32 + scaled_ox;
            let ry = m.y as i32 + scaled_oy;
            let meta = json!({
                "mode": "anchor",
                "anchor_id": anchor_id,
                "score": (m.score * 1000.0).round() / 1000.0,
                "rgb_cosine": (m.rgb_cosine * 1000.0).round() / 1000.0,
                "grad_cosine": (m.grad_cosine * 1000.0).round() / 1000.0,
                "scale": (m.scale * 1000.0).round() / 1000.0,
                "matched_x": m.x,
                "matched_y": m.y,
                "dx": m.x as i32 - anchor.orig_x as i32,
                "dy": m.y as i32 - anchor.orig_y as i32,
                "x": rx,
                "y": ry,
            });
            return Ok((rx, ry, meta));
        }

        if let Some(landmark_id) = guard::optional_key(step, "landmark")? {
            let landmark = self.get_anchor(scope, landmark_id)?;
            let (m, _) = self
                .locate_stored_anchor(&landmark, live_window, None, match_opts)
                .await?;
            if !m.found {
                return Err(fault(
                    "ANCHOR_NOT_FOUND",
                    format!(
                        "landmark '{landmark_id}' not matched on live window (score={:.3} < min_score={:.3})",
                        m.score, match_opts.min_score
                    ),
                ));
            }
            let ox = step["offset_x"]
                .as_i64()
                .ok_or_else(|| fault("INVALID_ARGUMENT", "landmark targeting requires integer offset_x"))?
                as i32;
            let oy = step["offset_y"]
                .as_i64()
                .ok_or_else(|| fault("INVALID_ARGUMENT", "landmark targeting requires integer offset_y"))?
                as i32;
            // Automatically scale relative landmark offset when matched across a different DPI monitor!
            let scaled_ox = ((ox as f32) * m.scale).round() as i32;
            let scaled_oy = ((oy as f32) * m.scale).round() as i32;
            let rx = m.x as i32 + scaled_ox;
            let ry = m.y as i32 + scaled_oy;
            let meta = json!({
                "mode": "landmark",
                "landmark_id": landmark_id,
                "score": (m.score * 1000.0).round() / 1000.0,
                "rgb_cosine": (m.rgb_cosine * 1000.0).round() / 1000.0,
                "grad_cosine": (m.grad_cosine * 1000.0).round() / 1000.0,
                "scale": (m.scale * 1000.0).round() / 1000.0,
                "landmark_x": m.x,
                "landmark_y": m.y,
                "dx": m.x as i32 - landmark.orig_x as i32,
                "dy": m.y as i32 - landmark.orig_y as i32,
                "x": rx,
                "y": ry,
            });
            return Ok((rx, ry, meta));
        }

        let x = step["x"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| fault("INVALID_ARGUMENT", "step requires (x, y), anchor, or landmark"))?;
        let y = step["y"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| fault("INVALID_ARGUMENT", "step requires (x, y), anchor, or landmark"))?;

        if let Some(snap_id) = guard::optional_key(step, "verify_snapshot")? {
            let snap = self.get_snapshot(scope, snap_id)?;
            let pw = step["patch_width"]
                .as_u64()
                .map(|v| v as u32)
                .unwrap_or(vision_match::DEFAULT_PATCH_W);
            let ph = step["patch_height"]
                .as_u64()
                .map(|v| v as u32)
                .unwrap_or(vision_match::DEFAULT_PATCH_H);
            ensure!(x >= 0 && y >= 0, "verify_snapshot coordinates must be non-negative");
            let orig_x = x as u32;
            let orig_y = y as u32;
            let patch = vision_match::extract_patch(&snap.raw, orig_x, orig_y, pw, ph)
                .map_err(|e| fault("COORDINATE_OUT_OF_BOUNDS", e.to_string()))?;
            let edge = vision_match::AnchorEdge::auto_for(orig_x, orig_y, snap.raw.width, snap.raw.height);
            let edge_offset = edge.edge_offset(orig_x, orig_y, snap.raw.width, snap.raw.height);
            let live_raw = self.capture_raw(Some(live_window)).await?;
            let (exp_x, exp_y) = edge.predict(edge_offset, live_raw.width, live_raw.height);
            let live_clone = live_raw.clone();
            let m = tokio::task::spawn_blocking(move || {
                vision_match::locate_patch(&live_clone, &patch, exp_x, exp_y, match_opts)
            })
            .await?;
            if !m.found {
                return Err(fault(
                    "ANCHOR_NOT_FOUND",
                    format!(
                        "verify_snapshot '{snap_id}' patch at ({x},{y}) not matched on live window (score={:.3} < min_score={:.3})",
                        m.score, match_opts.min_score
                    ),
                ));
            }
            let rx = m.x as i32;
            let ry = m.y as i32;
            return Ok((
                rx,
                ry,
                json!({
                    "mode": "verified_coords",
                    "verify_snapshot": snap_id,
                    "score": (m.score * 1000.0).round() / 1000.0,
                    "rgb_cosine": (m.rgb_cosine * 1000.0).round() / 1000.0,
                    "grad_cosine": (m.grad_cosine * 1000.0).round() / 1000.0,
                    "scale": (m.scale * 1000.0).round() / 1000.0,
                    "dx": rx - x,
                    "dy": ry - y,
                    "x": rx,
                    "y": ry,
                }),
            ));
        }

        Ok((x, y, json!({"mode": "relative_coords", "x": x, "y": y})))
    }

    async fn execute(&self, root: &Path, task: &Task, name: &str, args: &Value) -> Result<Value> {
        guard::cancelled(&task.cancel)?;
        let scope = ScopeKey::current(root, task);
        let window_id = guard::optional_id(args)?;

        match name {
            "desktop__list_windows" => {
                let mut windows = self.backend.windows().await?;
                if let Some(q) = args["query"].as_str().map(str::trim).filter(|q| !q.is_empty()) {
                    let needle = q.to_ascii_lowercase();
                    windows.retain(|w| {
                        w.title.to_ascii_lowercase().contains(&needle)
                            || w.app_class.to_ascii_lowercase().contains(&needle)
                    });
                }
                return Ok(json!({"ok": true, "windows": windows}));
            }
            "desktop__capture" => {
                let window = if window_id.is_some() {
                    Some(self.resolve_live_window(window_id, false).await?)
                } else {
                    None
                };
                let opts = ruler::RenderOptions {
                    crop: guard::optional_crop(args, "crop")?,
                    zoom: args["zoom"].as_u64().map(|v| v.clamp(1, 4) as u32).unwrap_or(1),
                    ruler: args["ruler"].as_bool().unwrap_or(true),
                    step_px: args["step_px"].as_u64().map(|v| v.clamp(10, 500) as u32),
                };
                return self
                    .capture_and_render(root, task, &scope, window, opts, "desktop.capture")
                    .await;
            }
            "desktop__pin_anchor" => {
                let snap = if let Some(snap_id) = guard::optional_key(args, "snapshot_id")? {
                    self.get_snapshot(&scope, snap_id)?
                } else {
                    let id = window_id.ok_or_else(|| {
                        fault(
                            "INVALID_ARGUMENT",
                            "pin_anchor requires snapshot_id or window_id",
                        )
                    })?;
                    let win = self.resolve_live_window(Some(id), false).await?;
                    let raw = self.capture_raw(Some(&win)).await?;
                    let sid = self.store_snapshot(scope.clone(), Some(win.clone()), raw.clone());
                    StoredSnapshot {
                        id: sid,
                        scope: scope.clone(),
                        window: Some(win),
                        raw,
                        expires: Instant::now() + SNAPSHOT_TTL,
                    }
                };
                let win = snap.window.clone().ok_or_else(|| {
                    fault(
                        "INVALID_ARGUMENT",
                        "pin_anchor requires a window capture (provide window_id to desktop.capture)",
                    )
                })?;
                let x = args["x"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| fault("INVALID_ARGUMENT", "x must be a non-negative integer"))?;
                let y = args["y"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| fault("INVALID_ARGUMENT", "y must be a non-negative integer"))?;
                let pw = args["width"]
                    .as_u64()
                    .map(|v| v as u32)
                    .unwrap_or(vision_match::DEFAULT_PATCH_W);
                let ph = args["height"]
                    .as_u64()
                    .map(|v| v as u32)
                    .unwrap_or(vision_match::DEFAULT_PATCH_H);
                let patch = Arc::new(
                    vision_match::extract_patch(&snap.raw, x, y, pw, ph)
                        .map_err(|e| fault("COORDINATE_OUT_OF_BOUNDS", e.to_string()))?,
                );
                let edge = match args["edge"].as_str() {
                    Some(s) => vision_match::AnchorEdge::parse(s).ok_or_else(|| {
                        fault(
                            "INVALID_ARGUMENT",
                            "edge must be one of top_left, top_right, bottom_left, bottom_right",
                        )
                    })?,
                    None => vision_match::AnchorEdge::auto_for(x, y, snap.raw.width, snap.raw.height),
                };
                let edge_offset = edge.edge_offset(x, y, snap.raw.width, snap.raw.height);
                let anchor_id = match guard::optional_key(args, "name")? {
                    Some(custom) => custom.to_owned(),
                    None => format!("anchor-{}", visual_artifacts::new_id()),
                };
                let contrast = (patch.contrast_score() * 1000.0).round() / 1000.0;
                let low_contrast = patch.is_low_contrast();
                let (actual_w, actual_h) = (patch.width, patch.height);
                self.store_anchor(StoredAnchor {
                    id: anchor_id.clone(),
                    scope,
                    window_id: win.window_id.clone(),
                    app_class: win.app_class.clone(),
                    pid: win.pid,
                    orig_window_w: snap.raw.width,
                    orig_window_h: snap.raw.height,
                    orig_x: x,
                    orig_y: y,
                    edge,
                    edge_offset,
                    patch,
                    expires: Instant::now() + ANCHOR_TTL,
                });
                let mut res = json!({
                    "ok": true,
                    "anchor_id": anchor_id,
                    "window_id": win.window_id,
                    "x": x,
                    "y": y,
                    "patch_width": actual_w,
                    "patch_height": actual_h,
                    "edge": edge,
                    "contrast_score": contrast,
                });
                if low_contrast {
                    res["warning"] = json!("Low-contrast patch (flat area); consider pinning a distinctive nearby icon as a landmark and using offset_x/offset_y.");
                }
                return Ok(res);
            }
            "desktop__locate_anchor" => {
                let anchor_id = guard::optional_key(args, "anchor_id")?
                    .ok_or_else(|| fault("INVALID_ARGUMENT", "anchor_id is required"))?;
                let anchor = self.get_anchor(&scope, anchor_id)?;
                let target_win_id = window_id.unwrap_or(&anchor.window_id);
                let live_window = self.resolve_live_window(Some(target_win_id), false).await?;
                let match_opts = Self::parse_match_options(args);
                let capture_on_miss = args["capture_on_miss"].as_bool().unwrap_or(false);

                let (m, live_raw) = self
                    .locate_stored_anchor(&anchor, &live_window, None, match_opts)
                    .await?;
                let mut out = json!({
                    "ok": true,
                    "found": m.found,
                    "anchor_id": anchor.id,
                    "window_id": live_window.window_id,
                    "score": (m.score * 1000.0).round() / 1000.0,
                    "rgb_cosine": (m.rgb_cosine * 1000.0).round() / 1000.0,
                    "grad_cosine": (m.grad_cosine * 1000.0).round() / 1000.0,
                    "scale": (m.scale * 1000.0).round() / 1000.0,
                    "x": m.x,
                    "y": m.y,
                    "dx": m.x as i32 - anchor.orig_x as i32,
                    "dy": m.y as i32 - anchor.orig_y as i32,
                    "window_rect": {
                        "x": live_window.x,
                        "y": live_window.y,
                        "width": live_window.width,
                        "height": live_window.height,
                    },
                    "window_resized": live_raw.width != anchor.orig_window_w || live_raw.height != anchor.orig_window_h,
                });
                if !m.found && capture_on_miss {
                    let diag = self
                        .capture_and_render(
                            root,
                            task,
                            &scope,
                            Some(live_window),
                            ruler::RenderOptions::default(),
                            "desktop.locate_anchor.miss",
                        )
                        .await?;
                    out["miss_snapshot_id"] = diag["snapshot_id"].clone();
                    out["miss_artifact_id"] = diag["artifact_id"].clone();
                }
                return Ok(out);
            }
            "desktop__clipboard_read" => {
                return Ok(json!({"ok": true, "text": self.backend.clipboard_read().await?}));
            }
            _ => {}
        }

        // Execution tools serialize through InputGate.
        let cancel = &task.cancel;
        let _input = self.input.acquire(cancel).await?;
        match name {
            "desktop__act" => self.execute_act(root, task, &scope, window_id, args, cancel).await,
            "desktop__clipboard_write" => {
                self.backend
                    .clipboard_write(guard::text(args, "text", 16384)?, cancel)
                    .await?;
                Ok(json!({"ok": true}))
            }
            "desktop__notify" => {
                self.backend
                    .notify(
                        guard::text(args, "title", 128)?,
                        guard::text(args, "body", 1024)?,
                        cancel,
                    )
                    .await?;
                Ok(json!({"ok": true}))
            }
            "desktop__open_app" => {
                self.backend
                    .open(
                        &guard::open_target(guard::text(args, "target", 2048)?)?,
                        cancel,
                    )
                    .await?;
                Ok(json!({"ok": true}))
            }
            _ => Err(fault("INVALID_ARGUMENT", "unknown desktop method")),
        }
    }

    async fn execute_act(
        &self,
        root: &Path,
        task: &Task,
        scope: &ScopeKey,
        window_id: Option<&str>,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        let actions = args["actions"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= MAX_ACT_STEPS)
            .ok_or_else(|| {
                fault(
                    "INVALID_ARGUMENT",
                    format!("actions must be an array of 1..={MAX_ACT_STEPS} steps"),
                )
            })?;
        let auto_focus = args["auto_focus"].as_bool().unwrap_or(true);
        let restore_cursor = args["restore_cursor"].as_bool().unwrap_or(false);
        let capture_on_failure = args["capture_on_failure"].as_bool().unwrap_or(true);

        let saved_cursor = if restore_cursor {
            self.backend.cursor_position().await.ok().flatten()
        } else {
            None
        };

        let mut results = Vec::with_capacity(actions.len());
        let mut last_baseline: Option<Arc<vision_match::RawCapture>> = None;

        for (idx, step) in actions.iter().enumerate() {
            if let Err(err) = guard::cancelled(cancel) {
                if let Some(pt) = saved_cursor {
                    let _ = self.backend.restore_cursor(pt).await;
                }
                return Err(err);
            }
            let op = step["op"]
                .as_str()
                .ok_or_else(|| fault("INVALID_ARGUMENT", format!("actions[{idx}].op is required")))?;

            // Capture baseline right before a mutating op if the next op is `wait_change`.
            let next_is_wait_change = actions
                .get(idx + 1)
                .and_then(|s| s["op"].as_str())
                == Some("wait_change");
            if next_is_wait_change
                && matches!(
                    op,
                    "click" | "double_click" | "right_click" | "drag" | "scroll" | "type" | "keys"
                )
                && let Ok(win) = self.resolve_live_window(window_id, false).await
            {
                last_baseline = self.capture_raw(Some(&win)).await.ok();
            }

            let step_res: Result<Value> = async {
                match op {
                    "focus" => {
                        let id = window_id
                            .or(guard::optional_id(step)?)
                            .ok_or_else(|| fault("INVALID_ARGUMENT", "focus step requires window_id"))?;
                        let target = self.backend.focus_target(id).await?;
                        self.backend.focus(&target, cancel).await?;
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        Ok(json!({"step": idx, "op": op, "ok": true, "window_id": id}))
                    }
                    "click" | "double_click" | "right_click" | "move" | "drag" | "scroll" => {
                        let live = self.ensure_focused(window_id, auto_focus, cancel).await?;
                        let (rx, ry, meta) = self.resolve_step_point(scope, &live, step).await?;
                        let start = guard::rel_to_screen(&live, rx, ry)?;
                        let pointer = match op {
                            "click" => Pointer::Click(1),
                            "right_click" => Pointer::Click(3),
                            "double_click" => Pointer::DoubleClick,
                            "move" => Pointer::Move,
                            "scroll" => {
                                let delta = step["delta_y"]
                                    .as_i64()
                                    .filter(|n| *n != 0 && n.unsigned_abs() <= 600)
                                    .ok_or_else(|| {
                                        fault(
                                            "INVALID_ARGUMENT",
                                            "scroll requires nonzero delta_y between -600 and 600",
                                        )
                                    })? as i32;
                                Pointer::Scroll(delta)
                            }
                            "drag" => {
                                let to_x = step["to_x"]
                                    .as_i64()
                                    .and_then(|n| i32::try_from(n).ok())
                                    .ok_or_else(|| fault("INVALID_ARGUMENT", "drag requires integer to_x"))?;
                                let to_y = step["to_y"]
                                    .as_i64()
                                    .and_then(|n| i32::try_from(n).ok())
                                    .ok_or_else(|| fault("INVALID_ARGUMENT", "drag requires integer to_y"))?;
                                let end = guard::rel_to_screen(&live, to_x, to_y)?;
                                Pointer::Drag(end)
                            }
                            _ => unreachable!(),
                        };
                        if let Err(err) = self.backend.mouse(&live, start, pointer, cancel).await {
                            if auto_focus && err.to_string().contains("WINDOW_CHANGED") {
                                // Cross-platform single auto-retry (Windows & Linux/macOS):
                                // re-focus and re-read live geometry if a transient focus/layout
                                // shift happened right before the click.
                                let live_retry =
                                    self.ensure_focused(window_id, true, cancel).await?;
                                let (rx2, ry2, meta2) =
                                    self.resolve_step_point(scope, &live_retry, step).await?;
                                let start2 = guard::rel_to_screen(&live_retry, rx2, ry2)?;
                                let pointer2 = match op {
                                    "drag" => {
                                        let to_x = step["to_x"]
                                            .as_i64()
                                            .and_then(|n| i32::try_from(n).ok())
                                            .ok_or_else(|| {
                                                fault("INVALID_ARGUMENT", "drag requires integer to_x")
                                            })?;
                                        let to_y = step["to_y"]
                                            .as_i64()
                                            .and_then(|n| i32::try_from(n).ok())
                                            .ok_or_else(|| {
                                                fault("INVALID_ARGUMENT", "drag requires integer to_y")
                                            })?;
                                        Pointer::Drag(guard::rel_to_screen(&live_retry, to_x, to_y)?)
                                    }
                                    _ => pointer,
                                };
                                self.backend.mouse(&live_retry, start2, pointer2, cancel).await?;
                                return Ok(json!({"step": idx, "op": op, "ok": true, "target": meta2, "retried": true}));
                            }
                            return Err(err);
                        }
                        Ok(json!({"step": idx, "op": op, "ok": true, "target": meta}))
                    }
                    "type" => {
                        let live = self.ensure_focused(window_id, auto_focus, cancel).await?;
                        let paste = step["paste"].as_bool().unwrap_or(false);
                        if paste {
                            let text = guard::text(step, "text", 4096)?;
                            if text.is_empty() {
                                return Err(fault("INVALID_ARGUMENT", "type text must be nonempty"));
                            }
                            let prev_clip = self.backend.clipboard_read().await.ok();
                            self.backend.clipboard_write(text, cancel).await?;
                            tokio::time::sleep(Duration::from_millis(30)).await;
                            let chord = Keyboard::Key {
                                modifiers: vec![if cfg!(target_os = "macos") { "meta" } else { "ctrl" }],
                                key: "v".into(),
                            };
                            self.backend.keyboard(&live, &chord, cancel).await?;
                            if let Some(prev) = prev_clip {
                                tokio::select! { biased;
                                    _ = cancel.cancelled() => return Err(fault("CANCELLED", "desktop task cancelled")),
                                    _ = tokio::time::sleep(Duration::from_millis(180)) => {}
                                }
                                let _ = self.backend.clipboard_write(&prev, cancel).await;
                            }
                            Ok(json!({"step": idx, "op": op, "ok": true, "paste": true, "chars": text.chars().count()}))
                        } else {
                            let input = guard::keyboard(step)?;
                            self.backend.keyboard(&live, &input, cancel).await?;
                            Ok(json!({"step": idx, "op": op, "ok": true, "paste": false}))
                        }
                    }
                    "keys" => {
                        let live = self.ensure_focused(window_id, auto_focus, cancel).await?;
                        let input = guard::keyboard(step)?;
                        self.backend.keyboard(&live, &input, cancel).await?;
                        Ok(json!({"step": idx, "op": op, "ok": true}))
                    }
                    "wait" => {
                        let ms = step["ms"]
                            .as_u64()
                            .filter(|&v| v <= 5000)
                            .ok_or_else(|| fault("INVALID_ARGUMENT", "wait ms must be 0..=5000"))?;
                        tokio::select! { biased;
                            _ = cancel.cancelled() => return Err(fault("CANCELLED", "desktop task cancelled")),
                            _ = tokio::time::sleep(Duration::from_millis(ms)) => {}
                        }
                        Ok(json!({"step": idx, "op": op, "ok": true, "ms": ms}))
                    }
                    "wait_change" => {
                        let timeout_ms = step["timeout_ms"].as_u64().unwrap_or(3000).clamp(50, 10_000);
                        let threshold = step["threshold"]
                            .as_f64()
                            .map(|v| (v as f32).clamp(0.001, 0.9))
                            .unwrap_or(0.02);
                        let rect = guard::optional_crop(step, "rect")?
                            .map(|c| [c.x, c.y, c.width, c.height]);
                        let live = self.resolve_live_window(window_id, false).await?;
                        let before = match last_baseline.take() {
                            Some(b) => b,
                            None => self.capture_raw(Some(&live)).await?,
                        };
                        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
                        let (changed, last_diff) = loop {
                            guard::cancelled(cancel)?;
                            let live_now = self.resolve_live_window(window_id, false).await?;
                            let after = self.capture_raw(Some(&live_now)).await?;
                            let diff = vision_match::region_diff_ratio(&before, &after, rect);
                            if diff >= threshold {
                                break (true, diff);
                            }
                            if Instant::now() >= deadline {
                                break (false, diff);
                            }
                            tokio::select! { biased;
                                _ = cancel.cancelled() => return Err(fault("CANCELLED", "desktop task cancelled")),
                                _ = tokio::time::sleep(Duration::from_millis(60)) => {}
                            }
                        };
                        if !changed {
                            Err(fault(
                                "WAIT_TIMEOUT",
                                format!("region did not change within {timeout_ms}ms (diff={last_diff:.4} < {threshold:.4})"),
                            ))
                        } else {
                            Ok(json!({"step": idx, "op": op, "ok": true, "diff": (last_diff * 10000.0).round() / 10000.0}))
                        }
                    }
                    "wait_anchor" => {
                        let anchor_id = guard::optional_key(step, "anchor")?
                            .ok_or_else(|| fault("INVALID_ARGUMENT", "wait_anchor requires anchor"))?;
                        let anchor = self.get_anchor(scope, anchor_id)?;
                        let timeout_ms = step["timeout_ms"].as_u64().unwrap_or(3000).clamp(50, 10_000);
                        let match_opts = Self::parse_match_options(step);
                        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
                        let m = loop {
                            guard::cancelled(cancel)?;
                            let live_now = self
                                .resolve_live_window(Some(window_id.unwrap_or(&anchor.window_id)), false)
                                .await?;
                            let (m, _) = self
                                .locate_stored_anchor(&anchor, &live_now, None, match_opts)
                                .await?;
                            if m.found || Instant::now() >= deadline {
                                break m;
                            }
                            tokio::select! { biased;
                                _ = cancel.cancelled() => return Err(fault("CANCELLED", "desktop task cancelled")),
                                _ = tokio::time::sleep(Duration::from_millis(60)) => {}
                            }
                        };
                        if !m.found {
                            Err(fault(
                                "WAIT_TIMEOUT",
                                format!("anchor '{anchor_id}' did not appear within {timeout_ms}ms (best_score={:.3})", m.score),
                            ))
                        } else {
                            Ok(json!({
                                "step": idx,
                                "op": op,
                                "ok": true,
                                "anchor_id": anchor_id,
                                "score": (m.score * 1000.0).round() / 1000.0,
                                "scale": (m.scale * 1000.0).round() / 1000.0,
                                "x": m.x,
                                "y": m.y,
                            }))
                        }
                    }
                    "capture" => {
                        let win = if window_id.is_some() {
                            Some(self.resolve_live_window(window_id, false).await?)
                        } else {
                            None
                        };
                        let opts = ruler::RenderOptions {
                            crop: guard::optional_crop(step, "crop")?,
                            zoom: step["zoom"].as_u64().map(|v| v.clamp(1, 4) as u32).unwrap_or(1),
                            ruler: step["ruler"].as_bool().unwrap_or(true),
                            step_px: step["step_px"].as_u64().map(|v| v.clamp(10, 500) as u32),
                        };
                        let cap = self
                            .capture_and_render(root, task, scope, win, opts, "desktop.act.capture")
                            .await?;
                        Ok(json!({
                            "step": idx,
                            "op": op,
                            "ok": true,
                            "snapshot_id": cap["snapshot_id"],
                            "artifact_id": cap["artifact_id"],
                            "width": cap["width"],
                            "height": cap["height"],
                        }))
                    }
                    _ => Err(fault("INVALID_ARGUMENT", format!("unknown desktop.act op '{op}'"))),
                }
            }
            .await;

            match step_res {
                Ok(val) => {
                    results.push(val);
                    // Micro-pace between mutating steps so the target app processes events cleanly.
                    if idx + 1 < actions.len()
                        && matches!(
                            op,
                            "click" | "double_click" | "right_click" | "drag" | "scroll" | "type" | "keys"
                        )
                    {
                        tokio::select! { biased;
                            _ = cancel.cancelled() => {
                                if let Some(pt) = saved_cursor {
                                    let _ = self.backend.restore_cursor(pt).await;
                                }
                                return Err(fault("CANCELLED", "desktop task cancelled"));
                            }
                            _ = tokio::time::sleep(Duration::from_millis(25)) => {}
                        }
                    }
                }
                Err(err) => {
                    if let Some(pt) = saved_cursor {
                        let _ = self.backend.restore_cursor(pt).await;
                    }
                    // If it's a cancellation or non-Fault error, bubble up directly.
                    let fault_err = match err.downcast::<Fault>() {
                        Ok(f) if f.code == "CANCELLED" => return Err(f.into()),
                        Ok(f) => f,
                        Err(other) => return Err(other),
                    };
                    let mut out = json!({
                        "ok": false,
                        "error_code": fault_err.code,
                        "reason": fault_err.message,
                        "failed_step": idx,
                        "failed_op": op,
                        "completed_steps": results.len(),
                        "results": results,
                    });
                    if capture_on_failure
                        && fault_err.code != "SENSITIVE_WINDOW"
                        && let Ok(win) = self.resolve_live_window(window_id, false).await
                        && let Ok(diag) = self
                            .capture_and_render(
                                root,
                                task,
                                scope,
                                Some(win),
                                ruler::RenderOptions::default(),
                                "desktop.act.failure",
                            )
                            .await
                    {
                        out["failure_snapshot_id"] = diag["snapshot_id"].clone();
                        out["failure_artifact_id"] = diag["artifact_id"].clone();
                    }
                    return Ok(out);
                }
            }
        }

        if let Some(pt) = saved_cursor {
            let _ = self.backend.restore_cursor(pt).await;
        }
        Ok(json!({
            "ok": true,
            "completed_steps": results.len(),
            "results": results,
        }))
    }
}

fn with_backend<B: DesktopBackend>(backend: B) -> Result<Package> {
    let desktop = Arc::new(Desktop::new(backend));
    let on_unmount = {
        let desktop = desktop.clone();
        Arc::new(move || desktop.backend.stop())
    };
    let definitions: Vec<Value> = serde_json::from_str(include_str!("tools.json"))?;
    let mut tools = BTreeMap::new();
    for definition in definitions {
        let name = definition["name"]
            .as_str()
            .context("desktop tool name missing")?
            .to_owned();
        let permission = permission(&name).context("desktop tool has no permission policy")?;
        let desktop = desktop.clone();
        let handler: super::ToolHandler = Arc::new(move |workspace, name, args| {
            let desktop = desktop.clone();
            Box::pin(async move {
                let task = TASK.try_with(|task| Task { visual: task.visual.clone(), cancel: task.cancel.clone() })
                    .context("DESKTOP_TASK_REQUIRED: desktop tools require an Agent task and its permission policy")?;
                let result = desktop.execute(workspace.root(), &task, &name, &args).await;
                match result {
                    Ok(output) => Ok(output),
                    Err(error) => failure(error),
                }
            })
        });
        tools.insert(
            name,
            NativeTool {
                definition,
                permission,
                handler,
            },
        );
    }
    let root = crate::resources::root();
    crate::server::skill_packages::load_builtin(
        &root.join("src/server/builtin_plugins/desktop"),
        Arc::new(NativeContributions {
            tools,
            frontend_entries: vec![],
            on_unmount: Some(on_unmount),
        }),
    )
}

pub(super) fn package() -> Result<Package> {
    #[cfg(target_os = "linux")]
    return with_backend(linux::Linux::default());
    #[cfg(target_os = "windows")]
    return with_backend(windows::Windows);
    #[cfg(target_os = "macos")]
    return with_backend(macos::MacOS);
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    return with_backend(Unsupported);
}
