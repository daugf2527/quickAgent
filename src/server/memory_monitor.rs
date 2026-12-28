//! Cross-platform native process memory & peak monitor (Linux / Windows / macOS).
//!
//! Zero heavy external dependencies:
//! - Linux: `/proc/<pid>/status` (`VmRSS`, `VmHWM`, `Threads`) + `/proc/<pid>/smaps_rollup` (`Pss`)
//! - Windows: `K32GetProcessMemoryInfo` (`WorkingSetSize`, `PeakWorkingSetSize`, `PrivateUsage`)
//! - macOS: `proc_pid_rusage` (`ri_phys_footprint`, `ri_lifetime_max_phys_footprint`)

use crate::server::agent_service::AgentServiceState;
use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

pub const DEFAULT_WARN_THRESHOLD_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB
const PEAK_LOG_STEP_BYTES: u64 = 16 * 1024 * 1024; // log new peaks every +16 MiB
const WARN_LOG_COOLDOWN_MS: i64 = 60_000;
pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessMemorySample {
    pub pid: u32,
    pub rss_bytes: u64,
    pub peak_rss_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pss_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handles: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackendMemorySnapshot {
    pub pid: u32,
    pub rss_bytes: u64,
    pub peak_rss_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pss_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handles: Option<u32>,
    pub active_tasks: usize,
    #[serde(default)]
    pub vm_heap_bytes: u64,
    #[serde(default)]
    pub db_bytes: u64,
    #[serde(default)]
    pub db_wal_bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginMemorySnapshot {
    pub id: String,
    pub pid: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub rss_bytes: u64,
    pub peak_rss_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pss_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handles: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryDiagnosticsSnapshot {
    pub sampled_at_ms: i64,
    pub platform: String,
    pub warn_threshold_bytes: u64,
    pub alert: bool,
    pub backend: BackendMemorySnapshot,
    pub plugins: Vec<PluginMemorySnapshot>,
    pub plugins_total_rss_bytes: u64,
    pub plugins_peak_rss_bytes: u64,
    pub total_rss_bytes: u64,
    pub total_peak_rss_bytes: u64,
    pub total_peak_at_ms: i64,
}

#[derive(Default)]
struct PeakTracker {
    backend_peak_bytes: u64,
    plugins_peak_bytes: u64,
    total_peak_bytes: u64,
    total_peak_at_ms: i64,
    per_plugin_peaks: BTreeMap<String, u64>,
    last_logged_peak_bytes: u64,
    last_warn_at_ms: i64,
}

#[derive(Clone)]
pub struct MemoryMonitor {
    warn_threshold_bytes: u64,
    tracker: Arc<Mutex<PeakTracker>>,
}

impl Default for MemoryMonitor {
    fn default() -> Self {
        Self::new(configured_warn_threshold_bytes())
    }
}

pub fn configured_warn_threshold_bytes() -> u64 {
    std::env::var("QUICKAGENT_MEMORY_WARN_MB")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&mb| mb >= 64 && mb <= 65_536)
        .map(|mb| mb * 1024 * 1024)
        .unwrap_or(DEFAULT_WARN_THRESHOLD_BYTES)
}

impl MemoryMonitor {
    pub fn new(warn_threshold_bytes: u64) -> Self {
        Self {
            warn_threshold_bytes,
            tracker: Arc::new(Mutex::new(PeakTracker::default())),
        }
    }

    pub fn sample(&self, state: &AgentServiceState) -> MemoryDiagnosticsSnapshot {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let self_pid = std::process::id();
        let backend_sample = sample_process_memory(self_pid).unwrap_or(ProcessMemorySample {
            pid: self_pid,
            ..Default::default()
        });
        let active_tasks = state
            .cancellations
            .try_lock()
            .map(|guard| guard.len())
            .unwrap_or(0);

        let running_plugins = state
            .tool_catalog
            .as_ref()
            .map(|catalog| catalog.packages.running_local_services())
            .unwrap_or_default();

        let mut plugins = Vec::with_capacity(running_plugins.len());
        let mut plugins_total_rss_bytes = 0u64;
        for (id, pid, port) in running_plugins {
            let sample = sample_process_memory(pid).unwrap_or(ProcessMemorySample {
                pid,
                ..Default::default()
            });
            plugins_total_rss_bytes = plugins_total_rss_bytes.saturating_add(sample.rss_bytes);
            plugins.push(PluginMemorySnapshot {
                id,
                pid,
                port,
                rss_bytes: sample.rss_bytes,
                peak_rss_bytes: sample.peak_rss_bytes,
                pss_bytes: sample.pss_bytes,
                threads: sample.threads,
                handles: sample.handles,
            });
        }

        let total_rss_bytes = backend_sample
            .rss_bytes
            .saturating_add(plugins_total_rss_bytes);
        let alert = total_rss_bytes > self.warn_threshold_bytes;

        let (backend_peak_bytes, plugins_peak_bytes, total_peak_bytes, total_peak_at_ms, should_log_peak, should_log_warn) = {
            let mut tr = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            tr.backend_peak_bytes = tr
                .backend_peak_bytes
                .max(backend_sample.peak_rss_bytes)
                .max(backend_sample.rss_bytes);
            for plugin in &mut plugins {
                let entry = tr.per_plugin_peaks.entry(plugin.id.clone()).or_insert(0);
                *entry = (*entry).max(plugin.peak_rss_bytes).max(plugin.rss_bytes);
                plugin.peak_rss_bytes = *entry;
            }
            tr.plugins_peak_bytes = tr.plugins_peak_bytes.max(plugins_total_rss_bytes);
            let new_total_peak = total_rss_bytes > tr.total_peak_bytes;
            if new_total_peak || tr.total_peak_at_ms == 0 {
                tr.total_peak_bytes = tr.total_peak_bytes.max(total_rss_bytes);
                tr.total_peak_at_ms = now_ms;
            }
            let log_peak = tr.last_logged_peak_bytes == 0
                || tr.total_peak_bytes
                    >= tr.last_logged_peak_bytes.saturating_add(PEAK_LOG_STEP_BYTES);
            if log_peak {
                tr.last_logged_peak_bytes = tr.total_peak_bytes;
            }
            let log_warn = alert
                && (tr.last_warn_at_ms == 0
                    || now_ms.saturating_sub(tr.last_warn_at_ms) >= WARN_LOG_COOLDOWN_MS
                    || log_peak);
            if log_warn {
                tr.last_warn_at_ms = now_ms;
            }
            (
                tr.backend_peak_bytes,
                tr.plugins_peak_bytes,
                tr.total_peak_bytes,
                tr.total_peak_at_ms,
                log_peak,
                log_warn,
            )
        };

        if should_log_warn {
            tracing::warn!(
                backend_mb = bytes_to_mb_rounded(backend_sample.rss_bytes),
                backend_peak_mb = bytes_to_mb_rounded(backend_peak_bytes),
                plugins_mb = bytes_to_mb_rounded(plugins_total_rss_bytes),
                plugin_count = plugins.len(),
                total_mb = bytes_to_mb_rounded(total_rss_bytes),
                total_peak_mb = bytes_to_mb_rounded(total_peak_bytes),
                threshold_mb = bytes_to_mb_rounded(self.warn_threshold_bytes),
                active_tasks,
                "QuickAgent backend+plugins memory exceeded warning threshold"
            );
        } else if should_log_peak {
            tracing::info!(
                backend_mb = bytes_to_mb_rounded(backend_sample.rss_bytes),
                backend_peak_mb = bytes_to_mb_rounded(backend_peak_bytes),
                plugins_mb = bytes_to_mb_rounded(plugins_total_rss_bytes),
                plugin_count = plugins.len(),
                total_mb = bytes_to_mb_rounded(total_rss_bytes),
                total_peak_mb = bytes_to_mb_rounded(total_peak_bytes),
                active_tasks,
                "QuickAgent backend+plugins memory peak updated"
            );
        }

        let vm_heap_bytes = qa_agent_vm::total_live_vm_bytes();
        let (db_bytes, db_wal_bytes) = sample_sqlite_db_sizes(state.workspace.root());

        MemoryDiagnosticsSnapshot {
            sampled_at_ms: now_ms,
            platform: std::env::consts::OS.to_owned(),
            warn_threshold_bytes: self.warn_threshold_bytes,
            alert,
            backend: BackendMemorySnapshot {
                pid: backend_sample.pid,
                rss_bytes: backend_sample.rss_bytes,
                peak_rss_bytes: backend_peak_bytes,
                pss_bytes: backend_sample.pss_bytes,
                threads: backend_sample.threads,
                handles: backend_sample.handles,
                active_tasks,
                vm_heap_bytes,
                db_bytes,
                db_wal_bytes,
            },
            plugins,
            plugins_total_rss_bytes,
            plugins_peak_rss_bytes: plugins_peak_bytes,
            total_rss_bytes,
            total_peak_rss_bytes: total_peak_bytes,
            total_peak_at_ms,
        }
    }

    pub fn spawn_background_sampler(self, state: AgentServiceState) {
        let cancel = state.plugin_cancel.clone();
        tokio::spawn(async move {
            // Capture an immediate baseline sample right after startup.
            let _ = self.sample(&state);
            let mut ticker = tokio::time::interval(SAMPLE_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Consume the immediate first tick since we already sampled above.
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = ticker.tick() => {
                        let _ = self.sample(&state);
                    }
                }
            }
        });
    }
}

pub async fn memory_diagnostics_handler(
    State((monitor, agent_state)): State<(MemoryMonitor, AgentServiceState)>,
) -> Json<MemoryDiagnosticsSnapshot> {
    Json(monitor.sample(&agent_state))
}

pub async fn memory_reclaim_handler(
    State((monitor, agent_state)): State<(MemoryMonitor, AgentServiceState)>,
) -> Json<MemoryDiagnosticsSnapshot> {
    crate::memory_trim::reclaim_memory();
    Json(monitor.sample(&agent_state))
}

fn bytes_to_mb_rounded(bytes: u64) -> f64 {
    ((bytes as f64 / (1024.0 * 1024.0)) * 10.0).round() / 10.0
}

fn sample_sqlite_db_sizes(root: &std::path::Path) -> (u64, u64) {
    let dir = crate::context::database::resolve_state_root(root).join(".codex-workspace-mcp");
    let db_bytes = std::fs::metadata(dir.join("codex_state.db"))
        .map(|m| m.len())
        .unwrap_or(0);
    let wal_bytes = std::fs::metadata(dir.join("codex_state.db-wal"))
        .map(|m| m.len())
        .unwrap_or(0);
    (db_bytes, wal_bytes)
}

#[cfg(target_os = "linux")]
pub fn sample_process_memory(pid: u32) -> Option<ProcessMemorySample> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let (rss_bytes, peak_rss_bytes, threads) = parse_linux_proc_status(&status)?;
    let pss_bytes = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
        .ok()
        .and_then(|raw| parse_linux_smaps_rollup_pss(&raw));
    let handles = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .ok()
        .map(|entries| entries.count().min(u32::MAX as usize) as u32);
    Some(ProcessMemorySample {
        pid,
        rss_bytes,
        peak_rss_bytes: peak_rss_bytes.max(rss_bytes),
        pss_bytes,
        threads,
        handles,
    })
}

