// Modified by das-werden for native macOS support in rattlekit-macos.
//! Runs the checks: a crate's proofs when it is saved, and its types as it is typed. What the proofs
//! allow to be said of each function is in [`crate::proofs`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rattlekit_core::bazel::{self, DevScript, Events, Target};
use rattlekit_core::compiler::{self, Report};
use rattlekit_core::coverage::{self, Coverage, Source};
use rattlekit_core::diagnostics::{self, FileDiagnostic};
use rattlekit_core::modules::{self, Conditions, Tree};
use rattlekit_core::names;
use rattlekit_core::outline;
use rattlekit_core::project::{self, canonical, Crate, FastCheck, Package};
use rattlekit_core::scratch::Scratch;
use rattlekit_core::snapshot::{Record, Snapshot};
use tower_lsp::lsp_types::{MessageType, Position};

use crate::config::{Config, Mode};
use crate::process::{can_run, run, Output};
use crate::proofs::{GoalsNotification, GoalsParams, Now, Results, Run, Status};
use crate::scratch;
use crate::server::{is_source, lsp_range, no_proofs_here, Backend, Buffers, State};
use crate::text::LineIndex;

/// A crate: the folder of its Bazel module, and its label there. Two modules can have the same labels.
pub type Key = (PathBuf, String);

type Task = Option<tokio::task::JoinHandle<()>>;

/// How a check ended, for the status bar and the panel.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    state: String,
    message: String,
    mode: String,
    goals: usize,
    errors: usize,
    seconds: f64,
}

#[derive(Default)]
pub struct CrateState {
    name: String,
    results: Results,
    outcome: Option<Outcome>,
    /// What still stood of the proofs when `rattle/goals` was last sent.
    told: usize,
    proof_diags: Vec<FileDiagnostic>,
    check_task: Task,
    check_generation: u64,
    check_diags: Vec<FileDiagnostic>,
}

impl CrateState {
    pub fn diagnostics(&self) -> impl Iterator<Item = &FileDiagnostic> {
        self.check_diags.iter().chain(&self.proof_diags)
    }

    fn files(&self) -> HashSet<PathBuf> {
        self.diagnostics().map(|d| d.path.clone()).collect()
    }

    /// A run ended before it said anything of this crate. Whether a panel has to hear of that.
    fn give_up(&mut self) -> bool {
        self.results.no_answer(&[]);
        self.outcome = self.outcome.take().map(|o| Outcome { state: "error".into(), ..o });
        self.outcome.is_some()
    }

    /// Ends the check as you type, and gives the files whose problems are gone with it.
    pub fn stop_checking(&mut self) -> HashSet<PathBuf> {
        let files = self.check_diags.iter().map(|d| d.path.clone()).collect();
        self.check_generation += 1;
        self.check_diags.clear();
        if let Some(t) = self.check_task.take() {
            t.abort();
        }
        files
    }
}

/// A Bazel package that was asked about.
#[derive(Default)]
pub struct PackageState {
    module_root: PathBuf,
    generation: u64,
    task: Task,
    /// The names that a check is running for; all of them if it is empty.
    running: Option<Vec<String>>,
    /// Its crates, each with the files that its `mod`s lead to.
    crates: Vec<(Target, Tree)>,
}

