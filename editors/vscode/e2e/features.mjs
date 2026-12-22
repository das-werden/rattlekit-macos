// End-to-end check of 0.2's features in real VS Code, from the packaged .vsix:
//
//   prove     the Goals panel, a jump, one function again, the lines above functions
//   edit      completions, signature help, \name input, errors as you type, formatting, lint's switch
//   mac       the same package told that it is on a Mac: all of that with one message about proofs
//   broken    a server that can't start: one message
//
// Usage: `xvfb-run -a -s "-screen 0 3840x2400x24" node features.mjs [prove|edit|mac|broken ..]`.
// The parts are independent; run them side by side. SHOT=path takes the panel's screenshot.
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { command, fixture, goTo, lineText, open } from "./lib.mjs";

const log = (...a) => console.log("[e2e]", ...a);
const rows = (win) => win.locator(".pane-body .monaco-list-row").allInnerTexts().then((r) => r.map((t) => t.replace(/\s+/g, " ").trim()));
const popups = (win) => win.locator(".notifications-toasts .notification-list-item").allInnerTexts();
const suggestions = (win) => win.locator(".suggest-widget.visible .monaco-list-row .label-name").allInnerTexts();

/** What rattle-ls wrote to its output channel. */
function serverLog(profile) {
  const logs = path.join(profile, "user-data/logs");
  const files = fs.readdirSync(logs, { recursive: true }).filter((f) => /Rattle.*\.log$/.test(f));
  return files.map((f) => fs.readFileSync(path.join(logs, f), "utf8")).join("\n");
}

async function until(what, test, ms = 60_000) {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) {
    last = await test();
    if (last) return last;
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`timed out: ${what}`);
}

async function prove() {
  const pkg = fixture("accounts", `bank_prove${process.env.TAG ?? ""}`);
  const s = await open({ folder: pkg.dir, file: pkg.main });
  try {
    const { win } = s;
    // The Rattle view, before any proof.
    await win.locator('.activitybar [aria-label="Rattle"]').first().click();
    await win.waitForSelector("text=No proof has run in this window yet");
    await win.locator(".monaco-editor .view-lines").click();
    await win.keyboard.press("Control+S");
    await command(win, "Rattle: Prove this crate now");
    const all = await until("goals in the panel", async () => {
      // The goals come first, and a second later what the rest of the crate got.
      const r = await rows(win);
      return r.some((t) => t.startsWith("Account::add")) && r.some((t) => /^Proved in a trial/.test(t)) && r;
    });
    log("panel:", all);
    assert.ok(all.some((t) => t.startsWith("deposit") && t.includes("1 goal")));
    assert.ok(all.some((t) => t.includes("(self.cents + amount) < (2 ^ 32)")));
    assert.ok(all.some((t) => t.includes("Fails at self.cents = 4294967295, amount = 1")));
    assert.ok(all.some((t) => /^Proved in a trial ?2/.test(t)), String(all));
    // `raw` is in the rule's `unproved` list.
    assert.ok(all.some((t) => /^Not checked ?1/.test(t)), String(all));
    // The lines above functions: a method with an open goal is not proved.
    const lenses = await until("lenses", async () => {
      const l = await win.locator(".codelens-decoration").allInnerTexts();
      return l.some((t) => t.includes("✗")) && l.some((t) => t.includes("✓")) && l.map((t) => t.trim());
    });
    assert.deepEqual(lenses, ["✗ 1 goal not proved", "✗ 1 goal not proved", "✓ proved (trial)", "✓ proved (trial)"]);
    log("lenses:", lenses);
    // A click on a goal goes to the code that made it.
    await win.locator(".pane-body .monaco-list-row", { hasText: "This addition may overflow" }).last().click();
    await until("the jump", async () => (await win.locator(".statusbar").innerText()).includes("Ln 26"));
    log("jumped to line 26");
    // Fix `deposit`, and prove only that function, from its row.
    await goTo(win, 24);
    await win.keyboard.type("    requires fits { balance + amount < 2 ^ 32 }");
    await win.keyboard.press("Escape");
    await win.keyboard.press("Enter");
    // Nothing is saved, and "proved" is gone already: the text is not the one that was proved.
    const edited = await until("proofs taken back", async () => {
      const l = (await win.locator(".codelens-decoration").allInnerTexts()).map((t) => t.trim());
      return !l.some((t) => t.includes("✓")) && l.some((t) => t.includes("changed since its proof")) && l;
    });
    log("after an edit:", edited);
    const row = win.locator(".pane-body .monaco-list-row", { hasText: /^deposit/ });
    await row.hover();
    await row.locator('[aria-label^="Prove this function"]').click();
    const after = await until("deposit proved", async () => {
      const r = await rows(win);
      return !r.some((t) => t.startsWith("deposit") && t.includes("goal")) && r.some((t) => /^Proved in a trial ?1/.test(t)) && r;
    });
    assert.ok(after.some((t) => t.startsWith("Account::add")), String(after));
    assert.ok(after.some((t) => /^Changed since their proof ?2/.test(t)), String(after));
    assert.ok((await win.locator(".statusbar").innerText()).includes("1 goal open"));
    assert.deepEqual(await popups(win), []);
    log("proved one function again; the other's goal stays");
  } catch (e) {
    await s.win.screenshot({ path: "/tmp/rattle-e2e-prove.png" }).catch(() => {});
    console.error(serverLog(s.profile));
    throw e;
  } finally {
    await s.close();
    pkg.remove();
  }
}

