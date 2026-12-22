//! The rule behind "✓ proved": a check of that crate said so, it covered that function, and nothing
//! that the proof rests on has changed. Each test here is a way in which rattlekit up to 0.1.3, or an
//! earlier build of 0.2.0, said "proved" of code that wasn't.
//!
//! They need a bootstrapped Rattle, as `lsp.rs` does. Each has a package of its own, so they run
//! side by side.

mod common;

use std::path::PathBuf;

use common::*;
use serde_json::{json, Value};

const HEAD: &str = "#![targets(\"x86_64-linux\")]\n#![total]\n";
const MAIN: &str = "#[partial]\n#[unconfined]\nfn main() {}\n";
/// No proof can hold: the result is half of `n`.
const FALSE: &str = "pub fn wrong(n: u32) -> u32\n    ensures { result ≡ n + 7 }\n{\n    n / 2\n}\n";
const PROOFS: &str = "from RattleGenerated.Prelude use ThisTarget\nmod proofs ⦃this_target : ThisTarget⦄ where\n\npub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n";
const PROVED: &str = "✓ proved (trial)";
const AGAIN: &str = "▶ prove again (changed since its proof)";

fn build(rules: &str) -> String {
    format!("load(\"//bazel:rules.bzl\", \"rattle_binary\", \"rattle_library\")\n\n{rules}")
}

fn binary(more: &str) -> String {
    build(&format!("rattle_binary(\n    name = \"@NAME@\",\n    deps = [\"//library/std\"],\n{more})\n"))
}

fn start(rattle: &std::path::Path, more: Value) -> Lsp {
    let mut lsp = Lsp::start();
    let mut options = json!({"bazel": bazel(), "niceness": 10, "timeoutSecs": 600, "proofOnSave": false, "checkOnChange": false});
    options.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    lsp.init_with(rattle, options);
    lsp
}

fn open(lsp: &mut Lsp, file: &PathBuf) -> String {
    let u = uri(file);
    lsp.open(&u, &std::fs::read_to_string(file).unwrap());
    u
}

fn titles(lsp: &mut Lsp, u: &str) -> Vec<String> {
    lsp.lenses(u).into_iter().map(|l| l.1).collect()
}

/// 0.1.3 read a comment as part of the attribute's name, and only double-quoted strings. A constant
/// it could never read. Bazel reads them all.
#[test]
fn modules_that_the_rule_leaves_out() {
    let Some(rattle) = rattle_src() else { return };
    let forms = [("comment", "    # No proofs yet.\n    unproved = [\"raw\"],\n", ""), ("quotes", "    unproved = ['raw'],\n", ""), ("constant", "    unproved = LATER,\n", "LATER = [\"raw\"]\n\n")];
    for (tag, attribute, before) in forms {
        let rules = binary(attribute).replace("rattle_binary(\n", &format!("{before}rattle_binary(\n"));
        let pkg = package(&rattle, &format!("out_{tag}"), &[("BUILD.bazel", &rules), ("proofs/Lib.antt", PROOFS), ("src/main.rt", &format!("{HEAD}mod raw;\n{MAIN}")), ("src/raw.rt", FALSE)]);
        let mut lsp = start(&rattle, json!({}));
        let u = open(&mut lsp, &pkg.dir.join("src/raw.rt"));
        let end = lsp.prove(&u);
        assert_eq!(end["state"], "proved", "{tag}: {end}");
        assert!(end["message"].as_str().unwrap().ends_with("but for its unproved modules: raw"), "{end}");
        assert_eq!(titles(&mut lsp, &u), ["not proved: the rule lists this module in `unproved`"], "{tag}");
        assert_eq!(lsp.panel(), ["main proved 0", "raw-wrong unchecked 0"], "{tag}");
    }
}

