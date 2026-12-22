//! Completions: clauses, attributes, the crate's items, Rattle's library, the names that a clause
//! sees, and `\name` for AnTT's signs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rattlekit_core::names::impl_target;
use rattlekit_core::outline::{Item, ItemKind};
use rattlekit_core::project::{Crate, STD_CRATES};
use rattlekit_core::signature::{params, result, type_name};
use rattlekit_core::symbols::{self, SYMBOLS};
use serde_json::json;
use tower_lsp::lsp_types::*;

use crate::cursor::{Cursor, Place};
use crate::index::Index;
use crate::text::LineIndex;

/// What the client can take.
#[derive(Clone, Copy, Debug, Default)]
pub struct Client {
    pub snippets: bool,
    /// It has VS Code's `editor.action.triggerParameterHints`.
    pub parameter_hints: bool,
}

pub struct Request<'a> {
    pub path: &'a Path,
    pub text: &'a str,
    pub offset: usize,
    pub krate: Option<&'a Crate>,
    /// The crate's files, this one first, with the editor's text where one is open.
    pub files: &'a [(PathBuf, Option<String>)],
    pub client: Client,
}

/// At most this many library names in one answer; more typing narrows it.
const MAX_LIBRARY: usize = 200;

/// Name, snippet body after the word, what it means.
type Clause = (&'static str, &'static str, &'static str);

const CLAUSES: &[Clause] = &[
    ("requires", " { ${0} }", "Each function that calls this one proves it. Nothing checks it at run time."),
    ("requires NAME", " ${1:name} { ${0} }", "A precondition with a name, which a caller's goal shows."),
    ("requires*", " { ${0} }", "Raw memory that the function takes. It needs a proof by hand."),
    ("requires io", " io { ${1:io.old ≡ []} }", "What the caller's own system calls so far, `io.old`, satisfy."),
    ("ensures", " { ${1:result ≡ }${0} }", "It holds if the function returns. `result` is what it returns."),
    ("ensures NAME", " ${1:name} { ${2:result ≡ }${0} }", "A postcondition with a name. Its goal is `returns-clause-NAME`, and a caller has it as `.ensures.NAME`."),
    ("ensures*", " { ${0} }", "Raw memory that the function gives back. It needs a proof by hand."),
    ("ensures io", " io { ${1:io.new ≡ io.old} }", "What the system calls satisfy once the function returns. It doesn't limit those made on the way: add `always io`."),
    ("always io", " io { ${0} }", "It holds after each system call that the function makes. `io.log` is the calls so far."),
    ("panics_only_if", " { ${1:⊥} }", "If the function panics, this holds. With `⊥`, it never panics."),
    ("total_if", " { ${1:⊤} }", "The function ends, without a panic, if this holds."),
    ("spec", " { ${1:λ run. limited_to (λ _ _. no_effects) this-clauses run} }", "A limit on what the function may do. The inner `λ` binds a call, then each parameter."),
    ("ghost", " ${1:name}: { ${2:ℕ} }", "A parameter that only clauses see. The caller's `Invariants.antt` gives it."),
];

const CANCELED: Clause = ("canceled", " { ${0} }", "On an `async fn`: it holds if the future is dropped before it is ready.");

/// Attributes of items, with their snippet and meaning.
const ATTRIBUTES: &[(&str, &str, &str)] = &[
    ("total", "total", "It doesn't panic, and it ends, if no thread is starved."),
    ("never_panics", "never_panics", "It doesn't panic. It may run forever."),
    ("partial", "partial", "Cancels the crate's `#![total]` for this function."),
    ("unconfined", "unconfined", "It may exit and do any IO, such as `println!`."),
    ("derive", "derive(${1:Drop})", "Impls that the compiler writes. A type with no `Drop` is linear: each value has to be used."),
    ("derive_where", "derive_where(${0})", "A derive with bounds of your own."),
    ("test", "test", "A test, which a build proves like any other function."),
    ("should_panic", "should_panic", "The test passes if it panics."),
    ("ignore", "ignore", "Leaves the test out of a run."),
    ("inline", "inline", "Suggests inlining, also into other crates."),
    ("cold", "cold", "Its calls are rare."),
    ("must_use", "must_use", "The compiler accepts it, but nothing reads it yet."),
    ("repr", "repr(${1|C,transparent,u8,align(8)|})", "The type's layout."),
    ("non_exhaustive", "non_exhaustive", "Other crates can't list all its variants or fields."),
    ("cfg", "cfg(${0})", "Keeps the item only under this condition."),
    ("track_caller", "track_caller", "A panic names the caller's place."),
    ("thread_local", "thread_local", "A static that each thread has its own of."),
    ("global_allocator", "global_allocator", "The program's allocator."),
    ("macro_export", "macro_export", "Lets other crates use the macro."),
    ("never_zero", "never_zero", "No value of the type is zero, so its `Option` takes no more room."),
    ("rattlefmt::skip", "rattlefmt::skip", "The formatter leaves the item as it is."),
];

const CRATE_ATTRIBUTES: &[(&str, &str, &str)] = &[
    ("targets", "targets(\"${1:x86_64-linux}\")", "The targets that proofs cover. Without it, each goal has to hold for a 32-bit `usize` too."),
    ("total", "total", "Every function is `#[total]` unless it says otherwise."),
    ("never_panics", "never_panics", "Every function is `#[never_panics]` unless it says otherwise."),
    ("dialect", "dialect(Rust)", "Rust's rules in this module: overflow and bad indices panic, and every type can be dropped."),
];

const DERIVES: &[&str] = &["Clone", "Copy", "Debug", "Default", "Drop", "Eq", "Hash", "Ord", "PartialEq", "PartialOrd"];

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "ghost", "if", "impl", "in", "let",
    "loop", "match", "mod", "move", "mut", "pin", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while",
];

