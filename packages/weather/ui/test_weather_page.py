# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host checks for the standalone first-party Weather page contract."""

from pathlib import Path
import unittest


PAGE = Path(__file__).with_name("WeatherPage.qml").read_text()


class WeatherPageTest(unittest.TestCase):
    def test_embedded_page_and_local_service_contract(self):
        self.assertIn("import QtQuick 2.0", PAGE)
        self.assertIn("function open()", PAGE)
        self.assertIn("function close()", PAGE)
        self.assertIn("signal closed()", PAGE)
        self.assertIn('property string serviceHost: "127.0.0.1"', PAGE)
        self.assertIn('serviceHost === "127.0.0.1"', PAGE)
        self.assertIn('serviceHost === "::1"', PAGE)
        self.assertIn('property int servicePort: 48768', PAGE)
        self.assertNotIn("/app/share/AppHomeScreen", PAGE)

    def test_unavailable_and_attribution_are_visible(self):
        self.assertIn("LOADING FORECAST", PAGE)
        self.assertIn("STALE / CHECK SOURCE", PAGE)
        self.assertIn("Weather results are unavailable", PAGE)
        self.assertIn("Not live vehicle location", PAGE)
        self.assertIn("By github.com/JaredReabow", PAGE)
        self.assertIn("y: parent.height - 26", PAGE)


if __name__ == "__main__":
    unittest.main()
