// SPDX-License-Identifier: Apache-2.0
//! Opt-in support for the Apple Silicon fork's standalone theorem and verdict driver.
//! A standalone project has one .rt file and its .antt files next to it. Each
//! run gets a private input snapshot and output directory. Never run the program.
use crate::{config::Config, macos_diagnostics, process, scratch, server::Backend};
use rattlekit_core::project::{self, canonical};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, HashMap, HashSet}, fs, path::{Path, PathBuf}, time::{Duration, Instant}};
use tower_lsp::lsp_types::{notification::Notification, *};

type Issues = Vec<(PathBuf, Diagnostic)>;
type Files = BTreeMap<PathBuf, String>;
static PROVER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

enum NativeResult {}
impl Notification for NativeResult {
    type Params = Value;
    const METHOD: &'static str = "rattle/nativeResult";
}

#[derive(Clone, Copy, PartialEq)]
pub enum Trigger { Open, Edit, Prove, Close, Disk }

struct Run {
    id: u64,
    inputs: Files,
    issues: Issues,
    state: &'static str,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for Run {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() { t.abort(); }
    }
}

#[derive(Default)]
pub struct NativeState {
    serial: u64,
    runs: HashMap<PathBuf, Run>,
}
impl NativeState {
    pub fn stop(&mut self) { self.runs.clear(); }
    pub fn diagnostics<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = Diagnostic> + 'a {
        self.runs.values().flat_map(|r| &r.issues).filter(move |(p, _)| p == path).map(|(_, d)| d.clone())
    }
}

fn source_for(file: &Path) -> Option<PathBuf> {
    match file.extension()?.to_str()? {
        "rt" => Some(file.to_owned()),
        "antt" => {
            let mut sources = fs::read_dir(file.parent()?).ok()?.flatten().map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "rt") && p.is_file());
            let source = sources.next()?;
            sources.next().is_none().then_some(source)
        }
        _ => None,
    }
}

fn read_inputs(src: &Path) -> std::io::Result<Files> {
    let mut inputs = Files::new();
    inputs.insert(src.to_owned(), fs::read_to_string(src)?);
    for entry in fs::read_dir(src.parent().unwrap())? {
        let path = entry?.path();
        if path != src && path.extension().is_some_and(|x| x == "rt") && path.is_file() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,
                "Native mode requires one .rt file per directory. Move each example and its proofs to a separate directory."));
        }
        if path.extension().is_some_and(|x| x == "antt") && path.is_file() {
            inputs.insert(path.clone(), fs::read_to_string(path)?);
        }
    }
    Ok(inputs)
}

fn error(file: &Path, reason: String) -> Issues {
    vec![(file.to_owned(), Diagnostic {
        source: Some("rattle-macos".to_string()),
        range: Range::new(Position::default(), Position::new(0, 1)),
        severity: Some(DiagnosticSeverity::ERROR),
        message: reason, ..Default::default()
    })]
}

impl Backend {
    pub fn native_lens(&self, src: &Path, uri: &Url) -> CodeLens {
        let st = self.state.lock().unwrap();
        let title = match st.native.runs.get(src).map(|r| r.state) {
            Some("proved") => "✓ Crate proved on macOS · run again",
            Some("proving") => "Checking native proof…",
            Some("failed") => "Native check failed · see Problems",
            Some("changed") => "Changed · save to prove",
            _ => "▶ Prove with Rattle for macOS",
        };
        CodeLens { range: Range::default(), command: Some(Command {
            command: "rattle-ls.prove".into(), title: title.into(),
            arguments: Some(vec![json!(uri)]),
        }), data: None }
    }

    pub async fn native_reload(&self) {
        let (open, clear, previous) = {
            let mut st = self.state.lock().unwrap();
            let previous = st.native.runs.keys().cloned().collect::<Vec<_>>();
            let files: HashSet<_> = st.native.runs.values().flat_map(|r| r.issues.iter().map(|(p, _)| p.clone())).collect();
            st.native.stop();
            (st.docs.keys().cloned().collect::<Vec<_>>(), files, previous)
        };
        self.publish(clear).await;
        for src in previous { self.native_notify(&src, 0, "gone", String::new(), 0.0).await; }
        for file in open { self.native_check(&file, Trigger::Open).await; }
        self.refresh_lenses();
    }

    pub async fn native_disk_change(&self, file: &Path) {
        let tracked = {
            let st = self.state.lock().unwrap();
            st.native.runs.keys().filter(|s| s.parent() == file.parent()
                && (!st.docs.contains_key(file) || (file.extension().is_some_and(|e| e == "rt") && *s != file)))
                .cloned().collect::<Vec<_>>()
        };
        // A newly created sibling .rt can invalidate a previous verdict.
        for src in tracked { self.native_check(&src, Trigger::Disk).await; }
    }

