// Modified by das-werden for native macOS support in rattlekit-macos.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rattlekit_core::compiler::Severity;
use rattlekit_core::diagnostics::{self, FileDiagnostic, Lines};
use rattlekit_core::names::{self, impl_target};
use rattlekit_core::outline::{Item, ItemKind};
use rattlekit_core::project::{self, Crate, Package};
use rattlekit_core::{lint, signature, stdlib};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::notification::Notification;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::check::{Ask, CrateState, Key, PackageState};
use crate::complete;
use crate::config::Config;
use crate::cursor::{Cursor, Place};
use crate::index::Index;
use crate::process::run;
use crate::proofs::Now;
use crate::scratch;
use crate::text::{char_to_utf16, word_at, LineIndex};

/// `rattle/status`: what the server is doing, for a status bar.
pub enum StatusNotification {}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusParams {
    /// `proving`, `checking`, `proved`, `failed`, `error`, `idle`; `partly` when what was asked for
    /// is proved, but not all of the crate as it stands; `changed` when a file that the last proof
    /// rests on has changed since; `built` for a crate whose rule
    /// has `proved = False`; `unavailable` where proofs can't run, with why in `message`.
    pub state: String,
    pub label: String,
    pub message: String,
    pub goals: usize,
    pub errors: usize,
    pub seconds: f64,
}

impl Notification for StatusNotification {
    type Params = StatusParams;
    const METHOD: &'static str = "rattle/status";
}

#[derive(Default)]
pub struct State {
    pub native: crate::macos::NativeState,
    pub docs: HashMap<PathBuf, String>,
    config: Config,
    pub crates: HashMap<Key, CrateState>,
    /// By their folders.
    pub packages: HashMap<PathBuf, PackageState>,
    /// The crate that the status bar last told of.
    pub shown: Option<Key>,
    pub index: Index,
    client: complete::Client,
    /// The kinds of trouble that a message has told the user of: each is told once.
    pub told: HashSet<&'static str>,
    /// The wrong settings that the user was told of, each once.
    wrong: HashSet<String>,
    /// Whether the client can be asked to watch files.
    watches: bool,
    /// rattle-lint's findings per open file.
    lint: HashMap<PathBuf, Vec<FileDiagnostic>>,
}

#[derive(Clone)]
pub struct Backend {
    pub client: Client,
    pub state: Arc<Mutex<State>>,
}

pub struct Buffers<'a>(pub &'a HashMap<PathBuf, String>);

impl Lines for Buffers<'_> {
    fn line(&self, path: &Path, line: u32) -> Option<String> {
        match self.0.get(path) {
            Some(text) => text.lines().nth(line as usize).map(|s| s.to_string()),
            None => diagnostics::Disk.line(path, line),
        }
    }
}

fn path_of(uri: &Url) -> Option<PathBuf> {
    Some(project::canonical(&uri.to_file_path().ok()?))
}

/// Whether this is a Rattle source. rattle-ls also opens `.antt` files, but only for `\name` input
/// and to prove again when one is saved: `antt lsp` serves the rest.
pub fn is_source(path: &Path) -> bool {
    path.extension().is_none_or(|e| e != "antt")
}

/// Why proofs can't run on this computer. `RATTLE_LS_PLATFORM`, like `macos-aarch64`, stands in for
/// another one, for tests.
pub fn no_proofs_here() -> Option<String> {
    let platform = std::env::var("RATTLE_LS_PLATFORM").ok();
    match platform.as_deref().and_then(|p| p.split_once('-')) {
        Some((os, arch)) => project::no_proofs_here(os, arch),
        None => project::no_proofs_here(std::env::consts::OS, std::env::consts::ARCH),
    }
}

fn severity(s: Severity) -> DiagnosticSeverity {
    match s {
        Severity::Error => DiagnosticSeverity::ERROR,
        Severity::Warning => DiagnosticSeverity::WARNING,
        Severity::Note => DiagnosticSeverity::INFORMATION,
    }
}

pub fn lsp_range(lines: &dyn Lines, path: &Path, r: &diagnostics::Range) -> Range {
    let conv = |line: u32, col: u32| {
        let text = lines.line(path, line).unwrap_or_default();
        Position::new(line, char_to_utf16(&text, col))
    };
    Range::new(conv(r.start_line, r.start_col), conv(r.end_line, r.end_col))
}

pub(crate) fn to_lsp(d: &FileDiagnostic, lines: &dyn Lines) -> Diagnostic {
    let related = d
        .related
        .iter()
        .filter_map(|r| {
            Some(DiagnosticRelatedInformation {
                location: Location::new(Url::from_file_path(&r.path).ok()?, lsp_range(lines, &r.path, &r.range)),
                message: r.message.clone(),
            })
        })
        .collect::<Vec<_>>();
    Diagnostic {
        range: lsp_range(lines, &d.path, &d.range),
        severity: Some(severity(d.severity)),
        code: Some(NumberOrString::String(d.code.clone())),
        source: Some(if matches!(d.code.as_str(), "unproved-goal" | "compiler" | "compile-error") { "rattle".into() } else { "rattle-lint".into() }),
        message: d.message.clone(),
        related_information: if related.is_empty() { None } else { Some(related) },
        data: d.answer.as_ref().map(|a| serde_json::json!({ "answer": a })),
        ..Default::default()
    }
}

