umask 077
clock() { LC_ALL=C awk '{printf "%.0f\n", $1*1000}' /proc/uptime; }
began=$(clock) || exit 72
setup=0 hs=0 run=0 reap=0
guard() { test "$(getprop ro.kernel.qemu)" = 1 && test "$(getenforce)" = Enforcing && test "$(id -u)" = 0; }
d= name= child= child_start= stage=guard hstatus=none
alive() {
    test -n "$child" && test -n "$child_start" || return 1
    line=$(cat "/proc/$child/stat" 2>/dev/null) || return 1
    test "${line%% *}" = "$child" || return 1
    rest=${line##*) }
    test "$rest" != "$line" || return 1
    current=$(printf '%s\n' "$rest" | awk 'NF >= 20 {print $20}')
    test "$current" = "$child_start"
}
stop() {
    if alive; then kill -TERM "$child" 2>/dev/null; sleep 1; fi
    if alive; then kill -KILL "$child" 2>/dev/null; fi
    if test -n "$child"; then wait "$child" 2>/dev/null; fi
    child= child_start=
}
cache() {
    for path in /data/dalvik-cache/arm/*"$name"* /data/dalvik-cache/arm64/*"$name"* /data/dalvik-cache/x86/*"$name"* /data/dalvik-cache/x86_64/*"$name"*; do
        if test -e "$path" || test -L "$path"; then return 1; fi
    done
}
clean() {
    directory=$1
    for path in "$directory"/* "$directory"/.[!.]* "$directory"/..?*; do
        test -e "$path" || test -L "$path" || continue
        case "${path##*/}" in owner|helper.jar|child.identity|start|native.identity|native.start|native.log|snapshot.xml|snapshot.partial|server-trace.txt|launcher-trace.txt|run.log|helper.jar.arm.flock|helper.jar.arm64.flock|helper.jar.x86.flock|helper.jar.x86_64.flock) ;; *) return 1;; esac
        test -f "$path" && test ! -L "$path" && test "$(stat -c %u "$path")" = 0 || return 1
    done
    for file in helper.jar child.identity start native.identity native.start native.log snapshot.xml snapshot.partial server-trace.txt launcher-trace.txt run.log helper.jar.arm.flock helper.jar.arm64.flock helper.jar.x86.flock helper.jar.x86_64.flock owner; do
        path=$directory/$file
        if test -f "$path" && test ! -L "$path"; then rm -f "$path" || return 1; fi
    done
    rmdir "$directory"
}
recover() {
    count=0
    for entry in /data/local/tmp/voboost-ui.????????; do
        test -e "$entry" || test -L "$entry" || continue
        count=$((count+1)); test "$count" -le 32 || return 1
        test -d "$entry" && test ! -L "$entry" && test "$(stat -c %u "$entry")" = 0 && test "$(stat -c %a "$entry")" = 700 || return 1
        cname=${entry##*/}
        suffix=${cname#voboost-ui.}
        case "$suffix" in *[!A-Za-z0-9]*) return 1;; esac
        marker=$entry/owner
        test -f "$marker" && test ! -L "$marker" && test "$(stat -c %u "$marker")" = 0 && test "$(stat -c %a "$marker")" = 600 && test "$(wc -c <"$marker")" -le 192 && test "$(wc -l <"$marker")" -eq 1 || return 1
        read -r magic schema old_boot old_name extra <"$marker"
        test "$magic" = voboost-ui-owned-v1 && test "$schema" = schema=voboost-ui-windows-v1 && test "$old_name" = "directory=$cname" && test -z "$extra" || return 1
        prior=${old_boot#boot=}
        printf '%s\n' "$prior" | grep -Eq '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' || return 1
        test "$(cat "$marker")" = "voboost-ui-owned-v1 schema=voboost-ui-windows-v1 boot=$prior directory=$cname" || return 1
        # Never delete a directory from this boot, even if it appears idle.
        test "$prior" != "$boot" || continue
        guard && clean "$entry" || return 1
    done
}
launch() {
    mode=$1
    launch_at=$(clock) || exit 72
    case "$mode" in
        helper) record=$d/child.identity gate=$d/start log=$d/run.log;;
        native) record=$d/native.identity gate=$d/native.start log=$d/native.log;;
        *) return 1;;
    esac
