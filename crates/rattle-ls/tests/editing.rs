//! What rattle-ls does with no Rattle toolchain: completions, signature help, `\name` input, hover
//! on the library from the snapshot, and one message about proofs. None of this needs Rattle.

mod common;

use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

use common::*;
use serde_json::{json, Value};

const BUILD: &str = "load(\"@rattle//bazel:rules.bzl\", \"rattle_binary\")\nrattle_binary(name = \"shop\", deps = [\"@rattle//library/std\"])\n";

const SHOP: &str = "#![total]

mod stock;
use std::collections::BTreeMap;

pub const LIMIT: u32 = 100;

/// A price list.
#[derive(Drop)]
pub struct Shop { prices: Vec<u32>, open: bool }

pub enum Order { Empty, Items(u32) }

/// Finds a price.
#[total]
pub fn find_price(shop: &Shop, item: usize) -> Option<u32>
    requires known { item < length shop.now.prices }
    ensures { result ≢ None }
{
    None
}

impl Shop {
    pub fn add(&mut self, price: u32, count: u32) -> usize { 0 }
}
";

/// A crate in a Bazel module of its own, with no Rattle checkout to be found.
struct Shop {
    dir: PathBuf,
    _clean: RemoveOnDrop,
}

impl Shop {
    fn new(tag: &str) -> Shop {
        let dir = std::env::temp_dir().join(format!("rattlekit-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("specs")).unwrap();
        std::fs::create_dir_all(dir.join("proofs")).unwrap();
        std::fs::write(dir.join("MODULE.bazel"), "module(name = \"shop\")\nbazel_dep(name = \"rattle\")\n").unwrap();
        std::fs::write(dir.join("BUILD.bazel"), BUILD).unwrap();
        std::fs::write(dir.join("src/main.rt"), SHOP).unwrap();
        std::fs::write(dir.join("src/stock.rt"), "pub fn count_items(shelf: u32) -> u32 { shelf }\nfn hidden() {}\n").unwrap();
        std::fs::write(dir.join("specs/Lib.antt"), "from Prim.Native.Nat use ℕ\npub from Prices use *\n\nabbrev pub larger : ℕ → ℕ → ℕ\nlarger x y = x\n").unwrap();
        std::fs::write(dir.join("specs/Prices.antt"), "abbrev pub IsFair : ℕ → Type 0\nIsFair x = x < 9\n").unwrap();
        std::fs::write(dir.join("proofs/Lib.antt"), "-- proofs\n").unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        Shop { _clean: RemoveOnDrop(dir.clone()), dir }
    }
    fn main(&self) -> PathBuf {
        self.dir.join("src/main.rt")
    }
}

/// Opens `SHOP` followed by `tail`, whose `|` is the cursor, and asks for completions there.
fn complete_at(lsp: &mut Lsp, file: &Path, tail: &str, trigger: Option<&str>) -> Vec<Value> {
    let (text, position) = place(tail);
    let u = uri(file);
    lsp.open(&u, &text);
    let context = match trigger {
        Some(t) => json!({"triggerKind": 2, "triggerCharacter": t}),
        None => json!({"triggerKind": 1}),
    };
    let r = lsp.request("textDocument/completion", json!({"textDocument": {"uri": u}, "position": position, "context": context}));
    let items = r.get("items").cloned().unwrap_or(r);
    items.as_array().cloned().unwrap_or_default()
}

fn place(tail: &str) -> (String, Value) {
    let at = tail.find('|').unwrap();
    let before = format!("{SHOP}{}", &tail[..at]);
    let line = before.matches('\n').count();
    let character = before.rsplit('\n').next().unwrap().encode_utf16().count();
    (format!("{before}{}", &tail[at + 1..]), json!({"line": line, "character": character}))
}

fn labels(items: &[Value]) -> Vec<&str> {
    items.iter().map(|i| i["label"].as_str().unwrap()).collect()
}

fn item<'a>(items: &'a [Value], label: &str) -> &'a Value {
    items.iter().find(|i| i["label"] == label).unwrap_or_else(|| panic!("no {label} in {:?}", labels(items)))
}

