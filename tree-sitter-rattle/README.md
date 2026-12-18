# tree-sitter-rattle

A [tree-sitter](https://tree-sitter.github.io) grammar for Rattle (`.rt`). It extends
[tree-sitter-rust](https://github.com/tree-sitter/tree-sitter-rust) v0.24.0 (vendored, MIT) with
what Rattle adds to Rust:

| Rattle | Node |
|---|---|
| `requires sorted { .. }`, `ensures* { .. }`, `always io { .. }`, `total_if`, `panics_only_if`, `canceled`, `spec` | `contract_clause` with `clause_keyword`, `name`, `antt_block` |
| `ghost limit: { ℕ }` beside a signature | `ghost_parameter` |
| `for 'label { .. }`, `for "x86-64-v3" { .. }` | `label_clause` |
| `ghost { from .. use .. };` | `ghost_import` |
| `ghost even: { .. }` in a struct | `ghost_field` |
| `ghost Value = { .. };` in a trait or impl | `ghost_item` |
| `prove! { .. }` | `prove_expression` |
| `asm fn`, `safe fn` | `asm_function_item` with a `function_marker` |
| `<level l>`, `logic l`, `where l >= m + 1` | `level_parameter`, `logic_clause`, `level_bound` |
| `&pin mut self`, `pin` fields and parameters, `let pin mut` | `pin_specifier` |
| `impl Ord for Point as ByX` | `impl_item` with `impl_name` |
| `do { .. } finally { .. }` | `do_expression` |
| `pub type Token;` in an extern block | `foreign_type_item` |

The text between a clause's braces is one `antt_text` node. The external scanner ends it by the
rules that Rattle's compiler uses (`rattle/compiler/syntax/src/antt_text.rt`): braces balance, but
not inside `--` and `{- -}` comments, strings or `«names»`. `queries/injections.scm` injects AnTT
there, using [`../tree-sitter-antt`](../tree-sitter-antt), AnTT's own grammar.

## Coverage

Over all 8,007 `.rt` files in Rattle's repository (commit 3237c1496), 7,990 parse with no error
node (99.79%). Of the 17 that don't, 10 are in `tests/errors/`, the compiler's tests for code it
must refuse. The other 7 hit limits inherited from tree-sitter-rust (`&raw` as a variable,
`|| ..=x`, numbered fields in a pattern, negative const arguments like `::<-3>`) and one
`ref pin const` pattern. Reproduce with:

```sh
tree-sitter generate && tree-sitter test
find /path/to/rattle -name '*.rt' > files.txt
tree-sitter parse --quiet --stat --paths files.txt | tail -1
```

## Queries

`highlights.scm` (tree-sitter-rust's plus Rattle's nodes), `injections.scm` (AnTT in clauses, Rattle
in macros), `locals.scm` and `tags.scm`. Capture names follow Neovim's.

## Building

`src/parser.c` is generated and checked in. To rebuild it you need the `tree-sitter` CLI 0.25+ and
Node: `tree-sitter generate`. Parsers have ABI 15 (Neovim 0.11+, Helix 25.07+).
See the repository's README for each editor.
