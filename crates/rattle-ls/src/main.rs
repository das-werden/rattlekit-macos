// Modified by das-werden for native macOS support in rattlekit-macos.
//! rattle-ls: a language server for Rattle.
//!
//! - On save, it runs the crate's proof check (`bazel run //pkg:name.dev` by default) and shows each
//!   open goal on the code that made it, with the goal's statement.
//! - As you type, it runs `rattle build --unproved` on a copy of the crate, for syntax and type errors.
//! - Hover shows a function's contract; it also has completions, signature help, an outline,
//!   go-to-definition and per-function code lenses that say whether the last check proved it.
//! - It formats a file with Rattle's own formatter.
//! - `rattle/goals` tells a client the open goals of each function, for a panel.

mod check;
mod complete;
mod config;
mod cursor;
mod index;
mod macos;
mod macos_diagnostics;
mod process;
mod proofs;
mod scratch;
mod server;
mod text;

use tower_lsp::{LspService, Server};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("rattle-ls {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "rattle-ls {}: a language server for Rattle (.rt).\n\nIt speaks LSP over stdio. Editors start it with no arguments (`--stdio` is accepted and ignored).\nSettings come from initializationOptions or the `rattle` section of the client's configuration; see the README.",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    scratch::sweep();
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let (service, socket) = LspService::build(server::Backend::new)
        .custom_method("rattle/prove", server::Backend::prove_request)
        .custom_method("rattle/sign", server::Backend::sign_request)
        .finish();
    Server::new(stdin, stdout, socket).serve(service).await;
}
