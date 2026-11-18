# This fixed recovery operation is used only after explicit uninstall fails.
# Keep recovery bytes until the pristine policy is durably restored.
set -eu
test "$(id -u)" = 0 || { echo 'Emergency removal requires ADB root.' >&2; exit 70; }
recovery_prerequisites || exit 74
root=/data/voboost
policy=/vendor/etc/selinux/precompiled_sepolicy
hook=/system/etc/init/voboost.rc
for path in /data /vendor /vendor/etc /vendor/etc/selinux /system /system/etc /system/etc/init; do
  test -d "$path" && test ! -L "$path" || { echo "Unsafe recovery directory: $path" >&2; exit 70; }
done
test ! -L "$root" && test ! -L "$policy" && test ! -L "$hook" || { echo 'Unsafe product recovery path.' >&2; exit 70; }
trap 'status=$?; if test "$status" -ne 0; then setenforce 1 >/dev/null 2>&1 || true; fi' EXIT
recovery_stop_writers || exit 74
# No numeric process killing: live cache writers are fenced by acknowledged
# normal shutdown or the durable startup-hook-removal/reboot recovery boundary.
if cache_empty; then
  # Older installed native helpers do not know the cache-only role. Once a
  # fresh boot has fenced writers, an empty namespace needs no helper call.
  if test -e "$root/voboost-uninstall" || test -L "$root/voboost-uninstall"; then
    cache_reboot_proved || { echo 'Launcher cache recovery boot is unproved.' >&2; exit 74; }
  else
    cache_no_injected_writers || exit 74
  fi
elif test -f "$root/voboost-uninstall" && test ! -L "$root/voboost-uninstall"; then
  cache_reboot_proved || { echo 'Launcher cache recovery boot is unproved.' >&2; exit 74; }
  "$root/voboost-uninstall" --cleanup-launcher-icons || { echo 'Launcher icon cache cleanup failed.' >&2; exit 74; }
else
  cache_purge_fallback || { echo 'Launcher icon cache fallback cleanup failed.' >&2; exit 74; }
fi

# Prefer the current digest-addressed uninstall baseline. Never accept a path
# supplied by JSON or choose a random backup from a different transaction.
orig=
expected=
baseline=$root/uninstall/current-baseline.json
for path in "$root/uninstall" "$root/uninstall/baselines" "$root/recovery"; do
  test ! -L "$path" || { echo 'Unsafe policy backup directory; recovery bytes retained.' >&2; exit 72; }
done
if test -e "$baseline" || test -L "$baseline"; then
  test -f "$baseline" && test ! -L "$baseline" || exit 72
  expected=$(sed -n 's/.*"policySha256"[[:space:]]*:[[:space:]]*"\([0-9a-f]*\)".*/\1/p' "$baseline")
  test "${#expected}" = 64 || { echo 'Pristine policy baseline digest is invalid.' >&2; exit 72; }
  orig=$root/uninstall/baselines/$expected/precompiled_sepolicy.orig
  test ! -L "${orig%/*}" || exit 72
else
  for candidate in "$root"/recovery/*/precompiled_sepolicy.orig; do
    test ! -L "${candidate%/*}" || exit 72
    test -e "$candidate" || { test ! -L "$candidate" || exit 72; continue; }
    test -f "$candidate" && test ! -L "$candidate" || exit 72
    meta=${candidate%/*}/policy.meta.json
    test -f "$meta" && test ! -L "$meta" || { echo 'Pristine policy backup metadata is missing.' >&2; exit 72; }
    digest=$(sed -n 's/.*"sha256"[[:space:]]*:[[:space:]]*"\([0-9a-f]*\)".*/\1/p' "$meta")
    test "${#digest}" = 64 || exit 72
    if test -n "$expected" && test "$expected" != "$digest"; then echo 'Pristine policy backups disagree; recovery bytes retained.' >&2; exit 72; fi
    expected=$digest
    orig=$candidate
  done
