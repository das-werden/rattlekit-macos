//! Whether the files that a proof rests on are still what they were.
//!
//! Every file counts, down to its comments: `line!()` can make even a blank line matter, and a rule
//! with an exception for each harmless edit has room for one that isn't.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::project::canonical;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stat {
    len: u64,
    modified: Option<SystemTime>,
    /// When the file or its name last changed, and which file it is. A tool can set the time of
    /// modification back, but not these.
    changed: (i64, i64, u64),
}

fn stat(path: &Path) -> Option<Stat> {
    let m = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        (m.ctime(), m.ctime_nsec(), m.ino())
    };
    #[cfg(not(unix))]
    let changed = (0, 0, 0);
    Some(Stat { len: m.len(), modified: m.modified().ok(), changed })
}

fn content(path: &Path) -> Option<u64> {
    let mut h = DefaultHasher::new();
    std::fs::read(path).ok()?.hash(&mut h);
    Some(h.finish())
}

/// The folders of a crate, which its rule's globs take whole.
const CRATE_FOLDERS: [&str; 4] = ["src", "specs", "proofs", "lemmas"];

/// The names in a folder that Bazel's globs could take: in a crate's own folders all but the files
/// that editors make for themselves, and elsewhere those folders and the BUILD files.
fn listing(dir: &Path) -> BTreeSet<String> {
    let is_inside = dir.components().any(|c| CRATE_FOLDERS.iter().any(|f| c.as_os_str() == *f));
    let counts = |n: &String| if is_inside { !n.starts_with('.') && !n.ends_with('~') } else { CRATE_FOLDERS.contains(&n.as_str()) || n == "BUILD" || n == "BUILD.bazel" };
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|e| e.file_name().to_string_lossy().into_owned()).filter(counts).collect()
}

/// The state of some files, and of the folders that they are in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// By the path with links resolved, which is how editors name them too.
    files: HashMap<PathBuf, Option<Stat>>,
    folders: HashMap<PathBuf, BTreeSet<String>>,
}

/// The same, with what some of the files said, so that saving one unchanged changes nothing.
#[derive(Clone, Debug)]
pub struct Record {
    at: Snapshot,
    contents: HashMap<PathBuf, Option<u64>>,
}

/// What was found on disk just now. Crates share most of what they rest on, so one look at each file
/// serves them all. Use a new one for each question.
#[derive(Default)]
pub struct Disk {
    stats: HashMap<PathBuf, Option<Stat>>,
    listings: HashMap<PathBuf, BTreeSet<String>>,
}

impl Snapshot {
    pub fn take(files: &[PathBuf]) -> Snapshot {
        let real: BTreeSet<PathBuf> = files.iter().map(|f| canonical(f)).collect();
        // A file can come to stand where the crate looks for one, so also the folders as written.
        let folders: BTreeSet<PathBuf> = files.iter().chain(&real).filter_map(|f| f.parent()).map(|p| p.to_path_buf()).collect();
        Snapshot { files: real.into_iter().map(|f| (f.clone(), stat(&f))).collect(), folders: folders.into_iter().map(|d| (d.clone(), listing(&d))).collect() }
    }

    /// Whether each of these files was there.
    pub fn has_all(&self, files: &[PathBuf]) -> bool {
        files.iter().all(|f| self.files.get(&canonical(f)).is_some_and(|s| s.is_some()))
    }

    /// Keeps what the files that `near` takes say. Call it while the snapshot still holds.
    pub fn record(self, near: impl Fn(&Path) -> bool) -> Record {
        let contents = self.files.keys().filter(|f| near(f)).map(|f| (f.clone(), content(f))).collect();
        Record { at: self, contents }
    }
}

impl Record {
    pub fn has(&self, file: &Path) -> bool {
        self.at.files.contains_key(file)
    }

    /// Whether each file still says what it did, on disk and in the editor. `open` has the text of
    /// the files that are open there.
    pub fn holds(&self, open: &HashMap<PathBuf, String>) -> bool {
        self.holds_on(open, &mut Disk::default())
    }

    pub fn holds_on(&self, open: &HashMap<PathBuf, String>, disk: &mut Disk) -> bool {
        // An editor's unsaved text first: it is what changes most, and it is cheap to see.
        for (path, text) in open.iter().filter(|(p, _)| self.has(p)) {
            let Ok(saved) = std::fs::read_to_string(path) else { return false };
            if saved.strip_prefix('\u{feff}').unwrap_or(&saved) != text.strip_prefix('\u{feff}').unwrap_or(text) {
                return false;
            }
        }
        for (path, was) in &self.at.files {
            if !disk.stats.contains_key(path) {
                disk.stats.insert(path.clone(), stat(path));
            }
            let says_the_same = || self.contents.get(path).is_some_and(|c| c.is_some() && content(path) == *c);
            if disk.stats[path] != *was && !says_the_same() {
                return false;
            }
        }
        for (dir, was) in &self.at.folders {
            if !disk.listings.contains_key(dir) {
                disk.listings.insert(dir.clone(), listing(dir));
            }
            if disk.listings[dir] != *was {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_every_change() {
        let dir = std::env::temp_dir().join(format!("rattlekit-snap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let dir = canonical(&dir);
        let (a, b) = (dir.join("src/a.rt"), dir.join("BUILD.bazel"));
        std::fs::write(&a, "fn a() {}").unwrap();
        std::fs::write(&b, "x").unwrap();
        let take = || Snapshot::take(&[a.clone(), b.clone()]).record(|p| p == a);
        let nothing = HashMap::new();
        let r = take();
        assert!(r.holds(&nothing) && r.has(&a));
        // Unsaved text; the same text; a file that is none of its own.
        let open = |p: &PathBuf, t: &str| HashMap::from([(p.clone(), t.to_string())]);
        assert!(!r.holds(&open(&a, "fn a() { }")) && r.holds(&open(&a, "fn a() {}")) && r.holds(&open(&dir.join("other"), "z")));
        // Saved again unchanged, then with a comment.
        std::fs::write(&a, "fn a() {}").unwrap();
        assert!(r.holds(&nothing));
        std::fs::write(&a, "fn a() {} //").unwrap();
        assert!(!r.holds(&nothing));
        // An edit that keeps the length and puts the time back.
        let r = take();
        let time = std::fs::metadata(&b).unwrap().modified().unwrap();
        std::fs::write(&b, "y").unwrap();
        std::fs::File::options().write(true).open(&b).unwrap().set_modified(time).unwrap();
        assert_eq!(r.holds(&nothing), !cfg!(unix));
        // A new file beside them, but not an editor's own.
        let r = take();
        std::fs::write(dir.join("src/.a.rt.swp"), "").unwrap();
        std::fs::write(dir.join("out.log"), "").unwrap();
        assert!(r.holds(&nothing));
        std::fs::write(dir.join("src/a.rs"), "").unwrap();
        assert!(!r.holds(&nothing));
        let r = take();
        std::fs::create_dir(dir.join("proofs")).unwrap();
        assert!(!r.holds(&nothing));
        let r = take();
        std::fs::remove_file(&a).unwrap();
        assert!(!r.holds(&nothing));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
