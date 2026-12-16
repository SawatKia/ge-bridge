#!/usr/bin/env bash
# Runs every test layer. --help for options.
GE_OS=macos
. "$(dirname "$0")/../lib/common.sh"
ge_test "$@"
