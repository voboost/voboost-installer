# Timing and diagnostics are separate from the canonical observation.
absence_tick() { { read absence_now absence_rest < /proc/uptime; } 2>/dev/null || absence_now=unavailable; }
absence_begin() { absence_tick; absence_started=$absence_now; printf "absence-timing stage=%s event=start uptime=%s\n" "$1" "$absence_now" >&2; }
absence_end() { absence_tick; printf "absence-timing stage=%s event=end start=%s uptime=%s verdict=%s\n" "$1" "$absence_started" "$absence_now" "$2" >&2; }
boot=$(cat /proc/sys/kernel/random/boot_id 2>/dev/null) || exit 71
absence_begin root
root=true
for path in /data/voboost /data/voboost/recovery; do
  test ! -e "$path" && test ! -L "$path" || root=false
done
absence_end root "$root"
absence_begin app-data
app_data=true
for path in /data/user/0/ru.voboost /data/user_de/0/ru.voboost /data/data/ru.voboost; do
  test ! -e "$path" && test ! -L "$path" || app_data=false
done
absence_end app-data "$app_data"
absence_begin init-file
init_file=true; test ! -e /system/etc/init/voboost.rc && test ! -L /system/etc/init/voboost.rc || init_file=false
absence_end init-file "$init_file"
# Remediation 2026-10-04 (R3): proven absence vs unobservable. A probe may
# publish absent=true only when its single command run positively reported
# the no-voboost verdict: that run's exit status, stdout and stderr are
# judged together, so a dying tool, a denied read or an error text can never
# be promoted to absence. The known OEM verdicts (probed on the pristine AVD
# under adb root) are:
#   pm list packages -u --user 0 ru.voboost -> exit 0 without an exact package record
#   appops get ru.voboost ...  -> exit 255, stderr "No UID for ru.voboost in user 0"
#   getprop init.svc.<service> -> exit 0 with empty stdout (service absent)
# Every other outcome stays unobservable and fails closed. The split
# stdout/stderr capture below reads both streams of the SAME run through one
# capture file, so a retried second run can never see a different state than
# the judged one.
capture_dir=/data/local/tmp
mkdir -p "$capture_dir" 2>/dev/null || capture_dir=
absence_begin package
package=false
if test -n "$capture_dir"; then
  pm_probe=$capture_dir/voboost-absence.$$.pm
  rm -f "$pm_probe" 2>/dev/null || true
  if : > "$pm_probe" 2>/dev/null; then
    pm_stdout=$(pm list packages -u --user 0 ru.voboost 2>"$pm_probe"); pm_status=$?
    if test "$pm_status" -eq 0 && test ! -s "$pm_probe"; then
      if test -z "$pm_stdout"; then
        package=true
      else
        printf '%s\n' "$pm_stdout" | LC_ALL=C grep -Eqv '^package:[a-z0-9_.]+$'
        pm_format_status=$?
        printf '%s\n' "$pm_stdout" | grep -Fxq 'package:ru.voboost'
        pm_product_status=$?
        if test "$pm_format_status" -eq 1 && test "$pm_product_status" -eq 1; then
          package=true
        fi
      fi
    fi
    rm -f "$pm_probe"
  fi
fi
absence_end package "$package"
absence_begin app-op
appop=false
if test -n "$capture_dir"; then
  appops_probe=$capture_dir/voboost-absence.$$.appops
  rm -f "$appops_probe" 2>/dev/null || true
  if : > "$appops_probe" 2>/dev/null; then
    appops_stdout=$(appops get ru.voboost REQUEST_INSTALL_PACKAGES 2>"$appops_probe")
    appops_status=$?
    appops_stderr=$(cat "$appops_probe" 2>/dev/null); rm -f "$appops_probe"
    if printf '%s\n' "$appops_stdout" | grep -Fq 'REQUEST_INSTALL_PACKAGES'; then
      appop=false
    elif test "$appops_status" -eq 0 -a -z "$appops_stdout" -a -z "$appops_stderr"; then
      # The tool ran, reported no operations and printed nothing.
      appop=true
    elif test "$appops_status" -eq 255; then
      case "$appops_stderr" in
        *'No UID for ru.voboost'*) appop=true;;
      esac
    fi
  fi