/// The worst form: a comment above `proved = False` in `build` mode gave a plain "✓ proved".
#[test]
fn a_rule_that_is_not_proved() {
    let Some(rattle) = rattle_src() else { return };
    let rules = binary("    # Proofs come later.\n    proved = False,\n");
    let pkg = package(&rattle, "unproved", &[("BUILD.bazel", &rules), ("src/main.rt", &format!("{HEAD}{FALSE}{MAIN}"))]);
    for mode in ["build", "dev"] {
        let mut lsp = start(&rattle, json!({"proofMode": mode}));
        let u = open(&mut lsp, &pkg.main());
        assert_eq!(lsp.prove(&u)["state"], "built", "{mode}");
        assert_eq!(titles(&mut lsp, &u), ["not proved: the rule has `proved = False`"; 2], "{mode}");
    }
}

/// A package with two crates: each file's own crate is the one that is checked.
#[test]
fn a_library_and_a_binary_in_one_package() {
    let Some(rattle) = rattle_src() else { return };
    let rules = build("rattle_library(\n    name = \"@NAME@_lib\",\n)\n\nrattle_binary(\n    name = \"@NAME@\",\n    deps = [\"//library/std\"],\n)\n");
    let half = "pub fn half(n: u32) -> u32 {\n    n / 2\n}\n";
    let pkg = package(&rattle, "two", &[("BUILD.bazel", &rules), ("proofs/Lib.antt", PROOFS), ("src/lib.rt", &format!("{HEAD}mod shared;\n{half}")), ("src/main.rt", &format!("{HEAD}mod shared;\n{FALSE}{MAIN}")), ("src/shared.rt", half)]);
    let mut lsp = start(&rattle, json!({}));
    let (lib, main, shared) = (open(&mut lsp, &pkg.dir.join("src/lib.rt")), open(&mut lsp, &pkg.main()), open(&mut lsp, &pkg.dir.join("src/shared.rt")));
    let end = lsp.prove(&lib);
    assert_eq!((&end["state"], &end["label"]), (&json!("proved"), &json!(format!("//tests/programs/{0}:{0}_lib", pkg.name))));
    assert_eq!(titles(&mut lsp, &lib), [PROVED]);
    // The library's check says nothing of the binary, nor all of what both have.
    assert_eq!(titles(&mut lsp, &main), ["▶ prove"; 2]);
    assert_eq!(titles(&mut lsp, &shared), ["▶ prove"]);
    let end = lsp.prove(&main);
    assert_eq!((&end["state"], &end["goals"]), (&json!("failed"), &json!(1)), "{end}");
    assert_eq!(titles(&mut lsp, &main), ["✗ 1 goal not proved", PROVED]);
    assert_eq!(titles(&mut lsp, &shared), [PROVED]);
}

/// A folder has files that no crate reads, and a file has functions that a `cfg` leaves out.
#[test]
fn code_that_the_crate_does_not_have() {
    let Some(rattle) = rattle_src() else { return };
    let old = "#[cfg(windows)]\npub fn on_windows(n: u32) -> u32 {\n    n + 1\n}\n#[cfg(feature = \"slow\")]\npub fn slowly(n: u32) -> u32 {\n    n + 1\n}\n#[cfg(feature = \"fast\")]\npub fn fast(n: u32) -> u32 {\n    n / 2\n}\npub fn here(n: u32) -> u32 {\n    n / 2\n}\n";
    let pkg = package(&rattle, "absent", &[("BUILD.bazel", &binary("    crate_features = [\"fast\"],\n")), ("proofs/Lib.antt", PROOFS), ("src/main.rt", &format!("{HEAD}mod old;\n{MAIN}")), ("src/old.rs", old), ("src/orphan.rt", FALSE)]);
    let mut lsp = start(&rattle, json!({}));
    let (old, orphan) = (open(&mut lsp, &pkg.dir.join("src/old.rs")), open(&mut lsp, &pkg.dir.join("src/orphan.rt")));
    assert_eq!(lsp.prove(&old)["state"], "proved");
    let left_out = format!("not checked: its `cfg` leaves it out of `{}`", pkg.name);
    assert_eq!(titles(&mut lsp, &old), [&left_out, &left_out, PROVED, PROVED]);
    assert_eq!(lsp.panel(), ["main proved 0", "old-on_windows unchecked 0", "old-slowly unchecked 0", "old-fast proved 0", "old-here proved 0"]);
    assert_eq!(titles(&mut lsp, &orphan), ["▶ prove"]);
    let end = lsp.prove(&orphan);
    assert_eq!(end["state"], "unavailable");
    assert!(end["message"].as_str().unwrap().contains("no `mod` leads to it"), "{end}");
    assert_eq!(titles(&mut lsp, &orphan), ["▶ prove"]);
}