const PRIMITIVES: &[&str] = &["bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16", "u32", "u64", "u128", "usize"];

/// Names that every clause has (`RattleGenerated.Prelude`), with their types and meanings.
const PRELUDE: &[(&str, &str, &str)] = &[
    ("length", "List A → ℕ", "The length of a list, such as a slice's or a `Vec`'s value."),
    ("take", "ℕ → List A → List A", "The first elements of a list."),
    ("drop", "ℕ → List A → List A", "A list without its first elements."),
    ("Some", "A → Option A", "An `Option` with a value."),
    ("None", "Option A", "An `Option` with none."),
    ("Ok", "T → Result T E", "A `Result` that succeeded."),
    ("Err", "E → Result T E", "A `Result` that failed."),
    ("Ready", "T → Poll T", "A `Poll` that is done."),
    ("Pending", "Poll T", "A `Poll` that isn't."),
    ("Option", "Type 0 → Type 0", ""),
    ("Result", "Type 0 → Type 0 → Type 0", ""),
    ("List", "Type 0 → Type 0", "What a slice, an array or a `Vec` is in a clause."),
    ("Bool", "Type 0", "What a `bool` is in a clause."),
    ("true", "Bool", ""),
    ("false", "Bool", ""),
    ("not", "Bool → Bool", ""),
    ("cond", "Bool → A → A → A", "`cond b x y` is `x` if `b` is `true`, else `y`."),
    ("eqb", "ℕ → ℕ → Bool", "Whether two numbers are equal, as a `Bool`."),
    ("leb", "ℕ → ℕ → Bool", "`≤`, as a `Bool`."),
    ("ltb", "ℕ → ℕ → Bool", "`<`, as a `Bool`."),
    ("max", "ℕ → ℕ → ℕ", ""),
    ("min", "ℕ → ℕ → ℕ", ""),
    ("pos", "ℕ → ℤ", "A natural number as an integer: `x <ℤ pos 100`."),
    ("bit_and", "ℕ → ℕ → ℕ", ""),
    ("bit_or", "ℕ → ℕ → ℕ", ""),
    ("bit_xor", "ℕ → ℕ → ℕ", ""),
    ("inl", "A → A ⊎ B", "The first side of an \"or\"."),
    ("inr", "B → A ⊎ B", "The second side of an \"or\"."),
    ("refl", "x ≡ x", ""),
    ("elim", "keyword", "Cases: `elim result [ Some x ↦ .. | None ↦ .. ]`."),
    ("usize_bits", "ℕ", "How many bits a `usize` has on this target."),
    ("limited_to", "limit", "In a `spec`: the function has only these effects."),
    ("no_effects", "Effects", "In a `spec`: no system call, no panic, no allocation."),
    ("any_effects", "Effects", "In a `spec`: anything."),
    ("panics", "Effects", "In a `spec`: it may panic."),
    ("runs_out_of_heap", "Effects", "In a `spec`: it may abort since the heap is full."),
    ("system_calls", "Effects", "In a `spec`: it may make system calls."),
];

struct Out<'r> {
    range: Range,
    client: Client,
    items: Vec<CompletionItem>,
    seen: HashSet<String>,
    /// More typing gives more.
    incomplete: bool,
    /// A `(` already follows the cursor.
    has_parens: bool,
    word: &'r str,
}

impl Out<'_> {
    fn push(&mut self, rank: u8, label: &str, kind: CompletionItemKind, new_text: String, snippet: bool) -> &mut CompletionItem {
        let snippet = snippet && self.client.snippets;
        self.items.push(CompletionItem {
            label: label.to_string(),
            kind: Some(kind),
            sort_text: Some(format!("{rank}{label}")),
            insert_text_format: snippet.then_some(InsertTextFormat::SNIPPET),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit { range: self.range, new_text })),
            ..Default::default()
        });
        self.items.last_mut().unwrap()
    }

    fn plain(&mut self, rank: u8, label: &str, kind: CompletionItemKind) -> Option<&mut CompletionItem> {
        if !self.seen.insert(label.to_string()) {
            return None;
        }
        Some(self.push(rank, label, kind, label.to_string(), false))
    }

    /// Whether the typed letters are in the name in order, as an editor's own filter has it.
    fn matches(&self, name: &str) -> bool {
        let mut rest = name.chars().flat_map(|c| c.to_lowercase());
        self.word.chars().flat_map(|c| c.to_lowercase()).all(|w| rest.any(|c| c == w))
    }

    /// An item of the crate or the library, by the name that it has here.
    fn item(&mut self, rank: u8, name: &str, item: &Item, file: &Path, holder: Option<&str>) {
        if !self.seen.insert(name.to_string()) {
            return;
        }
        let kind = kind_of(item.kind, holder.is_some());
        let is_fn = item.kind == ItemKind::Fn;
        let (mut text, mut snippet) = (name.to_string(), false);
        let mut takes_arguments = false;
        if is_fn && !self.has_parens {
            takes_arguments = params(&item.signature).iter().any(|p| !p.is_self());
            if self.client.snippets && takes_arguments {
                text.push_str("($0)");
                snippet = true;
            } else if !takes_arguments {
                text.push_str("()");
            }
        } else if item.kind == ItemKind::Macro {
            text.push('!');
        }
        let hints = snippet && self.client.parameter_hints;
        let data = json!({ "file": file, "at": item.name_span.start });
        let made = self.push(rank, name, kind, text, snippet);
        if is_fn {
            made.label_details = Some(CompletionItemLabelDetails {
                detail: Some(format!("({})", params(&item.signature).iter().filter(|p| !p.is_self()).map(|p| p.text.clone()).collect::<Vec<_>>().join(", "))),
                description: holder.map(|h| h.to_string()).or_else(|| result(&item.signature)),
            });
            made.detail = Some(item.signature.clone());
        } else {
            made.detail = Some(item.signature.clone()).filter(|s| !s.is_empty());
        }
        if hints && takes_arguments {
            made.command = Some(Command { title: "Show the parameters".into(), command: "editor.action.triggerParameterHints".into(), arguments: None });
        }
        made.data = Some(data);
    }
}

