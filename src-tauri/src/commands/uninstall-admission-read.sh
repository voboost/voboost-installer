# Older installed policies do not grant su read access to the protected result.
# Only this fixed installed query may use the bounded installer read window.
set -eu
test "$(id -u)" = 0 || exit 76
command -v timeout >/dev/null || exit 76
restore_enforcing() {
  result=$?
  trap - EXIT
  trap '' HUP INT TERM
  if ! setenforce 1 || test "$(getenforce)" != Enforcing; then
    echo 'Uninstall inspection could not restore Enforcing.' >&2
    exit 76
  fi
  exit "$result"
}
trap restore_enforcing EXIT
trap 'exit 76' HUP INT TERM
setenforce 0 && test "$(getenforce)" = Permissive || exit 76
timeout -k 1 15 /data/voboost/voboost-inject --inspect-uninstall-admission

