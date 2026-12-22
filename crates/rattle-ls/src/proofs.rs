//! What the last proof runs said of each function, and `rattle/goals`, which tells it to a panel.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rattlekit_core::compiler::{Report, Severity};
use rattlekit_core::diagnostics::FileDiagnostic;
use rattlekit_core::goals;
use rattlekit_core::names::{self, function_at};
use rattlekit_core::outline::{ItemKind, Outline};
use rattlekit_core::project::Crate;
use serde::{Deserialize, Serialize};
use tower_lsp::lsp_types::notification::Notification;
use tower_lsp::lsp_types::{Location, Position, Range, Url};

use crate::basis::Basis;
use crate::text::LineIndex;

/// One open goal, for a panel.
#[derive(Clone, Debug, Serialize, Deserialize)]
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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionView {
    /// `Account::add`.
    pub name: String,
    /// `impl-Account-add`, which `rattle/prove` takes as `function`.
    pub compiler_name: String,
    pub location: Location,
    /// `open`; `proved`; or `changed`, if it was proved, and what its proof rests on has changed.
    pub status: String,
    pub goals: Vec<GoalView>,
    /// What its goals may use, as the compiler prints it.
    pub facts: Vec<String>,
}

/// `rattle/goals`: the open goals of a crate, function by function, after each proof run.
pub enum GoalsNotification {}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalsParams {
    /// `//pkg:name`.
    pub label: String,
    /// The crate's name.
    pub name: String,
    /// `proved`, `partly`, `failed`, `built` or `error`, as in `rattle/status`.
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

#[derive(Clone, Debug)]
pub struct FnResult {
    pub view: FunctionView,
    /// `build` or `trial`.
    pub mode: String,
    /// The hash of what its proof rested on.
    basis: Option<u64>,
}

/// The results of a crate's functions, by the compiler's names.
#[derive(Clone, Debug, Default)]
pub struct Results {
    pub functions: BTreeMap<String, FnResult>,
    pub compile_errors: usize,
}

/// A file of the crate, read once for a report.
pub struct Source {
    pub path: PathBuf,
    pub text: String,
    pub outline: Outline,
    /// `deep::er`.
    pub module: Vec<String>,
}

/// A finished run and what it is read against.
pub struct Run<'a> {
    pub report: &'a Report,
    /// Whether the command succeeded.
    pub ok: bool,
    /// The prefix of the functions that it was limited to.
    pub only: Option<&'a str>,
    /// `build` or `trial`.
    pub mode: &'a str,
    pub krate: &'a Crate,
    pub sources: &'a [Source],
    /// From a printed path to the file.
    pub map: &'a dyn Fn(&str) -> PathBuf,
    pub diags: &'a [FileDiagnostic],
    pub range: &'a dyn Fn(&FileDiagnostic) -> Range,
    /// What the proofs rested on: the files as they were when the run began.
    pub basis: &'a Basis,
}

fn location(path: &Path, range: Range) -> Option<Location> {
    Some(Location::new(Url::from_file_path(path).ok()?, range))
}

fn view(shown: &str, compiler: &str, location: Location, status: &str) -> FunctionView {
    FunctionView { name: shown.into(), compiler_name: compiler.into(), location, status: status.into(), goals: Vec::new(), facts: Vec::new() }
}

impl Results {
    pub fn open_goals(&self) -> usize {
        self.functions.values().map(|f| f.view.goals.len()).sum()
    }