fn kind_of(kind: ItemKind, in_type: bool) -> CompletionItemKind {
    match kind {
        ItemKind::Fn if in_type => CompletionItemKind::METHOD,
        ItemKind::Fn => CompletionItemKind::FUNCTION,
        ItemKind::Struct | ItemKind::Union => CompletionItemKind::STRUCT,
        ItemKind::Enum => CompletionItemKind::ENUM,
        ItemKind::Variant => CompletionItemKind::ENUM_MEMBER,
        ItemKind::Trait => CompletionItemKind::INTERFACE,
        ItemKind::Mod => CompletionItemKind::MODULE,
        ItemKind::Const | ItemKind::Static => CompletionItemKind::CONSTANT,
        ItemKind::TypeAlias => CompletionItemKind::CLASS,
        ItemKind::Field | ItemKind::GhostMember => CompletionItemKind::FIELD,
        ItemKind::Macro => CompletionItemKind::FUNCTION,
        _ => CompletionItemKind::VALUE,
    }
}

fn markdown(text: &str) -> Option<Documentation> {
    (!text.is_empty()).then(|| Documentation::MarkupContent(MarkupContent { kind: MarkupKind::Markdown, value: text.to_string() }))
}

/// `\name` for a sign, at the end of the text. The whole list goes out at once, so that the editor
/// filters it without asking again, and a space takes the choice.
pub fn symbol_items(text: &str, offset: usize) -> Option<Vec<CompletionItem>> {
    let line_start = text[..offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let (start, _) = symbols::prefix_at(&text[line_start..offset])?;
    let idx = LineIndex::new(text);
    let range = idx.range(text, line_start + start, offset);
    let mut out = Vec::new();
    for (n, sign) in SYMBOLS.iter().enumerate() {
        for name in sign.names {
            out.push(CompletionItem {
                label: format!("\\{name}"),
                label_details: Some(CompletionItemLabelDetails { detail: Some(format!("  {}", sign.text)), description: None }),
                kind: Some(CompletionItemKind::TEXT),
                detail: Some(if sign.about.is_empty() { sign.text.to_string() } else { format!("{}  {}", sign.text, sign.about) }),
                // The shorter name first, so that `\to` is chosen before `\top`.
                sort_text: Some(format!("{:02}{n:03}", name.len())),
                filter_text: Some(format!("\\{name}")),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text: sign.text.to_string() })),
                commit_characters: Some(vec![" ".into()]),
                ..Default::default()
            });
        }
    }
    Some(out)
}

pub fn complete(index: &mut Index, req: &Request) -> CompletionResponse {
    let before = &req.text[..req.offset];
    let cursor = Cursor::new(before);
    if matches!(cursor.place, Place::Antt { .. }) {
        if let Some(items) = symbol_items(req.text, req.offset) {
            return CompletionResponse::Array(items);
        }
    }
    let idx = LineIndex::new(req.text);
    let mut out = Out {
        range: idx.range(req.text, cursor.word_start, req.offset),
        client: req.client,
        items: Vec::new(),
        seen: HashSet::new(),
        incomplete: false,
        has_parens: req.text[req.offset..].starts_with('('),
        word: cursor.word(),
    };
    let root = req.krate.and_then(|k| k.rattle_root());
    let root = root.as_deref();
    match &cursor.place {
        Place::Nothing => {}
        Place::Attribute { inner } => attributes(*inner, &mut out),
        Place::Derive => {
            for d in DERIVES {
                out.plain(0, d, CompletionItemKind::INTERFACE);
            }
        }
        Place::Clause { is_async } => clauses(*is_async, &cursor, &mut out),
        Place::ClauseName { word } => {
            let body = if word == "always" { "io { $0 }" } else { "io { ${0:io.old ≡ []} }" };
            let snippet = out.client.snippets;
            let made = out.push(0, "io", CompletionItemKind::KEYWORD, if snippet { body.into() } else { "io".into() }, true);
            made.documentation = markdown("A clause about the system calls that the function makes: `io.old` is those before it, `io.new` those when it returns, `io.log` those so far.");
        }
        Place::Antt { word, about_io } => antt(index, req, &cursor, word, *about_io, &mut out),
        Place::Member { ty } => members(index, req, &cursor, ty.as_deref(), root, &mut out),
        Place::Path(path) => paths(index, req, &cursor, path, root, &mut out),
        Place::Use(path) => uses(index, req, path, root, &mut out),
        Place::Code => code(index, req, &cursor, root, &mut out),
    }
    if out.incomplete {
        CompletionResponse::List(CompletionList { is_incomplete: true, items: out.items })
    } else {
        CompletionResponse::Array(out.items)
    }
}

