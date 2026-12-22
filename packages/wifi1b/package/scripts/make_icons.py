#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Generate the first-party WiFi tile glyphs.

No OEM/vendor image bytes are used. The glyph is drawn from primitives and is
deterministic for the pinned Pillow input.
"""
from __future__ import annotations

import argparse
from pathlib import Path

from PIL import Image, ImageDraw


def draw(path: Path, color: str) -> None:
    image = Image.new("RGBA", (99, 99), (0, 0, 0, 0))
    draw_ctx = ImageDraw.Draw(image)
    draw_ctx.ellipse((44, 66, 55, 77), fill=color)
    draw_ctx.arc((27, 48, 72, 93), 225, 315, fill=color, width=7)
    draw_ctx.arc((17, 33, 82, 98), 225, 315, fill=color, width=7)
    draw_ctx.arc((7, 18, 92, 103), 225, 315, fill=color, width=7)
    path.parent.mkdir(parents=True, exist_ok=True)
    image.save(path)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    draw(args.out / "wifi_icon_n.png", "#2F6FED")
    draw(args.out / "wifi_icon_d.png", "#8A8A8A")
    print(args.out)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
