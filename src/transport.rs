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
pub fn connect_pipe(name: &str) -> io::Result<PipeConn> {
    PipeConn::connect(name)
}

/// Overlapped named-pipe client. A synchronous `File` serializes ReadFile and
/// WriteFile on duplicated handles, so a blocked reader would stall the writer
/// after `hello` and `start_session` would never leave the process.
#[cfg(windows)]
pub struct PipeConn {
    handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for PipeConn {}

#[cfg(windows)]
impl PipeConn {
    fn connect(name: &str) -> io::Result<Self> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::GENERIC_READ;
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe {
            CreateFileW(
                windows::core::PCWSTR(wide.as_ptr()),
                GENERIC_READ.0 | windows::Win32::Foundation::GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
        }
        .map_err(win_error)?;
        Ok(Self { handle })
    }
}

#[cfg(windows)]
impl Drop for PipeConn {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(windows)]
fn win_error(error: windows::core::Error) -> io::Error {
    io::Error::from_raw_os_error((error.code().0 as u32 & 0xffff) as i32)
}

#[cfg(windows)]
fn win32_code(error: &windows::core::Error) -> u32 {
    error.code().0 as u32 & 0xffff
}

#[cfg(windows)]
fn overlapped_transfer(
    handle: windows::Win32::Foundation::HANDLE,
    write: bool,
    buf: &mut [u8],
    write_buf: &[u8],
) -> io::Result<usize> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
    use windows::Win32::System::Threading::CreateEventW;
    use windows::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};

    let event = unsafe { CreateEventW(None, true, false, windows::core::PCWSTR::null()) }
        .map_err(win_error)?;
    let mut overlapped = OVERLAPPED {
        hEvent: event,
        ..Default::default()
    };
    let mut transferred = 0u32;
    let started = unsafe {
        if write {
            WriteFile(
                handle,
                Some(write_buf),
                Some(&mut transferred),
                Some(&mut overlapped),
            )
        } else {
            ReadFile(
                handle,
                Some(buf),
                Some(&mut transferred),
                Some(&mut overlapped),
            )
        }
    };
    let result = match started {
        Ok(()) => Ok(transferred as usize),
        Err(error) if win32_code(&error) == 997 => {
            // ERROR_IO_PENDING
            let mut done = 0u32;
            match unsafe { GetOverlappedResult(handle, &overlapped, &mut done, true) } {
                Ok(()) => Ok(done as usize),
                Err(error) => {
                    let code = win32_code(&error);
                    if !write && matches!(code, 109 | 233) {
                        Ok(0)
                    } else {
                        Err(win_error(error))
                    }
                }
            }
        }
        Err(error) => {
            let code = win32_code(&error);
            if !write && matches!(code, 109 | 233) {
                Ok(0)
            } else {
                Err(win_error(error))
            }
        }
    };
    unsafe {
        let _ = CloseHandle(event);
    }
    result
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
impl io::Read for PipeConn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        overlapped_transfer(self.handle, false, buf, &[])
    }
}

#[cfg(windows)]
impl io::Write for PipeConn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut unused = [];
        overlapped_transfer(self.handle, true, &mut unused, buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        // FlushFileBuffers waits until the server has read the bytes. The
        // protocol reader is already waiting for the reply, so a flush here
        // would stall the writer thread.
        Ok(())
    }
}

#[cfg(windows)]
impl Stream for PipeConn {
    fn try_clone_box(&self) -> io::Result<Box<dyn Stream>> {
        use windows::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
        use windows::Win32::System::Threading::GetCurrentProcess;
        let mut dup = HANDLE::default();
        unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                self.handle,
                GetCurrentProcess(),
                &mut dup,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )
        }
        .map_err(win_error)?;
        Ok(Box::new(PipeConn { handle: dup }))
    }
}
