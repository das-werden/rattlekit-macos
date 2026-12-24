// Modified by das-werden for native macOS support in rattlekit-macos.
//! Runs the rattle-lint binary on fixtures and checks its JSON, SARIF and human output.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn lint(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rattle-lint")).args(args).current_dir(repo()).output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn at(f: &Value) -> (String, u64, u64) {
    (f["rule"].as_str().unwrap().to_string(), f["start"]["line"].as_u64().unwrap(), f["start"]["column"].as_u64().unwrap())
}

#[test]
fn static_rules_json() {
    let (code, out, err) = lint(&["--format", "json", "tests/fixtures/lint_demo"]);
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let mut found: Vec<_> = v["findings"].as_array().unwrap().iter().map(at).collect();
    found.sort();
    let want = vec![
        ("ffi-axiom", 53, 8),
        ("io-without-always", 40, 8),
        ("misleading-pattern", 11, 34),
        ("missing-contract", 6, 8),
        ("mixed-script", 47, 15),
        ("new-in-requires", 24, 17),
        ("proof-axioms", 7, 5),
        ("spaceless-operator", 18, 24),
        ("trivial-clause", 31, 5),
        ("unchecked-unsafe", 37, 5),
        ("unproved-build", 3, 20),
        ("unproved-build", 6, 5),
    ];
    let mut want: Vec<_> = want.into_iter().map(|(r, l, c)| (r.to_string(), l, c)).collect();
    want.sort();
    assert_eq!(found, want, "{out}");
    let sp = v["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "spaceless-operator").unwrap();
    assert_eq!(sp["path"], "tests/fixtures/lint_demo/src/lib.rt");
    assert_eq!(sp["end"]["column"], 27);
}

#[test]
fn sarif_is_well_formed() {
    let (code, out, _) = lint(&["--format", "sarif", "--fail-on", "warning", "tests/fixtures/lint_demo"]);
    assert_eq!(code, 1);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["version"], "2.1.0");
    let run = &v["runs"][0];
    let rules = run["tool"]["driver"]["rules"].as_array().unwrap();
    assert!(rules.iter().any(|r| r["id"] == "unproved-goal"));
    let results = run["results"].as_array().unwrap();
    assert_eq!(results.len(), 12);
    for r in results {
        let idx = r["ruleIndex"].as_u64().unwrap() as usize;
        assert_eq!(rules[idx]["id"], r["ruleId"]);
        let region = &r["locations"][0]["physicalLocation"]["region"];
        assert!(region["startLine"].as_u64().unwrap() >= 1);
        assert!(region["startColumn"].as_u64().unwrap() >= 1);
        assert_eq!(r["locations"][0]["physicalLocation"]["artifactLocation"]["uriBaseId"], "%SRCROOT%");
    }
}

#[test]
fn human_output_and_filters() {
    let (code, out, _) = lint(&["--rule", "spaceless-operator", "tests/fixtures/lint_demo"]);
    assert_eq!(code, 0);
    assert!(out.contains("warning[spaceless-operator]: `n+1` is one name in AnTT"), "{out}");
    assert!(out.contains("--> tests/fixtures/lint_demo/src/lib.rt:18:24"), "{out}");
    assert!(out.contains("18 |     ensures { result ≡ n+1 }"), "{out}");
    assert!(out.contains("   |                        ^^^"), "{out}");
    assert!(out.contains("0 error(s), 1 warning(s)"), "{out}");
    let (code, _, err) = lint(&["--rule", "nonsense", "."]);
    assert_eq!(code, 2);
    assert!(err.contains("unknown rule nonsense"));
}