/** What works with no compiler: `mac` runs it too. The file is the `accounts` fixture's. */
async function editing(win) {
  // Clauses after a signature: line 15 is `add`'s.
  await goTo(win, 15, 60);
  await win.keyboard.press("End");
  await win.keyboard.press("Enter");
  await win.keyboard.type("requ", { delay: 40 });
  let list = await until("clause completions", async () => {
    const l = await suggestions(win);
    return l.includes("requires") && l;
  });
  assert.ok(list.includes("requires NAME") && list.includes("requires io"), String(list));
  await win.keyboard.press("Tab");
  // In the braces: a parameter, and \name input that a space takes.
  await win.keyboard.type("amount ", { delay: 40 });
  await win.keyboard.type("\\<=", { delay: 60 });
  await until("the list of signs", async () => (await suggestions(win)).includes("\\<="));
  await win.keyboard.type(" 9 ", { delay: 60 });
  await win.keyboard.type("\\to", { delay: 60 });
  await until("\\to", async () => (await suggestions(win))[0] === "\\to");
  await win.keyboard.type(" ", { delay: 60 });
  await win.keyboard.press("Escape");
  const clause = await lineText(win, 16);
  assert.match(clause, /requires \{ amount ≤ 9 → +\}/);
  log("typed:", clause.trim());
  // As fast as the keyboard goes: no list has the time to open.
  await win.keyboard.press("End");
  await win.keyboard.press("ArrowLeft");
  await win.keyboard.type("\\nat \\== \\forall ");
  await until("signs typed fast", async () => /ℕ ≡ ∀ +\}/.test(await lineText(win, 16)));
  await win.keyboard.press("Home");
  await win.keyboard.press("Control+Shift+K"); // Delete the line.

  // Signature help with the contract, in `main`.
  await goTo(win, 37);
  await win.keyboard.press("End");
  await win.keyboard.press("Enter");
  await win.keyboard.type("let total = depos", { delay: 40 });
  await until("the crate's function", async () => (await suggestions(win)).includes("deposit"));
  await win.keyboard.press("Tab");
  const hint = await until("signature help", async () => {
    const t = await win.locator(".parameter-hints-widget.visible").allInnerTexts();
    return t[0]?.includes("ensures") && t[0].replace(/\u00a0/g, " ");
  });
  assert.ok(hint.includes("pub fn deposit(balance: u32, amount: u32) -> u32") && hint.includes("result ≡ balance + amount"), hint);
  log("signature help shows the contract");
  await win.keyboard.press("Escape");
  await win.keyboard.type("1, 2");
  await win.keyboard.press("End");
  await win.keyboard.type(";");
  await win.keyboard.press("Enter");
  // The library's methods, by the receiver's type.
  await win.keyboard.type("let mut kept: Vec<u32> = Vec::new();");
  await win.keyboard.press("Enter");
  await win.keyboard.type("kept.pus", { delay: 40 });
  list = await until("Vec's methods", async () => {
    const l = await suggestions(win);
    return l.includes("push") && l;
  });
  await win.keyboard.press("Escape");
  await command(win, "File: Revert File");
  log("library methods:", list.slice(0, 5));
  // Boxes around AnTT's signs would be VS Code's warning of look-alikes.
  assert.equal(await win.locator(".monaco-editor .unicode-highlight").count(), 0);
}

