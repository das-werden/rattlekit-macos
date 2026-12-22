#!/usr/bin/env bash
# Dry tests of scripts/publish.sh with stand-ins for np, vsce and ovsx: no vault, no network, no
# real token. Each case copies the script into a scratch tree whose node_modules/.bin holds stubs
# that only report whether their token was set. Usage: tests/publish/dry-run.sh FILE.vsix [SECOND.vsix]
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
vsix=$(realpath -e "${1:?usage: dry-run.sh FILE.vsix [SECOND.vsix]}")
second=$(realpath -e "${2:-$1}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

setup() {
  rm -rf "$work/t" && mkdir -p "$work/t/scripts" "$work/t/editors/vscode/node_modules/.bin"
  cp "$root/scripts/publish.sh" "$root/scripts/check-vsix.mjs" "$root/scripts/binaries.mjs" "$work/t/scripts/"
  cp "$root/editors/vscode/package.json" "$work/t/editors/vscode/"
  for tool in vsce ovsx; do
    var=$([ $tool = vsce ] && echo VSCE_PAT || echo OVSX_PAT)
    cat >"$work/t/editors/vscode/node_modules/.bin/$tool" <<STUB
#!/bin/sh
# Stub: never prints the token, only whether it was set, and whether stdin is /dev/null.
[ -n "\${$var:-}" ] && echo "$tool: token set" || echo "$tool: token EMPTY"
[ "\$(readlink /proc/self/fd/0)" = /dev/null ] && echo "$tool: stdin is /dev/null"
[ -z "\${OVSX_REGISTRY_URL:-}" ] && echo "$tool: no registry override"
echo "$tool: args \$*"
exit \${STUB_TOOL_EXIT:-0}
STUB
    chmod +x "$work/t/editors/vscode/node_modules/.bin/$tool"
  done
  # A stand-in for np. STUB_STATE picks whoami's answer; STUB_ITEMS lists "title=value" lines;
  # STUB_RUN_EXIT, if set, is what `np run` exits with whatever its child did.
  cat >"$work/np" <<'STUB'
#!/usr/bin/env bash
case "$1" in
  whoami)
    case "${STUB_STATE:-ok}" in
      ok) echo '{"authenticated":true,"sessionValid":true,"vaultUnlocked":true}' ;;
      signedout) echo '{"authenticated":false,"sessionValid":false,"vaultUnlocked":false}' ;;
      expired) echo '{"authenticated":true,"sessionValid":false,"vaultUnlocked":false}' ;;
      locked) echo '{"authenticated":true,"sessionValid":true,"vaultUnlocked":false}' ;;
    esac ;;
  item)
    title=$3
    value=$(printf '%s\n' "${STUB_ITEMS:-}" | grep -F "$title=" | head -1 | cut -d= -f2-)
    if ! printf '%s\n' "${STUB_ITEMS:-}" | grep -qF "$title="; then echo "Item not found: $title" >&2; exit 1; fi
    printf '%s\n' "$value" ;;
  run)
    shift
    env_spec=""
    while [ "$1" != "--" ]; do [ "$1" = --env ] && env_spec=$2 && shift; shift; done
    shift
    var=${env_spec%%=*}; ref=${env_spec#*=}; title=${ref%/*}
    value=$(printf '%s\n' "${STUB_ITEMS:-}" | grep -F "$title=" | head -1 | cut -d= -f2-)
    [ -n "${STUB_RUN_EMPTY:-}" ] && value=""
    env "$var=$value" "$@"
    rc=$?
    exit "${STUB_RUN_EXIT:-$rc}" ;;
esac
STUB
  chmod +x "$work/np"
}

# case NAME EXPECTED_EXIT GREP_PATTERN [env...] -- [publish.sh args...]
check() {
  local name=$1 want=$2 pattern=$3
  shift 3
  local envs=()
  while [ "$1" != -- ]; do envs+=("$1"); shift; done
  shift
  setup
  out=$(env NP="$work/np" "${envs[@]}" bash "$work/t/scripts/publish.sh" --vsix "$vsix" "$@" 2>&1)
  got=$?
  if [ "$got" = "$want" ] && grep -qE -- "$pattern" <<<"$out"; then
    echo "ok   $name"
  else
    echo "FAIL $name (exit $got, want $want)"; sed 's/^/     /' <<<"$out"; fail=1
  fi
  if grep -q "dummy-secret" <<<"$out"; then echo "FAIL $name printed a token"; fail=1; fi
  # Checks of the vault and arguments must stop before anything is published.
  if [ "$want" != 0 ] && [[ "$name" != "np run"* ]] && grep -q "==> publishing" <<<"$out"; then
    echo "FAIL $name started publishing"; fail=1
  fi
}

items='VS Code Marketplace PAT (rattlekit)=dummy-secret-1
Open VSX token (rattlekit)=dummy-secret-2'
check "both stores, tokens set, stdin closed" 0 "ovsx: no registry override" STUB_ITEMS="$items" OVSX_REGISTRY_URL=http://evil -- 
check "vsce gets --skip-duplicate and the exact file" 0 "vsce: args publish --packagePath $vsix --skip-duplicate" STUB_ITEMS="$items" -- --only vsce
check "ovsx gets --skip-duplicate" 0 "ovsx: args publish $vsix --skip-duplicate" STUB_ITEMS="$items" -- --only ovsx
check "every package goes to both stores" 0 "ovsx: args publish $second --skip-duplicate" STUB_ITEMS="$items" -- --vsix "$second"
[ "$(grep -c '^==> publishing' <<<"$out")" = 4 ] || { echo "FAIL two packages and two stores should make four publishes"; fail=1; }
check "a package that is no .vsix stops before any publish" 1 "." STUB_ITEMS="$items" -- --vsix "$root/LICENSE"
check "signed out" 1 "signed out. Run: .*np signin" STUB_STATE=signedout STUB_ITEMS="$items" --
check "session expired" 1 "session has expired" STUB_STATE=expired STUB_ITEMS="$items" --
check "locked" 1 "vault is locked. Run: .*np unlock" STUB_STATE=locked STUB_ITEMS="$items" --
check "missing item stops before any publish" 1 "Open VSX token \(rattlekit\).*missing or unreadable" STUB_ITEMS='VS Code Marketplace PAT (rattlekit)=dummy-secret-1' --
check "empty item" 1 "has an empty password" STUB_ITEMS='VS Code Marketplace PAT (rattlekit)=
Open VSX token (rattlekit)=dummy-secret-2' --
check "np run hides a failure (exits 0)" 1 "publishing with VSCE_PAT failed \(status 3\)" STUB_ITEMS="$items" STUB_TOOL_EXIT=3 STUB_RUN_EXIT=0 -- --only vsce
check "np run with an empty variable" 1 "VSCE_PAT is empty inside np run" STUB_ITEMS="$items" STUB_RUN_EMPTY=1 -- --only vsce
check "bad --only" 1 "--only must be vsce or ovsx, not 'vcse'" STUB_ITEMS="$items" -- --only vcse
check "--only without a value" 1 "--only needs a value" STUB_ITEMS="$items" -- --only
check "--package-only touches no vault" 0 "package only" STUB_STATE=locked -- --package-only

exit $fail
