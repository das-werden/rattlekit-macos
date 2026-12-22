//! Writes `data/std.rt`, the snapshot of Rattle's library that [`rattlekit_core::stdlib`] embeds.
//!
//! Usage: `cargo run -p rattlekit-core --example std_snapshot -- RATTLE_FOLDER`, where the folder is
//! the one that holds `library/`, in a git checkout.

use std::path::{Path, PathBuf};

use rattlekit_core::project::STD_CRATES;
use rattlekit_core::{outline, stdlib};

fn main() {
    let root = PathBuf::from(std::env::args().nth(1).expect("usage: std_snapshot RATTLE_FOLDER"));
    let git = std::process::Command::new("git").arg("-C").arg(&root).args(["rev-parse", "HEAD"]).output().expect("git");
    let commit = String::from_utf8_lossy(&git.stdout).trim().to_string();
    assert_eq!(commit.len(), 40, "not a git checkout");
    let mut files = Vec::new();
    for c in STD_CRATES {
        collect(&root.join("library").join(c).join("src"), &mut files);
    }
    files.sort();
    let mut out = format!(
        "// Public signatures, contracts and first paragraphs of documentation of Rattle's standard library,\n\
         // from https://github.com/anthropics/rattle at commit {commit}\n\
         // Copyright 2026 Anthropic PBC. Some files are ports, by Anthropic, of work that is licensed under\n\
         // Apache-2.0 or MIT and used here under Apache-2.0: \"from PROJECT\" says which, and NOTICE names the authors.\n\
         // Modified for rattlekit: bodies, private items and further documentation are left out.\n\
         // Made by crates/rattlekit-core/examples/std_snapshot.rs. Do not edit.\n"
    );
    let mut kept = 0;
    for f in &files {
        // Thousands of system call numbers and flags that no completion list needs.
        if f.ends_with("std/src/os/linux.rt") {
            continue;
        }
        // The library links its ports into library/third_party/PROJECT. Take those that offer Apache-2.0.
        let origin = std::fs::read_link(f).ok().and_then(|to| {
            let parts: Vec<String> = to.iter().map(|c| c.to_string_lossy().into_owned()).collect();
            let at = parts.iter().position(|p| p == "third_party")?;
            parts.get(at + 1).cloned()
        });
        if let Some(project) = &origin {
            let folder = root.join("library/third_party").join(project);
            if !["LICENSE-APACHE", "LICENSE-APACHE.txt"].iter().any(|l| folder.join(l).is_file()) {
                continue;
            }
        }
        let text = std::fs::read_to_string(f).unwrap();
        if let Some(stub) = stdlib::stub(&outline::parse(&text)) {
            let rel = f.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            let from = origin.map(|o| format!(" from {o}")).unwrap_or_default();
            out.push_str(&format!("//@ {rel}{from}\n{stub}"));
            kept += 1;
        }
    }
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/std.rt");
    std::fs::write(&to, &out).unwrap();
    println!("{} files of {}, {} KB, in {}", kept, files.len(), out.len() / 1024, to.display());
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if !p.ends_with("third_party") {
                collect(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rt") {
            out.push(p);
        }
    }
}
