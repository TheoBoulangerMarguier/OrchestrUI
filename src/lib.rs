//! Client core for the Orchestre GUI. The window lives in the binary.

pub mod client;
pub mod connect;
pub mod fake;
pub mod frames;
pub mod model;
pub mod safety;
pub mod serve;
pub mod settings;
pub mod transport;

/// Returns a fixed banner so tests can confirm the library links.
pub fn toolchain_banner() -> &'static str {
    "orchestre-gui toolchain ok"
}

#[cfg(test)]
mod tests {
    use super::toolchain_banner;
    use crate::client::{wait_until, Client};
    use crate::fake;
    use crate::model::{SessionView, TranscriptItem};
    use crate::transport::connect_fake;
    use orchestre_protocol::{Command, Decision, Scope};

    #[test]
    fn banner_is_stable() {
        assert_eq!(toolchain_banner(), "orchestre-gui toolchain ok");
    }

    #[test]
    fn fake_server_runs_a_turn_through_approval() {
        let (addr, stop) = fake::spawn_background("127.0.0.1:0").unwrap();
        let stream = connect_fake(&addr).unwrap();
        let client = Client::connect(stream).unwrap();
        let mut view = SessionView::default();
        wait_until(&client, &mut view, |_| true);

        client
            .send(Command::StartSession {
                workspace: "project".into(),
                eval: false,
                overrides: Default::default(),
                trust: None,
            })
            .unwrap();
        wait_until(&client, &mut view, |view| {
            view.last_error.as_deref() == Some("do you trust this folder?")
        });
        assert_eq!(
            view.last_error.as_deref(),
            Some("do you trust this folder?")
        );

        view.last_error = None;
        client
            .send(Command::StartSession {
                workspace: "project".into(),
                eval: false,
                overrides: Default::default(),
                trust: Some(true),
            })
            .unwrap();
        wait_until(&client, &mut view, |view| view.session_id.is_some());
        assert!(view.trusted);

        client
            .send(Command::SendMessage {
                text: "hello".into(),
            })
            .unwrap();
        wait_until(&client, &mut view, |view| view.permission.is_some());
        let request_id = view.permission.as_ref().unwrap().request_id.clone();
        assert!(view
            .items
            .iter()
            .any(|item| matches!(item, TranscriptItem::Diff { path, .. } if path == "notes.txt")));

        client
            .send(Command::Answer {
                request_id,
                decision: Decision::Deny,
                scope: Scope::Once,
            })
            .unwrap();
        wait_until(&client, &mut view, |view| view.ended.is_some());
        assert!(view.permission.is_none());
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn send_during_a_turn_is_busy() {
        let (addr, stop) = fake::spawn_background("127.0.0.1:0").unwrap();
        let stream = connect_fake(&addr).unwrap();
        let client = Client::connect(stream).unwrap();
        let mut view = SessionView::default();
        client
            .send(Command::StartSession {
                workspace: "project".into(),
                eval: false,
                overrides: Default::default(),
                trust: Some(false),
            })
            .unwrap();
        wait_until(&client, &mut view, |view| view.session_id.is_some());
        client
            .send(Command::SendMessage { text: "one".into() })
            .unwrap();
        wait_until(&client, &mut view, |view| {
            view.running || view.permission.is_some()
        });
        client
            .send(Command::SendMessage { text: "two".into() })
            .unwrap();
        wait_until(&client, &mut view, |view| {
            view.last_error.as_deref() == Some("a turn is running")
        });
        assert_eq!(view.last_error.as_deref(), Some("a turn is running"));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
