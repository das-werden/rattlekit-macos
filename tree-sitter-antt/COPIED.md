Copied from https://github.com/anthropics/rattle, `antt/editors/tree-sitter/` at commit 3237c1496
(Apache-2.0, Copyright 2026 Anthropic PBC), with `antt/tools/words/words.json` beside the grammar so
that it builds outside Rattle's tree. The only edit is the `require` path in `grammar.js`.
rattlekit uses it to color the AnTT inside Rattle's contracts (tree-sitter-rattle injects it).
