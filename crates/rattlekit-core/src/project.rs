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
        let file = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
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
        let at = module.find("local_path_override")?;
        let call = &module[at..];
        let call = &call[..call.find(')').unwrap_or(call.len())];
        if !call.contains("\"rattle\"") {
            return None;
        }
        let path_at = call.find("path")?;
        let path = call[path_at..].split('"').nth(1)?;
        let p = self.module_root.join(path);
        Some(std::fs::canonicalize(&p).unwrap_or(p))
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
    let dev_available = !krate.rule.unproved;
    match (mode, dev_available) {
        (ProofMode::Dev, true) => {
            args.push("run".into());
            args.push("--color=no".into());
            args.extend(extra.iter().cloned());
            args.push(format!("{}.dev", krate.label()));
        }
        _ => {
            args.push("build".into());
            args.push("--color=no".into());
            args.extend(extra.iter().cloned());
            args.push(krate.label());
        }
    }
    Command { program: bazel.to_string(), args, cwd: krate.module_root.clone() }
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
