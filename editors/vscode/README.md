# Rattle Language Support (unofficial)

Editor support for [Rattle](https://github.com/anthropics/rattle), the Rust-like language from
Anthropic whose contracts and proofs are written in AnTT. **This extension is unofficial**: it is not
made, endorsed or supported by Anthropic. It is part of
[rattlekit](https://github.com/ohernandezdev/rattlekit), Apache-2.0.

![The Goals panel: each open goal under its function, with its statement and the values that break it](https://raw.githubusercontent.com/ohernandezdev/rattlekit/main/editors/vscode/images/screenshot-panel.png)

## What works where

Rattle's compiler and prover run only on x86-64 Linux. Everything that doesn't need them works on
every system, with nothing to install but this extension.

| | x86-64 Linux | Windows, ARM64 Linux, macOS (soon) |
|---|---|---|
| Highlighting, snippets, `\name` input for `→ ≡ ℕ` | ✓ | ✓ |
| Outline, hover, go to definition, completions, signature help | ✓ | ✓ |
| Lint: contracts that mislead, `unsafe` without a contract, foreign axioms | ✓ | ✓ |
| Errors as you type, proofs, the Goals panel, formatting | with a Rattle checkout | through Remote SSH, WSL or an x86-64 dev container |

The macOS packages come once they have been tested on a Mac.

Where proofs can't run, the extension says so once and leaves you alone.

## What it does

- **Goals.** Save a file and the real compiler checks the crate's proofs (`bazel run //pkg:name.dev`,
  about 2 seconds for a small crate). The Goals panel lists what is left to prove, by function: what
  each goal asks, its statement, the values that break it, and the facts it may use. Click a goal to
  jump to the code that made it. The button on a function's row proves only that function again.
- **The same goals as squiggles**, on the `return`, the index `items[mid]`, the loop's `while` or the
  call whose `requires` you must show, and a line above each function: `✓ proved` or
  `✗ 2 goals not proved`.
- **Completions** for clauses, attributes, your crate, Rattle's standard library, and the names that
  a contract sees: parameters with `.now`, `.old` and `.new`, `result`, `specs.` and `types.`.
- **Contracts where you call.** Signature help and hover show a function's `requires` and `ensures`,
  the standard library's too.
- **Unicode input.** In a contract or an `.antt` file, type `\to` for `→`, `\==` for `≡`, `\nat` for
  `ℕ`, and press Space or Tab. The list opens at the backslash.
- **Errors as you type** from `rattle build --unproved` on a copy of the crate.
- **Lint** as you type, with rules from Rattle's threat model. `rattle.lint` turns it off.
- **Format Document** runs Rattle's own formatter.
- **Snippets**: `fnc`, `fnopt`, `fnmut`, `fnio`, `closurec`, `invariant`, `model`, `requires`,
  `ensures`, `ghost`, `prove`, `externc` and `targets` in `.rt`; `proofs`, `invariants`, `answer`,
  `spec` and `imports` in `.antt`.
- If `antt` is installed, `.antt` files also get AnTT's own `antt lsp`.

![Hover a call to read the contract it must meet](https://raw.githubusercontent.com/ohernandezdev/rattlekit/main/editors/vscode/images/screenshot-contract.png)

## What proofs need

A Rattle checkout with the compiler built (`rattle/build/rattle`, see Rattle's README) and Bazelisk
installed as `bazel`, on x86-64 Linux. Your `.rt` files must be in a Bazel package with a
`rattle_binary` or `rattle_library` rule, inside the Rattle module or a module that depends on it
(`tests/outside` in Rattle shows how). From another system, open that folder through Remote SSH, WSL
or a dev container: VS Code installs the extension there too.

The language server, `rattle-ls`, is in the extension.

## Settings

| Setting | Default | |
|---|---|---|
| `rattle.proofMode` | `dev` | `dev`: cached trial (`NAME.dev`). `build`: the full build that gives a verdict. |
| `rattle.proofOnSave` | `true` | Check proofs on save, of a `.rt` or an `.antt` file. |
| `rattle.checkOnChange` | `true` | Unproved type check as you type. |
| `rattle.lint` | `true` | Static lint rules on open files. |
| `rattle.codeLens` | `true` | Proved or not, above each function. |
| `rattle.bazel` | `bazel` | The Bazel command. |
| `rattle.bazelArgs` | `[]` | Extra arguments for it. |
| `rattle.compiler` | | The `rattle` compiler; found under the Rattle module by default. |
| `rattle.formatter` | | Rattle's `rattle_format`; found, or built, in the Rattle checkout by default. |
| `rattle.niceness` | `0` | Run checks under `nice`. |
| `rattle.timeoutSecs` | `900` | Give up on a proof check after this long. |
| `rattle.server.path` | | Use another `rattle-ls`. |
| `rattle.antt.path` | | The `antt` executable for `.antt` files. |

## Honest limits

- The compiler reports a goal's line but not its column. The extension finds the column from the
  goal's name; when it can't, it underlines the whole line.
- `dev` mode is a trial, not a verdict: only `bazel build` proves the whole program. Proving one
  function takes the contracts of those that it calls as they are, and also runs any function whose
  name starts the same.
- "Proved" means that this crate's own check covered that function, and that nothing it rests on has
  changed since: any edit, in the crate or in one below it, saved or not, takes it back until the next
  check. When the extension can't be sure, it says "not checked" and why. That is always so for
  `#[test]` functions, for methods in an `impl Type<'_>`, and for code behind a macro or a `#[cfg]` that it can't settle.
- "Proved" assumes the crate's axioms and the contracts of foreign functions, as Rattle does.
- Completions, hover and go to definition are syntactic: they know a variable's type only when its
  declaration shows it. With no Rattle checkout, the standard library is a copy of its public
  signatures at Rattle commit 3237c1496, and go to definition doesn't lead into it.
- The type check as you type works for crates that depend only on Rattle's standard library.
- Rattle itself is a research preview: expect its syntax and output to change.

## Credits

Rattle and AnTT are by Anthropic PBC, under the Apache License 2.0. The AnTT grammar in this
extension and the library's signatures in its server are from Rattle's repository; see NOTICE. The
licenses of the other libraries inside are in THIRD_PARTY_LICENSES.txt.