# The child records its own immutable process generation before permission to
# exec Java. Signals are deferred only during this bounded startup handshake.
cancelled=0
trap 'cancelled=1' HUP INT TERM
VOBOOST_UI_MODE="$mode" VOBOOST_UI_PID="$pid" VOBOOST_UI_SINCE="$since" VOBOOST_UI_DIR="$d" CLASSPATH="/system/framework/uiautomator.jar:$d/helper.jar" sh -c '
clock() { LC_ALL=C awk "{printf \"%.0f\\n\", \$1*1000}" /proc/uptime; }
    cd "$VOBOOST_UI_DIR" || exit 72
    case "$VOBOOST_UI_MODE" in
        helper) record=child.identity gate=start; ulimit -f 16384;;
        native) record=native.identity gate=native.start; ulimit -f 16;;
        *) exit 72;;
    esac
    line=$(cat "/proc/$$/stat") || exit 72
    rest=${line##*) }
    test "$rest" != "$line" || exit 72
    set -f
    set -- $rest
    test "$#" -ge 20 || exit 72
    shift 19
    case "$1" in ""|*[!0-9]*) exit 72;; esac
    (set -C; printf "%s %s\n" "$$" "$1" >"$record") || exit 72
    gate_at=$(clock) || exit 72
    gate_end=$((gate_at+5000))
    while :; do
        test ! -L "$gate" || exit 72
        test -f "$gate" && break
        tick=$(clock) || exit 72
        test "$tick" -lt "$gate_end" || exit 72
        sleep 0.05
    done
    test -f "$gate" && test ! -L "$gate" || exit 72
    case "$VOBOOST_UI_MODE" in
        helper) exec app_process -Xnodex2oat -Xnoimage-dex2oat -Xnorelocate /system/bin ru.voboost.installer.observation.Main;;
        native) exec logcat -d -b main -b crash -v threadtime -v epoch -v usec --pid="$VOBOOST_UI_PID" -T "$VOBOOST_UI_SINCE" AndroidRuntime:E art:E vm-printf:I UiAutomation:W AccessibilityInteractionClient:E "*:S";;
    esac
' </dev/null >"$log" 2>&1 &
child=$!
gate_end=$((launch_at+5000))
while :; do
    if test -f "$record" && test ! -L "$record"; then break; fi
    tick=$(clock) || exit 72
    test "$tick" -lt "$gate_end" || break
    sleep 0.05
done
if test -f "$record" && test ! -L "$record" && test "$(stat -c %u "$record")" = 0 && test "$(wc -c <"$record")" -le 80; then
    read -r recorded child_start extra <"$record"
    test "$recorded" = "$child" && test -z "$extra" || child_start=
fi
case "$child_start" in ""|*[!0-9]*) wait "$child"; child=; exit 72;; esac
trap 'exit 74' HUP INT TERM
test "$cancelled" = 0 || exit 74
alive || { wait "$child"; child=; exit 72; }
hs=$(( $(clock) - launch_at ))
if test "$mode" = helper; then
    since=$(date +%s.%N) || exit 72
    printf '%s\n' "$since" | grep -Eq '^[0-9]+[.][0-9]{9}$' || exit 72
