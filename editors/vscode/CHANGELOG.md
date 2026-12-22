# Changelog

## 0.2.0 (2026-12-22)

Works on macOS, Windows and ARM64 Linux, not only on x86-64 Linux. Rattle proves code only on x86-64
Linux; everywhere else, all that needs no compiler works, and the extension says once how to prove
from there.

New:

- **Goals panel**: the open goals of the crate by function, each with its statement, the values that
  break it and the facts that it may use. Click to jump; prove one function again from its row, from
  the line above it, or with **Rattle: Prove this function**.
- **Completions**: contract clauses, attributes, the crate's items, Rattle's standard library
  (methods by the receiver's type, `Type::`, `use std::…`), and what a contract sees: parameters,
  `.now`, `.old`, `.new`, `result`, `specs.`, `types.`.
- **Signature help**, with the contract that the call has to meet.
- **`\name` input** for AnTT's signs, in contracts and in `.antt` files: `\to` for `→`, `\==` for
  `≡`.
- **Format Document**, with Rattle's own formatter.
- Snippets for the usual contracts, invariants, models and proof files.
- Saving an `.antt` file proves its crate again.
- Hover and completions know the standard library with no Rattle checkout, from a copy of its public
  signatures.
- The outline lists fields and variants.

Fixed:

- **A method with open goals was shown as proved.** The line above `Account::add` said `✓ proved`
  while its goal was open, because the compiler calls it `impl-Account-add`. The goal itself was
  underlined, and the status bar counted it. Functions in a module that the rule lists in `unproved`,
  and crates with `proved = False`, were shown as proved too; now they say that they are not. So were
  `#[test]` functions in `dev` mode, which leaves them out, and any function that you had edited since
  its proof.
- Goals in code that a macro or a derive wrote were not counted.
- **Errors as you type never showed in VS Code** unless `rattle.compiler` was set.
- Saving again while a proof ran could bring the server down, and left the old prover running in the
  background, where it held up the next proof. Now the old one stops, all of it.
- A server that can't start or keeps stopping gives one message, not one for each try.
- A crate with `proves_on_build = False` was called proved in `build` mode, though such a build proves
  nothing. It is now checked with its `.dev` target.
- Turning `rattle.lint` or `rattle.checkOnChange` off removes their problems at once.
- VS Code no longer draws a box around signs such as `×` and `∗` that AnTT uses. It still does around
  any other letter that looks like an ASCII one.

## 0.1.3 (2026-12-19)

- Fixes hover, go to definition and type checking as you type on Rattle's standard library for
  a crate in its own Bazel module that gets Rattle from `local_path_override(module_name =
  "rattle", path = ...)`, as in Rattle's `tests/outside`. 0.1.2 misread the override and found
  no library, so these stopped working without an error. Absolute and relative paths both work;
  a relative one is resolved against the folder of `MODULE.bazel`.

## 0.1.2 (2026-12-18)

- Hover on a method call shows the method of the receiver's declared type first: `v.push(x)`
  with `v: Vec<u8>` shows `Vec::push` and its `ensures`, not another type's `push`.
- Hover folds a long `spec` clause to `spec { … }`, so the rest of the contract stays in view.
- A goal's message keeps the tactic's notes on their own lines, such as the values that break
  it (`at balance = 4294967295, amount = 1`), apart from the goal's statement.
- Goals of a crate with no `proofs/` folder no longer get the suggested proof stub mixed into
  their statement.

## 0.1.1 (2026-12-18)

- New icon: an orange snake that forms a check mark, on a dark rounded square.
- The listing's screenshots load: their links now point at `editors/vscode/images` on GitHub.

## 0.1.0 (2026-12-18)

First release, the day after Rattle's research preview.

- Syntax highlighting for `.rt`, with AnTT inside `requires`, `ensures`, `always`, `total_if`,
  `panics_only_if`, `canceled`, `spec`, ghost blocks and `prove!`; and for `.antt` files.
- rattle-ls, bundled for x86-64 Linux:
  - proof goals that the tactic doesn't prove, as errors on the code that made them, with the goal's
    statement, on save (`bazel run //pkg:name.dev`, about 2 s for a small crate);
  - syntax and type errors as you type (`rattle build --unproved` on a copy);
  - a function's contract on hover, also for the standard library;
  - outline, go to definition, and a code lens per function: proved or how many goals are open.
- `antt lsp` for `.antt` files when `antt` is found.
