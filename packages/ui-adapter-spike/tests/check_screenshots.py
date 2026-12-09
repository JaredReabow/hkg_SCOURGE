#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Pixel checks for the adapter spike screenshots plus a sidecar manifest."""
import hashlib
import json
import pathlib
import sys
from datetime import datetime, timezone

from PIL import Image

STATUS = (16, 38, 46)            # #10262e, test status-bar stand-in
TILE = (25, 37, 44)              # #19252c, closed tile face
ACCENT = (127, 215, 234)         # #7fd7ea, tile glyph / page heading
BLOCK = (122, 35, 35)            # #7a2323, blocked placement banner
SOFT = (107, 83, 32)             # #6b5320, fallback-unavailable warning
ROUTED = (23, 58, 42)            # #173a2a, overflow routed to All Apps
PENDING = (138, 90, 42)          # #8a5a2a, activation-pending badge

# name: (width, height, min tile-face pixels)
CASES = {
    "tile.png": (306, 249, 30000),
    "home-wide.png": (1920, 720, 20000),
    "page-wide-v1.png": (1920, 720, 0),
    "home-narrow.png": (1280, 720, 20000),
    "page-narrow-v1.png": (1280, 720, 0),
    "blocked-narrow.png": (1280, 720, 20000),
    "routed-narrow.png": (1280, 720, 20000),
    "blocked-wide.png": (1920, 720, 20000),
    "page-wide-v2.png": (1920, 720, 0),
    "allapps-narrow.png": (1280, 720, 20000),
    "page-allapps-narrow.png": (1280, 720, 0),
    "allapps-wide.png": (1920, 720, 20000),
    "page-allapps-wide.png": (1920, 720, 0),
    "pending-wide.png": (1920, 720, 20000),
}


def count_color(image, color, box=None):
    target = image.crop(box) if box else image
    colors = target.getcolors(maxcolors=target.width * target.height + 1) or []
    return sum(count for count, pixel in colors if pixel == color)


def check(path, width, height, tile_expected):
    image = Image.open(path).convert("RGB")
    if image.size != (width, height):
        raise SystemExit(f"FAIL: {path.name}: size {image.size} != {(width, height)}")
    record = {"file": path.name, "size": [width, height],
              "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
    if height == 720:
        top = image.crop((0, 0, width, 90))
        colors = top.getcolors(maxcolors=width * 90 + 1) or []
        if len(colors) != 1 or colors[0][1] != STATUS:
            raise SystemExit(f"FAIL: {path.name}: top 90 rows are not the "
                             f"status-bar stand-in: {colors[:4]}")
        record["status_bar_rows"] = 90
        record["status_bar_color"] = list(STATUS)
        content_box = (0, 90, width, height)
    else:
        content_box = None
    content = image.crop(content_box) if content_box else image
    unique = len(content.getcolors(maxcolors=width * height + 1) or [])
    if unique < 8:
        raise SystemExit(f"FAIL: {path.name}: content has only {unique} colors")
    record["content_unique_colors"] = unique

    if tile_expected:
        count = count_color(image, TILE, content_box)
        if count < tile_expected:
            raise SystemExit(f"FAIL: {path.name}: tile face pixels {count} "
                             f"< {tile_expected}")
        record["tile_face_pixels"] = count

    accent = count_color(image, ACCENT, content_box)
    record["accent_pixels"] = accent
    if path.name.startswith("page-") and accent < 100:
        raise SystemExit(f"FAIL: {path.name}: page heading pixels {accent} < 100")
    if path.name.startswith("allapps-") and accent < 100:
        raise SystemExit(f"FAIL: {path.name}: All Apps header pixels {accent} < 100")

    if path.name.startswith("blocked-"):
        block = count_color(image, BLOCK, content_box)
        if block < 15000:
            raise SystemExit(f"FAIL: {path.name}: blocked banner pixels "
                             f"{block} < 15000")
        record["blocked_banner_pixels"] = block
    if path.name in ("home-wide.png", "home-narrow.png"):
        soft = count_color(image, SOFT, content_box)
        if soft < 10000:
            raise SystemExit(f"FAIL: {path.name}: soft fallback warning pixels "
                             f"{soft} < 10000")
        record["soft_warning_pixels"] = soft
    if path.name == "routed-narrow.png":
        routed = count_color(image, ROUTED, content_box)
        if routed < 10000:
            raise SystemExit(f"FAIL: {path.name}: routed banner pixels "
                             f"{routed} < 10000")
        record["routed_banner_pixels"] = routed
    if path.name == "pending-wide.png":
        pending = count_color(image, PENDING, content_box)
        if pending < 10000:
            raise SystemExit(f"FAIL: {path.name}: pending badge pixels "
                             f"{pending} < 10000")
        record["pending_badge_pixels"] = pending

    record["pass"] = True
    return record


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: check_screenshots.py <out-dir>")
    out = pathlib.Path(sys.argv[1])
    records = []
    for name, (width, height, tile_expected) in CASES.items():
        path = out / name
        if not path.is_file():
            raise SystemExit(f"FAIL: missing screenshot {path}")
        records.append(check(path, width, height, tile_expected))
    sidecar = {
        "scope": "Qt 6 offscreen, software backend; generation reload is "
                 "in-process; not car- or VM-validated",
        "generated_utc": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "screenshots": records,
        "contracts": {
            "content_band": {"y": 90, "height": 630},
            "page_host": {"y": 90, "height": 630, "z": 2000},
            "status_bar_rows_untouched": 90,
            "wide_capacity": 12,
            "narrow_capacity": 8,
            "manifest_paths": {
                "single": "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/<id>/Tile.qml",
                "multi": "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/<id>/tiles/<tile_id>/Tile.qml",
                "page_single": "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/<id>/Page.qml",
                "page_multi": "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/<id>/pages/<tile_id>/Page.qml",
            },
            "generation_reload_verified": True,
            "unverified_generation": "installed, activation pending",
            "all_apps_fallback": "blocked only when overflow and host missing",
            "surfaces": ["advanced", "all apps"],
        },
    }
    (out / "screenshots.json").write_text(json.dumps(sidecar, indent=2) + "\n")
    for record in records:
        print(f"PASS: {record['file']} {record['size']} "
              f"unique={record['content_unique_colors']}")
    print(f"PASS: sidecar {out / 'screenshots.json'}")


if __name__ == "__main__":
    main()
