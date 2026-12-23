"""Draws Kestrel's logo, a telephone receiver between braces, into assets/: kestrel.svg, kestrel.png
and kestrel.ico. The app, its installer and the README all use these files.

Needs Pillow: pip install pillow, then python tools/make_icon.py"""
import io, os, re, struct
from PIL import Image, ImageDraw

TILE, GREEN, WHITE = "#10242B", "#00A884", "#FFFFFF"
ROUND = 143  # the tile's corners, on a 512 x 512 canvas
BRACE = "M{a} 92C{b} 92 {c} 134 {c} 176V204C{c} 240 {d} 256 {e} 256C{d} 256 {c} 272 {c} 308V336C{c} 378 {b} 420 {a} 420"
RECEIVER = ("M-135 18C-135 -118 135 -118 135 18V40C135 51 126 60 115 60H66C55 60 46 51 46 40V22C46 2 34 -8 0 -8"
            "C-34 -8 -46 2 -46 22V40C-46 51 -55 60 -66 60H-115C-126 60 -135 51 -135 40Z")


def shape(n):
    """Tiny icons get bolder braces and a slightly larger receiver, or they turn to mush."""
    x, stroke, size = (128, 50, 0.97) if n <= 24 else (132, 40, 0.93)
    return BRACE.format(a=x, b=x - 52, c=x - 40, d=x - 50, e=x - 84), stroke, size


def points(path):
    """The path as points close enough together to look smooth."""
    out, at = [], (0.0, 0.0)
    for kind, nums in re.findall(r"([MCVHZ])([^MCVHZ]*)", path):
        v = [float(n) for n in nums.split()]
        if kind == "M":
            at = (v[0], v[1])
        elif kind == "V":
            at = (at[0], v[0])
        elif kind == "H":
            at = (v[0], at[1])
        elif kind == "C":
            (x0, y0), (x1, y1, x2, y2, x3, y3) = at, v
            for i in range(1, 48):
                t, u = i / 48, 1 - i / 48
                out.append((u**3 * x0 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t**3 * x3, u**3 * y0 + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t**3 * y3))
            at = (x3, y3)
        out.append(at)
    return out


def draw(n):
    k = max(1, 4096 // n) * n / 512  # drawn big, in whole steps of the final size, then shrunk
    big = round(512 * k)
    brace, stroke, size = shape(n)
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((0, 0, big - 1, big - 1), ROUND * k, TILE)
    left = points(brace)
    for line in (left, [(512 - x, y) for x, y in left]):
        line = [(x * k, y * k) for x, y in line]
        d.line(line, GREEN, round(stroke * k))
        for x, y in line:  # round joints and ends
            r = stroke * k / 2
            d.ellipse((x - r, y - r, x + r, y + r), GREEN)
    s = size * 0.5**0.5  # turned by -135 degrees
    d.polygon([((249 + s * (y - x)) * k, (257 - s * (x + y)) * k) for x, y in points(RECEIVER)], WHITE)
    return img.resize((n, n), Image.Resampling.BOX)


def png(n):
    b = io.BytesIO()
    draw(n).save(b, "PNG", optimize=True)
    return b.getvalue()


def svg():
    brace, stroke, size = shape(512)
    line = f'<path d="{brace}" fill="none" stroke="{GREEN}" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round"/>'
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><title>Kestrel</title>\n<rect width="512" height="512" rx="{ROUND}" fill="{TILE}"/>\n'
            f'{line}\n<g transform="translate(512 0) scale(-1 1)">{line}</g>\n'
            f'<path transform="translate(249 257) rotate(-135) scale({size})" d="{RECEIVER}" fill="{WHITE}"/>\n</svg>\n')


if __name__ == "__main__":
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets")
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    pics = [png(n) for n in sizes]
    out, at = struct.pack("<HHH", 0, 1, len(sizes)), 6 + 16 * len(sizes)
    for n, p in zip(sizes, pics):
        out += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(p), at)
        at += len(p)
    with open(os.path.join(root, "kestrel.ico"), "wb") as f:
        f.write(out + b"".join(pics))
    with open(os.path.join(root, "kestrel.png"), "wb") as f:
        f.write(png(512))
    with open(os.path.join(root, "kestrel.svg"), "w", encoding="utf-8", newline="\n") as f:
        f.write(svg())
    print("kestrel.ico", at, "bytes")
