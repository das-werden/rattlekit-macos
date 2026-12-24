// Modified by das-werden for native macOS support in rattlekit-macos.
// Runs inside VS Code, beside the installed extension, and asks the editor for what a user sees.
// It drives no window, so it runs on Linux, macOS and Windows alike. See ../host.mjs.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vscode = require("vscode");

const report = { platform: `${process.platform}-${process.arch}`, vscode: vscode.version, passed: [], failed: [] };

async function until(what, test, ms = 30_000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const r = await test();
    if (r) return r;
    await new Promise((ok) => setTimeout(ok, 150));
  }
  throw new Error(`timed out: ${what}`);
}

async function check(name, body) {
  try {
    await body();
    report.passed.push(name);
  } catch (e) {
    report.failed.push(`${name}: ${e.message}`);
  }
}

exports.run = async () => {
  const folder = vscode.workspace.workspaceFolders[0].uri;
  const uri = vscode.Uri.joinPath(folder, "src", "main.rt");
  const editor = await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri));
  const doc = editor.document;
  const ext = vscode.extensions.getExtension("das-werden.rattle-language-support");
  const lineOf = (text) => {
    const i = doc.getText().split(/\r?\n/).findIndex((l) => l.includes(text));
    assert.ok(i >= 0, text);
    return i;
  };
  const at = (text, more) => new vscode.Position(lineOf(text), doc.lineAt(lineOf(text)).text.indexOf(text) + more);
  const hover = async (pos) => (await vscode.commands.executeCommand("vscode.executeHoverProvider", uri, pos)).flatMap((h) => h.contents.map((c) => c.value)).join("\n");
  const complete = async (pos, trigger) => (await vscode.commands.executeCommand("vscode.executeCompletionItemProvider", uri, pos, trigger)).items;
  const name = (i) => (typeof i.label === "string" ? i.label : i.label.label);
  const insert = async (line, text) => {
    await editor.edit((e) => e.insert(new vscode.Position(line, 0), text));
    return new vscode.Position(line, text.replace(/\n$/, "").length);
  };

  await check("the installed extension starts its server", async () => {
    assert.ok(ext, "not installed");
    await ext.activate();
    report.extension = ext.packageJSON.version;
    assert.equal(doc.languageId, "rattle");
    await until("symbols", async () => (await vscode.commands.executeCommand("vscode.executeDocumentSymbolProvider", uri))?.length);
  });
  await check("outline, with fields", async () => {
    const symbols = await vscode.commands.executeCommand("vscode.executeDocumentSymbolProvider", uri);
    const account = symbols.find((s) => s.name === "Account");
    assert.deepEqual(account.children.map((c) => c.name), ["cents"]);
  });
  await check("hover shows a contract", async () => assert.match(await hover(at("pub fn deposit", 8)), /ensures \{ result ≡ balance \+ amount \}/));
  await check("go to definition, into the same file and another", async () => {
    const found = await vscode.commands.executeCommand("vscode.executeDefinitionProvider", uri, at("fee(5000)", 1));
    assert.equal(found[0].uri.toString(), uri.toString());
    assert.equal(found[0].range.start.line, lineOf("pub fn fee"));
    const line = lineOf('println!("{}", fee');
    const pos = await insert(line, "    raw::next(1);\n");
    const other = await until("the definition", async () => (await vscode.commands.executeCommand("vscode.executeDefinitionProvider", uri, pos.translate(0, -5)))[0]);
    assert.ok(other.uri.path.endsWith("/src/raw.rt"), other.uri.toString());
    // The editor can open what the server named.
    assert.match((await vscode.workspace.openTextDocument(other.uri)).getText(), /pub fn next/);
    await vscode.commands.executeCommand("undo");
  });
  await check("completions: clauses, the crate, the library", async () => {
    const line = lineOf("pub fn deposit") + 1;
    const labels = (await complete(await insert(line, "    req\n"))).map(name);
    await vscode.commands.executeCommand("undo");
    assert.ok(labels.includes("requires") && labels.includes("requires io"), String(labels.slice(0, 20)));
    const body = lineOf('println!("{}", fee');
    const pos = await insert(body, "    let v: Vec<u32> = Vec::new(); v.pu\n");
    const methods = await complete(pos);
    await vscode.commands.executeCommand("undo");
    assert.ok(methods.map(name).includes("push"));
  });
  await check("\\to in a contract, by the list and by a space typed fast", async () => {
    const line = lineOf("ensures { result ≡ balance") + 1;
    const pos = await insert(line, "    ensures { \\to\n");
    const list = await complete(pos, "\\");
    const to = list.find((i) => name(i) === "\\to");
    assert.equal(to.textEdit?.newText ?? to.insertText, "→");
    editor.selection = new vscode.Selection(pos, pos);
    await vscode.commands.executeCommand("type", { text: " " });
    await until("→", () => doc.lineAt(line).text.startsWith("    ensures { → "));
    while (doc.isDirty && doc.lineAt(line).text !== "{") await vscode.commands.executeCommand("undo");
  });
  await check("signature help shows the contract", async () => {
    const pos = await insert(lineOf('println!("{}", fee'), "    deposit(1, \n");
    const help = await vscode.commands.executeCommand("vscode.executeSignatureHelpProvider", uri, pos, "(");
    await vscode.commands.executeCommand("undo");
    assert.equal(help.activeParameter, 1);
    assert.match(help.signatures[0].documentation.value, /result ≡ balance \+ amount/);
  });
  await check("lint findings, and the setting that turns them off", async () => {
    const lint = () => vscode.languages.getDiagnostics(uri).filter((d) => d.source === "rattle-lint");
    await until("findings", () => lint().length > 0);
    const config = vscode.workspace.getConfiguration("rattle");
    await config.update("lint", false, vscode.ConfigurationTarget.Global);
    await until("none", () => lint().length === 0);
    await config.update("lint", undefined, vscode.ConfigurationTarget.Global);
    await until("findings again", () => lint().length > 0);
  });
  await check("a save and a proof request do no harm", async () => {
    await editor.edit((e) => e.insert(new vscode.Position(0, doc.lineAt(0).text.length), "!"));
    await doc.save();
    await vscode.commands.executeCommand("rattle.prove");
    await vscode.commands.executeCommand("rattle.proveFunction");
    assert.match(await hover(at("pub fn deposit", 8)), /ensures/);
  });
  await check("an .antt file gets signs", async () => {
    const proofs = await vscode.workspace.openTextDocument(vscode.Uri.joinPath(folder, "proofs", "Lib.antt"));
    const e = await vscode.window.showTextDocument(proofs);
    await e.edit((b) => b.insert(new vscode.Position(0, 0), "-- \n\\nat\n"));
    const list = (await vscode.commands.executeCommand("vscode.executeCompletionItemProvider", proofs.uri, new vscode.Position(1, 4), "\\")).items;
    assert.ok(list.map(name).includes("\\nat"));
    await vscode.commands.executeCommand("workbench.action.files.revert");
  });
  fs.writeFileSync(process.env.RATTLE_HOST_REPORT || path.join(folder.fsPath, "report.json"), JSON.stringify(report, null, 2));
  if (report.failed.length) throw new Error(report.failed.join("\n"));
};
