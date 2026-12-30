#!/usr/bin/env bash
set -euo pipefail

INSTALL_DIR="${STARFALL_INSTALL_DIR:-$HOME/.local/bin}"
SHARE_DIR="${STARFALL_SHARE_DIR:-$HOME/.local/share/starfall}"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

mkdir -p "$INSTALL_DIR" "$SHARE_DIR/web"
INSTALL_DIR="$(cd "$INSTALL_DIR" && pwd)"
SHARE_DIR="$(cd "$SHARE_DIR" && pwd)"
STACK_ARGS=""
UP_ARGS=" --web-dir \"$SHARE_DIR/web\""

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
    (cd platforms/linux && sh ./build.sh)
    for bin in starfall-os-linux starfall-hud starfall-overlay; do
      src="$ROOT_DIR/platforms/linux/build/$bin"
      if [[ -f "$src" ]]; then
        install -m 0755 "$src" "$INSTALL_DIR/$bin"
        echo "Installed $INSTALL_DIR/$bin"
        case "$bin" in
          starfall-os-linux) STACK_ARGS=" --bridge-bin \"$INSTALL_DIR/$bin\"" ;;
          starfall-hud) UP_ARGS+=" --hud-bin \"$INSTALL_DIR/$bin\"" ;;
          starfall-overlay) UP_ARGS+=" --overlay-bin \"$INSTALL_DIR/$bin\"" ;;
        esac
      elif [[ "$bin" == starfall-os-linux ]]; then
        echo "missing required binary after build: $src" >&2
        exit 1
      elif [[ "$bin" == starfall-hud ]]; then
        echo "Skipped $bin: gtk+-3.0 and webkit2gtk-4.1 development packages are required to build it" >&2
      fi
    done
    ;;
esac

cp -R "$ROOT_DIR/web/." "$SHARE_DIR/web/"
echo "Installed $SHARE_DIR/web"

echo ""
echo "Done. Ensure $INSTALL_DIR is on your PATH, then run:"
echo "  starfall doctor$STACK_ARGS"
echo "  starfall up$UP_ARGS$STACK_ARGS"
