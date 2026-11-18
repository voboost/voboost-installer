# One fixed read per shell so a broken connection loses only that attempt.
export LC_ALL=C
boot=$(cat /proc/sys/kernel/random/boot_id) || exit 1
uid=$(id -u) || exit 1
printf 'BOOT %s UID %s\n' "$boot" "$uid"

finish() { printf '\nEND %s\n' "$1"; exit 0; }

# Use a closed set of filesystem errors. The actual path is already known to
# the host; arbitrary stderr and file content must never become an error.
stat_error() {
  case "$1" in
    *'Permission denied'*|*'Operation not permitted'*) printf 'permission-denied';;
    *'No such file or directory'*) printf 'absent';;
    *) printf 'metadata-unavailable';;
  esac
}

check_directory() (
  entry=$1
  mode=$2
  test ! -L "$entry" || { printf untrusted-metadata; exit 1; }
  meta=$(stat -c '%F|%u:%g:%a' "$entry" 2>&1) ||
    { stat_error "$meta"; exit 1; }
  test "$meta" = "directory|0:0:$mode" || { printf untrusted-metadata; exit 1; }
  test -r "$entry" && test -x "$entry" || { printf permission-denied; exit 1; }
)
directory() {
  failure=$(check_directory "$@") || finish "$failure"
}

file_error() { printf 'ERROR %s %s\n' "$label" "$1"; }

read_file() (
  file=$1; mode=$2; limit=$3; label=$4
  # Opening the descriptor after the pathname check and verifying its inode
  # avoids accepting a different file across atomic publication or rotation.
  meta=$(stat -c '%F|%u:%g:%a:%h|%d:%i|%s' "$file" 2>&1) ||
    { file_error "$(stat_error "$meta")"; exit 0; }
  case "$meta" in
    "regular file|0:0:$mode:1|"*|"regular empty file|0:0:$mode:1|"*) ;;
    *) file_error untrusted-metadata; exit 0;;
  esac
  size=${meta##*'|'}
  case "$size" in ''|*[!0-9]*) file_error metadata-unavailable; exit 0;; esac
  test "$size" -le "$limit" || { file_error size-limit; exit 0; }
  test -r "$file" || { file_error permission-denied; exit 0; }
  if ! { exec 4<"$file"; } 2>/dev/null; then
    meta=$(stat -c '%F' "$file" 2>&1) || { file_error "$(stat_error "$meta")"; exit 0; }
    file_error permission-denied
    exit 0
  fi
  # Pass the held file as stdin because Android utilities may not inherit fd 4.
  target=$(readlink /proc/self/fd/0 <&4 2>&1) ||
    { file_error "$(stat_error "$target")"; exit 0; }
  test "$target" = "$file" || { file_error changed-during-read; exit 0; }
  descriptor=$(stat -L -c '%F|%u:%g:%a:%h|%d:%i|%s' /proc/self/fd/0 <&4 2>&1) ||
    { file_error "$(stat_error "$descriptor")"; exit 0; }
  # Growth on the same append-only inode is safe up to the captured size.
  # Truncation is caught by the host's exact framing and terminal checks.
  test "${descriptor%'|'*}" = "${meta%'|'*}" || { file_error changed-during-read; exit 0; }
  printf 'FILE %s %s\n' "$label" "$size"
  if timeout 20 head -c "$size" <&4; then
    printf '\nFILE-END\n'
  fi
)

command_source() {
  limit=$1; deadline=$2; shift 2
  # An end marker only survives if the command completed within the output
  # ceiling. The host rejects an incomplete response and can retry the read.
  { timeout "$deadline" "$@" 2>&1; printf '\nEND exit-%s\n' "$?"; } |
    head -c "$((limit + 24))"
  exit 0
}

# The producer publishes private, root-owned session and batch directories.
is_archive_id() {
  case "$1" in *[!0-9a-f]*) return 1;; esac
  test "${#1}" -eq 32
}

