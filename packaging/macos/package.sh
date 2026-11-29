#!/usr/bin/env bash
# Builds a universal macOS TextCraft.app bundle and DMG named per official craft-update conventions:
#   dist/release/textcraft-<version>-macos-universal.dmg

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$REPO_ROOT"
. packaging/env.sh

VERSION="${TEXTCRAFT_VERSION:-${VERSION}}"
VERSION="${VERSION#v}"
DIST_DIR="$REPO_ROOT/dist/release"
STAGE_DIR="$REPO_ROOT/target/package-stage/macos-universal"
APP_DIR="$STAGE_DIR/TextCraft.app"

rm -rf "$STAGE_DIR"
mkdir -p "$DIST_DIR" "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

echo ">>> Building TextCraft v$VERSION for macOS universal (aarch64 + x86_64)"
cargo build --release --locked --target aarch64-apple-darwin -p textcraft -p textcraft-cli
cargo build --release --locked --target x86_64-apple-darwin -p textcraft -p textcraft-cli

lipo -create \
  "target/aarch64-apple-darwin/release/textcraft" \
  "target/x86_64-apple-darwin/release/textcraft" \
  -output "$APP_DIR/Contents/MacOS/textcraft"

lipo -create \
  "target/aarch64-apple-darwin/release/textcraft-cli" \
  "target/x86_64-apple-darwin/release/textcraft-cli" \
  -output "$APP_DIR/Contents/MacOS/textcraft-cli"

chmod +x "$APP_DIR/Contents/MacOS/textcraft" "$APP_DIR/Contents/MacOS/textcraft-cli"

# Build macOS .icns from the bundled 256x256 PNG icon using standard macOS tools.
ICONSET="$STAGE_DIR/textcraft.iconset"
mkdir -p "$ICONSET"
SRC_PNG="$REPO_ROOT/assets/app-icon/textcraft-256.png"
sips -z 16 16     "$SRC_PNG" --out "$ICONSET/icon_16x16.png" >/dev/null
sips -z 32 32     "$SRC_PNG" --out "$ICONSET/icon_16x16@2x.png" >/dev/null
sips -z 32 32     "$SRC_PNG" --out "$ICONSET/icon_32x32.png" >/dev/null
sips -z 64 64     "$SRC_PNG" --out "$ICONSET/icon_32x32@2x.png" >/dev/null
sips -z 128 128   "$SRC_PNG" --out "$ICONSET/icon_128x128.png" >/dev/null
sips -z 256 256   "$SRC_PNG" --out "$ICONSET/icon_128x128@2x.png" >/dev/null
sips -z 256 256   "$SRC_PNG" --out "$ICONSET/icon_256x256.png" >/dev/null
iconutil -c icns "$ICONSET" -o "$APP_DIR/Contents/Resources/textcraft.icns"

cat > "$APP_DIR/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>TextCraft</string>
  <key>CFBundleExecutable</key>
  <string>textcraft</string>
  <key>CFBundleIconFile</key>
  <string>textcraft</string>
  <key>CFBundleIdentifier</key>
  <string>${APP_BUNDLE_ID}</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>TextCraft</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST

# Optional ad-hoc signature so macOS launches cleanly even when Developer ID secrets are absent.
codesign --force --deep --sign - "$APP_DIR"

DMG_ROOT="$STAGE_DIR/dmg-root"
mkdir -p "$DMG_ROOT"
cp -R "$APP_DIR" "$DMG_ROOT/"
ln -s /Applications "$DMG_ROOT/Applications"

DMG_PATH="$DIST_DIR/textcraft-${VERSION}-macos-universal.dmg"
rm -f "$DMG_PATH"
hdiutil create -volname "TextCraft" -srcfolder "$DMG_ROOT" -ov -format UDZO "$DMG_PATH"
echo ">>> Created $DMG_PATH"
