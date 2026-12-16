# AGENTS.md

Rules for AI coding agents working in this repo. The README's [For AI agents](README.md#for-ai-agents) section has the same steps with more context.

## What this is

A Rust server (`src/`, binaries `ge-bridge` and `ge-bridge-cli`) plus a Chromium MV3 extension (`extension/`). The server exposes OpenAI/Anthropic-compatible endpoints on `127.0.0.1:8787` and relays each turn to a signed-in Gemini Enterprise tab through the extension.

## Commands (run from the repo root)

| | Linux / macOS | Windows (PowerShell) |
| --- | --- | --- |
| Check prerequisites, change nothing | `scripts/<os>/setup.sh --check` | `scripts\windows\setup.ps1 -Check` |
| Install missing tools (ask the user first) | `scripts/<os>/setup.sh --yes` | `scripts\windows\setup.ps1 -Yes` |
| Build | `scripts/<os>/build.sh` | `scripts\windows\build.ps1` |
| Fast tests while iterating | `scripts/<os>/test.sh --quick` | `scripts\windows\test.ps1 -Quick` |
| All tests before you finish | `scripts/<os>/test.sh` | `scripts\windows\test.ps1` |
| Start the server | `scripts/<os>/run.sh` | `scripts\windows\run.ps1` |

`<os>` is `linux` or `macos`. Every script exits non-zero on failure; `test` ends with `ALL STAGES PASSED`.

Run an isolated server so you never touch the user's real token or prefs:

```bash
GE_BRIDGE_PORT=18787 GE_BRIDGE_DATA_DIR="$(mktemp -d)" target/release/ge-bridge
```

`ge-bridge-cli` reads the same two variables.

## Rules

- Write a failing test first. Rust logic: inline `#[cfg(test)]`. Extension logic: `extension/lib/*.js` + `tests/unit/`. Anything over HTTP/WebSocket: `tests/integration/` with the fake extension in `tests/support/`.
- Keep `chrome.*`, DOM and WebSocket code thin; put testable logic in `extension/lib/`.
- Windows-only code (tray, Credential Manager) stays behind `#[cfg(windows)]` so Linux and macOS build without desktop libraries.
- No new compiler warnings. No new dependencies in `scripts/` or `tools/` (plain bash, PowerShell, Node).
- Docs follow the code: a renamed CLI command, endpoint, script option or tray item updates README.md and this file in the same change.
- Never commit a real pairing token, screenshot or chat log. Use `gemb_YOUR_PAIRING_TOKEN` in docs.
- Don't add size, memory or speed figures unless you measured them and say how.

## What needs a human

Loading the extension in a browser and signing in to Gemini Enterprise. Until then `ge-bridge-cli doctor` reports the extension as not connected and chat requests fail with an error that says so; that is expected. No test reaches Gemini, and changes to `extension/content.js` need a manual check on a live tab.
