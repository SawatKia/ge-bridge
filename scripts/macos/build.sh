#!/usr/bin/env bash
# Builds ge-bridge and ge-bridge-cli. --help for options.
GE_OS=macos
. "$(dirname "$0")/../lib/common.sh"
ge_build "$@"
