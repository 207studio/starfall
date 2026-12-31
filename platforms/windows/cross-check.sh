#!/bin/sh
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d "$here/.cross-check.XXXXXXXX")"
export TMPDIR="$work"
trap 'rm -rf "$work"' EXIT

pids=""
run() { "$@" & pids="$pids $!"; }
join() {
    failed=0
    for pid in $pids; do wait "$pid" || failed=1; done
    pids=""
    [ "$failed" -eq 0 ] || exit 1
}

for name in overlay_core_test os_bridge_core_test; do
    run clang++ -std=c++17 -Wall -Wextra -Werror "$here/$name.cpp" -o "$work/$name"
done
join
"$work/overlay_core_test"
"$work/os_bridge_core_test"

mingw="${MINGW_CXX:-x86_64-w64-mingw32-g++}"
command -v "$mingw" >/dev/null || { echo "cross-check: $mingw not found (brew install mingw-w64)" >&2; exit 1; }

version=1.0.4402.50
sha256=ce932a5fc2e49a050839434eec3d31f8ff0b7cb8e2ffcc79cb541b256f4b1f2b
sdk="${WEBVIEW2_DIR:-}"
if [ -z "$sdk" ]; then
    package="$here/deps/webview2-$version.zip"
    if [ ! -f "$package" ]; then
        mkdir -p "$here/deps"
        curl -fsSL -o "$work/webview2.zip" "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/$version/microsoft.web.webview2.$version.nupkg"
        mv "$work/webview2.zip" "$package"
    fi
    echo "$sha256  $package" | shasum -a 256 -c - >/dev/null
    sdk="$work/webview2"
    unzip -q "$package" 'build/native/include/*' -d "$sdk"
fi

flags="-std=c++17 -Wall -Wextra -Werror -static -DUNICODE -D_UNICODE -DNOMINMAX -DWINVER=0x0A00 -D_WIN32_WINNT=0x0A00 -DNTDDI_VERSION=0x0A000007"
run "$mingw" $flags "$here/overlay_core_test.cpp" -o "$work/overlay_core_test.exe"
run "$mingw" $flags "$here/os_bridge_core_test.cpp" -o "$work/os_bridge_core_test.exe"
run "$mingw" $flags "$here/starfall_os_win.cpp" -o "$work/starfall-os-windows.exe" -lgdiplus -luser32 -lgdi32 -lshell32 -lole32 -loleaut32 -luuid -ladvapi32 -ld3d11 -ldxgi
run "$mingw" $flags "$here/starfall_overlay.cpp" -o "$work/starfall-overlay.exe" -lgdiplus -lgdi32 -luser32 -lshcore
run "$mingw" $flags -isystem "$sdk/build/native/include" "$here/starfall_hud.cpp" -o "$work/starfall-hud.exe" -mwindows -municode -lwinhttp -lgdiplus -luser32 -lgdi32 -lshell32 -lole32 -loleaut32 -luuid -ldwmapi
join
echo "cross-check: core tests passed; Windows binaries compiled and linked with mingw (not run)"
