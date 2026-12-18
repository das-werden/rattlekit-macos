// Rattle Language Support (unofficial): starts rattle-ls for .rt files and, when it is found,
// `antt lsp` for .antt files.

const vscode = require("vscode");
const fs = require("node:fs");
const path = require("node:path");
const cp = require("node:child_process");
const { LanguageClient, TransportKind, State } = require("vscode-languageclient/node");

/** @type {LanguageClient | undefined} */
let rattleClient;
/** @type {LanguageClient | undefined} */
let anttClient;
/** @type {vscode.StatusBarItem} */
let status;
/** @type {vscode.OutputChannel} */
let output;

function settings() {
  const c = vscode.workspace.getConfiguration("rattle");
  return {
    bazel: c.get("bazel") || "bazel",
    proofMode: c.get("proofMode") || "dev",
    proofOnSave: c.get("proofOnSave", true),
    checkOnChange: c.get("checkOnChange", true),
    compiler: c.get("compiler") || null,
    bazelArgs: c.get("bazelArgs") || [],
    niceness: c.get("niceness") || 0,
    timeoutSecs: c.get("timeoutSecs") || 900,
    codeLens: c.get("codeLens", true),
    lint: c.get("lint", true),
  };
}

function onPath(name) {
  const r = cp.spawnSync("sh", ["-c", `command -v ${name}`], { encoding: "utf8" });
  const p = (r.stdout || "").trim();
  return r.status === 0 && p ? p : undefined;
}

/** The rattle-ls to run: the setting, the bundled binary, or the one on PATH. */
function serverPath(context) {
  const configured = vscode.workspace.getConfiguration("rattle").get("server.path");
  if (configured) return configured;
  const bundled = context.asAbsolutePath(path.join("server", "rattle-ls"));
  if (fs.existsSync(bundled)) return bundled;
  return onPath("rattle-ls");
}

function anttPath() {
  const configured = vscode.workspace.getConfiguration("rattle").get("antt.path");
  if (configured) return configured;
  return onPath("antt");
}

function showStatus(params) {
  const icons = { proving: "$(sync~spin)", checking: "$(sync~spin)", proved: "$(pass-filled)", failed: "$(error)", error: "$(warning)", idle: "$(circle-outline)" };
  const short = {
    proving: "proving…",
    proved: "proved",
    failed: params.goals ? `${params.goals} goal${params.goals === 1 ? "" : "s"} open` : `${params.errors} error${params.errors === 1 ? "" : "s"}`,
    error: "check failed",
  };
  status.text = `${icons[params.state] || ""} Rattle ${short[params.state] || params.state}`;
  status.tooltip = params.message;
  status.backgroundColor = params.state === "failed" ? new vscode.ThemeColor("statusBarItem.errorBackground") : undefined;
  status.show();
}

async function startRattle(context) {
  const command = serverPath(context);
  if (!command) {
    const pick = await vscode.window.showWarningMessage(
      "Rattle: rattle-ls was not found. Install it (cargo install --path crates/rattle-ls in rattlekit) or set rattle.server.path.",
      "Open settings",
    );
    if (pick) vscode.commands.executeCommand("workbench.action.openSettings", "rattle.server.path");
    return;
  }
  const serverOptions = { run: { command, transport: TransportKind.stdio }, debug: { command, transport: TransportKind.stdio } };
  const clientOptions = {
    documentSelector: [{ scheme: "file", language: "rattle" }],
    initializationOptions: settings(),
    outputChannel: output,
    synchronize: { configurationSection: "rattle" },
  };
  rattleClient = new LanguageClient("rattle", "Rattle", serverOptions, clientOptions);
  rattleClient.onDidChangeState((e) => {
    if (e.newState === State.Running) {
      rattleClient.onNotification("rattle/status", showStatus);
    }
  });
  await rattleClient.start();
  status.text = "$(circle-outline) Rattle";
  status.tooltip = "rattle-ls is running. Save a .rt file to check its proofs.";
  status.show();
}

async function startAntt() {
  const command = anttPath();
  if (!command) {
    output.appendLine("antt was not found; .antt files get highlighting only. Set rattle.antt.path to use `antt lsp`.");
    return;
  }
  const serverOptions = { command, args: ["lsp"], transport: TransportKind.stdio };
  anttClient = new LanguageClient("antt", "AnTT", serverOptions, {
    documentSelector: [{ scheme: "file", language: "antt" }],
    outputChannel: output,
  });
  await anttClient.start();
}

async function activate(context) {
  output = vscode.window.createOutputChannel("Rattle");
  status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
  status.command = "rattle.showOutput";
  context.subscriptions.push(output, status);

  context.subscriptions.push(
    vscode.commands.registerCommand("rattle.prove", async (uri) => {
      const target = typeof uri === "string" ? uri : (uri && uri.toString()) || vscode.window.activeTextEditor?.document.uri.toString();
      if (!rattleClient || !target) return;
      const doc = vscode.workspace.textDocuments.find((d) => d.uri.toString() === target);
      if (doc && doc.isDirty) await doc.save();
      else await rattleClient.sendRequest("rattle/prove", { uri: target });
    }),
    vscode.commands.registerCommand("rattle.restartServer", async () => {
      if (rattleClient) await rattleClient.stop();
      if (anttClient) await anttClient.stop();
      await startRattle(context);
      await startAntt();
    }),
    vscode.commands.registerCommand("rattle.showOutput", () => output.show(true)),
  );

  try {
    await startRattle(context);
  } catch (e) {
    output.appendLine(`rattle-ls failed to start: ${e}`);
  }
  try {
    await startAntt();
  } catch (e) {
    output.appendLine(`antt lsp failed to start: ${e}`);
  }
}

async function deactivate() {
  await Promise.all([rattleClient?.stop(), anttClient?.stop()]);
}

module.exports = { activate, deactivate };
