#!/usr/bin/env bash
# Builds and packages TextCraft for Linux per official craft-update conventions:
#   dist/release/textcraft-<version>-linux-<arch>.tar.gz

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$REPO_ROOT"
. packaging/env.sh

ARCH="${1:-x86_64}"
VERSION="${TEXTCRAFT_VERSION:-${VERSION}}"
VERSION="${VERSION#v}"
DIST_DIR="$REPO_ROOT/dist/release"
STAGE_DIR="$REPO_ROOT/target/package-stage/linux-$ARCH"
PKG_ROOT="$STAGE_DIR/textcraft-$VERSION"

rm -rf "$STAGE_DIR"
mkdir -p "$DIST_DIR" \
  "$PKG_ROOT/bin" \
  "$PKG_ROOT/share/applications" \
  "$PKG_ROOT/share/icons/hicolor/256x256/apps" \
  "$PKG_ROOT/share/doc/textcraft"

echo ">>> Building TextCraft v$VERSION for Linux $ARCH"
cargo build --release --locked -p textcraft -p textcraft-cli

install -m 0755 "target/release/textcraft" "$PKG_ROOT/bin/textcraft"
install -m 0755 "target/release/textcraft-cli" "$PKG_ROOT/bin/textcraft-cli"
install -m 0644 "packaging/linux/io.github.tzhaos.textcraft.desktop" "$PKG_ROOT/share/applications/io.github.tzhaos.textcraft.desktop"
install -m 0644 "assets/app-icon/textcraft-256.png" "$PKG_ROOT/share/icons/hicolor/256x256/apps/textcraft.png"
for doc in LICENSE-MIT LICENSE-APACHE NOTICE ATTRIBUTION.md README.md; do
  if [ -f "$doc" ]; then
    install -m 0644 "$doc" "$PKG_ROOT/share/doc/textcraft/$doc"
  fi
done

TAR_PATH="$DIST_DIR/textcraft-${VERSION}-linux-${ARCH}.tar.gz"
rm -f "$TAR_PATH"
tar -C "$PKG_ROOT" -czf "$TAR_PATH" .
echo ">>> Created $TAR_PATH"