#[cfg(any(target_os = "linux", test))]
fn parse_kb_field(line: &str) -> Option<u64> {
    let value = line.split_once(':')?.1.split_whitespace().next()?;
    value.parse::<u64>().ok().map(|kb| kb.saturating_mul(1024))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_linux_proc_status(status: &str) -> Option<(u64, u64, Option<u32>)> {
    let mut rss = None;
    let mut hwm = None;
    let mut threads = None;
    for line in status.lines() {
        if line.starts_with("VmRSS:") {
            rss = parse_kb_field(line);
        } else if line.starts_with("VmHWM:") {
            hwm = parse_kb_field(line);
        } else if line.starts_with("Threads:") {
            threads = line
                .split_once(':')
                .and_then(|(_, rest)| rest.split_whitespace().next())
                .and_then(|v| v.parse::<u32>().ok());
        }
    }
    let rss_bytes = rss?;
    let peak_rss_bytes = hwm.unwrap_or(rss_bytes).max(rss_bytes);
    Some((rss_bytes, peak_rss_bytes, threads))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_linux_smaps_rollup_pss(raw: &str) -> Option<u64> {
    for line in raw.lines() {
        if line.starts_with("Pss:") {
            return parse_kb_field(line);
        }
    }
    None
}

#[cfg(windows)]
fn windows_process_thread_count(pid: u32) -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                if entry.th32ProcessID == pid {
                    found = Some(entry.cntThreads);
                    break;
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found
    }
}

#[cfg(windows)]
pub fn sample_process_memory(pid: u32) -> Option<ProcessMemorySample> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessHandleCount, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_VM_READ,
    };

    unsafe {
        let is_self = pid == std::process::id();
        let handle = if is_self {
            GetCurrentProcess()
        } else {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
            if h.is_null() {
                OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)
            } else {
                h
            }
        };
        if handle.is_null() {
            return None;
        }
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = K32GetProcessMemoryInfo(
            handle,
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            counters.cb,
        );
        let mut handle_count: u32 = 0;
        let handles = (GetProcessHandleCount(handle, &mut handle_count) != 0)
            .then_some(handle_count);
        if !is_self {
            CloseHandle(handle);
        }
        if ok == 0 {
            return None;
        }
        let rss_bytes = counters.WorkingSetSize as u64;
        let peak_rss_bytes = (counters.PeakWorkingSetSize as u64).max(rss_bytes);
        let pss_bytes = (counters.PrivateUsage > 0).then_some(counters.PrivateUsage as u64);
        let threads = windows_process_thread_count(pid);
        Some(ProcessMemorySample {
            pid,
            rss_bytes,
            peak_rss_bytes,
            pss_bytes,
            threads,
            handles,
        })
    }
}

