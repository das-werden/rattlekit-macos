// Modified by das-werden for native macOS support in rattlekit-macos.
// The Goals panel's rows, the search for programs, and what package.json says of both.
const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { rows, summary, counterexample, GoalsPanel } = require("../src/goals");
const { onPath, bundledServer } = require("../src/find");
const pkg = require("../package.json");

const at = (line) => ({ uri: "file:///c/src/main.rt", range: { start: { line, character: 4 }, end: { line, character: 9 } } });
const goal = {
  name: "overflow_add-result",
  summary: "this addition may overflow (its value goes to `sum`)",
  statement: "(args.self.cents + args.amount) < (2 ^ 32)",
  notes: ["change the statement", "at `known.args.self.cents` = `4294967295`, `known.args.amount` = `1`"],
  location: at(17),
};
const crate = {
  root: "/work/bank",
  label: "//bank:bank",
  name: "bank",
  state: "failed",
  mode: "trial",
  seconds: 1.24,
  errors: 0,
  functions: [
    { name: "Account::add", compilerName: "impl-Account-add", location: at(14), status: "open", goals: [goal], facts: ["this-call : ThisCall"] },
    { name: "fee", compilerName: "fee", location: at(29), status: "proved", goals: [], facts: [] },
  ],
};

test("rows: goals by function, then what is proved", () => {
  const [open, proved] = rows([crate]);
  assert.deepEqual([open.label, open.description, open.expanded], ["Account::add", "1 goal", true]);
  const [g, facts] = open.children;
  assert.deepEqual([g.label, g.description], ["This addition may overflow (its value goes to sum)", "line 18"]);
  assert.deepEqual(g.children.map((c) => c.label), ["(self.cents + amount) < (2 ^ 32)", "Fails at self.cents = 4294967295, amount = 1"]);
  assert.deepEqual([facts.label, facts.description, facts.expanded], ["Known facts", "1", false]);
  assert.deepEqual([proved.label, proved.description, proved.expanded, proved.children[0].label], ["Proved in a trial", "1", false, "fee"]);
});

test("native results link to diagnostics and never show success on pending checks", () => {
  const native = { ...crate, mode: "native", functions: [], issues: [{file: "Lib.antt", location: at(90), message: "failed proof\ncontext"}] };
  const [problem] = rows([native]);
  assert.equal(problem.label, "failed proof");
  assert.equal(problem.description, "Lib.antt · 91");
  assert.deepEqual(problem.location, at(90));
  assert.equal(summary({...native, state: "proving", issues: []}), "checking proof…");
  assert.equal(summary({...native, state: "changed", issues: []}), "save to prove");
  assert.equal(summary({...native, state: "proved", issues: []}), "proved on macOS (1.2 s)");
});

test("two crates get a row each", () => {
  const other = { ...crate, label: "//x:x", name: "x", state: "proved", mode: "build", functions: [crate.functions[1]] };
  const [a, b] = rows([crate, other]);
  assert.deepEqual([a.label, a.description], ["bank", "1 goal open (trial, 1.2 s)"]);
  assert.deepEqual([b.label, b.description, b.children[0].label], ["x", "proved (build, 1.2 s)", "Proved"]);
});

test("a function that changed since its proof is not under the proved ones", () => {
  const stale = { ...crate, state: "partly", functions: [{ ...crate.functions[1], status: "changed" }, { ...crate.functions[1], name: "tax" }] };
  assert.deepEqual(rows([stale]).map((r) => [r.label, r.description, r.children[0].label]), [["Changed since their proof", "1", "fee"], ["Proved in a trial", "1", "tax"]]);
  assert.equal(summary(stale), "not all proved yet");
});

test("what the check says nothing of has a group of its own, with why", () => {
  const f = { ...crate.functions[1], status: "unchecked", note: "its `cfg` leaves it out of `bank`" };
  const [proved, unchecked] = rows([{ ...crate, state: "proved", functions: [crate.functions[1], f] }]);
  assert.deepEqual([proved.label, proved.description], ["Proved in a trial", "1"]);
  assert.deepEqual([unchecked.label, unchecked.description, unchecked.expanded, unchecked.children[0].description], ["Not checked", "1", false, f.note]);
  assert.equal(unchecked.children[0].fn, undefined, "there is nothing to run for it");
});

test("what the panel says of a crate", () => {
  assert.equal(summary({ ...crate, functions: [], errors: 2 }), "2 errors: see Problems");
  assert.equal(summary({ ...crate, functions: [], state: "built" }), "built, not proved");
  assert.equal(summary({ ...crate, functions: [], state: "error" }), "the check failed: see the output");
  assert.equal(counterexample({ notes: ["nothing here"] }), undefined);
  // The prover's own terms are no help to a reader.
  assert.equal(counterexample({ notes: ["at `Prim.Native.Nat.◌-◌ known.args.a known.args.b` = `0`, `known.args.b` = `1`"] }), "b = 1");
  const said = { ...goal, statement: "⟦result + b ≡ a⟧ where a = args.a, b = args.b, result = args.a - args.b" };
  const [row] = rows([{ ...crate, functions: [{ ...crate.functions[0], goals: [said] }] }]);
  assert.equal(row.children[0].children[0].label, "result + b ≡ a");
  assert.equal(row.children[0].children[0].tooltip, said.statement);
});

