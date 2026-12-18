# Changelog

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
