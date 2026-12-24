// Modified by das-werden for native macOS support in rattlekit-macos.
//! Where a `.rt` file sits: its Bazel module, its package and the crate's rule, and how to check it.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::outline::{self, Span};
use crate::modules::{self, Conditions};
use crate::starlark::{self, Value};

/// A `rattle_*` rule call in a BUILD file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Rule {
    /// `rattle_binary`, `rattle_library`, `rattle_test`, ..
    pub kind: String,
    pub name: String,
    /// `proved = False`.
    pub unproved: bool,
    /// `proves_on_build = False`.
    pub no_proofs_on_build: bool,
    /// `unproved = ["io-error"]`: modules that the theorem leaves out.
    pub unproved_modules: Vec<String>,
    pub axioms: Vec<String>,
    pub deps: Vec<String>,
    pub root: Option<String>,
    /// Attributes that aren't literals, or `**` for a `**kwargs`: only Bazel knows their values.
    pub unclear: Vec<String>,
    /// Byte span of the call in the BUILD file.
    #[serde(skip)]
    pub span: Span,
    /// Byte spans of the attributes that matter to a reviewer.
    #[serde(skip)]
    pub attr_spans: Vec<(String, Span)>,
}

/// The path with its links resolved, in the form that editors and Bazel write it: on Windows,
/// `C:\x` rather than `\\?\C:\x`. A path that doesn't exist is returned as it is.
pub fn canonical(path: &Path) -> PathBuf {
    let Ok(real) = std::fs::canonicalize(path) else { return path.to_path_buf() };
    if cfg!(windows) {
        let text = real.to_string_lossy();
        if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{share}"));
        }
        if let Some(plain) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(plain);
        }
    }
    real
}

pub fn find_up(start: &Path, names: &[&str]) -> Option<PathBuf> {
    let mut dir = if start.is_dir() { Some(start) } else { start.parent() };
    while let Some(d) = dir {
        if names.iter().any(|n| d.join(n).is_file()) {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

pub fn module_root(file: &Path) -> Option<PathBuf> {
    find_up(file, &["MODULE.bazel", "WORKSPACE", "WORKSPACE.bazel"])
}

/// The nearest folder with a BUILD file, at or under the module's root.
pub fn package_dir(file: &Path, root: &Path) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d.join("BUILD.bazel").is_file() || d.join("BUILD").is_file() {
            return Some(d.to_path_buf());
        }
        if d == root {
            break;
        }
        dir = d.parent();
    }
    None
}

pub fn build_file(package: &Path) -> Option<PathBuf> {
    ["BUILD.bazel", "BUILD"].iter().map(|n| package.join(n)).find(|p| p.is_file())
}

/// Reads the `rattle_*` rules of a BUILD file, as far as they are plain calls with literals. This is
/// for places where a wrong guess does no harm; what Bazel makes of the file is in [`crate::bazel`].
pub fn parse_build(text: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    for call in starlark::calls(text, |name| name.starts_with("rattle_")) {
        let mut rule = Rule { kind: call.function.clone(), span: call.span, ..Default::default() };
        for (i, arg) in call.arguments.iter().enumerate() {
            let key = match &arg.name {
                Some(name) => name.as_str(),
                None if i == 0 => "name",
                None => {
                    rule.unclear.push("**".into());
                    continue;
                }
            };
            let mut mark = false;
            match (key, &arg.value) {
                ("name", Value::Text(v)) => rule.name = v.clone(),
                ("root", Value::Text(v)) => rule.root = Some(v.clone()),
                ("deps", Value::List(v)) => rule.deps = v.clone(),
                ("proved", Value::Bool(v)) => (rule.unproved, mark) = (!v, true),
                ("proves_on_build", Value::Bool(v)) => (rule.no_proofs_on_build, mark) = (!v, true),
                ("unproved", Value::List(v)) => (rule.unproved_modules, mark) = (v.clone(), true),
                ("axioms", Value::List(v)) => (rule.axioms, mark) = (v.clone(), true),
                ("name" | "root" | "deps" | "proved" | "proves_on_build" | "unproved" | "axioms" | "srcs", _) => rule.unclear.push(key.into()),
                _ => {}
            }
            if mark {
                rule.attr_spans.push((key.to_string(), arg.span));
            }
        }
        if !rule.name.is_empty() {
            rules.push(rule);
        }
    }
    rules
}

/// The `path` that a MODULE.bazel's `local_path_override(module_name = NAME, path = ..)` gives,
/// as written: relative paths are relative to the module's folder.
pub fn local_path_override(module: &str, name: &str) -> Option<String> {
    let wanted = Value::Text(name.to_string());
    let call = starlark::calls(module, |f| f == "local_path_override").into_iter().find(|c| c.argument("module_name") == Some(&wanted))?;
    match call.argument("path")? {
        Value::Text(path) => Some(path.clone()),
        _ => None,
    }
}

/// What we know about the crate that holds a file.
#[derive(Clone, Debug)]
pub struct Crate {
    pub module_root: PathBuf,
    pub package: PathBuf,
    /// `tests/programs/sorted_search`, relative to the module root.
    pub package_label: String,
    pub rule: Rule,
    /// The crate's root file.
    pub root_file: PathBuf,
}

/// The Bazel package that holds a file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Package {
    pub module_root: PathBuf,
    pub dir: PathBuf,
    /// `tests/programs/sorted_search`, relative to the module's root.
    pub label: String,
}

