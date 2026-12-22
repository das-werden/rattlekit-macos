//! Outlines of files, cached by modification time, and lookups of items by name.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rattlekit_core::outline::{self, Item, ItemKind, Outline};
use rattlekit_core::stdlib::{self, Modules};

pub struct Parsed {
    pub text: String,
    pub outline: Outline,
}

impl Parsed {
    fn new(text: String) -> Parsed {
        // The parser takes any text, and a test feeds it half-typed ones. If it has a fault all the
        // same, that costs this file its outline until the next edit, and not the whole server.
        let outline = std::panic::catch_unwind(|| outline::parse(&text)).unwrap_or_default();
        Parsed { outline, text }
    }
}

/// An item found by name, with where it is.
pub struct Found<'a> {
    pub path: PathBuf,
    pub item: &'a Item,
    /// The impl, trait or module that holds it, if any.
    pub parent: Option<String>,
}

#[derive(Default)]
pub struct Index {
    files: HashMap<PathBuf, (Option<SystemTime>, Parsed)>,
    /// Library source files, found once per Rattle root; under no root, those of the snapshot.
    library: HashMap<Option<PathBuf>, Vec<PathBuf>>,
    modules: HashMap<Option<PathBuf>, Modules>,
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl Index {
    /// Parses a file from disk, unless an editor's text is given.
    pub fn load(&mut self, path: &Path, open_text: Option<&str>) -> Option<&Parsed> {
        if stdlib::is_snapshot(path) {
            return self.files.get(path).map(|(_, p)| p);
        }
        if let Some(text) = open_text {
            let stale = self.files.get(path).map_or(true, |(_, p)| p.text != text);
            if stale {
                self.files.insert(path.to_path_buf(), (None, Parsed::new(text.to_string())));
            }
        } else {
            let m = mtime(path);
            let stale = self.files.get(path).map_or(true, |(t, _)| t.is_none() || *t != m);
            if stale {
                let text = std::fs::read_to_string(path).ok()?;
                self.files.insert(path.to_path_buf(), (m, Parsed::new(text)));
            }
        }
        self.files.get(path).map(|(_, p)| p)
    }

    /// A file that is already loaded.
    pub fn peek(&self, path: &Path) -> Option<&Parsed> {
        self.files.get(path).map(|(_, p)| p)
    }

    pub fn forget_editor_text(&mut self, path: &Path) {
        if self.files.get(path).is_some_and(|(t, _)| t.is_none()) {
            self.files.remove(path);
        }
    }

    /// The files of Rattle's standard library: those of a checkout or, with none, the snapshot's.
    pub fn library_files(&mut self, rattle_root: Option<&Path>) -> Vec<PathBuf> {
        let key = rattle_root.map(|r| r.to_path_buf());
        if let Some(files) = self.library.get(&key) {
            return files.clone();
        }
        let mut out = Vec::new();
        let Some(rattle_root) = rattle_root else {
            for (path, text) in stdlib::snapshot_files() {
                self.files.insert(path.clone(), (None, Parsed::new(text.to_string())));
                out.push(path);
            }
            self.library.insert(None, out.clone());
            return out;
        };
        for c in rattlekit_core::project::STD_CRATES {
            let mut stack = vec![rattle_root.join("library").join(c).join("src")];
            while let Some(dir) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for e in entries.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        // Ported third-party code repeats the library's names.
                        if !p.ends_with("third_party") {
                            stack.push(p);
                        }
                    } else if p.extension().is_some_and(|x| x == "rt") {
                        out.push(p);
                    }
                }
            }
        }
        out.sort();
        self.library.insert(key, out.clone());
        out
    }

    /// What each module of the library exports.
    pub fn library_modules(&mut self, rattle_root: Option<&Path>) -> &Modules {
        let key = rattle_root.map(|r| r.to_path_buf());
        if !self.modules.contains_key(&key) {
            let files = self.library_files(rattle_root);
            for f in &files {
                self.load(f, None);
            }
            let modules = Modules::build(files.iter().filter_map(|f| Some((f.as_path(), &self.files.get(f)?.1.outline))));
            self.modules.insert(key.clone(), modules);
        }
        &self.modules[&key]
    }

    /// Files that are already loaded.
    pub fn loaded<'a>(&'a self, files: &'a [PathBuf]) -> impl Iterator<Item = (&'a PathBuf, &'a Parsed)> {
        files.iter().filter_map(|f| Some((f, &self.files.get(f)?.1)))
    }

    /// Items named `name` in these files, in order.
    pub fn find<'a>(&'a mut self, files: &[(PathBuf, Option<String>)], name: &str, kinds: &[ItemKind]) -> Vec<Found<'a>> {
        for (path, text) in files {
            self.load(path, text.as_deref());
        }
        let mut out = Vec::new();
        for (path, _) in files {
            let Some((_, parsed)) = self.files.get(path) else { continue };
            fn walk<'b>(items: &'b [Item], parent: Option<&str>, name: &str, kinds: &[ItemKind], path: &Path, out: &mut Vec<Found<'b>>) {
                for item in items {
                    if item.name == name && (kinds.is_empty() || kinds.contains(&item.kind)) {
                        out.push(Found { path: path.to_path_buf(), item, parent: parent.map(|s| s.to_string()) });
                    }
                    let label = match item.kind {
                        ItemKind::Impl => Some(item.name.as_str()),
                        ItemKind::Trait => Some(item.name.as_str()),
                        ItemKind::Mod => Some(item.name.as_str()),
                        ItemKind::ExternBlock => Some(item.name.as_str()),
                        _ => parent,
                    };
                    walk(&item.children, label, name, kinds, path, out);
                }
            }
            walk(&parsed.outline.items, None, name, kinds, path, &mut out);
        }
        out
    }
}
