//! The user preference is separate from the expiring startup circuit breaker.
//! Never probe from headless sessions or treat an idle update loop as a GPU hang.
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};

const PROBE: &str = "gpu-probe.state";
const PREF: &str = "renderer-mode.json";
const RETRY: &str = "QUICKAGENT_RENDER_RETRY";
const COOLDOWN: u64 = 24 * 3600;
static STARTUP: OnceLock<Startup> = OnceLock::new();
static FINISHED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Auto,
    Gpu,
    Cpu,
}

#[derive(Clone, Debug, Default)]
pub struct Graphics {
    pub mode: Mode,
    pub backend: String,
    pub adapter: String,
    pub reason: Option<String>,
    pub external: bool,
    pub restart: bool,
    pub first_frame: bool,
    pub paused: bool,
}

impl Graphics {
    pub fn current() -> Self {
        let Some(start) = STARTUP.get() else {
            return Self::default();
        };
        Self {
            mode: start.mode,
            reason: start.failure.as_ref().map(|f| f.reason.clone()),
            external: start.external,
            ..Self::default()
        }
    }

    pub fn software(&self) -> bool {
        self.backend == "tiny-skia" || self.adapter == "CPU"
    }

    pub fn set_mode(&mut self, dir: &Path, mode: Mode) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        // Re-selecting Auto is an explicit request to retry, even during cooldown.
        if mode != Mode::Cpu {
            match std::fs::remove_file(dir.join(PROBE)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        std::fs::write(dir.join(PREF), serde_json::to_vec(&mode)?)?;
        self.mode = mode;
        self.restart = true;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Failure {
    build: String,
    time: u64,
    reason: String,
    // Skip only DX12 on the next attempt if Vulkan hasn't failed.
    try_vulkan: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn build_id() -> String {
    // Desktop package version alone is not bumped for every installer release.
    let stamp = std::env::current_exe()
        .and_then(std::fs::metadata)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    format!("{}:{}", env!("CARGO_PKG_VERSION"), stamp.as_secs())
}

fn recent(bytes: &[u8], build: &str, time: u64) -> Option<Failure> {
    // Old plain-text pending/fallback markers had no expiry. Re-probe them once.
    let f: Failure = serde_json::from_slice(bytes).ok()?;
    (f.build == build && time.checked_sub(f.time)? < COOLDOWN).then_some(f)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    External,
    Native,
    Dx12,
    Vulkan,
    Software,
}

fn choose(
    windows: bool,
    mode: Mode,
    external: bool,
    retry: Option<&str>,
    saved: Option<&Failure>,
) -> Target {
    if external {
        return Target::External;
    }
    if mode == Mode::Cpu || retry == Some("cpu") {
        return Target::Software;
    }
    if windows && retry == Some("vulkan") {
        return Target::Vulkan;
    }
    if mode == Mode::Auto
        && let Some(f) = saved
    {
        return if windows && f.try_vulkan {
            Target::Vulkan
        } else {
            Target::Software
        };
    }
    if windows {
        Target::Dx12
    } else {
        Target::Native
    }
}

struct Startup {
    mode: Mode,
    target: Target,
    external: bool,
    failure: Option<Failure>,
}

fn record(dir: &Path, reason: &str, try_vulkan: bool) {
    let failure = Failure {
        build: build_id(),
        time: now(),
        reason: reason.into(),
        try_vulkan,
    };
    save_failure(dir, &failure);
}

fn save_failure(dir: &Path, failure: &Failure) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(data) = serde_json::to_vec(failure) {
        let _ = std::fs::write(dir.join(PROBE), data);
    }
}

pub(crate) fn prepare_gui_backend(dir: &Path) {
    let mode = std::fs::read(dir.join(PREF))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let failure = std::fs::read(dir.join(PROBE))
        .ok()
        .and_then(|b| recent(&b, &build_id(), now()));
    let external = ["ICED_BACKEND", "WGPU_BACKEND"]
        .iter()
        .any(|k| std::env::var(k).is_ok_and(|v| !v.trim().is_empty()));
    let retry = std::env::var(RETRY).ok();
    let target = choose(
        cfg!(windows),
        mode,
        external,
        retry.as_deref(),
        failure.as_ref(),
    );
    let failure = failure.filter(|_| {
        !external && mode != Mode::Cpu && matches!(target, Target::Software | Target::Vulkan)
    });
    let _ = STARTUP.set(Startup {
        mode,
        target,
        external,
        failure,
    });
    // SAFETY: main calls us before starting the application or any worker threads.
    unsafe {
        std::env::remove_var(RETRY);
        match target {
            Target::Software => std::env::set_var("ICED_BACKEND", "tiny-skia"),
            Target::Dx12 | Target::Vulkan => {
                // Surface an init error instead of iced silently choosing CPU before Vulkan.
                std::env::set_var("ICED_BACKEND", "wgpu");
                std::env::set_var(
                    "WGPU_BACKEND",
                    if target == Target::Dx12 {
                        "dx12"
                    } else {
                        "vulkan"
                    },
                );
            }
            // Native wgpu adapter selection (Metal on macOS, Vulkan/GL on Linux),
            // with iced's own tiny-skia fallback on adapter creation failure.
            Target::Native | Target::External => {}
        }
    }
    #[cfg(windows)]
    if matches!(target, Target::Dx12 | Target::Vulkan) {
        record(
            dir,
            &format!("{target:?} 上次启动中断"),
            target == Target::Dx12,
        );
        let dir = dir.to_owned();
        let _ = std::thread::Builder::new()
            .name("gpu-startup-watchdog".into())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(15));
                if recover(&dir, "首帧超时（15 秒）") {
                    std::process::exit(0);
                }
            });
    }
}

