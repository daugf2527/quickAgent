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
        }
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
    fn memory_reclamation_is_repeatable() {
        for _ in 0..3 {
            super::reclaim_memory();
        }
    }
}
