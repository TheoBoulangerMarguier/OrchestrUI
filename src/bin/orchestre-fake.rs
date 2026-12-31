//! Fake orchestrator for the GUI until the real process is available.

use orchestre_gui::fake;
use orchestre_gui::transport::FAKE_ADDR;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn main() {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| FAKE_ADDR.to_string());
    let listener = fake_bind(&addr);
    eprintln!("orchestre-fake listening on {addr}");
    let stop = Arc::new(AtomicBool::new(false));
    if let Err(error) = fake::serve(listener, stop) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn fake_bind(addr: &str) -> std::net::TcpListener {
    std::net::TcpListener::bind(addr).unwrap_or_else(|error| {
        eprintln!("could not bind {addr}: {error}");
        std::process::exit(1);
    })
}
