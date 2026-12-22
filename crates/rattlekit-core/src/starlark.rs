//! Reads the plain calls of a BUILD or MODULE file: `rattle_binary(name = "app", deps = [..])`.
//!
//! It knows Starlark's tokens (comments, every kind of string, brackets) and literals, and runs
//! nothing. What isn't a literal is [`Value::Unclear`]; whoever needs that has to ask Bazel
//! ([`crate::bazel`]).

use crate::outline::Span;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Bool(bool),
    List(Vec<String>),
    /// A name, a call, a comprehension, a `select`..
    Unclear,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Argument {
    /// `None` for a positional one, and for `*args` and `**kwargs`.
    pub name: Option<String>,
    pub value: Value,
    /// From the name to the end of the value.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub function: String,
    pub arguments: Vec<Argument>,
    pub span: Span,
}

impl Call {
    pub fn argument(&self, name: &str) -> Option<&Value> {
        self.arguments.iter().find(|a| a.name.as_deref() == Some(name)).map(|a| &a.value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Word(String),
    /// With whether its value is known: `f".."` and odd escapes are not.
    Text(String, bool),
    Sign(char),
}

#[derive(Clone, Debug)]
struct Token {
    kind: Kind,
    start: usize,
    end: usize,
}

fn tokens(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let at = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let c = bytes[i];
        if c == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // A string, with its prefix: r, b, f, or two of them.
        let prefix = (0..=2).find(|&n| matches!(at(i + n), b'"' | b'\'') && (0..n).all(|k| matches!(at(i + k), b'r' | b'R' | b'b' | b'B' | b'f' | b'F')));
        if let Some(n) = prefix {
            let raw = bytes[i..i + n].iter().any(|b| matches!(b, b'r' | b'R'));
            let plain = !bytes[i..i + n].iter().any(|b| matches!(b, b'f' | b'F'));
            let quote = at(i + n);
            let triple = at(i + n + 1) == quote && at(i + n + 2) == quote;
            let (value, end, known) = string(text, i + n, quote, triple, raw);
            out.push(Token { kind: Kind::Text(value, known && plain), start, end });
            i = end;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80 {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] >= 0x80) {
                i += 1;
            }
            out.push(Token { kind: Kind::Word(text[start..i].to_string()), start, end: i });
            continue;
        }
        i += 1;
        out.push(Token { kind: Kind::Sign(c as char), start, end: i });
    }
    out
}

/// The value of the string whose first quote is at `open`, the offset past it, and whether the
/// value is sure.
fn string(text: &str, open: usize, quote: u8, triple: bool, raw: bool) -> (String, usize, bool) {
    let bytes = text.as_bytes();
    let width = if triple { 3 } else { 1 };
    let mut value = Vec::new();
    let mut known = true;
    let mut i = open + width;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            match next {
                _ if raw => value.extend([b, next]),
                b'\n' => {}
                b'n' => value.push(b'\n'),
                b't' => value.push(b'\t'),
                b'r' => value.push(b'\r'),
                b'\\' | b'"' | b'\'' => value.push(next),
                _ => known = false,
            }
            i += 2;
        } else if b == quote && (!triple || bytes[i..].starts_with(&[quote; 3])) {
            return (String::from_utf8_lossy(&value).into_owned(), i + width, known);
        } else if b == b'\n' && !triple {
            break; // It never closes on its line.
        } else {
            value.push(b);
            i += 1;
        }
    }
    (String::from_utf8_lossy(&value).into_owned(), i.min(bytes.len()), false)
}

/// The calls of functions whose name `wanted` takes, wherever they stand, in order.
pub fn calls(text: &str, wanted: impl Fn(&str) -> bool) -> Vec<Call> {
    let toks = tokens(text);
    let mut out = Vec::new();
    for i in 0..toks.len() {
        let Kind::Word(name) = &toks[i].kind else { continue };
        let before = i.checked_sub(1).map(|k| &toks[k].kind);
        let is_other = matches!(before, Some(Kind::Sign('.'))) || matches!(before, Some(Kind::Word(w)) if w == "def");
        if is_other || !wanted(name) || !matches!(toks.get(i + 1).map(|t| &t.kind), Some(Kind::Sign('('))) {
            continue;
        }
        let close = closing(&toks, i + 1);
        let mut arguments = Vec::new();
        for part in parts(&toks[i + 2..close.min(toks.len())]) {
            let named = matches!(part, [Token { kind: Kind::Word(_), .. }, Token { kind: Kind::Sign('='), .. }, after, ..] if after.kind != Kind::Sign('='));
            let (name, rest) = match (&part[0].kind, named) {
                (Kind::Word(w), true) => (Some(w.clone()), &part[2..]),
                _ => (None, part),
            };
            arguments.push(Argument { name, value: value(rest), span: Span::new(part[0].start, part[part.len() - 1].end) });
        }
        let end = toks.get(close).map(|t| t.end).unwrap_or(text.len());
        out.push(Call { function: name.clone(), arguments, span: Span::new(toks[i].start, end) });
    }
    out
}

