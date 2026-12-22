//! What is known of each function's proof, and `rattle/goals`, which tells it to a panel.
//!
//! "Proved" is said on evidence only: a check of this crate that says that it passed, a function
//! that it covered ([`rattlekit_core::coverage`]), and every file that the check rests on as it was
//! ([`rattlekit_core::snapshot`]). Anything less is "not checked", with the reason, or nothing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rattlekit_core::compiler::{Report, Severity};
use rattlekit_core::coverage::{is_in_run, Coverage, Source, UNPROVED};
use rattlekit_core::diagnostics::FileDiagnostic;
use rattlekit_core::goals;
use rattlekit_core::names::function_at;
use rattlekit_core::snapshot::{Disk, Record};
use serde::{Deserialize, Serialize};
use tower_lsp::lsp_types::notification::Notification;
use tower_lsp::lsp_types::{Location, Position, Range, Url};

use crate::text::LineIndex;

/// One open goal, for a panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalView {
    pub name: String,
    /// What it asks, in words.
    pub summary: String,
    pub statement: String,
    /// What the tactic said of it, such as values that break it.
    pub notes: Vec<String>,
    pub location: Location,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionView {
    /// `Account::add`.
    pub name: String,
    /// `impl-Account-add`, which `rattle/prove` takes as `function`.
    pub compiler_name: String,
    pub location: Location,
    /// `open`; `proved`; `changed`, if it was proved, and a file that its proof rests on is another
    /// now; or `unchecked`.
    pub status: String,
    /// Why it is `unchecked`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub goals: Vec<GoalView>,
    /// What its goals may use, as the compiler prints it.
    pub facts: Vec<String>,
}

/// `rattle/goals`: what is known of a crate's functions, after each check and whenever an edit
/// takes something back.
pub enum GoalsNotification {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalsParams {
    /// The folder of the crate's Bazel module: two of them can have the same labels.
    pub root: String,
    /// `//pkg:name`.
    pub label: String,
    /// The crate's name.
    pub name: String,
    /// `proved`, `partly`, `changed`, `failed`, `built` or `error`, as in `rattle/status`.
    pub state: String,
    /// `trial` or `build`.
    pub mode: String,
    pub seconds: f64,
    /// Those that the compiler refused before any proof.
    pub errors: usize,
    pub functions: Vec<FunctionView>,
}

impl Notification for GoalsNotification {
    type Params = GoalsParams;
    const METHOD: &'static str = "rattle/goals";
}

/// What can be said of a function now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// No check has said anything.
    Unknown,
    Open(usize),
    /// In a build, or only in a trial.
    Proved { in_build: bool },
    Changed,
    Not(String),
}

impl Status {
    /// For a code lens, and whether a click has something to run.
    pub fn title(&self) -> (String, bool) {
        match self {
            Status::Unknown => ("▶ prove".into(), true),
            Status::Open(0) => ("✗ not proved".into(), true),
            Status::Open(1) => ("✗ 1 goal not proved".into(), true),
            Status::Open(n) => (format!("✗ {n} goals not proved"), true),
            Status::Proved { in_build: true } => ("✓ proved".into(), true),
            Status::Proved { in_build: false } => ("✓ proved (trial)".into(), true),
            Status::Changed => ("▶ prove again (changed since its proof)".into(), true),
            Status::Not(why) if why == UNPROVED || why == UNPROVED_RULE => (format!("not proved: {why}"), false),
            Status::Not(why) => (format!("not checked: {why}"), true),
        }
    }

    /// Of a file that two crates have: what holds in both.
    pub fn and(self, other: Status) -> Status {
        let rank = |s: &Status| match s {
            Status::Open(_) => 0,
            Status::Not(_) => 1,
            Status::Unknown => 2,
            Status::Changed => 3,
            Status::Proved { in_build: false } => 4,
            Status::Proved { in_build: true } => 5,
        };
        if rank(&other) < rank(&self) { other } else { self }
    }
}

pub const UNPROVED_RULE: &str = "the rule has `proved = False`";
const UNCONFIRMED: &str = "no goal was reported, but the check didn't confirm it either";

#[derive(Clone, Debug)]
struct Proved {
    in_build: bool,
    /// The files that this proof rests on, as they were.
    record: Arc<Record>,
}

