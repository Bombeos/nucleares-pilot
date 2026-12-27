"""Draws the icon of the program and the pictures of its setup, in the colors of the dashboard (src/ui/theme.rs).

The resulting files are in the repository: this script is only needed to change them.
    python -m pip install pillow
    python installer/images.py
"""

from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
FONTS = HERE.parent / "src" / "ui" / "fonts"

BACKGROUND = (11, 12, 15)
CARD = (19, 21, 25)
BORDER = (56, 60, 69)
TRACK = (37, 40, 47)
GOLD = (218, 193, 146)
IVORY = (243, 238, 227)
GREEN = (98, 201, 151)

# Everything is drawn larger, then scaled down: this smooths the edges.
SMOOTHING = 4


def badge(size, frame=True, back=CARD):
    """Radiation trefoil inside a gauge, drawn on a `back` background."""
    t = size * SMOOTHING
    image = Image.new("RGBA", (t, t), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    if frame:
        draw.rounded_rectangle((0, 0, t - 1, t - 1), radius=t * 0.22, fill=back + (255,), outline=BORDER + (255,), width=max(1, t // 64))
    c = t / 2

    def box(radius):
        return (c - radius * t, c - radius * t, c + radius * t, c + radius * t)

    # Below 32 px the gauge is just a blur: the trefoil takes its place.
    small = size < 32
    if not small:
        stroke = round(t * 0.055)
        draw.arc(box(0.40), 135, 405, fill=TRACK + (255,), width=stroke)
        draw.arc(box(0.40), 135, 335, fill=GREEN + (255,), width=stroke)
    blade, hub, gap = (0.40, 0.085, 0.13) if small else (0.275, 0.06, 0.092)
    for angle in (0, 120, 240):
        draw.pieslice(box(blade), angle - 60, angle, fill=GOLD + (255,))
    draw.ellipse(box(gap), fill=back + (255,))
    draw.ellipse(box(hub), fill=GOLD + (255,))
    return image.resize((size, size), Image.LANCZOS)


def panel(width, height):
    """Left picture of the welcome and final pages."""
    image = Image.new("RGBA", (width, height), BACKGROUND + (255,))
    logo = badge(round(width * 0.62), frame=False, back=BACKGROUND)
    image.alpha_composite(logo, ((width - logo.width) // 2, round(height * 0.20)))
    draw = ImageDraw.Draw(image)

    def line(text, font_file, scale, y, color):
        font = ImageFont.truetype(str(FONTS / font_file), round(width * scale))
        draw.text((width / 2, height * y), text, font=font, fill=color, anchor="mm")

    line("NUCLEARES", "Inter-SemiBold.otf", 0.108, 0.60, IVORY)
    line("PILOT", "Inter-Medium.otf", 0.085, 0.655, GOLD)
    draw.line((width - 1, 0, width - 1, height), fill=TRACK, width=max(1, width // 164))
    return image.convert("RGB")


def main():
    sizes = (16, 20, 24, 32, 40, 48, 64, 128, 256)
    images = [badge(size) for size in sizes]
    # Window of the program (src/main.rs).
    badge(128).save(HERE / "icon.png", optimize=True)
    images[-1].save(HERE / "nucleares-pilot.ico", sizes=[(t, t) for t in sizes], append_images=images[:-1])
    # Sizes Inno Setup expects for screens at 100%, 150% and 200%.
    for percent, width, height in ((100, 164, 314), (150, 246, 459), (200, 328, 604)):
        panel(width, height).save(HERE / f"panel-{percent}.png", optimize=True)
    for percent, size in ((100, 58), (150, 83), (200, 110)):
        badge(size, frame=False).save(HERE / f"badge-{percent}.png", optimize=True)


if __name__ == "__main__":
    main()
