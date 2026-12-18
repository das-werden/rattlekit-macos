-- Headless check that Neovim loads tree-sitter-rattle and injects AnTT into clauses. Run after
-- install-parsers.sh: nvim --headless --clean -u editors/neovim/test/treesitter.lua FILE
local root = vim.fn.fnamemodify(debug.getinfo(1, 'S').source:sub(2), ':h:h')
vim.opt.runtimepath:prepend(root)
vim.cmd('runtime! plugin/rattle.lua')
local out = function(s) io.stdout:write(s, '\n') end
vim.cmd('edit ' .. vim.fn.argv(0))
local ok, parser = pcall(vim.treesitter.get_parser, 0, 'rattle')
if not ok then out('no rattle parser: ' .. tostring(parser)) vim.cmd('cq!') end
vim.treesitter.start(0, 'rattle')
parser:parse(true)
local tree = parser:trees()[1]
out('root=' .. tree:root():type() .. ' has_error=' .. tostring(tree:root():has_error()))
local langs = {}
parser:for_each_tree(function(_, ltree) langs[ltree:lang()] = true end)
out('languages=' .. table.concat(vim.tbl_keys(langs), ','))
-- What colors `ensures` on line 11 and `≡` inside its clause.
local function captures(row, col)
  local names = {}
  for _, c in ipairs(vim.treesitter.get_captures_at_pos(0, row, col)) do
    table.insert(names, c.lang .. ':' .. c.capture)
  end
  return table.concat(names, ' ')
end
local line = vim.api.nvim_buf_get_lines(0, 10, 11, false)[1]
out('ensures -> ' .. captures(10, line:find('ensures') - 1))
out('≡ -> ' .. captures(10, line:find('≡') - 1))
vim.cmd('qa!')
