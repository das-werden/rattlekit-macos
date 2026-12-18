#!/usr/bin/env bash
# Takes docs/media/x/lint.png: rattle-lint run for real on tests/fixtures/ledger (copied into the
# Rattle checkout as tests/programs/rattlekit_ledger), in xterm on a virtual display, captured with
# ffmpeg and padded to 1600x900. Needs Xvfb, xterm, xdotool, ffmpeg, JetBrains Mono, a bootstrapped
# Rattle (RATTLE_SRC) and a release build of rattle-lint.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$root/docs/media/x/lint.png}; fs=${FS:-13}; cols=${COLS:-140}; rows=${ROWS:-33}
rattle=${RATTLE_SRC:-$HOME/tools/rattle-try/src/rattle}
pkg=$rattle/tests/programs/rattlekit_ledger
lint=$root/target/release/rattle-lint
[ ! -e "$pkg" ] || { echo "$pkg exists" >&2; exit 1; }
cp -r "$root/tests/fixtures/ledger" "$pkg"
sed -i 's/name = "ledger"/name = "rattlekit_ledger"/' "$pkg/BUILD.bazel"
raw=$(mktemp --suffix=.png)
trap 'rm -rf "$pkg" "$raw" ${TMPDIR:-/tmp}/rattlekit-lint-run.sh ${TMPDIR:-/tmp}/rattlekit-lint-done' EXIT
d=:93
Xvfb $d -screen 0 1920x1200x24 >/dev/null 2>&1 & xv=$!
sleep 1
cat > ${TMPDIR:-/tmp}/rattlekit-lint-run.sh <<RUN
cd $pkg
export PATH=$HOME/tools/rattle-try:\$PATH
printf '\033[38;2;255;107;44mledger\033[0m \033[38;2;138;145;156m\$\033[0m rattle-lint --proofs dev --no-help .\n'
$lint --proofs dev --no-help --color always . 2>&1 | sed 's/^rattle-lint: bazel/\x1b[38;2;138;145;156mrattle-lint: bazel/; s/\.dev\$/.dev\x1b[0m/'
printf '\033[?25l'
touch ${TMPDIR:-/tmp}/rattlekit-lint-done
sleep 60
RUN
rm -f ${TMPDIR:-/tmp}/rattlekit-lint-done
DISPLAY=$d xterm -geometry ${cols}x${rows}+0+0 -fa 'JetBrains Mono' -fs $fs -b 24 -bg '#0E1114' -fg '#E6E8EB' \
  -xrm 'XTerm*borderWidth: 0' -xrm 'XTerm*cursorColor: #0E1114' \
  -xrm 'XTerm*color1: #FF5F57' -xrm 'XTerm*color9: #FF6B6B' -xrm 'XTerm*color3: #F5C451' -xrm 'XTerm*color11: #FFD166' \
  -xrm 'XTerm*color4: #5AA9FF' -xrm 'XTerm*color12: #7CB9FF' -xrm 'XTerm*color6: #4FD1C5' -xrm 'XTerm*color14: #5EE0D3' \
  -xrm 'XTerm*boldColors: false' -T lint -e bash ${TMPDIR:-/tmp}/rattlekit-lint-run.sh & xt=$!
for _ in $(seq 1 240); do [ -e ${TMPDIR:-/tmp}/rattlekit-lint-done ] && break; sleep 0.5; done
sleep 1
DISPLAY=$d xdotool mousemove 1919 1199
geom=$(DISPLAY=$d xdotool search --name '^lint$' getwindowgeometry | awk '/Geometry/ {print $2}')
ffmpeg -loglevel error -y -f x11grab -video_size "$geom" -i "$d+0,0" -frames:v 1 "$raw"
kill $xt $xv 2>/dev/null || true
python3 - "$raw" "$out" <<PY
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGB")
bg = Image.new("RGB", (1600, 900), (0x0E, 0x11, 0x14))
bg.paste(im, ((1600 - im.width) // 2, (900 - im.height) // 2))
bg.save(sys.argv[2], optimize=True)
PY
echo "captured $geom into $out"
