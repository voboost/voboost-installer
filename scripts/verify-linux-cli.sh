#!/bin/sh

set -eu

test "$(uname -s)" = Linux || {
    echo 'Linux CLI verification requires a Linux host' >&2
    exit 2
}
test "$(uname -m)" = x86_64 || {
    echo 'Linux CLI verification requires an x86_64 host' >&2
    exit 2
}
test "$#" -eq 1 || {
    echo 'usage: verify-linux-cli.sh </absolute/voboost-installer>' >&2
    exit 2
}
executable=$1
case "$executable" in
    /*) ;;
    *) echo 'Linux CLI path must be absolute' >&2; exit 2 ;;
esac
test -f "$executable" && test ! -L "$executable" && test -x "$executable" || {
    echo 'Linux CLI must be one executable non-symlink regular file' >&2
    exit 2
}

file -b "$executable" | grep -Eq 'ELF 64-bit LSB.*x86-64'
readelf -hW "$executable" | grep -Eq 'Type:[[:space:]]+DYN '
readelf -hW "$executable" | grep -Eq 'Machine:[[:space:]]+Advanced Micro Devices X86-64'
readelf -lW "$executable" | grep -Eq 'GNU_RELRO'
stack=$(readelf -lW "$executable" | awk '$1 == "GNU_STACK" { print $0 }')
test -n "$stack"
printf '%s\n' "$stack" | grep -Eqv 'RWE'

dynamic=$(readelf -dW "$executable")
printf '%s\n' "$dynamic" | grep -Eiq 'webkit|javascriptcore|gtk|gdk|ayatana|appindicator' && {
    echo 'Linux CLI links a forbidden GUI runtime' >&2
    exit 2
}
linked=$(ldd "$executable")
printf '%s\n' "$linked" | grep -F 'not found' >/dev/null && {
    echo 'Linux CLI has a missing dynamic dependency' >&2
    exit 2
}
printf '%s\n' "$linked" | grep -Eiq 'webkit|javascriptcore|gtk|gdk|ayatana|appindicator' && {
    echo 'Linux CLI loads a forbidden GUI runtime' >&2
    exit 2
}

env -i PATH=/usr/bin:/bin "$executable" --help >/dev/null
command -v strace >/dev/null 2>&1 || {
    echo 'strace is required for the network-denied CLI gate' >&2
    exit 2
}
trace=$(mktemp "${TMPDIR:-/tmp}/voboost-linux-cli-network.XXXXXX")
cleanup() {
    rm -f "$trace"
}
trap cleanup EXIT HUP INT TERM
strace -f -qq -e trace=network -o "$trace" env -i PATH=/usr/bin:/bin "$executable" --help >/dev/null
test ! -s "$trace" || {
    echo 'Linux CLI help attempted a network syscall' >&2
    exit 2
}

printf '%s\n' 'Linux x86_64 dependency-minimal CLI verified'