async function edit() {
  const pkg = fixture("accounts", "bank_edit");
  const s = await open({ folder: pkg.dir, file: pkg.main });
  try {
    const { win } = s;
    await win.locator(".monaco-editor .view-lines").click();
    await editing(win);
    // An error as you type, with nothing saved.
    await goTo(win, 31, 14);
    const errors = () => win.locator(".monaco-editor .squiggly-error").count();
    await until("no error of the text before", async () => (await errors()) === 0);
    await win.keyboard.press("End");
    await win.keyboard.press("Backspace");
    await win.keyboard.press("Backspace");
    await win.keyboard.press("Backspace");
    await win.keyboard.type("true");
    await until("a type error", errors);
    log("a type error as you type:", (await lineText(win, 31)).trim());
    await win.keyboard.press("Escape");
    await command(win, "File: Revert File");
    // Format.
    await goTo(win, 31);
    await win.keyboard.press("Home");
    await win.keyboard.press("Shift+End");
    await win.keyboard.type("amount/100");
    await win.keyboard.press("Escape");
    await command(win, "Format Document");
    // VS Code gives up on formatting if the cursor moves meanwhile.
    await until("the formatted line", async () => (await lineText(win, 31, true)) === "    amount / 100");
    log("formatted with Rattle's formatter");
    // Lint, and its switch.
    await goTo(win, 30);
    const warnings = () => win.locator(".monaco-editor .squiggly-warning").count();
    await until("a lint warning", warnings);
    const file = path.join(s.profile, "user-data/User/settings.json");
    fs.writeFileSync(file, JSON.stringify({ ...JSON.parse(fs.readFileSync(file, "utf8")), "rattle.lint": false }));
    await until("no lint warning", async () => (await warnings()) === 0);
    log("lint warnings show, and rattle.lint turns them off");
    assert.deepEqual(await popups(win), []);
  } catch (e) {
    await s.win.screenshot({ path: "/tmp/rattle-e2e-edit.png" }).catch(() => {});
    throw e;
  } finally {
    await s.close();
    pkg.remove();
  }
}

/** A folder outside any Rattle checkout, as on a computer with no Rattle. */
function lonely(tag) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), `rattle-${tag}-`));
  fs.cpSync(new URL("../../../tests/fixtures/accounts", import.meta.url), dir, { recursive: true });
  fs.writeFileSync(path.join(dir, "MODULE.bazel"), 'module(name = "accounts")\nbazel_dep(name = "rattle")\n');
  return { dir, main: path.join(dir, "src/main.rt"), remove: () => fs.rmSync(dir, { recursive: true, force: true }) };
}

async function mac() {
  const pkg = lonely("mac");
  const s = await open({ folder: pkg.dir, file: pkg.main, settings: { "rattle.bazel": "bazel" }, env: { RATTLE_LS_PLATFORM: "macos-aarch64" } });
  try {
    const { win } = s;
    await win.locator('.activitybar [aria-label="Rattle"]').first().click();
    await win.waitForSelector("text=Rattle proves code only on x86-64 Linux");
    await win.locator(".monaco-editor .view-lines").click();
    await editing(win);
    assert.deepEqual(await popups(win), []);
    for (let i = 0; i < 4; i++) {
      await goTo(win, 1);
      await win.keyboard.press("End");
      await win.keyboard.type("!");
      await win.keyboard.press("Control+S");
      await win.waitForTimeout(500);
    }
    await command(win, "Rattle: Prove this crate now");
    await win.waitForTimeout(1500);
    const seen = await popups(win);
    assert.equal(seen.length, 1, String(seen));
    assert.ok(seen[0].includes("only on x86-64 Linux, and this is macOS") && seen[0].includes("Remote SSH"), seen[0]);
    assert.ok((await win.locator(".statusbar").innerText()).includes("can't prove here"));
    assert.equal(await win.locator(".codelens-decoration").count(), 0);
    log("one message after five tries:", seen[0].split("\n")[0]);
    if (process.env.MAC_SHOT) await win.screenshot({ path: process.env.MAC_SHOT });
  } catch (e) {
    await s.win.screenshot({ path: "/tmp/rattle-e2e-mac.png" }).catch(() => {});
    throw e;
  } finally {
    await s.close();
    pkg.remove();
  }
}

async function broken() {
  const pkg = lonely("broken");
  const bad = path.join(pkg.dir, "not-a-server");
  fs.writeFileSync(bad, "#!/bin/sh\nexit 3\n", { mode: 0o755 });
  const s = await open({ folder: pkg.dir, file: pkg.main, settings: { "rattle.server.path": bad }, waitForServer: false });
  try {
    const { win } = s;
    await win.locator(".monaco-editor .view-lines").click();
    await until("the message", async () => (await popups(win)).length > 0);
    await win.waitForTimeout(3000);
    await win.keyboard.press("Control+S");
    await command(win, "Rattle: Prove this crate now");
    await win.waitForTimeout(1000);
    const seen = await popups(win);
    assert.equal(seen.length, 1, String(seen));
    assert.ok(seen[0].includes("rattle-ls did not start") && seen[0].includes("highlighting and snippets only"), seen[0]);
    // Highlighting is still there.
    assert.ok((await win.locator(".monaco-editor .view-line span[class*=mtk]").count()) > 20);
    log("one message for a server that can't start");
  } catch (e) {
    await s.win.screenshot({ path: "/tmp/rattle-e2e-broken.png" }).catch(() => {});
    throw e;
  } finally {
    await s.close();
    pkg.remove();
  }
}

const parts = { prove, edit, mac, broken };
const wanted = process.argv.slice(2);
let failed = false;
for (const name of wanted.length ? wanted : Object.keys(parts)) {
  try {
    await parts[name]();
    log(name, "ok");
  } catch (e) {
    failed = true;
    console.error("[e2e]", name, "FAILED:", e);
  }
}
process.exit(failed ? 1 : 0);
