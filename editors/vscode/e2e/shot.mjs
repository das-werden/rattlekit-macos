// Takes the pictures of the Goals panel for the READMEs, in real VS Code with a real proof run:
// docs/media/vscode-goals-panel.png and editors/vscode/images/screenshot-panel.png.
// Usage: xvfb-run -a -s "-screen 0 3840x2400x24" node shot.mjs [OUT.png]
import fs from "node:fs";
import path from "node:path";
import { command, fixture, goTo, open, repo } from "./lib.mjs";

const BANK = `//! A bank's ledger, with three mistakes that a test could miss.

#![targets("x86_64-linux")]
#![total]

#[derive(Copy, Clone, Drop)]
pub struct Account {
    cents: u32,
    overdraft: u32,
}

impl Account {
    /// The balance after a deposit.
    pub fn deposit(self, amount: u32) -> u32
        ensures { result ≡ self.cents + amount }
    {
        self.cents + amount
    }

    /// The balance after a withdrawal.
    pub fn withdraw(self, amount: u32) -> u32
        requires covered { amount ≤ self.cents + self.overdraft }
        ensures { result + amount ≡ self.cents }
    {
        self.cents - amount
    }
}

/// The average payment.
pub fn average(total: u32, payments: u32) -> u32 {
    total / payments
}

/// The fee on a payment: one percent.
pub fn fee(amount: u32) -> u32
    ensures { result ≤ amount }
{
    amount / 100
}

#[partial]
#[unconfined]
fn main() {
    println!("{}", fee(5000));
}
`;

const pkg = fixture("accounts", "bank", () => BANK);
fs.rmSync(path.join(pkg.dir, "src/raw.rt"));
const build = path.join(pkg.dir, "BUILD.bazel");
fs.writeFileSync(build, fs.readFileSync(build, "utf8").replace(/ *unproved.*\n/, ""));
const s = await open({
  folder: pkg.dir,
  file: pkg.main,
  size: [1440, 900],
  scale: 2,
  settings: { "editor.fontSize": 14, "editor.lineHeight": 21, "workbench.tree.indent": 14, "rattle.lint": false, "editor.matchBrackets": "never", "editor.renderLineHighlight": "none", "editor.occurrencesHighlight": "off", "editor.selectionHighlight": false },
});
try {
  const { win } = s;
  await win.locator('.activitybar [aria-label="Rattle"]').first().click();
  await win.locator(".monaco-editor .view-lines").click();
  await command(win, "Rattle: Prove this crate now");
  await win.waitForSelector(".pane-body .monaco-list-row >> text=Known facts", { timeout: 60_000 });
  // The second check, of the functions with no open goal.
  await win.waitForSelector(".pane-body .monaco-list-row >> text=Proved in a trial", { timeout: 60_000 });
  // The side bar, wide enough for a statement.
  const sash = await win.locator(".part.sidebar").boundingBox();
  await win.mouse.move(sash.x + sash.width, 500);
  await win.mouse.down();
  await win.mouse.move(sash.x + 470, 500, { steps: 8 });
  await win.mouse.up();
  await goTo(win, 1);
  // On the second goal: its row chosen, its code in view.
  await win.locator(".pane-body .monaco-list-row", { hasText: "This subtraction may overflow" }).first().click();
  await win.waitForTimeout(800);
  await win.keyboard.press("Home");
  await win.mouse.move(1000, 880);
  await win.waitForSelector(".codelens-decoration >> text=✗");
  await win.waitForTimeout(1500);
  const out = process.argv[2] ?? path.join(repo, "docs/media/vscode-goals-panel.png");
  await win.screenshot({ path: out });
  if (!process.argv[2]) fs.copyFileSync(out, path.join(repo, "editors/vscode/images/screenshot-panel.png"));
  console.log("[shot]", await win.locator(".pane-body .monaco-list-row").allInnerTexts());
} finally {
  await s.close();
  pkg.remove();
}
