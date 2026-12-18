// Records docs/media/x/demo.mp4: VS Code, a clean profile with the packaged extension, the
// binary search fixture already proved; type a bug, save, see the goal, hover it, undo, save.
//
// Run under Xvfb at 1920x1080: `xvfb-run -a -s "-screen 0 1920x1080x24" node demo.mjs OUT.mp4`.
// Needs ffmpeg, VS Code (VSCODE_DIR), a bootstrapped Rattle (RATTLE_SRC) and Bazel (RATTLE_BAZEL).

import { _electron as electron } from "playwright-core";
import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../../..");
const home = os.homedir();
const out = path.resolve(process.argv[2] || path.join(repo, "docs/media/x/demo.mp4"));
const vscodeDir = process.env.VSCODE_DIR || path.join(home, "tools/vscode-e2e/VSCode-linux-x64");
const rattle = process.env.RATTLE_SRC || path.join(home, "tools/rattle-try/src/rattle");
const bazel = process.env.RATTLE_BAZEL || path.join(home, "tools/rattle-try/bazel");
const vsix = fs.readdirSync(path.join(repo, "editors/vscode")).filter((f) => f.endsWith(".vsix")).map((f) => path.join(repo, "editors/vscode", f))[0];
const display = process.env.DISPLAY;
const x11Env = { ...process.env };
delete x11Env.WAYLAND_DISPLAY;
const log = (...a) => console.log("[demo]", ...a);

const profile = fs.mkdtempSync(path.join(os.tmpdir(), "rattle-demo-"));
const userData = path.join(profile, "user-data");
const extensions = path.join(profile, "extensions");
fs.mkdirSync(path.join(userData, "User"), { recursive: true });
fs.writeFileSync(
  path.join(userData, "User", "settings.json"),
  JSON.stringify({
    "workbench.colorTheme": "Default Dark Modern",
    "workbench.startupEditor": "none",
    "workbench.tips.enabled": false,
    "workbench.layoutControl.enabled": false,
    "workbench.secondarySideBar.defaultVisibility": "hidden",
    "window.commandCenter": false,
    "window.zoomLevel": 2,
    "chat.disableAIFeatures": true,
    "editor.fontSize": 18,
    "editor.minimap.enabled": false,
    "editor.hover.delay": 200,
    "editor.hover.above": false,
    "editor.hover.sticky": true,
    "editor.stickyScroll.enabled": false,
    "editor.guides.indentation": false,
    "editor.unicodeHighlight.ambiguousCharacters": false,
    "editor.renderLineHighlight": "none",
    "editor.cursorBlinking": "solid",
    "editor.quickSuggestions": { "other": false, "comments": false, "strings": false },
    "editor.suggestOnTriggerCharacters": false,
    "editor.wordBasedSuggestions": "off",
    "editor.parameterHints.enabled": false,
    "editor.occurrencesHighlight": "off",
    "breadcrumbs.enabled": false,
    "telemetry.telemetryLevel": "off",
    "update.mode": "none",
    "extensions.ignoreRecommendations": true,
    "extensions.autoCheckUpdates": false,
    "security.workspace.trust.enabled": false,
    "git.enabled": false,
    "rattle.bazel": bazel,
    "rattle.niceness": 10,
  }),
);
const code = path.join(vscodeDir, "bin/code");
execFileSync(code, ["--user-data-dir", userData, "--extensions-dir", extensions, "--install-extension", vsix], { stdio: "inherit" });

const name = "binary_search";
const pkg = path.join(rattle, "tests/programs", name);
if (fs.existsSync(pkg)) throw new Error(`${pkg} exists; remove it first`);
fs.cpSync(path.join(repo, "tests/fixtures/sorted_search"), pkg, { recursive: true });
for (const rel of ["BUILD.bazel", "proofs/Lib.antt", "proofs/Invariants.antt"]) {
  const p = path.join(pkg, rel);
  fs.writeFileSync(p, fs.readFileSync(p, "utf8").replaceAll("sorted_search", name));
}
const main = path.join(pkg, "src/main.rt");

