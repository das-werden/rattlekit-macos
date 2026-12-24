// Modified by das-werden for native macOS support in rattlekit-macos.
// Rattle Language Support (unofficial): starts rattle-ls for .rt files and, when it is found,
// `antt lsp` for .antt files.

const vscode = require("vscode");
const { LanguageClient, TransportKind, State, RevealOutputChannelOn, ErrorAction, CloseAction } = require("vscode-languageclient/node");
const { GoalsPanel } = require("./goals");
const { activateSpecGuard } = require("./specguard");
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
    macosRoot: c.get("macosRoot") || null,
    macosPython: c.get("macosPython") || "/opt/homebrew/bin/python3",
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
    partly: "$(pass)",
    changed: "$(history)",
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
    partly: "not all proved yet",
    changed: "save to prove",
    built: "built, not proved",
    unavailable: "can't prove here",
    idle: "",
  };
  const label = settings().macosRoot && params.label ? params.label : "Rattle";
  status.text = `${icons[params.state] || ""} ${label} ${short[params.state] ?? params.state}`.trimEnd();
  status.tooltip = params.message;
  status.backgroundColor = params.state === "failed" ? new vscode.ThemeColor("statusBarItem.errorBackground") : undefined;
  status.show();
}

async function tellOfServer(message) {
  output.appendLine(message);
  if (toldOfServer) return;
  toldOfServer = true;
  const pick = await vscode.window.showWarningMessage(message, "Open settings");
  if (pick) vscode.commands.executeCommand("workbench.action.openSettings", "rattle.server.path");
}

/**
 * A client whose own troubles go to the output only. The library shows a message for each stop,
 * each restart and each failed start; this extension says one thing, once.
 */
class QuietClient extends LanguageClient {
  error(message, data) {
    super.error(message, data, false);
  }
  warn(message, data) {
    super.warn(message, data, false);
  }
  info(message, data) {
    super.info(message, data, false);
  }
}

/** When a server that ran stops: starts it again, twice, then calls `giveUp`. */
function onTrouble(giveUp) {
  let ran = false;
  let stops = 0;
  return {
    started: () => (ran = true),
    error: () => ({ action: ErrorAction.Continue, handled: true }),
    closed: () => {
      stops += 1;
      if (ran && stops <= 2) return { action: CloseAction.Restart, handled: true };
      // If it never ran, `start` rejects, and its caller tells of it.
      if (ran) giveUp();
      return { action: CloseAction.DoNotRestart, handled: true };
    },
  };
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
  const trouble = onTrouble(() => {
    rattleClient = undefined;
    goals.status("idle");
    status.hide();
    tellOfServer("Rattle: rattle-ls keeps stopping, so it was left off. You get highlighting and snippets only. Rattle: Restart language server tries again.");
  });
  const client = (rattleClient = new QuietClient(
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
      errorHandler: trouble,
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
  ));
  client.onNotification("rattle/status", showStatus);
  client.onNotification("rattle/goals", (crate) => goals.take(crate));
  client.onNotification("rattle/nativeResult", (crate) => {
    goals.take(crate);
    if (crate.state === "gone") {
      const last = goals.crates.values().next().value;
      if (!last) status.hide();
      else showStatus({ ...last, message: last.name + " · " + last.state });
    }
  });
  client.onDidChangeState((e) => {
    if (e.newState === State.Stopped) goals.status("idle");
  });
  await client.start();
  trouble.started();
  status.text = "$(circle-outline) Rattle";
  status.tooltip = "rattle-ls is running. Save a .rt file to check its proofs.";
  status.show();
}

async function startAntt() {
  // These proofs import modules produced during 'theorem'. Standalone antt lsp
  // would see a different project and report missing modules on valid proofs.
  if (settings().macosRoot) return;
  const command = anttPath();
  if (!command) {
    output.appendLine("antt was not found; .antt files get highlighting and \\name input only. Set rattle.antt.path to use `antt lsp`.");
    return;
  }
  const trouble = onTrouble(() => output.appendLine("antt lsp keeps stopping; .antt files get highlighting and \\name input only."));
  anttClient = new QuietClient(
    "antt",
    "AnTT",
    { command, args: ["lsp"], transport: TransportKind.stdio },
    {
      documentSelector: [{ scheme: "file", language: "antt" }],
      outputChannel: output,
      revealOutputChannelOn: RevealOutputChannelOn.Never,
      errorHandler: trouble,
      initializationFailedHandler: () => false,
    },
  );
  await anttClient.start();
  trouble.started();
}

async function start(context) {
  try {
    await startRattle(context);
  } catch (e) {
    rattleClient = undefined;
    output.appendLine(String(e));
    tellOfServer("Rattle: rattle-ls did not start, so you get highlighting and snippets only. The output of Rattle says why.");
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

/**
 * `\to` and then a space, typed faster than the list of signs opens: replaces it all the same.
 * The server knows whether the text is AnTT, where `\to` means a sign, or a string of Rust.
 */
async function replaceSign(event) {
  const change = event.contentChanges[0];
  if (!rattleClient || event.contentChanges.length !== 1 || !/^[\s(),;]$/.test(change.text)) return;
  if (!["rattle", "antt"].includes(event.document.languageId) || event.reason !== undefined) return;
  const editor = vscode.window.activeTextEditor;
  if (editor?.document !== event.document || editor.selections.length !== 1) return;
  const end = change.range.start;
  const typed = event.document.lineAt(end.line).text.slice(0, end.character);
  if (!/\\\S+$/.test(typed)) return;
  const sign = await rattleClient.sendRequest("rattle/sign", { uri: event.document.uri.toString(), position: { line: end.line, character: end.character } });
  if (!sign) return;
  replacing = replacing.then(() => putSign(editor, end.line, sign.range.start.character, sign.typed, sign.text)).catch(() => {});
}

/** Signs go in one at a time, since each moves the text after it. */
let replacing = Promise.resolve();

/** VS Code refuses an edit made against a text that has changed since, as when someone types on. */
async function putSign(editor, line, character, typed, text) {
  for (let tries = 0; tries < 20; tries++) {
    // Only signs to its left can have moved it, and they make it shorter.
    const at = editor.document.lineAt(line).text.lastIndexOf(typed, character);
    if (at < 0) return;
    const range = new vscode.Range(line, at, line, at + typed.length);
    if (await editor.edit((e) => e.replace(range, text), { undoStopBefore: true, undoStopAfter: false })) return;
    await new Promise((ok) => setTimeout(ok, 20));
  }
}

async function activate(context) {
  activateSpecGuard(vscode, context);
  output = vscode.window.createOutputChannel("Rattle");
  status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
  status.command = "rattle.showOutput";
  goals = new GoalsPanel(vscode);
  // For the panel's words and the menus; rattle-ls decides for itself, by the same rule.
  const platform = process.env.RATTLE_LS_PLATFORM ?? `${process.platform}-${process.arch}`;
  function setPlatform() {
    const native = !!settings().macosRoot;
    vscode.commands.executeCommand("setContext", "rattle.native", native);
    vscode.commands.executeCommand("setContext", "rattle.cannotProve", !native && !/^linux-(x64|x86_64)$/.test(platform));
  }
  setPlatform();
  context.subscriptions.push(vscode.workspace.onDidChangeConfiguration(e => {
    if (e.affectsConfiguration("rattle.macosRoot")) setPlatform();
  }));
  context.subscriptions.push(
    output,
    status,
    goals,
    vscode.workspace.onDidChangeTextDocument((e) => void replaceSign(e).catch(() => {})),
  );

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
