#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Static contract checks for the adapter spike.

These are intentionally narrow source checks, not a substitute for the Qt
runtime test: they keep the demo tile from acquiring coordinates, keep the
adapter lane out of OEM grid models, and keep the manifest path and generation
contracts explicit.
"""
import json
import pathlib
import re
import sys

OEM_GRID_MARKERS = (
    "AppHomeModel",
    "firstEmptySlot",
    "getPageDisplayListModel",
    "updateItemVisible",
    "menuPage",
    "k_nbrOfColumns",
    "QMenuPage",
)


def read(path):
    return path.read_text(encoding="utf-8")


def require(condition, message):
    if not condition:
        raise SystemExit(f"FAIL: {message}")


def strip_comments(text):
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return re.sub(r"//[^\n]*", "", text)


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: check_contracts.py <qml-dir>")
    qml = pathlib.Path(sys.argv[1]).resolve()

    platform_lane = (
        "AdapterContent.qml",
        "AdapterTileDelegate.qml",
        "AdapterAllMenus.qml",
        "Registry.qml",
        "demo/DemoTile.qml",
    )
    for name in platform_lane:
        text = strip_comments(read(qml / name))
        for marker in OEM_GRID_MARKERS:
            require(marker not in text,
                    f"{name} references OEM grid marker {marker!r}")

    page_text = strip_comments(read(qml / "demo/DemoPage.qml"))
    require("AppHomeModel" not in page_text,
            "DemoPage.qml must not access AppHomeModel")
    require("preventStealing" not in page_text,
            "DemoPage.qml must not own the input shield; the page host does")

    tile = read(qml / "demo/DemoTile.qml")
    require("signal activated()" in tile,
            "DemoTile.qml must expose signal activated()")
    require("property int qmlGeneration" in tile and
            "property string qmlBuild" in tile,
            "DemoTile.qml must expose qmlGeneration/qmlBuild markers")
    for line in tile.splitlines():
        require(not re.match(r"^    (x|y|width|height|visible)\s*:", line),
                f"DemoTile.qml must not bind root geometry/visibility: {line.strip()}")

    host = read(qml / "AdapterPageHost.qml")
    require("visible: requested && !atOtherApp" in host,
            "AdapterPageHost.qml must bind visible to requested && !atOtherApp")
    require("function open(" in host and "function close(" in host,
            "AdapterPageHost.qml must expose open()/close()")
    require("root.requested && isSameEntry" in host,
            "AdapterPageHost.open() must be idempotent for the same entry")
    require("if (!root.requested && !root.pendingOpen)" in host,
            "AdapterPageHost.close() must be idempotent")
    require("z: 2000" in host, "AdapterPageHost.qml must declare z: 2000")
    require("y: 90" in host and "height: 630" in host,
            "AdapterPageHost.qml defaults must be y=90/height=630")
    require("width: parent ? parent.width : 0" in host,
            "AdapterPageHost.qml width must come from the home surface")
    require("focus: visible" in host,
            "AdapterPageHost.qml must own focus while visible")
    require("adapterInputShield" in host,
            "AdapterPageHost.qml must own the input shield")
    require("asynchronous: true" in host,
            "AdapterPageHost.qml Loader must be asynchronous for the late-load gate")
    require("if (root.pendingOpen)" in host,
            "AdapterPageHost.qml must guard reopen on a late load")
    for hook in ("onButtonBackClicked", "onIsAtOtherAppChanged",
                 "onSysPopupShowingChanged", "onCurrentScreenChanged",
                 "onCurrentHomeAdvancedPageIdxChanged", "onRequestHomeByPPChanged",
                 "onHomeSeqChanged", "onStarSeqChanged"):
        require(hook in host, f"AdapterPageHost.qml is missing {hook}")

    content = read(qml / "AdapterContent.qml")
    require("blocked: hasOverflow && !allMenusHostAvailable" in content,
            "AdapterContent.qml must block only overflow with no All Apps host")
    require("softWarning: !allMenusHostAvailable && !hasOverflow" in content,
            "AdapterContent.qml must keep a soft fallback warning when all tiles fit")
    require("All Apps fallback unavailable" in content,
            "AdapterContent.qml must name the unavailable fallback")

    home = read(qml / "AdapterHome.qml")
    require("y: 90" in home and "height: 630" in home,
            "AdapterHome.qml content band must be y=90/height=630")
    require("AdapterContent" in home and "AdapterPageHost" in home,
            "AdapterHome.qml must compose both adapter anchors")
    require("allMenusHostAvailable" in home,
            "AdapterHome.qml must expose All Apps host availability")

    registry = read(qml / "Registry.qml")
    require("manifests" in registry and "JSON.parse" in registry,
            "Registry.qml must parse manifests and track revision")
    require("tile_qml" in registry and "page_qml" in registry,
            "Registry.qml must consume manifest tile_qml/page_qml")
    require("qml_generation" in registry and "#scourge-gen=" in registry,
            "Registry.qml must implement generation-keyed QML URLs")
    require("parsed.sort" in registry and "order" in registry,
            "Registry.qml must sort manifests by order/id/tile_id")
    require("safeManifestPath" in registry and "qmlRoot" in registry,
            "Registry.qml must resolve and contain manifest QML paths")
    require("nextRevision === root.revision" in registry,
            "Registry.qml must ignore same-revision content changes")

    default = json.loads(read(pathlib.Path(__file__).parent /
                              "fixtures/rw_data/scourge/ui/registry.json"))
    require(default.get("schema") == 1 and default.get("revision") == 1,
            "fixture registry must be schema 1 revision 1")
    manifests = default.get("manifests", [])
    require(len(manifests) == 2,
            "fixture registry must carry one single-tile and one multi-tile manifest")
    single, multi = manifests
    require(set(single) <= {"id", "tile_id", "display_name", "subtitle", "glyph",
                            "order", "tile_qml", "page_qml", "qml_generation"},
            "fixture manifest carries unexpected keys")
    oem = "/app/share/AppHomeScreen/qml_eco3.0/"
    require(single["tile_qml"] == oem + f"component/scourge-packages/{single['id']}/Tile.qml",
            "single-tile manifest must use component/scourge-packages/<id>/Tile.qml")
    require(single["page_qml"] == oem + f"HomeScreen/scourge-packages/{single['id']}/Page.qml",
            "single-tile manifest must use HomeScreen/scourge-packages/<id>/Page.qml")
    require(multi["tile_id"] == "clock" and
            multi["tile_qml"].endswith("/component/scourge-packages/multi-demo/tiles/clock/Tile.qml") and
            multi["page_qml"].endswith("/HomeScreen/scourge-packages/multi-demo/pages/clock/Page.qml"),
            "multi-tile manifest must use component/.../tiles/<tile_id>/ and HomeScreen/.../pages/<tile_id>/")
    for entry in manifests:
        require(entry["qml_generation"] >= 1,
                "fixture qml_generation must be positive")
        for key in ("tile_qml", "page_qml"):
            path = entry[key]
            require(path.startswith(oem), f"fixture {key} must be under the adapter root")
            relative = path[len(oem):]
            require(".." not in relative.split("/") and not relative.startswith("/"),
                    f"fixture {key} path must be contained")
        for forbidden in ("x", "y", "width", "height", "visible"):
            require(forbidden not in entry,
                    f"fixture manifest must not carry coordinates: {forbidden}")

    print("PASS: adapter contracts (manifest paths, generation reload, "
          "idempotent page host, All Apps fallback policy, no OEM grid markers)")


if __name__ == "__main__":
    main()
