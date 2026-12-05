#!/bin/sh

set -eu

test "$(uname -s)" = Darwin || { echo 'universal macOS app requires Darwin' >&2; exit 2; }
test "$#" -ge 1 && test "$#" -le 2 || { echo 'usage: build-macos-universal-app.sh </absolute/Voboost Installer.app> [arm64|x86_64]' >&2; exit 2; }
output=$1
architecture=${2-universal}
case "$architecture" in universal) targets="aarch64-apple-darwin:arm64 x86_64-apple-darwin:x86_64" ;; arm64) targets="aarch64-apple-darwin:arm64" ;; x86_64) targets="x86_64-apple-darwin:x86_64" ;; *) echo 'unsupported architecture' >&2; exit 2 ;; esac
case "$output" in /*/Voboost\ Installer.app) ;; *) echo 'output must be an absolute Voboost Installer.app path' >&2; exit 2;; esac
test ! -e "$output" && test ! -L "$output" || { echo 'universal app output already exists' >&2; exit 2; }

require_file() {
    eval "value=\${$1-}"
    case "$value" in /*) ;; *) echo "$1 must name an absolute file" >&2; exit 2;; esac
    test -f "$value" && test ! -L "$value" && test -s "$value" || { echo "$1 is missing or unsafe" >&2; exit 2; }
}

for variable in \
    VOBOOST_PRODUCT_MANIFEST_PUBLIC_KEY_PEM \
    VOBOOST_RESTORE_PUBLIC_KEY_PEM \
    VOBOOST_NATIVE_EXECUTABLE_PUBLIC_KEY_PEM \
    VOBOOST_PRODUCT_MANIFEST_ROLE_FIXTURE_SIGNATURE \
    VOBOOST_RESTORE_ROLE_FIXTURE_SIGNATURE \
    VOBOOST_NATIVE_EXECUTABLE_ROLE_FIXTURE_SIGNATURE; do
    require_file "$variable"
done

repository=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
release_identity=$(node -e '
const fs = require("node:fs");
const path = require("node:path");
const root = process.argv[1];
const product = process.env.VOBOOST_PRODUCT_VERSION;
if (!product) { console.error("VOBOOST_PRODUCT_VERSION is required from the resolved release definition"); process.exit(1); }
const npm = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8")).version;
const tauri = JSON.parse(fs.readFileSync(path.join(root, "src-tauri/tauri.conf.json"), "utf8")).version;
const cargo = /^version = "([^"]+)"$/mu.exec(fs.readFileSync(path.join(root, "src-tauri/Cargo.toml"), "utf8"))?.[1];
if (!/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$/.test(npm) || npm !== tauri || npm !== cargo || npm !== product) process.exit(1);
process.stdout.write(npm);
' "$repository") || { echo 'installer release identity metadata differs' >&2; exit 2; }
for pair in $targets; do
    target=${pair%%:*}
    rustup +1.98.0 target list --installed | grep -Fx "$target" >/dev/null || {
        echo "pinned Rust 1.98.0 target is missing: $target" >&2
        exit 2
    }
done

marketing_version=${release_identity%%-*}
build_root=$output.build
test ! -e "$build_root" && test ! -L "$build_root" || { echo 'universal app build root already exists' >&2; exit 2; }
partial=$output.partial
test ! -e "$partial" && test ! -L "$partial" || { echo 'universal app partial path already exists' >&2; exit 2; }
# Default CI remains fresh. The caller must explicitly create a private local cache.
cargo_target=$build_root/target
if test -n "${VOBOOST_LOCAL_CARGO_TARGET_DIR-}"; then
    cargo_target=$(node "$repository/scripts/local-cargo-cache.mjs" \
        "$VOBOOST_LOCAL_CARGO_TARGET_DIR" "$repository" "$output" "$partial" "$build_root") || exit 2
fi
cache_lock=
cleanup() {
    rm -rf "$partial" "$build_root"
    if test -n "$cache_lock"; then rmdir "$cache_lock"; fi
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
if test -n "${VOBOOST_LOCAL_CARGO_TARGET_DIR-}"; then
    # Hold through lipo and role-root verification; Cargo's per-command lock is too short.
    if ! mkdir "$cargo_target/.universal-app-build-lock"; then
        echo 'local Cargo cache is busy; do not reuse it concurrently' >&2
        exit 2
    fi
    cache_lock=$cargo_target/.universal-app-build-lock
fi
mkdir -p "$build_root"
RELEASE_CATALOG_PUBLIC_KEY=$VOBOOST_PRODUCT_MANIFEST_PUBLIC_KEY_PEM
RESTORE_PUBLIC_KEY=$VOBOOST_RESTORE_PUBLIC_KEY_PEM
NATIVE_EXECUTABLE_PUBLIC_KEY=$VOBOOST_NATIVE_EXECUTABLE_PUBLIC_KEY_PEM
export RELEASE_CATALOG_PUBLIC_KEY RESTORE_PUBLIC_KEY NATIVE_EXECUTABLE_PUBLIC_KEY
CARGO_TARGET_DIR=$cargo_target
export CARGO_TARGET_DIR
TAURI_CONFIG='{"bundle":{"resources":[]}}'
export TAURI_CONFIG

if test -z "${VOBOOST_OBSERVATION_DIRECTORY-}"; then
    VOBOOST_OBSERVATION_DIRECTORY=$build_root/observation
    export VOBOOST_OBSERVATION_DIRECTORY
    node "$repository/src/build/observation-helper.ts" "$VOBOOST_OBSERVATION_DIRECTORY"
else
    case "$VOBOOST_OBSERVATION_DIRECTORY" in /*) ;; *) echo 'observation input must be absolute' >&2; exit 2;; esac
    test -d "$VOBOOST_OBSERVATION_DIRECTORY" && test ! -L "$VOBOOST_OBSERVATION_DIRECTORY" || exit 2
    export VOBOOST_OBSERVATION_DIRECTORY
fi

node "$repository/src/build/source-inputs.ts" snapshot-installer "$repository" "$build_root/source-inputs.json"

(cd "$repository" && "$repository/node_modules/.bin/vite" build --config "$repository/config/vite.config.ts")
for pair in $targets; do
    target=${pair%%:*}
    build_architecture=${pair#*:}
    VOBOOST_STAGED_RESOURCES_DIRECTORY=$build_root/$build_architecture/resources-staged
    export VOBOOST_STAGED_RESOURCES_DIRECTORY
    VOBOOST_TARGET_ARCHITECTURE=$build_architecture node "$repository/src/build/run-build-resources.ts"
    manifest=$VOBOOST_STAGED_RESOURCES_DIRECTORY/adb-resources-v1.txt
    test -f "$manifest" && test ! -L "$manifest" && test -s "$manifest" || {
        echo "generated ADB resource manifest is absent before $target build" >&2
        exit 2
    }
    test ! -e "$VOBOOST_STAGED_RESOURCES_DIRECTORY/adb" || {
        echo "external ADB must not be staged for native macOS transport" >&2
        exit 2
    }
    test "$(cat "$manifest")" = "$(printf 'voboost-adb-resources-v1\nplatform\tdarwin')" || {
        echo "macOS ADB manifest must declare only native transport" >&2
        exit 2
    }
    cargo +1.98.0 build --release --locked --manifest-path "$repository/src-tauri/Cargo.toml" \
        --target "$target" --bin voboost-installer
    executable="$CARGO_TARGET_DIR/$target/release/voboost-installer"
    test -f "$executable" && test ! -L "$executable" || { echo "thin executable is absent: $target" >&2; exit 2; }
    test "$("$executable" --adb-backend)" = 'direct' || {
        echo "built installer does not report the native direct ADB backend: $target" >&2
        exit 2
    }
    expected=$build_architecture
    test "$(lipo -archs "$executable")" = "$expected" || { echo "thin executable architecture differs: $target" >&2; exit 2; }
done

mkdir -p "$(dirname -- "$output")" "$partial/Contents/MacOS" "$partial/Contents/Resources"
if test "$architecture" = universal; then
    lipo -create \
        "$CARGO_TARGET_DIR/aarch64-apple-darwin/release/voboost-installer" \
        "$CARGO_TARGET_DIR/x86_64-apple-darwin/release/voboost-installer" \
        -output "$partial/Contents/MacOS/voboost-installer"
    expected_architectures="arm64 x86_64"
else
    target=${targets%%:*}
    cp "$CARGO_TARGET_DIR/$target/release/voboost-installer" "$partial/Contents/MacOS/voboost-installer"
    expected_architectures=$architecture
fi
chmod 755 "$partial/Contents/MacOS/voboost-installer"
test "$(lipo -archs "$partial/Contents/MacOS/voboost-installer" | tr ' ' '\n' | sort | tr '\n' ' ' | sed 's/ $//')" = "$expected_architectures"

plist=$partial/Contents/Info.plist
plutil -create xml1 "$plist"
plutil -insert CFBundleDisplayName -string 'Voboost Installer' "$plist"
plutil -insert CFBundleName -string 'Voboost Installer' "$plist"
plutil -insert CFBundleExecutable -string voboost-installer "$plist"
plutil -insert CFBundleIdentifier -string ru.voboost.installer "$plist"
plutil -insert CFBundlePackageType -string APPL "$plist"
plutil -insert CFBundleShortVersionString -string "$marketing_version" "$plist"
plutil -insert CFBundleVersion -string 1 "$plist"
plutil -insert CFBundleGetInfoString -string "Voboost Installer $release_identity" "$plist"
plutil -insert VoboostReleaseIdentity -string "$release_identity" "$plist"
plutil -insert LSMinimumSystemVersion -string 11.0 "$plist"
"$repository/scripts/bundle-macos-icon.sh" "$partial"

"$partial/Contents/MacOS/voboost-installer" --verify-embedded-role-roots \
    "$VOBOOST_PRODUCT_MANIFEST_ROLE_FIXTURE_SIGNATURE" \
    "$VOBOOST_RESTORE_ROLE_FIXTURE_SIGNATURE" \
    "$VOBOOST_NATIVE_EXECUTABLE_ROLE_FIXTURE_SIGNATURE"
node "$repository/src/build/source-inputs.ts" check-installer "$repository" "$build_root/source-inputs.json"
mv "$partial" "$output"
cleanup
trap - EXIT HUP INT TERM
printf '%s\n' "$output"
