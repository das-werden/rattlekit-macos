#!/usr/bin/env bash
# Builds tree-sitter-rattle and tree-sitter-antt into this folder's parser/ and copies their
# queries, so that Neovim finds them on 'runtimepath' with the rest of this plugin.
# Needs the `tree-sitter` CLI (0.25+) and a C compiler.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
mkdir -p "$here/parser" "$here/queries/rattle" "$here/queries/antt"
(cd "$root/tree-sitter-rattle" && tree-sitter build -o "$here/parser/rattle.so")
(cd "$root/tree-sitter-antt" && tree-sitter build -o "$here/parser/antt.so")
cp "$root"/tree-sitter-rattle/queries/{highlights,injections,locals}.scm "$here/queries/rattle/"
cp "$root"/tree-sitter-antt/queries/highlights.scm "$here/queries/antt/"
echo "parsers in $here/parser, queries in $here/queries"
