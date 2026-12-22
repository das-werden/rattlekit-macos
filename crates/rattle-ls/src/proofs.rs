//! What the last proof runs said of each function, and `rattle/goals`, which tells it to a panel.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rattlekit_core::compiler::{Report, Severity};
use rattlekit_core::diagnostics::FileDiagnostic;
use rattlekit_core::goals;
use rattlekit_core::names::{self, function_at, Named};
use rattlekit_core::outline::Outline;
use rattlekit_core::project::Crate;
use serde::{Deserialize, Serialize};
use tower_lsp::lsp_types::notification::Notification;
use tower_lsp::lsp_types::{Location, Position, Range, Url};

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
    /// `open` or `proved`.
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
    /// `proved`, `failed` or `error`, as in `rattle/status`.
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
}

fn location(path: &Path, range: Range) -> Option<Location> {
    Some(Location::new(Url::from_file_path(path).ok()?, range))
}

impl Results {
    pub fn open_goals(&self) -> usize {
        self.functions.values().map(|f| f.view.goals.len()).sum()
    }

    /// Takes a run's report. The results of functions that the run left out stay.
    pub fn take(&mut self, run: &Run) {
        let Run { report, ok, only, mode, krate, sources, map, diags, range } = *run;
        let in_run = |name: &str| only.is_none_or(|p| name.starts_with(p));
        self.functions.retain(|name, _| !in_run(name));
        self.compile_errors = report.messages.iter().filter(|m| m.severity == Severity::Error && !m.has_goals()).count();
        let has_goals = report.messages.iter().any(|m| m.has_goals());
        let ran = report.passed || has_goals || (ok && report.messages.is_empty());
        if krate.rule.unproved || !ran {
            return;
        }
        // With an error besides the goals, nothing says that the other functions were proved.
        let others_proved = self.compile_errors == 0;
        for src in sources {
            let idx = LineIndex::new(&src.text);
            let named: Vec<Named> = names::functions(&src.outline, &src.module);
            let view = |f: &Named| -> Option<FunctionView> {
                Some(FunctionView {
                    name: f.shown.clone(),
                    compiler_name: f.compiler.clone(),
                    location: location(&src.path, idx.range(&src.text, f.item.name_span.start, f.item.name_span.end))?,
                    status: "proved".into(),
                    goals: Vec::new(),
                    facts: Vec::new(),
                })
            };
            if others_proved && !names::is_unproved_module(&krate.rule.unproved_modules, &src.module) {
                for f in named.iter().filter(|f| f.item.body.is_some() && in_run(&f.compiler)) {
                    if let Some(v) = view(f) {
                        self.functions.insert(f.compiler.clone(), FnResult { view: v, mode: mode.to_string() });
                    }
                }
            }
            for m in report.messages.iter().filter(|m| m.has_goals() && m.file.as_deref().is_some_and(|f| map(f) == src.path)) {
                // A nested function's goals show under the function around it.
                let at = idx.offset(&src.text, Position::new(m.line.saturating_sub(1), m.column.saturating_sub(1)));
                let Some(f) = function_at(&named, at) else { continue };
                let Some(fresh) = view(f) else { continue };
                let entry = self.functions.entry(f.compiler.clone()).or_insert(FnResult { view: fresh, mode: mode.to_string() });
                entry.view.status = "open".into();
                entry.view.facts.extend(m.facts.iter().cloned());
                for g in &m.goals {
                    let Some(d) = diags.iter().find(|d| d.path == src.path && d.function == m.function && d.goal.as_ref() == Some(g)) else { continue };
                    let Some(at) = location(&d.path, range(d)) else { continue };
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
    }

    /// In the order of the crate's files, those with open goals first.
    pub fn views(&self) -> Vec<FunctionView> {
        let mut out: Vec<FunctionView> = self.functions.values().map(|f| f.view.clone()).collect();
        out.sort_by(|a, b| {
            (a.status != "open", a.location.uri.as_str(), a.location.range.start).cmp(&(b.status != "open", b.location.uri.as_str(), b.location.range.start))
        });
        out
    }
}