fn attributes(inner: bool, out: &mut Out) {
    let list = if inner { CRATE_ATTRIBUTES } else { ATTRIBUTES };
    for (i, (name, body, about)) in list.iter().enumerate() {
        let snippet = body.contains('$');
        let text = if snippet && !out.client.snippets { name.to_string() } else { body.to_string() };
        let made = out.push(0, name, CompletionItemKind::PROPERTY, text, snippet);
        made.sort_text = Some(format!("{i:02}"));
        made.documentation = markdown(about);
    }
}

fn clauses(is_async: bool, cursor: &Cursor, out: &mut Out) {
    // `require` and `requires` both have to find them, and so do their first letters.
    for (i, (label, body, about)) in CLAUSES.iter().chain(is_async.then_some(&CANCELED)).enumerate() {
        let word = label.split(' ').next().unwrap();
        let text = if out.client.snippets { format!("{word}{body}") } else { word.to_string() };
        if !out.client.snippets && *label != word {
            continue;
        }
        let made = out.push(0, label, CompletionItemKind::KEYWORD, text, true);
        made.sort_text = Some(format!("{i:02}"));
        made.detail = Some("contract clause".into());
        made.documentation = markdown(about);
    }
    if !cursor.signature().unwrap_or_default().contains(" where ") {
        out.push(1, "where", CompletionItemKind::KEYWORD, "where".into(), false);
    }
}

/// The fields of a type of the crate.
fn fields<'a>(index: &'a Index, files: &'a [(PathBuf, Option<String>)], ty: &str) -> Vec<(&'a Path, &'a Item)> {
    let mut out = Vec::new();
    for (path, _) in files {
        let Some(parsed) = index.peek(path) else { continue };
        for item in parsed.outline.walk() {
            if item.name == ty && matches!(item.kind, ItemKind::Struct | ItemKind::Union) {
                out.extend(item.children.iter().map(|c| (path.as_path(), c)));
            }
        }
    }
    out
}

/// The type of `self.name`, from the crate's own types.
pub fn field_type(index: &Index, files: &[(PathBuf, Option<String>)], ty: &str, name: &str) -> Option<String> {
    let found = fields(index, files, ty).into_iter().find(|(_, f)| f.name == name)?;
    found.1.signature.split_once(':').map(|(_, t)| t.trim().to_string())
}

fn load_all(index: &mut Index, files: &[(PathBuf, Option<String>)]) {
    for (p, t) in files {
        index.load(p, t.as_deref());
    }
}

fn members(index: &mut Index, req: &Request, cursor: &Cursor, ty: Option<&str>, root: Option<&Path>, out: &mut Out) {
    load_all(index, req.files);
    let library = index.library_files(root);
    for f in &library {
        index.load(f, None);
    }
    let index = &*index;
    let ty = match ty.and_then(|t| t.strip_prefix("self.")) {
        Some(field) => cursor.self_type().and_then(|me| field_type(index, req.files, &me, field)),
        None => ty.map(|t| t.to_string()),
    };
    let Some(ty) = ty else {
        // Any method, by name: the crate's, then the library's.
        let mut all: Vec<(u8, &Path, &Item, String)> = Vec::new();
        let crate_files: Vec<PathBuf> = req.files.iter().map(|f| f.0.clone()).collect();
        for (rank, files) in [(0, &crate_files), (1, &library)] {
            for (path, parsed) in index.loaded(files) {
                for holder in parsed.outline.walk().into_iter().filter(|i| matches!(i.kind, ItemKind::Impl | ItemKind::Trait)) {
                    for f in holder.children.iter().filter(|f| f.kind == ItemKind::Fn && takes_self(f) && out.matches(&f.name)) {
                        all.push((rank, path_in(path, &crate_files, &library), f, holder_name(holder)));
                    }
                }
            }
        }
        all.sort_by(|a, b| (a.0, !a.2.has_contract(), &a.2.name).cmp(&(b.0, !b.2.has_contract(), &b.2.name)));
        for (rank, path, item, holder) in all {
            if out.items.len() >= MAX_LIBRARY {
                break;
            }
            out.item(rank, &item.name, item, path, Some(&holder));
        }
        out.incomplete = true;
        return;
    };
    let Some(name) = type_name(&ty) else { return };
    for (path, field) in fields(index, req.files, &name) {
        out.item(0, &field.name, field, path, None);
    }
    let crate_files: Vec<PathBuf> = req.files.iter().map(|f| f.0.clone()).collect();
    let everything: Vec<PathBuf> = crate_files.iter().chain(&library).cloned().collect();
    let mut traits: Vec<String> = Vec::new();
    for (step, target) in views(&ty, &name).into_iter().enumerate() {
        for (path, parsed) in index.loaded(&everything) {
            for holder in parsed.outline.walk().into_iter().filter(|i| i.kind == ItemKind::Impl) {
                if impl_target(&holder.name).as_deref() != Some(target.as_str()) {
                    continue;
                }
                if let Some((of, _)) = holder.name.trim_start_matches("impl ").split_once(" for ") {
                    traits.extend(type_name(of));
                }
                for f in holder.children.iter().filter(|f| f.kind == ItemKind::Fn && takes_self(f)) {
                    if holder.name.contains(" for ") || f.is_pub || crate_files.contains(path) {
                        out.item(1 + step.min(3) as u8, &f.name, f, path, Some(&holder_name(holder)));
                    }
                }
            }
        }
    }
    // The methods of its traits, and of a type parameter's bounds.
    if name == "str" {
        traits.push("StrExt".into());
    }
    let sig = cursor.signature().unwrap_or_default();
    traits.extend(bounds(&sig, &name));
    let wanted: HashSet<&str> = traits.iter().map(|t| t.as_str()).chain([name.as_str()]).collect();
    for (path, parsed) in index.loaded(&everything) {
        for holder in parsed.outline.walk().into_iter().filter(|i| i.kind == ItemKind::Trait && wanted.contains(i.name.as_str())) {
            for f in holder.children.iter().filter(|f| f.kind == ItemKind::Fn && takes_self(f)) {
                out.item(5, &f.name, f, path, Some(&holder.name));
            }
        }
    }
}

