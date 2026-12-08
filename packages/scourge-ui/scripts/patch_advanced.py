#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Add the SCOURGE tile + overlay to QHMI_HomeScreenMain_Advanced.qml.

Usage: patch_advanced.py <stock-advanced.qml> <output.qml>

The tile joins the first-party pool used by qml_layout.py. The page is a
full-screen overlay at z: 2000 following docs/ui/APP_OVERLAY_CHECKLIST.md.
The final placement is normalized by packages/common/qml_layout.py so this
patcher does not hard-code page coordinates.
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "packages" / "common"))
import qml_layout  # noqa: E402

MARKER = "// SCOURGE_UI_PAYLOAD_V1"


def block_end(text: str, start: int) -> int:
    return qml_layout.block_end(text, start)


def find_page_anchor(text: str, page: int) -> int:
    menu = "menuPage" if page == 1 else f"menuPage{page}"
    page_marker = f"                QMenuPageNoDrag{{\n                    id: {menu}"
    hello_marker = f"                HelloTile {{\n                    id: helloTile{page}"
    for marker in (hello_marker, page_marker):
        pos = text.find(marker)
        if pos >= 0:
            return pos
    return -1


def tile_block(page: int, menu: str) -> str:
    cond = f"slot !== null && slot.page === {page - 1}"
    return f"""                ScourgeTile {{
                    id: scourgeTile{page}
                    property var slot: firstEmptySlot(0)
                    visible: {cond}
                    x: {menu}.x + ({cond} ? (slot.index % k_nbrOfColumns) * k_itemWidth : 0)
                    y: {menu}.y + ({cond} ? Math.floor(slot.index / k_nbrOfColumns) * k_itemHeight : 0)
                    width: k_itemWidth
                    height: k_itemHeight
                    z: 5
                    onClicked: scourgePage.open()
                }}
"""


def insert_tiles(text: str) -> str:
    for page, menu in ((1, "menuPage"), (2, "menuPage2"), (3, "menuPage3")):
        if f"id: scourgeTile{page}" in text:
            continue
        pos = find_page_anchor(text, page)
        if pos < 0:
            raise SystemExit(f"cannot find app page {page} in the stock QML")
        # Insert before the existing first tile/menu block so the new tile is
        # a sibling; qml_layout.normalize then assigns its ordinal.
        text = text[:pos] + tile_block(page, menu) + "\n" + text[pos:]
    return text


def insert_overlay(text: str) -> str:
    if "id: scourgePage" in text:
        return text
    overlay = """    ScourgePage {
        id: scourgePage
        x: 0
        y: ConstantModel.MENU_BAR_Y
        width: AppHomeModel.isWideScr ? DEVICE_WIDTH : ConstantModel.SCREEN_WIDTH
        height: DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y
        z: 2000
        onGoHome: close()
    }

"""
    # Insert before the final root closing brace, after existing overlays.
    pos = text.rfind("\n}")
    if pos < 0:
        raise SystemExit("cannot find the root closing brace")
    return text[:pos] + "\n" + overlay + text[pos:]


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    src, dst = Path(sys.argv[1]), Path(sys.argv[2])
    if MARKER in src.read_text(encoding="utf-8"):
        print(f"{src}: already patched", file=sys.stderr)
        return 1
    text = src.read_text(encoding="utf-8")
    text = insert_overlay(insert_tiles(text))
    text = qml_layout.normalize(text)
    if not re.search(r"\bid:\s*scourgeTile1\b", text):
        raise SystemExit("SCOURGE tile was not inserted")
    dst.write_text(text, encoding="utf-8")
    print(f"patched: {dst}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
