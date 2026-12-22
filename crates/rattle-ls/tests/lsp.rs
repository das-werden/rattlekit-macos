//! Drives rattle-ls over stdio against a copy of the `sorted_search` fixture inside a real Rattle
//! checkout, with and without injected bugs, and checks the diagnostics' ranges and messages.
//!
//! Needs a bootstrapped Rattle (`$RATTLE_SRC`, default `~/tools/rattle-try/src/rattle`) and Bazel on
//! PATH (or `$RATTLE_BAZEL`). Without them the tests print why and pass, so `cargo test` works
//! anywhere; CI that has Rattle sets `RATTLEKIT_REQUIRE_RATTLE=1` to make a missing setup fail.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use serde_json::json;

#[test]
fn hover_symbols_definition_and_typing_errors() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rattle) = rattle_src() else { return };
    let pkg = Package::new(&rattle, "hover");
    let main = pkg.main();
    let u = uri(&main);
    let text = std::fs::read_to_string(&main).unwrap();
    let mut lsp = Lsp::start();
    lsp.init(&rattle);
    lsp.open(&u, &text);

    // Hover over the call `search(&primes, key)` in main shows search's contract.
    let hover = lsp.request("textDocument/hover", json!({"textDocument": {"uri": u}, "position": {"line": 35, "character": 15}}));
    let md = hover["contents"]["value"].as_str().unwrap_or_default().to_string();
    assert!(md.contains("pub fn search(items: &[u32], key: u32) -> Option<usize>"), "{md}");
    assert!(md.contains("requires sorted { specs.Sorted items.now }"), "{md}");
    assert!(md.contains("ensures hit { (i : ℕ) → result ≡ Some i → get_elem? items.now i ≡ Some key }"), "{md}");
    assert!(md.contains("#[total]"), "{md}");

    // A library method: `len` on a slice comes from Rattle's core library.
    let hover = lsp.request("textDocument/hover", json!({"textDocument": {"uri": u}, "position": {"line": 14, "character": 26}}));
    let md = hover["contents"]["value"].as_str().unwrap_or_default().to_string();
    assert!(md.contains("fn len"), "{md}");

    // Document symbols: search and main.
    let syms = lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": u}}));
    let names: Vec<&str> = syms.as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["search", "main"]);
    assert_eq!(syms[0]["detail"], "3 clauses");

    // Go to definition from the call to the function's name.
    let def = lsp.request("textDocument/definition", json!({"textDocument": {"uri": u}, "position": {"line": 35, "character": 15}}));
    assert_eq!(def[0]["range"]["start"], json!({"line": 8, "character": 7}));

    // A type error while typing, from `rattle build --unproved` on a copy of the crate.
    let broken = text.replace("let x = items[mid];", "let x: bool = items[mid];");
    lsp.drain();
    lsp.change(&u, 2, &broken);
    let diags = loop {
        let d = lsp.diagnostics(&u, Duration::from_secs(60));
        if !d.is_empty() {
            break d;
        }
    };
    let first = &diags[0];
    assert_eq!(first["message"], "expected `bool`, found `u32`");
    assert_eq!(range(first), (17, 22, 17, 32));
    assert_eq!(first["code"], "compiler");

    // Fixing it clears the diagnostics.
    // (Lint publishes at once, with the last check's errors, until the new check ends.)
    lsp.change(&u, 3, &text);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let diags = lsp.diagnostics(&u, Duration::from_secs(60));
        if diags.is_empty() {
            break;
        }
        assert!(Instant::now() < deadline, "{diags:#?}");
    }
}

