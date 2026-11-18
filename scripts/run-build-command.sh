#!/bin/sh

set -eu

test "$#" -ge 1 || {
    printf '%s\n' 'voboost build command is missing' >&2
    exit 127
}

command_name=$1
shift
command -v "$command_name" >/dev/null 2>&1 || {
    printf '%s\n' "voboost build command not found: $command_name" >&2
    exit 127
}
exec "$command_name" "$@"
