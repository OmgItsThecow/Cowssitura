#!/usr/bin/env python3
"""Generate crisp dark-mode studio PNG, ICO, ICNS, and opaque iOS icons for Cowssitura (zero external deps)."""

import math
import struct
import zlib
from pathlib import Path


def render_rgba(size: int, opaque: bool = False) -> bytes:
    """Render a crisp dark charcoal studio badge with cyan acoustic ring and emerald pitch wave."""
    buf = bytearray(size * size * 4)
    cx = (size - 1) / 2.0
    cy = (size - 1) / 2.0
    r_outer = size * 0.44
    r_ring = size * 0.31

    for y in range(size):
        for x in range(size):
            dx = x - cx
            dy = y - cy
            dist = math.hypot(dx, dy)

            # Rounded dark studio tile (or full opaque square for iOS App Store icon)
            r, g, b, a = 12, 14, 18, 255
            if dist > r_outer:
                ax = abs(dx) / (size * 0.48)
                ay = abs(dy) / (size * 0.48)
                outside_tile = max(ax, ay) > 1.0 or (
                    ax > 0.72 and ay > 0.72 and math.hypot(ax - 0.72, ay - 0.72) > 0.28
                )
                if outside_tile:
                    if opaque:
                        r, g, b, a = 12, 14, 18, 255
                    else:
                        a = 0
                else:
                    r, g, b = 19, 23, 30
            else:
                r, g, b = 20, 26, 36

            # Outer subtle cyan ring
            if abs(dist - r_ring) < max(1.1, size * 0.045):
                r, g, b = 56, 189, 248  # Studio cyan accent

            # Sine wave across center (acoustic pitch trace)
            wave_y = cy - math.sin((x / size) * 2.0 * math.pi) * (size * 0.14)
            if abs(y - wave_y) < max(1.0, size * 0.04) and size * 0.22 <= x <= size * 0.78:
                r, g, b = 52, 211, 153  # Emerald center pitch

            # Center pitch dot
            if dist < max(1.2, size * 0.055):
                r, g, b = 52, 211, 153

            idx = (y * size + x) * 4
            buf[idx : idx + 4] = bytes((r, g, b, a))
    return bytes(buf)


def encode_png(size: int, rgba: bytes) -> bytes:
    def png_chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    raw = bytearray()
    stride = size * 4
    for y in range(size):
        raw.append(0)  # filter type 0
        raw.extend(rgba[y * stride : (y + 1) * stride])

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=9)
    return (
        b"\x89PNG\r\n\x1a\n"
        + png_chunk(b"IHDR", ihdr)
        + png_chunk(b"IDAT", idat)
        + png_chunk(b"IEND", b"")
    )


def write_ico(path: Path, png_entries: list[tuple[int, bytes]]) -> None:
    # Modern ICO with embedded PNG entries (supported natively by Windows Vista+ and Tauri)
    header = struct.pack("<HHH", 0, 1, len(png_entries))
    offset = 6 + 16 * len(png_entries)
    entries = bytearray()
    payload = bytearray()
    for sz, data in png_entries:
        w = 0 if sz >= 256 else sz
        h = 0 if sz >= 256 else sz
        entries.extend(struct.pack("<BBBBHHII", w, h, 0, 0, 1, 32, len(data), offset))
        payload.extend(data)
        offset += len(data)
    path.write_bytes(header + bytes(entries) + bytes(payload))


def write_icns(path: Path, png_128: bytes, png_256: bytes, png_512: bytes) -> None:
    # Apple ICNS container with PNG-encoded chunks: ic07 (128px), ic08 (256px), ic09 (512px)
    chunks = bytearray()
    for tag, data in ((b"ic07", png_128), (b"ic08", png_256), (b"ic09", png_512)):
        chunks.extend(tag)
        chunks.extend(struct.pack(">I", 8 + len(data)))
        chunks.extend(data)
    total_len = 8 + len(chunks)
    path.write_bytes(b"icns" + struct.pack(">I", total_len) + bytes(chunks))


if __name__ == "__main__":
    icons_dir = Path(__file__).resolve().parent.parent / "apps" / "desktop" / "src-tauri" / "icons"
    icons_dir.mkdir(parents=True, exist_ok=True)

    png_16 = encode_png(16, render_rgba(16))
    png_32 = encode_png(32, render_rgba(32))
    png_48 = encode_png(48, render_rgba(48))
    png_64 = encode_png(64, render_rgba(64))
    png_128 = encode_png(128, render_rgba(128))
    png_256 = encode_png(256, render_rgba(256))
    png_512 = encode_png(512, render_rgba(512))

    (icons_dir / "32x32.png").write_bytes(png_32)
    (icons_dir / "128x128.png").write_bytes(png_128)
    (icons_dir / "128x128@2x.png").write_bytes(png_256)
    (icons_dir / "icon.png").write_bytes(png_512)
    write_ico(
        icons_dir / "icon.ico",
        [(16, png_16), (32, png_32), (48, png_48), (64, png_64), (128, png_128), (256, png_256)],
    )
    write_icns(icons_dir / "icon.icns", png_128, png_256, png_512)
    print(f"Generated icons in {icons_dir}")
