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
        self.assertIn("Vehicle GPS unavailable. Refresh or choose a city.", PAGE)
        self.assertIn("By github.com/JaredReabow", PAGE)
        self.assertIn("y: parent.height - 26", PAGE)

    def test_gps_is_default_and_manual_city_selection_is_saved(self):
        self.assertIn("property bool useGPS: true", PAGE)
        self.assertIn('"/weather?location=gps"', PAGE)
        self.assertIn("savedLocation.useGPS = false", PAGE)
        self.assertIn("savedLocation.useGPS = true", PAGE)
        self.assertIn("import Qt.labs.settings 1.0", PAGE)
        self.assertIn('category: "scourge-weather"', PAGE)
        self.assertIn("savedLocation.cityIndex = index", PAGE)
        self.assertIn("selectedCity", PAGE)
        self.assertIn('"/weather?lat="', PAGE)
        for country in ("AU", "UK", "US", "CA", "DE", "FR"):
            self.assertIn("· " + country + '"', PAGE)

    def test_location_choices_scroll_inside_available_height(self):
        popup = PAGE.split("id: cityPopup", 1)[1].split("id: statusStrip", 1)[0]
        self.assertIn("Math.min(locationRows.height + 8, parent.height - y - 8)", popup)
        self.assertIn("Flickable {", popup)
        self.assertIn("clip: true", popup)
        self.assertIn("contentHeight: locationRows.height", popup)
        self.assertIn("flickableDirection: Flickable.VerticalFlick", popup)
        self.assertIn("readonly property int rowHeight: 52", popup)
        self.assertEqual(popup.count("height: cityPopup.rowHeight"), 2)


if __name__ == "__main__":
    unittest.main()
