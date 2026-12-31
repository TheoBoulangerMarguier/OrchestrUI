# Orchestre GUI

Windows GUI client for the Orchestre orchestrator. GPUI 0.3 and GPUI Kit 1.2. Protocol types are vendored from Orchestre commit `398baef` in `vendor/orchestre-protocol`. The window talks to `orchestre serve`. It does not scrape `orchestre chat` or `orchestre run`.

## Commands

```text
cargo build
cargo test
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
cargo audit
gitleaks git --redact --verbose --exit-code 1
```

Install missing tools when needed:

```text
rustup component add rustfmt clippy
cargo install cargo-audit --locked --version 0.23.0
```

CI downloads gitleaks 8.30.1 for the secret scan. Locally, install that same release if `gitleaks` is not already on `PATH`.

Windows CI is the proof that the window builds. A Linux build is only a development aid.

## Done

`cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-targets --all-features`, `cargo audit`, and `gitleaks git --redact --verbose --exit-code 1` all pass.
