"""Rebuilds Scamper's icons from boot.png, a 24x24 drawing you can edit in any
pixel art program. Needs Pillow: python3 assets/icons/make.py"""

import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).parent
TOP, BOTTOM = (255, 196, 120), (244, 132, 108)
BANDS = 16


def tile(size, scale, radius):
    """The boot on its sunset, `scale` screen pixels to each drawn one."""
    smooth = 4
    mask = Image.new("L", (size * smooth,) * 2)
    ImageDraw.Draw(mask).rounded_rectangle(
        (0, 0, size * smooth - 1, size * smooth - 1), size * smooth * radius, fill=255
    )
    sky = Image.new("RGBA", (1, BANDS))
    for y in range(BANDS):
        t = y / (BANDS - 1)
        sky.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(TOP, BOTTOM)) + (255,))
    sky = sky.resize((size, size), Image.NEAREST)
    boot = Image.open(HERE / "boot.png").convert("RGBA")
    boot = boot.crop(boot.getbbox())
    boot = boot.resize((boot.width * scale, boot.height * scale), Image.NEAREST)
    sky.alpha_composite(boot, ((size - boot.width) // 2, (size - boot.height) // 2))
    out = Image.new("RGBA", (size, size))
    out.paste(sky, (0, 0), mask.resize((size, size), Image.LANCZOS))
    return out


def png(image):
    data = io.BytesIO()
    image.save(data, "PNG", optimize=True)
    return data.getvalue()


def bitmap(image):
    """The older format Windows still expects for small icons."""
    n = image.width
    r, g, b, a = image.transpose(Image.FLIP_TOP_BOTTOM).split()
    row = (n + 31) // 32 * 4
    header = struct.pack("<IiiHHIIiiII", 40, n, n * 2, 1, 32, 0, n * n * 4 + row * n, 0, 0, 0, 0)
    return header + Image.merge("RGBA", (b, g, r, a)).tobytes() + bytes(row * n)


# macOS: an 824-pixel tile centred in 1024, as Apple's own icons are.
mac = Image.new("RGBA", (1024, 1024))
mac.alpha_composite(tile(824, 28, 0.225), (100, 100))
chunks = b""
for tag, n in [("ic11", 32), ("ic12", 64), ("ic07", 128), ("ic08", 256), ("ic09", 512), ("ic10", 1024)]:
    data = png(mac if n == 1024 else mac.resize((n, n), Image.LANCZOS))
    chunks += tag.encode() + struct.pack(">I", len(data) + 8) + data
(HERE / "scamper.icns").write_bytes(b"icns" + struct.pack(">I", len(chunks) + 8) + chunks)

# Windows and Linux: the tile fills the icon.
full = tile(1024, 38, 0.18)
sizes = [16, 24, 32, 48, 64, 256]
images = [full.resize((n, n), Image.LANCZOS) for n in sizes]
images[-1].save(HERE / "scamper.png", optimize=True)
entries = [png(im) if im.width == 256 else bitmap(im) for im in images]
offset = 6 + 16 * len(sizes)
head = struct.pack("<HHH", 0, 1, len(sizes))
for n, data in zip(sizes, entries):
    head += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(data), offset)
    offset += len(data)
(HERE / "scamper.ico").write_bytes(head + b"".join(entries))
