//! Native Windows ConPTY backend with Job Object (`KILL_ON_JOB_CLOSE`) process-tree cleanup
//! and zero console-window flash (`AGENTS.md` cross-platform compliance).

#![cfg(windows)]

use crate::TerminalBackend;
use anyhow::{Result, bail};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, INVALID_HANDLE_VALUE, S_OK, SetHandleInformation,
};
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
};

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

pub fn shell_candidates() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (bin, label) in [
        ("pwsh.exe", "pwsh"),
        ("powershell.exe", "powershell"),
        ("cmd.exe", "cmd"),
    ] {
        if let Some(full) = find_in_path(bin) {
            let quoted = format!("\"{}\"", full.to_string_lossy());
            let cmd = if bin == "cmd.exe" {
                quoted
            } else {
                format!("{quoted} -NoLogo")
            };
            out.push((cmd, label.to_owned()));
        }
    }
    if out.is_empty() {
        out.push(("cmd.exe".to_owned(), "cmd".to_owned()));
    }
    out
}

#[allow(dead_code)]
pub fn default_shell_command() -> (String, String) {
    shell_candidates()
        .into_iter()
        .next()
        .unwrap_or_else(|| ("cmd.exe".to_owned(), "cmd".to_owned()))
}

fn find_in_path(bin: &str) -> Option<std::path::PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(bin);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub struct WinConPty {
    hpc: Mutex<HPCON>,
    writer: Mutex<File>,
    proc_handle: HANDLE,
    job_handle: HANDLE,
    alive: AtomicBool,
}

unsafe impl Send for WinConPty {}
unsafe impl Sync for WinConPty {}

impl WinConPty {
    pub fn spawn(
        cwd: Option<&Path>,
        rows: u16,
        cols: u16,
    ) -> Result<(Self, Box<dyn Read + Send>, String)> {
        let mut last_err = None;
        for (cmd_line, shell_label) in shell_candidates() {
            match Self::spawn_command(&cmd_line, shell_label, cwd, rows, cols) {
                Ok(ok) => return Ok(ok),
                Err(err) => last_err = Some(err),
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("no Windows shell available")))
    }

    fn spawn_command(
        cmd_line: &str,
        shell_label: String,
        cwd: Option<&Path>,
        rows: u16,
        cols: u16,
    ) -> Result<(Self, Box<dyn Read + Send>, String)> {

        let mut in_read: HANDLE = INVALID_HANDLE_VALUE;
        let mut in_write: HANDLE = INVALID_HANDLE_VALUE;
        let mut out_read: HANDLE = INVALID_HANDLE_VALUE;
        let mut out_write: HANDLE = INVALID_HANDLE_VALUE;

        unsafe {
            if CreatePipe(&mut in_read, &mut in_write, null(), 0) == 0 {
                bail!("CreatePipe(stdin) failed");
            }
            if CreatePipe(&mut out_read, &mut out_write, null(), 0) == 0 {
                CloseHandle(in_read);
                CloseHandle(in_write);
                bail!("CreatePipe(stdout) failed");
            }
            // Prevent child inheritance of our side of the pipes
            let _ = SetHandleInformation(in_write, 1, 0);
            let _ = SetHandleInformation(out_read, 1, 0);

            let mut hpc: HPCON = 0;
            let size = COORD {
                X: cols.max(16) as i16,
                Y: rows.max(4) as i16,
            };
            let hr = CreatePseudoConsole(size, in_read, out_write, 0, &mut hpc);
            if hr != S_OK || hpc == 0 {
                CloseHandle(in_read);
                CloseHandle(out_write);
                CloseHandle(in_write);
                CloseHandle(out_read);
                bail!("CreatePseudoConsole failed: HRESULT 0x{hr:08x}");
            }

            let mut attr_size: usize = 0;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attr_size);
            let mut attr_buf = vec![0usize; (attr_size + std::mem::size_of::<usize>() - 1) / std::mem::size_of::<usize>() + 2];
            let attr_list = attr_buf.as_mut_ptr() as *mut _;
            if InitializeProcThreadAttributeList(attr_list, 1, 0, &mut attr_size) == 0 {
                ClosePseudoConsole(hpc);
                CloseHandle(in_read);
                CloseHandle(out_write);
                CloseHandle(in_write);
                CloseHandle(out_read);
                bail!("InitializeProcThreadAttributeList failed");
            }
            if UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                hpc as *mut _,
                std::mem::size_of::<HPCON>(),
                null_mut(),
                null_mut(),
            ) == 0
            {
                DeleteProcThreadAttributeList(attr_list);
                ClosePseudoConsole(hpc);
                CloseHandle(in_read);
                CloseHandle(out_write);
                CloseHandle(in_write);
                CloseHandle(out_read);
                bail!("UpdateProcThreadAttribute(PSEUDOCONSOLE) failed");
            }

            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            // Setting STARTF_USESTDHANDLES with null std handles prevents inheriting a parent
            // GUI/test-runner's redirected pipes so ConPTY owns child stdin/stdout/stderr cleanly.
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.lpAttributeList = attr_list;

            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut cmd_w = to_wide_null(OsStr::new(&cmd_line));
            let cwd_w = cwd
                .filter(|p| p.is_dir())
                .map(|p| to_wide_null(p.as_os_str()));
            let cwd_ptr = cwd_w.as_ref().map_or(null(), |v| v.as_ptr());