#[test]
fn completions_of_the_crate_and_the_library() {
    let shop = Shop::new("complete");
    let file = shop.main();
    let mut lsp = Lsp::start();
    lsp.init(&shop.dir);

    // Clauses, where a function's clauses go.
    let c = complete_at(&mut lsp, &file, "pub fn sell(shop: &mut Shop, item: usize) -> u32\n    req|", None);
    assert_eq!(item(&c, "requires")["textEdit"]["newText"], "requires { ${0} }");
    for want in ["requires NAME", "requires*", "ensures", "ensures io", "always io", "total_if", "panics_only_if", "spec", "ghost", "where"] {
        item(&c, want);
    }
    assert!(!labels(&c).contains(&"canceled"), "only an async fn can be canceled");
    assert!(!labels(&c).contains(&"find_price"));

    // Attributes.
    let c = complete_at(&mut lsp, &file, "#[|]", Some("["));
    assert!(item(&c, "total")["documentation"]["value"].as_str().unwrap().contains("doesn't panic, and it ends"));
    let c = complete_at(&mut lsp, &file, "#[derive(|)]", None);
    assert!(labels(&c).contains(&"Drop"));

    // Crate items, the prelude and locals.
    let body = "fn main() { let total_price = 1; for unit in x { | } }";
    let c = complete_at(&mut lsp, &file, body, None);
    for want in ["total_price", "unit", "find_price", "Shop", "LIMIT", "stock", "BTreeMap", "Vec", "Option", "println", "prove!", "u32", "match"] {
        item(&c, want);
    }
    assert_eq!(item(&c, "find_price")["textEdit"]["newText"], "find_price($0)");
    assert_eq!(item(&c, "find_price")["command"]["command"], "editor.action.triggerParameterHints");
    // Resolving gives the contract.
    let full = lsp.request("completionItem/resolve", item(&c, "find_price").clone());
    let docs = full["documentation"]["value"].as_str().unwrap();
    assert!(docs.contains("requires known { item < length shop.now.prices }") && docs.contains("Finds a price."), "{docs}");

    // The library, from the snapshot: a type's methods, a path, a `use`.
    let c = complete_at(&mut lsp, &file, "fn f(v: &mut Vec<u8>) { v.| }", Some("."));
    assert!(item(&c, "push")["detail"].as_str().unwrap().contains("fn push(&mut self, value: T)"));
    item(&c, "len");
    let full = lsp.request("completionItem/resolve", item(&c, "push").clone());
    assert!(full["documentation"]["value"].as_str().unwrap().contains("self.new ≡ self.old ++ [ value ]"));
    let c = complete_at(&mut lsp, &file, "fn f() { Vec::| }", Some(":"));
    item(&c, "new");
    item(&c, "with_capacity");
    let c = complete_at(&mut lsp, &file, "use std::collections::|", Some(":"));
    assert!(labels(&c).contains(&"HashMap") && labels(&c).contains(&"BTreeMap"), "{:?}", labels(&c));
    let c = complete_at(&mut lsp, &file, "fn f() { let o = Order::| }", Some(":"));
    assert_eq!(labels(&c), ["Empty", "Items"]);
    let c = complete_at(&mut lsp, &file, "fn f() { stock::| }", Some(":"));
    assert_eq!(labels(&c), ["count_items"]);

    // Fields and methods of the crate's own type, also through `self.field`.
    let c = complete_at(&mut lsp, &file, "impl Shop { fn g(&self) { self.| } }", Some("."));
    for want in ["prices", "open", "add"] {
        item(&c, want);
    }
    let c = complete_at(&mut lsp, &file, "impl Shop { fn g(&mut self) { self.prices.| } }", Some("."));
    item(&c, "push");

    // Nothing in strings, comments, names that are being made, or after a `:` or `[` of another kind.
    for (tail, trigger) in [("fn f() { \"a.|\" }", Some(".")), ("// a.|", None), ("fn |", None), ("fn f() { let x:|", Some(":")), ("fn f() { a[|", Some("["))] {
        assert!(complete_at(&mut lsp, &file, tail, trigger).is_empty(), "{tail}");
    }
}

