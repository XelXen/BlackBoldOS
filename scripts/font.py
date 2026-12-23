#!/usr/bin/env python3
"""Draw DejaVu Sans Mono into assets/*.font, the letters of the screen console.

Only needed after changing sizes or characters, the results are in git. Needs
Pillow, and matplotlib because it ships the DejaVu files.

    python scripts/font.py [--preview out.png]

File: "BOLDFONT", width u8, height u8, count u16, then count codepoints (u16,
sorted), then the glyphs, regular first, then bold. A glyph is width * height
pixels from 0 (background) to 15 (ink), two per byte, low half first.
"""
import pathlib, struct, sys

import matplotlib
from PIL import Image, ImageDraw, ImageFont

ROOT = pathlib.Path(__file__).resolve().parent.parent
TTF = pathlib.Path(matplotlib.get_data_path()) / "fonts" / "ttf"
SIZES = [(10, 20), (16, 32)]

RANGES = [
    (0x20, 0x7E), (0xA0, 0x17F),            # latin
    (0x391, 0x3A9), (0x3B1, 0x3C9),         # greek
    (0x400, 0x45F),                         # cyrillic
    (0x2010, 0x2027), (0x2030, 0x203A),     # punctuation
    (0x2500, 0x257F), (0x2580, 0x259F),     # lines, blocks
]
SINGLES = "€™←↑→↓↔↕⇒⇔∀∂∃∅∆∈∏∑−√∞∧∨∩∪∫≈≠≡≤≥■□▪▫▲△▶▷▼▽◀◁◆◇○●★☆☐☑☒♠♣♥♦✓✗❯\ufffd"

# lines from the middle of the cell: (left, right, up, down), 1 light, 2 heavy, 3 double
LINES = {
    "─": (1, 1, 0, 0), "│": (0, 0, 1, 1), "━": (2, 2, 0, 0), "┃": (0, 0, 2, 2),
    "┌": (0, 1, 0, 1), "┐": (1, 0, 0, 1), "└": (0, 1, 1, 0), "┘": (1, 0, 1, 0),
    "├": (0, 1, 1, 1), "┤": (1, 0, 1, 1), "┬": (1, 1, 0, 1), "┴": (1, 1, 1, 0), "┼": (1, 1, 1, 1),
    "┏": (0, 2, 0, 2), "┓": (2, 0, 0, 2), "┗": (0, 2, 2, 0), "┛": (2, 0, 2, 0),
    "╴": (1, 0, 0, 0), "╶": (0, 1, 0, 0), "╵": (0, 0, 1, 0), "╷": (0, 0, 0, 1),
    "╸": (2, 0, 0, 0), "╺": (0, 2, 0, 0), "╹": (0, 0, 2, 0), "╻": (0, 0, 0, 2),
}


def lines(draw, w, h, arms):
    cx, cy = w // 2, h // 2
    thin = max(1, w // 10)
    left, right, up, down = arms
    for weight, box in [
        (left, lambda t: (0, cy - t // 2, cx + (t - 1) // 2, cy - t // 2 + t - 1)),
        (right, lambda t: (cx - t // 2, cy - t // 2, w, cy - t // 2 + t - 1)),
        (up, lambda t: (cx - t // 2, 0, cx - t // 2 + t - 1, cy + (t - 1) // 2)),
        (down, lambda t: (cx - t // 2, cy - t // 2, cx - t // 2 + t - 1, h)),
    ]:
        if weight:
            draw.rectangle(box(thin * (3 if weight == 2 else 1)), fill=255)


def block(draw, w, h, code):
    """U+2580..U+259F, exact to the pixel so that neighbours touch"""
    full = lambda x0, y0, x1, y1, ink=255: draw.rectangle((x0, y0, x1 - 1, y1 - 1), fill=ink)
    n = code - 0x2580
    if n == 0:
        full(0, 0, w, h // 2)
    elif n <= 8:
        full(0, h - round(h * n / 8), w, h)
    elif n <= 0xF:
        full(0, 0, round(w * (0x10 - n) / 8), h)
    elif n == 0x10:
        full(w // 2, 0, w, h)
    elif n <= 0x13:
        full(0, 0, w, h, (n - 0x10) * 64)
    elif n == 0x14:
        full(0, 0, w, round(h / 8))
    elif n == 0x15:
        full(w - round(w / 8), 0, w, h)
    else:  # quadrants: upper left 1, upper right 2, lower left 4, lower right 8
        parts = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][n - 0x16]
        for bit, (x, y) in enumerate([(0, 0), (1, 0), (0, 1), (1, 1)]):
            if parts >> bit & 1:
                full(x * (w // 2), y * (h // 2), w if x else w // 2, h if y else h // 2)


def fit(path, w, h):
    """the largest size whose letters are not wider than the cell"""
    size = 4.0
    while ImageFont.truetype(path, size + 0.1).getlength("M") <= w + 0.05:
        size += 0.1
    font = ImageFont.truetype(path, size)
    ascent, descent = font.getmetrics()
    return font, round((h - ascent - descent) / 2)


def glyph(font, top, w, h, char):
    image = Image.new("L", (w, h), 0)
    draw = ImageDraw.Draw(image)
    if char in LINES:
        lines(draw, w, h, LINES[char])
    elif 0x2580 <= ord(char) <= 0x259F:
        block(draw, w, h, ord(char))
    else:
        draw.text((0, top), char, fill=255, font=font)
    return image


def main():
    chars = {chr(c) for a, b in RANGES for c in range(a, b + 1)} | set(SINGLES)
    previews = []
    for w, h in SIZES:
        fonts = [fit(TTF / name, w, h) for name in ("DejaVuSansMono.ttf", "DejaVuSansMono-Bold.ttf")]
        missing = bytes(fonts[0][0].getmask("\u0378"))
        have = sorted(c for c in chars if c in " \xa0\ufffd" or bytes(fonts[0][0].getmask(c)) != missing)
        out = b"BOLDFONT" + struct.pack("<BBH", w, h, len(have))
        out += b"".join(struct.pack("<H", ord(c)) for c in have)
        for font, top in fonts:
            for c in have:
                ink = [min(15, (p + 8) // 17) for p in glyph(font, top, w, h, c).tobytes()]
                out += bytes(a | b << 4 for a, b in zip(ink[::2], ink[1::2]))
        path = ROOT / "assets" / f"dejavu-{w}x{h}.font"
        path.write_bytes(out)
        print(f"{path.name}: {len(have)} characters, {len(out)} bytes, drawn at {fonts[0][0].size:.1f} px")
        previews.append((w, h, fonts))
    if "--preview" in sys.argv:
        text = ["BlackBoldOS 0.2 > let x = fn(a) { a[0] * 2 };", "0123456789 {}[]() <>|&!? \"'`~ @#$%^ il1| O0o",
                "┌──────┬─────┐ ▀▄█▌▐░▒▓ ▁▂▃▄▅▆▇█ → ✓ ❯ é ß Ω Ж", "│ box  │ abc │ ━━┓ ▏▎▍▌▋▊▉█", "└──────┴─────┘   ┗━━ The quick brown fox jumps"]
        sheet = Image.new("L", (48 * 26, 12 * 34), 0)
        y = 0
        for w, h, fonts in previews:
            for font, top in fonts:
                for line in text if w == 10 else text[:3]:
                    for i, c in enumerate(line):
                        sheet.paste(glyph(font, top, w, h, c), (i * w, y))
                    y += h
        sheet.crop((0, 0, 48 * 16, y)).save(sys.argv[sys.argv.index("--preview") + 1])


if __name__ == "__main__":
    main()
