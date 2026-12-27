"""Draws crates/app/fast-hub.ico. Needs Pillow. The colors are those of the other Fast tools."""
import sys
from PIL import Image, ImageDraw

BIG = 1024


def draw():
    icon = Image.new("RGBA", (BIG, BIG))
    d = ImageDraw.Draw(icon)
    d.rounded_rectangle((32, 32, 992, 992), 208, "#0A6C74")
    # The handle first, so that the ring lies on top of it.
    d.line((640, 640, 820, 820), "#FFFFFF", 112)
    for x, y in ((640, 640), (820, 820)):
        d.ellipse((x - 56, y - 56, x + 56, y + 56), "#FFFFFF")
    d.ellipse((176, 176, 752, 752), "#FFFFFF")
    d.ellipse((248, 248, 680, 680), "#18252F")
    for n, right in enumerate((590, 540, 460)):
        d.rounded_rectangle((340, 360 + 84 * n, right, 400 + 84 * n), 20, "#7FD6A2")
    return icon


sizes = [16, 20, 24, 32, 48, 64, 256]
draw().resize((256, 256), Image.LANCZOS).save(
    sys.argv[1], sizes=[(n, n) for n in sizes], append_images=[draw().resize((n, n), Image.LANCZOS) for n in sizes[:-1]]
)
