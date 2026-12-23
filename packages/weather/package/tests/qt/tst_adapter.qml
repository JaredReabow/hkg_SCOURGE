// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import QtTest 1.0
import "HomeScreen/scourge-packages/weather" as WeatherHome
import "component/scourge-packages/weather" as WeatherComponent

Item {
    id: scene
    width: 1920
    height: 630

    Component { id: pageComponent; WeatherHome.Page {} }
    Component { id: tileComponent; WeatherComponent.Tile {} }

    function findLoader(item) {
        for (var i = 0; i < item.data.length; ++i) {
            var child = item.data[i]
            if (child && child.source !== undefined && child.active !== undefined
                    && child.item !== undefined)
                return child
        }
        return null
    }

    TestCase {
        name: "WeatherAdapterContract"
        when: windowShown

        function test_tile_generation_and_activation() {
            var tile = tileComponent.createObject(scene, {"width": 306, "height": 249})
            verify(tile !== null)
            compare(tile.qmlGeneration, 1)
            var activated = 0
            tile.activated.connect(function() { activated += 1 })
            mouseClick(tile)
            compare(activated, 1)
            tile.destroy()
        }

        function test_page_lifecycle_stale_fallback_and_geometry() {
            var page = pageComponent.createObject(scene, {"width": 1920, "height": 630})
            verify(page !== null)
            compare(page.qmlGeneration, 1)
            compare(page.width, 1920)
            compare(page.height, 630)
            var loader = findLoader(page)
            verify(loader !== null)
            loader.source = Qt.resolvedUrl("WeatherPage.qml")
            var closeRequests = 0
            page.closeRequested.connect(function() { closeRequests += 1 })

            page.open()
            tryVerify(function() { return loader.item !== null && loader.item.hasResponse }, 5000)
            compare(page.opened, true)
            compare(page.visible, true)
            compare(loader.item.visible, true)
            compare(loader.item.requested, true)
            compare(loader.item.days.length, 3)
            compare(loader.item.stale, false)

            loader.item.refresh(true)
            tryVerify(function() {
                return loader.item.stale && loader.item.hasResponse && loader.item.days.length === 3
            }, 5000)
            compare(loader.item.message, "Weather refresh unavailable. Showing expired data.")

            loader.item.close()
            compare(closeRequests, 1)
            compare(page.opened, false)
            compare(page.visible, false)

            page.open()
            tryVerify(function() { return loader.item !== null && loader.item.hasResponse }, 5000)
            compare(loader.item.visible, true)
            compare(loader.item.stale, true)
            page.close()
            compare(page.opened, false)
            compare(page.visible, false)
            compare(closeRequests, 1)
            page.destroy()

            var narrow = pageComponent.createObject(scene, {"width": 1280, "height": 630})
            verify(narrow !== null)
            var narrowLoader = findLoader(narrow)
            verify(narrowLoader !== null)
            narrowLoader.source = Qt.resolvedUrl("WeatherPage.qml")
            narrow.open()
            tryVerify(function() {
                return narrowLoader.item !== null && narrowLoader.item.hasResponse
            }, 5000)
            compare(narrow.width, 1280)
            compare(narrow.height, 630)
            compare(narrowLoader.item.width, 1280)
            compare(narrowLoader.item.height, 630)
            compare(narrowLoader.item.stale, true)
            narrow.close()
            narrow.destroy()
        }
    }
}
