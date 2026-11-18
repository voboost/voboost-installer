# Stop only fixed product init services; never kill a PID from a stale record.
recovery_stop_writers() {
  services='voboost-install voboost-relabel voboost-restore voboost-uninstall voboost-uninstall-watchdog voboost-uninstall-successor voboost-inject voboost-daemon voboost-reboot'
  for service in $services; do setprop ctl.stop "$service" || return 74; done
  attempt=0
  while test "$attempt" -lt 30; do
    stopped=true
    for service in $services; do
      state=$(getprop "init.svc.$service") || return 74
      case "$state" in ''|stopped) ;; *) stopped=false;; esac
    done
    for process in /proc/[0-9]*; do
      test -d "$process" || continue
      if executable=$(readlink "$process/exe" 2>/dev/null); then
        case "$executable" in /data/voboost/*) stopped=false;; esac
      elif test -d "$process"; then
        if grep -Eq '^State:[[:space:]]*[ZX]' "$process/status" 2>/dev/null; then continue; fi
        # PF_KTHREAD identifies kernel workers, which have no userspace exe.
        # Do not treat an unreadable userspace executable as a kernel worker.
        if record=$(cat "$process/stat" 2>/dev/null); then
          record=${record##*) }
          set -- $record
          if test "$#" -ge 7; then
            case "$7" in ''|*[!0-9]*) ;; *)
              if test "$(($7 & 2097152))" -ne 0; then continue; fi;;
            esac
          fi
        fi
        test -d "$process" || continue
        echo 'Cannot verify recovery writer executable; recovery state retained.' >&2
        return 74
      fi
    done
    if test "$stopped" = true; then return 0; fi
    attempt=$((attempt + 1))
    sleep 0.1 || return 74
  done
  echo 'Product recovery writers have not stopped; recovery state retained.' >&2
  return 74
}

