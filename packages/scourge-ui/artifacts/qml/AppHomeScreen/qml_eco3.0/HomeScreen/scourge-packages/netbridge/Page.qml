// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Pi Netbridge provider page. It polls/toggles only the loopback netbridge
// daemon; routing and DNS reconciliation remain in netbridge-daemon.
import QtQuick 2.2
import "../../../component/common"

Item {
    id: root
    property int qmlGeneration: 1
    property bool embedded: false

    width: parent && parent.width > 0 ? parent.width : 1280
    height: parent && parent.height > 0 ? parent.height : 630
    clip: true

    signal goHome()

    property bool requested: false
    property bool atOtherApp: typeof AppHomeModel !== "undefined"
                               ? AppHomeModel.isAtOtherApp : false
    visible: requested && !atOtherApp
    focus: visible
    enabled: !(typeof AppHomeModel !== "undefined"
               && AppHomeModel.sysPopupShowing)

    property string portsUrl: "file:///rw_data/netbridge/ports.json"
    property string statusUrl: "file:///rw_data/netbridge/status.json"
    // Package-owned default matches netbridge-daemon.service; ports.json may
    // override it when local file reads are blocked in the vendor Qt.
    property int httpPort: 8097
    readonly property string daemonBase: "http://127.0.0.1:" + root.httpPort

    property bool serviceOk: false
    property double statusUpdatedAt: 0
    property bool bridgeEnabled: true
    property bool usbPresent: false
    property string usbOperstate: "unknown"
    property bool piReachable: false
    property bool piRoute: false
    property bool cellularFallback: false
    property bool dnsManaged: false
    property var dnsServers: []
    property bool storageMounted: false
    property string storageSource: ""
    property string storageMount: ""
    property string storageFstype: ""
    property string serviceMode: "unknown"
    property string message: ""
    property string actionError: ""
    property bool actionBusy: false

    function open() {
        if (atOtherApp) {
            requested = false
            return
        }
        requested = true
        refresh()
    }

    function close() {
        requested = false
    }

    function loadPorts() {
        var xhr = new XMLHttpRequest()
        try {
            xhr.open("GET", root.portsUrl, false)
            xhr.send()
            if (xhr.status === 0 || xhr.status === 200) {
                var p = JSON.parse(xhr.responseText)
                if (typeof p.http === "number" && p.http > 0)
                    root.httpPort = p.http
            }
        } catch (e) {
            console.log("[Netbridge] ports.json unavailable: " + e)
        }
    }

    function applyStatus(d) {
        if (!d || d.app !== "netbridge" || d.backend !== "pi_netbridge")
            throw new Error("Not a netbridge status response")
        var upd = (typeof d.updated_ms === "number") ? d.updated_ms : 0
        statusUpdatedAt = upd
        serviceOk = upd > 0 && (Date.now() - upd) < 8000
        bridgeEnabled = d.enabled === true
        usbPresent = d.usb_present === true
        usbOperstate = d.usb_operstate ? d.usb_operstate : "unknown"
        piReachable = d.pi_reachable === true
        piRoute = d.pi_route === true
        cellularFallback = d.cellular_fallback === true
        dnsManaged = d.dns_managed === true
        dnsServers = (d.dns_servers && d.dns_servers.length)
                    ? d.dns_servers : []
        storageMounted = d.usb_storage_mounted === true
        storageSource = d.usb_storage_source ? d.usb_storage_source : ""
        storageMount = d.usb_storage_mount ? d.usb_storage_mount : ""
        storageFstype = d.usb_storage_fstype ? d.usb_storage_fstype : ""
        serviceMode = d.service_mode ? d.service_mode : "unknown"
        message = d.message ? d.message : ""
    }

    function applyStatusText(text) {
        try {
            applyStatus(JSON.parse(text))
            return true
        } catch (e) {
            return false
        }
    }

    function refreshFromFile() {
        var fx = new XMLHttpRequest()
        try {
            fx.open("GET", root.statusUrl, false)
            fx.send()
            if (fx.status === 0 || fx.status === 200) {
                if (applyStatusText(fx.responseText)) return
            }
        } catch (e) {
            // fall through
        }
        serviceOk = false
    }

    function refresh() {
        if (!root.httpPort) loadPorts()
        if (!root.httpPort) {
            refreshFromFile()
            return
        }
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            if (xhr.status === 200 && applyStatusText(xhr.responseText))
                return
            refreshFromFile()
        }
        xhr.open("GET", root.daemonBase + "/status")
        xhr.send()
    }

    function postConfig() {
        if (!root.httpPort || root.actionBusy)
            return
        root.actionBusy = true
        root.actionError = ""
        var target = root.daemonBase + "/config?enabled="
                   + (root.bridgeEnabled ? "0" : "1")
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            root.actionBusy = false
            if (xhr.status === 200 && applyStatusText(xhr.responseText))
                return
            if (!applyStatusText(xhr.responseText))
                root.actionError = "The Pi Netbridge service rejected the change."
        }
        xhr.open("POST", target)
        xhr.setRequestHeader("X-Netbridge-App", "1")
        xhr.send()
    }

    function serviceLabel() {
        if (!root.serviceOk) return "Service unavailable"
        if (root.serviceMode === "disabled") return "Disabled"
        if (root.serviceMode === "pi") return "Pi route active"
        if (root.serviceMode === "waiting") return "Waiting for Pi"
        if (root.serviceMode === "cellular") return "Cellular fallback"
        return "Unknown"
    }

    function modeColor() {
        if (!root.serviceOk) return "#D97A6A"
        if (root.serviceMode === "pi") return "#4CAF50"
        if (root.serviceMode === "disabled") return "#B0B0B0"
        if (root.serviceMode === "waiting") return "#FFB300"
        return "#FFB300"
    }

    function dnsLabel() {
        if (!root.dnsServers || root.dnsServers.length === 0)
            return "No nameservers read"
        return root.dnsServers.join("  \u00b7  ")
    }

    Component.onCompleted: loadPorts()

    Timer {
        interval: 2000
        running: root.requested
        repeat: true
        triggeredOnStart: true
        onTriggered: root.refresh()
    }

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonBackClicked: root.close()
        onIsAtOtherAppChanged: if (AppHomeModel.isAtOtherApp) root.close()
        onCurrentScreenChanged: root.close()
        onRequestHomeByPPChanged: if (AppHomeModel.requestHomeByPP) root.close()
    }

    Rectangle {
        anchors.fill: parent
        color: "#0E0E0E"
    }

    MouseArea {
        anchors.fill: parent
        z: 1
        preventStealing: true
        acceptedButtons: Qt.AllButtons
        onPressed: mouse.accepted = true
        onReleased: mouse.accepted = true
        onClicked: mouse.accepted = true
        onWheel: wheel.accepted = true
    }

    Item {
        id: content
        z: 2
        x: Math.max(0, (root.width - width) / 2)
        y: 0
        width: Math.min(1180, Math.max(600, root.width))
        height: root.height

        // Header row
        QText {
            id: heading
            x: 0
            y: 6
            text: "Pi Netbridge"
            font.pixelSize: 32
            textBold: true
            color: "#FFFFFF"
        }
        Rectangle {
            objectName: "netbridgeStatusPill"
            anchors.right: parent.right
            y: 4
            width: statusText.implicitWidth + 36
            height: 42
            radius: 21
            color: "#1B1B1B"
            border.color: root.modeColor()
            border.width: 1
            QText {
                id: statusText
                objectName: "netbridgeStatusText"
                anchors.centerIn: parent
                text: root.serviceLabel()
                font.pixelSize: 21
                color: root.modeColor()
            }
        }

        // Card 1: route control
        Rectangle {
            x: 0
            y: 64
            width: 570
            height: 168
            radius: 14
            color: "#1B1B1B"
            border.color: "#333333"
            border.width: 1

            QText {
                x: 24
                y: 14
                text: "Pi default route"
                font.pixelSize: 25
                color: "#9A9A9A"
            }
            QText {
                x: 24
                y: 48
                text: !root.bridgeEnabled ? "Off" : (root.piRoute ? "Active" : "Standby")
                font.pixelSize: 42
                textBold: true
                color: root.piRoute ? "#4CAF50" : "#FFFFFF"
            }
            QText {
                x: 24
                y: 102
                width: 350
                text: "Gateway 10.55.0.1 via usb0. Cellular stays as a metric-400 fallback; specific BlueLink routes are preserved."
                font.pixelSize: 18
                color: "#B0B0B0"
                wrapMode: Text.WordWrap
            }
            Rectangle {
                objectName: "netbridgeToggle"
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                width: 88
                height: 44
                radius: 22
                color: root.bridgeEnabled ? "#245A3A" : "#2A3238"
                border.color: root.bridgeEnabled ? "#4CAF50" : "#4A5660"
                border.width: 1
                Rectangle {
                    x: root.bridgeEnabled ? parent.width - 36 : 6
                    y: 6
                    width: 32
                    height: 32
                    radius: 16
                    color: root.bridgeEnabled ? "#FFFFFF" : "#B0B0B0"
                }
                MouseArea {
                    anchors.fill: parent
                    enabled: root.serviceOk && !root.actionBusy
                    onClicked: root.postConfig()
                }
            }
            QText {
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 12
                text: root.bridgeEnabled ? "Enabled" : "Disabled"
                font.pixelSize: 17
                color: root.bridgeEnabled ? "#4CAF50" : "#B0B0B0"
            }
        }

        // Card 1 right: link status
        Rectangle {
            x: 610
            y: 64
            width: 570
            height: 168
            radius: 14
            color: "#1B1B1B"
            border.color: "#333333"
            border.width: 1

            QText {
                x: 24
                y: 14
                text: "USB link"
                font.pixelSize: 25
                color: "#9A9A9A"
            }
            QText {
                objectName: "netbridgeLinkSummary"
                x: 24
                y: 50
                text: root.usbPresent
                      ? "usb0 " + (root.usbOperstate === "unknown"
                                   ? (root.piReachable ? "up" : "present")
                                   : root.usbOperstate)
                      : "usb0 absent"
                font.pixelSize: 26
                textBold: true
                color: root.usbPresent ? "#FFFFFF" : "#FFB300"
            }
            QText {
                x: 24
                y: 86
                text: "Pi reachable: " + (root.piReachable ? "yes" : "no")
                font.pixelSize: 20
                color: root.piReachable ? "#4CAF50" : "#B0B0B0"
            }
            QText {
                x: 300
                y: 86
                text: "Fallback: " + (root.cellularFallback ? "armed" : "not present")
                font.pixelSize: 20
                color: root.cellularFallback ? "#4CAF50" : "#FFB300"
            }
            QText {
                x: 24
                y: 122
                width: 520
                text: root.message
                font.pixelSize: 18
                color: root.actionError.length > 0 ? "#D97A6A" : "#B0B0B0"
                wrapMode: Text.WordWrap
            }
        }

        // Card 2 left: DNS
        Rectangle {
            x: 0
            y: 246
            width: 570
            height: 120
            radius: 14
            color: "#1B1B1B"
            border.color: "#333333"
            border.width: 1
            QText {
                x: 24
                y: 12
                text: "DNS"
                font.pixelSize: 25
                color: "#9A9A9A"
            }
            QText {
                x: 24
                y: 46
                text: "Pi first, public resolvers as fallbacks"
                font.pixelSize: 18
                color: "#B0B0B0"
            }
            QText {
                objectName: "netbridgeDnsList"
                x: 24
                y: 76
                width: 522
                text: root.dnsLabel()
                font.pixelSize: 22
                color: root.dnsManaged ? "#4CAF50" : "#FFB300"
                elide: Text.ElideRight
            }
        }

        // Card 2 right: recovery storage monitor
        Rectangle {
            x: 610
            y: 246
            width: 570
            height: 120
            radius: 14
            color: "#1B1B1B"
            border.color: "#333333"
            border.width: 1
            QText {
                x: 24
                y: 12
                text: "Recovery / USB storage"
                font.pixelSize: 25
                color: "#9A9A9A"
            }
            QText {
                objectName: "netbridgeStorageText"
                x: 24
                y: 48
                text: root.storageMounted
                      ? ("Mounted " + root.storageSource + "  \u00b7  " + root.storageFstype)
                      : "No USB storage mounted"
                font.pixelSize: 21
                color: root.storageMounted ? "#4CAF50" : "#B0B0B0"
            }
            QText {
                x: 24
                y: 80
                width: 522
                text: root.storageMounted
                      ? root.storageMount
                      : "Arm recovery payloads on the Pi with opi-recovery."
                font.pixelSize: 17
                color: "#7A7A7A"
                elide: Text.ElideMiddle
            }
        }

        // Notes / errors
        Rectangle {
            x: 0
            y: 378
            width: 1180
            height: 88
            radius: 14
            color: "#141414"
            border.color: "#2C2C2C"
            border.width: 1
            QText {
                x: 24
                y: 12
                width: 1132
                text: "Pi Netbridge routes internet and DNS through the Orange Pi USB gadget while keeping cellular fallback and BlueLink host routes. USB-SSH to the car stays on port 2225."
                font.pixelSize: 18
                color: "#B0B0B0"
                wrapMode: Text.WordWrap
            }
            QText {
                x: 24
                y: 56
                text: root.actionError.length > 0 ? root.actionError
                      : (!root.serviceOk ? "Waiting for netbridge-daemon on loopback\u2026"
                         : (root.bridgeEnabled ? "Route and DNS are reconciled every 2 s."
                            : "Pi Netbridge is off; cellular default and DNS are restored."))
                font.pixelSize: 17
                color: root.actionError.length > 0 ? "#D97A6A" : "#7A7A7A"
            }
        }
    }
}
