//! Memory reclamation for the mimalloc-backed CLI and desktop binaries.
use mimalloc as _; // Link the native library already used by the global allocator.
use std::ffi::{c_int, c_long};
use std::sync::{Mutex, MutexGuard, Once};

// These option discriminants match mimalloc.h in both bundled v2 and v3
// (libmimalloc-sys 0.1.49). Check the header when updating the allocator.
const ARENA_EAGER_COMMIT: c_int = 4;
const PURGE_DECOMMITS: c_int = 5;
const ALLOW_LARGE_OS_PAGES: c_int = 6;
const PURGE_DELAY: c_int = 15;

unsafe extern "C" {
    fn mi_option_set(option: c_int, value: c_long);
    fn mi_collect(force: bool);
    #[cfg(target_os = "linux")]
    fn mi_version() -> c_int;
}

#[cfg(target_os = "linux")]
fn thp_option(version: c_int) -> Option<c_int> {
    match version {
        20_302 => Some(37), // mi_option_allow_thp, v2
        30_302 => Some(43), // mi_option_allow_thp, v3
        _ => None,
    }
}

/// Extract `(start_addr, len)` pairs for `[anon:mimalloc]` mappings from `/proc/self/maps`.
#[cfg(any(target_os = "linux", test))]
fn parse_mimalloc_arena_ranges(maps: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for line in maps.lines() {
        let trimmed = line.trim_end();
        if !trimmed.ends_with("[anon:mimalloc]") {
            continue;
        }
        let Some(addr_part) = trimmed.split_whitespace().next() else {
            continue;
        };
        let Some((start_hex, end_hex)) = addr_part.split_once('-') else {
            continue;
        };
        let (Ok(start), Ok(end)) = (
            usize::from_str_radix(start_hex, 16),
            usize::from_str_radix(end_hex, 16),
        ) else {
            continue;
        };
        if end > start {
            ranges.push((start, end - start));
        }
    }
    ranges
}

/// mimalloc reserves its primary 1 GiB arena during pre-`main` initialization with default
/// `allow_thp = 1`, which stamps `MADV_HUGEPAGE` (`VmFlags: hg`) onto the VMA before
/// `configure_allocator()` runs. Retroactively apply `MADV_NOHUGEPAGE` to every existing
/// `[anon:mimalloc]` arena so 2 MiB THPs do not pin RSS, without altering child-process policy.
#[cfg(target_os = "linux")]
fn disable_thp_on_existing_mimalloc_arenas() {
    let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else {
        return;
    };
    for (start, len) in parse_mimalloc_arena_ranges(&maps) {
        // SAFETY: `(start, len)` comes directly from `/proc/self/maps` for an existing
        // anonymous mimalloc arena; `MADV_NOHUGEPAGE` only updates VMA huge-page policy.
        unsafe {
            let _ = libc::madvise(start as *mut libc::c_void, len, libc::MADV_NOHUGEPAGE);
        }
    }
}

/// Call on the main thread before constructing any runtimes or renderers.
pub fn configure_allocator() {
    static CONFIGURE: Once = Once::new();
    CONFIGURE.call_once(|| {
        // SAFETY: The argument values are mimalloc options with C long values.
        unsafe {
            mi_option_set(ARENA_EAGER_COMMIT, 0);
            mi_option_set(PURGE_DECOMMITS, 1);
            mi_option_set(ALLOW_LARGE_OS_PAGES, 0);
            mi_option_set(PURGE_DELAY, 10);
            // Disable allocator THP hints, without changing policy for child tools.
            #[cfg(target_os = "linux")]
            if let Some(option) = thp_option(mi_version()) {
                mi_option_set(option, 0);
            }
            // Cap glibc per-thread malloc arenas used by C/C++ graphics/system libraries
            // (Mesa/Vulkan/fontconfig) inside this process without affecting child tools.
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            {
                let _ = libc::mallopt(libc::M_ARENA_MAX, 2);
            }
        }
        #[cfg(target_os = "linux")]
        disable_thp_on_existing_mimalloc_arenas();
    });
}

