#!/usr/bin/env python3
"""Generate the ViewShelf app icon (PNG + multi-size ICO).

Design: three book spines standing on a shelf line, the third
leaning — "shelf" read at a glance, distinct at 16px because it
is three bold vertical bars, not fine linework. Dark rounded
square matches the app's dark UI; spine colors reuse the accent
blue plus teal/amber for shelf variety.
"""
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "src-tauri" / "icons"
S = 1024  # supersample, downscale per size


def draw(size: int) -> Image.Image:
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # Rounded-square tile.
    d.rounded_rectangle([24, 24, S - 24, S - 24], radius=210,
                        fill=(24, 24, 32, 255))
    shelf_y = 800
    # Book spines: x, width, top, color. Bottoms sit on the shelf.
    spines = [
        (212, 150, 250, (77, 163, 255, 255)),    # accent blue
        (392, 130, 205, (45, 212, 191, 255)),    # teal
        (552, 145, 285, (251, 191, 36, 255)),    # amber
    ]
    for x, w, top, color in spines:
        d.rounded_rectangle([x, top, x + w, shelf_y], radius=26, fill=color)
        # Spine band near the top (title band), darker shade.
        band = tuple(max(0, c - 70) for c in color[:3]) + (255,)
        d.rectangle([x + 18, top + 64, x + w - 18, top + 104], fill=band)
    # Leaning book: rotated amber-adjacent spine resting on shelf.
    lean = Image.new("RGBA", (170, 560), (0, 0, 0, 0))
    ld = ImageDraw.Draw(lean)
    ld.rounded_rectangle([10, 10, 160, 550], radius=26, fill=(248, 113, 113, 255))
    ld.rectangle([28, 74, 142, 114], fill=(190, 60, 60, 255))
    lean = lean.rotate(-14, resample=Image.BICUBIC, expand=True)
    img.alpha_composite(lean, (700, shelf_y - lean.height + 26))
    # Shelf board.
    d = ImageDraw.Draw(img)
    d.rounded_rectangle([150, shelf_y, S - 150, shelf_y + 44],
                        radius=20, fill=(226, 232, 240, 255))
    return img.resize((size, size), Image.LANCZOS)


def main() -> None:
    ICONS.mkdir(parents=True, exist_ok=True)
    icon = draw(512)
    icon.save(ICONS / "icon.png")
    # The frontend start screen shows the same icon (src/index.html);
    # generated here so the repo carries no binary icon at all.
    icon.save(ROOT / "src" / "icon.png")
    sizes = [16, 24, 32, 48, 64, 128, 256]
    draw(256).save(ICONS / "icon.ico",
                   sizes=[(s, s) for s in sizes])
    print(f"wrote {ICONS / 'icon.png'}, {ICONS / 'icon.ico'} "
          f"and {ROOT / 'src' / 'icon.png'}")


if __name__ == "__main__":
    main()