/// The path with the life of the list that has it.
fn path_in<'a>(path: &Path, one: &'a [PathBuf], two: &'a [PathBuf]) -> &'a Path {
    one.iter().chain(two).find(|p| p.as_path() == path).map(|p| p.as_path()).unwrap_or(Path::new(""))
}

fn holder_name(holder: &Item) -> String {
    if holder.kind == ItemKind::Trait {
        return holder.name.clone();
    }
    holder.name.trim_start_matches("impl ").split(" where ").next().unwrap_or("").to_string()
}

fn takes_self(item: &Item) -> bool {
    params(&item.signature).first().is_some_and(|p| p.is_self())
}

/// A type and those whose methods it also has: Rattle writes a slice's methods on `RefSlice` and
/// `MutSlice`, and a `str`'s on `RefStr`.
fn views(ty: &str, name: &str) -> Vec<String> {
    let mut out = vec![name.to_string()];
    let writes = !ty.starts_with('&') || ty.contains("mut ");
    if matches!(name, "Vec" | "[") {
        if writes {
            out.push("MutSlice".into());
        }
        out.push("RefSlice".into());
    }
    if matches!(name, "String" | "str") {
        out.push("RefStr".into());
    }
    if name == "PathBuf" || name == "Path" {
        out.push("RefPath".into());
    }
    out
}

/// Whether a value of the type `name` has the methods of an impl for `target`.
pub fn has_methods_of(name: &str, target: &str) -> bool {
    views("&mut ", name).iter().any(|v| v == target)
}

/// The traits that a signature asks of a type parameter: `T: Ord + Copy`, `x: impl Read`.
fn bounds(sig: &str, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, _) in sig.match_indices(&format!("{name}:")) {
        if sig[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let rest = &sig[i + name.len() + 1..];
        let mut depth = 0;
        let end = rest
            .char_indices()
            .find(|(_, c)| {
                match c {
                    '<' | '(' => depth += 1,
                    '>' | ')' => depth -= 1,
                    _ => {}
                }
                depth < 0 || (depth == 0 && matches!(c, ',' | '{'))
            })
            .map(|(k, _)| k)
            .unwrap_or(rest.len());
        out.extend(rest[..end].split('+').filter_map(type_name));
    }
    out
}

fn is_public(item: &Item) -> bool {
    item.is_pub && !item.signature.starts_with("pub(")
}

/// What stands after `Type::` or `module::`.
fn paths(index: &mut Index, req: &Request, cursor: &Cursor, path: &[String], root: Option<&Path>, out: &mut Out) {
    let Some(last) = path.last() else { return };
    let last = if last == "Self" { cursor.self_type().unwrap_or_default() } else { last.clone() };
    load_all(index, req.files);
    let library = index.library_files(root);
    for f in &library {
        index.load(f, None);
    }
    // A module of the library, by its whole path or by a name that the file imports.
    let module = library_module(index, req, path, root);
    if let Some(module) = module {
        export_items(index, &module, root, out);
        if !out.items.is_empty() {
            return;
        }
    }
    let index = &*index;
    let crate_files: Vec<PathBuf> = req.files.iter().map(|f| f.0.clone()).collect();
    for (rank, files) in [(0, &crate_files), (1, &library)] {
        for (file, parsed) in index.loaded(files) {
            for holder in parsed.outline.walk() {
                let own = rank == 0;
                match holder.kind {
                    ItemKind::Enum if holder.name == last => {
                        for v in &holder.children {
                            out.item(0, &v.name, v, file, None);
                        }
                    }
                    ItemKind::Impl if impl_target(&holder.name).as_deref() == Some(last.as_str()) => {
                        let of_trait = holder.name.contains(" for ");
                        for c in holder.children.iter().filter(|c| matches!(c.kind, ItemKind::Fn | ItemKind::Const) && (own || of_trait || c.is_pub)) {
                            let rank = rank * 2 + 1 + (c.kind == ItemKind::Fn && takes_self(c)) as u8;
                            out.item(rank, &c.name, c, file, Some(&holder_name(holder)));
                        }
                    }
                    ItemKind::Trait if holder.name == last => {
                        for c in holder.children.iter().filter(|c| c.kind == ItemKind::Fn) {
                            out.item(3, &c.name, c, file, Some(&holder.name));
                        }
                    }
                    ItemKind::Mod if own && holder.name == last => {
                        for c in holder.children.iter().filter(|c| c.is_pub) {
                            out.item(0, &c.name, c, file, None);
                        }
                    }
                    _ => {}
                }
            }
            // The crate's module in a file of its own.
            let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let is_module = stem == last || (stem == "mod" && file.parent().and_then(|p| p.file_name()).is_some_and(|n| n == last.as_str()));
            let is_root = last == "crate" && req.krate.is_some_and(|k| k.root_file == *file);
            if rank == 0 && (is_module || is_root) {
                for c in parsed.outline.items.iter().filter(|c| (is_root || c.is_pub) && offered(c.kind)) {
                    out.item(0, &c.name, c, file, None);
                }
            }
        }
    }
}

