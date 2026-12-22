// Rattle Language Support (unofficial): starts rattle-ls for .rt files and, when it is found,
// `antt lsp` for .antt files.

const vscode = require("vscode");
const { LanguageClient, TransportKind, State, RevealOutputChannelOn } = require("vscode-languageclient/node");
const { GoalsPanel } = require("./goals");
const { onPath, bundledServer } = require("./find");

/** @type {LanguageClient | undefined} */
let rattleClient;
/** @type {LanguageClient | undefined} */
let anttClient;
/** @type {vscode.StatusBarItem} */
let status;
/** @type {vscode.OutputChannel} */
let output;
/** @type {GoalsPanel} */
let goals;
/** Whether the user was told that the server is missing or broken. Once is enough. */
let toldOfServer = false;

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
    formatter: c.get("formatter") || null,
    parameterHintsCommand: true,
  };
}

/** The rattle-ls to run: the setting, the bundled binary, or the one on PATH. */
function serverPath(context) {
  const configured = vscode.workspace.getConfiguration("rattle").get("server.path");
  return configured || bundledServer(context.extensionPath) || onPath("rattle-ls");
}

function anttPath() {
  return vscode.workspace.getConfiguration("rattle").get("antt.path") || onPath("antt");
}

function showStatus(params) {
  goals.status(params.state);
  const icons = {
    proving: "$(sync~spin)",
    checking: "$(sync~spin)",
    proved: "$(pass-filled)",
    failed: "$(error)",
    error: "$(warning)",
    built: "$(circle-slash)",
    unavailable: "$(info)",
    idle: "$(circle-outline)",
  };
  const short = {
    proving: "proving…",
    checking: "working…",
    proved: "proved",
    failed: params.goals ? `${params.goals} goal${params.goals === 1 ? "" : "s"} open` : `${params.errors} error${params.errors === 1 ? "" : "s"}`,
    error: "check failed",
    built: "built, not proved",
    unavailable: "can't prove here",
    idle: "",
  };
  status.text = `${icons[params.state] || ""} Rattle ${short[params.state] ?? params.state}`.trimEnd();
  status.tooltip = params.message;
  status.backgroundColor = params.state === "failed" ? new vscode.ThemeColor("statusBarItem.errorBackground") : undefined;
  status.show();
  vscode.commands.executeCommand("setContext", "rattle.cannotProve", params.state === "unavailable");
}

async function tellOfServer(message) {
  output.appendLine(message);
  if (toldOfServer) return;
  toldOfServer = true;
  const pick = await vscode.window.showWarningMessage(message, "Open settings");
  if (pick) vscode.commands.executeCommand("workbench.action.openSettings", "rattle.server.path");
}

async function saveDirty(uri) {
  const doc = vscode.workspace.textDocuments.find((d) => d.uri.toString() === uri);
  if (doc?.isDirty) await doc.save();
}

async function startRattle(context) {
  const command = serverPath(context);
  if (!command) {
    tellOfServer("Rattle: this package has no rattle-ls for your computer, so you get highlighting and snippets only. Put rattle-ls (from rattlekit's releases) on PATH, or set rattle.server.path.");
    return;
  }
  const run = { command, transport: TransportKind.stdio };
  rattleClient = new LanguageClient(
    "rattle",
    "Rattle",
    { run, debug: run },
    {
      // For .antt, rattle-ls gives only \name input, and proves again on a save.
      documentSelector: [
        { scheme: "file", language: "rattle" },
        { scheme: "file", language: "antt" },
      ],
      initializationOptions: settings(),
      outputChannel: output,
      revealOutputChannelOn: RevealOutputChannelOn.Never,
      connectionOptions: { maxRestartCount: 2 },
      // A failed start is told once, below.
      initializationFailedHandler: () => false,
      synchronize: { configurationSection: "rattle" },
      middleware: {
        // A lens proves what is on disk, so save first.
        executeCommand: async (name, args, next) => {
          if (name === "rattle-ls.prove" && args[0]) await saveDirty(String(args[0]));
          return next(name, args);
        },
      },
    },
  );
  rattleClient.onNotification("rattle/status", showStatus);
  rattleClient.onNotification("rattle/goals", (crate) => goals.take(crate));
  rattleClient.onDidChangeState((e) => {
    if (e.newState === State.Stopped) goals.status("idle");
  });
  await rattleClient.start();
  status.text = "$(circle-outline) Rattle";
  status.tooltip = "rattle-ls is running. Save a .rt file to check its proofs.";
  status.show();
}

