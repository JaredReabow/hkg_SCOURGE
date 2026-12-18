// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline Qt 6 test for the curated Networking tab host. It proves the
// allowlist, installed-package filtering, Loader lifetime and empty/error
// states. It does not prove vendor-Qt fidelity or a car install.
import QtQuick 6.0
import QtTest 1.0
import "HomeScreen/scourge-packages/networking"
import "component/scourge-packages/networking"

Item {
    id: testRoot
    width: 1280
    height: 720

    // Replaced by test_networking_qml.sh before the test runs.
    property string baseUrl: "@PACKAGES_BASE@"
    property string outDir: "@OUT_DIR@"

    Component { id: pageComponent; NetworkingPage {} }
    Component { id: tileComponent; NetworkingTile {} }

    TestCase {
        name: "NetworkingTabHost"
        when: windowShown

        function makePage() {
            var page = pageComponent.createObject(testRoot, {
                "x": 0, "y": 0, "width": 1280, "height": 630
            })
            verify(page !== null)
            return page
        }

        function capture(item, path) {
            var done = false
            item.grabToImage(function(result) {
                done = result.saveToFile(path)
            })
            tryVerify(function() { return done }, 3000)
        }

        function test_two_installed_tabs_and_loader() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=two"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            compare(page.visibleTabs.length, 5)
            compare(page.visibleTabs[0].id, "wifi-status")
            compare(page.visibleTabs[1].id, "wifi-client")
            compare(page.visibleTabs[2].id, "wifi-carplay")
            compare(page.visibleTabs[3].id, "wifi-ssh")
            compare(page.visibleTabs[4].id, "airplay")
            compare(page.currentTabId, "wifi-status")
            // Installed but uncurated packages must not create tab buttons.
            verify(findChild(page, "networkingTab-battery") === null)

            var loader = findChild(page, "networkingPageLoader")
            verify(loader !== null)
            tryVerify(function() { return loader.item !== null }, 3000)
            compare(loader.item.label, "wifi")
            verify(loader.item.opened)
            verify(loader.item.embedded)
            compare(loader.item.currentTab, 0)
            capture(page, outDir + "/networking-tabs.png")

            page.selectTab("wifi-client")
            tryVerify(function() {
                return loader.item !== null && loader.item.label === "wifi"
            }, 3000)
            verify(loader.item.opened)
            verify(loader.item.embedded)
            compare(loader.item.currentTab, 1)
            compare(page.currentTabId, "wifi-client")

            // Sections of the same provider reuse one loaded page and just
            // switch the catalogued section value.
            var wifiItem = loader.item
            page.selectTab("wifi-carplay")
            verify(loader.item === wifiItem)
            verify(loader.item.embedded)
            compare(loader.item.currentTab, 2)
            compare(page.currentTabId, "wifi-carplay")

            // AirPlay is the rightmost tab, after SSH.
            page.selectTab("airplay")
            tryVerify(function() {
                return loader.item !== null && loader.item.label === "airplay"
            }, 3000)
            verify(loader.item.opened)
            compare(page.currentTabId, "airplay")
            compare(String(loader.source), "../airplay/Page.qml")

            page.close()
            verify(!loader.item.opened)
            page.destroy()
        }

        function test_all_known_tabs_are_exposed() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=all"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            compare(page.visibleTabs.length, 5)
            compare(page.visibleTabs[0].title, "Status")
            compare(page.visibleTabs[1].title, "Client")
            compare(page.visibleTabs[2].title, "CarPlay AP")
            compare(page.visibleTabs[3].title, "SSH")
            compare(page.visibleTabs[4].title, "AirPlay")
            var carplayTab = findChild(page, "networkingTab-wifi-carplay")
            var sshTab = findChild(page, "networkingTab-wifi-ssh")
            var airplayTab = findChild(page, "networkingTab-airplay")
            verify(carplayTab !== null)
            verify(sshTab !== null)
            verify(airplayTab !== null)
            verify(airplayTab.x > sshTab.x)
            verify(findChild(page, "networkingTab-carplay") === null)
            verify(findChild(page, "networkingTab-ssh") === null)
            capture(page, outDir + "/networking-all-tabs.png")
            page.destroy()
        }

        function test_wifi_package_exposes_top_level_sections() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=wifi-only"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            compare(page.visibleTabs.length, 4)
            compare(page.visibleTabs[0].title, "Status")
            compare(page.visibleTabs[1].title, "Client")
            compare(page.visibleTabs[2].title, "CarPlay AP")
            compare(page.visibleTabs[3].title, "SSH")
            compare(page.currentTabId, "wifi-status")
            var loader = findChild(page, "networkingPageLoader")
            tryVerify(function() { return loader.item !== null }, 3000)
            verify(loader.item.embedded)
            compare(loader.item.currentTab, 0)
            capture(page, outDir + "/networking-wifi-sections.png")
            page.destroy()
        }

        function test_wifi_sections_switch_reopen_and_stale_source() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=wifi-only"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            var loader = findChild(page, "networkingPageLoader")
            tryVerify(function() {
                return loader.item !== null && loader.item.label === "wifi"
                    && loader.item.opened
            }, 3000)
            compare(loader.item.currentTab, 0)

            // Same provider: reuse the page but re-open it for the new tab.
            var wifiItem = loader.item
            page.selectTab("wifi-client")
            tryVerify(function() {
                return loader.item === wifiItem && loader.item.currentTab === 1
                    && loader.item.embedded && loader.item.opened
            }, 3000)
            page.selectTab("wifi-carplay")
            verify(loader.item === wifiItem)
            verify(loader.item.opened)
            compare(loader.item.currentTab, 2)

            // Reopening the host must reopen the still-loaded section.
            page.close()
            verify(!loader.item.opened)
            page.open()
            tryVerify(function() {
                return loader.item === wifiItem && loader.item.opened
                    && loader.item.currentTab === 2
            }, 3000)

            // Simulate a Qt version where the Loader source stringification
            // (resolved file URL) no longer matches the relative catalog
            // path. The host must reload and open a fresh item, not leave a
            // closed/blank page behind.
            page.currentSource = "file:///stale/wifi/Page.qml"
            page.selectTab("wifi-status")
            tryVerify(function() {
                return loader.item !== null && loader.item !== wifiItem
                    && loader.item.opened && loader.item.embedded
                    && loader.item.currentTab === 0
            }, 3000)
            page.destroy()
        }

        function test_no_networking_packages() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=empty"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            compare(page.visibleTabs.length, 0)
            var card = findChild(page, "noPackagesCard")
            verify(card !== null)
            verify(card.visible)
            var loader = findChild(page, "networkingPageLoader")
            verify(String(loader.source) === "")
            capture(page, outDir + "/networking-empty.png")
            page.destroy()
        }

        function test_manager_unavailable() {
            var page = makePage()
            // Port 1 is closed on the test host; the request must fail closed.
            page.packagesUrl = "http://127.0.0.1:1/packages"
            page.open()
            tryVerify(function() {
                return page.managerState === "unavailable"
            }, 8000)
            compare(page.visibleTabs.length, 0)
            var card = findChild(page, "managerUnavailableCard")
            verify(card !== null)
            verify(card.visible)
            verify(page.managerError.length > 0)
            capture(page, outDir + "/networking-unavailable.png")
            page.destroy()
        }

        function test_malformed_manager_reply_fails_closed() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=invalid"
            page.open()
            tryVerify(function() {
                return page.managerState === "unavailable"
            }, 5000)
            compare(page.visibleTabs.length, 0)
            verify(findChild(page, "managerUnavailableCard").visible)
            page.destroy()
        }

        function test_hostile_ids_cannot_escape_allowlist() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=hostile"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            compare(page.visibleTabs.length, 1)
            compare(page.visibleTabs[0].id, "airplay")
            var loader = findChild(page, "networkingPageLoader")
            var source = String(loader.source)
            compare(source, "../airplay/Page.qml")
            verify(source.indexOf("evil") < 0)
            page.destroy()
        }

        function test_removing_selected_tab_reconciles() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=two"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            compare(page.currentTabId, "wifi-status")
            page.selectTab("airplay")
            compare(page.currentTabId, "airplay")
            page.applyPackagesResponse('[{"id":"wifi"}]')
            compare(page.visibleTabs.length, 4)
            compare(page.currentTabId, "wifi-status")
            var loader = findChild(page, "networkingPageLoader")
            tryVerify(function() {
                return loader.item !== null && loader.item.label === "wifi"
            }, 3000)
            verify(loader.item.embedded)
            compare(loader.item.currentTab, 0)
            page.destroy()
        }

        function test_component_package_overrides_wifi_fallback() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=modular"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            compare(page.visibleTabs.length, 5)
            compare(page.visibleTabs[3].id, "wifi-ssh")
            compare(page.visibleTabs[3].page, "networking-ssh")
            compare(page.visibleTabs[4].id, "airplay")
            page.selectTab("wifi-ssh")
            var loader = findChild(page, "networkingPageLoader")
            tryVerify(function() {
                return loader.item !== null && loader.item.label === "networking-ssh"
            }, 3000)
            verify(loader.item.embedded)
            verify(loader.item.opened)
            compare(String(loader.source), "../networking-ssh/Page.qml")
            // Removing the component package falls back to the monolithic
            // wifi section without removing or restarting wifi.
            page.applyPackagesResponse('[{"id":"airplay"},{"id":"wifi"}]')
            tryVerify(function() {
                return loader.item !== null && loader.item.label === "wifi"
            }, 3000)
            compare(page.visibleTabs[3].page, "wifi")
            compare(page.currentTabId, "wifi-ssh")
            verify(loader.item.embedded)
            compare(loader.item.currentTab, 3)
            compare(String(loader.source), "../wifi/Page.qml")
            page.destroy()
        }

        function test_component_removal_reopens_to_wifi_fallback() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=drop-component"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            compare(page.visibleTabs.length, 5)
            compare(page.visibleTabs[3].page, "networking-ssh")
            compare(page.visibleTabs[4].id, "airplay")
            page.selectTab("wifi-ssh")
            var loader = findChild(page, "networkingPageLoader")
            tryVerify(function() {
                return loader.item !== null && loader.item.label === "networking-ssh"
            }, 3000)
            page.close()
            page.open()
            tryVerify(function() {
                return page.managerState === "ok"
                    && page.visibleTabs.length === 5
                    && page.visibleTabs[3].page === "wifi"
                    && page.visibleTabs[4].id === "airplay"
            }, 5000)
            tryVerify(function() {
                return loader.item !== null && loader.item.label === "wifi"
            }, 3000)
            verify(loader.item.embedded)
            compare(loader.item.currentTab, 3)
            compare(String(loader.source), "../wifi/Page.qml")
            page.destroy()
        }

        function test_netbridge_plugin_adds_tab() {
            var page = makePage()
            page.packagesUrl = baseUrl + "?case=netbridge"
            page.open()
            tryVerify(function() { return page.managerState === "ok" }, 5000)
            compare(page.visibleTabs.length, 6)
            compare(page.visibleTabs[5].id, "netbridge")
            compare(page.visibleTabs[5].title, "Pi Netbridge")
            compare(page.visibleTabs[5].page, "netbridge")
            page.selectTab("netbridge")
            var loader = findChild(page, "networkingPageLoader")
            tryVerify(function() {
                return loader.item !== null && loader.item.label === "netbridge"
            }, 3000)
            verify(loader.item.embedded)
            verify(loader.item.opened)
            compare(String(loader.source), "../netbridge/Page.qml")
            wait(50)
            capture(page, outDir + "/networking-netbridge.png")
            // Removing the plugin removes only its tab and falls back cleanly.
            page.applyPackagesResponse('[{"id":"airplay"},{"id":"wifi"}]')
            tryVerify(function() {
                return page.visibleTabs.length === 5
                    && page.currentTabId === "wifi-status"
            }, 3000)
            page.destroy()
        }

        function test_tile_renders() {
            var tile = tileComponent.createObject(testRoot, {"x": 0, "y": 0})
            verify(tile !== null)
            compare(tile.width, 306)
            compare(tile.height, 249)
            compare(tile.qmlGeneration, 1)
            var icon = findChild(tile, "networkingTileIcon")
            verify(icon !== null)
            compare(icon.width, 99)
            compare(icon.height, 99)
            compare(icon.anchors.topMargin, 51)
            compare(String(icon.source).indexOf("networking_icon_n.png") >= 0, true)
            var label = findChild(tile, "networkingTileLabel")
            verify(label !== null)
            compare(label.text, "Networking")
            compare(label.width, tile.width - 24)
            compare(label.anchors.verticalCenterOffset, 38)
            wait(50)
            capture(tile, outDir + "/networking-tile.png")
            tile.destroy()
        }
    }
}
