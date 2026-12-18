-- AnTT's own server, for .antt files: `antt lsp` ships with AnTT (antt/crates/antt-lsp).
return {
  cmd = { 'antt', 'lsp' },
  filetypes = { 'antt' },
  root_markers = { 'MODULE.bazel', '.git' },
}
