// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline Qt 6 layout smoke for the packaged AirPlay page. This proves the
// page instantiates and renders at 1280 and 1920 widths; it is not vendor Qt 5
// and it is not a car claim.
import QtQuick 6.0
import QtTest 1.0
import "."

Item {
    id: testRoot
    width: 1920
    height: 720

    property string outDir: "@OUT_DIR@"

    Component { id: pageComponent; Page {} }

    TestCase {
        name: "AirPlayPackagePage"
        when: windowShown

        function capture(width) {
            var page = pageComponent.createObject(testRoot, {
                "width": width, "height": 630
            })
            verify(page !== null)
            page.width = width
            page.height = 630
            compare(page.width, width)
            var done = false
            page.grabToImage(function(result) {
                done = result.saveToFile(outDir + "/airplay-page-" + width + ".png")
            })
            tryVerify(function() { return done }, 3000)
            page.destroy()
        }

        function test_1280_layout() { capture(1280) }
        function test_1920_layout() { capture(1920) }
    }
}
