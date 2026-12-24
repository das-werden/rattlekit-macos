// Modified by das-werden for native macOS support in rattlekit-macos.
// Real VS Code with the packaged extension, in a clean profile, driven by Playwright.
import { _electron as electron } from "playwright-core";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
export const repo = path.resolve(here, "../../..");
const home = os.homedir();
export const vscodeDir = process.env.VSCODE_DIR || path.join(home, "tools/vscode-e2e/VSCode-linux-x64");
export const rattle = process.env.RATTLE_SRC || path.join(home, "tools/rattle-try/src/rattle");
export const bazel = process.env.RATTLE_BAZEL || path.join(home, "tools/rattle-try/bazel");
const version = JSON.parse(fs.readFileSync(path.join(repo, "editors/vscode/package.json"), "utf8")).version;
export const vsix = path.resolve(process.env.VSIX || path.join(repo, `dist/rattle-language-support-linux-x64-${version}.vsix`));

export const SETTINGS = {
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
  "editor.stickyScroll.enabled": false,
  "editor.guides.indentation": false,
  "window.restoreWindows": "none",
  "workbench.secondarySideBar.defaultVisibility": "hidden",
  "breadcrumbs.enabled": false,
  "telemetry.telemetryLevel": "off",
  "update.mode": "none",
  "extensions.ignoreRecommendations": true,
  "extensions.autoCheckUpdates": false,
  "security.workspace.trust.enabled": false,
  "git.enabled": false,
  "rattle.bazel": bazel,
  "rattle.niceness": 10,
};

/** A copy of a fixture in the Rattle module, under another name. */
export function fixture(from, name, edit = (t) => t) {
  const dir = path.join(rattle, "tests/programs", name);
  fs.rmSync(dir, { recursive: true, force: true });
  fs.cpSync(path.join(repo, "tests/fixtures", from), dir, { recursive: true });
  for (const rel of ["BUILD.bazel", "proofs/Lib.antt", "proofs/Invariants.antt"]) {
    const p = path.join(dir, rel);
    if (fs.existsSync(p)) fs.writeFileSync(p, fs.readFileSync(p, "utf8").replaceAll(from, name));
  }
  const main = path.join(dir, "src/main.rt");
  fs.writeFileSync(main, edit(fs.readFileSync(main, "utf8")));
  return { dir, main, remove: () => fs.rmSync(dir, { recursive: true, force: true }) };
}

/** Installs the .vsix in a new profile and opens a folder and a file in it. */
export async function open({ folder, file, settings = {}, env = {}, size = [1600, 1000], scale = 1, waitForServer = true }) {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "rattle-vscode-"));
  const userData = path.join(profile, "user-data");
  const extensions = path.join(profile, "extensions");
  fs.mkdirSync(path.join(userData, "User"), { recursive: true });
  fs.writeFileSync(path.join(userData, "User", "settings.json"), JSON.stringify({ ...SETTINGS, ...settings }, null, 2));
  const code = path.join(vscodeDir, "bin/code");
  const dirs = ["--user-data-dir", userData, "--extensions-dir", extensions];
  execFileSync(code, [...dirs, "--install-extension", vsix], { stdio: "pipe" });
  const listed = execFileSync(code, [...dirs, "--list-extensions", "--show-versions"], { encoding: "utf8" });
  if (!listed.includes(`das-werden.rattle-language-support@${version}`)) throw new Error(`not installed: ${listed}`);
  const x11 = { ...process.env, ...env, VSCODE_SKIP_PRELAUNCH: "1" };
  delete x11.WAYLAND_DISPLAY;
  const app = await electron.launch({
    executablePath: path.join(vscodeDir, "code"),
    args: [...dirs, "--disable-gpu", "--ozone-platform=x11", "--disable-workspace-trust", "--skip-welcome", "--skip-release-notes", "--no-sandbox", `--force-device-scale-factor=${scale}`, folder, file],
    env: x11,
    timeout: 60_000,
  });
  const win = await app.firstWindow();
  await win.waitForSelector(".monaco-editor .view-lines", { timeout: 60_000 });
  for (let i = 0; i < 6; i++) {
    await app.evaluate(({ BrowserWindow }, [width, height]) => {
      const w = BrowserWindow.getAllWindows()[0];
      if (w.isMaximized()) w.unmaximize();
      w.setResizable(true);
      w.setBounds({ x: 0, y: 0, width, height });
    }, size);
    await win.waitForTimeout(400);
    if (Math.abs((await win.evaluate(() => window.innerWidth)) - size[0]) < 40) break;
  }
  if (waitForServer) await win.waitForSelector(".statusbar .statusbar-item >> text=/^ ?Rattle/", { timeout: 30_000 });
  return {
    app,
    win,
    profile,
    async close(keep = false) {
      await app.close().catch(() => {});
      if (!keep) fs.rmSync(profile, { recursive: true, force: true });
    },
  };
}

/** Runs a command from the palette. */
export async function command(win, name) {
  await win.keyboard.press("F1");
  await win.waitForSelector(".quick-input-widget:visible");
  await win.keyboard.type(name);
  await win.waitForSelector(`.quick-input-list .monaco-list-row.focused >> text=${name.split(": ").pop()}`);
  await win.keyboard.press("Enter");
}

export async function goTo(win, line, column = 1) {
  await win.keyboard.press("Control+G");
  await win.waitForSelector(".quick-input-widget:visible");
  await win.keyboard.type(`${line}:${column}`);
  await win.keyboard.press("Enter");
  await win.waitForTimeout(150);
}

/** The editor's text of a line, with its real spaces. `still` leaves the cursor where it is. */
export async function lineText(win, line, still = false) {
  if (!still) await goTo(win, line);
  return win.evaluate((n) => {
    const nums = [...document.querySelectorAll(".monaco-editor .line-numbers")];
    const top = nums.find((e) => e.textContent.trim() === String(n))?.getBoundingClientRect().top;
    const row = [...document.querySelectorAll(".monaco-editor .view-line")].find((e) => Math.abs(e.getBoundingClientRect().top - top) < 3);
    return row?.textContent.replace(/\u00a0/g, " ");
  }, line);
}
