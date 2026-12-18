#!/usr/bin/env python3
"""Makes the small icons from the logo's master, docs/media/logo-openai-1024.png (1024x1024 RGBA,
made with OpenAI's image model). Writes editors/vscode/images/icon.png (128x128, the extension's
icon) and docs/media/logo-256.png (for the README). Lanczos on premultiplied alpha, so the
transparent corners leave no dark fringe."""
import pathlib
from PIL import Image

root = pathlib.Path(__file__).resolve().parent.parent
master = Image.open(root / "docs/media/logo-openai-1024.png").convert("RGBA")
assert master.size == (1024, 1024), master.size
for size, out in [(128, "editors/vscode/images/icon.png"), (256, "docs/media/logo-256.png")]:
    small = master.convert("RGBa").resize((size, size), Image.LANCZOS, reducing_gap=3.0).convert("RGBA")
    small.save(root / out, optimize=True)
    print(out, small.size)
