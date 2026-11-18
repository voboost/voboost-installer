# Fixed installer-owned SELinux window. stdin is retained by the ADB owner.
PATH=/system/bin:/system/xbin
export PATH
umask 077
trap '' PIPE
if test "$(id -u)" != 0; then
  exit 73
fi
owner_identity() {
  stat_line=$(cat "/proc/$1/stat") || return 1
  stat_fields=${stat_line##*) }
  set -- $stat_fields
  test "$#" -ge 20 || return 1
  shift 19
  case "$1" in ''|*[!0-9]*) return 1;; esac
  printf '%s\n' "$1"
}
owner_alive() {
  test -d "/proc/$owner" || return 1
  current=$(owner_identity "$owner") || return 0
  test "$current" = "$owner_start"
}
owner=$$
owner_start=$(owner_identity "$owner") || exit 73
# Atomic creation is the device-wide exclusive lease; stale leases fail closed.
control=/data/local/tmp/voboost-installer-window
mkdir "$control" || exit 73
if test ! -d "$control" || test -L "$control" ||
   test "$(stat -c '%u:%g:%a' "$control")" != 0:0:700; then
  exit 73
fi
if ! setenforce 1 || test "$(getenforce)" != Enforcing; then
  rmdir "$control" || :
  exit 73
fi
watchdog=
closed=0
finish() {
  result=$1
  trap - EXIT HUP INT TERM
  if ! setenforce 1 || test "$(getenforce)" != Enforcing; then
    # The watchdog retains ownership and attempts restoration.
    exit 74
  fi
  if test -n "$watchdog"; then
    : > "$control/disarm" || exit 74
    if ! wait "$watchdog"; then
      exit 74
    fi
  fi
  if test "$result" = 0 && test "$closed" = 1; then
    printf 'VOBOOST_INSTALLER_WINDOW_ENFORCING\n' || exit 75
    exit 0
  fi
  exit "$result"
}
trap 'finish $?' EXIT
trap 'finish 76' HUP INT TERM
(
  trap '' HUP INT TERM PIPE
  : > "$control/armed" || exit 74
  remaining=600
  restored=0
  expired=0
  while :; do
    if test -f "$control/disarm"; then
      test "$(getenforce)" = Enforcing || exit 74
      rm -f "$control/disarm" "$control/armed" || exit 74
      rmdir "$control" || exit 74
      test "$expired" = 0 || exit 81
      exit 0
    fi
    if ! owner_alive; then
      if test "$restored" = 0; then
        if ! setenforce 1 || test "$(getenforce)" != Enforcing; then
          sleep 1 || :
          continue
        fi
        restored=1
      fi
      rm -f "$control/disarm" "$control/armed" || exit 74
      rmdir "$control" || exit 74
      exit 81
    fi
    if test "$remaining" -le 0 && test "$restored" = 0; then
      if setenforce 1 && test "$(getenforce)" = Enforcing; then
        restored=1
        expired=1
        printf 'VOBOOST_INSTALLER_WINDOW_EXPIRED\n'
      else
        printf 'VOBOOST_INSTALLER_WINDOW_RESTORE_FAILED\n'
      fi
    fi
    sleep 1 || :
    if test "$remaining" -gt 0; then
      remaining=$((remaining - 1))
    fi
  done
) </dev/null 2>/dev/null &
watchdog=$!
attempts=5
while test ! -f "$control/armed" && test "$attempts" -gt 0; do
  sleep 1 || exit 77
  attempts=$((attempts - 1))
done
test -f "$control/armed" || exit 77
if ! setenforce 0 || test "$(getenforce)" != Permissive; then
  exit 78
fi
printf 'VOBOOST_INSTALLER_WINDOW_READY\n' || exit 79
input=
if IFS= read -r input || test -n "$input"; then
  exit 80
fi
closed=1
finish 0