            // ConPTY itself is an invisible pseudo-console; passing CREATE_NO_WINDOW would detach
            // the child from the pseudo-console. EXTENDED_STARTUPINFO_PRESENT binds it cleanly.
            let created = CreateProcessW(
                null(),
                cmd_w.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT,
                null(),
                cwd_ptr,
                &si.StartupInfo,
                &mut pi,
            );
            DeleteProcThreadAttributeList(attr_list);
            // Close child-side pipe ends now that ConPTY and child process hold their references.
            CloseHandle(in_read);
            CloseHandle(out_write);

            if created == 0 {
                let os_err = std::io::Error::last_os_error();
                ClosePseudoConsole(hpc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                bail!("CreateProcessW({cmd_line}) failed: {os_err}");
            }
            CloseHandle(pi.hThread);

            // Bind child process to a KILL_ON_JOB_CLOSE Job Object so dropping kills the entire tree
            let job = CreateJobObjectW(null(), null());
            if !job.is_null() {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let _ = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                let _ = AssignProcessToJobObject(job, pi.hProcess);
            }

            let writer = File::from_raw_handle(in_write as *mut _);
            let reader = File::from_raw_handle(out_read as *mut _);

            Ok((
                Self {
                    hpc: Mutex::new(hpc),
                    writer: Mutex::new(writer),
                    proc_handle: pi.hProcess,
                    job_handle: job,
                    alive: AtomicBool::new(true),
                },
                Box::new(reader),
                shell_label,
            ))
        }
    }
}

impl TerminalBackend for WinConPty {
    fn write_input(&self, data: &[u8]) -> Result<()> {
        let mut w = self.writer.lock().map_err(|_| anyhow::anyhow!("pty writer lock"))?;
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        let hpc = *self.hpc.lock().map_err(|_| anyhow::anyhow!("pty lock"))?;
        if hpc != 0 {
            let size = COORD {
                X: cols.max(16) as i16,
                Y: rows.max(4) as i16,
            };
            unsafe {
                let _ = ResizePseudoConsole(hpc, size);
            }
        }
        Ok(())
    }

    fn kill(&self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Ok(mut hpc) = self.hpc.lock() {
            if *hpc != 0 {
                unsafe { ClosePseudoConsole(*hpc) };
                *hpc = 0;
            }
        }
        unsafe {
            if !self.proc_handle.is_null() && self.proc_handle != INVALID_HANDLE_VALUE {
                let _ = TerminateProcess(self.proc_handle, 1);
            }
        }
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }
}

impl Drop for WinConPty {
    fn drop(&mut self) {
        self.kill();
        unsafe {
            if !self.job_handle.is_null() && self.job_handle != INVALID_HANDLE_VALUE {
                CloseHandle(self.job_handle);
            }
            if !self.proc_handle.is_null() && self.proc_handle != INVALID_HANDLE_VALUE {
                CloseHandle(self.proc_handle);
            }
        }
    }
}
