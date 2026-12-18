//! Reads what the Rattle compiler prints: rustc-style errors and the open goals of a proof.
//!
//! A goal error looks like this (from `rattle theorem`, through `bazel run //pkg:name.dev` or a
//! build):
//!
//! ```text
//! error: `search` has goals that its tactic doesn't prove
//!  --> tests/programs/sorted_search/src/main.rt:9:1
//!   |
//! 9 | pub fn search(items: &[u32], key: u32) -> Option<usize>
//!   | ^
//!     given loop-low : search-loop-low → Type κ
//!       this-call : ThisCall
//!       ...
//!     goal returns-then-x-key-clause-hit, line 20 : ⟦(i : ℕ) → ...⟧ where ...
//!     if a goal is false, fix the code, its contract or an invariant
//!     otherwise answer each goal in proofs/, like this:
//!       ...
//! ```
//!
//! Goals carry a line but no column; [`crate::goals`] finds the columns.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Goal {
    /// As printed, like `returns-then-x-key-clause-hit` or `loop-low-preserved`.
    pub name: String,
    /// 1-based line in the function's file.
    pub line: u32,
    /// The statement to prove.
    pub text: String,
    /// What the tactic said about it (its `-- ` lines), such as values that break the goal.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Message {
    pub severity: Severity,
    pub message: String,
    /// The path as printed: relative to the Bazel module's root, or absolute.
    pub file: Option<String>,
    /// 1-based.
    pub line: u32,
    /// 1-based, counted in characters.
    pub column: u32,
    /// The number of carets under the source line, at least 1.
    pub width: u32,
    /// For goal errors, the function that has them.
    pub function: Option<String>,
    pub goals: Vec<Goal>,
    /// What the goals may use (`given` and the facts), as printed.
    pub facts: Vec<String>,
    /// The stub that the compiler suggests pasting into proofs/.
    pub answer: Option<String>,
    /// Any other lines that belong to the message (notes, help).
    pub notes: Vec<String>,
}

impl Message {
    pub fn has_goals(&self) -> bool {
        !self.goals.is_empty()
    }
}

/// What a check printed, read.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub messages: Vec<Message>,
    /// The check finished without errors: `passes its trial`, or nothing to report.
    pub passed: bool,
    /// Axioms that a verdict printed.
    pub axioms: Vec<String>,
    /// Lines that look like failures but no message took (Bazel's own errors, for example).
    pub other_errors: Vec<String>,
}

fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

fn parse_location(rest: &str) -> Option<(String, u32, u32)> {
    // PATH:LINE:COL, where PATH may hold colons.
    let rest = rest.trim();
    let mut parts = rest.rsplitn(3, ':');
    let col = parts.next()?.trim().parse().ok()?;
    let line = parts.next()?.trim().parse().ok()?;
    let file = parts.next()?.to_string();
    Some((file, line, col))
}

fn parse_goal(line: &str) -> Option<Goal> {
    // goal NAME, line N : TEXT
    let rest = line.trim_start().strip_prefix("goal ")?;
    let (name, rest) = rest.split_once(", line ")?;
    let (num, text) = rest.split_once(" : ").unwrap_or((rest.trim(), ""));
    Some(Goal { name: name.trim().to_string(), line: num.trim().parse().ok()?, text: text.trim().to_string(), notes: Vec::new() })
}

