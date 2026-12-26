#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/build"
"$here/build.sh"
"$out/starfall-overlay" --self-test --snapshot "$out/guide.png"
swiftc -swift-version 5 -parse-as-library -target "$(uname -m)-apple-macos13.0" \
  -module-cache-path "$out/module-cache" -o "$out/protocol-tests" \
  "$here/Sources/OverlayProtocol.swift" "$here/Sources/StarRenderer.swift" "$here/Tests/ProtocolTests.swift"
"$out/protocol-tests"
bash "$here/Tests/BridgeChecks.sh" "$out/starfall-hud"
