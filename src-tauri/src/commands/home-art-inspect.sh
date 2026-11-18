; printf '\nhome-resolution-diagnostics:\nretention=stdout-first-8192-bytes-with-line-labels; stderr-last-4096-bytes-including-exit; package-first-32768; history-latest-128-selected-rows\n'
# Resolution can update PMS preferred-activity bookkeeping; capture preferences first.
home_preferences() {
    printf '\nhome-preferences-%s:\n' "$1"
    p=/data/system/users/0/package-restrictions.xml
    if test -f "$p" && test ! -L "$p"; then
        home_command "home-preferences-$1-read" awk 'BEGIN { RS="<" } /^(preferred-activities|persistent-preferred-activities)([[:space:]>]|\/>)/ { selected=1 } selected { printf "<%s", $0 } /^\/(preferred-activities|persistent-preferred-activities)>|^(preferred-activities|persistent-preferred-activities)[[:space:]]*\/>/ { selected=0 }' "$p"
    else
        printf 'unavailable: missing or nonregular/nonsymlink package restrictions\n'
    fi
    printf '\n'
}
# Read only a launched child's fixed proc fields. Missing/short-lived processes stay unknown.
home_starttime() {
    set -- ${1##*) }
    if test "$#" -lt 20; then printf 'unavailable'; return; fi
    shift 19
    case "$1" in ''|*[!0-9]*) printf 'unavailable';; *) printf '%s' "$1";; esac
}
home_child() {
    home_child_pid=$1
    case "$home_child_pid" in ''|*[!0-9]*) return;; esac
    home_child_stat= home_child_context= home_child_comm=
    IFS= read -r home_child_stat 2>/dev/null < "/proc/$home_child_pid/stat" || :
    IFS= read -r home_child_context 2>/dev/null < "/proc/$home_child_pid/attr/current" || :
    IFS= read -r home_child_comm 2>/dev/null < "/proc/$home_child_pid/comm" || :
    case "$home_child_context" in ''|*[!A-Za-z0-9_:,.-]*) home_child_context=unavailable;; esac
    if test "${#home_child_context}" -gt 256; then home_child_context=unavailable; fi
    home_child_exec=unproven
    if test "$home_child_comm" = cmd; then home_child_exec=cmd-comm-observed; fi
    printf '%s child pid=%s starttime=%s context=%s exec_phase=%s identity=sample-before-wait-not-atomic\n' "$label" "$home_child_pid" "$(home_starttime "$home_child_stat")" "$home_child_context" "$home_child_exec"
}
# Preserve command status and distinguish both streams without writing guest files.
home_command() {
    label=$1; shift
    printf '\n%s timestamp=' "$label"; date -u '+%Y-%m-%dT%H:%M:%SZ'
    {
        {
            errors=$(
                if test "$1" = cmd; then
                    # Keep the command's inherited stdin, both streams and exit status.
                    { "$@" <&5 5<&- 2>&1 1>&3 & home_cmd_pid=$!; home_child "$home_cmd_pid" >&4; wait "$home_cmd_pid"; } 5<&0
                else
                    "$@" 2>&1 1>&3
                fi
                status=$?
                printf '\n%s exit=%s\n.' "$label" "$status"
            )
            errors=${errors%.}
            printf '%s stderr:\n' "$label" >&4
            printf '%s' "$errors" | tail -c 4096 >&4
        } 3>&1 | head -c 8192 | sed 's/^/stdout: /' | head -c 16384
    } 4>&1
}
home_preferences before
printf '\nlauncher-package:\n'
dumpsys -t 2 package com.qinggan.app.launcher 2>&1 | head -c 32768
printf '\nhome-process:\n'
dumpsys -t 2 activity processes 2>&1 | grep -E 'mHomeProcess|com[.]qinggan[.]app[.]launcher|Permission Denial|Exception|Error' | head -80 | head -c 8192
printf '\nhome-activity-manager-history:\n'
logcat -b main -b system -d -t 2048 'ActivityManager:V' '*:S' 2>&1 | grep -E 'Clearing package preferred activities from com[.]qinggan[.]app[.]launcher|((com[.]qinggan[.]app[.]launcher).*(died|Died|death|Death|crash|Crash|start|Start|Killing))|((Start proc|Process|Killing).*(com[.]qinggan[.]app[.]launcher))|Permission denied|Exception|Error' | tail -128 | head -c 16384
home_command home-candidates cmd package query-activities --brief --user 0 -a android.intent.action.MAIN -c android.intent.category.HOME
home_command home-default-candidates cmd package query-activities --brief --user 0 -a android.intent.action.MAIN -c android.intent.category.HOME -c android.intent.category.DEFAULT
home_command home-verify-resolve cmd package resolve-activity --brief --user 0 -a android.intent.action.MAIN -c android.intent.category.HOME
home_preferences after
printf '\nart-library-identities:\n'
for p in /system/lib64/libart.so /system/lib/libart.so /data/voboost/liblsplant-arm64-v8a.so /data/voboost/liblsplant-armeabi-v7a.so; do
    printf 'path=%s\n' "$p"
    if test -f "$p" && test ! -L "$p"; then
        home_command art-sha256 sha256sum "$p"
    else
        printf 'unavailable: missing or nonregular/nonsymlink library\n'
    fi
    printf '\n'
done
