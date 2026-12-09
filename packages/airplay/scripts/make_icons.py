#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Generate the first-party AirPlay tile icon (no OEM artwork)."""
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts" / "assets" / "airplay"
OUT.mkdir(parents=True, exist_ok=True)


def icon(color: tuple[int, int, int, int], path: Path) -> None:
    image = Image.new("RGBA", (99, 99), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle((12, 8, 86, 62), radius=9, outline=color, width=6)
    draw.polygon([(28, 62), (70, 62), (49, 87)], fill=color)
    image.save(path)


icon((255, 255, 255, 255), OUT / "airplay_icon_n.png")
icon((148, 156, 164, 255), OUT / "airplay_icon_d.png")
print(f"wrote {OUT}")