/// A crate in its own Bazel module that gets Rattle from `local_path_override`, as Rattle's
/// tests/outside does and the README recommends: hover and go to definition on a standard library
/// method must find Rattle's library through the override's `path`, absolute or relative.
#[test]
fn std_hover_from_an_external_module() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rattle) = rattle_src() else { return };
    let rattle = std::fs::canonicalize(&rattle).unwrap();
    let base = std::env::temp_dir().join(format!("rattlekit-outside-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let base = std::fs::canonicalize(&base).unwrap();
    let _cleanup = RemoveOnDrop(base.clone());
    let up = "../".repeat(base.join("m").components().count() - 1);
    let relative = format!("{up}{}", rattle.strip_prefix("/").unwrap().display());
    for (tag, path) in [("absolute", rattle.display().to_string()), ("relative", relative)] {
        let module = base.join(tag);
        std::fs::create_dir_all(module.join("hits/src")).unwrap();
        std::fs::write(
            module.join("MODULE.bazel"),
            format!("module(name = \"hits\")\nbazel_dep(name = \"rattle\")\nlocal_path_override(module_name = \"rattle\", path = \"{path}\")\n"),
        )
        .unwrap();
        std::fs::write(
            module.join("hits/BUILD.bazel"),
            "load(\"@rattle//bazel:rules.bzl\", \"rattle_library\")\nrattle_library(name = \"hits\", deps = [\"@rattle//library/std\"])\n",
        )
        .unwrap();
        let src = "pub fn hits(keys: &[u32]) -> Vec<usize> {\n    let mut found: Vec<usize> = Vec::new();\n    let mut i = 0;\n    while i < keys.len() {\n        found.push(i);\n        i += 1;\n    }\n    found\n}\n";
        let file = module.join("hits/src/lib.rt");
        std::fs::write(&file, src).unwrap();
        let u = uri(&file);
        let mut lsp = Lsp::start();
        lsp.init(&module);
        lsp.open(&u, src);

        // `found.push(i)`: Vec::push's contract from Rattle's standard library.
        let hover = lsp.request("textDocument/hover", json!({"textDocument": {"uri": u}, "position": {"line": 4, "character": 15}}));
        let md = hover["contents"]["value"].as_str().unwrap_or_default().to_string();
        assert!(md.contains("fn push"), "{tag}: {md}");
        assert!(md.contains("self.new ≡ self.old ++ [ value ]"), "{tag}: {md}");

        // Go to definition lands in Rattle's library.
        let def = lsp.request("textDocument/definition", json!({"textDocument": {"uri": u}, "position": {"line": 4, "character": 15}}));
        let target = def[0]["uri"].as_str().unwrap_or_default().to_string();
        assert!(target.starts_with(&format!("file://{}/library/", rattle.display())), "{tag}: {def}");
    }
}

#[test]
fn proof_goals_on_save() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rattle) = rattle_src() else { return };
    let pkg = Package::new(&rattle, "goals");
    let main = pkg.main();
    let u = uri(&main);
    let good = std::fs::read_to_string(&main).unwrap();
    let mut lsp = Lsp::start();
    lsp.init(&rattle);
    lsp.open(&u, &good);

    // The fixture proves.
    lsp.save(&u);
    let done = lsp.proof_done();
    assert_eq!(done["params"]["state"], "proved", "{done:#?}");
    assert!(done["params"]["label"].as_str().unwrap().ends_with(&format!(":{}", pkg.name)));
    let lens = lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": u}}));
    assert_eq!(lens[0]["command"]["title"], "✓ proved (trial)");

    // Bug 1: return the wrong index. The goal is the `hit` clause, at the `return`.
    let bad = good.replace("return Some(mid);", "return Some(low);");
    std::fs::write(&main, &bad).unwrap();
    lsp.drain();
    lsp.change(&u, 2, &bad);
    lsp.save(&u);
    let done = lsp.proof_done();
    assert_eq!(done["params"]["state"], "failed");
    assert_eq!(done["params"]["goals"], 1);
    let diags = lsp.latest_diagnostics(&u);
    let goal = diags.iter().find(|d| d["code"] == "unproved-goal").unwrap();
    assert_eq!(range(goal), (19, 12, 19, 28), "{goal:#?}");
    let msg = goal["message"].as_str().unwrap();
    assert!(msg.starts_with("`ensures hit` is not proved at this return (goal `returns-then-x-key-clause-hit` of `search`):\n"), "{msg}");
    assert!(msg.contains("⟦(i : ℕ) → result ≡ Some i → get_elem? items.now i ≡ Some key⟧"), "{msg}");
    assert_eq!(goal["severity"], 1);
    assert_eq!(goal["relatedInformation"][0]["location"]["range"]["start"], json!({"line": 8, "character": 7}));
    assert!(goal["data"]["answer"].as_str().unwrap().contains("search-returns-then-x-key-clause-hit"));
    let lens = lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": u}}));
    assert_eq!(lens[0]["command"]["title"], "✗ 1 goal not proved");

    // Bug 2: `<=` in the loop reads past the end. Goals: the index, and the loop's invariant and measure.
    let bad = good.replace("while low < high {", "while low <= high {");
    std::fs::write(&main, &bad).unwrap();
    lsp.drain();
    lsp.change(&u, 3, &bad);
    lsp.save(&u);
    let done = lsp.proof_done();
    assert_eq!(done["params"]["state"], "failed");
    let diags = lsp.latest_diagnostics(&u);
    let by_name = |n: &str| diags.iter().find(|d| d["message"].as_str().unwrap().contains(&format!("goal `{n}`"))).cloned();
    let index = by_name("in_bounds-items").expect("in_bounds goal");
    assert_eq!(range(&index), (17, 16, 17, 26));
    assert!(index["message"].as_str().unwrap().contains("mid.result < (length args.items.now)"));
    let preserved = by_name("loop-low-preserved").expect("loop goal");
    assert_eq!(range(&preserved), (15, 4, 15, 21));

    // Fixed again: the goals go away.
    std::fs::write(&main, &good).unwrap();
    lsp.drain();
    lsp.change(&u, 4, &good);
    lsp.save(&u);
    let done = lsp.proof_done();
    assert_eq!(done["params"]["state"], "proved");
    let diags = lsp.latest_diagnostics(&u);
    assert!(diags.iter().all(|d| d["code"] != "unproved-goal"), "{diags:#?}");
}