/// A proof rests on the contracts of other crates, also while an edit of one isn't saved yet.
#[test]
fn a_dependency_changes() {
    let Some(rattle) = rattle_src() else { return };
    let small = format!("{HEAD}pub fn small() -> u32\n    ensures {{ result < 10 }}\n{{\n    3\n}}\n");
    let lib = package(&rattle, "below", &[("BUILD.bazel", &build("rattle_library(\n    name = \"@NAME@\",\n)\n")), ("proofs/Lib.antt", PROOFS), ("src/lib.rt", &small)]);
    let next = format!("{HEAD}pub fn next() -> u32\n    ensures {{ result < 11 }}\n{{\n    {}::small() + 1\n}}\n{MAIN}", lib.name);
    let rules = binary("").replace("\"//library/std\"", &format!("\"//library/std\", \"//tests/programs/{}\"", lib.name));
    let app = package(&rattle, "above", &[("BUILD.bazel", &rules), ("proofs/Lib.antt", PROOFS), ("src/main.rt", &next)]);
    let mut lsp = start(&rattle, json!({}));
    let file = lib.dir.join("src/lib.rt");
    let (below, above) = (open(&mut lsp, &file), open(&mut lsp, &app.main()));
    assert_eq!(lsp.prove(&above)["state"], "proved");
    assert_eq!(titles(&mut lsp, &above), [PROVED; 2]);

    let weaker = small.replace("result < 10", "result < 4294967296").replace("    3\n", "    4294967295\n");
    lsp.change(&below, 2, &weaker);
    assert_eq!(lsp.state(), "changed");
    assert_eq!(titles(&mut lsp, &above), [AGAIN; 2]);
    lsp.change(&below, 3, &small);
    assert_eq!(lsp.state(), "proved", "it is again what was proved");
    assert_eq!(titles(&mut lsp, &above), [PROVED; 2]);

    std::fs::write(&file, &weaker).unwrap();
    lsp.change(&below, 4, &weaker);
    lsp.save(&below);
    assert_eq!(titles(&mut lsp, &above), [AGAIN; 2]);
    // The library's own proof says nothing of the program's.
    assert_eq!(lsp.prove(&below)["state"], "proved");
    assert_eq!(titles(&mut lsp, &above), [AGAIN; 2]);
    let end = lsp.prove(&above);
    assert_eq!((&end["state"], &end["goals"]), (&json!("failed"), &json!(2)), "{end}");
}

