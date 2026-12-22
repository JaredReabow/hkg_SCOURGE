# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Source-contract checks for the standalone first-party Traffic page.

These assertions guard key QML source strings only; they do not compile or
render the page. Head-unit/vendor-Qt validation remains pending.
"""

from pathlib import Path
import unittest


PAGE = Path(__file__).with_name("TrafficPage.qml").read_text()


class TrafficPageTest(unittest.TestCase):
    def test_embedded_page_and_local_service_contract(self):
        self.assertIn("import QtQuick 2.0", PAGE)
        self.assertIn("function open()", PAGE)
        self.assertIn("function close()", PAGE)
        self.assertIn("signal closed()", PAGE)
        self.assertIn('property string serviceHost: "127.0.0.1"', PAGE)
        self.assertIn('serviceHost === "127.0.0.1"', PAGE)
        self.assertNotIn('serviceHost === "localhost"', PAGE)
        self.assertNotIn('serviceHost === "::1"', PAGE)
        self.assertIn('property int servicePort: 48767', PAGE)
        self.assertNotIn("/app/share/AppHomeScreen", PAGE)
        self.assertIn("height: 630", PAGE)
        self.assertIn("width: parent ? parent.width : 1920", PAGE)

    def test_unavailable_and_attribution_are_visible(self):
        self.assertIn("Traffic results are unavailable", PAGE)
        self.assertIn("root.stale", PAGE)
        self.assertIn("By github.com/JaredReabow", PAGE)
        self.assertIn("y: parent.height - 48", PAGE)
        self.assertIn("onWheel: wheel.accepted = true", PAGE)
        self.assertIn("Accessible.Button", PAGE)
        self.assertIn("textFormat: Text.PlainText", PAGE)

    def test_location_selector_clears_previous_results_and_uses_local_route(self):
        self.assertIn('model: ["nsw", "london"]', PAGE)
        self.assertIn("onClicked: root.setManualRegion(modelData)", PAGE)
        self.assertIn('"/incidents?location=" + encodeURIComponent(location)', PAGE)
        switch = PAGE.split("onLocationChanged: {", 1)[1].split("}", 1)[0]
        self.assertLess(switch.index("requestSerial++"), switch.index("cancelRequest()"))
        self.assertIn("incidents = []", switch)
        self.assertIn('location === "london" ? "Transport for London"', PAGE)

    def test_auto_gps_waits_for_supported_region_and_ignores_cancelled_reply(self):
        self.assertIn('property string location: ""', PAGE)
        self.assertIn("property bool autoLocation: true", PAGE)
        self.assertIn('xhr.open("GET", serviceBase + "/location")', PAGE)
        self.assertIn("gpsRequest !== xhr", PAGE)
        self.assertIn("result.available === true && result.supported === true", PAGE)
        self.assertIn("if (region) refresh(force)", PAGE)
        self.assertIn("if (loading || !location) return", PAGE)
        self.assertIn("safeText(failure.error, unavailable, 160)", PAGE)
        manual = PAGE.split("function setManualRegion(region)", 1)[1].split("}", 1)[0]
        self.assertLess(manual.index("cancelGPSRequest()"), manual.index("location = region"))


if __name__ == "__main__":
    unittest.main()
