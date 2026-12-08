// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SCOURGE_UI_PAYLOAD_V1
import QtQuick 2.0
import "../component/common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

Item {
    id: root
    width: AppHomeModel.isWideScr ? DEVICE_WIDTH : ConstantModel.SCREEN_WIDTH
    height: DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y

    signal goHome()

    property bool requested: false
    property bool atOtherApp: typeof AppHomeModel !== "undefined"
                               ? AppHomeModel.isAtOtherApp : false
    property bool homeMonitor: true
    property int homeSeq: 0
    property int tab: 0
    property string status: "Ready"
    property string baseUrl: "http://127.0.0.1:8094"
    property string termUrl: "http://127.0.0.1:8095"

    visible: requested && !atOtherApp
    focus: visible
    enabled: !(typeof AppHomeModel !== "undefined" && AppHomeModel.sysPopupShowing)

    function open() { requested = true; refreshAll() }
    function close() { requested = false; parkPopup = false; closeTerm() }

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonBackClicked: root.close()
        onIsAtOtherAppChanged: if (AppHomeModel.isAtOtherApp) root.close()
        onCurrentScreenChanged: root.close()
        onCurrentHomeAdvancedPageIdxChanged: root.close()
        onRequestHomeByPPChanged: if (AppHomeModel.requestHomeByPP) root.close()
    }
    onHomeSeqChanged: if (homeSeq > 0) close()
    onVisibleChanged: if (!visible) closeTerm()

    // ---- HTTP helpers -------------------------------------------------
    function apiGet(url, cb) {
        var x = new XMLHttpRequest()
        x.onreadystatechange = function() {
            if (x.readyState === XMLHttpRequest.DONE) cb(x.status, x.responseText)
        }
        x.open("GET", url)
        x.send()
    }
    function apiPost(url, body, cb) {
        var x = new XMLHttpRequest()
        x.onreadystatechange = function() {
            if (x.readyState === XMLHttpRequest.DONE) cb(x.status, x.responseText)
        }
        x.open("POST", url)
        x.setRequestHeader("Content-Type", "application/json")
        x.send(JSON.stringify(body))
    }
    function errorText(status, text) {
        try { var v = JSON.parse(text); return v.error || text }
        catch (e) { return "HTTP " + status + ": " + text }
    }

    // ---- packages -----------------------------------------------------
    ListModel { id: packages }
    property string selectedPackage: ""
    property bool selectedProtected: false
    property string planText: ""
    property string bundlePath: ""
    property string packageDetail: ""

    function refreshAll() { refreshPackages(); refreshConfig(); refreshLogs() }
    function refreshPackages() {
        apiGet(baseUrl + "/packages", function(code, text) {
            if (code !== 200) { root.status = errorText(code, text); return }
            var rows = JSON.parse(text)
            packages.clear()
            for (var i = 0; i < rows.length; i++) packages.append(rows[i])
            root.status = rows.length + " package(s)"
        })
    }
    function verifyPackage(id) {
        apiGet(baseUrl + "/status?id=" + encodeURIComponent(id), function(code, text) {
            if (code !== 200) { root.packageDetail = errorText(code, text); return }
            try {
                var v = JSON.parse(text)
                var lines = []
                var installed = v.installed
                lines.push(v.id + (installed ? "  " + installed.version : "  image-baked"))
                if (installed && installed.protected) {
                    lines.push("PROTECTED platform package — no uninstall")
                }
                if (installed && installed.micom && installed.micom.length > 0) {
                    lines.push("MICOM grants: " + installed.micom.join(", "))
                }
                var items = v.verify || []
                for (var i = 0; i < items.length; i++) {
                    lines.push(items[i].name + "  [" + items[i].status + "]  " + (items[i].detail || ""))
                }
                if (lines.length === 1) lines.push("no verification detail")
                root.selectedProtected = !!(installed && installed.protected) || v.id === "sigfree"
                root.packageDetail = lines.join("\n")
            } catch (e) {
                root.packageDetail = text
            }
        })
    }
    function removePackage(id) {
        apiPost(baseUrl + "/remove", {id: id, approve: true}, function(code, text) {
            root.status = code === 200 ? "removed " + id : errorText(code, text)
            refreshPackages()
        })
    }
    function planBundle() {
        if (!bundlePath) { root.status = "enter a bundle path"; return }
        apiGet(baseUrl + "/plan?bundle=" + encodeURIComponent(bundlePath) + "&allow_unsigned=1",
               function(code, text) {
            root.planText = code === 200 ? text : errorText(code, text)
        })
    }
    function applyBundle() {
        apiPost(baseUrl + "/apply",
                {bundle: bundlePath, approve: true, allow_unsigned: true},
                function(code, text) {
            root.planText = code === 200 ? text : errorText(code, text)
            refreshPackages()
        })
    }

    // ---- config / diagnostics -----------------------------------------
    property var config: ({package_mode: "permissioned", root_shell: true})
    property string probeText: ""
    function refreshConfig() {
        apiGet(baseUrl + "/config", function(code, text) {
            if (code === 200) root.config = JSON.parse(text)
        })
    }
    function setMode(mode) {
        apiPost(baseUrl + "/config", {package_mode: mode}, function(code, text) {
            if (code === 200) {
                root.config = JSON.parse(text)
                root.status = "package mode: " + mode
            } else root.status = errorText(code, text)
        })
    }
    function probeSmack() {
        apiGet(baseUrl + "/probe-smack", function(code, text) {
            root.probeText = code === 200 ? text : errorText(code, text)
        })
    }

    // ---- logs ---------------------------------------------------------
    property string logSource: "scourged"
    property string logLines: "200"
    property string logText: ""
    function refreshLogs() {
        apiGet(baseUrl + "/logs?source=" + encodeURIComponent(logSource) +
               "&lines=" + encodeURIComponent(logLines), function(code, text) {
            if (code !== 200) { logText = errorText(code, text); return }
            try {
                var v = JSON.parse(text)
                logText = (v.lines || []).join("\n")
            } catch (e) { logText = text }
        })
    }

    // ---- root terminal ------------------------------------------------
    property bool termOpen: false
    property bool termBusy: false
    property string termText: ""
    property string termNotice: "Owner root shell. Parked vehicle only. Commands run as root."
    property double termOffset: 0
    property string termInput: ""
    property bool parkPopup: false

    Timer {
        id: termPoll
        interval: 150
        repeat: true
        running: root.visible && root.tab === 2 && root.termOpen
        onTriggered: root.pollTerm()
    }
    function stripAnsi(s) {
        return s.replace(/\x1b\[[0-9;?]*[ -\/]*[@-~]/g, "")
    }
    function openTerm() {
        if (termBusy) return
        termBusy = true
        apiPost(termUrl + "/open", {park_confirmed: true}, function(code, text) {
            termBusy = false
            if (code === 200) {
                termOpen = true
                termText = ""
                termOffset = 0
                termNotice = "Root shell open. Close it when you leave this page."
            } else termNotice = errorText(code, text)
        })
    }
    function closeTerm() {
        if (!termOpen && !termBusy) return
        termOpen = false
        termBusy = false
        apiPost(termUrl + "/close", {}, function(code, text) {})
    }
    function pollTerm() {
        apiGet(termUrl + "/output?since=" + termOffset, function(code, text) {
            if (code !== 200) return
            try {
                var v = JSON.parse(text)
                if (v.data) termText = (termText + stripAnsi(v.data)).slice(-60000)
                termOffset = v.offset
                if (!v.open) termOpen = false
            } catch (e) {}
        })
    }
    function sendTerm(data) {
        if (!termOpen || !data) return
        apiPost(termUrl + "/input", {data: data}, function(code, text) {})
    }
    function sendLine() {
        if (!termInput) return
        sendTerm(termInput + "\n")
        termInput = ""
    }

    // ---- frame --------------------------------------------------------
    Rectangle { anchors.fill: parent; color: "#101418" }
    MouseArea {
        anchors.fill: parent
        z: 0
        acceptedButtons: Qt.AllButtons
        preventStealing: true
    }

    Item {
        id: content
        anchors.fill: parent
        z: 1

        Rectangle {
            id: header
            width: parent.width
            height: 90
            color: "#151b21"
            Text {
                x: 33
                anchors.verticalCenter: parent.verticalCenter
                text: "SCOURGE"
                color: "#f2f5f8"
                font.pixelSize: 42
                font.bold: true
            }
            Text {
                x: 260
                anchors.verticalCenter: parent.verticalCenter
                text: root.status
                color: "#9fb3c8"
                font.pixelSize: 24
            }
            Rectangle {
                visible: root.config.package_mode === "root"
                x: 600
                width: 260
                height: 48
                anchors.verticalCenter: parent.verticalCenter
                radius: 6
                color: "#4a2428"
                Text {
                    anchors.centerIn: parent
                    text: "ROOT PACKAGE MODE"
                    color: "#ffdede"
                    font.pixelSize: 21
                    font.bold: true
                }
            }
            Rectangle {
                width: 120
                height: 54
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                radius: 8
                color: closeArea.pressed ? "#2b3947" : "#1d2731"
                Text {
                    anchors.centerIn: parent
                    text: "Close"
                    color: "#e6edf5"
                    font.pixelSize: 27
                }
                MouseArea {
                    id: closeArea
                    anchors.fill: parent
                    onClicked: root.close()
                }
            }
        }

        Row {
            id: tabBar
            y: 90
            width: parent.width
            height: 60
            Repeater {
                model: ["Packages", "Logs", "Terminal", "Settings"]
                Rectangle {
                    width: content.width / 4
                    height: 60
                    color: root.tab === index ? "#24445c" : "#151b21"
                    Text {
                        anchors.centerIn: parent
                        text: modelData
                        color: root.tab === index ? "#ffffff" : "#9fb3c8"
                        font.pixelSize: 27
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: {
                            root.tab = index
                            if (index === 2) root.refreshPackages()
                            if (index === 0) root.refreshPackages()
                            if (index === 1) root.refreshLogs()
                        }
                    }
                }
            }
        }

        // --- Packages -------------------------------------------------
        Item {
            visible: root.tab === 0
            y: 150
            width: parent.width
            height: parent.height - 150
            ListView {
                id: pkgList
                objectName: "pkgList"
                x: 24
                y: 12
                width: 520
                height: parent.height - 24
                model: packages
                clip: true
                delegate: Rectangle {
                    width: pkgList.width
                    height: 92
                    color: root.selectedPackage === model.id ? "#24445c" : "#172029"
                    Text {
                        x: 18
                        y: 12
                        text: model.display_name || model.id
                        color: "#e6edf5"
                        font.pixelSize: 28
                    }
                    Text {
                        x: 18
                        y: 50
                        text: model.id + "  " + model.version + "  " + model.status +
                              (model.protected ? "  PROTECTED" : "")
                        color: "#9fb3c8"
                        font.pixelSize: 20
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: {
                            root.selectedPackage = model.id
                            root.verifyPackage(model.id)
                        }
                    }
                }
            }
            Rectangle {
                x: 560
                y: 12
                width: parent.width - 584
                height: parent.height - 24
                color: "#172029"
                Column {
                    x: 18
                    y: 12
                    width: parent.width - 36
                    spacing: 10

                    TextEdit {
                        width: parent.width
                        height: 110
                        readOnly: true
                        text: root.packageDetail.length > 0
                              ? root.packageDetail : "Select a package to verify it."
                        color: "#c7d5e3"
                        font.pixelSize: 21
                        font.family: "monospace"
                        wrapMode: TextEdit.WrapAnywhere
                        clip: true
                    }
                    Row {
                        spacing: 12
                        Rectangle {
                            width: 160; height: 52; radius: 8; color: "#1d2731"
                            Text { anchors.centerIn: parent; text: "Refresh"; color: "#e6edf5"; font.pixelSize: 24 }
                            MouseArea { anchors.fill: parent; onClicked: root.refreshPackages() }
                        }
                        Rectangle {
                            visible: root.selectedPackage.length > 0 && !root.selectedProtected
                            width: 160; height: 52; radius: 8; color: "#4a2428"
                            Text { anchors.centerIn: parent; text: "Remove"; color: "#ffe9e9"; font.pixelSize: 24 }
                            MouseArea { anchors.fill: parent; onClicked: root.removePackage(root.selectedPackage) }
                        }
                    }
                    Text {
                        text: "Install from a local bundle"
                        color: "#e6edf5"
                        font.pixelSize: 24
                    }
                    TextInput {
                        width: parent.width
                        height: 44
                        text: root.bundlePath
                        color: "#e6edf5"; font.pixelSize: 22
                        onTextChanged: root.bundlePath = text
                        clip: true
                    }
                    Row {
                        spacing: 12
                        Rectangle {
                            width: 120; height: 52; radius: 8; color: "#1d2731"
                            Text { anchors.centerIn: parent; text: "Plan"; color: "#e6edf5"; font.pixelSize: 24 }
                            MouseArea { anchors.fill: parent; onClicked: root.planBundle() }
                        }
                        Rectangle {
                            width: 120; height: 52; radius: 8; color: "#1f3a2b"
                            Text { anchors.centerIn: parent; text: "Apply"; color: "#dfffe9"; font.pixelSize: 24 }
                            MouseArea { anchors.fill: parent; onClicked: root.applyBundle() }
                        }
                    }
                    TextEdit {
                        width: parent.width
                        height: 84
                        readOnly: true
                        text: root.planText
                        color: "#b8c9da"
                        font.pixelSize: 17
                        font.family: "monospace"
                        wrapMode: TextEdit.WrapAnywhere
                        clip: true
                    }
                }
            }
        }

        // --- Logs -----------------------------------------------------
        Item {
            visible: root.tab === 1
            y: 150
            width: parent.width
            height: parent.height - 150
            TextInput {
                x: 24; y: 12; width: 340; height: 52
                text: root.logSource
                color: "#e6edf5"; font.pixelSize: 22
                onTextChanged: root.logSource = text
            }
            Rectangle {
                x: 380; y: 12; width: 120; height: 52; radius: 8; color: "#1d2731"
                Text { anchors.centerIn: parent; text: "Refresh"; color: "#e6edf5"; font.pixelSize: 24 }
                MouseArea { anchors.fill: parent; onClicked: root.refreshLogs() }
            }
            Text {
                x: 520; y: 22
                text: "bounded log tail (newest last)"
                color: "#9fb3c8"; font.pixelSize: 20
            }
            TextEdit {
                x: 24; y: 80
                width: parent.width - 48
                height: parent.height - 92
                readOnly: true
                text: root.logText
                color: "#c7d5e3"
                font.pixelSize: 18
                font.family: "monospace"
                wrapMode: TextEdit.WrapAnywhere
                onTextChanged: cursorPosition = length
            }
        }

        // --- Terminal -------------------------------------------------
        Item {
            visible: root.tab === 2
            y: 150
            width: parent.width
            height: parent.height - 150

            Rectangle {
                id: termGate
                visible: !root.termOpen
                x: 40; y: 20
                width: parent.width - 80
                height: 260
                color: "#241a1a"
                border.color: "#8a3a3a"
                border.width: 2
                Text {
                    x: 24; y: 20
                    width: parent.width - 48
                    text: root.termNotice
                    color: "#ffdede"
                    font.pixelSize: 27
                    wrapMode: Text.WordWrap
                }
                Text {
                    x: 24; y: 100
                    width: parent.width - 48
                    text: "The interactive shell is a local root path. It is available in both package-permission modes. " +
                          "Anyone with physical access to this screen can run commands. Commands are not logged by default."
                    color: "#e8c7c7"
                    font.pixelSize: 21
                    wrapMode: Text.WordWrap
                }
                Rectangle {
                    x: 24; y: 196
                    width: 300; height: 52
                    radius: 8
                    color: "#4a2428"
                    Text { anchors.centerIn: parent; text: "Open root shell"; color: "#ffe9e9"; font.pixelSize: 22 }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: root.parkPopup = true
                    }
                }
            }

            Rectangle {
                id: parkDialog
                visible: root.parkPopup
                anchors.fill: parent
                z: 50
                color: "#99000000"
                MouseArea { anchors.fill: parent; onClicked: {} }
                Rectangle {
                    width: 760
                    height: 300
                    anchors.centerIn: parent
                    radius: 10
                    color: "#1b232c"
                    border.color: "#8a5a2a"
                    border.width: 2
                    Text {
                        x: 30; y: 28
                        width: parent.width - 60
                        text: "Confirm the vehicle is parked"
                        color: "#ffffff"
                        font.pixelSize: 32
                        font.bold: true
                    }
                    Text {
                        x: 30; y: 86
                        width: parent.width - 60
                        text: "The root shell can run any command. Only open it while the vehicle is parked and off the road."
                        color: "#d7c7b8"
                        font.pixelSize: 22
                        wrapMode: Text.WordWrap
                    }
                    Rectangle {
                        x: 30; y: 196; width: 220; height: 60; radius: 8
                        color: "#1f3a2b"
                        Text { anchors.centerIn: parent; text: "Yes, parked"; color: "#dfffe9"; font.pixelSize: 24 }
                        MouseArea {
                            anchors.fill: parent
                            onClicked: { root.parkPopup = false; root.openTerm() }
                        }
                    }
                    Rectangle {
                        x: 274; y: 196; width: 180; height: 60; radius: 8
                        color: "#2b3947"
                        Text { anchors.centerIn: parent; text: "No"; color: "#e6edf5"; font.pixelSize: 24 }
                        MouseArea { anchors.fill: parent; onClicked: root.parkPopup = false }
                    }
                }
            }

            Column {
                visible: root.termOpen
                x: 24; y: 12
                width: parent.width - 48
                height: parent.height - 24
                spacing: 8
                Text {
                    text: "ROOT SHELL  |  " + root.termNotice
                    color: "#ffb4b4"; font.pixelSize: 20
                }
                TextEdit {
                    id: termView
                    width: parent.width
                    height: parent.height - 220
                    readOnly: true
                    text: root.termText
                    color: "#d7e3ee"
                    font.pixelSize: 19
                    font.family: "monospace"
                    wrapMode: TextEdit.WrapAnywhere
                    onTextChanged: cursorPosition = length
                }
                Rectangle {
                    width: parent.width
                    height: 52
                    color: "#172029"
                    TextInput {
                        id: termEntry
                        anchors.fill: parent
                        anchors.leftMargin: 12
                        anchors.rightMargin: 100
                        text: root.termInput
                        color: "#e6edf5"
                        font.pixelSize: 22
                        font.family: "monospace"
                        inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                        onTextChanged: root.termInput = text
                        onAccepted: root.sendLine()
                    }
                    Text {
                        anchors.right: parent.right
                        anchors.rightMargin: 18
                        anchors.verticalCenter: parent.verticalCenter
                        text: "Send \u23ce"
                        color: "#8fd3ff"; font.pixelSize: 21
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: termEntry.forceActiveFocus()
                    }
                    MouseArea {
                        anchors.right: parent.right
                        width: 110
                        height: parent.height
                        z: 1
                        onClicked: root.sendLine()
                    }
                }
                Flow {
                    width: parent.width
                    spacing: 4
                    Repeater {
                        model: ["Ctrl-C", "Tab", "Esc", "Up", "Down", "Left", "Right", "Back"]
                        Rectangle {
                            width: 88; height: 42; radius: 6; color: "#1d2731"
                            Text { anchors.centerIn: parent; text: modelData; color: "#e6edf5"; font.pixelSize: 18 }
                            MouseArea {
                                anchors.fill: parent
                                onClicked: {
                                    if (modelData === "Ctrl-C") root.sendTerm("\u0003")
                                    else if (modelData === "Tab") root.sendTerm("\t")
                                    else if (modelData === "Esc") root.sendTerm("\u001b")
                                    else if (modelData === "Up") root.sendTerm("\u001b[A")
                                    else if (modelData === "Down") root.sendTerm("\u001b[B")
                                    else if (modelData === "Left") root.sendTerm("\u001b[D")
                                    else if (modelData === "Right") root.sendTerm("\u001b[C")
                                    else root.sendTerm("\u007f")
                                }
                            }
                        }
                    }
                }
                Flow {
                    width: parent.width
                    spacing: 4
                    Repeater {
                        model: "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 ./-_".split("")
                        Rectangle {
                            width: modelData === " " ? 120 : 54
                            height: 42; radius: 6; color: "#172029"
                            Text { anchors.centerIn: parent; text: modelData === " " ? "space" : modelData; color: "#e6edf5"; font.pixelSize: 18 }
                            MouseArea {
                                anchors.fill: parent
                                onClicked: {
                                    root.termInput += modelData
                                    termEntry.text = root.termInput
                                }
                            }
                        }
                    }
                }
            }
        }

        // --- Settings -------------------------------------------------
        Item {
            visible: root.tab === 3
            y: 150
            width: parent.width
            height: parent.height - 150
            Text {
                x: 24; y: 16
                text: "Package execution mode"
                color: "#e6edf5"; font.pixelSize: 30
            }
            Text {
                x: 24; y: 60
                width: parent.width - 48
                text: "Permissioned enforces declared MICOM grants for managed package services. " +
                      "Root runs managed services as root and lifts grant enforcement. " +
                      "The interactive root shell is an owner path in both modes."
                color: "#9fb3c8"; font.pixelSize: 21
                wrapMode: Text.WordWrap
            }
            Rectangle {
                x: 24; y: 150; width: 420; height: 64; radius: 8
                color: root.config.package_mode === "root" ? "#4a2428" : "#1f3a2b"
                Text {
                    anchors.centerIn: parent
                    text: "Current: " + root.config.package_mode
                    color: "#ffffff"; font.pixelSize: 26
                }
            }
            Rectangle {
                x: 464; y: 150; width: 260; height: 64; radius: 8; color: "#1d2731"
                Text { anchors.centerIn: parent; text: "Set Permissioned"; color: "#e6edf5"; font.pixelSize: 22 }
                MouseArea { anchors.fill: parent; onClicked: root.setMode("permissioned") }
            }
            Rectangle {
                x: 740; y: 150; width: 220; height: 64; radius: 8; color: "#4a2428"
                Text { anchors.centerIn: parent; text: "Set Root"; color: "#ffe9e9"; font.pixelSize: 22 }
                MouseArea { anchors.fill: parent; onClicked: root.setMode("root") }
            }
            Text {
                x: 24; y: 250
                text: "Mode is persisted in /rw_data/scourge/config.json and survives reboot."
                color: "#9fb3c8"; font.pixelSize: 20
            }
            Text {
                x: 24; y: 320
                text: "DeSMACK diagnostics"
                color: "#e6edf5"; font.pixelSize: 28
            }
            Rectangle {
                x: 24; y: 360; width: 220; height: 54; radius: 8; color: "#1d2731"
                Text { anchors.centerIn: parent; text: "Run SMACK probe"; color: "#e6edf5"; font.pixelSize: 22 }
                MouseArea { anchors.fill: parent; onClicked: root.probeSmack() }
            }
            TextEdit {
                x: 24; y: 430
                width: parent.width - 48
                height: 180
                readOnly: true
                text: root.probeText
                color: "#c7d5e3"; font.pixelSize: 18
                font.family: "monospace"
                wrapMode: TextEdit.WrapAnywhere
            }
            Text {
                x: 24; y: 630
                text: "Root shell is enabled in SCOURGE settings. Use it only while parked."
                color: "#ffb4b4"; font.pixelSize: 20
            }
        }
    }
}
