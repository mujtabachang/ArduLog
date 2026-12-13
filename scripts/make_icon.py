#!/usr/bin/env python3
"""Draws assets/icon.png (needs Pillow). Only needed when changing the icon."""
from pathlib import Path
from PIL import Image, ImageDraw

S = 2048
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle((200, 200, S - 200, S - 200), 370, fill="#191f2b")
for y in (700, 1024, 1348):
    d.line((380, y, S - 380, y), fill="#323b4d", width=14)
def trace(points, color):
    d.line(points, fill=color, width=76, joint="curve")
    for x, y in (points[0], points[-1]):
        d.ellipse((x - 38, y - 38, x + 38, y + 38), fill=color)
trace([(400, 1400), (640, 1400), (860, 800), (1060, 800), (1230, 1130), (1420, 620), (1648, 620)], "#338ced")
trace([(400, 1180), (760, 1290), (1060, 1180), (1360, 1440), (1648, 1330)], "#e76624")
img.resize((1024, 1024), Image.LANCZOS).save(Path(__file__).parent.parent / "assets/icon.png")
