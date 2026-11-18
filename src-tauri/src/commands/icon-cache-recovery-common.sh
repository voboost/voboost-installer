# Closed launcher-cache recovery helpers. Callers are fixed trusted scripts.
LC_ALL=C
export LC_ALL
cache_paths() {
  data=/data/user/0
  if test -L "$data"; then test "$(readlink "$data")" = /data/data || return 74; data=/data/data
  elif test -L /data/data; then test "$(readlink /data/data)" = /data/user/0 || return 74; fi
  test ! -L "$data" || return 74
  app=$data/com.qinggan.app.launcher
  icons=$app/cache/icons
  cache_missing=false
  for directory in /data "$data" "$app" "$app/cache" "$icons"; do
    test ! -L "$directory" || return 74
    if test ! -e "$directory"; then cache_missing=true; return 0; fi
    test -d "$directory" && test -r "$directory" && test -x "$directory" || return 74
  done
}
cache_owned_name() {
  case "$1" in *[!a-z0-9.-]*) return 1;; esac
  printf '%s\n' "$1" | grep -Eq '^\.vbi1-[0-9a-f]{64}\.bin(\.bak|\.new)?$'
}
cache_empty() {
  cache_paths || return 74
  test "$cache_missing" = false || return 0
  for entry in "$icons"/.vbi1-*; do
    test -e "$entry" || test -L "$entry" || continue
    if cache_owned_name "${entry##*/}"; then return 1; fi
  done
}
cache_boot() {
  boot=$(cat /proc/sys/kernel/random/boot_id) || return 74
  test "${#boot}" = 36 || return 74
  printf '%s\n' "$boot" | grep -Eq '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' || return 74
}
cache_checkpoint() {
  checkpoint=/data/voboost/run/icon-cache-reboot.json
  test -f "$checkpoint" && test ! -L "$checkpoint" && test "$(stat -c '%u:%g:%a:%h' "$checkpoint")" = 0:0:600:1 || return 74
  test "$(stat -c %s "$checkpoint")" -le 128 || return 74
  prior=$(sed -n 's/^{"schemaVersion":1,"priorBootId":"\([0-9a-f-]*\)"}$/\1/p' "$checkpoint")
  test "${#prior}" = 36 || return 74
  printf '%s\n' "$prior" | grep -Eq '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' || return 74
}
cache_reboot_proved() {
  cache_boot && cache_checkpoint || return 74
  test "$boot" != "$prior" || return 74
  test ! -e /system/etc/init/voboost.rc && test ! -L /system/etc/init/voboost.rc || return 74
  for runtime in voboost-inject voboost-daemon; do
    service=$(getprop init.svc.$runtime) || return 74
    case "$service" in ''|stopped) :;; *) return 74;; esac
  done
}
cache_chain_stamp() {
  cache_paths || return 74
  test "$cache_missing" = false || return 74
  for directory in /data "$data" "$app" "$app/cache" "$icons"; do
    test ! -L "$directory" && test -d "$directory" || return 74
    stat -c '%d:%i:%u' "$directory" || return 74
  done
}
cache_purge_fallback() {
  test "$(id -u)" = 0 && test "$(getenforce)" = Permissive || return 74
  cache_reboot_proved || return 74
  cache_paths || return 74
  test "$cache_missing" = false || return 0
  inventory=/data/system/packages.list
  test -d /data/system && test ! -L /data/system && test -f "$inventory" && test ! -L "$inventory" || return 74
  owner=$(stat -c %u "$inventory") || return 74
  case "$owner" in 0|1000) :;; *) return 74;; esac
  test "$(stat -c %h "$inventory")" = 1 && test "$(stat -c %s "$inventory")" -le 4194304 || return 74
  mode=$(stat -c %a "$inventory") || return 74
  test "$((0$mode & 2))" = 0 || return 74
  if test "$((0$mode & 16))" -ne 0; then
    group=$(stat -c %g "$inventory") || return 74
    case "$group" in 0|1000) :;; *) return 74;; esac
  fi
  uid=$(awk '$1 == "com.qinggan.app.launcher" { if (found++ || NF < 6 || $2 !~ /^[0-9]+$/ || ($4 != "/data/user/0/com.qinggan.app.launcher" && $4 != "/data/data/com.qinggan.app.launcher")) exit 74; result=$2 } END { if (found != 1) exit 74; print result }' /data/system/packages.list) || return 74
  test "$uid" -ge 1000 && test "$uid" -lt 100000 || return 74
  for directory in "$app" "$app/cache" "$icons"; do test "$(stat -c %u "$directory")" = "$uid" || return 74; done
  stamp=$(cache_chain_stamp) || return 74
  before=$(stat -c '%d:%i' "$icons") || return 74
  exec 9< "$icons" || return 74
  test "$(stat -L -c '%d:%i' /proc/self/fd/9)" = "$before" || return 74
  sh -c 'test -d /proc/self/fd/9' || return 74
  count=0
  for entry in "$icons"/.vbi1-*; do
    test -e "$entry" || test -L "$entry" || continue
    name=${entry##*/}; cache_owned_name "$name" || continue
    count=$((count+1)); test "$count" -le 4096 || return 74
    test "$(cache_chain_stamp)" = "$stamp" || return 74
    anchored=/proc/self/fd/9/$name
    test "$(stat -c '%u:%h' "$anchored")" = "$uid:1" || return 74
    if test ! -L "$anchored"; then test -f "$anchored" || return 74; fi
    rm -f -- "$anchored" || return 74
    test "$(cache_chain_stamp)" = "$stamp" || return 74
  done
  sync "$icons" || return 74
  cache_empty || return 74
  test "$(cache_chain_stamp)" = "$stamp" || return 74
  exec 9<&-
}

cache_no_injected_writers() {
  for process in /proc/[0-9]*; do
    test -d "$process" || continue
    if grep -Fq '/data/voboost/' "$process/maps" 2>/dev/null; then return 1
    else result=$?; if test "$result" -ne 1 && test -d "$process"; then return 74; fi; fi
  done
}
