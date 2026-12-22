#!/usr/bin/env node
// Writes THIRD_PARTY_LICENSES.txt: the license of every library that is inside the programs and the
// VS Code extension. The lists come from the tools that put them there: cargo's dependency graph for
// the six targets, Rust's own list for its standard library, and esbuild's account of extension.js.
//
//   node scripts/licenses.mjs           write the file
//   node scripts/licenses.mjs --check   fail if it isn't what this would write
//
// It needs `npm ci` in editors/vscode, and the targets that scripts/build-all.sh installs.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const ext = path.join(root, "editors/vscode");
const file = path.join(root, "THIRD_PARTY_LICENSES.txt");
const TARGETS = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl", "x86_64-apple-darwin", "aarch64-apple-darwin", "x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"];
// It has no license file of its own; it is made with tower-lsp, whose repository has one.
const SAME_AS = { "tower-lsp-macros": "tower-lsp" };
const run = (cmd, args) => execFileSync(cmd, args, { cwd: root, encoding: "utf8", maxBuffer: 256 << 20 });
const tidy = (text) => text.replace(/\r\n?/g, "\n").replace(/[ \t]+$/gm, "").replace(/^\n+|\n+$/g, "") + "\n";

/** The license files of a folder. Of a choice, the MIT text, which is short and names the authors. */
function texts(dir, license) {
  const names = fs.readdirSync(dir).filter((f) => /^(licen[sc]e|copying|copyright|notice|unlicense|thirdpartynotices)/i.test(f) && fs.statSync(path.join(dir, f)).isFile());
  const mit = names.filter((f) => /mit/i.test(f));
  const offers = /MIT/.test(license) && mit.length > 0;
  const kept = offers ? [...mit, ...names.filter((f) => /unicode|notice|copyright/i.test(f))] : names;
  return [...new Set(kept)].sort().map((f) => tidy(fs.readFileSync(path.join(dir, f), "utf8")));
}

function crates() {
  const found = new Map();
  for (const target of TARGETS) {
    const meta = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", target]));
    const packages = new Map(meta.packages.map((p) => [p.id, p]));
    const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
    const pending = meta.packages.filter((p) => ["rattle-ls", "rattle-lint"].includes(p.name)).map((p) => p.id);
    const seen = new Set();
    while (pending.length) {
      const id = pending.pop();
      if (seen.has(id)) continue;
      seen.add(id);
      for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) pending.push(d.pkg);
    }
    for (const id of seen) if (packages.get(id).source) found.set(id, packages.get(id));
  }
  const all = [...found.values()];
  return all.map((p) => {
    const from = SAME_AS[p.name] ? all.find((q) => q.name === SAME_AS[p.name]) : p;
    return { name: `${p.name} ${p.version}`, license: p.license, where: p.repository ?? `https://crates.io/crates/${p.name}`, texts: texts(path.dirname(from.manifest_path), p.license) };
  });
}

