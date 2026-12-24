// SPDX-License-Identifier: Apache-2.0
// Run inside VS Code with a disposable copy of the binary search example.
const assert = require("node:assert/strict");
const path = require("node:path");
const fs = require("node:fs");
const vscode = require("vscode");
const { workspace, window, languages, commands, DiagnosticSeverity } = vscode;

const report = {
  platform: process.platform + "-" + process.arch, vscode: vscode.version,
  passed: [], failed: [], diagnostics: {}, lenses: [], done: false,
};
const write = () => fs.writeFileSync(process.env.RATTLE_HOST_REPORT, JSON.stringify(report, null, 2));
const pause = (ms) => new Promise(resolve => setTimeout(resolve, ms));
const at = (doc, needle) => {
  const index = doc.getText().indexOf(needle);
  assert.ok(index >= 0, "Missing fixture text " + needle);
  return new vscode.Range(doc.positionAt(index), doc.positionAt(index + needle.length));
};
const nativeErrors = (uri) => languages.getDiagnostics(uri).filter(d =>
  d.source === "rattle-macos" && d.severity === DiagnosticSeverity.Error);

exports.run = async () => {
  const temp = path.dirname(process.env.RATTLE_HOST_REPORT);
  assert.equal(workspace.workspaceFile?.fsPath, path.join(temp, "Rattle.code-workspace"));
  assert.deepEqual(workspace.workspaceFolders?.map(f => f.uri.fsPath),
    [path.join(temp, "Binary search"), path.join(temp, "Bump")]);
  const root = workspace.workspaceFolders[0].uri;
  const src = vscode.Uri.joinPath(root, "search.rt");
  const lib = vscode.Uri.joinPath(root, "Lib.antt");
  const proofLine = fs.readFileSync(lib.fsPath, "utf8").split("\n").findIndex(s => s.includes("returns = λ k. grind_qf"));
  assert.ok(proofLine >= 0, "Missing proof of main");
  function snapshot() {
    for (const uri of [src, lib]) {
      report.diagnostics[uri.path.split("/").pop()] = languages.getDiagnostics(uri).map(d => ({
        line: d.range.start.line + 1, column: d.range.start.character + 1, source: d.source,
        code: d.code?.value ?? d.code, message: d.message.slice(0, 400),
      }));
    }
    write();
  }
  // A fresh compiler checkout may have to prove its logic libraries on first use.
  const budget = () => report.passed.length ? 20_000 : 930_000;
  async function step(name, body) {
    report.current = name;
    snapshot();
    const start = Date.now();
    let timer;
    try {
      const limit = new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error("Timed out during " + name)), budget());
      });
      await Promise.race([body(), limit]);
      snapshot();
      report.passed.push(name);
      write();
    } finally {
      clearTimeout(timer);
      console.log("[rattle-host]", name, Date.now() - start, "ms");
    }
  }
  async function until(test) {
    const end = Date.now() + budget() - 500;
    while (Date.now() < end) {
      if (await test()) return;
      await pause(150);
    }
    throw new Error("Expected diagnostics or CodeLens did not appear");
  }
  async function proved() {
    const lenses = await commands.executeCommand("vscode.executeCodeLensProvider", src, 10);
    report.lenses = (lenses ?? []).map(l => l.command?.title ?? "");
    return report.lenses.some(t => /\bproved\b/i.test(t) && !/\bnot\b/i.test(t)) &&
      !nativeErrors(src).length && !nativeErrors(lib).length;
  }
  async function edit(editor, before, after, save = true) {
    const doc = editor.document;
    const range = at(doc, before);
    assert.ok(await editor.edit(b => b.replace(range, after)));
    if (save) assert.ok(await doc.save());
    else assert.ok(doc.isDirty, "Unsaved changes are required for this step");
    return range.start.line;
  }
  let editor, proof;
  const correct = "ensures { result ≡ 2 }";
  const weak = "ensures { ⊤ }";
  const wrong = "ensures { result ≡ 3 }";
  try {
    await step("Open search.rt and automatically prove the example", async () => {
      assert.ok(workspace.isTrusted, "This test requires a trusted disposable fixture");
      editor = await window.showTextDocument(src, { preview: false });
      assert.equal(editor.document.languageId, "rattle");
      const ext = vscode.extensions.getExtension("das-werden.rattle-language-support");
      assert.ok(ext, "Expected das-werden.rattle-language-support to be installed");
      await ext.activate();
      report.extension = ext.packageJSON.version;
      await until(proved);
    });
    await step("Report an unknown name before saving", async () => {
      const line = await edit(editor, "let width = hi - lo;", "let width = missing_hi - lo;", false);
      await until(() => nativeErrors(src).some(d => d.range.start.line === line));
      assert.ok(editor.document.isDirty);
    });
    await step("Clear the error after the unsaved fix", async () => {
      await edit(editor, "let width = missing_hi - lo;", "let width = hi - lo;", false);
      await until(() => nativeErrors(src).length === 0);
    });
    await step("Show rattle-lint on an unsaved trivial clause", async () => {
      const line = await edit(editor, correct, weak, false);
      await until(() => languages.getDiagnostics(src).some(d => d.source === "rattle-lint" && d.range.start.line === line));
      assert.ok(editor.document.isDirty);
    });
    await step("Show SpecGuard RCL002 on save", async () => {
      assert.ok(await editor.document.save());
      await until(() => languages.getDiagnostics(src).some(d =>
        d.source === "SpecGuard" && (d.code?.value ?? d.code) === "RCL002"));
    });
    await step("Reject a wrong answer in Lib.antt and mirror it in search.rt", async () => {
      const sourceLine = at(editor.document, "binary_search(&a, 5)").start.line;
      await edit(editor, weak, wrong);
      await until(() => nativeErrors(lib).some(d => d.range.start.line === proofLine && /grind_qf|goal/.test(d.message)) &&
        nativeErrors(src).length > 0 && !languages.getDiagnostics(src).some(d => ["SpecGuard", "rattle-lint"].includes(d.source)));
      await until(async () => {
        const d = nativeErrors(src).find(d => d.range.start.line === sourceLine);
        return d?.relatedInformation?.some(r => r.location.uri.fsPath === lib.fsPath && r.location.range.start.line === proofLine)
          && !(await proved()) && report.lenses.some(l => /failed/i.test(l));
      });
    });
    await step("Clear both proof errors and reprove on source save", async () => {
      await edit(editor, wrong, correct);
      await until(proved);
    });
    await step("Run the native prover when saving Lib.antt", async () => {
      proof = await window.showTextDocument(lib, { preview: false, viewColumn: vscode.ViewColumn.Beside });
      assert.equal(proof.document.languageId, "antt");
      const line = await edit(proof, "cast-result = λ k. omega;", "cast-result = λ k. missing_tactic;");
      await until(() => nativeErrors(lib).some(d => d.range.start.line === line));
    });
    await step("Reprove and clear errors after fixing Lib.antt", async () => {
      await edit(proof, "cast-result = λ k. missing_tactic;", "cast-result = λ k. omega;");
      await until(proved);
    });
    await step("Check bump in the second folder and keep its diagnostics separate", async () => {
      const root2 = workspace.workspaceFolders[1].uri;
      const checked = vscode.Uri.joinPath(root2, "checked.rt");
      const proof2 = vscode.Uri.joinPath(root2, "Lib.antt");
      const bump = await window.showTextDocument(checked, { preview: false });
      await commands.executeCommand("rattle.prove");
      const verified = async () => (await commands.executeCommand("vscode.executeCodeLensProvider", checked, 10))
        .some(l => /\bproved\b/.test(l.command?.title));
      await until(verified);
      const line = await edit(bump, "bump(254)", "bump(255)");
      await until(() => nativeErrors(checked).some(d => d.range.start.line === line) && nativeErrors(proof2).length);
      assert.ok(await proved());
      await edit(bump, "bump(255)", "bump(254)");
      await until(verified);
      assert.equal(nativeErrors(proof2).length, 0);
    });
    report.current = null;
    report.done = true;
    write();
  } catch (error) {
    report.failed.push(report.current + " — " + (error.stack ?? error));
    snapshot();
    throw error;
  }
};
