//! rattle-lint's rules. Each reads Rattle's own structures (the outline of `.rt` files, the
//! `rattle_*` rules of BUILD files, and the compiler's report), not just lines of text.
//!
//! The rules come from Rattle's documentation: the guide and reference for contracts and marks,
//! `docs/THREAT_MODEL.md` and `docs/THREAT_MODEL_DETAILS.md` ("Contracts that mislead", "With
//! foreign code") for the rest.

use std::path::Path;

use crate::compiler::Severity;
use crate::diagnostics::{FileDiagnostic, Range, Related};
use crate::outline::{self, Clause, Item, ItemKind, Outline, Span};
use crate::project;

pub struct Rule {
    pub id: &'static str,
    pub severity: Severity,
    pub summary: &'static str,
    pub help: &'static str,
}

pub const RULES: &[Rule] = &[
    Rule {
        id: "unproved-goal",
        severity: Severity::Error,
        summary: "A goal that the crate's tactic and proofs don't prove.",
        help: "Read the goal and the facts the compiler prints. If the goal is false, fix the code, its contract or an invariant; otherwise answer it in proofs/.",
    },
    Rule {
        id: "compile-error",
        severity: Severity::Error,
        summary: "An error that the compiler reported while checking proofs.",
        help: "Fix the error; no proof is checked until the crate compiles.",
    },
    Rule {
        id: "unproved-build",
        severity: Severity::Warning,
        summary: "A build file, flag or script that skips proofs.",
        help: "`proved = False`, `proves_on_build = False`, `unproved = [..]` and `rattle build --unproved` build code that no theorem covers; in Rattle such code can corrupt memory even when it is safe. Keep them out of release paths.",
    },
    Rule {
        id: "ffi-axiom",
        severity: Severity::Warning,
        summary: "A foreign function, whose contract is taken as an axiom.",
        help: "A verified program that calls foreign code assumes each foreign contract; one false axiom voids every guarantee, memory safety included (THREAT_MODEL.md, With foreign code). A clause-free import is assumed safe at any arguments. Read each contract as the logic means it, and prefer `&mut` or `requires*` for pointers.",
    },
    Rule {
        id: "proof-axioms",
        severity: Severity::Note,
        summary: "A crate that lets its proofs use axioms.",
        help: "Every verdict that depends on this crate holds only if these axioms do (THREAT_MODEL.md, With axioms in proofs).",
    },
    Rule {
        id: "missing-contract",
        severity: Severity::Warning,
        summary: "A public function in a `#![total]` crate with no `requires` or `ensures`.",
        help: "Its proof shows only that it is safe and total; it promises callers nothing about its result. State what it computes with `ensures`.",
    },
    Rule {
        id: "unchecked-unsafe",
        severity: Severity::Warning,
        summary: "An `unsafe` block in a function that has no contract.",
        help: "Rattle verifies unsafe code, but the facts it relies on have to come from the function's contract. With none, it must hold for any argument, which usually needs a proof by hand; state the precondition with `requires` or `requires*`.",
    },
    Rule {
        id: "misleading-pattern",
        severity: Severity::Warning,
        summary: "A constant's name or a suffixed literal in a clause's pattern, which binds a variable and matches anything.",
        help: "`Some LIMIT ↦ ..` matches any `Some`, and so do `Some 1u8`, `Some -1` and `Some 'a'` (THREAT_MODEL_DETAILS.md, Contracts that mislead). Compare instead: `result ≡ Some types.LIMIT`.",
    },
    Rule {
        id: "spaceless-operator",
        severity: Severity::Warning,
        summary: "An operator with no spaces around it in a clause, which AnTT reads as part of a name.",
        help: "In AnTT, `n+1` and `x∷[]` are single names. Put spaces around every operator: `n + 1`, `x ∷ []`.",
    },
    Rule {
        id: "new-in-requires",
        severity: Severity::Warning,
        summary: "A reference's `.new` in a precondition.",
        help: "`.new` is the value when the borrow ends, so a `requires` that reads it can make the contract empty (THREAT_MODEL_DETAILS.md). Use `.old` for the value at the call.",
    },
    Rule {
        id: "io-without-always",
        severity: Severity::Warning,
        summary: "A function with `requires io` or `ensures io` but no `always io`.",
        help: "Without `always io`, a function may do any IO between its start and its end; `ensures io { .. }` alone allows any system call (THREAT_MODEL_DETAILS.md).",
    },
    Rule {
        id: "trivial-clause",
        severity: Severity::Warning,
        summary: "`ensures { ⊤ }`, which says nothing, or `requires { ⊥ }`, which no caller can meet.",
        help: "A clause that is `⊤` leaves no goal, and a `requires` that is `⊥` makes every claim about the function vacuous.",
    },
    Rule {
        id: "hash-collision",
        severity: Severity::Warning,
        summary: "A claim that allows an unnamed hash collision, which is always true.",
        help: "`result ≡ file ⊎ Collision` holds of any result, since some two inputs always share a hash. Name the inputs: `result ≡ file ⊎ Collide result file` (REFERENCE.md).",
    },
    Rule {
        id: "mixed-script",
        severity: Severity::Warning,
        summary: "A name that mixes Latin letters with look-alike Cyrillic or Greek ones.",
        help: "A name can look like another, such as `result`, through a letter from another alphabet (THREAT_MODEL_DETAILS.md). Retype it in one script.",
    },
];

