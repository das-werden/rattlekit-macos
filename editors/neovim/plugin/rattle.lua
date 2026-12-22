-- rattlekit for Neovim: file types, the language servers, and a fallback highlight.
if vim.g.loaded_rattlekit then
  return
end
vim.g.loaded_rattlekit = true

vim.filetype.add({ extension = { rt = 'rattle', antt = 'antt' } })

-- Until tree-sitter-rattle is installed (see the README), color .rt as Rust.
vim.api.nvim_create_autocmd('FileType', {
  pattern = 'rattle',
  callback = function(args)
    vim.bo[args.buf].commentstring = '// %s'
    local ok = pcall(vim.treesitter.start, args.buf, 'rattle')
    if not ok then
      if not pcall(vim.treesitter.start, args.buf, 'rust') then
        vim.bo[args.buf].syntax = 'rust'
      end
    end
  end,
})

if vim.lsp.enable then
  vim.lsp.enable('rattle_ls')
  if vim.fn.executable('antt') == 1 then
    vim.lsp.enable('antt_lsp')
  end
end

-- :RattleProve runs the proof check for the current buffer's crate.
vim.api.nvim_create_user_command('RattleProve', function()
  for _, client in ipairs(vim.lsp.get_clients({ bufnr = 0, name = 'rattle_ls' })) do
    client:exec_cmd({ title = 'prove', command = 'rattle-ls.prove', arguments = { vim.uri_from_bufnr(0) } }, { bufnr = 0 })
  end
end, {})

-- :RattleProveFunction checks only the function at the cursor. Save first: a proof reads the disk.
vim.api.nvim_create_user_command('RattleProveFunction', function()
  local row, col = unpack(vim.api.nvim_win_get_cursor(0))
  for _, client in ipairs(vim.lsp.get_clients({ bufnr = 0, name = 'rattle_ls' })) do
    client:request('rattle/prove', { uri = vim.uri_from_bufnr(0), position = { line = row - 1, character = col } }, function() end, 0)
  end
end, {})
