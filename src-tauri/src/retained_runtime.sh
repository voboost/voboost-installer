# Fixed status.json publication reader. Call in the current shell: fd 3 belongs
# to this shell, while command substitutions retain its $$ on Android.
# Validate the pathname on both sides of open; later atomic replacement may
# unlink the retained inode without changing its trusted bytes.
runtime_open() {
 runtime_check=8
 test -d "$root" && test ! -L "$root" && test "$(stat -c '%u:%g:%a' -- "$root")" = '0:0:755' || return 1
 runtime_check=3
 test -f "$file" && test ! -L "$file" && test "$(stat -c '%u:%g:%a:%h' -- "$file")" = '0:0:644:1' || return 1
 runtime_check=4
 path_metadata=$(stat -c '%d:%i:%s:%u:%g:%a:%h' -- "$file") || return 1
 case "$path_metadata" in *:0:0:644:1) ;; *) runtime_check=5; return 1;; esac
 runtime_check=6
 exec 3<"$file" || return 1
 runtime_check=8
 test -d "$root" && test ! -L "$root" && test "$(stat -c '%u:%g:%a' -- "$root")" = '0:0:755' || return 1
 runtime_check=8
 test -f "$file" && test ! -L "$file" && test "$(stat -c '%u:%g:%a:%h' -- "$file")" = '0:0:644:1' || return 1
 post_metadata=$(stat -c '%d:%i:%s:%u:%g:%a:%h' -- "$file") || return 1
 case "$post_metadata" in *:0:0:644:1) ;; *) return 1;; esac
 runtime_check=7
 test -f /proc/$$/fd/3 || return 1
 metadata=$(stat -L -c '%d:%i:%s:%u:%g:%a' -- /proc/$$/fd/3) || return 1
 runtime_check=8
 test "$metadata" = "${path_metadata%:*}" || test "$metadata" = "${post_metadata%:*}" || return 1
 links=$(stat -L -c %h -- /proc/$$/fd/3) || return 1
 case "$links" in 0|1) ;; *) return 1;; esac
 runtime_check=9
 size=$(stat -L -c %s -- /proc/$$/fd/3) || return 1
 case "$size" in ''|*[!0-9]*) return 1;; esac
 runtime_check=10
 test "$size" -gt 0 && test "$size" -le "$1" || return 1
}
runtime_confirm() {
 runtime_check=14
 test "$(stat -L -c '%d:%i:%s:%u:%g:%a' -- /proc/$$/fd/3)" = "$metadata" || return 1
 links=$(stat -L -c %h -- /proc/$$/fd/3) || return 1
 case "$links" in 0|1) ;; *) return 1;; esac
}