#[test]
fn goals_from_a_saved_log() {
    // The log names tests/programs/sorted_search/src/main.rt under the Rattle module; rebuild that
    // layout, with the bug that the log is about.
    let tmp = std::env::temp_dir().join(format!("rattle-lint-log-{}", std::process::id()));
    let src = tmp.join("tests/programs/sorted_search/src");
    std::fs::create_dir_all(&src).unwrap();
    let main = std::fs::read_to_string(repo().join("tests/fixtures/sorted_search/src/main.rt")).unwrap();
    std::fs::write(src.join("main.rt"), main.replace("return Some(mid);", "return Some(low);")).unwrap();
    let (code, out, err) = lint(&[
        "--format", "json",
        "--from-log", "tests/fixtures/logs/wrong_index.log",
        "--module-root", tmp.to_str().unwrap(),
        "--root", tmp.to_str().unwrap(),
        tmp.to_str().unwrap(),
    ]);
    std::fs::remove_dir_all(&tmp).unwrap();
    assert_eq!(code, 1, "{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let goals: Vec<_> = v["findings"].as_array().unwrap().iter().filter(|f| f["rule"] == "unproved-goal").collect();
    assert_eq!(goals.len(), 1, "{out}");
    let g = goals[0];
    assert_eq!(g["path"], "tests/programs/sorted_search/src/main.rt");
    assert_eq!((g["start"]["line"].as_u64(), g["start"]["column"].as_u64(), g["end"]["column"].as_u64()), (Some(20), Some(13), Some(29)));
    assert_eq!(g["goal"]["name"], "returns-then-x-key-clause-hit");
    assert_eq!(g["function"], "search");
}

// The CLI's --proofs mode uses Bazel. Only the editor uses the standalone macOS driver.
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
#[test]
fn unsupported_bazel_checks_never_claim_a_pass() {
    for mode in ["dev", "build"] {
        let (code, _, err) = lint(&["--proofs", mode, "--fail-on", "never", "tests/fixtures/sorted_search"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("Bazel proof checks run only on x86-64 Linux"), "{err}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn goals_from_a_live_proof_check() {
    let home = std::env::var("HOME").unwrap_or_default();
    let rattle = std::env::var("RATTLE_SRC").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(&home).join("tools/rattle-try/src/rattle"));
    if !rattle.join("build/rattle").is_file() {
        if std::env::var_os("RATTLEKIT_REQUIRE_RATTLE").is_some() {
            panic!("no Rattle at {}", rattle.display());
        }
        eprintln!("skipping: no bootstrapped Rattle at {}", rattle.display());
        return;
    }
    let bazel = std::env::var("RATTLE_BAZEL").unwrap_or_else(|_| format!("{home}/tools/rattle-try/bazel"));
    let name = format!("rattlekit_lint_{}", std::process::id());
    let pkg = rattle.join("tests/programs").join(&name);
    let copy = Command::new("cp").args(["-r"]).arg(repo().join("tests/fixtures/sorted_search")).arg(&pkg).status().unwrap();
    assert!(copy.success());
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(pkg.clone());
    for rel in ["BUILD.bazel", "proofs/Lib.antt", "proofs/Invariants.antt"] {
        let p = pkg.join(rel);
        std::fs::write(&p, std::fs::read_to_string(&p).unwrap().replace("sorted_search", &name)).unwrap();
    }
    let main = pkg.join("src/main.rt");
    std::fs::write(&main, std::fs::read_to_string(&main).unwrap().replace("while low < high {", "while low <= high {")).unwrap();
    let (code, out, err) = lint(&["--format", "json", "--proofs", "dev", "--bazel", &bazel, "--root", rattle.to_str().unwrap(), pkg.to_str().unwrap()]);
    assert_eq!(code, 1, "{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let mut goals: Vec<_> = v["findings"].as_array().unwrap().iter().filter(|f| f["rule"] == "unproved-goal").map(|f| (f["goal"]["name"].as_str().unwrap().to_string(), f["start"]["line"].as_u64().unwrap(), f["start"]["column"].as_u64().unwrap())).collect();
    goals.sort();
    assert_eq!(
        goals,
        vec![
            ("in_bounds-items".to_string(), 18, 17),
            ("loop-low-preserved".to_string(), 16, 5),
            ("loop-low-smaller".to_string(), 16, 5),
        ],
        "{out}"
    );
}

/// A module with a stand-in for Bazel, which names two crates and answers each check with a file.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
struct StandIn {
    dir: PathBuf,
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
impl StandIn {
    fn new(tag: &str) -> StandIn {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rattle-lint-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let rule = |class: &str, name: &str, root: &str| {
            let attribute = serde_json::json!([{"name": "root", "stringValue": format!("//:src/{root}")}, {"name": "proves_on_build", "booleanValue": true}]);
            serde_json::json!({"type": "RULE", "rule": {"name": format!("//:{name}"), "ruleClass": class, "attribute": attribute}}).to_string()
        };
        let rules = [rule("_library", "one", "lib.rt"), rule("_dev", "one.dev", "lib.rt"), rule("_binary", "two", "main.rt"), rule("_dev", "two.dev", "main.rt")];
        std::fs::write(dir.join("targets"), rules.join("\n")).unwrap();
        std::fs::write(dir.join("MODULE.bazel"), "").unwrap();
        std::fs::write(dir.join("BUILD.bazel"), "rattle_library(name = \"one\")\nrattle_binary(name = \"two\")\n").unwrap();
        std::fs::write(dir.join("src/lib.rt"), "pub fn a(n: u32) -> u32 { n + 1 }\n").unwrap();
        std::fs::write(dir.join("src/main.rt"), "fn main() {}\n").unwrap();
        let script = "#!/bin/sh\n[ \"$1\" = query ] && exec cat targets\ncase \"$*\" in *//:one*) f=one ;; *) f=two ;; esac\ncat $f.out\nexit $(cat $f.code)\n";
        std::fs::write(dir.join("bazel"), script).unwrap();
        std::fs::set_permissions(dir.join("bazel"), std::fs::Permissions::from_mode(0o755)).unwrap();
        StandIn { dir }
    }

    fn answer(&self, name: &str, output: &str, code: i32) {
        std::fs::write(self.dir.join(format!("{name}.out")), output).unwrap();
        std::fs::write(self.dir.join(format!("{name}.code")), code.to_string()).unwrap();
    }

    fn passes(&self, name: &str) {
        self.answer(name, &format!("{name} passes its trial. Only a build checks the rest, and gives a verdict.\n"), 0);
    }

    fn lint(&self, more: &[&str]) -> (i32, String, String) {
        let bazel = self.dir.join("bazel");
        let mut args = vec!["--proofs", "dev", "--bazel", bazel.to_str().unwrap()];
        args.extend(more);
        args.push(self.dir.to_str().unwrap());
        lint(&args)
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Up to 0.1.3 this printed "0 error(s)" and exited with 0, which CI reads as a pass.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn a_check_with_no_answer_is_no_pass() {
    let s = StandIn::new("noanswer");
    s.passes("one");
    s.passes("two");
    let (code, _, err) = s.lint(&[]);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("//:one passes its trial") && err.contains("//:two passes its trial"), "both crates of the package are checked: {err}");
    // Bazel fails for a reason of its own; also when nothing else would make this fail.
    s.answer("two", "FATAL: the server is gone\n", 37);
    for more in [vec![], vec!["--fail-on", "never"], vec!["--format", "json"]] {
        let (code, _, err) = s.lint(&more);
        assert_eq!(code, 2, "{more:?}: {err}");
        assert!(err.contains("two.dev") && err.contains("neither passed nor said what is wrong") && err.contains("the server is gone"), "{err}");
    }
    // It ends well, and says nothing of the crate: a flag that skips the check, or another crate's word.
    for silent in ["", "one passes its trial. Only a build checks the rest, and gives a verdict.\n", "two has no tests to prove.\n"] {
        s.answer("two", silent, 0);
        assert_eq!(s.lint(&[]).0, 2, "{silent}");
    }
    // Goals are an answer: 1, as before. With another check that has none, 2, and the goals are still told.
    let goal = "error: `a` has goals that its tactic doesn't prove\n --> src/lib.rt:1:1\n  |\n1 | x\n  | ^\n    goal overflow_add-result, line 1 : (args.n + 1) < (2 ^ 32)\n\nfound 1 error\n";
    s.passes("two");
    s.answer("one", goal, 1);
    assert_eq!(s.lint(&[]).0, 1);
    s.answer("two", "", 1);
    let (code, out, _) = s.lint(&[]);
    assert_eq!(code, 2);
    assert!(out.contains("unproved-goal"), "{out}");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nothing_to_check_is_no_pass() {
    let s = StandIn::new("nothing");
    std::fs::write(s.dir.join("targets"), "ERROR: no such package\n").unwrap();
    assert_eq!(s.lint(&[]).0, 2);
    std::fs::remove_file(s.dir.join("BUILD.bazel")).unwrap();
    let (code, _, err) = s.lint(&[]);
    assert!(code == 2 && err.contains("no crate"), "{err}");
}

#[test]
fn saved_log_with_no_answer_is_no_pass() {
    let temp = rattlekit_core::scratch::Scratch::new("rattle-lint-saved-log").unwrap();
    let log = temp.path().join("proof.log");
    std::fs::write(&log, "ERROR: Skipping '//...': error loading package\nERROR: Build did NOT complete successfully\n").unwrap();
    let path = temp.path().to_str().unwrap();
    assert_eq!(lint(&["--from-log", log.to_str().unwrap(), path]).0, 2);
    std::fs::write(&log, "INFO: Build completed successfully, 3 total actions\n").unwrap();
    assert_eq!(lint(&["--from-log", log.to_str().unwrap(), path]).0, 0);
}
