// SPDX-License-Identifier: Apache-2.0
// SpecGuard reads saved files. Keep its diagnostics separate from rattle-ls's live results.
const childProcess = require("node:child_process");
const path = require("node:path");

function diagnostic(vscode, document, finding) {
  const line = finding.line - 1;
  const text = document.lineAt(line).text;
  // SpecGuard counts Python characters from one. VS Code counts UTF-16 units from zero.
  const column = Array.from(text).slice(0, finding.column - 1).join("").length;
  const token = text.slice(column).match(/^[\p{L}\p{M}\p{N}_]+|^./u)?.[0] ?? "";
  const range = new vscode.Range(line, column, line, column + token.length);
  const levels = vscode.DiagnosticSeverity;
  const severity = { error: levels.Error, warning: levels.Warning, info: levels.Information };
  const result = new vscode.Diagnostic(range, finding.message, severity[finding.severity] ?? levels.Warning);
  result.code = finding.rule_id;
  result.source = "SpecGuard";
  return result;
}

function activateSpecGuard(vscode, context) {
  const { workspace } = vscode;
  const collection = vscode.languages.createDiagnosticCollection("specguard");
  const jobs = new Map();
  const supported = (doc) => doc.uri.scheme === "file" && /\.(rt|antt)$/.test(doc.uri.fsPath);
  function clear(doc) {
    if (!supported(doc)) return;
    const job = jobs.get(doc);
    jobs.delete(doc);
    job?.kill("SIGKILL");
    collection.delete(doc.uri);
  }
  function check(doc) {
    if (!supported(doc)) return;
    clear(doc);
    const config = workspace.getConfiguration("rattle", doc.uri);
    const command = config.get("specGuard");
    if (!workspace.isTrusted || !config.get("lint", true) || doc.isDirty || doc.isClosed) return;
    if (typeof command !== "string" || command.includes("\0") || !path.isAbsolute(command)) return;
    const version = doc.version;
    const args = ["--format", "json", "--fail-on", "never", doc.uri.fsPath];
    const options = { timeout: 10000, killSignal: "SIGKILL", maxBuffer: 4 * 1024 * 1024 };
    const job = childProcess.execFile(command, args, options, (error, stdout) => {
      if (jobs.get(doc) !== job) return;
      jobs.delete(doc);
      if (doc.isClosed || doc.isDirty || doc.version !== version || !workspace.isTrusted) return;
      try {
        if (error) throw error;
        const problems = JSON.parse(stdout).map((finding) => diagnostic(vscode, doc, finding));
        collection.set(doc.uri, problems);
      } catch (e) {
        console.warn("SpecGuard could not check this file", e.message);
      }
    });
    jobs.set(doc, job);
  }
  const refresh = () => workspace.textDocuments.forEach(check);
  context.subscriptions.push(
    collection,
    workspace.onDidOpenTextDocument(check),
    workspace.onDidSaveTextDocument(check),
    workspace.onDidCloseTextDocument(clear),
    workspace.onDidChangeTextDocument((e) => { if (e.contentChanges.length) clear(e.document); }),
    workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration("rattle.specGuard") || e.affectsConfiguration("rattle.lint")) refresh();
    }),
    workspace.onDidGrantWorkspaceTrust(refresh),
    { dispose() {
      for (const job of jobs.values()) job.kill("SIGKILL");
      jobs.clear();
    } },
  );
  refresh();
}

module.exports = { activateSpecGuard };