pub fn rule(id: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.id == id)
}

/// The 0-based line and character column of a byte offset.
pub fn line_col(text: &str, offset: usize) -> (u32, u32) {
    let offset = offset.min(text.len());
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    (line, text[start..offset].chars().count() as u32)
}

pub fn range_of(text: &str, start: usize, end: usize) -> Range {
    let (sl, sc) = line_col(text, start);
    let (el, ec) = line_col(text, end.max(start));
    Range { start_line: sl, start_col: sc, end_line: el, end_col: ec }
}

fn finding(rule_id: &'static str, path: &Path, text: &str, span: Span, message: String) -> FileDiagnostic {
    FileDiagnostic {
        path: path.to_path_buf(),
        range: range_of(text, span.start, span.end),
        severity: rule(rule_id).map(|r| r.severity).unwrap_or(Severity::Warning),
        code: rule_id.to_string(),
        message,
        function: None,
        goal: None,
        answer: None,
        related: Vec::new(),
    }
}

/// What a file's crate says about it.
#[derive(Clone, Debug, Default)]
pub struct CrateFacts {
    /// The crate root has `#![total]`.
    pub total: bool,
    /// The crate root has `#![dialect(Rust)]`, or the file is a `.rs` file.
    pub rust_dialect: bool,
}

impl CrateFacts {
    pub fn of_root(root: &Outline) -> Self {
        CrateFacts {
            total: root.has_inner_attr("total"),
            rust_dialect: root.inner_attrs.iter().any(|a| a.name == "dialect" && a.text.contains("Rust")),
        }
    }
}

/// Lints a `.rt` or `.rs` file.
pub fn lint_source(path: &Path, text: &str, facts: &CrateFacts) -> Vec<FileDiagnostic> {
    let outline = outline::parse(text);
    let own = CrateFacts::of_root(&outline);
    let facts = CrateFacts {
        total: facts.total || own.total,
        rust_dialect: facts.rust_dialect || own.rust_dialect || path.extension().is_some_and(|e| e == "rs"),
    };
    let mut out = Vec::new();
    walk(&outline.items, None, path, text, &facts, &mut out);
    out
}

fn walk(items: &[Item], parent: Option<&Item>, path: &Path, text: &str, facts: &CrateFacts, out: &mut Vec<FileDiagnostic>) {
    for item in items {
        match item.kind {
            ItemKind::Fn => lint_fn(item, parent, path, text, facts, out),
            ItemKind::ExternBlock => {
                for f in item.children.iter().filter(|c| c.kind == ItemKind::Fn) {
                    ffi(f, item.abi.as_deref().unwrap_or("C"), path, text, out);
                }
            }
            _ => {}
        }
        for clause in &item.clauses {
            lint_clause_text(clause, path, text, out);
        }
        if !matches!(item.kind, ItemKind::ExternBlock) {
            walk(&item.children, Some(item), path, text, facts, out);
        }
    }
}

fn ffi(f: &Item, abi: &str, path: &Path, text: &str, out: &mut Vec<FileDiagnostic>) {
    let what = if f.has_contract() {
        format!("the contract of foreign function `{}` (extern \"{abi}\") is taken as an axiom; a false one voids every guarantee", f.name)
    } else {
        format!("foreign function `{}` (extern \"{abi}\") has no contract, so it is assumed safe at any arguments, to return valid values and not to exit", f.name)
    };
    out.push(finding("ffi-axiom", path, text, f.name_span, what));
}

