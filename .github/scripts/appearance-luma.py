#!/usr/bin/env python3
"""How light a screenshot is, for the appearance checks (appearance-*.sh).

    python3 .github/scripts/appearance-luma.py shot.png

prints `mean=M edge=E`: the mean luma (0-255, Rec. 601) of the whole image,
and of a strip along its left edge (the left 3% of the width, the middle
half of the height), which is the window's background in the demos the
checks run: their content sits inside a padding. A light theme's background
reads well above 128 there, a dark one's well below.

Plain Python (zlib), no ImageMagick or Pillow: PNGs that aren't
interlaced, gray, RGB or either with alpha at 8 or 16 bits, or 8-bit
palette ones, which covers what screencap, screencapture and ImageMagick's
import write.
"""

import struct
import sys
import zlib


def read_png(path):
    with open(path, "rb") as f:
        data = f.read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"{path}: not a PNG")
    pos, idat, palette = 8, [], b""
    width = height = channels = depth = color = None
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, color, _, _, interlace = struct.unpack(">IIBBBBB", body)
            channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}.get(color)
            if interlace or channels is None or depth not in (8, 16) or (color == 3 and depth != 8):
                raise SystemExit(f"{path}: depth {depth}, color type {color}, interlace {interlace}")
        elif kind == b"PLTE":
            palette = body
        elif kind == b"IDAT":
            idat.append(body)
        elif kind == b"IEND":
            break
    raw = zlib.decompress(b"".join(idat))
    # Bytes per pixel, which the filters step back by.
    bpp = channels * depth // 8
    stride = width * bpp
    rows, prev, off = [], bytearray(stride), 0
    for _ in range(height):
        kind = raw[off]
        row = bytearray(raw[off + 1 : off + 1 + stride])
        off += 1 + stride
        c = bpp
        if kind == 1:
            for i in range(c, stride):
                row[i] = (row[i] + row[i - c]) & 0xFF
        elif kind == 2:
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif kind == 3:
            for i in range(stride):
                left = row[i - c] if i >= c else 0
                row[i] = (row[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif kind == 4:
            for i in range(stride):
                a = row[i - c] if i >= c else 0
                b = prev[i]
                d = prev[i - c] if i >= c else 0
                p = a + b - d
                pa, pb, pd = abs(p - a), abs(p - b), abs(p - d)
                pred = a if pa <= pb and pa <= pd else (b if pb <= pd else d)
                row[i] = (row[i] + pred) & 0xFF
        rows.append(row)
        prev = row
    # Each pixel as R, G, B (the high byte of 16-bit samples).
    size = depth // 8

    def rgb(y, x):
        row, i = rows[y], x * bpp
        if color == 3:
            j = row[i] * 3
            return palette[j], palette[j + 1], palette[j + 2]
        if color in (0, 4):
            g = row[i]
            return g, g, g
        return row[i], row[i + size], row[i + 2 * size]

    return width, height, rgb


def luma(pixel):
    r, g, b = pixel
    return 0.299 * r + 0.587 * g + 0.114 * b


def main():
    width, height, rgb = read_png(sys.argv[1])
    # Every pixel of a sparse grid for the mean, every pixel for the edge.
    step = max(1, min(width, height) // 200)
    total = count = 0
    for y in range(0, height, step):
        for x in range(0, width, step):
            total += luma(rgb(y, x))
            count += 1
    edge_w = max(2, width * 3 // 100)
    edge = edge_n = 0
    for y in range(height // 4, height * 3 // 4):
        for x in range(edge_w):
            edge += luma(rgb(y, x))
            edge_n += 1
    print(f"mean={total / count:.0f} edge={edge / edge_n:.0f}")


if __name__ == "__main__":
    main()
