#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Generate the original two-color SCOURGE virus mark.

The shape is an original composition (circle + rounded radial spikes +
interior cutouts), not a trace of any stock image. 99 px output matches the
stock tile icon box.
"""
import math
import os
from PIL import Image, ImageDraw

SCALE = 4
SIZE = 99 * SCALE
OUT = os.environ.get(
    "SCOURGE_ICON_OUT",
    os.path.join(os.path.dirname(__file__), "..", "artifacts", "assets", "scourge"),
)

BODY = (61, 139, 253, 255)       # normal: blue
SPIKE = (188, 220, 255, 255)     # normal: pale blue
BODY_DIM = (120, 128, 138, 255)
SPIKE_DIM = (170, 178, 188, 255)


def draw_icon(body, spike):
    img = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    cx = cy = SIZE / 2
    body_r = 33 * SCALE

    # 13 spikes, rounded caps, slightly varied lengths.
    for i in range(13):
        angle = (2 * math.pi * i / 13) - math.pi / 2
        r0 = body_r * 0.94
        r1 = (54 + (4 if i % 3 == 0 else 0)) * SCALE
        x0, y0 = cx + r0 * math.cos(angle), cy + r0 * math.sin(angle)
        x1, y1 = cx + r1 * math.cos(angle), cy + r1 * math.sin(angle)
        w = 8 * SCALE
        d.line([(x0, y0), (x1, y1)], fill=spike, width=w)
        d.ellipse([x1 - w / 2, y1 - w / 2, x1 + w / 2, y1 + w / 2], fill=spike)

    d.ellipse([cx - body_r, cy - body_r, cx + body_r, cy + body_r], fill=body)

    # Interior cutouts in the second color, none touching the rim.
    holes = [
        (-10, -12, 7), (8, -15, 5), (14, 2, 4), (6, 14, 6),
        (-12, 12, 5), (-2, 0, 4), (18, -4, 3), (-18, -2, 3),
    ]
    for dx, dy, r in holes:
        rr = r * SCALE
        x = cx + dx * SCALE
        y = cy + dy * SCALE
        d.ellipse([x - rr, y - rr, x + rr, y + rr], fill=spike)
    return img.resize((99, 99), Image.LANCZOS)


def main():
    os.makedirs(OUT, exist_ok=True)
    draw_icon(BODY, SPIKE).save(os.path.join(OUT, "scourge_icon_n.png"))
    draw_icon(SPIKE, BODY).save(os.path.join(OUT, "scourge_icon_p.png"))
    draw_icon(BODY_DIM, SPIKE_DIM).save(os.path.join(OUT, "scourge_icon_d.png"))
    print("wrote", OUT)


if __name__ == "__main__":
    main()