pub fn parse(output: &str) -> Report {
    let lines: Vec<String> = output.lines().map(strip_ansi).collect();
    let mut report = Report::default();
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        let (severity, text) = if let Some(t) = line.strip_prefix("error: ") {
            (Severity::Error, t)
        } else if let Some(t) = line.strip_prefix("warning: ") {
            (Severity::Warning, t)
        } else {
            if line.contains("passes its trial") || line.contains("has no tests to prove") {
                report.passed = true;
            } else if let Some(axiom) = line.trim().strip_prefix("axiom ") {
                report.axioms.push(axiom.trim().to_string());
            } else if line.starts_with("ERROR: ") && !line.contains("Build did NOT complete") {
                report.other_errors.push(line.clone());
            }
            i += 1;
            continue;
        };
        if text.starts_with("aborting") {
            i += 1;
            continue;
        }
        let mut msg = Message {
            severity,
            message: text.trim().to_string(),
            file: None,
            line: 0,
            column: 0,
            width: 1,
            function: None,
            goals: Vec::new(),
            facts: Vec::new(),
            answer: None,
            notes: Vec::new(),
        };
        if let Some(name) = text.strip_prefix('`').and_then(|t| t.split_once("` has goals")).map(|(n, _)| n.to_string()) {
            msg.function = Some(name);
        }
        i += 1;
        let mut saw_location = false;
        let mut in_answer = false;
        // Whether the line before was a goal or ran on from one, so that an indented line continues it.
        let mut after_goal = false;
        let mut answer = String::new();
        while i < lines.len() {
            let l = &lines[i];
            if l.starts_with("error: ") || l.starts_with("warning: ") || l.starts_with("found ") || l.starts_with("INFO: ") || l.starts_with("ERROR: ") || l.starts_with("Target ") {
                break;
            }
            let trimmed = l.trim_start();
            if !saw_location {
                if let Some(rest) = trimmed.strip_prefix("--> ") {
                    if let Some((file, ln, col)) = parse_location(rest) {
                        msg.file = Some(file);
                        msg.line = ln;
                        msg.column = col;
                        saw_location = true;
                        i += 1;
                        continue;
                    }
                }
            }
            // The source excerpt: `N | text` and `  | ^^^`.
            if let Some((left, right)) = l.split_once('|') {
                let left = left.trim();
                if left.is_empty() || left.chars().all(|c| c.is_ascii_digit()) {
                    let carets = right.trim();
                    if !carets.is_empty() && carets.chars().all(|c| c == '^' || c == '-' || c == ' ') {
                        let n = carets.chars().filter(|&c| c == '^').count() as u32;
                        if n > 0 && msg.width == 1 {
                            msg.width = n;
                        }
                    }
                    i += 1;
                    continue;
                }
            }
            if trimmed.starts_with("goal ") {
                if let Some(goal) = parse_goal(trimmed) {
                    msg.goals.push(goal);
                    in_answer = false;
                    after_goal = true;
                    i += 1;
                    continue;
                }
            }
            if trimmed.starts_with("if a goal is false") {
                after_goal = false;
                i += 1;
                continue;
            }
            // "otherwise answer each goal in proofs/, like this:", or "or answer .." after the hint
            // about the default tactic.
            if trimmed.starts_with("otherwise answer each goal") || trimmed.starts_with("or answer each goal") {
                in_answer = true;
                after_goal = false;
                i += 1;
                continue;
            }
            if in_answer {
                answer.push_str(l.strip_prefix("      ").unwrap_or(trimmed));
                answer.push('\n');
            } else if after_goal && !trimmed.is_empty() && l.starts_with("      ") {
                // A goal's text that runs onto further lines, or the tactic's notes on it.
                let last = msg.goals.last_mut().unwrap();
                if let Some(note) = trimmed.strip_prefix("--") {
                    last.notes.push(note.trim().to_string());
                } else if let Some(prev) = last.notes.last_mut() {
                    prev.push(' ');
                    prev.push_str(trimmed);
                } else {
                    last.text.push(' ');
                    last.text.push_str(trimmed);
                }
            } else if msg.function.is_some() && msg.goals.is_empty() && !trimmed.is_empty() {
                msg.facts.push(trimmed.to_string());
            } else if !trimmed.is_empty() {
                after_goal = false;
                msg.notes.push(trimmed.to_string());
            }
            i += 1;
        }
        if !answer.trim().is_empty() {
            msg.answer = Some(answer.trim_end().to_string());
        }
        report.messages.push(msg);
    }
    if report.messages.iter().any(|m| m.severity == Severity::Error) {
        report.passed = false;
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOALS: &str = "INFO: Running command line: bazel-bin/x.dev
error: `search` has goals that its tactic doesn't prove
 --> tests/programs/p/src/main.rt:9:1
  |
9 | pub fn search(items: &[u32], key: u32) -> Option<usize>
  | ^
    given loop-low : search-loop-low → Type κ
      this-call : ThisCall
      mid : { result : ℕ; is : mid.result ≡ loop-low.low + ((loop-low.high - loop-low.low) / 2); }
    goal in_bounds-items, line 18 : mid.result < (length args.items.now)
    goal loop-low-preserved, line 16 : search.loop-low { low = if-x-key-2.low; }
    if a goal is false, fix the code, its contract or an invariant
    otherwise answer each goal in proofs/, like this:
      from RattleGenerated.Prelude use ThisTarget
      mod proofs ⦃this_target : ThisTarget⦄ where
      search-in_bounds-items known = grind_qf

found 1 error
";

    #[test]
    fn reads_goals() {
        let r = parse(GOALS);
        assert!(!r.passed);
        assert_eq!(r.messages.len(), 1);
        let m = &r.messages[0];
        assert_eq!(m.function.as_deref(), Some("search"));
        assert_eq!(m.file.as_deref(), Some("tests/programs/p/src/main.rt"));
        assert_eq!((m.line, m.column, m.width), (9, 1, 1));
        assert_eq!(m.goals.len(), 2);
        assert_eq!(m.goals[0], Goal { name: "in_bounds-items".into(), line: 18, text: "mid.result < (length args.items.now)".into(), notes: vec![] });
        assert_eq!(m.goals[1].line, 16);
        assert_eq!(m.facts.len(), 3);
        assert!(m.answer.as_deref().unwrap().ends_with("search-in_bounds-items known = grind_qf"));
    }

    #[test]
    fn reads_type_errors() {
        let out = "error: expected `bool`, found `u32`
  --> tests/programs/p/src/main.rt:18:23
   |
18 |         let x: bool = items[mid];
   |                       ^^^^^^^^^^

error: expected `;`
  --> /tmp/x/src/main.rt:18:9
   |
18 |         let x = items[mid];
   |         ^^^

found 2 errors
";
        let r = parse(out);
        assert_eq!(r.messages.len(), 2);
        assert_eq!((r.messages[0].line, r.messages[0].column, r.messages[0].width), (18, 23, 10));
        assert_eq!(r.messages[1].file.as_deref(), Some("/tmp/x/src/main.rt"));
        assert_eq!(r.messages[1].width, 3);
    }

    #[test]
    fn reads_goals_with_no_proofs_folder() {
        let out = "error: `deposit` has goals that proofs/ doesn't answer
 --> tests/programs/l/src/main.rt:9:1
  |
9 | pub fn deposit(balance: u32, amount: u32) -> u32
  | ^
    goal overflow_add-result, line 12 : (args.balance + args.amount) < (2 ^ 32)
      -- change the statement, or bring in a hypothesis that rules out the values shown
      -- at `known.args.balance` = `4294967295`, `known.args.amount` = `1`
    goal returns, line 12 : ⟦result ≡ balance + amount⟧ where balance = args.balance
    to have the default tactic try every goal, put this line in proofs/Lib.antt:
      pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic
    or answer each goal in proofs/, like this:
      from RattleGenerated.Prelude use ThisTarget
      deposit-overflow_add-result known = grind_qf

found 1 error
";
        let r = parse(out);
        let m = &r.messages[0];
        assert_eq!(m.function.as_deref(), Some("deposit"));
        assert_eq!(m.goals.len(), 2);
        assert_eq!(m.goals[0].text, "(args.balance + args.amount) < (2 ^ 32)");
        assert_eq!(m.goals[0].notes[1], "at `known.args.balance` = `4294967295`, `known.args.amount` = `1`");
        assert_eq!(m.goals[1].text, "⟦result ≡ balance + amount⟧ where balance = args.balance");
        assert!(m.notes.iter().any(|n| n.contains("default_tactic")));
        assert!(m.answer.as_deref().unwrap().ends_with("grind_qf"));
    }

    #[test]
    fn reads_a_pass() {
        let r = parse("p passes its trial. Only a build checks the rest, and gives a verdict.\n");
        assert!(r.passed);
        assert!(r.messages.is_empty());
    }
}
