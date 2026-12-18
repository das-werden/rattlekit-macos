// End-to-end check of the packaged extension in real VS Code, in a clean profile:
//
// 1. Installs the .vsix into a fresh user-data and extensions folder.
// 2. Copies the sorted_search fixture into the Rattle module as `binary_search`, with a bug
//    (`return Some(low)` in place of `return Some(mid)`).
// 3. Opens it in VS Code (dark theme), proves it, and waits for the red squiggle.
// 4. Checks that the squiggle is on line 20 and that its hover names the goal.
// 5. Saves screenshots to docs/media/.
//
// Run under a display: `xvfb-run -a -s "-screen 0 3200x2000x24" node run.mjs`.
// Env: VSCODE (the `code` executable of a VS Code tarball), RATTLE_SRC, RATTLE_BAZEL, VSIX.

import { _electron as electron } from "playwright-core";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../../..");
const home = os.homedir();
const vscodeDir = process.env.VSCODE_DIR || path.join(home, "tools/vscode-e2e/VSCode-linux-x64");
const rattle = process.env.RATTLE_SRC || path.join(home, "tools/rattle-try/src/rattle");
const bazel = process.env.RATTLE_BAZEL || path.join(home, "tools/rattle-try/bazel");
const vsix = process.env.VSIX || fs.readdirSync(path.join(repo, "editors/vscode")).filter((f) => f.endsWith(".vsix")).map((f) => path.join(repo, "editors/vscode", f))[0];
const media = path.join(repo, "docs/media");
const scale = Number(process.env.SCALE || 1);
const [winW, winH] = (process.env.WINDOW || "1600x1000").split("x").map(Number);

const x11Env = { ...process.env };
delete x11Env.WAYLAND_DISPLAY;

function log(...a) {
  console.log("[e2e]", ...a);
}

// A clean profile.
const profile = fs.mkdtempSync(path.join(os.tmpdir(), "rattle-vscode-"));
const userData = path.join(profile, "user-data");
const extensions = path.join(profile, "extensions");
fs.mkdirSync(path.join(userData, "User"), { recursive: true });
fs.writeFileSync(
  path.join(userData, "User", "settings.json"),
  JSON.stringify(
    {
      "workbench.colorTheme": "Default Dark Modern",
      "workbench.startupEditor": "none",
      "workbench.tips.enabled": false,
      "workbench.enableExperiments": false,
      "workbench.layoutControl.enabled": false,
      "workbench.editor.enablePreview": false,
      "window.commandCenter": false,
      "window.menuBarVisibility": "compact",
      "chat.commandCenter.enabled": false,
      "chat.disableAIFeatures": true,
      "editor.fontSize": 15,
      "editor.lineHeight": 22,
      "editor.minimap.enabled": false,
      "editor.hover.delay": 150,
      "editor.hover.sticky": true,
      "editor.hover.above": false,
      "editor.unicodeHighlight.ambiguousCharacters": false,
      "editor.unicodeHighlight.invisibleCharacters": false,
      "window.restoreWindows": "none",
      "window.newWindowDimensions": "default",
      "workbench.secondarySideBar.defaultVisibility": "hidden",
      "workbench.auxiliaryBar.visible": false,
      "chat.agent.enabled": false,
      "editor.renderWhitespace": "none",
      "editor.stickyScroll.enabled": false,
      "editor.guides.indentation": false,
      "breadcrumbs.enabled": false,
      "telemetry.telemetryLevel": "off",
      "update.mode": "none",
      "extensions.ignoreRecommendations": true,
      "extensions.autoCheckUpdates": false,
      "security.workspace.trust.enabled": false,
      "git.enabled": false,
      "rattle.bazel": bazel,
      "rattle.niceness": 10,
    },
    null,
    2,
  ),
);
const code = path.join(vscodeDir, "bin/code");
log("installing", vsix);
execFileSync(code, ["--user-data-dir", userData, "--extensions-dir", extensions, "--install-extension", vsix], { stdio: "inherit" });
const listed = execFileSync(code, ["--user-data-dir", userData, "--extensions-dir", extensions, "--list-extensions"], { encoding: "utf8" });
if (!listed.includes("ohernandezdev.rattle-language-support")) throw new Error(`not installed: ${listed}`);

// The demo crate, with a bug.
const name = "binary_search";
const pkg = path.join(rattle, "tests/programs", name);
if (fs.existsSync(pkg)) throw new Error(`${pkg} exists; remove it first`);
fs.cpSync(path.join(repo, "tests/fixtures/sorted_search"), pkg, { recursive: true });
for (const rel of ["BUILD.bazel", "proofs/Lib.antt", "proofs/Invariants.antt"]) {
  const p = path.join(pkg, rel);
  fs.writeFileSync(p, fs.readFileSync(p, "utf8").replaceAll("sorted_search", name));
}
const main = path.join(pkg, "src/main.rt");
fs.writeFileSync(main, fs.readFileSync(main, "utf8").replace("return Some(mid);", "return Some(low);"));

