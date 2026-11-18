# Locate one protected recovery transaction after the injection host was removed.
root='__ROOT__'
owner='__OWNER__'
test ! -e "$root/voboost-inject" && test ! -L "$root/voboost-inject" || exit 71
safe_dir() {
  test -d "$1" && test ! -L "$1" && test "$(stat -c '%u:%g:%a' -- "$1")" = "$owner:$2"
}
safe_file() {
  test -f "$1" && test ! -L "$1" && test "$(stat -c '%u:%g:%a:%h' -- "$1")" = "$owner:600:1" || return 1
  size=$(stat -c '%s' -- "$1") || return 1
  test "$size" -gt 0 && test "$size" -le "$2"
}
{ safe_dir "$root" 755 || safe_dir "$root" 700; } && safe_dir "$root/recovery" 700 || exit 72
# Only inert transaction inputs may remain after Android cleanup.
for member in "$root"/* "$root"/.[!.]* "$root"/..?*; do
  test -e "$member" || test -L "$member" || continue
  test ! -L "$member" || exit 77
  case "${member##*/}" in
    recovery|uninstall|voboost-uninstall|root.json|operation.json|operation.lock) ;;
    *) exit 77;;
  esac
done
selected=
for candidate in "$root"/recovery/*; do
  test -e "$candidate" || test -L "$candidate" || continue
  transaction=${candidate##*/}
  test "${#transaction}" -eq 64 || exit 73
  case "$transaction" in *[!0-9a-f]*) exit 73;; esac
  safe_dir "$candidate" 700 && safe_dir "$candidate/cluster" 700 || exit 73
  safe_file "$candidate/recovery.json" 4096 && safe_file "$candidate/cluster/uninstall-authority.json" 65536 || exit 74
  test -z "$selected" || exit 75
  selected=$candidate/cluster
done
test -n "$selected" || exit 76