read_marker() (
  file=$1; expected=$2
  meta=$(stat -c '%F|%u:%g:%a:%h|%d:%i|%s' "$file" 2>&1) ||
    { stat_error "$meta"; exit 1; }
  case "$meta" in
    "regular file|0:0:600:1|"*"|${#expected}") ;;
    *) printf untrusted-metadata; exit 1;;
  esac
  if ! { exec 4<"$file"; } 2>/dev/null; then
    printf permission-denied; exit 1
  fi
  target=$(readlink /proc/self/fd/0 <&4 2>&1) || { stat_error "$target"; exit 1; }
  test "$target" = "$file" || { printf changed-during-read; exit 1; }
  descriptor=$(stat -L -c '%F|%u:%g:%a:%h|%d:%i|%s' /proc/self/fd/0 <&4 2>&1) ||
    { stat_error "$descriptor"; exit 1; }
  test "$descriptor" = "$meta" || { printf changed-during-read; exit 1; }
  # The marker authorizes the batch. Its contents are never exported.
  data=$(head -c "$((${#expected} + 1))" <&4 2>/dev/null) ||
    { printf permission-denied; exit 1; }
  test "$data" = "$expected" || { printf batch-commit-invalid; exit 1; }
)

read_sessions() {
  tier=$1
  sessions=0
  for session in /data/voboost/logs/*; do
    id=${session##*/}
    is_archive_id "$id" || continue
    sessions=$((sessions + 1))
    test "$sessions" -le 1024 || finish retention-limit
    if ! failure=$(check_directory "$session" 700); then
      label=$id; file_error "$failure"; continue
    fi
    files=0
    for file in "$session"/"$tier"-*.jsonl; do
      name=${file##*/}; seq=${name#"$tier"-}; seq=${seq%.jsonl}
      case "$seq" in ''|*[!0-9]*) continue;; esac
      test "${#seq}" -eq 20 || continue
      files=$((files + 1))
      test "$files" -le 3072 || finish retention-limit
      found=yes
      read_file "$file" 600 8388608 "$id/$name"
    done
  done
}

read_batches() {
  directory "$1" 700
  root=$1; tier=$2; count=0
  for batch in "$root"/*; do
    test "$batch" != "$root/*" || break
    id=${batch##*/}
    is_archive_id "$id" || finish batch-commit-invalid
    count=$((count + 1))
    test "$count" -le 4096 || finish retention-limit
    if ! failure=$(check_directory "$batch" 700); then
      label=$id; file_error "$failure"; continue
    fi
    if ! failure=$(read_marker "$batch/committed" "$id"); then
      if test "$failure" != absent; then label=$id/committed; file_error "$failure"; fi
      continue
    fi
    if failure=$(read_marker "$batch/retired-$tier" retired); then continue; fi
    if test "$failure" != absent; then label=$id/retired-$tier; file_error "$failure"; continue; fi
    found=yes
    limit=8388608
    case "$diagnostic_source" in qnx-batches-*) limit=65536;; esac
    read_file "$batch/$tier.jsonl" 600 "$limit" "$id/$tier.jsonl"
  done
}

case "$diagnostic_source" in
  identity) finish ok;;
  logcat) command_source 33554432 30 logcat -b all -d;;
  kernel) command_source 4194304 10 dmesg;;
  oem-profile)
    { (diagnostic_oem_profile); printf '\nEND exit-%s\n' "$?"; } | head -c 4120
    exit 0;;
  android-state)
    command_source 262144 10 sh -c '
      printf "SELinux\n"; getenforce || exit 1
      printf "Uptime\n"; cat /proc/uptime || exit 1
      for prop in init.svc.voboost-install init.svc.voboost-daemon init.svc.voboost-inject sys.boot_completed; do
        printf "%s=" "$prop"; getprop "$prop" || exit 1
      done
      printf "Processes\n"; ps -AZ || exit 1
      printf "Mounts\n"; cat /proc/mounts || exit 1
    ';;
esac