fn offered(kind: ItemKind) -> bool {
    !matches!(kind, ItemKind::Impl | ItemKind::Use | ItemKind::GhostUse | ItemKind::GhostMember | ItemKind::ExternBlock | ItemKind::ExternCrate)
}

/// The library's module that this path names in this file, if any.
fn library_module(index: &mut Index, req: &Request, path: &[String], root: Option<&Path>) -> Option<String> {
    let mut path = path.to_vec();
    if !STD_CRATES.contains(&path[0].as_str()) {
        // `io::`, after `use std::io;` or `use std::io::{self, ..};`.
        let parsed = index.load(req.path, Some(req.text))?;
        let uses: Vec<String> = parsed.outline.items.iter().filter(|i| i.kind == ItemKind::Use).map(|i| i.name.clone()).collect();
        let import = uses.iter().flat_map(|u| rattlekit_core::stdlib::imports(u)).find(|i| i.name.as_deref() == Some(path[0].as_str()))?;
        path.splice(0..1, import.path.into_iter().filter(|p| !p.is_empty()));
    }
    let joined = path.join("::");
    index.library_modules(root).contains(&joined).then_some(joined)
}

fn export_items(index: &mut Index, module: &str, root: Option<&Path>, out: &mut Out) {
    let exports = index.library_modules(root).exports(module);
    for e in exports {
        let Some(item) = index.peek(&e.file).and_then(|p| p.outline.walk().into_iter().find(|i| i.name_span.start == e.offset && i.name_span.end > i.name_span.start)) else { continue };
        out.item(if e.kind == ItemKind::Mod { 1 } else { 0 }, &e.name, item, &e.file, None);
    }
}

fn uses(index: &mut Index, req: &Request, path: &[String], root: Option<&Path>, out: &mut Out) {
    // A `use` names an item; it doesn't call it.
    out.has_parens = true;
    if path.is_empty() {
        for (name, about) in [("std", "Rattle's standard library"), ("core", "the part of it with no heap"), ("crate", "this crate"), ("self", "this module"), ("super", "the module around this one")] {
            if let Some(made) = out.plain(0, name, CompletionItemKind::MODULE) {
                made.detail = Some(about.into());
            }
        }
        let deps: Vec<String> = req.krate.map(|k| k.rule.deps.iter().filter_map(|d| d.rsplit([':', '/']).next().map(|s| s.to_string())).collect()).unwrap_or_default();
        for d in deps {
            out.plain(1, &d, CompletionItemKind::MODULE);
        }
        return;
    }
    if path[0] == "crate" || path[0] == "self" || path[0] == "super" {
        load_all(index, req.files);
        let last = path.last().unwrap().clone();
        let index = &*index;
        for (file, _) in req.files {
            let Some(parsed) = index.peek(file) else { continue };
            let is_root = last == "crate" && req.krate.is_some_and(|k| k.root_file == *file);
            let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if is_root || stem == last || (last == "self" && file == req.path) {
                for c in parsed.outline.items.iter().filter(|c| offered(c.kind)) {
                    out.item(0, &c.name, c, file, None);
                }
            }
        }
        return;
    }
    let module = path.join("::");
    if index.library_modules(root).contains(&module) {
        export_items(index, &module, root, out);
        for i in &mut out.items {
            // A macro is imported by its bare name.
            if let Some(CompletionTextEdit::Edit(e)) = &mut i.text_edit {
                e.new_text = i.label.clone();
            }
        }
    }
}

