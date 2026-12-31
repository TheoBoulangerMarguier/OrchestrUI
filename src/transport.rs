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
    let sid = process_user_sid(unsafe { windows::Win32::System::Threading::GetCurrentProcess() })?;
    sid_to_string(&sid)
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
        use windows::Win32::Foundation::{CloseHandle, GENERIC_READ};
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
        };
        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // Identification lets the server learn who connected. It must not be able
        // to impersonate this process. Another program can take the pipe name first.
        let handle = unsafe {
            CreateFileW(
                windows::core::PCWSTR(wide.as_ptr()),
                GENERIC_READ.0 | windows::Win32::Foundation::GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        }
        .map_err(win_error)?;
        if let Err(error) = check_server_user(handle) {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(error);
        }
        Ok(Self { handle })
    }
}

/// The pipe name can be taken by another program first. Refuse a server that
/// does not run as this user before any protocol frame is sent.
#[cfg(windows)]
fn check_server_user(handle: windows::Win32::Foundation::HANDLE) -> io::Result<()> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let mut pid = 0u32;
    unsafe { GetNamedPipeServerProcessId(handle, &mut pid) }.map_err(win_error)?;
    let process =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map_err(win_error)?;
    let server = process_user_sid(process);
    unsafe {
        let _ = CloseHandle(process);
    }
    let server = server?;
    let user = process_user_sid(unsafe { windows::Win32::System::Threading::GetCurrentProcess() })?;
    if server != user {
        return Err(io::Error::other(
            "named pipe server is not running as this user",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn process_user_sid(process: windows::Win32::Foundation::HANDLE) -> io::Result<Vec<u8>> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Security::{
        CopySid, GetLengthSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Threading::OpenProcessToken;

    let mut token = windows::Win32::Foundation::HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.map_err(win_error)?;
    let mut needed = 0u32;
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        unsafe {
            let _ = CloseHandle(token);
        }
        return Err(io::Error::other("could not read the process user"));
    }
    let mut buf = vec![0u8; needed as usize];
    let info = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    };
    if let Err(error) = info {
        unsafe {
            let _ = CloseHandle(token);
        }
        return Err(win_error(error));
    }
    let sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    let len = unsafe { GetLengthSid(sid) };
    let mut copy = vec![0u8; len as usize];
    let copied = unsafe {
        CopySid(
            len,
            windows::Win32::Security::PSID(copy.as_mut_ptr().cast()),
            sid,
        )
    };
    unsafe {
        let _ = CloseHandle(token);
    }
    copied.map_err(win_error)?;
    Ok(copy)
}

#[cfg(windows)]
fn sid_to_string(sid: &[u8]) -> io::Result<String> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::PSID;

    let mut text = windows::core::PWSTR::null();
    unsafe { ConvertSidToStringSidW(PSID(sid.as_ptr() as *mut _), &mut text) }
        .map_err(win_error)?;
    let sid = unsafe { text.to_string() }.map_err(|error| io::Error::other(error.to_string()))?;
    unsafe {
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
    }
    if sid.starts_with("S-1-") {
        Ok(sid)
    } else {
        Err(io::Error::other("could not read the current user SID"))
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
    // With an OVERLAPPED pointer, the immediate byte count is unreliable.
    // GetOverlappedResult is the count for both a completed call and a pending one.
    let started = unsafe {
        if write {
            WriteFile(handle, Some(write_buf), None, Some(&mut overlapped))
        } else {
            ReadFile(handle, Some(buf), None, Some(&mut overlapped))
        }
    };
    let result = match started {
        Ok(()) => {
            let mut done = 0u32;
            match unsafe { GetOverlappedResult(handle, &overlapped, &mut done, true) } {
                Ok(()) => Ok(done as usize),
                Err(error) => pipe_io_error(write, error),
            }
        }
        Err(error) if win32_code(&error) == 997 => {
            // ERROR_IO_PENDING
            let mut done = 0u32;
            match unsafe { GetOverlappedResult(handle, &overlapped, &mut done, true) } {
                Ok(()) => Ok(done as usize),
                Err(error) => pipe_io_error(write, error),
            }
        }
        Err(error) => pipe_io_error(write, error),
    };
    unsafe {
        let _ = CloseHandle(event);
    }
    result
}

#[cfg(windows)]
fn pipe_io_error(write: bool, error: windows::core::Error) -> io::Result<usize> {
    let code = win32_code(&error);
    if !write && matches!(code, 109 | 233) {
        Ok(0)
    } else {
        Err(win_error(error))
    }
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn pipe_client_accepts_a_server_running_as_the_same_user() {
        let name = format!(
            r"\\.\pipe\orchestre-gui-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let server_name = name.clone();
        let (ready_tx, ready_rx) = mpsc::channel();
        let server = thread::spawn(move || serve_one(&server_name, ready_tx));
        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("test pipe was not created");
        let mut client = connect_pipe(&name).expect("same-user pipe server");
        client.write_all(b"ping").expect("client write");
        let mut buf = [0u8; 4];
        client.read_exact(&mut buf).expect("client read");
        assert_eq!(&buf, b"pong");
        server.join().expect("server thread").expect("server");
    }

    fn serve_one(name: &str, ready: mpsc::Sender<()>) -> io::Result<()> {
        use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile, PIPE_ACCESS_DUPLEX};
        use windows::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_TYPE_BYTE, PIPE_WAIT,
        };

        let wide: Vec<u16> = std::ffi::OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe {
            CreateNamedPipeW(
                windows::core::PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_WAIT,
                1,
                64,
                64,
                0,
                None,
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            let _ = ready.send(());
            return Err(io::Error::last_os_error());
        }
        let _ = ready.send(());
        let connected = unsafe { ConnectNamedPipe(handle, None) };
        if connected.is_err() {
            let code = io::Error::last_os_error().raw_os_error();
            // ERROR_PIPE_CONNECTED: the client arrived before ConnectNamedPipe.
            if code != Some(535) {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(io::Error::last_os_error());
            }
        }
        let mut buf = [0u8; 4];
        let mut read = 0u32;
        unsafe { ReadFile(handle, Some(&mut buf), Some(&mut read), None) }.map_err(win_error)?;
        if &buf[..read as usize] != b"ping" {
            unsafe {
                let _ = DisconnectNamedPipe(handle);
                let _ = CloseHandle(handle);
            }
            return Err(io::Error::other("server did not receive ping"));
        }
        let mut written = 0u32;
        unsafe { WriteFile(handle, Some(b"pong"), Some(&mut written), None) }.map_err(win_error)?;
        unsafe {
            let _ = DisconnectNamedPipe(handle);
            let _ = CloseHandle(handle);
        }
        Ok(())
    }
}
