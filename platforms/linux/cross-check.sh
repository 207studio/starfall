#!/bin/sh
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/sfl-check.XXXXXX")"
trap 'rm -rf "$work"' EXIT
clang++ -std=c++17 -Wall -Wextra -Werror "$here/core_test.cpp" -o "$work/core_test"
"$work/core_test"
clang++ -std=c++17 -Wall -Wextra -Werror "$here/starfall_os_linux.cpp" -o "$work/starfall-os-linux"
"$work/starfall-os-linux" --self-test
replies="$(printf '{"op":"audio_caps"}\n{"op":"open_url","args":{"url":"file:///x"}}\n{"op":"quit"}\n' | "$work/starfall-os-linux" --daemon)"
[ "$(printf '%s\n' "$replies" | wc -l)" -eq 3 ]
printf '%s\n' "$replies" | grep -q 'blocked: only http and https'