impl Package {
    pub fn of(file: &Path) -> Option<Package> {
        let file = canonical(file);
        let module_root = module_root(&file)?;
        let dir = package_dir(&file, &module_root)?;
        let label = dir.strip_prefix(&module_root).ok()?.to_string_lossy().replace('\\', "/");
        Some(Package { module_root, dir, label })
    }
}

/// The file of a rule's root module, by the rule's own defaults.
fn root_of(package: &Path, rule: &Rule) -> PathBuf {
    if let Some(r) = &rule.root {
        return package.join(r.trim_start_matches(':'));
    }
    let stem = if rule.kind == "rattle_library" { "src/lib" } else { "src/main" };
    let found = ["rt", "rs"].iter().map(|e| package.join(format!("{stem}.{e}"))).find(|p| p.is_file());
    found.unwrap_or_else(|| package.join(format!("{stem}.rt")))
}

impl Crate {
    /// The crate that a file belongs to, from the text of its BUILD file. If the package has
    /// several, it is one whose modules lead to the file, or else the first.
    pub fn locate(file: &Path) -> Option<Crate> {
        let file = canonical(file);
        let package = Package::of(&file)?;
        let build = std::fs::read_to_string(build_file(&package.dir)?).ok()?;
        let rules = parse_build(&build);
        let crates: Vec<&Rule> = rules.iter().filter(|r| matches!(r.kind.as_str(), "rattle_binary" | "rattle_library")).collect();
        let holds = |r: &&&Rule| {
            let mut read = |p: &Path| std::fs::read_to_string(p).ok().map(|t| outline::parse(&t));
            modules::walk(&root_of(&package.dir, r), &Conditions::default(), &mut read).holds(&file)
        };
        let rule = match crates.as_slice() {
            [] => rules.first()?,
            [one] => one,
            several => several.iter().find(holds).unwrap_or(&several[0]),
        };
        let root_file = root_of(&package.dir, rule);
        Some(Crate { rule: rule.clone(), root_file, module_root: package.module_root, package: package.dir, package_label: package.label })
    }

    pub fn label(&self) -> String {
        format!("//{}:{}", self.package_label, self.rule.name)
    }

