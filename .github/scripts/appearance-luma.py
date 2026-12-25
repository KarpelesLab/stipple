#!/usr/bin/env python3
"""How light a screenshot is, for the appearance checks (appearance-*.sh).

    python3 .github/scripts/appearance-luma.py shot.png

prints `mean=M edge=E`: the mean luma (0-255, Rec. 601) of the whole image,
and of a strip along its left edge (the left 3% of the width, the middle
half of the height), which is the window's background in the demos the
checks run: their content sits inside a padding. A light theme's background
reads well above 128 there, a dark one's well below.

Plain Python (zlib), no ImageMagick or Pillow: 8-bit RGB or RGBA PNGs,
not interlaced, which is what screencap, screencapture and ImageMagick's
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
    pos, idat = 8, []
    width = height = channels = None
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, color, _, _, interlace = struct.unpack(">IIBBBBB", body)
            if depth != 8 or color not in (2, 6) or interlace:
                raise SystemExit(f"{path}: depth {depth}, color type {color}, interlace {interlace}")
            channels = 3 if color == 2 else 4
        elif kind == b"IDAT":
            idat.append(body)
        elif kind == b"IEND":
            break
    raw = zlib.decompress(b"".join(idat))
    stride = width * channels
    rows, prev, off = [], bytearray(stride), 0
    for _ in range(height):
        kind = raw[off]
        row = bytearray(raw[off + 1 : off + 1 + stride])
        off += 1 + stride
        c = channels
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
    return width, height, channels, rows


def luma(row, x, channels):
    i = x * channels
    return 0.299 * row[i] + 0.587 * row[i + 1] + 0.114 * row[i + 2]


def main():
    width, height, channels, rows = read_png(sys.argv[1])
    # Every pixel of a sparse grid for the mean, every pixel for the edge.
    step = max(1, min(width, height) // 200)
    total = count = 0
    for y in range(0, height, step):
        for x in range(0, width, step):
            total += luma(rows[y], x, channels)
            count += 1
    edge_w = max(2, width * 3 // 100)
    edge = edge_n = 0
    for y in range(height // 4, height * 3 // 4):
        for x in range(edge_w):
            edge += luma(rows[y], x, channels)
            edge_n += 1
    print(f"mean={total / count:.0f} edge={edge / edge_n:.0f}")


if __name__ == "__main__":
    main()
