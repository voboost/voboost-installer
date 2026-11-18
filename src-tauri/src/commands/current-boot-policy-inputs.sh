set -eu
# Read-only witness for a subsequent ordinary reboot; never proof of the
# policy already loaded in this boot.
test "$(getenforce)" = Enforcing || exit 72
for p in /odm/etc/selinux/precompiled_sepolicy /debug_ramdisk/userdebug_plat_sepolicy.cil; do
  test ! -e "$p" && test ! -L "$p" || exit 72
done
check_file() {
  p=$1
  test -f "$p" && test ! -L "$p" || exit 72
  parent=${p%/*}
  while test "$parent" != /; do
    test -d "$parent" && test ! -L "$parent" || exit 72
    parent_meta=$(stat -c '%u:%a' "$parent")
    case "$parent_meta" in 0:755|0:555|0:750) ;; *) exit 72;; esac
    parent=${parent%/*}; test -n "$parent" || parent=/
  done
}
p=/vendor/etc/selinux/precompiled_sepolicy
check_file "$p"
test "$(stat -c '%u:%g:%a:%h' "$p")" = 0:0:644:1 || exit 72
size=$(stat -c %s "$p"); test "$size" -gt 0 && test "$size" -le 67108864 || exit 72
digest=$(sha256sum "$p"); digest=${digest%% *}
label=$(ls -Zd "$p"); label=${label%% *}
text=$(strings "$p") || exit 72
if printf '%s\n' "$text" | grep -Eq '(^|_)voboost(_|$)'; then exit 72; else test $? = 1 || exit 72; fi
test "$(stat -c '%u:%g:%a:%h' "$p")" = 0:0:644:1 && test "$(stat -c %s "$p")" = "$size" || exit 72
again=$(sha256sum "$p"); test "${again%% *}" = "$digest" || exit 72
printf '{"schemaVersion":2,"path":"/vendor/etc/selinux/precompiled_sepolicy","size":%s,"sha256":"%s","uid":0,"gid":0,"mode":"0644","context":"%s","sidecars":[' "$size" "$digest" "$label"
sdk=$(getprop ro.build.version.sdk)
case "$sdk" in
28) selectors='/vendor/etc/selinux/precompiled_sepolicy.plat_and_mapping.sha256';;
30) selectors='/vendor/etc/selinux/precompiled_sepolicy.plat_sepolicy_and_mapping.sha256 /vendor/etc/selinux/precompiled_sepolicy.system_ext_sepolicy_and_mapping.sha256 /vendor/etc/selinux/precompiled_sepolicy.product_sepolicy_and_mapping.sha256';;
*) exit 72;;
esac
separator=
for p in $selectors; do
  test ! -L "$p" || exit 72
  if test ! -e "$p"; then
    printf '%s{"path":"%s","present":false,"pristine":[],"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","uid":0,"gid":0,"mode":420,"selinuxContext":[117,58,111,98,106,101,99,116,95,114,58,118,101,110,100,111,114,95,102,105,108,101,58,115,48]}' "$separator" "$p"
  else
    check_file "$p"
    meta=$(stat -c '%u:%g:%a:%h' "$p")
    case "$meta" in 0:0:444:1) mode=292;; 0:0:644:1) mode=420;; *) exit 72;; esac
    size=$(stat -c %s "$p"); test "$size" -gt 0 && test "$size" -le 512 || exit 72
    digest=$(sha256sum "$p"); digest=${digest%% *}
    raw=$(od -An -v -tu1 "$p") || exit 72
    bytes=$(printf '%s' "$raw" | tr -s ' \n' ',' | sed 's/^,//;s/,$//')
    label=$(ls -Zd "$p"); label=${label%% *}
    raw_label=$(printf '%s' "$label" | od -An -v -tu1) || exit 72
    label_bytes=$(printf '%s' "$raw_label" | tr -s ' \n' ',' | sed 's/^,//;s/,$//')
    test "$(stat -c '%u:%g:%a:%h' "$p")" = "$meta" && test "$(stat -c %s "$p")" = "$size" || exit 72
    again=$(sha256sum "$p"); test "${again%% *}" = "$digest" || exit 72
    printf '%s{"path":"%s","present":true,"pristine":[%s],"sha256":"%s","uid":0,"gid":0,"mode":%s,"selinuxContext":[%s]}' "$separator" "$p" "$bytes" "$digest" "$mode" "$label_bytes"
  fi
  separator=,
done
printf ']}\n'
test "$(getenforce)" = Enforcing || exit 72
