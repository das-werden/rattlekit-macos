// Finds programs: the bundled server, or one on PATH, on Linux, macOS and Windows.
const fs = require("node:fs");
const path = require("node:path");

/** The path of a program on PATH, without starting a shell. */
function onPath(name, env = process.env, platform = process.platform) {
  const windows = platform === "win32";
  const p = windows ? path.win32 : path.posix;
  const value = env.PATH ?? env.Path ?? "";
  const names = windows ? [`${name}.exe`, `${name}.cmd`, name] : [name];
  for (const dir of value.split(p.delimiter).filter(Boolean)) {
    for (const n of names) {
      const file = p.join(dir, n);
      try {
        if (!fs.statSync(file).isFile()) continue;
        if (!windows) fs.accessSync(file, fs.constants.X_OK);
        return file;
      } catch {
        // Not here.
      }
    }
  }
  return undefined;
}

/** The server in the package, if this package has one that can run. */
function bundledServer(folder, platform = process.platform) {
  const file = path.join(folder, "server", platform === "win32" ? "rattle-ls.exe" : "rattle-ls");
  if (!fs.existsSync(file)) return undefined;
  if (platform !== "win32") {
    try {
      fs.accessSync(file, fs.constants.X_OK);
    } catch {
      // Some tools unpack a .vsix without its modes.
      try {
        fs.chmodSync(file, 0o755);
      } catch {
        return undefined;
      }
    }
  }
  return file;
}

module.exports = { onPath, bundledServer };
