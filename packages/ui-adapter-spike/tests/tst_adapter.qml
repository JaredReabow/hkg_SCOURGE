// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE offline gate: manifest tile/page contracts at 1920x720 and 1280x720,
// Advanced and All Apps, with generation reload verification.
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

    Item {
        id: allAppsRoot
        width: testRoot.width
        height: 720
        z: 100
        visible: false

        Rectangle {
            width: parent.width
            height: 90
            color: "#10262e"
            z: 500
        }

        AdapterAllMenus {
            id: allMenus
            y: 90
            width: parent.width
            height: 630
            entries: home.content.overflowEntries
            onTileActivated: function(entry) { allAppsPageHost.open(entry) }
        }

        AdapterPageHost {
            id: allAppsPageHost
            x: 0
            homeModel: AppHomeModel
        }
    }

    TestCase {
        name: "AdapterSpike"
        when: windowShown

        function init() {
            testRoot.width = 1920
            testRoot.height = 720
            home.width = testRoot.width
            home.height = testRoot.height
            home.visible = true
            home.surface = "advanced"
            home.allMenusHostAvailable = false
            allAppsRoot.visible = false
            home.pageHost.close()
            allAppsPageHost.close()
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

        function waitForRegistry(expectedRevision, expectedCount) {
            tryCompare(home.content.registry, "revision", expectedRevision, 15000)
            verify(home.content.registry.error === "",
                   "registry error: " + home.content.registry.error)
            tryVerify(function() {
                return home.content.registry.manifests.length === expectedCount
            }, 5000)
        }

        function waitForTile(index) {
            tryVerify(function() { return home.content.tileAt(index) !== null }, 5000)
            return home.content.tileAt(index)
        }

        function waitForAllMenusTile(index) {
            tryVerify(function() { return allMenus.tileAt(index) !== null }, 5000)
            return allMenus.tileAt(index)
        }

        function waitForPage(host) {
            tryVerify(function() {
                return !!host.pageItem && !!host.pageItem.entry
            }, 5000)
            return host.pageItem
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

        function openAdvanced(index) {
            var tile = waitForTile(index)
            mouseClick(tile, 40, 40)
            tryCompare(home.pageHost, "requested", true, 5000)
            tryCompare(home.pageHost, "generationVerified", true, 5000)
            return waitForPage(home.pageHost)
        }

        function bumpRegistry(revision, manifests, generation, rewrite) {
            var done = false
            var xhr = new XMLHttpRequest()
            xhr.onreadystatechange = function() {
                if (xhr.readyState === XMLHttpRequest.DONE)
                    done = true
            }
            xhr.open("GET", env.bumpUrl + "?revision=" + revision
                     + "&manifests=" + manifests
                     + "&generation=" + generation
                     + "&rewrite=" + rewrite)
            xhr.send()
            tryVerify(function() { return done }, 5000)
            compare(xhr.status, 200)
        }

        function test_00_manifest_paths_reject_encoded_traversal() {
            waitForRegistry(1, 2)
            var registry = home.content.registry
            var root = "/app/share/AppHomeScreen/qml_eco3.0/"
            verify(registry.safeManifestPath(
                       root + "component/scourge-packages/demo/Tile.qml", "tile"))
            verify(registry.safeManifestPath(
                       root + "HomeScreen/scourge-packages/demo/Page.qml", "page"))
            verify(registry.resolvedUnderQmlRoot(
                       root + "component/scourge-packages/demo/Tile.qml"))
            var bad = [
                root + "component/scourge-packages/demo/%2e%2e/%2e%2e/secret/Tile.qml",
                root + "component/scourge-packages/demo/%2f/secret/Tile.qml",
                root + "component/scourge-packages/demo/%5c/secret/Tile.qml",
                root + "component/scourge-packages/demo/%2e%2e/%2e%2e/outside/Tile.qml",
                root + "component/scourge-packages/demo/Tile.qml?x=1",
                root + "component/scourge-packages/demo/Tile.qml#frag"
            ]
            for (var i = 0; i < bad.length; i++)
                verify(!registry.safeManifestPath(bad[i], "tile"),
                       "encoded/query path accepted: " + bad[i])

            // A malformed registry must be rejected before any delegate or
            // Loader is instantiated. Keep the previous good snapshot.
            var before = registry.manifests.length
            var badDoc = {
                schema: 1,
                revision: 99,
                manifests: [{
                    id: "escape",
                    display_name: "Escape",
                    tile_qml: bad[0],
                    page_qml: root + "HomeScreen/scourge-packages/escape/Page.qml",
                    qml_generation: 1
                }]
            }
            verify(!registry.applyText(JSON.stringify(badDoc)))
            verify(registry.error.indexOf("non-conforming") >= 0)
            // This is a synthetic rejection test; clear the parse error so the
            // unchanged good snapshot remains usable for later cases.
            registry.error = ""
            compare(registry.revision, 1)
            compare(registry.manifests.length, before)
            waitForTile(0)
            compare(home.content.delegateAt(0).entry.id, "adapter-demo")
        }

        function test_01_wide_advanced_contract_and_click() {
            waitForRegistry(1, 2)
            compare(home.content.width, 1920)
            compare(home.content.y, 90)
            compare(home.content.height, 630)
            compare(home.content.columns, 6)
            compare(home.content.capacity, 12)
            compare(home.content.overflowCount, 0)
            compare(home.content.blocked, false)
            compare(home.content.softWarning, true)
            compare(home.pageHost.y, 90)
            compare(home.pageHost.height, 630)
            compare(home.pageHost.width, 1920)
            verify(home.pageHost.z > home.content.z)

            var tile = waitForTile(0)
            compare(tile.width, 306)
            compare(tile.height, 249)
            compare(tile.visible, true)
            compare(tile.title, "Adapter Demo")
            compare(tile.subtitle, "Single-tile manifest")
            compare(tile.qmlGeneration, 1)
            compare(tile.qmlBuild, "v1")
            compare(home.content.generationVerifiedAt(0), true)

            var multi = waitForTile(1)
            compare(multi.title, "Multi Clock")
            compare(multi.subtitle, "Multi-tile manifest")

            var slot0 = findChild(home.content, "adapterSlot0")
            var slot1 = findChild(home.content, "adapterSlot1")
            verify(slot0 !== null && slot1 !== null)
            compare(slot0.x, 12)
            compare(slot0.y, 0)
            compare(slot1.x, 330)
            compare(slot1.y, 0)
            compare(home.content.y + slot0.y, 90)
            compare(home.content.y + home.content.slotY(6), 351)

            wait(120)
            captureItem(tile, env.outDir + "/tile.png")
            captureItem(home, env.outDir + "/home-wide.png")

            var page = openAdvanced(0)
            compare(home.pageHost.visible, true)
            compare(home.pageHost.focus, true)
            compare(home.pageHost.generationVerified, true)
            compare(home.pageHost.activationPending, false)
            compare(page.entry.id, "adapter-demo")
            compare(page.qmlGeneration, 1)
            compare(page.qmlBuild, "v1")
            wait(120)
            captureItem(home, env.outDir + "/page-wide-v1.png")
            home.pageHost.close()

            // open()/close() are idempotent for the same entry.
            var entry = home.content.registry.manifests[0]
            var opens = home.pageHost.openTransitions
            var closes = home.pageHost.closeTransitions
            home.pageHost.open(entry)
            home.pageHost.open(entry)
            compare(home.pageHost.openTransitions, opens + 1)
            home.pageHost.close()
            home.pageHost.close()
            compare(home.pageHost.closeTransitions, closes + 1)
            wait(120)
        }

        function test_02b_allow_driving_entry() {
            waitForRegistry(1, 2)
            compare(home.content.registry.manifests[1].allow_driving, true)
            openAdvanced(1)
            compare(home.pageHost.allowDriving, true)
            home.pageHost.drivingRestricted = true
            compare(home.pageHost.requested, true)
            home.pageHost.drivingRestricted = false
            home.pageHost.allowDriving = false
            home.pageHost.close()
        }

        function test_02_close_hooks_and_late_load() {
            waitForRegistry(1, 2)

            openAdvanced(0)
            AppHomeModel.sysPopupShowing = true
            tryCompare(home.pageHost, "requested", false, 5000)
            compare(home.pageHost.visible, false)
            AppHomeModel.sysPopupShowing = false

            openAdvanced(0)
            AppHomeModel.isAtOtherApp = true
            tryCompare(home.pageHost, "requested", false, 5000)
            compare(home.pageHost.visible, false)
            AppHomeModel.isAtOtherApp = false

            openAdvanced(0)
            home.pageHost.drivingRestricted = true
            tryCompare(home.pageHost, "requested", false, 5000)
            home.pageHost.drivingRestricted = false

            openAdvanced(0)
            AppHomeModel.raiseBack()
            tryCompare(home.pageHost, "requested", false, 5000)

            openAdvanced(0)
            AppHomeModel.currentScreen = 11
            tryCompare(home.pageHost, "requested", false, 5000)

            openAdvanced(0)
            AppHomeModel.currentHomeAdvancedPageIdx = 1
            tryCompare(home.pageHost, "requested", false, 5000)

            openAdvanced(0)
            AppHomeModel.requestHomeByPP = true
            tryCompare(home.pageHost, "requested", false, 5000)
            AppHomeModel.requestHomeByPP = false

            openAdvanced(0)
            home.pageHost.homeSeq = 1
            tryCompare(home.pageHost, "requested", false, 5000)
            home.pageHost.homeSeq = 0

            openAdvanced(0)
            home.pageHost.starSeq = 1
            tryCompare(home.pageHost, "requested", false, 5000)
            home.pageHost.starSeq = 0

            var page = openAdvanced(0)
            var closeButton = findChild(page, "pageClose")
            verify(closeButton !== null)
            mouseClick(closeButton, closeButton.width / 2, closeButton.height / 2)
            tryCompare(home.pageHost, "requested", false, 5000)

            // Late load: open a not-yet-loaded page and close before onLoaded.
            // The host must not turn requested back on when the loader finishes.
            var multi = home.content.registry.manifests[1]
            home.pageHost.open(multi)
            home.pageHost.close()
            wait(400)
            compare(home.pageHost.requested, false)
            compare(home.pageHost.visible, false)
            compare(home.pageHost.pendingOpen, false)
        }

        function test_03_narrow_advanced_contract() {
            testRoot.width = 1280
            home.width = testRoot.width
            wait(100)
            waitForRegistry(1, 2)
            compare(home.content.width, 1280)
            compare(home.content.y, 90)
            compare(home.content.height, 630)
            compare(home.content.columns, 4)
            compare(home.content.capacity, 8)
            compare(home.content.overflowCount, 0)
            compare(home.content.softWarning, true)

            var tile = waitForTile(0)
            compare(tile.width, 306)
            compare(tile.height, 249)
            var slot0 = findChild(home.content, "adapterSlot0")
            verify(slot0 !== null)
            compare(slot0.x, 10)
            compare(slot0.y, 0)
            compare(home.content.slotX(1), 328)
            compare(home.content.slotX(3), 964)
            compare(home.content.y + home.content.slotY(4), 351)

            wait(120)
            captureItem(home, env.outDir + "/home-narrow.png")

            var page = openAdvanced(0)
            compare(home.pageHost.y, 90)
            compare(home.pageHost.height, 630)
            compare(home.pageHost.width, 1280)
            compare(page.qmlBuild, "v1")
            wait(100)
            captureItem(home, env.outDir + "/page-narrow-v1.png")
            home.pageHost.close()
        }

        function test_04_generation_reload_and_overflow_block() {
            testRoot.width = 1280
            home.width = testRoot.width
            wait(100)
            waitForRegistry(1, 2)

            bumpRegistry(2, 13, 2, 1)
            waitForRegistry(2, 13)
            wait(200)

            var tile = waitForTile(0)
            compare(tile.qmlGeneration, 2)
            compare(tile.qmlBuild, "v2")
            compare(home.content.generationVerifiedAt(0), true)

            compare(home.content.columns, 4)
            compare(home.content.capacity, 8)
            compare(home.content.usedSlots, 8)
            compare(home.content.overflowCount, 5)
            compare(home.content.blocked, true)
            compare(home.content.softWarning, false)
            captureItem(home, env.outDir + "/blocked-narrow.png")

            home.allMenusHostAvailable = true
            wait(80)
            compare(home.content.blocked, false)
            compare(home.content.overflowEntries.length, 5)
            captureItem(home, env.outDir + "/routed-narrow.png")

            testRoot.width = 1920
            home.width = testRoot.width
            home.allMenusHostAvailable = false
            wait(120)
            compare(home.content.capacity, 12)
            compare(home.content.overflowCount, 1)
            compare(home.content.blocked, true)
            captureItem(home, env.outDir + "/blocked-wide.png")

            home.allMenusHostAvailable = true
            wait(80)
            compare(home.content.blocked, false)

            var page = openAdvanced(0)
            compare(page.qmlGeneration, 2)
            compare(page.qmlBuild, "v2")
            compare(home.pageHost.generationVerified, true)
            wait(100)
            captureItem(home, env.outDir + "/page-wide-v2.png")
            home.pageHost.close()
        }

        function test_05_all_apps_surfaces() {
            waitForRegistry(2, 13)
            home.allMenusHostAvailable = true
            testRoot.width = 1280
            home.width = testRoot.width
            wait(120)
            allAppsRoot.visible = true
            home.visible = false
            wait(150)
            compare(allMenus.width, 1280)
            compare(allMenus.columns, 4)
            compare(allMenus.capacity, 8)
            compare(allMenus.entries.length, 5)
            compare(allMenus.blocked, false)
            var allTile = waitForAllMenusTile(0)
            compare(allTile.qmlGeneration, 2)
            compare(allTile.qmlBuild, "v2")
            captureItem(allAppsRoot, env.outDir + "/allapps-narrow.png")

            mouseClick(allTile, 40, 40)
            tryCompare(allAppsPageHost, "requested", true, 5000)
            tryCompare(allAppsPageHost, "generationVerified", true, 5000)
            var allPage = waitForPage(allAppsPageHost)
            compare(allPage.qmlBuild, "v2")
            compare(allAppsPageHost.y, 90)
            compare(allAppsPageHost.height, 630)
            wait(100)
            captureItem(allAppsRoot, env.outDir + "/page-allapps-narrow.png")
            allAppsPageHost.close()

            allAppsRoot.visible = false
            home.visible = true
            testRoot.width = 1920
            home.width = testRoot.width
            wait(100)
            allAppsRoot.visible = true
            home.visible = false
            wait(150)
            compare(allMenus.width, 1920)
            compare(allMenus.columns, 6)
            compare(allMenus.capacity, 12)
            compare(allMenus.entries.length, 1)
            allTile = waitForAllMenusTile(0)
            compare(allTile.qmlBuild, "v2")
            captureItem(allAppsRoot, env.outDir + "/allapps-wide.png")

            mouseClick(allTile, 40, 40)
            tryCompare(allAppsPageHost, "requested", true, 5000)
            allPage = waitForPage(allAppsPageHost)
            compare(allPage.qmlBuild, "v2")
            wait(100)
            captureItem(allAppsRoot, env.outDir + "/page-allapps-wide.png")
            allAppsPageHost.close()

            allAppsRoot.visible = false
            home.visible = true
        }

        function test_06_unverified_generation_stays_pending() {
            waitForRegistry(2, 13)
            testRoot.width = 1920
            home.width = testRoot.width
            home.allMenusHostAvailable = true
            wait(100)

            // Revision 3 claims generation 3 but leaves the QML at v2. The
            // adapter must not claim a same-URL reload.
            bumpRegistry(3, 13, 3, 0)
            waitForRegistry(3, 13)
            wait(250)

            var tile = waitForTile(0)
            compare(tile.qmlGeneration, 2)
            compare(home.content.generationVerifiedAt(0), false)
            compare(home.content.activationPendingAt(0), true)
            var pendingBadge = findChild(home.content, "adapterSlot0")
            verify(pendingBadge !== null)
            captureItem(home, env.outDir + "/pending-wide.png")

            mouseClick(tile, 40, 40)
            wait(200)
            compare(home.pageHost.requested, false)

            home.pageHost.open(home.content.registry.manifests[0])
            tryCompare(home.pageHost, "activationPending", true, 5000)
            compare(home.pageHost.requested, false)
            compare(home.pageHost.visible, false)
        }

        function test_99_all_generation_pending_reported() {
            // The negative case above must leave the UI honest rather than
            // presenting the old QML as the newly installed generation.
            verify(home.content.registry.error === "")
            compare(home.content.activationPendingAt(0), true)
        }
    }
}
