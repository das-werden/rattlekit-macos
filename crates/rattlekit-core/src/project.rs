//! Where a `.rt` file sits: its Bazel module, its package and the crate's rule, and how to check it.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::outline::Span;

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

fn string_list(text: &str) -> Vec<String> {
    text.split('"').skip(1).step_by(2).map(|s| s.to_string()).collect()
}

/// Reads the `rattle_*` rules of a BUILD file. It is not Starlark, but rules are plain calls.
pub fn parse_build(text: &str) -> Vec<Rule> {
    let bytes = text.as_bytes();
    let mut rules = Vec::new();
    let mut search = 0;
    while let Some(found) = text[search..].find("rattle_") {
        let start = search + found;
        search = start + 7;
        if start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_' || bytes[start - 1] == b'"' || bytes[start - 1] == b'.') {
            continue;
        }
        let ident_end = start + text[start..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(text.len() - start);
        let after = text[ident_end..].trim_start();
        if !after.starts_with('(') {
            continue;
        }
        // Skip a line that is a comment.
        let line_start = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        if text[line_start..start].trim_start().starts_with('#') {
            continue;
        }
        let open = ident_end + (text[ident_end..].len() - after.len());
        let mut depth = 0;
        let mut end = text.len();
        let mut in_str = false;
        for (i, c) in text[open..].char_indices() {
            match c {
                '"' => in_str = !in_str,
                '(' | '[' | '{' if !in_str => depth += 1,
                ')' | ']' | '}' if !in_str => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let body = &text[open + 1..end.saturating_sub(1).max(open + 1)];
        let mut rule = Rule { kind: text[start..ident_end].to_string(), span: Span::new(start, end), ..Default::default() };
        // Top-level `key = value` pairs.
        let mut depth = 0;
        let mut in_str = false;
        let mut part_start = 0;
        let mut parts = Vec::new();
        for (i, c) in body.char_indices() {
            match c {
                '"' => in_str = !in_str,
                '(' | '[' | '{' if !in_str => depth += 1,
                ')' | ']' | '}' if !in_str => depth -= 1,
                ',' if !in_str && depth == 0 => {
                    parts.push((part_start, i));
                    part_start = i + 1;
                }
                _ => {}
            }
        }
        parts.push((part_start, body.len()));
        for (s, e) in parts {
            let part = &body[s..e];
            let Some((key, value)) = part.split_once('=') else { continue };
            let key = key.trim();
            let value = value.trim();
            let abs = Span::new(open + 1 + s + (part.len() - part.trim_start().len()), open + 1 + e - (part.len() - part.trim_end().len()));
            match key {
                "name" => rule.name = value.trim_matches('"').to_string(),
                "proved" => {
                    rule.unproved = value.starts_with("False");
                    rule.attr_spans.push((key.to_string(), abs));
                }
                "proves_on_build" => {
                    rule.no_proofs_on_build = value.starts_with("False");
                    rule.attr_spans.push((key.to_string(), abs));
                }
                "unproved" => {
                    rule.unproved_modules = string_list(value);
                    rule.attr_spans.push((key.to_string(), abs));
                }
                "axioms" => {
                    rule.axioms = string_list(value);
                    rule.attr_spans.push((key.to_string(), abs));
                }
                "deps" => rule.deps = string_list(value),
                "root" => rule.root = Some(value.trim_matches('"').to_string()),
                _ => {}
            }
        }
        if !rule.name.is_empty() {
            rules.push(rule);
        }
    }
    rules
}

/// The `path` that a MODULE.bazel's `local_path_override(module_name = NAME, path = ..)` gives,
/// as written: relative paths are relative to the module's folder. Keyword arguments may come in
/// any order, with comments and either quote; other overrides are skipped.
pub fn local_path_override(module: &str, name: &str) -> Option<String> {
    let mut rest = module;
    while let Some(at) = find_call(rest, "local_path_override") {
        let args_start = at + "local_path_override".len();
        let open = args_start + rest[args_start..].find('(')?;
        let (args, end) = call_args(&rest[open + 1..])?;
        if args.iter().any(|(k, v)| k == "module_name" && v == name) {
            if let Some((_, v)) = args.iter().find(|(k, _)| k == "path") {
                return Some(v.clone());
            }
        }
        rest = &rest[open + 1 + end..];
    }
    None
}

/// The offset of a call of `name` that is a whole word and not in a comment.
fn find_call(text: &str, name: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = text[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].trim_start().chars().next();
        let line_start = text[..at].rfind('\n').map(|n| n + 1).unwrap_or(0);
        let commented = text[line_start..at].contains('#');
        if before.is_none_or(|c| !(c.is_alphanumeric() || c == '_')) && after == Some('(') && !commented {
            return Some(at);
        }
    }
    None
}

/// The `key = "value"` arguments of a call whose text starts after its `(`, and the offset just past
/// its `)`. Values that are not plain strings are kept as written.
fn call_args(text: &str) -> Option<(Vec<(String, String)>, usize)> {
    let mut args = Vec::new();
    let mut key = String::new();
    let mut value: Option<String> = None;
    let mut chars = text.char_indices().peekable();
    let mut depth = 0i32;
    let mut raw = String::new();
    let flush = |key: &mut String, value: &mut Option<String>, raw: &mut String, args: &mut Vec<(String, String)>| {
        let k = key.trim().to_string();
        if !k.is_empty() {
            let v = value.take().unwrap_or_else(|| raw.trim().to_string());
            args.push((k, v));
        }
        key.clear();
        raw.clear();
        *value = None;
    };
    let mut in_value = false;
    while let Some((i, c)) = chars.next() {
        match c {
            '#' => {
                while let Some(&(_, d)) = chars.peek() {
                    if d == '\n' {
                        break;
                    }
                    chars.next();
                }
            }
            '"' | '\'' => {
                let mut s = String::new();
                while let Some((_, d)) = chars.next() {
                    if d == '\\' {
                        if let Some((_, e)) = chars.next() {
                            s.push(e);
                        }
                    } else if d == c {
                        break;
                    } else {
                        s.push(d);
                    }
                }
                if in_value && depth == 0 && value.is_none() && raw.trim().is_empty() {
                    value = Some(s);
                } else {
                    raw.push(c);
                    raw.push_str(&s);
                    raw.push(c);
                }
            }
            '(' | '[' | '{' => {
                depth += 1;
                raw.push(c);
            }
            ')' | ']' | '}' if depth > 0 => {
                depth -= 1;
                raw.push(c);
            }
            ')' => {
                flush(&mut key, &mut value, &mut raw, &mut args);
                return Some((args, i + 1));
            }
            ',' if depth == 0 => {
                flush(&mut key, &mut value, &mut raw, &mut args);
                in_value = false;
            }
            '=' if depth == 0 && !in_value => {
                key = raw.trim().to_string();
                raw.clear();
                in_value = true;
            }
            _ => raw.push(c),
        }
    }
    None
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

impl Crate {
    pub fn locate(file: &Path) -> Option<Crate> {
        let file = canonical(file);
        let module_root = module_root(&file)?;
        let package = package_dir(&file, &module_root)?;
        let build = std::fs::read_to_string(build_file(&package)?).ok()?;
        let rules = parse_build(&build);
        // The crate rule, not its tests or helpers.
        let rule = rules
            .iter()
            .find(|r| matches!(r.kind.as_str(), "rattle_binary" | "rattle_library"))
            .or_else(|| rules.first())?
            .clone();
        let root_file = match &rule.root {
            Some(r) => package.join(r),
            None => ["src/main.rt", "src/lib.rt", "src/main.rs", "src/lib.rs"]
                .iter()
                .map(|p| package.join(p))
                .find(|p| p.is_file())
                .unwrap_or_else(|| package.join("src/main.rt")),
        };
        let package_label = package.strip_prefix(&module_root).ok()?.to_string_lossy().replace('\\', "/");
        Some(Crate { module_root, package, package_label, rule, root_file })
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
        "Rattle proves code only on {PROOF_PLATFORM}, and this is {this}. To prove this crate, open it through {ways}. \
         Everything that needs no compiler works here: highlighting, hover, completions, go to definition and lint."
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
        if !krate.depends_only_on_std() {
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