/// A finished check, and what it is read against.
pub struct Run<'a> {
    pub report: &'a Report,
    /// The names that the check was limited to.
    pub only: &'a [String],
    pub sources: &'a [Source],
    /// From a printed path to the file, with links resolved.
    pub map: &'a dyn Fn(&str) -> PathBuf,
    pub diags: &'a [FileDiagnostic],
    pub range: &'a dyn Fn(&FileDiagnostic) -> Range,
}

/// What is known of a crate's functions, by the names that the text gives them.
#[derive(Clone, Debug, Default)]
pub struct Results {
    open: BTreeMap<String, FunctionView>,
    proved: HashMap<String, Proved>,
    /// Why others aren't proved, and the files that say so.
    not: HashMap<String, String>,
    record: Option<Arc<Record>>,
    pub compile_errors: usize,
    pub is_unproved_rule: bool,
}

fn location(path: &Path, range: Range) -> Option<Location> {
    Some(Location::new(Url::from_file_path(path).ok()?, range))
}

fn view(shown: &str, compiler: &str, location: Location, status: &str) -> FunctionView {
    FunctionView { name: shown.into(), compiler_name: compiler.into(), location, status: status.into(), note: None, goals: Vec::new(), facts: Vec::new() }
}

/// Asks each record only once whether it still holds.
pub struct Now<'a> {
    open: &'a HashMap<PathBuf, String>,
    asked: std::cell::RefCell<HashMap<*const Record, bool>>,
    disk: std::cell::RefCell<Disk>,
}

impl<'a> Now<'a> {
    pub fn new(open: &'a HashMap<PathBuf, String>) -> Self {
        Now { open, asked: Default::default(), disk: Default::default() }
    }

    fn holds(&self, record: &Arc<Record>) -> bool {
        if let Some(&known) = self.asked.borrow().get(&Arc::as_ptr(record)) {
            return known;
        }
        let holds = record.holds_on(self.open, &mut self.disk.borrow_mut());
        self.asked.borrow_mut().insert(Arc::as_ptr(record), holds);
        holds
    }
}

impl Results {
    pub fn open_goals(&self) -> usize {
        self.open.values().map(|f| f.goals.len()).sum()
    }

    pub fn proofs(&self) -> usize {
        self.proved.len()
    }

    /// How many of the proofs still stand.
    pub fn standing(&self, now: &Now) -> usize {
        self.proved.values().filter(|p| now.holds(&p.record)).count()
    }

    /// The compiler's names of the functions with open goals, from a report.
    pub fn failing(report: &Report) -> Vec<String> {
        report.messages.iter().filter(|m| m.has_goals()).filter_map(|m| m.function.clone()).collect()
    }

    /// Whether any of these files could change what is said here.
    pub fn rests_on(&self, file: &Path) -> bool {
        self.record.iter().chain(self.proved.values().map(|p| &p.record)).any(|r| r.has(file))
    }

    /// Forgets what the coming check will say anew: all, or what is limited to `only`.
    fn forget(&mut self, only: &[String]) {
        let in_run = |name: &String| is_in_run(std::slice::from_ref(name), only);
        self.open.retain(|name, _| !in_run(name));
        self.proved.retain(|name, _| !in_run(name));
        if only.is_empty() {
            self.not.clear();
            self.record = None;
        }
    }

    /// A check ended with no answer. Of the functions that it was about, nothing is known now.
    pub fn no_answer(&mut self, only: &[String]) {
        self.proved.retain(|name, _| !is_in_run(std::slice::from_ref(name), only));
        self.not.clear();
    }

