#!/usr/bin/env python3
"""Makes the app icon and README banner from the original art (needs Pillow).

Usage: make_art.py banner.png icon.png title-font.ttf
Only needed when changing the art.
"""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

root = Path(__file__).parent.parent
banner, icon = (Image.open(p).convert("RGB") for p in sys.argv[1:3])
banner.save(root / "assets/hero.jpg", quality=88)

# Apple's icon shape: an 824 px rounded square centred on a 1024 px canvas.
mask = Image.new("L", (824 * 4, 824 * 4))
ImageDraw.Draw(mask).rounded_rectangle((0, 0, 824 * 4 - 1, 824 * 4 - 1), 185 * 4, fill=255)
art = icon.crop((135, 125, 1115, 1105)).resize(  # closer, so it reads at small sizes
    (824, 824), Image.LANCZOS
)
art.putalpha(mask.resize((824, 824), Image.LANCZOS))
full = Image.new("RGBA", (1024, 1024))
full.paste(art, (100, 100))
full.save(root / "assets/icon.png", optimize=True)
art.resize((128, 128), Image.LANCZOS).save(root / "assets/icon-small.png", optimize=True)

art.resize((256, 256), Image.LANCZOS).save(root / "assets/icon.ico")  # Windows; holds all sizes up to 256

strip = banner.crop((0, 190, 1536, 830))
d = ImageDraw.Draw(strip)
d.text((64, 70), "ArduLog", font=ImageFont.truetype(sys.argv[3], 96), fill="#f2f6fd")
d.text((68, 190), "Your flight, replayed.", font=ImageFont.truetype(sys.argv[3], 34), fill="#b4c3da")
strip.save(root / "docs/banner.jpg", quality=90)
