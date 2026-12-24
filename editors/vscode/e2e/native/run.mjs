// SPDX-License-Identifier: Apache-2.0
// Opt-in: opens a VS Code window, using only a temporary profile and fixture copies.
// Requires an Apple Silicon Mac, a built native fork and a working SpecGuard CLI.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const here = path.dirname(fileURLToPath(import.meta.url));
const keys = ["code", "vsix", "rattle-root", "specguard", "python"];
const { values } = parseArgs({
  options: Object.fromEntries([...keys.map(k => [k, { type: "string" }]), ["help", { type: "boolean" }]]),
});
if (values.help || keys.some(k => !values[k])) {
  console.log("node editors/vscode/e2e/native/run.mjs --code 'Visual Studio Code.app' --vsix FILE --rattle-root DIR --specguard EXE --python EXE");
  process.exit(values.help ? 0 : 2);
}
if (process.platform !== "darwin" || process.arch !== "arm64") throw new Error("Use ARM64 Node on an Apple Silicon Mac.");
for (const k of keys) values[k] = path.resolve(values[k]);
const bundle = path.join(values.code, "Contents");
const cli = path.join(bundle, "Resources/app/bin/code");
const app = ["Code", "Electron"].map(name => path.join(bundle, "MacOS", name)).find(p => fs.existsSync(p));
if (!app || !values.vsix.endsWith(".vsix")) throw new Error("Specify the VS Code .app bundle and packaged .vsix.");
fs.accessSync(values.vsix, fs.constants.R_OK);
for (const p of [cli, app, values.specguard, values.python, path.join(values["rattle-root"], "build/rattle")]) {
  fs.accessSync(p, fs.constants.X_OK);
}
fs.accessSync(path.join(values["rattle-root"], "rattle/bootstrap/macos/prove_macos.py"), fs.constants.R_OK);

// macOS limits the length of VS Code's Unix socket name.
const temp = fs.realpathSync(fs.mkdtempSync("/tmp/rattle-host-"));
const host = path.join(here, "host");
const workspace = path.join(temp, "Rattle.code-workspace");
const report = path.join(temp, "report.json");
const dirs = ["--user-data-dir", path.join(temp, "profile"), "--extensions-dir", path.join(temp, "ext")];
const env = { ...process.env, RATTLE_HOST_REPORT: report };
delete env.ELECTRON_RUN_AS_NODE;
delete env.VSCODE_IPC_HOOK_CLI;

function run(command, args, timeout) {
  const result = spawnSync(command, args, { cwd: temp, env, timeout, encoding: "utf8", maxBuffer: 8 * 1024 * 1024 });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error((result.stdout + result.stderr).slice(-3000) || "VS Code exited unexpectedly");
}

try {
  const copy = (name, folder, files) => {
    fs.mkdirSync(path.join(temp, name));
    for (const file of files) {
      const src = path.resolve(here, "../../../../tests/fixtures/macos", folder, file);
      fs.copyFileSync(src, path.join(temp, name, file));
    }
    return { path: name };
  };
  fs.writeFileSync(workspace, JSON.stringify({
    folders: [copy("Binary search", "binary-search", ["search.rt", "Lib.antt", "Invariants.antt"]),
      copy("Bump", "bump", ["checked.rt", "Lib.antt"])],
    settings: {
      "rattle.macosRoot": values["rattle-root"], "rattle.macosPython": values.python,
      "rattle.specGuard": values.specguard, "files.autoSave": "off", "workbench.startupEditor": "none",
      "rattle.proofOnSave": true, "rattle.checkOnChange": true, "rattle.lint": true, "rattle.codeLens": true,
    },
  }));
  run(cli, [...dirs, "--install-extension", values.vsix], 60_000);
  // The trust prompt is suppressed only in this fresh test profile.
  run(app, [...dirs, workspace, "--extensionDevelopmentPath=" + host,
    "--extensionTestsPath=" + path.join(host, "check.js"), "--disable-workspace-trust",
    "--skip-welcome", "--skip-release-notes", "--disable-telemetry", "--disable-updates"], 1_200_000);
  const result = JSON.parse(fs.readFileSync(report, "utf8"));
  if (!result.done || result.passed.length !== 10) throw new Error("Incomplete VS Code test report");
  console.log("VS Code", result.vscode, "on", result.platform, "with extension", result.extension);
  for (const step of result.passed) console.log("  ok  ", step);
} catch (error) {
  if (fs.existsSync(report)) console.error(fs.readFileSync(report, "utf8"));
  throw error;
} finally {
  fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
}
