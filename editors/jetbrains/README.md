# Rattle in JetBrains IDEs (IntelliJ IDEA, RustRover, CLion, ...)

JetBrains IDEs have no built-in Rattle support. Two plugins give you most of it.

## Highlighting: TextMate bundle

1. Build the bundle once: `cd editors/vscode && npm ci && npm run sync`. This copies the grammars
   into `editors/vscode/syntaxes/`.
2. **Settings > Editor > TextMate Bundles > +** and choose the `editors/vscode` folder. The IDE
   reads its `package.json` and picks up both grammars (`.rt` with AnTT inside contracts, and `.antt`).

## Diagnostics, hover, outline: LSP4IJ

1. Install the free **LSP4IJ** plugin (by Red Hat) from the Marketplace.
2. **Settings > Languages & Frameworks > Language Servers > +**:
   - Name: `rattle-ls`
   - Command: the full path to `rattle-ls` (from [the releases](https://github.com/ohernandezdev/rattlekit/releases), or `cargo install --path crates/rattle-ls`)
   - Mappings > File name patterns: `*.rt`, language id `rattle`; and `*.antt`, language id `antt`, for
     `\name` input
   - Configuration > Initialization options:
     `{"proofMode": "dev", "proofOnSave": true, "checkOnChange": true}`
3. Optional, for `.antt`: another server named `antt` with command `antt lsp`, mapped to `*.antt`.

Save a `.rt` file to see proof goals as errors. LSP4IJ shows code lenses too, so each function
says whether it was proved.
