#!/usr/bin/env bash
set -euo pipefail

INSTALL_DIR="${STARFALL_INSTALL_DIR:-$HOME/.local/bin}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

mkdir -p "$INSTALL_DIR"

echo "Building Starfall Blood CLI and native helpers..."
cd "$ROOT_DIR"
mkdir -p .blood/bin
vein blood build cli --release -o .blood/bin/starfall
install -m 0755 ".blood/bin/starfall" "$INSTALL_DIR/starfall"
echo "Installed $INSTALL_DIR/starfall"

case "$(uname -s)" in
  Darwin)
    (cd platforms/macos && ./build.sh)
    for bin in starfall-os-macos starfall-overlay starfall-hud; do
      src="$ROOT_DIR/platforms/macos/build/$bin"
      if [[ -f "$src" ]]; then
        install -m 0755 "$src" "$INSTALL_DIR/$bin"
        echo "Installed $INSTALL_DIR/$bin"
      fi
    done
    ;;
  Linux)
    if [[ -x "$ROOT_DIR/platforms/linux/build.sh" ]]; then
      (cd platforms/linux && ./build.sh)
    fi
    for bin in starfall-os-linux starfall-overlay starfall-hud; do
      src="$ROOT_DIR/platforms/linux/build/$bin"
      if [[ -f "$src" ]]; then
        install -m 0755 "$src" "$INSTALL_DIR/$bin"
        echo "Installed $INSTALL_DIR/$bin"
      fi
    done
    ;;
esac

echo ""
echo "Done. Ensure $INSTALL_DIR is on your PATH, then run:"
echo "  starfall doctor"
echo "  starfall up"
