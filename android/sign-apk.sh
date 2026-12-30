#!/usr/bin/env bash
# Signs the unsigned build: sign-apk.sh in.apk out.apk
#   KEYSTORE, KEYSTORE_PASS   the DXF Viewer PKCS12 key (kept OUTSIDE the repo) and its password
#   APKSIG_JAR                Google's apksig.jar (com.android.tools.build:apksig, Maven)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
: "${KEYSTORE:?}" "${KEYSTORE_PASS:?}" "${APKSIG_JAR:?}"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
javac -nowarn -cp "$APKSIG_JAR" -d "$work" "$here/tools/SignApk.java"
java --add-exports java.base/sun.security.x509=ALL-UNNAMED --add-exports java.base/sun.security.pkcs=ALL-UNNAMED \
  --add-exports java.base/sun.security.util=ALL-UNNAMED -cp "$APKSIG_JAR:$work" SignApk "$KEYSTORE" dxf-viewer "$1" "$2"
