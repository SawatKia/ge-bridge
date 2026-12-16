#!/usr/bin/env bash
# Checks and installs what ge-bridge needs on Linux, then downloads the Rust crates.
GE_OS=linux
. "$(dirname "$0")/../lib/common.sh"

usage() {
  cat <<EOF
Usage: scripts/linux/setup.sh [--check] [--yes]

Gets this machine ready to build and test ge-bridge:
  - a C compiler and linker (cc), from your package manager
  - Rust (cargo), from the official rustup installer
  - Node.js $GE_MIN_NODE_MAJOR or later, only for the tests (not installed for you)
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

# Package manager command that installs a C toolchain, or empty.
toolchain_install_cmd() {
  local sudo=""
  [ "$(id -u)" -ne 0 ] && sudo="sudo "
  if have apt-get; then echo "${sudo}apt-get update && ${sudo}apt-get install -y build-essential curl"
  elif have dnf; then echo "${sudo}dnf install -y gcc make curl"
  elif have pacman; then echo "${sudo}pacman -S --needed --noconfirm base-devel curl"
  elif have zypper; then echo "${sudo}zypper install -y gcc make curl"
  elif have apk; then echo "${sudo}apk add build-base curl"
  fi
}

missing=0
step "Checking prerequisites"

have git && ok "git $(git --version | awk '{print $3}')" || warn "git not found (only needed to clone and update the repo)"

if have cc || have gcc || have clang; then
  ok "C compiler/linker ($(command -v cc || command -v gcc || command -v clang))"
else
  cmd="$(toolchain_install_cmd)"
  if [ "$CHECK_ONLY" = 1 ]; then
    miss "C compiler/linker. Install with: ${cmd:-your package manager's gcc/build tools}"; missing=1
  elif [ -n "$cmd" ] && confirm "Install a C toolchain with: $cmd ?"; then
    sh -c "$cmd"
    ok "C toolchain installed"
  else
    miss "C compiler/linker. Install with: ${cmd:-your package manager's gcc/build tools}"; missing=1
  fi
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
else
  warn "Node.js $GE_MIN_NODE_MAJOR+ not found (found: $(node --version 2>/dev/null || echo none)). Only the tests need it."
  warn "  Install it from https://nodejs.org or with nvm: nvm install --lts"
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
say "  scripts/linux/build.sh    build target/release/ge-bridge and ge-bridge-cli"
say "  scripts/linux/test.sh     run every test layer"
say "  scripts/linux/run.sh      start the server (no tray icon on Linux; dashboard at http://127.0.0.1:8787/)"
