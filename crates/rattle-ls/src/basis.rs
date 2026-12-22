//! What a function's proof rests on, as hashes, so that "proved" is said only of the text that was
//! proved.
//!
//! A proof rests on the function's own text and on all that the crate declares: signatures, clauses,
//! types, `specs/`, `proofs/` and the rule. It does not rest on the bodies of other functions, since
//! a caller sees only a contract. Comments and spacing are left out.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;

use rattlekit_core::lexer::{lex, Token};
use rattlekit_core::names;
use rattlekit_core::outline::{Outline, Span};
use rattlekit_core::project::{build_file, Crate};

/// One file's part: what it declares, and each function's own text by where its name starts.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    declares: u64,
    functions: Vec<(usize, u64)>,
}

impl Shape {
    pub fn of(text: &str, outline: &Outline) -> Shape {
        let tokens: Vec<Token> = lex(text).into_iter().filter(|t| !t.is_trivia()).collect();
        let hash = |keep: &dyn Fn(&Token) -> bool| {
            let mut h = DefaultHasher::new();
            for t in tokens.iter().filter(|t| keep(t)) {
                t.text(text).hash(&mut h);
            }
            h.finish()
        };
        let functions: Vec<_> = outline.functions().collect();
        let bodies: Vec<Span> = functions.iter().filter_map(|f| f.body).collect();
        let within = |s: &Span, t: &Token| s.start <= t.start && t.end <= s.end;
        Shape {
            declares: hash(&|t| !bodies.iter().any(|b| within(b, t))),
            functions: functions.iter().map(|f| (f.name_span.start, hash(&|t| within(&f.span, t)))).collect(),
        }
    }
}

/// A crate's functions, by the compiler's names, each with the hash of what its proof rests on.
pub type Basis = HashMap<String, u64>;

/// `files` are the crate's sources: path, outline and shape.
pub fn of_crate<'a>(krate: &Crate, files: impl Iterator<Item = (&'a Path, &'a Outline, Shape)>) -> Basis {
    let files: Vec<_> = files.collect();
    let mut all = DefaultHasher::new();
    for (path, _, shape) in &files {
        path.hash(&mut all);
        shape.declares.hash(&mut all);
    }
    for dir in ["specs", "proofs", "lemmas"] {
        stamp(&krate.package.join(dir), &mut all);
    }
    if let Some(build) = build_file(&krate.package) {
        std::fs::read_to_string(build).unwrap_or_default().hash(&mut all);
    }
    let all = all.finish();
    let mut out = Basis::new();
    for (path, outline, shape) in &files {
        let own: HashMap<usize, u64> = shape.functions.iter().copied().collect();
        for f in names::functions(outline, &names::module_of(&krate.root_file, path)) {
            let mut h = DefaultHasher::new();
            (all, own.get(&f.item.name_span.start)).hash(&mut h);
            out.insert(f.compiler, h.finish());
        }
    }
    out
}

/// Hashes when the AnTT files under a folder last changed, which is cheaper than what they say.
fn stamp(dir: &Path, h: &mut DefaultHasher) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            stamp(&p, h);
        } else if let Ok(m) = std::fs::metadata(&p) {
            (&p, m.len(), m.modified().ok()).hash(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattlekit_core::outline::parse;

    #[test]
    fn a_body_is_its_functions_own_business() {
        let shape = |t: &str| Shape::of(t, &parse(t));
        let base = shape("fn a(x: u8) -> u8 requires { x < 9 } { x }\nfn b() { a(1) }");
        let spaced = shape("// A note.\nfn a(x: u8) -> u8\n    requires { x < 9 }\n{ x }\nfn b() { a(1) }");
        assert_eq!(base.declares, spaced.declares);
        assert_eq!(base.functions[0].1, spaced.functions[0].1);
        let body = shape("fn a(x: u8) -> u8 requires { x < 9 } { x + 1 }\nfn b() { a(1) }");
        assert_eq!(base.declares, body.declares);
        assert_ne!(base.functions[0].1, body.functions[0].1);
        assert_eq!(base.functions[1].1, body.functions[1].1);
        let contract = shape("fn a(x: u8) -> u8 requires { x < 8 } { x }\nfn b() { a(1) }");
        assert_ne!(base.declares, contract.declares);
    }
}
