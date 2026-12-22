//! Cross-platform process and path primitives shared by the host runtime and
//! desktop client (Linux / Windows / macOS).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Windows `CREATE_NO_WINDOW` process creation flag so background helper
/// processes never flash a console window on Windows desktops.
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Configure an existing `std::process::Command` to stay windowless on Windows.
pub fn configure_bg_command(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Create a `std::process::Command` configured to stay windowless on Windows.
pub fn bg_command(program: impl AsRef<OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    configure_bg_command(&mut cmd);
    cmd
}

/// Create a `tokio::process::Command` configured to stay windowless on Windows.
pub fn bg_tokio_command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Strip Windows extended-length verbatim prefixes (`\\?\C:\...`, `\\?\UNC\...`,
/// or forward-slash `//?/C:/...`, `//?/UNC/...`) from a path string.
/// No-op on regular POSIX and Windows paths.
pub fn strip_verbatim_prefix_str(raw: &str) -> String {
    if let Some(unc) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix("//?/UNC/"))
    {
        return format!(r"\\{unc}");
    }
    if let Some(rest) = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
    {
        return rest.to_owned();
    }
    raw.to_owned()
}

/// Strip Windows extended-length verbatim prefixes from a `Path`.
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    PathBuf::from(strip_verbatim_prefix_str(&path.to_string_lossy()))
}

/// Format an OS path cleanly without Windows `\\?\` verbatim prefixes.
pub fn display_path(path: &Path) -> String {
    strip_verbatim_prefix_str(&path.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_verbatim_prefix_handles_windows_unc_forward_slash_and_posix() {
        assert_eq!(
            strip_verbatim_prefix_str(r"\\?\C:\Users\dev\repo"),
            r"C:\Users\dev\repo"
        );
        assert_eq!(
            strip_verbatim_prefix_str("//?/C:/Users/dev/repo"),
            "C:/Users/dev/repo"
        );
        assert_eq!(
            strip_verbatim_prefix_str(r"\\?\UNC\server\share\file.txt"),
            r"\\server\share\file.txt"
        );
        assert_eq!(
            strip_verbatim_prefix_str("//?/UNC/server/share/file.txt"),
            r"\\server/share/file.txt"
        );
        assert_eq!(
            strip_verbatim_prefix_str("/home/dev/repo"),
            "/home/dev/repo"
        );
        assert_eq!(
            display_path(Path::new(r"\\?\D:\project\quickAgent")),
            r"D:\project\quickAgent"
        );
    }
}
