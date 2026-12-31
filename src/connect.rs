//! Open a protocol client: the real named pipe when it exists, otherwise the fake server.

use crate::client::Client;
use crate::fake;
use crate::settings::ConnectChoice;
use crate::transport::{connect_fake, pipe_available, FAKE_ADDR};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub struct Connection {
    pub client: Client,
    pub label: String,
    pub fake_stop: Option<Arc<AtomicBool>>,
}

pub fn open(choice: ConnectChoice) -> Result<Connection, String> {
    match choice {
        ConnectChoice::Fake => open_fake(),
        ConnectChoice::Pipe => open_pipe(),
        ConnectChoice::Auto => {
            if pipe_available() {
                open_pipe()
            } else {
                open_fake()
            }
        }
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
            });
        }
        Err(_) => FAKE_ADDR,
    };
    let (bound, stop) = fake::spawn_background("127.0.0.1:0").map_err(|error| error.to_string())?;
    let _ = addr;
    // Give the listener thread a moment to accept.
    std::thread::sleep(std::time::Duration::from_millis(30));
    let stream = connect_fake(&bound).map_err(|error| error.to_string())?;
    let client = Client::connect(stream).map_err(|error| error.to_string())?;
    Ok(Connection {
        client,
        label: format!("fake server at {bound}"),
        fake_stop: Some(stop),
    })
}

fn open_pipe() -> Result<Connection, String> {
    #[cfg(windows)]
    {
        let name = crate::transport::orchestrator_pipe_name().map_err(|error| error.to_string())?;
        let file = crate::transport::connect_pipe(&name).map_err(|error| {
            format!(
                "could not open {name}: {error}. Start the orchestrator, or use the fake server."
            )
        })?;
        let client = Client::connect(file).map_err(|error| error.to_string())?;
        Ok(Connection {
            client,
            label: name,
            fake_stop: None,
        })
    }
    #[cfg(not(windows))]
    {
        Err("the orchestrator named pipe exists only on Windows".into())
    }
}