test("tree items jump, carry the menu's context, and count in the badge", () => {
  class TreeItem {
    constructor(label, collapsibleState) {
      Object.assign(this, { label, collapsibleState });
    }
  }
  class MarkdownString {
    value = "";
    appendMarkdown(t) {
      this.value += t;
    }
    appendCodeblock(t, lang) {
      this.value += `\`\`\`${lang}\n${t}\n\`\`\``;
    }
  }
  const view = {};
  const vscode = {
    EventEmitter: class {
      event = () => {};
      fire() {}
    },
    window: { createTreeView: () => view },
    TreeItem,
    MarkdownString,
    TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
    ThemeIcon: class {},
    ThemeColor: class {},
  };
  const panel = new GoalsPanel(vscode);
  panel.take(crate);
  assert.equal(view.badge.value, 1);
  assert.equal(view.description, "bank: 1 goal open (trial, 1.2 s)");
  const [open, proved] = panel.getChildren();
  assert.equal(panel.getTreeItem(open).contextValue, "function");
  assert.equal(panel.getTreeItem(proved.children[0]).contextValue, "function");
  const item = panel.getTreeItem(open.children[0]);
  assert.deepEqual(item.command.arguments, [goal.location]);
  assert.match(item.tooltip.value, /goal `overflow_add-result`[^]*```antt/);
  // The same label in another folder is another crate, and one can go.
  const other = { ...crate, root: "/work/bank-2" };
  panel.take(other);
  assert.equal(view.badge.value, 2);
  assert.deepEqual(panel.getChildren().map((r) => r.description), ["1 goal open (trial, 1.2 s) · /work/bank-2", "1 goal open (trial, 1.2 s) · /work/bank"]);
  panel.take({ ...crate, state: "changed" });
  assert.match(panel.getChildren()[0].description, /bank-2$/, "an edit doesn't move a crate to the top");
  panel.take({ ...other, state: "gone", functions: [] });
  assert.equal(view.badge.value, 1);
  panel.take({ ...crate, functions: [crate.functions[1]], state: "proved" });
  assert.equal(view.badge, undefined);
  panel.take({ ...crate, state: "gone", functions: [] });
  assert.deepEqual([panel.getChildren(), view.description], [[], undefined]);
});

test("finds programs with no shell, on each system", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "rattle-find-"));
  try {
    fs.writeFileSync(path.join(dir, "tool"), "", { mode: 0o755 });
    fs.writeFileSync(path.join(dir, "plain"), "", { mode: 0o644 });
    assert.equal(onPath("tool", { PATH: `/nowhere:${dir}` }, "linux"), path.join(dir, "tool"));
    assert.equal(onPath("plain", { PATH: dir }, "darwin"), undefined);
    assert.equal(onPath("absent", { PATH: dir }, "linux"), undefined);
    assert.equal(onPath("tool", {}, "win32"), undefined);
    // The bundled server, also when an unpacker dropped its mode.
    assert.equal(bundledServer(dir, "linux"), undefined);
    fs.mkdirSync(path.join(dir, "server"));
    const server = path.join(dir, "server", "rattle-ls");
    fs.writeFileSync(server, "", { mode: 0o644 });
    assert.equal(bundledServer(dir, "darwin"), server);
    assert.equal(fs.statSync(server).mode & 0o111, 0o111);
    assert.equal(bundledServer(dir, "win32"), undefined);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("package.json", () => {
  const c = pkg.contributes;
  const declared = new Set(c.commands.map((x) => x.command));
  const source = fs.readFileSync(path.join(__dirname, "../src/extension.js"), "utf8");
  for (const name of declared) assert.ok(source.includes(`registerCommand("${name}"`), name);
  for (const menu of Object.values(c.menus).flat()) assert.ok(declared.has(menu.command), menu.command);
  for (const icon of [pkg.icon, c.viewsContainers.activitybar[0].icon]) assert.ok(fs.existsSync(path.join(__dirname, "..", icon)));
  // VS Code boxes signs that look like ASCII, such as × and ∗. Those that AnTT uses are allowed,
  // and no other: a Cyrillic letter in a contract still gets its box.
  const symbols = fs.readFileSync(path.join(__dirname, "../../../crates/rattlekit-core/src/symbols.rs"), "utf8");
  const table = symbols.slice(symbols.indexOf("pub const SYMBOLS"), symbols.indexOf("#[cfg(test)]"));
  const signs = new Set([...table.matchAll(/^    s\("([^"]+)"/gm)].flatMap((m) => [...m[1]]).filter((ch) => ch.codePointAt(0) > 127));
  for (const lang of ["[rattle]", "[antt]"]) {
    const allowed = Object.keys(c.configurationDefaults[lang]["editor.unicodeHighlight.allowedCharacters"]);
    assert.deepEqual([...allowed].sort(), [...signs].sort());
  }
  // Every setting that the README lists exists, and the other way round.
  const readme = fs.readFileSync(path.join(__dirname, "../README.md"), "utf8");
  const listed = new Set([...readme.matchAll(/^\| `(rattle\.[\w.]+)` \|/gm)].map((m) => m[1]));
  assert.deepEqual([...listed].sort(), Object.keys(c.configuration.properties).sort());
});
