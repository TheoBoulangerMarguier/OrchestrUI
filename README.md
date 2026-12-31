# Orchestre GUI

Windows client for the Orchestre orchestrator. The window is GPUI 0.3 with GPUI Kit 1.2. It speaks the protocol vendored from Orchestre `398baef`. A newer minor only adds message types, which the window ignores. A client whose `hello` minor is 0 can still connect.

The window connects to `orchestre serve`. On Windows that endpoint is the named pipe `\\.\pipe\orchestre-<user SID>`. The first frame is `hello`. The GUI does not scrape `orchestre chat` or `orchestre run`.

If `orchestre serve` is not already running, the window starts it when `orchestre` is on `PATH`, next to `orchestre-gui.exe`, or named by `ORCHESTRE_BIN`. If serve cannot be started, the window uses the local fake server and says so in the session list. The fake server never calls a model.

`--fake` on serve, or `ORCHESTRE_FAKE`, makes the orchestrator use its fake provider. Without a stored key, a real serve process answers `start_session` with `config` and makes no network call.

## Run

```text
orchestre serve
cargo run --bin orchestre-gui
cargo run --bin orchestre-gui -- --demo
cargo run --bin orchestre-fake
```

On a platform without named pipes, `orchestre serve --stdio` is the same protocol on stdin and stdout. The Linux window is only a development aid and uses that stdio endpoint.

`--demo` opens a trusted session and sends one message. Use it with the fake server, or with `orchestre serve --fake`.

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
