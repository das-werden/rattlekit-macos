# Changelog

## 0.2.0

First Apple Silicon release of the unofficial rattlekit fork by das-werden.

- See Rattle syntax and type errors as you edit, including unsaved changes.
- Check standalone crates with the native macOS Rattle prover on open, on save or on demand.
- Follow failed AnTT tactics from Problems and the Goals view to the matching Rattle source when a goal has a unique location.
- Run optional SpecGuard lint checks on saved Rattle and AnTT files.
- Keep proof results separate across workspace folders and clear stale results after edits.

Set `rattle.macosRoot` to a built [macOS Rattle checkout](https://github.com/xymoxy/rattle/tree/23e1d86d50aeb44bf79bbd6028bfda08609e6bea/rattle/bootstrap/macos). The extension bundles the language server. The compiler, prover and optional SpecGuard linter are installed separately.

See the [upstream rattlekit changelog](https://github.com/ohernandezdev/rattlekit/blob/0b2aad46ce55fd175fe705db236d9339a30795b7/editors/vscode/CHANGELOG.md) for the original release history.
