#!/usr/bin/env bash
set -euo pipefail

[ "$#" = 3 ] || { echo "Usage: $0 <apk> <role-signed-voboost-uninstall> <apksigner>" >&2; exit 2; }
APK="$1"
UNINSTALLER="$2"
APKSIGNER_BIN="$3"

apk_certificate_output="$("$APKSIGNER_BIN" verify --print-certs "$APK")" || {
    echo "APK signature verification failed: $APK" >&2
    exit 2
}
certificate_lines="$(printf '%s\n' "$apk_certificate_output" | sed -n 's/^Signer #[0-9][0-9]* certificate SHA-256 digest: //p')"
[ "$(printf '%s\n' "$certificate_lines" | sed '/^$/d' | wc -l | tr -d ' ')" = 1 ] || {
    echo "APK must have exactly one current signer certificate" >&2
    exit 2
}
apk_certificate_sha256="$(printf '%s\n' "$apk_certificate_output" | sed -n 's/^Signer #1 certificate SHA-256 digest: //p' | tr 'A-F' 'a-f')"
printf '%s' "$apk_certificate_sha256" | grep -Eq '^[0-9a-f]{64}$' || {
    echo "APK signer certificate SHA-256 is unavailable, ambiguous or non-canonical" >&2
    exit 2
}

markers="$(LC_ALL=C grep -aoE 'VOBOOST-ANDROID-CERT-SHA256:[0-9a-f]{64}' "$UNINSTALLER" || true)"
count="$(printf '%s\n' "$markers" | sed '/^$/d' | wc -l | tr -d ' ')"
[ "$count" = 1 ] || {
    echo "voboost-uninstall must contain exactly one Android certificate authority marker" >&2
    exit 2
}
uninstaller_certificate_sha256="${markers#VOBOOST-ANDROID-CERT-SHA256:}"
[ "$uninstaller_certificate_sha256" = "$apk_certificate_sha256" ] || {
    echo "APK signer certificate does not match signed voboost-uninstall authority" >&2
    exit 2
}
