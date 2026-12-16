#!/usr/bin/env bash
# Starts the ge-bridge server in this terminal. --help for options.
GE_OS=linux
. "$(dirname "$0")/../lib/common.sh"
ge_run "$@"