#[test]
fn completions_in_a_clause() {
    let shop = Shop::new("clause");
    let file = shop.main();
    let mut lsp = Lsp::start();
    lsp.init(&shop.dir);
    let sig = "ghost { from native.List use get_elem? as item_at };\npub fn sell(shop: &mut Shop, items: &[u8], n: u32) -> u32\n";
    let c = complete_at(&mut lsp, &file, &format!("{sig}    ensures {{ | }}"), None);
    for want in ["shop", "items", "n", "result", "specs", "types", "item_at", "length", "Some"] {
        item(&c, want);
    }
    let c = complete_at(&mut lsp, &file, &format!("{sig}    requires {{ | }}"), None);
    assert!(!labels(&c).contains(&"result"), "a requires has no result");
    for (after, want) in [("shop.", vec!["old", "new"]), ("items.", vec!["now"]), ("specs.", vec!["larger", "IsFair"]), ("types.", vec!["LIMIT", "Shop", "Order"])] {
        let c = complete_at(&mut lsp, &file, &format!("{sig}    requires {{ {after}| }}"), Some("."));
        assert_eq!(labels(&c), want, "{after}");
    }

    // `\to` gives →, in a clause only.
    let c = complete_at(&mut lsp, &file, &format!("{sig}    requires {{ n ≤ 3 \\t| }}"), Some("\\"));
    let to = item(&c, "\\to");
    assert_eq!(to["textEdit"]["newText"], "→");
    assert_eq!(to["commitCharacters"], json!([" "]));
    let range = &to["textEdit"]["range"];
    assert_eq!(range["end"]["character"].as_u64().unwrap() - range["start"]["character"].as_u64().unwrap(), 2);
    assert!(complete_at(&mut lsp, &file, "fn f() { let a = '\\|", Some("\\")).is_empty());

    // The same for a name that was typed before any list opened; never in Rust's own strings.
    for (tail, want) in [("fn f(n: u8)\n    requires { n \\<=| 3 } {}", Some("≤")), ("fn f() { let a = \"\\to|\"; }", None), ("fn f(n: u8)\n    requires { \\nequi| } {}", None)] {
        let (text, position) = place(tail);
        let u = uri(&file);
        lsp.open(&u, &text);
        let r = lsp.request("rattle/sign", json!({"uri": u, "position": position}));
        assert_eq!(r["text"].as_str(), want, "{tail}: {r}");
        if want.is_some() {
            assert_eq!(r["typed"], "\\<=");
        }
    }

    // An AnTT file gets signs, and nothing else.
    let proofs = shop.dir.join("proofs/Lib.antt");
    let u = uri(&proofs);
    lsp.notify("textDocument/didOpen", json!({"textDocument": {"uri": u, "languageId": "antt", "version": 1, "text": "f : ℕ \\-> ℕ\n"}}));
    let ask = |character: u64| json!({"textDocument": {"uri": u}, "position": {"line": 0, "character": character}, "context": {"triggerKind": 2, "triggerCharacter": "\\"}});
    let c = lsp.request("textDocument/completion", ask(9));
    assert_eq!(item(c.as_array().unwrap(), "\\->")["textEdit"]["newText"], "→");
    assert!(lsp.request("textDocument/completion", ask(5)).is_null());
    assert!(lsp.request("textDocument/hover", json!({"textDocument": {"uri": u}, "position": {"line": 0, "character": 0}})).is_null());
}

#[test]
fn signature_help_shows_the_contract() {
    let shop = Shop::new("signature");
    let file = shop.main();
    let u = uri(&file);
    let mut lsp = Lsp::start();
    lsp.init(&shop.dir);
    let mut help = |tail: &str| {
        let (text, position) = place(tail);
        lsp.open(&u, &text);
        lsp.request("textDocument/signatureHelp", json!({"textDocument": {"uri": u}, "position": position}))
    };
    let h = help("fn main() { find_price(&shop, | }");
    let s = &h["signatures"][0];
    assert_eq!(s["label"], "pub fn find_price(shop: &Shop, item: usize) -> Option<u32>");
    assert_eq!(h["activeParameter"], 1);
    let label = s["parameters"][1]["label"].clone();
    let (a, b) = (label[0].as_u64().unwrap() as usize, label[1].as_u64().unwrap() as usize);
    assert_eq!(&s["label"].as_str().unwrap()[a..b], "item: usize");
    assert!(s["documentation"]["value"].as_str().unwrap().contains("requires known { item < length shop.now.prices }"));
    // A method: `self` is no parameter of the call.
    let h = help("fn main() { let mut shop = Shop { open: true }; shop.add(|) }");
    assert_eq!(h["signatures"][0]["parameters"].as_array().unwrap().len(), 2);
    assert_eq!(h["activeParameter"], 0);
    // The library's.
    let h = help("fn f(v: &mut Vec<u8>) { v.push(|) }");
    assert_eq!(h["signatures"].as_array().unwrap().len(), 1, "{h:#}");
    assert!(h["signatures"][0]["documentation"]["value"].as_str().unwrap().contains("self.new ≡ self.old ++ [ value ]"));
    assert!(help("fn main() { | }").is_null());
}