/// Do not inherit our own process-local overrides on an in-app restart.
pub(crate) fn reset_command(cmd: &mut std::process::Command) {
    if STARTUP.get().is_some_and(|s| !s.external) {
        cmd.env_remove("ICED_BACKEND")
            .env_remove("WGPU_BACKEND")
            .env_remove(RETRY);
    }
}

/// A redraw notification reaches update on the UI loop, not during construction of view().
pub(crate) fn first_frame(dir: &Path) {
    if FINISHED.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Some(start) = STARTUP.get() {
        match start.target {
            Target::Dx12 | Target::Native => {
                let _ = std::fs::remove_file(dir.join(PROBE));
            }
            Target::Vulkan => {
                // Restore the original DX12 failure, not a new 24h window per launch.
                if let Some(failure) = &start.failure {
                    save_failure(dir, failure);
                } else {
                    record(dir, "DX12 不可用", true);
                }
            }
            Target::Software | Target::External => {}
        }
    }
}

pub(crate) fn detected(dir: &Path, graphics: &mut Graphics) {
    if STARTUP.get().is_some_and(|s| s.target == Target::Native)
        && graphics.software()
        && !graphics.restart
    {
        let reason = "wgpu 未能初始化，已使用软件渲染";
        record(dir, reason, false);
        graphics.reason = Some(reason.into());
    }
}

#[cfg(windows)]
pub(crate) fn recover(dir: &Path, reason: &str) -> bool {
    use std::os::windows::process::CommandExt;
    let Some(start) = STARTUP.get() else {
        return false;
    };
    let next = match start.target {
        Target::Dx12 => "vulkan",
        Target::Vulkan => "cpu",
        _ => return false,
    };
    if FINISHED.swap(true, Ordering::AcqRel) {
        return false;
    }
    let message = format!("{:?} {reason}", start.target);
    record(dir, &message, next == "vulkan");
    record_run_error(dir, &format!("{message}; retry={next}"));
    let result = std::env::current_exe().and_then(|exe| {
        let mut cmd = std::process::Command::new(exe);
        reset_command(&mut cmd);
        cmd.args(std::env::args_os().skip(1))
            .env(RETRY, next)
            .creation_flags(0x08000000)
            .spawn()
    });
    if let Err(err) = result {
        record_run_error(dir, &err);
        return false;
    }
    true
}

