//! A forgiving lexer for Rattle source (`.rt`).
//!
//! It reads Rust's tokens, and reads the AnTT text inside a contract's braces as one token, by the
//! same rules that the Rattle compiler uses (`rattle/compiler/syntax/src/antt_text.rt`), so that
//! `--` comments, strings and `«names»` in AnTT never confuse it. It never fails: unknown bytes
//! become `Unknown` tokens and an unclosed construct runs to the end of the file.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ident,
    Lifetime,
    Number,
    Str,
    Char,
    LineComment,
    DocComment,
    InnerDocComment,
    BlockComment,
    /// `{ .. }` holding AnTT text, braces included.
    Antt,
    Punct,
    OpenBrace,
    CloseBrace,
    OpenParen,
    CloseParen,
    OpenBracket,
    CloseBracket,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

impl Token {
    pub fn text<'a>(&self, src: &'a str) -> &'a str {
        &src[self.start..self.end]
    }
    pub fn is_trivia(&self) -> bool {
        matches!(
            self.kind,
            Kind::LineComment | Kind::BlockComment | Kind::DocComment | Kind::InnerDocComment
        )
    }
}

/// Words that start a clause only in a clause's place (the compiler's `at_clause_word`).
pub const CONTEXTUAL_CLAUSE_WORDS: [&str; 5] = ["always", "canceled", "panics_only_if", "spec", "total_if"];

pub fn is_clause_word(word: &str) -> bool {
    word == "requires" || word == "ensures" || CONTEXTUAL_CLAUSE_WORDS.contains(&word)
}

const NOT_BEFORE_CLAUSE: [&str; 16] = [
    "if", "match", "while", "return", "in", "let", "else", "mut", "ref", "move", "for", "loop",
    "break", "continue", "as", "await",
];

pub fn lex(src: &str) -> Vec<Token> {
    let mut lexer = Lexer { src: src.as_bytes(), text: src, pos: 0, tokens: Vec::new() };
    lexer.run();
    lexer.tokens
}