impl PackageState {
    pub fn stop(&mut self) {
        self.running = None;
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

/// What to prove.
#[derive(Clone, Debug)]
pub enum Ask {
    All,
    /// By the name that the compiler has for it, or its start.
    Function(String),
    /// The function around this place.
    At(Position),
}

/// What lets a passing check speak for single functions.
struct Evidence {
    coverage: BTreeMap<String, Coverage>,
    record: Arc<Record>,
    script: DevScript,
}

/// The files of a crate from disk, as a check reads them.
fn read_crate(root: &Path, conditions: &Conditions) -> Vec<Source> {
    let mut texts: HashMap<PathBuf, String> = HashMap::new();
    let tree = modules::walk(root, conditions, &mut |p| {
        let text = std::fs::read_to_string(p).ok()?;
        let outline = outline::parse(&text);
        texts.insert(p.to_path_buf(), text);
        Some(outline)
    });
    coverage::sources(&tree, &mut |p| texts.get(p).map(|t| (t.clone(), outline::parse(t))))
}

impl Backend {
    /// Starts a proof run if one can run here, and says why if not. `asked` is false on a save, which
    /// says nothing of a file that is in no package.
    pub async fn prove(&self, path: &Path, ask: Ask, asked: bool) -> bool {
        if self.config().macos_root.is_some() {
            return self.native_check(path, crate::macos::Trigger::Prove).await;
        }
        let package = Package::of(path);
        let bazel = self.config().bazel;
        let trouble = if package.is_none() && !asked {
            return false;
        } else if let Some(why) = no_proofs_here() {
            Some(("platform", format!("{why} Everything that needs no compiler works here: highlighting, hover, completions, go to definition and lint.")))
        } else if let Some(package) = &package {
            (!can_run(&bazel, &package.module_root)).then(|| {
                ("bazel", format!("Proofs run through Bazel, and `{bazel}` was not found. Install Bazelisk as `bazel`, or name it in the setting `rattle.bazel`; Rattle's README has the rest of the setup."))
            })
        } else {
            Some(("package", "This file is in no Bazel package with a rattle_binary or rattle_library rule, so there is no crate to prove. Rattle's docs/GUIDE.md shows the BUILD.bazel file that it needs.".to_string()))
        };
        if let Some((kind, message)) = trouble {
            let first = self.state.lock().unwrap().told.insert(kind);
            let label = package.map(|p| format!("//{}", p.label)).unwrap_or_default();
            self.status("unavailable", &label, message.clone(), 0, 0, 0.0).await;
            if first {
                self.client.show_message(MessageType::INFO, message).await;
            }
            return false;
        }
        let (package, path, this) = (package.unwrap(), path.to_path_buf(), self.clone());
        let mut st = self.state.lock().unwrap();
        let ps = st.packages.entry(package.dir.clone()).or_default();
        if let Some(task) = ps.task.take() {
            task.abort();
        }
        ps.module_root = package.module_root.clone();
        ps.generation += 1;
        let generation = ps.generation;
        ps.running = Some(Vec::new());
        ps.task = Some(tokio::spawn(async move { this.check_package(package, path, ask, asked, generation).await }));
        true
    }

    async fn log(&self, kind: MessageType, text: String) {
        self.client.log_message(kind, format!("rattle-ls: {text}")).await;
    }

    async fn run_logged(&self, cmd: &project::Command, config: &Config) -> std::io::Result<Output> {
        self.log(MessageType::INFO, format!("{} (in {})", cmd.display(), cmd.cwd.display())).await;
        run(cmd, config.niceness, config.timeout_secs).await
    }

    /// `bazel query`, with the user's arguments, or without them if it doesn't take them.
    async fn query(&self, config: &Config, command: impl Fn(&[String]) -> project::Command) -> Result<String, String> {
        let mut tries = vec![config.bazel_args.as_slice()];
        if !config.bazel_args.is_empty() {
            tries.push(&[]);
        }
        let mut why = String::new();
        for args in tries {
            match run(&command(args), config.niceness, config.timeout_secs).await {
                Ok(out) if out.ok => return Ok(out.stdout),
                Ok(out) => why = out.tail(),
                Err(e) => why = e.to_string(),
            }
        }
        Err(why)
    }

    /// Unless a newer check of the package has begun.
    fn set_running(&self, package: &Package, generation: u64, running: Option<Vec<String>>) {
        if let Some(ps) = self.state.lock().unwrap().packages.get_mut(&package.dir).filter(|ps| ps.generation == generation) {
            ps.running = running;
        }
        self.refresh_lenses();
    }

    /// Forgets the crates that a package had and hasn't any more.
    async fn drop_missing(&self, package: &Package, targets: &[Target]) {
        let (gone, files) = {
            let mut st = self.state.lock().unwrap();
            let place = format!("//{}:", package.label);
            let is_gone = |k: &Key, cs: &CrateState| k.0 == package.module_root && k.1.starts_with(&place) && cs.outcome.is_some() && !targets.iter().any(|t| t.label == k.1);
            let gone: Vec<Key> = st.crates.iter().filter(|(k, cs)| is_gone(k, cs)).map(|(k, _)| k.clone()).collect();
            let files: HashSet<PathBuf> = gone.iter().filter_map(|k| st.crates.remove(k)).flat_map(|cs| cs.files()).collect();
            (gone, files)
        };
        for (root, label) in gone {
            let name = label.rsplit(':').next().unwrap_or_default().to_string();
            let params = GoalsParams { root: root.display().to_string(), label, name, state: "gone".into(), mode: "trial".into(), seconds: 0.0, errors: 0, functions: Vec::new() };
            self.client.send_notification::<GoalsNotification>(params).await;
        }
        self.publish(files).await;
    }

    async fn check_package(&self, package: Package, path: PathBuf, ask: Ask, asked: bool, generation: u64) {
        let config = self.config();
        let place = format!("//{}", package.label);
        self.status("proving", &place, format!("Proving {place}…"), 0, 0, 0.0).await;
        self.refresh_lenses();
        // Only Bazel knows what the BUILD file comes to: macros, globs, `select`, constants.
        let answer = self.query(&config, |args| bazel::targets_command(&package, &config.bazel, args)).await;
        let targets = match answer.and_then(|text| bazel::parse_targets(&package, &text)) {
            Ok(t) => t,
            Err(why) => {
                self.log(MessageType::ERROR, format!("Bazel can't say what {place} has:\n{why}")).await;
                // What was known of its crates was of another run, and this one says nothing.
                let known: Vec<Key> = {
                    let mut st = self.state.lock().unwrap();
                    let labels: Vec<String> = st.packages.get(&package.dir).map(|p| p.crates.iter().map(|(t, _)| t.label.clone()).collect()).unwrap_or_default();
                    let keys = labels.into_iter().map(|l| (package.module_root.clone(), l));
                    keys.filter(|k| st.crates.get_mut(k).is_some_and(|cs| cs.give_up())).collect()
                };
                for key in &known {
                    self.send_goals(key).await;
                }
                self.set_running(&package, generation, None);
                self.status("error", &place, format!("Bazel gave no answer about {place}; see the output"), 0, 0, 0.0).await;
                return;
            }
        };
        self.drop_missing(&package, &targets).await;
        let mut read = |p: &Path| std::fs::read_to_string(p).ok().map(|t| outline::parse(&t));
        let crates: Vec<(Target, Tree)> = targets.into_iter().map(|t| { let tree = modules::walk(&t.root, &Conditions::default(), &mut read); (t, tree) }).collect();
        let is_antt = !is_source(&path);
        let has = |(t, tree): &&(Target, Tree)| if is_antt { t.specs.iter().chain(&t.proofs).any(|p| canonical(p) == path) } else { tree.holds(&path) };
        let chosen: Vec<(Target, Tree)> = crates.iter().filter(has).cloned().collect();
        let found_none = crates.is_empty();
        {
            let mut st = self.state.lock().unwrap();
            let Some(ps) = st.packages.get_mut(&package.dir).filter(|ps| ps.generation == generation) else { return };
            ps.crates = crates;
        }
        if chosen.is_empty() {
            let file = path.strip_prefix(&package.dir).unwrap_or(&path).display().to_string();
            let message = if found_none {
                format!("{place} has no rattle_binary or rattle_library rule, so there is no crate to prove.")
            } else if is_antt {
                format!("No crate of {place} has {file} among its specs or proofs, so no check reads it.")
            } else {
                format!("No crate of {place} has {file}: no `mod` leads to it from a crate's root, so no check reads it.")
            };
            self.set_running(&package, generation, None);
            self.status("unavailable", &place, message.clone(), 0, 0, 0.0).await;
            if asked {
                self.client.show_message(MessageType::INFO, message).await;
            }
            return;
        }
        let mut ends = Vec::new();
        for (target, tree) in &chosen {
            ends.push((target.label.clone(), self.check_crate(&package, target, tree, &path, &ask, &config, generation).await));
        }
        self.set_running(&package, generation, None);
        let rank = |o: &Outcome| ["failed", "error", "partly", "built", "proved"].iter().position(|s| *s == o.state);
        let Some((label, worst)) = ends.iter().min_by_key(|(_, o)| rank(o)) else { return };
        let message = ends.iter().map(|(_, o)| o.message.as_str()).collect::<Vec<_>>().join("; ");
        let (goals, errors) = (ends.iter().map(|e| e.1.goals).sum(), ends.iter().map(|e| e.1.errors).sum());
        self.state.lock().unwrap().shown = Some((package.module_root.clone(), label.clone()));
        self.status(&worst.state, label, message, goals, errors, ends.iter().map(|e| e.1.seconds).sum()).await;
        // An edit may have come while this ran.
        self.retell(None).await;
    }

    /// The compiler's names of the functions that were asked for.
    fn names_asked(&self, ask: &Ask, tree: &Tree, path: &Path) -> Vec<String> {
        match ask {
            Ask::All => Vec::new(),
            Ask::Function(name) => vec![name.clone()],
            Ask::At(position) => {
                let Some(file) = tree.files.iter().find(|f| f.real == path) else { return Vec::new() };
                let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
                let outline = outline::parse(&text);
                let offset = LineIndex::new(&text).offset(&text, *position);
                names::function_at(&names::functions(&outline, &file.module), offset).map(|f| vec![f.compiler.clone()]).unwrap_or_default()
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn check_crate(&self, package: &Package, target: &Target, tree: &Tree, path: &Path, ask: &Ask, config: &Config, generation: u64) -> Outcome {
        let key: Key = (package.module_root.clone(), target.label.clone());
        let label = &target.label;
        let mut only = if target.proved { self.names_asked(ask, tree, path) } else { Vec::new() };
        // A library with `proves_on_build = False` is proved by its `.dev` only.
        let in_build = config.proof_mode == Mode::Build && target.proves_on_build && only.is_empty();
        let started = Instant::now();
        let give_up = |state: &str, message: String| Outcome { state: state.into(), message, mode: "trial".into(), seconds: started.elapsed().as_secs_f64(), ..Default::default() };

        // The files that the proof rests on, before anything reads them.
        let base = self.query(config, |_| bazel::output_base_command(package, &config.bazel)).await;
        let labels = self.query(config, |args| bazel::closure_command(package, target, &config.bazel, args)).await;
        let files = match base.and_then(|b| Ok((b, labels?))) {
            Ok((base, labels)) => bazel::parse_closure(package, Path::new(base.trim()), &labels),
            Err(why) => {
                self.log(MessageType::WARNING, format!("Bazel can't say what {label} rests on:\n{why}")).await;
                None
            }
        };
        let mut settings = ["MODULE.bazel", ".bazelrc", "user.bazelrc", ".bazelversion"].map(|f| package.module_root.join(f)).to_vec();
        settings.extend(std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".bazelrc")));
        let before = match files {
            // A file that can't be found is one whose changes nobody would see.
            Some(mut files) => tokio::task::spawn_blocking(move || {
                let known = files.clone();
                files.extend(settings);
                let s = Snapshot::take(&files);
                s.has_all(&known).then_some((files, s))
            }).await.ok().flatten(),
            None => None,
        };
        let folder = match scratch::new() {
            Ok(s) => s,
            Err(e) => return give_up("error", format!("Can't make a folder in {}: {e}", std::env::temp_dir().display())),
        };
        let events_file = folder.path().join("events.json");
        let (cmd, out, report) = loop {
            let cmd = bazel::check_command(package, target, in_build, &only, &config.bazel, &config.bazel_args, &events_file);
            let what = only.first().cloned().unwrap_or_else(|| label.clone());
            self.status("proving", label, format!("Proving {what}…"), 0, 0, 0.0).await;
            self.set_running(package, generation, Some(only.clone()));
            let out = match self.run_logged(&cmd, config).await {
                Ok(o) => o,
                Err(e) => {
                    self.log(MessageType::ERROR, format!("could not run {}: {e}", cmd.program)).await;
                    let end = give_up("error", format!("Could not run {}: {e}", cmd.program));
                    {
                        let mut st = self.state.lock().unwrap();
                        let cs = st.crates.entry(key.clone()).or_default();
                        cs.results.no_answer(&only);
                    }
                    self.tell(&key, target, end.clone()).await;
                    return end;
                }
            };
            let report = compiler::parse(&out.both());
            // Our name for a function isn't always the compiler's. Then check them all.
            if !only.is_empty() && report.messages.iter().any(|m| m.message.starts_with("no function's name starts with")) {
                only.clear();
                continue;
            }
            break (cmd, out, report);
        };
        let events = Events::parse(&std::fs::read_to_string(&events_file).unwrap_or_default());
        let passed = target.proved && out.ok && if in_build { events.has_verdict(target) } else { bazel::passed_trial(&out.stdout, target, &only) };
        let has_errors = report.messages.iter().any(|m| m.severity == compiler::Severity::Error && !m.has_goals());
        let evidence = if !target.proved || has_errors {
            Err("the crate has errors".to_string())
        } else {
            self.evidence(package, target, &events, before, in_build, &folder, config).await
        };

        // What the check said.
        let files = {
            let mut st = self.state.lock().unwrap();
            let State { docs, crates, .. } = &mut *st;
            let cs = crates.entry(key.clone()).or_default();
            let mut files = cs.files();
            let printed = diagnostics::path_mapper(package.module_root.clone(), None);
            let map = |p: &str| canonical(&printed(p));
            let lines = Buffers(docs);
            let diags = diagnostics::from_report(&report, &map, &lines);
            let sources = coverage::sources(tree, &mut |p| std::fs::read_to_string(p).ok().map(|t| { let o = outline::parse(&t); (t, o) }));
            cs.results.take_goals(&Run { report: &report, only: &only, sources: &sources, map: &map, diags: &diags, range: &|d| lsp_range(&lines, &d.path, &d.range) });
            cs.results.is_unproved_rule = !target.proved;
            if let Ok(e) = &evidence {
                cs.results.take_proofs(&e.coverage, passed, &only, in_build, &e.record);
            }
            // What the run said nothing of keeps its goals.
            cs.proof_diags.retain(|d| !only.is_empty() && d.function.as_ref().is_some_and(|f| !coverage::is_in_run(std::slice::from_ref(f), &only)));
            cs.proof_diags.extend(diags);
            files.extend(cs.files());
            files
        };
        if !out.ok && report.messages.is_empty() {
            self.log(MessageType::WARNING, format!("{} failed with no message that it understands:\n{}", cmd.display(), out.tail())).await;
        }
        if let (true, Err(why)) = (passed, &evidence) {
            self.log(MessageType::WARNING, format!("{label} passed its check, but {why}, so no function is called proved")).await;
        }
        self.publish(files).await;
        let end = self.outcome(&key, target, &cmd, &out, &only, in_build, passed, &evidence, started.elapsed().as_secs_f64());

        // A failed check proves nothing by itself. One more, of only the functions that it had
        // nothing against, can say that those are proved.
        let left = match &evidence {
            Ok(e) if !passed && end.errors == 0 && end.goals > 0 => {
                let mut left = coverage::left_to_confirm(&e.coverage, &Results::failing(&report));
                left.retain(|n| coverage::is_in_run(std::slice::from_ref(n), &only));
                left
            }
            _ => Vec::new(),
        };
        if let (Ok(e), false) = (&evidence, left.is_empty()) {
            self.set_running(package, generation, Some(left.clone()));
            self.tell(&key, target, end.clone()).await;
            let again = self.run_logged(&e.script.only_command(&left), config).await;
            let confirmed = again.is_ok_and(|o| o.ok && bazel::passed_trial(&o.stdout, target, &left)) && e.record.holds(&HashMap::new());
            if confirmed {
                let mut st = self.state.lock().unwrap();
                if let Some(cs) = st.crates.get_mut(&key) {
                    cs.results.take_proofs(&e.coverage, true, &left, false, &e.record);
                }
            }
        }
        self.set_running(package, generation, None);
        self.tell(&key, target, end.clone()).await;
        end
    }

    /// Everything that a claim needs besides the check's own word. The error says what is missing.
    #[allow(clippy::too_many_arguments)]
    async fn evidence(&self, package: &Package, target: &Target, events: &Events, before: Option<(Vec<PathBuf>, Snapshot)>, in_build: bool, scratch: &Scratch, config: &Config) -> Result<Evidence, String> {
        let (files, before) = before.ok_or("Bazel didn't say which files it rests on")?;
        let script = events.dev_script(target).and_then(|p| DevScript::read(&p)).ok_or("the options that Bazel checks it with can't be read")?;
        if script.crate_name != target.name || canonical(&package.module_root.join(&script.root)) != canonical(&target.root) {
            return Err("Bazel checked it with another root than its rule has".into());
        }
        let mir = scratch.path().join("mir");
        let made = run(&script.mir_command(&mir), config.niceness, config.timeout_secs).await.map_err(|e| e.to_string())?;
        let names = std::fs::read(&mir).ok().filter(|_| made.ok).and_then(|b| bazel::mir_names(&b, &script.crate_name));
        let names = names.ok_or("the compiler's list of its functions can't be read")?;
        let (root, conditions, rattle) = (target.root.clone(), script.conditions.clone(), canonical(&package.dir));
        let (sources, after) = tokio::task::spawn_blocking(move || (read_crate(&root, &conditions), Snapshot::take(&files))).await.map_err(|e| e.to_string())?;
        if after != before {
            return Err("a file that it rests on changed meanwhile".into());
        }
        let coverage = coverage::of_crate(&sources, &script, &names, !in_build);
        Ok(Evidence { coverage, record: Arc::new(after.record(|f| f.starts_with(&rattle))), script })
    }

    #[allow(clippy::too_many_arguments)]
    fn outcome(&self, key: &Key, target: &Target, cmd: &project::Command, out: &Output, only: &[String], in_build: bool, passed: bool, evidence: &Result<Evidence, String>, seconds: f64) -> Outcome {
        let st = self.state.lock().unwrap();
        let results = &st.crates[key].results;
        let (goals, errors) = (results.open_goals(), results.compile_errors);
        let label = &target.label;
        let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        let mode = if in_build { "build" } else { "trial" };
        // Of one function's check, its own errors say more than the goals that others have.
        let (state, message) = if goals > 0 && (errors == 0 || only.is_empty()) {
            ("failed", format!("{} not proved in {label}", count(goals, "goal")))
        } else if errors > 0 {
            ("failed", format!("{} in {label}", count(errors, "error")))
        } else if !out.ok {
            ("error", format!("{} failed; see the output", cmd.display()))
        } else if !target.proved {
            ("built", format!("{label} is built, but not proved: its rule has `proved = False`"))
        } else {
            match evidence {
                Err(why) => ("partly", format!("{label} passed its check ({mode}), but {why}, so no function is called proved")),
                Ok(_) if !passed => ("partly", format!("{} ended well, but didn't say that {label} is proved", cmd.display())),
                Ok(e) if results.all_proved(&e.coverage, &Now::new(&st.docs)) => {
                    let but = if e.script.unproved.is_empty() { String::new() } else { format!(", but for its unproved modules: {}", e.script.unproved.join(", ")) };
                    ("proved", format!("{label} proved ({mode}, {seconds:.1} s){but}"))
                }
                Ok(_) => match only.first() {
                    Some(name) => ("partly", format!("`{name}` proved (trial, {seconds:.1} s). Prove the crate to check the rest of {label}.")),
                    None => ("partly", format!("{label} was proved as it was {seconds:.1} s ago ({mode}), and has changed since")),
                },
            }
        };
        Outcome { state: state.into(), message, mode: mode.into(), goals, errors, seconds }
    }

    /// The crate's files with their text as it is now, in the editor or on disk.
    fn sources_now(st: &mut State, key: &Key) -> Vec<Source> {
        let tree = st.packages.values().filter(|p| p.module_root == key.0).flat_map(|p| &p.crates).find(|(t, _)| t.label == key.1).map(|c| c.1.clone());
        let State { docs, index, .. } = st;
        tree.map(|tree| coverage::sources(&tree, &mut |p| index.load(&canonical(p), docs.get(&canonical(p)).map(|t| t.as_str())).map(|f| (f.text.clone(), f.outline.clone())))).unwrap_or_default()
    }

    /// Sends `rattle/goals` for a crate, with how its last check ended.
    async fn tell(&self, key: &Key, target: &Target, end: Outcome) {
        {
            let mut st = self.state.lock().unwrap();
            let cs = st.crates.entry(key.clone()).or_default();
            cs.name = target.name.clone();
            cs.outcome = Some(end);
        }
        self.send_goals(key).await;
        self.refresh_lenses();
    }

    async fn send_goals(&self, key: &Key) {
        let params = {
            let mut st = self.state.lock().unwrap();
            let sources = Self::sources_now(&mut st, key);
            let State { docs, crates, .. } = &mut *st;
            let now = Now::new(docs);
            let Some(cs) = crates.get_mut(key) else { return };
            let Some(end) = cs.outcome.clone() else { return };
            cs.told = cs.results.standing(&now);
            let functions = cs.results.views(&sources, &now);
            let has_changed = functions.iter().any(|f| f.status == "changed") && matches!(end.state.as_str(), "proved" | "partly");
            GoalsParams {
                root: key.0.display().to_string(),
                label: key.1.clone(),
                name: cs.name.clone(),
                state: if has_changed { "changed".into() } else { end.state },
                mode: end.mode,
                seconds: end.seconds,
                errors: end.errors,
                functions,
            }
        };
        self.client.send_notification::<GoalsNotification>(params).await;
    }

    /// After an edit, a save or a change on disk: takes back in the panel, the status bar and the
    /// lenses what no longer stands, and gives it back if the text is again what was proved.
    /// `file` is the one that changed, if only one can have.
    pub async fn retell(&self, file: Option<&Path>) {
        let moved: Vec<Key> = {
            let st = self.state.lock().unwrap();
            let now = Now::new(&st.docs);
            let about = |cs: &CrateState| cs.outcome.is_some() && file.is_none_or(|f| cs.results.rests_on(f));
            st.crates.iter().filter(|(_, cs)| about(cs) && cs.results.standing(&now) != cs.told).map(|(k, _)| k.clone()).collect()
        };
        for key in &moved {
            self.send_goals(key).await;
            let status = {
                let st = self.state.lock().unwrap();
                let busy = st.packages.values().any(|p| p.running.is_some());
                let end = st.crates.get(key).and_then(|cs| cs.outcome.clone()).filter(|e| matches!(e.state.as_str(), "proved" | "partly"));
                let stands = st.crates.get(key).is_some_and(|cs| cs.results.standing(&Now::new(&st.docs)) == cs.results.proofs());
                end.filter(|_| !busy && st.shown.as_ref() == Some(key)).map(|e| (e, stands))
            };
            match status {
                Some((e, true)) => self.status(&e.state, &key.1, e.message, e.goals, e.errors, e.seconds).await,
                Some((e, false)) => self.status("changed", &key.1, format!("A file that the proof of {} rests on has changed since. Save to prove it again.", key.1), 0, 0, e.seconds).await,
                None => {}
            }
        }
        if !moved.is_empty() {
            self.refresh_lenses();
        }
    }

    /// Forgets every proof, as when Bazel is to be run in another way.
    pub async fn forget_proofs(&self) {
        let (keys, shown) = {
            let mut st = self.state.lock().unwrap();
            let shown = st.shown.clone().filter(|k| st.crates.get(k).is_some_and(|cs| cs.results.proofs() > 0));
            let keys: Vec<Key> = st.crates.iter_mut().filter_map(|(k, cs)| cs.give_up().then(|| k.clone())).collect();
            (keys, shown)
        };
        for key in &keys {
            self.send_goals(key).await;
        }
        if let Some((_, label)) = shown {
            self.status("changed", &label, format!("The settings for Bazel have changed since the proof of {label}. Save to prove it again."), 0, 0, 0.0).await;
        }
        if !keys.is_empty() {
            self.refresh_lenses();
        }
    }

    /// Looks every few seconds whether another program changed what a proof rests on, such as `git`
    /// in a folder that the client doesn't watch.
    pub async fn keep_looking(self) {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let has_proofs = self.state.lock().unwrap().crates.values().any(|cs| cs.told > 0);
            if has_proofs {
                self.retell(None).await;
            }
        }
    }

    /// The module that a file is, for the names of its functions: from what Bazel said, or else by
    /// where the file is.
    pub fn module_of(st: &State, path: &Path) -> Vec<String> {
        let known = Package::of(path).and_then(|p| st.packages.get(&p.dir));
        if let Some(file) = known.and_then(|p| p.crates.iter().flat_map(|(_, t)| &t.files).find(|f| f.real == path)) {
            return file.module.clone();
        }
        let Some(krate) = Crate::locate(path).filter(|k| k.root_file != path) else { return Vec::new() };
        let Some(rel) = krate.root_file.parent().and_then(|dir| path.strip_prefix(dir).ok()) else { return Vec::new() };
        let mut parts: Vec<String> = rel.with_extension("").components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        if parts.len() > 1 && parts.last().is_some_and(|p| p == "mod") {
            parts.pop();
        }
        parts
    }

    /// What a lens or a hover says of a function, and whether a click on it has something to run.
    pub fn title(st: &State, package: &Package, path: &Path, name: &str, now: &Now) -> (String, bool) {
        let Some(ps) = st.packages.get(&package.dir) else { return Status::Unknown.title() };
        if ps.running.as_ref().is_some_and(|only| coverage::is_in_run(&[name.to_string()], only)) {
            return ("proving…".into(), true);
        }
        let holders = ps.crates.iter().filter(|(_, tree)| tree.holds(path));
        let said = holders.map(|(t, _)| st.crates.get(&(package.module_root.clone(), t.label.clone())).map_or(Status::Unknown, |cs| cs.results.status(name, now)));
        said.reduce(Status::and).unwrap_or(Status::Unknown).title()
    }

    /// Checks the crate's types a moment after an edit, on a copy with the editor's text. A new edit
    /// stops the check of the one before, so that there is one compiler at a time for a crate.
    pub fn schedule_check(&self, path: &Path) {
        let config = self.config();
        if config.macos_root.is_some() { return; }
        if !config.check_on_change || !is_source(path) || no_proofs_here().is_some() {
            return;
        }
        let Some(krate) = Crate::locate(path) else { return };
        let Some(fast) = FastCheck::find(&krate, config.compiler.as_deref().map(Path::new)) else { return };
        let key: Key = (krate.module_root.clone(), krate.label());
        let this = self.clone();
        let mut st = self.state.lock().unwrap();
        let cs = st.crates.entry(key.clone()).or_default();
        if let Some(t) = cs.check_task.take() {
            t.abort();
        }
        cs.check_generation += 1;
        let generation = cs.check_generation;
        cs.check_task = Some(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            this.check_types(krate, fast, key, generation, config).await;
        }));
    }

