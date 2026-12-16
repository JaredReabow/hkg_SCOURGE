#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Add the alpha AltUI launcher tile and platform-managed grid overlay.

Usage: patch_altui.py <input-advanced.qml> <output.qml>

The input may be the stock AppHomeScreen QML (authentic VM) or the SCOURGE
advanced/adapter-patched host (car). Four host anchors are added:
  * import "../component/scourge-altui"
  * root property altUiOpen
  * AltUITile in page 2 grid cell 12 (last cell, top-level alpha launcher)
  * AltUIPage overlay at y=90, height=630, z=2200, and stock homepage hide/indicator hook

The AltUI page itself lives in component/scourge-altui/. The patch is
idempotent: running it on an already patched file is a byte-for-byte no-op.
"""
import re
import sys
from pathlib import Path

MARKER = "// SCOURGE_ALTUI_V1"
IMPORT = 'import "../component/scourge-altui"'
ROOT_IMPORT = 'import "../component"'


def read_text(path: Path) -> tuple[str, bool]:
    raw = path.read_bytes()
    if b"\r\n" in raw and b"\n" in raw.replace(b"\r\n", b""):
        raise SystemExit("patch_altui: mixed line endings are refused")
    if b"\r\n" in raw:
        return raw.decode("utf-8").replace("\r\n", "\n"), True
    return raw.decode("utf-8"), False


def write_text(path: Path, text: str, crlf: bool) -> None:
    data = text.encode("utf-8")
    if crlf:
        data = data.replace(b"\n", b"\r\n")
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists() and path.read_bytes() == data:
        return
    path.write_bytes(data)


def verify_patched(text: str) -> None:
    if text.count(IMPORT) != 1:
        raise SystemExit("patch_altui: already marked but import is missing/duplicated")
    if text.count("property bool altUiOpen: false") != 1:
        raise SystemExit("patch_altui: already marked but altUiOpen count is wrong")
    if text.count("AltUIPage {") != 1:
        raise SystemExit("patch_altui: already marked but AltUIPage count is wrong")
    tile_count = text.count("AltUITile {")
    if tile_count not in (1, 3):
        raise SystemExit(f"patch_altui: already marked but AltUITile count is {tile_count}")
    if tile_count == 1 and "id: menuPage2" not in text:
        raise SystemExit("patch_altui: already marked but fixed page 2 tile lacks menuPage2")
    if tile_count == 3 and "firstEmptySlot(" not in text:
        raise SystemExit("patch_altui: already marked with 3 tiles but no allocator")
    for needle in ("visible: !root.altUiOpen", "onAltUiOpenChanged:", "id: altUiPage",
                   "indicatorGroup.visible = true"):
        if needle not in text:
            raise SystemExit(f"patch_altui: already marked but missing {needle!r}")
    if "// SCOURGE_ADAPTER_V1" in text:
        for needle in ("adapterHostEnabled: true", "onScourgeRequested:",
                       "onPackageRequested:"):
            if needle not in text:
                raise SystemExit(f"patch_altui: adapter host missing {needle!r}")
    if text.count(MARKER) < 2:
        raise SystemExit("patch_altui: already marked but marker is incomplete")


def patch(text: str) -> str:
    if MARKER in text:
        verify_patched(text)
        return text
    for label, needle in (
        ("component import", ROOT_IMPORT + "\n"),
        ("root id", "    id: root\n"),
        ("homepage block",
         '    QListViewHomePage {\n        id: homepage\n        objectName: "lsvHomePage"\n'),
        ("gridDelegate2 id", "id: gridDelegate2\n"),
        ("indicatorGroup id", "id: indicatorGroup\n"),
    ):
        if text.count(needle) != 1:
            raise SystemExit(f"patch_altui: expected one {label}, found {text.count(needle)}")

    if "QMenuPageNoDrag" not in text or "id: menuPage2" not in text:
        raise SystemExit("patch_altui: missing page 2 grid")
    if "function reqShowIndicator" not in text:
        raise SystemExit("patch_altui: missing reqShowIndicator helper")
    for ident in ("indicatorGroup", "animationHideIndicator", "timerHideIndicator"):
        if ident not in text:
            raise SystemExit(f"patch_altui: missing {ident}")

    # 1. import the alpha component directory.
    text = text.replace(ROOT_IMPORT + "\n", ROOT_IMPORT + "\n" + IMPORT + "\n", 1)

    # 2. root state property.
    text = text.replace("    id: root\n",
                        "    id: root\n    property bool altUiOpen: false\n", 1)

    # 3. hide the stock homepage while AltUI is open.
    old_home = ('    QListViewHomePage {\n        id: homepage\n'
                '        objectName: "lsvHomePage"\n')
    text = text.replace(old_home, old_home + "        visible: !root.altUiOpen\n", 1)

    # 4. AltUI launcher tile.
    # On the SCOURGE/adapter host, take the next free slot from the shared
    # first-party allocator (which already skips OEM-occupied and adapter-
    # reserved cells), on all three pages like the legacy custom tiles.
    # On the stock VM host there is no allocator; use page 2's last cell.
    if "function firstEmptySlot(" in text:
        ordinals = [int(x) for x in re.findall(r"firstEmptySlot\((\d+)\)", text)]
        ordinal = max(ordinals) + 1 if ordinals else 0
        for page, menu, grid in ((1, "menuPage", "gridDelegate"),
                                 (2, "menuPage2", "gridDelegate2"),
                                 (3, "menuPage3", "gridDelegate3")):
            gpos = text.index(f"id: {grid}\n")
            height_match = re.search(r"(?m)^([ \t]*)height: k_menuPageHeight[ \t]*$", text[gpos:])
            if not height_match:
                raise SystemExit(f"patch_altui: missing {grid} height anchor")
            insert_at = gpos + height_match.end()
            guard = f"slot !== null && slot !== undefined && slot.page === {page - 1}"
            tile = f"""

                // SCOURGE_ALTUI_V1: alpha AltUI launcher tile (allocated free slot).
                AltUITile {{
                    id: altUiTile{page}
                    property var slot: root.firstEmptySlot({ordinal})
                    visible: {guard}
                    x: {menu}.x + ({guard} ? (slot.index % k_nbrOfColumns) * k_itemWidth : 0)
                    y: {menu}.y + ({guard} ? Math.floor(slot.index / k_nbrOfColumns) * k_itemHeight : 0)
                    width: k_itemWidth
                    height: k_itemHeight
                    z: 9
                    onClicked: root.altUiOpen = true
                }}"""
            text = text[:insert_at] + tile + text[insert_at:]
    else:
        gpos = text.index("id: gridDelegate2\n")
        height_match = re.search(r"(?m)^([ \t]*)height: k_menuPageHeight[ \t]*$", text[gpos:])
        if not height_match:
            raise SystemExit("patch_altui: missing gridDelegate2 height anchor")
        insert_at = gpos + height_match.end()
        tile = """

                // SCOURGE_ALTUI_V1: alpha AltUI launcher tile (page 2 last cell).
                AltUITile {
                    x: menuPage2.x + (k_nbrOfColumns - 1) * k_itemWidth
                    y: menuPage2.y + k_itemHeight
                    width: k_itemWidth
                    height: k_itemHeight
                    z: 9
                    onClicked: root.altUiOpen = true
                }"""
        text = text[:insert_at] + tile + text[insert_at:]

    # 5. overlay + indicator hide/restore hook before the root closing brace.
    end = re.search(r"\n}\s*$", text)
    if not end:
        raise SystemExit("patch_altui: cannot find root closing brace")
    adapter_host = "// SCOURGE_ADAPTER_V1" in text and "id: adapterPageHost" in text
    if adapter_host:
        scourge_match = re.search(
            r"(?s)ScourgeTile\s*\{\s*id:\s*scourgeTile1\b.*?"
            r"property var slot:\s*root\.firstEmptySlot\((\d+)\)", text)
        scourge_slot = (f"firstEmptySlot({scourge_match.group(1)})"
                        if scourge_match else "null")
        adapter_fields = f"""        adapterHostEnabled: true
        scourgeSlot: {scourge_slot}
        onScourgeRequested: {{
            root.altUiOpen = false
            scourgePage.open()
        }}
        onPackageRequested: {{
            root.altUiOpen = false
            adapterPageHost.open(entry)
        }}
"""
    else:
        adapter_fields = ""
    overlay = f"""

    // SCOURGE_ALTUI_V1: alpha platform-managed alternate UI (two app pages).
    onAltUiOpenChanged: {{
        if (altUiOpen) {{
            indicatorGroup.visible = false
            animationHideIndicator.stop()
            timerHideIndicator.stop()
        }} else {{
            indicatorGroup.visible = true
            reqShowIndicator()
            startHideIndicator()
        }}
    }}

    AltUIPage {{
        id: altUiPage
        visible: root.altUiOpen
        x: 0
        y: ConstantModel.MENU_BAR_Y
        width: root.width
        height: root.height - ConstantModel.MENU_BAR_Y
        z: 2200
{adapter_fields}        onCloseRequested: root.altUiOpen = false
    }}"""
    text = text[:end.start()] + overlay + text[end.start():]
    verify_patched(text)
    return text


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    src, dst = Path(sys.argv[1]), Path(sys.argv[2])
    text, crlf = read_text(src)
    patched = patch(text)
    write_text(dst, patched, crlf)
    print(f"patched: {dst}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