fn lint_fn(item: &Item, parent: Option<&Item>, path: &Path, text: &str, facts: &CrateFacts, out: &mut Vec<FileDiagnostic>) {
    // extern "C" fn with a body is exported; an extern fn without body outside a block is an import.
    if item.abi.is_some() && item.body.is_none() {
        ffi(item, item.abi.as_deref().unwrap_or("C"), path, text, out);
    }
    let in_trait_impl = parent.is_some_and(|p| p.kind == ItemKind::Impl && p.name.contains(" for "));
    let in_trait = parent.is_some_and(|p| p.kind == ItemKind::Trait);
    let has_contract = item.has_contract();
    let has_spec = item.clauses.iter().any(|c| c.keyword == "spec");

    if facts.total
        && !facts.rust_dialect
        && item.is_pub
        && !in_trait_impl
        && !in_trait
        && item.name != "main"
        && !item.has_attr("test")
        && !item.has_attr("partial")
        && item.body.is_some()
        && !item.clauses.iter().any(|c| c.keyword == "requires" || c.keyword == "ensures" || c.keyword == "spec")
    {
        out.push(finding(
            "missing-contract",
            path,
            text,
            item.name_span,
            format!("`{}` is public in a `#![total]` crate but has no `requires` or `ensures`: its proof only shows it safe and total", item.name),
        ));
    }

    if !has_contract && !has_spec && !in_trait_impl {
        for block in &item.unsafe_blocks {
            let span = Span::new(block.start, block.start + "unsafe".len());
            let mut f = finding(
                "unchecked-unsafe",
                path,
                text,
                span,
                format!("`unsafe` block in `{}`, which has no contract: nothing states what it relies on", item.name),
            );
            f.function = Some(item.name.clone());
            f.related.push(Related { path: path.to_path_buf(), range: range_of(text, item.name_span.start, item.name_span.end), message: format!("`{}` has no `requires` or `ensures`", item.name) });
            out.push(f);
        }
    }

    // io clauses
    let named = |kw: &str, name: &str| item.clauses.iter().any(|c| c.keyword == kw && c.name.as_deref() == Some(name));
    if (named("requires", "io") || named("ensures", "io")) && !named("always", "io") && item.name != "main" {
        out.push(finding(
            "io-without-always",
            path,
            text,
            item.name_span,
            format!("`{}` has an `io` clause but no `always io`, so it may make any system call", item.name),
        ));
    }

    for clause in &item.clauses {
        let body = clause.body.trim();
        if clause.keyword == "ensures" && !clause.star && (body == "⊤" || body == "Unit") {
            out.push(finding("trivial-clause", path, text, clause.span, format!("`ensures {{ {body} }}` on `{}` says nothing", item.name)));
        }
        if clause.keyword == "requires" && !clause.star && body == "⊥" {
            out.push(finding("trivial-clause", path, text, clause.span, format!("`requires {{ ⊥ }}` on `{}`: no caller can meet it, so its contract is vacuous", item.name)));
        }
        if clause.keyword == "requires" {
            let clean = without_comments_and_strings(&clause.body);
            let mut from = 0;
            while let Some(i) = clean[from..].find(".new") {
                let at = from + i;
                let after = clean[at + 4..].chars().next();
                if after.map_or(true, |c| !(c.is_alphanumeric() || c == '_' || c == '-')) {
                    let start = clause.body_span.start + at;
                    out.push(finding(
                        "new-in-requires",
                        path,
                        text,
                        Span::new(start, start + 4),
                        "`.new` in a `requires` is the value when the borrow ends, which can make the contract empty; use `.old`".into(),
                    ));
                }
                from = at + 4;
            }
        }
    }
}

/// The clause's text with comments and strings blanked, byte for byte.
fn without_comments_and_strings(body: &str) -> String {
    let bytes = body.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    let mut depth = 0usize;
    let mut line = false;
    let mut string = false;
    while i < bytes.len() {
        let b = bytes[i];
        let n = *bytes.get(i + 1).unwrap_or(&0);
        if line {
            if b == b'\n' {
                line = false;
            } else {
                out[i] = b' ';
            }
        } else if depth > 0 {
            if b == b'-' && n == b'}' {
                depth -= 1;
                out[i] = b' ';
                out[i + 1] = b' ';
                i += 1;
            } else if b == b'{' && n == b'-' {
                depth += 1;
            } else if b != b'\n' {
                out[i] = b' ';
            }
        } else if string {
            if b == b'"' {
                string = false;
            }
            if b != b'\n' {
                out[i] = b' ';
            }
        } else if b == b'-' && n == b'-' {
            line = true;
            out[i] = b' ';
        } else if b == b'{' && n == b'-' {
            depth = 1;
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 1;
        } else if b == b'"' {
            string = true;
            out[i] = b' ';
        }
        i += 1;
    }
    // Blanking only touched ASCII bytes, so this stays valid UTF-8 where non-ASCII was kept.
    String::from_utf8(out).unwrap_or_else(|_| body.to_string())
}