# The live writer is optional provenance for retained records. It comes
# from the daemon process's open Android segment, without invoking it.
live_writer() {
  found=
  for pid in $(pidof voboost-daemon 2>/dev/null | head -c 256); do
    case "$pid" in ''|*[!0-9]*) continue;; esac
    process=/proc/$pid
    exe=$(readlink "$process/exe" 2>&1) || {
      failure=$(stat_error "$exe")
      test "$failure" = absent && continue
      finish "$failure"
    }
    test "$exe" = /data/voboost/voboost-daemon || continue
    pstat=$(cat "$process/stat" 2>&1) || finish "$(stat_error "$pstat")"
    pstat=${pstat##*') '}
    set -- $pstat
    start=${20-}
    case "$start" in ''|*[!0-9]*) finish metadata-unavailable;; esac
    test -r "$process/fd" && test -x "$process/fd" || finish permission-denied
    count=0
    for fd in "$process"/fd/*; do
      count=$((count + 1))
      test "$count" -le 256 || finish retention-limit
      target=$(readlink "$fd" 2>/dev/null) || continue
      case "$target" in
        /data/voboost/logs/*/debug-*.jsonl)
          target=${target#/data/voboost/logs/}
          writer=${target%%/*}
          is_archive_id "$writer" || continue
          next="$pid $start $writer"
          test -z "$found" || test "$next" = "$found" || finish changed-during-read
          found=$next;;
      esac
    done
  done
  test -n "$found" || finish absent
  printf '%s' "$found"
  finish ok
}

read_private() (
  test "$uid" = 0 || finish rooted-shell-required
  directory /data/voboost 755
  case "$diagnostic_source" in
    active-writer) live_writer;;
    operation) read_file /data/voboost/operation.json 600 262144 operation.json;;
    status) read_file /data/voboost/status.json 644 1048576 status.json;;
    install-progress|system-error|qnx-delivery|segments-debug|segments-info|segments-error|app-batches-*|qnx-batches-*)
      directory /data/voboost/logs 700
      case "$diagnostic_source" in
        install-progress) read_file /data/voboost/logs/install-progress.jsonl 600 262144 install-progress.jsonl;;
        system-error) read_file /data/voboost/logs/product-system-error.json 600 262144 product-system-error.json;;
        qnx-delivery) read_file /data/voboost/logs/qnx-delivery.json 600 4096 qnx-delivery.json;;
        app-batches-*|qnx-batches-*)
          found=no
          root=/data/voboost/logs/qnx-batches
          case "$diagnostic_source" in app-batches-*) root=/data/voboost/logs/batches;; esac
          read_batches "$root" "${diagnostic_source##*-}"
          test "$found" = yes || finish absent;;
        segments-*)
          found=no
          read_sessions "${diagnostic_source#segments-}"
          dir=/data/voboost/logs
          case "$diagnostic_source" in
            segments-info) dir=$dir/info;;
            segments-error) dir=$dir/error;;
          esac
          if test "$diagnostic_source" != segments-debug && ! failure=$(check_directory "$dir" 700); then
            test "$failure" = absent || finish "$failure"
            test "$found" = yes || finish absent
            finish ok
          fi
          count=0
          for file in "$dir"/segment-*.jsonl; do
            name=${file##*/}
            case "$name" in
              segment-active.jsonl) ;;
              *)
                core=${name#segment-}; core=${core%.jsonl}
                stamp=${core%%-*}
                case "$stamp" in ''|*[!0-9]*) continue;; esac
                test "${#stamp}" -eq 20 || continue
                if test "$stamp" != "$core"; then
                  seq=${core#*-}
                  case "$seq" in ''|*[!0-9]*) continue;; esac
                  test "${#seq}" -eq 20 || continue
                fi;;
            esac
            count=$((count + 1))
            test "$count" -le 16 || finish retention-limit
            read_file "$file" 600 8388608 "$name"
          done
          test "$count" -ne 0 || test "$found" = yes || finish absent;;
      esac;;
    *) finish unsupported-source;;
  esac
  finish ok
)

case "$diagnostic_source" in
  segments-*|app-batches-*|qnx-batches-*) read_private | head -c 136314752;;
  *) read_private;;
esac
