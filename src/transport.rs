//! Byte streams for the fake server and, on Windows, the real named pipe.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

pub const FAKE_ADDR: &str = "127.0.0.1:17429";

pub trait Stream: Read + Write + Send {
    fn try_clone_box(&self) -> io::Result<Box<dyn Stream>>;
}

impl Stream for TcpStream {
    fn try_clone_box(&self) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(self.try_clone()?))
    }
}

pub fn connect_fake(addr: &str) -> io::Result<TcpStream> {
    let stream = TcpStream::connect(addr)?;
    stream.set_nodelay(true)?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    Ok(stream)
}

pub fn bind_fake(addr: &str) -> io::Result<TcpListener> {
    TcpListener::bind(addr)
}

/// Named pipe of the real orchestrator: `\\.\pipe\orchestre-<user SID>`.
#[cfg(windows)]
pub fn orchestrator_pipe_name() -> io::Result<String> {
    Ok(format!(r"\\.\pipe\orchestre-{}", current_user_sid()?))
}

#[cfg(windows)]
fn current_user_sid() -> io::Result<String> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .creation_flags(0x08000000)
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let sid = text
        .split(',')
        .nth(1)
        .map(|part| part.trim().trim_matches('"').to_string())
        .filter(|sid| sid.starts_with("S-1-"))
        .ok_or_else(|| io::Error::other("could not read the current user SID"))?;
    Ok(sid)
}

#[cfg(windows)]
pub fn connect_pipe(name: &str) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(name)
}

#[cfg(windows)]
impl Stream for std::fs::File {
    fn try_clone_box(&self) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(self.try_clone()?))
    }
}

pub fn pipe_available() -> bool {
    #[cfg(windows)]
    {
        orchestrator_pipe_name()
            .ok()
            .and_then(|name| connect_pipe(&name).ok())
            .is_some()
    }
    #[cfg(not(windows))]
    {
        false
    }
}
