# These names are candidates for observation only. They confer no authority to remove files.
overlay_absence() {
  for dir in /vendor /data; do
    if ! test -d "$dir" || test -L "$dir" || ! test -r "$dir" || ! test -x "$dir"; then
      printf 'overlay unknown: cannot inspect %s\n' "$dir" >&2
      return 1
    fi
  done
  for dir in /vendor/overlay /data/resource-cache; do
    if test -d "$dir" && ! test -L "$dir"; then
      if find "$dir" -mindepth 1 -maxdepth 1 -print >/dev/null 2>&1; then continue; fi
    elif ! test -e "$dir" && ! test -L "$dir"; then
      if listed=$(find "${dir%/*}" -mindepth 1 -maxdepth 1 -name "${dir##*/}" -print 2>&1) &&
        test -z "$listed"; then continue; fi
    fi
    printf 'overlay unknown: cannot inspect %s\n' "$dir" >&2
    return 1
  done
  for candidate in /vendor/overlay/voboost-* /vendor/overlay/.voboost-* /data/resource-cache/*@voboost-*.apk@idmap /data/resource-cache/*ru.voboost.translation*; do
    if test -e "$candidate" || test -L "$candidate"; then
      printf 'overlay present: %s\n' "$candidate" >&2
      return 1
    fi
  done
  if ! boot_ready=$(getprop sys.boot_completed 2>&1) || ! test "$boot_ready" = 1; then
    printf '%s\n' 'overlay unknown: Android boot is not complete' >&2
    return 1
  fi
  if ! packages=$(pm list packages -u ru.voboost.translation 2>&1); then
    printf '%s\n' 'overlay unknown: PackageManager query failed' >&2
    return 1
  fi
  if test -n "$packages"; then
    if printf '%s\n' "$packages" | grep -E '^package:ru[.]voboost[.]translation[.]' >&2; then
      printf '%s\n' 'overlay present: PackageManager registration' >&2
    else
      printf '%s\n' 'overlay unknown: unexpected PackageManager output' >&2
    fi
    return 1
  fi
  if ! overlays=$(cmd overlay list --user 0 2>&1); then
    printf '%s\n' 'overlay unknown: OverlayManager query failed' >&2
    return 1
  fi
  if printf '%s\n' "$overlays" | grep -E '(^|[[:space:]])ru[.]voboost[.]translation[.]' >&2; then
    printf '%s\n' 'overlay present: OverlayManager registration' >&2
    return 1
  elif test "$?" -ne 1; then
    printf '%s\n' 'overlay unknown: OverlayManager registration filter failed' >&2
    return 1
  fi
  # OEM lines are package/target names or overlay records with a three-character state.
  if printf '%s\n' "$overlays" | grep -Eqv '^([[:alnum:]_.]+|\[[xX -]\] [[:alnum:]_.:]+|--- [[:alnum:]_.:]+)?$'; then
    printf '%s\n' 'overlay unknown: unexpected OverlayManager output' >&2
    return 1
  elif test "$?" -ne 1; then
    printf '%s\n' 'overlay unknown: OverlayManager format filter failed' >&2
    return 1
  fi
}
