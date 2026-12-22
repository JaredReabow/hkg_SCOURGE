// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Networking SSH component page. It only reads status and posts to the
// installed wifi core daemon on loopback; the core remains the sole writer of
// radio, firewall and dropbear state.
import QtQuick 2.2
import "../../../component/common"
import "../../../component/scourge-packages/wifi"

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

    property int httpPort: 0
    readonly property string daemonBase: "http://127.0.0.1:" + root.httpPort
    property bool serviceOk: false
    property bool observationsFresh: false
    property bool wlanOn: false
    property string mode: "off"
    property string ip: ""
    property bool apActive: false
    property bool sshActive: false
    property bool sshEnabled: false
    property int sshPort: 0
    // Resolve the account that owns the core wifi home instead of assuming a
    // branch-specific login name.
    property string sshUser: "wifi"
    property bool sshPortFallback: false
    property bool sshFwOpen: false
    property bool sshUsbFwOpen: false
    property bool vendorSsh22: false
    property int secureConsole: -1
    property bool debugConsole: false
    property string daemonMessage: ""
    property double statusUpdatedAt: 0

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
            xhr.open("GET", "file:///rw_data/wifi/ports.json", false)
            xhr.send()
            if (xhr.status === 0 || xhr.status === 200) {
                var p = JSON.parse(xhr.responseText)
                if (typeof p.http === "number" && p.http > 0) root.httpPort = p.http
                if (typeof p.ssh === "number" && p.ssh > 0) root.sshPort = p.ssh
            }
        } catch (e) {
            console.log("[NetworkingSsh] ports.json unavailable: " + e)
        }
    }

    function loadAccount() {
        var xhr = new XMLHttpRequest()
        try {
            xhr.open("GET", "file:///etc/passwd", false)
            xhr.send()
            if (xhr.status === 0 || xhr.status === 200) {
                var lines = xhr.responseText.split("\n")
                for (var i = 0; i < lines.length; i++) {
                    var fields = lines[i].split(":")
                    if (fields.length >= 6 && fields[0].length > 0
                            && fields[5] === "/rw_data/wifi/home") {
                        root.sshUser = fields[0]
                        break
                    }
                }
            }
        } catch (e) {
            console.log("[NetworkingSsh] passwd unavailable: " + e)
        }
    }

    function applyStatus(d) {
        if (d.app !== "wifi" || d.backend !== "static_supplicant")
            throw new Error("Not a WiFi status response")
        var upd = (typeof d.updated_ms === "number") ? d.updated_ms : 0
        serviceOk = upd > 0 && (Date.now() - upd) < 8000
        statusUpdatedAt = upd
        observationsFresh = d.observations_fresh === true
        mode = d.mode
        wlanOn = d.wlan_on
        ip = d.ip
        apActive = d.ap_active
        sshActive = d.ssh_active
        sshEnabled = d.ssh_enabled
        if (typeof d.ssh_port === "number" && d.ssh_port > 0)
            sshPort = d.ssh_port
        sshPortFallback = d.ssh_port_fallback === true
        sshFwOpen = d.ssh_fw_open === true
        sshUsbFwOpen = d.ssh_usb_fw_open === true
        vendorSsh22 = d.vendor_ssh_22 === true
        secureConsole = d.secure_console
        debugConsole = d.debug_console === true
        daemonMessage = d.message || ""
    }

    function refresh() {
        var fx = new XMLHttpRequest()
        fx.onreadystatechange = function() {
            if (fx.readyState !== XMLHttpRequest.DONE)
                return
            if (fx.status === 200 || fx.status === 0) {
                try {
                    applyStatus(JSON.parse(fx.responseText))
                    if (serviceOk) return
                } catch (e) {
                    // fall through to HTTP
                }
            }
            var xhr = new XMLHttpRequest()
            xhr.onreadystatechange = function() {
                if (xhr.readyState !== XMLHttpRequest.DONE) return
                if (xhr.status === 200) {
                    try {
                        applyStatus(JSON.parse(xhr.responseText))
                    } catch (e) {
                        serviceOk = false
                    }
                } else {
                    serviceOk = false
                }
            }
            xhr.open("GET", daemonBase + "/status")
            xhr.send()
        }
        fx.open("GET", "file:///rw_data/wifi/status.json")
        fx.send()
    }

    function post(path) {
        if (!root.httpPort) return
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState === XMLHttpRequest.DONE)
                root.refresh()
        }
        xhr.open("POST", daemonBase + path)
        xhr.send()
    }

    function ipText() {
        if (ip && ip.length) return ip
        return apActive ? "10.42.0.1" : "--"
    }

    function sshCommand() {
        if (!sshPort) return "ssh " + root.sshUser + "@<head-unit-ip> (port pending)"
        return "ssh " + root.sshUser + "@" + ipText() + " -p " + sshPort
    }

    Component.onCompleted: {
        loadPorts()
        loadAccount()
    }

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

        Rectangle {
            x: 0
            y: 0
            width: 570
            height: 180
            radius: 14
            color: "#1B1B1B"
            border.color: "#333333"
            border.width: 1

            QText {
                x: 24
                y: 16
                text: "SSH server"
                font.pixelSize: 28
                color: "#9A9A9A"
            }
            QText {
                x: 24
                y: 56
                text: root.sshActive ? "Running" : "Stopped"
                font.pixelSize: 46
                textBold: true
                color: root.sshActive ? "#4CAF50" : "#FFFFFF"
            }
            QText {
                x: 24
                y: 116
                text: "Port " + root.sshPort + "  \u00b7  user " + root.sshUser + " (key-only)"
                font.pixelSize: 22
                color: "#B0B0B0"
            }
            QText {
                x: 24
                y: 146
                text: root.sshCommand()
                font.pixelSize: 21
                color: "#7A7A7A"
            }

            WifiSwitch {
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                checked: root.sshEnabled
                switchEnabled: root.serviceOk
                onToggled: root.post("/ssh?enabled=" + (root.sshEnabled ? "0" : "1") +
                                     "&port=" + root.sshPort)
            }
        }

        Rectangle {
            x: 610
            y: 0
            width: 570
            height: 180
            radius: 14
            color: "#1B1B1B"
            border.color: "#333333"
            border.width: 1

            QText {
                x: 24
                y: 16
                text: "Credentials"
                font.pixelSize: 28
                color: "#9A9A9A"
            }
            QText {
                x: 24
                y: 58
                text: "User: " + root.sshUser
                font.pixelSize: 24
                color: "#FFFFFF"
            }
            QText {
                x: 24
                y: 92
                text: "Auth: authorized_keys (key-only)"
                font.pixelSize: 24
                color: "#FFFFFF"
            }
            QText {
                x: 24
                y: 124
                width: 520
                text: "SSH is key-only. Import authorized_keys from the USB root; "
                      + "without a key dropbear refuses every login."
                font.pixelSize: 18
                color: "#FFB300"
                wrapMode: Text.WordWrap
            }
        }

        Row {
            x: 0
            y: 192
            spacing: 12

            WifiButton {
                width: 260
                label: "Import SSH keys"
                buttonEnabled: root.serviceOk
                onClicked: root.post("/ssh/import")
            }
            WifiButton {
                width: 220
                label: "Restart SSH"
                buttonEnabled: root.serviceOk
                onClicked: root.post("/ssh?enabled=1&port=" + root.sshPort)
            }
            WifiButton {
                width: 220
                label: "Stop SSH"
                buttonEnabled: root.serviceOk
                onClicked: root.post("/ssh?enabled=0&port=" + root.sshPort)
            }
        }

        Rectangle {
            x: 0
            y: 264
            width: 1180
            height: 186
            radius: 14
            color: "#1B1B1B"
            border.color: "#333333"
            border.width: 1

            QText {
                x: 24
                y: 10
                text: "Notes"
                font.pixelSize: 24
                color: "#9A9A9A"
            }
            QText {
                x: 24
                y: 42
                width: 1120
                text: "SSH is reachable over the head unit's WLAN; with the Pi ECM gadget "
                      + "it is also at 10.55.0.2 even when WiFi is Off. CarPlay AP uses "
                      + "10.42.0.1; in client mode use the IP shown on the Status tab. "
                      + "The configured port is opened on wlan0 and usb0. Dropbear is static."
                font.pixelSize: 18
                color: "#B0B0B0"
                wrapMode: Text.WordWrap
            }
            QText {
                x: 24
                y: 114
                width: 1120
                visible: root.sshPortFallback || root.vendorSsh22
                text: root.vendorSsh22
                      ? ("Port 22 is already in use (vendor/debug SSH). The app uses port " + root.sshPort + ".")
                      : ("The configured SSH port was busy. The app uses port " + root.sshPort + ".")
                font.pixelSize: 18
                color: "#FFB300"
                wrapMode: Text.WordWrap
            }
            QText {
                x: 24
                y: 138
                text: "Secure console: " + (root.debugConsole ? "debug (serial/root)" :
                      (root.secureConsole === 1 ? "secure" : "unknown"))
                font.pixelSize: 18
                color: root.debugConsole ? "#4CAF50" : "#7A7A7A"
            }
            QText {
                x: 24
                y: 158
                width: 1120
                text: "Authorized keys: " + (root.sshActive ? "loaded" : "not loaded")
                      + "   \u00b7   Firewall: "
                      + (!root.observationsFresh ? "checking"
                         : ((root.sshFwOpen || root.sshUsbFwOpen)
                            ? "open on port " + root.sshPort
                            : "rule missing"))
                font.pixelSize: 18
                color: (!root.observationsFresh ? "#7A7A7A"
                        : ((root.sshFwOpen || root.sshUsbFwOpen)
                           ? "#4CAF50" : "#FFB300"))
            }
        }

    }
}