const OPERATORS: [char; 16] = ['+', '*', '/', '%', '^', '<', '>', '≡', '≢', '≤', '≥', '∷', '→', '×', '⊎', '↦'];

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '?' || c == '\''
}

fn lint_clause_text(clause: &Clause, path: &Path, text: &str, out: &mut Vec<FileDiagnostic>) {
    // Imports (`ghost { from .. use ◌+◌ }`) name operators on purpose.
    let is_import = clause.keyword == "ghost" && clause.name.is_none();
    let clean = without_comments_and_strings(&clause.body);
    let base = clause.body_span.start;
    let chars: Vec<(usize, char)> = clean.char_indices().collect();

    if !is_import {
        // spaceless-operator: NAME op NAME with no spaces, which AnTT reads as one name.
        let mut k = 1;
        while k + 1 < chars.len() {
            let (i, c) = chars[k];
            if OPERATORS.contains(&c) && is_name_char(chars[k - 1].1) && (is_name_char(chars[k + 1].1) || chars[k + 1].1 == '[' || chars[k + 1].1 == '(') {
                // `◌+◌` and `«a+b»` are names on purpose.
                let word_start = (0..k).rev().take_while(|&j| !chars[j].1.is_whitespace()).last().unwrap_or(k);
                let word: String = chars[word_start..].iter().map(|x| x.1).take_while(|c| !c.is_whitespace()).collect();
                if !word.contains('◌') && !word.contains('«') && !word.starts_with("x86") {
                    let end = chars.get(word_start + word.chars().count()).map(|x| x.0).unwrap_or(clean.len());
                    out.push(finding(
                        "spaceless-operator",
                        path,
                        text,
                        Span::new(base + chars[word_start].0, base + end),
                        format!("`{word}` is one name in AnTT, not an expression; put spaces around `{c}`"),
                    ));
                    k = word_start + word.chars().count();
                    let _ = i;
                    continue;
                }
            }
            k += 1;
        }

        // misleading-pattern: `Ctor NAME ↦`, `Ctor 1u8 ↦`, `Ctor -1 ↦`, `Ctor 'a' ↦`, `Ctor E::V ↦`.
        let mut search = 0;
        while let Some(i) = clean[search..].find('↦') {
            let arrow = search + i;
            search = arrow + '↦'.len_utf8();
            // The pattern runs back to `[`, `|` or the start.
            let pat_start = clean[..arrow].rfind(['[', '|', ';']).map(|j| j + 1).unwrap_or(0);
            let pattern = clean[pat_start..arrow].trim();
            let words: Vec<&str> = pattern.split_whitespace().collect();
            for w in words.iter().skip(1) {
                let w = w.trim_matches(|c| c == '(' || c == ')');
                let bad = (w.len() > 1 && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && w.chars().next().is_some_and(|c| c.is_ascii_uppercase()))
                    || is_suffixed_literal(w)
                    || (w.starts_with('-') && w[1..].chars().all(|c| c.is_ascii_digit()) && w.len() > 1)
                    || (w.starts_with('\'') && w.ends_with('\'') && w.len() >= 3)
                    || w.contains("::");
                if bad {
                    let off = pat_start + clean[pat_start..arrow].find(w).unwrap_or(0);
                    out.push(finding(
                        "misleading-pattern",
                        path,
                        text,
                        Span::new(base + off, base + off + w.len()),
                        format!("`{w}` in this pattern binds a new variable, so the arm matches anything; compare with `≡` instead"),
                    ));
                }
            }
        }

        // hash-collision: `⊎ Collision` with no arguments.
        let mut search = 0;
        while let Some(i) = clean[search..].find("Collision") {
            let at = search + i;
            search = at + 9;
            let before = clean[..at].trim_end();
            let after = clean[at + 9..].trim_start();
            let ends_term = after.is_empty() || after.starts_with(')') || after.starts_with('}') || after.starts_with('×') || after.starts_with('⊎') || after.starts_with('→');
            if before.ends_with('⊎') && ends_term {
                out.push(finding(
                    "hash-collision",
                    path,
                    text,
                    Span::new(base + at, base + at + 9),
                    "`⊎ Collision` with no inputs is always true, since some two inputs share a hash; name them, as in `Collide result file`".into(),
                ));
            }
        }
    }

    // mixed-script: Latin mixed with Cyrillic or Greek look-alikes in one name.
    let mut word = String::new();
    let mut word_start = 0;
    for (i, c) in clean.char_indices().chain(std::iter::once((clean.len(), ' '))) {
        if c.is_alphanumeric() || c == '_' {
            if word.is_empty() {
                word_start = i;
            }
            word.push(c);
        } else if !word.is_empty() {
            if mixes_scripts(&word) {
                out.push(finding(
                    "mixed-script",
                    path,
                    text,
                    Span::new(base + word_start, base + i),
                    format!("`{word}` mixes Latin with Cyrillic or Greek letters, so it may not be the name that it looks like"),
                ));
            }
            word.clear();
        }
    }
}

