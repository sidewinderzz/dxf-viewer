#!/usr/bin/env bash
# Puts everything the app's page needs in one folder: stage.sh <folder>
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
core="$here/../crates/dxfview-core/assets"
[ -f "$here/assets/engine.wasm" ] || { echo "Run android/build-wasm.sh first" >&2; exit 1; }
mkdir -p "$1"
cp "$here"/assets/* "$core/themes.json" "$core/fonts/Inter-Regular.ttf" "$core/fonts/Inter-SemiBold.ttf" "$1"
