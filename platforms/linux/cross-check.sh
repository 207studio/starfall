#!/bin/sh
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/sfl-check.XXXXXX")"
trap 'rm -rf "$work"' EXIT
clang++ -std=c++17 -Wall -Wextra -Werror "$here/core_test.cpp" -o "$work/core_test"
"$work/core_test"
