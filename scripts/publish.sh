#!/usr/bin/env bash
# Builds the VS Code extension for linux-x64 and publishes it to the VS Code Marketplace and to
# Open VSX. The tokens come from NordPass at run time through `np run`, which puts each one in the
# environment of one publishing command only (VSCE_PAT, OVSX_PAT): never in argv, never printed,
# never in this shell.
#
#   scripts/publish.sh                      build from a clean tree, check, publish to both stores
#   scripts/publish.sh --package-only       build and check the .vsix; touch no store and no vault
#   scripts/publish.sh --only vsce|ovsx     publish to one store
#   scripts/publish.sh --vsix PATH          publish this exact file (no build), as on a retry
#   scripts/publish.sh --require-tag        also require a tag v<version> on HEAD
#
# NordPass items (override with env): "VS Code Marketplace PAT (rattlekit)" and
# "Open VSX token (rattlekit)", field `password` (NP_FIELD).
#
# Never run `vsce publish --help` (or any vsce command) with VSCE_PAT set in your shell: it prints
# the token. Never add --debug to ovsx, which logs its request headers.
set -euo pipefail

VSCE_ITEM=${VSCE_ITEM:-"VS Code Marketplace PAT (rattlekit)"}
OVSX_ITEM=${OVSX_ITEM:-"Open VSX token (rattlekit)"}
NP_FIELD=${NP_FIELD:-password}
NP=${NP:-$HOME/.local/bin/np}

die() { echo "error: $*" >&2; exit 1; }

package_only=false
only=""
vsix=""
require_tag=false
while [ $# -gt 0 ]; do
  case "$1" in
    --package-only) package_only=true ;;
    --only)
      [ $# -ge 2 ] || die "--only needs a value: vsce or ovsx"
      case "$2" in vsce | ovsx) only="$2" ;; *) die "--only must be vsce or ovsx, not '$2'" ;; esac
      shift
      ;;
    --vsix)
      [ $# -ge 2 ] || die "--vsix needs a path"
      vsix=$(realpath -e -- "$2") || die "no such file: $2"
      shift
      ;;
    --require-tag) require_tag=true ;;
    *) die "unknown argument: $1" ;;
  esac
  shift
done

root=$(cd "$(dirname "$0")/.." && pwd)
ext="$root/editors/vscode"
version=$(node -p 'require(process.argv[1]).version' "$ext/package.json")

if $require_tag; then
  git -C "$root" tag --points-at HEAD | grep -qx "v$version" || die "HEAD has no tag v$version"
fi

if [ -z "$vsix" ]; then
  # Build only from committed sources, so that what is published is what the history has.
  [ -z "$(git -C "$root" status --porcelain)" ] || die "the git tree has uncommitted changes; commit or stash them first"

  echo "==> building rattle-ls (static, x86_64-unknown-linux-musl)"
  (cd "$root" && cargo build --release --locked --target x86_64-unknown-linux-musl -p rattle-ls)
  mkdir -p "$ext/server"
  cp "$root/target/x86_64-unknown-linux-musl/release/rattle-ls" "$ext/server/rattle-ls"

  echo "==> packaging"
  # No install scripts: the build needs none (esbuild ships its binary as a package).
  (cd "$ext" && npm ci --ignore-scripts --no-audit --no-fund && npm test && rm -f ./*.vsix && ./node_modules/.bin/vsce package --target linux-x64)
  vsix=$(ls "$ext"/*.vsix)
fi
node "$root/scripts/check-vsix.mjs" "$vsix"

if $package_only; then
  echo "==> package only: $vsix"
  exit 0
fi

VSCE="$ext/node_modules/.bin/vsce"
OVSX="$ext/node_modules/.bin/ovsx"
want_vsce=false
want_ovsx=false
{ [ -z "$only" ] || [ "$only" = vsce ]; } && want_vsce=true
{ [ -z "$only" ] || [ "$only" = ovsx ]; } && want_ovsx=true
! $want_vsce || [ -x "$VSCE" ] || die "$VSCE is not executable; run npm ci --ignore-scripts in editors/vscode"
! $want_ovsx || [ -x "$OVSX" ] || die "$OVSX is not executable; run npm ci --ignore-scripts in editors/vscode"

# ---- NordPass: signed in, unlocked, and every item present with a value, before publishing anywhere.
[ -x "$NP" ] || die "the NordPass CLI is not at $NP (set NP=...)"
# `np whoami` exits 0 even when signed out, so read its state.
state=$("$NP" whoami --format json 2>&1) || die "np whoami failed: $state"
read -r authenticated session unlocked < <(node -e '
  const s = JSON.parse(process.argv[1]);
  console.log(String(!!s.authenticated), String(!!s.sessionValid), String(!!s.vaultUnlocked));
' "$state" 2>/dev/null || echo "? ? ?")
case "$authenticated $session $unlocked" in
  "true true true") ;;
  "false "*) die "NordPass is signed out. Run: $NP signin" ;;
  "true false "*) die "the NordPass session has expired. Run: $NP signin" ;;
  "true true false") die "the NordPass vault is locked. Run: $NP unlock" ;;
  *) die "could not read np whoami's state: $state" ;;
esac

# Counts the value's bytes without letting the value into this shell. np's own error is shown.
need_item() {
  local item=$1 err len
  err=$(mktemp)
  if ! len=$("$NP" item get "$item" --field "$NP_FIELD" 2>"$err" | wc -c; exit "${PIPESTATUS[0]}"); then
    echo "error: NordPass item \"$item\" (field $NP_FIELD) is missing or unreadable. np said:" >&2
    cat "$err" >&2
    rm -f "$err"
    exit 1
  fi
  rm -f "$err"
  # wc also counts the newline that np prints after the value.
  [ "$len" -gt 1 ] || die "NordPass item \"$item\" has an empty $NP_FIELD"
}
! $want_vsce || need_item "$VSCE_ITEM"
! $want_ovsx || need_item "$OVSX_ITEM"

# Runs a publishing command under `np run`. The child checks that its token is set (an empty one
# makes vsce and ovsx fall back to a stored token, or prompt for one and store it), reads nothing
# from the terminal, and writes its exit status to a file: whether `np run` passes the child's
# status through could not be checked, so this does not depend on it.
publish_with() {
  local var=$1 item=$2 status
  shift 2
  status=$(mktemp)
  "$NP" run --env "$var=$item/$NP_FIELD" -- bash -c '
    var=$1 status=$2
    shift 2
    [ -n "${!var:-}" ] || { echo "error: $var is empty inside np run" >&2; echo 1 >"$status"; exit 1; }
    "$@" </dev/null
    rc=$?
    echo "$rc" >"$status"
    exit "$rc"
  ' publish "$var" "$status" "$@" || true
  local rc
  rc=$(cat "$status" 2>/dev/null || true)
  rm -f "$status"
  [ "$rc" = 0 ] || die "publishing with $var failed (status ${rc:-unknown: the command did not run})"
}

if $want_vsce; then
  echo "==> publishing $vsix to the VS Code Marketplace"
  (cd "$ext" && publish_with VSCE_PAT "$VSCE_ITEM" "$VSCE" publish --packagePath "$vsix" --skip-duplicate)
fi
if $want_ovsx; then
  echo "==> publishing $vsix to Open VSX"
  (cd "$ext" && publish_with OVSX_PAT "$OVSX_ITEM" env -u OVSX_REGISTRY_URL "$OVSX" publish "$vsix" --skip-duplicate)
fi
echo "==> done"
