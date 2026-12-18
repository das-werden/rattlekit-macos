//! Turns a compiler [`Report`] into diagnostics with ranges in files.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::compiler::{Goal, Report, Severity};
use crate::goals;

/// A range in a file, 0-based, with columns counted in characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct Range {
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Related {
    pub path: PathBuf,
    pub range: Range,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileDiagnostic {
    pub path: PathBuf,
    pub range: Range,
    pub severity: Severity,
    /// `unproved-goal` for an open goal, `compiler` for anything else the compiler said.
    pub code: String,
    pub message: String,
    pub function: Option<String>,
    pub goal: Option<Goal>,
    /// The declarations that the compiler suggests pasting into proofs/.
    pub answer: Option<String>,
    pub related: Vec<Related>,
}

/// Gives a file's line (0-based), from an editor's buffer or the disk.
pub trait Lines {
    fn line(&self, path: &Path, line: u32) -> Option<String>;
}

/// Reads lines from the disk.
pub struct Disk;

impl Lines for Disk {
    fn line(&self, path: &Path, line: u32) -> Option<String> {
        std::fs::read_to_string(path).ok()?.lines().nth(line as usize).map(|s| s.to_string())
    }
}

/// `map_path` turns a printed path into a file on disk (relative paths are under the module root).
pub fn from_report(report: &Report, map_path: &dyn Fn(&str) -> PathBuf, lines: &dyn Lines) -> Vec<FileDiagnostic> {
    let mut out = Vec::new();
    for msg in &report.messages {
        let Some(file) = &msg.file else { continue };
        let path = map_path(file);
        let line0 = msg.line.saturating_sub(1);
        let col0 = msg.column.saturating_sub(1);
        let head_range = Range { start_line: line0, start_col: col0, end_line: line0, end_col: col0 + msg.width.max(1) };
        if msg.has_goals() {
            let function = msg.function.clone();
            // The function's name, for related information.
            let fn_range = lines
                .line(&path, line0)
                .and_then(|text| {
                    let name = function.as_deref()?;
                    let i = text.find(&format!("fn {name}"))?;
                    let start = text[..i + 3].chars().count() as u32;
                    Some(Range { start_line: line0, start_col: start, end_line: line0, end_col: start + name.chars().count() as u32 })
                })
                .unwrap_or(head_range);
            for goal in &msg.goals {
                let gline0 = goal.line.saturating_sub(1);
                let (s, e) = match lines.line(&path, gline0) {
                    Some(text) => goals::columns(&text, &goal.name),
                    None => (0, 1),
                };
                let fname = function.as_deref().unwrap_or("?");
                out.push(FileDiagnostic {
                    path: path.clone(),
                    range: Range { start_line: gline0, start_col: s as u32, end_line: gline0, end_col: e as u32 },
                    severity: Severity::Error,
                    code: "unproved-goal".into(),
                    message: {
                        let mut m = match goals::summary(&goal.name) {
                            Some(sum) => format!("{sum} (goal `{}` of `{fname}`):\n{}", goal.name, goal.text),
                            None => format!("goal `{}` of `{fname}` is not proved:\n{}", goal.name, goal.text),
                        };
                        for note in &goal.notes {
                            m.push_str("\n");
                            m.push_str(note);
                        }
                        m
                    },
                    function: function.clone(),
                    goal: Some(goal.clone()),
                    answer: msg.answer.clone(),
                    related: vec![Related {
                        path: path.clone(),
                        range: fn_range,
                        message: format!("`{fname}` has goals that its tactic doesn't prove"),
                    }],
                });
            }
        } else {
            let mut message = msg.message.clone();
            for note in &msg.notes {
                message.push('\n');
                message.push_str(note);
            }
            out.push(FileDiagnostic {
                path,
                range: head_range,
                severity: msg.severity,
                code: "compiler".into(),
                message,
                function: msg.function.clone(),
                goal: None,
                answer: None,
                related: Vec::new(),
            });
        }
    }
    out
}

/// Maps paths printed relative to `module_root`, and paths under a copy's folder back to the crate.
pub fn path_mapper(module_root: PathBuf, copy: Option<(PathBuf, PathBuf)>) -> impl Fn(&str) -> PathBuf {
    move |printed: &str| {
        let p = Path::new(printed);
        if let Some((from, to)) = &copy {
            if let Ok(rest) = p.strip_prefix(from) {
                return to.join(rest);
            }
        }
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            module_root.join(p)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler;

    struct Fixed(Vec<&'static str>);
    impl Lines for Fixed {
        fn line(&self, _: &Path, line: u32) -> Option<String> {
            self.0.get(line as usize).map(|s| s.to_string())
        }
    }

    #[test]
    fn maps_goal_to_return() {
        let out = "error: `search` has goals that its tactic doesn't prove
 --> pkg/src/main.rt:2:1
  |
2 | pub fn search(items: &[u32], key: u32) -> Option<usize>
  | ^
    goal returns-then-x-key-clause-hit, line 4 : ⟦(i : ℕ) → result ≡ Some i⟧
found 1 error
";
        let lines = Fixed(vec!["", "pub fn search(items: &[u32], key: u32) -> Option<usize>", "{", "        return Some(low);", "}"]);
        let report = compiler::parse(out);
        let diags = from_report(&report, &path_mapper(PathBuf::from("/m"), None), &lines);
        assert_eq!(diags.len(), 1);
        let d = &diags[0];
        assert_eq!(d.path, PathBuf::from("/m/pkg/src/main.rt"));
        assert_eq!(d.range, Range { start_line: 3, start_col: 8, end_line: 3, end_col: 24 });
        assert!(d.message.contains("returns-then-x-key-clause-hit"));
        assert!(d.message.contains("⟦(i : ℕ) → result ≡ Some i⟧"));
        assert_eq!(d.related[0].range, Range { start_line: 1, start_col: 7, end_line: 1, end_col: 13 });
    }
}