fn symbol_kind(item: &Item, in_impl: bool) -> Option<SymbolKind> {
    Some(match item.kind {
        ItemKind::Fn if in_impl => SymbolKind::METHOD,
        ItemKind::Fn => SymbolKind::FUNCTION,
        ItemKind::Struct | ItemKind::Union => SymbolKind::STRUCT,
        ItemKind::Enum => SymbolKind::ENUM,
        ItemKind::Trait => SymbolKind::INTERFACE,
        ItemKind::Impl => SymbolKind::NAMESPACE,
        ItemKind::Mod => SymbolKind::MODULE,
        ItemKind::Const => SymbolKind::CONSTANT,
        ItemKind::Static => SymbolKind::VARIABLE,
        ItemKind::TypeAlias => SymbolKind::TYPE_PARAMETER,
        ItemKind::Macro => SymbolKind::FUNCTION,
        ItemKind::ExternBlock => SymbolKind::NAMESPACE,
        ItemKind::GhostMember => SymbolKind::PROPERTY,
        ItemKind::Field => SymbolKind::FIELD,
        ItemKind::Variant => SymbolKind::ENUM_MEMBER,
        ItemKind::GhostUse | ItemKind::Use | ItemKind::ExternCrate => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_only_the_changed_lines() {
        let edits = line_edits("a\nb  \nc\nd\n", "a\nb\nc\nd\n");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].range, Range::new(Position::new(1, 0), Position::new(2, 0)));
        assert_eq!(edits[0].new_text, "b\n");
        assert!(line_edits("a\n", "a\n").is_empty());
        let edits = line_edits("a", "a\n");
        assert_eq!((edits[0].range.start, edits[0].new_text.as_str()), (Position::new(0, 0), "a\n"));
    }

    #[test]
    fn receiver_types() {
        let text = "fn grow(v: &mut Vec<u8>, s: &'a str) {\n    v.push(1);\n    let q: std::collections::VecDeque<u8> = x;\n    q.push_back(2);\n}";
        let at = |needle: &str| text.find(needle).unwrap() + needle.find('.').unwrap() + 1;
        assert_eq!(Cursor::holder_at(text, at("v.push")).as_deref(), Some("Vec"));
        assert_eq!(Cursor::holder_at(text, at("q.push_back")).as_deref(), Some("VecDeque"));
    }
}

#[allow(deprecated)]
fn symbols(items: &[Item], text: &str, idx: &LineIndex, in_impl: bool) -> Vec<DocumentSymbol> {
    let mut out = Vec::new();
    for item in items {
        let Some(kind) = symbol_kind(item, in_impl) else { continue };
        if item.name.is_empty() {
            continue;
        }
        let range = idx.range(text, item.span.start, item.span.end);
        let sel = if item.name_span.end > item.name_span.start { idx.range(text, item.name_span.start, item.name_span.end) } else { Range::new(range.start, range.start) };
        let children = symbols(&item.children, text, idx, matches!(item.kind, ItemKind::Impl | ItemKind::Trait));
        let detail = if item.kind == ItemKind::Fn {
            let n = item.contract_clauses().count();
            Some(if n == 0 { "no contract".to_string() } else { format!("{n} clause{}", if n == 1 { "" } else { "s" }) })
        } else {
            None
        };
        out.push(DocumentSymbol {
            name: item.name.clone(),
            detail,
            kind,
            tags: None,
            deprecated: None,
            range,
            selection_range: sel,
            children: if children.is_empty() { None } else { Some(children) },
        });
    }
    out
}

fn hover_markdown(item: &Item, parent: Option<&str>, path: &Path, status: Option<String>) -> String {
    let mut md = String::new();
    md.push_str("```rattle\n");
    md.push_str(&item.contract_text_folded(160));
    md.push_str("\n```\n");
    let mut meta = Vec::new();
    if let Some(p) = parent {
        meta.push(format!("in `{p}`"));
    }
    if stdlib::is_snapshot(path) {
        let module = stdlib::module_of(path).unwrap_or_default().join("::");
        meta.push(format!("`{module}`, from rattlekit's copy of Rattle's library"));
    } else if let Some(name) = path.file_name() {
        meta.push(format!("`{}`", name.to_string_lossy()));
    }
    if item.kind == ItemKind::Fn {
        if !item.has_contract() {
            meta.push("no contract: it promises only safety".into());
        }
        if item.has_attr("total") {
            meta.push("total: never panics and terminates".into());
        } else if item.has_attr("never_panics") {
            meta.push("never panics".into());
        } else if item.has_attr("unconfined") {
            meta.push("unconfined: may do any IO".into());
        }
    }
    if let Some(s) = status {
        meta.push(s);
    }
    if !meta.is_empty() {
        md.push_str(&format!("\n_{}_\n", meta.join(" · ")));
    }
    if !item.docs.is_empty() {
        md.push_str("\n---\n\n");
        md.push_str(&item.docs.join("\n"));
        md.push('\n');
    }
    md
}

impl Backend {
    pub fn new(client: Client) -> Self {
        Backend { client, state: Arc::new(Mutex::new(State::default())) }
    }

