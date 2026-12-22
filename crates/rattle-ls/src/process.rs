//! Runs a command to its end, or stops all of it.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use rattlekit_core::project;

/// A command's process group, stopped as a whole if the command is given up: `bazel run` ends as a
/// script whose child is the prover. (Bazel's server is in a session of its own, and stays.)
#[cfg_attr(not(unix), allow(dead_code))]
struct Group(Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0 {
            // SAFETY: `kill` takes no memory; the group is the one that `process_group(0)` made.
            unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
        }
    }
}

pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub ok: bool,
}

impl Output {
    pub fn both(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }

    /// The last lines, for a log.
    pub fn tail(&self) -> String {
        let text = self.both();
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(15)..].join("\n")
    }
}

pub async fn run(cmd: &project::Command, niceness: u8, timeout_secs: u64) -> std::io::Result<Output> {
    let mut c = if niceness > 0 {
        let mut c = tokio::process::Command::new("nice");
        c.arg("-n").arg(niceness.to_string()).arg(&cmd.program);
        c
    } else {
        tokio::process::Command::new(&cmd.program)
    };
    c.args(&cmd.args).current_dir(&cmd.cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    c.process_group(0);
    let child = c.spawn()?;
    let mut group = Group(child.id());
    let out = match tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output()).await {
        Ok(r) => {
            group.0 = None;
            r?
        }
        Err(_) => return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("timed out after {timeout_secs} s"))),
    };
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    Ok(Output { stdout: text(&out.stdout), stderr: text(&out.stderr), ok: out.status.success() })
}

/// Whether a command can be started: a path that exists, or a name on `PATH`.
pub fn can_run(program: &str, cwd: &Path) -> bool {
    if program.contains('/') || program.contains('\\') {
        return cwd.join(program).is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&paths).any(|d| d.join(program).is_file() || d.join(format!("{program}.exe")).is_file())
}