/// Every message that the server showed, by its type.
fn shown(lsp: &mut Lsp) -> Vec<String> {
    lsp.wait_quiet();
    lsp.seen.iter().filter(|v| v["method"] == "window/showMessage").map(|v| v["params"]["message"].as_str().unwrap().to_string()).collect()
}

/// On a Mac or on Windows: all that needs no compiler works, proofs say why they can't run in one
/// message, however often a file is saved, and nothing is started.
#[test]
fn one_message_where_proofs_cannot_run() {
    for (platform, word) in [("macos-aarch64", "this is macOS"), ("windows-x86_64", "WSL"), ("linux-aarch64", "this is ARM64 Linux")] {
        let shop = Shop::new(platform);
        let file = shop.main();
        let u = uri(&file);
        let mut lsp = Lsp::start_with(&[("RATTLE_LS_PLATFORM", platform)]);
        lsp.init(&shop.dir);
        lsp.open(&u, SHOP);
        // Hover over the library's Vec::push, from the snapshot.
        let text = format!("{SHOP}fn f(v: &mut Vec<u8>) {{ v.push(1) }}\n");
        lsp.change(&u, 2, &text);
        let line = text.lines().count() - 1;
        let hover = lsp.request("textDocument/hover", json!({"textDocument": {"uri": u}, "position": {"line": line, "character": 28}}));
        let md = hover["contents"]["value"].as_str().unwrap_or_default();
        assert!(md.contains("self.new ≡ self.old ++ [ value ]") && md.contains("rattlekit's copy of Rattle's library"), "{md}");
        let def = lsp.request("textDocument/definition", json!({"textDocument": {"uri": u}, "position": {"line": 9, "character": 13}}));
        assert_eq!(def[0]["range"]["start"], json!({"line": 9, "character": 11}));
        assert!(lsp.request("textDocument/codeLens", json!({"textDocument": {"uri": u}})).is_null(), "no lens offers a proof");
        for _ in 0..3 {
            lsp.save(&u);
        }
        assert_eq!(lsp.request("rattle/prove", json!({"uri": u})), json!(false));
        let messages = shown(&mut lsp);
        assert_eq!(messages.len(), 1, "{messages:#?}");
        assert!(messages[0].contains("only on x86-64 Linux") && messages[0].contains(word), "{}", messages[0]);
        let states: Vec<&str> = lsp.seen.iter().filter(|v| v["method"] == "rattle/status").map(|v| v["params"]["state"].as_str().unwrap()).collect();
        assert_eq!(states, ["unavailable"; 4]);
        assert!(!lsp.seen.iter().any(|v| v["method"] == "window/logMessage" && v["params"]["message"].as_str().unwrap().contains("bazel ")));
        // Formatting needs a Rattle program too. It changes nothing, and says so once.
        for _ in 0..2 {
            let r = lsp.request("textDocument/formatting", json!({"textDocument": {"uri": u}, "options": {"tabSize": 4, "insertSpaces": true}}));
            assert!(r.is_null());
        }
        assert_eq!(shown(&mut lsp).len(), 2);
    }
}

/// On the right computer with no Bazel, or in a file with no crate: one message for each trouble.
#[test]
fn one_message_for_each_missing_part() {
    let shop = Shop::new("nobazel");
    let u = uri(&shop.main());
    let mut lsp = Lsp::start_with(&[("RATTLE_LS_PLATFORM", "linux-x86_64")]);
    lsp.request("initialize", json!({"processId": null, "rootUri": null, "capabilities": {}, "initializationOptions": {"bazel": "no-such-bazel"}}));
    lsp.notify("initialized", json!({}));
    lsp.open(&u, SHOP);
    for _ in 0..3 {
        lsp.save(&u);
    }
    let messages = shown(&mut lsp);
    assert_eq!(messages.len(), 1, "{messages:#?}");
    assert!(messages[0].contains("`no-such-bazel` was not found"));

    let lone = std::env::temp_dir().join(format!("rattlekit-lone-{}.rt", std::process::id()));
    std::fs::write(&lone, "fn f() {}\n").unwrap();
    let u = uri(&lone);
    lsp.open(&u, "fn f() {}\n");
    lsp.seen.clear();
    lsp.save(&u);
    assert!(shown(&mut lsp).is_empty(), "a save of a lone file says nothing");
    lsp.request("rattle/prove", json!({"uri": u}));
    let messages = shown(&mut lsp);
    std::fs::remove_file(&lone).unwrap();
    assert!(messages.len() == 1 && messages[0].contains("no Bazel package"), "{messages:#?}");
}

