//! Private folders for copies of a crate's sources and for what a tool writes, gone when they are
//! dropped.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

pub struct Scratch(PathBuf);

impl Scratch {
    /// Makes a folder that only this user can read. Its name has nothing from the workspace in it.
    /// `tool` is the program that makes it.
    pub fn new(tool: &str) -> std::io::Result<Scratch> {
        let mut last = None;
        for _ in 0..8 {
            let random = RandomState::new().build_hasher().finish();
            let dir = std::env::temp_dir().join(format!("{tool}-{}-{random:016x}", std::process::id()));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            // Not `recursive`: that would take a folder, or a link, that is there already.
            match builder.create(&dir) {
                Ok(()) => return Ok(Scratch(dir)),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_private_and_go_away() {
        let s = Scratch::new("rattlekit-test").unwrap();
        let p = s.path().to_path_buf();
        std::fs::write(p.join("a"), "x").unwrap();
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&p).unwrap().permissions()) & 0o777, 0o700);
        drop(s);
        assert!(!p.exists());
    }
}
