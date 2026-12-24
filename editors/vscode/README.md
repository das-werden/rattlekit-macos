# Rattle for Apple Silicon (unofficial)

See type errors as you edit Rattle code and follow failed AnTT proofs from the Problems panel to the relevant source. This extension bundles the language server for Apple Silicon Macs.

## Get started

1. Build the [native macOS Rattle fork](https://github.com/xymoxy/rattle/tree/23e1d86d50aeb44bf79bbd6028bfda08609e6bea/rattle/bootstrap/macos) separately for compiler and proof checks. Disable other builds of the Rattle extension in this workspace to avoid duplicate commands.
2. Open a trusted folder with **one** `.rt` file and its companion proof files. Try the [binary search example](https://github.com/das-werden/rattlekit-macos/tree/main/tests/fixtures/macos/binary-search) or [bump](https://github.com/das-werden/rattlekit-macos/tree/main/tests/fixtures/macos/bump).
3. In workspace settings, set `rattle.macosRoot` to the absolute path of the compiler checkout containing `build/rattle`. Set `rattle.macosPython` if your Python 3 interpreter is elsewhere.
4. Run **Developer: Reload Window** and open the `.rt` file. The first proof may take a little longer while the driver prepares its logic cache.

## Check a proof

The editor shows live rattlekit warnings and native syntax and type errors in `.rt` buffers. Optional SpecGuard checks saved `.rt` and `.antt` files. The full native proof runs on open, after saving, or with **Rattle: Prove this crate now**. Save all files in the project to get a current verdict. Open **Problems** or the Rattle **Goals** view to jump to any reported issue. Failed tactics also appear in the source when the compiler identifies a unique matching goal.

The native driver checks the whole standalone crate with two threads, using temporary copies. It never launches the emitted binary. The proof covers Rattle's intermediate representation. The community ARM64 backend has no end-to-end machine code proof. In this mode, Bazel projects, per-function checks, standalone AnTT LSP and document formatting are unavailable.

See the [build and install guide](https://github.com/das-werden/rattlekit-macos#readme) for prerequisites, settings and example projects. Reload the window when switching between native and Bazel modes.

## Settings

| Setting | Default | Purpose |
|---|---|---|
| `rattle.macosRoot` | | Path to the checkout containing `build/rattle` and the macOS driver. |
| `rattle.macosPython` | `/opt/homebrew/bin/python3` | Interpreter for the proof driver. |
| `rattle.specGuard` | | Absolute path to an optional SpecGuard executable. |
| `rattle.proofMode` | `dev` | Bazel mode only. Native checks always run the full proof. |
| `rattle.proofOnSave` | `true` | Prove when opening or saving a standalone example. |
| `rattle.checkOnChange` | `true` | Run the compiler's MIR step as you type. |
| `rattle.lint` | `true` | Enable static linting. |
| `rattle.codeLens` | `true` | Show a clickable proof status above the source. |
| `rattle.bazel` | `bazel` | Bazel executable outside native mode. |
| `rattle.bazelArgs` | `[]` | Extra Bazel arguments. |
| `rattle.compiler` | | Optional compiler path for fast checks. |
| `rattle.formatter` | | Formatter outside native mode. |
| `rattle.niceness` | `0` | Process niceness increment. |
| `rattle.timeoutSecs` | `900` | Timeout for each compiler invocation. |
| `rattle.server.path` | | Override the bundled language server. |
| `rattle.antt.path` | | Optional AnTT server outside native mode. |

## Credits

Modified by das-werden for Apple Silicon from [rattlekit](https://github.com/ohernandezdev/rattlekit) 0.2.0. This fork is independent of the upstream projects and Anthropic.

Rattle and AnTT are by Anthropic PBC, under the Apache License 2.0. The AnTT grammar in this
extension and the library's signatures in its server are from Rattle's repository; see NOTICE. The
licenses of the other libraries inside are in THIRD_PARTY_LICENSES.txt.
