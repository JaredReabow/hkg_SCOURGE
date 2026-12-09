#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Render the checked-in adapter QML from the frozen Wifi1b QML.

The rendered files are manifest-authoritative package sources.  The legacy
Wifi1b QML stays untouched for the legacy installer and adoption inventory.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

GENERIC = [
    ("WIFI1B_PAYLOAD_260128", "WIFI_PACKAGE_260128"),
    ("WiFi 1b", "WiFi"),
    ("WiFi2", "WiFi"),
    ("file:///app/share/AppHomeScreen/wifi1b/wifi1b_icon_",
     "file:///app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/assets/wifi_icon_"),
    ("file:///app/share/AppHomeScreen/wifi/wifi_icon_",
     "file:///app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/assets/wifi_icon_"),
    ('import "../component/common"', 'import "../../../component/common"'),
    ('import "../component"', 'import "../../../component/scourge-packages/wifi"'),
    ('import "common"', 'import "../../../component/common"'),
    ("Wifi1b", "Wifi"),
    ("wifi1b", "wifi"),
    ("WIFI1B", "WIFI"),
]

PAGE_OPEN_OLD = """    function open() {
        if (atOtherApp) {
            requested = false
            visible = false
            return
        }
        openSerial++
        requested = true
        visible = true
        openedAt = Date.now()
        homeBaselineValid = false
        refresh()
        refreshHome()
    }
    function close() {
        if (!requested && !visible) return
        requested = false
        visible = false
        openSerial++
        homeBaselineValid = false
        closed()
    }
"""

PAGE_OPEN_NEW = """    function open() {
        if (atOtherApp) {
            requested = false
            return
        }
        if (requested) return
        openSerial++
        requested = true
        openedAt = Date.now()
        homeBaselineValid = false
        refresh()
        refreshHome()
    }
    function close() {
        if (!requested) return
        requested = false
        openSerial++
        homeBaselineValid = false
        closed()
    }
    function requestClose() {
        closeRequested()
        close()
    }
"""

PAGE_VISIBLE_OLD = """    // Do not bind `visible` to `requested`.  Older Tweaks/Battery host
    // variants assign wifiPage.visible directly; a direct assignment
    // destroys a QML binding, which made Exit set requested=false while the
    // page stayed painted.  Keep the two properties synchronized explicitly
    // so both open()/close() and legacy host assignments work.
    visible: false
    focus: visible
"""

PAGE_VISIBLE_NEW = """    // Adapter contract: open()/close() drive requested; a passive adapter
    // host that sets pageHost owns the containing page visibility instead.
    visible: pageHost ? true : (requested && !atOtherApp)
    focus: pageHost ? false : visible
"""

PAGE_HANDLERS_OLD = """    onVisibleChanged: {
        console.log("[WifiPage] visible=" + visible + " requested=" + requested
                    + " atOtherApp=" + atOtherApp + " serial=" + openSerial)
        if (visible && atOtherApp) {
            close()
            return
        }
        if (visible && !requested) {
            // Compatibility for a host that assigns .visible = true instead
            // of calling open().  Re-arm the page exactly once.
            requested = true
            openSerial++
            openedAt = Date.now()
            homeBaselineValid = false
            refresh()
            refreshHome()
        } else if (!visible && requested) {
            requested = false
        }
    }

    onRequestedChanged: {
        if (requested && !atOtherApp && !visible)
            visible = true
        else if (!requested && visible)
            visible = false
    }
"""

PAGE_HANDLERS_NEW = """    onVisibleChanged: {
        console.log("[WifiPage] visible=" + visible + " requested=" + requested
                    + " atOtherApp=" + atOtherApp + " serial=" + openSerial)
        if (visible && atOtherApp)
            close()
    }
"""


def apply_generic(text: str) -> str:
    for old, new in GENERIC:
        text = text.replace(old, new)
    return text


def require(text: str, needle: str, label: str) -> None:
    if needle not in text:
        raise SystemExit(f"{label}: expected text missing: {needle!r}")


def replace_once(text: str, old: str, new: str, label: str) -> str:
    require(text, old, label)
    return text.replace(old, new, 1)