/// What a constant is comes from the body of a `const fn`. And with no proof on save, the status bar
/// and the panel have to take "proved" back too.
#[test]
fn a_constant_comes_from_a_body() {
    let Some(rattle) = rattle_src() else { return };
    let text = format!("{HEAD}const fn limit() -> u32 {{\n    10\n}}\nconst LIMIT: u32 = limit();\npub fn above(n: u32) -> u32\n    requires {{ n < 100 }}\n{{\n    n + LIMIT\n}}\n{MAIN}");
    let pkg = package(&rattle, "constant", &[("BUILD.bazel", &binary("")), ("proofs/Lib.antt", PROOFS), ("src/main.rt", &text)]);
    let mut lsp = start(&rattle, json!({}));
    let u = open(&mut lsp, &pkg.main());
    assert_eq!(lsp.prove(&u)["state"], "proved");
    assert_eq!(titles(&mut lsp, &u), [PROVED; 3]);
    let more = text.replace("    10\n", "    4294967295\n");
    lsp.change(&u, 2, &more);
    assert_eq!(titles(&mut lsp, &u), [AGAIN; 3]);
    assert_eq!((lsp.state().as_str(), lsp.panel()), ("changed", vec!["limit changed 0".to_string(), "above changed 0".into(), "main changed 0".into()]));
    std::fs::write(pkg.main(), &more).unwrap();
    lsp.save(&u);
    assert_eq!((lsp.state().as_str(), titles(&mut lsp, &u)), ("changed", vec![AGAIN.to_string(); 3]));
    assert_eq!(lsp.prove(&u)["state"], "failed");
    assert_eq!(titles(&mut lsp, &u), [PROVED, "✗ 1 goal not proved", PROVED]);
}

/// The compiler numbers impls whose headers read the same; both were one name here.
#[test]
fn two_impls_with_one_name() {
    let Some(rattle) = rattle_src() else { return };
    let text = format!("{HEAD}#[derive(Copy, Clone, Drop)]\npub struct Few {{\n    n: u32,\n}}\npub trait Size {{\n    fn size(self) -> u32;\n}}\nimpl Size for Few {{\n    fn size(self) -> u32 {{\n        4\n    }}\n}}\nimpl Size for &Few {{\n    fn size(self) -> u32 {{\n        self.n / 2\n    }}\n}}\n{MAIN}");
    let pkg = package(&rattle, "twins", &[("BUILD.bazel", &binary("")), ("proofs/Lib.antt", PROOFS), ("src/main.rt", &text)]);
    let mut lsp = start(&rattle, json!({}));
    let u = open(&mut lsp, &pkg.main());
    assert_eq!(lsp.prove(&u)["state"], "proved");
    assert_eq!(titles(&mut lsp, &u), [PROVED; 3]);
    let first = text.replace("        4\n", "        self.n + 1\n");
    lsp.change(&u, 2, &first);
    assert_eq!(titles(&mut lsp, &u), [AGAIN; 3]);
    std::fs::write(pkg.main(), &first).unwrap();
    lsp.save(&u);
    assert_eq!(lsp.prove(&u)["state"], "failed");
    assert_eq!(titles(&mut lsp, &u), ["✗ 1 goal not proved", "✗ 1 goal not proved", PROVED]);
}

