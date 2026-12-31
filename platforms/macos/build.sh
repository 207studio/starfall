#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/build"
src="$here/Sources"
mkdir -p "$out"
compile() {
  local target="$1" file stale=0
  shift
  for file in "$here/build.sh" "$@"; do
    [[ -x "$target" && ! "$file" -nt "$target" ]] || stale=1
  done
  if [[ "$target" == "$out/starfall-os-macos" ]]; then
    set -- "$@" -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist -Xlinker "$src/OsBridgeInfo.plist"
    [[ ! "$src/OsBridgeInfo.plist" -nt "$target" ]] || stale=1
  fi
  if ((stale)); then
    swiftc -swift-version 5 -O -whole-module-optimization -parse-as-library \
      -target "$(uname -m)-apple-macos13.0" -module-cache-path "$out/module-cache" -o "$target.partial" "$@"
    mv "$target.partial" "$target"
  fi
}
compile "$out/starfall-overlay" "$src/OverlayMain.swift" "$src/OverlayProtocol.swift" "$src/StarRenderer.swift"
compile "$out/starfall-hud" "$src"/Hud*.swift "$src/OsBridge.swift" "$src/OverlayProtocol.swift" "$src/StarRenderer.swift"
compile "$out/starfall-os-macos" "$src/OsBridgeMain.swift" "$src/OsBridge.swift" "$src/OverlayProtocol.swift" "$src/StarRenderer.swift"
