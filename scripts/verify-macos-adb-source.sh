#!/bin/sh

set -eu

repository=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
adb=$repository/src-tauri/resources/adb/mac/adb
notice=$repository/src-tauri/resources/adb/ADB-LICENSE.txt
test -f "$adb" && test ! -L "$adb" && test -x "$adb"
test -f "$notice" && test ! -L "$notice" && test -s "$notice"
test "$(lipo -archs "$adb" | tr ' ' '\n' | sort | tr '\n' ' ' | sed 's/ $//')" = 'arm64 x86_64'
expected=e50256fbd434d08f510d467ec36f6bdce4224d3b8fd82fe0e8dd73f4da33edcc
test "$(shasum -a 256 "$adb" | cut -d ' ' -f1)" = "$expected"
test "$(shasum -a 256 "$notice" | cut -d ' ' -f1)" = 619a0f10825d687640f4924a47286d2c285faa5339301cc92b9168ab334412ad
"$adb" version | grep -F 'Version 35.0.1-11580240' >/dev/null
codesign --verify --strict "$adb"
signature=$(codesign -dvvv "$adb" 2>&1)
printf '%s\n' "$signature" | grep -F 'Identifier=adb-' >/dev/null
printf '%s\n' "$signature" | grep -F 'Signature=adhoc' >/dev/null
printf '%s\n' "$signature" | grep -F 'TeamIdentifier=not set' >/dev/null
grep -F 'Apache License' "$notice" >/dev/null
temporary=$(mktemp -d "${TMPDIR:-/tmp}/voboost-adb-resign.XXXXXX")
trap 'rm -rf "$temporary"' EXIT HUP INT TERM
cp "$adb" "$temporary/adb"
codesign --force --sign - "$temporary/adb" >/dev/null
codesign --verify --strict "$temporary/adb"
test "$(shasum -a 256 "$temporary/adb" | cut -d ' ' -f1)" = "$expected"
rm -rf "$temporary"
trap - EXIT HUP INT TERM
printf '%s\n' 'Pinned universal macOS ADB source and redistribution notice verified'
