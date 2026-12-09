// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import QtTest 1.0
import "HomeScreen/scourge-packages/battery"
import "component/scourge-packages/battery"

Item {
    id: scene
    width: 1920
    height: 720

    Component { id: pageComponent; Page {} }
    Component { id: tileComponent; Tile {} }

    TestCase {
        name: "BatteryAdapterContract"
        when: windowShown

        function test_page_lifecycle_is_idempotent() {
            var page = pageComponent.createObject(scene, {
                "x": 0, "y": 0, "width": 1920, "height": 630
            })
            verify(page !== null)
            compare(page.requested, false)
            compare(page.visible, false)
            page.open()
            compare(page.requested, true)
            compare(page.visible, true)
            page.open()
            compare(page.requested, true)
            page.close()
            compare(page.requested, false)
            compare(page.visible, false)
            compare(page.detailsOpen, false)
            compare(page.qmlGeneration, 1)
            page.close()
            compare(page.requested, false)
            page.destroy()
        }

        function test_tile_activation_signal() {
            var tile = tileComponent.createObject(scene, {"x": 0, "y": 0})
            verify(tile !== null)
            compare(tile.qmlGeneration, 1)
            var activated = 0
            var clicked = 0
            tile.activated.connect(function() { activated += 1 })
            tile.clicked.connect(function() { clicked += 1 })
            mouseClick(tile)
            wait(50)
            compare(activated, 1)
            compare(clicked, 1)
            tile.destroy()
        }

        function test_page_renders() {
            var page = pageComponent.createObject(scene, {
                "x": 0, "y": 0, "width": 1920, "height": 630
            })
            verify(page !== null)
            page.open()
            wait(120)
            verify(page.visible)
            var done = false
            page.grabToImage(function(result) {
                done = result.saveToFile("/tmp/opencode/battery-adapter-page.png")
            })
            tryVerify(function() { return done }, 3000)
            page.close()
            page.destroy()
        }

        function test_tile_renders() {
            var tile = tileComponent.createObject(scene, {"x": 0, "y": 0})
            verify(tile !== null)
            wait(80)
            var done = false
            tile.grabToImage(function(result) {
                done = result.saveToFile("/tmp/opencode/battery-adapter-tile.png")
            })
            tryVerify(function() { return done }, 3000)
            tile.destroy()
        }
    }
}
