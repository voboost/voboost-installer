#!/bin/sh
set -eu
# This wrapper owns Info.plist; Tauri's disabled bundler does not copy icons.
test "$#" -eq 1 || { echo 'usage: bundle-macos-icon.sh <app>' >&2; exit 2; }
repository=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
app=$1
icon=$repository/src-tauri/icons/icon.icns
test -s "$icon" && test ! -L "$icon"
test -f "$app/Contents/Info.plist" && test ! -L "$app/Contents/Info.plist"
mkdir -p "$app/Contents/Resources"
cp "$icon" "$app/Contents/Resources/icon.icns"
plutil -insert CFBundleIconFile -string icon.icns "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null
