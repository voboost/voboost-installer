# Every byte below has already passed request/receipt/boot authentication.
cluster_recovery_completion_matches() {
  test "$selected" = "$root/recovery/__TRANSACTION__/cluster" || return 1
  safe_file "$selected/uninstall-authority.json" 65536 && safe_file "$selected/uninstall-final-report.vbc" 65536 || return 1
  test "$(base64 < "$selected/uninstall-authority.json" | tr -d '\n')" = '__AUTHORITY__' \
    && test "$(base64 < "$selected/uninstall-final-report.vbc" | tr -d '\n')" = '__RECEIPT__'
}
recovery_cluster_completed() {
  test "$1/cluster" = "$selected" && cache_reboot_proved
}
cache_reboot_proved() {
  cluster_recovery_completion_matches || return 1
  test "$(cat /proc/sys/kernel/random/boot_id)" = '__BOOT__' || return 1
  safe_file "$root/operation.json" 16384 || return 1
  test "$(base64 < "$root/operation.json" | tr -d '\n')" = '__REPORT__' || return 1
  cache_no_injected_writers
}
cache_reboot_proved || exit 74
