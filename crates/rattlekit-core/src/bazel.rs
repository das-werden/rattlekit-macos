//! What Bazel says: which crates a package has, which files a crate's proof rests on, what a run
//! built, and with which options it checked. Nothing here guesses: what can't be read is an error or
//! `None`, and then no function is called proved.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::modules::Conditions;
use crate::project::{Command, Package};

/// A crate of a package, as Bazel has it after macros, globs and defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    /// `//pkg:app`.
    pub label: String,
    pub name: String,
    pub is_library: bool,
    /// It has a `NAME.dev`, which is so if its rule doesn't say `proved = False`.
    pub proved: bool,
    /// `proves_on_build = False` makes this false.
    pub proves_on_build: bool,
    pub root: PathBuf,
    pub specs: Vec<PathBuf>,
    pub proofs: Vec<PathBuf>,
}

fn query(package: &Package, bazel: &str, extra: &[String], output: &str, what: String) -> Command {
    let mut args: Vec<String> = ["query", "--color=no", "--noshow_progress"].map(String::from).to_vec();
    args.extend(extra.iter().cloned());
    args.extend([format!("--output={output}"), what]);
    Command { program: bazel.to_string(), args, cwd: package.module_root.clone() }
}

/// Asks for the rules of a package. It takes some 60 ms once Bazel's server runs.
pub fn targets_command(package: &Package, bazel: &str, extra: &[String]) -> Command {
    query(package, bazel, extra, "streamed_jsonproto", format!("//{}:all", package.label))
}

/// Asks for every source, BUILD and `.bzl` file that a crate's proof can depend on, the compiler and
/// the standard library included.
pub fn closure_command(package: &Package, target: &Target, bazel: &str, extra: &[String]) -> Command {
    let dep = if target.proved { format!("{}.dev", target.label) } else { target.label.clone() };
    let mut cmd = query(package, bazel, extra, "label", format!("let all = deps({dep}) in kind('source file', $all) union buildfiles($all)"));
    // So that each label starts with `@@` and its repository's one name.
    cmd.args.insert(3, "--consistent_labels".into());
    cmd
}

/// Asks where Bazel keeps other repositories.
pub fn output_base_command(package: &Package, bazel: &str) -> Command {
    Command { program: bazel.to_string(), args: vec!["info".into(), "output_base".into()], cwd: package.module_root.clone() }
}

/// The file of a label in this package, or of one with a package of the same module.
fn file_of(package: &Package, label: &str) -> Option<PathBuf> {
    let rest = label.strip_prefix("@@").unwrap_or(label).strip_prefix("//")?;
    let (pkg, name) = rest.split_once(':')?;
    Some(package.module_root.join(pkg).join(name))
}

/// Reads [`targets_command`]'s output.
pub fn parse_targets(package: &Package, output: &str) -> Result<Vec<Target>, String> {
    struct Rule {
        class: String,
        name: String,
        attributes: HashMap<String, Value>,
    }
    let mut rules = Vec::new();
    for line in output.lines().filter(|l| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(line).map_err(|e| format!("bazel query gave a line that is no JSON: {e}"))?;
        let Some(rule) = v.get("rule") else { continue };
        let (Some(class), Some(label)) = (rule["ruleClass"].as_str(), rule["name"].as_str()) else { continue };
        let name = label.rsplit(':').next().unwrap_or(label).to_string();
        let attributes = rule["attribute"].as_array().into_iter().flatten().filter_map(|a| Some((a["name"].as_str()?.to_string(), a.clone()))).collect();
        rules.push(Rule { class: class.to_string(), name, attributes });
    }
    let has_dev: HashSet<&str> = rules.iter().filter(|r| r.class == "_dev").filter_map(|r| r.name.strip_suffix(".dev")).collect();
    let mut out: Vec<Target> = Vec::new();
    for r in &rules {
        // NAME, or NAME.crate for a program with foreign code. NAME.tests is the same crate again.
        let base = r.name.strip_suffix(".crate").unwrap_or(&r.name);
        if !matches!(r.class.as_str(), "_library" | "_binary") || base.contains('.') {
            continue;
        }
        let text = |key: &str| r.attributes.get(key).and_then(|a| a["stringValue"].as_str()).map(String::from);
        let files = |key: &str| -> Vec<PathBuf> {
            let list = r.attributes.get(key).and_then(|a| a["stringListValue"].as_array()).cloned().unwrap_or_default();
            list.iter().filter_map(|l| file_of(package, l.as_str()?)).collect()
        };
        let Some(root) = text("root").and_then(|l| file_of(package, &l)) else { continue };
        out.push(Target {
            label: format!("//{}:{base}", package.label),
            name: base.to_string(),
            is_library: r.class == "_library" && r.name == base,
            proved: has_dev.contains(base),
            proves_on_build: r.attributes.get("proves_on_build").and_then(|a| a["booleanValue"].as_bool()).unwrap_or(false),
            root,
            specs: files("specs"),
            proofs: files("proofs"),
        });
    }
    Ok(out)
}

