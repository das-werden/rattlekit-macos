//! The files that a crate's `mod` items lead to, and which items its `cfg`s keep, as Rattle's
//! compiler has them (`rattle/compiler/driver/src/modules/paths.rt` and
//! `rattle/compiler/syntax/expand/src/conditions.rt`).
//!
//! A folder holds files that no crate reads, and files of two crates. So a file counts as a
//! crate's only if a chain of `mod`s from the crate's root leads to it. What a macro writes is not
//! seen here, and a condition that can't be read is [`Presence::Unknown`]: nothing is claimed of either.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::lexer::{lex, Kind, Token};
use crate::outline::{Attr, Item, ItemKind, Outline};
use crate::project::canonical;

/// What a build chooses for a crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conditions {
    pub features: Vec<String>,
    pub debug_assertions: bool,
}

impl Default for Conditions {
    fn default() -> Self {
        Conditions { features: Vec::new(), debug_assertions: true }
    }
}

/// Whether the crate, built without its tests, has an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Here,
    /// It is a test, or only for tests.
    ForTests,
    /// A `cfg` leaves it out.
    LeftOut,
    /// It has a condition that this can't read.
    Unknown,
}

impl Presence {
    /// That of an item inside another.
    pub fn and(self, inner: Presence) -> Presence {
        match (self, inner) {
            (Presence::Here, p) => p,
            (Presence::Unknown, Presence::LeftOut | Presence::ForTests) => inner,
            (p, _) => p,
        }
    }
}

struct Words<'a> {
    text: &'a str,
    toks: Vec<Token>,
}

impl<'a> Words<'a> {
    fn new(text: &'a str) -> Self {
        Words { text, toks: lex(text).into_iter().filter(|t| !t.is_trivia()).collect() }
    }