fn code(index: &mut Index, req: &Request, cursor: &Cursor, root: Option<&Path>, out: &mut Out) {
    for (name, ty) in cursor.locals() {
        if let Some(made) = out.plain(0, &name, CompletionItemKind::VARIABLE) {
            made.detail = ty;
        }
    }
    for p in cursor.params() {
        if let Some(made) = out.plain(0, &p.name, CompletionItemKind::VARIABLE) {
            made.detail = Some(p.text);
        }
    }
    load_all(index, req.files);
    {
        let index = &*index;
        for (n, (file, _)) in req.files.iter().enumerate() {
            let Some(parsed) = index.peek(file) else { continue };
            for item in parsed.outline.items.iter().filter(|i| offered(i.kind) && !i.name.is_empty()) {
                if n == 0 || is_public(item) || item.is_pub {
                    out.item(1 + (n > 0) as u8, &item.name, item, file, None);
                }
            }
        }
        // Imports of this file.
        if let Some(parsed) = index.peek(req.path) {
            for u in parsed.outline.items.iter().filter(|i| i.kind == ItemKind::Use) {
                for import in rattlekit_core::stdlib::imports(&u.name) {
                    if let Some(name) = import.name.filter(|n| n != "_") {
                        if let Some(made) = out.plain(2, &name, CompletionItemKind::REFERENCE) {
                            made.detail = Some(import.path.join("::"));
                        }
                    }
                }
            }
        }
    }
    for prelude in ["std::prelude", "std::prelude::unconfined", "core::prelude"] {
        let exports = index.library_modules(root).exports(prelude);
        for e in exports {
            let Some(item) = index.peek(&e.file).and_then(|p| p.outline.walk().into_iter().find(|i| i.name_span.start == e.offset && i.name_span.end > i.name_span.start)) else { continue };
            out.item(3, &e.name, item, &e.file, None);
        }
    }
    let snippets = out.client.snippets;
    if out.seen.insert("prove!".into()) {
        let made = out.push(3, "prove!", CompletionItemKind::KEYWORD, if snippets { "prove! { ${0} };".into() } else { "prove!".into() }, true);
        made.documentation = markdown("States a fact that is proved here once, for the goals after it, as `known.prove`. It is never run.");
    }
    for p in PRIMITIVES {
        out.plain(4, p, CompletionItemKind::KEYWORD);
    }
    for k in KEYWORDS {
        out.plain(5, k, CompletionItemKind::KEYWORD);
    }
}

/// The names that a clause sees.
fn antt(index: &mut Index, req: &Request, cursor: &Cursor, word: &str, about_io: bool, out: &mut Out) {
    let head = &cursor.before[..cursor.word_start];
    if let Some(path) = head.strip_suffix('.') {
        let name: String = path.chars().rev().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '»' | '«')).collect::<Vec<_>>().into_iter().rev().collect();
        antt_member(index, req, cursor, &name, out);
        return;
    }
    if word.is_empty() {
        return;
    }
    for p in cursor.params() {
        let Some(made) = out.plain(0, &p.name, CompletionItemKind::VARIABLE) else { continue };
        made.detail = Some(p.text.clone());
        made.documentation = markdown(match (p.ty.starts_with('&'), p.ty.contains("&mut")) {
            (_, true) => "A `&mut`: write `.old` for its value at the call, `.new` for its value when the borrow ends.",
            (true, _) => "A `&`: write `.now` for the value that it points to.",
            _ => "",
        });
    }
    if word == "ensures" {
        let ty = cursor.signature().and_then(|s| result(&s));
        if let Some(made) = out.plain(0, "result", CompletionItemKind::VARIABLE) {
            made.detail = ty;
            made.documentation = markdown("What the function returns.");
        }
    }
    if about_io || word == "always" {
        out.plain(0, "io", CompletionItemKind::VARIABLE);
    }
    if word == "ghost" {
        // An invariant names the type's fields.
        load_all(index, req.files);
        if let Some(me) = cursor.self_type() {
            for (path, f) in fields(index, req.files, &me) {
                out.item(0, &f.name, f, path, None);
            }
        }
    }
    for (name, about) in [("specs", "This crate's `specs/` folder: `specs.Name`."), ("types", "The compiler's definitions for this crate's types and constants: `types.LIMIT`.")] {
        if let Some(made) = out.plain(1, name, CompletionItemKind::MODULE) {
            made.documentation = markdown(about);
        }
    }
    // Names that `ghost { from .. use .. };` brings.
    if let Some(parsed) = index.load(req.path, Some(req.text)) {
        for g in parsed.outline.items.iter().filter(|i| i.kind == ItemKind::GhostUse) {
            for (name, from) in ghost_names(&g.name) {
                if let Some(made) = out.plain(1, &name, CompletionItemKind::REFERENCE) {
                    made.detail = Some(format!("from {from}"));
                }
            }
        }
    }
    for (name, ty, about) in PRELUDE {
        if let Some(made) = out.plain(2, name, CompletionItemKind::FUNCTION) {
            made.detail = Some(ty.to_string());
            made.documentation = markdown(about);
        }
    }
}

/// `from native.List use get_elem? as at, set` gives `at` and `set`.
fn ghost_names(text: &str) -> Vec<(String, String)> {
    let Some((from, names)) = text.strip_prefix("from ").and_then(|t| t.split_once(" use ")) else { return Vec::new() };
    names
        .split(',')
        .filter_map(|n| n.split(" as ").last())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty() && !n.contains('◌') && n != "*")
        .map(|n| (n, from.trim().to_string()))
        .collect()
}

