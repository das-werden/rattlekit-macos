//! Outlines of files, cached by modification time, and lookups of items by name.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rattlekit_core::outline::{self, Item, ItemKind, Outline};

pub struct Parsed {
    pub text: String,
    pub outline: Outline,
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
    /// Library source files, found once per Rattle root.
    library: HashMap<PathBuf, Vec<PathBuf>>,
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl Index {
    /// Parses a file from disk, unless an editor's text is given.
    pub fn load(&mut self, path: &Path, open_text: Option<&str>) -> Option<&Parsed> {
        if let Some(text) = open_text {
            let stale = self.files.get(path).map_or(true, |(_, p)| p.text != text);
            if stale {
                self.files.insert(path.to_path_buf(), (None, Parsed { text: text.to_string(), outline: outline::parse(text) }));
            }
        } else {
            let m = mtime(path);
            let stale = self.files.get(path).map_or(true, |(t, _)| t.is_none() || *t != m);
            if stale {
                let text = std::fs::read_to_string(path).ok()?;
                let outline = outline::parse(&text);
                self.files.insert(path.to_path_buf(), (m, Parsed { text, outline }));
            }
        }
        self.files.get(path).map(|(_, p)| p)
    }

    pub fn forget_editor_text(&mut self, path: &Path) {
        if self.files.get(path).is_some_and(|(t, _)| t.is_none()) {
            self.files.remove(path);
        }
    }

    pub fn library_files(&mut self, rattle_root: &Path) -> Vec<PathBuf> {
        if let Some(files) = self.library.get(rattle_root) {
            return files.clone();
        }
        let mut out = Vec::new();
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
        self.library.insert(rattle_root.to_path_buf(), out.clone());
        out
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
