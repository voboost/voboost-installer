# Fixed passive inventory. No directory recursion or private product inputs.
# Each command has an independent deadline and output ceiling; statuses are
# retained separately from the payload, including unsupported OEM commands.
section() {
  name=$1; shift
  limit=262144; deadline=5
  case "$name" in logcat) limit=33554432; deadline=30;; kernel) limit=4194304; deadline=10;; esac
  printf '\nSECTION %s limit=%s deadline=%s\n' "$name" "$limit" "$deadline"
  { { timeout "$deadline" "$@" 2>/dev/null; printf '\nRESULT %s exit=%s\n' "$name" "$?" >&3; } | {
      head -c "$limit"
      extra=$(head -c 1 | wc -c)
      if test "$extra" -eq 0; then
        printf '\nRETENTION %s truncated=no\n' "$name"
      else
        printf '\nRETENTION %s truncated=yes\n' "$name"
      fi
      cat >/dev/null
  }; } 3>&1
}
section identity id
section selinux getenforce
section boot cat /proc/sys/kernel/random/boot_id /proc/uptime
section processes ps -AZ
section init-install getprop init.svc.voboost-install
section init-daemon getprop init.svc.voboost-daemon
section init-inject getprop init.svc.voboost-inject
section boot-complete getprop sys.boot_completed
section contexts ls -ldZ /data/voboost /data/voboost/logs /data/voboost/status.json /data/voboost/operation.json /system/etc/init/voboost.rc
section logcat logcat -b all -d
section kernel dmesg
section crash-inventory ls -lZ /sys/fs/pstore /data/tombstones
section device-labels ls -ldZ /dev /dev/block /dev/block/vdh /dev/cis_can
section device-metadata stat -c '%n|%F|%u:%g|%a|%s' /dev /dev/block /dev/block/vdh /dev/cis_can
section proc-mounts cat /proc/mounts
section daemon-status sh -c '
found=no
for pid in $(pidof voboost-daemon 2>/dev/null | head -c 256); do
  case "$pid" in ""|*[!0-9]*) continue;; esac
  test "$(readlink /proc/$pid/exe)" = /data/voboost/voboost-daemon || continue
  printf "daemon-pid=%s\n" "$pid"
  found=yes
  grep -E "^(Name|Uid|Gid|Groups|CapInh|CapPrm|CapEff|CapBnd|CapAmb|NoNewPrivs|Seccomp):" /proc/$pid/status || printf "RESULT daemon-status unavailable-status-read\n"
done
test "$found" = yes || printf "RESULT daemon-status unavailable-no-matching-readable-process\n"'
section role-metadata stat -c '%n|%F|%u:%g|%a|%s|%y' /data/voboost/voboost-daemon /data/voboost/voboost-inject /data/voboost/voboost-install /data/voboost/voboost-restore /data/voboost/voboost-uninstall
if test "${privileged-no}" = yes; then
for file in /data/voboost/operation.json /data/voboost/status.json /data/voboost/voboost.json; do
  mode=600
  test "$file" != /data/voboost/status.json || mode=644
  if test ! -L /data/voboost && test "$(stat -c '%u:%g:%a' /data/voboost 2>/dev/null)" = '0:0:755' && test ! -L "$file" && test -f "$file" && test "$(stat -c '%u:%g:%a:%h' "$file" 2>/dev/null)" = "0:0:$mode:1"; then
    section "$file" cat "$file"
  else
    printf '\nRESULT %s missing-or-untrusted\n' "$file"
  fi
done
for file in /data/voboost/logs/product-system-error.json /data/voboost/logs/install-progress.jsonl; do
  if test ! -L /data/voboost && test "$(stat -c '%u:%g:%a' /data/voboost 2>/dev/null)" = '0:0:755' && test ! -L /data/voboost/logs && test "$(stat -c '%u:%g:%a' /data/voboost/logs 2>/dev/null)" = '0:0:700' && test ! -L "$file" && test -f "$file" && test "$(stat -c '%u:%g:%a:%h' "$file" 2>/dev/null)" = '0:0:600:1'; then
    section "$file" cat "$file"
  else
    printf '\nRESULT %s missing-or-untrusted\n' "$file"
  fi
done
for file in /sys/fs/pstore/console-ramoops /sys/fs/pstore/console-ramoops-0 /sys/fs/pstore/dmesg-ramoops-0; do
  if test ! -L /sys/fs/pstore && test ! -L "$file" && test -f "$file" && test "$(stat -c '%u' "$file" 2>/dev/null)" = 0; then
    section "$file" cat "$file"
  else
    printf '\nRESULT %s missing-or-untrusted\n' "$file"
  fi
done
section tombstone-traces sh -c '
test ! -L /data/tombstones && test "$(stat -c %u /data/tombstones)" = 0 || exit 1
found=no
for slot in 00 01 02 03 04 05 06 07 08 09 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31; do
  file=/data/tombstones/tombstone_$slot
  test ! -L "$file" && test -f "$file" && test "$(stat -c %u "$file")" = 0 || continue
  head -c 65536 "$file" | grep -E "^(Cmdline:|pid:).*([ /:>])(voboost-[a-z-]+|ru[.]voboost|system_server|cmd|com[.]android[.]systemui|com[.]android[.]launcher3|com[.]qinggan[.]app[.]launcher)([ <:]|$)" >/dev/null || continue
  printf "TOMBSTONE %s input-limit=262144\n" "$file"
  found=yes
  size=$(stat -c %s "$file")
  test "$size" -le 262144 || printf "RETENTION %s input-truncated=yes\n" "$file"
  head -c 262144 "$file" | awk '\''/^(Cmdline:|pid:)/ && match($0, /(voboost-[a-z-]+|ru[.]voboost|system_server|cmd|com[.]android[.]systemui|com[.]android[.]launcher3|com[.]qinggan[.]app[.]launcher)/) { print "target-process=" substr($0,RSTART,RLENGTH); next } /^(ABI:|Build fingerprint:|Abort message:|signal [0-9])/ { print; next } /^[[:space:]]*#[0-9]+[[:space:]]/ { print; next } /^[[:space:]]*[0-9a-f]+-[0-9a-f]+[[:space:]]/ && /\/(system|vendor|apex|data\/voboost)\// { print }'\''
done
test "$found" = yes || printf "RESULT tombstone-traces omitted-no-matching-readable-target\n"'
else
  printf '\nRESULT product-files,pstore,tombstone-traces omitted-requires-root-preparation\n'
fi
