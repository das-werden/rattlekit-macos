//! Which functions of a crate's text a passing check covers.
//!
//! A function is covered only if two things agree: the text, read with the crate's own options, has
//! it in a file that the crate reads and under no condition that leaves it out; and the compiler
//! itself, asked with the same options, has one function by that name. Where they don't agree, or
//! where this can't tell, there is a reason instead, and nobody may call the function proved.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use crate::bazel::DevScript;
use crate::modules::{Presence, Reached};
use crate::names::{functions_under, is_unproved_module, Named};
use crate::outline::Outline;

/// A file of the crate, as it was read.
pub struct Source {
    pub file: Reached,
    pub text: String,
    pub outline: Outline,
}

impl Source {
    pub fn functions(&self, script: Option<&DevScript>) -> Vec<Named<'_>> {
        let conditions = script.map(|s| s.conditions.clone()).unwrap_or_default();
        functions_under(&self.outline, &self.file.module, &conditions, self.file.is_rs, self.file.presence)
    }
}

/// What a passing check says of a function, by the name that [`Named`] gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// It is proved if all of these are: the compiler's functions with this name. There are several
    /// where impls have headers that read the same.
    By(Vec<String>),
    /// It isn't, for this reason.
    Not(String),
}

/// `names` is what the compiler said that the crate has ([`crate::bazel::mir_names`]).
pub fn of_crate(sources: &[Source], script: &DevScript, names: &HashSet<String>, is_trial: bool) -> BTreeMap<String, Coverage> {
    let krate = &script.crate_name;
    let mut candidates: BTreeMap<String, Vec<Option<String>>> = BTreeMap::new();
    let mut twins: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for source in sources {
        for f in source.functions(Some(script)).iter().filter(|f| f.item.body.is_some()) {
            let is_asm = f.item.qualifiers.iter().any(|q| q == "asm");
            let why = match f.presence {
                Presence::ForTests => Some("a test, and rattle-ls doesn't tell which tests are proved".to_string()),
                Presence::LeftOut => Some(format!("its `cfg` leaves it out of `{krate}`")),
                Presence::Unknown => Some("it has a `cfg` that rattle-ls can't read".into()),
                Presence::Here if is_unproved_module(&script.unproved, &source.file.module) || in_unproved_part(f, script) => Some(UNPROVED.into()),
                Presence::Here if is_asm && is_trial => Some("an `asm fn`, whose machine code only a build checks".into()),
                Presence::Here => None,
            };
            candidates.entry(f.compiler.clone()).or_default().push(why);
            let numbered = (2..).map_while(|n| f.twin(n).filter(|t| names.contains(t))).collect();
            twins.insert(f.compiler.clone(), numbered);
        }
    }
    let written: HashSet<&String> = candidates.keys().collect();
    let mut out = BTreeMap::new();
    for (name, all) in &candidates {
        let numbered = &twins[name];
        let coverage = if let Some(why) = all.iter().flatten().next() {
            Coverage::Not(why.clone())
        } else if !names.contains(name) {
            Coverage::Not(format!("the compiler names no such function in `{krate}`"))
        } else if numbered.len() + 1 != all.len() || numbered.iter().any(|t| written.contains(t)) {
            Coverage::Not("other code has a function by the same name, and rattle-ls can't tell which is which".into())
        } else {
            Coverage::By(std::iter::once(name.clone()).chain(numbered.iter().cloned()).collect())
        };
        out.insert(name.clone(), coverage);
    }
    out
}

/// Why a function of a module that the rule leaves out isn't covered.
pub const UNPROVED: &str = "the rule lists this module in `unproved`";

/// Whether it is in a module written in place that the rule leaves out.
fn in_unproved_part(f: &Named, script: &DevScript) -> bool {
    script.unproved.iter().any(|m| f.compiler.strip_prefix(&m.replace("::", "-")).is_some_and(|rest| rest.starts_with('-')))
}

/// Of those covered, the ones that a check of `only` these names proves, if it passes.
pub fn is_in_run(by: &[String], only: &[String]) -> bool {
    only.is_empty() || by.iter().all(|name| only.iter().any(|p| name.starts_with(p.as_str())))
}

