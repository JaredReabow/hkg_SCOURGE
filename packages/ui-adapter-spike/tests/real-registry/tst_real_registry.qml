// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Real-registry gate for the platform-owned HomeScreen adapter.
// test_adapter.sh (SCOURGE_ADAPTER_REGISTRY) stages the registry.json the
// manager published and the AppHomeScreen/qml_eco3.0 tree it points at, so this
// test drives the adapter with the bytes an install actually leaves on the
// unit. The stock component face (QText, Q_ThemeImage, QPopupAnimationItem,
// QVerticalButton, QHMI_ToggleButton) is a first-party test stub. No OEM QML
// is read or shipped: tools/vm/tests/test_adapter_real_registry.py copies the
// installed tree into a throwaway root and stubs the stock imports.
import QtQuick 6.0
import QtTest 1.0
import "stubs"

Item {
    id: testRoot
    width: 1920
    height: 720

    TestEnv { id: env }

    AdapterHome {
        id: home
        width: testRoot.width
        height: testRoot.height
        homeModel: AppHomeModel
        registrySource: env.registryUrl
        qmlRoot: env.qmlRoot
    }

    TestCase {
        name: "AdapterRealRegistry"
        when: windowShown

        function init() {
            testRoot.width = 1920
            testRoot.height = 720
            home.width = testRoot.width
            home.height = testRoot.height
            home.visible = true
            home.surface = "advanced"
            home.allMenusHostAvailable = false
            home.pageHost.close()
            home.pageHost.homeSeq = 0
            home.pageHost.starSeq = 0
            home.pageHost.drivingRestricted = false
            AppHomeModel.isAtOtherApp = false
            AppHomeModel.currentScreen = 0
            AppHomeModel.currentHomeAdvancedPageIdx = 0
            AppHomeModel.requestHomeByPP = false
            AppHomeModel.sysPopupShowing = false
            wait(60)
        }

        function manifestIndex(id) {
            var entries = home.content.registry.manifests
            for (var i = 0; i < entries.length; i++) {
                if (entries[i].id === id)
                    return i
            }
            return -1
        }

        function waitForRegistry() {
            tryVerify(function() {
                return home.content.registry.revision > 0
                       && home.content.registry.manifests.length > 0
            }, 20000)
            verify(home.content.registry.error === "",
                   "registry error: " + home.content.registry.error)
            return home.content.registry
        }

        function waitForTile(index) {
            tryVerify(function() { return home.content.tileAt(index) !== null }, 10000)
            return home.content.tileAt(index)
        }

        function waitForPage() {
            tryVerify(function() { return !!home.pageHost.pageItem }, 10000)
            return home.pageHost.pageItem
        }

        function captureItem(item, path) {
            var done = false
            var saved = false
            item.grabToImage(function(result) {
                saved = result.saveToFile(path)
                done = true
            })
            tryVerify(function() { return done }, 10000)
            verify(saved, "screenshot was not saved: " + path)
        }

        function openTile(index) {
            var tile = waitForTile(index)
            compare(tile.visible, true)
            mouseClick(tile, 40, 40)
            tryCompare(home.pageHost, "requested", true, 10000)
            tryCompare(home.pageHost, "generationVerified", true, 10000)
            compare(home.pageHost.activationPending, false)
            compare(home.pageHost.loadError, "")
            return waitForPage()
        }

        function test_00_manager_registry_loads() {
            var registry = waitForRegistry()
            verify(registry.revision >= 1, "revision: " + registry.revision)
            verify(registry.error.indexOf("non-conforming") < 0,
                   "adapter rejected a manager path: " + registry.error)
            // The gate installs the Tweaks host, Reboot and Battery; each
            // publishes exactly one tile, so a different count means the
            // registry or the receipts changed shape.
            compare(registry.manifests.length, 3)

            var root = "/app/share/AppHomeScreen/qml_eco3.0/"
            var seen = {}
            for (var i = 0; i < registry.manifests.length; i++) {
                var entry = registry.manifests[i]
                seen[entry.id] = true
                verify(entry.tile_qml.indexOf(root + "component/scourge-packages/") === 0,
                       entry.id + " tile_qml: " + entry.tile_qml)
                verify(entry.page_qml.indexOf(root + "HomeScreen/scourge-packages/") === 0,
                       entry.id + " page_qml: " + entry.page_qml)
                verify(entry.tile_qml.slice(-9) === "/Tile.qml", entry.tile_qml)
                verify(entry.page_qml.slice(-9) === "/Page.qml", entry.page_qml)
                verify(entry.qml_generation >= 1,
                       entry.id + " qml_generation: " + entry.qml_generation)
                // A published entry the adapter cannot activate is the silent
                // failure this gate exists to catch.
                compare(entry.activationPending, false)
            }
            verify(seen["tweaks"], "registry has no tweaks tile")
            verify(seen["battery"], "registry has no battery tile")
            verify(seen["reboot"], "registry has no reboot tile")
        }

        function test_01_real_tiles_verify_generation() {
            waitForRegistry()
            var ids = ["tweaks", "battery", "reboot"]
            for (var i = 0; i < ids.length; i++) {
                var index = manifestIndex(ids[i])
                verify(index >= 0, "no manifest for " + ids[i])
                var entry = home.content.registry.manifests[index]
                var tile = waitForTile(index)
                // The delegate compares the manifest generation with the
                // property the installed QML declares; both must be the same
                // number, not merely present.
                compare(tile.qmlGeneration, entry.qml_generation)
                compare(home.content.generationVerifiedAt(index), true)
                compare(home.content.activationPendingAt(index), false)
                compare(tile.enabled, true)
                verify(tile.width > 0 && tile.height > 0)
                captureItem(tile, env.outDir + "/tile-" + ids[i] + ".png")
            }
            captureItem(home, env.outDir + "/home-real-registry.png")
        }

        function test_02_real_pages_open_and_allow_driving() {
            waitForRegistry()
            var ids = ["tweaks", "battery", "reboot"]
            for (var i = 0; i < ids.length; i++) {
                var index = manifestIndex(ids[i])
                var entry = home.content.registry.manifests[index]

                var page = openTile(index)
                compare(home.pageHost.visible, true)
                compare(home.pageHost.requested, true)
                compare(home.pageHost.activationPending, false)
                compare(home.pageHost.allowDriving, entry.allow_driving)
                compare(page.qmlGeneration, entry.qml_generation)
                // Battery's page carries no adapter-private entry; the
                // production host gate covers its docs/25 open()/close().
                if (entry.id !== "battery")
                    compare(page.entry.id, ids[i])
                captureItem(home, env.outDir + "/page-" + ids[i] + ".png")

                // Tweaks and Reboot stay usable while moving; Battery is not
                // driving-allowed and must close.
                home.pageHost.drivingRestricted = true
                wait(50)
                if (entry.allow_driving) {
                    compare(home.pageHost.requested, true)
                } else {
                    tryCompare(home.pageHost, "requested", false, 5000)
                }
                home.pageHost.drivingRestricted = false

                home.pageHost.close()
                tryCompare(home.pageHost, "requested", false, 5000)
                compare(home.pageHost.visible, false)
            }
        }
    }
}
