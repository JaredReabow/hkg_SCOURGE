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
    text = apply_embedded_tabs(text)
    text = apply_status_layout(text)
    return text


def apply_status_layout(text: str) -> str:
    """Keep every Status card inside its border and above the status line."""
    for old, new, label in (
        (
            "            Rectangle {\n"
            "                x: 0\n"
            "                y: 0\n"
            "                width: 570\n"
            "                height: 130\n",
            "            Rectangle {\n"
            "                x: 0\n"
            "                y: 0\n"
            "                width: 570\n"
            "                height: 128\n",
            "status left card",
        ),
        (
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 20\n'
            '                    text: "WLAN interface"\n'
            '                    font.pixelSize: 28\n',
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 12\n'
            '                    text: "WLAN interface"\n'
            '                    font.pixelSize: 26\n',
            "status wlan title",
        ),
        (
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 56\n'
            '                    text: root.wlanOn ? "On" : "Off"\n'
            '                    font.pixelSize: 46\n',
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 44\n'
            '                    text: root.wlanOn ? "On" : "Off"\n'
            '                    font.pixelSize: 40\n',
            "status wlan value",
        ),
        (
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 108\n'
            '                    text: !root.observationsFresh ? "Refreshing interface state..."\n',
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 96\n'
            '                    text: !root.observationsFresh ? "Refreshing interface state..."\n',
            "status wlan subtext y",
        ),
        (
            '                    font.pixelSize: 21\n'
            '                    color: root.driver ? "#7A7A7A" : "#FFB300"\n',
            '                    font.pixelSize: 18\n'
            '                    color: root.driver ? "#7A7A7A" : "#FFB300"\n',
            "status wlan subtext size",
        ),
        (
            "            Rectangle {\n"
            "                x: 610\n"
            "                y: 0\n"
            "                width: 570\n"
            "                height: 130\n",
            "            Rectangle {\n"
            "                x: 610\n"
            "                y: 0\n"
            "                width: 570\n"
            "                height: 128\n",
            "status right card",
        ),
        (
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 20\n'
            '                    text: "Current mode"\n'
            '                    font.pixelSize: 28\n',
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 12\n'
            '                    text: "Current mode"\n'
            '                    font.pixelSize: 26\n',
            "status mode title",
        ),
        (
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 56\n'
            '                    text: root.modeText()\n'
            '                    font.pixelSize: 46\n',
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 44\n'
            '                    text: root.modeText()\n'
            '                    font.pixelSize: 40\n',
            "status mode value",
        ),
        (
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 108\n'
            '                    text: "IP " + root.ipText()\n'
            '                    font.pixelSize: 21\n',
            '                QText {\n'
            '                    x: 28\n'
            '                    y: 96\n'
            '                    text: "IP " + root.ipText()\n'
            '                    font.pixelSize: 18\n',
            "status ip",
        ),
        (
            "            Row {\n"
            "                x: 0\n"
            "                y: 140\n"
            "                spacing: 12\n",
            "            Row {\n"
            "                x: 0\n"
            "                y: 136\n"
            "                spacing: 12\n",
            "status mode buttons",
        ),
        (
            "            Rectangle {\n"
            "                x: 0\n"
            "                y: 212\n"
            "                width: 1180\n"
            "                height: 96\n",
            "            Rectangle {\n"
            "                x: 0\n"
            "                y: 196\n"
            "                width: 1180\n"
            "                height: 84\n",
            "status imported card",
        ),
        (
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 14\n'
            '                    text: "Imported credentials"\n'
            '                    font.pixelSize: 24\n',
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 8\n'
            '                    text: "Imported credentials"\n'
            '                    font.pixelSize: 22\n',
            "status imported title",
        ),
        (
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 48\n'
            '                    text: root.imported\n',
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 38\n'
            '                    text: root.imported\n',
            "status imported body y",
        ),
        (
            '                    font.pixelSize: 21\n'
            '                    color: root.imported ? "#FFFFFF" : "#FFB300"\n',
            '                    font.pixelSize: 18\n'
            '                    color: root.imported ? "#FFFFFF" : "#FFB300"\n',
            "status imported body size",
        ),
        (
            "            Rectangle {\n"
            "                x: 0\n"
            "                y: 318\n"
            "                width: 570\n"
            "                height: 120\n",
            "            Rectangle {\n"
            "                x: 0\n"
            "                y: 288\n"
            "                width: 570\n"
            "                height: 126\n",
            "status ap card",
        ),
        (
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 14\n'
            '                    text: "Access point"\n'
            '                    font.pixelSize: 24\n',
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 10\n'
            '                    text: "Access point"\n'
            '                    font.pixelSize: 22\n',
            "status ap title",
        ),
        (
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 44\n'
            '                    text: root.apActive\n',
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 40\n'
            '                    text: root.apActive\n',
            "status ap line y",
        ),
        (
            '                    font.pixelSize: 24\n'
            '                    color: root.apActive ? "#4CAF50" : "#FFFFFF"\n',
            '                    font.pixelSize: 22\n'
            '                    color: root.apActive ? "#4CAF50" : "#FFFFFF"\n',
            "status ap line size",
        ),
        (
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 78\n'
            '                    text: "Key: " + (root.carplayPsk ? root.carplayPsk : "(not set)")\n'
            '                    font.pixelSize: 24\n',
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 72\n'
            '                    text: "Key: " + (root.carplayPsk ? root.carplayPsk : "(not set)")\n'
            '                    font.pixelSize: 22\n',
            "status ap key",
        ),
        (
            "            Rectangle {\n"
            "                x: 610\n"
            "                y: 318\n"
            "                width: 570\n"
            "                height: 96\n",
            "            Rectangle {\n"
            "                x: 610\n"
            "                y: 288\n"
            "                width: 570\n"
            "                height: 126\n",
            "status ssh card",
        ),
        (
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 14\n'
            '                    text: "SSH"\n'
            '                    font.pixelSize: 24\n',
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 10\n'
            '                    text: "SSH"\n'
            '                    font.pixelSize: 22\n',
            "status ssh title",
        ),
        (
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 48\n'
            '                    text: root.sshActive\n',
            '                QText {\n'
            '                    x: 24\n'
            '                    y: 42\n'
            '                    text: root.sshActive\n',
            "status ssh line y",
        ),
        (
            '                    font.pixelSize: root.sshActive ? 21 : 24\n',
            '                    font.pixelSize: root.sshActive ? 20 : 22\n',
            "status ssh line size",
        ),
        (
            '            QText {\n'
            '                x: 4\n'
            '                y: 428\n'
            '                width: 1172\n'
            '                text: root.daemonMessage\n'
            '                font.pixelSize: 20\n',
            '            QText {\n'
            '                x: 4\n'
            '                y: 424\n'
            '                width: 1172\n'
            '                text: root.daemonMessage\n'
            '                font.pixelSize: 18\n',
            "status message",
        ),
    ):
        text = replace_once(text, old, new, label)
    return text


