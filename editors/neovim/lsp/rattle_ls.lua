-- rattle-ls for Neovim 0.11+: picked up from 'runtimepath' by vim.lsp.enable('rattle_ls').
return {
  cmd = { 'rattle-ls' },
  -- In .antt files it gives only \name input (\to for →), and proves the crate again on a save.
  filetypes = { 'rattle', 'antt' },
  root_markers = { 'MODULE.bazel', 'WORKSPACE', '.git' },
  -- See the README for every setting.
  init_options = {
    proofMode = 'dev', -- or 'build' for the full verdict
    proofOnSave = true,
    checkOnChange = true,
    niceness = 0,
  },
}
