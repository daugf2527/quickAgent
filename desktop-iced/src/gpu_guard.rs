//! Windows GPU compatibility guard for `desktop-iced`.
//!
//! On Windows 10 machines with older Intel/AMD/NVIDIA drivers or 3rd-party Vulkan ICD hooks,
//! `wgpu::Backends::PRIMARY` (`VULKAN | DX12`) can deadlock inside the Vulkan driver before
//! the first frame is presented, leaving a pure-white `QuickAgent (未响应)` window.
//!
//! Strategy:
//! 1. On Windows, default `WGPU_BACKEND=dx12` when neither `WGPU_BACKEND` nor `ICED_BACKEND`
//!    is explicitly set (skips flaky third-party Vulkan ICD layers on Win10).
//! 2. Persist a lightweight state marker (`gpu-probe.state`) in `desktop_data_dir()`:
//!    - If a previous GPU launch wedged before completing Frame 1, switch automatically to
//!      `ICED_BACKEND=tiny-skia` on the next launch.
//!    - During a GPU launch on Windows, arm a 7-second startup watchdog thread: if the UI
//!      event loop fails to complete its first frame + update cycle in time, persist
//!      `"fallback"`, relaunch cleanly with `ICED_BACKEND=tiny-skia`, and exit the wedged
//!      process so the user never gets stuck on a white `(未响应)` window.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const PROBE_FILE: &str = "gpu-probe.state";
#[cfg(windows)]
const RECOVERED_ENV: &str = "QUICKAGENT_GPU_RECOVERED";

static FIRST_VIEW_SEEN: AtomicBool = AtomicBool::new(false);
static POST_VIEW_UPDATES: AtomicU32 = AtomicU32::new(0);
static HEALTHY_MARKED: AtomicBool = AtomicBool::new(false);

fn probe_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PROBE_FILE)
}

fn read_probe_state(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

#[cfg_attr(not(windows), allow(dead_code))]
fn decide_windows_backend(
    user_iced_backend: Option<&str>,
    user_wgpu_backend: Option<&str>,
    saved_probe: Option<&str>,
) -> (Option<&'static str>, Option<&'static str>, bool) {
    if user_iced_backend.is_some_and(|v| !v.trim().is_empty()) {
        return (None, None, false);
    }
    if matches!(saved_probe, Some("fallback") | Some("pending")) {
        return (Some("tiny-skia"), None, false);
    }
    let wgpu_default = if user_wgpu_backend.is_some_and(|v| !v.trim().is_empty()) {
        None
    } else {
        Some("dx12")
    };
    (None, wgpu_default, true)
}

/// Configure Windows GPU defaults & arm the self-healing startup watchdog before `iced::run()`.
/// Must be called on the main thread before spawning threads or initializing `iced`.
pub(crate) fn prepare_gui_backend(data_dir: &Path) {
    #[cfg(not(windows))]
    {
        let _ = data_dir;
    }

    #[cfg(windows)]
    {
        let path = probe_path(data_dir);
        let user_iced = std::env::var("ICED_BACKEND").ok();
        let user_wgpu = std::env::var("WGPU_BACKEND").ok();
        let saved = read_probe_state(&path);

        let (set_iced, set_wgpu, arm_watchdog) = decide_windows_backend(
            user_iced.as_deref(),
            user_wgpu.as_deref(),
            saved.as_deref(),
        );

        if let Some(val) = set_iced {
            // SAFETY: invoked at process startup on the main thread before Iced/Tokio threads start.
            unsafe {
                std::env::set_var("ICED_BACKEND", val);
            }
            // Keep persisted `"fallback"` so subsequent launches open immediately without waiting.
            if saved.as_deref() == Some("pending") {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&path, "fallback\n");
            }
            return;
        }

        if let Some(val) = set_wgpu {
            // SAFETY: invoked at process startup on the main thread before Iced/Tokio threads start.
            unsafe {
                std::env::set_var("WGPU_BACKEND", val);
            }
        }

        if !arm_watchdog || std::env::var_os(RECOVERED_ENV).is_some() {
            return;
        }

        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, "pending\n");

        let watch_path = path.clone();
        let log_path = data_dir.join("iced-crash.log");
        let _ = std::thread::Builder::new()
            .name("gpu-startup-watchdog".into())
            .spawn(move || {
                for _ in 0..70 {
                    if HEALTHY_MARKED.load(Ordering::Acquire) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                if HEALTHY_MARKED.load(Ordering::Acquire) {
                    return;
                }
                // GPU initialization / first-frame presentation wedged on this Windows host.
                let _ = std::fs::write(&watch_path, "fallback\n");
                if let Ok(mut file) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                {
                    use std::io::Write;
                    let _ = writeln!(
                        file,
                        "=== quickagent-iced GPU startup watchdog triggered (>7s without first frame); switching to tiny-skia ==="
                    );
                }
                if let Ok(exe) = std::env::current_exe() {
                    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
                    let _ = std::process::Command::new(exe)
                        .args(args)
                        .env("ICED_BACKEND", "tiny-skia")
                        .env(RECOVERED_ENV, "1")
                        .spawn();
                }
                std::process::exit(0);
            });
    }
}

/// Record that `QuickAgentApp::view()` ran at least once.
pub(crate) fn note_view_rendered() {
    FIRST_VIEW_SEEN.store(true, Ordering::Release);
}

/// Record an `update()` pump after `view()` has rendered; once the event loop keeps pumping
/// past the first frame, clear the pending GPU probe marker.
pub(crate) fn note_update_pumped(data_dir: impl FnOnce() -> PathBuf) {
    if HEALTHY_MARKED.load(Ordering::Relaxed) || !FIRST_VIEW_SEEN.load(Ordering::Acquire) {
        return;
    }
    let count = POST_VIEW_UPDATES.fetch_add(1, Ordering::AcqRel) + 1;
    if count >= 2 && !HEALTHY_MARKED.swap(true, Ordering::AcqRel) {
        let dir = data_dir();
        let path = probe_path(&dir);
        if read_probe_state(&path).as_deref() == Some("pending") {
            let _ = std::fs::remove_file(&path);
        }
    }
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
    fn windows_gpu_guard_defaults_to_dx12_and_falls_back_to_tiny_skia_after_hang() {
        assert_eq!(decide_windows_backend(None, None, None), (None, Some("dx12"), true));
        assert_eq!(
            decide_windows_backend(None, Some("vulkan"), None),
            (None, None, true)
        );
        assert_eq!(
            decide_windows_backend(None, None, Some("pending")),
            (Some("tiny-skia"), None, false)
        );
        assert_eq!(
            decide_windows_backend(None, None, Some("fallback")),
            (Some("tiny-skia"), None, false)
        );
        assert_eq!(
            decide_windows_backend(Some("wgpu"), None, Some("fallback")),
            (None, None, false)
        );
    }
}
