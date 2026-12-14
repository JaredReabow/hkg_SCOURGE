#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Static contract checks for the production HomeScreen adapter QML.

Narrow source checks, not a substitute for the Qt runtime test: they keep the
adapter lane out of the OEM grid model, keep package-shaped fixtures free of
adapter geometry, and keep the page-host lifecycle and driving hooks explicit.
"""
import re
import sys
from pathlib import Path

GRID_MARKERS = (
    "AppHomeModel",
    "firstEmptySlot",
    "getPageDisplayListModel",
    "updateItemVisible",
    "menuPage",
    "k_nbrOfColumns",
    "QMenuPage",
)


def strip_comments(text: str) -> str:
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return re.sub(r"//[^\n]*", "", text)


def require(condition, message):
    if not condition:
        raise SystemExit(f"FAIL: {message}")


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: check_contracts.py <adapter-qml-dir>")
    qml = Path(sys.argv[1]).resolve()

    lane = read(qml / "AdapterLane.qml")
    for marker in GRID_MARKERS:
        require(marker not in strip_comments(lane),
                f"AdapterLane.qml references OEM grid marker {marker!r}")
    for needle in ("layout.tiles", "registry.manifests", "pageNumber",
                   "cellsPerPage", "originX", "originY", "tileActivated"):
        require(needle in lane, f"AdapterLane.qml is missing {needle!r}")
    require("computeBuild" in lane and "registry/layout revision mismatch" in lane,
            "AdapterLane.qml must join the pair and reject a revision mismatch")
    require("has no registry entry" in lane,
            "AdapterLane.qml must fail closed on a missing registry entry")
    require("layout.pages !== 3" in lane
            and "pages; the home renders 3" in lane,
            "AdapterLane.qml must fail closed when layout.pages is not 3")
    require("allAppsHostAvailable" in lane and "All Apps host" in lane,
            "AdapterLane.qml must block visible All Apps overflow")
    require("adapterErrorBanner" in lane, "AdapterLane.qml needs a visible error banner")

    tile = read(qml / "AdapterTile.qml")
    require("property int qmlGeneration" not in tile,
            "AdapterTile.qml is the adapter cell, not the package tile")
    require("expectedGeneration" in tile and "qmlGeneration" in tile,
            "AdapterTile.qml must verify the package qmlGeneration")
    require("signal activated(var entry)" in tile,
            "AdapterTile.qml must emit activated(entry)")
    require("activation pending" in tile,
            "AdapterTile.qml must show the activation-pending badge")
    require("item.clicked" in tile,
            "AdapterTile.qml must keep the legacy clicked() bootstrap")
    for line in tile.splitlines():
        require(not re.match(r"^    (x|y|width|height|visible)\s*:\s*[0-9]", line),
                f"AdapterTile.qml must not hard-code geometry: {line.strip()}")

    host = read(qml / "AdapterPageHost.qml")
    for needle in ("y: 90", "height: 630", "z: 2100", "focus: visible",
                   "adapterInputShield", "visible: (requested || drivingWarning",
                   "drivingRestriction", "drivingAcknowledged",
                   "drivingWarning", "drivingPolicy", "pageDrivingPolicy",
                   "candidate.allow_driving !== true",
                   "drivingWarning", "asynchronous: true",
                   "if (root.pendingOpen)"):
        require(needle in host, f"AdapterPageHost.qml is missing {needle!r}")
    for hook in ("onButtonBackClicked", "onIsAtOtherAppChanged",
                 "onSysPopupShowingChanged", "onCurrentScreenChanged",
                 "onCurrentHomeAdvancedPageIdxChanged",
                 "onRequestHomeByPPChanged"):
        require(hook in host, f"AdapterPageHost.qml is missing {hook}")
    for dead in ("property int homeSeq", "property int starSeq",
                 "onHomeSeqChanged", "onStarSeqChanged"):
        require(dead not in host,
                f"AdapterPageHost.qml must not declare an unwired Home/Star "
                f"hook: {dead!r}")
    require("root.requested && isSameEntry" in host,
            "AdapterPageHost.open() must be idempotent")
    require("if (!wasOpen)" in host,
            "AdapterPageHost.close() must be idempotent")
    for needle in ("function pageLifecycleOpen", "function pageLifecycleClose",
                   'typeof item.open === "function"',
                   'typeof item.close === "function"',
                   "if (item.entry !== undefined)",
                   "if (item.pageHost !== undefined)",
                   "loadedEntry", "loadedPageUrl"):
        require(needle in host,
                f"AdapterPageHost.qml must implement the docs/25 page contract: "
                f"missing {needle!r}")
    require("/app/share/AppHomeScreen" not in host,
            "AdapterPageHost.qml must not derive or accept a QML path")

    registry = read(qml / "AdapterRegistry.qml")
    for needle in ("safeManifestPath", "qml_generation", "#scourge-gen=",
                   "manifests", "qmlRoot", "revision"):
        require(needle in registry,
                f"AdapterRegistry.qml is missing {needle!r}")
    require("non-conforming QML path" in registry,
            "AdapterRegistry.qml must reject non-conforming paths")
    require("requestSeq" in registry,
            "AdapterRegistry.qml must ignore stale in-flight reads")

    layout = read(qml / "AdapterLayout.qml")
    for needle in ("cells_per_page", "all_apps", "fallback_available",
                   "duplicate layout tile", "two tiles", "invalid cell"):
        require(needle in layout, f"AdapterLayout.qml is missing {needle!r}")

    print("PASS: production adapter contracts (layout join, generation handshake, "
          "page host, driving, fail-closed sources, no OEM grid markers)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
