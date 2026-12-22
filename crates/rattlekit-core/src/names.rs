//! The compiler's names for functions, as in ``error: `impl-Sum-for-Pair-T-sum` has goals`` and
//! `NAME.dev -- --only PREFIX`: the module's path, then the impl's header, then the function, with
//! every run of other characters written as `-`.

use crate::modules::{Conditions, Presence};
use crate::outline::{Item, ItemKind, Outline};

/// A function with its names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named<'a> {
    /// `impl-Sum-for-Pair-T-sum`, `deep-er-two`.
    pub compiler: String,
    /// For people: `Pair::sum`, `deep::er::two`.
    pub shown: String,
    pub item: &'a Item,
    /// Whether the crate has it, by its own attributes and those of all that it is in.
    pub presence: Presence,
    /// The parts of the compiler's name: the module and the impl's header, then the function.
    holder: String,
    in_impl: bool,
}

impl Named<'_> {
    /// The name of the `n`th function with this one's name. The compiler numbers impls whose
    /// headers read the same, as `impl Size for Few` and `impl Size for &Few`: the second is
    /// `impl-Size-for-Few-2`.
    pub fn twin(&self, n: usize) -> Option<String> {
        self.in_impl.then(|| format!("{}-{n}-{}", self.holder, self.item.name))
    }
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

/// Every function of a file that has a name in the compiler's sense, in order.
pub fn functions<'a>(outline: &'a Outline, module: &[String]) -> Vec<Named<'a>> {
    functions_under(outline, module, &Conditions::default(), false, Presence::Here)
}

/// The same, with what the crate's conditions make of each. `presence` is the file's own.
pub fn functions_under<'a>(outline: &'a Outline, module: &[String], conditions: &Conditions, is_rs: bool, presence: Presence) -> Vec<Named<'a>> {
    struct Walk<'c> {
        module: Vec<String>,
        conditions: &'c Conditions,
        is_rs: bool,
    }
    fn go<'a>(items: &'a [Item], w: &mut Walk, holder: Option<&Item>, around: Presence, out: &mut Vec<Named<'a>>) {
        for item in items {
            let presence = around.and(w.conditions.presence(&item.attrs, w.is_rs));
            match item.kind {
                ItemKind::Fn => {
                    let mut compiler: Vec<String> = w.module.clone();
                    let mut shown: Vec<String> = w.module.clone();
                    if let Some(h) = holder {
                        compiler.push(dashed(&h.name));
                        shown.push(match h.kind {
                            ItemKind::Impl => impl_target(&h.name).map(|t| if t == "[" { "[T]".into() } else { t }).unwrap_or_else(|| h.name.clone()),
                            _ => h.name.clone(),
                        });
                    }
                    let held = compiler.join("-");
                    compiler.push(item.name.clone());
                    shown.push(item.name.clone());
                    out.push(Named { compiler: compiler.join("-"), shown: shown.join("::"), item, presence, holder: held, in_impl: holder.is_some_and(|h| h.kind == ItemKind::Impl) });
                }
                ItemKind::Mod => {
                    w.module.push(item.name.clone());
                    go(&item.children, w, None, presence, out);
                    w.module.pop();
                }
                ItemKind::Impl | ItemKind::Trait => go(&item.children, w, Some(item), presence, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    go(&outline.items, &mut Walk { module: module.to_vec(), conditions, is_rs }, None, presence, &mut out);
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
        assert_eq!(functions(&far, &["deep".into(), "er".into()])[0].compiler, "deep-er-impl-crate-Account-far");
    }

    #[test]
    fn conditions_reach_what_is_inside() {
        let o = parse("fn a() {}\n#[test]\nfn b() {}\n#[cfg(test)]\nmod tests { fn c() {} mod deep { fn d() {} } }\n#[cfg(windows)]\nimpl X { fn e() {} }\nimpl X { #[cfg($x)] fn f() {} }");
        let all: Vec<(String, Presence)> = functions_under(&o, &[], &Conditions::default(), true, Presence::Here).into_iter().map(|f| (f.item.name.clone(), f.presence)).collect();
        use Presence::*;
        assert_eq!(all, [("a", Here), ("b", ForTests), ("c", ForTests), ("d", ForTests), ("e", LeftOut), ("f", Unknown)].map(|(n, p)| (n.to_string(), p)));
        assert!(functions_under(&o, &[], &Conditions::default(), true, Unknown).iter().all(|f| f.presence != Here));
        let named = functions(&o, &["m".into()]);
        assert_eq!((named[0].twin(2), named[4].twin(2)), (None, Some("m-impl-X-2-e".into())));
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
