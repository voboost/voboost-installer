#!/system/bin/sh
# verify-uninstall.sh — verify Voboost-owned installation state is absent.
#
# Run ON the device as root after `voboost-installer --uninstall`, passing the
# lowercase SHA-256 of the stock precompiled_sepolicy recorded before install:
#   adb push scripts/verify-uninstall.sh /data/local/tmp/
#   adb shell su 0 sh /data/local/tmp/verify-uninstall.sh <stock-policy-sha256>
#
# Run only after the device-owned uninstall has requested its terminal reboot
# and voboost-installer has reconnected and reported complete removal.
set -u

expected_policy_sha256=${1-}

pass=0
fail=0

ok() { echo "[PASS] $*"; pass=$((pass+1)); }
no() { echo "[FAIL] $*"; fail=$((fail+1)); }

echo "=== Voboost Uninstall Verification ==="

# Terminal absence is meaningful only under the production SELinux mode. Tool
# failure, stderr, extra output, and Permissive/Disabled states fail closed.
selinux_output=$(getenforce 2>&1)
selinux_status=$?
if [ "$selinux_status" -eq 0 ] && [ "$selinux_output" = "Enforcing" ]; then
  ok "SELinux is Enforcing"
else
  no "SELinux Enforcing state is not proven"
fi

# 1. App package. Only the two package-manager absence forms accepted by the
# fresh-install preflight are proof; tool failures and novel output are not.
package_output=$(pm path ru.voboost 2>&1)
package_status=$?
if { [ "$package_status" -eq 1 ] \
  && [ "$package_output" = 'Error: package ru.voboost was not found' ]; } \
  || { [ "$package_status" -eq 0 ] && [ -z "$package_output" ]; }; then
  ok "app package ru.voboost removed"
elif [ "$package_status" -eq 0 ]; then
  no "app package ru.voboost is installed or package-manager output is unexpected"
else
  no "app package absence is not proven: package-manager inventory failed"
fi

# 2. The complete device-owned tree and the two fixed publication temps.
# Install and recovery transaction state is always nested below /data/voboost,
# so proving that root absent also proves that no resumable authority remains.
zones_absent=1
for zone in \
  /data/voboost \
  /system/etc/init/.voboost.rc.install.tmp \
  /vendor/etc/selinux/.voboost-pol.patched.tmp \
  /vendor/etc/selinux/.voboost-precompiled.restore.tmp; do
  if [ -e "$zone" ] || [ -L "$zone" ]; then
    no "$zone still exists"
    zones_absent=0
  fi
done
[ "$zones_absent" -eq 0 ] || ok "root, installer, and recovery authorities removed"

# 3. Init hook
if [ -e /system/etc/init/voboost.rc ] || [ -L /system/etc/init/voboost.rc ]; then
  no "init hook /system/etc/init/voboost.rc still exists"
else
  ok "init hook /system/etc/init/voboost.rc removed"
fi

# 4. Signed SELinux program
if [ -e /data/voboost/voboost-selinux ] || [ -L /data/voboost/voboost-selinux ]; then
  no "SELinux program /data/voboost/voboost-selinux still exists"
else
  ok "SELinux program removed"
fi

# 5. Stock policy restoration. Absence of the helper or Voboost files alone
# cannot prove that the persistent policy bytes were restored.
policy=/vendor/etc/selinux/precompiled_sepolicy
case "$expected_policy_sha256" in
  *[!0123456789abcdef]*)
    no "expected stock precompiled_sepolicy SHA-256 is missing or non-canonical"
    expected_policy_sha256=
    ;;
  *)
    if [ "${#expected_policy_sha256}" -ne 64 ]; then
      no "expected stock precompiled_sepolicy SHA-256 is missing or non-canonical"
      expected_policy_sha256=
    fi
    ;;