#[test]
fn lint_rules_on_open_files() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lint_demo/src/lib.rt");
    let u = uri(&file);
    let text = std::fs::read_to_string(&file).unwrap();
    let mut lsp = Lsp::start();
    lsp.init(file.parent().unwrap());
    lsp.open(&u, &text);
    let diags = lsp.diagnostics(&u, Duration::from_secs(30));
    let codes: Vec<&str> = diags.iter().map(|d| d["code"].as_str().unwrap()).collect();
    for want in ["missing-contract", "misleading-pattern", "spaceless-operator", "new-in-requires", "trivial-clause", "unchecked-unsafe", "io-without-always", "mixed-script", "ffi-axiom"] {
        assert!(codes.contains(&want), "{want} missing from {codes:?}");
    }
    let sp = diags.iter().find(|d| d["code"] == "spaceless-operator").unwrap();
    assert_eq!(sp["source"], "rattle-lint");
    assert_eq!(range(sp), (17, 23, 17, 26));
    assert_eq!(sp["severity"], 2);

    // The setting `rattle.lint` turns them off at once, and on again.
    let lint = |on: bool| json!({"settings": {"rattle": {"lint": on}}});
    lsp.notify("workspace/didChangeConfiguration", lint(false));
    assert!(lsp.diagnostics(&u, Duration::from_secs(30)).is_empty());
    lsp.notify("workspace/didChangeConfiguration", lint(true));
    assert_eq!(lsp.diagnostics(&u, Duration::from_secs(30)).len(), diags.len());

    // Fixing the operator clears that finding as you type.
    lsp.change(&u, 2, &text.replace("result ≡ n+1", "result ≡ n + 1"));
    let diags = lsp.diagnostics(&u, Duration::from_secs(30));
    assert!(diags.iter().all(|d| d["code"] != "spaceless-operator"));
}

/// The titles of a file's lenses, by the line that each stands on (1-based).
fn lenses(lsp: &mut Lsp, u: &str) -> Vec<(u64, String)> {
    let r = lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": u}}));
    r.as_array().unwrap().iter().map(|l| (l["range"]["start"]["line"].as_u64().unwrap() + 1, l["command"]["title"].as_str().unwrap().to_string())).collect()
}

fn goals_of(lsp: &mut Lsp) -> serde_json::Value {
    lsp.wait(Duration::from_secs(600), |v| v["method"] == "rattle/goals")["params"].clone()
}