/// A second save stops the first one's proof. If that proof was waiting for the client to answer
/// `workspace/codeLens/refresh`, the late answer used to bring the server down (tower-lsp panics on
/// an answer that nobody waits for).
#[cfg(unix)]
#[test]
fn a_new_proof_while_the_client_owes_an_answer() {
    use std::os::unix::fs::PermissionsExt;
    let shop = Shop::new("restart");
    let slow = shop.dir.join("slow-bazel");
    std::fs::write(&slow, "#!/bin/sh\nexec sleep 20\n").unwrap();
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
    let u = uri(&shop.main());
    let mut lsp = Lsp::start_with(&[("RATTLE_LS_PLATFORM", "linux-x86_64")]);
    lsp.request("initialize", json!({"processId": null, "rootUri": null, "capabilities": {}, "initializationOptions": {"bazel": slow}}));
    lsp.notify("initialized", json!({}));
    lsp.open(&u, SHOP);
    let mut owed = Vec::new();
    for _ in 0..3 {
        lsp.save(&u);
        let refresh = loop {
            let v = lsp.rx.recv_timeout(Duration::from_secs(10)).expect("a refresh");
            if v["method"] == "workspace/codeLens/refresh" {
                break v["id"].clone();
            }
        };
        owed.push(refresh);
    }
    for id in owed {
        lsp.send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
    }
    lsp.wait_quiet();
    let symbols = lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": u}}));
    assert!(!symbols.as_array().unwrap().is_empty(), "the server is still there");
}

/// `NAME.dev` is a script that runs the prover as a child. Stopping a proof has to stop that child
/// too: it holds the lock that the next proof waits for.
#[cfg(unix)]
#[test]
fn a_new_proof_stops_all_of_the_old_one() {
    let shop = Shop::new("orphan");
    let bazel = stand_in_bazel(&shop.dir, "shop", "shop passes its trial. Only a build checks the rest, and gives a verdict.\n", true, 1.0);
    let u = uri(&shop.main());
    let mut lsp = Lsp::start_with(&[("RATTLE_LS_PLATFORM", "linux-x86_64")]);
    lsp.init_with(&shop.dir, json!({"bazel": bazel}));
    lsp.open(&u, SHOP);
    for _ in 0..3 {
        lsp.save(&u);
        std::thread::sleep(Duration::from_millis(400));
    }
    // It passes, but this Bazel can't show the options that it was checked with.
    assert_eq!(lsp.proof_done()["params"]["state"], "partly");
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(lines_of(&shop.dir.join("ended")), 1, "only the last run may end");
    assert!(lsp.lenses(&u).iter().all(|l| l.1 == "▶ prove"));
}