    /// `rattle/prove` with `{ "uri": "..", "function": ".." }`: run the proof check now, of the whole
    /// crate or, with a `function` (its `compilerName` in `rattle/goals`) or a `position` in one, of
    /// that function.
    pub async fn prove_request(&self, params: Value) -> Result<Value> {
        let uri = params.get("uri").and_then(|u| u.as_str()).and_then(|u| Url::parse(u).ok());
        let Some(path) = uri.as_ref().and_then(path_of) else { return Ok(Value::Bool(false)) };
        let function = params.get("function").and_then(|f| f.as_str()).map(|f| Ask::Function(f.to_string()));
        let position = || params.get("position").and_then(|p| serde_json::from_value::<Position>(p.clone()).ok()).map(Ask::At);
        Ok(Value::Bool(self.prove(&path, function.or_else(position).unwrap_or(Ask::All), true).await))
    }

    /// `rattle/sign` with `{ "uri": "..", "position": .. }`: the sign whose `\name` ends there, if
    /// the text there is AnTT, for a client that replaces a name typed too fast for a list.
    pub async fn sign_request(&self, params: Value) -> Result<Value> {
        let path = params.get("uri").and_then(|u| u.as_str()).and_then(|u| Url::parse(u).ok()).as_ref().and_then(path_of);
        let position = params.get("position").and_then(|p| serde_json::from_value::<Position>(p.clone()).ok());
        let (Some(path), Some(position)) = (path, position) else { return Ok(Value::Null) };
        let st = self.state.lock().unwrap();
        let Some(text) = st.docs.get(&path) else { return Ok(Value::Null) };
        let idx = LineIndex::new(text);
        let end = idx.offset(text, position);
        let line = text[..end].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let Some((start, sign)) = rattlekit_core::symbols::sign_at(&text[line..end]) else { return Ok(Value::Null) };
        if is_source(&path) && !matches!(Cursor::new(&text[..end]).place, Place::Antt { .. }) {
            return Ok(Value::Null);
        }
        Ok(serde_json::json!({ "text": sign, "typed": &text[line + start..end], "range": idx.range(text, line + start, end) }))
    }

    pub fn config(&self) -> Config {
        self.state.lock().unwrap().config.clone()
    }

    pub async fn status(&self, state: &str, label: &str, message: String, goals: usize, errors: usize, seconds: f64) {
        self.client
            .send_notification::<StatusNotification>(StatusParams {
                state: state.into(),
                label: label.into(),
                message,
                goals,
                errors,
                seconds,
            })
            .await;
    }

    /// Asks the client to ask for the lenses again. In a task of its own, which nothing aborts:
    /// tower-lsp panics on the answer to a request whose sender is gone, and a new proof aborts the
    /// task of the one before.
    pub fn refresh_lenses(&self) {
        let client = self.client.clone();
        tokio::spawn(async move {
            let _ = client.code_lens_refresh().await;
        });
    }

    /// Publishes all that is known of these files: a file can be in two crates, and each has its say.
    pub async fn publish(&self, files: HashSet<PathBuf>) {
        let batches: Vec<(PathBuf, Vec<Diagnostic>)> = {
            let st = self.state.lock().unwrap();
            let lines = Buffers(&st.docs);
            let of = |file: &PathBuf| {
                let mut seen = HashSet::new();
                let crates = st.crates.values().flat_map(|cs| cs.diagnostics()).filter(|d| d.path == *file);
                let all = crates.chain(st.lint.get(file).into_iter().flatten()).filter(|d| seen.insert((d.range, d.message.clone())));
                all.map(|d| to_lsp(d, &lines)).chain(st.native.diagnostics(file)).collect()
            };
            files.iter().map(|f| (f.clone(), of(f))).collect()
        };
        for (path, diags) in batches {
            if let Ok(uri) = Url::from_file_path(&path) {
                self.client.publish_diagnostics(uri, diags, None).await;
            }
        }
    }

    /// Runs the static lint rules on an open file and publishes its problems.
    async fn lint_file(&self, path: &Path) {
        {
            let mut st = self.state.lock().unwrap();
            if !st.config.lint || !path.extension().is_some_and(|e| e == "rt") {
                return;
            }
            let Some(text) = st.docs.get(path).cloned() else { return };
            let facts = match Crate::locate(path) {
                Some(k) if k.root_file != path => {
                    let open = st.docs.get(&k.root_file).cloned();
                    st.index.load(&k.root_file, open.as_deref()).map(|p| lint::CrateFacts::of_root(&p.outline)).unwrap_or_default()
                }
                _ => lint::CrateFacts::default(),
            };
            let found = lint::lint_source(path, &text, &facts);
            st.lint.insert(path.to_path_buf(), found);
        }
        self.publish(HashSet::from([path.to_path_buf()])).await;
    }

    /// The crate's files, with the editor's text where a file is open.
    fn crate_files(st: &State, krate: &Crate) -> Vec<(PathBuf, Option<String>)> {
        krate.source_files().into_iter().map(|p| { let t = st.docs.get(&p).cloned(); (p, t) }).collect()
    }

    /// The compiler's names of a file's functions, by where each function's name starts.
    fn names_of(st: &mut State, path: &Path) -> HashMap<usize, String> {
        let module = Self::module_of(st, path);
        let open = st.docs.get(path).cloned();
        match st.index.load(path, open.as_deref()) {
            Some(p) => names::functions(&p.outline, &module).into_iter().map(|f| (f.item.name_span.start, f.compiler)).collect(),
            None => HashMap::new(),
        }
    }

