// Takes docs/media/x/hover-contract.png: the contract of std's `Vec::push` on hover, in VS Code
// with the packaged extension and a clean profile. Run under Xvfb at 1920x1080.
import { _electron as electron } from "playwright-core";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../../..");
const home = os.homedir();
const out = path.resolve(process.argv[2] || path.join(repo, "docs/media/x/hover-contract.png"));
const vscodeDir = process.env.VSCODE_DIR || path.join(home, "tools/vscode-e2e/VSCode-linux-x64");
const rattle = process.env.RATTLE_SRC || path.join(home, "tools/rattle-try/src/rattle");
const vsix = fs.readdirSync(path.join(repo, "editors/vscode")).filter((f) => f.endsWith(".vsix")).map((f) => path.join(repo, "editors/vscode", f))[0];
const env = { ...process.env };
delete env.WAYLAND_DISPLAY;

const profile = fs.mkdtempSync(path.join(os.tmpdir(), "rattle-hover-"));
const userData = path.join(profile, "user-data");
const extensions = path.join(profile, "extensions");
fs.mkdirSync(path.join(userData, "User"), { recursive: true });
fs.writeFileSync(path.join(userData, "User", "settings.json"), JSON.stringify({
  "workbench.colorTheme": "Default Dark Modern", "workbench.startupEditor": "none", "window.zoomLevel": 2,
  "workbench.secondarySideBar.defaultVisibility": "hidden", "chat.disableAIFeatures": true, "window.commandCenter": false,
  "editor.fontSize": 18, "editor.minimap.enabled": false, "editor.hover.delay": 150, "editor.hover.sticky": true,
  "editor.hover.above": false, "editor.unicodeHighlight.ambiguousCharacters": false, "editor.renderLineHighlight": "none",
  "editor.occurrencesHighlight": "off", "editor.guides.indentation": false, "breadcrumbs.enabled": false,
  "telemetry.telemetryLevel": "off", "update.mode": "none", "security.workspace.trust.enabled": false, "git.enabled": false,
  "rattle.proofOnSave": false, "rattle.codeLens": false,
}));
execFileSync(path.join(vscodeDir, "bin/code"), ["--user-data-dir", userData, "--extensions-dir", extensions, "--install-extension", vsix], { stdio: "ignore" });

const name = "sorted_keys";
const pkg = path.join(rattle, "tests/programs", name);
if (fs.existsSync(pkg)) throw new Error(`${pkg} exists`);
fs.mkdirSync(path.join(pkg, "src"), { recursive: true });
fs.writeFileSync(path.join(pkg, "BUILD.bazel"), `load("//bazel:rules.bzl", "rattle_library")\n\nrattle_library(\n    name = "${name}",\n    deps = ["//library/std"],\n)\n`);
const main = path.join(pkg, "src/lib.rt");
fs.writeFileSync(main, `//! Which keys a sorted list holds.

/// The indices of the keys that \`find\` finds in \`sorted\`.
pub fn hits(sorted: &[u32], keys: &[u32]) -> Vec<usize> {
    let mut found: Vec<usize> = Vec::new();
    for &key in keys {
        if let Some(i) = find(sorted, key) {
            found.push(i);
        }
    }
    found
}

fn find(sorted: &[u32], key: u32) -> Option<usize> {
    let mut i = 0;
    while i < sorted.len() {
        if sorted[i] == key {
            return Some(i);
        }
        i += 1;
    }
    None
}
`);

let app;
let failed = false;
try {
  app = await electron.launch({ executablePath: path.join(vscodeDir, "code"), env, args: ["--user-data-dir", userData, "--extensions-dir", extensions, "--disable-gpu", "--ozone-platform=x11", "--no-sandbox", "--skip-welcome", "--disable-workspace-trust", pkg, main], timeout: 120_000 });
  const win = await app.firstWindow();
  await win.waitForSelector(".monaco-editor .view-lines", { timeout: 120_000 });
  for (let i = 0; i < 5; i++) {
    await app.evaluate(({ BrowserWindow }) => { const w = BrowserWindow.getAllWindows()[0]; if (w.isMaximized()) w.unmaximize(); w.setBounds({ x: 0, y: 0, width: 1920, height: 1080 }); });
    await win.waitForTimeout(600);
    if (Math.abs((await win.evaluate(() => window.innerWidth)) - 1920) < 30) break;
  }
  await win.keyboard.press("Control+B");
  await win.waitForSelector("text=Rattle", { timeout: 60_000 });
  await win.waitForTimeout(2500);
  const push = win.locator(".view-line", { hasText: "found.push(i);" }).locator("span", { hasText: /^push$/ }).first();
  const b = await push.boundingBox();
  await win.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
  const hover = win.locator(".monaco-hover:not(.hidden)", { hasText: "self.new ≡ self.old ++ [ value ]" }).first();
  await hover.waitFor({ state: "visible", timeout: 30_000 });
  await win.waitForTimeout(800);
  const hb = await hover.boundingBox();
  console.log("[hover] push at", JSON.stringify(b), "tooltip", JSON.stringify(hb));
  // The real display, at full resolution (a page screenshot is in CSS pixels, smaller under zoom).
  const full = path.join(profile, "full.png");
  execFileSync("ffmpeg", ["-loglevel", "error", "-y", "-f", "x11grab", "-draw_mouse", "0", "-video_size", "1920x1080", "-i", `${process.env.DISPLAY}+0,0`, "-frames:v", "1", full]);
  const ratio = await win.evaluate(() => window.devicePixelRatio);
  const left = Math.min(b.x, hb.x) * ratio, top = Math.min(b.y, hb.y) * ratio;
  const x = Math.max(0, Math.min(1920 - 1600, Math.round(left - 390)));
  const y = Math.max(0, Math.min(1080 - 900, Math.round(top - 300)));
  fs.mkdirSync(path.dirname(out), { recursive: true });
  execFileSync("ffmpeg", ["-loglevel", "error", "-y", "-i", full, "-vf", `crop=1600:900:${x}:${y}`, out]);
  console.log("[hover] ratio", ratio, "wrote", out, "crop at", x, y);
} catch (e) {
  failed = true;
  console.error("[hover] FAILED:", e);
} finally {
  await app?.close().catch(() => {});
  fs.rmSync(pkg, { recursive: true, force: true });
  fs.rmSync(profile, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
