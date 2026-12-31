//! Talk to `orchestre serve`. Tests never call a live model.

use orchestre_gui::connect::open;
use orchestre_gui::model::{SessionView, TranscriptItem};
use orchestre_gui::settings::ConnectChoice;
use orchestre_protocol::Command;
use std::path::PathBuf;
use std::time::Duration;

#[test]
fn serve_hello_starts_a_fake_turn_and_auto_falls_back_when_serve_is_missing() {
    let Some(bin) = orchestre_bin() else {
        if std::env::var_os("ORCHESTRE_REQUIRE_SERVE").is_some() {
            panic!("ORCHESTRE_BIN is required for the serve connection test");
        }
        eprintln!("skipping serve connection test; set ORCHESTRE_BIN");
        return;
    };

    let home = tempfile::tempdir().unwrap();
    let workspace = home.path().join("proj");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("hello.txt"), "hello\n").unwrap();

    // The child inherits these. The fake provider is the only provider this test uses.
    unsafe {
        std::env::set_var("ORCHESTRE_BIN", &bin);
        std::env::set_var("ORCHESTRE_HOME", home.path());
        std::env::set_var("ORCHESTRE_FAKE", "1");
    }

    {
        let connection = open(ConnectChoice::Pipe).expect("connect to orchestre serve");
        assert!(
            !connection.label.contains("fake server"),
            "expected serve, got {}",
            connection.label
        );
        #[cfg(windows)]
        assert!(
            connection.label.contains(r"\pipe\orchestre-"),
            "expected the named pipe, got {}",
            connection.label
        );
        #[cfg(not(windows))]
        assert_eq!(connection.label, "orchestre serve --stdio");

        let mut view = SessionView::default();
        wait_for(&connection.client, &mut view, |view| view.welcomed);
        assert!(view.welcomed, "serve did not answer hello with welcome");

        connection
            .client
            .send(Command::StartSession {
                workspace: workspace.to_string_lossy().into_owned(),
                eval: false,
                overrides: Default::default(),
                trust: Some(false),
            })
            .unwrap();
        wait_for(&connection.client, &mut view, |view| {
            view.session_id.is_some() || view.last_error.is_some()
        });
        assert!(
            view.session_id.is_some(),
            "start_session failed: welcomed={} last_error={:?} code={:?}",
            view.welcomed,
            view.last_error,
            view.last_error_code
        );

        connection
            .client
            .send(Command::SendMessage {
                text: "say hello".into(),
            })
            .unwrap();
        wait_for(&connection.client, &mut view, |view| view.ended.is_some());
        assert!(
            view.ended.is_some(),
            "turn did not end: last_error={:?} items={:?}",
            view.last_error,
            view.items
        );
        assert!(
            view.items.iter().any(|item| matches!(
                item,
                TranscriptItem::Assistant { text } if text.contains("fake provider")
            )),
            "expected the fake provider reply, ended={:?} last_error={:?} items: {:?}",
            view.ended,
            view.last_error,
            view.items
        );
    }

    let missing = home.path().join("missing-orchestre");
    unsafe {
        std::env::set_var("ORCHESTRE_BIN", &missing);
        std::env::set_var("PATH", "");
    }
    // The previous serve process exits when its client disconnects.
    std::thread::sleep(Duration::from_millis(200));
    let connection = open(ConnectChoice::Auto).expect("fake fallback");
    assert!(
        connection.label.contains("fake server"),
        "expected the fake server, got {}",
        connection.label
    );
}

fn wait_for(
    client: &orchestre_gui::client::Client,
    view: &mut SessionView,
    mut pred: impl FnMut(&SessionView) -> bool,
) {
    for _ in 0..400 {
        client.drain(view);
        if pred(view) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn orchestre_bin() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ORCHESTRE_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    orchestre_gui::serve::find_orchestre()
}
