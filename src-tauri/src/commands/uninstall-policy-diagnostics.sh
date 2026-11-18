# Passive observations only; these fields never authorize uninstall absence.
printf 'policy-diagnostics: diagnostic-only; absence-proof=unchanged\n'
printf 'id-context=%s\n' "$(id -Z 2>&1 | head -c 256)"
printf 'selinux-enforcement=%s\n' "$(getenforce 2>&1 | head -c 256)"
printf 'strings-deadline-seconds=5; strings-error-retention-bytes=512\n'
for policy_path in /sys/fs/selinux/policy /vendor/etc/selinux/precompiled_sepolicy; do
  printf 'policy-path=%s\n' "$policy_path"
  policy_readable=no; test ! -r "$policy_path" || policy_readable=yes
  policy_symlink=no; test ! -L "$policy_path" || policy_symlink=yes
  printf 'readable=%s; symlink=%s\n' "$policy_readable" "$policy_symlink"
  policy_stat=$(stat -c '%F|%a|%u:%g|%h|%s' "$policy_path" 2>&1 | head -c 512)
  printf 'stat-metadata=%s\n' "$policy_stat"
  if test "$policy_symlink" = yes; then
    printf 'strings-exit-status=not-run; voboost-marker=unavailable; reason=symlink\n'
    continue
  fi
  if test ! -f "$policy_path"; then
    printf 'strings-exit-status=not-run; voboost-marker=unavailable; reason=nonregular-or-missing\n'
    continue
  fi
  policy_size=$(printf '%s\n' "$policy_stat" | awk -F '|' 'NR == 1 { print $5 }')
  case "$policy_size" in
    ''|*[!0-9]*) printf 'strings-exit-status=not-run; voboost-marker=unavailable; reason=size-unavailable\n'; continue;;
  esac
  if test "${#policy_size}" -gt 8 || test "$policy_size" -gt 67108864; then
    printf 'strings-exit-status=not-run; voboost-marker=unavailable; reason=oversized\n'
    continue
  fi
  # FD 3 carries only bounded diagnostic records. Policy stdout is streamed
  # through a draining filter; stderr is bounded and drained independently.
  # The status belongs to this one timed read, never to a second retry.
  policy_result=$(
    {
      {
        {
          timeout 5 strings "$policy_path"
          printf 'strings-exit-status=%s\n' "$?" >&3
        } | grep -E '(^|_)voboost(_|$)' >/dev/null
        printf 'marker-filter-exit-status=%s\n' "$?" >&3
      } 2>&1 | {
        policy_error=$({ head -c 512; cat >/dev/null; } | tr '\r\n' '  ' | tr -cd '\11\40-\176')
        printf 'strings-error=%s\n' "$policy_error" >&3
      }
    } 3>&1
  )
  printf '%s\n' "$policy_result"
  policy_status=$(printf '%s\n' "$policy_result" | awk -F '=' '/^strings-exit-status=/ { print $2 }')
  policy_filter_status=$(printf '%s\n' "$policy_result" | awk -F '=' '/^marker-filter-exit-status=/ { print $2 }')
  policy_marker=unavailable
  if test "$policy_status" = 0; then
    case "$policy_filter_status" in 0) policy_marker=present;; 1) policy_marker=absent;; esac
  fi
  printf 'voboost-marker=%s\n' "$policy_marker"
done
