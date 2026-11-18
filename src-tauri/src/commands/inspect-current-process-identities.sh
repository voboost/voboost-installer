# Fixed current OS identities; no resident status or agent log data supplies these rows.
(
LC_ALL=C; export LC_ALL
set -f
printf '\ncurrent-process-identities:\n'
identity_unavailable() { printf 'current-process-identities-end=unavailable\n'; exit 0; }
test "$(id -u)" = 0 && test "$(getenforce)" = Enforcing && test "$(getprop sys.boot_completed)" = 1 || identity_unavailable
identity_boot=$(head -c 37 /proc/sys/kernel/random/boot_id) || identity_unavailable
case "$identity_boot" in ''|*[!0-9a-f-]*) identity_unavailable;; esac
test "${#identity_boot}" = 36 || identity_unavailable
printf 'schemaVersion=1\nbootId=%s\nenforcing=Enforcing\n' "$identity_boot"
identity_starttime() {
    identity_stat=$(head -c 4097 "/proc/$1/stat") || return 1
    test "${#identity_stat}" -le 4096 && test "${identity_stat%% *}" = "$1" || return 1
    identity_fields=${identity_stat##*) }
    test "$identity_fields" != "$identity_stat" || return 1
    set -- $identity_fields
    test "$#" -ge 20 && test "$#" -le 64 || return 1
    shift 19
    case "$1" in ''|0|0*|*[!0-9]*) return 1;; esac
    test "${#1}" -le 20 || return 1
    printf '%s' "$1"
}
identity_argv0() {
    identity_argv=$(head -c 4097 "/proc/$1/cmdline" | tr '\000' '\n' | head -n 1)
    case "$identity_argv" in ''|*[!A-Za-z0-9_./:-]*) return 1;; esac
    test "${#identity_argv}" -le 4096 || return 1
    printf '%s' "$identity_argv"
}
identity_native_pid() {
    case "$identity_name" in
        voboost-inject) identity_pid_file=/data/voboost/run/inject.pid;;
        voboost-daemon) identity_pid_file=/data/voboost/run/daemon.pid;;
        *) return 1;;
    esac
    test -d /data/voboost && test ! -L /data/voboost && test -d /data/voboost/run && test ! -L /data/voboost/run || return 1
    test "$(stat -c '%u:%g' /data/voboost /data/voboost/run)" = "$(printf '0:0\n0:0')" || return 1
    test -f "$identity_pid_file" && test ! -L "$identity_pid_file" && test "$(stat -c '%u:%g:%a:%h' "$identity_pid_file")" = '0:0:600:1' || return 1
    identity_pid=$(head -c 17 "$identity_pid_file") || return 1
    case "$identity_pid" in ''|0*|*[!0-9]*) return 1;; esac
    test "$identity_pid" -gt 1 && test "$identity_pid" -le 2147483647 || return 1
    printf '%s' "$identity_pid"
}
# Exact installed owner backing only; this is file identity proof, not cryptographic process attestation.
identity_owner_exe() {
    identity_owner_path=/data/voboost/voboost-daemon
    test -f "$identity_owner_path" && test ! -L "$identity_owner_path" || return 1
    test "$(readlink "/proc/$identity_pid/exe")" = "$identity_owner_path" || return 1
    identity_backing=$(stat -L -c '%d:%i:%u:%g:%a:%h' "$identity_owner_path") || return 1
    case "$identity_backing" in *:0:0:700:1) ;; *) return 1;; esac
    test "$(stat -L -c '%d:%i:%u:%g:%a:%h' "/proc/$identity_pid/exe")" = "$identity_backing" || return 1
    test "$(readlink "/proc/$identity_pid/exe")" = "$identity_owner_path" || return 1
    test "$(stat -L -c '%d:%i:%u:%g:%a:%h' "$identity_owner_path")" = "$identity_backing" || return 1
    printf '%s' "$identity_backing"
}
for identity_name in voboost-inject voboost-daemon com.qinggan.systemservice com.qinggan.canbus.service com.qinggan.app.setting com.qinggan.app.launcher com.qinggan.app.vehiclesetting com.qinggan.app.settingnewwork com.qinggan.systemui com.qinggan.bluetoothphone com.qinggan.media; do
    identity_row() {
        if test "$identity_name" = voboost-inject || test "$identity_name" = voboost-daemon; then identity_pid=$(identity_native_pid) || return 1
        else identity_pid=$(pidof "$identity_name") || return 1; fi
        case "$identity_pid" in ''|0*|*[!0-9]*) return 1;; esac
        test "$identity_pid" -gt 1 && test "$identity_pid" -le 2147483647 || return 1
        if test "$identity_name" = voboost-daemon; then identity_owner_backing=$(identity_owner_exe) || return 1; fi
        identity_start=$(identity_starttime "$identity_pid") || return 1
        identity_cmd=$(identity_argv0 "$identity_pid") || return 1
        if test "$identity_name" = voboost-inject || test "$identity_name" = voboost-daemon; then
            case "$identity_cmd" in
                /data/voboost/"$identity_name") ;;
                /data/voboost/generations/*/"$identity_name")
                    identity_generation=${identity_cmd#/data/voboost/generations/}; identity_generation=${identity_generation%/"$identity_name"}
                    test "${#identity_generation}" = 64 || return 1
                    case "$identity_generation" in *[!0-9a-f]*) return 1;; esac;;
                *) return 1;;
            esac
            test "$(identity_native_pid)" = "$identity_pid" || return 1
        else test "$identity_cmd" = "$identity_name" || return 1; fi
        test "$(identity_starttime "$identity_pid")" = "$identity_start" && test "$(identity_argv0 "$identity_pid")" = "$identity_cmd" || return 1
        if test "$identity_name" = voboost-daemon; then test "$(identity_owner_exe)" = "$identity_owner_backing" && test "$(identity_native_pid)" = "$identity_pid" && test "$(identity_starttime "$identity_pid")" = "$identity_start" || return 1; fi
        printf 'process=%s pid=%s starttime=%s argv0=%s\n' "$identity_name" "$identity_pid" "$identity_start" "$identity_cmd"
        if test "$identity_name" = voboost-daemon; then printf 'owner-executable pid=%s starttime=%s path=/data/voboost/voboost-daemon backing=%s\n' "$identity_pid" "$identity_start" "$identity_owner_backing"; fi
    }
    identity_row || printf 'process=%s unavailable=missing-or-invalid\n' "$identity_name"
done
identity_after=$(head -c 37 /proc/sys/kernel/random/boot_id) || identity_unavailable
test "$identity_after" = "$identity_boot" && test "$(getenforce)" = Enforcing && test "$(getprop sys.boot_completed)" = 1 || identity_unavailable
printf 'bootIdAfter=%s\nenforcingAfter=Enforcing\nbootCompletedAfter=1\ncurrent-process-identities-end=complete\n' "$identity_after"
)
