"""Draws the icons: make_icon.py <crates/app/fast-hub.ico> <crates/setup/fast-setup.ico>. Needs Pillow. The colors are
those of the other Fast tools."""
import sys
from PIL import Image, ImageDraw

BIG = 1024


def tile():
    icon = Image.new("RGBA", (BIG, BIG))
    d = ImageDraw.Draw(icon)
    d.rounded_rectangle((32, 32, 992, 992), 208, "#0A6C74")
    return icon, d


def hub():
    icon, d = tile()
    # The handle first, so that the ring lies on top of it.
    d.line((640, 640, 820, 820), "#FFFFFF", 112)
    for x, y in ((640, 640), (820, 820)):
        d.ellipse((x - 56, y - 56, x + 56, y + 56), "#FFFFFF")
    d.ellipse((176, 176, 752, 752), "#FFFFFF")
    d.ellipse((248, 248, 680, 680), "#18252F")
    for n, right in enumerate((590, 540, 460)):
        d.rounded_rectangle((340, 360 + 84 * n, right, 400 + 84 * n), 20, "#7FD6A2")
    return icon


def setup():
    """An arrow down into a tray."""
    icon, d = tile()
    d.rounded_rectangle((448, 160, 576, 520), 40, "#FFFFFF")
    d.polygon(((272, 420), (752, 420), (512, 672)), "#FFFFFF")
    # The tray: a floor with a short wall at each end.
    d.rounded_rectangle((176, 744, 848, 856), 48, "#FFFFFF")
    for left in (176, 736):
        d.rounded_rectangle((left, 608, left + 112, 856), 48, "#FFFFFF")
    return icon


def save(draw, path):
    sizes = [16, 20, 24, 32, 48, 64, 256]
    draw().resize((256, 256), Image.LANCZOS).save(
        path, sizes=[(n, n) for n in sizes], append_images=[draw().resize((n, n), Image.LANCZOS) for n in sizes[:-1]]
    )


save(hub, sys.argv[1])
save(setup, sys.argv[2])