struct Lexer<'a> {
    src: &'a [u8],
    text: &'a str,
    pos: usize,
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    fn at(&self, i: usize) -> u8 {
        *self.src.get(i).unwrap_or(&0)
    }

    fn push(&mut self, kind: Kind, start: usize, end: usize) {
        self.tokens.push(Token { kind, start, end });
        self.pos = end;
    }

    /// The last `n`-th significant token (0 = last).
    fn sig(&self, n: usize) -> Option<&Token> {
        self.tokens.iter().rev().filter(|t| !t.is_trivia()).nth(n)
    }

    fn sig_text(&self, n: usize) -> &str {
        self.sig(n).map(|t| t.text(self.text)).unwrap_or("")
    }

    fn is_word_at(&self, n: usize, word: &str) -> bool {
        self.sig(n).is_some_and(|t| t.kind == Kind::Ident && t.text(self.text) == word)
    }

    /// Whether the token `n` back is a clause word in a clause's place.
    fn is_clause_word_at(&self, n: usize) -> bool {
        let Some(tok) = self.sig(n) else { return false };
        if tok.kind != Kind::Ident {
            return false;
        }
        let word = tok.text(self.text);
        if word == "requires" || word == "ensures" {
            return true;
        }
        if !CONTEXTUAL_CLAUSE_WORDS.contains(&word) {
            return false;
        }
        match self.sig(n + 1) {
            None => false,
            Some(before) => match before.kind {
                Kind::CloseParen | Kind::CloseBracket | Kind::CloseBrace | Kind::Antt => true,
                Kind::Punct => matches!(before.text(self.text), ">" | "|" | "?"),
                Kind::Ident => !NOT_BEFORE_CLAUSE.contains(&before.text(self.text)),
                Kind::Lifetime => true,
                _ => false,
            },
        }
    }

    /// Whether a `{` here opens AnTT text, judging by the tokens before it.
    fn brace_opens_antt(&self) -> bool {
        // requires { / ensures* { / ensures hit { / requires* name {
        if self.is_clause_word_at(0) {
            return true;
        }
        if self.sig_text(0) == "*" && self.is_clause_word_at(1) {
            return true;
        }
        if self.sig(0).is_some_and(|t| t.kind == Kind::Ident) {
            if self.is_clause_word_at(1) {
                return true;
            }
            if self.sig_text(1) == "*" && self.is_clause_word_at(2) {
                return true;
            }
        }
        // ghost { .. };
        if self.is_word_at(0, "ghost") {
            return true;
        }
        // ghost name: { .. } and ghost Name = { .. }
        if matches!(self.sig_text(0), ":" | "=")
            && self.sig(1).is_some_and(|t| t.kind == Kind::Ident)
            && self.is_word_at(2, "ghost")
        {
            return true;
        }
        // prove! { .. }
        if self.sig_text(0) == "!" && self.is_word_at(1, "prove") {
            return true;
        }
        // for 'label { .. }
        if self.sig(0).is_some_and(|t| t.kind == Kind::Lifetime) && self.is_word_at(1, "for") {
            return true;
        }
        false
    }

    fn run(&mut self) {
        // A `#!` line that is not `#![` is a shebang.
        if self.src.starts_with(b"#!") && self.at(2) != b'[' {
            let end = self.line_end(0);
            self.pos = end;
        }
        while self.pos < self.src.len() {
            let start = self.pos;
            let c = self.at(start);
            match c {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0c => self.pos += 1,
                b'/' if self.at(start + 1) == b'/' => {
                    let end = self.line_end(start);
                    let kind = if self.at(start + 2) == b'/' && self.at(start + 3) != b'/' {
                        Kind::DocComment
                    } else if self.at(start + 2) == b'!' {
                        Kind::InnerDocComment
                    } else {
                        Kind::LineComment
                    };
                    self.push(kind, start, end);
                }
                b'/' if self.at(start + 1) == b'*' => {
                    let end = self.block_comment_end(start);
                    self.push(Kind::BlockComment, start, end);
                }
                b'{' => {
                    if self.brace_opens_antt() {
                        let end = antt_block_end(&self.src[start..]).map(|n| start + n).unwrap_or(self.src.len());
                        self.push(Kind::Antt, start, end);
                    } else {
                        self.push(Kind::OpenBrace, start, start + 1);
                    }
                }
                b'}' => self.push(Kind::CloseBrace, start, start + 1),
                b'(' => self.push(Kind::OpenParen, start, start + 1),
                b')' => self.push(Kind::CloseParen, start, start + 1),
                b'[' => self.push(Kind::OpenBracket, start, start + 1),
                b']' => self.push(Kind::CloseBracket, start, start + 1),
                b'"' => {
                    let end = self.string_end(start + 1);
                    self.push(Kind::Str, start, end);
                }
                b'r' if self.at(start + 1) == b'"' || (self.at(start + 1) == b'#' && self.raw_string_ahead(start + 1)) => {
                    let end = self.raw_string_end(start + 1);
                    self.push(Kind::Str, start, end);
                }
                b'b' | b'c' if self.at(start + 1) == b'"' => {
                    let end = self.string_end(start + 2);
                    self.push(Kind::Str, start, end);
                }
                b'b' | b'c' if self.at(start + 1) == b'r' && (self.at(start + 2) == b'"' || self.at(start + 2) == b'#') => {
                    let end = self.raw_string_end(start + 2);
                    self.push(Kind::Str, start, end);
                }
                b'b' if self.at(start + 1) == b'\'' => {
                    let end = self.char_end(start + 1).unwrap_or(start + 2);
                    self.push(Kind::Char, start, end);
                }
                b'\'' => {
                    if let Some(end) = self.char_end(start) {
                        self.push(Kind::Char, start, end);
                    } else {
                        // A lifetime or a label.
                        let mut end = start + 1;
                        while end < self.src.len() && is_ident_continue(self.at(end)) {
                            end += 1;
                        }
                        self.push(Kind::Lifetime, start, end.max(start + 1));
                    }
                }
                b'0'..=b'9' => {
                    let end = self.number_end(start);
                    self.push(Kind::Number, start, end);
                }
                c if is_ident_start(c) => {
                    let mut end = start;
                    if c == b'r' && self.at(start + 1) == b'#' && is_ident_start(self.at(start + 2)) {
                        end += 2;
                    }
                    while end < self.src.len() && is_ident_continue(self.at(end)) {
                        end += 1;
                    }
                    self.push(Kind::Ident, start, end);
                }
                c if c >= 0x80 => {
                    // Non-ASCII outside AnTT text: take the whole character.
                    let len = utf8_len(c);
                    self.push(Kind::Unknown, start, (start + len).min(self.src.len()));
                }
                _ => {
                    let len = punct_len(&self.src[start..]);
                    self.push(Kind::Punct, start, start + len);
                }
            }
        }
    }

    fn line_end(&self, from: usize) -> usize {
        self.src[from..].iter().position(|&b| b == b'\n').map(|n| from + n).unwrap_or(self.src.len())
    }

    fn block_comment_end(&self, start: usize) -> usize {
        let mut depth = 0usize;
        let mut i = start;
        while i < self.src.len() {
            if self.at(i) == b'/' && self.at(i + 1) == b'*' {
                depth += 1;
                i += 2;
            } else if self.at(i) == b'*' && self.at(i + 1) == b'/' {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return i;
                }
            } else {
                i += 1;
            }
        }
        self.src.len()
    }

    fn string_end(&self, mut i: usize) -> usize {
        while i < self.src.len() {
            match self.at(i) {
                b'\\' => i += 2,
                b'"' => return self.suffix_end(i + 1),
                _ => i += 1,
            }
        }
        self.src.len()
    }

    fn raw_string_ahead(&self, mut i: usize) -> bool {
        while self.at(i) == b'#' {
            i += 1;
        }
        self.at(i) == b'"'
    }

    fn raw_string_end(&self, mut i: usize) -> usize {
        let mut hashes = 0;
        while self.at(i) == b'#' {
            hashes += 1;
            i += 1;
        }
        if self.at(i) != b'"' {
            return i;
        }
        i += 1;
        while i < self.src.len() {
            if self.at(i) == b'"' && (1..=hashes).all(|k| self.at(i + k) == b'#') {
                return i + 1 + hashes;
            }
            i += 1;
        }
        self.src.len()
    }

    /// The end of a character literal starting at the quote, if it is one.
    fn char_end(&self, quote: usize) -> Option<usize> {
        let first = self.at(quote + 1);
        if first == b'\\' {
            // An escape: find the closing quote within a few bytes.
            let mut i = quote + 2;
            while i < self.src.len() && i < quote + 12 {
                if self.at(i) == b'\'' {
                    return Some(i + 1);
                }
                if self.at(i) == b'\n' {
                    return None;
                }
                i += 1;
            }
            return None;
        }
        if first == b'\'' || first == b'\n' || first == 0 {
            return None;
        }
        let len = utf8_len(first);
        if self.at(quote + 1 + len) == b'\'' {
            Some(quote + 2 + len)
        } else {
            None
        }
    }

    fn number_end(&self, start: usize) -> usize {
        let mut i = start;
        let hex = self.at(i) == b'0' && matches!(self.at(i + 1), b'x' | b'o' | b'b');
        if hex {
            i += 2;
        }
        while i < self.src.len() {
            let c = self.at(i);
            if c.is_ascii_alphanumeric() || c == b'_' {
                i += 1;
            } else if c == b'.' && !hex && self.at(i + 1).is_ascii_digit() {
                i += 1;
            } else if (c == b'+' || c == b'-') && !hex && matches!(self.at(i - 1), b'e' | b'E') {
                i += 1;
            } else {
                break;
            }
        }
        i
    }

    fn suffix_end(&self, mut i: usize) -> usize {
        while i < self.src.len() && is_ident_continue(self.at(i)) {
            i += 1;
        }
        i
    }
}

