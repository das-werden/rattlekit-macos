#!/usr/bin/env node
// Offline checks that a .vsix meets what the VS Code Marketplace and Open VSX require of its
// manifest, without a token: name, publisher (the namespace), semver version, engines.vscode,
// a license field and LICENSE file, a repository URL, a README, an icon, and the bundled server.
// Usage: node scripts/check-vsix.mjs editors/vscode/*.vsix
import { execFileSync } from "node:child_process";

const vsix = process.argv[2];
if (!vsix) throw new Error("usage: check-vsix.mjs FILE.vsix");
const files = execFileSync("unzip", ["-Z1", vsix], { encoding: "utf8" }).split("\n").filter(Boolean);
const pkg = JSON.parse(execFileSync("unzip", ["-p", vsix, "extension/package.json"], { encoding: "utf8" }));
const problems = [];
const need = (ok, msg) => ok || problems.push(msg);

need(/^[a-z0-9][a-z0-9-]*$/.test(pkg.name), "name must be lowercase letters, digits and dashes");
need(/^[a-zA-Z0-9][a-zA-Z0-9-]*$/.test(pkg.publisher || ""), "publisher (Open VSX namespace) is missing or invalid");
need(/^\d+\.\d+\.\d+(-[\w.]+)?$/.test(pkg.version), "version must be semver");
need(pkg.engines && pkg.engines.vscode, "engines.vscode is required");
need(typeof pkg.license === "string" && pkg.license.length > 0, "license field is required by Open VSX");
need(files.some((f) => /^extension\/LICENSE(\.txt|\.md)?$/i.test(f)), "a LICENSE file must be in the package");
const repo = typeof pkg.repository === "string" ? pkg.repository : pkg.repository?.url;
need(repo && /^https:\/\//.test(repo), "repository URL is required");
need(files.some((f) => /^extension\/readme\.md$/i.test(f)), "README.md must be in the package");
need(pkg.icon && files.includes(`extension/${pkg.icon}`), "icon must be in the package");
need(pkg.displayName && pkg.displayName.includes("unofficial"), "the display name must say it is unofficial");
need(files.includes("extension/server/rattle-ls"), "the server binary must be bundled");
need(files.includes("extension/NOTICE"), "NOTICE must be in the package");
need(!/anthropic/i.test(pkg.publisher), "publisher must not suggest Anthropic");

console.log(`${pkg.publisher}.${pkg.name}@${pkg.version}: ${files.length} files`);
if (problems.length) {
  for (const p of problems) console.log("  FAIL", p);
  process.exit(1);
}
console.log("  ok: Marketplace and Open VSX manifest requirements met");