    /// Takes the client's settings, and what to tell the user of wrong ones.
    fn configure(&self, value: &Value) -> (Config, Vec<String>) {
        let (new, mut problems) = Config::read(value);
        let mut st = self.state.lock().unwrap();
        problems.retain(|p| st.wrong.insert(p.clone()));
        (std::mem::replace(&mut st.config, new), problems)
    }

    /// The items that a name at `ws` may mean, the likeliest first, and how many of them to show:
    /// one if the receiver's type is known. The crate comes first, then Rattle's library.
    fn meanings(st: &mut State, path: &Path, text: &str, ws: usize, word: &str, kinds: &[ItemKind]) -> (Vec<(PathBuf, Item, Option<String>)>, usize) {
        let krate = Crate::locate(path);
        let mut files = vec![(path.to_path_buf(), Some(text.to_string()))];
        if let Some(k) = &krate {
            files.extend(Self::crate_files(st, k).into_iter().filter(|(p, _)| p != path));
        }
        // A method call prefers methods; anything else prefers this file's own item.
        let is_method = text[..ws].ends_with('.');
        let mut holder = Cursor::holder_at(text, ws);
        if holder.is_none() {
            // `self.field.method()`: the field's type is in the crate.
            let cursor = Cursor::new(&text[..ws]);
            if let Place::Member { ty: Some(ty) } = &cursor.place {
                if let (Some(field), Some(me)) = (ty.strip_prefix("self."), cursor.self_type()) {
                    for (p, t) in &files {
                        st.index.load(p, t.as_deref());
                    }
                    holder = complete::field_type(&st.index, &files, &me, field).and_then(|t| signature::type_name(&t));
                }
            }
        }
        let mut found: Vec<(PathBuf, Item, Option<String>)> = st.index.find(&files, word, kinds).into_iter().map(|f| (f.path, f.item.clone(), f.parent)).collect();
        let mut from_library = false;
        if found.is_empty() {
            let root = krate.as_ref().and_then(|k| k.rattle_root());
            let lib: Vec<(PathBuf, Option<String>)> = st.index.library_files(root.as_deref()).into_iter().map(|p| (p, None)).collect();
            found = st.index.find(&lib, word, &[ItemKind::Fn]).into_iter().map(|f| (f.path, f.item.clone(), f.parent)).collect();
            from_library = true;
        }
        // Rank: the item under the cursor; for a method, one on the receiver's declared type; then
        // methods over free functions, plain `pub` items, and items with a contract.
        let type_matches = |parent: &Option<String>| match (&holder, parent) {
            (Some(t), Some(p)) => impl_target(p).is_some_and(|target| complete::has_methods_of(t, &target)),
            _ => false,
        };
        found.sort_by_key(|(p, item, parent)| {
            (
                !(p == path && item.name_span.start <= ws && ws <= item.name_span.end),
                !type_matches(parent),
                is_method && parent.is_none(),
                !item.signature.starts_with("pub ") || item.signature.starts_with("pub("),
                !item.has_contract(),
            )
        });
        let shown = if found.first().is_some_and(|(_, _, parent)| type_matches(parent)) {
            1
        } else if from_library {
            3
        } else {
            2
        };
        (found, shown)
    }