let app;
let ffmpeg;
let failed = false;
const marks = {};
try {
  app = await electron.launch({
    executablePath: path.join(vscodeDir, "code"),
    args: ["--user-data-dir", userData, "--extensions-dir", extensions, "--disable-gpu", "--ozone-platform=x11", "--disable-workspace-trust", "--skip-welcome", "--skip-release-notes", "--no-sandbox", pkg, main],
    env: x11Env,
    timeout: 120_000,
  });
  const win = await app.firstWindow();
  await win.waitForSelector(".monaco-editor .view-lines", { timeout: 120_000 });
  for (let i = 0; i < 5; i++) {
    await app.evaluate(({ BrowserWindow }) => {
      const w = BrowserWindow.getAllWindows()[0];
      if (w.isMaximized()) w.unmaximize();
      w.setBounds({ x: 0, y: 0, width: 1920, height: 1080 });
    });
    await win.waitForTimeout(600);
    const inner = await win.evaluate(() => [window.innerWidth, window.innerHeight]);
    if (Math.abs(inner[0] - 1920) < 30) break;
  }
  await win.waitForTimeout(1500);
  await win.keyboard.press("Control+B");
  await win.waitForSelector("text=Rattle", { timeout: 60_000 });

  // Prove first, off camera.
  await win.keyboard.press("F1");
  await win.keyboard.type("Rattle: Prove this crate now");
  await win.waitForTimeout(400);
  await win.keyboard.press("Enter");
  await win.locator(".statusbar", { hasText: "Rattle proved" }).waitFor({ timeout: 600_000 });
  // Line 7 at the top, the cursor at the start of the file, the mouse out of the way.
  await win.keyboard.press("Control+Home");
  for (let i = 0; i < 6; i++) await win.keyboard.press("Control+ArrowDown");
  await win.mouse.move(1700, 700);
  await win.waitForTimeout(1500);
  log("proved; recording");

  // Record the screen.
  const raw = path.join(profile, "raw.mp4");
  ffmpeg = spawn("ffmpeg", ["-loglevel", "error", "-y", "-f", "x11grab", "-framerate", "30", "-video_size", "1920x1080", "-draw_mouse", "0", "-i", `${display}+0,0`, "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-pix_fmt", "yuv444p", raw], { stdio: ["pipe", "inherit", "inherit"] });
  const t0 = Date.now();
  const now = () => (Date.now() - t0) / 1000;
  await win.waitForTimeout(1200);
  marks.start = now() - 0.2;

  // a. Proved: hold so the code lens and status bar can be read.
  await win.waitForTimeout(1200);

  // b. Type the bug: put the caret after `mid` in `return Some(mid);`, delete it, type `low`.
  const line = win.locator(".view-line", { hasText: "return Some(mid);" });
  const mid = line.locator("span", { hasText: /^mid$/ }).first();
  const box = await mid.boundingBox();
  await win.mouse.click(box.x + box.width - 1, box.y + box.height / 2);
  await win.waitForTimeout(300);
  for (let i = 0; i < 3; i++) {
    await win.keyboard.press("Backspace");
    await win.waitForTimeout(350);
  }
  await win.keyboard.type("low", { delay: 350 });
  await win.waitForTimeout(350);
  await win.mouse.move(1700, 700);

  // c. Save: the proof check runs, the squiggle and the open goal appear.
  await win.keyboard.press("Control+S");
  marks.saved = now();
  const squiggle = win.locator(".monaco-editor .squiggly-error").first();
  await squiggle.waitFor({ state: "attached", timeout: 600_000 });
  await win.locator(".statusbar", { hasText: "1 goal open" }).waitFor({ timeout: 60_000 });
  marks.goal = now();
  await win.waitForTimeout(700);

  // d. Hover the squiggle for the goal's message.
  const sq = await squiggle.boundingBox();
  await win.mouse.move(sq.x + sq.width * 0.4, sq.y + sq.height / 2 - 4, { steps: 3 });
  await win.locator(".monaco-hover:not(.hidden)").first().waitFor({ state: "visible", timeout: 30_000 });
  marks.hover = now();
  // Read it, with a slow drift of the pointer along the squiggle.
  for (let i = 0; i < 5; i++) {
    // About 2.2 s to read the goal.
    await win.mouse.move(sq.x + sq.width * (0.4 + i * 0.05), sq.y + sq.height / 2 - 4, { steps: 4 });
    await win.waitForTimeout(420);
  }

  // e. Undo, save, proved again.
  await win.mouse.move(1700, 700);
  await win.waitForTimeout(300);
  await win.keyboard.press("Control+Z");
  await win.waitForTimeout(400);
  await win.keyboard.press("Control+Z");
  await win.waitForTimeout(450);
  await win.keyboard.press("Control+S");
  marks.fixed = now();
  await win.locator(".statusbar", { hasText: "Rattle proved" }).waitFor({ timeout: 600_000 });
  await win.waitForFunction(() => !document.querySelector(".monaco-editor .squiggly-error"), null, { timeout: 60_000 });
  marks.proved = now();
  await win.waitForTimeout(900);

  // Coda: the function's contract on hover, now marked proved.
  const name = win.locator(".view-line", { hasText: "pub fn search(" }).locator("span", { hasText: /^search$/ }).first();
  const nb = await name.boundingBox();
  await win.mouse.move(nb.x + nb.width / 2, nb.y + nb.height / 2, { steps: 3 });
  await win.locator(".monaco-hover:not(.hidden)", { hasText: "requires sorted" }).first().waitFor({ state: "visible", timeout: 30_000 });
  marks.contract = now();
  await win.waitForTimeout(1500);
  marks.end = now();
  ffmpeg.stdin.write("q");
  await new Promise((r) => ffmpeg.on("close", r));
  ffmpeg = undefined;
  log("marks", JSON.stringify(marks));

  // Trim to the scene and encode for posting: H.264, yuv420p, 30 fps, no audio.
  fs.mkdirSync(path.dirname(out), { recursive: true });
  execFileSync("ffmpeg", ["-loglevel", "error", "-y", "-ss", marks.start.toFixed(2), "-to", marks.end.toFixed(2), "-i", raw, "-an", "-r", "30", "-c:v", "libx264", "-preset", "slow", "-crf", "18", "-pix_fmt", "yuv420p", "-profile:v", "high", "-movflags", "+faststart", out], { stdio: "inherit" });
  log("wrote", out);
} catch (e) {
  failed = true;
  console.error("[demo] FAILED:", e);
} finally {
  if (ffmpeg) ffmpeg.kill("SIGINT");
  await app?.close().catch(() => {});
  fs.rmSync(pkg, { recursive: true, force: true });
  if (!failed) fs.rmSync(profile, { recursive: true, force: true });
  else console.error("[demo] profile kept at", profile);
}
process.exit(failed ? 1 : 0);
