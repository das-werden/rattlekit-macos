use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rattlekit_core::compiler::{self, Severity};
use rattlekit_core::diagnostics::{self, FileDiagnostic, Lines};
use rattlekit_core::lint;
use rattlekit_core::outline::{Item, ItemKind};
use rattlekit_core::project::{self, Crate, FastCheck, ProofMode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::notification::Notification;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::index::Index;
use crate::text::{char_to_utf16, word_at, LineIndex};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// The Bazel (or Bazelisk) command.
    pub bazel: String,
    /// `dev` for `bazel run //pkg:name.dev`, `build` for `bazel build //pkg:name`.
    pub proof_mode: String,
    pub proof_on_save: bool,
    /// Run `rattle build --unproved` on a copy as you type.
    pub check_on_change: bool,
    /// The `rattle` compiler, for the check as you type. Found under the Rattle module by default.
    pub compiler: Option<String>,
    /// Extra arguments for Bazel, like `--config=ci`.
    pub bazel_args: Vec<String>,
    /// Run checks under `nice -n N` when above 0.
    pub niceness: i32,
    pub timeout_secs: u64,
    pub code_lens: bool,
    /// Run rattle-lint's static rules on open files.
    pub lint: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bazel: "bazel".into(),
            proof_mode: "dev".into(),
            proof_on_save: true,
            check_on_change: true,
            compiler: None,
            bazel_args: Vec::new(),
            niceness: 0,
            timeout_secs: 900,
            code_lens: true,
            lint: true,
        }
    }
}

/// `rattle/status`: what the server is doing, for a status bar.
pub enum StatusNotification {}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusParams {
    /// `proving`, `checking`, `proved`, `failed`, `error`, `idle`.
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

#[derive(Clone, Default)]
struct Finished {
    passed: bool,
    /// Open goals per function.
    failing: HashMap<String, usize>,
    compile_errors: usize,
    mode: String,
}

#[derive(Default)]
struct CrateState {
    proof_running: bool,
    proof_generation: u64,
    proof_task: Option<tokio::task::JoinHandle<()>>,
    finished: Option<Finished>,
    proof_diags: Vec<FileDiagnostic>,
    check_generation: u64,
    check_diags: Vec<FileDiagnostic>,
    published: HashSet<PathBuf>,
}

#[derive(Default)]
struct State {
    docs: HashMap<PathBuf, String>,
    config: Config,
    crates: HashMap<String, CrateState>,
    index: Index,
    /// rattle-lint's findings per open file, with the label of its crate.
    lint: HashMap<PathBuf, (String, Vec<FileDiagnostic>)>,
}

#[derive(Clone)]
pub struct Backend {
    client: Client,
    state: Arc<Mutex<State>>,
}

struct Buffers<'a>(&'a HashMap<PathBuf, String>);

impl Lines for Buffers<'_> {
    fn line(&self, path: &Path, line: u32) -> Option<String> {
        match self.0.get(path) {
            Some(text) => text.lines().nth(line as usize).map(|s| s.to_string()),
            None => diagnostics::Disk.line(path, line),
        }
    }
}

fn path_of(uri: &Url) -> Option<PathBuf> {
    let p = uri.to_file_path().ok()?;
    Some(std::fs::canonicalize(&p).unwrap_or(p))
}

fn severity(s: Severity) -> DiagnosticSeverity {
    match s {
        Severity::Error => DiagnosticSeverity::ERROR,
        Severity::Warning => DiagnosticSeverity::WARNING,
        Severity::Note => DiagnosticSeverity::INFORMATION,
    }
}

fn lsp_range(lines: &dyn Lines, path: &Path, r: &diagnostics::Range) -> Range {
    let conv = |line: u32, col: u32| {
        let text = lines.line(path, line).unwrap_or_default();
        Position::new(line, char_to_utf16(&text, col))
    };
    Range::new(conv(r.start_line, r.start_col), conv(r.end_line, r.end_col))
}

