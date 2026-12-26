#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/build"
"$here/build.sh"
"$out/starfall-overlay" --self-test --snapshot "$out/guide.png"
tests=("$here/Sources/OsBridge.swift" "$here/Sources/OverlayProtocol.swift" "$here/Sources/StarRenderer.swift" "$here/Tests/ProtocolTests.swift")
stale=0
for file in "$here/test.sh" "${tests[@]}"; do
  [[ -x "$out/protocol-tests" && ! "$file" -nt "$out/protocol-tests" ]] || stale=1
done
if ((stale)); then
  swiftc -swift-version 5 -parse-as-library -target "$(uname -m)-apple-macos13.0" \
    -module-cache-path "$out/module-cache" -o "$out/protocol-tests.partial" "${tests[@]}"
  mv "$out/protocol-tests.partial" "$out/protocol-tests"
fi
"$out/protocol-tests"
bash "$here/Tests/BridgeChecks.sh" "$out/starfall-hud"
"$out/starfall-hud" --self-test
"$out/starfall-os-macos" --self-test