fi
absence_end app-op "$appop"
absence_begin mounts
mounts=false; if test -r /proc/mounts; then grep -Fq '/data/voboost' /proc/mounts 2>/dev/null; if test $? -eq 1; then mounts=true; fi; fi
absence_end mounts "$mounts"
# Process scan: a voboost surface proves presence; a LIVE process whose
# directory or exe/maps/fd surfaces cannot be read is unobservable (never
# absence); a process that exits between the /proc listing and the surface
# read is the allowed race and only skips that process. The round-2 review
# (R3) reproduced a live proc directory whose stat succeeds but whose search
# is denied: every child lookup then reports false, which must not read as
# "no voboost surfaces", so readability of the directory itself gates the
# whole per-process scan.
absence_begin processes
processes=true
for proc in /proc/[0-9]*; do
  test -d "$proc" || continue
  if test ! -r "$proc" || test ! -x "$proc"; then processes=false; continue; fi
  exe=$(readlink "$proc/exe" 2>/dev/null)
  case "$exe" in /data/voboost/*|'/data/voboost/'*' (deleted)') processes=false;; esac
  if test -L "$proc/exe" && test -z "$exe"; then processes=false; fi
  grep -Fq '/data/voboost/' "$proc/maps" 2>/dev/null
  grep_status=$?
  if test "$grep_status" -eq 0; then processes=false; fi
  if test "$grep_status" -eq 2 && test -e "$proc/maps"; then processes=false; fi
  if test -d "$proc/fd"; then
    if test -r "$proc/fd" && test -x "$proc/fd"; then
      targets=$(readlink "$proc"/fd/* 2>/dev/null); links_status=$?
      if test "$links_status" -eq 0; then
        case "$targets" in /data/voboost/*|*'
'/data/voboost/*) processes=false;; esac
      else
        # Recheck individual entries when an FD disappeared or a tool rejects batching.
        for fd in "$proc"/fd/*; do
          target=$(readlink "$fd" 2>/dev/null)
          case "$target" in /data/voboost/*|'/data/voboost/'*' (deleted)') processes=false;; esac
          if test -L "$fd" && test -z "$target"; then processes=false; fi
        done
      fi
    else
      processes=false
    fi
  fi
done
absence_end processes "$processes"
absence_begin init-services
init_services=true
for service in voboost-install voboost-relabel voboost-restore voboost-uninstall voboost-uninstall-watchdog voboost-uninstall-successor voboost-inject voboost-daemon voboost-reboot; do
  service_state=$(getprop init.svc.$service 2>/dev/null); getprop_status=$?
  if test "$getprop_status" -ne 0 || test -n "$service_state"; then init_services=false; fi
done
absence_end init-services "$init_services"
absence_begin localization-overlays
localization_overlays=false
if overlay_absence; then localization_overlays=true; fi
absence_end localization-overlays "$localization_overlays"
# Loaded policy requires either a readable no-Voboost verdict or the internal
# pristine boot witness bound before teardown and verified after a new boot.
# Other unreadable files, symlinks, dead tools and unknown grep failures remain
# unobservable; no caller-provided boolean authorizes the witness.
absence_begin policy
printf "absence-policy-mode witness=%s\n" "${verified_boot_policy:-false}" >&2
policy=false
if test "$(getenforce 2>/dev/null)" = Enforcing; then
  policy=true
  for path in /sys/fs/selinux/policy /vendor/etc/selinux/precompiled_sepolicy; do
    if test ! -r "$path" || test -L "$path"; then
      if test "$path" = /sys/fs/selinux/policy && test ! -L "$path" && test "${verified_boot_policy:-false}" = true; then
        continue
      fi
      policy=false
      continue
    fi
    text=$(strings "$path" 2>/dev/null)
    read_status=$?
    if test "$read_status" -ne 0 && test "$path" = /sys/fs/selinux/policy && test "${allow_policy_read_window:-false}" = true; then
      # Clean installation may read only after all other surfaces proved absent.
      if test "${clean_install_policy_read:-false}" = true; then
        test "$root:$app_data:$init_file:$package:$appop:$mounts:$processes:$init_services:$localization_overlays" = true:true:true:true:true:true:true:true:true || exit 76
      fi
      # A fixed cleanup or clean-install operation enables this read window.
      # Stock bounded-su can stat the loaded policy but cannot open it.
      trap 'setenforce 1 >/dev/null 2>&1 || true' EXIT
      trap 'setenforce 1 >/dev/null 2>&1 || true; exit 76' HUP INT TERM
      setenforce 0 || exit 76
      text=$(strings "$path" 2>/dev/null)
      read_status=$?
      setenforce 1 && test "$(getenforce 2>/dev/null)" = Enforcing || exit 76
      trap - EXIT
      trap - HUP INT TERM
    fi
    if test "$read_status" -ne 0 && test "$path" = /sys/fs/selinux/policy && test "${verified_boot_policy:-false}" = true; then
      # A checked pre-teardown metadata witness binds the pristine vendor
      # cache and each matching stock init selector after a confirmed reboot.
      # The witness itself rejects readable Voboost policy and accepts only
      # explicit permission denial of the loaded-policy read, under Enforcing.
      text=
      read_status=0
    fi
    if test "$read_status" -ne 0; then policy=false; continue; fi
    printf '%s\n' "$text" | grep -Eq '(^|_)voboost(_|$)'
    test $? -eq 1 || policy=false
  done
fi
absence_end policy "$policy"
printf '{"schemaVersion":1,"bootId":"%s","checks":[{"name":"root","absent":%s},{"name":"app-data","absent":%s},{"name":"init-file","absent":%s},{"name":"package","absent":%s},{"name":"app-op","absent":%s},{"name":"mounts","absent":%s},{"name":"processes","absent":%s},{"name":"init-services","absent":%s},{"name":"localization-overlays","absent":%s},{"name":"policy","absent":%s}]}\n' "$boot" "$root" "$app_data" "$init_file" "$package" "$appop" "$mounts" "$processes" "$init_services" "$localization_overlays" "$policy"
