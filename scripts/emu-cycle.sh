#!/usr/bin/env bash
# Full emulator cycle: provision (real artifacts from voboost-inject/dist) +
# stubs + run-test contract scenarios.
#
# Verifies the end-to-end install path on the AVD 'free' (arm64, API-28) BEFORE
# touching a real car. Exercises:
#   - daemon binary + signed manifest + real agents pushed via provision.sh
#   - the freshly assembled voboost APK installed
#   - voboost-stubs launched so agents have target processes
#   - run-test.sh scenarios (startup-gate, kill-switch, daemon-state,
#     config-delivery for pedestrian-warning, etc.)
#
# Prerequisites:
#   - AVD 'free' already booted (run tools/emulator/boot.sh in the voboost app
#     repo first). This script does NOT boot the emulator.
#   - voboost-inject/dist/{agents,manifest.json,manifest.sig} staged and signed
#     (run scripts/stage-artifacts.sh or the staging snippet).
#   - voboost/build/outputs/apk/release/voboost.apk assembled.
#   - voboost-stubs/*/build/outputs/apk/release/*.apk built.
#
# Usage:
#   scripts/emu-cycle.sh
#
# Environment overrides:
#   ADB_SERIAL (default emulator-5554), DAEMON_BIN, AGENTS_DIR, MANIFEST,
#   MANIFEST_SIG, VOBOOST_APK, STUBS_DIR.
set -euo pipefail

# Repo roots (resolve relative to this script so it runs from anywhere).
REPO_DIR="$(cd "$(dirname "$0")/.." && pwd)"
VOBOOST_APP="$(cd "$REPO_DIR/../voboost" && pwd)"
INJECT="$(cd "$REPO_DIR/../voboost-inject" && pwd)"
STUBS="$(cd "$REPO_DIR/../voboost-stubs" && pwd)"
SCRIPT_DIR="$(cd "$REPO_DIR/../voboost-script" && pwd)"
DIST="$INJECT/dist"

# Defaults (overridable via env).
: "${ANDROID_HOME:=$HOME/Library/Android/sdk}"
: "${ADB_SERIAL:=emulator-5554}"
: "${DAEMON_BIN:=$INJECT/build-android/src/voboost-inject}"
: "${AGENTS_DIR:=$DIST/agents}"
: "${MANIFEST:=$DIST/manifest.json}"
: "${MANIFEST_SIG:=$DIST/manifest.sig}"
: "${VOBOOST_APK:=$VOBOOST_APP/build/outputs/apk/release/voboost.apk}"
: "${STUBS_DIR:=$STUBS}"

export ANDROID_HOME ADB_SERIAL DAEMON_BIN AGENTS_DIR MANIFEST MANIFEST_SIG
export VOBOOST_INJECT_DIR="$INJECT"
export VOBOOST_SCRIPT_DIR="$SCRIPT_DIR"
export VOBOOST_STUBS_DIR="$STUBS_DIR"

log()  { printf '[emu-cycle] %s\n' "$*" >&2; }
die()  { printf '[emu-cycle] ERROR: %s\n' "$*" >&2; exit 1; }

ADB="$ANDROID_HOME/platform-tools/adb"

# --- pre-flight: all artifacts present ---
for f in \
  "$DAEMON_BIN" "$AGENTS_DIR" "$MANIFEST" "$MANIFEST_SIG" "$VOBOOST_APK" \
  "$STUBS_DIR/launcher/build/outputs/apk/release/launcher.apk" \
  "$VOBOOST_APP/tools/emulator/provision.sh" \
  "$VOBOOST_APP/tools/emulator/run-test.sh"; do
  [ -e "$f" ] || die "missing artifact: $f"
done
log "all artifacts present"

# --- 1. Wait for emulator device + boot ---
log "[1/4] waiting for emulator boot..."
"$ADB" -s "$ADB_SERIAL" wait-for-device
boot=""
for i in $(seq 1 120); do
  boot=$("$ADB" -s "$ADB_SERIAL" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')
  [ "$boot" = "1" ] && break
  sleep 1
done
[ "$boot" = "1" ] || die "boot_completed timeout (emulator not fully booted)"
log "    boot_completed=1"

# root + SELinux permissive (best effort, matches harness behavior)
"$ADB" -s "$ADB_SERIAL" root >/dev/null 2>&1 || true
"$ADB" -s "$ADB_SERIAL" wait-for-device
"$ADB" -s "$ADB_SERIAL" shell "su 0 setenforce 0" 2>/dev/null || true

# --- 2. Provision via provision.sh (raw adb path; pushes daemon/agents/manifest/APK) ---
log "[2/4] provisioning (daemon + agents + manifest + APK)..."
bash "$VOBOOST_APP/tools/emulator/provision.sh"
log "    provisioned"

# --- 3. Install + launch stubs (each maps to an injection target process) ---
log "[3/4] installing + launching stubs..."
install_stub() {
  local apk="$1" pkg="$2"
  if ! "$ADB" -s "$ADB_SERIAL" shell pm list packages 2>/dev/null | grep -q "^package:${pkg}\$"; then
    "$ADB" -s "$ADB_SERIAL" install -r "$apk" >/dev/null 2>&1 \
      && log "    installed $pkg" \
      || log "    WARN: install failed for $pkg"
  else
    log "    $pkg already present"
  fi
}
install_stub "$STUBS_DIR/launcher/build/outputs/apk/release/launcher.apk" com.qinggan.app.launcher
install_stub "$STUBS_DIR/systemservice/build/outputs/apk/release/systemservice.apk" com.qinggan.systemservice
install_stub "$STUBS_DIR/vehiclesetting/build/outputs/apk/release/vehiclesetting.apk" com.qinggan.app.vehiclesetting
install_stub "$STUBS_DIR/qgime/build/outputs/apk/release/qgime.apk" com.qinggan.app.qgime
install_stub "$STUBS_DIR/bluetoothphone/build/outputs/apk/release/bluetoothphone.apk" com.qinggan.bluetoothphone

# start stub activities so target processes exist for injection
for pkg in com.qinggan.app.launcher com.qinggan.systemservice com.qinggan.app.vehiclesetting com.qinggan.app.qgime com.qinggan.bluetoothphone; do
  "$ADB" -s "$ADB_SERIAL" shell monkey -p "$pkg" -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || true
done
log "    stubs launched"

# --- 4. Run contract scenarios ---
log "[4/4] running scenarios..."
set +e
bash "$VOBOOST_APP/tools/emulator/run-test.sh" --keep-logs
RC=$?
set -e

echo ""
if [ "$RC" -eq 0 ]; then
  log "=== SCENARIOS PASSED ==="
else
  log "=== SCENARIOS FAILED (exit $RC) ==="
fi

# --- final status snapshot ---
echo ""
log "=== daemon status (inject-status.json) ==="
"$ADB" -s "$ADB_SERIAL" shell "su 0 cat /data/user/0/ru.voboost/inject-status.json 2>/dev/null" || true

exit "$RC"
