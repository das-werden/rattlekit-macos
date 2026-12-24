// SPDX-License-Identifier: Apache-2.0
//! Native `mir` and `prove` print Rattle diagnostics directly, followed on failure
//! by a Python exception from the macOS driver. Only the compiler has source spans.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rattlekit_core::diagnostics::{self, Disk};
use rattlekit_core::{compiler, goals, project};
use tower_lsp::lsp_types::{Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, Location, Url};

use crate::server::to_lsp;

/// Recognize the proof record form `search generics = record { … }` and its
/// direct fields. A tactic can fail several lines after the field's name.
fn proof_field(path: &Path, line: u32) -> Option<(String, String)> {
    let source = std::fs::read_to_string(path).ok()?;
    let (mut function, mut field) = (None, None);
    for (n, row) in source.lines().enumerate() {
        let text = row.split_once("--").map_or(row, |(code, _)| code).trim();
        if text == "}" {
            function = None;
            field = None;
        } else if let Some((lhs, rhs)) = text.split_once(" = ") {
            if rhs.trim() == "record {" {
                function = lhs.split_whitespace().next();
                field = None;
            } else if function.is_some() && !lhs.contains(char::is_whitespace) {
                field = Some(lhs);
            }
        }
        if n == line as usize {
            return Some((function?.to_string(), field?.to_string()));
        }
        if text.ends_with(';') {
            field = None;
        }
    }
    None
}

pub fn parse(log: &str, root: &Path) -> Vec<(PathBuf, Diagnostic)> {
    let log = log.split("Traceback (most recent call last):").next().unwrap_or_default();
    // Standalone theorem checks omit the "otherwise" that Bazel's proof trial
    // prints. Keep suggested proof stubs separate from the final goal.
    let mut report = compiler::parse(&log.replace("\n    answer each goal in proofs/", "\n    otherwise answer each goal in proofs/"));
    for msg in &mut report.messages {
        // The solver can print a large term, statistics and import lists. Prefer
        // the actual counterexample over suggestions for tactics and imports.
        if let Some((reason, _)) = msg.message.split_once(". It read ") {
            msg.message = format!("{reason}.");
        }
        if let Some(i) = msg.notes.iter().position(|n| n.contains("the goal fails")) {
            msg.notes = vec![msg.notes.swap_remove(i)];
        } else {
            msg.notes.retain(|n| !n.starts_with("(to paste this, add:") && !n.starts_with("these don't unfold"));
            msg.notes.truncate(1);
        }
    }

    let map = |name: &str| project::canonical(&root.join(name));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for mut item in diagnostics::from_report(&report, &map, &Disk) {
        // AnTT points to the failed tactic. Give its goal's name in Problems,
        // even if the user has not opened the proof yet.
        if item.path.extension().is_some_and(|ext| ext == "antt") && item.message.contains("goal") {
            if let Some((_, name)) = proof_field(&item.path, item.range.start_line) {
                if let Some(summary) = goals::summary(&name) {
                    item.message = format!("{summary} (`{name}`)\n{}", item.message);
                }
            }
        }
        if let Some((end, _)) = item.message.char_indices().nth(600) {
            item.message.truncate(end);
            item.message.push('…');
        }
        if seen.insert((item.path.clone(), item.range, item.code.clone(), item.message.clone())) {
            let mut diagnostic = to_lsp(&item, &Disk);
            diagnostic.source = Some("rattle-macos".into());
            out.push((item.path, diagnostic));
        }
    }
    out
}

