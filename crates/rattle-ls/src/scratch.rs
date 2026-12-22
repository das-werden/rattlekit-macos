//! The server's temporary folders. They go when they are dropped: also when the task that uses one is
//! aborted, and when the server ends. Only a server that is killed leaves one behind.

use rattlekit_core::scratch::Scratch;

const TOOL: &str = "rattle-ls";

pub fn new() -> std::io::Result<Scratch> {
    Scratch::new(TOOL)
}

/// Removes the folders of servers that were killed before they could.
#[cfg(unix)]
pub fn sweep() {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: neither call takes memory. Signal 0 only asks whether the process is there.
    let me = unsafe { libc::getuid() };
    let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH);
    for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(pid) = name.strip_prefix("rattle-ls-").and_then(|r| r.split('-').next()).and_then(|p| p.parse::<i32>().ok()) else { continue };
        let is_ours = std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir() && m.uid() == me);
        if pid > 0 && is_ours && !alive(pid) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(not(unix))]
pub fn sweep() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn sweeps_only_the_dead() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let dead = std::env::temp_dir().join(format!("rattle-ls-{}-test", child.id()));
        child.wait().unwrap();
        let mine = new().unwrap();
        std::fs::create_dir_all(dead.join("src")).unwrap();
        sweep();
        assert!(!dead.exists() && mine.path().exists());
    }
}