fn is_suffixed_literal(w: &str) -> bool {
    let digits = w.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits == w.len() {
        return false;
    }
    let suffix = &w[digits..];
    ["u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize"].contains(&suffix)
}

fn mixes_scripts(word: &str) -> bool {
    let latin = word.chars().any(|c| c.is_ascii_alphabetic());
    // Cyrillic, and Greek letters that look Latin (not λ, κ, which are AnTT's on purpose).
    let lookalike = word.chars().any(|c| matches!(c as u32, 0x0400..=0x04FF) || "ΑΒΕΖΗΙΚΜΝΟΡΤΥΧαοιυνρ".contains(c));
    latin && lookalike
}

/// Lints a BUILD file: rules that skip proofs, and axioms.
pub fn lint_build(path: &Path, text: &str) -> Vec<FileDiagnostic> {
    let mut out = Vec::new();
    for r in project::parse_build(text) {
        for (key, span) in &r.attr_spans {
            match key.as_str() {
                "proved" if r.unproved => out.push(finding(
                    "unproved-build",
                    path,
                    text,
                    *span,
                    format!("`{}` has `proved = False`: building it checks no proof, and no verified crate can depend on it", r.name),
                )),
                "proves_on_build" if r.no_proofs_on_build => out.push(finding(
                    "unproved-build",
                    path,
                    text,
                    *span,
                    format!("`{}` has `proves_on_build = False`: only a theorem_test or a verdict checks its proofs", r.name),
                )),
                "unproved" if !r.unproved_modules.is_empty() => out.push(finding(
                    "unproved-build",
                    path,
                    text,
                    *span,
                    format!("`{}` leaves modules unproved: {}; a program that needs the rest gets no verdict", r.name, r.unproved_modules.join(", ")),
                )),
                "axioms" if !r.axioms.is_empty() => out.push(finding(
                    "proof-axioms",
                    path,
                    text,
                    *span,
                    format!("`{}` lets its proofs use axioms: {}; every verdict above it holds only if they do", r.name, r.axioms.join(", ")),
                )),
                _ => {}
            }
        }
    }
    out
}

