//! Open a protocol client on `orchestre serve`. The fake server is only a fallback.

use crate::client::Client;
use crate::fake;
use crate::serve::spawn_serve;
use crate::settings::ConnectChoice;
#[cfg(not(windows))]
use crate::transport::ServeStdio;
use crate::transport::{connect_fake, FAKE_ADDR};
use std::process::Child;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

pub struct Connection {
    pub client: Client,
    pub label: String,
    pub fake_stop: Option<Arc<AtomicBool>>,
    serve_child: Option<Child>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(stop) = &self.fake_stop {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(child) = &mut self.serve_child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn open(choice: ConnectChoice) -> Result<Connection, String> {
    match choice {
        ConnectChoice::Fake => open_fake(),
        ConnectChoice::Pipe => open_serve(),
        ConnectChoice::Auto => match open_serve() {
            Ok(connection) => Ok(connection),
            Err(_) => open_fake(),
        },
    }
}

fn open_fake() -> Result<Connection, String> {
    let addr = match connect_fake(FAKE_ADDR) {
        Ok(stream) => {
            let client = Client::connect(stream).map_err(|error| error.to_string())?;
            return Ok(Connection {
                client,
                label: format!("fake server at {FAKE_ADDR}"),
                fake_stop: None,
                serve_child: None,
            });
        }
        Err(_) => FAKE_ADDR,
    };
    let (bound, stop) = fake::spawn_background("127.0.0.1:0").map_err(|error| error.to_string())?;
    let _ = addr;
    // Give the listener thread a moment to accept.
    std::thread::sleep(Duration::from_millis(30));
    let stream = connect_fake(&bound).map_err(|error| error.to_string())?;
    let client = Client::connect(stream).map_err(|error| error.to_string())?;
    Ok(Connection {
        client,
        label: format!("fake server at {bound}"),
        fake_stop: Some(stop),
        serve_child: None,
    })
}

fn open_serve() -> Result<Connection, String> {
    #[cfg(windows)]
    {
        open_windows_pipe()
    }
    #[cfg(not(windows))]
    {
        open_stdio()
    }
}

#[cfg(windows)]
fn open_windows_pipe() -> Result<Connection, String> {
    let name = crate::transport::orchestrator_pipe_name().map_err(|error| error.to_string())?;
    if crate::transport::pipe_listening(&name) {
        return connect_named(&name, None).map_err(|(error, _)| error);
    }
    let mut child = spawn_serve(false)?;
    for _ in 0..100 {
        if crate::transport::pipe_listening(&name) {
            match connect_named(&name, Some(child)) {
                Ok(connection) => return Ok(connection),
                Err((_error, Some(returned))) => child = returned,
                Err((error, None)) => return Err(error),
            }
        } else if child.try_wait().ok().flatten().is_some() {
            return Err("orchestre serve exited before the named pipe was ready".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(format!(
        "could not open {name}. Start orchestre serve, or use the fake server."
    ))
}

#[cfg(windows)]
fn connect_named(
    name: &str,
    mut child: Option<Child>,
) -> Result<Connection, (String, Option<Child>)> {
    let file = match crate::transport::connect_pipe(name) {
        Ok(file) => file,
        Err(error) => {
            return Err((format!("could not open {name}: {error}"), child));
        }
    };
    match Client::connect(file) {
        Ok(client) => Ok(Connection {
            client,
            label: name.to_string(),
            fake_stop: None,
            serve_child: child,
        }),
        Err(error) => {
            if let Some(child) = &mut child {
                let _ = child.kill();
                let _ = child.wait();
            }
            Err((error.to_string(), None))
        }
    }
}

#[cfg(not(windows))]
fn open_stdio() -> Result<Connection, String> {
    let mut child = spawn_serve(true)?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "orchestre serve stdin was not piped".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "orchestre serve stdout was not piped".to_string())?;
    let client = Client::connect(ServeStdio::new(stdin, stdout)).map_err(|error| {
        let _ = child.kill();
        error.to_string()
    })?;
    Ok(Connection {
        client,
        label: "orchestre serve --stdio".into(),
        fake_stop: None,
        serve_child: Some(child),
    })
}
