use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rattlekit_core::compiler::{self, Severity};
use rattlekit_core::diagnostics::{self, FileDiagnostic, Lines};
use rattlekit_core::lint;
use rattlekit_core::names::{self, impl_target};
use rattlekit_core::outline::{Item, ItemKind};
use rattlekit_core::project::{self, Crate, FastCheck, ProofMode};
use rattlekit_core::{signature, stdlib};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::notification::Notification;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::basis::{self, Basis};
use crate::complete;
use crate::cursor::{Cursor, Place};
use crate::index::Index;
use crate::proofs::{GoalsNotification, GoalsParams, Results, Run, Source};
use crate::text::{char_to_utf16, word_at, LineIndex};

/// VS Code sends a path that isn't set as `""`, and sends every setting again right after the start.
fn path_or_none<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| !s.trim().is_empty()))
}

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
    #[serde(deserialize_with = "path_or_none")]
    pub compiler: Option<String>,
    /// Extra arguments for Bazel, like `--config=ci`.
    pub bazel_args: Vec<String>,
    /// Run checks under `nice -n N` when above 0.
    pub niceness: i32,
    pub timeout_secs: u64,
    pub code_lens: bool,
    /// Run rattle-lint's static rules on open files.
    pub lint: bool,
    /// Rattle's formatter, `rattle_format`. Found, or built, in the Rattle checkout by default.
    #[serde(deserialize_with = "path_or_none")]
    pub formatter: Option<String>,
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
            formatter: None,
        }
    }
}

/// The lens of a function that was proved before an edit that its proof may rest on.
const CHANGED: &str = "▶ prove again (changed since its proof)";

