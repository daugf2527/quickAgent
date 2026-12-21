//! Native Linux & macOS POSIX PTY backend (`posix_openpt` + `fork` + `setsid` + `TIOCSWINSZ`).

#![cfg(unix)]

use crate::TerminalBackend;
use anyhow::{Result, bail};
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::io::{FromRawFd, RawFd};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct UnixPty {
    master_fd: RawFd,
    writer: Mutex<File>,
    child_pid: libc::pid_t,
    alive: AtomicBool,
}

unsafe impl Send for UnixPty {}
unsafe impl Sync for UnixPty {}

impl UnixPty {
    pub fn spawn(
        cwd: Option<&Path>,
        rows: u16,
        cols: u16,
    ) -> Result<(Self, Box<dyn Read + Send>, String)> {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned());
        let label = Path::new(&shell)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("sh")
            .to_owned();

        unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            if master < 0 {
                bail!("posix_openpt failed");
            }
            if libc::grantpt(master) != 0 || libc::unlockpt(master) != 0 {
                libc::close(master);
                bail!("grantpt/unlockpt failed");
            }
            let slave_name_ptr = libc::ptsname(master);
            if slave_name_ptr.is_null() {
                libc::close(master);
                bail!("ptsname failed");
            }
            let slave_name = CStr::from_ptr(slave_name_ptr).to_owned();

            let ws = libc::winsize {
                ws_row: rows.max(4),
                ws_col: cols.max(16),
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            libc::ioctl(master, libc::TIOCSWINSZ, &ws);

            let pid = libc::fork();
            if pid < 0 {
                libc::close(master);
                bail!("fork failed");
            }
            if pid == 0 {
                // Child process
                libc::close(master);
                libc::setsid();
                let slave = libc::open(slave_name.as_ptr(), libc::O_RDWR);
                if slave < 0 {
                    libc::_exit(1);
                }
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                libc::ioctl(slave, libc::TIOCSCTTY as _, 0);

                libc::dup2(slave, 0);
                libc::dup2(slave, 1);
                libc::dup2(slave, 2);
                if slave > 2 {
                    libc::close(slave);
                }
                if let Some(dir) = cwd
                    && let Ok(c_dir) = CString::new(dir.to_string_lossy().as_bytes())
                {
                    libc::chdir(c_dir.as_ptr());
                }
                std::env::set_var("TERM", "xterm-256color");
                let c_shell = CString::new(shell.as_str()).unwrap_or_else(|_| CString::new("/bin/sh").unwrap());
                let argv = [c_shell.as_ptr(), std::ptr::null()];
                libc::execvp(c_shell.as_ptr(), argv.as_ptr());
                libc::_exit(127);
            }

            let reader_fd = libc::dup(master);
            if reader_fd < 0 {
                libc::close(master);
                bail!("dup(master) failed");
            }
            let writer = File::from_raw_fd(master);
            let reader = File::from_raw_fd(reader_fd);

            Ok((
                Self {
                    master_fd: master,
                    writer: Mutex::new(writer),
                    child_pid: pid,
                    alive: AtomicBool::new(true),
                },
                Box::new(reader),
                label,
            ))
        }
    }
}

impl TerminalBackend for UnixPty {
    fn write_input(&self, data: &[u8]) -> Result<()> {
        let mut w = self.writer.lock().map_err(|_| anyhow::anyhow!("pty writer lock"))?;
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        let ws = libc::winsize {
            ws_row: rows.max(4),
            ws_col: cols.max(16),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe {
            libc::ioctl(self.master_fd, libc::TIOCSWINSZ, &ws);
        }
        Ok(())
    }

    fn kill(&self) {
        self.alive.store(false, Ordering::SeqCst);
        unsafe {
            if self.child_pid > 0 {
                let _ = libc::kill(-self.child_pid, libc::SIGHUP);
                let _ = libc::kill(self.child_pid, libc::SIGTERM);
            }
        }
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }
}

impl Drop for UnixPty {
    fn drop(&mut self) {
        self.kill();
        unsafe {
            if self.child_pid > 0 {
                let mut status = 0;
                let _ = libc::waitpid(self.child_pid, &mut status, libc::WNOHANG);
            }
        }
    }
}