pub fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

pub fn is_ident_continue(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn utf8_len(c: u8) -> usize {
    match c {
        0xf0..=0xff => 4,
        0xe0..=0xef => 3,
        0xc0..=0xdf => 2,
        _ => 1,
    }
}

fn punct_len(rest: &[u8]) -> usize {
    const THREE: [&[u8]; 4] = [b"<<=", b">>=", b"...", b"..="];
    const TWO: [&[u8]; 19] = [
        b"::", b"->", b"=>", b"==", b"!=", b"<=", b">=", b"&&", b"||", b"+=", b"-=", b"*=", b"/=",
        b"%=", b"^=", b"&=", b"|=", b"..", b"<<",
    ];
    if THREE.iter().any(|p| rest.starts_with(p)) {
        return 3;
    }
    // `>>` is left as two `>` so that generics close.
    if TWO.iter().any(|p| rest.starts_with(p)) {
        return 2;
    }
    1
}

// ---------------------------------------------------------------------------------------------
// AnTT text, after `rattle/compiler/syntax/src/antt_text.rt` (Apache-2.0, Anthropic PBC).

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Gap,
    Word,
    LineComment,
    BlockComment(usize),
    InString,
    EscapedName,
}

/// The length in bytes of the `{ .. }` that `text` starts with, or `None` if it never closes.
pub fn antt_block_end(text: &[u8]) -> Option<usize> {
    antt_block(text).ok()
}

