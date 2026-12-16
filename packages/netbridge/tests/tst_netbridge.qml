// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline Qt 6 test for the real Pi Netbridge provider page.
import QtQuick 6.0
import QtTest 1.0

Item {
    id: testRoot
    width: 1280
    height: 720

    property string portsUrl: "@PORTS_URL@"
    property string statusUrl: "@STATUS_URL@"
    property string outDir: "@OUT_DIR@"
    property string baseUrl: "http://127.0.0.1:@PORT@"

    Component { id: pageComponent; NetbridgePage {} }

    TestCase {
        name: "NetbridgePage"
        when: windowShown

        function makePage() {
            var page = pageComponent.createObject(testRoot, {
                "x": 0, "y": 0, "width": 1280, "height": 472,
                "portsUrl": portsUrl, "statusUrl": statusUrl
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

        function test_status_toggle_and_render() {
            var page = makePage()
            page.open()
            tryVerify(function() { return page.serviceOk === true }, 4000)
            compare(page.bridgeEnabled, true)
            compare(page.serviceMode, "pi")
            compare(page.usbPresent, true)
            compare(page.piReachable, true)
            compare(page.piRoute, true)
            compare(page.dnsServers.length, 3)
            compare(page.dnsServers[0], "10.55.0.1")
            compare(page.dnsServers[1], "1.1.1.1")
            compare(page.dnsServers[2], "8.8.8.8")
            compare(page.storageMounted, true)
            compare(page.storageSource, "/dev/sda1")
            var pill = findChild(page, "netbridgeStatusText")
            verify(pill !== null)
            compare(pill.text, "Pi route active")
            capture(page, outDir + "/netbridge-pi-route.png")

            page.postConfig()
            tryVerify(function() {
                return page.bridgeEnabled === false && page.serviceMode === "disabled"
            }, 4000)
            tryVerify(function() { return !page.actionBusy }, 2000)
            compare(page.actionError, "")
            compare(findChild(page, "netbridgeStatusText").text, "Disabled")
            capture(page, outDir + "/netbridge-disabled.png")

            page.postConfig()
            tryVerify(function() {
                return page.bridgeEnabled === true && page.serviceMode === "pi"
            }, 4000)
            page.close()
            page.destroy()
        }

        function test_status_file_fallback() {
            var page = pageComponent.createObject(testRoot, {
                "x": 0, "y": 0, "width": 1280, "height": 472,
                "portsUrl": "file:///nonexistent/netbridge-ports.json",
                "statusUrl": statusUrl,
                "httpPort": 0
            })
            verify(page !== null)
            page.open()
            tryVerify(function() { return page.serviceOk === true }, 4000)
            compare(page.serviceMode, "pi")
            compare(page.httpPort, 0)
            page.close()
            page.destroy()
        }

        function test_default_port_survives_missing_ports_file() {
            var page = pageComponent.createObject(testRoot, {
                "x": 0, "y": 0, "width": 1280, "height": 472,
                "portsUrl": "file:///nonexistent/netbridge-ports.json",
                "statusUrl": "file:///nonexistent/netbridge-status.json"
            })
            verify(page !== null)
            compare(page.httpPort, 8097)
            page.loadPorts()
            compare(page.httpPort, 8097)
            page.destroy()
        }
    }
}
