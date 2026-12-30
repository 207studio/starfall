#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_DEST="${STARFALL_APP_DEST:-/Applications/Starfall.app}"
BIN_DIR="${STARFALL_BIN_DIR:-$HOME/.local/bin}"
VERSION="${STARFALL_VERSION:-0.6.0}"
SIGN_IDENTITY="${STARFALL_CODESIGN_IDENTITY:--}"

for bin in starfall-hud starfall-overlay starfall-os-macos starfall; do
  if [ ! -x "$BIN_DIR/$bin" ]; then
    echo "missing executable: $BIN_DIR/$bin" >&2
    exit 1
  fi
done

STAGE="$(mktemp -d "${TMPDIR:-/tmp}/starfall-app.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT

APP="$STAGE/Starfall.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$BIN_DIR/starfall-hud" "$APP/Contents/MacOS/starfall-hud"
cp "$BIN_DIR/starfall-overlay" "$APP/Contents/MacOS/starfall-overlay"
cp "$BIN_DIR/starfall-os-macos" "$APP/Contents/MacOS/starfall-os-macos"
cp "$BIN_DIR/starfall" "$APP/Contents/MacOS/starfall"
cp -R "$ROOT/web" "$APP/Contents/Resources/web"

cat > "$APP/Contents/MacOS/starfall-launcher" <<'LAUNCHER'
#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RES="$(cd "$DIR/../Resources" && pwd)"

exec "$DIR/starfall" up --web-dir "$RES/web" --bridge-bin "$DIR/starfall-os-macos" --overlay-bin "$DIR/starfall-overlay" --hud-bin "$DIR/starfall-hud"
LAUNCHER
chmod 755 "$APP/Contents/MacOS/starfall-launcher" "$APP/Contents/MacOS/starfall-hud" "$APP/Contents/MacOS/starfall-overlay" "$APP/Contents/MacOS/starfall-os-macos" "$APP/Contents/MacOS/starfall"

if [ -f "$ROOT/assets/Starfall.icns" ]; then
  cp "$ROOT/assets/Starfall.icns" "$APP/Contents/Resources/Starfall.icns"
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Starfall</string>
  <key>CFBundleExecutable</key>
  <string>starfall-launcher</string>
  <key>CFBundleIconFile</key>
  <string>Starfall</string>
  <key>CFBundleIdentifier</key>
  <string>dev.207studio.starfall</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Starfall</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>LSUIElement</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
</dict>
</plist>
PLIST

codesign --force --deep --sign "$SIGN_IDENTITY" "$APP"

rm -rf "$APP_DEST"
mv "$APP" "$APP_DEST"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP_DEST" >/dev/null 2>&1 || true
echo "Installed $APP_DEST"
