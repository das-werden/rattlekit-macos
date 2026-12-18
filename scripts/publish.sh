#!/usr/bin/env bash
# Builds the VS Code extension for linux-x64 and publishes it to the VS Code Marketplace and to
# Open VSX. The tokens come from NordPass at run time through `np run`, which puts them in the
# environment of the publishing command only (VSCE_PAT, OVSX_PAT): they are never in argv, never
# printed and never stored in this shell.
#
#   scripts/publish.sh                 build, check, publish to both stores
#   scripts/publish.sh --package-only  build and check the .vsix; touch no store and no vault
#   scripts/publish.sh --only vsce     publish to one store (vsce or ovsx)
#
# NordPass items (override with env): "VS Code Marketplace PAT (rattlekit)" and
# "Open VSX token (rattlekit)", field `password` (NP_FIELD).
set -euo pipefail

VSCE_ITEM=${VSCE_ITEM:-"VS Code Marketplace PAT (rattlekit)"}
OVSX_ITEM=${OVSX_ITEM:-"Open VSX token (rattlekit)"}
NP_FIELD=${NP_FIELD:-password}
NP=${NP:-np}

package_only=false
only=""
while [ $# -gt 0 ]; do
  case "$1" in
    --package-only) package_only=true ;;
    --only) only="$2"; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

root=$(cd "$(dirname "$0")/.." && pwd)
ext="$root/editors/vscode"

echo "==> building rattle-ls (static, x86_64-unknown-linux-musl)"
(cd "$root" && cargo build --release --target x86_64-unknown-linux-musl -p rattle-ls)
mkdir -p "$ext/server"
cp "$root/target/x86_64-unknown-linux-musl/release/rattle-ls" "$ext/server/rattle-ls"

echo "==> packaging"
(cd "$ext" && npm ci --no-audit --no-fund && npm test && rm -f ./*.vsix && npx vsce package --target linux-x64)
vsix=$(ls "$ext"/*.vsix)
node "$root/scripts/check-vsix.mjs" "$vsix"

if $package_only; then
  echo "==> package only: $vsix"
  exit 0
fi

command -v "$NP" >/dev/null || { echo "error: the NordPass CLI ($NP) is not installed" >&2; exit 1; }
if ! "$NP" whoami >/dev/null 2>&1; then
  echo "error: NordPass is signed out or locked. Run: $NP login && $NP unlock" >&2
  exit 1
fi
# Check that an item exists without printing it.
need_item() {
  if ! "$NP" item get "$1" --field "$NP_FIELD" >/dev/null 2>&1; then
    echo "error: NordPass item \"$1\" (field $NP_FIELD) was not found, or the vault is locked" >&2
    exit 1
  fi
}

if [ -z "$only" ] || [ "$only" = vsce ]; then
  need_item "$VSCE_ITEM"
  echo "==> publishing to the VS Code Marketplace"
  (cd "$ext" && "$NP" run --env "VSCE_PAT=$VSCE_ITEM/$NP_FIELD" -- npx vsce publish --packagePath "$vsix")
fi
if [ -z "$only" ] || [ "$only" = ovsx ]; then
  need_item "$OVSX_ITEM"
  echo "==> publishing to Open VSX"
  (cd "$ext" && "$NP" run --env "OVSX_PAT=$OVSX_ITEM/$NP_FIELD" -- npx ovsx publish "$vsix")
fi
echo "==> done"
