set -eu
test "$(id -u)" = 0 && test "$(getenforce)" = Permissive || exit 74
root=/data/voboost
# Empty earliest-partial install needs neither helper nor a new boot.
if test ! -e "$root/voboost-uninstall" && test ! -L "$root/voboost-uninstall" \
  && test ! -e "$root/run/icon-cache-reboot.json" && test ! -L "$root/run/icon-cache-reboot.json" \
  && test ! -e /system/etc/init/voboost.rc && test ! -L /system/etc/init/voboost.rc \
  && cache_empty && cache_no_injected_writers; then
  printf '%s\n' '{"schemaVersion":1,"needsReboot":false}'
  exit 0
fi
for directory in /data "$root"; do test -d "$directory" && test ! -L "$directory" || exit 74; done
test "$(stat -c '%u:%g' "$root")" = 0:0 || exit 74
if test ! -e "$root/run" && test ! -L "$root/run"; then mkdir "$root/run" && chmod 755 "$root/run"; fi
test -d "$root/run" && test ! -L "$root/run" && test "$(stat -c '%u:%g:%a' "$root/run")" = 0:0:755 || exit 74
cache_boot || exit 74
checkpoint=$root/run/icon-cache-reboot.json
if test -e "$checkpoint" || test -L "$checkpoint"; then
  cache_checkpoint || exit 74
else
  temporary=$root/run/.icon-cache-reboot.new
  if test -e "$temporary" || test -L "$temporary"; then
    test -f "$temporary" && test ! -L "$temporary" && test "$(stat -c '%u:%g:%a:%h' "$temporary")" = 0:0:600:1 || exit 74
    rm -f "$temporary" && sync "$root/run" || exit 74
  fi
  (umask 077; set -C; printf '{"schemaVersion":1,"priorBootId":"%s"}' "$boot" > "$temporary") || exit 74
  sync "$temporary" && mv "$temporary" "$checkpoint" && sync "$root/run" || exit 74
  prior=$boot
fi
hook=/system/etc/init/voboost.rc
if test "$boot" = "$prior"; then
  test ! -L "$hook" || exit 74
  if test -e "$hook"; then test -f "$hook" && test "$(stat -c '%u:%g:%h' "$hook")" = 0:0:1 || exit 74; rm -f "$hook" && sync /system/etc/init || exit 74; fi
  printf '%s\n' '{"schemaVersion":1,"needsReboot":true}'
else
  cache_reboot_proved || exit 74
  printf '%s\n' '{"schemaVersion":1,"needsReboot":false}'
fi
