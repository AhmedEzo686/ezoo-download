#!/usr/bin/env bash
# Ezoo Download for macOS: builds the program and the browser helper, makes
# "Ezoo Download.app" (with our own small ffmpeg inside) and puts it in
# dist/EzooDownload-<version>-macos-<arm64|x86_64>.dmg.
#
#   ./build-macos.sh                 (ffmpeg from dist/ffmpeg-macos)
#   FFMPEG_DIR=/path ./build-macos.sh
#
# ffmpeg is built once with tools/ffmpeg/build-macos.sh. yt-dlp is not put in
# the app: the program gets it (and keeps it new) in its data folder.
# The app is signed "ad hoc" (every app on Apple silicon must be signed);
# without an Apple Developer ID, macOS asks before it is opened the first time.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")" && pwd)
cd "$ROOT"
DIST="$ROOT/dist"
FFMPEG_DIR=${FFMPEG_DIR:-$DIST/ffmpeg-macos}
if [ ! -x "$FFMPEG_DIR/ffmpeg" ]; then
  echo "No ffmpeg in $FFMPEG_DIR: build it first with tools/ffmpeg/build-macos.sh" >&2
  exit 1
fi
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(uname -m)

echo "== program $VERSION ($ARCH)"
cargo build --release --locked -p swiftget -p ezoo-host

APP="$DIST/Ezoo Download.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS/tools" "$APP/Contents/Resources"
cp target/release/EzooDownload target/release/ezoo-host "$APP/Contents/MacOS/"
cp "$FFMPEG_DIR"/ffmpeg "$APP/Contents/MacOS/tools/"
# Contents/MacOS holds programs only (anything there is signed as code)
cp "$FFMPEG_DIR"/*.txt LICENSE THIRD-PARTY-NOTICES.txt "$APP/Contents/Resources/"

echo "== icon"
SET=$(mktemp -d)/AppIcon.iconset
mkdir -p "$SET"
for s in 16 32 128 256; do
  sips -z $s $s crates/app/ui/icon.png --out "$SET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  [ $d -le 256 ] && sips -z $d $d crates/app/ui/icon.png --out "$SET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$SET" -o "$APP/Contents/Resources/AppIcon.icns"

cat >"$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Ezoo Download</string>
  <key>CFBundleDisplayName</key><string>Ezoo Download</string>
  <key>CFBundleIdentifier</key><string>com.ezoo.download</string>
  <key>CFBundleExecutable</key><string>EzooDownload</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Copyright (C) 2026 Ahmed Ezzat</string>
</dict>
</plist>
EOF

echo "== sign (ad hoc)"
codesign --force --sign - "$APP/Contents/MacOS/tools/ffmpeg"
codesign --force --sign - "$APP/Contents/MacOS/ezoo-host"
codesign --force --sign - "$APP"
codesign --verify --strict "$APP"

echo "== dmg"
DMG="$DIST/EzooDownload-$VERSION-macos-$ARCH.dmg"
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -quiet -volname "Ezoo Download" -srcfolder "$STAGE" -format UDZO -ov "$DMG"
rm -rf "$STAGE"
echo "built $DMG ($(du -h "$DMG" | cut -f1))"
