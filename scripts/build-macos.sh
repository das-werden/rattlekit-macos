#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Build and validate a local VSIX on Apple Silicon.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$root"
if [[ "$(uname -s)" != Darwin || "$(uname -m)" != arm64 ]]; then
  echo "Run this script in a native Apple Silicon shell." >&2
  exit 1
fi
for tool in rustc cargo node npm unzip; do
  command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done

export MACOSX_DEPLOYMENT_TARGET=11.0
export CARGO_TARGET_DIR="$root/target"
# Keep local paths out of Rust panic messages, including paths with spaces.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home"$'\x1f'"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"$'\x1f'"--remap-path-prefix=$root=/rattlekit"
cargo build --locked --release -p rattle-ls --target aarch64-apple-darwin -j "${CARGO_BUILD_JOBS:-2}"

mkdir -p "$root/dist" "$root/editors/vscode/server"
cd "$root/editors/vscode"
install -m 755 "$CARGO_TARGET_DIR/aarch64-apple-darwin/release/rattle-ls" server/rattle-ls
npm ci --ignore-scripts --no-audit --no-fund
npm test
vsix="$root/dist/rattlekit-macos-arm64.vsix"
./node_modules/.bin/vsce package --no-dependencies --target darwin-arm64 --out "$vsix"
node "$root/scripts/check-vsix.mjs" "$vsix"
