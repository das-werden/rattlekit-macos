//! A function's parameters and result, read from the text of its signature.

use crate::lexer::{lex, Kind, Token};
use crate::outline::{normalize_space, split_at_commas};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    /// As written: `items: &[u32]`, `&mut self`.
    pub text: String,
    /// `items`, or `self`.
    pub name: String,
    /// `&[u32]`; for a receiver, `&mut Self`.
    pub ty: String,
    /// Byte offsets in the signature.
    pub start: usize,
    pub end: usize,
}

impl Param {
    pub fn is_self(&self) -> bool {
        self.name == "self"
    }
}

/// The tokens between the parameters' parentheses, and the index just past them.
fn parens(sig: &str, toks: &[Token]) -> Option<(usize, usize)> {
    let mut i = toks.iter().position(|t| t.text(sig) == "fn")? + 1;
    if toks.get(i)?.kind == Kind::Ident {
        i += 1;
    }
    let mut angles = 0;
    while let Some(t) = toks.get(i) {
        match t.text(sig) {
            "<" => angles += 1,
            ">" => angles -= 1,
            "(" if angles == 0 => break,
            _ => {}
        }
        i += 1;
    }
    let mut depth = 0;
    for (k, t) in toks.iter().enumerate().skip(i) {
        match t.kind {
            Kind::OpenParen | Kind::OpenBracket | Kind::OpenBrace => depth += 1,
            Kind::CloseParen | Kind::CloseBracket | Kind::CloseBrace => {
                depth -= 1;
                if depth == 0 {
                    return Some((i + 1, k));
                }
            }
            _ => {}
        }
    }
    None
}

pub fn params(sig: &str) -> Vec<Param> {
    let toks: Vec<Token> = lex(sig).into_iter().filter(|t| !t.is_trivia()).collect();
    let Some((open, close)) = parens(sig, &toks) else { return Vec::new() };
    let inside = &toks[open..close];
    let mut out = Vec::new();
    let mut at = 0;
    for len in split_at_commas(sig, inside) {
        let part = &inside[at..at + len];
        at += len + 1;
        let (Some(first), Some(last)) = (part.first(), part.last()) else { continue };
        let text = sig[first.start..last.end].to_string();
        let colon = part.iter().position(|t| t.text(sig) == ":");
        let (name, ty) = match colon {
            Some(c) => {
                let name = part[..c].iter().rev().find(|t| t.kind == Kind::Ident).map(|t| t.text(sig)).unwrap_or("_");
                (name.to_string(), sig[part[c].end..last.end].trim().to_string())
            }
            None if last.text(sig) == "self" => ("self".into(), format!("{}Self", &sig[first.start..last.start])),
            None => ("_".into(), text.clone()),
        };
        out.push(Param { text, name, ty, start: first.start, end: last.end });
    }
    out
}

pub fn result(sig: &str) -> Option<String> {
    let toks: Vec<Token> = lex(sig).into_iter().filter(|t| !t.is_trivia()).collect();
    let (_, close) = parens(sig, &toks)?;
    let arrow = toks.get(close + 1).filter(|t| t.text(sig) == "->")?;
    let end = toks[close + 1..].iter().find(|t| t.text(sig) == "where").map(|t| t.start).unwrap_or(sig.len());
    Some(normalize_space(&sig[arrow.end..end]))
}

/// A type's own name, past references, `mut` and lifetimes: `Vec` for `&'a mut std::vec::Vec<u8>`,
/// `[` for a slice or an array.
pub fn type_name(ty: &str) -> Option<String> {
    let mut ty = ty.trim();
    loop {
        let before = ty;
        ty = ty.trim_start_matches('&').trim_start();
        if ty.starts_with('\'') {
            ty = ty.split_once(' ').map(|x| x.1).unwrap_or("").trim_start();
        }
        for word in ["mut ", "pin ", "dyn ", "impl "] {
            ty = ty.strip_prefix(word).unwrap_or(ty).trim_start();
        }
        if ty == before {
            break;
        }
    }
    if ty.starts_with('[') {
        return Some("[".into());
    }
    let path: String = ty.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | ':')).collect();
    path.trim_end_matches(':').rsplit("::").next().filter(|s| !s.is_empty()).map(|s| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_params() {
        let sig = "pub fn fold<B, F: Fn(B, u8) -> B>(&mut self, init: B, mut f: F, pair: (u8, Map<u8, u8>)) -> Option<B> where B: Copy";
        let p = params(sig);
        assert_eq!(p.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["self", "init", "f", "pair"]);
        assert_eq!(p[0].ty, "&mut Self");
        assert_eq!(p[2].ty, "F");
        assert_eq!(p[3].text, "pair: (u8, Map<u8, u8>)");
        assert_eq!(&sig[p[1].start..p[1].end], "init: B");
        assert_eq!(result(sig).as_deref(), Some("Option<B>"));
        assert!(params("fn main()").is_empty());
        assert_eq!(result("fn main()"), None);
    }

    #[test]
    fn type_names() {
        assert_eq!(type_name("&'a mut std::vec::Vec<u8>").as_deref(), Some("Vec"));
        assert_eq!(type_name("&[u32]").as_deref(), Some("["));
        assert_eq!(type_name("Self").as_deref(), Some("Self"));
        assert_eq!(type_name("(u8, u8)"), None);
    }
}
