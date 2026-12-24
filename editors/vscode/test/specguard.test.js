// SPDX-License-Identifier: Apache-2.0
const test = require("node:test");
const assert = require("node:assert/strict");
const path = require("node:path");
const { activateSpecGuard } = require("../src/specguard");

test("SpecGuard checks trusted, saved files and drops stale findings", (t) => {
  const calls = [];
  t.mock.method(require("node:child_process"), "execFile", (command, args, options, done) => {
    const call = { command, args, options, done, kill() { this.killed = true; } };
    calls.push(call);
    return call;
  });
  const handlers = {};
  const config = { specGuard: path.resolve("lint with spaces"), lint: true };
  const doc = {
    uri: { scheme: "file", fsPath: path.resolve("example file.rt") },
    version: 1, lineAt: () => ({ text: "𝓁 ensures { ⊤ }" }),
  };
  const results = new Map();
  const workspace = { textDocuments: [doc], isTrusted: false, getConfiguration: () => ({ get: (key) => config[key] }) };
  for (const name of ["OpenTextDocument", "SaveTextDocument", "CloseTextDocument", "ChangeTextDocument", "ChangeConfiguration", "GrantWorkspaceTrust"]) {
    workspace["onDid" + name] = (fn) => { handlers[name] = fn; };
  }
  const context = { subscriptions: [] };
  activateSpecGuard({
    workspace, languages: { createDiagnosticCollection: () => results },
    Range: class { constructor(...args) { this.args = args; } },
    DiagnosticSeverity: { Error: 0, Warning: 1, Information: 2 },
    Diagnostic: class { constructor(range, message, severity) { Object.assign(this, { range, message, severity }); } },
  }, context);
  assert.equal(calls.length, 0);
  workspace.isTrusted = true;
  handlers.GrantWorkspaceTrust();
  assert.deepEqual(calls[0].args, ["--format", "json", "--fail-on", "never", doc.uri.fsPath]);
  assert.ok(calls[0].options.timeout > 0);
  const output = JSON.stringify([{ line: 1, column: 3, severity: "error", message: "test", rule_id: "RCL001" }]);
  calls[0].done(null, output);
  const [finding] = results.get(doc.uri);
  assert.deepEqual(finding.range.args, [0, 3, 0, 10]);
  assert.equal(finding.severity, 0);
  assert.equal(finding.code, "RCL001");
  handlers.ChangeTextDocument({ document: doc, contentChanges: [{}] });
  assert.equal(results.size, 0);
  handlers.SaveTextDocument(doc);
  handlers.SaveTextDocument(doc);
  assert.ok(calls[1].killed);
  calls[2].done(null, "[]");
  calls[1].done(null, output);
  assert.deepEqual(results.get(doc.uri), []);
  config.lint = false;
  handlers.ChangeConfiguration({ affectsConfiguration: (key) => key === "rattle.lint" });
  assert.equal(results.size, 0);
  assert.equal(calls.length, 3);
  config.lint = true;
  const proof = { ...doc, uri: { scheme: "file", fsPath: path.resolve("Lib.antt") } };
  handlers.OpenTextDocument(proof);
  handlers.CloseTextDocument(proof);
  assert.ok(calls[3].killed);
  calls[3].done(null, output);
  assert.equal(results.size, 0);
  handlers.SaveTextDocument(doc);
  context.subscriptions.at(-1).dispose();
  assert.ok(calls[4].killed);
});
