; printf '\nandroid-anr-evidence:\n'
printf 'retention=latest-256-events,first-524288-trace-bytes; traces-may-predate-current-boot\n'
printf 'captured-utc='; date -u '+%Y-%m-%dT%H:%M:%SZ'
printf 'captured-uptime='; head -c 64 /proc/uptime 2>&1
printf '\nevents:\n'
logcat -b events -d -v threadtime -t 256 'am_anr:I' 'am_crash:I' '*:S' 2>&1 | tail -c 32768
printf '\ntraces:\n'
if test -d /data/anr && test ! -L /data/anr; then
  candidate=$(ls -1t /data/anr/anr_* /data/anr/traces.txt 2>/dev/null | head -1)
  name=${candidate##*/}
  case "$name" in
    traces.txt) valid=1;;
    anr_*) suffix=${name#anr_}; case "$suffix" in ''|*[!0-9_.-]*) valid=0;; *) valid=1;; esac;;
    *) valid=0;;
  esac
  if test "$valid" = 1 && test "$candidate" = "/data/anr/$name" && test -f "$candidate" && test ! -L "$candidate"; then
    printf 'path=%s\n' "$candidate"
    ls -ln "$candidate" 2>&1
    if test -r "$candidate"; then
      head -c 524288 "$candidate" 2>&1
      rc=$?; printf '\ntrace-read-exit=%s\n' "$rc"
    else
      printf 'unavailable: trace not readable under current domain\n'
    fi
  else
    printf 'unavailable: no supported regular non-symlink trace\n'
    ls -ld /data/anr 2>&1
  fi
else
  printf 'unavailable: ANR directory absent, inaccessible, or symlink\n'
  ls -ld /data/anr 2>&1
fi
printf '\n'
