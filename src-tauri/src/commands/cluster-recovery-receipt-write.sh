# The backend verifies the signed QNX receipt before authorizing this stream.
umask 077
destination=$selected/__MEMBER__
temporary=$destination.incoming.$$
test ! -e "$temporary" && test ! -L "$temporary" || exit 79
set -C
exec 3> "$temporary" || exit 79
set +C
trap 'rm -f "$temporary"' EXIT
trap 'exit 79' HUP INT TERM
head -c 65537 >&3 || exit 79
exec 3>&-
safe_file "$temporary" 65536 || exit 79
sync "$temporary" || exit 79
if test -e "$destination" || test -L "$destination"; then
  safe_file "$destination" 65536 && cmp -s "$temporary" "$destination" || exit 80
else
  # The device operation holds the serial transaction lock. Publish in
  # place under stock SELinux, which can deny creation of a hard link.
  mv -n "$temporary" "$destination" || exit 79
  safe_file "$destination" 65536 || exit 80
  if test -e "$temporary"; then
    cmp -s "$temporary" "$destination" || exit 80
  fi
fi
rm -f "$temporary" || exit 79
sync "$destination" && sync "$selected" || exit 79
trap - EXIT
trap - HUP INT TERM
printf '%s\n' '{"schemaVersion":1,"retained":true}'
