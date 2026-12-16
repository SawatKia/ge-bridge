#!/usr/bin/env bash
# Checks and installs what ge-bridge needs on macOS, then downloads the Rust crates.
GE_OS=macos
. "$(dirname "$0")/../lib/common.sh"

usage() {
  cat <<EOF
Usage: scripts/macos/setup.sh [--check] [--yes]

Gets this Mac ready to build and test ge-bridge:
  - Xcode Command Line Tools (the C linker)
  - Rust (cargo), from the official rustup installer
  - Node.js $GE_MIN_NODE_MAJOR or later, only for the tests (installed with Homebrew if you have it)
Then runs "cargo fetch" so later builds work offline.

  --check   Only report what is missing. Exits 1 if anything required is missing.
  --yes     Install what is missing without asking (for scripts and AI agents).
Without a terminal and without --yes, nothing is installed (same as --check).
EOF
}

CHECK_ONLY=0
ASSUME_YES=0
while [ $# -gt 0 ]; do
  case "$1" in
    --check) CHECK_ONLY=1 ;;
    --yes|-y) ASSUME_YES=1 ;;
    -h|--help) usage; exit 0 ;;
    *) usage; die "unknown option: $1" ;;
  esac
  shift
done
export ASSUME_YES

missing=0
step "Checking prerequisites"

have git && ok "git $(git --version | awk '{print $3}')" || warn "git not found (only needed to clone and update the repo)"

if xcode-select -p >/dev/null 2>&1; then
  ok "Xcode Command Line Tools ($(xcode-select -p))"
elif [ "$CHECK_ONLY" = 0 ] && confirm "Install the Xcode Command Line Tools? (macOS opens a dialog)"; then
  xcode-select --install || true
  miss "Finish the Xcode Command Line Tools install in the dialog, then run this script again."; missing=1
else
  miss "Xcode Command Line Tools. Install with: xcode-select --install"; missing=1
fi

if have cargo; then
  ok "Rust $(cargo --version | awk '{print $2}')"
elif [ "$CHECK_ONLY" = 1 ]; then
  miss "Rust. Install from https://rustup.rs or run this script with --yes"; missing=1
elif confirm "Install Rust with the official rustup installer (https://rustup.rs)?"; then
  install_rust
  ok "Rust $(cargo --version | awk '{print $2}') (open a new terminal, or run: source \"\$HOME/.cargo/env\")"
else
  miss "Rust. Install from https://rustup.rs or run this script with --yes"; missing=1
fi

if node_ok; then
  ok "Node.js $(node --version) (for the tests)"
elif [ "$CHECK_ONLY" = 0 ] && have brew && confirm "Install Node.js with Homebrew (brew install node)?"; then
  brew install node
  ok "Node.js $(node --version)"
else
  warn "Node.js $GE_MIN_NODE_MAJOR+ not found (found: $(node --version 2>/dev/null || echo none)). Only the tests need it."
  warn "  Install it from https://nodejs.org or with Homebrew: brew install node"
fi

if [ "$missing" = 1 ]; then
  say ""
  die "some prerequisites are missing (see above). Fix them, then run this script again."
fi

if [ "$CHECK_ONLY" = 0 ]; then
  step "Downloading Rust crates (cargo fetch)"
  cargo fetch
fi

say ""
ok "Ready. Next steps:"
say "  scripts/macos/build.sh    build target/release/ge-bridge and ge-bridge-cli"
say "  scripts/macos/test.sh     run every test layer"
say "  scripts/macos/run.sh      start the server (no tray icon on macOS; dashboard at http://127.0.0.1:8787/)"
