#!/usr/bin/env python3
"""Builds docs/media/x/editors.png (1600x900): the same unproved goal in VS Code and in Neovim,
from docs/media/vscode-goal-hover.png (3200x2000) and docs/media/neovim-goal.png (1380x1022)."""
import pathlib
from PIL import Image, ImageDraw, ImageFont

root = pathlib.Path(__file__).resolve().parents[2]
media = root / "docs/media"
BG, ACCENT, GREY, WHITE, PANEL = (0x0E, 0x11, 0x14), (0xFF, 0x6B, 0x2C), (0x8A, 0x91, 0x9C), (255, 255, 255), (0x2A, 0x30, 0x37)
W, H, M = 1600, 900, 40
bold = ImageFont.truetype("/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf", 46)
label = ImageFont.truetype("/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf", 24)

# The return line and the goal's tooltip, in each editor.
vscode = Image.open(media / "vscode-goal-hover.png").convert("RGB").crop((300, 912, 2540, 1310))
nvim = Image.open(media / "neovim-goal.png").convert("RGB").crop((0, 335, 1380, 600))

out = Image.new("RGB", (W, H), BG)
d = ImageDraw.Draw(out)
title = "Mismo diagnóstico en VS Code y Neovim"
d.text((M, 34), title, font=bold, fill=WHITE)
tw = d.textlength(title, font=bold)
d.rectangle((M, 104, M + 120, 110), fill=ACCENT)

def fit(img):
    width = W - 2 * M
    return img.resize((width, round(img.height * width / img.width)), Image.LANCZOS)

def panel(img, name, top):
    d.text((M, top), name, font=label, fill=GREY)
    y = top + 40
    d.rounded_rectangle((M - 2, y - 2, M + img.width + 1, y + img.height + 1), radius=10, outline=PANEL, width=2)
    out.paste(img, (M, y))
    return y + img.height

vscode, nvim = fit(vscode), fit(nvim)
gap = 56
block = 40 + vscode.height + gap + 40 + nvim.height
top = 122 + (H - 122 - block) // 2
end = panel(vscode, "VS CODE", top)
panel(nvim, "NEOVIM", end + gap)
out.save(media / "x/editors.png", optimize=True)
print("editors.png", out.size, "vscode", vscode.size, "nvim", nvim.size)
