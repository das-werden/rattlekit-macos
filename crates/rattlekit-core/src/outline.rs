//! The items of a Rattle file and their contracts, from a forgiving token-level parser.
//!
//! This is not the compiler's parser: it reads only what editors and the linter need (items, their
//! names, attributes, clauses, bodies, `unsafe` blocks and calls) and never fails on bad input.

use crate::lexer::{self, is_clause_word, Kind, Token};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Span { start, end }
    }
    pub fn contains(&self, offset: usize) -> bool {
        self.start <= offset && offset <= self.end
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Fn,
    Struct,
    Enum,
    Union,
    Trait,
    Impl,
    Mod,
    Const,
    Static,
    TypeAlias,
    Macro,
    ExternBlock,
    GhostUse,
    GhostMember,
    Use,
    ExternCrate,
    /// A named field of a struct or union.
    Field,
    Variant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attr {
    pub inner: bool,
    /// The path, like `total` or `derive` or `rattlefmt::skip`.
    pub name: String,
    /// The whole text, like `#[derive(Drop)]`.
    pub text: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clause {
    /// `requires`, `ensures`, `always`, `total_if`, `panics_only_if`, `canceled`, `spec`, `ghost`
    /// (a ghost parameter or field) or `for` (a label's clause).
    pub keyword: String,
    /// `requires*` and `ensures*`.
    pub star: bool,
    pub name: Option<String>,
    /// The AnTT text, without its braces.
    pub body: String,
    pub span: Span,
    pub body_span: Span,
}

impl Clause {
    /// The clause as written, on one line when it fits.
    pub fn display(&self) -> String {
        let mut head = self.keyword.clone();
        if self.star {
            head.push('*');
        }
        if let Some(name) = &self.name {
            head.push(' ');
            head.push_str(name);
            if self.keyword == "ghost" {
                head.push(':');
            }
        }
        let body = self.body.trim();
        if body.contains('\n') {
            format!("{head} {{\n{}\n}}", dedent(&self.body))
        } else {
            format!("{head} {{ {body} }}")
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub name: String,
    /// The path before it, like `io` in `io::write(..)`, or `.` for a method call.
    pub qualifier: Option<String>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: ItemKind,
    pub name: String,
    pub name_span: Span,
    pub span: Span,
    pub attrs: Vec<Attr>,
    pub docs: Vec<String>,
    pub is_pub: bool,
    /// `const`, `async`, `unsafe`, `extern`, `asm`.
    pub qualifiers: Vec<String>,
    /// For `extern "C" fn` and items of an `extern "C" { .. }` block.
    pub abi: Option<String>,
    /// The signature, from the first qualifier to the end of the return type and `where`.
    pub signature: String,
    pub clauses: Vec<Clause>,
    /// The braces of a function, of a type's fields, or of a module that is written in place.
    pub body: Option<Span>,
    pub children: Vec<Item>,
    pub unsafe_blocks: Vec<Span>,
    pub calls: Vec<Call>,
}

impl Item {
    fn new(kind: ItemKind, start: usize) -> Self {
        Item {
            kind,
            name: String::new(),
            name_span: Span::new(start, start),
            span: Span::new(start, start),
            attrs: Vec::new(),
            docs: Vec::new(),
            is_pub: false,
            qualifiers: Vec::new(),
            abi: None,
            signature: String::new(),
            clauses: Vec::new(),
            body: None,
            children: Vec::new(),
            unsafe_blocks: Vec::new(),
            calls: Vec::new(),
        }
    }

    pub fn has_attr(&self, name: &str) -> bool {
        self.attrs.iter().any(|a| a.name == name)
    }

    pub fn is_unsafe(&self) -> bool {
        self.qualifiers.iter().any(|q| q == "unsafe")
    }

    /// Clauses that state something about the function's behavior (not ghost parameters).
    pub fn contract_clauses(&self) -> impl Iterator<Item = &Clause> {
        self.clauses.iter().filter(|c| c.keyword != "ghost" && c.keyword != "for")
    }

    pub fn has_contract(&self) -> bool {
        self.contract_clauses().next().is_some()
    }

    /// The signature and its clauses, as a reader would want them in a hover.
    pub fn contract_text(&self) -> String {
        self.contract_text_folded(usize::MAX)
    }

    /// The marks that say what the function promises, its signature and its clauses.
    pub fn contract_text_marks(&self) -> String {
        const MARKS: [&str; 5] = ["total", "never_panics", "partial", "unconfined", "may_dangle"];
        let mut marked = self.clone();
        marked.attrs.retain(|a| MARKS.contains(&a.name.as_str()));
        marked.contract_text()
    }

    /// The same, with each `spec` clause longer than `max` characters shown as `spec { … }`.
    /// A `spec` limits what a call may do; it can run to many lines of AnTT, which crowd a hover.
    pub fn contract_text_folded(&self, max: usize) -> String {
        let mut out = String::new();
        for attr in &self.attrs {
            if attr.name != "doc" && attr.name != "inline" {
                out.push_str(&attr.text);
                out.push('\n');
            }
        }
        out.push_str(&self.signature);
        for clause in &self.clauses {
            out.push_str("\n    ");
            if clause.keyword == "spec" && clause.body.trim().chars().count() > max {
                out.push_str("spec { … }");
            } else {
                out.push_str(&clause.display().replace('\n', "\n    "));
            }
        }
        out
    }
}

#[derive(Clone, Debug, Default)]
pub struct Outline {
    pub items: Vec<Item>,
    pub inner_attrs: Vec<Attr>,
}

impl Outline {
    /// Every item, depth first.
    pub fn walk(&self) -> Vec<&Item> {
        fn go<'a>(items: &'a [Item], out: &mut Vec<&'a Item>) {
            for item in items {
                out.push(item);
                go(&item.children, out);
            }
        }
        let mut out = Vec::new();
        go(&self.items, &mut out);
        out
    }

    pub fn functions(&self) -> impl Iterator<Item = &Item> {
        self.walk().into_iter().filter(|i| i.kind == ItemKind::Fn)
    }

    /// The innermost item whose span holds the offset.
    pub fn item_at(&self, offset: usize) -> Option<&Item> {
        self.walk().into_iter().filter(|i| i.span.contains(offset)).min_by_key(|i| i.span.end - i.span.start)
    }

    pub fn fn_at(&self, offset: usize) -> Option<&Item> {
        self.walk()
            .into_iter()
            .filter(|i| i.kind == ItemKind::Fn && i.span.contains(offset))
            .min_by_key(|i| i.span.end - i.span.start)
    }

    pub fn has_inner_attr(&self, name: &str) -> bool {
        self.inner_attrs.iter().any(|a| a.name == name)
    }
}

pub fn parse(src: &str) -> Outline {
    let tokens = lexer::lex(src);
    let mut parser = Parser { src, toks: tokens, i: 0, inner_attrs: Vec::new() };
    let items = parser.items(false, None);
    Outline { items, inner_attrs: parser.inner_attrs }
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    i: usize,
    inner_attrs: Vec<Attr>,
}

impl<'a> Parser<'a> {
    /// The text between two offsets. In a file that is being typed, what should end an item may
    /// stand before its start, or not be there: then there is no text, and never a panic.
    fn slice(&self, start: usize, end: usize) -> &'a str {
        self.src.get(start..end).unwrap_or("")
    }

    /// The text of an AnTT block without its braces. One that never closes has only the first.
    fn inside(&self, block: &Token) -> Span {
        let start = block.start + 1;
        let closes = block.end > start && self.src.as_bytes().get(block.end - 1) == Some(&b'}');
        Span::new(start, if closes { block.end - 1 } else { block.end.max(start) })
    }

    fn peek_n(&self, n: usize) -> Option<&Token> {
        self.toks[self.i..].iter().filter(|t| !t.is_trivia()).nth(n)
    }
    fn peek(&self) -> Option<&Token> {
        self.peek_n(0)
    }
    fn text_n(&self, n: usize) -> &'a str {
        self.peek_n(n).map(|t| &self.src[t.start..t.end]).unwrap_or("")
    }
    fn is(&self, n: usize, text: &str) -> bool {
        self.peek_n(n).is_some_and(|t| t.kind != Kind::Str && t.kind != Kind::Char && &self.src[t.start..t.end] == text)
    }
    fn kind_n(&self, n: usize) -> Option<Kind> {
        self.peek_n(n).map(|t| t.kind)
    }
    /// Moves past the next significant token and returns it.
    fn bump(&mut self) -> Option<Token> {
        while self.i < self.toks.len() {
            let t = self.toks[self.i];
            self.i += 1;
            if !t.is_trivia() {
                return Some(t);
            }
        }
        None
    }
    fn last_end(&self) -> usize {
        self.toks[..self.i].iter().rev().find(|t| !t.is_trivia()).map(|t| t.end).unwrap_or(0)
    }

    /// Skips a bracketed group whose opener is next; returns the span.
    fn skip_group(&mut self) -> Span {
        let Some(open) = self.bump() else { return Span::default() };
        let mut depth = 1i32;
        while let Some(t) = self.bump() {
            match t.kind {
                Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket => depth += 1,
                Kind::CloseBrace | Kind::CloseParen | Kind::CloseBracket => {
                    depth -= 1;
                    if depth == 0 {
                        return Span::new(open.start, t.end);
                    }
                }
                _ => {}
            }
        }
        Span::new(open.start, self.src.len())
    }

    fn skip_angles(&mut self) {
        let mut depth = 0i32;
        while let Some(t) = self.peek().copied() {
            let text = &self.src[t.start..t.end];
            match t.kind {
                Kind::OpenParen | Kind::OpenBracket => {
                    self.skip_group();
                    continue;
                }
                Kind::OpenBrace | Kind::CloseBrace | Kind::Antt => return,
                _ => {}
            }
            if text == "<" || text == "<<" {
                depth += text.len() as i32;
            } else if text == ">" {
                depth -= 1;
            } else if text == ";" {
                return;
            }
            self.bump();
            if depth <= 0 {
                return;
            }
        }
    }

    /// Skips to the end of a `;`-terminated item, over balanced groups.
    fn skip_to_semicolon(&mut self) {
        while let Some(t) = self.peek().copied() {
            match t.kind {
                Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket => {
                    self.skip_group();
                }
                Kind::CloseBrace => return,
                _ => {
                    self.bump();
                    if &self.src[t.start..t.end] == ";" {
                        return;
                    }
                }
            }
        }
    }

    fn attr(&mut self, inner: bool) -> Attr {
        let start = self.bump().map(|t| t.start).unwrap_or(0); // #
        if inner {
            self.bump(); // !
        }
        let group = if self.kind_n(0) == Some(Kind::OpenBracket) { self.skip_group() } else { Span::new(start, start) };
        let text = &self.src[start..group.end.max(start)];
        let inside = text.trim_start_matches('#').trim_start_matches('!').trim_start_matches('[');
        let name: String = inside
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
            .collect();
        Attr { inner, name, text: text.to_string(), span: Span::new(start, group.end.max(start)) }
    }

    fn items(&mut self, until_close: bool, abi: Option<String>) -> Vec<Item> {
        let mut items = Vec::new();
        let mut attrs: Vec<Attr> = Vec::new();
        let mut docs: Vec<String> = Vec::new();
        loop {
            // Doc comments are trivia to `peek`, so read them here.
            while self.i < self.toks.len() && self.toks[self.i].is_trivia() {
                let t = self.toks[self.i];
                if t.kind == Kind::DocComment {
                    docs.push(self.src[t.start + 3..t.end].trim_end().strip_prefix(' ').unwrap_or(self.src[t.start + 3..t.end].trim_end()).to_string());
                }
                self.i += 1;
            }
            let Some(t) = self.peek().copied() else { break };
            match t.kind {
                Kind::CloseBrace => {
                    if until_close {
                        self.bump();
                        break;
                    }
                    self.bump();
                    continue;
                }
                _ => {}
            }
            if self.is(0, "#") && self.is(1, "!") && self.kind_n(2) == Some(Kind::OpenBracket) {
                let a = self.attr(true);
                self.inner_attrs.push(a);
                continue;
            }
            if self.is(0, "#") && self.kind_n(1) == Some(Kind::OpenBracket) {
                let a = self.attr(false);
                if a.name == "doc" {
                    if let Some(s) = a.text.split('"').nth(1) {
                        docs.push(s.to_string());
                    }
                }
                attrs.push(a);
                continue;
            }
            let before = self.i;
            if let Some(mut item) = self.item(abi.clone()) {
                let start = attrs.first().map(|a| a.span.start).unwrap_or(item.span.start);
                item.span.start = start;
                item.attrs = std::mem::take(&mut attrs);
                item.docs = std::mem::take(&mut docs);
                items.push(item);
            } else {
                attrs.clear();
                docs.clear();
                if self.i == before {
                    // Not an item: skip one token or group.
                    match self.kind_n(0) {
                        Some(Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket) => {
                            self.skip_group();
                        }
                        _ => {
                            self.bump();
                        }
                    }
                }
            }
        }
        items
    }

    fn item(&mut self, abi: Option<String>) -> Option<Item> {
        let start = self.peek()?.start;
        let mut is_pub = false;
        if self.is(0, "pub") {
            is_pub = true;
            self.bump();
            if self.kind_n(0) == Some(Kind::OpenParen) {
                self.skip_group();
            }
        }
        let mut qualifiers = Vec::new();
        let mut item_abi = abi;
        loop {
            let word = self.text_n(0);
            match word {
                "const" if matches!(self.text_n(1), "fn" | "unsafe" | "async" | "extern") => {}
                "async" | "unsafe" | "default" if matches!(self.text_n(1), "fn" | "unsafe" | "async" | "extern" | "impl" | "trait" | "const") => {}
                "asm" if self.is(1, "fn") => {}
                "extern" => {
                    if self.kind_n(1) == Some(Kind::Str) {
                        let abi_text = self.text_n(1).trim_matches('"').to_string();
                        if self.kind_n(2) == Some(Kind::OpenBrace) {
                            // extern "C" { .. }
                            self.bump();
                            self.bump();
                            let open = self.peek()?.start;
                            self.bump();
                            let children = self.items(true, Some(abi_text.clone()));
                            let mut item = Item::new(ItemKind::ExternBlock, start);
                            item.name = format!("extern \"{abi_text}\"");
                            item.name_span = Span::new(start, open);
                            item.abi = Some(abi_text);
                            item.children = children;
                            item.span = Span::new(start, self.last_end());
                            item.is_pub = is_pub;
                            return Some(item);
                        }
                        item_abi = Some(abi_text);
                        qualifiers.push("extern".to_string());
                        self.bump();
                        self.bump();
                        continue;
                    } else if self.kind_n(1) == Some(Kind::OpenBrace) {
                        self.bump();
                        self.bump();
                        let children = self.items(true, Some("C".into()));
                        let mut item = Item::new(ItemKind::ExternBlock, start);
                        item.name = "extern".into();
                        item.abi = Some("C".into());
                        item.children = children;
                        item.span = Span::new(start, self.last_end());
                        return Some(item);
                    } else if self.is(1, "crate") {
                        let mut item = Item::new(ItemKind::ExternCrate, start);
                        self.skip_to_semicolon();
                        item.span = Span::new(start, self.last_end());
                        return Some(item);
                    }
                    item_abi = Some("C".into());
                }
                _ => break,
            }
            qualifiers.push(word.to_string());
            self.bump();
        }
        let sig_start = if qualifiers.is_empty() { self.peek()?.start } else { start };
        let sig_start = if is_pub { start } else { sig_start };
        let keyword = self.text_n(0);
        let mut item = match keyword {
            "fn" => self.function(sig_start, item_abi),
            "struct" | "enum" | "union" => self.data(keyword),
            "trait" => self.container(ItemKind::Trait),
            "impl" => self.implementation(),
            "mod" => self.module(),
            "const" | "static" => {
                let kind = if keyword == "const" { ItemKind::Const } else { ItemKind::Static };
                self.bump();
                if self.is(0, "mut") {
                    self.bump();
                }
                let mut item = Item::new(kind, start);
                if let Some(t) = self.peek().copied() {
                    item.name = self.src[t.start..t.end].to_string();
                    item.name_span = Span::new(t.start, t.end);
                }
                self.skip_to_semicolon();
                item
            }
            "type" => {
                self.bump();
                let mut item = Item::new(ItemKind::TypeAlias, start);
                if let Some(t) = self.peek().copied() {
                    item.name = self.src[t.start..t.end].to_string();
                    item.name_span = Span::new(t.start, t.end);
                }
                self.skip_to_semicolon();
                item
            }
            "use" => {
                self.bump();
                let mut item = Item::new(ItemKind::Use, start);
                self.skip_to_semicolon();
                item.name = self.slice(start, self.last_end()).to_string();
                item
            }
            "macro_rules" if self.is(1, "!") => {
                self.bump();
                self.bump();
                let mut item = Item::new(ItemKind::Macro, start);
                if let Some(t) = self.peek().copied() {
                    if t.kind == Kind::Ident {
                        item.name = self.src[t.start..t.end].to_string();
                        item.name_span = Span::new(t.start, t.end);
                        self.bump();
                    }
                }
                if matches!(self.kind_n(0), Some(Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket)) {
                    self.skip_group();
                }
                if self.is(0, ";") {
                    self.bump();
                }
                item
            }
            "ghost" => self.ghost(),
            _ => {
                if qualifiers.is_empty() && !is_pub {
                    // A macro call at item level, like `counters! { .. }`.
                    if self.kind_n(0) == Some(Kind::Ident) && self.is(1, "!") {
                        self.bump();
                        self.bump();
                        if matches!(self.kind_n(0), Some(Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket)) {
                            let g = self.skip_group();
                            if self.is(0, ";") {
                                self.bump();
                            }
                            let _ = g;
                        }
                    }
                }
                return None;
            }
        };
        item.span.start = start;
        item.span.end = self.last_end();
        item.is_pub = is_pub;
        let mut q = qualifiers;
        q.append(&mut item.qualifiers);
        item.qualifiers = q;
        Some(item)
    }

    fn name_after_keyword(&mut self, item: &mut Item) {
        self.bump(); // keyword
        if let Some(t) = self.peek().copied() {
            if t.kind == Kind::Ident {
                item.name = self.src[t.start..t.end].to_string();
                item.name_span = Span::new(t.start, t.end);
                self.bump();
            }
        }
    }

    fn function(&mut self, sig_start: usize, abi: Option<String>) -> Item {
        let mut item = Item::new(ItemKind::Fn, sig_start);
        item.abi = abi;
        self.name_after_keyword(&mut item);
        if self.is(0, "<") {
            self.skip_angles();
        }
        if self.kind_n(0) == Some(Kind::OpenParen) {
            self.skip_group();
        }
        // The return type and `where`, up to the clauses, the body or `;`.
        loop {
            let Some(t) = self.peek().copied() else { break };
            let text = &self.src[t.start..t.end];
            if self.at_clause() || matches!(t.kind, Kind::OpenBrace | Kind::Antt | Kind::CloseBrace) || text == ";" {
                break;
            }
            if matches!(t.kind, Kind::OpenParen | Kind::OpenBracket) {
                self.skip_group();
            } else {
                self.bump();
            }
        }
        item.signature = normalize_space(self.slice(sig_start, self.last_end()));
        item.clauses = self.clauses();
        match self.kind_n(0) {
            Some(Kind::OpenBrace) => {
                let body = self.skip_group();
                item.body = Some(body);
                self.scan_body(&mut item, body);
            }
            _ => {
                if self.is(0, ";") {
                    self.bump();
                }
            }
        }
        item
    }

    fn at_clause(&self) -> bool {
        let Some(t) = self.peek() else { return false };
        if t.kind != Kind::Ident {
            return false;
        }
        let word = &self.src[t.start..t.end];
        if word == "ghost" && self.kind_n(1) == Some(Kind::Ident) && self.is(2, ":") {
            return true;
        }
        if word == "for" && self.kind_n(1) == Some(Kind::Lifetime) && self.kind_n(2) == Some(Kind::Antt) {
            return true;
        }
        if !is_clause_word(word) {
            return false;
        }
        // keyword [*] [name] { .. }
        (0..4).any(|n| self.kind_n(n) == Some(Kind::Antt))
    }

    fn clauses(&mut self) -> Vec<Clause> {
        let mut out = Vec::new();
        while self.at_clause() {
            let first = self.bump().unwrap();
            let keyword = self.src[first.start..first.end].to_string();
            let mut star = false;
            let mut name = None;
            loop {
                let Some(t) = self.peek().copied() else { break };
                match t.kind {
                    Kind::Antt => {
                        self.bump();
                        let body_span = self.inside(&t);
                        out.push(Clause {
                            keyword: keyword.clone(),
                            star,
                            name: name.clone(),
                            body: self.slice(body_span.start, body_span.end).to_string(),
                            span: Span::new(first.start, t.end),
                            body_span,
                        });
                        break;
                    }
                    Kind::Ident | Kind::Lifetime => {
                        name = Some(self.src[t.start..t.end].to_string());
                        self.bump();
                    }
                    Kind::Punct if &self.src[t.start..t.end] == "*" => {
                        star = true;
                        self.bump();
                    }
                    Kind::Punct if &self.src[t.start..t.end] == ":" => {
                        self.bump();
                    }
                    _ => break,
                }
            }
        }
        out
    }

    /// Finds `unsafe` blocks and calls in a body.
    fn scan_body(&self, item: &mut Item, body: Span) {
        let toks: Vec<&Token> = self
            .toks
            .iter()
            .filter(|t| t.start >= body.start && t.end <= body.end && !t.is_trivia())
            .collect();
        for (k, t) in toks.iter().enumerate() {
            let text = &self.src[t.start..t.end];
            if t.kind == Kind::Ident && text == "unsafe" && toks.get(k + 1).is_some_and(|n| n.kind == Kind::OpenBrace) {
                // Find the block's end.
                let mut depth = 0i32;
                let mut end = body.end;
                for n in &toks[k + 1..] {
                    match n.kind {
                        Kind::OpenBrace => depth += 1,
                        Kind::CloseBrace => {
                            depth -= 1;
                            if depth == 0 {
                                end = n.end;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                item.unsafe_blocks.push(Span::new(t.start, end));
            }
            if t.kind == Kind::Ident
                && toks.get(k + 1).is_some_and(|n| n.kind == Kind::OpenParen)
                && !matches!(text, "if" | "while" | "match" | "for" | "return" | "in" | "fn" | "Some" | "Ok" | "Err")
            {
                let prev = if k > 0 { Some(&self.src[toks[k - 1].start..toks[k - 1].end]) } else { None };
                if prev == Some("fn") {
                    continue;
                }
                let qualifier = match prev {
                    Some(".") => Some(".".to_string()),
                    Some("::") if k >= 2 => Some(self.src[toks[k - 2].start..toks[k - 2].end].to_string()),
                    _ => None,
                };
                item.calls.push(Call { name: text.to_string(), qualifier, span: Span::new(t.start, t.end) });
            }
        }
    }

    fn data(&mut self, keyword: &str) -> Item {
        let kind = match keyword {
            "struct" => ItemKind::Struct,
            "enum" => ItemKind::Enum,
            _ => ItemKind::Union,
        };
        let start = self.peek().map(|t| t.start).unwrap_or(0);
        let mut item = Item::new(kind, start);
        self.name_after_keyword(&mut item);
        if self.is(0, "<") {
            self.skip_angles();
        }
        loop {
            let Some(t) = self.peek().copied() else { break };
            match t.kind {
                Kind::OpenParen => {
                    self.skip_group();
                }
                Kind::OpenBrace => {
                    let body = self.skip_group();
                    item.body = Some(body);
                    // Ghost fields: `ghost name: { .. }`.
                    let toks: Vec<Token> = self
                        .toks
                        .iter()
                        .copied()
                        .filter(|t| t.start > body.start && t.end < body.end && !t.is_trivia())
                        .collect();
                    for k in 0..toks.len() {
                        if toks[k].kind == Kind::Ident
                            && &self.src[toks[k].start..toks[k].end] == "ghost"
                            && k + 3 < toks.len() + 1
                        {
                            if let (Some(n), Some(b)) = (toks.get(k + 1), toks.get(k + 3)) {
                                if b.kind == Kind::Antt {
                                    let body_span = self.inside(b);
                                    item.clauses.push(Clause {
                                        keyword: "ghost".into(),
                                        star: false,
                                        name: Some(self.src[n.start..n.end].to_string()),
                                        body: self.slice(body_span.start, body_span.end).to_string(),
                                        span: Span::new(toks[k].start, b.end),
                                        body_span,
                                    });
                                }
                            }
                        }
                    }
                    item.children = members(self.src, &toks, kind == ItemKind::Enum);
                    break;
                }
                Kind::CloseBrace => break,
                _ => {
                    self.bump();
                    if &self.src[t.start..t.end] == ";" {
                        break;
                    }
                }
            }
        }
        item.signature = format!("{keyword} {}", item.name);
        item
    }

    fn container(&mut self, kind: ItemKind) -> Item {
        let start = self.peek().map(|t| t.start).unwrap_or(0);
        let mut item = Item::new(kind, start);
        self.name_after_keyword(&mut item);
        while let Some(t) = self.peek().copied() {
            match t.kind {
                Kind::OpenBrace => {
                    item.signature = normalize_space(self.slice(start, self.last_end()));
                    self.bump();
                    item.children = self.items(true, None);
                    return item;
                }
                Kind::OpenParen | Kind::OpenBracket => {
                    self.skip_group();
                }
                Kind::CloseBrace => return item,
                _ => {
                    self.bump();
                    if &self.src[t.start..t.end] == ";" {
                        return item;
                    }
                }
            }
        }
        item
    }

    fn implementation(&mut self) -> Item {
        let start = self.peek().map(|t| t.start).unwrap_or(0);
        let mut item = Item::new(ItemKind::Impl, start);
        self.bump();
        if self.is(0, "<") {
            self.skip_angles();
        }
        let head_start = self.peek().map(|t| t.start).unwrap_or(start);
        while let Some(t) = self.peek().copied() {
            match t.kind {
                Kind::OpenBrace => {
                    let head = normalize_space(self.slice(head_start, self.last_end()));
                    let head = head.split(" where ").next().unwrap_or("").to_string();
                    item.name = format!("impl {head}");
                    item.name_span = Span::new(head_start, self.last_end());
                    item.signature = normalize_space(self.slice(start, self.last_end()));
                    self.bump();
                    item.children = self.items(true, None);
                    return item;
                }
                Kind::OpenParen | Kind::OpenBracket => {
                    self.skip_group();
                }
                Kind::CloseBrace => return item,
                _ => {
                    self.bump();
                    if &self.src[t.start..t.end] == ";" {
                        return item;
                    }
                }
            }
        }
        item
    }

    fn module(&mut self) -> Item {
        let start = self.peek().map(|t| t.start).unwrap_or(0);
        let mut item = Item::new(ItemKind::Mod, start);
        self.name_after_keyword(&mut item);
        if let Some(open) = self.peek().copied().filter(|t| t.kind == Kind::OpenBrace) {
            self.bump();
            item.children = self.items(true, None);
            item.body = Some(Span::new(open.start, self.last_end()));
        } else if self.is(0, ";") {
            self.bump();
        }
        item.signature = format!("mod {}", item.name);
        item
    }

    fn ghost(&mut self) -> Item {
        let start = self.peek().map(|t| t.start).unwrap_or(0);
        self.bump();
        if self.kind_n(0) == Some(Kind::Antt) {
            let t = self.bump().unwrap();
            let mut item = Item::new(ItemKind::GhostUse, start);
            let inside = self.inside(&t);
            item.name = normalize_space(self.slice(inside.start, inside.end));
            if self.is(0, ";") {
                self.bump();
            }
            return item;
        }
        let mut item = Item::new(ItemKind::GhostMember, start);
        if let Some(t) = self.peek().copied() {
            if t.kind == Kind::Ident {
                item.name = self.src[t.start..t.end].to_string();
                item.name_span = Span::new(t.start, t.end);
                self.bump();
            }
        }
        while let Some(t) = self.peek().copied() {
            match t.kind {
                Kind::Antt => {
                    self.bump();
                    let body_span = self.inside(&t);
                    item.clauses.push(Clause {
                        keyword: "ghost".into(),
                        star: false,
                        name: Some(item.name.clone()),
                        body: self.slice(body_span.start, body_span.end).to_string(),
                        span: Span::new(start, t.end),
                        body_span,
                    });
                }
                Kind::CloseBrace => break,
                _ => {
                    self.bump();
                    if &self.src[t.start..t.end] == ";" {
                        break;
                    }
                }
            }
        }
        item.signature = format!("ghost {}", item.name);
        item
    }
}

/// The variants of an enum, or the named fields of a struct or union, from the tokens inside its
/// braces. Ghost fields are clauses, not fields.
fn members(src: &str, toks: &[Token], variants: bool) -> Vec<Item> {
    let mut out = Vec::new();
    let mut start = 0;
    for part in split_at_commas(src, toks) {
        let part_toks = &toks[start..start + part];
        start += part + 1;
        // Past attributes and visibility.
        let mut i = 0;
        loop {
            let text = |k: usize| part_toks.get(k).map(|t| t.text(src)).unwrap_or("");
            if text(i) == "#" && text(i + 1) == "[" {
                i = close_of(part_toks, i + 1);
            } else if text(i) == "pub" || text(i) == "pin" {
                i += 1;
                if text(i) == "(" {
                    i = close_of(part_toks, i);
                }
            } else {
                break;
            }
        }
        let Some(name) = part_toks.get(i).filter(|t| t.kind == Kind::Ident) else { continue };
        let is_field = part_toks.get(i + 1).is_some_and(|t| t.text(src) == ":");
        if name.text(src) == "ghost" || (!variants && !is_field) {
            continue;
        }
        let end = part_toks.last().map(|t| t.end).unwrap_or(name.end);
        let mut item = Item::new(if variants { ItemKind::Variant } else { ItemKind::Field }, name.start);
        item.name = name.text(src).to_string();
        item.name_span = Span::new(name.start, name.end);
        item.span = Span::new(name.start, end);
        item.signature = normalize_space(&src[name.start..end]);
        out.push(item);
    }
    out
}

/// The index just past the bracket that closes the one at `open`.
fn close_of(toks: &[Token], open: usize) -> usize {
    let mut depth = 0i32;
    for (k, t) in toks.iter().enumerate().skip(open) {
        match t.kind {
            Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket => depth += 1,
            Kind::CloseBrace | Kind::CloseParen | Kind::CloseBracket => {
                depth -= 1;
                if depth == 0 {
                    return k + 1;
                }
            }
            _ => {}
        }
    }
    toks.len()
}

/// The number of tokens in each part between commas that are in no bracket, `<..>` included.
pub(crate) fn split_at_commas(src: &str, toks: &[Token]) -> Vec<usize> {
    let mut parts = Vec::new();
    let (mut depth, mut angles, mut len) = (0i32, 0i32, 0usize);
    for t in toks {
        match t.kind {
            Kind::OpenBrace | Kind::OpenParen | Kind::OpenBracket => depth += 1,
            Kind::CloseBrace | Kind::CloseParen | Kind::CloseBracket => depth -= 1,
            Kind::Punct if depth == 0 => match t.text(src) {
                "<" => angles += 1,
                ">" => angles = (angles - 1).max(0),
                "," if angles == 0 => {
                    parts.push(len);
                    len = 0;
                    continue;
                }
                _ => {}
            },
            _ => {}
        }
        len += 1;
    }
    if len > 0 {
        parts.push(len);
    }
    parts
}

pub fn normalize_space(text: &str) -> String {
    // Drop line comments, then collapse runs of white space.
    let without: String = text
        .lines()
        .map(|l| match l.find("//") {
            Some(i) if !l[..i].contains('"') => &l[..i],
            _ => l,
        })
        .collect::<Vec<_>>()
        .join("\n");
    without.split_whitespace().collect::<Vec<_>>().join(" ").replace("( ", "(").replace(" )", ")")
}

fn dedent(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let indent = lines.iter().map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    lines.iter().map(|l| format!("    {}", &l[indent.min(l.len())..])).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = r#"//! Binary search.
#![targets("x86_64-linux")]

ghost { from native.List use get_elem? };

/// Finds `key`.
#[total]
pub fn search(items: &[u32], key: u32) -> Option<usize>
    requires sorted { specs.Sorted items.now }
    ensures hit { (i : ℕ) → result ≡ Some i → get_elem? items.now i ≡ Some key }
    ensures miss { result ≡ None → (i : ℕ) → get_elem? items.now i ≢ Some key }
{
    let mut low = 0;
    unsafe { core::ptr::read(p) };
    None
}

pub struct Even {
    n: u8,
    ghost even: { n % 2 ≡ 0 },
}

impl Model for Even {
    ghost Value = { ℕ };
    ghost Even = { λ n. n };
}

extern "C" {
    fn abs(x: i32) -> i32
        ensures { result ≡ x };
}
"#;

    #[test]
    fn reads_search() {
        let o = parse(SEARCH);
        assert!(o.has_inner_attr("targets"));
        let f = o.functions().find(|f| f.name == "search").unwrap();
        assert!(f.is_pub);
        assert!(f.has_attr("total"));
        assert_eq!(f.docs, vec!["Finds `key`."]);
        assert_eq!(f.signature, "pub fn search(items: &[u32], key: u32) -> Option<usize>");
        assert_eq!(f.clauses.len(), 3);
        assert_eq!(f.clauses[0].keyword, "requires");
        assert_eq!(f.clauses[0].name.as_deref(), Some("sorted"));
        assert_eq!(f.clauses[1].body.trim(), "(i : ℕ) → result ≡ Some i → get_elem? items.now i ≡ Some key");
        assert_eq!(f.unsafe_blocks.len(), 1);
        assert!(f.calls.iter().any(|c| c.name == "read" && c.qualifier.as_deref() == Some("ptr")));
    }

    #[test]
    fn reads_types_and_externs() {
        let o = parse(SEARCH);
        let even = o.walk().into_iter().find(|i| i.kind == ItemKind::Struct).unwrap();
        assert_eq!(even.clauses[0].name.as_deref(), Some("even"));
        let imp = o.walk().into_iter().find(|i| i.kind == ItemKind::Impl).unwrap();
        assert_eq!(imp.name, "impl Model for Even");
        assert_eq!(imp.children.len(), 2);
        let abs = o.functions().find(|f| f.name == "abs").unwrap();
        assert_eq!(abs.abi.as_deref(), Some("C"));
        assert!(abs.body.is_none());
        assert_eq!(abs.clauses.len(), 1);
    }

    #[test]
    fn reads_fields_and_variants() {
        let src = "pub struct Account<T> {\n    #[a(b, c)]\n    pub(crate) cents: u32,\n    names: Map<u8, Vec<T>>,\n    ghost ok: { cents < 9 },\n}\npub enum Shape { Dot, Line(u8, u8), Box { w: u8, h: u8 }, Last = 3 }\npub struct Pair(u8, u8);";
        let o = parse(src);
        let names = |i: &Item| i.children.iter().map(|c| c.signature.clone()).collect::<Vec<_>>();
        assert_eq!(names(&o.items[0]), ["cents: u32", "names: Map<u8, Vec<T>>"]);
        assert_eq!(names(&o.items[1]), ["Dot", "Line(u8, u8)", "Box { w: u8, h: u8 }", "Last = 3"]);
        assert!(o.items[1].children.iter().all(|c| c.kind == ItemKind::Variant));
        assert!(o.items[2].children.is_empty());
        assert_eq!(o.items[0].clauses[0].name.as_deref(), Some("ok"));
    }

    /// Typing passes through every one of these. The first two ended rattle-ls 0.1.3: with the type
    /// of `impl Account {` deleted, and with a clause that is open at the end of the file.
    #[test]
    fn half_typed_code_never_panics() {
        for text in ["impl  {\n    pub fn f() {}\n}\n", "fn f() requires {«", "impl {", "impl<T> {", "ghost {é", "struct A { ghost x: {é", "trait T { ghost x: {≡", "fn", "pub", "mod", "trait {", "extern \"C\"", "#[", "#!["] {
            parse(text);
        }
        let whole = format!("{SEARCH}\nmod a {{ mod b; }}\ntrait T<U> where U: Copy {{ ghost v: {{ ℕ }}; fn t(&self); }}\npub enum E {{ A(u8), B {{ x: u8 }} }}\n#[cfg(test)]\nunsafe extern \"C\" {{ fn c(); }}\n");
        let cuts: Vec<usize> = whole.char_indices().map(|(i, _)| i).collect();
        for &cut in &cuts {
            parse(&whole[..cut]);
            parse(&whole[cut..]);
        }
        // Each token deleted, and each deleted with the one after it.
        let toks: Vec<Token> = lexer::lex(&whole);
        for w in toks.windows(2) {
            parse(&format!("{}{}", &whole[..w[0].start], &whole[w[0].end..]));
            parse(&format!("{}{}", &whole[..w[0].start], &whole[w[1].end..]));
        }
    }

    #[test]
    fn folds_long_specs() {
        let src = "pub fn push(&mut self, value: T)\n    ensures { self.new ≡ self.old ++ [ value ] }\n    spec {\n        λ run. limited_to (λ this-call _ _. a b c d e f g h) this-clauses run\n    }\n{}";
        let f = &parse(src).items[0];
        assert!(f.contract_text().contains("limited_to"));
        let folded = f.contract_text_folded(40);
        assert!(folded.ends_with("spec { … }"), "{folded}");
        assert!(folded.contains("ensures { self.new ≡ self.old ++ [ value ] }"));
    }

    #[test]
    fn contextual_clauses_and_where() {
        let src = "pub fn wait<T: Drop>(forever: bool) -> u8 where T: Copy\n    total_if { forever ≡ false }\n    panics_only_if { ⊥ }\n{ 1 }\nfn next() {}";
        let o = parse(src);
        let f = &o.items[0];
        assert_eq!(f.clauses.iter().map(|c| c.keyword.as_str()).collect::<Vec<_>>(), ["total_if", "panics_only_if"]);
        assert_eq!(o.items[1].name, "next");
    }
}