    pub async fn native_check(&self, file: &Path, trigger: Trigger) -> bool {
        let config = self.config();
        if config.macos_root.is_none() { return false; }
        let Some(src) = source_for(file) else {
            if trigger == Trigger::Prove {
                self.status("unavailable", "", "A native proof needs exactly one sibling .rt file.".into(), 0, 0, 0.0).await;
            }
            return false;
        };
        let label = src.file_name().unwrap().to_string_lossy().to_string();
        let disk = read_inputs(&src);
        let mut inputs = disk.as_ref().cloned().unwrap_or_default();
        let mut clear = HashSet::from([src.clone()]);
        let (id, state, reason) = {
            let mut st = self.state.lock().unwrap();
            let mut dirty = false;
            let mut open = false;
            for (p, text) in &st.docs {
                if p == &src || (p.parent() == src.parent() && p.extension().is_some_and(|e| e == "antt")) {
                    open = true;
                    if inputs.get(p) != Some(text) { dirty = true; inputs.insert(p.clone(), text.clone()); }
                }
            }
            if open && disk.is_ok() && matches!(trigger, Trigger::Open | Trigger::Close | Trigger::Disk)
                && st.native.runs.get(&src).is_some_and(|r| r.inputs == inputs) { return true; }
            if let Some(old) = st.native.runs.remove(&src) {
                clear.extend(old.issues.iter().map(|(p, _)| p.clone()));
            }
            st.native.serial += 1;
            let id = st.native.serial;
            let prove = trigger == Trigger::Prove || (config.proof_on_save && trigger != Trigger::Edit);
            let (state, reason) = if !open && matches!(trigger, Trigger::Close | Trigger::Disk) {
                ("gone", String::new())
            } else if let Err(e) = &disk {
                ("failed", format!("Cannot read native source or proofs for {label}. {e}"))
            } else if prove && !dirty {
                ("proving", format!("Checking {label} with the native macOS driver…"))
            } else {
                ("changed", format!("Save the source and all its AnTT files to check {label}."))
            };
            if state != "gone" {
                let issues = if state == "failed" { error(&src, reason.clone()) } else { Vec::new() };
                let fast = state == "changed" && config.check_on_change && file == src;
                let task = if state == "proving" || fast {
                    let (backend, source, snapshot) = (self.clone(), src.clone(), inputs.clone());
                    Some(tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(if fast { 260 } else { 120 })).await;
                        let start = Instant::now();
                        let result = check(&backend, &config, &source, &snapshot, fast).await
                            .unwrap_or_else(|e| error(&source, format!("Could not run the native Rattle check. {e}")));
                        backend.native_finish(source, id, result, fast, start.elapsed().as_secs_f64()).await;
                    }))
                } else { None };
                st.native.runs.insert(src.clone(), Run { id, inputs, state, issues, task });
            }
            (id, state, reason)
        };
        self.publish(clear).await;
        self.refresh_lenses();
        self.native_notify(&src, id, state, reason, 0.0).await;
        state == "proving"
    }

    async fn native_finish(&self, src: PathBuf, id: u64, mut issues: Issues, fast: bool, seconds: f64) {
        let label = src.file_name().unwrap().to_string_lossy();
        let (state, reason, files) = {
            let mut st = self.state.lock().unwrap();
            let Some(run) = st.native.runs.get_mut(&src).filter(|r| r.id == id) else { return };
            // Detach the current task, so a later replacement cannot abort its cleanup.
            run.task.take();
            let changed = !fast && read_inputs(&src).ok().as_ref() != Some(&run.inputs);
            let (state, reason) = if changed {
                issues.clear();
                ("changed", format!("{label} or a proof changed during the check. Save to rerun."))
            } else if issues.iter().any(|(_, d)| d.severity == Some(DiagnosticSeverity::ERROR)) {
                ("failed", format!("Native Rattle diagnostics for {label} are in Problems."))
            } else if fast {
                ("changed", format!("{label} passed type checking. Save all changes to check the proof."))
            } else {
                ("proved", format!("{label} passed theorem and verdict on macOS ({seconds:.1} s)."))
            };
            run.state = state;
            run.issues = issues;
            (state, reason, run.inputs.keys().cloned().collect())
        };
        self.publish(files).await;
        self.refresh_lenses();
        self.native_notify(&src, id, state, reason, seconds).await;
    }

    async fn native_notify(&self, src: &Path, id: u64, state: &str, message: String, seconds: f64) {
        let issues = {
            let st = self.state.lock().unwrap();
            let run = st.native.runs.get(src);
            if run.map(|r| (r.id, r.state)) != (state != "gone").then_some((id, state)) { return; }
            run.into_iter().flat_map(|r| &r.issues).filter_map(|(p, d)| Some(json!({
                "location": Location::new(Url::from_file_path(p).ok()?, d.range),
                "message": d.message, "file": p.file_name()?.to_str()?
            }))).collect::<Vec<_>>()
        };
        let name = src.file_name().unwrap().to_string_lossy();
        if state != "gone" { self.status(state, &name, message, 0, issues.len(), seconds).await; }
        self.client.send_notification::<NativeResult>(json!({
            "root": src.parent(), "label": name, "name": name, "state": state,
            "mode": "native", "seconds": seconds, "errors": issues.len(), "functions": [],
            "location": Url::from_file_path(src).ok().map(|u| Location::new(u, Range::default())),
            "issues": issues
        })).await;
    }
}