async function startAntt() {
  const command = anttPath();
  if (!command) {
    output.appendLine("antt was not found; .antt files get highlighting and \\name input only. Set rattle.antt.path to use `antt lsp`.");
    return;
  }
  anttClient = new LanguageClient(
    "antt",
    "AnTT",
    { command, args: ["lsp"], transport: TransportKind.stdio },
    {
      documentSelector: [{ scheme: "file", language: "antt" }],
      outputChannel: output,
      revealOutputChannelOn: RevealOutputChannelOn.Never,
      initializationFailedHandler: () => false,
    },
  );
  await anttClient.start();
}

async function start(context) {
  try {
    await startRattle(context);
  } catch (e) {
    rattleClient = undefined;
    tellOfServer(`Rattle: rattle-ls did not start (${e.message ?? e}). You get highlighting and snippets only.`);
  }
  try {
    await startAntt();
  } catch (e) {
    anttClient = undefined;
    output.appendLine(`antt lsp failed to start: ${e}`);
  }
}

async function stop() {
  const clients = [rattleClient, anttClient];
  rattleClient = anttClient = undefined;
  // A client that never started throws here; there is nothing to stop.
  await Promise.all(clients.map((c) => c?.stop().catch(() => {})));
}

/** Saves the file, then asks for a proof of its crate, or of one function. */
async function prove(uri, more = {}) {
  const editor = vscode.window.activeTextEditor;
  const target = typeof uri === "string" ? uri : uri?.toString?.() || editor?.document.uri.toString();
  if (!target) return;
  if (!rattleClient) return tellOfServer("Rattle: rattle-ls is not running, so nothing can be proved. See the output of Rattle.");
  await saveDirty(target);
  await rattleClient.sendRequest("rattle/prove", { uri: target, ...more });
}

async function activate(context) {
  output = vscode.window.createOutputChannel("Rattle");
  status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
  status.command = "rattle.showOutput";
  goals = new GoalsPanel(vscode);
  context.subscriptions.push(output, status, goals);

  context.subscriptions.push(
    vscode.commands.registerCommand("rattle.prove", (uri) => prove(uri instanceof vscode.Uri || typeof uri === "string" ? uri : undefined)),
    vscode.commands.registerCommand("rattle.proveFunction", (row) => {
      // From the panel's row, or for the function at the cursor.
      if (row?.fn) return prove(row.fn.location.uri, { function: row.fn.compilerName });
      const editor = vscode.window.activeTextEditor;
      if (editor?.document.languageId !== "rattle") return;
      const { line, character } = editor.selection.active;
      return prove(editor.document.uri, { position: { line, character } });
    }),
    vscode.commands.registerCommand("rattle.goals.open", async (location) => {
      const { start, end } = location.range;
      const selection = new vscode.Range(start.line, start.character, end.line, end.character);
      await vscode.window.showTextDocument(vscode.Uri.parse(location.uri), { selection, preserveFocus: false });
    }),
    vscode.commands.registerCommand("rattle.restartServer", async () => {
      await stop();
      toldOfServer = false;
      await start(context);
    }),
    vscode.commands.registerCommand("rattle.showOutput", () => output.show(true)),
  );
  await start(context);
}

module.exports = { activate, deactivate: stop };