/// Reads [`closure_command`]'s output, a label in each line. `None` if a line is anything else.
pub fn parse_closure(package: &Package, output_base: &Path, output: &str) -> Option<Vec<PathBuf>> {
    let mut out = Vec::new();
    for line in output.lines().filter(|l| !l.trim().is_empty()) {
        let (repository, rest) = line.strip_prefix("@@")?.split_once("//")?;
        let (folder, name) = rest.split_once(':')?;
        let root = if repository.is_empty() { package.module_root.clone() } else { output_base.join("external").join(repository) };
        out.push(root.join(folder).join(name));
    }
    (!out.is_empty()).then_some(out)
}

/// The command that checks a crate, writing Bazel's own account of the build to `events`.
pub fn check_command(package: &Package, target: &Target, build: bool, only: &[String], bazel: &str, extra: &[String], events: &Path) -> Command {
    let mut args = vec![if build || !target.proved { "build" } else { "run" }.to_string(), "--color=no".into()];
    args.extend(extra.iter().cloned());
    args.push(format!("--build_event_json_file={}", events.display()));
    if !target.proved {
        args.push(target.label.clone());
    } else {
        if build {
            args.push(target.label.clone());
        }
        // In a build it is made too, for its options.
        args.push(format!("{}.dev", target.label));
    }
    if !only.is_empty() {
        args.push("--".into());
        args.extend(only_words(only));
    }
    Command { program: bazel.to_string(), args, cwd: package.module_root.clone() }
}

/// Checks only the functions whose names start so, and takes the contracts of others as they are.
fn only_words(only: &[String]) -> Vec<String> {
    let mut words: Vec<String> = only.iter().flat_map(|name| ["--only".to_string(), name.clone()]).collect();
    words.push("--no-callees".into());
    words
}

