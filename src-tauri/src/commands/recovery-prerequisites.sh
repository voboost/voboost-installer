# Keep Android recovery authority while any localization or QNX state is unproved.
recovery_cluster_completed() { return 1; }
recovery_prerequisites() {
  overlay_absence || return 1
  for dir in /data /data/voboost /data/voboost/cluster /data/voboost/recovery; do
    if test -L "$dir" || { test -e "$dir" && { ! test -d "$dir" || ! test -r "$dir" || ! test -x "$dir"; }; }; then
      printf 'QNX absence unknown: cannot inspect %s; recovery authority retained\n' "$dir" >&2
      return 1
    fi
  done
  for candidate in /data/voboost/cluster/* /data/voboost/cluster/.[!.]* /data/voboost/cluster/..?*; do
    if test -e "$candidate" || test -L "$candidate"; then
      printf 'QNX absence unknown: retained Cluster state at %s requires signed removal\n' "$candidate" >&2
      return 1
    fi
  done
  for transaction in /data/voboost/recovery/* /data/voboost/recovery/.[!.]* /data/voboost/recovery/..?*; do
    test -e "$transaction" || test -L "$transaction" || continue
    if test -L "$transaction" || ! test -d "$transaction" || ! test -r "$transaction" || ! test -x "$transaction"; then
      printf 'QNX absence unknown: cannot inspect recovery transaction; authority retained\n' >&2
      return 1
    fi
    for member in "$transaction/cluster" "$transaction/recovery.json"; do
      if test -e "$member" || test -L "$member"; then
        if ! recovery_cluster_completed "$transaction"; then
          printf 'QNX absence unknown: retained recovery requires signed removal\n' >&2
          return 1
        fi
        break
      fi
    done
  done

}