    /// All `.rt` and `.rs` files under the package's `src/`.
    pub fn source_files(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![self.package.join("src")];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rt" || x == "rs") {
                    out.push(p);
                }
            }
        }
        out.sort();
        out
    }

    /// Whether the crate is the Rattle repository's own module (`//library/std` resolves there).
    pub fn rattle_root(&self) -> Option<PathBuf> {
        if self.module_root.join("compiler").is_dir() && self.module_root.join("library/std").is_dir() {
            return Some(self.module_root.clone());
        }
        // local_path_override(module_name = "rattle", path = "..")
        let module = std::fs::read_to_string(self.module_root.join("MODULE.bazel")).ok()?;
        let path = local_path_override(&module, "rattle")?;
        let p = self.module_root.join(path); // An absolute path replaces the root.
        Some(canonical(&p))
    }

    /// Whether every dependency is part of Rattle's standard library.
    pub fn depends_only_on_std(&self) -> bool {
        self.rule.deps.iter().all(|d| {
            let d = d.trim_start_matches("@rattle");
            STD_CRATES.iter().any(|c| d == format!("//library/{c}") || d == format!("//library/{c}:{c}"))
        })
    }
}

pub const STD_CRATES: [&str; 7] = ["core", "os", "access", "heap", "global", "alloc", "std"];

/// How the proof check runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProofMode {
    /// `bazel run //pkg:name.dev`: a cached trial, fast, no verdict.
    Dev,
    /// `bazel build //pkg:name`: the real verdict.
    Build,
}

#[derive(Clone, Debug)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

impl Command {
    pub fn display(&self) -> String {
        std::iter::once(self.program.as_str()).chain(self.args.iter().map(|s| s.as_str())).collect::<Vec<_>>().join(" ")
    }
}

pub fn proof_command(krate: &Crate, mode: &ProofMode, bazel: &str, extra: &[String]) -> Command {
    let mut args = Vec::new();
    if effective_mode(krate, mode) == ProofMode::Dev {
        args.push("run".into());
        args.push("--color=no".into());
        args.extend(extra.iter().cloned());
        args.push(format!("{}.dev", krate.label()));
    } else {
        args.push("build".into());
        args.push("--color=no".into());
        args.extend(extra.iter().cloned());
        args.push(krate.label());
    }
    Command { program: bazel.to_string(), args, cwd: krate.module_root.clone() }
}

/// How a crate is checked when this mode is asked for. A rule with `proved = False` has no `.dev`,
/// and a build of one with `proves_on_build = False` proves nothing.
pub fn effective_mode(krate: &Crate, mode: &ProofMode) -> ProofMode {
    if krate.rule.unproved {
        ProofMode::Build
    } else if krate.rule.no_proofs_on_build {
        ProofMode::Dev
    } else {
        mode.clone()
    }
}

/// Rechecks only the functions whose names (as the compiler has them) start with `name`, taking the
/// contracts of those that they call as they are. It is always a trial.
pub fn function_command(krate: &Crate, name: &str, bazel: &str, extra: &[String]) -> Command {
    let mut cmd = proof_command(krate, &ProofMode::Dev, bazel, extra);
    cmd.args.extend(["--".into(), "--only".into(), name.to_string(), "--no-callees".into()]);
    cmd
}

/// Rattle's formatter, `rattle_format FILE..`, which formats files in place: where Bazel leaves it
/// in a checkout, and the command that builds it there.
pub fn formatter(rattle_root: &Path, bazel: &str, extra: &[String]) -> (PathBuf, Command) {
    let mut args = vec!["build".to_string(), "--color=no".into()];
    args.extend(extra.iter().cloned());
    args.push("//tools/format/cli:rattle_format".into());
    (rattle_root.join("bazel-bin/tools/format/cli/rattle_format"), Command { program: bazel.to_string(), args, cwd: rattle_root.to_path_buf() })
}

/// Where Rattle's compiler and prover run.
pub const PROOF_PLATFORM: &str = "x86-64 Linux";

