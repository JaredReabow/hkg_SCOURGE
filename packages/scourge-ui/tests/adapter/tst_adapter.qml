// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Production adapter gate: registry.json + layout.json placement, package
// tile activation, the page host lifecycle, generation rejection, driving
// policy and fail-closed source handling. Offline Qt 6 only; vendor Qt 5.4 and
// the car remain pending.
import QtQuick 6.0
import QtTest 1.0
import "."
import "stubs"

Item {
    id: testRoot
    width: 1920
    height: 720

    TestEnv { id: env }

    AdapterTestHome {
        id: home
        width: testRoot.width
        height: testRoot.height
        registrySource: env.registryUrl
        layoutSource: env.layoutUrl
        qmlRoot: env.qmlRoot
    }

    TestCase {
        name: "ProductionAdapter"
        when: windowShown

        function resetHome() {
            testRoot.width = 1920
            testRoot.height = 720
            home.width = testRoot.width
            home.height = testRoot.height
            home.currentPage = 1
            home.allAppsHostAvailable = false
            home.pageHost.close()
            home.pageHost.drivingAcknowledged = false
            AppHomeModel.drivingRestriction = false
            AppHomeModel.isAtOtherApp = false
            AppHomeModel.sysPopupShowing = false
            AppHomeModel.requestHomeByPP = false
            AppHomeModel.currentScreen = 0
            AppHomeModel.currentHomeAdvancedPageIdx = 0
            wait(60)
        }

        function setSources(registry, layout, revision) {
            home.registrySource = env.fixtures + "/" + registry
            home.layoutSource = env.fixtures + "/" + layout
            tryCompare(home.registry, "revision", revision, 10000)
            tryCompare(home.layout, "revision", revision, 10000)
            compare(home.registry.error, "")
            compare(home.layout.error, "")
            tryVerify(function() { return home.lane1.build !== undefined }, 5000)
        }

        function baseSources() {
            setSources("registry.json", "layout.json", 7)
        }

        function waitVerified(lane, index) {
            tryVerify(function() {
                return lane.tileAt(index) !== null
                       && lane.generationVerifiedAt(index)
            }, 8000)
            return lane.tileAt(index)
        }

        function openTiled(lane, index) {
            var tile = waitVerified(lane, index)
            mouseClick(tile, 40, 40)
            tryCompare(home.pageHost, "requested", true, 5000)
            tryCompare(home.pageHost, "generationVerified", true, 5000)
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

        function test_00_registry_layout_join_and_placement() {
            resetHome()
            baseSources()

            compare(home.registry.ready, true)
            compare(home.layout.ready, true)
            compare(home.registry.revision, 7)
            compare(home.layout.revision, 7)
            compare(home.layout.pages, 3)
            compare(home.layout.cellsPerPage, 12)
            compare(home.registry.manifests.length, 4)

            compare(home.lane1.entries.length, 2)
            compare(home.lane2.entries.length, 1)
            compare(home.lane3.entries.length, 1)
            compare(home.lane1.blocked, false)
            compare(home.lane1.allAppsBlocked, false)

            compare(home.lane1.entries[0].id, "alpha")
            compare(home.lane1.entries[0].cell, 0)
            compare(home.lane1.entries[0].x, 42)
            compare(home.lane1.entries[0].y, 0)
            compare(home.lane1.entries[1].id, "beta")
            compare(home.lane1.entries[1].cell, 7)
            compare(home.lane1.entries[1].x, 42 + 306)
            compare(home.lane1.entries[1].y, 249)
            compare(home.lane1.entries[1].allow_driving, true)
            verify(home.lane1.entries[1].tileUrl.indexOf("#scourge-gen=1") > 0)

            compare(home.lane2.entries[0].id, "gamma")
            compare(home.lane2.entries[0].x, 42 + 3 * 306)
            compare(home.lane2.entries[0].y, 0)
            verify(home.lane2.entries[0].tile_qml.indexOf("/tiles/g/Tile.qml") > 0)

            compare(home.lane3.entries[0].id, "delta")
            compare(home.lane3.entries[0].x, 42 + 5 * 306)
            compare(home.lane3.entries[0].y, 249)

            var slot0 = findChild(home.lane1, "adapterSlot0")
            var slot1 = findChild(home.lane1, "adapterSlot1")
            verify(slot0 !== null && slot1 !== null)
            compare(slot0.x, 42)
            compare(slot1.x, 348)
            compare(slot1.y, 249)
            compare(home.lane1.y + slot0.y, 90)
            waitVerified(home.lane1, 0)
            waitVerified(home.lane1, 1)

            wait(120)
            captureItem(home, env.outDir + "/home-wide.png")
        }

        function test_01_tile_activation_page_host_and_shield() {
            resetHome()
            baseSources()
            home.currentPage = 1

            var page = openTiled(home.lane1, 0)
            compare(home.pageHost.y, 90)
            compare(home.pageHost.height, 630)
            compare(home.pageHost.width, 1920)
            compare(home.pageHost.z, 2100)
            compare(home.pageHost.visible, true)
            compare(home.pageHost.focus, true)
            compare(home.pageHost.generationVerified, true)
            compare(home.pageHost.activationPending, false)
            compare(page.entry.id, "alpha")
            compare(page.qmlBuild, "v1")
            compare(findChild(page, "pageBuild").text, "page qml v1")
            compare(findChild(page, "pageTitle").text, "Alpha")

            var shield = findChild(home.pageHost, "adapterInputShield")
            verify(shield !== null)
            compare(shield.preventStealing, true)
            // A click on empty page area is consumed and must not close or
            // leak to the home surface.
            mouseClick(home.pageHost, 10, 600)
            compare(home.pageHost.requested, true)

            wait(120)
            captureItem(home, env.outDir + "/page-wide-v1.png")

            var closeButton = findChild(page, "pageClose")
            verify(closeButton !== null)
            mouseClick(closeButton, closeButton.width / 2, closeButton.height / 2)
            tryCompare(home.pageHost, "requested", false, 5000)

            var entry = home.lane1.entries[0]
            var opens = home.pageHost.openTransitions
            home.pageHost.open(entry)
            home.pageHost.open(entry)
            compare(home.pageHost.openTransitions, opens + 1)
            var closes = home.pageHost.closeTransitions
            home.pageHost.close()
            home.pageHost.close()
            compare(home.pageHost.closeTransitions, closes + 1)
        }

        function test_02_close_hooks_and_late_load() {
            resetHome()
            baseSources()
            home.currentPage = 1

            openTiled(home.lane1, 0)
            AppHomeModel.sysPopupShowing = true
            tryCompare(home.pageHost, "requested", false, 5000)
            compare(home.pageHost.visible, false)
            AppHomeModel.sysPopupShowing = false

            openTiled(home.lane1, 0)
            AppHomeModel.isAtOtherApp = true
            tryCompare(home.pageHost, "requested", false, 5000)
            AppHomeModel.isAtOtherApp = false

            openTiled(home.lane1, 0)
            AppHomeModel.currentScreen = 11
            tryCompare(home.pageHost, "requested", false, 5000)
            AppHomeModel.currentScreen = 0

            openTiled(home.lane1, 0)
            AppHomeModel.currentHomeAdvancedPageIdx = 1
            tryCompare(home.pageHost, "requested", false, 5000)
            AppHomeModel.currentHomeAdvancedPageIdx = 0

            openTiled(home.lane1, 0)
            AppHomeModel.requestHomeByPP = true
            tryCompare(home.pageHost, "requested", false, 5000)
            AppHomeModel.requestHomeByPP = false

            openTiled(home.lane1, 0)
            AppHomeModel.raiseBack()
            tryCompare(home.pageHost, "requested", false, 5000)

            // The adapter has no AppHomeModel Home/Star signal and polls no
            // daemon, so it exposes no homeSeq/starSeq hook. A page that
            // watches the session bus through its own daemon closes the host
            // through closeRequested.
            verify(home.pageHost.homeSeq === undefined)
            verify(home.pageHost.starSeq === undefined)
            var homePage = openTiled(home.lane1, 0)
            homePage.closeRequested()
            tryCompare(home.pageHost, "requested", false, 5000)

            // Late asynchronous load after close must not resurrect the page.
            home.pageHost.open(home.lane1.entries[1])
            home.pageHost.close()
            wait(500)
            compare(home.pageHost.requested, false)
            compare(home.pageHost.visible, false)
            compare(home.pageHost.pendingOpen, false)
            compare(home.pageHost.loadFailed, false)

            // A transient registry/layout failure closes an open page instead
            // of leaving it above a home surface that cannot place tiles.
            baseSources()
            home.currentPage = 1
            openTiled(home.lane1, 0)
            home.layoutSource = env.fixtures + "/layout-missing.json"
            tryCompare(home.pageHost, "requested", false, 5000)
            compare(home.layout.ready, false)
            home.layoutSource = env.fixtures + "/layout.json"
            tryVerify(function() { return home.layout.ready }, 5000)
            home.pageHost.close()
        }

        function test_03_generation_mismatch_stays_pending() {
            resetHome()
            setSources("registry-gen2.json", "layout-gen2.json", 8)
            home.currentPage = 1
            tryVerify(function() {
                return home.lane1.entries.length === 2
                       && home.lane1.tileAt(0) !== null
                       && home.lane1.tileAt(1) !== null
            }, 8000)

            compare(home.lane1.entries[0].qml_generation, 2)
            tryVerify(function() {
                return home.lane1.delegateAt(0).loadError.indexOf("generation") >= 0
            }, 8000)
            compare(home.lane1.generationVerifiedAt(0), false)
            compare(home.lane1.activationPendingAt(0), true)
            mouseClick(home.lane1.tileAt(0), 40, 40)
            wait(200)
            compare(home.pageHost.requested, false)
            compare(home.pageHost.visible, false)

            // beta2 installs Tile v2 but keeps Page v1: the tile activates,
            // the page load fails the generation handshake and stays closed.
            tryVerify(function() {
                return home.lane1.generationVerifiedAt(1)
            }, 8000)
            mouseClick(home.lane1.tileAt(1), 40, 40)
            tryCompare(home.pageHost, "activationPending", true, 5000)
            compare(home.pageHost.requested, false)
            compare(home.pageHost.visible, true)
            compare(home.pageHost.loadFailed, true)
            compare(home.pageHost.pageShown, false)
            var errorPane = findChild(home.pageHost, "adapterLoadError")
            verify(errorPane !== null)
            compare(errorPane.visible, true)
            wait(120)
            captureItem(home, env.outDir + "/page-generation-pending.png")
            home.pageHost.close()

            home.pageHost.open(home.lane1.entries[0])
            tryCompare(home.pageHost, "activationPending", true, 5000)
            compare(home.pageHost.requested, false)
            home.pageHost.close()
        }

        function test_04_driving_policy() {
            resetHome()
            baseSources()
            home.currentPage = 1
            waitVerified(home.lane1, 0)
            waitVerified(home.lane1, 1)

            AppHomeModel.drivingRestriction = true
            home.pageHost.open(home.lane1.entries[0])
            compare(home.pageHost.drivingWarning, true)
            compare(home.pageHost.drivingWarningMode, "blocked")
            compare(home.pageHost.requested, false)
            compare(home.pageHost.visible, true)
            compare(home.pageHost.pageShown, false)
            var warning = findChild(home.pageHost, "adapterDrivingWarning")
            verify(warning !== null)
            var warningBody = findChild(home.pageHost, "adapterDrivingBody")
            verify(warningBody !== null)
            verify(warningBody.text.indexOf("\"Alpha\" is not available") >= 0,
                   warningBody.text)
            compare(home.pageHost.entryLabel({title: "Title", id: "id"}), "Title")
            compare(home.pageHost.entryLabel({id: "id"}), "id")
            compare(home.pageHost.entryLabel({}), "This app")
            wait(120)
            captureItem(home, env.outDir + "/driving-blocked.png")
            mouseClick(findChild(home.pageHost, "adapterDrivingCancel"), 20, 20)
            compare(home.pageHost.drivingWarning, false)

            // An allow_driving entry without a page hint needs the owner
            // acknowledgement; the allowed load runs first so the page's
            // drivingPolicy can be read, then onLoaded raises the confirm.
            home.pageHost.open(home.lane1.entries[1])
            tryCompare(home.pageHost, "drivingWarning", true, 5000)
            compare(home.pageHost.drivingWarningMode, "confirm")
            compare(home.pageHost.requested, false)
            wait(120)
            captureItem(home, env.outDir + "/driving-confirm.png")
            mouseClick(findChild(home.pageHost, "adapterDrivingContinue"), 20, 20)
            tryCompare(home.pageHost, "requested", true, 5000)
            compare(home.pageHost.allowDriving, true)
            AppHomeModel.drivingRestriction = false
            compare(home.pageHost.requested, true)
            home.pageHost.close()

            // Parking resets the acknowledgement: a new moving session asks
            // again for the same owner-approved page.
            AppHomeModel.drivingRestriction = true
            home.pageHost.open(home.lane1.entries[1])
            tryCompare(home.pageHost, "drivingWarning", true, 5000)
            compare(home.pageHost.drivingWarningMode, "confirm")
            mouseClick(findChild(home.pageHost, "adapterDrivingContinue"), 20, 20)
            tryCompare(home.pageHost, "requested", true, 5000)
            home.pageHost.close()
            home.pageHost.open(home.lane1.entries[0])
            compare(home.pageHost.drivingWarning, true)
            compare(home.pageHost.requested, false)
            home.pageHost.close()

            // Mid-flow restriction closes a non-allowed page and shows the
            // warning; an allow_driving page stays open.
            AppHomeModel.drivingRestriction = false
            home.pageHost.open(home.lane1.entries[0])
            tryCompare(home.pageHost, "requested", true, 5000)
            AppHomeModel.drivingRestriction = true
            tryCompare(home.pageHost, "requested", false, 5000)
            compare(home.pageHost.drivingWarning, true)
            home.pageHost.close()

            AppHomeModel.drivingRestriction = false
            home.pageHost.open(home.lane1.entries[1])
            tryCompare(home.pageHost, "requested", true, 5000)
            AppHomeModel.drivingRestriction = true
            // PageV1 defaults to confirm: without an acknowledgement the
            // mid-drive transition must not leave it visible.
            tryCompare(home.pageHost, "requested", false, 5000)
            compare(home.pageHost.drivingWarning, true)
            compare(home.pageHost.drivingWarningMode, "confirm")
            home.pageHost.close()

            // The same allowed page declaring drivingPolicy "allow" opens
            // directly while moving, with no dialog and no acknowledgement.
            AppHomeModel.drivingRestriction = false
            home.pageHost.open(home.lane1.entries[1])
            tryCompare(home.pageHost, "requested", true, 5000)
            home.pageHost.pageItem.drivingPolicy = "allow"
            compare(home.pageHost.drivingAcknowledged, false)
            AppHomeModel.drivingRestriction = true
            compare(home.pageHost.requested, true)
            compare(home.pageHost.drivingWarning, false)
            home.pageHost.close()
            home.pageHost.open(home.lane1.entries[1])
            tryCompare(home.pageHost, "requested", true, 5000)
            compare(home.pageHost.drivingWarning, false)
            compare(home.pageHost.drivingAcknowledged, false)
            home.pageHost.close()

            // Switching the page back to confirm restores the dialog.
            home.pageHost.pageItem.drivingPolicy = "confirm"
            home.pageHost.open(home.lane1.entries[1])
            tryCompare(home.pageHost, "drivingWarning", true, 5000)
            compare(home.pageHost.drivingWarningMode, "confirm")
            compare(home.pageHost.requested, false)
            home.pageHost.close()
            AppHomeModel.drivingRestriction = false
        }

        function test_04b_driving_during_pending_load() {
            resetHome()
            baseSources()
            home.currentPage = 1
            waitVerified(home.lane1, 0)
            waitVerified(home.lane1, 1)

            // Force the asynchronous path; a cached loader item would take the
            // synchronous loaded fast path in proceedOpen().
            home.pageHost.loadedEntry = null
            home.pageHost.loadedPageUrl = ""

            // A non-allowed page opened while parked: the restriction arrives
            // before its page QML finishes loading. The host must cancel the
            // pending open and show the blocked warning.
            home.pageHost.open(home.lane1.entries[0])
            compare(home.pageHost.pendingOpen, true)
            AppHomeModel.drivingRestriction = true
            compare(home.pageHost.requested, false)
            compare(home.pageHost.drivingWarning, true)
            compare(home.pageHost.drivingWarningMode, "blocked")
            compare(home.pageHost.visible, true)
            compare(home.pageHost.pendingOpen, false)
            // The in-flight load completes after the warning and must not
            // resurrect the page.
            wait(500)
            compare(home.pageHost.requested, false)
            compare(home.pageHost.pageShown, false)
            compare(home.pageHost.drivingWarning, true)
            home.pageHost.close()

            // An allowed page opened while parked: the restriction arrives
            // before the load completes and must hold it for confirmation
            // instead of opening it without the owner acknowledgement.
            AppHomeModel.drivingRestriction = false
            compare(home.pageHost.drivingAcknowledged, false)
            home.pageHost.loadedEntry = null
            home.pageHost.loadedPageUrl = ""
            home.pageHost.open(home.lane1.entries[1])
            compare(home.pageHost.pendingOpen, true)
            AppHomeModel.drivingRestriction = true
            compare(home.pageHost.requested, false)
            // An allowed pending load is not held before its page exists;
            // onLoaded reads the confirm policy and raises the warning.
            tryCompare(home.pageHost, "drivingWarning", true, 5000)
            compare(home.pageHost.drivingWarningMode, "confirm")
            compare(home.pageHost.pendingOpen, false)
            wait(500)
            compare(home.pageHost.requested, false)
            compare(home.pageHost.drivingWarning, true)

            // Continue acknowledges and opens the already-loaded page; the
            // acknowledgement then covers the same page in this moving session.
            mouseClick(findChild(home.pageHost, "adapterDrivingContinue"), 20, 20)
            tryCompare(home.pageHost, "requested", true, 5000)
            compare(home.pageHost.drivingWarning, false)
            compare(home.pageHost.allowDriving, true)
            compare(home.pageHost.drivingAcknowledged, true)
            home.pageHost.close()

            home.pageHost.open(home.lane1.entries[1])
            tryCompare(home.pageHost, "requested", true, 5000)
            compare(home.pageHost.drivingWarning, false)
            home.pageHost.close()

            // Parking clears the acknowledgement for the next moving session.
            AppHomeModel.drivingRestriction = false
            compare(home.pageHost.drivingAcknowledged, false)
        }

        function test_05_fail_closed_sources() {
            resetHome()
            baseSources()
            home.layoutSource = env.fixtures + "/layout-missing.json"
            tryVerify(function() { return home.layout.error.length > 0 }, 5000)
            compare(home.layout.ready, false)
            compare(home.lane1.entries.length, 0)
            compare(home.lane1.blocked, true)
            verify(home.lane1.error.length > 0)
            var banner = findChild(home.lane1, "adapterErrorBanner")
            verify(banner !== null)
            compare(banner.visible, true)
            wait(120)
            captureItem(home, env.outDir + "/layout-missing.png")

            baseSources()
            home.layoutSource = env.fixtures + "/layout-corrupt.json"
            tryVerify(function() { return home.layout.error.length > 0 }, 5000)
            compare(home.lane1.entries.length, 0)
            compare(home.lane1.blocked, true)

            baseSources()
            home.registrySource = env.fixtures + "/registry-missing.json"
            tryVerify(function() { return home.registry.error.length > 0 }, 5000)
            compare(home.registry.ready, false)
            compare(home.lane1.entries.length, 0)
            compare(home.lane1.blocked, true)

            baseSources()
            home.registrySource = env.fixtures + "/registry-badpath.json"
            tryVerify(function() { return home.registry.error.length > 0 }, 5000)
            compare(home.registry.ready, false)
            verify(home.registry.error.indexOf("non-conforming") >= 0)
            compare(home.lane1.entries.length, 0)
            compare(home.lane1.blocked, true)

            baseSources()
            home.layoutSource = env.fixtures + "/layout-rev8.json"
            tryVerify(function() {
                return home.lane1.error.indexOf("mismatch") >= 0
            }, 5000)
            compare(home.lane1.entries.length, 0)

            baseSources()
            home.layoutSource = env.fixtures + "/layout-overlap.json"
            tryVerify(function() { return home.layout.error.length > 0 }, 5000)
            verify(home.layout.error.indexOf("two tiles") >= 0)
            compare(home.lane1.entries.length, 0)

            baseSources()
            home.layoutSource = env.fixtures + "/layout-cellout.json"
            tryVerify(function() { return home.layout.error.length > 0 }, 5000)
            verify(home.layout.error.indexOf("invalid cell") >= 0)

            resetHome()
            setSources("registry-allapps.json", "layout-allapps.json", 12)
            home.currentPage = 1
            compare(home.lane1.entries.length, 2)
            compare(home.lane1.allAppsCount, 1)
            compare(home.lane1.allAppsBlocked, true)
            var overflowBanner = findChild(home.lane1, "adapterAllAppsBanner")
            verify(overflowBanner !== null)
            compare(overflowBanner.visible, true)
            wait(120)
            captureItem(home, env.outDir + "/allapps-blocked.png")

            home.allAppsHostAvailable = true
            wait(80)
            compare(home.lane1.allAppsBlocked, false)
            compare(home.lane1.overflowEntries.length, 1)
        }

        function test_06_manifest_path_containment() {
            resetHome()
            baseSources()
            var registry = home.registry
            var root = "/app/share/AppHomeScreen/qml_eco3.0/"
            verify(registry.safeManifestPath(
                       root + "component/scourge-packages/alpha/Tile.qml", "tile"))
            verify(registry.safeManifestPath(
                       root + "HomeScreen/scourge-packages/alpha/Page.qml", "page"))
            var bad = [
                root + "component/scourge-packages/alpha/%2e%2e/Tile.qml",
                root + "component/scourge-packages/alpha/%2f/Tile.qml",
                root + "component/scourge-packages/alpha/Tile.qml?x=1",
                root + "component/scourge-packages/alpha/Tile.qml#frag",
                root + "component/../../secret/Tile.qml"
            ]
            for (var i = 0; i < bad.length; i++)
                verify(!registry.safeManifestPath(bad[i], "tile"),
                       "encoded/query path accepted: " + bad[i])
        }

        function test_07_narrow_placement_and_host() {
            resetHome()
            testRoot.width = 1280
            home.width = testRoot.width
            setSources("registry-narrow.json", "layout-narrow.json", 10)
            home.currentPage = 1
            compare(home.layout.cellsPerPage, 8)
            compare(home.lane1.entries.length, 2)
            compare(home.lane1.entries[0].x, 28)
            compare(home.lane1.entries[1].cell, 5)
            compare(home.lane1.entries[1].x, 28 + 306)
            compare(home.lane2.entries[0].x, 28 + 3 * 306)
            compare(home.lane3.entries[0].x, 28 + 3 * 306)
            compare(home.lane3.entries[0].y, 249)

            var page = openTiled(home.lane1, 0)
            compare(home.pageHost.width, 1280)
            compare(home.pageHost.y, 90)
            compare(home.pageHost.height, 630)
            wait(120)
            captureItem(home, env.outDir + "/page-narrow-v1.png")
            home.pageHost.close()
            resetHome()
        }

        function test_08_tile_without_activation_contract() {
            resetHome()
            setSources("registry-nosignal.json", "layout-nosignal.json", 15)
            home.currentPage = 1
            tryVerify(function() {
                return home.lane1.tileAt(0) !== null
                       && home.lane1.activationPendingAt(0)
                       && home.lane1.delegateAt(0).loadError.indexOf("activated") >= 0
            }, 8000)
            compare(home.lane1.generationVerifiedAt(0), false)
            mouseClick(home.lane1.tileAt(0), 40, 40)
            wait(200)
            compare(home.pageHost.requested, false)
        }

        function test_09_wide_generation_and_screenshots() {
            resetHome()
            baseSources()
            home.currentPage = 1
            waitVerified(home.lane1, 0)
            wait(100)
            captureItem(home, env.outDir + "/home-wide-final.png")
        }

        function test_10_page_contract_lifecycle() {
            resetHome()
            setSources("registry-contract.json", "layout-contract.json", 20)
            home.currentPage = 1
            compare(home.lane1.entries.length, 2)

            var tile = waitVerified(home.lane1, 0)
            mouseClick(tile, 40, 40)
            tryCompare(home.pageHost, "requested", true, 5000)
            tryCompare(home.pageHost, "generationVerified", true, 5000)
            var page = home.pageHost.pageItem
            verify(page !== null)
            compare(home.pageHost.loadFailed, false)
            // The docs/25 page carries no adapter-private state.
            verify(page.entry === undefined, "contract page must not need entry")
            verify(page.pageHost === undefined, "contract page must not need pageHost")
            verify(page.qmlGeneration === undefined,
                   "contract page must not need qmlGeneration")
            compare(page.requested, true)
            compare(page.visible, true)
            compare(page.openCount, 1)
            compare(page.closeCount, 0)
            wait(120)
            captureItem(home, env.outDir + "/page-contract.png")

            var entry = home.lane1.entries[0]
            var opens = home.pageHost.openTransitions
            home.pageHost.open(entry)
            compare(home.pageHost.openTransitions, opens)
            compare(page.openCount, 1)

            home.pageHost.close()
            tryCompare(home.pageHost, "requested", false, 5000)
            compare(page.requested, false)
            compare(page.visible, false)
            compare(page.closeCount, 1)

            // Reopen the same loaded page. The page has no entry property, so
            // the host must decide from its own loaded URL/entry and must not
            // report a false generation mismatch.
            home.pageHost.open(entry)
            tryCompare(home.pageHost, "requested", true, 5000)
            compare(home.pageHost.generationVerified, true)
            compare(home.pageHost.loadFailed, false)
            compare(page.requested, true)
            compare(page.openCount, 2)
            compare(page.closeCount, 1)

            // A driving transition closes the visible page through close().
            AppHomeModel.drivingRestriction = true
            tryCompare(home.pageHost, "requested", false, 5000)
            compare(page.requested, false)
            compare(page.closeCount, 2)
            compare(home.pageHost.drivingWarning, true)
            compare(home.pageHost.drivingWarningMode, "blocked")
            mouseClick(findChild(home.pageHost, "adapterDrivingCancel"), 20, 20)
            compare(home.pageHost.drivingWarning, false)
            AppHomeModel.drivingRestriction = false

            // A page that opts into the handshake with the wrong generation
            // stays closed and reports activation pending.
            var tile2 = waitVerified(home.lane1, 1)
            mouseClick(tile2, 40, 40)
            tryCompare(home.pageHost, "activationPending", true, 5000)
            compare(home.pageHost.requested, false)
            compare(home.pageHost.loadFailed, true)
            compare(home.pageHost.visible, true)
            verify(home.pageHost.loadError.indexOf("generation") >= 0)
            var mismatchPage = home.pageHost.pageItem
            verify(mismatchPage !== null)
            compare(mismatchPage.requested, false)
            compare(mismatchPage.openCount, 0)
            compare(mismatchPage.closeCount, 0)
            home.pageHost.close()
            resetHome()
        }

        function test_10b_page_local_close_closes_host() {
            resetHome()
            setSources("registry-contract.json", "layout-contract.json", 20)
            home.currentPage = 1

            // Networking/Battery hide their own page through close() without
            // emitting closeRequested. The host must close too, not leave its
            // dark background and input shield on screen.
            var page = openTiled(home.lane1, 0)
            compare(home.pageHost.requested, true)
            compare(page.requested, true)
            page.close()
            tryCompare(home.pageHost, "requested", false, 5000)
            compare(home.pageHost.visible, false)
        }

        function test_11_layout_pages_mismatch_fails_closed() {
            resetHome()
            baseSources()
            home.currentPage = 1

            // AdapterLayout parses 1..10 pages, so a mismatched count reaches
            // the lane; the home draws exactly three. The lane must fail
            // closed rather than publish a tile on a page no lane renders.
            home.layoutSource = env.fixtures + "/layout-pages2.json"
            tryVerify(function() {
                return home.lane1.blocked
                       && home.lane1.error.indexOf("pages") >= 0
                       && home.lane1.error.indexOf("2") >= 0
            }, 5000)
            compare(home.layout.pages, 2)
            compare(home.lane1.entries.length, 0)
            compare(home.lane2.blocked, true)
            compare(home.lane3.blocked, true)
            var banner = findChild(home.lane1, "adapterErrorBanner")
            verify(banner !== null)
            compare(banner.visible, true)
            wait(120)
            captureItem(home, env.outDir + "/layout-pages2.png")

            // pages:4 publishes delta on page 4, which no lane owns.
            home.layoutSource = env.fixtures + "/layout-pages4.json"
            tryVerify(function() {
                return home.lane1.blocked
                       && home.lane1.error.indexOf("pages") >= 0
                       && home.lane1.error.indexOf("4") >= 0
            }, 5000)
            compare(home.layout.pages, 4)
            compare(home.lane1.entries.length, 0)
            compare(home.lane2.entries.length, 0)
            compare(home.lane3.entries.length, 0)
        }

        function test_12_manifest_metadata_override() {
            resetHome()
            setSources("registry-metadata.json", "layout-metadata.json", 30)
            home.currentPage = 1
            compare(home.lane1.entries.length, 3)

            // The registry omits subtitle/glyph unless the manifest carries a
            // non-empty string; empty strings are omitted too.
            var byId = {}
            for (var i = 0; i < home.registry.manifests.length; i++) {
                var m = home.registry.manifests[i]
                byId[m.id] = m
            }
            verify(byId["meta"].subtitle === undefined)
            verify(byId["meta"].glyph === undefined)
            verify(byId["metaempty"].subtitle === undefined)
            verify(byId["metaempty"].glyph === undefined)
            compare(byId["metaoverride"].subtitle, "Manifest subtitle")
            compare(byId["metaoverride"].glyph, "M")

            // The loaded package tiles keep their authored values unless the
            // manifest overrides them with a non-empty string.
            var t0 = waitVerified(home.lane1, 0)
            var t1 = waitVerified(home.lane1, 1)
            var t2 = waitVerified(home.lane1, 2)
            compare(t0.subtitle, "Tile-authored subtitle")
            compare(t0.glyph, "Z")
            compare(t1.subtitle, "Tile-authored subtitle")
            compare(t1.glyph, "Z")
            compare(t2.subtitle, "Manifest subtitle")
            compare(t2.glyph, "M")
            compare(t2.title, "MetaOverride")

            // A same-key metadata update that removes the overrides must
            // restore the tile-authored values instead of retaining stale
            // manifest metadata.
            setSources("registry-metadata-cleared.json",
                       "layout-metadata-cleared.json", 31)
            var clearedById = {}
            for (var j = 0; j < home.registry.manifests.length; j++) {
                var cm = home.registry.manifests[j]
                clearedById[cm.id] = cm
            }
            verify(clearedById["metaoverride"].title === undefined)
            var t2cleared = waitVerified(home.lane1, 2)
            compare(t2cleared.title, "Authored tile")
            compare(t2cleared.subtitle, "Tile-authored subtitle")
            compare(t2cleared.glyph, "Z")
        }
    }
}