/// A second check without the proof provides a map of *all* obligations. Only
/// mirror a real error when that map identifies one source span unambiguously.
pub fn mirrors(issues: &[(PathBuf, Diagnostic)], goals_log: &str, source: &Path) -> Vec<(PathBuf, Diagnostic)> {
    let source = project::canonical(source);
    let root = source.parent().unwrap_or(Path::new("."));
    let map = |name: &str| project::canonical(&root.join(name));
    let report = compiler::parse(goals_log);
    let goals = diagnostics::from_report(&report, &map, &Disk);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (path, issue) in issues {
        if issue.severity != Some(DiagnosticSeverity::ERROR) || !path.extension().is_some_and(|ext| ext == "antt") {
            continue;
        }
        let Some((function, field)) = proof_field(path, issue.range.start.line) else { continue };
        let mut matches = goals.iter().filter(|g| {
            g.path == source && g.function.as_ref() == Some(&function) && g.goal.as_ref().is_some_and(|goal| goal.name == field)
        });
        let Some(target) = matches.next() else { continue };
        if matches.next().is_some() || !seen.insert((function.clone(), field.clone())) {
            continue;
        }
        let Ok(uri) = Url::from_file_path(path) else { continue };
        let mut d = to_lsp(target, &Disk);
        d.source = Some("rattle-macos".into());
        d.message = format!("Proof of `{function}` failed at `{field}`.\n{}", issue.message);
        d.related_information = Some(vec![DiagnosticRelatedInformation {
            location: Location::new(uri, issue.range),
            message: format!("Check the proof of `{field}` here."),
        }]);
        // A generated proof stub from the second check would replace the user's proof.
        d.data = None;
        out.push((source.clone(), d));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlekit_core::scratch::Scratch;
    use tower_lsp::lsp_types::Position;

    #[test]
    fn native_proof_keeps_the_counterexample_and_converts_unicode_once() {
        let scratch = Scratch::new("rattle-proof").unwrap();
        let file = scratch.path().join("Lib.antt");
        std::fs::write(&file, "search g = record {\nprove-2 = λ 𝓁. omega;\n}\n").unwrap();
        let msg = format!("error: goal failed. It read 28 hypotheses.\n --> {}:2:16\n  |                ^^^^^\n      The hypotheses hold, and the goal fails at width 1\n", file.display());
        let items = parse(&format!("{msg}{msg}Traceback (most recent call last):\n  File \"wrapper.py\""), scratch.path());
        assert_eq!(items.len(), 1);
        let (path, d) = &items[0];
        assert_eq!(path, &project::canonical(&file));
        assert_eq!(d.range.start, Position::new(1, 16));
        assert_eq!(d.range.end, Position::new(1, 21));
        assert!(d.message.contains("prove-2") && d.message.ends_with("width 1"));
        assert!(!d.message.contains("hypotheses.") && !d.message.contains("Traceback"));
    }

    #[test]
    fn relative_mir_path_and_no_location() {
        let log = "error: expected `u8`, found `bool`\n  --> my code.rt:13:10\n   |          ^^^^^\nfound 1 error\n";
        let items = parse(log, Path::new("/example"));
        let (path, d) = &items[0];
        assert_eq!(path, Path::new("/example/my code.rt"));
        assert_eq!(d.severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(d.range.start, Position::new(12, 9));
        assert_eq!(d.range.end, Position::new(12, 14));
        assert!(parse("error: no compiler\n", Path::new(".")).is_empty());
    }

    #[test]
    fn missing_proof_is_reported_on_the_call() {
        let log = "error: `main` has goals that proofs/ doesn't answer\n --> x.rt:10:1\n    goal bump-requires, line 13 : ⟦x < 255⟧\n    answer each goal in proofs/, like this:\n      from RattleGenerated.Prelude use ThisTarget\nfound 1 error\n";
        let items = parse(log, Path::new("/example"));
        let d = &items[0].1;
        assert_eq!(d.range.start.line, 12);
        assert!(d.message.contains("bump-requires") && !d.message.contains("Prelude"));
    }

    #[test]
    fn mirror_requires_a_unique_match_for_the_function_and_field() {
        let scratch = Scratch::new("rattle-mirror").unwrap();
        let source = scratch.path().join("search.rt");
        std::fs::write(&source, "fn other() {}\nfn search() {\n    return 3;\n}").unwrap();
        std::fs::write(scratch.path().join("Lib.antt"), "search g = record {\n  returns = λ k.\n    let x = k.value in omega;\n}").unwrap();
        let issues = parse("error: goal failed\n --> Lib.antt:3:24\n", scratch.path());
        let log = "error: `other` has goals\n --> search.rt:1:1\n    goal returns, line 1 : whatever\nerror: `search` has goals\n --> search.rt:2:1\n    goal returns, line 3 : result ≡ 2\n";
        let items = mirrors(&issues, log, &source);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].1.range.start, Position::new(2, 4));
        let link = &items[0].1.related_information.as_ref().unwrap()[0].location;
        assert_eq!(link.uri.to_file_path().unwrap(), issues[0].0);
        assert_eq!(link.range, issues[0].1.range);
        assert!(mirrors(&issues, &log.repeat(2), &source).is_empty());
        assert!(mirrors(&issues, &log.replace("`search`", "`different`"), &source).is_empty());
    }
}
