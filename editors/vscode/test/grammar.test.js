// Tokenizes Rattle with the TextMate grammar, as VS Code does, and checks the scopes.
const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const vsctm = require("vscode-textmate");
const oniguruma = require("vscode-oniguruma");

const syntaxes = path.join(__dirname, "..", "syntaxes");
const wasm = fs.readFileSync(require.resolve("vscode-oniguruma/release/onig.wasm")).buffer;
const onigLib = oniguruma.loadWASM(wasm).then(() => ({
  createOnigScanner: (sources) => new oniguruma.OnigScanner(sources),
  createOnigString: (s) => new oniguruma.OnigString(s),
}));
const files = { "source.rattle": "rattle.tmLanguage.json", "source.antt": "antt.tmLanguage.json" };
const registry = new vsctm.Registry({
  onigLib,
  loadGrammar: async (scope) => {
    const file = files[scope];
    if (!file) return null;
    const p = path.join(syntaxes, file);
    return vsctm.parseRawGrammar(fs.readFileSync(p, "utf8"), p);
  },
});

/** Returns [text, scopes] for each token of each line. */
async function tokenize(source) {
  const grammar = await registry.loadGrammar("source.rattle");
  let state = vsctm.INITIAL;
  const out = [];
  for (const line of source.split("\n")) {
    const r = grammar.tokenizeLine(line, state);
    for (const t of r.tokens) out.push([line.slice(t.startIndex, t.endIndex), t.scopes]);
    state = r.ruleStack;
  }
  return out;
}

function scopesOf(tokens, text) {
  const t = tokens.find(([s]) => s.trim() === text);
  assert.ok(t, `no token ${JSON.stringify(text)} in ${JSON.stringify(tokens.map(([s]) => s))}`);
  return t[1];
}

const SEARCH = fs.readFileSync(path.join(__dirname, "..", "..", "..", "tests", "fixtures", "sorted_search", "src", "main.rt"), "utf8");

test("contract clauses embed AnTT", async () => {
  const tokens = await tokenize(SEARCH);
  const requires = scopesOf(tokens, "requires");
  assert.ok(requires.includes("keyword.other.contract.rattle"));
  assert.ok(scopesOf(tokens, "sorted").includes("entity.name.label.contract.rattle"));
  // AnTT's own grammar colors the inside: `≡` is one of its operators.
  const eq = tokens.find(([s, sc]) => s.includes("≡") && sc.includes("meta.embedded.block.antt"));
  assert.ok(eq, "≡ inside a clause is AnTT");
  assert.ok(eq[1].includes("source.antt") || eq[1].some((s) => s.endsWith(".antt")));
});

test("functions, attributes, ghost imports", async () => {
  const tokens = await tokenize(SEARCH);
  assert.ok(scopesOf(tokens, "search").includes("entity.name.function.rattle"));
  assert.ok(scopesOf(tokens, "total").includes("keyword.other.mark.rattle"));
  assert.ok(scopesOf(tokens, "ghost").includes("storage.modifier.ghost.rattle"));
  const println = tokens.find(([s]) => s === "println!");
  assert.ok(println[1].includes("entity.name.function.macro.rattle"));
});

test("braces inside a clause balance, and code resumes after it", async () => {
  const src = [
    "pub fn f(x: u8) -> u8",
    "    ensures { record { a = x } ≡ record { a = result } }",
    "    total_if { ⊤ }",
    "{",
    "    let y = x;",
    "    y",
    "}",
  ].join("\n");
  const tokens = await tokenize(src);
  const let_ = tokens.find(([s]) => s === "let");
  assert.ok(!let_[1].some((s) => s.includes("antt")), JSON.stringify(let_));
  assert.ok(scopesOf(tokens, "total_if").includes("keyword.other.contract.rattle"));
});

test("a word like `spec` in code is not a clause", async () => {
  const tokens = await tokenize("fn g(spec: bool) { if spec { 1 } else { 2 } }");
  const one = tokens.find(([s]) => s.trim() === "1");
  assert.ok(!one[1].some((s) => s.includes("contract")), JSON.stringify(one));
});

test("ghost fields, models and prove!", async () => {
  const src = [
    "pub struct Even {",
    "    n: u8,",
    "    ghost even: { n % 2 ≡ 0 },",
    "}",
    "impl Model for Even {",
    "    ghost Value = { ℕ };",
    "}",
    "fn h() { prove! { 1 < 2 }; }",
  ].join("\n");
  const tokens = await tokenize(src);
  assert.ok(scopesOf(tokens, "even").includes("variable.other.ghost.rattle"));
  assert.ok(scopesOf(tokens, "Value").includes("entity.name.type.ghost.rattle"));
  assert.ok(scopesOf(tokens, "prove!").includes("keyword.other.contract.prove.rattle"));
  const nat = tokens.find(([s]) => s.includes("ℕ"));
  assert.ok(nat[1].includes("meta.embedded.block.antt"));
});

test("lifetimes, chars and labels", async () => {
  const tokens = await tokenize("fn f<'a>(x: &'a u8) -> char { 'outer: loop { break 'outer; } 'x' }");
  assert.ok(scopesOf(tokens, "a").includes("entity.name.type.lifetime.rattle"));
  assert.ok(scopesOf(tokens, "'x'").includes("string.quoted.single.char.rattle"));
});