/// Whether `text`, a `{ .. }` that never closes, ends in AnTT's code rather than in a comment, a
/// string or a `«name»`. False if it closes.
pub fn antt_open_in_code(text: &[u8]) -> bool {
    matches!(antt_block(text), Err(Mode::Gap | Mode::Word))
}

fn antt_block(text: &[u8]) -> Result<usize, Mode> {
    let at = |i: usize| *text.get(i).unwrap_or(&0);
    let mut mode = Mode::Gap;
    let mut depth = 1usize;
    let mut index = 1;
    while index < text.len() {
        let byte = if matches!(mode, Mode::Gap | Mode::Word) { text[index] } else { 0 };
        if byte == b'{' && at(index + 1) != b'-' {
            depth += 1;
        } else if byte == b'}' {
            if depth == 1 {
                return Ok(index + 1);
            }
            depth -= 1;
        }
        let (next, ignored) = step(mode, text[index], at(index + 1), at(index + 2), literal_len(text, index));
        mode = next;
        index += 1 + ignored;
    }
    Err(mode)
}

fn step(mode: Mode, first: u8, second: u8, third: u8, literal: usize) -> (Mode, usize) {
    match mode {
        Mode::Gap => step_in_gap(first, second, third, literal),
        Mode::Word => step_in_word(first, second, third),
        Mode::BlockComment(outer) => step_in_comment(outer, first, second),
        _ if first == b'\n' => (Mode::Gap, 0),
        Mode::InString if first == b'"' => (Mode::Gap, 0),
        Mode::InString if first == b'\\' && second != b'\n' => (mode, 1),
        Mode::EscapedName if first == 0xc2 && second == 0xbb => (Mode::Gap, 1),
        _ => (mode, 0),
    }
}

fn step_in_gap(first: u8, second: u8, third: u8, literal: usize) -> (Mode, usize) {
    if first == b'-' && second == b'-' {
        (Mode::LineComment, 0)
    } else if literal != 0 {
        (Mode::Word, literal)
    } else {
        step_in_word(first, second, third)
    }
}

