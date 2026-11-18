#!/bin/sh

set -eu

cargo_command=test
emulator_driver=false
if test "${1-}" = --emulator-driver; then
    cargo_command=build
    emulator_driver=true
    shift
fi
if test "${1-}" = --clippy; then
    cargo_command=clippy
    shift
fi

repository_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
# The generated env file is dot-sourced below. Accept only an existing absolute
# shell-safe temp root, then keep both generated assignments and compiler temps
# in a private child. This intentionally makes no claim about PATH or NODE_OPTIONS.
if test -n "${TMPDIR-}"; then
    temp_root=$TMPDIR
elif test "$(uname -s)" = Darwin; then
    temp_root=$(getconf DARWIN_USER_TEMP_DIR) || {
        echo 'cannot resolve the Darwin user temp directory' >&2
        exit 2
    }
else
    temp_root=/tmp
fi
case "$temp_root" in
    /*) ;;
    *)
        echo 'test temp root must be absolute' >&2
        exit 2
        ;;
esac
case "$temp_root" in
    *[!A-Za-z0-9_./-]*)
        echo 'test temp root contains unsafe shell characters' >&2
        exit 2
        ;;
esac
test -d "$temp_root" || {
    echo 'test temp root must be an existing directory' >&2
    exit 2
}

# Host tests compile against the product-owned wire fixture identity. This is
# an explicit test input, never an inherited release value or packaging input.
# Resolve it before moving staging or creating temporary signing identities.
VOBOOST_PRODUCT_VERSION=$(node --input-type=module -e '
    import { readFileSync } from "node:fs";
    const fixture = JSON.parse(readFileSync(process.argv[1], "utf8"));
    if (typeof fixture.installedVersion !== "string" || !fixture.installedVersion) {
        throw new Error("host-test wire fixture has no installedVersion");
    }
    process.stdout.write(fixture.installedVersion);
' "$repository_root/src-tauri/tests/fixtures/wire/installed-healthy.json")
export VOBOOST_PRODUCT_VERSION
role_root_tmp=$(mktemp -d "${temp_root%/}/voboost-role-test.XXXXXX")
staged_resources="$repository_root/src-tauri/resources-staged"
# The resource staging step rebuilds the directory from scratch, so an
# existing tree is moved aside and restored after the run instead of being
# destroyed by the cleanup trap (remediation 2026-10-04 R5).
staged_resources_backup=
if test -e "$staged_resources" || test -L "$staged_resources"; then
    staged_resources_backup=$role_root_tmp/staged-resources-kept
    mv "$staged_resources" "$staged_resources_backup"
fi
# One idempotent cleanup for exit AND signals (remediation review round 2,
# R5): the handler first detaches itself from every trigger, so a TERM that
# runs cleanup during cargo cannot let the later EXIT fire a second pass that
# would delete the just-restored staging.
cleanup_helper() {
    helper_status=$?
    trap - EXIT HUP INT TERM
    rm -rf "$staged_resources"
    if test -n "$staged_resources_backup"; then
        mv "$staged_resources_backup" "$staged_resources"
        staged_resources_backup=
    fi
    rm -rf "$role_root_tmp"
    exit "$helper_status"
}
trap cleanup_helper EXIT HUP INT TERM
mkdir -m 700 "$role_root_tmp/compiler-tmp"
TMPDIR=$role_root_tmp/compiler-tmp
export TMPDIR

node "$repository_root/src/build/role-trust-roots.ts" materialize-test \
    "$role_root_tmp/keys" "$role_root_tmp/env"
set -a
. "$role_root_tmp/env"
set +a

cd "$repository_root"
VOBOOST_OBSERVATION_DIRECTORY=$role_root_tmp/observation
export VOBOOST_OBSERVATION_DIRECTORY
node src/build/observation-helper.ts "$VOBOOST_OBSERVATION_DIRECTORY"
node src/build/build-test-resources.ts
cargo_manifest="$repository_root/src-tauri/Cargo.toml"
if test "$emulator_driver" = true; then
    cargo_manifest="$repository_root/../voboost/tests/emulator/driver/adb/Cargo.toml"
fi
cargo "$cargo_command" --release --manifest-path "$cargo_manifest" "$@"