/// Two worktrees of one project have the same labels. Each has its own goals.
#[cfg(unix)]
#[test]
fn two_folders_with_the_same_label() {
    let goal = |function: &str, line: u32| format!("error: `{function}` has goals that its tactic doesn't prove\n --> src/main.rt:{line}:1\n  |\n{line} | x\n  | ^\n    goal overflow_add-result, line {} : (args.a + 1) < (2 ^ 32)\n\nfound 1 error\n", line + 1);
    let (one, two) = (Shop::new("tree-one"), Shop::new("tree-two"));
    let at = |f: &str| SHOP.lines().position(|l| l.contains(f)).unwrap() as u32 + 1;
    let bazel = |shop: &Shop, function: &str, line: u32| stand_in_bazel(&shop.dir, "shop", &goal(function, line), false, 0.0);
    bazel(&one, "find_price", at("pub fn find_price"));
    bazel(&two, "impl-Shop-add", at("pub fn add"));
    // One setting for both folders: a command that is found from each module's folder.
    let mut lsp = Lsp::start_with(&[("RATTLE_LS_PLATFORM", "linux-x86_64")]);
    lsp.init_with(&one.dir, json!({"bazel": "./stand-in-bazel", "lint": false}));
    let (a, b) = (uri(&one.main()), uri(&two.main()));
    lsp.open(&a, SHOP);
    lsp.open(&b, SHOP);
    let open = |lsp: &mut Lsp, u: &str| lsp.lenses(u).into_iter().filter(|l| l.1.contains('✗')).map(|l| l.0).collect::<Vec<_>>();
    assert_eq!(lsp.prove(&a)["goals"], 1);
    let first = lsp.latest_diagnostics(&a);
    assert_eq!(first.len(), 1);
    assert_eq!(lsp.prove(&b)["goals"], 1);
    lsp.wait_quiet();
    let about_a: Vec<_> = lsp.seen.iter().filter(|v| v["method"] == "textDocument/publishDiagnostics" && v["params"]["uri"] == a.as_str()).collect();
    assert!(about_a.iter().all(|v| v["params"]["diagnostics"].as_array().unwrap().len() == 1), "the first folder's goal is still a problem: {about_a:#?}");
    assert_eq!((open(&mut lsp, &a), open(&mut lsp, &b)), (vec!["find_price".to_string()], vec!["impl-Shop-add".to_string()]));
    let roots: Vec<_> = lsp.seen.iter().filter(|v| v["method"] == "rattle/goals").map(|v| v["params"]["root"].clone()).collect();
    assert!(roots.iter().all(|r| r == two.dir.to_str().unwrap()), "{roots:?}");
}

/// A crate that rattle-ls can check as it is typed: with a stand-in for the compiler, and with the
/// file that says that the library is built.
#[cfg(unix)]
fn typed_with(shop: &Shop, compiler: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(shop.dir.join("bazel-bin/library/std")).unwrap();
    std::fs::write(shop.dir.join("bazel-bin/library/std/std.rti"), "").unwrap();
    let path = shop.dir.join("stand-in-rattle");
    std::fs::write(&path, format!("#!/bin/sh\n{compiler}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// The folders in the temporary folder that belong to this server.
fn left_by(lsp: &Lsp) -> Vec<PathBuf> {
    let mark = format!("rattle-ls-{}", lsp.child.id());
    let all = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().map(|e| e.path());
    all.filter(|p| p.file_name().unwrap().to_string_lossy().strip_prefix(&mark).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))).collect()
}

/// A compiler that takes long doesn't get a second one beside it at each pause in the typing, and
/// the copies of the source go away: after each check, and when the server ends in the middle of one.
#[cfg(unix)]
#[test]
fn one_compiler_at_a_time_and_no_copies_left() {
    let shop = Shop::new("pileup");
    let running = shop.dir.join("running");
    std::fs::create_dir(&running).unwrap();
    let count = shop.dir.join("count");
    let compiler = typed_with(&shop, &format!("cd '{}'\ntouch $$\nn=0; for p in *; do kill -0 $p 2>/dev/null && n=$((n + 1)); done\necho $n >> '{}'\nexec sleep 20", running.display(), count.display()));
    let u = uri(&shop.main());
    let mut lsp = Lsp::start_with(&[("RATTLE_LS_PLATFORM", "linux-x86_64")]);
    lsp.init_with(&shop.dir, json!({"compiler": compiler, "proofOnSave": false}));
    lsp.open(&u, SHOP);
    for i in 0..5 {
        std::thread::sleep(Duration::from_millis(500));
        lsp.change(&u, i + 2, &format!("{SHOP}// {i}\n"));
    }
    std::thread::sleep(Duration::from_millis(600));
    let most = std::fs::read_to_string(&count).unwrap().lines().map(|l| l.parse::<u32>().unwrap()).max();
    assert!(lines_of(&count) >= 5, "each pause starts a check");
    assert_eq!(most, Some(1), "never two at once");
    assert_eq!(left_by(&lsp).len(), 1, "only the running check has a copy");
    let copy = left_by(&lsp)[0].clone();
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&copy).unwrap().permissions()) & 0o077, 0, "nobody else can read it");
    lsp.hang_up();
    assert_eq!(left_by(&lsp), Vec::<PathBuf>::new());
}