fn literal_len(text: &[u8], start: usize) -> usize {
    let at = |i: usize| *text.get(i).unwrap_or(&0);
    let plain = |b: u8| (b' '..=b'~').contains(&b) && b != b'\'' && b != b'\\';
    let escape = |a: u8, b: u8| a == b'\\' && matches!(b, b'\\' | b'"' | b'\'' | b'n' | b'r' | b't' | b'0');
    let closes = |i: usize| at(i) == b'\'' && ends_word(at(i + 1), at(i + 2), at(i + 3));
    if at(start) != b'b' || at(start + 1) != b'\'' {
        0
    } else if plain(at(start + 2)) && closes(start + 3) {
        2
    } else if escape(at(start + 2), at(start + 3)) && closes(start + 4) {
        3
    } else {
        0
    }
}

fn ends_word(first: u8, second: u8, third: u8) -> bool {
    match first {
        b' ' | b'\n' | b'(' | b')' | b'{' | b'}' | b'.' | b';' | b',' | b'@' | b'"' => true,
        0xc2 => second == 0xab || second == 0xbb,
        0xe2 => second == 0xa6 && (third == 0x83 || third == 0x84),
        _ => false,
    }
}

fn step_in_word(first: u8, second: u8, third: u8) -> (Mode, usize) {
    match (first, second) {
        (b'{', b'-') => (Mode::BlockComment(0), 1),
        (b'"', _) => (Mode::InString, 0),
        (0xc2, 0xab) => (Mode::EscapedName, 1),
        (0xe2, 0xa6) if third == 0x83 || third == 0x84 => (Mode::Gap, 2),
        (b'.', b'b') if third == b'\'' => (Mode::Word, 0),
        (b' ' | b'\n' | b'(' | b')' | b'{' | b'}' | b'.' | b';' | b',' | b'@', _) => (Mode::Gap, 0),
        _ => (Mode::Word, 0),
    }
}

fn step_in_comment(outer: usize, first: u8, second: u8) -> (Mode, usize) {
    match (first, second) {
        (b'{', b'-') => (Mode::BlockComment(outer + 1), 1),
        (b'-', b'}') if outer == 0 => (Mode::Gap, 1),
        (b'-', b'}') => (Mode::BlockComment(outer - 1), 1),
        _ => (Mode::BlockComment(outer), 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<(Kind, &str)> {
        lex(src).into_iter().map(|t| (t.kind, t.text(src))).collect()
    }

    #[test]
    fn clause_is_one_token() {
        let src = "fn f(x: u8) -> u8\n    ensures hit { result ≡ x -- a } comment\n } { x }";
        let toks = kinds(src);
        assert!(toks.contains(&(Kind::Antt, "{ result ≡ x -- a } comment\n }")));
        assert_eq!(toks.last().unwrap(), &(Kind::CloseBrace, "}"));
    }

    #[test]
    fn contextual_words() {
        let src = "if spec { a } x total_if { ⊤ } match spec { _ => 1 }";
        let toks = kinds(src);
        assert_eq!(toks.iter().filter(|t| t.0 == Kind::Antt).count(), 1);
    }

    #[test]
    fn ghost_forms() {
        for src in ["ghost { from a use b };", "ghost limit: { ℕ }", "ghost Value = { List T };", "prove! { a < b };"] {
            assert!(kinds(src).iter().any(|t| t.0 == Kind::Antt), "{src}");
        }
    }

    #[test]
    fn nested_and_block_comments() {
        let text = "{ record { a = {- } -} 1 } }rest";
        assert_eq!(antt_block_end(text.as_bytes()), Some(text.len() - 4));
    }

    #[test]
    fn lifetimes_and_chars() {
        let toks = kinds("fn f<'a>(x: &'a u8) { let c = 'x'; let d = '\\n'; 'outer: loop {} }");
        assert!(toks.contains(&(Kind::Lifetime, "'a")));
        assert!(toks.contains(&(Kind::Char, "'x'")));
        assert!(toks.contains(&(Kind::Char, "'\\n'")));
        assert!(toks.contains(&(Kind::Lifetime, "'outer")));
    }
}
