#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Textual adapter QML contract tests (no vendor Qt runtime available)."""
from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
QML = ROOT / "qml/AppHomeScreen/qml_eco3.0"
PAGE = QML / "HomeScreen/scourge-packages/wifi/Page.qml"
TILE = QML / "component/scourge-packages/wifi/Tile.qml"


class QmlTests(unittest.TestCase):
    def test_renderer_is_current(self) -> None:
        result = subprocess.run([sys.executable, str(ROOT / "scripts/render_qml.py"),
                                 "--check"], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_no_legacy_identity(self) -> None:
        for path in QML.rglob("*"):
            if not path.is_file() or path.suffix != ".qml":
                continue
            text = path.read_text(encoding="utf-8")
            for token in ("wifi1b", "Wifi1b", "WIFI1B"):
                self.assertNotIn(token, text, path)
            self.assertNotIn("visible = ", text, path)

    def test_page_contract(self) -> None:
        text = PAGE.read_text(encoding="utf-8")
        self.assertIn("property bool requested: false", text)
        self.assertIn("function open()", text)
        self.assertIn("function close()", text)
        self.assertIn("signal closeRequested()", text)
        self.assertIn("visible: pageHost ? true : (requested && !atOtherApp)", text)
        self.assertIn("property var pageHost: null", text)
        self.assertIn("property bool embedded: false", text)
        self.assertIn("visible: !root.embedded", text)
        self.assertIn("y: root.embedded ? 0 : 170", text)
        self.assertIn("height: root.embedded ? root.height : 450", text)
        self.assertIn("visible: root.showConsole && !root.embedded", text)
        self.assertIn("qmlGeneration: 1", text)
        self.assertIn("requested && !atOtherApp", text)
        self.assertIn("function requestClose()", text)
        self.assertIn("onClicked: root.requestClose()", text)
        # The page owns no shared HomeScreen patch.
        self.assertNotIn('import "../component"', text)
        self.assertIn('import "../../../component/scourge-packages/wifi"', text)
        self.assertIn('import "../../../component/common"', text)

    def test_page_ports_are_not_hardcoded(self) -> None:
        text = PAGE.read_text(encoding="utf-8")
        self.assertIn("property int httpPort: 0", text)
        self.assertIn("property int sshPort: 0", text)
        self.assertIn('"http://127.0.0.1:" + root.httpPort', text)
        self.assertIn("file:///rw_data/wifi/ports.json", text)
        self.assertIn("function loadPorts()", text)
        self.assertNotIn("8093", text)
        self.assertNotIn("2224", text)

    def test_page_status_identity(self) -> None:
        text = PAGE.read_text(encoding="utf-8")
        self.assertIn('if (d.app !== "wifi" || d.backend !== "static_supplicant")', text)
        self.assertIn('carplayControl = d.carplay_control === "stock" ? "stock" : "wifi"', text)
        self.assertIn('text: "WiFi"', text)
        self.assertIn("file:///app/share/AppHomeScreen/qml_eco3.0/component/"
                      "scourge-packages/wifi/assets/wifi_icon_n.png", text)

    def test_tile_contract(self) -> None:
        text = TILE.read_text(encoding="utf-8")
        self.assertIn("signal activated()", text)
        self.assertIn("signal clicked()", text)
        self.assertIn("qmlGeneration: 1", text)
        self.assertIn("property string title:", text)
        self.assertIn("property string subtitle:", text)
        self.assertIn("property string glyph:", text)
        self.assertIn("root.clicked()", text)
        self.assertIn("root.activated()", text)
        self.assertNotIn("width: 306", text)
        self.assertNotIn("height: 249", text)
        self.assertNotIn("AppHomeModel", text)
        self.assertIn('import "../../../component/common"', text)
        self.assertIn("file:///app/share/AppHomeScreen/qml_eco3.0/component/"
                      "scourge-packages/wifi/assets/wifi_icon_n.png", text)

    def test_helpers_are_local(self) -> None:
        for name in ("WifiSwitch.qml", "WifiButton.qml"):
            text = (TILE.parent / name).read_text(encoding="utf-8")
            self.assertIn('import "../../../component/common"', text)
            self.assertIn("SPDX-License-Identifier: AGPL-3.0-only", text)


if __name__ == "__main__":
    unittest.main()