    /// Takes a run's report. The results of functions that the run left out stay.
    pub fn take(&mut self, run: &Run) {
        let Run { report, ok, only, mode, krate, sources, map, diags, range, basis } = *run;
        let in_run = |name: &str| only.is_none_or(|p| name.starts_with(p));
        self.functions.retain(|name, _| !in_run(name));
        self.compile_errors = report.messages.iter().filter(|m| m.severity == Severity::Error && !m.has_goals()).count();
        let has_goals = report.messages.iter().any(|m| m.has_goals());
        let ran = report.passed || has_goals || (ok && report.messages.is_empty());
        if krate.rule.unproved || !ran {
            return;
        }
        // With an error besides the goals, nothing says that the other functions were proved.
        if self.compile_errors == 0 {
            // `#[cfg(test)] mod tests;`, for a file of its own.
            let test_modules: Vec<Vec<String>> = sources
                .iter()
                .flat_map(|s| s.outline.items.iter().filter(|i| i.kind == ItemKind::Mod && names::is_for_tests(i)).map(|i| [s.module.as_slice(), &[i.name.clone()]].concat()))
                .collect();
            for src in sources.iter().filter(|s| !names::is_unproved_module(&krate.rule.unproved_modules, &s.module)) {
                let idx = LineIndex::new(&src.text);
                let in_tests = test_modules.iter().any(|t| src.module.starts_with(t));
                for f in names::functions(&src.outline, &src.module).iter().filter(|f| f.item.body.is_some() && in_run(&f.compiler)) {
                    // `NAME.dev` leaves tests out, and says so only in its documentation.
                    if mode != "build" && (in_tests || f.is_test) {
                        continue;
                    }
                    let Some(at) = location(&src.path, idx.range(&src.text, f.item.name_span.start, f.item.name_span.end)) else { continue };
                    self.functions.insert(f.compiler.clone(), FnResult { view: view(&f.shown, &f.compiler, at, "proved"), mode: mode.into(), basis: basis.get(&f.compiler).copied() });
                }
            }
        }
        for m in report.messages.iter().filter(|m| m.has_goals()) {
            let Some(path) = m.file.as_deref().map(map) else { continue };
            let mine: Vec<&FileDiagnostic> = diags.iter().filter(|d| d.path == path && d.function == m.function && d.goal.is_some()).collect();
            // The function that the goals show under: for a nested one, that around it. Code that a
            // macro or a derive wrote is in no function of the text, and has a row by its own name.
            let known = sources.iter().find(|s| s.path == path).and_then(|src| {
                let named = names::functions(&src.outline, &src.module);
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
            let entry = self.functions.entry(fresh.compiler_name.clone()).or_insert(FnResult { view: fresh, mode: mode.into(), basis: None });
            entry.view.status = "open".into();
            entry.view.facts.extend(m.facts.iter().cloned());
            for d in mine {
                let (Some(g), Some(at)) = (&d.goal, location(&d.path, range(d))) else { continue };
                entry.view.goals.push(GoalView {
                    name: g.name.clone(),
                    summary: goals::summary(&g.name).unwrap_or_else(|| format!("`{}` is not proved", g.name)),
                    statement: g.text.clone(),
                    notes: g.notes.clone(),
                    location: at,
                });
            }
        }
    }

    /// Whether a function was proved, and nothing that its proof rests on has changed since.
    pub fn is_proved(&self, name: &str, now: &Basis) -> bool {
        self.functions.get(name).is_some_and(|f| f.view.status == "proved" && f.basis.is_some() && f.basis.as_ref() == now.get(name))
    }

    /// Whether every one of these functions was proved as it stands.
    pub fn all_proved<'a>(&self, mut names: impl Iterator<Item = &'a str>, now: &Basis) -> bool {
        self.compile_errors == 0 && self.open_goals() == 0 && names.all(|n| self.is_proved(n, now))
    }

    /// In the order of the crate's files, those with open goals first.
    pub fn views(&self, now: &Basis) -> Vec<FunctionView> {
        let mut out: Vec<FunctionView> = self
            .functions
            .iter()
            .map(|(name, f)| {
                let mut v = f.view.clone();
                if v.status == "proved" && !self.is_proved(name, now) {
                    v.status = "changed".into();
                }
                v
            })
            .collect();
        out.sort_by(|a, b| {
            (a.status != "open", a.location.uri.as_str(), a.location.range.start).cmp(&(b.status != "open", b.location.uri.as_str(), b.location.range.start))
        });
        out
    }
}