/// Proofs and BUILD files count as much as code, saved or not, and whoever changes them.
#[test]
fn edits_outside_the_sources() {
    let Some(rattle) = rattle_src() else { return };
    let rules = binary("");
    let pkg = package(&rattle, "beside", &[("BUILD.bazel", &rules), ("proofs/Lib.antt", PROOFS), ("src/main.rt", &format!("{HEAD}{MAIN}"))]);
    let mut lsp = start(&rattle, json!({}));
    let u = open(&mut lsp, &pkg.main());
    let file = pkg.dir.join("proofs/Lib.antt");
    let proofs = uri(&file);
    lsp.notify("textDocument/didOpen", json!({"textDocument": {"uri": proofs, "languageId": "antt", "version": 1, "text": PROOFS}}));
    assert_eq!(lsp.prove(&u)["state"], "proved");
    assert_eq!(titles(&mut lsp, &u), [PROVED]);
    lsp.change(&proofs, 2, &PROOFS.replace("auto as", "nothing as"));
    assert_eq!((titles(&mut lsp, &u), lsp.state().as_str()), (vec![AGAIN.to_string()], "changed"));
    lsp.change(&proofs, 3, PROOFS);
    assert_eq!((titles(&mut lsp, &u), lsp.state().as_str()), (vec![PROVED.to_string()], "proved"));
    // By another program: the client's watcher tells of it, and a lens looks for itself.
    let build = pkg.dir.join("BUILD.bazel");
    let text = std::fs::read_to_string(&build).unwrap();
    std::fs::write(&build, text.replace("deps", "axioms = [\"Prim.Axiom.lem\"], deps")).unwrap();
    assert_eq!(titles(&mut lsp, &u), [AGAIN]);
    lsp.notify("workspace/didChangeWatchedFiles", json!({"changes": [{"uri": uri(&build), "type": 2}]}));
    assert_eq!((lsp.state().as_str(), lsp.panel()), ("changed", vec!["main changed 0".to_string()]));
    std::fs::write(&build, &text).unwrap();
    assert_eq!(titles(&mut lsp, &u), [PROVED], "saved again as it was");
    std::fs::write(pkg.dir.join("proofs/More.antt"), "").unwrap();
    assert_eq!(titles(&mut lsp, &u), [AGAIN], "a new file that the rule takes");
    std::fs::remove_file(pkg.dir.join("proofs/More.antt")).unwrap();

    // With no word from the client, rattle-ls finds out by itself, within some seconds.
    assert_eq!(lsp.prove(&u)["state"], "proved");
    lsp.drain();
    std::fs::write(&build, text.replace("deps", "# ..\n    deps")).unwrap();
    lsp.wait(std::time::Duration::from_secs(8), |v| v["method"] == "rattle/status" && v["params"]["state"] == "changed");
    // Other arguments for Bazel can make it another build.
    assert_eq!(lsp.prove(&u)["state"], "proved");
    let settings = json!({"bazel": bazel(), "bazelArgs": ["--config=other"], "proofOnSave": false, "checkOnChange": false});
    lsp.notify("workspace/didChangeConfiguration", json!({"settings": {"rattle": settings}}));
    assert_eq!((titles(&mut lsp, &u), lsp.state().as_str()), (vec!["▶ prove".to_string()], "changed"));
    assert!(!lsp.panel().iter().any(|f| f.contains("proved")), "{:?}", lsp.panel());
}

/// In `build` mode, what a dependency's proof says is no word on the crate above it; and a build that
/// leaves the proofs out proves nothing.
#[test]
fn builds_that_say_nothing_of_the_crate() {
    let Some(rattle) = rattle_src() else { return };
    let lib = package(&rattle, "badbelow", &[("BUILD.bazel", &build("rattle_library(\n    name = \"@NAME@\",\n)\n")), ("proofs/Lib.antt", PROOFS), ("src/lib.rt", &format!("{HEAD}pub fn small() -> u32\n    ensures {{ result < 10 }}\n{{\n    30\n}}\n"))]);
    let rules = binary("").replace("\"//library/std\"", &format!("\"//library/std\", \"//tests/programs/{}\"", lib.name));
    let app = package(&rattle, "goodabove", &[("BUILD.bazel", &rules), ("proofs/Lib.antt", PROOFS), ("src/main.rt", &format!("{HEAD}pub fn next() -> u32 {{\n    {}::small()\n}}\n{MAIN}", lib.name))]);
    let mut lsp = start(&rattle, json!({"proofMode": "build"}));
    let u = open(&mut lsp, &app.main());
    let end = lsp.prove(&u);
    assert_eq!((&end["state"], &end["goals"]), (&json!("failed"), &json!(1)), "{end}");
    let said = titles(&mut lsp, &u);
    assert!(said.iter().all(|t| t != "✓ proved"), "{said:?}");

    let good = package(&rattle, "codeonly", &[("BUILD.bazel", &build("rattle_library(\n    name = \"@NAME@\",\n)\n")), ("proofs/Lib.antt", PROOFS), ("src/lib.rt", &format!("{HEAD}{FALSE}"))]);
    for arguments in [json!(["--output_groups=code"]), json!(["--nobuild"])] {
        let mut lsp = start(&rattle, json!({"proofMode": "build", "bazelArgs": arguments}));
        let u = open(&mut lsp, &good.dir.join("src/lib.rt"));
        let end = lsp.prove(&u);
        assert!(matches!(end["state"].as_str(), Some("partly" | "error")), "{arguments}: {end}");
        assert_eq!(titles(&mut lsp, &u).iter().filter(|t| t.contains("✓")).count(), 0, "{arguments}");
    }
}

