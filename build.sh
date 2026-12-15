#!/usr/bin/env bash
# Builds the plugin and copies the wasm into publish/.
#   ./build.sh               -> publish/hub-core-v<version>.wasm
set -euo pipefail
cd "$(dirname "$0")"

version=$(sed -nE 's/^version[[:space:]]*=[[:space:]]*"(.+)"/\1/p' Cargo.toml | head -n1)

rustup target add wasm32-wasip2 >/dev/null 2>&1 || true
cargo build --release

mkdir -p publish
out="publish/hub-core-v${version}.wasm"
cp target/wasm32-wasip2/release/hub_core.wasm "$out"
echo "built $out ($(du -k "$out" | cut -f1) KB)"