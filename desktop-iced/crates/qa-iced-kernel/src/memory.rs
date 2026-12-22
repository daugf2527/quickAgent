//! Cross-platform native process memory sampling for `quickagent-iced`
//! and typed client bindings for backend `GET /api/diagnostics/memory`.

use super::KernelClient;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_COMBINED_WARN_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelfProcessMemory {
    pub pid: u32,
    pub rss_bytes: u64,
    pub peak_rss_bytes: u64,
    pub pss_bytes: Option<u64>,
    pub threads: Option<u32>,
    #[serde(default)]
    pub handles: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackendMemoryInfo {
    pub pid: u32,
    pub rss_bytes: u64,
    pub peak_rss_bytes: u64,
    #[serde(default)]
    pub pss_bytes: Option<u64>,
    #[serde(default)]
    pub threads: Option<u32>,
    #[serde(default)]
    pub handles: Option<u32>,
    #[serde(default)]
    pub active_tasks: usize,
    #[serde(default)]
    pub vm_heap_bytes: u64,
    #[serde(default)]
    pub db_bytes: u64,
    #[serde(default)]
    pub db_wal_bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginMemoryInfo {
    pub id: String,
    pub pid: u32,
    #[serde(default)]
    pub port: Option<u16>,
    pub rss_bytes: u64,
    pub peak_rss_bytes: u64,
    #[serde(default)]
    pub pss_bytes: Option<u64>,
    #[serde(default)]
    pub threads: Option<u32>,
    #[serde(default)]
    pub handles: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryDiagnosticsReport {
    pub sampled_at_ms: i64,
    pub platform: String,
    pub warn_threshold_bytes: u64,
    pub alert: bool,
    pub backend: BackendMemoryInfo,
    #[serde(default)]
    pub plugins: Vec<PluginMemoryInfo>,
    pub plugins_total_rss_bytes: u64,
    pub plugins_peak_rss_bytes: u64,
    pub total_rss_bytes: u64,
    pub total_peak_rss_bytes: u64,
    pub total_peak_at_ms: i64,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryDiagnosticsState {
    pub frontend: Option<SelfProcessMemory>,
    pub backend_report: Option<MemoryDiagnosticsReport>,
    pub frontend_peak_bytes: u64,
    pub combined_rss_bytes: u64,
    pub combined_peak_bytes: u64,
    pub combined_peak_at_ms: i64,
    pub alert: bool,
    pub loading: bool,
    pub last_error: Option<String>,
}

impl MemoryDiagnosticsState {
    pub fn record_frontend_sample(&mut self, sample: SelfProcessMemory) {
        let now_ms = current_unix_ms();
        self.frontend_peak_bytes = self
            .frontend_peak_bytes
            .max(sample.peak_rss_bytes)
            .max(sample.rss_bytes);
        self.frontend = Some(sample);
        self.recompute_combined(now_ms);
    }

    pub fn record_backend_report(&mut self, report: MemoryDiagnosticsReport) {
        let now_ms = if report.sampled_at_ms > 0 {
            report.sampled_at_ms
        } else {
            current_unix_ms()
        };
        self.backend_report = Some(report);
        self.last_error = None;
        self.recompute_combined(now_ms);
    }

    fn recompute_combined(&mut self, now_ms: i64) {
        let fe_rss = self.frontend.as_ref().map_or(0, |f| f.rss_bytes);
        let be_total_rss = self
            .backend_report
            .as_ref()
            .map_or(0, |b| b.total_rss_bytes);
        let be_total_peak = self
            .backend_report
            .as_ref()
            .map_or(0, |b| b.total_peak_rss_bytes);
        // The embedded kernel and the desktop sample the same process.
        let combined = match (&self.frontend, &self.backend_report) {
            (Some(frontend), Some(report)) if frontend.pid != 0 && frontend.pid == report.backend.pid => {
                report.plugins_total_rss_bytes.saturating_add(fe_rss.max(report.backend.rss_bytes))
            }
            _ => fe_rss.saturating_add(be_total_rss),
        };
        // Never report a combined peak lower than either process's OS-recorded peak.
        let candidate_peak = combined
            .max(self.frontend_peak_bytes)
            .max(be_total_peak);
        self.combined_rss_bytes = combined;
        if candidate_peak > self.combined_peak_bytes || self.combined_peak_at_ms == 0 {
            self.combined_peak_bytes = self.combined_peak_bytes.max(candidate_peak);
            self.combined_peak_at_ms = now_ms;
        }
        let warn_limit = self
            .backend_report
            .as_ref()
            .map(|r| r.warn_threshold_bytes)
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_COMBINED_WARN_BYTES);
        self.alert = self.combined_rss_bytes > warn_limit
            || self.backend_report.as_ref().is_some_and(|r| r.alert);
    }

    pub fn compact_pill_label(&self) -> Option<String> {
        if self.combined_rss_bytes == 0 && self.combined_peak_bytes == 0 {
            return None;
        }
        Some(format!(
            "{} · 峰 {}",
            format_bytes_compact(self.combined_rss_bytes),
            format_bytes_compact(self.combined_peak_bytes),
        ))
    }
}

impl KernelClient {
    pub fn fetch_memory_diagnostics(&self) -> Result<MemoryDiagnosticsReport> {
        self.get_json("/api/diagnostics/memory", true)
    }
}

pub fn format_bytes_compact(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1}G", bytes as f64 / GIB)
    } else {
        format!("{}M", ((bytes as f64 / MIB).round() as u64).max(if bytes > 0 { 1 } else { 0 }))
    }
}

pub fn format_bytes_detailed(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / MIB)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_hms_utc8(epoch_ms: i64) -> String {
    if epoch_ms <= 0 {
        return "--:--:--".to_owned();
    }
    let total_secs = (epoch_ms / 1000).saturating_add(8 * 3600);
    let secs_in_day = total_secs.rem_euclid(86_400);
    let h = secs_in_day / 3600;
    let m = (secs_in_day % 3600) / 60;
    let s = secs_in_day % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn current_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
pub fn sample_self_memory() -> Option<SelfProcessMemory> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let mut rss = None;
    let mut hwm = None;
    let mut threads = None;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .map(|kb| kb.saturating_mul(1024));
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            hwm = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .map(|kb| kb.saturating_mul(1024));
        } else if let Some(rest) = line.strip_prefix("Threads:") {
            threads = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u32>().ok());
        }
    }
    let rss_bytes = rss?;
    let peak_rss_bytes = hwm.unwrap_or(rss_bytes).max(rss_bytes);
    let pss_bytes = std::fs::read_to_string("/proc/self/smaps_rollup")
        .ok()
        .and_then(|raw| {
            raw.lines().find_map(|line| {
                line.strip_prefix("Pss:")
                    .and_then(|r| r.split_whitespace().next())
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(|kb| kb.saturating_mul(1024))
            })
        });
    let handles = std::fs::read_dir("/proc/self/fd")
        .ok()
        .map(|entries| entries.count().min(u32::MAX as usize) as u32);
    Some(SelfProcessMemory {
        pid: std::process::id(),
        rss_bytes,
        peak_rss_bytes,
        pss_bytes,
        threads,
        handles,
    })
}