/// The names to give to `--only` for one more check, of all that a failed one had nothing against.
/// The compiler takes a prefix, so a name that starts a failing function's name can't be asked for.
pub fn left_to_confirm(coverage: &BTreeMap<String, Coverage>, failing: &[String]) -> Vec<String> {
    let mut out: Vec<String> = coverage
        .values()
        .filter_map(|c| match c {
            Coverage::By(names) => Some(names),
            Coverage::Not(_) => None,
        })
        .filter(|names| !names.iter().any(|n| failing.iter().any(|f| f.starts_with(n.as_str()))))
        .flatten()
        .cloned()
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The files of a crate with their texts, given its tree and how to read one.
pub fn sources(tree: &crate::modules::Tree, read: &mut dyn FnMut(&PathBuf) -> Option<(String, Outline)>) -> Vec<Source> {
    tree.files.iter().filter_map(|file| read(&file.path).map(|(text, outline)| Source { file: file.clone(), text, outline })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::Conditions;
    use crate::outline::parse;

    fn script(unproved: &[&str]) -> DevScript {
        let modules: String = unproved.iter().map(|m| format!("'--unproved-module' '{m}' ")).collect();
        let dir = std::env::temp_dir().join(format!("rattlekit-script-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::write(&dir, format!("./rattle theorem --threads x '--crate-name' 'app' {modules}'src/main.rt'\n")).unwrap();
        let s = DevScript::read(&dir).unwrap();
        std::fs::remove_file(&dir).unwrap();
        s
    }

    fn source(module: &str, text: &str, is_rs: bool) -> Source {
        let module: Vec<String> = module.split("::").filter(|m| !m.is_empty()).map(String::from).collect();
        let path = PathBuf::from(module.join("/")).with_extension(if is_rs { "rs" } else { "rt" });
        Source { file: Reached { real: path.clone(), path, module, is_rs, presence: Presence::Here }, text: text.into(), outline: parse(text) }
    }

    fn covered(sources: &[Source], script: &DevScript, names: &[&str]) -> Vec<String> {
        let names = names.iter().map(|n| n.to_string()).collect();
        of_crate(sources, script, &names, true).into_iter().filter(|(_, c)| matches!(c, Coverage::By(_))).map(|(n, _)| n).collect()
    }

    #[test]
    fn text_and_compiler_have_to_agree() {
        let text = "fn a() {}\n#[cfg(windows)]\nfn b() {}\n#[test]\nfn c() {}\nfn unseen() {}\nasm fn d() {}\nmod raw { fn e() {} }\nmod rawer { fn f() {} }\nextern \"C\" { fn g(); }";
        let all = ["a", "b", "c", "d", "raw-e", "rawer-f", "g", "macro_made"];
        assert_eq!(covered(&[source("", text, true)], &script(&["raw"]), &all), ["a", "rawer-f"]);
        // The compiler's word alone isn't enough, and nor is the text's.
        assert!(covered(&[source("old", "#[cfg(windows)] fn b() {}", true)], &script(&[]), &["old-b"]).is_empty());
        assert!(covered(&[source("", "fn a() {}", false)], &script(&[]), &[]).is_empty());
        assert_eq!(script(&["io-error"]).conditions, Conditions::default());
    }

    #[test]
    fn functions_that_share_a_name() {
        let two = "impl Size for Few { fn size() {} }\nimpl Size for &Few { fn size() {} }";
        let s = script(&[]);
        let (one, both) = (["impl-Size-for-Few-size"], ["impl-Size-for-Few-size", "impl-Size-for-Few-2-size"]);
        let of = |text: &str, names: &[&str]| of_crate(&[source("", text, true)], &s, &names.iter().map(|n| n.to_string()).collect(), true)["impl-Size-for-Few-size"].clone();
        assert_eq!(of(two, &both), Coverage::By(both.map(String::from).to_vec()));
        // One of them is somewhere that this doesn't see, or isn't there.
        assert!(matches!(of(two, &one), Coverage::Not(_)));
        assert!(matches!(of("impl Size for Few { fn size() {} }", &both), Coverage::Not(_)));
        assert!(matches!(of("#[cfg(windows)] impl Size for Few { fn size() {} }\n#[cfg(unix)] impl Size for Few { fn size() {} }", &one), Coverage::Not(_)));
        // `-2` can also be a type's own argument.
        assert!(matches!(of(&format!("{two}\nimpl Size for Few<2> {{ fn size() {{}} }}"), &both), Coverage::Not(_)));
    }

    #[test]
    fn what_is_left_to_confirm() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let coverage: BTreeMap<String, Coverage> = [
            ("deposit", Coverage::By(names(&["deposit"]))),
            ("deposit_twice", Coverage::By(names(&["deposit_twice"]))),
            ("fee", Coverage::By(names(&["fee"]))),
            ("outer", Coverage::By(names(&["outer"]))),
            ("raw-x", Coverage::Not("..".into())),
        ]
        .map(|(n, c)| (n.to_string(), c))
        .into();
        assert_eq!(left_to_confirm(&coverage, &names(&["deposit_twice", "outer-block-1-inner"])), ["fee"]);
        assert!(is_in_run(&names(&["a-1", "a-2"]), &names(&["a"])) && !is_in_run(&names(&["a-1", "b"]), &names(&["a"])) && is_in_run(&names(&["b"]), &[]));
    }
}
