//! Rattle's standard library: a snapshot of its public signatures and contracts, for editors with
//! no Rattle checkout, and what each module exports, through its `pub use`s.
//!
//! The snapshot is itself a Rattle source, so that [`crate::outline`] reads it like any file. It is
//! made by `cargo run -p rattlekit-core --example std_snapshot -- RATTLE_FOLDER`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::lexer::{lex, Kind, Token};
use crate::outline::{Item, ItemKind, Outline};

pub const SNAPSHOT: &str = include_str!("../data/std.rt");

/// The folder that the snapshot's files seem to be in. It is on no disk.
pub const SNAPSHOT_ROOT: &str = "rattle-library-snapshot";

const FILE_MARK: &str = "//@ ";

/// The snapshot's files: a path under [`SNAPSHOT_ROOT`], like `library/alloc/src/vec.rt`, and a text.
pub fn snapshot_files() -> Vec<(PathBuf, &'static str)> {
    let mut out = Vec::new();
    let mut rest = SNAPSHOT;
    while let Some(at) = rest.find(FILE_MARK) {
        let after = &rest[at + FILE_MARK.len()..];
        let line_end = after.find('\n').unwrap_or(after.len());
        let body = &after[line_end..];
        let end = body.find("\n//@ ").map(|i| i + 1).unwrap_or(body.len());
        let path = after[..line_end].split_whitespace().next().unwrap_or("");
        out.push((Path::new(SNAPSHOT_ROOT).join(path), &body[..end]));
        rest = &body[end..];
    }
    out
}

/// The commit that the snapshot was made from.
pub fn snapshot_commit() -> &'static str {
    SNAPSHOT.split_once("commit ").map(|(_, r)| r.split_whitespace().next().unwrap_or("")).unwrap_or("")
}

pub fn is_snapshot(path: &Path) -> bool {
    path.starts_with(SNAPSHOT_ROOT)
}

/// `std::collections::hash_map` for `../library/std/src/collections/hash_map.rt`.
pub fn module_of(path: &Path) -> Option<Vec<String>> {
    let parts: Vec<String> = path.with_extension("").components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let at = parts.windows(3).rposition(|w| w[0] == "library" && w[2] == "src")?;
    let mut module = vec![parts[at + 1].clone()];
    module.extend(parts[at + 3..].iter().cloned());
    if module.last().is_some_and(|m| m == "lib" || m == "mod") {
        module.pop();
    }
    Some(module)
}

/// One name of a `use`: `crate::a::{b as c}` gives the path `[crate, a, b]` as `c`; `a::*` gives
/// `[a]` with no name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub path: Vec<String>,
    pub name: Option<String>,
}

pub fn imports(use_text: &str) -> Vec<Import> {
    let toks: Vec<Token> = lex(use_text).into_iter().filter(|t| !t.is_trivia()).collect();
    let words: Vec<&str> = toks.iter().map(|t| t.text(use_text)).collect();
    let Some(start) = words.iter().position(|w| *w == "use") else { return Vec::new() };
    let mut out = Vec::new();
    tree(&words, &toks, &mut (start + 1), &mut Vec::new(), &mut out);
    out
}

fn tree(words: &[&str], toks: &[Token], i: &mut usize, prefix: &mut Vec<String>, out: &mut Vec<Import>) {
    let depth = prefix.len();
    if words.get(*i) == Some(&"::") {
        prefix.push(String::new()); // An absolute path.
        *i += 1;
    }
    while let Some(word) = words.get(*i) {
        *i += 1;
        match *word {
            "{" => {
                while !matches!(words.get(*i), None | Some(&"}")) {
                    tree(words, toks, i, prefix, out);
                    if words.get(*i) == Some(&",") {
                        *i += 1;
                    }
                }
                *i += 1;
                break;
            }
            "*" => {
                out.push(Import { path: prefix.clone(), name: None });
                break;
            }
            "::" => {}
            _ if toks[*i - 1].kind == Kind::Ident => {
                if *word != "self" || prefix.is_empty() {
                    prefix.push(word.to_string());
                }
                if words.get(*i) == Some(&"::") {
                    continue;
                }
                let mut name = prefix.last().cloned();
                if words.get(*i) == Some(&"as") {
                    name = words.get(*i + 1).map(|w| w.to_string());
                    *i += 2;
                }
                out.push(Import { path: prefix.clone(), name });
                break;
            }
            _ => break,
        }
    }
    prefix.truncate(depth);
}