async fn check(backend: &Backend, cfg: &Config, src: &Path, inputs: &Files, fast: bool) -> std::io::Result<Issues> {
    let root = Path::new(cfg.macos_root.as_ref().unwrap());
    if !root.is_absolute() { return Ok(error(src, "Set rattle.macosRoot to the absolute path of the macOS fork.".into())); }
    let temp = scratch::new()?;
    let dir = canonical(temp.path());
    let source = dir.join(src.file_name().unwrap());
    let name = src.file_stem().unwrap().to_string_lossy().replace('-', "_");
    let display = |p: &Path| p.display().to_string();
    for (path, text) in inputs {
        fs::write(dir.join(path.file_name().unwrap()), text)?;
    }
    let output = dir.join("program");
    let make = |probe: bool| {
        let (program, args) = if fast {
            let cmd = cfg.compiler.clone().unwrap_or_else(|| display(&root.join("build/rattle")));
            (cmd, vec!["mir".into(), "--crate-name".into(), name.clone(), "--output".into(), display(&output), display(&source)])
        } else {
            let mut args = vec!["-B".into(), display(&root.join("rattle/bootstrap/macos/prove_macos.py")),
                "--work".into(), display(&dir.join(if probe { "goals" } else { "proof" })),
                "--crate-name".into(), name.clone(), "-j".into(), "2".into()];
            for p in inputs.keys().filter(|p| p.extension().is_some_and(|x| x == "antt")) {
                let file = p.file_name().unwrap();
                if probe && file == "Lib.antt" { continue; }
                args.extend(["--proof".into(), format!("{}={}", file.to_string_lossy(), dir.join(file).display())]);
            }
            args.extend([display(&source), display(&output)]);
            (cfg.macos_python.clone(), args)
        };
        project::Command { program, args, cwd: dir.clone() }
    };
    // Avoid competing proof jobs on a small Mac. Fast MIR checks need no logic cache.
    let _permit = if fast { None } else { Some(PROVER.lock().await) };
    let cmd = make(false);
    let out = process::run(&cmd, cfg.niceness, cfg.timeout_secs).await?;
    // Preserve temporary artifact paths in the output channel. Only the copies
    // of the source and proofs belong to the original workspace.
    let restore = |s: String| inputs.keys().fold(s, |s, p| {
        s.replace(&display(&dir.join(p.file_name().unwrap())), &display(p))
    });
    let raw = out.both();
    let log = restore(raw.clone());
    let ok = out.ok && (fast || (out.stdout.lines().any(|s| s.starts_with("[prove] theorem PROVED "))
        && out.stdout.lines().any(|s| s.starts_with("[prove] VERDICT PASSED ")) && output.is_file()));
    let mut issues = if fast {
        // Unsaved text can have different UTF-16 columns from the file on disk.
        macos_diagnostics::parse(&raw, &dir).into_iter().filter(|(p, _)| p == &source)
            .map(|(_, issue)| (src.to_owned(), issue)).collect()
    } else {
        macos_diagnostics::parse(&log, src.parent().unwrap())
    };
    issues.retain(|(p, _)| inputs.contains_key(p));
    if !fast || !ok {
        backend.client.log_message(if ok { MessageType::INFO } else { MessageType::ERROR },
            log.split("Traceback (most recent call last):").next().unwrap_or("").trim().to_string()).await;
    }
    if !ok && !issues.iter().any(|(_, d)| d.severity == Some(DiagnosticSeverity::ERROR)) {
        let why = log.lines().find(|s| s.starts_with("error:") || s.contains("Error:") || s.contains("can't open file"))
            .or_else(|| log.lines().rev().find(|s| !s.trim().is_empty()))
            .unwrap_or("The driver did not confirm success.").chars().take(450).collect::<String>();
        issues.extend(error(src, format!("Native Rattle check failed. {why}")));
    }
    if !fast && !ok && issues.iter().any(|(p, _)| p.ends_with("Lib.antt")) {
        // The driver reports failed tactics at their .antt locations. Ask the compiler
        // for the corresponding .rt goal locations separately, keeping all invariants.
        // Only matched locations are used. This probe can never certify anything.
        if let Ok(probe) = process::run(&make(true), cfg.niceness, cfg.timeout_secs).await {
            let mapped = macos_diagnostics::mirrors(&issues, &restore(probe.both()), src);
            issues.extend(mapped);
        }
    }
    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_inputs_reject_ambiguous_proofs_and_recover() {
        let dir = scratch::new().unwrap();
        let src = dir.path().join("one.rt");
        let other = dir.path().join("two.rt");
        let proof = dir.path().join("Lib.antt");
        fs::write(&proof, "proof").unwrap();
        assert_eq!(source_for(&proof), None);
        fs::write(&src, "first").unwrap();
        assert_eq!(source_for(&proof).as_ref(), Some(&src));
        let inputs = read_inputs(&src).unwrap();
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[&proof], "proof");
        fs::write(&other, "second").unwrap();
        assert_eq!(source_for(&proof), None);
        assert_eq!(read_inputs(&src).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        fs::remove_file(other).unwrap();
        assert_eq!(read_inputs(&src).unwrap(), inputs);
    }
}
