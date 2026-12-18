-- Headless check of the Neovim config: open FILE, save it, wait for rattle-ls's diagnostics,
-- hover the first function, and print what came back. Run:
--   nvim --headless --clean -u editors/neovim/test/check.lua FILE
vim.opt.runtimepath:prepend(vim.fn.fnamemodify(debug.getinfo(1, 'S').source:sub(2), ':h:h'))
vim.cmd('runtime! plugin/rattle.lua')
vim.lsp.config('rattle_ls', { init_options = { niceness = 10, bazel = vim.env.RATTLE_BAZEL or 'bazel' } })

local function finish(code)
  vim.schedule(function() vim.cmd(code == 0 and 'qa!' or 'cq!') end)
end

vim.defer_fn(function()
  vim.cmd('edit ' .. vim.fn.argv(0))
  io.stdout:write('\n', 'filetype=' .. vim.bo.filetype)
  local deadline = vim.uv.now() + 120000
  local function wait_client()
    if #vim.lsp.get_clients({ bufnr = 0, name = 'rattle_ls' }) > 0 then
      vim.cmd('write')
      local function wait_diags()
        local d = vim.diagnostic.get(0)
        local goals = vim.tbl_filter(function(x) return x.code == 'unproved-goal' end, d)
        if #goals > 0 then
          for _, x in ipairs(goals) do
            io.stdout:write('\n', string.format('diagnostic %d:%d-%d:%d %s', x.lnum + 1, x.col, x.end_lnum + 1, x.end_col, x.message:gsub('\n.*', '')))
          end
          local params = vim.lsp.util.make_position_params(0, 'utf-16')
          params.position = { line = 8, character = 8 }
          local res = vim.lsp.buf_request_sync(0, 'textDocument/hover', params, 10000)
          for _, r in pairs(res or {}) do
            local v = r.result and r.result.contents.value or ''
            io.stdout:write('\n', 'hover has requires: ' .. tostring(v:find('requires sorted', 1, true) ~= nil))
          end
          return finish(0)
        end
        if vim.uv.now() > deadline then print('timed out waiting for diagnostics') return finish(1) end
        vim.defer_fn(wait_diags, 500)
      end
      wait_diags()
    elseif vim.uv.now() > deadline then
      io.stdout:write('\n', 'rattle_ls never attached') finish(1)
    else
      vim.defer_fn(wait_client, 200)
    end
  end
  wait_client()
end, 100)
