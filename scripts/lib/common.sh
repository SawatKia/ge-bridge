# Shared helpers for scripts/linux/*.sh and scripts/macos/*.sh.
# Source it; do not run it. Plain bash 3.2+ (the version macOS ships).

set -euo pipefail

# Repo root, whatever folder the script was started from.
GE_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$GE_ROOT"

# Minimum versions. Node is needed only for the tests.
GE_MIN_NODE_MAJOR=22

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  _c_ok=$'\033[32m'; _c_warn=$'\033[33m'; _c_err=$'\033[31m'; _c_dim=$'\033[2m'; _c_bold=$'\033[1m'; _c_off=$'\033[0m'
else
  _c_ok=''; _c_warn=''; _c_err=''; _c_dim=''; _c_bold=''; _c_off=''
fi

say()  { printf '%s\n' "$*"; }
step() { printf '%s==> %s%s\n' "$_c_bold" "$*" "$_c_off"; }
ok()   { printf '%s  ok%s    %s\n' "$_c_ok" "$_c_off" "$*"; }
warn() { printf '%s  warn%s  %s\n' "$_c_warn" "$_c_off" "$*"; }
miss() { printf '%s  miss%s  %s\n' "$_c_err" "$_c_off" "$*"; }
die()  { printf '%serror:%s %s\n' "$_c_err" "$_c_off" "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

# Make cargo visible right after a fresh rustup install.
if ! have cargo && [ -x "$HOME/.cargo/bin/cargo" ]; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi

# 0 when Node is installed and new enough.
node_ok() {
  have node || return 1
  local major
  major="$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || echo 0)"
  [ "$major" -ge "$GE_MIN_NODE_MAJOR" ]
}

# Ask a yes/no question. Honors ASSUME_YES=1. Without a terminal, the answer is no.
confirm() {
  if [ "${ASSUME_YES:-0}" = 1 ]; then return 0; fi
  if [ ! -t 0 ]; then return 1; fi
  local reply
  printf '%s [y/N] ' "$1"
  read -r reply || return 1
  case "$reply" in y|Y|yes|YES) return 0 ;; *) return 1 ;; esac
}

# Installs Rust with the official rustup installer.
install_rust() {
  have curl || die "curl is needed to install Rust. Install curl, or install Rust yourself from https://rustup.rs"
  if ! curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal; then
    die "the Rust installer could not be downloaded or failed. Install Rust yourself from https://rustup.rs, then run this script again."
  fi
  export PATH="$HOME/.cargo/bin:$PATH"
}

# Release binaries, as built by `cargo build --release`.
GE_BIN_DIR="${GE_BRIDGE_TEST_BIN_DIR:-$GE_ROOT/target/release}"
GE_SERVER_BIN="$GE_BIN_DIR/ge-bridge"
GE_CLI_BIN="$GE_BIN_DIR/ge-bridge-cli"

ensure_cargo() {
  have cargo || die "cargo not found. Run scripts/$GE_OS/setup.sh first."
}

# Prints the platform name used in archive names, e.g. linux-x86_64.
platform_tag() {
  local arch
  arch="$(uname -m)"
  case "$arch" in arm64) arch=aarch64 ;; esac
  printf '%s-%s' "$GE_OS" "$arch"
}

# --- build -------------------------------------------------------------------

ge_build_usage() {
  cat <<EOF
Usage: scripts/$GE_OS/build.sh [--debug] [--dist]

Builds ge-bridge and ge-bridge-cli.
  --debug   Debug build in target/debug (faster to build, keeps log output)
  --dist    Also pack the binaries and the extension folder into
            dist/ge-bridge-<os>-<arch>/ and a .tar.gz next to it
EOF
}

ge_build() {
  local profile=release dist=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --debug) profile=debug ;;
      --dist) dist=1 ;;
      -h|--help) ge_build_usage; exit 0 ;;
      *) ge_build_usage; die "unknown option: $1" ;;
    esac
    shift
  done
  ensure_cargo
  step "cargo build ($profile)"
  if [ "$profile" = release ]; then cargo build --release; else cargo build; fi
  local out="$GE_ROOT/target/$profile"
  ok "$out/ge-bridge"
  ok "$out/ge-bridge-cli"

  if [ "$dist" = 1 ]; then
    local name dir
    name="ge-bridge-$(platform_tag)"
    dir="$GE_ROOT/dist/$name"
    step "packing $dir"
    rm -rf "$dir"
    mkdir -p "$dir"
    cp "$out/ge-bridge" "$out/ge-bridge-cli" "$dir/"
    cp -R "$GE_ROOT/extension" "$dir/extension"
    cp "$GE_ROOT/README.md" "$dir/"
    tar -C "$GE_ROOT/dist" -czf "$GE_ROOT/dist/$name.tar.gz" "$name"
    ok "$GE_ROOT/dist/$name.tar.gz"
  fi
  say ""
  say "Next: scripts/$GE_OS/run.sh   (starts the server, then load the extension; see README → Quick start)"
}

