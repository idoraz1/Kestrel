"""Draws assets/kestrel.ico: the green square with a diamond, as in src/shell.rs (tray_pixels)."""
import os, struct, zlib

GREEN, DARK, SUB = (0x00, 0xA8, 0x84), (0x0B, 0x14, 0x1A), 8


def png(n):
    rad, rows = n * 0.28, bytearray()
    for y in range(n):
        rows.append(0)
        for x in range(n):
            r = g = b = a = 0
            for j in range(SUB):  # smooth edges: SUB x SUB samples in every pixel
                for i in range(SUB):
                    fx, fy = x + (i + 0.5) / SUB, y + (j + 0.5) / SUB
                    dx = max(rad - fx, fx - (n - rad), 0.0)
                    dy = max(rad - fy, fy - (n - rad), 0.0)
                    if dx * dx + dy * dy > rad * rad:
                        continue
                    c = DARK if abs(fx - n / 2) + abs(fy - n / 2) <= n * 0.27 else GREEN
                    r, g, b, a = r + c[0], g + c[1], b + c[2], a + 1
            rows += bytes((r // a, g // a, b // a, a * 255 // (SUB * SUB))) if a else bytes(4)

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b"")


sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
pics = [png(n) for n in sizes]
out, at = struct.pack("<HHH", 0, 1, len(sizes)), 6 + 16 * len(sizes)
for n, p in zip(sizes, pics):
    out += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(p), at)
    at += len(p)
root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets")
with open(os.path.join(root, "kestrel.ico"), "wb") as f:
    f.write(out + b"".join(pics))
with open(os.path.join(root, "kestrel.png"), "wb") as f:
    f.write(pics[-1])
print("wrote", len(out) + sum(map(len, pics)), "bytes")
