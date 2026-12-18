// Copies the shared grammars into the extension, since a .vsix can't follow links out of its folder.
const fs = require("node:fs");
const path = require("node:path");
const root = path.join(__dirname, "..");
fs.mkdirSync(path.join(root, "syntaxes"), { recursive: true });
for (const f of ["rattle.tmLanguage.json", "antt.tmLanguage.json"]) {
  fs.copyFileSync(path.join(root, "..", "textmate", f), path.join(root, "syntaxes", f));
}