/// Persist any fatal error returned from `iced::application(...).run()` so GUI subsystem
/// builds on Windows never fail silently.
pub(crate) fn record_run_error(data_dir: &Path, err: &dyn std::fmt::Display) {
    let log_path = data_dir.join("iced-crash.log");
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        use std::io::Write;
        let _ = writeln!(file, "=== quickagent-iced run error ===\n{err}\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_and_expired_markers_do_not_lock_software() {
        for marker in ["pending\n", "fallback", "{bad"] {
            assert!(recent(marker.as_bytes(), "v1", 100).is_none());
        }
        let f = Failure {
            build: "v1".into(),
            time: 100,
            reason: "timeout".into(),
            try_vulkan: false,
        };
        let data = serde_json::to_vec(&f).unwrap();
        assert!(recent(&data, "v1", 100 + COOLDOWN - 1).is_some());
        assert!(recent(&data, "v1", 100 + COOLDOWN).is_none());
        assert!(recent(&data, "v2", 110).is_none());
        assert!(recent(&data, "v1", 90).is_none());
    }

    #[test]
    fn vulkan_success_does_not_extend_dx12_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let f = Failure {
            build: "test".into(),
            time: 42,
            reason: "dx12".into(),
            try_vulkan: true,
        };
        record(dir.path(), "Vulkan pending", false);
        save_failure(dir.path(), &f);
        let bytes = std::fs::read(dir.path().join(PROBE)).unwrap();
        assert_eq!(recent(&bytes, "test", 99).unwrap().time, 42);
        assert!(recent(&bytes, "test", 42 + COOLDOWN).is_none());
    }

    #[test]
    fn renderer_preferences_do_not_change_the_live_renderer() {
        let mut app = crate::QuickAgentApp::boot_headless(iced::Size::new(1280., 800.), 1.0);
        let _ = app.update(crate::state::Message::RendererDetected(
            "tiny-skia".into(),
            "CPU".into(),
        ));
        let _ = app.update(crate::state::Message::SetRenderer(Mode::Gpu));
        assert!(app.state.graphics.software());
        assert!(app.state.graphics.restart);
        let _ = app.update(crate::state::Message::WindowFocus(false));
        app.state.snow.set_enabled(true);
        let t = app.state.snow.elapsed;
        let _ = app.update(crate::state::Message::SnowTick);
        assert_eq!(app.state.snow.elapsed, t);
        let _ = app.update(crate::state::Message::WindowFocus(true));
        let _ = app.update(crate::state::Message::SnowTick);
        assert!(app.state.snow.elapsed > t);
    }

    #[test]
    fn windows_retries_are_bounded_and_overrides_win() {
        use Target::*;
        let mut f = Failure {
            build: String::new(),
            time: 0,
            reason: String::new(),
            try_vulkan: true,
        };
        assert_eq!(choose(true, Mode::Auto, false, None, None), Dx12);
        assert_eq!(choose(true, Mode::Auto, false, None, Some(&f)), Vulkan);
        f.try_vulkan = false;
        assert_eq!(choose(true, Mode::Auto, false, None, Some(&f)), Software);
        assert_eq!(choose(true, Mode::Gpu, false, None, Some(&f)), Dx12);
        assert_eq!(choose(true, Mode::Gpu, false, Some("vulkan"), None), Vulkan);
        assert_eq!(choose(true, Mode::Gpu, false, Some("cpu"), None), Software);
        assert_eq!(choose(true, Mode::Auto, true, None, Some(&f)), External);
    }

    #[test]
    fn mac_and_linux_keep_native_selection_and_support_manual_retry() {
        assert_eq!(choose(false, Mode::Auto, false, None, None), Target::Native);
        assert_eq!(
            choose(false, Mode::Cpu, false, None, None),
            Target::Software
        );
        let tmp = tempfile::tempdir().unwrap();
        let mut g = Graphics::default();
        g.set_mode(tmp.path(), Mode::Cpu).unwrap();
        record(tmp.path(), "timeout", false);
        g.set_mode(tmp.path(), Mode::Auto).unwrap();
        assert!(!tmp.path().join(PROBE).exists());
        let pref = std::fs::read(tmp.path().join(PREF)).unwrap();
        assert_eq!(serde_json::from_slice::<Mode>(&pref).unwrap(), Mode::Auto);
        assert!(g.restart);
    }
}
