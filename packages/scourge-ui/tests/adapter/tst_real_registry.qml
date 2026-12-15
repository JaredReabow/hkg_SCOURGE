// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Production adapter gate on the pair the real manager publishes. The staged
// tree comes from tools/vm/tests/test_adapter_real_registry.py: it installs
// Tweaks and Reboot with the manager and copies registry.json + layout.json
// plus the installed AppHomeScreen QML into a throwaway root.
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
        name: "ProductionAdapterRealRegistry"
        when: windowShown

        function init() {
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

        function waitVerified(lane, index) {
            tryVerify(function() {
                return lane.tileAt(index) !== null
                       && lane.generationVerifiedAt(index)
            }, 10000)
            return lane.tileAt(index)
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

        function test_00_manager_pair_joins() {
            tryCompare(home.registry, "revision", env.expectedRevision, 15000)
            tryCompare(home.layout, "revision", env.expectedRevision, 15000)
            compare(home.registry.error, "")
            compare(home.layout.error, "")
            compare(home.registry.revision, home.layout.revision)
            compare(home.layout.pages, 3)
            compare(home.layout.cellsPerPage, 12)

            // Every layout tile must have a registry entry and a lane slot;
            // a missing join leaves the lane BLOCKED instead of hiding an app.
            compare(home.lane1.build.error, "")
            compare(home.lane2.build.error, "")
            compare(home.lane3.build.error, "")
            var total = home.lane1.entries.length + home.lane2.entries.length
                        + home.lane3.entries.length
            compare(total, home.layout.tiles.length)
            verify(home.lane1.entries.length >= 2)

            for (var i = 0; i < home.lane1.entries.length; i++) {
                var entry = home.lane1.entries[i]
                verify(entry.qml_generation >= 1, entry.id)
                verify(entry.tileUrl.indexOf("#scourge-gen=") > 0, entry.id)
                verify(entry.pageUrl.indexOf("#scourge-gen=") > 0, entry.id)
                verify(typeof entry.allow_driving === "boolean", entry.id)
                verify(entry.x >= 0 && entry.y >= 0, entry.id)
            }
            wait(120)
            captureItem(home, env.outDir + "/home-real.png")
        }

        function test_01_real_tiles_and_pages() {
            compare(home.lane1.build.error, "")
            home.currentPage = 1
            for (var i = 0; i < home.lane1.entries.length; i++) {
                var entry = home.lane1.entries[i]
                var tile = waitVerified(home.lane1, i)
                compare(tile.qmlGeneration, entry.qml_generation)
                mouseClick(tile, 40, 40)
                tryCompare(home.pageHost, "requested", true, 8000)
                tryCompare(home.pageHost, "generationVerified", true, 8000)
                compare(home.pageHost.allowDriving, entry.allow_driving)
                compare(home.pageHost.entry.id, entry.id)
                verify(home.pageHost.pageItem !== null)
                compare(home.pageHost.pageItem.qmlGeneration,
                        entry.qml_generation)
                if (entry.id === "battery") {
                    // The real docs/25 page: visible only through its own flag,
                    // and the host must have called open() on a verified load.
                    compare(home.pageHost.pageItem.requested, true)
                    compare(home.pageHost.pageItem.visible, true)
                }
                wait(150)
                captureItem(home, env.outDir + "/page-" + entry.id + ".png")
                home.pageHost.close()
                if (entry.id === "battery")
                    compare(home.pageHost.pageItem.requested, false)
            }
        }

        function test_03_battery_motion_policy() {
            var entries = home.lane1.entries.concat(home.lane2.entries)
                          .concat(home.lane3.entries)
            var entry = null
            for (var i = 0; i < entries.length; i++)
                if (entries[i].id === "battery") entry = entries[i]
            verify(entry !== null)
            compare(entry.allow_driving, true)
            AppHomeModel.drivingRestriction = true
            home.pageHost.drivingAcknowledged = false
            home.pageHost.open(entry)
            tryCompare(home.pageHost, "requested", true, 5000)
            compare(home.pageHost.drivingWarning, false)
            compare(home.pageHost.drivingAcknowledged, false)
            verify(home.pageHost.pageItem !== null)
            compare(home.pageHost.pageItem.drivingPolicy, "allow")
            home.pageHost.close()
            AppHomeModel.drivingRestriction = false
        }
    }
}