    fn at(&self, i: usize) -> &'a str {
        self.toks.get(i).map(|t| t.text(self.text)).unwrap_or("")
    }

    /// The index past the bracket that closes the one at `open`.
    fn past(&self, open: usize) -> Option<usize> {
        let mut depth = 0;
        for i in open..self.toks.len() {
            match self.toks[i].kind {
                Kind::OpenParen | Kind::OpenBracket | Kind::OpenBrace => depth += 1,
                Kind::CloseParen | Kind::CloseBracket | Kind::CloseBrace => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// The stretches between commas, from `start` to before `end`.
    fn parts(&self, start: usize, end: usize) -> Vec<(usize, usize)> {
        let (mut out, mut from, mut i) = (Vec::new(), start, start);
        while i < end {
            if self.at(i) == "," {
                out.push((from, i));
                from = i + 1;
            } else if matches!(self.at(i), "(" | "[" | "{") {
                i = self.past(i).unwrap_or(end);
                continue;
            }
            i += 1;
        }
        if from < end {
            out.push((from, end));
        }
        out
    }
}

impl Conditions {
    /// Whether the condition in these words holds; `None` if it can't be read.
    fn holds(&self, w: &Words, start: usize, end: usize, with_tests: bool) -> Option<bool> {
        let name = w.at(start);
        if w.at(start + 1) == "(" {
            let past = w.past(start + 1).filter(|&p| p == end)?;
            let mut parts = Vec::new();
            for (s, e) in w.parts(start + 2, past - 1) {
                parts.push(self.holds(w, s, e, with_tests)?);
            }
            return match (name, parts.as_slice()) {
                ("all", p) => Some(p.iter().all(|&h| h)),
                ("any", p) => Some(p.iter().any(|&h| h)),
                ("not", [one]) => Some(!one),
                _ => None,
            };
        }
        if w.toks.get(start)?.kind != Kind::Ident {
            return None;
        }
        if w.at(start + 1) == "=" && end == start + 3 {
            let value = w.at(start + 2).strip_prefix('"')?.strip_suffix('"')?;
            if value.contains('\\') {
                return None;
            }
            return Some(match name {
                "feature" => self.features.iter().any(|f| f == value),
                "panic" => value == "abort",
                "target_abi" | "target_env" => value.is_empty(),
                "target_arch" => value == "x86_64",
                "target_endian" => value == "little",
                "target_family" => value == "unix",
                "target_has_atomic" => matches!(value, "8" | "16" | "32" | "64" | "ptr"),
                "target_os" => value == "linux",
                "target_pointer_width" => value == "64",
                "target_vendor" => value == "unknown",
                _ => false,
            });
        }
        (end == start + 1).then(|| match name {
            "test" => with_tests,
            "debug_assertions" => self.debug_assertions,
            "true" | "unix" => true,
            _ => false,
        })
    }

    fn condition(&self, w: &Words, start: usize, end: usize, is_rs: bool) -> Presence {
        // A `.rt` file has no condition but `test`; with another, the crate doesn't compile.
        if !is_rs && !(end == start + 1 && w.at(start) == "test") {
            return Presence::Unknown;
        }
        match (self.holds(w, start, end, false), self.holds(w, start, end, true)) {
            (Some(true), _) => Presence::Here,
            (Some(false), Some(true)) => Presence::ForTests,
            (Some(false), _) => Presence::LeftOut,
            (None, _) => Presence::Unknown,
        }
    }

    fn attribute(&self, w: &Words, start: usize, end: usize, is_rs: bool, is_nested: bool) -> Presence {
        let arguments = || (w.at(start + 1) == "(" && w.past(start + 1) == Some(end)).then_some((start + 2, end - 1));
        match w.at(start) {
            "cfg" => arguments().map_or(Presence::Unknown, |(s, e)| match w.parts(s, e).as_slice() {
                [(s, e)] => self.condition(w, *s, *e, is_rs),
                _ => Presence::Unknown,
            }),
            "cfg_attr" if !is_rs => Presence::Unknown,
            "cfg_attr" => {
                let Some((s, e)) = arguments() else { return Presence::Unknown };
                let parts = w.parts(s, e);
                let Some((first, rest)) = parts.split_first() else { return Presence::Unknown };
                match self.holds(w, first.0, first.1, false) {
                    Some(false) => Presence::Here,
                    Some(true) => rest.iter().fold(Presence::Here, |p, &(s, e)| p.and(self.attribute(w, s, e, is_rs, true))),
                    None => Presence::Unknown,
                }
            }
            "test" if w.at(start + 1) != "::" => Presence::ForTests,
            // A `#[path]` that depends on a condition.
            "path" if is_nested => Presence::Unknown,
            "" => Presence::Unknown,
            _ => Presence::Here,
        }
    }

    /// What an item's own attributes say of it.
    pub fn presence(&self, attrs: &[Attr], is_rs: bool) -> Presence {
        attrs.iter().fold(Presence::Here, |p, a| {
            let w = Words::new(&a.text);
            let open = if w.at(1) == "!" { 2 } else { 1 };
            let inside = match w.past(open) {
                Some(end) if w.at(0) == "#" && w.at(open) == "[" => self.attribute(&w, open + 1, end - 1, is_rs, false),
                _ => Presence::Unknown,
            };
            p.and(inside)
        })
    }
}

/// A file of a crate, and the module that it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reached {
    /// The path that the compiler reads.
    pub path: PathBuf,
    /// The same file, with links resolved.
    pub real: PathBuf,
    /// `deep::er`; nothing for the root.
    pub module: Vec<String>,
    pub is_rs: bool,
    pub presence: Presence,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    pub files: Vec<Reached>,
}

impl Tree {
    /// Whether a `mod` names this file, whatever its `cfg` says. The path has its links resolved.
    pub fn holds(&self, real: &Path) -> bool {
        self.files.iter().any(|f| f.real == real)
    }
}

/// A module whose submodules are looked for: its folder, and where a `#[path]` in it starts.
struct Around {
    module: Vec<String>,
    folder: PathBuf,
    start: PathBuf,
    is_rs: bool,
    presence: Presence,
}

/// Follows a crate's `mod`s from its root. `read` gives a file's outline, or `None` if it can't be read.
pub fn walk(root: &Path, conditions: &Conditions, read: &mut dyn FnMut(&Path) -> Option<Outline>) -> Tree {
    let is_rs = |p: &Path| p.extension().is_some_and(|e| e == "rs");
    let mut tree = Tree::default();
    let mut seen = HashSet::new();
    let folder = root.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut pending = vec![(root.to_path_buf(), Vec::new(), folder, Presence::Here)];
    while let Some((path, module, folder, presence)) = pending.pop() {
        // A `#[path]` can lead round in a circle.
        if tree.files.len() > 20_000 || !seen.insert((path.clone(), module.clone())) {
            continue;
        }
        let Some(outline) = read(&path) else { continue };
        let is_rs = is_rs(&path);
        let inner: Vec<Attr> = outline.inner_attrs.iter().filter(|a| matches!(a.name.as_str(), "cfg" | "cfg_attr" | "")).cloned().collect();
        let presence = presence.and(conditions.presence(&inner, is_rs));
        let start = path.parent().unwrap_or(Path::new("")).to_path_buf();
        tree.files.push(Reached { real: canonical(&path), path, module: module.clone(), is_rs, presence });
        children(&outline.items, &Around { module, folder, start, is_rs, presence }, conditions, &mut pending);
    }
    tree.files.sort_by(|a, b| a.module.cmp(&b.module));
    tree
}

type Pending = Vec<(PathBuf, Vec<String>, PathBuf, Presence)>;

fn children(items: &[Item], around: &Around, conditions: &Conditions, pending: &mut Pending) {
    for item in items.iter().filter(|i| i.kind == ItemKind::Mod) {
        let presence = around.presence.and(conditions.presence(&item.attrs, around.is_rs));
        let mut module = around.module.clone();
        module.push(item.name.trim_start_matches("r#").to_string());
        let usual = around.folder.join(item.name.trim_start_matches("r#"));
        // Only a `.rs` file can have a `#[path]`.
        let named = item.attrs.iter().find(|a| a.name == "path").filter(|_| around.is_rs).and_then(|a| a.text.split('"').nth(1)).map(|p| around.start.join(p));
        if item.body.is_some() {
            let folder = named.unwrap_or(usual);
            children(&item.children, &Around { module, start: folder.clone(), folder, is_rs: around.is_rs, presence }, conditions, pending);
        } else if let Some(file) = named {
            let folder = file.parent().unwrap_or(Path::new("")).to_path_buf();
            pending.push((file, module, folder, presence));
        } else {
            let found = [usual.with_extension("rt"), usual.with_extension("rs"), usual.join("mod.rs")].into_iter().find(|p| p.is_file());
            if let Some(file) = found {
                pending.push((file, module, usual, presence));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::parse;

    fn presence(attrs: &str, is_rs: bool) -> Presence {
        let c = Conditions { features: vec!["x".into()], debug_assertions: true };
        let o = parse(&format!("{attrs}\nfn f() {{}}"));
        c.presence(&o.items[0].attrs, is_rs)
    }

    /// The compiler's table (Rattle 3237c1496).
    #[test]
    fn reads_conditions() {
        use Presence::*;
        for (attrs, want) in [
            ("", Here),
            ("#[inline] #[derive(Drop)] #[allow(dead_code)]", Here),
            ("#[cfg(windows)]", LeftOut),
            ("#[cfg(unix)]", Here),
            ("#[cfg(feature = \"x\")]", Here),
            ("#[cfg(feature = \"y\")]", LeftOut),
            ("#[cfg(all(unix, not(feature = \"y\"), any(windows, target_os = \"linux\")))]", Here),
            ("#[cfg(any())]", LeftOut),
            ("#[cfg(test)]", ForTests),
            ("#[cfg(not(test))]", Here),
            ("#[cfg(all(test, windows))]", LeftOut),
            ("#[test]", ForTests),
            ("#[cfg(target_pointer_width = \"32\")]", LeftOut),
            ("#[cfg(debug_assertions)]", Here),
            ("#[cfg(some_flag)]", LeftOut),
            ("# [ cfg ( windows ) ]", LeftOut),
            ("#[cfg(/* why */ windows)]", LeftOut),
            ("#[cfg_attr(windows, path = \"w.rs\")]", Here),
            ("#[cfg_attr(unix, inline)]", Here),
            ("#[cfg_attr(unix, cfg(windows))]", LeftOut),
            ("#[cfg_attr(unix, path = \"w.rs\")]", Unknown),
            ("#[cfg(feature = r\"x\")]", Unknown),
            ("#[cfg($which)]", Unknown),
            ("#[cfg(unix, windows)]", Unknown),
            ("#[cfg]", Unknown),
            ("#[cfg(some_macro!())]", Unknown),
        ] {
            assert_eq!(presence(attrs, true), want, "{attrs}");
        }
        // In a `.rt` file only `test` is allowed.
        assert_eq!(presence("#[cfg(test)]", false), ForTests);
        assert_eq!(presence("#[cfg(unix)]", false), Unknown);
        assert_eq!(presence("#[total]", false), Here);
    }

    #[test]
    fn follows_mods() {
        let dir = std::env::temp_dir().join(format!("rattlekit-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let put = |p: &str, t: &str| {
            std::fs::create_dir_all(dir.join(p).parent().unwrap()).unwrap();
            std::fs::write(dir.join(p), t).unwrap();
        };
        put("src/main.rt", "mod a;\nmod old;\nmod inline { mod below; }\n#[cfg(test)]\nmod tests;\nmod gone;\nfn main() { }\n// mod comment;\n");
        put("src/a.rt", "pub mod b;");
        put("src/a/b.rt", "");
        put("src/inline/below.rt", "");
        put("src/tests.rt", "");
        put("src/orphan.rt", "");
        put("src/comment.rt", "");
        put("src/old.rs", "#[path = \"named/x.rs\"]\nmod y;\n#[cfg(windows)]\nmod win;\nmod plain;\n#[cfg_attr(unix, path = \"odd.rs\")]\nmod odd;");
        put("src/named/x.rs", "mod z;");
        put("src/named/z.rs", "#![cfg(windows)]");
        put("src/old/win.rs", "");
        put("src/old/plain/mod.rs", "");
        put("src/old/odd.rs", "");
        let mut read = |p: &Path| std::fs::read_to_string(p).ok().map(|t| parse(&t));
        let tree = walk(&dir.join("src/main.rt"), &Conditions::default(), &mut read);
        let src = canonical(&dir.join("src"));
        let mut got: Vec<(String, String, Presence)> =
            tree.files.iter().map(|f| (f.real.strip_prefix(&src).unwrap().to_string_lossy().into_owned(), f.module.join("::"), f.presence)).collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        std::fs::remove_dir_all(&dir).unwrap();
        let want = [
            ("a.rt", "a", Presence::Here),
            ("a/b.rt", "a::b", Presence::Here),
            ("inline/below.rt", "inline::below", Presence::Here),
            ("main.rt", "", Presence::Here),
            ("named/x.rs", "old::y", Presence::Here),
            ("named/z.rs", "old::y::z", Presence::LeftOut),
            ("old.rs", "old", Presence::Here),
            ("old/odd.rs", "old::odd", Presence::Unknown),
            ("old/plain/mod.rs", "old::plain", Presence::Here),
            ("old/win.rs", "old::win", Presence::LeftOut),
            ("tests.rt", "tests", Presence::ForTests),
        ];
        assert_eq!(got, want.map(|(a, b, p)| (a.to_string(), b.to_string(), p)));
    }
}