# --- test --------------------------------------------------------------------

ge_test_usage() {
  cat <<EOF
Usage: scripts/$GE_OS/test.sh [--quick] [--no-build]

Runs every test layer and stops at the first failing stage:
  1. cargo test              Rust unit tests
  2. cargo build --release   the binaries the integration tests run
  3. extension unit          node --test tests/unit/*.test.mjs
  4. integration             node --test tests/integration/*.test.mjs

  --quick      Only stages 1 and 3 (no release build, no integration tests)
  --no-build   Skip stage 2 and test the binaries already in target/release
               (or in \$GE_BRIDGE_TEST_BIN_DIR)
None of the tests reach Gemini Enterprise or touch a running ge-bridge.
EOF
}

ge_test() {
  local quick=0 build=1
  while [ $# -gt 0 ]; do
    case "$1" in
      --quick) quick=1 ;;
      --no-build) build=0 ;;
      -h|--help) ge_test_usage; exit 0 ;;
      *) ge_test_usage; die "unknown option: $1" ;;
    esac
    shift
  done
  ensure_cargo
  node_ok || die "Node.js $GE_MIN_NODE_MAJOR or later is needed for the tests (found: $(node --version 2>/dev/null || echo none)). Run scripts/$GE_OS/setup.sh."

  local names=() cmds=()
  names+=("cargo test");          cmds+=("cargo test")
  if [ "$quick" = 0 ] && [ "$build" = 1 ]; then
    names+=("cargo build release"); cmds+=("cargo build --release")
  fi
  names+=("extension unit");      cmds+=("node --test 'tests/unit/*.test.mjs'")
  if [ "$quick" = 0 ]; then
    names+=("integration");       cmds+=("node --test 'tests/integration/*.test.mjs'")
  fi

  local summary=() i start end code
  for i in "${!names[@]}"; do
    step "${names[$i]}"
    start=$(date +%s)
    set +e
    eval "${cmds[$i]}"
    code=$?
    set -e
    end=$(date +%s)
    if [ "$code" -eq 0 ]; then
      summary+=("$(printf 'PASS  %-20s %4ss' "${names[$i]}" $((end - start)))")
    else
      summary+=("$(printf 'FAIL  %-20s %4ss' "${names[$i]}" $((end - start)))")
      say ""
      printf '%s\n' "${summary[@]}"
      die "stage '${names[$i]}' failed (exit $code)"
    fi
  done
  say ""
  printf '%s\n' "${summary[@]}"
  printf '%sALL STAGES PASSED%s\n' "$_c_ok" "$_c_off"
}

# --- run ---------------------------------------------------------------------

ge_run_usage() {
  cat <<EOF
Usage: scripts/$GE_OS/run.sh [--port N] [--data-dir DIR]

Builds ge-bridge if needed and starts the server in this terminal.
There is no tray icon on $GE_OS: use the dashboard (http://127.0.0.1:<port>/)
and ge-bridge-cli instead. Stop it with Ctrl+C.
  --port N        Port for this run only (default 8787, or the saved one)
  --data-dir DIR  Keep prefs and the token in DIR instead of the user config folder
EOF
}

ge_run() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --port) [ $# -ge 2 ] || die "--port needs a value"; export GE_BRIDGE_PORT="$2"; shift ;;
      --data-dir) [ $# -ge 2 ] || die "--data-dir needs a value"; export GE_BRIDGE_DATA_DIR="$2"; shift ;;
      -h|--help) ge_run_usage; exit 0 ;;
      *) ge_run_usage; die "unknown option: $1" ;;
    esac
    shift
  done
  if [ ! -x "$GE_SERVER_BIN" ]; then
    step "no release build yet, building"
    ensure_cargo
    cargo build --release
  fi
  say "Load the browser extension once: chrome://extensions → Developer mode → Load unpacked → $GE_ROOT/extension"
  say "In another terminal: $GE_CLI_BIN doctor"
  exec "$GE_SERVER_BIN"
}