/// Why proofs can't run on this kind of computer, in one message, or `None` where they can.
/// `os` and `arch` are as `std::env::consts` has them.
pub fn no_proofs_here(os: &str, arch: &str) -> Option<String> {
    if os == "linux" && arch == "x86_64" {
        return None;
    }
    let name = match os {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        other => other,
    };
    let arch = match arch {
        "x86_64" => "x86-64",
        "aarch64" => "ARM64",
        other => other,
    };
    let ways = if os == "windows" { "WSL, Remote SSH or a dev container" } else { "Remote SSH or an x86-64 dev container" };
    let this = if os == "linux" { format!("{arch} {name}") } else { name.to_string() };
    Some(format!(
        "Bazel proof checks run only on {PROOF_PLATFORM}, and this is {this}. To prove this Bazel crate, open it through {ways}."
    ))
}

/// The paths for a fast `rattle build --unproved` of an edited copy, if the setup allows one.
#[derive(Clone, Debug)]
pub struct FastCheck {
    pub compiler: PathBuf,
    /// `name=path/to/name.rti` for each crate of the standard library.
    pub library: Vec<String>,
}

impl FastCheck {
    pub fn find(krate: &Crate, compiler: Option<&Path>) -> Option<FastCheck> {
        // The name goes on the compiler's command line, and comes from a file that anyone may have
        // written.
        let is_plain = |name: &str| name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
        if !krate.depends_only_on_std() || !is_plain(&krate.rule.name) {
            return None;
        }
        let compiler = match compiler {
            Some(c) => c.to_path_buf(),
            None => {
                let root = krate.rattle_root()?;
                let c = root.join("build/rattle");
                if !c.is_file() {
                    return None;
                }
                c
            }
        };
        let bins = [
            krate.module_root.join("bazel-bin/library"),
            krate.module_root.join("bazel-bin/external/rattle+/library"),
            krate.module_root.join("bazel-bin/external/rattle~/library"),
        ];
        let lib = bins.iter().find(|b| b.join("std/std.rti").is_file())?;
        let library = STD_CRATES.iter().map(|c| format!("{c}={}", lib.join(c).join(format!("{c}.rti")).display())).collect();
        Some(FastCheck { compiler, library })
    }