    /// Formats a file's text with Rattle's formatter, which works on files: through a copy.
    async fn format(&self, path: &Path, text: &str) -> std::result::Result<String, String> {
        if let Some(why) = no_proofs_here() {
            return Err(format!("Rattle's formatter is a Rattle program, so it runs only where proofs do. {why}"));
        }
        let config = self.config();
        let program = match &config.formatter {
            Some(f) => PathBuf::from(f),
            None => {
                let root = Crate::locate(path).and_then(|k| k.rattle_root()).ok_or("Rattle's formatter comes with a Rattle checkout, and this file's Bazel module names none. The setting `rattle.formatter` takes a path to `rattle_format`.")?;
                let (program, build) = project::formatter(&root, &config.bazel, &config.bazel_args);
                if !program.is_file() {
                    // With the compiler built, this takes seconds. Without it, it would start hours of bootstrap.
                    if !root.join("build/rattle").is_file() {
                        return Err(format!("Rattle's formatter needs Rattle's compiler, which isn't built in {}. Rattle's README explains the bootstrap.", root.display()));
                    }
                    self.status("checking", "", "Building Rattle's formatter…".into(), 0, 0, 0.0).await;
                    self.client.log_message(MessageType::INFO, format!("rattle-ls: {} (in {})", build.display(), build.cwd.display())).await;
                    let built = run(&build, config.niceness, config.timeout_secs).await;
                    self.status("idle", "", "rattle-ls is running.".into(), 0, 0, 0.0).await;
                    let log = built.map_err(|e| format!("could not run {}: {e}", build.program))?.tail();
                    if !program.is_file() {
                        return Err(format!("{} made no formatter:\n{log}", build.display()));
                    }
                }
                program
            }
        };
        let folder = scratch::new().map_err(|e| e.to_string())?;
        // The copy keeps the extension, by which the formatter knows its language.
        let copy = folder.path().join("file").with_extension(path.extension().unwrap_or("rt".as_ref()));
        std::fs::write(&copy, text).map_err(|e| e.to_string())?;
        let cmd = project::Command { program: program.display().to_string(), args: vec![copy.display().to_string()], cwd: folder.path().to_path_buf() };
        let done = run(&cmd, 0, 30).await;
        let formatted = std::fs::read_to_string(&copy);
        let done = done.map_err(|e| format!("could not run {}: {e}", program.display()))?;
        if !done.ok {
            return Err(done.both().trim().replace(&copy.display().to_string(), &path.display().to_string()));
        }
        formatted.map_err(|e| e.to_string())
    }
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        if let Some(opts) = params.initialization_options {
            let opts = opts.get("rattle").cloned().unwrap_or(opts);
            // Not a setting: VS Code's extension says that it has the command for this.
            self.state.lock().unwrap().client.parameter_hints = opts.get("parameterHintsCommand").and_then(|v| v.as_bool()).unwrap_or(false);
            self.configure(&opts);
        }
        let watches = params.capabilities.workspace.as_ref().and_then(|w| w.did_change_watched_files).and_then(|w| w.dynamic_registration).unwrap_or(false);
        self.state.lock().unwrap().watches = watches;
        let snippets = params
            .capabilities
            .text_document
            .and_then(|t| t.completion)
            .and_then(|c| c.completion_item)
            .and_then(|i| i.snippet_support)
            .unwrap_or(false);
        self.state.lock().unwrap().client.snippets = snippets;
        Ok(InitializeResult {
            server_info: Some(ServerInfo { name: "rattle-ls".into(), version: Some(env!("CARGO_PKG_VERSION").into()) }),
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Options(TextDocumentSyncOptions {
                    open_close: Some(true),
                    change: Some(TextDocumentSyncKind::FULL),
                    save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions { include_text: Some(false) })),
                    ..Default::default()
                })),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some([".", ":", "[", "\\"].iter().map(|c| c.to_string()).collect()),
                    resolve_provider: Some(true),
                    ..Default::default()
                }),
                signature_help_provider: Some(SignatureHelpOptions {
                    trigger_characters: Some(vec!["(".into(), ",".into()]),
                    ..Default::default()
                }),
                document_formatting_provider: Some(OneOf::Left(self.config().macos_root.is_none())),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                code_lens_provider: Some(CodeLensOptions { resolve_provider: Some(false) }),
                execute_command_provider: Some(ExecuteCommandOptions { commands: vec!["rattle-ls.prove".into()], ..Default::default() }),
                ..Default::default()
            },
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client.log_message(MessageType::INFO, format!("rattle-ls {} ready", env!("CARGO_PKG_VERSION"))).await;
        let (notes, watches) = {
            let st = self.state.lock().unwrap();
            // A client shows nothing before this.
            (st.wrong.iter().cloned().collect::<Vec<_>>(), st.watches)
        };
        for note in notes {
            self.client.show_message(MessageType::WARNING, note).await;
        }
        tokio::spawn(self.clone().keep_looking());
        if watches {
            // Another program can change what a proof rests on, such as `git checkout`.
            let globs = ["**/*.{rt,rs,antt,bzl}", "**/{BUILD,BUILD.bazel,MODULE.bazel,.bazelrc}"];
            let watchers = globs.map(|g| FileSystemWatcher { glob_pattern: GlobPattern::String(g.into()), kind: None }).to_vec();
            let options = serde_json::to_value(DidChangeWatchedFilesRegistrationOptions { watchers }).ok();
            let wanted = Registration { id: "rattle-files".into(), method: "workspace/didChangeWatchedFiles".into(), register_options: options };
            let client = self.client.clone();
            tokio::spawn(async move {
                let _ = client.register_capability(vec![wanted]).await;
            });
        }
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        if self.config().macos_root.is_some() {
            for change in params.changes {
                if let Some(path) = path_of(&change.uri) {
                    self.native_disk_change(&path).await;
                }
            }
            return;
        }
        self.retell(None).await;
    }

    async fn shutdown(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.native.stop();
        for ps in st.packages.values_mut() {
            ps.stop();
        }
        for cs in st.crates.values_mut() {
            cs.stop_checking();
        }
        Ok(())
    }

    async fn did_change_configuration(&self, params: DidChangeConfigurationParams) {
        let value = params.settings.get("rattle").cloned().unwrap_or(params.settings);
        let (old, problems) = self.configure(&value);
        let new = self.config();
        if old.macos_root != new.macos_root || old.macos_python != new.macos_python
            || (new.macos_root.is_some() && (old.proof_on_save != new.proof_on_save || old.check_on_change != new.check_on_change)) {
            self.native_reload().await;
        }
        for problem in problems {
            self.client.show_message(MessageType::WARNING, problem).await;
        }
        // What a setting turns off goes away at once, and what it turns on comes back.
        let (open, files, lens_changed, bazel_changed) = {
            let mut st = self.state.lock().unwrap();
            let mut files = HashSet::new();
            if !st.config.lint {
                files.extend(st.lint.drain().map(|(f, _)| f));
            }
            if !st.config.check_on_change {
                files.extend(st.crates.values_mut().flat_map(|cs| cs.stop_checking()));
            }
            let again = st.config.lint != old.lint || st.config.check_on_change != old.check_on_change;
            let open: Vec<PathBuf> = if again { st.docs.keys().cloned().collect() } else { Vec::new() };
            (open, files, st.config.code_lens != old.code_lens, (&st.config.bazel, &st.config.bazel_args) != (&old.bazel, &old.bazel_args))
        };
        self.publish(files).await;
        if bazel_changed {
            self.forget_proofs().await;
        }
        for path in open {
            self.lint_file(&path).await;
            self.schedule_check(&path);
        }
        if lens_changed {
            self.refresh_lenses();
        }
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let Some(path) = path_of(&params.text_document.uri) else { return };
        self.state.lock().unwrap().docs.insert(path.clone(), params.text_document.text);
        if self.config().macos_root.is_some() {
            self.native_check(&path, crate::macos::Trigger::Open).await;
        }
        self.lint_file(&path).await;
        self.schedule_check(&path);
        self.retell(Some(&path)).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let Some(path) = path_of(&params.text_document.uri) else { return };
        if let Some(change) = params.content_changes.into_iter().last() {
            self.state.lock().unwrap().docs.insert(path.clone(), change.text);
        }
        if self.config().macos_root.is_some() {
            self.native_check(&path, crate::macos::Trigger::Edit).await;
        }
        self.lint_file(&path).await;
        self.schedule_check(&path);
        self.retell(Some(&path)).await;
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let Some(path) = path_of(&params.text_document.uri) else { return };
        if self.config().proof_on_save {
            self.prove(&path, Ask::All, false).await;
        } else {
            // No new proof, so what the edit took away from the last one has to go.
            self.retell(None).await;
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let Some(path) = path_of(&params.text_document.uri) else { return };
        {
            let mut st = self.state.lock().unwrap();
            st.docs.remove(&path);
            st.lint.remove(&path);
            st.index.forget_editor_text(&path);
        }
        if self.config().macos_root.is_some() {
            self.native_check(&path, crate::macos::Trigger::Close).await;
        }
        self.publish(HashSet::from([path.clone()])).await;
        self.retell(Some(&path)).await;
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(path) = path_of(&uri).filter(|p| is_source(p)) else { return Ok(None) };
        let mut st = self.state.lock().unwrap();
        let Some(text) = st.docs.get(&path).cloned().or_else(|| std::fs::read_to_string(&path).ok()) else { return Ok(None) };
        let idx = LineIndex::new(&text);
        let offset = idx.offset(&text, pos);
        let Some((ws, we, word)) = word_at(&text, offset) else { return Ok(None) };
        let word = word.to_string();
        let kinds = [ItemKind::Fn, ItemKind::Struct, ItemKind::Enum, ItemKind::Trait, ItemKind::GhostMember, ItemKind::Const, ItemKind::Static, ItemKind::Macro];
        let (found, shown) = Self::meanings(&mut st, &path, &text, ws, &word, &kinds);
        if found.is_empty() {
            return Ok(None);
        }
        let package = Package::of(&path);
        let total = found.len();
        let mut parts = Vec::new();
        for (p, item, parent) in found.iter().take(shown) {
            let status = match &package {
                Some(k) if item.kind == ItemKind::Fn && p.starts_with(&k.dir) => {
                    let names = Self::names_of(&mut st, p);
                    let title = names.get(&item.name_span.start).map(|n| Self::title(&st, k, p, n, &Now::new(&st.docs)).0);
                    title.filter(|t| t != "▶ prove").map(|t| t.trim_start_matches("▶ ").to_string())
                }
                _ => None,
            };
            parts.push(hover_markdown(item, parent.as_deref(), p, status));
        }
        let mut md = parts.join("\n---\n\n");
        if total > shown {
            md.push_str(&format!("\n_and {} more named `{word}`_\n", total - shown));
        }
        Ok(Some(Hover {
            contents: HoverContents::Markup(MarkupContent { kind: MarkupKind::Markdown, value: md }),
            range: Some(idx.range(&text, ws, we)),
        }))
    }

    async fn goto_definition(&self, params: GotoDefinitionParams) -> Result<Option<GotoDefinitionResponse>> {
        let uri = params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(path) = path_of(&uri).filter(|p| is_source(p)) else { return Ok(None) };
        let mut st = self.state.lock().unwrap();
        let Some(text) = st.docs.get(&path).cloned().or_else(|| std::fs::read_to_string(&path).ok()) else { return Ok(None) };
        let idx = LineIndex::new(&text);
        let offset = idx.offset(&text, pos);
        let Some((ws, we, word)) = word_at(&text, offset) else { return Ok(None) };
        let word = word.to_string();
        let krate = Crate::locate(&path);
        let mut files = vec![(path.clone(), Some(text.clone()))];
        if let Some(k) = &krate {
            files.extend(Self::crate_files(&st, k).into_iter().filter(|(p, _)| p != &path));
        }
        let place = |f: crate::index::Found| (f.path, f.item.name_span.start, f.item.name_span.end);
        let is_member = |k: ItemKind| matches!(k, ItemKind::Field | ItemKind::Variant);
        let mut found: Vec<(PathBuf, usize, usize)> =
            st.index.find(&files, &word, &[]).into_iter().filter(|f| !is_member(f.item.kind) && !matches!(f.item.kind, ItemKind::Use | ItemKind::GhostUse | ItemKind::Impl)).map(place).collect();
        // A field, unless it is called: then it is a method, of the library if not of the crate.
        if found.is_empty() && (!text[we..].starts_with('(') || !text[..ws].ends_with('.')) {
            found = st.index.find(&files, &word, &[ItemKind::Field, ItemKind::Variant]).into_iter().map(place).collect();
        }
        if found.is_empty() {
            if let Some(root) = krate.as_ref().and_then(|k| k.rattle_root()) {
                let lib: Vec<(PathBuf, Option<String>)> = st.index.library_files(Some(&root)).into_iter().map(|p| (p, None)).collect();
                found = st.index.find(&lib, &word, &[ItemKind::Fn, ItemKind::Struct, ItemKind::Enum, ItemKind::Trait]).into_iter().map(|f| (f.path, f.item.name_span.start, f.item.name_span.end)).take(20).collect();
            }
        }
        let mut locations = Vec::new();
        for (p, s, e) in found {
            let open = st_doc(&st.docs, &p);
            let Some(parsed) = st.index.load(&p, open.as_deref()) else { continue };
            let t = &parsed.text;
            let li = LineIndex::new(t);
            if let Ok(u) = Url::from_file_path(&p) {
                locations.push(Location::new(u, li.range(t, s, e)));
            }
        }
        if locations.is_empty() {
            return Ok(None);
        }
        Ok(Some(GotoDefinitionResponse::Array(locations)))
    }

    async fn document_symbol(&self, params: DocumentSymbolParams) -> Result<Option<DocumentSymbolResponse>> {
        let Some(path) = path_of(&params.text_document.uri).filter(|p| is_source(p)) else { return Ok(None) };
        let mut st = self.state.lock().unwrap();
        let open = st.docs.get(&path).cloned();
        let Some(parsed) = st.index.load(&path, open.as_deref()) else { return Ok(None) };
        let idx = LineIndex::new(&parsed.text);
        Ok(Some(DocumentSymbolResponse::Nested(symbols(&parsed.outline.items, &parsed.text, &idx, false))))
    }

    async fn code_lens(&self, params: CodeLensParams) -> Result<Option<Vec<CodeLens>>> {
        if !self.config().code_lens {
            return Ok(None);
        }
        let uri = params.text_document.uri;
        let Some(path) = path_of(&uri).filter(|p| is_source(p)) else { return Ok(None) };
        if self.config().macos_root.is_some() {
            return Ok(Some(vec![self.native_lens(&path, &uri)]));
        }
        let Some(package) = Package::of(&path) else { return Ok(None) };
        if no_proofs_here().is_some() {
            return Ok(None);
        }
        let mut st = self.state.lock().unwrap();
        let names = Self::names_of(&mut st, &path);
        let open = st.docs.get(&path).cloned();
        let (starts, text) = {
            let Some(parsed) = st.index.load(&path, open.as_deref()) else { return Ok(None) };
            let starts: Vec<usize> = parsed.outline.functions().filter(|f| f.body.is_some()).map(|f| f.name_span.start).collect();
            (starts, parsed.text.clone())
        };
        let idx = LineIndex::new(&text);
        let now = Now::new(&st.docs);
        let mut lenses = Vec::new();
        for at in starts {
            let Some(name) = names.get(&at) else { continue };
            let pos = idx.position(&text, at);
            let range = Range::new(Position::new(pos.line, 0), Position::new(pos.line, 0));
            let (title, can_run) = Self::title(&st, &package, &path, name, &now);
            let command = if can_run { "rattle-ls.prove".into() } else { String::new() };
            lenses.push(CodeLens {
                range,
                command: Some(Command { title, command, arguments: Some(vec![Value::String(uri.to_string()), Value::String(name.clone())]) }),
                data: None,
            });
        }
        Ok(Some(lenses))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let at = params.text_document_position;
        let Some(path) = path_of(&at.text_document.uri) else { return Ok(None) };
        let trigger = params.context.and_then(|c| c.trigger_character);
        let mut st = self.state.lock().unwrap();
        let Some(text) = st.docs.get(&path).cloned() else { return Ok(None) };
        let offset = LineIndex::new(&text).offset(&text, at.position);
        if !is_source(&path) {
            return Ok(complete::symbol_items(&text, offset).map(CompletionResponse::Array));
        }
        // A trigger character that means something else here: `a[`, `x: `.
        let place = Cursor::new(&text[..offset]).place;
        let fits = match trigger.as_deref() {
            Some(":") => matches!(place, Place::Path(_) | Place::Use(_)),
            Some("[") => matches!(place, Place::Attribute { .. }),
            Some(".") => matches!(place, Place::Member { .. } | Place::Antt { .. }),
            Some("\\") => matches!(place, Place::Antt { .. }),
            _ => true,
        };
        if !fits {
            return Ok(None);
        }
        let krate = Crate::locate(&path);
        let mut files = vec![(path.clone(), Some(text.clone()))];
        if let Some(k) = &krate {
            files.extend(Self::crate_files(&st, k).into_iter().filter(|(p, _)| *p != path));
        }
        let req = complete::Request { path: &path, text: &text, offset, krate: krate.as_ref(), files: &files, client: st.client };
        Ok(Some(complete::complete(&mut st.index, &req)))
    }

    async fn completion_resolve(&self, mut item: CompletionItem) -> Result<CompletionItem> {
        let Some(data) = &item.data else { return Ok(item) };
        let (Some(file), Some(at)) = (data["file"].as_str().map(PathBuf::from), data["at"].as_u64()) else { return Ok(item) };
        let st = self.state.lock().unwrap();
        let found = st.index.peek(&file).and_then(|p| {
            let mut parent = None;
            let all = p.outline.walk();
            let item = all.iter().find(|i| i.name_span.start == at as usize && i.name_span.end > i.name_span.start)?;
            for holder in all.iter().filter(|h| matches!(h.kind, ItemKind::Impl | ItemKind::Trait)) {
                if holder.children.iter().any(|c| std::ptr::eq(c, *item)) {
                    parent = Some(holder.name.as_str());
                }
            }
            Some(hover_markdown(item, parent, &file, None))
        });
        if let Some(value) = found {
            // The documentation has the signature already.
            item.detail = None;
            item.documentation = Some(Documentation::MarkupContent(MarkupContent { kind: MarkupKind::Markdown, value }));
        }
        Ok(item)
    }

    async fn signature_help(&self, params: SignatureHelpParams) -> Result<Option<SignatureHelp>> {
        let at = params.text_document_position_params;
        let Some(path) = path_of(&at.text_document.uri).filter(|p| is_source(p)) else { return Ok(None) };
        let mut st = self.state.lock().unwrap();
        let Some(text) = st.docs.get(&path).cloned() else { return Ok(None) };
        let offset = LineIndex::new(&text).offset(&text, at.position);
        let cursor = Cursor::new(&text[..offset]);
        if matches!(cursor.place, Place::Antt { .. } | Place::Clause { .. } | Place::Attribute { .. }) {
            return Ok(None);
        }
        let Some(call) = cursor.call() else { return Ok(None) };
        let (found, shown) = Self::meanings(&mut st, &path, &text, call.start, &call.name, &[ItemKind::Fn]);
        let mut signatures = Vec::new();
        for (_, item, parent) in found.iter().take(shown) {
            let mut all = signature::params(&item.signature);
            if call.is_method {
                all.retain(|p| !p.is_self());
            }
            let utf16 = |byte: usize| item.signature[..byte].chars().map(|c| c.len_utf16() as u32).sum::<u32>();
            let docs = contract_markdown(item, parent.as_deref());
            signatures.push(SignatureInformation {
                label: item.signature.clone(),
                documentation: (!docs.is_empty()).then_some(Documentation::MarkupContent(MarkupContent { kind: MarkupKind::Markdown, value: docs })),
                active_parameter: (call.argument < all.len()).then_some(call.argument as u32),
                parameters: Some(all.iter().map(|p| ParameterInformation { label: ParameterLabel::LabelOffsets([utf16(p.start), utf16(p.end)]), documentation: None }).collect()),
            });
        }
        if signatures.is_empty() {
            return Ok(None);
        }
        Ok(Some(SignatureHelp { signatures, active_signature: Some(0), active_parameter: Some(call.argument as u32) }))
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let Some(path) = path_of(&params.text_document.uri).filter(|p| is_source(p)) else { return Ok(None) };
        let Some(text) = self.state.lock().unwrap().docs.get(&path).cloned() else { return Ok(None) };
        match self.format(&path, &text).await {
            Ok(formatted) => Ok(Some(line_edits(&text, &formatted))),
            Err(why) => {
                // Not an error to the editor, which may format on each save: a syntax error is
                // already underlined, and the rest is told once.
                self.client.log_message(MessageType::WARNING, format!("rattle-ls: not formatted: {why}")).await;
                let is_syntax = why.contains("syntax error");
                if !is_syntax && self.state.lock().unwrap().told.insert("formatter") {
                    self.client.show_message(MessageType::INFO, why).await;
                }
                Ok(None)
            }
        }
    }

    async fn execute_command(&self, params: ExecuteCommandParams) -> Result<Option<Value>> {
        if params.command == "rattle-ls.prove" || params.command == "rattle.prove" {
            let uri = params.arguments.first().and_then(|a| a.as_str()).and_then(|u| Url::parse(u).ok());
            let function = params.arguments.get(1).and_then(|a| a.as_str()).map(|f| Ask::Function(f.to_string()));
            if let Some(path) = uri.as_ref().and_then(path_of) {
                self.prove(&path, function.unwrap_or(Ask::All), true).await;
            }
        }
        Ok(None)
    }
}

