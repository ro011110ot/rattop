#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow>=11"]
# ///
"""Render the logo and the icons from the SVG files in assets/src.

Needs resvg. Run it after every change in assets/src:

    uv run assets/render.py
"""

import io
import re
import shutil
import subprocess
from pathlib import Path

from PIL import Image

ASSETS = Path(__file__).resolve().parent
SRC = ASSETS / "src"
# The detailed picture is hard to read below 64 pixels.
SMALL = (16, 24, 32, 48)
LARGE = (64, 128, 256, 512)
ICO = (16, 24, 32, 48, 64, 128, 256)
# Color of "rat" and of "top", for the background in the name.
LOGOS = {"dark": ("#e6e9f0", "#54c24a"), "light": ("#1b1f2a", "#2c8a25")}


def source(size: int) -> Path:
    return SRC / ("icon-small.svg" if size in SMALL else "icon.svg")


def render(svg: Path, png: Path, width: int) -> None:
    subprocess.run(["resvg", "--width", str(width), svg, png], check=True)


def icons() -> None:
    for size in SMALL + LARGE:
        render(source(size), ASSETS / "icons" / f"rattop-{size}.png", size)
    shutil.copyfile(SRC / "icon.svg", ASSETS / "icons" / "rattop.svg")

    images = []
    for size in ICO:
        data = (ASSETS / "icons" / f"rattop-{size}.png").read_bytes()
        images.append(Image.open(io.BytesIO(data)).convert("RGBA"))
    images[-1].save(
        ASSETS / "icons" / "rattop.ico",
        sizes=[(size, size) for size in ICO],
        append_images=images[:-1],
    )


def logos() -> None:
    icon = (SRC / "icon.svg").read_text()
    icon = icon.replace("<svg ", '<svg width="512" height="512" ', 1)
    icon = re.sub(r"\s*<title>.*?</title>", "", icon)
    wordmark = (SRC / "wordmark.svg").read_text()
    for name, (rat, top) in LOGOS.items():
        word = wordmark.replace("<svg ", '<svg x="560" y="90" ', 1)
        word = word.replace("#rat", rat).replace("#top", top)
        svg = ASSETS / "logo" / f"rattop-logo-{name}.svg"
        svg.write_text(
            '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 512">\n'
            f"<title>rattop</title>\n{icon}{word}</svg>\n"
        )
        render(svg, svg.with_suffix(".png"), 1600)


def main() -> None:
    for folder in ("icons", "logo"):
        (ASSETS / folder).mkdir(exist_ok=True)
    icons()
    logos()


if __name__ == "__main__":
    main()
