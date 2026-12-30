"""Draws the icon of the application, in all sizes that the systems ask for. What comes out is in the repository.

Usage: make-icon.py (needs Pillow)
"""

from pathlib import Path

from PIL import Image, ImageDraw

LARGE = 1024
ICON = Path(__file__).parent.parent / "app/icon"


def curve(start, middle, end):
    """A bent line from one point to another, pulled towards the one between them."""
    steps = [step / 40 for step in range(41)]
    return [tuple((1 - t) ** 2 * a + 2 * t * (1 - t) * b + t ** 2 * c for a, b, c in zip(start, middle, end)) for t in steps]


def draw(size):
    """A semicolon, and what goes through between its two halves. Small ones have no room for much around it."""
    image = Image.new("RGBA", (LARGE, LARGE))
    pen = ImageDraw.Draw(image)
    margin = 0 if size <= 32 else 48
    pen.rounded_rectangle((margin, margin, LARGE - margin, LARGE - margin), radius=230, fill="#23262d")
    light, line = "#9ea7ff", "#6fcf97"
    center, radius = 512, 118 if size > 32 else 132
    pen.ellipse((center - radius, 300 - radius, center + radius, 300 + radius), fill=light)
    below = 690
    pen.ellipse((center - radius, below - radius, center + radius, below + radius), fill=light)
    outside = curve((center + radius, below), (center + radius + 6, below + 160), (center - 96, below + 236))
    inside = curve((center - 128, below + 196), (center - 26, below + 150), (center - 30, below + radius - 8))
    pen.polygon([*outside, *inside, (center, below)], fill=light)
    thick = 44 if size > 32 else 62
    pen.rounded_rectangle((190, 495 - thick // 2, 834, 495 + thick // 2), radius=thick // 2, fill=line)
    return image.resize((size, size), Image.Resampling.LANCZOS)


def main():
    ICON.mkdir(exist_ok=True)
    draw(256).save(ICON / "semiproxy.png")
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    images = [draw(size) for size in sizes]
    images[-1].save(ICON / "semiproxy.ico", sizes=[(size, size) for size in sizes], append_images=images[:-1])


if __name__ == "__main__":
    main()
