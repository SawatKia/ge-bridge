#!/usr/bin/env bash
# Runs every test layer. --help for options.
GE_OS=linux
. "$(dirname "$0")/../lib/common.sh"
ge_test "$@"
