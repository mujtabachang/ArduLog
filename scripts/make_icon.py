#!/usr/bin/env python3
"""Draws the app icon (needs Pillow): uv run --with pillow python scripts/make_icon.py

Few, large, bright shapes, so that it still reads at 16 pixels.
"""
import math
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

assets = Path(__file__).parent.parent / "assets"
K = 3  # drawn larger, then reduced for smooth edges
N = 824  # Apple's icon shape: an 824 px rounded square centred on a 1024 px canvas


def mix(stops, t):
    for (t0, a), (t1, b) in zip(stops, stops[1:]):
        if t <= t1:
            f = (t - t0) / (t1 - t0)
            return tuple(round(x + (y - x) * f) for x, y in zip(a, b))
    return stops[-1][1]


def dot(d, x, y, r, fill):
    d.ellipse(((x - r) * K, (y - r) * K, (x + r) * K, (y + r) * K), fill=fill)


def layer():
    im = Image.new("RGBA", (N * K, N * K))
    return im, ImageDraw.Draw(im)


# Background: navy, lighter at the top.
art, d = layer()
for y in range(N * K):
    d.line((0, y, N * K, y), fill=mix([(0, (38, 72, 140)), (1, (10, 20, 48))], y / (N * K)) + (255,))

# Flight path: a climb from the lower left, passing behind the aircraft.
RIBBON = [(0, (58, 160, 255)), (0.5, (255, 138, 52)), (1, (32, 224, 164))]
path, d = layer()
for i in range(1401):
    t = i / 1400
    p = [(104, 690), (520, 800), (700, 560), (712, 128)]
    b = [(1 - t) ** 3, 3 * t * (1 - t) ** 2, 3 * t * t * (1 - t), t ** 3]
    x, y = (sum(w * q[k] for w, q in zip(b, p)) for k in (0, 1))
    dot(d, x, y, 18 + 20 * t, mix(RIBBON, t) + (255,))
art.alpha_composite(path.filter(ImageFilter.GaussianBlur(26 * K)))
art.alpha_composite(path)

# Quadcopter seen from above and in front.
quad, d = layer()
WHITE = (246, 249, 255, 255)
cx, cy = 384, 392
for sx, sy in ((-1, -1), (1, -1), (-1, 1), (1, 1)):
    x, y = cx + sx * 186, cy + sy * 118
    d.line((cx * K, cy * K, x * K, y * K), fill=WHITE, width=44 * K)
    rx, ry = 126, 60
    d.ellipse(((x - rx) * K, (y - ry) * K, (x + rx) * K, (y + ry) * K), fill=(150, 196, 255, 255), outline=WHITE, width=20 * K)
d.rounded_rectangle(((cx - 92) * K, (cy - 66) * K, (cx + 92) * K, (cy + 66) * K), 58 * K, fill=WHITE)
dot(d, cx, cy + 14, 26, (18, 36, 82, 255))
quad = quad.rotate(16, Image.BICUBIC, center=(cx * K, cy * K))  # banking
shadow = Image.new("RGBA", quad.size, (4, 10, 28, 255))
shadow.putalpha(quad.getchannel("A").filter(ImageFilter.GaussianBlur(14 * K)).point(lambda a: a * 6 // 10))
art.alpha_composite(shadow, (0, 10 * K))
art.alpha_composite(quad)

mask = Image.new("L", art.size)
ImageDraw.Draw(mask).rounded_rectangle((0, 0, N * K - 1, N * K - 1), 185 * K, fill=255)
art.putalpha(mask)
art = art.resize((N, N), Image.LANCZOS)
full = Image.new("RGBA", (1024, 1024))
full.paste(art, (100, 100))
full.save(assets / "icon.png", optimize=True)
art.resize((128, 128), Image.LANCZOS).save(assets / "icon-small.png", optimize=True)
art.resize((256, 256), Image.LANCZOS).save(assets / "icon.ico")  # Windows; holds all sizes up to 256