/// The compiler names a method `impl-Account-add`. Up to 0.1.3 the lens looked for `add`, found no
/// goal by that name, and said "proved" over a method with an open goal. It said so of a module
/// that the rule leaves out of its theorem, too.
#[test]
fn a_method_with_goals_is_not_proved() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rattle) = rattle_src() else { return };
    let pkg = Package::of(&rattle, "accounts", "methods");
    let main = pkg.main();
    let u = uri(&main);
    let text = std::fs::read_to_string(&main).unwrap();
    let mut lsp = Lsp::start();
    lsp.init(&rattle);
    lsp.open(&u, &text);
    assert_eq!(lenses(&mut lsp, &u)[0], (15, "▶ prove".into()));
    lsp.save(&u);
    let goals = goals_of(&mut lsp);
    let done = lsp.proof_done();
    assert_eq!((done["params"]["state"].as_str().unwrap(), done["params"]["goals"].as_u64().unwrap()), ("failed", 2), "{done:#}");
    let titles = lenses(&mut lsp, &u);
    let want = [(15, "✗ 1 goal not proved"), (23, "✗ 1 goal not proved"), (30, "✓ proved (trial)"), (36, "✓ proved (trial)")];
    assert_eq!(titles, want.map(|(l, t)| (l, t.to_string())));
    let raw = uri(&pkg.dir.join("src/raw.rt"));
    assert_eq!(lenses(&mut lsp, &raw), [(3, "not proved: the rule lists this module in `unproved`".to_string())]);
    let hover = lsp.request("textDocument/hover", json!({"textDocument": {"uri": u}, "position": {"line": 14, "character": 12}}));
    assert!(hover["contents"]["value"].as_str().unwrap().contains("✗ 1 goal not proved"), "{hover:#}");

    // The panel's data: the functions with goals first, each goal where it was made.
    assert_eq!(goals["name"], json!(pkg.name));
    let f = goals["functions"].as_array().unwrap();
    let names: Vec<&str> = f.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Account::add", "deposit", "fee", "main"]);
    assert_eq!(f[0]["compilerName"], "impl-Account-add");
    assert_eq!(f[0]["location"]["range"]["start"], json!({"line": 14, "character": 11}));
    let goal = &f[0]["goals"][0];
    assert_eq!(goal["name"], "overflow_add-result");
    assert_eq!(goal["statement"], "(args.self.cents + args.amount) < (2 ^ 32)");
    assert_eq!(goal["location"]["range"]["start"], json!({"line": 17, "character": 8}));
    assert!(goal["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("4294967295")));
    assert!(!f[0]["facts"].as_array().unwrap().is_empty());

    // Fix `deposit`, and check it alone: the other function's goal stays, unchecked.
    let fixed = text.replace("pub fn deposit(balance: u32, amount: u32) -> u32\n", "pub fn deposit(balance: u32, amount: u32) -> u32\n    requires fits { balance + amount < 2 ^ 32 }\n");
    std::fs::write(&main, &fixed).unwrap();
    lsp.drain();
    lsp.change(&u, 2, &fixed);
    lsp.request("rattle/prove", json!({"uri": u, "function": "deposit"}));
    let goals = goals_of(&mut lsp);
    let done = lsp.proof_done();
    assert_eq!(done["params"]["goals"], 1);
    let status = |goals: &serde_json::Value| goals["functions"].as_array().unwrap().iter().map(|f| format!("{} {}", f["name"].as_str().unwrap(), f["status"].as_str().unwrap())).collect::<Vec<_>>();
    // A caller's proof rests on `deposit`'s contract, which is another now.
    assert_eq!(status(&goals), ["Account::add open", "deposit proved", "fee changed", "main changed"]);
    let titles: Vec<String> = lenses(&mut lsp, &u).into_iter().map(|l| l.1).collect();
    assert_eq!(titles, ["✗ 1 goal not proved", "✓ proved (trial)", "▶ prove again (changed since its proof)", "▶ prove again (changed since its proof)"]);
    let diags = lsp.latest_diagnostics(&u);
    let open: Vec<_> = diags.iter().filter(|d| d["code"] == "unproved-goal").collect();
    assert_eq!(open.len(), 1);
    assert_eq!(range(open[0]).0, 17);

    // By the cursor's place, for a command on the function that it is in.
    lsp.drain();
    lsp.request("rattle/prove", json!({"uri": u, "position": {"line": 25, "character": 4}}));
    assert_eq!(goals_of(&mut lsp)["functions"].as_array().unwrap().len(), 4);
    assert_eq!(lsp.proof_done()["params"]["goals"], 1);
    lsp.wait_quiet();
    let ran = |lsp: &Lsp| lsp.seen.iter().filter_map(|v| v["params"]["message"].as_str().map(|s| s.to_string())).filter(|m| m.contains("--only")).collect::<Vec<_>>();
    assert!(ran(&lsp)[0].contains("--only deposit --no-callees"), "{:?}", ran(&lsp));

    // A name that the compiler doesn't have falls back to the whole crate.
    lsp.drain();
    lsp.request("rattle/prove", json!({"uri": u, "function": "no-such-function"}));
    assert_eq!(status(&goals_of(&mut lsp)).len(), 4);
    assert_eq!(lsp.proof_done()["params"]["goals"], 1);
}

/// Saving a proof checks the crate again.
#[test]
fn saving_an_antt_file_proves_the_crate() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rattle) = rattle_src() else { return };
    let pkg = Package::new(&rattle, "anttsave");
    let proofs = pkg.dir.join("proofs/Lib.antt");
    let u = uri(&proofs);
    let mut lsp = Lsp::start();
    lsp.init(&rattle);
    lsp.notify("textDocument/didOpen", json!({"textDocument": {"uri": u, "languageId": "antt", "version": 1, "text": std::fs::read_to_string(&proofs).unwrap()}}));
    lsp.save(&u);
    assert_eq!(lsp.proof_done()["params"]["state"], "proved");
}

