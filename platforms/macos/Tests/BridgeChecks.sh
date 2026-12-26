#!/bin/bash
set -euo pipefail
hud="$1"
"$hud" permissions | /usr/bin/python3 -I -c 'import json,sys; d=json.load(sys.stdin); assert set(d)=={"accessibility","screen_recording","input_monitoring","note"}'
for name in "../x.app" "-aTerminal" "" "/bin/ls"; do
  if out="$("$hud" open-app "$name")"; then echo "FAIL open-app accepted '$name'"; exit 1; fi
  [[ "$out" == *'"ok":false'* && "$out" == *blocked* ]] || { echo "FAIL open-app '$name': $out"; exit 1; }
done
echo "bridge checks: ok"