fn antt_member(index: &mut Index, req: &Request, cursor: &Cursor, name: &str, out: &mut Out) {
    let views = |out: &mut Out, list: &[(&str, &str)]| {
        for (n, about) in list {
            if let Some(made) = out.plain(0, n, CompletionItemKind::FIELD) {
                made.detail = Some(about.to_string());
            }
        }
    };
    match name {
        "" => {}
        "io" => views(out, &[("old", "the calls before this function"), ("new", "the calls when it returns"), ("log", "the calls so far, in `always io`")]),
        "specs" => {
            for (n, line) in req.krate.map(spec_names).unwrap_or_default() {
                if let Some(made) = out.plain(0, &n, CompletionItemKind::FUNCTION) {
                    made.detail = Some(line);
                }
            }
        }
        "types" => {
            load_all(index, req.files);
            let index = &*index;
            for (file, _) in req.files {
                let Some(parsed) = index.peek(file) else { continue };
                for i in parsed.outline.items.iter().filter(|i| matches!(i.kind, ItemKind::Struct | ItemKind::Enum | ItemKind::Union | ItemKind::Const | ItemKind::Static)) {
                    out.item(0, &i.name, i, file, None);
                }
            }
        }
        _ => {
            let ty = if name == "result" { cursor.signature().and_then(|s| result(&s)) } else { cursor.type_of(name) };
            let Some(ty) = ty else { return };
            if ty.starts_with("&mut") || ty.starts_with("&pin mut") {
                views(out, &[("old", "its value at the call"), ("new", "its value when the borrow ends")]);
            } else if ty.starts_with('&') {
                views(out, &[("now", "the value that it points to")]);
            } else if let Some(t) = type_name(&ty) {
                load_all(index, req.files);
                for (path, f) in fields(index, req.files, &t) {
                    out.item(0, &f.name, f, path, None);
                }
            }
        }
    }
}

/// The names that a clause can write after `specs.`: those of `specs/Lib.antt`, and of the files
/// that it brings in with `pub from FILE use ..`.
pub fn spec_names(krate: &Crate) -> Vec<(String, String)> {
    let dir = krate.package.join("specs");
    let Ok(lib) = std::fs::read_to_string(dir.join("Lib.antt")) else { return Vec::new() };
    let mut out = declared(&lib);
    let joined = lib.replace("\n    ", " ");
    for line in joined.lines() {
        let Some(rest) = line.strip_prefix("pub from ") else { continue };
        let Some((from, names)) = rest.split_once(" use ") else { continue };
        let from = from.trim();
        let from = from.strip_prefix(&format!("Rattle.{}.specs.", krate.rule.name)).unwrap_or(from);
        if names.trim() == "*" {
            let file = from.split('.').fold(dir.clone(), |d, p| d.join(p)).with_extension("antt");
            out.extend(std::fs::read_to_string(file).map(|t| declared(&t)).unwrap_or_default());
        } else {
            out.extend(ghost_names(&format!("from {from} use {names}")).into_iter().map(|(n, f)| (n, format!("from {f}"))));
        }
    }
    let mut seen = HashMap::new();
    out.retain(|(n, _)| seen.insert(n.clone(), ()).is_none());
    out
}

/// The `pub` definitions of an AnTT file, each with its signature's line.
fn declared(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace().peekable();
        if line.starts_with(char::is_whitespace) || !line.split_whitespace().take(2).any(|w| w == "pub") {
            continue;
        }
        while words.peek().is_some_and(|w| matches!(*w, "pub" | "abbrev" | "unfoldable" | "data" | "record" | "opaque")) {
            words.next();
        }
        let Some(name) = words.next() else { continue };
        if matches!(name, "from" | "use" | "mod" | "ruleset" | "infix" | "instance") || name.contains('◌') {
            continue;
        }
        out.push((name.to_string(), line.trim().trim_start_matches("abbrev ").trim_start_matches("pub ").to_string()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_specs() {
        let text = "from std.Bool use cond\n\nabbrev pub larger : ℕ → ℕ → ℕ\nlarger x y = cond (ltb x y) y x\npub data Tree : Type 0 where\nhidden : ℕ\npub ◌⊕◌ : ℕ";
        let names: Vec<String> = declared(text).into_iter().map(|d| d.0).collect();
        assert_eq!(names, ["larger", "Tree"]);
        assert_eq!(declared(text)[0].1, "larger : ℕ → ℕ → ℕ");
        assert_eq!(ghost_names("from native.List use get_elem? as at, set, ◌+◌"), [("at".to_string(), "native.List".to_string()), ("set".into(), "native.List".into())]);
    }

    #[test]
    fn reads_bounds() {
        assert_eq!(bounds("fn f<T: Ord + Copy, F: Fn(u8) -> u8>(x: T)", "T"), ["Ord", "Copy"]);
        assert_eq!(bounds("fn f(x: T) where T: Read, U: Write", "T"), ["Read"]);
    }

    #[test]
    fn symbols_replace_from_the_backslash() {
        let text = "x\n  ensures { result \\t";
        let items = symbol_items(text, text.len()).unwrap();
        let to = items.iter().find(|i| i.label == "\\to").unwrap();
        let Some(CompletionTextEdit::Edit(e)) = &to.text_edit else { panic!() };
        assert_eq!(e.new_text, "→");
        assert_eq!((e.range.start.character, e.range.end.character), (19, 21));
        let top = items.iter().find(|i| i.label == "\\top").unwrap();
        assert!(to.sort_text < top.sort_text);
        assert!(symbol_items("a b", 3).is_none());
    }
}
