// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 6.0
import QtTest 1.0

Item {
    id: root
    width: 1280
    height: 720

    Component { id: pageComponent; ScourgePage {} }
    Component { id: tileComponent; ScourgeTile {} }

    TestCase {
        name: "ScourgeRuntime"
        when: windowShown

        function test_page_and_tile_render() {
            var page = pageComponent.createObject(root, {"x": 0, "y": 0})
            verify(page !== null)
            page.requested = true
            page.config = {"package_mode": "root", "root_shell": true}
            wait(80)
            verify(page.visible)
            compare(page.width, 1280)
            compare(page.height, 630)
            page.tab = 0
            wait(80)
            var list = findChild(page, "pkgList")
            verify(list !== null)
            list.model.append({id: "battery", version: "1.0.0",
                display_name: "Battery", status: "ok",
                provenance: "manager", protected: false, removable: true})
            list.model.append({id: "tweaks", version: "1.0.0",
                display_name: "Tweaks / Reboot", status: "ok",
                provenance: "manager", protected: false, removable: true})
            list.model.append({id: "sigfree", version: "1.0.0",
                display_name: "Signatureless Updates + DeSMACK",
                status: "image-baked", provenance: "image-baked",
                protected: true, removable: false})
            page.selectedPackage = "battery"
            page.selectedProtected = false
            page.packageDetail = "battery  1.0.0\n" +
                "/rw_data/battery/bin/battery_daemon  [ok]  static\n" +
                "battery-daemon.service  [ok]  active\n" +
                "MICOM grants: battery.preheat, battery.charge_door"
            page.status = "3 package(s)"
            wait(80)
            capture(page, "/tmp/opencode/scourge-page-packages.png")
            page.tab = 1
            page.logText = "2026-11-23T17:00:01Z [scourged] installed sigfree\n2026-11-23T17:00:02Z [scourge-micomd] grant issued for battery: battery.preheat\n2026-11-23T17:01:12Z [scourge-term] session opened (pid 688)\n2026-11-23T17:01:20Z [scourge-term] session closed"
            page.logSource = "scourged"
            wait(80)
            capture(page, "/tmp/opencode/scourge-page-logs.png")
            page.tab = 3
            wait(80)
            capture(page, "/tmp/opencode/scourge-page-settings.png")
            page.tab = 2
            wait(80)
            capture(page, "/tmp/opencode/scourge-page-terminal.png")
            page.parkPopup = true
            wait(80)
            verify(page.parkPopup)
            capture(page, "/tmp/opencode/scourge-page-park-popup.png")
            page.parkPopup = false
            page.close()
            page.destroy()

            var tile = tileComponent.createObject(root, {"x": 0, "y": 0})
            verify(tile !== null)
            wait(50)
            compare(tile.width, 306)
            compare(tile.height, 249)
            capture(tile, "/tmp/opencode/scourge-tile.png")
            tile.destroy()
        }

        function capture(item, path) {
            var done = false
            item.grabToImage(function(result) {
                done = result.saveToFile(path)
            })
            tryVerify(function() { return done }, 3000)
        }
    }
}