/// The name of a rule is text from the workspace. It made up the name of a folder that was removed.
#[cfg(unix)]
#[test]
fn a_rule_name_cannot_lead_out_of_the_temporary_folder() {
    let shop = Shop::new("traversal");
    let mark = shop.dir.join("ran");
    let compiler = typed_with(&shop, &format!("echo x >> '{}'", mark.display()));
    // rattle-ls numbered its folders from 1.
    let precious = shop.dir.join("precious-1");
    std::fs::create_dir(&precious).unwrap();
    std::fs::write(precious.join("thesis.txt"), "x").unwrap();
    let name = format!("../{}/precious", shop.dir.file_name().unwrap().to_str().unwrap());
    std::fs::write(shop.dir.join("BUILD.bazel"), BUILD.replace("\"shop\"", &format!("\"{name}\""))).unwrap();
    let u = uri(&shop.main());
    let mut lsp = Lsp::start_with(&[("RATTLE_LS_PLATFORM", "linux-x86_64")]);
    lsp.init_with(&shop.dir, json!({"compiler": compiler, "proofOnSave": false}));
    lsp.open(&u, SHOP);
    lsp.wait_quiet();
    std::thread::sleep(Duration::from_millis(500));
    assert!(precious.join("thesis.txt").exists());
    // With a plain name the same crate is checked, so the check above did run its course.
    std::fs::write(shop.dir.join("BUILD.bazel"), BUILD).unwrap();
    lsp.change(&u, 2, &format!("{SHOP}//\n"));
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(lines_of(&mark), 1);
}

/// One setting with a wrong value keeps its default, and the user hears of it once; the others hold.
#[cfg(unix)]
#[test]
fn a_wrong_setting_leaves_the_others_alone() {
    let shop = Shop::new("wrongsetting");
    let bazel = stand_in_bazel(&shop.dir, "shop", "", true, 0.0);
    let u = uri(&shop.main());
    let wrong = json!({"bazel": bazel, "timeoutSecs": -1, "proofOnSave": false, "checkOnChange": false, "lint": false});
    let mut lsp = Lsp::start_with(&[("RATTLE_LS_PLATFORM", "linux-x86_64")]);
    lsp.init_with(&shop.dir, wrong.clone());
    lsp.open(&u, SHOP);
    lsp.save(&u);
    let messages = shown(&mut lsp);
    assert_eq!(messages, ["The setting `rattle.timeoutSecs` can't be -1, so its default is used: 900."]);
    assert_eq!(lines_of(&shop.dir.join("calls")), 0, "proofOnSave is false");
    // VS Code sends all of them again at the start: that is no news.
    lsp.notify("workspace/didChangeConfiguration", json!({"settings": {"rattle": wrong}}));
    lsp.save(&u);
    assert_eq!(shown(&mut lsp).len(), 1);
    assert_eq!(lines_of(&shop.dir.join("calls")), 0);
    lsp.prove(&u);
    assert_eq!(lines_of(&shop.dir.join("calls")), 1, "and it runs when it is asked to");
}

/// In VS Code: the cursor after `Account` in `impl Account {`, Backspace seven times, and a new name.
#[test]
fn typing_over_the_name_of_a_type() {
    let shop = Shop::new("retype");
    let u = uri(&shop.main());
    let mut lsp = Lsp::start();
    lsp.init(&shop.dir);
    let with = |name: &str| SHOP.replace("impl Shop {", &format!("impl {name} {{"));
    lsp.open(&u, SHOP);
    let steps = ["Sho", "Sh", "S", "", "W", "Wa", "Wallet"];
    for (i, name) in steps.iter().enumerate() {
        lsp.change(&u, i as i64 + 2, &with(name));
        let symbols = lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": u}}));
        assert!(symbols.as_array().is_some_and(|s| s.iter().any(|s| s["name"] == "find_price")), "after `impl {name}`: {symbols}");
    }
    for text in ["fn f() requires {«", "impl  {", "struct A { ghost x: {é"] {
        lsp.change(&u, 99, text);
        lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": u}}));
        lsp.request("textDocument/completion", json!({"textDocument": {"uri": u}, "position": {"line": 0, "character": text.encode_utf16().count()}}));
    }
    lsp.change(&u, 100, SHOP);
    assert!(!lsp.request("textDocument/documentSymbol", json!({"textDocument": {"uri": u}})).is_null());
}