/// The path of a `file://` URI. `None` for a file that Bazel left on another computer.
fn path_of(uri: &str) -> Option<PathBuf> {
    let (mut out, bytes, mut i) = (Vec::new(), uri.strip_prefix("file://")?.as_bytes(), 0);
    while i < bytes.len() {
        let code = (bytes[i] == b'%').then(|| std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok().and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

/// What a run built, from `--build_event_json_file`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Events {
    /// The labels that were completed, each with the files that it gave.
    built: HashMap<String, Vec<(String, PathBuf)>>,
}

impl Events {
    pub fn parse(text: &str) -> Events {
        let mut sets: HashMap<String, (Vec<(String, PathBuf)>, Vec<String>)> = HashMap::new();
        let mut done: Vec<(String, Vec<String>)> = Vec::new();
        let ids = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|s| s["id"].as_str().map(String::from)).collect() };
        for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            if let (Some(id), Some(set)) = (v["id"]["namedSet"]["id"].as_str(), v.get("namedSetOfFiles")) {
                let files = set["files"].as_array().into_iter().flatten();
                let files = files.filter_map(|f| Some((f["name"].as_str()?.to_string(), path_of(f["uri"].as_str()?)?))).collect();
                sets.insert(id.to_string(), (files, ids(&set["fileSets"])));
            }
            if let (Some(label), Some(true)) = (v["id"]["targetCompleted"]["label"].as_str(), v["completed"]["success"].as_bool()) {
                // Only the default outputs have the proofs: `--output_groups=code` builds without them.
                let default = v["completed"]["outputGroup"].as_array().into_iter().flatten().find(|g| g["name"] == "default" && g["incomplete"] != true);
                if let Some(group) = default {
                    done.push((label.trim_start_matches('@').to_string(), ids(&group["fileSets"])));
                }
            }
        }
        let mut built = HashMap::new();
        for (label, mut pending) in done {
            let (mut files, mut seen) = (Vec::new(), HashSet::new());
            while let Some(id) = pending.pop() {
                if let Some((own, below)) = sets.get(&id).filter(|_| seen.insert(id.clone())) {
                    files.extend(own.iter().cloned());
                    pending.extend(below.iter().cloned());
                }
            }
            built.insert(label, files);
        }
        Events { built }
    }

    fn file(&self, label: &str, name: &str) -> Option<&Path> {
        let files = self.built.get(label)?;
        files.iter().find(|(n, _)| n.rsplit('/').next() == Some(name)).map(|(_, p)| p.as_path())
    }

    /// The script `NAME.dev` that Bazel wrote for this crate.
    pub fn dev_script(&self, target: &Target) -> Option<PathBuf> {
        self.file(&format!("{}.dev", target.label), &format!("{}.dev", target.name)).map(|p| p.to_path_buf())
    }

    /// Whether this build made what only a proved crate gives: a program's verdict comes with its
    /// executable, and a library's theorem is type checked into `NAME.typing`.
    pub fn has_verdict(&self, target: &Target) -> bool {
        let name = if target.is_library { format!("{}.typing", target.name) } else { target.name.clone() };
        target.proved && (target.proves_on_build || !target.is_library) && self.file(&target.label, &name).is_some()
    }
}

/// Whether the crate's own check said that it passed: `app passes its trial. Only a build ..`, or
/// `app passes its trial, given --only f --no-callees. Only a build ..`.
pub fn passed_trial(output: &str, target: &Target, only: &[String]) -> bool {
    let given = if only.is_empty() { String::new() } else { format!(", given {}", only_words(only).join(" ")) };
    let line = format!("{} passes its trial{given}. Only a build checks the rest, and gives a verdict.", target.name);
    output.lines().any(|l| l.trim_end() == line)
}

/// The script that Bazel writes for `NAME.dev` (`rattle/bazel/dev.bzl`): the check's command with
/// every option as Bazel worked it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevScript {
    pub path: PathBuf,
    /// Where it runs, which has links to all that it reads.
    pub folder: PathBuf,
    pub crate_name: String,
    /// Relative to the folder, as the compiler prints it.
    pub root: String,
    pub unproved: Vec<String>,
    pub conditions: Conditions,
    rattle: String,
    /// The options that say how the crate is compiled, which the `mir` step takes too.
    compile: Vec<String>,
}

/// Words of a line of shell that has only plain words and single quotes, as the script does.
fn shell_words(line: &str) -> Vec<String> {
    let (mut out, mut word, mut open) = (Vec::new(), None::<String>, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                open = !open;
                word.get_or_insert_with(String::new);
            }
            '\\' if !open => word.get_or_insert_with(String::new).extend(chars.next()),
            c if c.is_whitespace() && !open => out.extend(word.take()),
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    out.extend(word);
    out
}

impl DevScript {
    pub fn read(path: &Path) -> Option<DevScript> {
        let text = std::fs::read_to_string(path).ok()?;
        let mut runfiles = path.as_os_str().to_owned();
        runfiles.push(".runfiles");
        DevScript::parse(path, &PathBuf::from(runfiles).join("_main"), &text)
    }

