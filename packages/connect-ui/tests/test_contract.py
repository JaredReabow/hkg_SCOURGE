# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
QML_ROOT = ROOT / "artifacts" / "qml" / "AppHomeScreen" / "qml_eco3.0"
CONNECT_PAGE = (QML_ROOT / "HomeScreen" / "scourge-packages" / "connect-ui"
                / "ConnectPage.qml").read_text()
PAGE = (QML_ROOT / "HomeScreen" / "scourge-packages" / "connect-ui"
        / "Page.qml").read_text()
TILE = (QML_ROOT / "component" / "scourge-packages" / "connect-ui"
        / "Tile.qml").read_text()
README = (ROOT / "README.md").read_text()
SPEC = (ROOT / "SPEC.md").read_text()
MANIFEST = json.loads((ROOT / "manifest.json").read_text())


class ConnectPageSourceContract(unittest.TestCase):
    def test_read_only_models_and_technical_toggle(self):
        self.assertIn("model: root.actions", CONNECT_PAGE)
        self.assertIn("property var action: modelData || ({})", CONNECT_PAGE)
        self.assertIn("action.icon", CONNECT_PAGE)
        self.assertIn("action.status", CONNECT_PAGE)
        self.assertIn('visible: root.technical; text: "ID: "', CONNECT_PAGE)
        self.assertIn('visible: root.technical; text: "Updated: "', CONNECT_PAGE)
        self.assertIn("root.technical = !root.technical", CONNECT_PAGE)

    def test_plain_text_and_only_refresh_event_no_dispatch(self):
        self.assertIn("signal refreshRequested()", CONNECT_PAGE)
        self.assertIn("root.refreshRequested()", CONNECT_PAGE)
        self.assertIn("interactive: true; clip: true", CONNECT_PAGE)
        self.assertNotIn("QtQuick.Controls", CONNECT_PAGE)
        text_items = re.findall(r"\bText\s*\{", CONNECT_PAGE)
        self.assertGreaterEqual(len(text_items), 8)
        self.assertEqual(CONNECT_PAGE.count("textFormat: Text.PlainText"),
                         len(text_items))
        self.assertIn('root.technical ? "#66521d"', CONNECT_PAGE)
        self.assertIn('text: root.refreshing ? "Refreshing…" : "Refresh"',
                      CONNECT_PAGE)
        self.assertIn("set `refreshing` back to `false`", README)
        self.assertIn("Qt Quick 2.0", README)
        self.assertNotIn("Qt Quick Controls 2", README)
        handlers = [line.strip() for line in CONNECT_PAGE.splitlines()
                    if "onClicked:" in line]
        self.assertEqual(len(handlers), 2)
        self.assertTrue(any("root.refreshRequested()" in line
                            for line in handlers))
        self.assertTrue(any("root.technical = !root.technical" in line
                            for line in handlers))
        for forbidden in ("commandBridge", "submitCommand",
                          "Qt.openUrlExternally", "Process", "ssh ",
                          "/home/root"):
            self.assertNotIn(forbidden, CONNECT_PAGE)

    def test_layout_budget_for_target_viewports(self):
        margin, gap = 20, 12
        header_title, refresh, technical = 120, 132, 148
        for outer_w, expected_status in ((1920, 1444), (1280, 804)):
            content_w = outer_w - 2 * margin
            status = (content_w - header_title - refresh - technical
                      - 3 * gap)
            self.assertEqual(status, expected_status)
            self.assertGreater(status, 0)
            self.assertEqual(header_title + status + refresh + technical
                             + 3 * gap, content_w)
        self.assertIn("headerRow.width - 120 - 132 - 148 - 3 * headerRow.gap",
                      CONNECT_PAGE)
        self.assertIn("(root.technical ? 1 : 2) * parent.spacing", CONNECT_PAGE)
        self.assertIn("cellHeight: root.technical ? 190 : 174", CONNECT_PAGE)
        self.assertIn("wrapMode: Text.Wrap", CONNECT_PAGE)
        self.assertIn("elide: Text.ElideRight; width: parent.width",
                      CONNECT_PAGE)
        self.assertIn("maximumLineCount: 2", CONNECT_PAGE)
        self.assertIn("interactive: true; clip: true", CONNECT_PAGE)

    def test_adapter_page_tile_and_package_metadata(self):
        self.assertIn("property int qmlGeneration: 1", PAGE)
        self.assertIn("property var entry: null", PAGE)
        self.assertIn("property var pageHost: null", PAGE)
        self.assertIn("signal closeRequested()", PAGE)
        self.assertIn("signal refreshRequested()", PAGE)
        self.assertIn("property alias refreshing:", PAGE)
        self.assertIn("property int qmlGeneration: 1", TILE)
        self.assertIn("signal activated()", TILE)
        self.assertNotIn("MouseArea", PAGE)
        self.assertNotIn("visible:", PAGE)

        self.assertEqual(MANIFEST["schema"], 2)
        self.assertEqual(MANIFEST["id"], "connect-ui")
        self.assertEqual(MANIFEST["class"], "app")
        self.assertEqual(MANIFEST["scope"], "package")
        self.assertEqual(MANIFEST["version"], "0.1.0")
        self.assertEqual(MANIFEST["services"], [])
        self.assertEqual(MANIFEST["system_changes"], [])
        self.assertEqual(MANIFEST["ui"]["contributions"], [])
        self.assertEqual(len(MANIFEST["ui"]["tiles"]), 1)
        tile = MANIFEST["ui"]["tiles"][0]
        self.assertEqual(tile["tile_id"], "connect")
        self.assertNotIn("qml_generation", tile)
        self.assertEqual(tile["tile_qml"],
                         "scourge-packages/connect-ui/Tile.qml")
        self.assertEqual(tile["page_qml"],
                         "scourge-packages/connect-ui/Page.qml")
        self.assertEqual(tile["icon"],
                         "scourge-packages/connect-ui/assets/connect_icon_n.png")
        self.assertEqual(MANIFEST["validation"]["level"], "wip")
        self.assertEqual((ROOT / "VERSION").read_text().strip().splitlines()[-1],
                         MANIFEST["version"])
        self.assertIn("class `app`, scope `package`", SPEC)

    def test_readme_contract_and_provenance(self):
        self.assertIn("WIP", README)
        self.assertNotIn("clean-room", README.lower())
        self.assertIn("pending author confirmation", README.lower())
        self.assertIn("JavaScript array", README)
        for field in ("`id`", "`label`", "`icon`", "`status`", "`available`",
                      "`source`", "`updated`"):
            self.assertIn(field, README)
        self.assertIn("Text.PlainText", README)
        self.assertIn("not a `ListModel`", README)
        self.assertIn("`y=90`/`h=630`", README)


if __name__ == "__main__":
    unittest.main()
