#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Static acceptance check for the production adapter patch and staged QML.

Usage: check_adapter_patch.py <patched-advanced.qml> <component/scourge-adapter>

This is not a substitute for the Qt gate or vendor Qt 5.4: it verifies the
patcher inserted only the enumerated platform-owned anchors, that every OEM
page got its lane, and that the page host sits above the SCOURGE overlay.
"""
import re
import sys
from pathlib import Path

MARKER = "// SCOURGE_ADAPTER_V1"
IMPORT = 'import "../component/scourge-adapter"'
COMPONENTS = (
    "AdapterRegistry.qml",
    "AdapterLayout.qml",
    "AdapterLane.qml",
    "AdapterTile.qml",
    "AdapterPageHost.qml",
)


def fail(message: str) -> None:
    raise SystemExit(f"FAIL: {message}")


def main() -> int:
    if len(sys.argv) != 3:
        fail("usage: check_adapter_patch.py <advanced.qml> <adapter-dir>")
    text = Path(sys.argv[1]).read_text(encoding="utf-8")
    adapter_dir = Path(sys.argv[2])

    if text.count(MARKER) < 6:
        fail("missing SCOURGE_ADAPTER_V1 anchors")
    if text.count(IMPORT) != 1:
        fail("adapter import must occur exactly once")
    for name in ("adapterLayout", "adapterRegistry", "adapterLane1",
                 "adapterLane2", "adapterLane3", "adapterPageHost"):
        if text.count(f"id: {name}") != 1:
            fail(f"id: {name} must occur exactly once")
    if text.count("AdapterLane {") != 3:
        fail("expected one AdapterLane per OEM page")
    if text.count("AdapterPageHost {") != 1:
        fail("expected one AdapterPageHost")
    if text.count("function adapterReserves(") != 1:
        fail("missing adapterReserves helper")
    helper = re.search(
        r"function computeCustomLayout\(\)\s*\{(.*?)\n    \}", text, re.S)
    if not helper or "adapterReserves(p + 1" not in helper.group(1):
        fail("computeCustomLayout must skip adapter-reserved cells")
    if "customLayoutSlots = []" in text:
        fail("legacy tile allocator was emptied")

    for page, menu, grid in ((1, "menuPage", "gridDelegate"),
                             (2, "menuPage2", "gridDelegate2"),
                             (3, "menuPage3", "gridDelegate3")):
        lane = re.search(
            r"AdapterLane\s*\{\s*\n\s*id: adapterLane" + str(page) +
            r"\b(.*?)\n\s*\}", text, re.S)
        if not lane:
            fail(f"adapterLane{page} block is not recognizable")
        body = lane.group(1)
        for needle in (f"pageNumber: {page}", f"originX: {menu}.x",
                       f"originY: {menu}.y", f"width: {grid}.width",
                       f"height: {grid}.height", "registry: adapterRegistry",
                       "layout: adapterLayout",
                       "onTileActivated: adapterPageHost.open(entry)"):
            if needle not in body:
                fail(f"adapterLane{page} is missing {needle!r}")
        menu_pos = text.find(f"id: {menu}\n")
        if menu_pos < 0:
            menu_pos = text.find(f"id: {menu} ")
        if menu_pos < 0 or text.find(f"id: adapterLane{page}") < menu_pos:
            fail(f"adapterLane{page} is not below its OEM page")

    scourge = text.find("id: scourgePage")
    host = text.find("id: adapterPageHost")
    if scourge < 0 or host < 0 or host < scourge:
        fail("AdapterPageHost must follow the SCOURGE page")
    if text.count("onOpened: scourgePage.close()") != 1:
        fail("page host must close the SCOURGE page on open")
    if text.count("target: scourgePage") != 1:
        fail("missing SCOURGE-page visibility handoff")
    for needle in ("onReadyChanged: if (!adapterRegistry.ready)",
                   "onErrorChanged: if (adapterRegistry.error.length > 0)",
                   "onReadyChanged: if (!adapterLayout.ready)",
                   "onErrorChanged: if (adapterLayout.error.length > 0)"):
        if needle not in text:
            fail(f"missing fail-closed page-host handler: {needle!r}")
    if text.count("id: scourgeTile1") != 1 or text.count("id: scourgeTile3") != 1:
        fail("the SCOURGE tiles must stay intact")

    for name in COMPONENTS:
        path = adapter_dir / name
        if not path.is_file():
            fail(f"staged adapter QML is missing {path}")
    host_text = (adapter_dir / "AdapterPageHost.qml").read_text(encoding="utf-8")
    for needle in ("y: 90", "height: 630", "z: 2100", "focus: visible",
                   "adapterInputShield", "drivingRestriction",
                   "drivingWarning", "asynchronous: true"):
        if needle not in host_text:
            fail(f"AdapterPageHost.qml is missing {needle!r}")

    print("PASS: production adapter patch anchors and staged QML")
    return 0


if __name__ == "__main__":
    sys.exit(main())
