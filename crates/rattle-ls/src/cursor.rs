//! What the cursor is in: a clause's place, AnTT text, an attribute, a path, a method call..
//!
//! It reads only the text before the cursor, by tokens, so that code that is half typed, which no
//! parser takes, still has an answer.

use rattlekit_core::lexer::{self, is_clause_word, Kind, Token};
use rattlekit_core::names::impl_target;
use rattlekit_core::outline::normalize_space;
use rattlekit_core::signature::{self, type_name, Param};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// A comment, a string, a number, or a name that is being made.
    Nothing,
    /// In `#[..]`, or in `#![..]` if `inner`.
    Attribute { inner: bool },
    Derive,
    /// After a function's signature, before its body.
    Clause { is_async: bool },
    /// Just after `requires`, `ensures` or `always`.
    ClauseName { word: String },
    /// In a clause's braces, or another block of AnTT.
    Antt { word: String, about_io: bool },
    /// After `.`, on a value of this type if it is known.
    Member { ty: Option<String> },
    /// After `a::b::`.
    Path(Vec<String>),
    /// In a `use`, after this path.
    Use(Vec<String>),
    Code,
}

pub struct Cursor<'a> {
    pub before: &'a str,
    toks: Vec<Token>,
    pub place: Place,
    /// Where the word that is being typed starts.
    pub word_start: usize,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl<'a> Cursor<'a> {
    pub fn new(before: &'a str) -> Self {
        let toks: Vec<Token> = lexer::lex(before);
        let word_start = before.char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map(|(i, _)| i).unwrap_or(before.len());
        let mut c = Cursor { before, toks, place: Place::Nothing, word_start };
        c.place = c.find();
        c
    }

    pub fn word(&self) -> &'a str {
        &self.before[self.word_start..]
    }

    fn text(&self, i: usize) -> &'a str {
        self.toks.get(i).map(|t| &self.before[t.start..t.end]).unwrap_or("")
    }

    /// The text of the token `n` places before `i`.
    fn back(&self, i: usize, n: usize) -> &'a str {
        i.checked_sub(n).map(|k| self.text(k)).unwrap_or("")
    }

    fn find(&mut self) -> Place {
        let end = self.before.len();
        if let Some(last) = self.toks.last().copied() {
            let text = &self.before[last.start..];
            match last.kind {
                Kind::LineComment | Kind::DocComment | Kind::InnerDocComment if last.end == end => return Place::Nothing,
                Kind::BlockComment if last.end == end => return Place::Nothing,
                Kind::Str | Kind::Char | Kind::Number | Kind::Lifetime if last.end == end => return Place::Nothing,
                Kind::Antt if last.end == end && lexer::antt_block_end(text.as_bytes()).is_none() => {
                    if !lexer::antt_open_in_code(text.as_bytes()) {
                        return Place::Nothing;
                    }
                    self.toks.retain(|t| !t.is_trivia());
                    return self.antt();
                }
                _ => {}
            }
        }
        self.toks.retain(|t| !t.is_trivia());
        // The word that is being typed is no part of what stands before it.
        if self.toks.last().is_some_and(|t| t.kind == Kind::Ident && t.end == end) {
            self.toks.pop();
        }
        self.in_code()
    }

    fn antt(&self) -> Place {
        let n = self.toks.len() - 1; // The block.
        // KEYWORD [*] [NAME] { .. }, or ghost NAME: { .. }
        let mut i = n;
        while i > 0 && n - i < 4 {
            i -= 1;
            let word = self.text(i);
            if is_clause_word(word) || word == "ghost" || word == "prove" {
                let name = self.text(n - 1);
                return Place::Antt { word: word.to_string(), about_io: name == "io" };
            }
        }
        Place::Antt { word: String::new(), about_io: false }
    }

    /// The indices of the brackets that are open at the end, outermost first.
    fn open_brackets(&self) -> Vec<usize> {
        let mut open = Vec::new();
        for (i, t) in self.toks.iter().enumerate() {
            match t.kind {
                Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket => open.push(i),
                Kind::CloseBrace | Kind::CloseParen | Kind::CloseBracket => {
                    open.pop();
                }
                _ => {}
            }
        }
        open
    }

    /// From `end` back to the start of the item or statement, over whole groups, for one of these
    /// words.
    fn header(&self, end: usize, words: &[&str]) -> Option<usize> {
        let mut i = end;
        while i > 0 {
            i -= 1;
            match self.toks[i].kind {
                Kind::CloseParen | Kind::CloseBracket => {
                    let mut depth = 0;
                    loop {
                        match self.toks[i].kind {
                            Kind::CloseParen | Kind::CloseBracket | Kind::CloseBrace => depth += 1,
                            Kind::OpenParen | Kind::OpenBracket | Kind::OpenBrace => depth -= 1,
                            _ => {}
                        }
                        if depth == 0 || i == 0 {
                            break;
                        }
                        i -= 1;
                    }
                }
                Kind::OpenBrace | Kind::CloseBrace | Kind::OpenParen | Kind::OpenBracket => return None,
                Kind::Punct if self.text(i) == ";" => return None,
                Kind::Ident if words.contains(&self.text(i)) => return Some(i),
                _ => {}
            }
        }
        None
    }

    fn in_code(&self) -> Place {
        let n = self.toks.len();
        if n == 0 {
            return Place::Code;
        }
        let open = self.open_brackets();
        // Attributes.
        for &b in open.iter().rev() {
            if self.text(b) == "[" {
                let (one, two) = (self.back(b, 1), self.back(b, 2));
                if one == "#" || (one == "!" && two == "#") {
                    if open.last() != Some(&b) {
                        let inside = *open.last().unwrap();
                        return if self.back(inside, 1) == "derive" { Place::Derive } else { Place::Nothing };
                    }
                    return if n == b + 1 { Place::Attribute { inner: one == "!" } } else { Place::Nothing };
                }
            }
        }
        let prev = self.text(n - 1);
        let prev_kind = self.toks[n - 1].kind;
        if let Some(path) = self.in_use() {
            return Place::Use(path);
        }
        if prev == "." {
            return Place::Member { ty: self.receiver(n - 1) };
        }
        if prev == "::" {
            return Place::Path(self.path_before(n));
        }
        if prev_kind == Kind::Ident {
            match prev {
                "fn" | "struct" | "enum" | "union" | "trait" | "mod" | "type" | "const" | "static" | "let" | "for" | "ghost" | "macro_rules" => return Place::Nothing,
                "mut" if matches!(self.back(n - 1, 1), "let" | "ref" | "static") => return Place::Nothing,
                "requires" | "ensures" | "always" => return Place::ClauseName { word: prev.to_string() },
                _ => {}
            }
        }
        if let Some(&b) = open.last() {
            let fresh = matches!(prev, "{" | "," | "pub") || prev == "]" || (prev == "(" && b == n - 1);
            // A new parameter's name, or a new field's or variant's.
            if self.text(b) == "(" && self.back(b, 2) == "fn" && matches!(prev, "(" | ",") {
                return Place::Nothing;
            }
            if self.text(b) == "{" && fresh && self.header(b, &["struct", "enum", "union", "fn", "impl", "trait", "mod"]).is_some_and(|h| matches!(self.text(h), "struct" | "enum" | "union")) {
                return Place::Nothing;
            }
        }
        // After a signature: `)`, a type, a clause's block.
        if let Some(f) = self.header(n, &["fn"]) {
            let after_params = (f..n).any(|i| self.toks[i].kind == Kind::CloseParen);
            let ends_a_type = matches!(prev_kind, Kind::Ident | Kind::CloseParen | Kind::CloseBracket | Kind::Antt | Kind::Lifetime | Kind::Number) || matches!(prev, ">" | "," | "!");
            if after_params && ends_a_type && !matches!(prev, "where" | "mut" | "dyn" | "impl" | "for") && !(prev == "," && !self.has_where(f, n)) {
                let is_async = (1..4).any(|k| self.back(f, k) == "async");
                return Place::Clause { is_async };
            }
        }
        Place::Code
    }

    fn has_where(&self, from: usize, to: usize) -> bool {
        (from..to).any(|i| self.text(i) == "where")
    }

    /// `[std, vec]` for `std::vec::|`, from the index just past its last `::`.
    fn path_before(&self, end: usize) -> Vec<String> {
        let mut path = Vec::new();
        let mut i = end;
        while i >= 1 && self.text(i - 1) == "::" {
            i -= 1;
            // `Vec::<u8>::` and `<..>::`.
            if self.back(i, 1) == ">" {
                let mut depth = 0;
                while i > 0 {
                    i -= 1;
                    match self.text(i) {
                        ">" => depth += 1,
                        "<" => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                }
                if self.back(i, 1) == "::" {
                    i -= 1;
                }
            }
            if i > 0 && self.toks[i - 1].kind == Kind::Ident {
                i -= 1;
                path.insert(0, self.text(i).to_string());
            } else {
                break;
            }
        }
        path
    }

    /// In a `use`, the path that leads to the cursor, through its braces.
    fn in_use(&self) -> Option<Vec<String>> {
        let start = (0..self.toks.len()).rev().take_while(|&i| self.text(i) != ";").find(|&i| self.toks[i].kind == Kind::Ident && self.text(i) == "use")?;
        if start > 0 && !matches!(self.back(start, 1), "pub" | ")" | ";" | "}" | "{" | "]") {
            return None;
        }
        let mut stack: Vec<Vec<String>> = Vec::new();
        let mut path: Vec<String> = Vec::new();
        for i in start + 1..self.toks.len() {
            match self.text(i) {
                "::" => {}
                "{" => stack.push(path.clone()),
                "," => path = stack.last().cloned().unwrap_or_default(),
                "}" => {
                    stack.pop();
                }
                "as" => return None,
                word => path.push(word.to_string()),
            }
        }
        // Between a whole name and the cursor there is a space: `use std |`.
        if matches!(self.text(self.toks.len() - 1), "::" | "{" | "," | "use") { Some(path) } else { None }
    }

    /// The function whose clauses or body hold the cursor: its signature as far as it is typed.
    pub fn signature(&self) -> Option<String> {
        let f = self.enclosing(&["fn"])?;
        let end = (f..self.toks.len())
            .find(|&i| {
                matches!(self.toks[i].kind, Kind::OpenBrace | Kind::Antt)
                    || (i > f + 2 && self.toks[i].kind == Kind::Ident && (is_clause_word(self.text(i)) || (self.text(i) == "ghost" && self.text(i + 2) == ":")))
            })
            .map(|i| self.toks[i].start)
            .unwrap_or(self.before.len());
        Some(normalize_space(&self.before[self.toks[f].start..end]))
    }

    /// The header around the cursor that has one of these words: of the clause's own function, or
    /// of the innermost open brace.
    fn enclosing(&self, words: &[&str]) -> Option<usize> {
        if let Some(i) = self.header(self.toks.len(), words) {
            return Some(i);
        }
        self.open_brackets().into_iter().rev().filter(|&b| self.text(b) == "{").find_map(|b| self.header(b, words))
    }

    /// What `Self` is here.
    pub fn self_type(&self) -> Option<String> {
        let i = self.enclosing(&["impl", "trait", "struct", "enum"])?;
        let end = (i..self.toks.len()).find(|&k| self.text(k) == "{").map(|k| self.toks[k].start).unwrap_or(self.before.len());
        let text = normalize_space(&self.before[self.toks[i].start..end]);
        match self.text(i) {
            "impl" => {
                // Past the impl's own generics.
                let rest = text["impl".len()..].trim_start();
                let rest = if rest.starts_with('<') {
                    let mut depth = 0;
                    let at = rest.char_indices().find(|(k, c)| {
                        match c {
                            '<' => depth += 1,
                            '>' if !rest[..*k].ends_with(['-', '=']) => depth -= 1,
                            _ => {}
                        }
                        depth == 0
                    });
                    at.map(|(k, _)| &rest[k + 1..]).unwrap_or(rest)
                } else {
                    rest
                };
                let rest = rest.split(" where ").next().unwrap_or(rest);
                impl_target(&format!("impl {}", rest.trim()))
            }
            _ => Some(self.text(i + 1).to_string()),
        }
    }

    pub fn params(&self) -> Vec<Param> {
        self.signature().map(|s| signature::params(&s)).unwrap_or_default()
    }

    /// Variables that the body has made before the cursor, the last first, each with its type if
    /// the `let` shows it.
    pub fn locals(&self) -> Vec<(String, Option<String>)> {
        let Some(f) = self.enclosing(&["fn"]) else { return Vec::new() };
        let mut out: Vec<(String, Option<String>)> = Vec::new();
        for i in f..self.toks.len() {
            let word = self.text(i);
            if self.toks[i].kind != Kind::Ident || !matches!(word, "let" | "for") {
                continue;
            }
            let stop: &[&str] = if word == "let" { &["=", ";", ":"] } else { &["in", "{"] };
            let Some(end) = (i + 1..self.toks.len()).find(|&k| stop.contains(&self.text(k))) else { continue };
            let names: Vec<&str> = (i + 1..end)
                .filter(|&k| self.toks[k].kind == Kind::Ident && !matches!(self.text(k), "mut" | "ref") && self.text(k + 1) != "::" && self.text(k + 1) != "(")
                .map(|k| self.text(k))
                .filter(|w| w.starts_with(|c: char| c.is_lowercase() || c == '_') && *w != "_")
                .collect();
            let ty = if word == "let" && names.len() == 1 { self.let_type(end) } else { None };
            for name in names {
                out.push((name.to_string(), ty.clone()));
            }
        }
        out.reverse();
        out
    }

    /// The type that a `let` shows, from its `:` or `=`.
    fn let_type(&self, at: usize) -> Option<String> {
        if self.text(at) == ":" {
            let end = (at + 1..self.toks.len()).find(|&k| matches!(self.text(k), "=" | ";"))?;
            return Some(self.before[self.toks[at].end..self.toks[end].start].trim().to_string());
        }
        if self.text(at) != "=" {
            return None;
        }
        let mut k = at + 1;
        let mut refs = String::new();
        while matches!(self.text(k), "&" | "mut") {
            refs.push_str(if self.text(k) == "&" { "&" } else { "mut " });
            k += 1;
        }
        let first = self.toks.get(k)?;
        if first.kind == Kind::Str {
            return Some("&str".into());
        }
        if self.text(k) == "[" {
            return Some(format!("{refs}[_]"));
        }
        if self.text(k + 1) == "!" {
            return match self.text(k) {
                "vec" => Some("Vec<_>".into()),
                "format" => Some("String".into()),
                _ => None,
            };
        }
        // `Vec::new()`, `std::vec::Vec::with_capacity(..)`, `Point { .. }`.
        let mut name = None;
        while self.toks.get(k).is_some_and(|t| t.kind == Kind::Ident) {
            let word = self.text(k);
            if word.starts_with(|c: char| c.is_uppercase()) {
                name = Some(word);
            }
            if self.text(k + 1) == "::" {
                k += 2;
                continue;
            }
            let is_made = self.text(k + 1) == "{" || (name.is_some() && name != Some(word) && self.text(k + 1) == "(");
            // `Some(x)`, `Ok(x)` and enum variants make no value of a type by that name.
            return if is_made { name.map(|n| format!("{refs}{n}")) } else { None };
        }
        None
    }

    /// The type's name of what stands before the `.` at `dot`.
    fn receiver(&self, dot: usize) -> Option<String> {
        let i = dot.checked_sub(1)?;
        match self.toks[i].kind {
            Kind::Str => return Some("&str".into()),
            Kind::Ident => {}
            _ => return None,
        }
        let name = self.text(i);
        if self.back(i, 1) == "." {
            // `self.field.`: only the server knows the fields.
            return (self.back(i, 2) == "self" && self.back(i, 3) != ".").then(|| format!("self.{name}"));
        }
        self.type_of(name)
    }

    /// The declared type of a parameter or a local, as written, with `Self` resolved.
    pub fn type_of(&self, name: &str) -> Option<String> {
        if let Some((_, ty)) = self.locals().into_iter().find(|(n, _)| n == name) {
            return ty;
        }
        let ty = self.params().into_iter().find(|p| p.name == name)?.ty;
        if type_name(&ty).as_deref() == Some("Self") {
            let real = self.self_type()?;
            return Some(ty.replace("Self", &real));
        }
        Some(ty)
    }

    /// The call whose arguments hold the cursor: the callee's name, where it is, whether it is a
    /// method call, and which argument this is.
    pub fn call(&self) -> Option<Call> {
        // Give the word that is being typed back: it is an argument, or part of one.
        let open = self.open_brackets();
        for &b in open.iter().rev() {
            match self.text(b) {
                "(" => {}
                "[" => continue,
                _ => return None,
            }
            let mut i = b.checked_sub(1)?;
            // `parse::<u8>(`
            if self.text(i) == ">" {
                while i > 0 && self.text(i) != "<" {
                    i -= 1;
                }
                i = i.checked_sub(2)?;
            }
            if self.toks[i].kind != Kind::Ident {
                continue;
            }
            let name = self.text(i);
            if self.back(i, 1) == "fn" || self.back(i, 1) == "!" || matches!(name, "if" | "while" | "match" | "return" | "in" | "for") {
                return None;
            }
            let mut depth = 0;
            let mut argument = 0;
            for k in b + 1..self.toks.len() {
                match self.toks[k].kind {
                    Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket => depth += 1,
                    Kind::CloseBrace | Kind::CloseParen | Kind::CloseBracket => depth -= 1,
                    Kind::Punct if depth == 0 && self.text(k) == "," => argument += 1,
                    _ => {}
                }
            }
            return Some(Call { name: name.to_string(), start: self.toks[i].start, is_method: self.back(i, 1) == ".", argument });
        }
        None
    }

    /// The type of the receiver of the method whose name starts at `offset`, or the last segment
    /// of the path before it.
    pub fn holder_at(text: &str, offset: usize) -> Option<String> {
        match Cursor::new(&text[..offset]).place {
            Place::Member { ty } => type_name(&ty?),
            Place::Path(path) => {
                let last = path.last()?.clone();
                if last == "Self" { Cursor::new(&text[..offset]).self_type() } else { Some(last) }
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub name: String,
    pub start: usize,
    pub is_method: bool,
    pub argument: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The place at the `|` in the text.
    fn at(text: &str) -> Place {
        let i = text.find('|').unwrap();
        Cursor::new(&text[..i]).place
    }

    const FN: &str = "pub fn f(items: &[u32], v: &mut Vec<u8>) -> u8";

    #[test]
    fn clauses() {
        assert_eq!(at(&format!("{FN} |")), Place::Clause { is_async: false });
        assert_eq!(at(&format!("{FN}\n    req|")), Place::Clause { is_async: false });
        assert_eq!(at(&format!("{FN}\n    requires {{ a }}\n    en|\n{{}}")), Place::Clause { is_async: false });
        assert_eq!(at("async fn f() can|"), Place::Clause { is_async: true });
        assert_eq!(at("fn f() -> |"), Place::Code);
        assert_eq!(at("fn f() -> Vec<|"), Place::Code);
        assert_eq!(at("fn f<T>(x: T) where |"), Place::Code);
        assert_eq!(at(&format!("{FN}\n    requires |")), Place::ClauseName { word: "requires".into() });
        assert_eq!(at(&format!("{FN} {{ x; |")), Place::Code);
        assert_eq!(at(&format!("{FN} {{ }}\n|")), Place::Code);
    }

    #[test]
    fn antt_text() {
        let antt = |w: &str, io| Place::Antt { word: w.into(), about_io: io };
        assert_eq!(at(&format!("{FN}\n    requires {{ |")), antt("requires", false));
        assert_eq!(at(&format!("{FN}\n    ensures hit {{ (i : ℕ) → res| }} {{}}")), antt("ensures", false));
        assert_eq!(at(&format!("{FN}\n    always io {{ |")), antt("always", true));
        assert_eq!(at(&format!("{FN}\n    requires {{ a -- note |")), Place::Nothing);
        assert_eq!(at("struct A { n: u8, ghost ok: { n| } }"), antt("ghost", false));
        assert_eq!(at("fn f() { prove! { | } }"), antt("prove", false));
    }

    #[test]
    fn nothing_to_offer() {
        for text in ["// a|", "let x = \"a|\"", "fn |", "let |", "let mut x|", "let a = 12|", "struct A { |", "struct A { a: u8, b| }", "fn f(|", "fn f(a: u8, b|", "/* a |", "#[repr(|"] {
            assert_eq!(at(text), Place::Nothing, "{text}");
        }
    }

    #[test]
    fn attributes_paths_and_uses() {
        assert_eq!(at("#[|"), Place::Attribute { inner: false });
        assert_eq!(at("#![to|"), Place::Attribute { inner: true });
        assert_eq!(at("#[derive(Copy, |)]"), Place::Derive);
        let p = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(at("fn f() { std::mem::|"), Place::Path(p(&["std", "mem"])));
        assert_eq!(at("fn f() { Vec::<u8>::n|"), Place::Path(p(&["Vec"])));
        assert_eq!(at("use |"), Place::Use(p(&[])));
        assert_eq!(at("use std::collections::{hash_map::HashMap, BT|}"), Place::Use(p(&["std", "collections"])));
        assert_eq!(at("use a;\npub use std::{io::|"), Place::Use(p(&["std", "io"])));
        assert_eq!(at("struct A { a: |"), Place::Code);
    }

    #[test]
    fn receivers() {
        let ty = |t: &str| match at(t) {
            Place::Member { ty } => ty,
            other => panic!("{t}: {other:?}"),
        };
        assert_eq!(ty(&format!("{FN} {{ v.|")).as_deref(), Some("&mut Vec<u8>"));
        assert_eq!(ty(&format!("{FN} {{ items.le| }}")).as_deref(), Some("&[u32]"));
        assert_eq!(ty("fn f() { let mut q = Vec::new(); q.|").as_deref(), Some("Vec"));
        assert_eq!(ty("fn f() { let q: std::vec::Vec<u8> = x; q.|").as_deref(), Some("std::vec::Vec<u8>"));
        assert_eq!(ty("fn f() { let p = Point { x: 1 }; p.|").as_deref(), Some("Point"));
        assert_eq!(ty("fn f() { let p = vec![1]; p.|").as_deref(), Some("Vec<_>"));
        assert_eq!(ty("fn f() { let p = Some(1); p.|"), None);
        assert_eq!(ty("impl<T: Fn(u8) -> u8> Model for Pair<T> { fn f(&mut self) { self.|").as_deref(), Some("&mut Pair"));
        assert_eq!(ty("impl A { fn f(self) { self.names.|").as_deref(), Some("self.names"));
        assert_eq!(ty("fn f() { \"a\".|").as_deref(), Some("&str"));
        assert_eq!(ty("fn f() { g().|"), None);
        assert_eq!(Cursor::holder_at("fn f(v: &mut Vec<u8>) { v.push(1) }", 26).as_deref(), Some("Vec"));
    }

    #[test]
    fn calls() {
        let call = |t: &str| Cursor::new(&t[..t.find('|').unwrap()]).call().map(|c| (c.name, c.argument, c.is_method));
        assert_eq!(call("fn f() { search(|"), Some(("search".into(), 0, false)));
        assert_eq!(call("fn f() { search(&[1, 2], g(3, 4), k|)"), Some(("search".into(), 2, false)));
        assert_eq!(call("fn f() { v.insert(0, |"), Some(("insert".into(), 1, true)));
        assert_eq!(call("fn f() { s.parse::<u8>(|"), Some(("parse".into(), 0, true)));
        assert_eq!(call("fn f(|"), None);
        assert_eq!(call("fn f() { if (|"), None);
        assert_eq!(call("fn f() { g(1); |"), None);
    }

    #[test]
    fn locals_of_the_body() {
        let c = Cursor::new("fn f(a: u8) { let (x, mut y) = b; for &k in ks { let z: u8 = 1; ");
        let names: Vec<String> = c.locals().into_iter().map(|l| l.0).collect();
        assert_eq!(names, ["z", "k", "y", "x"]);
        assert_eq!(c.params()[0].name, "a");
    }
}