#[cfg(target_os = "macos")]
pub fn sample_process_memory(pid: u32) -> Option<ProcessMemorySample> {
    #[link(name = "proc")]
    unsafe extern "C" {
        fn proc_pid_rusage(
            pid: libc::c_int,
            flavor: libc::c_int,
            buffer: *mut libc::rusage_info_v4,
        ) -> libc::c_int;
    }
    const RUSAGE_INFO_V4: libc::c_int = 4;
    unsafe {
        let mut info: libc::rusage_info_v4 = std::mem::zeroed();
        if proc_pid_rusage(pid as libc::c_int, RUSAGE_INFO_V4, &mut info) != 0 {
            return None;
        }
        let rss_bytes = info.ri_phys_footprint;
        let peak_rss_bytes = info.ri_lifetime_max_phys_footprint.max(rss_bytes);
        Some(ProcessMemorySample {
            pid,
            rss_bytes,
            peak_rss_bytes,
            pss_bytes: None,
            threads: None,
            handles: None,
        })
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn sample_process_memory(_pid: u32) -> Option<ProcessMemorySample> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_proc_status_and_smaps_rollup() {
        let status = "\
Name:\tcodex-workspace\n\
VmPeak:\t  500000 kB\n\
VmHWM:\t  142336 kB\n\
VmRSS:\t   98304 kB\n\
Threads:\t16\n";
        let (rss, hwm, threads) = parse_linux_proc_status(status).unwrap();
        assert_eq!(rss, 98_304 * 1024);
        assert_eq!(hwm, 142_336 * 1024);
        assert_eq!(threads, Some(16));

        let rollup = "\
555555554000-7ffffffff000 ---p 00000000 00:00 0 [rollup]\n\
Rss:               98304 kB\n\
Pss:               81920 kB\n";
        assert_eq!(parse_linux_smaps_rollup_pss(rollup), Some(81_920 * 1024));
    }

    #[test]
    fn samples_current_process_memory_and_tracks_peaks() {
        let sample = sample_process_memory(std::process::id())
            .expect("current process memory must be readable on supported OS");
        assert_eq!(sample.pid, std::process::id());
        assert!(sample.rss_bytes > 0, "RSS should be non-zero");
        assert!(sample.peak_rss_bytes >= sample.rss_bytes);

        let root = std::env::temp_dir().join(crate::media::visual_artifacts::new_id());
        std::fs::create_dir_all(&root).unwrap();
        let state = crate::server::agent_service::tests::test_state(
            &root,
            "127.0.0.1:1".parse().unwrap(),
        );
        let monitor = MemoryMonitor::new(1024); // force alert true
        let snap = monitor.sample(&state);
        assert_eq!(snap.backend.pid, std::process::id());
        assert!(snap.backend.rss_bytes > 0);
        let serialized = serde_json::to_value(&snap).unwrap();
        assert!(serialized["backend"]["vm_heap_bytes"].is_u64());
        assert!(snap.total_peak_rss_bytes >= snap.total_rss_bytes);
        assert!(snap.alert);
        let _ = std::fs::remove_dir_all(root);
    }
}
