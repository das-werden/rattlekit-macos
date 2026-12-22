//! The compiler's names for functions, as in ``error: `impl-Sum-for-Pair-T-sum` has goals`` and
//! `NAME.dev -- --only PREFIX`: the module's path, then the impl's header, then the function, with
//! every run of other characters written as `-`.

use std::path::Path;

use crate::outline::{Item, ItemKind, Outline};

/// A function with its names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named<'a> {
    /// `impl-Sum-for-Pair-T-sum`, `deep-er-two`.
    pub compiler: String,
    /// For people: `Pair::sum`, `deep::er::two`.
    pub shown: String,
    pub item: &'a Item,
    /// A `#[test]`, or in a `#[cfg(test)]` module: `NAME.dev` doesn't prove it, and a build does.
    pub is_test: bool,
}

/// The module of a file, from its path under the folder of the crate's root: `deep/er.rt` is
/// `deep::er`. The root is no module.
pub fn module_of(root_file: &Path, file: &Path) -> Vec<String> {
    if root_file == file {
        return Vec::new();
    }
    let Some(rel) = root_file.parent().and_then(|dir| file.strip_prefix(dir).ok()) else { return Vec::new() };
    let mut parts: Vec<String> = rel.with_extension("").components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    if parts.len() > 1 && parts.last().is_some_and(|p| p == "mod") {
        parts.pop();
    }
    parts
}

fn dashed(text: &str) -> String {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-")
}

/// The type that an impl is for: `Vec` in `impl Vec<T, A>` or `impl Clone for Vec<T>`, `[` in
/// `impl [T]`, for a slice.
pub fn impl_target(header: &str) -> Option<String> {
    let head = header.strip_prefix("impl ")?;
    let target = head.rsplit(" for ").next()?.trim();
    let target = target.trim_start_matches('&').trim_start_matches("mut ").trim_start();
    if target.starts_with('[') {
        return Some("[".into());
    }
    let path: String = target.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | ':')).collect();
    path.rsplit("::").next().filter(|s| !s.is_empty()).map(|s| s.to_string())
}

/// Whether an item is compiled only for tests.
pub fn is_for_tests(item: &Item) -> bool {
    item.attrs.iter().any(|a| a.name == "test" || (a.name == "cfg" && a.text.contains("(test)")))
}

/// Every function of a file that has a name in the compiler's sense, in order.
pub fn functions<'a>(outline: &'a Outline, module: &[String]) -> Vec<Named<'a>> {
    fn go<'a>(items: &'a [Item], module: &mut Vec<String>, holder: Option<&Item>, in_tests: bool, out: &mut Vec<Named<'a>>) {
        for item in items {
            let is_test = in_tests || is_for_tests(item);
            match item.kind {
                ItemKind::Fn => {
                    let mut compiler: Vec<String> = module.clone();
                    let mut shown: Vec<String> = module.clone();
                    if let Some(h) = holder {
                        compiler.push(dashed(&h.name));
                        shown.push(match h.kind {
                            ItemKind::Impl => impl_target(&h.name).map(|t| if t == "[" { "[T]".into() } else { t }).unwrap_or_else(|| h.name.clone()),
                            _ => h.name.clone(),
                        });
                    }
                    compiler.push(item.name.clone());
                    shown.push(item.name.clone());
                    out.push(Named { compiler: compiler.join("-"), shown: shown.join("::"), item, is_test });
                }
                ItemKind::Mod => {
                    module.push(item.name.clone());
                    go(&item.children, module, None, is_test, out);
                    module.pop();
                }
                ItemKind::Impl | ItemKind::Trait => go(&item.children, module, Some(item), is_test, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    go(&outline.items, &mut module.to_vec(), None, false, &mut out);
    out
}

/// The function that holds a byte offset: a goal of a nested function or a closure belongs to the
/// one around it.
pub fn function_at<'a, 'b>(functions: &'b [Named<'a>], offset: usize) -> Option<&'b Named<'a>> {
    functions.iter().filter(|f| f.item.span.contains(offset)).min_by_key(|f| f.item.span.end - f.item.span.start)
}

/// Whether a rule's `unproved = ["raw", "io-error"]` leaves out this module or one that holds it.
pub fn is_unproved_module(unproved: &[String], module: &[String]) -> bool {
    (1..=module.len()).any(|n| {
        let name = module[..n].join("-");
        unproved.iter().any(|u| u.replace("::", "-") == name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::parse;

    /// The names that `rattle theorem` printed for a crate with these headers (Rattle 3237c1496).
    #[test]
    fn names_match_the_compiler() {
        let src = "impl Account { pub fn add(self) {} }\nimpl<T> Pair<T> { pub fn more(&self) {} }\nimpl Sum for Account { fn sum(&self) {} }\nimpl<T> Sum for Pair<T> { fn sum(&self) {} }\nmod inline { pub fn go() {} }\npub fn outer() { fn inner() {} }";
        let o = parse(src);
        let f = functions(&o, &[]);
        let compiler: Vec<&str> = f.iter().map(|n| n.compiler.as_str()).collect();
        assert_eq!(compiler, ["impl-Account-add", "impl-Pair-T-more", "impl-Sum-for-Account-sum", "impl-Sum-for-Pair-T-sum", "inline-go", "outer"]);
        let shown: Vec<&str> = f.iter().map(|n| n.shown.as_str()).collect();
        assert_eq!(shown, ["Account::add", "Pair::more", "Account::sum", "Pair::sum", "inline::go", "outer"]);
        assert_eq!(function_at(&f, src.find("inner").unwrap()).unwrap().compiler, "outer");
        let far = parse("impl crate::Account { pub fn far(self) {} }");
        let module = module_of(Path::new("/c/src/main.rt"), Path::new("/c/src/deep/er.rt"));
        assert_eq!(functions(&far, &module)[0].compiler, "deep-er-impl-crate-Account-far");
    }

    #[test]
    fn knows_tests() {
        let o = parse("fn a() {}\n#[test]\nfn b() {}\n#[cfg(test)]\nmod tests { fn c() {} mod deep { fn d() {} } }\n#[cfg(feature = \"test\")]\nfn e() {}");
        let tests: Vec<String> = functions(&o, &[]).into_iter().filter(|f| f.is_test).map(|f| f.item.name.clone()).collect();
        assert_eq!(tests, ["b", "c", "d"]);
    }

    #[test]
    fn unproved_modules() {
        let m = |s: &str| s.split("::").map(String::from).collect::<Vec<_>>();
        let list = vec!["raw".to_string(), "io-error".to_string()];
        assert!(is_unproved_module(&list, &m("raw")));
        assert!(is_unproved_module(&list, &m("io::error::os")));
        assert!(!is_unproved_module(&list, &m("io")));
        assert!(!is_unproved_module(&list, &[]));
    }

    #[test]
    fn targets() {
        assert_eq!(impl_target("impl Vec<T, A>").as_deref(), Some("Vec"));
        assert_eq!(impl_target("impl ExactSizeIterator for Box<I, A>").as_deref(), Some("Box"));
        assert_eq!(impl_target("impl crate::Account").as_deref(), Some("Account"));
        assert_eq!(impl_target("impl [T]").as_deref(), Some("["));
    }
}
