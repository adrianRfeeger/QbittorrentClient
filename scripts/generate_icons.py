#!/usr/bin/env python3
"""Generate a modern macOS-style squircle icon set for the qBittorrent client."""

from __future__ import annotations

import shutil
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw

RESAMPLE = getattr(Image, "Resampling", Image).LANCZOS

REPO_ROOT = Path(__file__).resolve().parent.parent
ICONS_DIR = REPO_ROOT / "icons"

SIZE = 1024
INSET = 96
RADIUS = 185
TOP = (14, 165, 233)     # #0ea5e9 - deep ocean blue
BOTTOM = (30, 58, 138)   # #1e3a8a - rich cobalt / indigo
WHITE = (255, 255, 255, 255)
CX = CY = SIZE // 2
RING_R = 250
RING_W = 28

ICO_SIZES = [16, 32, 48, 64, 128, 256]
ICONSET = {
    "icon_16x16.png": 16,
    "icon_16x16@2x.png": 32,
    "icon_32x32.png": 32,
    "icon_32x32@2x.png": 64,
    "icon_128x128.png": 128,
    "icon_128x128@2x.png": 256,
    "icon_256x256.png": 256,
    "icon_256x256@2x.png": 512,
    "icon_512x512.png": 512,
    "icon_512x512@2x.png": 1024,
}


def _gradient(size: int) -> Image.Image:
    strip = Image.new("RGB", (1, size))
    px = strip.load()
    for y in range(size):
        t = y / (size - 1)
        px[0, y] = tuple(int(TOP[i] + (BOTTOM[i] - TOP[i]) * t) for i in range(3))
    return strip.resize((size, size), RESAMPLE)


def _squircle_mask(size: int, inset: int, radius: int) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [inset, inset, size - inset - 1, size - inset - 1], radius=radius, fill=255
    )
    return mask


def _arrow(
    draw: ImageDraw.ImageDraw,
    cx: int,
    top: int,
    bottom: int,
    head: int,
    width: int,
    up: bool,
) -> None:
    half = width // 2
    if up:
        shaft = (cx - half, top + head, cx + half, bottom)
        tip = (cx, top)
        base = top + head
    else:
        shaft = (cx - half, top, cx + half, bottom - head)
        tip = (cx, bottom)
        base = bottom - head
    draw.rectangle(shaft, fill=WHITE)
    draw.polygon([(cx - half - 32, base), (cx + half + 32, base), tip], fill=WHITE)


def build_icon() -> Image.Image:
    mask = _squircle_mask(SIZE, INSET, RADIUS)
    body = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    body.paste(_gradient(SIZE), (0, 0), mask)

    gloss = Image.new("L", (1, SIZE))
    for y in range(SIZE):
        gloss.putpixel((0, y), max(0, int(48 * (1 - y / (SIZE * 0.55)))))
    overlay = Image.new("RGBA", (SIZE, SIZE), (255, 255, 255, 0))
    overlay.putalpha(gloss.resize((SIZE, SIZE), RESAMPLE))
    body = Image.alpha_composite(body, overlay)

    draw = ImageDraw.Draw(body)
    draw.ellipse(
        [CX - RING_R, CY - RING_R, CX + RING_R, CY + RING_R],
        outline=WHITE,
        width=RING_W,
    )
    _arrow(draw, 436, 370, 650, 84, 46, up=False)
    _arrow(draw, 588, 374, 654, 84, 46, up=True)

    edge = INSET + 10
    draw.rounded_rectangle(
        [edge, edge, SIZE - edge - 1, SIZE - edge - 1],
        radius=RADIUS - 10,
        outline=(255, 255, 255, 72),
        width=6,
    )
    body.putalpha(mask)
    return body


def save_pngs(icon: Image.Image) -> None:
    icon.save(ICONS_DIR / "icon.png")
    for name, size in (("512x512", 512), ("256x256", 256), ("128x128", 128), ("window", 64)):
        icon.resize((size, size), RESAMPLE).save(ICONS_DIR / f"{name}.png")


def save_ico(icon: Image.Image) -> None:
    icon.save(
        ICONS_DIR / "icon.ico",
        sizes=[(s, s) for s in ICO_SIZES],
        resample=RESAMPLE,
    )


def save_icns(icon: Image.Image) -> None:
    iconset = ICONS_DIR / "icon.iconset"
    iconset.mkdir(parents=True, exist_ok=True)
    for name, size in ICONSET.items():
        icon.resize((size, size), RESAMPLE).save(iconset / name)
    target = ICONS_DIR / "icon.icns"
    if shutil.which("iconutil") is None:
        print("warning: iconutil not found - skipping .icns build", file=sys.stderr)
    else:
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(target)], check=True)
    shutil.rmtree(iconset, ignore_errors=True)


def main() -> int:
    ICONS_DIR.mkdir(parents=True, exist_ok=True)
    icon = build_icon()
    save_pngs(icon)
    save_ico(icon)
    save_icns(icon)
    print(f"icons written to {ICONS_DIR}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
