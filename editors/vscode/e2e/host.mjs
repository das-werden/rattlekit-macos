// Checks a packaged .vsix in the VS Code of this computer, on Linux, macOS or Windows: installs it
// in a new profile, opens a crate, and runs host/check.js inside. It needs nothing but Node, or
// VS Code itself as Node (ELECTRON_RUN_AS_NODE=1), and touches no profile of yours.
//
//   node host.mjs --vsix rattle-language-support-darwin-arm64-0.2.0.vsix [--code PATH]
//
// PATH is VS Code's program: `code` in a Linux tarball, `Code.exe`, or
// `/Applications/Visual Studio Code.app/Contents/MacOS/Electron` (the default on a Mac).
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const option = (name) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? path.resolve(process.argv[i + 1]) : undefined;
};
const vsix = option("vsix");
if (!vsix) throw new Error("usage: node host.mjs --vsix FILE.vsix [--code PATH]");
const mac = "/Applications/Visual Studio Code.app/Contents/MacOS/Electron";
const code = option("code") ?? (process.platform === "darwin" ? mac : path.join(os.homedir(), "tools/vscode-e2e/VSCode-linux-x64/code"));

// VS Code's command line is a script of its own; its place differs by system and version.
function cli() {
  const roots = process.platform === "darwin" ? [path.resolve(code, "../../Resources/app")] : [path.resolve(code, "../resources/app")];
  // Windows and newer Linux builds keep the app in a folder named by the commit.
  for (const d of fs.readdirSync(path.dirname(code))) roots.push(path.join(path.dirname(code), d, "resources/app"));
  const found = roots.map((r) => path.join(r, "out/cli.js")).find((f) => fs.existsSync(f));
  if (!found) throw new Error(`no out/cli.js near ${code}`);
  return found;
}

const work = fs.mkdtempSync(path.join(os.tmpdir(), "rattle host "));
const crate = path.join(work, "crate");
const report = path.join(work, "report.json");
let failed = false;
try {
  fs.cpSync([path.join(here, "accounts"), path.resolve(here, "../../../tests/fixtures/accounts")].find((d) => fs.existsSync(d)), crate, { recursive: true });
  fs.writeFileSync(path.join(crate, "MODULE.bazel"), 'module(name = "accounts")\nbazel_dep(name = "rattle")\n');
  const dirs = ["--user-data-dir", path.join(work, "user"), "--extensions-dir", path.join(work, "ext")];
  const env = { ...process.env, RATTLE_HOST_REPORT: report };
  const install = spawnSync(code, [cli(), ...dirs, "--install-extension", vsix], { env: { ...env, ELECTRON_RUN_AS_NODE: "1" }, encoding: "utf8" });
  console.log((install.stdout + install.stderr).trim());
  delete env.ELECTRON_RUN_AS_NODE;
  const args = [crate, ...dirs, `--extensionDevelopmentPath=${path.join(here, "host")}`, `--extensionTestsPath=${path.join(here, "host/check.js")}`];
  args.push("--disable-workspace-trust", "--skip-welcome", "--skip-release-notes", "--disable-gpu", "--disable-updates", "--disable-telemetry");
  if (process.platform === "linux") args.push("--no-sandbox", "--ozone-platform=x11");
  const run = spawnSync(code, args, { env, encoding: "utf8", timeout: 170_000 });
  if (!fs.existsSync(report)) throw new Error(`VS Code made no report (exit ${run.status}, ${run.signal ?? run.error ?? ""})\n${(run.stdout + run.stderr).slice(-3000)}`);
  const r = JSON.parse(fs.readFileSync(report, "utf8"));
  console.log(`VS Code ${r.vscode} on ${r.platform}, extension ${r.extension}`);
  for (const p of r.passed) console.log("  ok  ", p);
  for (const f of r.failed) console.log("  FAIL", f);
  failed = r.failed.length > 0;
} catch (e) {
  console.error(e.message);
  failed = true;
} finally {
  fs.rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}
process.exit(failed ? 1 : 0);
