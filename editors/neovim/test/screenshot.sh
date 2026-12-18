#!/usr/bin/env bash
# Takes docs/media/neovim-goal.png: Neovim in xterm on a virtual display, with rattle-ls's
# diagnostic float open on an unproved goal. Needs Xvfb, xterm, xdotool, ffmpeg, a bootstrapped
# Rattle (RATTLE_SRC) and rattle-ls on PATH. Run install-parsers.sh first.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
root=$(cd "$here/../.." && pwd)
rattle=${RATTLE_SRC:-$HOME/tools/rattle-try/src/rattle}
nvim=${NVIM:-nvim}
display=:${DISPLAY_NUM:-87}
work=$(mktemp -d)
pkg="$rattle/tests/programs/binary_search"
[ ! -e "$pkg" ] || { echo "$pkg exists; remove it first" >&2; exit 1; }
cleanup() { kill "${xterm_pid:-}" "${xvfb_pid:-}" 2>/dev/null || true; rm -rf "$pkg" "$work"; }
trap cleanup EXIT

cp -r "$root/tests/fixtures/sorted_search" "$pkg"
sed -i 's/sorted_search/binary_search/' "$pkg/BUILD.bazel" "$pkg"/proofs/*.antt
sed -i 's/return Some(mid);/return Some(low);/' "$pkg/src/main.rt"

cat > "$work/init.lua" <<LUA
vim.opt.runtimepath:prepend('$here')
vim.cmd('runtime! plugin/rattle.lua')
vim.o.termguicolors = true
vim.o.background = 'dark'
vim.o.number = true
vim.o.signcolumn = 'yes'
vim.o.laststatus = 2
vim.o.showmode = false
vim.o.ruler = false
vim.o.cmdheight = 1
vim.o.fillchars = 'eob: '
vim.o.statusline = ' %f%=rattle-ls  '
vim.lsp.config('rattle_ls', { init_options = { niceness = 10, bazel = '${RATTLE_BAZEL:-bazel}' } })
vim.diagnostic.config({ virtual_text = { prefix = '●' }, float = { border = 'rounded', source = false }, severity_sort = true })
vim.api.nvim_create_autocmd('LspAttach', { once = true, callback = function()
  vim.defer_fn(function() vim.cmd('silent write') end, 1500)
end })
local shown = false
vim.api.nvim_create_autocmd('DiagnosticChanged', { callback = function()
  if shown then return end
  for _, d in ipairs(vim.diagnostic.get(0)) do
    if d.code == 'unproved-goal' then
      shown = true
      vim.defer_fn(function()
        vim.fn.winrestview({ topline = 7 })
        vim.api.nvim_win_set_cursor(0, { d.lnum + 1, d.col })
        vim.diagnostic.open_float({ scope = 'cursor', focusable = false, close_events = {} })
        vim.defer_fn(function() vim.fn.writefile({ 'ready' }, '$work/ready') end, 800)
      end, 300)
      return
    end
  end
end })
LUA

Xvfb "$display" -screen 0 1920x1200x24 >/dev/null 2>&1 & xvfb_pid=$!
sleep 1
DISPLAY=$display xterm -geometry 112x34+0+0 -fa 'JetBrains Mono' -fs 15 -bg '#14161b' -fg '#e0e2ea' \
  -b 18 -xrm 'XTerm*borderWidth: 0' -xrm 'XTerm*directColor: true' -T neovim \
  -e sh -c "cd '$pkg' && TERM=xterm-direct '$nvim' -u '$work/init.lua' src/main.rt" & xterm_pid=$!
for _ in $(seq 1 240); do [ -e "$work/ready" ] && break; sleep 0.5; done
[ -e "$work/ready" ] || { echo "no diagnostic within 120 s" >&2; exit 1; }
DISPLAY=$display xdotool mousemove 1919 1199
sleep 1
geom=$(DISPLAY=$display xdotool search --name neovim getwindowgeometry | awk '/Geometry/ {print $2}')
mkdir -p "$root/docs/media"
ffmpeg -loglevel error -y -f x11grab -video_size "$geom" -i "$display+0,0" -frames:v 1 "$root/docs/media/neovim-goal.png"
echo "wrote docs/media/neovim-goal.png ($geom)"
