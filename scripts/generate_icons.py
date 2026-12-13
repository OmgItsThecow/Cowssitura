#!/usr/bin/env python3
"""Generate clean dark-mode studio PNG and ICO icons for Cowssitura (zero external deps)."""

import math
import struct
import zlib
from pathlib import Path


def render_rgba(size: int) -> bytes:
    """Render a crisp dark charcoal studio badge with cyan acoustic wave + center pitch dot."""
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

            # Rounded dark studio tile
            r, g, b, a = 12, 14, 18, 255
            if dist > r_outer:
                # Subtle rounded square background
                ax = abs(dx) / (size * 0.48)
                ay = abs(dy) / (size * 0.48)
                if max(ax, ay) > 1.0 or (ax > 0.72 and ay > 0.72 and math.hypot(ax - 0.72, ay - 0.72) > 0.28):
                    a = 0
                else:
                    r, g, b = 19, 23, 30
            else:
                r, g, b = 20, 26, 36

            # Outer subtle slate ring
            if abs(dist - r_ring) < max(1.1, size * 0.045):
                r, g, b = 56, 189, 248  # Studio cyan accent

            # Sine wave across center (acoustic pitch trace)
            wave_y = cy - math.sin((x / size) * 2.0 * math.pi) * (size * 0.14)
            if abs(y - wave_y) < max(1.0, size * 0.04) and size * 0.22 <= x <= size * 0.78:
                r, g, b = 52, 211, 153  # Emerald center pitch

            idx = (y * size + x) * 4
            buf[idx : idx + 4] = bytes((r, g, b, a))
    return bytes(buf)


def write_png(path: Path, size: int, rgba: bytes) -> None:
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
    png = b"\x89PNG\r\n\x1a\n" + png_chunk(b"IHDR", ihdr) + png_chunk(b"IDAT", idat) + png_chunk(b"IEND", b"")
    path.write_bytes(png)


def write_ico(path: Path, png_32: bytes, png_128: bytes) -> None:
    # Modern ICO with embedded PNG entries (supported natively by Windows Vista+ and Tauri)
    images = [(32, png_32), (128, png_128)]
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = bytearray()
    payload = bytearray()
    for sz, data in images:
        w = 0 if sz >= 256 else sz
        h = 0 if sz >= 256 else sz
        entries.extend(struct.pack("<BBBBHHII", w, h, 0, 0, 1, 32, len(data), offset))
        payload.extend(data)
        offset += len(data)
    path.write_bytes(header + bytes(entries) + bytes(payload))


if __name__ == "__main__":
    icons_dir = Path(__file__).resolve().parent.parent / "apps" / "desktop" / "src-tauri" / "icons"
    icons_dir.mkdir(parents=True, exist_ok=True)
    p32 = icons_dir / "32x32.png"
    p128 = icons_dir / "128x128.png"
    write_png(p32, 32, render_rgba(32))
    write_png(p128, 128, render_rgba(128))
    write_ico(icons_dir / "icon.ico", p32.read_bytes(), p128.read_bytes())
    print(f"Generated icons in {icons_dir}")