    async fn check_types(&self, krate: Crate, fast: FastCheck, key: Key, generation: u64, config: Config) {
        let Ok(folder) = scratch::new() else { return };
        let src = krate.package.join("src");
        let copy = folder.path().join("src");
        let Ok(root) = krate.root_file.strip_prefix(&src).map(|r| copy.join(r)) else { return };
        let open: HashMap<PathBuf, String> = self.state.lock().unwrap().docs.iter().filter(|(p, _)| p.starts_with(&krate.package)).map(|(p, t)| (p.clone(), t.clone())).collect();
        for file in krate.source_files() {
            let Ok(rel) = file.strip_prefix(&src) else { continue };
            let to = copy.join(rel);
            let text = open.get(&file).cloned().or_else(|| std::fs::read_to_string(&file).ok()).unwrap_or_default();
            let _ = to.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(&to, text);
        }
        let cmd = fast.command(&krate, &root, &folder.path().join("out"));
        let Ok(out) = run(&cmd, config.niceness, 120).await else { return };
        let report: Report = compiler::parse(&out.both());
        let printed = diagnostics::path_mapper(krate.module_root.clone(), Some((copy, src)));
        let files = {
            let mut st = self.state.lock().unwrap();
            let State { docs, crates, .. } = &mut *st;
            let Some(cs) = crates.get_mut(&key).filter(|cs| cs.check_generation == generation) else { return };
            let mut files = cs.files();
            cs.check_diags = diagnostics::from_report(&report, &|p| canonical(&printed(p)), &Buffers(docs));
            files.extend(cs.files());
            files
        };
        self.publish(files).await;
    }
}
