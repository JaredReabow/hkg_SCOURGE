# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
import unittest
from pathlib import Path

QML = Path(__file__).parents[1].joinpath("ConnectPage.qml").read_text()
README = Path(__file__).parents[1].joinpath("README.md").read_text()


class ConnectPageSourceContract(unittest.TestCase):
    def test_read_only_models_and_technical_toggle(self):
        self.assertIn("model: root.actions", QML)
        self.assertIn("modelData.icon", QML)
        self.assertIn("modelData.status", QML)
        self.assertIn('visible: root.technical; text: "ID: "', QML)
        self.assertIn('visible: root.technical; text: "Updated: "', QML)
        self.assertIn("root.technical = !root.technical", QML)

    def test_only_refresh_event_and_no_tile_dispatch(self):
        self.assertIn("signal refreshRequested()", QML)
        self.assertIn("root.refreshRequested()", QML)
        self.assertIn("interactive: true; clip: true", QML)
        self.assertNotIn("QtQuick.Controls", QML)
        self.assertIn("MouseArea {", QML)
        self.assertIn("refreshMouse.pressed", QML)
        self.assertIn('root.technical ? "#66521d"', QML)
        self.assertIn('text: root.refreshing ? "Refreshing…" : "Refresh"', QML)
        self.assertIn("set `refreshing` back to `false`", README)
        self.assertIn("Qt Quick 2.0", README)
        self.assertNotIn("Qt Quick Controls 2", README)
        handlers = [line.strip() for line in QML.splitlines() if "onClicked:" in line]
        self.assertEqual(len(handlers), 2)
        self.assertTrue(any("root.refreshRequested()" in line for line in handlers))
        self.assertTrue(any("root.technical = !root.technical" in line for line in handlers))
        for forbidden in ("commandBridge", "submitCommand", "Qt.openUrlExternally", "Process", "ssh ", "/home/root"):
            self.assertNotIn(forbidden, QML)

    def test_fixed_shell_layout_arithmetic_source_contract(self):
        # Budget actual siblings and vertical gaps for a fixed 1920x720 host.
        outer_w, outer_h, margin, gap = 1920, 720, 20, 12
        content_w, content_h = outer_w - 2 * margin, outer_h - 2 * margin
        header_title, refresh, technical = 120, 132, 148
        status = content_w - header_title - refresh - technical - 3 * gap
        header_h, overview_h = 52, 18
        grid_h = content_h - header_h - overview_h - 2 * gap
        self.assertEqual(status, 1444)
        self.assertEqual(header_title + status + refresh + technical + 3 * gap, content_w)
        self.assertEqual(grid_h, 586)
        self.assertGreater(grid_h, 0)
        self.assertIn("header.width - 120 - 132 - 148 - 3 * header.gap", QML)
        self.assertIn("parent.height - header.height - (root.technical ? 0 : overview.height) - 2 * parent.spacing", QML)
        self.assertIn("interactive: true; clip: true", QML)
        self.assertIn("cellHeight: root.technical ? 142 : 174", QML)



if __name__ == "__main__":
    unittest.main()
