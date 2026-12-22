// Reads what a program file needs, without running it: ELF, Mach-O and PE. For check-vsix.mjs,
// which runs on Linux and has to vouch for programs of other systems.
import { createHash } from "node:crypto";

/** VS Code's platform -> what its rattle-ls must be. */
export const EXPECTED = {
  "linux-x64": ["elf", "x64"],
  "alpine-x64": ["elf", "x64"],
  "linux-arm64": ["elf", "arm64"],
  "alpine-arm64": ["elf", "arm64"],
  "darwin-x64": ["macho", "x64"],
  "darwin-arm64": ["macho", "arm64"],
  "win32-x64": ["pe", "x64"],
  "win32-arm64": ["pe", "arm64"],
};

/** @returns {{ format: string, arch: string, libraries: string[], minimum?: string, problems: string[] }} */
export function inspect(b) {
  if (b.length > 64 && b.readUInt32BE(0) === 0x7f454c46) return elf(b);
  if (b.length > 64 && b.readUInt32LE(0) === 0xfeedfacf) return macho(b);
  if (b.length > 64 && b.toString("latin1", 0, 2) === "MZ") return pe(b);
  return { format: "unknown", arch: "unknown", libraries: [], problems: ["it is no ELF, Mach-O or PE program"] };
}

function elf(b) {
  const problems = [];
  if (b[4] !== 2 || b[5] !== 1) problems.push("it is not a 64-bit little-endian ELF");
  const arch = { 0x3e: "x64", 0xb7: "arm64" }[b.readUInt16LE(18)] ?? "unknown";
  const phoff = Number(b.readBigUInt64LE(32));
  const size = b.readUInt16LE(54);
  for (let i = 0; i < b.readUInt16LE(56); i++) {
    // PT_INTERP: a loader, so a libc of some version. A static program runs on any Linux.
    if (b.readUInt32LE(phoff + i * size) === 3) problems.push("it is dynamically linked (it has a PT_INTERP loader)");
  }
  return { format: "elf", arch, libraries: [], problems };
}

function macho(b) {
  const problems = [];
  const libraries = [];
  const arch = { 0x01000007: "x64", 0x0100000c: "arm64" }[b.readUInt32LE(4)] ?? "unknown";
  let minimum;
  let signature;
  const version = (v) => `${v >>> 16}.${(v >>> 8) & 0xff}`;
  let at = 32;
  for (let i = 0; i < b.readUInt32LE(16); i++) {
    const cmd = b.readUInt32LE(at) & 0x7fffffff;
    if (cmd === 0xc || cmd === 0x18 || cmd === 0x1f) {
      const name = at + b.readUInt32LE(at + 8);
      libraries.push(b.toString("latin1", name, b.indexOf(0, name)));
    } else if (cmd === 0x32) minimum = version(b.readUInt32LE(at + 12));
    else if (cmd === 0x24) minimum = version(b.readUInt32LE(at + 8));
    else if (cmd === 0x1d) signature = [b.readUInt32LE(at + 8), b.readUInt32LE(at + 12)];
    at += b.readUInt32LE(at + 4);
  }
  for (const l of libraries) if (!/^\/(usr\/lib|System\/Library)\//.test(l)) problems.push(`it needs ${l}, which is no part of macOS`);
  if (!minimum || Number.parseInt(minimum, 10) > 11) problems.push(`it asks for macOS ${minimum ?? "of no version"}, not 11.0`);
  if (signature) problems.push(...badSignature(b, ...signature));
  // An Apple Silicon Mac kills a program with no signature, or with one that doesn't match.
  else if (arch === "arm64") problems.push("it has no code signature, and Apple Silicon runs no such program");
  return { format: "macho", arch, libraries, minimum, problems };
}

/** Checks each page of the file against the hashes of an ad-hoc code signature. */
function badSignature(b, offset) {
  if (b.readUInt32BE(offset) !== 0xfade0cc0) return ["its code signature can't be read"];
  for (let i = 0; i < b.readUInt32BE(offset + 8); i++) {
    if (b.readUInt32BE(offset + 12 + i * 8) !== 0) continue; // Slot 0 is the code directory.
    const cd = offset + b.readUInt32BE(offset + 16 + i * 8);
    const hashes = cd + b.readUInt32BE(cd + 16);
    const pages = b.readUInt32BE(cd + 28);
    const limit = b.readUInt32BE(cd + 32);
    const [size, type] = [b[cd + 36], b[cd + 37]];
    const page = 1 << b[cd + 39];
    if (type !== 2 || size !== 32) return [`its code signature has hashes of type ${type}, not SHA-256`];
    if (limit !== offset) return ["its code signature doesn't cover the whole program"];
    if (pages !== Math.ceil(limit / page)) return ["its code signature has the wrong number of pages"];
    for (let p = 0; p < pages; p++) {
      const hash = createHash("sha256").update(b.subarray(p * page, Math.min((p + 1) * page, limit))).digest();
      if (!hash.equals(b.subarray(hashes + p * 32, hashes + p * 32 + 32))) return [`page ${p} doesn't match its code signature`];
    }
    return [];
  }
  return ["its code signature has no code directory"];
}

function pe(b) {
  const problems = [];
  const head = b.readUInt32LE(0x3c);
  const arch = { 0x8664: "x64", 0xaa64: "arm64" }[b.readUInt16LE(head + 4)] ?? "unknown";
  const optional = head + 24;
  if (b.readUInt16LE(optional) !== 0x20b) problems.push("it is not a 64-bit PE");
  const sections = optional + b.readUInt16LE(head + 20);
  const offsetOf = (rva) => {
    for (let i = 0; i < b.readUInt16LE(head + 6); i++) {
      const s = sections + i * 40;
      const start = b.readUInt32LE(s + 12);
      if (rva >= start && rva < start + b.readUInt32LE(s + 16)) return rva - start + b.readUInt32LE(s + 20);
    }
    return undefined;
  };
  const libraries = [];
  let at = offsetOf(b.readUInt32LE(optional + 112 + 8));
  while (at !== undefined && b.readUInt32LE(at + 12) !== 0) {
    const name = offsetOf(b.readUInt32LE(at + 12));
    libraries.push(b.toString("latin1", name, b.indexOf(0, name)).toLowerCase());
    at += 20;
  }
  for (const l of libraries) if (/^(vcruntime|msvcp|api-ms-win-crt)/.test(l)) problems.push(`it needs ${l}, which a clean Windows doesn't have or may not`);
  return { format: "pe", arch, libraries, problems };
}
