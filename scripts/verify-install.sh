#!/system/bin/sh
# Post-boot Voboost verification. Run as root after the next natural boot:
#   adb push scripts/verify-install.sh /data/local/tmp/
#   adb shell su 0 sh /data/local/tmp/verify-install.sh
#
# This is device evidence only. It does not prove successful OEM injection or
# physical vehicle behavior.
set -u

root_zone=/data/voboost
hook=/system/etc/init/voboost.rc
pass=0
fail=0

ok() { echo "[PASS] $*"; pass=$((pass + 1)); }
no() { echo "[FAIL] $*"; fail=$((fail + 1)); }

echo "=== Voboost post-boot verification ==="

if [ "$(getenforce 2>/dev/null)" = Enforcing ]; then
  ok "SELinux is Enforcing"
else
  no "SELinux is not Enforcing"
fi

if [ -x "$root_zone/voboost-daemon" ]; then
  ok "daemon stable path is executable"
else
  no "daemon stable path is missing or not executable"
fi

if ls -Z "$root_zone/voboost-daemon" 2>/dev/null | grep -q voboost_exec; then
  ok "daemon executable has the dedicated type"
else
  no "daemon executable lacks the dedicated type"
fi

daemon_pid=
for pid in $(pidof voboost-daemon 2>/dev/null); do
  executable=$(readlink "/proc/$pid/exe" 2>/dev/null) || continue
  context=$(cat "/proc/$pid/attr/current" 2>/dev/null) || continue
  case "$executable:$context" in
    "$root_zone/voboost-daemon:u:r:voboost:s0"|"$root_zone/voboost-daemon (deleted):u:r:voboost:s0")
      daemon_pid=$pid
      break
      ;;
  esac
done
if [ -n "$daemon_pid" ]; then
  ok "daemon PID $daemon_pid runs in u:r:voboost:s0"
else
  no "no exact daemon process runs in the dedicated domain"
fi

log_dir=$root_zone/logs
if [ -d "$log_dir" ] \
  && [ ! -L "$log_dir" ] \
  && [ "$(stat -c %u:%g:%a:%h "$log_dir" 2>/dev/null)" = "0:0:700:2" ]; then
  ok "daemon log directory has exact root:root 0700 authority"
else
  no "daemon log directory ownership, mode, link count, or path type is invalid"
fi

status_file=$root_zone/status.json
if [ -s "$status_file" ] \
  && grep -Eq '"state"[[:space:]]*:[[:space:]]*"ready"' "$status_file" \
  && grep -Eq '"killed"[[:space:]]*:[[:space:]]*false' "$status_file" \
  && grep -Eq '"panic"[[:space:]]*:[[:space:]]*false' "$status_file"; then
  ok "root status is ready without kill switch or panic quarantine"
else
  no "root status is missing or not ready"
fi

if [ -s "$root_zone/vehicle.json" ]; then
  ok "root vehicle profile exists"
else
  no "root vehicle profile is missing"
fi

if [ -s "$root_zone/generations/current" ]; then
  generation_id=$(tr -d '\r\n' < "$root_zone/generations/current")
  case "$generation_id" in
    ''|*[!A-Za-z0-9._-]*) no "current generation pointer is unsafe" ;;
    *)
      generation=$root_zone/generations/$generation_id
      module_ok=0
      for module in "$generation"/agent-*.dex; do
        [ "$module" = "$generation/agent-common.dex" ] && continue
        [ -s "$module" ] && module_ok=1
      done
      if [ -s "$generation/agents.json" ] \
        && [ "$(wc -c < "$generation/agents.json.sig" 2>/dev/null)" = 64 ] \
        && [ -s "$generation/agent-common.dex" ] \
        && [ "$module_ok" -eq 1 ]; then
        ok "current immutable generation has catalog, signature, common runtime and agent modules; daemon ready state is the semantic authority"
      else
        no "current immutable generation is incomplete"
      fi
      ;;
  esac
else
  no "current generation pointer is missing"
fi