/// With Rattle's own formatter, from the checkout. A file that it refuses stays as it is.
#[test]
fn formats_with_rattles_formatter() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rattle) = rattle_src() else { return };
    let pkg = Package::new(&rattle, "format");
    let main = pkg.main();
    let u = uri(&main);
    let good = std::fs::read_to_string(&main).unwrap();
    let mut lsp = Lsp::start();
    lsp.init(&rattle);
    let format = |lsp: &mut Lsp| lsp.request("textDocument/formatting", json!({"textDocument": {"uri": u}, "options": {"tabSize": 4, "insertSpaces": true}}));
    lsp.open(&u, &good);
    assert_eq!(format(&mut lsp), json!([]), "the fixture is formatted already");
    // Of the editor's text, not the file on disk; and only the lines that change.
    let messy = good.replace("    let mut low = 0;\n", "  let mut   low=0;\n");
    lsp.change(&u, 2, &messy);
    assert_eq!(format(&mut lsp), json!([{"range": {"start": {"line": 13, "character": 0}, "end": {"line": 14, "character": 0}}, "newText": "    let mut low = 0;\n"}]));
    assert_eq!(std::fs::read_to_string(&main).unwrap(), good);
    lsp.change(&u, 3, &good.replace("while low < high {", "while low < {{"));
    assert!(format(&mut lsp).is_null());
    lsp.wait_quiet();
    assert!(!lsp.seen.iter().any(|v| v["method"] == "window/showMessage"), "a syntax error is no popup");
}

/// VS Code sends all settings right after the start, and one that isn't set as an empty string. Up
/// to 0.1.3 the server took `compiler: ""` as a path, so no type error ever showed as you typed.
#[test]
fn type_errors_with_vs_codes_settings() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rattle) = rattle_src() else { return };
    let pkg = Package::new(&rattle, "settings");
    let main = pkg.main();
    let u = uri(&main);
    let text = std::fs::read_to_string(&main).unwrap().replace("let x = items[mid];", "let x: bool = items[mid];");
    let mut lsp = Lsp::start();
    lsp.init(&rattle);
    lsp.notify("workspace/didChangeConfiguration", json!({"settings": {"rattle": {"server": {"path": ""}, "antt": {"path": ""}, "compiler": "", "formatter": "", "bazel": bazel(), "checkOnChange": true, "lint": true}}}));
    lsp.open(&u, &text);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !lsp.diagnostics(&u, Duration::from_secs(30)).iter().any(|d| d["message"] == "expected `bool`, found `u32`") {
        assert!(Instant::now() < deadline);
    }
}

