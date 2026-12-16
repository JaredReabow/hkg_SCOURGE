// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// AIRPLAY_PAYLOAD_260128_STATUS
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
    property bool serviceOk: false
    property string state: "unknown"
    property string mdnsState: "unknown"
    property bool videoActive: false
    property bool audioActive: false
    property int videoFrames: 0
    property string lastError: ""
    property int retries: 0

    visible: requested && !atOtherApp
    focus: visible
    enabled: !(typeof AppHomeModel !== "undefined" && AppHomeModel.sysPopupShowing)

    function open() {
        requested = true
        refresh()
    }
    function close() {
        requested = false
    }

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonBackClicked: root.close()
        onIsAtOtherAppChanged: if (AppHomeModel.isAtOtherApp) root.close()
        onCurrentScreenChanged: root.close()
        onRequestHomeByPPChanged: if (AppHomeModel.requestHomeByPP) root.close()
    }

    function applyStatus(text) {
        try {
            var data = JSON.parse(text)
            serviceOk = true
            state = data.state || "unknown"
            videoActive = data.video_active === true
            audioActive = data.audio_active === true
            videoFrames = data.video_frames || 0
            lastError = data.last_error || ""
            if (data.mdns && data.mdns.state) mdnsState = data.mdns.state
            retries = 0
        } catch (error) {
            serviceOk = false
            lastError = "cannot parse receiver status"
        }
    }

    function refresh() {
        if (!requested) return
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status === 200) {
                applyStatus(xhr.responseText)
                return
            }
            // Fallback to the daemon's file mirror, exactly like Battery/WiFi.
            var file = new XMLHttpRequest()
            file.onreadystatechange = function() {
                if (file.readyState !== XMLHttpRequest.DONE) return
                if (file.status === 200 || file.status === 0) {
                    applyStatus(file.responseText)
                } else {
                    serviceOk = false
                    retries++
                }
            }
            file.open("GET", "file:///rw_data/airplay/status.json")
            file.send()
        }
        xhr.open("GET", "http://127.0.0.1:8096/status")
        xhr.send()
    }

    Timer {
        interval: 1000
        repeat: true
        running: root.requested && root.visible
        triggeredOnStart: true
        onTriggered: root.refresh()
    }

    Rectangle {
        anchors.fill: parent
        color: "#05080b"
        opacity: 0.94
    }

    Rectangle {
        id: panel
        anchors.centerIn: parent
        width: Math.min(parent.width - 160, 1280)
        height: Math.min(parent.height - 80, 480)
        radius: 10
        color: "#151b20"
        border.color: "#3a4650"
        border.width: 2

        QText {
            id: title
            x: 44
            y: 30
            text: "AirPlay"
            font.pixelSize: ConstantModel.FONT_SIZE_39
            color: "#ffffff"
        }

        QText {
            anchors.left: title.right
            anchors.leftMargin: 24
            anchors.verticalCenter: title.verticalCenter
            text: "EXPERIMENTAL - CAR VALIDATION PENDING"
            font.pixelSize: 20
            color: "#e0a33a"
        }

        QText {
            id: stateLine
            x: 44
            y: 110
            text: root.serviceOk
                  ? (root.state === "streaming"
                     ? "Streaming" + (root.videoActive ? " video" : "") + (root.audioActive ? " audio" : "")
                     : "Ready - select IONIQ5 AirPlay on the iPhone")
                  : "Receiver status unavailable"
            font.pixelSize: 30
            color: root.serviceOk ? "#d5e2ea" : "#d97a6a"
        }

        QText {
            x: 44
            y: 170
            text: "Video: " + (root.videoActive ? "active" : "idle")
                  + "   Audio: " + (root.audioActive ? "active" : "idle")
                  + "   Video frames: " + root.videoFrames
            font.pixelSize: 22
            color: "#a8b6c0"
        }

        QText {
            x: 44
            y: 214
            text: "mDNS: " + root.mdnsState
            font.pixelSize: 22
            color: "#a8b6c0"
        }

        QText {
            x: 44
            y: 276
            width: panel.width - 88
            wrapMode: Text.WordWrap
            text: "On the iPhone: Control Center > Screen Mirroring > IONIQ5 AirPlay. Check local law and safety before using video while driving."
            font.pixelSize: 21
            color: "#a8b6c0"
        }

        QText {
            x: 44
            y: 370
            width: panel.width - 88
            wrapMode: Text.WordWrap
            text: root.lastError !== "" ? "Last error: " + root.lastError
                  : "Use the Networking AirPlay tab to Start or Stop the receiver."
            font.pixelSize: 21
            color: root.lastError !== "" ? "#d97a6a" : "#8fa0ab"
        }

        Rectangle {
            x: panel.width - 150
            y: 26
            width: 106
            height: 48
            radius: 6
            color: "#26313a"
            QText { anchors.centerIn: parent; text: "Back"; font.pixelSize: 24; color: "#ffffff" }
            MouseArea { anchors.fill: parent; onClicked: root.close() }
        }
    }

    Component.onCompleted: refresh()
}