fi
(set -C; printf "start\n" >"$gate") || exit 72
}
finish() {
    status=$?
    clean_at=$(clock) || clean_at=$began
    trap - EXIT HUP INT TERM
    stop
    if test -z "$d"; then
        printf 'ui-capture stage=%s exit=%s helper_exit=%s xml_type=missing xml_bytes=0\n' "$stage" "$status" "$hstatus" >&2
        exit "$status"
    fi
    case "$d" in /data/local/tmp/voboost-ui.????????) ;; *) exit 79;; esac
    name=${d##*/}
    case "$name" in *[!A-Za-z0-9.-]*) exit 79;; esac
    test -d "$d" && test ! -L "$d" && test "$(stat -c %u "$d")" = 0 && test "$(stat -c %a "$d")" = 700 || exit 79
    kind=missing bytes=0
    if test -L "$d/snapshot.xml"; then kind=symlink
    elif test -f "$d/snapshot.xml"; then kind=regular; bytes=$(wc -c <"$d/snapshot.xml" | tr -d '[:space:]'); fi
    printf 'ui-capture stage=%s exit=%s helper_exit=%s xml_type=%s xml_bytes=%s\n' "$stage" "$status" "$hstatus" "$kind" "$bytes" >&2
    if test -f "$d/run.log" && test ! -L "$d/run.log"; then head -c 4096 "$d/run.log" | sed "s@$d@[private-ui-dir]@g" >&2; fi
    for diag in run.log native.log; do
        if test -f "$d/$diag" && test ! -L "$d/$diag"; then
            printf 'ui-capture diagnostic=%s bytes=%s sha256=%s\n' "$diag" "$(wc -c <"$d/$diag" | tr -d "[:space:]")" "$(sha256sum "$d/$diag" | cut -d " " -f 1)" >&2
            if test "$diag" = native.log; then
                printf 'ui-capture native-window pid=%s start=%s end=%s reader_exit=%s\n' "$pid" "$since" "$until" "$nstatus" >&2
                head -c 4096 "$d/$diag" | sed "s@$d@[private-ui-dir]@g; s/^/ui-native /" >&2; fi
        fi
    done
    cache || { printf 'ui-capture cache-boundary failed\n' >&2; status=79; }
    clean "$d" || status=79
    clean_end=$(clock) || clean_end=$clean_at
    printf 'ui-capture timing startup_ms=%s handshake_ms=%s run_ms=%s exit_ms=%s cleanup_ms=%s total_ms=%s\n' $setup $hs $run $reap "$((clean_end-clean_at))" "$((clean_end-began))" >&2
    exit "$status"
}
trap finish EXIT
trap 'exit 74' HUP INT TERM
guard || exit 70
stage=boot
boot=$(cat /proc/sys/kernel/random/boot_id) || exit 70
printf '%s\n' "$boot" | grep -Eq '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' || exit 70
stage=orphan-recovery
recover || exit 79
stage=framework
test ! -w /system/framework && test -f /system/framework/uiautomator.jar && test ! -L /system/framework/uiautomator.jar || exit 71
stage=reserve
cancelled=0
trap 'cancelled=1' HUP INT TERM
d=$(mktemp -d /data/local/tmp/voboost-ui.XXXXXXXX) || exit 71
case "$d" in /data/local/tmp/voboost-ui.????????) ;; *) exit 71;; esac
name=${d##*/}
case "$name" in *[!A-Za-z0-9.-]*) exit 71;; esac
test -d "$d" && test ! -L "$d" && test "$(stat -c %u "$d")" = 0 && test "$(stat -c %a "$d")" = 700 || exit 71
trap 'exit 74' HUP INT TERM
test "$cancelled" = 0 || exit 74
stage=prepare
(set -C; printf 'voboost-ui-owned-v1 schema=voboost-ui-windows-v1 boot=%s directory=%s\n' "$boot" "$name" >"$d/owner") || exit 71
guard && cache || exit 70
(set -C; printf '%s' '__HELPER_BASE64__' | base64 -d >"$d/helper.jar") || exit 71
test -f "$d/helper.jar" && test ! -L "$d/helper.jar" && test "$(stat -c %u "$d/helper.jar")" = 0 && test "$(wc -c <"$d/helper.jar" | tr -d '[:space:]')" = __HELPER_SIZE__ || exit 71
test "$(sha256sum "$d/helper.jar" | cut -d ' ' -f 1)" = __HELPER_SHA256__ || exit 71
guard || exit 70
stage=helper
since= until= nstatus=none
pid=
setup=$(( $(clock) - began ))
launch helper
pid=$child
start=$(clock) || exit 72
# Java capture 30s + hard-halt grace 5s + 2s launch/exit allowance.
end=$((start+37000))
while alive; do
    now=$(clock) || exit 72
    test "$now" -lt "$end" || { stage=deadline; exit 74; }
    sleep 0.05
done
run_end=$(clock) || exit 72
run=$((run_end-start))
wait "$child"; hstatus=$?; child= child_start=
reap=$(( $(clock) - run_end ))
if test "$hstatus" != 0; then
    until=$(date +%s.%N) || exit 72
    printf '%s\n' "$until" | grep -Eq '^[0-9]+[.][0-9]{9}$' || exit 72
    guard || exit 70
    launch native
    native_at=$(clock) || exit 72
    nend=$((native_at+3000))
    while alive; do
        tick=$(clock) || break
        test "$tick" -lt "$nend" || { stop; break; }
        sleep 0.05
    done
    if test -n "$child"; then wait "$child"; nstatus=$?; child= child_start=; fi
    exit 72
fi
stage=post-guard
guard || exit 70
stage=cache-check
cache || exit 79
stage=xml-file
test -f "$d/snapshot.xml" && test ! -L "$d/snapshot.xml" && test "$(stat -c %u "$d/snapshot.xml")" = 0 || exit 73
size=$(wc -c <"$d/snapshot.xml" | tr -d '[:space:]')
test "$size" -gt 0 && test "$size" -le 6291456 || exit 73
stage=read
cat "$d/snapshot.xml"
exit $?
