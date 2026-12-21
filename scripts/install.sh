#!/usr/bin/env bash
set -euo pipefail

INSTALL_DIR="${STARFALL_INSTALL_DIR:-$HOME/.local/bin}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

mkdir -p "$INSTALL_DIR"

echo "Building Starfall release binaries (starfall, starfall-overlay, starfall-hud)..."
cd "$ROOT_DIR"
cargo build --release --locked -p sf-cli -p sf-overlay -p sf-hud

for bin in starfall starfall-overlay starfall-hud; do
  src="$ROOT_DIR/target/release/$bin"
  if [[ -f "$src" ]]; then
    install -m 0755 "$src" "$INSTALL_DIR/$bin"
    echo "Installed $INSTALL_DIR/$bin"
  fi
done

echo ""
echo "Done. Ensure $INSTALL_DIR is on your PATH, then run:"
echo "  starfall doctor"
echo "  starfall hud"