def apply_embedded_tabs(text: str) -> str:
    """Let Networking mount one WiFi subsection per top-level tab."""
    text = replace_once(
        text,
        "    property int qmlGeneration: 1\n",
        "    property int qmlGeneration: 1\n"
        "    // Networking sets embedded=true and a catalogued currentTab\n"
        "    // section; the host then owns the tab strip and outer chrome.\n"
        "    property bool embedded: false\n",
        "page embedded property",
    )
    text = replace_once(
        text,
        "    width: AppHomeModel.isWideScr ? DEVICE_WIDTH : ConstantModel.SCREEN_WIDTH\n"
        "    height: DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y\n",
        "    width: root.embedded && root.parent ? root.parent.width\n"
        "           : (AppHomeModel.isWideScr ? DEVICE_WIDTH : ConstantModel.SCREEN_WIDTH)\n"
        "    height: root.embedded && root.parent ? root.parent.height\n"
        "            : (DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y)\n",
        "page embedded geometry",
    )
    text = replace_once(
        text,
        "        x: root.showConsole ? 16 : (root.width - width) / 2\n",
        "        x: root.embedded ? (root.width - width) / 2\n"
        "           : (root.showConsole ? 16 : (root.width - width) / 2)\n",
        "page embedded content x",
    )
    text = replace_once(
        text,
        "    Rectangle {\n"
        "        id: closeButton\n"
        '        objectName: "wifiExit"\n',
        "    Rectangle {\n"
        "        id: closeButton\n"
        '        objectName: "wifiExit"\n'
        "        visible: !root.embedded\n",
        "page embedded close",
    )
    for ident, anchor in (
        ("headerIcon", "        Image {\n            id: headerIcon\n"),
        ("title", "        QText {\n            id: title\n"),
        ("subtitle", "        QText {\n            id: subtitle\n"),
        ("tabRow", "        Row {\n            id: tabRow\n"),
    ):
        text = replace_once(
            text,
            anchor,
            anchor + "            visible: !root.embedded\n",
            f"page embedded {ident}",
        )
    text = replace_once(
        text,
        "    Rectangle {\n"
        "        id: consolePanel\n"
        "        visible: root.showConsole\n",
        "    Rectangle {\n"
        "        id: consolePanel\n"
        "        visible: root.showConsole && !root.embedded\n",
        "page embedded console",
    )
    for ident, index in (
        ("statusTab", 0),
        ("clientTab", 1),
        ("carplayTab", 2),
        ("sshTab", 3),
    ):
        old = (
            "        Item {\n"
            f"            id: {ident}\n"
            "            x: 0\n"
            "            y: 170\n"
            "            width: 1180\n"
            "            height: 450\n"
            f"            visible: root.currentTab === {index}\n"
        )
        new = (
            "        Item {\n"
            f"            id: {ident}\n"
            "            x: 0\n"
            "            y: root.embedded ? 0 : 170\n"
            "            width: 1180\n"
            "            height: root.embedded ? root.height : 450\n"
            f"            visible: root.currentTab === {index}\n"
        )
        text = replace_once(text, old, new, f"page embedded {ident}")
    # Tidy the former standalone-page overlaps now that each section gets a
    # clean full-width canvas inside Networking.
    text = replace_once(
        text,
        '                QText {\n'
        '                    x: 24\n'
        '                    y: 140\n'
        '                    width: 520\n'
        '                    text: "Press Start CarPlay AP, then pick the car on the iPhone: "\n'
        '                          + "Settings > General > CarPlay > Available Cars."\n'
        '                    font.pixelSize: 19\n'
        '                    color: "#B0B0B0"\n'
        '                    wrapMode: Text.WordWrap\n'
        '                }\n',
        "",
        "page carplay instruction",
    )
    text = replace_once(
        text,
        '                text: (root.pairMessage !== "" && root.daemonMessage !== "")\n'
        '                      ? (root.pairMessage + "   \\u00b7   " + root.daemonMessage)\n'
        '                      : (root.pairMessage !== "" ? root.pairMessage : root.daemonMessage)\n',
        '                text: (root.pairMessage !== "" || root.daemonMessage !== "")\n'
        '                      ? ((root.pairMessage !== "" && root.daemonMessage !== "")\n'
        '                         ? (root.pairMessage + "   \\u00b7   " + root.daemonMessage)\n'
        '                         : (root.pairMessage !== "" ? root.pairMessage : root.daemonMessage))\n'
        '                      : "Press Start CarPlay AP, then pick Ioniq 5 on iPhone: Settings > General > CarPlay > Available Cars."\n',
        "page carplay default hint",
    )
    text = replace_once(
        text,
        '                QText {\n'
        '                    x: 24\n'
        '                    y: 132\n'
        '                    width: 520\n'
        '                    text: "SSH is key-only. Import authorized_keys from the USB root. "\n'
        '                          + "If no key is present, dropbear listens but refuses every login."\n'
        '                    font.pixelSize: 20\n'
        '                    color: "#FFB300"\n'
        '                    wrapMode: Text.WordWrap\n'
        '                }\n',
        '                QText {\n'
        '                    x: 24\n'
        '                    y: 124\n'
        '                    width: 520\n'
        '                    text: "SSH is key-only. Import authorized_keys from the USB root; "\n'
        '                          + "without a key dropbear refuses every login."\n'
        '                    font.pixelSize: 18\n'
        '                    color: "#FFB300"\n'
        '                    wrapMode: Text.WordWrap\n'
        '                }\n',
        "page ssh credential hint",
    )
    text = replace_once(
        text,
        '                QText {\n'
        '                    x: 24\n'
        '                    y: 44\n'
        '                    width: 1120\n'
        '                    text: "SSH is reachable over the head unit\'s WLAN. With an Orange Pi "\n'
        '                          + "ECM gadget connected it is also reachable over the USB link at "\n'
        '                          + "10.55.0.2, even when WiFi is Off. In CarPlay AP mode the WLAN "\n'
        '                          + "address is normally 10.42.0.1. In client mode use the IP shown "\n'
        '                          + "on the Status tab. The app adds the selected port to wlan0 and, "\n'
        '                          + "when present, usb0. Dropbear is static and does not depend on "\n'
        '                          + "the head unit\'s glibc."\n'
        '                    font.pixelSize: 20\n'
        '                    color: "#B0B0B0"\n'
        '                    wrapMode: Text.WordWrap\n'
        '                }\n',
        '                QText {\n'
        '                    x: 24\n'
        '                    y: 42\n'
        '                    width: 1120\n'
        '                    text: "SSH is reachable over the head unit\'s WLAN; with the Pi ECM gadget "\n'
        '                          + "it is also at 10.55.0.2 even when WiFi is Off. CarPlay AP uses "\n'
        '                          + "10.42.0.1; in client mode use the IP shown on the Status tab. "\n'
        '                          + "The configured port is opened on wlan0 and usb0. Dropbear is static."\n'
        '                    font.pixelSize: 18\n'
        '                    color: "#B0B0B0"\n'
        '                    wrapMode: Text.WordWrap\n'
        '                }\n',
        "page ssh notes body",
    )
    text = replace_once(
        text,
        "                QText {\n"
        "                    x: 24\n"
        "                    y: 108\n"
        "                    width: 1120\n"
        "                    visible: root.sshPortFallback || root.vendorSsh22\n",
        "                QText {\n"
        "                    x: 24\n"
        "                    y: 114\n"
        "                    width: 1120\n"
        "                    visible: root.sshPortFallback || root.vendorSsh22\n",
        "page ssh fallback y",
    )
    text = replace_once(
        text,
        '                    y: 146\n'
        '                    text: "Secure console: "',
        '                    y: 138\n'
        '                    text: "Secure console: "',
        "page ssh console y",
    )
    text = replace_once(
        text,
        '                    y: 164\n'
        '                    width: 1120\n'
        '                    text: "Authorized keys: "',
        '                    y: 158\n'
        '                    width: 1120\n'
        '                    text: "Authorized keys: "',
        "page ssh keys y",
    )
    text = replace_once(
        text,
        "            Rectangle {\n"
        "                x: 0\n"
        "                y: 326\n"
        "                width: 1180\n"
        "                height: 124\n",
        "            Rectangle {\n"
        "                x: 0\n"
        "                y: 332\n"
        "                width: 1180\n"
        "                height: 122\n",
        "page carplay identity card y",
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