    /// The command for a copy of the crate's sources whose root is `root`.
    pub fn command(&self, krate: &Crate, root: &Path, output: &Path) -> Command {
        let mut args = vec![
            "build".to_string(),
            "--unproved".into(),
            "--crate-name".into(),
            krate.rule.name.clone(),
            "--output".into(),
            output.display().to_string(),
            "--library-crates".into(),
            STD_CRATES.join(","),
        ];
        args.extend(self.library.iter().cloned());
        args.push(format!("{}={},core,std", krate.rule.name, root.display()));
        Command { program: self.compiler.display().to_string(), args, cwd: krate.module_root.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_local_path_override() {
        let m = r#"module(name = "hits")
bazel_dep(name = "rattle")
# local_path_override(module_name = "rattle", path = "/commented/out")
local_path_override(module_name = "other", path = "../other")
local_path_override(
    path = '../../rattle',  # before the name, single quotes
    module_name = "rattle",
)
"#;
        assert_eq!(local_path_override(m, "rattle").as_deref(), Some("../../rattle"));
        assert_eq!(local_path_override(m, "other").as_deref(), Some("../other"));
        assert_eq!(local_path_override(m, "missing"), None);
        // The word `path` inside `local_path_override` is no argument (the 0.1.2 bug).
        let m = r#"local_path_override(module_name = "rattle", path = "/opt/rattle/rattle")"#;
        assert_eq!(local_path_override(m, "rattle").as_deref(), Some("/opt/rattle/rattle"));
    }

    fn external_module(path_for: impl Fn(&Path) -> String) -> (PathBuf, PathBuf, Crate) {
        let base = std::env::temp_dir().join(format!("rattlekit-ext-{}-{}", std::process::id(), rand_suffix()));
        let rattle = base.join("checkout/rattle");
        std::fs::create_dir_all(rattle.join("compiler")).unwrap();
        std::fs::create_dir_all(rattle.join("library/std")).unwrap();
        let module = base.join("work/app");
        std::fs::create_dir_all(module.join("src")).unwrap();
        std::fs::write(
            module.join("MODULE.bazel"),
            format!("module(name = \"app\")\nbazel_dep(name = \"rattle\")\nlocal_path_override(module_name = \"rattle\", path = \"{}\")\n", path_for(&rattle).replace('\\', "/")),
        )
        .unwrap();
        std::fs::write(module.join("BUILD.bazel"), "rattle_binary(name = \"app\", deps = [\"@rattle//library/std\"])\n").unwrap();
        std::fs::write(module.join("src/main.rt"), "fn main() {}\n").unwrap();
        let krate = Crate::locate(&module.join("src/main.rt")).unwrap();
        (base, rattle, krate)
    }

    fn rand_suffix() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64
    }

    #[test]
    fn rattle_root_of_an_external_module() {
        // An absolute path.
        let (base, rattle, krate) = external_module(|r| r.display().to_string());
        assert_eq!(krate.rattle_root(), Some(canonical(&rattle)));
        assert!(krate.depends_only_on_std());
        std::fs::remove_dir_all(base).unwrap();
        // A path relative to the module's folder, as Rattle's tests/outside has.
        let (base, rattle, krate) = external_module(|_| "../../checkout/rattle".into());
        assert_eq!(krate.rattle_root(), Some(canonical(&rattle)));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn proof_commands() {
        let (base, _, mut krate) = external_module(|r| r.display().to_string());
        let show = |k: &Crate, m| proof_command(k, &m, "bazel", &["--config=ci".into()]).display();
        assert_eq!(show(&krate, ProofMode::Dev), "bazel run --color=no --config=ci //:app.dev");
        assert_eq!(show(&krate, ProofMode::Build), "bazel build --color=no --config=ci //:app");
        assert_eq!(function_command(&krate, "impl-A-f", "bazel", &[]).display(), "bazel run --color=no //:app.dev -- --only impl-A-f --no-callees");
        krate.rule.no_proofs_on_build = true;
        assert_eq!(show(&krate, ProofMode::Build), "bazel run --color=no --config=ci //:app.dev");
        krate.rule.unproved = true;
        assert_eq!(show(&krate, ProofMode::Dev), "bazel build --color=no --config=ci //:app");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn says_where_proofs_run() {
        assert_eq!(no_proofs_here("linux", "x86_64"), None);
        let mac = no_proofs_here("macos", "aarch64").unwrap();
        assert!(mac.contains("only on x86-64 Linux, and this is macOS.") && mac.contains("Remote SSH") && !mac.contains("WSL"), "{mac}");
        assert!(no_proofs_here("windows", "x86_64").unwrap().contains("WSL"));
        assert!(no_proofs_here("linux", "aarch64").unwrap().contains("this is ARM64 Linux"));
    }

    #[test]
    fn reads_rules() {
        let text = r#"load("//bazel:rules.bzl", "rattle_binary", "rattle_library")

# rattle_binary(name = "commented")
rattle_binary(
    name = "sorted_search",
    deps = ["//library/std"],
)

rattle_library(
    name = "shapes",
    proved = False,
    unproved = ["io-error", "net"],
    axioms = ["Prim.Axiom.lem"],
)
"#;
        let rules = parse_build(text);
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].name, "sorted_search");
        assert_eq!(rules[0].deps, vec!["//library/std"]);
        assert!(!rules[0].unproved);
        assert!(rules[1].unproved);
        assert_eq!(rules[1].unproved_modules, vec!["io-error", "net"]);
        assert_eq!(rules[1].axioms, vec!["Prim.Axiom.lem"]);
        let (_, span) = &rules[1].attr_spans[0];
        assert_eq!(&text[span.start..span.end], "proved = False");
    }
}