    fn parse(path: &Path, folder: &Path, text: &str) -> Option<DevScript> {
        let words = shell_words(text.lines().find(|l| l.starts_with("./") && l.contains(" theorem "))?);
        let mut s = DevScript {
            path: path.to_path_buf(),
            folder: folder.to_path_buf(),
            crate_name: String::new(),
            root: words.last().filter(|w| !w.starts_with('-'))?.clone(),
            unproved: Vec::new(),
            conditions: Conditions::default(),
            rattle: words.first()?.clone(),
            compile: Vec::new(),
        };
        let mut i = 2;
        while i + 1 < words.len() {
            let (option, value) = (words[i].as_str(), words[i + 1].clone());
            if !option.starts_with("--") || matches!(option, "--untracked" | "--trial" | "--sliced" | "--tests") {
                i += 1;
                continue;
            }
            match option {
                "--crate-name" => s.crate_name = value.clone(),
                "--unproved-module" => s.unproved.push(value.clone()),
                "--feature" => s.conditions.features.push(value.split_once('/')?.1.to_string()),
                "--no-debug-assertions" => s.conditions.debug_assertions = false,
                _ => {}
            }
            let compiles = matches!(option, "--crate-name" | "--library-crates" | "--feature" | "--no-debug-assertions" | "--edition" | "--env" | "--interface" | "--codegen-interface" | "--search-depth");
            if compiles || option.starts_with("--max-") {
                s.compile.extend([option.to_string(), value]);
            }
            i += 2;
        }
        (!s.crate_name.is_empty()).then_some(s)
    }

    /// Checks only these functions, without Bazel: what the script reads is built already.
    pub fn only_command(&self, only: &[String]) -> Command {
        Command { program: self.path.display().to_string(), args: only_words(only), cwd: self.folder.clone() }
    }

    /// Writes the crate's MIR, which names each function that the crate really has: after macros
    /// and `cfg`, and from no file that the crate doesn't read. It takes the time of a type check.
    pub fn mir_command(&self, output: &Path) -> Command {
        let mut args = vec!["mir".to_string()];
        args.extend(self.compile.iter().cloned());
        args.extend(["--output".into(), output.display().to_string(), self.root.clone()]);
        Command { program: self.folder.join(&self.rattle).display().to_string(), args, cwd: self.folder.clone() }
    }
}