#[cfg(windows)]
pub fn sample_self_memory() -> Option<SelfProcessMemory> {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

    unsafe {
        let process = GetCurrentProcess();
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if K32GetProcessMemoryInfo(
            process,
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            counters.cb,
        ) == 0
        {
            return None;
        }
        let mut handle_count: u32 = 0;
        let handles = (GetProcessHandleCount(process, &mut handle_count) != 0)
            .then_some(handle_count);
        let rss_bytes = counters.WorkingSetSize as u64;
        let peak_rss_bytes = (counters.PeakWorkingSetSize as u64).max(rss_bytes);
        let pss_bytes = (counters.PrivateUsage > 0).then_some(counters.PrivateUsage as u64);
        Some(SelfProcessMemory {
            pid: std::process::id(),
            rss_bytes,
            peak_rss_bytes,
            pss_bytes,
            threads: None,
            handles,
        })
    }
}

#[cfg(target_os = "macos")]
pub fn sample_self_memory() -> Option<SelfProcessMemory> {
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
        if proc_pid_rusage(std::process::id() as libc::c_int, RUSAGE_INFO_V4, &mut info) != 0 {
            return None;
        }
        let rss_bytes = info.ri_phys_footprint;
        let peak_rss_bytes = info.ri_lifetime_max_phys_footprint.max(rss_bytes);
        Some(SelfProcessMemory {
            pid: std::process::id(),
            rss_bytes,
            peak_rss_bytes,
            pss_bytes: None,
            threads: None,
            handles: None,
        })
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn sample_self_memory() -> Option<SelfProcessMemory> {
    None
}