let app;
let failed = false;
try {
  app = await electron.launch({
    executablePath: path.join(vscodeDir, "code"),
    args: [
      "--user-data-dir", userData,
      "--extensions-dir", extensions,
      "--disable-gpu",
      "--ozone-platform=x11",
      "--disable-workspace-trust",
      "--skip-welcome",
      "--skip-release-notes",
      "--no-sandbox",
      `--force-device-scale-factor=${scale}`,
      pkg,
      main,
    ],
    env: { ...x11Env, VSCODE_SKIP_PRELAUNCH: "1" },
    timeout: 120_000,
  });
  const win = await app.firstWindow();
  await win.waitForSelector(".monaco-editor .view-lines", { timeout: 120_000 });
  log("editor open");
  for (let i = 0; i < 5; i++) {
    const size = await app.evaluate(({ BrowserWindow }, arg) => {
      const w = BrowserWindow.getAllWindows()[0];
      if (w.isMaximized()) w.unmaximize();
      w.setResizable(true);
      w.setBounds({ x: 0, y: 0, width: arg[0], height: arg[1] });
      return w.getContentSize();
    }, [winW, winH]);
    await win.waitForTimeout(700);
    const inner = await win.evaluate(() => [window.innerWidth, window.innerHeight]);
    log("window", size, "viewport", inner);
    if (Math.abs(inner[0] - winW) < 40) break;
  }
  // Hide the side bar for a clean shot.
  await win.waitForTimeout(1500);
  await win.keyboard.press("Control+B");
  await win.waitForSelector("text=Rattle", { timeout: 60_000 });

  // Prove: the command palette's "Rattle: Prove this crate now".
  await win.keyboard.press("Control+Home");
  await win.keyboard.press("F1");
  await win.keyboard.type("Rattle: Prove this crate now");
  await win.waitForTimeout(500);
  await win.keyboard.press("Enter");
  log("proving");
  const squiggle = win.locator(".monaco-editor .squiggly-error").first();
  await squiggle.waitFor({ state: "attached", timeout: 600_000 });
  await win.waitForTimeout(1500);
  log("squiggle shown");

  // Which line: the squiggle's top against the line numbers.
  const line = await win.evaluate(() => {
    const sq = document.querySelector(".monaco-editor .squiggly-error");
    const top = sq.getBoundingClientRect().top;
    const nums = [...document.querySelectorAll(".monaco-editor .line-numbers")];
    let best = null;
    for (const n of nums) {
      const d = Math.abs(n.getBoundingClientRect().top - top);
      if (!best || d < best.d) best = { d, line: Number(n.textContent.trim()) };
    }
    return best && best.line;
  });
  if (line !== 20) throw new Error(`squiggle on line ${line}, expected 20`);
  log("squiggle on line", line);

  const statusText = await win.locator(".statusbar").innerText();
  if (!/goal/.test(statusText)) throw new Error(`status bar: ${statusText}`);

  // Shot 1: the whole window with the squiggle and code lens.
  fs.mkdirSync(media, { recursive: true });
  await win.screenshot({ path: path.join(media, "vscode-squiggle.png") });

  // Hover the squiggle for the goal's message.
  const box = await squiggle.boundingBox();
  await win.mouse.move(box.x + box.width / 2, box.y + box.height / 2 - 4);
  const hover = win.locator(".monaco-hover:not(.hidden)").first();
  await hover.waitFor({ state: "visible", timeout: 30_000 });
  await win.waitForTimeout(800);
  const hoverText = await hover.innerText();
  if (!hoverText.includes("returns-then-x-key-clause-hit")) throw new Error(`hover: ${hoverText}`);
  if (!hoverText.includes("get_elem? items.now i ≡ Some key")) throw new Error(`hover: ${hoverText}`);
  log("hover names the goal");
  await win.screenshot({ path: path.join(media, "vscode-goal-hover.png") });

  // Shot 3: hover over the call to `search` in main, for its contract.
  await win.mouse.move(5, 5);
  await win.waitForTimeout(500);
  const call = win.locator(".view-line span", { hasText: /^search$/ }).last();
  const cb = await call.boundingBox();
  await win.mouse.move(cb.x + cb.width / 2, cb.y + cb.height / 2);
  const hover2 = win.locator(".monaco-hover:not(.hidden)").first();
  await hover2.waitFor({ state: "visible", timeout: 30_000 });
  await win.waitForTimeout(800);
  const contract = await hover2.innerText();
  if (!contract.includes("requires sorted")) throw new Error(`contract hover: ${contract}`);
  log("hover shows the contract");
  await win.screenshot({ path: path.join(media, "vscode-contract-hover.png") });
  log("screenshots in", media);
} catch (e) {
  failed = true;
  console.error("[e2e] FAILED:", e);
  try {
    const win = await app?.firstWindow();
    await win?.screenshot({ path: path.join(profile, "failure.png") });
    console.error("[e2e] failure screenshot:", path.join(profile, "failure.png"));
  } catch {}
} finally {
  await app?.close().catch(() => {});
  fs.rmSync(pkg, { recursive: true, force: true });
  if (!failed) fs.rmSync(profile, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