/// Collect the calling thread's free mimalloc pages and eligible shared arena pages.
pub fn reclaim_memory() {
    collect(true);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim is thread safe and only releases unused glibc pages.
    unsafe {
        libc::malloc_trim(0);
    }
    #[cfg(windows)]
    // SAFETY: K32EmptyWorkingSet on the current process trims unused working-set
    // pages back to the OS standby list without invalidating live allocations.
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

pub(crate) fn collect(force: bool) {
    // SAFETY: mimalloc permits this call on any thread, without a heap argument.
    unsafe {
        mi_collect(force);
    }
}

struct TurnActivity(Mutex<usize>);

impl TurnActivity {
    fn lock(&self) -> MutexGuard<'_, usize> {
        self.0.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn begin(&self) {
        *self.lock() += 1;
    }

    fn finish(&self, on_idle: impl FnOnce()) {
        let mut active = self.lock();
        *active -= 1;
        // Keep new turns out until the shared snapshot cache has been cleared.
        if *active == 0 {
            on_idle();
        }
    }

    fn is_idle(&self) -> bool {
        *self.lock() == 0
    }
}

static ACTIVE_TURNS: TurnActivity = TurnActivity(Mutex::new(0));

pub(crate) struct TurnMemory;

impl TurnMemory {
    pub(crate) fn begin() -> Self {
        ACTIVE_TURNS.begin();
        Self
    }
}

impl Drop for TurnMemory {
    fn drop(&mut self) {
        ACTIVE_TURNS.finish(crate::tools::workspace_changes::clear_snapshot_cache);
        reclaim_memory();
    }
}

pub(crate) async fn idle_maintenance(stop: tokio_util::sync::CancellationToken) {
    let mut ticks = tokio::time::interval(std::time::Duration::from_secs(15));
    ticks.tick().await;
    let mut idle_ticks = 0usize;
    let mut active_ticks = 0usize;
    loop {
        tokio::select! {
            _ = stop.cancelled() => break,
            _ = ticks.tick() => {
                let evicted = crate::tools::workspace_changes::evict_idle_snapshot_cache();
                if ACTIVE_TURNS.is_idle() {
                    idle_ticks += 1;
                    active_ticks = 0;
                } else {
                    idle_ticks = 0;
                    active_ticks += 1;
                }
                if evicted || idle_ticks >= 4 || active_ticks >= 4 {
                    idle_ticks = 0;
                    active_ticks = 0;
                    collect(false);
                }
            }
        }
    }
}

/// Shared limits for the CLI, desktop executor and headless runtime.
pub fn runtime_builder() -> tokio::runtime::Builder {
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    builder
        .worker_threads(std::thread::available_parallelism().map_or(4, |n| n.get().clamp(4, 8)))
        .max_blocking_threads(16)
        .enable_all();
    builder
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_cache_cleanup_waits_for_last_turn() {
        let turns = TurnActivity(Mutex::new(0));
        turns.begin();
        turns.begin();

        turns.finish(|| panic!("must not clear the cache while another turn is active"));
        assert!(!turns.is_idle());

        let mut cleared = false;
        turns.finish(|| {
            assert!(matches!(
                turns.0.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            ));
            cleared = true;
        });
        assert!(cleared);
        assert!(turns.is_idle());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linked_mimalloc_has_known_thp_option() {
        // SAFETY: mi_version takes no arguments and can be called at any time.
        let version = unsafe { mi_version() };
        assert!(
            thp_option(version).is_some(),
            "mimalloc version {version} is not mapped; verify the option IDs against mimalloc.h"
        );
    }

    #[test]
    fn parse_mimalloc_arena_ranges_matches_only_mimalloc_vmas() {
        let sample = "\
34899400000-348d9400000 rw-p 00000000 00:00 0                            [anon:mimalloc]
7d47d4000000-7d47d57cb000 rw-p 00000000 00:00 0
348df800000-348e5800000 rw-p 00000000 00:00 0                            [anon:mimalloc]
7fff00000000-7fff00021000 rw-p 00000000 00:00 0                          [stack]
";
        let ranges = parse_mimalloc_arena_ranges(sample);
        assert_eq!(
            ranges,
            vec![
                (0x34899400000, 0x40000000),
                (0x348df800000, 0x6000000),
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn configure_allocator_clears_thp_flag_on_mimalloc_arenas() {
        super::configure_allocator();
        let _touch: Vec<u8> = vec![42u8; 64 * 1024];
        let smaps = std::fs::read_to_string("/proc/self/smaps").expect("read /proc/self/smaps");
        let mut in_mimalloc = false;
        for line in smaps.lines() {
            if line.contains('-') && line.contains(' ') && !line.starts_with(char::is_uppercase) {
                in_mimalloc = line.trim_end().ends_with("[anon:mimalloc]");
            } else if in_mimalloc && let Some(flags) = line.strip_prefix("VmFlags:") {
                let has_hg = flags.split_whitespace().any(|flag| flag == "hg");
                assert!(
                    !has_hg,
                    "mimalloc arena must not retain VM_HUGEPAGE (hg) flag after configure_allocator(): {flags}"
                );
            }
        }
    }

    #[test]
    fn memory_reclamation_is_repeatable() {
        for _ in 0..3 {
            super::reclaim_memory();
        }
    }
}
