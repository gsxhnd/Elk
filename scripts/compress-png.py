#!/usr/bin/env python3
"""Re-encode PNG files with zlib compression.

`elk-shot` writes its screenshots with stored (uncompressed) deflate blocks, so
that it needs no dependencies. This script rewrites them in place, with the
same pixels, as ordinary compressed PNGs.

    python3 scripts/compress-png.py docs/screenshots/*.png
"""
import struct
import sys
import zlib

SIGNATURE = b"\x89PNG\r\n\x1a\n"


def read_chunks(data):
    if not data.startswith(SIGNATURE):
        raise ValueError("not a PNG file")
    chunks, offset = [], len(SIGNATURE)
    while offset < len(data):
        (length,) = struct.unpack(">I", data[offset : offset + 4])
        kind = data[offset + 4 : offset + 8]
        body = data[offset + 8 : offset + 8 + length]
        (crc,) = struct.unpack(">I", data[offset + 8 + length : offset + 12 + length])
        chunks.append((kind, body, crc))
        offset += 12 + length
    return chunks


def chunk(kind, body):
    return (
        struct.pack(">I", len(body))
        + kind
        + body
        + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)
    )


def compress(path):
    with open(path, "rb") as handle:
        data = handle.read()
    chunks = read_chunks(data)
    header = next(body for kind, body, _ in chunks if kind == b"IHDR")
    if header[8] != 8 or header[12] != 0:
        raise ValueError(f"{path}: only 8-bit non-interlaced PNGs are supported")
    stream = b"".join(body for kind, body, _ in chunks if kind == b"IDAT")
    pixels = zlib.decompress(stream)

    out = bytearray(SIGNATURE)
    out += chunk(b"IHDR", header)
    for kind, body, crc in chunks:
        if kind in (b"IHDR", b"IDAT", b"IEND"):
            continue
        out += struct.pack(">I", len(body)) + kind + body + struct.pack(">I", crc)
    out += chunk(b"IDAT", zlib.compress(pixels, 9))
    out += chunk(b"IEND", b"")

    before, after = len(data), len(out)
    with open(path, "wb") as handle:
        handle.write(out)
    print(f"{path}: {before} -> {after} bytes")


def main(paths):
    if not paths:
        print(__doc__)
        return 1
    for path in paths:
        compress(path)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
