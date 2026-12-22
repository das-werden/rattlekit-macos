//! A client for rattle-ls over stdio, and copies of fixtures in a Rattle checkout.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub static SERIAL: Mutex<()> = Mutex::new(());

pub fn rattle_src() -> Option<PathBuf> {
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

pub fn bazel() -> String {
    std::env::var("RATTLE_BAZEL").unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_default();
        let local = format!("{home}/tools/rattle-try/bazel");
        if Path::new(&local).is_file() { local } else { "bazel".into() }
    })
}

/// A copy of the fixture under the Rattle module, removed on drop.
pub struct Package {
    pub dir: PathBuf,
    pub name: String,
}

impl Package {
    pub fn new(rattle: &Path, tag: &str) -> Package {
        Package::of(rattle, "sorted_search", tag)
    }

    /// A copy of this fixture, renamed.
    pub fn of(rattle: &Path, fixture: &str, tag: &str) -> Package {
        let name = format!("rattlekit_{tag}_{}", std::process::id());
        let dir = rattle.join("tests/programs").join(&name);
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(fixture);
        copy_dir(&from, &dir);
        for rel in ["BUILD.bazel", "proofs/Lib.antt", "proofs/Invariants.antt"] {
            let p = dir.join(rel);
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let text = text.replace(fixture, &name);
            std::fs::write(&p, text).unwrap();
        }
        Package { dir, name }
    }
    pub fn main(&self) -> PathBuf {
        self.dir.join("src/main.rt")
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn copy_dir(from: &Path, to: &Path) {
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

pub struct Lsp {
    pub child: Child,
    pub stdin: ChildStdin,
    pub rx: Receiver<Value>,
    pub seen: Vec<Value>,
    pub next_id: i64,
}

impl Lsp {
    pub fn start() -> Lsp {
        Lsp::start_with(&[])
    }

    /// `$RATTLE_LS_BIN`, for a cross build under an emulator, or the one that cargo built.
    pub fn start_with(env: &[(&str, &str)]) -> Lsp {
        let bin = std::env::var("RATTLE_LS_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_rattle-ls").into());
        let mut child = Command::new(bin)
            .envs(env.iter().copied())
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

    pub fn send(&mut self, v: Value) {
        let body = serde_json::to_string(&v).unwrap();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        self.stdin.flush().unwrap();
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let v = self.wait(Duration::from_secs(60), |v| v.get("id") == Some(&json!(id)) && v.get("method").is_none());
        v.get("result").cloned().unwrap_or(Value::Null)
    }

    /// Waits for a message that matches, answering the server's own requests as it goes.
    pub fn wait(&mut self, timeout: Duration, pred: impl Fn(&Value) -> bool) -> Value {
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

    /// The next status that ends a proof run: `proved`, `partly`, `failed` or `error`.
    pub fn proof_done(&mut self) -> Value {
        self.wait(Duration::from_secs(600), |v| {
            v["method"] == "rattle/status" && matches!(v["params"]["state"].as_str(), Some("proved" | "partly" | "failed" | "error"))
        })
    }

    /// The next diagnostics for this file.
    pub fn diagnostics(&mut self, uri: &str, timeout: Duration) -> Vec<Value> {
        let u = uri.to_string();
        let v = self.wait(timeout, move |v| v["method"] == "textDocument/publishDiagnostics" && v["params"]["uri"] == u.as_str());
        v["params"]["diagnostics"].as_array().cloned().unwrap_or_default()
    }

    /// The diagnostics that the server last published for this file, among those already seen.
    /// A proof run publishes before it sends its final status, so after `proof_done` this is the run's.
    pub fn latest_diagnostics(&mut self, uri: &str) -> Vec<Value> {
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

    /// Takes what comes until nothing has for a while, and keeps it in `seen`.
    pub fn wait_quiet(&mut self) {
        while let Ok(v) = self.rx.recv_timeout(Duration::from_millis(400)) {
            if v.get("id").is_some() && v.get("method").is_some() {
                let id = v["id"].clone();
                self.send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
            } else {
                self.seen.push(v);
            }
        }
    }

    pub fn drain(&mut self) {
        while let Ok(v) = self.rx.recv_timeout(Duration::from_millis(200)) {
            if v.get("id").is_some() && v.get("method").is_some() {
                let id = v["id"].clone();
                self.send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
            }
        }
        self.seen.clear();
    }

    pub fn init(&mut self, root: &Path) {
        let r = self.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": format!("file://{}", root.display()),
                "capabilities": {"textDocument": {"completion": {"completionItem": {"snippetSupport": true}}}},
                "initializationOptions": {"bazel": bazel(), "niceness": 10, "timeoutSecs": 600, "parameterHintsCommand": true}
            }),
        );
        assert_eq!(r["serverInfo"]["name"], "rattle-ls");
        self.notify("initialized", json!({}));
    }

    pub fn open(&mut self, uri: &str, text: &str) {
        self.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "rattle", "version": 1, "text": text}}));
    }

    pub fn change(&mut self, uri: &str, version: i64, text: &str) {
        self.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}));
    }

    pub fn save(&mut self, uri: &str) {
        self.notify("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
    }
}

impl Drop for Lsp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn uri(p: &Path) -> String {
    format!("file://{}", std::fs::canonicalize(p).unwrap().display())
}

pub fn range(d: &Value) -> (u64, u64, u64, u64) {
    let r = &d["range"];
    (
        r["start"]["line"].as_u64().unwrap(),
        r["start"]["character"].as_u64().unwrap(),
        r["end"]["line"].as_u64().unwrap(),
        r["end"]["character"].as_u64().unwrap(),
    )
}

pub struct RemoveOnDrop(pub PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