    /// Takes a report's open goals. This says nothing yet of the other functions.
    pub fn take_goals(&mut self, run: &Run) {
        let Run { report, only, sources, map, diags, range } = *run;
        self.forget(only);
        self.is_unproved_rule = false;
        self.compile_errors = report.messages.iter().filter(|m| m.severity == Severity::Error && !m.has_goals()).count();
        for m in report.messages.iter().filter(|m| m.has_goals()) {
            let Some(path) = m.file.as_deref().map(map) else { continue };
            // The function that the goals show under: for a nested one, that around it. Code that a
            // macro or a derive wrote is in no function of the text, and has a row by its own name.
            let known = sources.iter().find(|s| s.file.real == path).and_then(|src| {
                let named = src.functions(None);
                let idx = LineIndex::new(&src.text);
                let at = idx.offset(&src.text, Position::new(m.line.saturating_sub(1), m.column.saturating_sub(1)));
                let f = function_at(&named, at)?;
                Some(view(&f.shown, &f.compiler, location(&path, idx.range(&src.text, f.item.name_span.start, f.item.name_span.end))?, "open"))
            });
            let made = || {
                let name = m.function.clone().unwrap_or_default();
                let at = Position::new(m.line.saturating_sub(1), m.column.saturating_sub(1));
                Some(view(&name, &name, location(&path, Range::new(at, at))?, "open"))
            };
            let Some(fresh) = known.or_else(made) else { continue };
            let entry = self.open.entry(fresh.compiler_name.clone()).or_insert(fresh);
            entry.facts.extend(m.facts.iter().cloned());
            for d in diags.iter().filter(|d| d.path == path && d.function == m.function) {
                let (Some(g), Some(at)) = (&d.goal, location(&d.path, range(d))) else { continue };
                entry.goals.push(GoalView {
                    name: g.name.clone(),
                    summary: goals::summary(&g.name).unwrap_or_else(|| format!("`{}` is not proved", g.name)),
                    statement: g.text.clone(),
                    notes: g.notes.clone(),
                    location: at,
                });
            }
        }
    }

    /// Takes what a check that passed covers, of those that it was limited to. Without `passed`,
    /// only why the others aren't covered.
    pub fn take_proofs(&mut self, coverage: &BTreeMap<String, Coverage>, passed: bool, only: &[String], in_build: bool, record: &Arc<Record>) {
        for (name, coverage) in coverage {
            match coverage {
                Coverage::Not(why) => {
                    self.proved.remove(name);
                    self.not.insert(name.clone(), why.clone());
                }
                Coverage::By(_) if self.open.contains_key(name) => {}
                Coverage::By(by) if passed && is_in_run(by, only) => {
                    self.not.remove(name);
                    self.proved.insert(name.clone(), Proved { in_build, record: record.clone() });
                }
                Coverage::By(by) if !passed && is_in_run(by, only) => {
                    self.not.insert(name.clone(), UNCONFIRMED.into());
                }
                Coverage::By(_) => {}
            }
        }
        self.record = Some(record.clone());
    }

    pub fn status(&self, name: &str, now: &Now) -> Status {
        if self.is_unproved_rule {
            return Status::Not(UNPROVED_RULE.into());
        }
        if let Some(f) = self.open.get(name) {
            return Status::Open(f.goals.len());
        }
        if let Some(p) = self.proved.get(name) {
            return if now.holds(&p.record) { Status::Proved { in_build: p.in_build } } else { Status::Changed };
        }
        match (self.not.get(name), &self.record) {
            (Some(why), Some(record)) if now.holds(record) => Status::Not(why.clone()),
            _ => Status::Unknown,
        }
    }

    /// Whether every one of these functions that a check can cover is proved as it stands.
    pub fn all_proved<'a>(&self, coverage: &'a BTreeMap<String, Coverage>, now: &Now) -> bool {
        let covered = |(name, c): (&'a String, &'a Coverage)| matches!(c, Coverage::Not(_)) || matches!(self.status(name, now), Status::Proved { .. });
        self.compile_errors == 0 && self.open.is_empty() && coverage.iter().all(covered)
    }

    /// In the order of the crate's files, those with open goals first. `sources` has the crate's
    /// files as their text is now.
    pub fn views(&self, sources: &[Source], now: &Now) -> Vec<FunctionView> {
        let mut out: Vec<FunctionView> = self.open.values().cloned().collect();
        let mut seen: HashSet<String> = self.open.keys().cloned().collect();
        for src in sources {
            let idx = LineIndex::new(&src.text);
            for f in src.functions(None).iter().filter(|f| f.item.body.is_some()) {
                let (status, note) = match self.status(&f.compiler, now) {
                    Status::Proved { .. } => ("proved", None),
                    Status::Changed => ("changed", None),
                    Status::Not(why) => ("unchecked", Some(why)),
                    Status::Open(_) | Status::Unknown => continue,
                };
                if !seen.insert(f.compiler.clone()) {
                    continue;
                }
                let Some(at) = location(&src.file.real, idx.range(&src.text, f.item.name_span.start, f.item.name_span.end)) else { continue };
                out.push(FunctionView { note, ..view(&f.shown, &f.compiler, at, status) });
            }
        }
        out.sort_by(|a, b| (a.status != "open", a.location.uri.as_str(), a.location.range.start).cmp(&(b.status != "open", b.location.uri.as_str(), b.location.range.start)));
        out
    }
}
