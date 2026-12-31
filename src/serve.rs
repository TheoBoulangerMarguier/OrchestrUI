//! Start `orchestre serve`. This module never starts `chat` or `run`.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// The orchestrator binary, if it can be found.
pub fn find_orchestre() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ORCHESTRE_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let name = if cfg!(windows) {
                "orchestre.exe"
            } else {
                "orchestre"
            };
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    which("orchestre")
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

/// Spawn `orchestre serve`. `stdio` forces stdin and stdout; otherwise Windows
/// uses the named pipe. `--fake` is passed only when `ORCHESTRE_FAKE` is set,
/// so a normal window talks to the stored key and never starts a live call here.
pub fn spawn_serve(stdio: bool) -> Result<Child, String> {
    let bin = find_orchestre().ok_or_else(|| "orchestre is not installed".to_string())?;
    let mut cmd = Command::new(bin);
    cmd.arg("serve");
    if stdio {
        cmd.arg("--stdio");
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null()).stdout(Stdio::null());
    }
    if std::env::var_os("ORCHESTRE_FAKE").is_some() {
        cmd.arg("--fake");
    }
    cmd.stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The window is a GUI process. A console child would flash a window.
        cmd.creation_flags(0x08000000);
    }
    cmd.spawn()
        .map_err(|error| format!("could not start orchestre serve: {error}"))
}