/// A verdict, on a library and on a program.
#[test]
fn a_build_that_proves() {
    let Some(rattle) = rattle_src() else { return };
    let half = "pub fn half(n: u32) -> u32 {\n    n / 2\n}\n#[test]\nfn halves() {}\n";
    let rules = build("rattle_library(\n    name = \"@NAME@_lib\",\n)\n\nrattle_binary(\n    name = \"@NAME@\",\n    deps = [\"//library/std\"],\n)\n");
    let pkg = package(&rattle, "verdict", &[("BUILD.bazel", &rules), ("proofs/Lib.antt", PROOFS), ("src/lib.rt", &format!("{HEAD}{half}")), ("src/main.rt", &format!("{HEAD}{MAIN}"))]);
    let mut lsp = start(&rattle, json!({"proofMode": "build"}));
    let (lib, main) = (open(&mut lsp, &pkg.dir.join("src/lib.rt")), open(&mut lsp, &pkg.main()));
    for u in [&lib, &main] {
        let end = lsp.prove(u);
        assert_eq!(end["state"], "proved", "{end}");
        assert!(end["message"].as_str().unwrap().contains("(build, "), "{end}");
    }
    assert_eq!(titles(&mut lsp, &lib), ["✓ proved", "not checked: a test, and rattle-ls doesn't tell which tests are proved"]);
    assert_eq!(titles(&mut lsp, &main), ["✓ proved"]);
}

/// A check that is given up on says nothing, and the panel must not keep what the last one said.
#[test]
fn a_check_that_does_not_finish() {
    use std::os::unix::fs::PermissionsExt;
    let Some(rattle) = rattle_src() else { return };
    let text = format!("{HEAD}pub fn small(n: u32) -> u32\n    requires {{ n < 9 }}\n{{\n    n + 1\n}}\n{MAIN}");
    let pkg = package(&rattle, "late", &[("BUILD.bazel", &binary("")), ("proofs/Lib.antt", PROOFS), ("src/main.rt", &text)]);
    // Bazel, but its checks hang once the file `hang` is there.
    let slow = pkg.dir.join("slow-bazel");
    std::fs::write(&slow, format!("#!/bin/sh\n[ \"$1\" = run ] && [ -e '{}/hang' ] && exec sleep 60\nexec '{}' \"$@\"\n", pkg.dir.display(), bazel())).unwrap();
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut lsp = start(&rattle, json!({"bazel": slow}));
    let u = open(&mut lsp, &pkg.main());
    assert_eq!(lsp.prove(&u)["state"], "proved");
    assert_eq!(lsp.panel(), ["small proved 0", "main proved 0"]);
    std::fs::write(pkg.dir.join("hang"), "").unwrap();
    let new = text.replace("    requires { n < 9 }\n", "");
    std::fs::write(pkg.main(), &new).unwrap();
    lsp.change(&u, 2, &new);
    lsp.notify("workspace/didChangeConfiguration", json!({"settings": {"rattle": {"bazel": slow, "timeoutSecs": 2, "proofOnSave": false, "checkOnChange": false}}}));
    let end = lsp.prove(&u);
    assert_eq!(end["state"], "error", "{end}");
    assert_eq!(titles(&mut lsp, &u), ["▶ prove"; 2]);
    let told = lsp.seen.iter().rev().find(|v| v["method"] == "rattle/goals").expect("the panel hears of it");
    assert_eq!((&told["params"]["state"], &told["params"]["functions"]), (&json!("error"), &json!([])));
}
