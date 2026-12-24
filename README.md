# rattlekit for Apple Silicon

See Rattle type errors, contract warnings and failed AnTT proofs in VS Code on an Apple Silicon Mac. This unofficial fork of [rattlekit](https://github.com/ohernandezdev/rattlekit) uses the [native macOS Rattle compiler and prover](https://github.com/xymoxy/rattle/tree/23e1d86d50aeb44bf79bbd6028bfda08609e6bea/rattle/bootstrap/macos) for standalone examples.

| When | What you see |
| --- | --- |
| Edit a `.rt` file | Live rattlekit lints and compiler diagnostics, including unsaved changes |
| Open or save a source or proof | The whole crate's proof status above the source, with failures in **Problems** and **Rattle Goals** |
| Select a proof error | Its location in the `.antt` file and, when the compiler identifies a unique goal, a link to the corresponding Rattle expression |

## Build and install

Use an Apple Silicon Mac with Xcode Command Line Tools, a current Rust toolchain with Cargo, Node.js 24 with npm and VS Code. Build the [macOS Rattle fork](https://github.com/xymoxy/rattle/tree/23e1d86d50aeb44bf79bbd6028bfda08609e6bea/rattle/bootstrap/macos#readme) separately for native checks. Its checkout must contain `build/rattle`, `build/libantt_facade.dylib` and `rattle/bootstrap/macos/prove_macos.py`.

```sh
git clone https://github.com/das-werden/rattlekit-macos.git
cd rattlekit-macos
./scripts/build-macos.sh
code --install-extension dist/rattlekit-macos-arm64.vsix
```

The script builds the Rust language server, runs the extension tests and checks the packaged VSIX. Set `CARGO_BUILD_JOBS=1` for a smaller build on a memory-constrained Mac. If `code` is unavailable, choose **Extensions: Install from VSIX…** in VS Code. Disable other builds of the Rattle extension in this workspace to avoid duplicate commands.

## Try a failing proof

1. Open [tests/fixtures/macos/binary-search](tests/fixtures/macos/binary-search) in VS Code. The extension runs local tools, so use a workspace you trust.
2. In **Preferences: Open Workspace Settings (JSON)**, point `rattle.macosRoot` at the **compiler checkout**. Replace the example paths with absolute paths on your Mac.

   ```json
   {
     "rattle.macosRoot": "/absolute/path/to/rattle",
     "rattle.macosPython": "/opt/homebrew/bin/python3"
   }
   ```

3. Run **Developer: Reload Window** after switching to native mode. Open [search.rt](tests/fixtures/macos/binary-search/search.rt). Wait for **Crate proved on macOS**. The first run may take longer while the prover builds its logic cache.
4. In `main`, change `ensures { result ≡ 2 }` to `ensures { result ≡ 3 }` and save. The array contains two copies of 5, at indices 2 and 3. The search promises the **first** match, so 3 is wrong. In **Problems** (⇧⌘M), follow the error between [Lib.antt](tests/fixtures/macos/binary-search/Lib.antt) and the call in `search.rt`.
5. Restore `2` and save. The errors clear when the proof passes. For a smaller example, open [bump](tests/fixtures/macos/bump) and change `bump(254)` to `bump(255)` to violate the precondition.

Save all edited files to get a fresh verdict. To prove manually, run **Rattle: Prove this crate now**. See the [extension settings](editors/vscode/README.md#settings) for automatic checks, timeouts and editor options.

### Optional SpecGuard linting

[SpecGuard](https://github.com/ozayyyy/SpecGuard/tree/253c476add5e93a3571e1274573f86c1b48afb34) adds contract linting for saved `.rt` and `.antt` files. To use the tested revision, install it into a separate environment.

```sh
python3 -m venv "$HOME/.venvs/rattle-specguard"
"$HOME/.venvs/rattle-specguard/bin/python" -m pip install 'git+https://github.com/ozayyyy/SpecGuard.git@253c476add5e93a3571e1274573f86c1b48afb34'
```

Set `rattle.specGuard` to the absolute path of that environment's `bin/specguard`. Try `ensures { ⊤ }` in place of the postcondition. The built-in linter flags the trivial contract as you type and SpecGuard reports `RCL002` on save.

## Scope of verification

- Use **one `.rt` file per directory** alongside its `.antt` files. The source filename determines the crate name. Separate directories can share a multi-root workspace.
- The server checks temporary snapshots and runs one proof at a time with two prover threads. It requires both the theorem and verdict steps to pass, checks for the output file and never runs the resulting program.
- A successful proof establishes the contracts under Rattle's MIR semantics. The community ARM64 backend does not have an end-to-end machine code proof.
- Native mode checks whole standalone crates. Bazel projects, per-function checks, document formatting and the standalone AnTT language server are unavailable in this mode.

## Tests

Run `cargo test --locked --workspace` for the Rust tests. After building the VSIX, you can also run the [VS Code integration tests](editors/vscode/e2e/native/host/check.js) with the compiler and SpecGuard installed. They use temporary copies of both examples, an isolated extensions directory and a disposable VS Code profile. The test process disables the trust prompt for that profile only.

```sh
node editors/vscode/e2e/native/run.mjs \
  --code "/Applications/Visual Studio Code.app" \
  --vsix dist/rattlekit-macos-arm64.vsix \
  --rattle-root /absolute/path/to/rattle \
  --python /opt/homebrew/bin/python3 \
  --specguard "$HOME/.venvs/rattle-specguard/bin/specguard"
```

## Credits and license

Modified by [das-werden](https://github.com/das-werden) from [rattlekit 0.2.0](https://github.com/ohernandezdev/rattlekit/blob/0b2aad46ce55fd175fe705db236d9339a30795b7/README.md). This fork adds the native macOS driver integration, proof diagnostics, optional SpecGuard support, local packaging and example tests. See the upstream README for the other editors and Linux/Bazel tooling.

[Apache License 2.0](LICENSE) · [Notices](NOTICE) · [Third-party licenses](THIRD_PARTY_LICENSES.txt). Rattle and AnTT are projects of Anthropic PBC. This fork is independent of Anthropic and the upstream maintainers.
