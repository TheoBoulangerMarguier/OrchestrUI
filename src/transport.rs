//! Byte streams for the fake server, `orchestre serve` stdio, and the Windows named pipe.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{ChildStdin, ChildStdout};
use std::sync::{Arc, Mutex};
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

/// Stdio of a child `orchestre serve --stdio`. The child handle stays with the connection.
pub struct ServeStdio {
    stdin: Arc<Mutex<ChildStdin>>,
    stdout: Arc<Mutex<ChildStdout>>,
}

impl ServeStdio {
    pub fn new(stdin: ChildStdin, stdout: ChildStdout) -> Self {
        Self {
            stdin: Arc::new(Mutex::new(stdin)),
            stdout: Arc::new(Mutex::new(stdout)),
        }
    }
}

impl Read for ServeStdio {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stdout
            .lock()
            .map_err(|_| io::Error::other("serve stdout lock poisoned"))?
            .read(buf)
    }
}

impl Write for ServeStdio {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stdin
            .lock()
            .map_err(|_| io::Error::other("serve stdin lock poisoned"))?
            .write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stdin
            .lock()
            .map_err(|_| io::Error::other("serve stdin lock poisoned"))?
            .flush()
    }
}

impl Stream for ServeStdio {
    fn try_clone_box(&self) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(Self {
            stdin: Arc::clone(&self.stdin),
            stdout: Arc::clone(&self.stdout),
        }))
    }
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

/// True when a named-pipe instance is waiting. This does not connect, because
/// `orchestre serve` handles one client and exits when that client disconnects.
#[cfg(windows)]
pub fn pipe_listening(name: &str) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = OsStr::new(name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        windows::Win32::System::Pipes::WaitNamedPipeW(windows::core::PCWSTR(wide.as_ptr()), 50)
            .as_bool()
    }
}

#[cfg(windows)]
impl Stream for std::fs::File {
    fn try_clone_box(&self) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(self.try_clone()?))
    }
}
