//! Resolve tools for both the installed plugin and the packager.
use std::{env, path::PathBuf};

pub fn executable(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", env::consts::EXE_SUFFIX);
    // In particular, never search the open working copy before PATH on Windows.
    for dir in
        env::split_paths(&env::var_os("PATH").unwrap_or_default()).filter(|p| p.is_absolute())
    {
        let path = dir.join(&file);
        if path.is_file() {
            return Some(path);
        }
        #[cfg(windows)]
        if name == "winc"
            && dir.join("winc.cmd").is_file()
            && let Some(parent) = dir.parent()
        {
            let installed = parent.join("winc.exe");
            if installed.is_file() {
                return Some(installed);
            }
        }
    }
    None
}