def render_page(source: str, build: str) -> str:
    text = apply_generic(source)
    require(text, "    signal closed()\n", "page")
    text = text.replace(
        "    signal closed()\n",
        "    signal closed()\n"
        "    // Adapter contract: a passive platform host may own visibility\n"
        "    // and connect closeRequested; otherwise the page owns these hooks.\n"
        "    property var pageHost: null\n"
        "    property int qmlGeneration: 1\n"
        f'    property string qmlBuild: "{build}"\n'
        "    signal closeRequested()\n",
        1,
    )
    text = replace_once(text, PAGE_VISIBLE_OLD, PAGE_VISIBLE_NEW, "page visible")
    text = replace_once(text, PAGE_OPEN_OLD, PAGE_OPEN_NEW, "page open/close")
    text = replace_once(text, PAGE_HANDLERS_OLD, PAGE_HANDLERS_NEW, "page handlers")
    text = replace_once(text, "    property int sshPort: 2224\n",
                        "    property int sshPort: 0\n", "page sshPort")
    text = replace_once(
        text,
        '    readonly property string daemonBase: "http://127.0.0.1:8093"\n',
        '    // Ports are package-owned. Read the installed ports.json instead of\n'
        '    // embedding a UI literal; the daemon status updates the live values.\n'
        '    property int httpPort: 0\n'
        '    readonly property string daemonBase: "http://127.0.0.1:" + root.httpPort\n',
        "page daemonBase",
    )
    require(text, "    readonly property bool carplayMode: mode === \"carplay\"\n", "page")
    text = text.replace(
        "    readonly property bool carplayMode: mode === \"carplay\"\n",
        "    readonly property bool carplayMode: mode === \"carplay\"\n\n"
        "    function loadPorts() {\n"
        "        var xhr = new XMLHttpRequest()\n"
        "        try {\n"
        "            xhr.open(\"GET\", \"file:///rw_data/wifi/ports.json\", false)\n"
        "            xhr.send()\n"
        "            if (xhr.status === 0 || xhr.status === 200) {\n"
        "                var p = JSON.parse(xhr.responseText)\n"
        "                if (typeof p.http === \"number\" && p.http > 0) root.httpPort = p.http\n"
        "                if (typeof p.ssh === \"number\" && p.ssh > 0) root.sshPort = p.ssh\n"
        "            }\n"
        "        } catch (e) {\n"
        "            console.log(\"[WifiPage] ports.json unavailable: \" + e)\n"
        "        }\n"
        "    }\n"
        "    Component.onCompleted: loadPorts()\n",
        1,
    )
    text = replace_once(
        text,
        '        return "ssh wifi@" + ipText() + " -p " + sshPort\n',
        '        if (!sshPort) return "ssh wifi@<head-unit-ip> (port pending)"\n'
        '        return "ssh wifi@" + ipText() + " -p " + sshPort\n',
        "page ssh command",
    )
    text = replace_once(
        text,
        '    function sshCommand() {\n',
        '    function sshCommand() {\n',
        "page ssh function",
    )
    text = text.replace('"Not a Wifi status response"', '"Not a WiFi status response"')
    text = text.replace('text: "Wifi \\u00b7 static supplicant',
                        'text: "WiFi \\u00b7 static supplicant')
    # Only the Exit button calls close directly; the Connections use close
    # for foreground/navigation teardown and must not emit closeRequested.
    text = replace_once(
        text,
        "        MouseArea {\n"
        "            id: closeMouse\n"
        "            anchors.fill: parent\n"
        "            preventStealing: true\n"
        "            onClicked: root.close()\n"
        "        }\n",
        "        MouseArea {\n"
        "            id: closeMouse\n"
        "            anchors.fill: parent\n"
        "            preventStealing: true\n"
        "            onClicked: root.requestClose()\n"
        "        }\n",
        "page exit button",
    )
    return text


def render_tile(source: str, build: str) -> str:
    text = apply_generic(source)
    text = replace_once(text, "    width: 306\n    height: 249\n", "", "tile geometry")
    text = replace_once(
        text,
        "    signal clicked()\n",
        "    signal clicked()\n"
        "    signal activated()\n"
        "    property int qmlGeneration: 1\n"
        f'    property string qmlBuild: "{build}"\n'
        '    property string title: "WiFi"\n'
        '    property string subtitle: "WiFi"\n'
        '    property string glyph: "W"\n',
        "tile contract",
    )
    text = replace_once(text, "        onClicked: root.clicked()\n",
                        "        onClicked: { root.clicked(); root.activated() }\n",
                        "tile activation")
    return text


def render_helpers(source: str) -> str:
    return apply_generic(source)


def check_clean(path: Path, text: str) -> None:
    for marker in ("wifi1b", "Wifi1b", "WIFI1B"):
        if marker in text:
            raise SystemExit(f"{path}: legacy identity survived: {marker}")
    if "visible = " in text:
        raise SystemExit(f"{path}: direct visible assignment breaks the adapter contract")


def main() -> int:
    root = Path(__file__).resolve().parents[1]
    legacy = root.parent
    package = json.loads((root / "package.json").read_text(encoding="utf-8"))
    build = f"{package['id']}-{package['version']}"
    qml = root / "qml/AppHomeScreen/qml_eco3.0"
    page_src = legacy / "artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/Wifi1bPage.qml"
    tile_src = legacy / "artifacts/qml/AppHomeScreen/qml_eco3.0/component/Wifi1bTile.qml"
    files = {
        qml / "HomeScreen/scourge-packages/wifi/Page.qml": render_page(
            page_src.read_text(encoding="utf-8"), build),
        qml / "component/scourge-packages/wifi/Tile.qml": render_tile(
            tile_src.read_text(encoding="utf-8"), build),
        qml / "component/scourge-packages/wifi/WifiSwitch.qml": render_helpers(
            (legacy / "artifacts/qml/AppHomeScreen/qml_eco3.0/component/Wifi1bSwitch.qml")
            .read_text(encoding="utf-8")),
        qml / "component/scourge-packages/wifi/WifiButton.qml": render_helpers(
            (legacy / "artifacts/qml/AppHomeScreen/qml_eco3.0/component/Wifi1bButton.qml")
            .read_text(encoding="utf-8")),
    }
    check = "--check" in sys.argv[1:]
    bad = False
    for path, text in files.items():
        check_clean(path, text)
        if check:
            if not path.is_file() or path.read_text(encoding="utf-8") != text:
                print(f"stale: {path.relative_to(root)}", file=sys.stderr)
                bad = True
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
            print(f"wrote {path.relative_to(root)}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
