# Rattle Language Support (unofficial)

Editor support for [Rattle](https://github.com/anthropics/rattle), the Rust-like language from
Anthropic whose contracts and proofs are written in AnTT. **This extension is unofficial**: it is not
made, endorsed or supported by Anthropic. It is part of
[rattlekit](https://github.com/ohernandezdev/rattlekit), Apache-2.0.

![A goal that the tactic doesn't prove, shown on the `return` that made it](https://raw.githubusercontent.com/ohernandezdev/rattlekit/main/editors/vscode/images/screenshot-goal.png)

## What it does

- **Proof goals as squiggles.** Save a `.rt` file and the extension asks the real compiler to check
  the crate's proofs (`bazel run //pkg:name.dev`, about 2 seconds for a small crate). Each goal
  that the tactic doesn't prove is underlined on the code that made it: the `return`, the index
  `items[mid]`, the loop's `while`, the call whose `requires` you must show. The message has the
  goal's name and its statement, and the stub that the compiler suggests for `proofs/`.
![Hover a call to read the contract it must meet](https://raw.githubusercontent.com/ohernandezdev/rattlekit/main/editors/vscode/images/screenshot-contract.png)

- **Errors as you type.** Syntax and type errors come from `rattle build --unproved` on a copy of the
  crate, so you see them before you save.
- **Contracts on hover.** Hover a function, or a call to one, to read its `requires`, `ensures` and
  marks like `#[total]`, including the standard library's.
- **Proved or not, per function.** A code lens above each function says `✓ proved` or
  `✗ 2 goals not proved` after the last check. The status bar shows the crate's state.
- **Highlighting** for `.rt` with AnTT inside contract braces, ghost blocks and `prove!`, and for
  `.antt` files. If `antt` is installed, `.antt` files also get `antt lsp`.
- Outline, go to definition, and a few snippets (`fnc`, `requires`, `ensures`, `ghost`, `prove`).

## Requirements

Rattle is a research preview and runs only on **x86-64 Linux**. You need a Rattle checkout with
the compiler built (`rattle/build/rattle`, see Rattle's README) and Bazelisk installed as `bazel`.
Your `.rt` files must be in a Bazel package with a `rattle_binary` or `rattle_library` rule, inside
the Rattle module or a module that depends on it (`tests/outside` in Rattle shows how).

The language server, `rattle-ls`, is bundled in this extension.

## Settings

| Setting | Default | |
|---|---|---|
| `rattle.proofMode` | `dev` | `dev`: cached trial (`NAME.dev`). `build`: the full build that gives a verdict. |
| `rattle.proofOnSave` | `true` | Check proofs on save. |
| `rattle.checkOnChange` | `true` | Unproved type check as you type. |
| `rattle.bazel` | `bazel` | The Bazel command. |
| `rattle.compiler` | | The `rattle` compiler; found under the Rattle module by default. |
| `rattle.niceness` | `0` | Run checks under `nice`. |
| `rattle.server.path` | | Use another `rattle-ls`. |
| `rattle.antt.path` | | The `antt` executable for `.antt` files. |

## Honest limits

- The compiler reports a goal's line but not its column. The extension finds the column from the
  goal's name; when it can't, it underlines the whole line.
- `dev` mode is a trial, not a verdict: only `bazel build` proves the whole program.
- The type check as you type works for crates that depend only on Rattle's standard library.
- Rattle itself is a research preview: expect its syntax and output to change.

## Credits

Rattle and AnTT are by Anthropic PBC, under the Apache License 2.0. The AnTT grammar in this
extension is copied from Rattle's repository; see NOTICE.