/// The index of the bracket that closes the one at `open`.
fn closing(toks: &[Token], open: usize) -> usize {
    let mut depth = 0;
    for (k, t) in toks.iter().enumerate().skip(open) {
        match t.kind {
            Kind::Sign('(' | '[' | '{') => depth += 1,
            Kind::Sign(')' | ']' | '}') => {
                depth -= 1;
                if depth == 0 {
                    return k;
                }
            }
            _ => {}
        }
    }
    toks.len()
}

/// The tokens between commas that are in no bracket.
fn parts(toks: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0, 0);
    for (k, t) in toks.iter().enumerate() {
        match t.kind {
            Kind::Sign('(' | '[' | '{') => depth += 1,
            Kind::Sign(')' | ']' | '}') => depth -= 1,
            Kind::Sign(',') if depth == 0 => {
                out.push(&toks[start..k]);
                start = k + 1;
            }
            _ => {}
        }
    }
    out.push(&toks[start.min(toks.len())..]);
    out.retain(|p| !p.is_empty());
    out
}

fn value(toks: &[Token]) -> Value {
    match toks {
        [Token { kind: Kind::Word(w), .. }] if w == "True" => return Value::Bool(true),
        [Token { kind: Kind::Word(w), .. }] if w == "False" => return Value::Bool(false),
        _ => {}
    }
    // `"a" "b"` and `"a" + "b"`; `["a"] + ["b"]`.
    let mut text: Option<String> = None;
    let mut list: Option<Vec<String>> = None;
    let mut i = 0;
    while i < toks.len() {
        match &toks[i].kind {
            Kind::Sign('+') if i > 0 && i + 1 < toks.len() => i += 1,
            Kind::Text(t, true) if list.is_none() => {
                text.get_or_insert_with(String::new).push_str(t);
                i += 1;
            }
            Kind::Sign('[') if text.is_none() => {
                let close = closing(toks, i);
                if close >= toks.len() {
                    return Value::Unclear;
                }
                for part in parts(&toks[i + 1..close]) {
                    let Value::Text(t) = value(part) else { return Value::Unclear };
                    list.get_or_insert_with(Vec::new).push(t);
                }
                list.get_or_insert_with(Vec::new);
                i = close + 1;
            }
            _ => return Value::Unclear,
        }
    }
    match (text, list) {
        (Some(t), None) => Value::Text(t),
        (None, Some(l)) => Value::List(l),
        _ => Value::Unclear,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_calls() {
        let text = r##"load("//bazel:rules.bzl", "rattle_binary")
# rattle_binary(name = "commented")
def rattle_mine(name): pass
native.rattle_other(name = "x")
rattle_binary(
    name = "app",  # A comment, with "quotes" and (brackets
    # One above.
    unproved = ['raw', "io-error"] + ["net"],
    proved = False,
    root = r'src/a.rt', doc = """two
lines, "quoted" """, deps = [":" + n for n in NAMES], tags = TAGS, size = 3,
    **extra
)
rattle_library("positional")
rattle_library(name = "open", deps = ["a"
"##;
        let c = calls(text, |n| n.starts_with("rattle_"));
        assert_eq!(c.iter().map(|c| c.function.as_str()).collect::<Vec<_>>(), ["rattle_binary", "rattle_library", "rattle_library"]);
        let app = &c[0];
        assert_eq!(app.argument("name"), Some(&Value::Text("app".into())));
        assert_eq!(app.argument("unproved"), Some(&Value::List(vec!["raw".into(), "io-error".into(), "net".into()])));
        assert_eq!(app.argument("proved"), Some(&Value::Bool(false)));
        assert_eq!(app.argument("root"), Some(&Value::Text("src/a.rt".into())));
        assert_eq!(app.argument("doc"), Some(&Value::Text("two\nlines, \"quoted\" ".into())));
        for unclear in ["deps", "tags", "size"] {
            assert_eq!(app.argument(unclear), Some(&Value::Unclear), "{unclear}");
        }
        assert_eq!(app.arguments.last().unwrap().name, None);
        let unproved = app.arguments.iter().find(|a| a.name.as_deref() == Some("unproved")).unwrap();
        assert_eq!(&text[unproved.span.start..unproved.span.end], "unproved = ['raw', \"io-error\"] + [\"net\"]");
        assert_eq!(c[1].arguments[0].value, Value::Text("positional".into()));
        // A file that is being typed.
        for (i, _) in text.char_indices() {
            calls(&text[..i], |_| true);
            calls(&text[i..], |_| true);
        }
    }
}