/// What a module's path leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub name: String,
    pub kind: ItemKind,
    /// The file and the byte offset of the item's name.
    pub file: PathBuf,
    pub offset: usize,
}

#[derive(Clone, Debug, Default)]
struct Module {
    items: Vec<Export>,
    imports: Vec<Import>,
}

/// The library's modules by path, like `std::vec`.
#[derive(Clone, Debug, Default)]
pub struct Modules {
    by_path: HashMap<String, Module>,
}

fn is_public(item: &Item) -> bool {
    item.is_pub && !item.signature.starts_with("pub(")
}

impl Modules {
    pub fn build<'a>(files: impl Iterator<Item = (&'a Path, &'a Outline)>) -> Modules {
        let mut modules = Modules::default();
        for (path, outline) in files {
            if let Some(module) = module_of(path) {
                modules.add(path, &module.join("::"), &outline.items);
            }
        }
        modules
    }

    fn add(&mut self, file: &Path, module: &str, items: &[Item]) {
        let mut here = std::mem::take(self.by_path.entry(module.to_string()).or_default());
        for item in items {
            let exported = item.has_attr("macro_export");
            match item.kind {
                ItemKind::Use if item.name.starts_with("pub use") => here.imports.extend(imports(&item.name)),
                ItemKind::Use | ItemKind::GhostUse | ItemKind::Impl | ItemKind::ExternBlock | ItemKind::ExternCrate => {}
                _ if is_public(item) || exported => {
                    let export = Export { name: item.name.clone(), kind: item.kind, file: file.to_path_buf(), offset: item.name_span.start };
                    if exported {
                        // `#[macro_export]` puts a macro at the crate's root.
                        let root = module.split("::").next().unwrap_or(module).to_string();
                        if root != module {
                            self.by_path.entry(root).or_default().items.push(export);
                            continue;
                        }
                    }
                    here.items.push(export);
                }
                _ => {}
            }
            if item.kind == ItemKind::Mod && !item.children.is_empty() {
                self.add(file, &format!("{module}::{}", item.name), &item.children);
            }
        }
        let slot = self.by_path.entry(module.to_string()).or_default();
        slot.items.append(&mut here.items);
        slot.imports.append(&mut here.imports);
    }

    /// An import's path from a module, as an absolute one.
    fn absolute(&self, module: &str, path: &[String]) -> Vec<String> {
        let here: Vec<String> = module.split("::").map(|s| s.to_string()).collect();
        let mut base = match path.first().map(|s| s.as_str()) {
            Some("") => return path[1..].to_vec(),
            Some("crate") => vec![here[0].clone()],
            Some("self") => here,
            Some("super") => here[..here.len().saturating_sub(1)].to_vec(),
            Some(first) if self.by_path.contains_key(&format!("{module}::{first}")) || !self.by_path.contains_key(first) => {
                let mut b = here;
                b.push(first.to_string());
                b
            }
            _ => return path.to_vec(),
        };
        for p in &path[1..] {
            if p == "super" {
                base.pop();
            } else {
                base.push(p.clone());
            }
        }
        base
    }

    pub fn contains(&self, module: &str) -> bool {
        self.by_path.contains_key(module)
    }

    /// Every public name of a module, once each, sorted.
    pub fn exports(&self, module: &str) -> Vec<Export> {
        let mut out = Vec::new();
        self.collect(module, &mut HashSet::new(), &mut out);
        let mut seen = HashSet::new();
        out.retain(|e: &Export| seen.insert(e.name.clone()));
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    fn collect(&self, module: &str, visited: &mut HashSet<String>, out: &mut Vec<Export>) {
        if !visited.insert(module.to_string()) {
            return;
        }
        let Some(m) = self.by_path.get(module) else { return };
        out.extend(m.items.iter().cloned());
        for import in &m.imports {
            let path = self.absolute(module, &import.path);
            match &import.name {
                None => self.collect(&path.join("::"), visited, out),
                Some(name) if name != "_" => {
                    if let Some(found) = self.lookup(&path, &mut HashSet::new()) {
                        out.push(Export { name: name.clone(), ..found });
                    }
                }
                _ => {}
            }
        }
    }

    fn lookup(&self, path: &[String], visited: &mut HashSet<String>) -> Option<Export> {
        let (name, parent) = path.split_last()?;
        let parent = parent.join("::");
        if !visited.insert(path.join("::")) {
            return None;
        }
        let m = self.by_path.get(&parent)?;
        if let Some(e) = m.items.iter().find(|e| e.name == *name) {
            return Some(e.clone());
        }
        for import in &m.imports {
            let target = self.absolute(&parent, &import.path);
            let found = match &import.name {
                Some(n) if n == name => self.lookup(&target, visited),
                None => {
                    let mut p = target;
                    p.push(name.clone());
                    self.lookup(&p, visited)
                }
                _ => None,
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }
}

/// The public part of a library file, as Rattle source with no bodies. `None` if there is none.
pub fn stub(outline: &Outline) -> Option<String> {
    let mut out = String::new();
    stub_items(&outline.items, None, &mut out);
    if out.is_empty() { None } else { Some(out) }
}

fn stub_items(items: &[Item], holder: Option<&Item>, out: &mut String) {
    let in_trait = holder.is_some_and(|h| h.kind == ItemKind::Trait);
    for item in items {
        if item.attrs.iter().any(|a| a.text.contains("cfg(test)")) {
            continue;
        }
        let public = is_public(item) || in_trait;
        match item.kind {
            ItemKind::Use if item.name.starts_with("pub use") => {
                out.push_str(&crate::outline::normalize_space(&item.name));
                out.push('\n');
            }
            ItemKind::Mod if public => {
                if item.children.is_empty() {
                    out.push_str(&format!("pub mod {};\n", item.name));
                } else {
                    out.push_str(&format!("pub mod {} {{\n", item.name));
                    stub_items(&item.children, Some(item), out);
                    out.push_str("}\n");
                }
            }
            ItemKind::Fn if public => {
                head(item, out);
                out.push_str(&item.contract_text_marks());
                out.push_str(";\n");
            }
            ItemKind::Struct | ItemKind::Union if public => {
                head(item, out);
                out.push_str(&format!("pub {};\n", item.signature));
            }
            ItemKind::Enum if public => {
                head(item, out);
                let variants: Vec<&str> = item.children.iter().map(|v| v.signature.as_str()).collect();
                out.push_str(&format!("pub enum {} {{ {} }}\n", item.name, variants.join(", ")));
            }
            ItemKind::Const | ItemKind::Static | ItemKind::TypeAlias if public => {
                let word = match item.kind {
                    ItemKind::Const => "const",
                    ItemKind::Static => "static",
                    _ => "type",
                };
                head(item, out);
                out.push_str(&format!("{}{word} {};\n", if in_trait { "" } else { "pub " }, item.name));
            }
            ItemKind::Macro if item.has_attr("macro_export") => {
                head(item, out);
                out.push_str(&format!("#[macro_export]\nmacro_rules! {} {{}}\n", item.name));
            }
            ItemKind::Trait if public => {
                head(item, out);
                out.push_str(&format!("pub {} {{\n", item.signature));
                stub_items(&item.children, Some(item), out);
                out.push_str("}\n");
            }
            ItemKind::Impl => {
                let of_trait = item.name.contains(" for ");
                let mut inside = String::new();
                if !of_trait {
                    stub_items(&item.children, Some(item), &mut inside);
                    if inside.is_empty() {
                        continue;
                    }
                }
                out.push_str(&format!("{} {{\n{inside}}}\n", item.signature));
            }
            _ => {}
        }
    }
}

/// The first paragraph of an item's documentation.
fn head(item: &Item, out: &mut String) {
    for line in item.docs.iter().take_while(|l| !l.trim().is_empty()) {
        out.push_str(&format!("/// {}\n", line.trim_end()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::parse;

    #[test]
    fn reads_use_trees() {
        let show = |t: &str| imports(t).iter().map(|i| format!("{}={}", i.path.join("::"), i.name.clone().unwrap_or("*".into()))).collect::<Vec<_>>();
        assert_eq!(show("pub use ::alloc::vec::*;"), ["::alloc::vec=*"]);
        assert_eq!(show("pub use crate::{a, b::{self, c as d}, e::*};"), ["crate::a=a", "crate::b=b", "crate::b::c=d", "crate::e=*"]);
        assert_eq!(show("pub use super::x as _;"), ["super::x=_"]);
    }

    #[test]
    fn follows_reexports() {
        let files = [
            ("library/alloc/src/lib.rt", "pub mod vec;"),
            ("library/alloc/src/vec.rt", "mod inner;\npub use inner::Hidden;\npub struct Vec;\nstruct Private;\npub(crate) fn no() {}"),
            ("library/alloc/src/vec/inner.rt", "pub struct Hidden;"),
            ("library/std/src/lib.rt", "pub mod vec;\npub mod hash { pub use crate::vec::Own as Other; }"),
            ("library/std/src/vec.rt", "pub use ::alloc::vec::*;\npub struct Own;"),
        ];
        let parsed: Vec<(PathBuf, Outline)> = files.iter().map(|(p, t)| (PathBuf::from(p), parse(t))).collect();
        let m = Modules::build(parsed.iter().map(|(p, o)| (p.as_path(), o)));
        let names = |p: &str| m.exports(p).iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("std::vec"), ["Hidden", "Own", "Vec"]);
        assert_eq!(names("std"), ["hash", "vec"]);
        assert_eq!(names("std::hash"), ["Other"]);
        assert_eq!(m.exports("std::hash")[0].file, PathBuf::from("library/std/src/vec.rt"));
    }

    #[test]
    fn stubs_read_back() {
        let src = "/// Adds.\n///\n/// More.\n#[inline]\n#[total]\npub fn add(a: u8) -> u8\n    ensures { result ≡ a }\n{ a }\nfn hidden() {}\nimpl<T> Vec<T> { pub fn len(&self) -> usize { 0 } fn no() {} }\nimpl<T> Clone for Vec<T> { fn clone(&self) -> Self { x } }\npub enum E { A, B(u8) }";
        let text = stub(&parse(src)).unwrap();
        let o = parse(&text);
        assert_eq!(o.items[0].docs, ["Adds."]);
        assert!(o.items[0].has_attr("total") && !o.items[0].has_attr("inline"));
        assert_eq!(o.items[0].clauses.len(), 1);
        assert!(!text.contains("hidden") && !text.contains("fn no"));
        assert_eq!(o.items[1].name, "impl Vec<T>");
        assert_eq!(o.items[1].children[0].name, "len");
        assert_eq!(o.items[2].name, "impl Clone for Vec<T>");
        assert_eq!(o.items[3].children.len(), 2);
    }

    #[test]
    fn the_snapshot_has_the_usual_names() {
        let files: Vec<(PathBuf, Outline)> = snapshot_files().into_iter().map(|(p, t)| (p, parse(t))).collect();
        assert!(files.len() > 50, "{}", files.len());
        assert_eq!(snapshot_commit().len(), 40);
        let m = Modules::build(files.iter().map(|(p, o)| (p.as_path(), o)));
        let has = |module: &str, name: &str| m.exports(module).iter().any(|e| e.name == name);
        assert!(has("std", "vec") && has("std", "collections"));
        assert!(has("std::vec", "Vec") && has("std::io", "Write"));
        assert!(has("std::collections", "BTreeMap"), "{:?}", m.exports("std::collections").iter().map(|e| &e.name).collect::<Vec<_>>());
        assert!(has("std::prelude", "Vec") && has("core::prelude", "Option"));
        let vec = files.iter().find(|(p, _)| p.ends_with("library/alloc/src/vec.rt")).unwrap();
        let push = vec.1.functions().find(|f| f.name == "push").unwrap();
        assert!(push.clauses.iter().any(|c| c.body.contains("self.new ≡ self.old ++ [ value ]")));
    }
}