fi
test -f "$policy" && test ! -L "$policy" || { echo 'Firmware SELinux policy is unavailable.' >&2; exit 72; }
if test -n "$orig"; then
  # A previous teardown may already have restored the exact baseline and
  # removed its backup before losing the final hook/root cleanup.
  if test ! -e "$orig" && test ! -L "$orig"; then
    actual=$(sha256sum "$policy"); actual=${actual%% *}
    test "$actual" = "$expected" || { echo 'Pristine policy backup is missing; recovery bytes retained.' >&2; exit 72; }
    orig=$policy
  fi
  test -f "$orig" && test ! -L "$orig" || { echo 'Pristine policy backup is missing; recovery bytes retained.' >&2; exit 72; }
  actual=$(sha256sum "$orig"); actual=${actual%% *}
  test "$actual" = "$expected" || { echo 'Pristine policy backup is corrupt; recovery bytes retained.' >&2; exit 72; }
  size=$(stat -c %s "$orig")
  test "$size" -gt 0 && test "$size" -le 67108864 || exit 72
  text=$(strings "$orig") || exit 72
  if printf '%s\n' "$text" | grep -Eq '(^|[^[:alnum:]])voboost([^[:alnum:]]|$)'; then echo 'Backup still contains Voboost SELinux rules; recovery bytes retained.' >&2; exit 72; fi
  actual=$(sha256sum "$policy"); actual=${actual%% *}
  if test "$actual" != "$expected"; then
    context=$(ls -Zd "$policy"); context=${context%% *}
    case "$context" in u:object_r:*:s0) :;; *) echo 'Firmware policy label is unavailable.' >&2; exit 73;; esac
    tmp=$(mktemp /vendor/etc/selinux/.voboost-policy.XXXXXX) || { echo 'Firmware policy is still read-only after ADB remount.' >&2; exit 73; }
    if ! (cat "$orig" > "$tmp" && chown 0:0 "$tmp" && chmod 644 "$tmp" && chcon "$context" "$tmp" && sync "$tmp" && mv -f "$tmp" "$policy" && sync "$policy"); then
      rm -f "$tmp"
      echo 'Pristine SELinux policy could not be restored; recovery bytes retained.' >&2
      exit 73
    fi
    actual=$(sha256sum "$policy"); actual=${actual%% *}
    test "$actual" = "$expected" || { echo 'Restored SELinux policy digest differs; recovery bytes retained.' >&2; exit 73; }
  fi
else
  text=$(strings "$policy") || exit 72
  if printf '%s\n' "$text" | grep -Eq '(^|[^[:alnum:]])voboost([^[:alnum:]]|$)'; then echo 'Patched SELinux policy has no pristine backup; recovery bytes retained.' >&2; exit 72; fi
fi

# Restore policy digests before any destructive cleanup.

package=$(pm path ru.voboost 2>/dev/null || true)
if test -n "$package"; then
  appops reset ru.voboost || true
  pm uninstall ru.voboost || { echo 'Voboost application could not be removed.' >&2; exit 74; }
fi
rm -f "$hook" || { echo 'Voboost startup hook is still read-only after ADB remount.' >&2; exit 74; }
test ! -e "$hook" && test ! -L "$hook" || exit 74
sync /system/etc/init
# Unmount only product-owned boundaries, deepest first. Reject root-zone
# deletion while any mount remains instead of traversing a mounted tree.
mounts=$(awk '$2 == "/data/voboost" || index($2,"/data/voboost/") == 1 {print $2}' /proc/mounts | sort -r)
for path in $mounts; do umount "$path" || { echo "Cannot detach product mount: $path" >&2; exit 74; }; done
rm -rf /data/user/0/ru.voboost /data/user_de/0/ru.voboost /data/data/ru.voboost
cleanup_failed=false
if test -d "$root"; then
  for member in "$root"/* "$root"/.[!.]* "$root"/..?*; do
    test -e "$member" || test -L "$member" || continue
    case "$member" in "$root/recovery"|"$root/operation.json"|"$root/operation.lock") continue;; esac
    rm -rf "$member" || cleanup_failed=true
  done
  if test "$cleanup_failed" != false; then
    echo 'Ordinary product cleanup incomplete; recovery retained.' >&2
    exit 74
  fi
  rm -f "$root/operation.lock" && rm -f "$root/operation.json" || { echo 'Removal control cleanup incomplete; recovery retained.' >&2; exit 74; }
  rm -rf "$root/recovery" && rmdir "$root" || { echo 'Voboost recovery cleanup incomplete.' >&2; exit 74; }
fi
test ! -e "$root" && test ! -L "$root" || exit 74
sync
printf '%s\n' '{"schemaVersion":1,"cleaned":true}'
