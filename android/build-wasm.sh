#!/usr/bin/env bash
# Compiles the drawing reader (crates/dxfview-mobile) to android/assets/engine.wasm.
# Needs Rust with the target: rustup target add wasm32-wasip1
set -euo pipefail
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
# DWG files with deeply nested blocks need more stack than the 1 MB default. The remap keeps
# build folders out of the file.
export RUSTFLAGS="-C link-arg=-zstack-size=8388608 --remap-path-prefix=$HOME=/build --remap-path-prefix=$repo=/src"
cargo build --locked -p dxfview-mobile --lib --profile mobile --target wasm32-wasip1
cp "${CARGO_TARGET_DIR:-target}/wasm32-wasip1/mobile/dxfview_mobile.wasm" android/assets/engine.wasm
ls -l android/assets/engine.wasm