esac
policy_proven=0
path_meta_before=$(stat -c %d:%i:%u:%g:%a:%h:%s "$policy" 2>/dev/null)
if [ -n "$expected_policy_sha256" ] && [ -f "$policy" ] && [ ! -L "$policy" ] \
  && exec 3<"$policy"; then
  fd_meta_before=$(stat -Lc %d:%i:%u:%g:%a:%h:%s /proc/$$/fd/3 2>/dev/null)
  path_meta_after_open=$(stat -c %d:%i:%u:%g:%a:%h:%s "$policy" 2>/dev/null)
  policy_size=${fd_meta_before##*:}
  if [ -n "$path_meta_before" ] \
    && [ "$path_meta_before" = "$fd_meta_before" ] \
    && [ "$fd_meta_before" = "$path_meta_after_open" ] \
    && [ ! -L "$policy" ] \
    && [ "$(stat -Lc %F /proc/$$/fd/3 2>/dev/null)" = "regular file" ] \
    && [ "${fd_meta_before#*:*:}" = "0:0:644:1:$policy_size" ] \
    && [ "$policy_size" -gt 0 ] 2>/dev/null \
    && [ "$policy_size" -le 67108864 ] 2>/dev/null; then
    policy_hash_output=$(sha256sum /proc/$$/fd/3 2>/dev/null)
    policy_hash_status=$?
    policy_hash=${policy_hash_output%% *}
    fd_meta_after=$(stat -Lc %d:%i:%u:%g:%a:%h:%s /proc/$$/fd/3 2>/dev/null)
    path_meta_after_hash=$(stat -c %d:%i:%u:%g:%a:%h:%s "$policy" 2>/dev/null)
    if [ "$policy_hash_status" -eq 0 ] \
      && [ "$policy_hash" = "$expected_policy_sha256" ] \
      && [ "$fd_meta_before" = "$fd_meta_after" ] \
      && [ "$fd_meta_after" = "$path_meta_after_hash" ] \
      && [ ! -L "$policy" ]; then
      policy_proven=1
    fi
  fi
  exec 3<&-
fi
if [ "$policy_proven" -eq 1 ]; then
  ok "stock precompiled_sepolicy exact bytes restored"
else
  no "stock precompiled_sepolicy restoration is not proven"
fi

# 6. Every canonical numeric Android user zone. Bind each root and user
# directory to retained descriptors, reject ambiguous inventories, and cap the
# combined CE/DE inventory before accepting absence.
user_count=0
verify_voboost_user_root() {
  user_root=$1
  if [ ! -e "$user_root" ] && [ ! -L "$user_root" ]; then return 0; fi
  [ -d "$user_root" ] && [ ! -L "$user_root" ] || return 2
  user_root_before=$(stat -c %d:%i:%u:%g:%a:%h:%s:%Y:%Z "$user_root" 2>/dev/null) || return 2
  exec 8<"$user_root" || return 2
  user_root_fd=/proc/$$/fd/8
  [ "$user_root_before" = "$(stat -Lc %d:%i:%u:%g:%a:%h:%s:%Y:%Z "$user_root_fd" 2>/dev/null)" ] || return 2
  user_root_mode=$(stat -Lc %a "$user_root_fd" 2>/dev/null) || return 2
  case "$user_root_mode" in *[2367]) return 2 ;; esac
  set -- "$user_root_fd"/*
  if [ "$#" -ne 1 ] || [ "$1" != "$user_root_fd/*" ]; then
    for user_entry in "$@"; do
      user_id=${user_entry##*/}
      case "$user_id" in ''|*[!0-9]*|0[0-9]*) return 2 ;; esac
      user_count=$((user_count + 1))
      [ "$user_count" -le 256 ] || return 2
      [ -d "$user_entry" ] && [ ! -L "$user_entry" ] || return 2
      user_before=$(stat -c %d:%i:%u:%g:%a:%h:%s:%Y:%Z "$user_entry" 2>/dev/null) || return 2
      exec 9<"$user_entry" || return 2
      user_fd=/proc/$$/fd/9
      [ "$user_before" = "$(stat -Lc %d:%i:%u:%g:%a:%h:%s:%Y:%Z "$user_fd" 2>/dev/null)" ] || return 2
      if [ -e "$user_fd/ru.voboost" ] || [ -L "$user_fd/ru.voboost" ]; then
        return 1
      fi
      [ ! -L "$user_entry" ] \
        && [ "$user_before" = "$(stat -c %d:%i:%u:%g:%a:%h:%s:%Y:%Z "$user_entry" 2>/dev/null)" ] \
        && [ "$user_before" = "$(stat -Lc %d:%i:%u:%g:%a:%h:%s:%Y:%Z "$user_fd" 2>/dev/null)" ] \
        || return 2
      exec 9<&-
    done
  fi
  [ ! -L "$user_root" ] \
    && [ "$user_root_before" = "$(stat -c %d:%i:%u:%g:%a:%h:%s:%Y:%Z "$user_root" 2>/dev/null)" ] \
    && [ "$user_root_before" = "$(stat -Lc %d:%i:%u:%g:%a:%h:%s:%Y:%Z "$user_root_fd" 2>/dev/null)" ] \
    || return 2
  exec 8<&-
  return 0
}