/// "Proved" is said only of what was proved: not of a test, which `NAME.dev` leaves out; not of code
/// that changed since; not of a crate of which one function was checked. And a goal in code that a
/// macro wrote is counted, though no function of the text has it.
#[test]
fn proved_means_proved() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rattle) = rattle_src() else { return };
    let pkg = Package::of(&rattle, "accounts", "means");
    let main = pkg.main();
    let u = uri(&main);
    let text = "#![targets(\"x86_64-linux\")]\n#![total]\nmacro_rules! adder { ($name:ident) => { pub fn $name(n: u32) -> u32 { n + 1 } } }\nadder!(made);\npub fn small(n: u32) -> u32 requires { n < 9 } { n }\npub fn user() -> u32 { small(1) }\n#[test]\nfn overflows() { let a: u32 = std::hint::black_box(4294967295); let _b = a + 1; }\n#[partial]\n#[unconfined]\nfn main() {}\n";
    std::fs::write(&main, text).unwrap();
    std::fs::remove_file(pkg.dir.join("src/raw.rt")).unwrap();
    let build = pkg.dir.join("BUILD.bazel");
    std::fs::write(&build, std::fs::read_to_string(&build).unwrap().replace("    unproved = [\"raw\"],\n", "")).unwrap();
    let mut lsp = Lsp::start();
    lsp.init(&rattle);
    lsp.open(&u, text);
    let show = |goals: &serde_json::Value| goals["functions"].as_array().unwrap().iter().map(|f| format!("{} {} {}", f["name"].as_str().unwrap(), f["status"].as_str().unwrap(), f["goals"].as_array().unwrap().len())).collect::<Vec<_>>();

    // One function alone: the crate isn't proved.
    lsp.request("rattle/prove", json!({"uri": u, "function": "user"}));
    let goals = goals_of(&mut lsp);
    assert_eq!(show(&goals), ["user proved 0"]);
    assert_eq!(lsp.proof_done()["params"]["state"], "partly");

    // The whole crate: the macro's goal counts, and the test has no verdict.
    lsp.save(&u);
    let goals = goals_of(&mut lsp);
    assert_eq!(show(&goals), ["made open 1", "small proved 0", "user proved 0", "main proved 0"]);
    let done = lsp.proof_done();
    assert_eq!((&done["params"]["state"], &done["params"]["goals"]), (&json!("failed"), &json!(1)));
    let titles = |lsp: &mut Lsp| lenses(lsp, &u).into_iter().map(|l| l.1).collect::<Vec<_>>();
    assert_eq!(titles(&mut lsp), ["✓ proved (trial)", "✓ proved (trial)", "▶ prove", "✓ proved (trial)"]);

    // An edit in a body takes back only that function's; a comment, none; a contract, all.
    let again = "▶ prove again (changed since its proof)";
    lsp.change(&u, 2, &text.replace("{ small(1) }", "{ small(2) }"));
    assert_eq!(titles(&mut lsp), ["✓ proved (trial)", again, "▶ prove", "✓ proved (trial)"]);
    lsp.change(&u, 3, &text.replace("pub fn user", "// A note.\npub fn user"));
    assert_eq!(titles(&mut lsp), ["✓ proved (trial)", "✓ proved (trial)", "▶ prove", "✓ proved (trial)"]);
    lsp.change(&u, 4, &text.replace("n < 9", "n < 1"));
    assert_eq!(titles(&mut lsp), [again, again, "▶ prove", again]);

    // With no proof on save, a save still tells a panel what no longer holds.
    lsp.notify("workspace/didChangeConfiguration", json!({"settings": {"rattle": {"proofOnSave": false, "bazel": bazel()}}}));
    lsp.save(&u);
    assert_eq!(show(&goals_of(&mut lsp)), ["made open 1", "small changed 0", "user changed 0", "main changed 0"]);
}