fn to_lsp(d: &FileDiagnostic, lines: &dyn Lines) -> Diagnostic {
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
        ItemKind::GhostUse | ItemKind::Use | ItemKind::ExternCrate => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receiver_types() {
        let text = "fn grow(v: &mut Vec<u8>, s: &'a str) {\n    v.push(1);\n    let q: std::collections::VecDeque<u8> = x;\n    q.push_back(2);\n}";
        let at = |needle: &str| text.find(needle).unwrap() + needle.find('.').unwrap() + 1;
        assert_eq!(receiver_type(text, at("v.push")).as_deref(), Some("Vec"));
        assert_eq!(receiver_type(text, at("q.push_back")).as_deref(), Some("VecDeque"));
        assert_eq!(impl_target("impl Vec<T, A>").as_deref(), Some("Vec"));
        assert_eq!(impl_target("impl ExactSizeIterator for Box<I, A>").as_deref(), Some("Box"));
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
    if let Some(name) = path.file_name() {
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

    /// `rattle/prove` with `{ "uri": ".." }`: run the proof check now.
    pub async fn prove_request(&self, params: Value) -> Result<Value> {
        let uri = params.get("uri").and_then(|u| u.as_str()).and_then(|u| Url::parse(u).ok());
        if let Some(path) = uri.as_ref().and_then(path_of) {
            self.start_proof(&path);
            return Ok(Value::Bool(true));
        }
        Ok(Value::Bool(false))
    }

    fn config(&self) -> Config {
        self.state.lock().unwrap().config.clone()
    }

    async fn status(&self, state: &str, label: &str, message: String, goals: usize, errors: usize, seconds: f64) {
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

    async fn publish(&self, label: &str) {
        let batches: Vec<(PathBuf, Vec<Diagnostic>)> = {
            let mut st = self.state.lock().unwrap();
            let State { docs, crates, lint, .. } = &mut *st;
            let Some(cs) = crates.get_mut(label) else { return };
            let lines = Buffers(docs);
            let mut by_file: HashMap<PathBuf, Vec<Diagnostic>> = HashMap::new();
            let mut seen = HashSet::new();
            let linted = lint.values().filter(|(l, _)| l == label).flat_map(|(_, d)| d.iter());
            for d in cs.check_diags.iter().chain(cs.proof_diags.iter()).chain(linted) {
                let key = (d.path.clone(), d.range, d.message.clone());
                if !seen.insert(key) {
                    continue;
                }
                by_file.entry(d.path.clone()).or_default().push(to_lsp(d, &lines));
            }
            for p in cs.published.iter() {
                by_file.entry(p.clone()).or_default();
            }
            cs.published = by_file.iter().filter(|(_, v)| !v.is_empty()).map(|(p, _)| p.clone()).collect();
            by_file.into_iter().collect()
        };
        for (path, diags) in batches {
            if let Ok(uri) = Url::from_file_path(&path) {
                self.client.publish_diagnostics(uri, diags, None).await;
            }
        }
    }

    fn start_proof(&self, path: &Path) {
        let Some(krate) = Crate::locate(path) else { return };
        let label = krate.label();
        let this = self.clone();
        let mut st = self.state.lock().unwrap();
        let cs = st.crates.entry(label.clone()).or_default();
        cs.proof_generation += 1;
        let generation = cs.proof_generation;
        if let Some(task) = cs.proof_task.take() {
            task.abort();
        }
        cs.proof_running = true;
        cs.proof_task = Some(tokio::spawn(async move { this.run_proof(krate, generation).await }));
    }

    async fn run_proof(&self, krate: Crate, generation: u64) {
        let config = self.config();
        let label = krate.label();
        let mode = if config.proof_mode == "build" { ProofMode::Build } else { ProofMode::Dev };
        let cmd = project::proof_command(&krate, &mode, &config.bazel, &config.bazel_args);
        let mode_name = if mode == ProofMode::Build || krate.rule.unproved { "build" } else { "trial" };
        self.status("proving", &label, format!("Proving {label}…"), 0, 0, 0.0).await;
        let _ = self.client.code_lens_refresh().await;
        self.client.log_message(MessageType::INFO, format!("rattle-ls: {} (in {})", cmd.display(), cmd.cwd.display())).await;
        let started = Instant::now();
        let output = run(&cmd, config.niceness, config.timeout_secs).await;
        let seconds = started.elapsed().as_secs_f64();
        let (text, ok) = match output {
            Ok(o) => o,
            Err(e) => {
                self.client.log_message(MessageType::ERROR, format!("rattle-ls: could not run {}: {e}", cmd.program)).await;
                self.status("error", &label, format!("Could not run {}: {e}", cmd.program), 0, 0, seconds).await;
                let mut st = self.state.lock().unwrap();
                if let Some(cs) = st.crates.get_mut(&label) {
                    if cs.proof_generation == generation {
                        cs.proof_running = false;
                    }
                }
                return;
            }
        };
        let report = compiler::parse(&text);
        let map = diagnostics::path_mapper(krate.module_root.clone(), None);
        let (goals, errors) = {
            let mut st = self.state.lock().unwrap();
            let State { docs, crates, .. } = &mut *st;
            let Some(cs) = crates.get_mut(&label) else { return };
            if cs.proof_generation != generation {
                return;
            }
            let diags = diagnostics::from_report(&report, &map, &Buffers(docs));
            let mut finished = Finished { passed: report.passed || (ok && report.messages.is_empty()), mode: mode_name.into(), ..Default::default() };
            for m in &report.messages {
                if let (Some(f), true) = (&m.function, m.has_goals()) {
                    *finished.failing.entry(f.clone()).or_default() += m.goals.len();
                } else if m.severity == Severity::Error {
                    finished.compile_errors += 1;
                }
            }
            let goals = finished.failing.values().sum::<usize>();
            let errors = finished.compile_errors;
            cs.proof_diags = diags;
            cs.finished = Some(finished);
            cs.proof_running = false;
            (goals, errors)
        };
        if !ok && report.messages.is_empty() {
            let tail: Vec<&str> = text.lines().rev().take(15).collect::<Vec<_>>().into_iter().rev().collect();
            self.client.log_message(MessageType::WARNING, format!("rattle-ls: {} failed with no message that it understands:\n{}", cmd.display(), tail.join("\n"))).await;
        }
        self.publish(&label).await;
        let _ = self.client.code_lens_refresh().await;
        let (state, message) = if goals > 0 {
            ("failed", format!("{goals} goal{} not proved in {label}", if goals == 1 { "" } else { "s" }))
        } else if errors > 0 {
            ("failed", format!("{errors} error{} in {label}", if errors == 1 { "" } else { "s" }))
        } else if ok {
            ("proved", format!("{label} proved ({mode_name}, {seconds:.1} s)"))
        } else {
            ("error", format!("{} failed; see the output", cmd.display()))
        };
        self.status(state, &label, message, goals, errors, seconds).await;
    }

    fn schedule_check(&self, path: &Path) {
        let config = self.config();
        if !config.check_on_change {
            return;
        }
        let Some(krate) = Crate::locate(path) else { return };
        let Some(fast) = FastCheck::find(&krate, config.compiler.as_deref().map(Path::new)) else { return };
        let label = krate.label();
        let generation = {
            let mut st = self.state.lock().unwrap();
            let cs = st.crates.entry(label.clone()).or_default();
            cs.check_generation += 1;
            cs.check_generation
        };
        let this = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            this.run_check(krate, fast, generation).await;
        });
    }

    async fn run_check(&self, krate: Crate, fast: FastCheck, generation: u64) {
        let label = krate.label();
        let config = self.config();
        // A copy of src/ with the editor's buffers over it.
        let dir = std::env::temp_dir().join(format!("rattle-ls-{}", std::process::id())).join(format!("{}-{generation}", krate.rule.name));
        let src = krate.package.join("src");
        let copy_src = dir.join("src");
        {
            let st = self.state.lock().unwrap();
            if st.crates.get(&label).map(|c| c.check_generation) != Some(generation) {
                return;
            }
            for file in krate.source_files() {
                let Ok(rel) = file.strip_prefix(&src) else { continue };
                let to = copy_src.join(rel);
                let _ = std::fs::create_dir_all(to.parent().unwrap());
                let text = st.docs.get(&file).cloned().or_else(|| std::fs::read_to_string(&file).ok()).unwrap_or_default();
                let _ = std::fs::write(&to, text);
            }
        }
        let Ok(root_rel) = krate.root_file.strip_prefix(&src) else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let cmd = fast.command(&krate, &copy_src.join(root_rel), &dir.join("out"));
        let output = run(&cmd, config.niceness, 120).await;
        let _ = std::fs::remove_dir_all(&dir);
        let Ok((text, _)) = output else { return };
        let report = compiler::parse(&text);
        let map = diagnostics::path_mapper(krate.module_root.clone(), Some((copy_src.clone(), src.clone())));
        {
            let mut st = self.state.lock().unwrap();
            let State { docs, crates, .. } = &mut *st;
            let Some(cs) = crates.get_mut(&label) else { return };
            if cs.check_generation != generation {
                return;
            }
            cs.check_diags = diagnostics::from_report(&report, &map, &Buffers(docs));
        }
        self.publish(&label).await;
    }

    /// Runs the static lint rules on an open file and publishes its crate's diagnostics.
    async fn lint_file(&self, path: &Path) {
        let label = {
            let mut st = self.state.lock().unwrap();
            if !st.config.lint || !path.extension().is_some_and(|e| e == "rt") {
                return;
            }
            let Some(text) = st.docs.get(path).cloned() else { return };
            let krate = Crate::locate(path);
            let label = krate.as_ref().map(|k| k.label()).unwrap_or_else(|| format!("file:{}", path.display()));
            let facts = match &krate {
                Some(k) if k.root_file != path => {
                    let open = st.docs.get(&k.root_file).cloned();
                    st.index.load(&k.root_file, open.as_deref()).map(|p| lint::CrateFacts::of_root(&p.outline)).unwrap_or_default()
                }
                _ => lint::CrateFacts::default(),
            };
            let found = lint::lint_source(path, &text, &facts);
            st.lint.insert(path.to_path_buf(), (label.clone(), found));
            st.crates.entry(label.clone()).or_default();
            label
        };
        self.publish(&label).await;
    }

    /// The crate's files, with the editor's text where a file is open.
    fn crate_files(st: &State, krate: &Crate) -> Vec<(PathBuf, Option<String>)> {
        krate.source_files().into_iter().map(|p| { let t = st.docs.get(&p).cloned(); (p, t) }).collect()
    }

    fn fn_status(st: &State, label: &str, name: &str) -> Option<String> {
        let cs = st.crates.get(label)?;
        if cs.proof_running {
            return Some("proving…".into());
        }
        let f = cs.finished.as_ref()?;
        if let Some(n) = f.failing.get(name) {
            return Some(format!("✗ {n} goal{} not proved", if *n == 1 { "" } else { "s" }));
        }
        if f.compile_errors > 0 {
            return None;
        }
        if f.passed || !f.failing.is_empty() {
            return Some(if f.mode == "build" { "✓ proved".into() } else { "✓ proved (trial)".into() });
        }
        None
    }
}

async fn run(cmd: &project::Command, niceness: i32, timeout_secs: u64) -> std::io::Result<(String, bool)> {
    let mut c = if niceness > 0 {
        let mut c = tokio::process::Command::new("nice");
        c.arg("-n").arg(niceness.to_string()).arg(&cmd.program);
        c
    } else {
        tokio::process::Command::new(&cmd.program)
    };
    c.args(&cmd.args)
        .current_dir(&cmd.cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let child = c.spawn()?;
    let out = match tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output()).await {
        Ok(r) => r?,
        Err(_) => return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("timed out after {timeout_secs} s"))),
    };
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok((text, out.status.success()))
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        if let Some(opts) = params.initialization_options {
            let opts = opts.get("rattle").cloned().unwrap_or(opts);
            if let Ok(c) = serde_json::from_value::<Config>(opts) {
                self.state.lock().unwrap().config = c;
            }
        }
        Ok(InitializeResult {
            server_info: Some(ServerInfo { name: "rattle-ls".into(), version: Some(env!("CARGO_PKG_VERSION").into()) }),
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Options(TextDocumentSyncOptions {
                    open_close: Some(true),
                    change: Some(TextDocumentSyncKind::FULL),
                    save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions { include_text: Some(false) })),
                    ..Default::default()
                })),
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
    }

    async fn shutdown(&self) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        for cs in st.crates.values_mut() {
            if let Some(t) = cs.proof_task.take() {
                t.abort();
            }
        }
        Ok(())
    }

    async fn did_change_configuration(&self, params: DidChangeConfigurationParams) {
        let value = params.settings.get("rattle").cloned().unwrap_or(params.settings);
        if let Ok(c) = serde_json::from_value::<Config>(value) {
            self.state.lock().unwrap().config = c;
        }
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let Some(path) = path_of(&params.text_document.uri) else { return };
        self.state.lock().unwrap().docs.insert(path.clone(), params.text_document.text);
        self.lint_file(&path).await;
        self.schedule_check(&path);
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let Some(path) = path_of(&params.text_document.uri) else { return };
        if let Some(change) = params.content_changes.into_iter().last() {
            self.state.lock().unwrap().docs.insert(path.clone(), change.text);
        }
        self.lint_file(&path).await;
        self.schedule_check(&path);
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let Some(path) = path_of(&params.text_document.uri) else { return };
        if self.config().proof_on_save {
            self.start_proof(&path);
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let Some(path) = path_of(&params.text_document.uri) else { return };
        let mut st = self.state.lock().unwrap();
        st.docs.remove(&path);
        st.lint.remove(&path);
        st.index.forget_editor_text(&path);
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        let Some(path) = path_of(&uri) else { return Ok(None) };
        let mut st = self.state.lock().unwrap();
        let Some(text) = st.docs.get(&path).cloned().or_else(|| std::fs::read_to_string(&path).ok()) else { return Ok(None) };
        let idx = LineIndex::new(&text);
        let offset = idx.offset(&text, pos);
        let Some((ws, we, word)) = word_at(&text, offset) else { return Ok(None) };
        let word = word.to_string();
        let krate = Crate::locate(&path);
        let label = krate.as_ref().map(|k| k.label()).unwrap_or_default();
        let mut files = vec![(path.clone(), Some(text.clone()))];
        if let Some(k) = &krate {
            files.extend(Self::crate_files(&st, k).into_iter().filter(|(p, _)| p != &path));
        }
        let kinds = [ItemKind::Fn, ItemKind::Struct, ItemKind::Enum, ItemKind::Trait, ItemKind::GhostMember, ItemKind::Const, ItemKind::Static, ItemKind::Macro];
        // A method call prefers methods; anything else prefers this file's own item.
        let is_method = text[..ws].ends_with('.');
        let mut found: Vec<(PathBuf, Item, Option<String>)> =
            st.index.find(&files, &word, &kinds).into_iter().map(|f| (f.path, f.item.clone(), f.parent)).collect();
        let mut from_library = false;
        if found.is_empty() {
            if let Some(root) = krate.as_ref().and_then(|k| k.rattle_root()) {
                let lib: Vec<(PathBuf, Option<String>)> = st.index.library_files(&root).into_iter().map(|p| (p, None)).collect();
                found = st.index.find(&lib, &word, &[ItemKind::Fn]).into_iter().map(|f| (f.path, f.item.clone(), f.parent)).collect();
                from_library = true;
            }
        }
        // Rank: the item under the cursor; for a method, one on the receiver's declared type; then
        // methods over free functions, plain `pub` items, and items with a contract.
        let receiver = if is_method { receiver_type(&text, ws) } else { None };
        let type_matches = |parent: &Option<String>| match (&receiver, parent) {
            (Some(t), Some(p)) => impl_target(p).is_some_and(|target| target == *t),
            _ => false,
        };
        found.sort_by_key(|(p, item, parent)| {
            (
                !(p == &path && item.name_span.start <= offset && offset <= item.name_span.end),
                !type_matches(parent),
                is_method && parent.is_none(),
                !item.signature.starts_with("pub ") || item.signature.starts_with("pub("),
                !item.has_contract(),
            )
        });
        if found.is_empty() {
            return Ok(None);
        }
        let total = found.len();
        let shown = if found.first().is_some_and(|(_, _, parent)| type_matches(parent)) {
            1
        } else if from_library {
            3
        } else {
            2
        };
        let mut parts = Vec::new();
        for (p, item, parent) in found.iter().take(shown) {
            let status = if !from_library && item.kind == ItemKind::Fn { Self::fn_status(&st, &label, &item.name) } else { None };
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
        let Some(path) = path_of(&uri) else { return Ok(None) };
        let mut st = self.state.lock().unwrap();
        let Some(text) = st.docs.get(&path).cloned().or_else(|| std::fs::read_to_string(&path).ok()) else { return Ok(None) };
        let idx = LineIndex::new(&text);
        let offset = idx.offset(&text, pos);
        let Some((_, _, word)) = word_at(&text, offset) else { return Ok(None) };
        let word = word.to_string();
        let krate = Crate::locate(&path);
        let mut files = vec![(path.clone(), Some(text.clone()))];
        if let Some(k) = &krate {
            files.extend(Self::crate_files(&st, k).into_iter().filter(|(p, _)| p != &path));
        }
        let mut found: Vec<(PathBuf, usize, usize)> = st.index.find(&files, &word, &[]).into_iter().filter(|f| !matches!(f.item.kind, ItemKind::Use | ItemKind::GhostUse | ItemKind::Impl)).map(|f| (f.path, f.item.name_span.start, f.item.name_span.end)).collect();
        if found.is_empty() {
            if let Some(root) = krate.as_ref().and_then(|k| k.rattle_root()) {
                let lib: Vec<(PathBuf, Option<String>)> = st.index.library_files(&root).into_iter().map(|p| (p, None)).collect();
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
        let Some(path) = path_of(&params.text_document.uri) else { return Ok(None) };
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
        let Some(path) = path_of(&uri) else { return Ok(None) };
        let Some(krate) = Crate::locate(&path) else { return Ok(None) };
        let label = krate.label();
        let mut st = self.state.lock().unwrap();
        let open = st.docs.get(&path).cloned();
        let fns: Vec<(String, usize)> = {
            let Some(parsed) = st.index.load(&path, open.as_deref()) else { return Ok(None) };
            parsed.outline.functions().filter(|f| f.body.is_some()).map(|f| (f.name.clone(), f.name_span.start)).collect()
        };
        let text = st.docs.get(&path).cloned().or_else(|| std::fs::read_to_string(&path).ok()).unwrap_or_default();
        let idx = LineIndex::new(&text);
        let mut lenses = Vec::new();
        for (name, at) in fns {
            let pos = idx.position(&text, at);
            let range = Range::new(Position::new(pos.line, 0), Position::new(pos.line, 0));
            let title = Self::fn_status(&st, &label, &name).unwrap_or_else(|| "▶ prove".into());
            lenses.push(CodeLens {
                range,
                command: Some(Command { title, command: "rattle-ls.prove".into(), arguments: Some(vec![Value::String(uri.to_string())]) }),
                data: None,
            });
        }
        Ok(Some(lenses))
    }

    async fn execute_command(&self, params: ExecuteCommandParams) -> Result<Option<Value>> {
        if params.command == "rattle-ls.prove" || params.command == "rattle.prove" {
            let uri = params.arguments.first().and_then(|a| a.as_str()).and_then(|u| Url::parse(u).ok());
            if let Some(path) = uri.as_ref().and_then(path_of) {
                self.start_proof(&path);
            }
        }
        Ok(None)
    }
}

/// The type that a method call's receiver is declared with, as `Vec` for `v` in
/// `fn f(v: &mut Vec<u8>)` or `let v: Vec<u8> = ..`: the last path segment, without references or
/// generics. `dot` is the offset of the method's name, just after the `.`.
fn receiver_type(text: &str, dot: usize) -> Option<String> {
    let before = text[..dot].strip_suffix('.')?;
    let name: String = before.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<Vec<_>>().into_iter().rev().collect();
    if name.is_empty() || name == "self" {
        return None;
    }
    // The nearest declaration before the call: `name: TYPE` in a signature or a `let`.
    let decl = format!("{name}:");
    let at = before.rmatch_indices(&decl).find(|(i, _)| *i == 0 || !before[..*i].ends_with(|c: char| c.is_alphanumeric() || c == '_'))?.0;
    let ty = before[at + decl.len()..].trim_start();
    let ty = ty.trim_start_matches('&').trim_start();
    let ty = ty.strip_prefix("mut ").unwrap_or(ty).trim_start();
    let ty = if ty.starts_with('\'') { ty.split_once(' ').map(|x| x.1).unwrap_or(ty).trim_start() } else { ty };
    let path: String = ty.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':').collect();
    let last = path.rsplit("::").next()?.to_string();
    if last.is_empty() { None } else { Some(last) }
}

/// The type an impl is for: `Vec` in `impl Vec<T, A>` or `impl<T> Clone for Vec<T>`.
fn impl_target(parent: &str) -> Option<String> {
    let head = parent.strip_prefix("impl ")?;
    let target = head.rsplit(" for ").next()?.trim();
    let target = target.trim_start_matches('&').trim_start_matches("mut ");
    Some(target.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect())
}

fn st_doc(docs: &HashMap<PathBuf, String>, p: &Path) -> Option<String> {
    docs.get(p).cloned()
}
