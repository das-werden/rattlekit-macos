//! Reads every file named on stdin and prints how many functions and clauses the outline found,
//! next to a plain count of `fn NAME` in the text. Used to check the outline parser on a corpus.
use std::io::BufRead;

fn main() {
    let (mut files, mut fns, mut grep_fns, mut clauses, mut grep_clauses) = (0, 0, 0, 0, 0);
    let mut worst: Vec<(i64, String)> = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let path = line.unwrap();
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        files += 1;
        let o = rattlekit_core::outline::parse(&text);
        let f = o.functions().count();
        let c: usize = o.walk().iter().map(|i| i.clauses.iter().filter(|c| c.keyword == "requires" || c.keyword == "ensures").count()).sum();
        // Plain counts, ignoring comments and lines inside AnTT/macros.
        let g = text.lines().filter(|l| { let t = l.trim_start(); !t.starts_with("//") && (t.starts_with("fn ") || t.contains(" fn ") && !t.contains("Fn(") && !t.contains("fn(")) }).count();
        let gc = text.lines().filter(|l| { let t = l.trim_start(); (t.starts_with("requires ") || t.starts_with("ensures ") || t.starts_with("requires*") || t.starts_with("ensures*") || t.starts_with("requires{") ) && t.contains('{') }).count();
        fns += f; grep_fns += g; clauses += c; grep_clauses += gc;
        worst.push(((gc as i64 - c as i64).abs() + (g as i64 - f as i64).abs(), path));
    }
    worst.sort();
    println!("files {files} fns {fns} (grep {grep_fns}) requires/ensures {clauses} (grep {grep_clauses})");
    for (d, p) in worst.iter().rev().take(8) { println!("  diff {d} {p}"); }
}
