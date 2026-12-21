//! Cross-platform native PTY + VT100 terminal session manager (`qa-terminal`).
//! Designed with a clean `TerminalBackend` abstraction so both local workspace shells
//! AND remote SSH byte-streams can share the exact same VT100 grid and UI widget.

pub mod grid;
#[cfg(unix)]
mod pty_unix;
#[cfg(windows)]
mod pty_win;

use anyhow::Result;
pub use grid::{CellStyle, TermCell, TermColor, TerminalGrid};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Unified byte-stream backend trait (implemented by `LocalPty` and ready for `SshPty`).
pub trait TerminalBackend: Send + Sync {
    fn write_input(&self, data: &[u8]) -> Result<()>;
    fn resize(&self, rows: u16, cols: u16) -> Result<()>;
    fn kill(&self);
    fn is_alive(&self) -> bool;
}

pub struct TerminalSession {
    pub id: u64,
    pub title: String,
    pub cwd: String,
    pub grid: Arc<Mutex<TerminalGrid>>,
    backend: Arc<dyn TerminalBackend>,
    exited: Arc<AtomicBool>,
}

impl TerminalSession {
    pub fn spawn_local(id: u64, cwd: Option<&Path>, rows: u16, cols: u16) -> Result<Self> {
        #[cfg(windows)]
        let (backend_impl, reader, label) = pty_win::WinConPty::spawn(cwd, rows, cols)?;
        #[cfg(unix)]
        let (backend_impl, reader, label) = pty_unix::UnixPty::spawn(cwd, rows, cols)?;

        let backend: Arc<dyn TerminalBackend> = Arc::new(backend_impl);
        let grid = Arc::new(Mutex::new(TerminalGrid::new(rows as usize, cols as usize)));
        let exited = Arc::new(AtomicBool::new(false));
        let cwd_str = cwd
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();

        spawn_reader_thread(reader, Arc::clone(&grid), Arc::clone(&exited));

        Ok(Self {
            id,
            title: label,
            cwd: cwd_str,
            grid,
            backend,
            exited,
        })
    }

    pub fn write_bytes(&self, data: &[u8]) -> Result<()> {
        self.backend.write_input(data)
    }

    pub fn resize(&self, rows: u16, cols: u16) {
        if let Ok(mut g) = self.grid.lock() {
            g.resize(rows as usize, cols as usize);
        }
        let _ = self.backend.resize(rows, cols);
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.grid.lock() {
            g.clear_scrollback_and_screen();
        }
    }

    pub fn scroll_by(&self, delta: i32) {
        if let Ok(mut g) = self.grid.lock() {
            g.scroll_by(delta);
        }
    }

    pub fn is_exited(&self) -> bool {
        self.exited.load(Ordering::Relaxed) || !self.backend.is_alive()
    }

    pub fn grid_version(&self) -> u64 {
        self.grid.lock().map(|g| g.version()).unwrap_or(0)
    }

    pub fn display_title(&self) -> String {
        if let Ok(g) = self.grid.lock()
            && !g.title.trim().is_empty()
        {
            return g.title.clone();
        }
        self.title.clone()
    }

    pub fn kill(&self) {
        self.backend.kill();
        self.exited.store(true, Ordering::SeqCst);
    }
}

fn spawn_reader_thread(
    mut reader: Box<dyn Read + Send>,
    grid: Arc<Mutex<TerminalGrid>>,
    exited: Arc<AtomicBool>,
) {
    std::thread::Builder::new()
        .name("qa-pty-reader".into())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        exited.store(true, Ordering::SeqCst);
                        break;
                    }
                    Ok(n) => {
                        if let Ok(mut g) = grid.lock() {
                            g.process_bytes(&buf[..n]);
                        }
                    }
                }
            }
        })
        .ok();
}

/// Thread-safe multi-tab terminal session registry owned by `QuickAgentApp`.
#[derive(Default)]
pub struct TerminalManager {
    next_id: AtomicU64,
    sessions: Mutex<Vec<Arc<TerminalSession>>>,
}

impl TerminalManager {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            sessions: Mutex::new(Vec::new()),
        }
    }

    pub fn spawn_local(&self, cwd: Option<&Path>, rows: u16, cols: u16) -> Result<u64> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let session = Arc::new(TerminalSession::spawn_local(id, cwd, rows, cols)?);
        if let Ok(mut list) = self.sessions.lock() {
            list.push(session);
        }
        Ok(id)
    }

    pub fn get(&self, id: u64) -> Option<Arc<TerminalSession>> {
        self.sessions
            .lock()
            .ok()?
            .iter()
            .find(|s| s.id == id)
            .cloned()
    }

    pub fn list(&self) -> Vec<Arc<TerminalSession>> {
        self.sessions
            .lock()
            .map(|l| l.clone())
            .unwrap_or_default()
    }

    pub fn close(&self, id: u64) {
        if let Ok(mut list) = self.sessions.lock()
            && let Some(pos) = list.iter().position(|s| s.id == id)
        {
            let sess = list.remove(pos);
            sess.kill();
        }
    }

    pub fn kill_all(&self) {
        if let Ok(mut list) = self.sessions.lock() {
            for sess in list.drain(..) {
                sess.kill();
            }
        }
    }
}

impl Drop for TerminalManager {
    fn drop(&mut self) {
        self.kill_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vt100_grid_handles_sgr_colors_cursor_moves_erase_and_utf8() {
        let mut g = TerminalGrid::new(10, 40);
        g.process_bytes(b"\x1b[32mhello\x1b[0m \xe4\xb8\xad\xe6\x96\x87\r\nline2");
        let txt = g.visible_text();
        assert_eq!(txt, "hello 中文\nline2");
        let row0 = g.visible_row(0).unwrap();
        assert_eq!(row0[0].style.fg, Some(TermColor::Indexed(2)));
        assert_eq!(row0[6].ch, '中');
        assert!(row0[7].wide_cont);

        // Erase line & overwrite via `\r` + CSI K
        g.process_bytes(b"\r\x1b[2Kreplaced");
        assert_eq!(g.visible_text(), "hello 中文\nreplaced");
    }

    #[test]
    fn local_pty_spawns_runs_echo_and_cleans_up() {
        let mgr = TerminalManager::new();
        let id = mgr.spawn_local(None, 24, 80).expect("spawn local PTY");
        let sess = mgr.get(id).expect("session exists");
        sess.write_bytes(b"echo QA_PTY_OK_12345\r\n").expect("write input");

        let mut found = false;
        let mut last_txt = String::new();
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if let Ok(g) = sess.grid.lock() {
                last_txt = g.visible_text();
                if last_txt.contains("QA_PTY_OK_12345") {
                    found = true;
                    break;
                }
            }
        }
        mgr.close(id);
        assert!(found, "PTY output should contain echoed marker, got:\n{last_txt}");
    }
}
