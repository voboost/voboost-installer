set -eu
stage=enforcement
observed_enforcement=unknown
trap 'status=$?; if test "$status" -ne 0; then printf "boot-policy-inputs failed: stage=%s enforcement=%s exit=%s\n" "$stage" "$observed_enforcement" "$status" >&2; fi' EXIT
read_enforcement() {
  observed_enforcement=$(getenforce)
  case "$observed_enforcement" in Enforcing|Permissive|Disabled) ;; *) observed_enforcement=unknown;; esac
  test "$observed_enforcement" = Enforcing || exit 72
}
read_enforcement
stage=sdk
sdk=$(getprop ro.build.version.sdk)
case "$sdk" in 28|30) ;; *) exit 72;; esac
stage=policy-version
version=$(cat /vendor/etc/selinux/plat_sepolicy_vers.txt)
case "$version" in [0-9][0-9].[0-9]) ;; *) exit 72;; esac
stage=kernel-version
kernel=$(cat /sys/fs/selinux/policyvers)
case "$kernel" in [1-3][0-9]) ;; *) exit 72;; esac
test "$kernel" -ge 15 && test "$kernel" -le 33 || exit 72
stage=alternate-policy-inputs
for p in /odm/etc/selinux/precompiled_sepolicy /debug_ramdisk/userdebug_plat_sepolicy.cil; do
  stage=alternate-policy-input:$p
  test ! -e "$p" && test ! -L "$p" || exit 72
done
printf 'stock-cil-v1|%s|%s|%s\n' "$sdk" "$version" "$kernel"
emit() {
  p=$1; required=$2
  stage=input:$p
  test ! -L "$p" || exit 72
  if test ! -e "$p"; then
    test "$required" = optional || exit 72
    printf '%s|absent\n' "$p"
    return
  fi
  test -f "$p" || exit 72
  parent=${p%/*}
  while test "$parent" != /; do
    stage=parent:$parent
    test -d "$parent" && test ! -L "$parent" || exit 72
    owner=$(stat -c '%u:%a' "$parent")
    case "$owner" in 0:755|0:555|0:750) ;; *) exit 72;; esac
    parent=${parent%/*}; test -n "$parent" || parent=/
  done
  stage=metadata:$p
  meta=$(stat -c '%u:%g:%a:%h' "$p")
  if test "$p" = /system/bin/secilc; then
    case "$meta" in 0:0:755:1|0:0:700:1) ;; *) exit 72;; esac
  else
    case "$meta" in 0:0:644:1|0:0:444:1|0:2000:644:1|0:2000:444:1) ;; *) exit 72;; esac
  fi
  stage=content:$p
  size=$(stat -c %s "$p"); test "$size" -gt 0 && test "$size" -le 16777216 || exit 72
  digest=$(sha256sum "$p" | cut -d ' ' -f 1)
  label=$(ls -Zd "$p"); label=${label%% *}
  stage=pristine-cil:$p
  case "$p" in *.cil)
    grep -Eq '(^|[^[:alnum:]_])voboost(_|[^[:alnum:]_]|$)' "$p" && exit 72
    test $? = 1 || exit 72
    ;;
  esac
  stage=stable-input:$p
  test "$(stat -c '%u:%g:%a:%h' "$p")" = "$meta" && test "$(stat -c %s "$p")" = "$size" && test "$(sha256sum "$p" | cut -d ' ' -f 1)" = "$digest" || exit 72
  printf '%s|%s|%s|%s|%s\n' "$p" "$size" "$digest" "$meta" "$label"
}
emit /system/bin/secilc required
emit /vendor/etc/selinux/plat_sepolicy_vers.txt required
emit /system/etc/selinux/plat_sepolicy.cil required
emit "/system/etc/selinux/mapping/$version.cil" required
if test "$sdk" = 30; then
  emit "/system/etc/selinux/mapping/$version.compat.cil" optional
  emit /system_ext/etc/selinux/system_ext_sepolicy.cil optional
  emit "/system_ext/etc/selinux/mapping/$version.cil" optional
  emit /product/etc/selinux/product_sepolicy.cil optional
  emit "/product/etc/selinux/mapping/$version.cil" optional
fi
if test -e /vendor/etc/selinux/vendor_sepolicy.cil || test -L /vendor/etc/selinux/vendor_sepolicy.cil; then
  emit /vendor/etc/selinux/vendor_sepolicy.cil required
  emit /vendor/etc/selinux/plat_pub_versioned.cil required
  emit /vendor/etc/selinux/nonplat_sepolicy.cil optional
else
  emit /vendor/etc/selinux/vendor_sepolicy.cil optional
  emit /vendor/etc/selinux/plat_pub_versioned.cil optional
  emit /vendor/etc/selinux/nonplat_sepolicy.cil required
fi
emit /odm/etc/selinux/odm_sepolicy.cil optional
if test "$sdk" = 28; then
  emit /system/etc/selinux/plat_and_mapping_sepolicy.cil.sha256 required
else
  emit /system/etc/selinux/plat_sepolicy_and_mapping.sha256 required
  emit /system_ext/etc/selinux/system_ext_sepolicy_and_mapping.sha256 optional
  emit /product/etc/selinux/product_sepolicy_and_mapping.sha256 optional
fi
stage=enforcement-after-inventory
read_enforcement
