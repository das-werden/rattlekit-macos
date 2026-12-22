// Each snippet, with its placeholders as they stand, has to be real Rattle: a crate made of them is
// proved by the compiler. Needs a bootstrapped Rattle ($RATTLE_SRC); without one that test skips.
const test = require("node:test");
const assert = require("node:assert");
const cp = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const read = (name) => JSON.parse(fs.readFileSync(path.join(__dirname, "..", "snippets", name), "utf8"));
const rattle = read("rattle.json");
const antt = read("antt.json");

/** The text that the snippet gives if you only press Tab. */
function expand(snippet, values = {}) {
  let text = snippet.body.join("\n");
  const defaults = {};
  // Innermost first; none of ours are nested.
  text = text.replace(/\$\{(\d+):((?:[^{}\\]|\\.|\{[^{}]*\})*)\}/g, (_, n, value) => {
    defaults[n] ??= values[n] ?? value.replace(/\\(.)/g, "$1");
    return defaults[n];
  });
  return text.replace(/\$\{?(\d+)\}?/g, (_, n) => values[n] ?? defaults[n] ?? "");
}

test("prefixes are unique, and every body expands", () => {
  for (const set of [rattle, antt]) {
    const prefixes = Object.values(set).map((s) => s.prefix);
    assert.equal(new Set(prefixes).size, prefixes.length);
    for (const s of Object.values(set)) assert.doesNotMatch(expand(s), /\$\{|\$\d/, s.prefix);
  }
});

test("the contract snippets are proved by Rattle as they stand", { timeout: 300_000 }, (t) => {
  const root = process.env.RATTLE_SRC || path.join(os.homedir(), "tools/rattle-try/src/rattle");
  const local = path.join(os.homedir(), "tools/rattle-try/bazel");
  const bazel = process.env.RATTLE_BAZEL || (fs.existsSync(local) ? local : "bazel");
  if (!fs.existsSync(path.join(root, "build/rattle"))) return t.skip(`no bootstrapped Rattle at ${root}`);
  const by = (set, prefix, values) => expand(Object.values(set).find((s) => s.prefix === prefix), values);
  const name = `rattlekit_snippets_${process.pid}`;
  const dir = path.join(root, "tests/programs", name);
  try {
    for (const d of ["src", "proofs", "specs"]) fs.mkdirSync(path.join(dir, d), { recursive: true });
    fs.writeFileSync(path.join(dir, "BUILD.bazel"), `load("//bazel:rules.bzl", "rattle_library")\n\nrattle_library(\n    name = "${name}",\n    deps = ["//library/std"],\n)\n`);
    const invariant = by(rattle, "invariant");
    fs.writeFileSync(
      path.join(dir, "src/lib.rt"),
      [
        by(rattle, "targets"),
        by(rattle, "ghost"),
        by(rattle, "fnc"),
        by(rattle, "fnopt"),
        by(rattle, "fnmut"),
        by(rattle, "fnio"),
        invariant,
        by(rattle, "model"),
        `pub fn uses_a_closure() -> u8 {\n${by(rattle, "closurec")}\n${by(rattle, "prove", { 0: "1 < 2" })}\nnext(1)\n}`,
        `pub fn named(x: u8) -> u8\n${by(rattle, "requires", { 0: "x < 9" })}\n${by(rattle, "ensures", { 1: "same", 0: "result ≡ x" })}\n{ x }`,
        // A loop, for the invariant's snippet.
        "pub fn search(limit: u32) {\n    let mut low: u32 = 0;\n    let high = limit;\n    while low < high { low += 1; }\n}",
      ].join("\n\n") + "\n",
    );
    fs.writeFileSync(path.join(dir, "specs/Lib.antt"), `from Prim.Native.Nat use ℕ\nfrom native.Bool use ltb\nfrom std.Bool use cond\n\n${by(antt, "spec")}\n`);
    fs.writeFileSync(path.join(dir, "proofs/Lib.antt"), `${by(antt, "proofs")}${by(antt, "imports")}${by(antt, "answer", { 1: name, 2: "next", 3: "overflow_add-result" })}\n`);
    fs.writeFileSync(path.join(dir, "proofs/Invariants.antt"), by(antt, "invariants", { 1: name }));
    const r = cp.spawnSync("nice", ["-n", "10", bazel, "run", "--color=no", "--noshow_progress", `//tests/programs/${name}:${name}.dev`], { cwd: root, encoding: "utf8" });
    assert.match(r.stdout + r.stderr, /passes its trial/, r.stdout + r.stderr);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
