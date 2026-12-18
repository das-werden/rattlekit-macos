//! Drives rattle-ls over stdio against a copy of the `sorted_search` fixture inside a real Rattle
//! checkout, with and without injected bugs, and checks the diagnostics' ranges and messages.
//!
//! Needs a bootstrapped Rattle (`$RATTLE_SRC`, default `~/tools/rattle-try/src/rattle`) and Bazel on
//! PATH (or `$RATTLE_BAZEL`). Without them the tests print why and pass, so `cargo test` works
//! anywhere; CI that has Rattle sets `RATTLEKIT_REQUIRE_RATTLE=1` to make a missing setup fail.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

static SERIAL: Mutex<()> = Mutex::new(());

fn rattle_src() -> Option<PathBuf> {
    let p = std::env::var_os("RATTLE_SRC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("tools/rattle-try/src/rattle"));
    if p.join("build/rattle").is_file() && p.join("MODULE.bazel").is_file() {
        Some(p)
    } else {
        if std::env::var_os("RATTLEKIT_REQUIRE_RATTLE").is_some() {
            panic!("no bootstrapped Rattle at {}", p.display());
        }
        eprintln!("skipping: no bootstrapped Rattle at {} (set RATTLE_SRC)", p.display());
        None
    }
}

fn bazel() -> String {
    std::env::var("RATTLE_BAZEL").unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_default();
        let local = format!("{home}/tools/rattle-try/bazel");
        if Path::new(&local).is_file() { local } else { "bazel".into() }
    })
}

/// A copy of the fixture under the Rattle module, removed on drop.
struct Package {
    dir: PathBuf,
    name: String,
}

impl Package {
    fn new(rattle: &Path, tag: &str) -> Package {
        let name = format!("rattlekit_{tag}_{}", std::process::id());
        let dir = rattle.join("tests/programs").join(&name);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sorted_search");
        copy_dir(&fixture, &dir);
        for rel in ["BUILD.bazel", "proofs/Lib.antt", "proofs/Invariants.antt"] {
            let p = dir.join(rel);
            let text = std::fs::read_to_string(&p).unwrap().replace("sorted_search", &name);
            std::fs::write(&p, text).unwrap();
        }
        Package { dir, name }
    }
    fn main(&self) -> PathBuf {
        self.dir.join("src/main.rt")
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

struct Lsp {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    seen: Vec<Value>,
    next_id: i64,
}

impl Lsp {
    fn start() -> Lsp {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rattle-ls"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start rattle-ls");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            loop {
                let mut len = 0usize;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(n) = line.strip_prefix("Content-Length: ") {
                        len = n.parse().unwrap();
                    }
                }
                let mut buf = vec![0; len];
                if r.read_exact(&mut buf).is_err() {
                    return;
                }
                let v: Value = serde_json::from_slice(&buf).unwrap();
                if tx.send(v).is_err() {
                    return;
                }
            }
        });
        Lsp { child, stdin, rx, seen: Vec::new(), next_id: 1 }
    }

    fn send(&mut self, v: Value) {
        let body = serde_json::to_string(&v).unwrap();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let v = self.wait(Duration::from_secs(60), |v| v.get("id") == Some(&json!(id)) && v.get("method").is_none());
        v.get("result").cloned().unwrap_or(Value::Null)
    }

    /// Waits for a message that matches, answering the server's own requests as it goes.
    fn wait(&mut self, timeout: Duration, pred: impl Fn(&Value) -> bool) -> Value {
        if let Some(i) = self.seen.iter().position(&pred) {
            return self.seen.remove(i);
        }
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let v = self.rx.recv_timeout(left).unwrap_or_else(|_| panic!("timed out; saw {:#?}", self.seen));
            // Server-to-client requests, like workspace/codeLens/refresh.
            if v.get("id").is_some() && v.get("method").is_some() {
                let id = v["id"].clone();
                self.send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
                continue;
            }
            if pred(&v) {
                return v;
            }
            self.seen.push(v);
        }
    }

    /// The next status that ends a proof run: `proved`, `failed` or `error`.
    fn proof_done(&mut self) -> Value {
        self.wait(Duration::from_secs(600), |v| {
            v["method"] == "rattle/status" && matches!(v["params"]["state"].as_str(), Some("proved" | "failed" | "error"))
        })
    }

    /// The next diagnostics for this file.
    fn diagnostics(&mut self, uri: &str, timeout: Duration) -> Vec<Value> {
        let u = uri.to_string();
        let v = self.wait(timeout, move |v| v["method"] == "textDocument/publishDiagnostics" && v["params"]["uri"] == u.as_str());
        v["params"]["diagnostics"].as_array().cloned().unwrap_or_default()
    }

    /// The diagnostics that the server last published for this file, among those already seen.
    /// A proof run publishes before it sends its final status, so after `proof_done` this is the run's.
    fn latest_diagnostics(&mut self, uri: &str) -> Vec<Value> {
        let v = self
            .seen
            .iter()
            .rev()
            .find(|v| v["method"] == "textDocument/publishDiagnostics" && v["params"]["uri"] == uri)
            .cloned()
            .unwrap_or_else(|| panic!("no diagnostics for {uri}; saw {:#?}", self.seen));
        self.seen.clear();
        v["params"]["diagnostics"].as_array().cloned().unwrap_or_default()
    }

    fn drain(&mut self) {
        while let Ok(v) = self.rx.recv_timeout(Duration::from_millis(200)) {
            if v.get("id").is_some() && v.get("method").is_some() {
                let id = v["id"].clone();
                self.send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
            }
        }
        self.seen.clear();
    }

    fn init(&mut self, root: &Path) {
        let r = self.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": format!("file://{}", root.display()),
                "capabilities": {},
                "initializationOptions": {"bazel": bazel(), "niceness": 10, "timeoutSecs": 600}
            }),
        );
        assert_eq!(r["serverInfo"]["name"], "rattle-ls");
        self.notify("initialized", json!({}));
    }

    fn open(&mut self, uri: &str, text: &str) {
        self.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "rattle", "version": 1, "text": text}}));
    }

    fn change(&mut self, uri: &str, version: i64, text: &str) {
        self.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}));
    }

    fn save(&mut self, uri: &str) {
        self.notify("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
    }
}

impl Drop for Lsp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn uri(p: &Path) -> String {
    format!("file://{}", std::fs::canonicalize(p).unwrap().display())
}

fn range(d: &Value) -> (u64, u64, u64, u64) {
    let r = &d["range"];
    (
        r["start"]["line"].as_u64().unwrap(),
        r["start"]["character"].as_u64().unwrap(),
        r["end"]["line"].as_u64().unwrap(),
        r["end"]["character"].as_u64().unwrap(),
    )
}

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

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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

    // Fixing the operator clears that finding as you type.
    lsp.change(&u, 2, &text.replace("result ≡ n+1", "result ≡ n + 1"));
    let diags = lsp.diagnostics(&u, Duration::from_secs(30));
    assert!(diags.iter().all(|d| d["code"] != "spaceless-operator"));
}
