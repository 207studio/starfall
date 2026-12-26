#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/build"
src="$here/Sources"
mkdir -p "$out"
compile() {
  swiftc -swift-version 5 -O -whole-module-optimization -parse-as-library \
    -target "$(uname -m)-apple-macos13.0" -module-cache-path "$out/module-cache" "$@"
}
compile -o "$out/starfall-overlay" "$src/OverlayMain.swift" "$src/OverlayProtocol.swift" "$src/StarRenderer.swift"
compile -o "$out/starfall-hud" "$src/HudMain.swift" "$src/OsBridge.swift" "$src/OverlayProtocol.swift" "$src/StarRenderer.swift"