user_inventory_failed=0
user_residue=0
for user_root in /data/user /data/user_de; do
  verify_voboost_user_root "$user_root"
  user_status=$?
  case "$user_status" in
    0) ;;
    1) user_residue=1 ;;
    *) user_inventory_failed=1 ;;
  esac
done
if [ "$user_inventory_failed" -eq 1 ]; then
  no "Android user-data absence is not proven: CE/DE inventory is unsafe or ambiguous"
elif [ "$user_residue" -eq 1 ]; then
  no "Voboost app-data residue remains below a canonical numeric CE/DE user"
else
  ok "all bounded canonical numeric CE/DE Voboost app-data removed"
fi

# 7. App data
if [ -e /data/data/ru.voboost ] || [ -L /data/data/ru.voboost ]; then
  no "/data/data/ru.voboost still exists"
else
  ok "/data/data/ru.voboost removed"
fi

# 8. No daemon executable or retained daemon SELinux domain. Enumerate every
# numeric /proc entry so renamed executables and comm values cannot evade
# discovery. Observe twice; unreadable stable identity fails closed.
observe_exact_daemon() {
  process_found=0
  process_count=0
  set -- /proc/[0-9]*
  if [ "$#" -eq 0 ] || [ "$1" = '/proc/[0-9]*' ]; then
    return 2
  fi
  for process in "$@"; do
    process_count=$((process_count + 1))
    [ "$process_count" -le 65536 ] || return 2
    pid=${process#/proc/}
    case "$pid" in
      ''|*[!0-9]*) return 2 ;;
    esac
    identity_before=$(stat -c %d:%i "$process" 2>/dev/null) || {
      [ ! -e "$process" ] && [ ! -L "$process" ] && continue
      return 2
    }
    if ! executable=$(readlink "$process/exe" 2>/dev/null); then
      [ ! -e "$process" ] && [ ! -L "$process" ] && continue
      identity_before=$(stat -c %d:%i "$process" 2>/dev/null) || return 2
      process_stat=$(dd if="$process/stat" bs=4096 count=1 2>/dev/null) || return 2
      case "$process_stat" in *') '*) process_stat=${process_stat##*) } ;; *) return 2 ;; esac
      set -- $process_stat
      flags=${7-}
      case "$flags" in ''|*[!0-9]*) return 2 ;; esac
      identity_after=$(stat -c %d:%i "$process" 2>/dev/null) || return 2
      [ "$identity_before" = "$identity_after" ] || return 2
      [ $((flags & 2097152)) -ne 0 ] && continue
      return 2
    fi
    process_context=$(dd if="$process/attr/current" bs=256 count=1 2>/dev/null) || {
      [ ! -e "$process" ] && [ ! -L "$process" ] && continue
      return 2
    }
    identity_after=$(stat -c %d:%i "$process" 2>/dev/null) || return 2
    [ "$identity_before" = "$identity_after" ] || return 2
    case "$executable:$process_context" in
      /data/voboost/voboost-daemon:*|'/data/voboost/voboost-daemon (deleted):'*|*:u:r:voboost:s0) process_found=1 ;;
    esac
  done
  return 0
}

process_inventory_failed=0
process_present=0
for observation in 1 2; do
  if observe_exact_daemon; then
    [ "$process_found" -eq 0 ] || process_present=1
  else
    process_inventory_failed=1
  fi
done
if [ "$process_inventory_failed" -eq 1 ]; then
  no "voboost executable/domain process absence is not proven: /proc identity or domain inventory failed"
elif [ "$process_present" -eq 1 ]; then
  no "voboost executable or u:r:voboost:s0 process still running"
else
  ok "no voboost executable or u:r:voboost:s0 process in two bounded observations"
fi

echo ""
echo "=== Results: $pass passed, $fail failed ==="
if [ "$fail" -eq 0 ]; then
  echo "UNINSTALL CLEAN — nothing remains"
  exit 0
else
  echo "UNINSTALL INCOMPLETE — something remains"
  exit 1
fi
