#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Insert the platform-owned AdapterLane/AdapterPageHost into the Advanced QML.

Usage: patch_adapter.py <advanced.qml> <output.qml> [--expected-sha256 HEX]

The input must already carry the SCOURGE tile/page payload from
``patch_advanced.py``. This patcher then:

* imports ``../component/scourge-adapter``;
* adds the registry/layout sources and the reserved-cell helper;
* rewrites ``computeCustomLayout`` so the legacy first-party tiles skip the
  cells the manager assigned to the adapter lane (no overlap, no invented
  cells);
* inserts one ``AdapterLane`` beside each OEM ``QMenuPageNoDrag`` page;
* inserts ``AdapterPageHost`` above the SCOURGE page with z=2100.

The gate is structural and hash-pinnable: every anchor must occur exactly once,
unknown stock QML is rejected, and ``--expected-sha256`` (or
``SCOURGE_ADVANCED_SHA256``) pins the exact input build when one is known. The
patcher verifies that stripping its edits restores the input byte for byte, so
bytes outside the enumerated injection points are unchanged. Re-running on an
already patched file is a verified no-op.
"""
import argparse
import hashlib
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "packages" / "common"))
import qml_layout  # noqa: E402

MARKER = "// SCOURGE_ADAPTER_V1"
IMPORT = 'import "../component/scourge-adapter"'
REQUIRED_IDS = (
    "adapterLayout",
    "adapterRegistry",
    "adapterLane1",
    "adapterLane2",
    "adapterLane3",
    "adapterPageHost",
)

ROOT_BLOCK = """    // SCOURGE_ADAPTER_V1: platform-owned registry/layout sources.
    // image-baked; packages never write this file or choose a QML path.
    property string adapterRegistrySource: "file:///rw_data/scourge/ui/registry.json"
    property string adapterLayoutSource: "file:///rw_data/scourge/ui/layout.json"
    property string adapterQmlRoot: "file:///app/share/AppHomeScreen/qml_eco3.0/"
    property var adapterReservedCells: {
        var keys = {}
        var list = adapterLayout.tiles
        for (var i = 0; i < list.length; i++)
            keys[list[i].page + ":" + list[i].cell] = true
        return keys
    }
    function adapterReserves(page, cell) {
        return adapterLayout.ready
               && adapterReservedCells[page + ":" + cell] === true
    }

    AdapterLayout {
        id: adapterLayout
        source: root.adapterLayoutSource
    }

    AdapterRegistry {
        id: adapterRegistry
        source: root.adapterRegistrySource
        qmlRoot: root.adapterQmlRoot
    }
"""

HELPER = """    function computeCustomLayout() {
        // SCOURGE_ADAPTER_V1: skip cells the manager assigned to the adapter.
        var result = []
        for (var p = 0; p < totalPagesNormalMode; p++) {
            var slots = emptySlots(getPageDisplayListModel(p))
            if (slots === null)
                return []
            for (var i = 0; i < slots.length; i++) {
                if (adapterReserves(p + 1, slots[i]))
                    continue
                result.push({ page: p, index: slots[i] })
            }
        }
        return result
    }"""

HOST_BLOCK = """    // SCOURGE_ADAPTER_V1: platform-owned package page host.
    AdapterPageHost {
        id: adapterPageHost
        homeModel: AppHomeModel
        onOpened: scourgePage.close()
    }

    Connections {
        target: adapterRegistry
        onReloaded: adapterPageHost.close()
    }

    Connections {
        target: adapterLayout
        onReloaded: adapterPageHost.close()
    }

    Connections {
        target: scourgePage
        onVisibleChanged: if (scourgePage.visible) adapterPageHost.close()
    }
