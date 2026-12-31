# Orchestre GUI

Windows client for the Orchestre orchestrator. The window is GPUI 0.3 with GPUI Kit 1.2. It speaks protocol 1.0.

Until the orchestrator speaks protocol 1.0 on its named pipe, the GUI starts a local fake server that speaks the same protocol. The fake server never calls a model.

Orchestre `a22aeb3` includes the MS2 command-line client. That client is a text chat and a one-shot `run`. It does not read protocol commands and it does not open the named pipe. The GUI therefore stays on the fake server. Scraping the chat text would not be a protocol connection.

## Run

```text
cargo run --bin orchestre-gui
cargo run --bin orchestre-gui -- --demo
cargo run --bin orchestre-fake
```

`--demo` opens a trusted fake session and sends one message, so the permission prompt appears.

Settings live in `%APPDATA%\Orchestre\gui.toml`. They never hold an API key.

## Checks

```text
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
cargo audit
gitleaks git --redact --verbose --exit-code 1
```

See `docs/install.md` for the Windows zip and per-user install script, and `docs/toolkit.md` for the toolkit choice.

The orchestrator lives in the `Orchestre` repository.