/// Lints a script, `.bazelrc` or CI file for flags that skip proofs.
pub fn lint_config(path: &Path, text: &str) -> Vec<FileDiagnostic> {
    let mut out = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let is_comment = trimmed.starts_with('#') || trimmed.starts_with("//");
        if !is_comment {
            for (needle, why) in [
                ("--unproved", "`--unproved` builds code that no theorem covers"),
                ("checked=off", "`--define checked=off` skips checks of proofs"),
                ("proved = False", "`proved = False` skips the crate's proofs"),
            ] {
                if let Some(i) = line.find(needle).filter(|&i| line[..i].matches('"').count() % 2 == 0) {
                    // Only where rattle or bazel is involved.
                    if needle != "--unproved" || line.contains("rattle") || line.contains("bazel") {
                        out.push(finding("unproved-build", path, text, Span::new(offset + i, offset + i + needle.len()), why.to_string()));
                    }
                }
            }
        }
        offset += line.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(d: &[FileDiagnostic]) -> Vec<&str> {
        d.iter().map(|d| d.code.as_str()).collect()
    }

    #[test]
    fn missing_contract_only_in_total_crates() {
        let src = "#![total]\npub fn a(x: u8) -> u8 { x }\npub fn b(x: u8) -> u8\n    ensures { result ≡ x }\n{ x }\nfn private() {}\nimpl Clone for S { pub fn clone(&self) -> S { S } }\n";
        let d = lint_source(Path::new("lib.rt"), src, &CrateFacts::default());
        assert_eq!(codes(&d), ["missing-contract"]);
        assert_eq!(d[0].range, Range { start_line: 1, start_col: 7, end_line: 1, end_col: 8 });
        let d = lint_source(Path::new("lib.rt"), &src[10..], &CrateFacts::default());
        assert!(d.is_empty());
    }

    #[test]
    fn unsafe_without_contract() {
        let src = "fn raw(p: *const u8) -> u8 {\n    unsafe { *p }\n}\nfn ok(p: *const u8) -> u8\n    requires* { specs.bytes_at p 1 }\n{\n    unsafe { *p }\n}\n";
        let d = lint_source(Path::new("a.rt"), src, &CrateFacts::default());
        assert_eq!(codes(&d), ["unchecked-unsafe"]);
        assert_eq!(d[0].range, Range { start_line: 1, start_col: 4, end_line: 1, end_col: 10 });
    }

    #[test]
    fn foreign_functions() {
        let src = "extern \"C\" {\n    fn abs(x: i32) -> i32\n        ensures { result ≡ x };\n    fn getpid() -> i32;\n}\n";
        let d = lint_source(Path::new("a.rt"), src, &CrateFacts::default());
        assert_eq!(codes(&d), ["ffi-axiom", "ffi-axiom"]);
        assert!(d[0].message.contains("taken as an axiom"));
        assert!(d[1].message.contains("no contract"));
    }

    #[test]
    fn misleading_clauses() {
        let src = "fn f(x: u8, v: &mut Vec<u8>) -> Option<u8>\n    requires { v.new ≡ v.old }\n    ensures { elim result [ Some LIMIT ↦ ⊤ | None ↦ ⊥ ] }\n    ensures { result ≡ Some n+1 }\n    ensures { result ≡ file ⊎ Collision }\n    ensures { rеsult ≡ None }\n    ensures { ⊤ }\n{ None }\n";
        let d = lint_source(Path::new("a.rt"), src, &CrateFacts::default());
        let mut c = codes(&d);
        c.sort();
        assert_eq!(c, ["hash-collision", "misleading-pattern", "mixed-script", "new-in-requires", "spaceless-operator", "trivial-clause"]);
        let sp = d.iter().find(|d| d.code == "spaceless-operator").unwrap();
        assert!(sp.message.contains("`n+1`"), "{}", sp.message);
        let mp = d.iter().find(|d| d.code == "misleading-pattern").unwrap();
        assert_eq!(mp.range.start_line, 2);
    }

    #[test]
    fn names_with_dashes_and_imports_are_fine() {
        let src = "ghost { from RattleGenerated.Prelude use ◌+◌, ◌≡◌ };\nfn f(x: u8) -> u8\n    ensures { get_elem?-eq-none x ≡ fields_of-x }\n    always io { specs.Own (λ calls. length calls ≤ 1) io.log }\n{ x }\n";
        let d = lint_source(Path::new("a.rt"), src, &CrateFacts::default());
        assert!(d.is_empty(), "{d:#?}");
    }

    #[test]
    fn io_without_always() {
        let src = "pub fn greet() -> u8\n    ensures io { length io.new ≡ 1 }\n{ 1 }\n";
        let d = lint_source(Path::new("a.rt"), src, &CrateFacts::default());
        assert_eq!(codes(&d), ["io-without-always"]);
    }

    #[test]
    fn build_files_and_scripts() {
        let build = "rattle_library(\n    name = \"x\",\n    proved = False,\n    axioms = [\"Prim.Axiom.lem\"],\n)\n";
        let d = lint_build(Path::new("BUILD.bazel"), build);
        assert_eq!(codes(&d), ["unproved-build", "proof-axioms"]);
        assert_eq!(d[0].range, Range { start_line: 2, start_col: 4, end_line: 2, end_col: 18 });
        let d = lint_config(Path::new("ci.sh"), "# rattle build --unproved is fast\nbuild/rattle build --unproved --crate-name x\nbazel test --define checked=off //...\necho \"or build with --define checked=off\"\n");
        assert_eq!(codes(&d), ["unproved-build", "unproved-build"]);
    }
}
