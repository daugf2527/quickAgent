//! Locate packaged assets without changing the host process environment.

use std::path::PathBuf;

pub(crate) fn root() -> PathBuf {
    if let Some(root) = std::env::var_os("GROW_RESOURCES_DIR") {
        return PathBuf::from(root);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let mac = dir.parent().map(|contents| contents.join("Resources"));
        for path in std::iter::once(dir.to_path_buf()).chain(mac) {
            if path.join("src/server/builtin_plugins").is_dir()
                || path.join("bundled_plugins").is_dir()
                || path.join("frontend/dist/index.html").is_file()
            {
                return path;
            }
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