/** Rust's standard library, and the crates in it: those that the targets' folders have. */
function standardLibrary() {
  const sysroot = run("rustc", ["--print", "sysroot"]).trim();
  const inside = new Set();
  for (const t of TARGETS) {
    for (const f of fs.readdirSync(path.join(sysroot, "lib/rustlib", t, "lib"))) {
      const m = /^lib(\w+)-[0-9a-f]+\.rlib$/.exec(f);
      if (m) inside.add(m[1]);
    }
  }
  const html = fs.readFileSync(path.join(sysroot, "share/doc/rust/COPYRIGHT-library.html"), "utf8");
  const plain = (s) => s.replace(/<[^>]+>/g, "").replace(/&#(\d+);/g, (_, n) => String.fromCodePoint(Number(n))).replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
  const out = [];
  for (const part of html.split("<h3>📦 ").slice(1)) {
    const id = part.slice(0, part.indexOf("</h3>"));
    const [, name, version] = /^(.+?)-(\d+\..*)$/.exec(id);
    if (!inside.has(name.replaceAll("-", "_"))) continue;
    const license = plain(/<b>License:<\/b>([^]*?)<\/p>/.exec(part)[1]).trim();
    const files = [...part.matchAll(/<summary><code>([^<]*)<\/code><\/summary>\s*<pre>([^]*?)<\/pre>/g)].map((m) => ({ f: m[1], text: tidy(plain(m[2])) }));
    const mit = files.filter((x) => /mit/i.test(x.f));
    out.push({ name: `${name} ${version} (in Rust's standard library)`, license, where: `https://crates.io/crates/${name}`, texts: (mit.length ? mit : files).map((x) => x.text) });
  }
  // Rust's list leaves out the crates of its backtrace library.
  const listed = new Set(out.map((l) => l.name.split(" ")[0].replaceAll("-", "_")));
  const itself = /^(alloc|core|std|std_detect|compiler_builtins|panic_abort|panic_unwind|proc_macro|profiler_builtins|rustc_std_workspace_\w+|sysroot|test|unwind)$/;
  for (const name of [...inside].filter((n) => !listed.has(n) && !itself.test(n))) {
    const text = tidy(fs.readFileSync(path.join(root, "licenses", `std-${name}.txt`), "utf8"));
    out.push({ name: `${name} (in Rust's standard library)`, license: "MIT, among others", where: `https://crates.io/crates/${name}`, texts: [text] });
  }
  const own = (f) => tidy(fs.readFileSync(path.join(sysroot, "share/doc/rust/licenses", f), "utf8").replace(/^Copyright \(c\) <year>.*\n+/m, ""));
  const version = run("rustc", ["--version"]).split(" ")[1];
  out.push({ name: `Rust's standard library ${version}`, license: "MIT OR Apache-2.0, and Unicode-3.0 for its Unicode tables", where: "https://github.com/rust-lang/rust", texts: [`Copyright (c) The Rust Project Contributors\n\n${own("MIT.txt")}`, `Copyright (c) 1991-2024 Unicode, Inc.\n\n${own("Unicode-3.0.txt")}`] });
  return out;
}

/** What the linkers add to the programs for Linux and macOS. */
function runtimes() {
  const own = (f) => [tidy(fs.readFileSync(path.join(root, "licenses", f), "utf8"))];
  return [
    { name: "musl (in the programs for Linux)", license: "MIT", where: "https://musl.libc.org", texts: own("musl.txt") },
    { name: "Zig's compiler-rt (in the programs for Linux and macOS)", license: "MIT", where: "https://ziglang.org", texts: own("zig.txt") },
    { name: "LLVM's compiler-rt and libunwind (in the programs for Linux)", license: "Apache-2.0 WITH LLVM-exception", where: "https://llvm.org", texts: own("llvm.txt") },
  ];
}

async function bundled() {
  const require = createRequire(path.join(ext, "package.json"));
  const { metafile } = await require("esbuild").build({ absWorkingDir: ext, entryPoints: ["src/extension.js"], bundle: true, platform: "node", format: "cjs", external: ["vscode"], minify: true, write: false, outfile: "extension.js", metafile: true });
  const [output] = Object.values(metafile.outputs);
  const dirs = new Set();
  for (const [input, { bytesInOutput }] of Object.entries(output.inputs)) {
    const last = [...input.matchAll(/node_modules\/(?:@[^/]+\/)?[^/]+/g)].at(-1);
    if (last && bytesInOutput > 0) dirs.add(input.slice(0, last.index + last[0].length));
  }
  return [...dirs].map((d) => {
    const p = JSON.parse(fs.readFileSync(path.join(ext, d, "package.json"), "utf8"));
    return { name: `${p.name} ${p.version}`, license: p.license, where: `https://www.npmjs.com/package/${p.name}`, texts: texts(path.join(ext, d), p.license) };
  });
}

function section(title, libraries) {
  libraries.sort((a, b) => (a.name < b.name ? -1 : 1));
  // Those with the same texts share them.
  const groups = new Map();
  for (const l of libraries) {
    if (!l.texts.length || !l.license) throw new Error(`${l.name} has no license text`);
    const key = l.texts.join("\n\n");
    groups.set(key, [...(groups.get(key) ?? []), l]);
  }
  const line = "=".repeat(80);
  const parts = [...groups].map(([text, ls]) => `${line}\n${ls.map((l) => `${l.name}\n  ${l.license}\n  ${l.where}`).join("\n")}\n${"-".repeat(80)}\n${text}`);
  return `${line}\n${line}\n${title}\n\n${parts.join("\n")}`;
}

const npm = await bundled();
const text = [
  `Third-party software in rattlekit

rattlekit's own license is in LICENSE, and NOTICE names the work that its sources adapt. This file has
the licenses of the libraries that are inside what rattlekit distributes. Where a library offers a
choice with the MIT license, it is used under that one.

Made by scripts/licenses.mjs from the lock files and the tools that build the programs. Do not edit.
`,
  section("In the VS Code extension (out/extension.js)", npm),
  section("In the programs rattle-ls and rattle-lint", [...crates(), ...standardLibrary(), ...runtimes()]),
].join("\n");

if (process.argv.includes("--check")) {
  if (!fs.existsSync(file) || fs.readFileSync(file, "utf8") !== text) {
    console.error("THIRD_PARTY_LICENSES.txt is not up to date: run node scripts/licenses.mjs and commit it");
    process.exit(1);
  }
} else {
  fs.writeFileSync(file, text);
  console.log(`${path.relative(process.cwd(), file)}: ${Math.round(text.length / 1024)} KB, ${npm.length} npm packages`);
}