daemon_service=$(sed -n '/^service voboost-daemon /,/^$/p' "$hook" 2>/dev/null)
uninstall_service=$(sed -n '/^service voboost-uninstall /,/^$/p' "$hook" 2>/dev/null)
if [ -s "$hook" ] \
  && printf '%s\n' "$daemon_service" | grep -qF "service voboost-daemon $root_zone/voboost-daemon" \
  && printf '%s\n' "$daemon_service" | grep -qF 'seclabel u:r:voboost:s0' \
  && ! printf '%s\n' "$daemon_service" | grep -Eq '(/system/bin/sh|start\.sh|oneshot|disabled)' \
  && printf '%s\n' "$uninstall_service" | grep -qF "service voboost-uninstall $root_zone/voboost-uninstall" \
  && printf '%s\n' "$uninstall_service" | grep -qF 'seclabel u:r:voboost_uninstall:s0' \
  && printf '%s\n' "$uninstall_service" | grep -qF 'disabled' \
  && ! printf '%s\n' "$uninstall_service" | grep -Eq '(/system/bin/sh|start\.sh|oneshot)' \
  && grep -qF 'on post-fs-data' "$hook" \
  && grep -qF 'start voboost-daemon' "$hook"; then
  ok "init services use distinct restartable domains"
else
  no "init integration does not match the production service contract"
fi

native_ok=1
for path in \
  "$root_zone/libimplant-arm64-v8a.so" \
  "$root_zone/libimplant-armeabi-v7a.so" \
  "$root_zone/voboost.json"; do
  [ -s "$path" ] || native_ok=0
done
if [ "$native_ok" -eq 1 ] \
  && [ "$(wc -c < "$root_zone/voboost.json.sig" 2>/dev/null)" = 64 ]; then
  ok "flat native runtime and signed product manifest are complete"
else
  no "flat native runtime or signed product manifest is incomplete"
fi

# The in-car uninstall binary voboost-uninstall (restartable, init-triggered,
# root): without it the in-car uninstall path cannot run, so its presence +
# exec bit + SELinux label are part of a complete install.
uninstall_bin=$root_zone/voboost-uninstall
if [ "$(stat -c %u:%g:%a:%h "$uninstall_bin" 2>/dev/null)" = "0:0:755:1" ]; then
  ok "voboost-uninstall is executable"
else
  no "voboost-uninstall is missing or not executable"
fi
if ls -Z "$uninstall_bin" 2>/dev/null | grep -q voboost_uninstall_exec; then
  ok "voboost-uninstall has the dedicated type"
else
  no "voboost-uninstall lacks the dedicated type"
fi

if "$uninstall_bin" --check-committed >/dev/null 2>&1; then
  ok "signed native authority accepts the committed install inventory"
else
  no "signed native authority rejects the committed install inventory"
fi

# The signed SELinux policy patcher remains system_file so fixed provisioning
# operations do not enter either Voboost domain. The production init hook does
# not execute it; the mandatory reboot loads the patched precompiled policy.
patcher=/data/voboost/voboost-selinux
if [ "$(stat -c %u:%g:%a:%h "$patcher" 2>/dev/null)" = "0:0:755:1" ]; then
  ok "SELinux policy patcher is executable"
else
  no "SELinux policy patcher is missing or not executable"
fi
if ls -Z "$patcher" 2>/dev/null | grep -q 'u:object_r:system_file:s0'; then
  ok "SELinux policy patcher retains the stock system_file type"
else
  no "SELinux policy patcher has an unsafe executable type"
fi

if pm path ru.voboost >/dev/null 2>&1; then
  ok "headless ru.voboost package is installed"
else
  no "ru.voboost package is not installed"
fi

legacy_ok=1
for path in \
  "$root_zone/shared" \
  "$root_zone/start.sh" \
  "$root_zone/stop.sh" \
  /data/user/0/ru.voboost/inject.json \
  /data/user/0/ru.voboost/inject-status.json \
  /data/user/0/ru.voboost/events.json; do
  [ ! -e "$path" ] && [ ! -L "$path" ] || legacy_ok=0
done
if [ "$legacy_ok" -eq 1 ]; then
  ok "no legacy shared, helper-script or app-mirror runtime remains"
else
  no "legacy runtime artifacts are still present"
fi

echo "=== Results: $pass passed, $fail failed ==="
[ "$fail" -eq 0 ]