"""


def lane_block(indent: str, page: int, menu: str, grid: str) -> str:
    return f"""{indent}// SCOURGE_ADAPTER_V1: page {page} adapter lane (manager page/cell).
{indent}AdapterLane {{
{indent}    id: adapterLane{page}
{indent}    x: 0
{indent}    y: 0
{indent}    width: {grid}.width
{indent}    height: {grid}.height
{indent}    pageNumber: {page}
{indent}    columns: root.k_nbrOfColumns
{indent}    cellWidth: root.k_itemWidth
{indent}    cellHeight: root.k_itemHeight
{indent}    bandHeight: 630
{indent}    originX: {menu}.x
{indent}    originY: {menu}.y
{indent}    registry: adapterRegistry
{indent}    layout: adapterLayout
{indent}    onTileActivated: adapterPageHost.open(entry)
{indent}}}"""


def only_one(text: str, needle: str, label: str) -> int:
    count = text.count(needle)
    if count != 1:
        raise SystemExit(
            f"unknown stock QML: expected one {label}, found {count}")
    return text.index(needle)


def require(text: str, needle: str, label: str) -> None:
    if needle not in text:
        raise SystemExit(f"unknown stock QML: missing {label}")


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def page_anchors(text: str):
    pattern = re.compile(
        r"(?m)^([ \t]*)QMenuPageNoDrag\s*\{\s*\n[ \t]*id:\s*(menuPage[123]?)\b")
    found = list(pattern.finditer(text))
    seen = {}
    for match in found:
        menu = match.group(2)
        page = 1 if menu == "menuPage" else int(menu[len("menuPage"):])
        if page in seen:
            raise SystemExit(f"unknown stock QML: duplicate menuPage{page}")
        seen[page] = (match, menu)
    if sorted(seen) != [1, 2, 3]:
        raise SystemExit(
            "unknown stock QML: expected menuPage/menuPage2/menuPage3, found "
            + repr(sorted(seen)))
    return seen


def verify_complete(text: str) -> None:
    if text.count(MARKER) < 6:
        raise SystemExit("already marked but incomplete: SCOURGE_ADAPTER_V1")
    if text.count(IMPORT) != 1:
        raise SystemExit("already marked but no adapter import")
    for name in REQUIRED_IDS:
        if text.count(f"id: {name}") != 1:
            raise SystemExit(f"already marked but missing id: {name}")
    if text.count("function adapterReserves(") != 1:
        raise SystemExit("already marked but helper is missing")
    if text.count("AdapterLane {") != 3:
        raise SystemExit("already marked but adapter lanes are not 3")
    if text.count("AdapterPageHost {") != 1:
        raise SystemExit("already marked but page host is missing")


def patch(text: str) -> str:
    require(text, "QRootScreen {", "QRootScreen root")
    def count_id(name: str) -> int:
        return len(re.findall(r"(?m)^[ \t]*id:[ \t]*" + name + r"[ \t]*$", text))

    if count_id("scourgePage") != 1:
        raise SystemExit("unknown stock QML: expected one id: scourgePage")
    if count_id("root") != 1:
        raise SystemExit("unknown stock QML: expected one id: root")
    for grid in ("gridDelegate", "gridDelegate2", "gridDelegate3"):
        if count_id(grid) != 1:
            raise SystemExit(f"unknown stock QML: expected one id: {grid}")
    for prop in ("property int k_itemWidth:", "property int k_itemHeight:",
                 "property int k_nbrOfColumns:"):
        if text.count(prop) != 1:
            raise SystemExit(f"unknown stock QML: expected one {prop}")
    for page in (1, 2, 3):
        if text.count(f"id: scourgeTile{page}") != 1:
            raise SystemExit(
                f"unknown stock QML: expected one id: scourgeTile{page}")
    if text.count("AdapterLane") or text.count("AdapterPageHost"):
        raise SystemExit("unknown stock QML: adapter content already present "
                         "without the SCOURGE_ADAPTER_V1 marker")

    imports = only_one(text, 'import "../component/common"', "component import")
    plugin = re.search(
        r"(?m)^([ \t]*)Component\s*\{\s*\n[ \t]*id:\s*pluginPage\b", text)
    if not plugin:
        raise SystemExit("unknown stock QML: missing pluginPage component")
    helper = re.search(
        r"(?m)^    function computeCustomLayout\(\)\s*\{", text)
    if not helper:
        raise SystemExit("unknown stock QML: missing computeCustomLayout helper")
    helper_end = qml_layout.block_end(text, helper.start())
    old_helper = text[helper.start():helper_end]
    if "customLayoutSlots" in old_helper or "result.push({page: p" not in old_helper:
        raise SystemExit("unknown stock QML: computeCustomLayout has an unknown body")

    scourge = re.search(r"(?m)^([ \t]*)ScourgePage\s*\{", text)
    if not scourge:
        raise SystemExit("unknown stock QML: missing ScourgePage block")
    scourge_end = qml_layout.block_end(text, scourge.start())
    if "id: scourgePage" not in text[scourge.start():scourge_end]:
        raise SystemExit("unknown stock QML: ScourgePage is not scourgePage")

    anchors = page_anchors(text)
    edits = []
    # (start, end, replacement); applied from the end of the file backwards.
    edits.append((imports + len('import "../component/common"'),
                  imports + len('import "../component/common"'),
                  "\n" + IMPORT))
    edits.append((plugin.start(), plugin.start(), ROOT_BLOCK + "\n"))
    edits.append((helper.start(), helper_end, HELPER))
    for page in (1, 2, 3):
        match, menu = anchors[page]
        end = qml_layout.block_end(text, match.start())
        grid = "gridDelegate" if page == 1 else f"gridDelegate{page}"
        block = lane_block(match.group(1), page, menu, grid)
        edits.append((end, end, "\n\n" + block))
    edits.append((scourge_end, scourge_end, "\n\n" + HOST_BLOCK))

    output = text
    for start, end, replacement in sorted(edits, key=lambda e: e[0],
                                          reverse=True):
        output = output[:start] + replacement + output[end:]

    # Strong untouched-bytes gate: undo each edit by searching for its unique
    # replacement and restore the original span.
    restored = output
    for start, end, replacement in edits:
        if replacement == "":
            continue
        if restored.count(replacement) != 1:
            raise SystemExit("adapter patch is not uniquely reversible")
        restored = restored.replace(replacement,
                                    text[start:end], 1)
    if restored != text:
        raise SystemExit("adapter patch changed bytes outside its anchors")

    verify_complete(output)
    return output


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source")
    parser.add_argument("output")
    parser.add_argument("--expected-sha256", default="")
    args = parser.parse_args()

    src = Path(args.source)
    dst = Path(args.output)
    text = src.read_text(encoding="utf-8")
    source_sha = sha256_text(text)
    expected = (args.expected_sha256
                or os.environ.get("SCOURGE_ADVANCED_SHA256", "")).strip().lower()
    if expected and source_sha != expected:
        raise SystemExit(
            f"stock QML hash mismatch: {source_sha} != {expected} "
            f"({src}); refusing to patch an unknown build")

    if MARKER in text:
        verify_complete(text)
        if dst != src:
            dst.write_text(text, encoding="utf-8")
        print(f"already patched: {dst}")
        return 0

    output = patch(text)

    # The output must carry the same known payload marker and exactly the
    # platform-owned additions; no package QML or OEM grid marker changes.
    if output.count("id: scourgePage") != 1:
        raise SystemExit("adapter patch lost the SCOURGE page")
    with open(dst, "w", encoding="utf-8", newline="") as handle:
        handle.write(output)
    print(f"patched: {dst}")
    print(f"source_sha256={source_sha}")
    print(f"output_sha256={sha256_text(output)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
