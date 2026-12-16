#!/usr/bin/env python3
"""Makes every app-icon file from the 1024 px pictures in assets/app-icon.

Needs Pillow and macOS's iconutil. The pictures come from assets/app-icon/render.html.
"""

import shutil
import subprocess
import tempfile
from pathlib import Path

from PIL import Image

REPO = Path(__file__).resolve().parent.parent
SOURCE = REPO / "assets/app-icon"
ICONS = REPO / "crates/fastab_desktop/icons"
ICONSET = ICONS / "AppIcon.iconset"
IME_ICON = REPO / "crates/fastab_input_method/resources/product_icon.icns"

# The list and the prompt line are unreadable from here down, so they are left out.
SMALL = 32
# The plate without the transparent margin of a macOS icon.
PLATE = (100, 100, 924, 924)

full = Image.open(SOURCE / "app-icon.png").convert("RGBA")
small = Image.open(SOURCE / "app-icon-small.png").convert("RGBA")
logo = Image.open(SOURCE / "logo.png").convert("RGBA").crop(PLATE)


def save(image: Image.Image, size: int, path: Path) -> None:
    # Lanczos rings, which tints the few edge pixels of a small icon.
    method = Image.HAMMING if size <= SMALL else Image.LANCZOS
    image.resize((size, size), method).save(path, optimize=True)


ICONSET.mkdir(exist_ok=True)
for points in (16, 32, 128, 256, 512):
    for scale in (1, 2):
        size = points * scale
        name = f"{points}x{points}{'@2x' if scale == 2 else ''}.png"
        save(small if size <= SMALL else full, size, ICONS / name)
        shutil.copyfile(ICONS / name, ICONSET / f"icon_{name}")

save(full, 512, ICONS / "icon.png")
save(full, 512, ICONS / "VolumeIcon.png")
save(logo, 512, REPO / "assets/logo.png")
save(logo, 180, REPO / "website/src/assets/logo.png")

subprocess.run(["iconutil", "-c", "icns", ICONSET, "-o", ICONS / "icon.icns"], check=True)

# The helpers are never drawn above 128 points. Their own copies of the large
# pictures were 0.9 MB of the download.
with tempfile.TemporaryDirectory(suffix=".iconset") as directory:
    for picture in ICONSET.iterdir():
        if "512" not in picture.name and picture.name != "icon_256x256@2x.png":
            shutil.copyfile(picture, Path(directory) / picture.name)
    subprocess.run(["iconutil", "-c", "icns", directory, "-o", IME_ICON], check=True)
