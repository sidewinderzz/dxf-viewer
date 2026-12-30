#!/usr/bin/env bash
# Builds the Android app with the plain Android SDK tools (no Gradle). Run build-wasm.sh first.
#   ANDROID_HOME   Android SDK folder (GitHub's Ubuntu runners have one preinstalled)
#   OUT            where the unsigned APK goes (default android/build/dxf-viewer-unsigned.apk)
# The signing key is NOT in the repository. Sign with android/sign-apk.sh, always with the same
# key, or phones refuse to update the app.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}"
OUT="${OUT:-$here/build/dxf-viewer-unsigned.apk}"
bt="$ANDROID_HOME/build-tools/$(ls "$ANDROID_HOME/build-tools" | sort -V | tail -1)"
platform="$(ls -d "$ANDROID_HOME"/platforms/android-* | sort -V | tail -1)"
echo "build-tools: $bt"; echo "platform: $platform"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
mkdir -p "$work/classes" "$work/dex" "$(dirname "$OUT")"
"$here/stage.sh" "$work/assets"
"$bt/aapt2" compile --dir "$here/res" -o "$work/res.zip"
"$bt/aapt2" link -o "$work/app.apk" -I "$platform/android.jar" --manifest "$here/AndroidManifest.xml" \
  -A "$work/assets" --java "$work/gen" --auto-add-overlay "$work/res.zip"
javac --release 11 -nowarn -encoding UTF-8 -classpath "$platform/android.jar" -d "$work/classes" \
  $(find "$here/src" "$work/gen" -name '*.java')
"$bt/d8" --release --min-api 26 --lib "$platform/android.jar" --output "$work/dex" $(find "$work/classes" -name '*.class')
(cd "$work/dex" && zip -q -X "$work/app.apk" classes.dex)
"$bt/zipalign" -f -p 4 "$work/app.apk" "$OUT"
ls -l "$OUT"
