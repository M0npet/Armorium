#!/usr/bin/env python3
"""Draws Armorium's icon (the same red shield with a dark chevron as the
tray icon, see crates/armorium-gui/src/tray.rs `icon_pixels`) and writes

  crates/armorium-gui/assets/armorium.ico      (16-256 px, for the exe)
  crates/armorium-gui/assets/armorium-256.png  (window and taskbar icon)

Needs Pillow. Run from the repository root: python3 scripts/make_icon.py
"""
import io
import struct
from pathlib import Path

from PIL import Image

SHIELD = [(0.12, 0.08), (0.88, 0.08), (0.88, 0.55), (0.5, 0.94), (0.12, 0.55)]
CHEVRON = [(0.28, 0.27), (0.42, 0.27), (0.5, 0.45), (0.58, 0.27), (0.72, 0.27), (0.5, 0.72)]
RED = (232, 32, 44)
DARK = (21, 23, 27)
N = 4


def inside(poly, x, y):
    odd, j = False, len(poly) - 1
    for i, (xi, yi) in enumerate(poly):
        xj, yj = poly[j]
        if (yi > y) != (yj > y) and x < (xj - xi) * (y - yi) / (yj - yi) + xi:
            odd = not odd
        j = i
    return odd


def draw(size):
    img = Image.new("RGBA", (size, size))
    px = img.load()
    for y in range(size):
        for x in range(size):
            rgb, cover = [0.0, 0.0, 0.0], 0
            for sy in range(N):
                for sx in range(N):
                    u = (x + (sx + 0.5) / N) / size
                    v = (y + (sy + 0.5) / N) / size
                    if inside(SHIELD, u, v):
                        c = DARK if inside(CHEVRON, u, v) else RED
                        for i in range(3):
                            rgb[i] += c[i]
                        cover += 1
            if cover:
                px[x, y] = tuple(int(c / cover) for c in rgb) + (round(cover / N / N * 255),)
    return img


def main():
    out = Path("crates/armorium-gui/assets")
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    images = [draw(s) for s in sizes]
    images[-1].save(out / "armorium-256.png")
    # ICO with a PNG per size (Windows Vista and later read those).
    blobs = []
    for img in images:
        b = io.BytesIO()
        img.save(b, "PNG")
        blobs.append(b.getvalue())
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = b""
    for size, blob in zip(sizes, blobs):
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    (out / "armorium.ico").write_bytes(header + entries + b"".join(blobs))


if __name__ == "__main__":
    main()
