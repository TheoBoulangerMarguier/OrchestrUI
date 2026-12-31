# Toolkit

The client uses **GPUI 0.3** and **GPUI Kit 1.2**. Slint 1.19 stays the recorded runner-up. It was not spiked.

## Why GPUI

The Windows spike on branch `cursor/gui-a558` (commit `eec2e85`, workflow run `52882956413`) opened a real window, kept idle CPU under 1%, ran a terminal, composed Japanese, and exposed Allow and Deny to UI Automation.

The design switches toolkit only when GPUI fails IME, Narrator, or presentation and the fix is not local. Those hard checks did not fail:

- Japanese composition committed `日本`. Enter during composition did not send. Leaving the field left preedit text, which is the known blur gap.
- UI Automation named Deny and Allow, read the last transcript line, and invoking Allow recorded the decision.
- The window kept drawing under a key flood. PresentMon recorded no presents on the Hyper-V runner, including while screenshots showed a live window, so the present-gap test is unmeasured rather than failed.
- Streaming and log-scroll medians sat on the 60 Hz vsync. The p95 missed 16.7 ms on that runner.

A Slint rewrite would discard a stack that already painted the spike shell without a matching Slint measurement on the same runner.

## What stays open

Remeasure Pinyin, Narrator, and frame presentation on a Windows 10 PC. The GitHub runner is Windows Server 2025 with a Hyper-V display.

## Protocol pin

Message types come from Orchestre commit `e4bf58dd78fd2327af6e3172ea04d66c5f563f2b34e37c58dbe745e621979379`. Cargo cannot fetch that repository (`mismatched algorithms: client sha1; server sha256`), so the crate is vendored in `vendor/orchestre-protocol`.