/// What a caller must show and gets, for signature help.
fn contract_markdown(item: &Item, parent: Option<&str>) -> String {
    let mut md = String::new();
    let clauses: Vec<String> = item.contract_clauses().filter(|c| c.keyword != "spec").map(|c| c.display()).collect();
    if !clauses.is_empty() {
        md.push_str(&format!("```rattle\n{}\n```\n", clauses.join("\n")));
    }
    if let Some(p) = parent {
        md.push_str(&format!("_in `{p}`_\n\n"));
    }
    md.push_str(&item.docs.iter().take_while(|l| !l.trim().is_empty()).cloned().collect::<Vec<_>>().join("\n"));
    md
}

/// One edit for the lines that changed, so that the rest keeps its folds, cursor and marks.
fn line_edits(old: &str, new: &str) -> Vec<TextEdit> {
    if old == new {
        return Vec::new();
    }
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let start: usize = a[..head].iter().map(|l| l.len()).sum();
    let end: usize = old.len() - a[a.len() - tail..].iter().map(|l| l.len()).sum::<usize>();
    let idx = LineIndex::new(old);
    vec![TextEdit { range: idx.range(old, start, end), new_text: b[head..b.len() - tail].concat() }]
}

fn st_doc(docs: &HashMap<PathBuf, String>, p: &Path) -> Option<String> {
    docs.get(p).cloned()
}