/// The names in a crate's MIR file, as goals have them: `impl-Size-for-Few-2-size` for
/// `app::impl-Size-for-Few-2::size`. `None` if this is no such file.
pub fn mir_names(bytes: &[u8], crate_name: &str) -> Option<HashSet<String>> {
    let header = bytes.split(|b| *b == b'\n').next()?;
    if !header.starts_with(b"rattle ") || !header.ends_with(b" mir") {
        return None;
    }
    // Each name follows its length: a byte, or after a 255, four.
    let prefix = format!("{crate_name}::");
    let mut names = HashSet::new();
    for at in 1..bytes.len().saturating_sub(prefix.len()) {
        if !bytes[at..].starts_with(prefix.as_bytes()) {
            continue;
        }
        let len = match bytes[at - 1] {
            n @ 1..=254 => n as usize,
            _ if at >= 5 && bytes[at - 5] == 255 => u32::from_le_bytes(bytes[at - 4..at].try_into().unwrap()) as usize,
            _ => continue,
        };
        let Some(name) = bytes.get(at..at.saturating_add(len)).and_then(|b| std::str::from_utf8(b).ok()) else { continue };
        if let Some(rest) = name.strip_prefix(&prefix).filter(|r| r.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '#'))) {
            names.insert(rest.replace("::", "-"));
        }
    }
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package() -> Package {
        Package { module_root: "/m".into(), dir: "/m/pkg/app".into(), label: "pkg/app".into() }
    }

    fn rule(class: &str, name: &str, attributes: Value) -> String {
        let list: Vec<Value> = attributes.as_object().unwrap().iter().map(|(k, v)| {
            let mut a = v.clone();
            a["name"] = Value::String(k.clone());
            a
        }).collect();
        serde_json::json!({"type": "RULE", "rule": {"name": format!("//pkg/app:{name}"), "ruleClass": class, "attribute": list}}).to_string()
    }

    #[test]
    fn reads_targets() {
        let root = |f: &str| serde_json::json!({"root": {"stringValue": format!("//pkg/app:src/{f}")}, "proves_on_build": {"booleanValue": true}, "proofs": {"stringListValue": ["//pkg/app:proofs/Lib.antt", "@@other//x:y"]}});
        let text = [
            rule("_library", "app_lib", root("lib.rt")),
            rule("_dev", "app_lib.dev", root("lib.rt")),
            rule("_library", "app_lib.tests", root("lib.rt")),
            rule("_dev", "app_lib.tests.dev", root("lib.rt")),
            rule("_binary", "app", root("main.rt")),
            rule("filegroup", "app_files", serde_json::json!({})),
            serde_json::json!({"type": "SOURCE_FILE"}).to_string(),
        ]
        .join("\n");
        let t = parse_targets(&package(), &text).unwrap();
        assert_eq!(t.iter().map(|t| (t.label.as_str(), t.is_library, t.proved)).collect::<Vec<_>>(), [("//pkg/app:app_lib", true, true), ("//pkg/app:app", false, false)]);
        assert_eq!(t[0].root, PathBuf::from("/m/pkg/app/src/lib.rt"));
        assert_eq!(t[0].proofs, [PathBuf::from("/m/pkg/app/proofs/Lib.antt")]);
        assert!(parse_targets(&package(), "Loading: 1 packages").is_err());
    }

    #[test]
    fn reads_the_closure() {
        let text = "@@//pkg/app:src/a.rt\n@@//:build/rattle\n@@rattle+//library/std:src/a b.rt\n";
        let parse = |t: &str| parse_closure(&package(), Path::new("/out"), t);
        assert_eq!(parse(text).unwrap(), ["/m/pkg/app/src/a.rt", "/m/build/rattle", "/out/external/rattle+/library/std/src/a b.rt"].map(PathBuf::from));
        assert_eq!(parse(&format!("{text}WARNING: something\n")), None);
        assert_eq!(parse(&format!("{text}@rattle//library/std:x\n")), None);
        assert_eq!(parse(""), None);
    }

    fn target(name: &str, is_library: bool) -> Target {
        Target { label: format!("//pkg/app:{name}"), name: name.into(), is_library, proved: true, proves_on_build: true, ..Default::default() }
    }

    fn event(label: &str, group: &str, set: &str) -> String {
        serde_json::json!({"id": {"targetCompleted": {"label": label}}, "completed": {"success": true, "outputGroup": [{"name": group, "fileSets": [{"id": set}]}]}}).to_string()
    }

    fn set(id: &str, files: &[&str], below: &[&str]) -> String {
        let files: Vec<Value> = files.iter().map(|f| serde_json::json!({"name": format!("pkg/app/{f}"), "uri": format!("file:///out/pkg/app/{f}")})).collect();
        let below: Vec<Value> = below.iter().map(|b| serde_json::json!({"id": b})).collect();
        serde_json::json!({"id": {"namedSet": {"id": id}}, "namedSetOfFiles": {"files": files, "fileSets": below}}).to_string()
    }

    /// A build that says nothing of a crate, or that left its proofs out, is no verdict on it.
    #[test]
    fn a_verdict_needs_the_proofs() {
        let (lib, app) = (target("lib", true), target("app", false));
        let e = Events::parse(&[set("1", &["lib.rti"], &["2"]), set("2", &["lib.typing"], &[]), event("//pkg/app:lib", "default", "1")].join("\n"));
        assert!(e.has_verdict(&lib) && !e.has_verdict(&app));
        let code = Events::parse(&[set("1", &["lib.typing"], &[]), event("//pkg/app:lib", "code", "1")].join("\n"));
        assert!(!code.has_verdict(&lib));
        let only_code = Events::parse(&[set("1", &["lib.rti"], &[]), event("//pkg/app:lib", "default", "1")].join("\n"));
        assert!(!only_code.has_verdict(&lib));
        let e = Events::parse(&[set("1", &["app"], &[]), event("//pkg/app:app", "default", "1"), set("3", &["app.dev"], &[]), event("//pkg/app:app.dev", "default", "3")].join("\n"));
        assert!(e.has_verdict(&app));
        assert!(!e.has_verdict(&Target { proved: false, ..app.clone() }));
        assert_eq!(e.dev_script(&app), Some(PathBuf::from("/out/pkg/app/app.dev")));
        let failed = event("//pkg/app:app", "default", "1").replace("true", "false");
        assert!(!Events::parse(&[set("1", &["app"], &[]), failed].join("\n")).has_verdict(&app));
    }

    #[test]
    fn a_pass_is_the_crates_own_line() {
        let app = target("app", false);
        assert!(passed_trial("INFO: x\napp passes its trial. Only a build checks the rest, and gives a verdict.\n", &app, &[]));
        assert!(!passed_trial("app_lib passes its trial. Only a build checks the rest, and gives a verdict.\n", &app, &[]));
        assert!(!passed_trial("app has no tests to prove.\n", &app, &[]));
        let only = ["f".to_string(), "g".to_string()];
        let line = "app passes its trial, given --only f --only g --no-callees. Only a build checks the rest, and gives a verdict.\n";
        assert!(passed_trial(line, &app, &only) && !passed_trial(line, &app, &[]) && !passed_trial(line, &app, &only[..1]));
    }

    #[test]
    fn reads_uris() {
        assert_eq!(path_of("file:///a%20b/%C3%A9%"), Some(PathBuf::from("/a b/é%")));
        assert_eq!(path_of("bytestream://cache/x"), None);
    }

    #[test]
    fn reads_the_script() {
        let text = "#!/bin/bash\nset -eu\n./rattle theorem --threads \"$(nproc)\" \"$@\" --untracked --output \"$state/theorem\" '--trial' '--crate-name' 'app' '--feature' 'app/x' '--no-debug-assertions' 'app' '--env' 'app/WHO=it'\\''s me' '--logic' 'std=antt/lib/src' '--interface' 'library/std/std.rti' '--contracts' 'library/std/std.contracts' '--max-type-depth' '64' '--unproved-module' 'raw' '--unproved-module' 'io-error' '--antt' 'Lib.antt=pkg/app/proofs/Lib.antt' 'pkg/app/src/main.rt'\n";
        let s = DevScript::parse(Path::new("/out/app.dev"), Path::new("/out/app.dev.runfiles/_main"), text).unwrap();
        assert_eq!((s.crate_name.as_str(), s.root.as_str()), ("app", "pkg/app/src/main.rt"));
        assert_eq!(s.unproved, ["raw", "io-error"]);
        assert_eq!(s.conditions, Conditions { features: vec!["x".into()], debug_assertions: false });
        let mir = s.mir_command(Path::new("/tmp/o"));
        assert_eq!(mir.args.join(" "), "mir --crate-name app --feature app/x --no-debug-assertions app --env app/WHO=it's me --interface library/std/std.rti --max-type-depth 64 --output /tmp/o pkg/app/src/main.rt");
        assert_eq!(s.only_command(&["f".into()]).args, ["--only", "f", "--no-callees"]);
        assert_eq!(DevScript::parse(Path::new("x"), Path::new("y"), "echo hi"), None);
    }

    #[test]
    fn reads_mir_names() {
        let mut b = b"rattle 178810e5 mir\n\n\0\0".to_vec();
        for n in ["app::main", "app::impl-Size-for-Few-2::size", "application::no", "app::a b"] {
            b.push(n.len() as u8);
            b.extend(n.bytes());
        }
        let long = format!("app::{}", "x".repeat(300));
        b.push(255);
        b.extend((long.len() as u32).to_le_bytes());
        b.extend(long.bytes());
        b.extend(b"\x90app::cut");
        let names = mir_names(&b, "app").unwrap();
        let mut got: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        got.sort();
        assert_eq!(got, ["impl-Size-for-Few-2-size", "main", &long[5..]]);
        assert_eq!(mir_names(b"rattle x theorem\n", "app"), None);
    }
}
