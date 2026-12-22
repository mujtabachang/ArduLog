#!/usr/bin/env python3
"""Makes the home screen picture and README banner from the original art (needs Pillow).

Usage: make_art.py banner.png title-font.ttf
Only needed when changing the art. The icon is drawn by make_icon.py.
"""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

root = Path(__file__).parent.parent
banner = Image.open(sys.argv[1]).convert("RGB")
banner.save(root / "assets/hero.jpg", quality=88)

strip = banner.crop((0, 190, 1536, 830))
d = ImageDraw.Draw(strip)
d.text((64, 70), "ArduLog", font=ImageFont.truetype(sys.argv[2], 96), fill="#f2f6fd")
d.text((68, 190), "Your flight, replayed.", font=ImageFont.truetype(sys.argv[2], 34), fill="#b4c3da")
strip.save(root / "docs/banner.jpg", quality=90)
