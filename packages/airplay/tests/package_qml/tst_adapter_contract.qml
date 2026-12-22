// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline Qt 6 adapter-host gate for the packaged AirPlay tile/page. It loads
// the platform AdapterTileDelegate/AdapterPageHost contract, checks the
// generation markers and adapter-owned geometry, and exercises the passive
// page lifecycle plus the config-owned status endpoint.
import QtQuick 6.0
import QtTest 1.0
import "stubs"

Item {
    id: testRoot
    width: 1280
    height: 720

    property string configUrl: "@CONFIG_URL@"

    Component { id: pageHostComponent; AdapterPageHost {} }
    Component { id: tileDelegateComponent; AdapterTileDelegate {} }

    TestCase {
        name: "AirPlayAdapterContract"
        when: windowShown

        function test_tile_uses_adapter_geometry_and_generation() {
            var entry = {
                "id": "airplay",
                "tile_id": "airplay",
                "qml_generation": 1,
                "tileUrl": "Tile.qml",
                "title": "AirPlay",
                "subtitle": "Experimental",
                "glyph": "A"
            }
            var delegate = tileDelegateComponent.createObject(testRoot, {
                "entry": entry,
                "cellWidth": 260,
                "cellHeight": 210
            })
            verify(delegate !== null)
            tryCompare(delegate, "generationVerified", true, 3000)
            compare(delegate.tileItem.qmlGeneration, 1)
            compare(delegate.tileItem.width, 260)
            compare(delegate.tileItem.height, 210)
            delegate.destroy()
        }

        function test_page_host_lifecycle_and_config_port() {
            var host = pageHostComponent.createObject(testRoot, {
                "homeModel": AppHomeModel,
                "width": 1280,
                "height": 630
            })
            verify(host !== null)
            host.open({
                "id": "airplay",
                "tile_id": "airplay",
                "qml_generation": 1,
                "page_qml": "Page.qml",
                "pageUrl": "Page.qml"
            })
            tryCompare(host, "generationVerified", true, 5000)
            verify(host.pageItem !== null)
            compare(host.pageItem.qmlGeneration, 1)
            compare(host.pageItem.pageHost, host)
            compare(host.pageItem.focus, false)

            // The page reads http_bind/data_dir from the package config; the
            // QML itself must not embed the status port or data path.
            host.pageItem.configFile = testRoot.configUrl
            host.pageItem.loadConfig()
            tryCompare(host.pageItem, "httpBase",
                       "http://127.0.0.1:8096", 3000)
            compare(host.pageItem.statusFile,
                    "file:///rw_data/airplay/status.json")

            host.pageItem.closeRequested()
            tryCompare(host, "requested", false, 1000)
            host.destroy()
        }
    }
}
