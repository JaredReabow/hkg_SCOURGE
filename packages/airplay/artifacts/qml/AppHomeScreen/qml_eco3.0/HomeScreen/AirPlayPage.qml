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
    property string policy: "park_only"
    property bool videoActive: false
    property bool audioActive: false
    property int videoFrames: 0
    property int audioFrames: 0
    property bool park: false
    property bool parkKnown: false
    property bool policyOverrideAllowed: false
    property string lastError: ""
    property bool confirmAlways: false
    property int retries: 0

    visible: requested && !atOtherApp
    focus: visible
    enabled: !(typeof AppHomeModel !== "undefined" && AppHomeModel.sysPopupShowing)

    function open() {
        requested = true
        confirmAlways = false
        refresh()
    }
    function close() {
        requested = false
        confirmAlways = false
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
            audioFrames = data.audio_frames || 0
            lastError = data.last_error || ""
            if (data.mdns && data.mdns.state) mdnsState = data.mdns.state
            policyOverrideAllowed = data.policy_override_allowed === true
            if (data.park) {
                park = data.park.park === true
                parkKnown = data.park.park_known === true
                policy = data.park.policy || "park_only"
            } else if (data.video_policy) {
                policy = data.video_policy
            }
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

    function setPolicy(value) {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status === 200) {
                policy = value
                confirmAlways = false
                refresh()
            } else {
                lastError = "policy update failed"
            }
        }
        xhr.open("POST", "http://127.0.0.1:8096/set?policy=" + value)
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
        height: Math.min(parent.height - 80, 560)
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
            y: 96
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
            y: 146
            text: "Mirror: " + (root.videoActive ? "active" : "idle")
                  + "   Audio: " + (root.audioActive ? "active" : "idle")
                  + "   Frames: " + root.videoFrames + "/" + root.audioFrames
            font.pixelSize: 22
            color: "#a8b6c0"
        }

        QText {
            x: 44
            y: 184
            text: "Park signal: " + (root.parkKnown ? (root.park ? "Park" : "not Park") : "unknown")
                  + "   mDNS: " + root.mdnsState
            font.pixelSize: 22
            color: "#a8b6c0"
        }

        QText {
            x: 44
            y: 234
            text: "Video policy"
            font.pixelSize: 24
            color: "#ffffff"
        }

        Rectangle {
            id: parkButton
            x: 44
            y: 270
            width: 260
            height: 58
            radius: 6
            color: root.policy === "park_only" ? "#2f6b4f" : "#26313a"
            border.color: "#4d5d68"
            QText {
                anchors.centerIn: parent
                text: "Park only"
                font.pixelSize: 24
                color: "#ffffff"
            }
            MouseArea {
                anchors.fill: parent
                onClicked: root.setPolicy("park_only")
            }
        }

        Rectangle {
            id: alwaysButton
            visible: root.policyOverrideAllowed
            x: 320
            y: 270
            width: 310
            height: 58
            radius: 6
            color: root.policy === "always" ? "#8a5a1a" : "#26313a"
            border.color: "#4d5d68"
            QText {
                anchors.centerIn: parent
                text: "Allow while driving"
                font.pixelSize: 24
                color: "#ffffff"
            }
            MouseArea {
                anchors.fill: parent
                onClicked: {
                    if (root.policy === "always") root.setPolicy("park_only")
                    else root.confirmAlways = true
                }
            }
        }

        QText {
            x: 44
            y: 342
            width: panel.width - 88
            wrapMode: Text.WordWrap
            text: root.policy === "always"
                  ? "Owner override active. The stock head unit keeps video off while driving; this setting bypasses that. Check local law and do not use it as a driver distraction."
                  : "Video is blocked unless the Battery daemon reports a fresh Park state. Unknown or stale status fails closed."
            font.pixelSize: 21
            color: root.policy === "always" ? "#f0b35a" : "#a8b6c0"
        }

        QText {
            x: 44
            y: 420
            width: panel.width - 88
            wrapMode: Text.WordWrap
            text: root.lastError !== "" ? "Last error: " + root.lastError
                  : "On the iPhone: Control Center > Screen Mirroring > IONIQ5 AirPlay."
            font.pixelSize: 21
            color: root.lastError !== "" ? "#d97a6a" : "#8fa0ab"
        }

        Rectangle {
            id: confirmPanel
            visible: root.confirmAlways
            anchors.fill: parent
            color: "#0b0f13"
            opacity: 0.98
            radius: 10
            QText {
                x: 44
                y: 60
                width: parent.width - 88
                wrapMode: Text.WordWrap
                text: "Allow AirPlay video while driving?"
                font.pixelSize: 34
                color: "#ffffff"
            }
            QText {
                x: 44
                y: 120
                width: parent.width - 88
                wrapMode: Text.WordWrap
                text: "The stock system locks video while the vehicle is moving. This is an explicit owner override; it can distract the driver and may be illegal where you drive."
                font.pixelSize: 24
                color: "#f0b35a"
            }
            Rectangle {
                x: 44
                y: 260
                width: 240
                height: 60
                radius: 6
                color: "#26313a"
                QText { anchors.centerIn: parent; text: "Cancel"; font.pixelSize: 24; color: "#ffffff" }
                MouseArea { anchors.fill: parent; onClicked: root.confirmAlways = false }
            }
            Rectangle {
                x: 304
                y: 260
                width: 300
                height: 60
                radius: 6
                color: "#8a3a1a"
                QText { anchors.centerIn: parent; text: "Confirm override"; font.pixelSize: 24; color: "#ffffff" }
                MouseArea { anchors.fill: parent; onClicked: root.setPolicy("always") }
            }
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
