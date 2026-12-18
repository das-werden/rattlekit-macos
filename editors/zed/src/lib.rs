//! Starts rattle-ls (found on PATH) for Rattle files, and `antt lsp` for AnTT files.

use zed_extension_api::{self as zed, settings::LspSettings, LanguageServerId, Result};

struct Rattle;

impl zed::Extension for Rattle {
    fn new() -> Self {
        Rattle
    }

    fn language_server_command(&mut self, id: &LanguageServerId, worktree: &zed::Worktree) -> Result<zed::Command> {
        let (name, args): (&str, Vec<String>) = match id.as_ref() {
            "rattle-ls" => ("rattle-ls", vec![]),
            "antt-lsp" => ("antt", vec!["lsp".into()]),
            other => return Err(format!("unknown language server {other}")),
        };
        // `lsp.rattle-ls.binary.path` in Zed's settings wins over PATH.
        let configured = LspSettings::for_worktree(id.as_ref(), worktree).ok().and_then(|s| s.binary).and_then(|b| b.path);
        let command = configured
            .or_else(|| worktree.which(name))
            .ok_or_else(|| format!("{name} was not found on PATH; install it or set lsp.{}.binary.path", id.as_ref()))?;
        Ok(zed::Command { command, args, env: worktree.shell_env() })
    }

    fn language_server_initialization_options(&mut self, id: &LanguageServerId, worktree: &zed::Worktree) -> Result<Option<zed::serde_json::Value>> {
        Ok(LspSettings::for_worktree(id.as_ref(), worktree).ok().and_then(|s| s.initialization_options))
    }
}

zed::register_extension!(Rattle);