/// `rattle/status`: what the server is doing, for a status bar.
pub enum StatusNotification {}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusParams {
    /// `proving`, `checking`, `proved`, `failed`, `error`, `idle`; `partly` when what was asked for
    /// is proved, but not all of the crate as it stands; `built` for a crate whose rule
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
struct CrateState {
    proof_running: bool,
    proof_generation: u64,
    proof_task: Option<tokio::task::JoinHandle<()>>,
    /// What `rattle/goals` last said.
    told: Option<GoalsParams>,
    /// The prefix of the functions that the running check is limited to.
    proof_only: Option<String>,
    results: Results,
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
    client: complete::Client,
    /// The kinds of trouble that a message has told the user of: each is told once.
    told: HashSet<&'static str>,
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
    Some(project::canonical(&uri.to_file_path().ok()?))
}

/// Removes a copy that a check worked on, and the folder that held it once it is empty.
fn remove_copy(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    if let Some(holder) = dir.parent() {
        let _ = std::fs::remove_dir(holder);
    }
}

/// Whether this is a Rattle source. rattle-ls also opens `.antt` files, but only for `\name` input
/// and to prove again when one is saved: `antt lsp` serves the rest.
fn is_source(path: &Path) -> bool {
    path.extension().is_none_or(|e| e != "antt")
}

/// Why proofs can't run on this computer. `RATTLE_LS_PLATFORM`, like `macos-aarch64`, stands in for
/// another one, for tests.
fn no_proofs_here() -> Option<String> {
    let platform = std::env::var("RATTLE_LS_PLATFORM").ok();
    match platform.as_deref().and_then(|p| p.split_once('-')) {
        Some((os, arch)) => project::no_proofs_here(os, arch),
        None => project::no_proofs_here(std::env::consts::OS, std::env::consts::ARCH),
    }
}

/// Whether a command can be started: a path that exists, or a name on `PATH`.
fn can_run(program: &str, cwd: &Path) -> bool {
    if program.contains('/') || program.contains('\\') {
        return cwd.join(program).is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&paths).any(|d| d.join(program).is_file() || d.join(format!("{program}.exe")).is_file())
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
        let mut function = params.get("function").and_then(|f| f.as_str()).map(|f| f.to_string());
        let Some(path) = uri.as_ref().and_then(path_of) else { return Ok(Value::Bool(false)) };
        if let Some(position) = params.get("position").and_then(|p| serde_json::from_value::<Position>(p.clone()).ok()) {
            function = function.or_else(|| self.function_at(&path, position));
        }
        Ok(Value::Bool(self.prove(&path, function, true).await))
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

    /// The compiler's name of the function around a position.
    fn function_at(&self, path: &Path, position: Position) -> Option<String> {
        let krate = Crate::locate(path)?;
        let mut st = self.state.lock().unwrap();
        let open = st.docs.get(path).cloned();
        let parsed = st.index.load(path, open.as_deref())?;
        let offset = LineIndex::new(&parsed.text).offset(&parsed.text, position);
        let named = names::functions(&parsed.outline, &names::module_of(&krate.root_file, path));
        names::function_at(&named, offset).map(|f| f.compiler.clone())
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

    /// Asks the client to ask for the lenses again. In a task of its own, which nothing aborts:
    /// tower-lsp panics on the answer to a request whose sender is gone, and a new proof aborts the
    /// task of the one before.
    fn refresh_lenses(&self) {
        let client = self.client.clone();
        tokio::spawn(async move {
            let _ = client.code_lens_refresh().await;
        });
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

    /// Starts a proof run if one can run here, and says why if not. `asked` is false on a save, which
    /// says nothing of a file that is in no crate.
    async fn prove(&self, path: &Path, only: Option<String>, asked: bool) -> bool {
        let krate = Crate::locate(path);
        let bazel = self.config().bazel;
        let trouble = if krate.is_none() && !asked {
            return false;
        } else if let Some(why) = no_proofs_here() {
            Some(("platform", format!("{why} Everything that needs no compiler works here: highlighting, hover, completions, go to definition and lint.")))
        } else if let Some(krate) = &krate {
            (!can_run(&bazel, &krate.module_root)).then(|| {
                ("bazel", format!("Proofs run through Bazel, and `{bazel}` was not found. Install Bazelisk as `bazel`, or name it in the setting `rattle.bazel`; Rattle's README has the rest of the setup."))
            })
        } else {
            Some(("package", "This file is in no Bazel package with a rattle_binary or rattle_library rule, so there is no crate to prove. Rattle's docs/GUIDE.md shows the BUILD.bazel file that it needs.".to_string()))
        };
        if let Some((kind, message)) = trouble {
            let first = self.state.lock().unwrap().told.insert(kind);
            let label = krate.map(|k| k.label()).unwrap_or_default();
            self.status("unavailable", &label, message.clone(), 0, 0, 0.0).await;
            if first {
                self.client.show_message(MessageType::INFO, message).await;
            }
            return false;
        }
        self.start_proof(krate.unwrap(), only);
        true
    }

    fn start_proof(&self, krate: Crate, only: Option<String>) {
        // A crate with `proved = False` has no goals to check again, function by function.
        let only = only.filter(|_| !krate.rule.unproved);
        let label = krate.label();
        let this = self.clone();
        let mut st = self.state.lock().unwrap();
        let cs = st.crates.entry(label).or_default();
        cs.proof_generation += 1;
        let generation = cs.proof_generation;
        if let Some(task) = cs.proof_task.take() {
            task.abort();
        }
        cs.proof_running = true;
        cs.proof_only = only.clone();
        cs.proof_task = Some(tokio::spawn(async move { this.run_proof(krate, only, generation).await }));
    }

    async fn run_proof(&self, krate: Crate, mut only: Option<String>, generation: u64) {
        let config = self.config();
        let label = krate.label();
        let asked = if config.proof_mode == "build" { ProofMode::Build } else { ProofMode::Dev };
        let started = Instant::now();
        // The compiler reads the files now. What is typed from here on it doesn't see.
        let rested = Self::basis_on_disk(&krate);
        let (cmd, text, ok, report) = loop {
            let cmd = match &only {
                Some(name) => project::function_command(&krate, name, &config.bazel, &config.bazel_args),
                None => project::proof_command(&krate, &asked, &config.bazel, &config.bazel_args),
            };
            let what = only.clone().unwrap_or_else(|| label.clone());
            self.status("proving", &label, format!("Proving {what}…"), 0, 0, 0.0).await;
            self.refresh_lenses();
            self.client.log_message(MessageType::INFO, format!("rattle-ls: {} (in {})", cmd.display(), cmd.cwd.display())).await;
            let (text, ok) = match run(&cmd, config.niceness, config.timeout_secs).await {
                Ok(o) => o,
                Err(e) => {
                    self.client.log_message(MessageType::ERROR, format!("rattle-ls: could not run {}: {e}", cmd.program)).await;
                    self.status("error", &label, format!("Could not run {}: {e}", cmd.program), 0, 0, started.elapsed().as_secs_f64()).await;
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
            // Our name for a function isn't always the compiler's. Then check them all.
            if only.is_some() && report.messages.iter().any(|m| m.message.starts_with("no function's name starts with")) {
                only = None;
                if let Some(cs) = self.state.lock().unwrap().crates.get_mut(&label) {
                    cs.proof_only = None;
                }
                continue;
            }
            break (cmd, text, ok, report);
        };
        let seconds = started.elapsed().as_secs_f64();
        let mode = if only.is_none() && project::effective_mode(&krate, &asked) == ProofMode::Build { "build" } else { "trial" };
        let map = diagnostics::path_mapper(krate.module_root.clone(), None);
        let root = krate.root_file.clone();
        let (goals, errors, functions, all_proved) = {
            let mut st = self.state.lock().unwrap();
            let now = Self::basis_now(&mut st, &krate);
            let State { docs, crates, .. } = &mut *st;
            let Some(cs) = crates.get_mut(&label) else { return };
            if cs.proof_generation != generation {
                return;
            }
            let lines = Buffers(docs);
            let diags = diagnostics::from_report(&report, &map, &lines);
            let sources: Vec<Source> = krate
                .source_files()
                .into_iter()
                .filter_map(|path| {
                    let text = docs.get(&path).cloned().or_else(|| std::fs::read_to_string(&path).ok())?;
                    let outline = rattlekit_core::outline::parse(&text);
                    Some(Source { module: names::module_of(&root, &path), path, text, outline })
                })
                .collect();
            cs.results.take(&Run {
                report: &report,
                ok,
                only: only.as_deref(),
                mode,
                krate: &krate,
                sources: &sources,
                map: &map,
                diags: &diags,
                range: &|d| lsp_range(&lines, &d.path, &d.range),
                basis: &rested,
            });
            // What the run said nothing of keeps its goals.
            match only.as_deref() {
                Some(name) => cs.proof_diags.retain(|d| d.function.as_deref().is_some_and(|f| !f.starts_with(name))),
                None => cs.proof_diags.clear(),
            }
            cs.proof_diags.extend(diags);
            cs.proof_running = false;
            cs.proof_only = None;
            // Every function that a check of the whole crate would cover.
            let mut whole = Results::default();
            whole.take(&Run { report: &compiler::Report { passed: true, ..Default::default() }, ok: true, only: None, mode, krate: &krate, sources: &sources, map: &map, diags: &[], range: &|_| Range::default(), basis: &now });
            let all_proved = cs.results.all_proved(whole.functions.keys().map(|k| k.as_str()), &now);
            (cs.results.open_goals(), cs.results.compile_errors, cs.results.views(&now), all_proved)
        };
        if !ok && report.messages.is_empty() {
            let tail: Vec<&str> = text.lines().rev().take(15).collect::<Vec<_>>().into_iter().rev().collect();
            self.client.log_message(MessageType::WARNING, format!("rattle-ls: {} failed with no message that it understands:\n{}", cmd.display(), tail.join("\n"))).await;
        }
        self.publish(&label).await;
        self.refresh_lenses();
        // Of one function's check, its own errors say more than the goals that others have.
        let (state, message) = if goals > 0 && (errors == 0 || only.is_none()) {
            ("failed", format!("{goals} goal{} not proved in {label}", if goals == 1 { "" } else { "s" }))
        } else if errors > 0 {
            ("failed", format!("{errors} error{} in {label}", if errors == 1 { "" } else { "s" }))
        } else if ok && krate.rule.unproved {
            ("built", format!("{label} is built, but not proved: its rule has `proved = False`"))
        } else if let (true, Some(name), false) = (ok, &only, all_proved) {
            ("partly", format!("`{name}` proved (trial, {seconds:.1} s). Prove the crate to check the rest of {label}."))
        } else if ok && !all_proved {
            ("partly", format!("{label} was proved as it was {seconds:.1} s ago ({mode}), and has changed since"))
        } else if ok {
            ("proved", format!("{label} proved ({mode}, {seconds:.1} s)"))
        } else {
            ("error", format!("{} failed; see the output", cmd.display()))
        };
        let params = GoalsParams { label: label.clone(), name: krate.rule.name.clone(), state: state.into(), mode: mode.into(), seconds, errors, functions };
        if let Some(cs) = self.state.lock().unwrap().crates.get_mut(&label) {
            cs.told = Some(params.clone());
        }
        self.client.send_notification::<GoalsNotification>(params).await;
        self.status(state, &label, message, goals, errors, seconds).await;
    }

    fn schedule_check(&self, path: &Path) {
        let config = self.config();
        if !config.check_on_change || !is_source(path) || no_proofs_here().is_some() {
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
            remove_copy(&dir);
            return;
        };
        let cmd = fast.command(&krate, &copy_src.join(root_rel), &dir.join("out"));
        let output = run(&cmd, config.niceness, 120).await;
        remove_copy(&dir);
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

    /// What the crate's proofs rest on, as its files are.
    fn basis_on_disk(krate: &Crate) -> Basis {
        let files: Vec<(PathBuf, rattlekit_core::outline::Outline, basis::Shape)> = krate
            .source_files()
            .into_iter()
            .filter_map(|p| {
                let text = std::fs::read_to_string(&p).ok()?;
                let outline = rattlekit_core::outline::parse(&text);
                let shape = basis::Shape::of(&text, &outline);
                Some((p, outline, shape))
            })
            .collect();
        basis::of_crate(krate, files.iter().map(|(p, o, s)| (p.as_path(), o, s.clone())))
    }

    /// The same, with the editor's text where a file is open.
    fn basis_now(st: &mut State, krate: &Crate) -> Basis {
        let files = Self::crate_files(st, krate);
        for (p, t) in &files {
            st.index.load(p, t.as_deref());
        }
        let index = &st.index;
        basis::of_crate(krate, files.iter().filter_map(|(p, _)| index.peek(p).map(|f| (p.as_path(), &f.outline, f.shape().clone()))))
    }

    /// What is known of a function, by the compiler's name for it. `now` is what its proof would
    /// rest on as the text stands.
    fn fn_status(st: &State, krate: &Crate, module: &[String], name: &str, now: &Basis) -> Option<String> {
        if krate.rule.unproved {
            return Some("not proved: the rule has `proved = False`".into());
        }
        if names::is_unproved_module(&krate.rule.unproved_modules, module) {
            return Some("not proved: the rule lists this module in `unproved`".into());
        }
        let cs = st.crates.get(&krate.label())?;
        if cs.proof_running && cs.proof_only.as_deref().is_none_or(|p| name.starts_with(p)) {
            return Some("proving…".into());
        }
        let f = cs.results.functions.get(name)?;
        Some(match f.view.goals.len() {
            0 if f.view.status == "open" => "✗ not proved".into(),
            0 if !cs.results.is_proved(name, now) => CHANGED.into(),
            0 if f.mode == "build" => "✓ proved".into(),
            0 => "✓ proved (trial)".into(),
            1 => "✗ 1 goal not proved".into(),
            n => format!("✗ {n} goals not proved"),
        })
    }

    /// The module of a crate's file and the compiler's names of its functions, by where each
    /// function's name starts.
    fn names_of(st: &mut State, krate: &Crate, path: &Path) -> (Vec<String>, HashMap<usize, String>) {
        let module = names::module_of(&krate.root_file, path);
        let open = st.docs.get(path).cloned();
        let names = match st.index.load(path, open.as_deref()) {
            Some(p) => names::functions(&p.outline, &module).into_iter().map(|f| (f.item.name_span.start, f.compiler)).collect(),
            None => HashMap::new(),
        };
        (module, names)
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
                    let (log, _) = built.map_err(|e| format!("could not run {}: {e}", build.program))?;
                    if !program.is_file() {
                        return Err(format!("{} made no formatter:\n{log}", build.display()));
                    }
                }
                program
            }
        };
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("rattle-ls-{}", std::process::id())).join(format!("format-{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let copy = dir.join(path.file_name().unwrap_or("file.rt".as_ref()));
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&copy, text)).map_err(|e| e.to_string())?;
        let cmd = project::Command { program: program.display().to_string(), args: vec![copy.display().to_string()], cwd: dir.clone() };
        let done = run(&cmd, 0, 30).await;
        let formatted = std::fs::read_to_string(&copy);
        remove_copy(&dir);
        let (said, ok) = done.map_err(|e| format!("could not run {}: {e}", program.display()))?;
        if !ok {
            return Err(said.trim().replace(&copy.display().to_string(), &path.display().to_string()));
        }
        formatted.map_err(|e| e.to_string())
    }
}

/// A command's process group, stopped as a whole if the command is given up: `bazel run` ends as a
/// script whose child is the prover. (Bazel's server is in a session of its own, and stays.)
#[cfg_attr(not(unix), allow(dead_code))]
struct Group(Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0 {
            // SAFETY: `kill` takes no memory; the group is the one that `process_group(0)` made.
            unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
        }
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
    #[cfg(unix)]
    c.process_group(0);
    let child = c.spawn()?;
    let mut group = Group(child.id());
    let out = match tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output()).await {
        Ok(r) => {
            group.0 = None;
            r?
        }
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
            // Not a setting: VS Code's extension says that it has the command for this.
            self.state.lock().unwrap().client.parameter_hints = opts.get("parameterHintsCommand").and_then(|v| v.as_bool()).unwrap_or(false);
            if let Ok(c) = serde_json::from_value::<Config>(opts) {
                self.state.lock().unwrap().config = c;
            }
        }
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
                document_formatting_provider: Some(OneOf::Left(true)),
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
        let Ok(new) = serde_json::from_value::<Config>(value) else { return };
        // What a setting turns off goes away at once, and what it turns on comes back.
        let (open, labels, lens_changed) = {
            let mut st = self.state.lock().unwrap();
            let old = std::mem::replace(&mut st.config, new);
            if !st.config.lint {
                st.lint.clear();
            }
            if !st.config.check_on_change {
                for cs in st.crates.values_mut() {
                    cs.check_generation += 1;
                    cs.check_diags.clear();
                }
            }
            let again = st.config.lint != old.lint || st.config.check_on_change != old.check_on_change;
            let open: Vec<PathBuf> = if again { st.docs.keys().cloned().collect() } else { Vec::new() };
            let labels: Vec<String> = if again { st.crates.keys().cloned().collect() } else { Vec::new() };
            (open, labels, st.config.code_lens != old.code_lens)
        };
        for label in labels {
            self.publish(&label).await;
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
            self.prove(&path, None, false).await;
            return;
        }
        // No new proof, so a panel has to hear what the edits took away from the last one.
        let Some(krate) = Crate::locate(&path) else { return };
        let told = {
            let mut st = self.state.lock().unwrap();
            let now = Self::basis_now(&mut st, &krate);
            st.crates.get_mut(&krate.label()).and_then(|cs| {
                let mut p = cs.told.clone()?;
                p.functions = cs.results.views(&now);
                if p.state == "proved" && p.functions.iter().any(|f| f.status == "changed") {
                    p.state = "partly".into();
                }
                cs.told = Some(p.clone());
                Some(p)
            })
        };
        if let Some(p) = told {
            self.client.send_notification::<GoalsNotification>(p).await;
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
        let krate = Crate::locate(&path);
        let total = found.len();
        let mut parts = Vec::new();
        for (p, item, parent) in found.iter().take(shown) {
            let status = match &krate {
                Some(k) if item.kind == ItemKind::Fn && p.starts_with(&k.package) => {
                    let (module, names) = Self::names_of(&mut st, k, p);
                    let now = Self::basis_now(&mut st, k);
                    names.get(&item.name_span.start).and_then(|n| Self::fn_status(&st, k, &module, n, &now))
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
        let Some(krate) = Crate::locate(&path) else { return Ok(None) };
        if no_proofs_here().is_some() {
            return Ok(None);
        }
        let mut st = self.state.lock().unwrap();
        let (module, names) = Self::names_of(&mut st, &krate, &path);
        let now = Self::basis_now(&mut st, &krate);
        let open = st.docs.get(&path).cloned();
        let (starts, text) = {
            let Some(parsed) = st.index.load(&path, open.as_deref()) else { return Ok(None) };
            let starts: Vec<usize> = parsed.outline.functions().filter(|f| f.body.is_some()).map(|f| f.name_span.start).collect();
            (starts, parsed.text.clone())
        };
        let idx = LineIndex::new(&text);
        let mut lenses = Vec::new();
        for at in starts {
            let Some(name) = names.get(&at) else { continue };
            let pos = idx.position(&text, at);
            let range = Range::new(Position::new(pos.line, 0), Position::new(pos.line, 0));
            let title = Self::fn_status(&st, &krate, &module, name, &now).unwrap_or_else(|| "▶ prove".into());
            // One that the rule leaves out has nothing to run.
            let command = if title.starts_with("not proved:") { String::new() } else { "rattle-ls.prove".into() };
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
            let function = params.arguments.get(1).and_then(|a| a.as_str()).map(|f| f.to_string());
            if let Some(path) = uri.as_ref().and_then(path_of) {
                self.prove(&path, function, true).await;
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
