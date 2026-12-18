#!/usr/bin/env python3
"""Draws the extension's icon: a rattle of three segments on a dark tile, with a check.

Not Anthropic's branding: a plain shape in our own colors. Writes editors/vscode/images/icon.png
(128x128) and docs/media/icon-512.png.
"""
import pathlib
from PIL import Image, ImageDraw

S = 512
BG = (31, 26, 23, 255)
AMBER = (232, 176, 75, 255)
AMBER_DARK = (196, 132, 44, 255)
GREEN = (110, 200, 120, 255)

img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle([0, 0, S - 1, S - 1], radius=110, fill=BG)

# Three segments of a rattle, narrowing toward the tip, tilted by stacking with offsets.
segments = [(256, 150, 120), (256, 245, 100), (256, 330, 80)]
for i, (cx, cy, w) in enumerate(segments):
    h = 0.62 * w
    box = [cx - w, cy - h, cx + w, cy + h]
    d.ellipse(box, fill=AMBER_DARK)
    inner = [cx - w + 16, cy - h + 12, cx + w - 16, cy + h - 18]
    d.ellipse(inner, fill=AMBER)
# The tip.
d.ellipse([256 - 38, 392 - 30, 256 + 38, 392 + 30], fill=AMBER_DARK)

# A check mark, lower right.
d.line([(330, 400), (372, 440), (452, 340)], fill=GREEN, width=34, joint="curve")
for x, y in [(330, 400), (452, 340)]:
    d.ellipse([x - 17, y - 17, x + 17, y + 17], fill=GREEN)

root = pathlib.Path(__file__).resolve().parent.parent
(root / "docs/media").mkdir(parents=True, exist_ok=True)
img.save(root / "docs/media/icon-512.png")
img.resize((128, 128), Image.LANCZOS).save(root / "editors/vscode/images/icon.png")
print("ok")
