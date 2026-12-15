// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// AIRPLAY_PLATFORM_PAGE (WIP; car validation pending)
// TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware 260128 (EU).
//
// Control-plane dependency: Start and Stop POST
//   {"id":"airplay","action":"start"|"stop","approve":true}
// to serviceUrl (default http://127.0.0.1:8094/service, the package
// manager's loopback route; it refuses a request without approve). The build
// script rewrites packageId for the owner-override bundle, which also selects
// its own config and /rw_data status path. The page reads the status port
// from that package config and never embeds it: statusUrl is a test stub
// override and stays empty on the unit, so status comes from
// httpBase + "/status". This page never calls systemctl. When the endpoint
// does not answer 200 it reports "Package manager control unavailable" and
// stays in Error instead of pretending the service changed state. A missing
// or unrecognised receiver state is never rendered as On.
import QtQuick 2.2
import "../../../component/common"
import HMIEVENTS 1.0

Item {
    id: root

    // Page contract. The Networking host shows this page as the AirPlay tab
    // when the airplay package is installed; the package registers no
    // standalone HomeScreen tile. `embedded` is set by the Networking host,
    // which then owns the tab strip, the title and the outer chrome.
    property int qmlGeneration: 1
    property string qmlBuild: "airplay-0.1.0"
    property var entry: null
    property var pageHost: null
    property bool embedded: false
    signal closeRequested()

    // The adapter owns the final geometry (y=90, height=630 on the stock
    // panel). These defaults only keep the page sane when hosted stand-alone.
    width: root.embedded && root.parent ? root.parent.width
           : (parent && parent.width > 0 ? parent.width : 1280)
    height: root.embedded && root.parent ? root.parent.height
            : (parent && parent.height > 0 ? parent.height : 630)
    clip: true

    signal goHome()

    // The adapter embeds this page for whichever package variant is installed.
    // The build script rewrites the default for airplay-owner-override.
    property string packageId: "airplay"
    // Rewritten by the owner-override build; each variant reads its own data.
    // Kept for the page contract/legacy overlay; this page only trusts live
    // HTTP status and never promotes this cached mirror.
    property string statusFile: "file:///rw_data/" + packageId + "/status.json"
    property string configFile: "file:///app/share/scourge/packages/" + packageId + "/airplay.json.example"
    property string httpBase: ""
    // statusUrl is a test/stub override only; the unit derives status from
    // the package config. serviceUrl is the manager's loopback /service.
    property string statusUrl: ""
    property string serviceUrl: "http://127.0.0.1:8094/service"
    property string configError: ""

    // ---- package-platform page contract ------------------------------
    property bool requested: false
    property bool atOtherApp: typeof AppHomeModel !== "undefined"
                               ? AppHomeModel.isAtOtherApp : false
    visible: root.pageHost ? true : (requested && !atOtherApp)
    focus: root.pageHost ? false : visible
    enabled: !(typeof AppHomeModel !== "undefined"
               && AppHomeModel.sysPopupShowing)

    // ---- receiver status (GET config-owned http_bind + /status) ---------
    property string phase: "off"            // off starting on streaming stopping error
    property string remoteState: "unknown"
    property bool videoActive: false
    property bool audioActive: false
    property int videoFrames: 0
    property int audioFrames: 0
    property string mdnsState: "unknown"
    property bool park: false
    property bool parkKnown: false
    property string policy: "park_only"
    property string remoteError: ""
    property string localError: ""
    property string failedAction: "refresh"
    property string statusSource: ""
    property bool statusOnline: false
    property bool stoppedByUs: false

    // ---- local action bookkeeping ------------------------------------
    property double phaseStartedAt: 0
    property bool refreshBusy: false
    property int actionSeq: 0
    property bool pendingStopForHome: false
    property bool goHomeEmitted: false
    property string confirmMode: ""         // "" | "start" | "stop"

    readonly property bool policyAlways: policy === "always"
    property bool policyOverrideAllowed: false
    property bool policyConfirm: false
    readonly property bool stopNeedsConfirm: videoActive || audioActive
                                             || remoteState === "streaming"
    readonly property bool canStart: phase !== "starting"
                                     && phase !== "on"
                                     && phase !== "streaming"
                                     && phase !== "stopping"
    readonly property bool canStop: phase !== "stopping"
    readonly property bool showRetry: phase === "error"

    // 1280 and 1920 both work; the 600 px floor is only a stand-alone guard.
    readonly property real contentWidth: Math.max(600, Math.min(width - 80, 1520))
    readonly property real contentHeight: Math.max(560, Math.min(height, 630))
    readonly property real contentX: (width - contentWidth) / 2
    readonly property real contentY: (height - contentHeight) / 2
    readonly property real actionWidth: Math.max(160,
        Math.min(280, (contentWidth - 44 * (showRetry ? 2 : 1))
                      / (showRetry ? 3 : 2)))

    // ---- page lifecycle ----------------------------------------------
    function loadConfig() {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            if (xhr.status !== 0 && xhr.status !== 200) {
                configError = "package config unavailable"
                return
            }
            try {
                var cfg = JSON.parse(xhr.responseText)
                var bind = cfg.http_bind
                if (typeof bind !== "string" || bind.length === 0) {
                    configError = "http_bind missing"
                    return
                }
                httpBase = "http://" + bind
                if (typeof cfg.data_dir === "string"
                        && cfg.data_dir.length > 0)
                    statusFile = "file://" + cfg.data_dir + "/status.json"
                configError = ""
                if (requested) refresh()
            } catch (e) {
                configError = "package config invalid"
            }
        }
        xhr.open("GET", root.configFile)
        xhr.send()
    }

    Component.onCompleted: loadConfig()

    function open() {
        requested = true
        confirmMode = ""
        goHomeEmitted = false
        // A stop confirmed before the page closed must not fire goHome again
        // when the page is reopened; a request still in flight carries its
        // own forHome flag through postService().
        pendingStopForHome = false
        refresh()
    }

    function close() {
        requested = false
        confirmMode = ""
    }

    function requestClose() {
        closeRequested()
        if (!root.pageHost)
            close()
    }

    onRequestedChanged: if (requested) refresh()

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonBackClicked: if (!root.pageHost) root.close()
        onIsAtOtherAppChanged: if (!root.pageHost && AppHomeModel.isAtOtherApp) root.close()
        onCurrentScreenChanged: if (!root.pageHost) root.close()
        onRequestHomeByPPChanged: if (!root.pageHost && AppHomeModel.requestHomeByPP) root.close()
    }

    function beep() {
        if (typeof QML_Handler !== "undefined"
                && typeof HMIEVENTS !== "undefined") {
            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
        }
    }

    // ---- state machine -----------------------------------------------
    function fail(message, action) {
        phase = "error"
        localError = message
        failedAction = action
        confirmMode = ""
        phaseStartedAt = 0
    }

    function remotePhase() {
        // "Streaming" needs media progress, not merely an opened child. A
        // pipeline that opened but has not decoded a frame is On/ready.
        if (remoteState === "streaming"
                || (videoActive && videoFrames > 0)
                || (audioActive && audioFrames > 0))
            return "streaming"
        if (remoteState === "off" || remoteState === "stopped"
                || remoteState === "inactive")
            return "off"
        if (remoteState === "starting")
            return "starting"
        if (remoteState === "stopping")
            return "stopping"
        // idle/ready/on are the daemon's confirmed waiting-for-client states.
        if (remoteState === "idle" || remoteState === "ready"
                || remoteState === "on")
            return "on"
        // No default On: an unrecognised value stays unconfirmed.
        return "unknown"
    }

    function applyStatus(text, source) {
        var data
        try {
            data = JSON.parse(text)
        } catch (error) {
            return false
        }
        if (!data || typeof data !== "object")
            return false
        // A status answer without a usable receiver state is not a
        // confirmation: do not mark the surface online and do not invent On.
        if (typeof data.state !== "string" || data.state === ""
                || data.state === "unknown")
            return false

        statusOnline = true
        statusSource = source
        remoteState = data.state
        videoActive = data.video_active === true
        audioActive = data.audio_active === true
        videoFrames = (typeof data.video_frames === "number")
                      ? data.video_frames : 0
        audioFrames = (typeof data.audio_frames === "number")
                      ? data.audio_frames : 0
        mdnsState = (data.mdns && typeof data.mdns.state === "string")
                    ? data.mdns.state : "unknown"
        policyOverrideAllowed = data.policy_override_allowed === true
        if (data.park && typeof data.park === "object") {
            park = data.park.park === true
            parkKnown = data.park.park_known === true
            policy = (typeof data.park.policy === "string"
                      && data.park.policy !== "")
                     ? data.park.policy : "park_only"
        } else {
            park = false
            parkKnown = false
            policy = (typeof data.video_policy === "string"
                      && data.video_policy !== "")
                     ? data.video_policy : "park_only"
        }
        remoteError = (typeof data.last_error === "string")
                      ? data.last_error : ""

        var next = remotePhase()
        if (phase === "starting") {
            if (remoteError !== "") {
                fail("Receiver error: " + remoteError, "start")
                return true
            }
            if (next === "streaming")
                phase = "streaming"
            else if (next === "on")
                phase = "on"
            // off/starting/stopping/unknown: keep the local 20 s bound.
            return true
        }
        if (phase === "stopping") {
            if (next === "off")
                finishStop()
            // Anything else means the receiver is still up; wait or time out.
            return true
        }

        if (remoteError !== "") {
            fail("Receiver error: " + remoteError, "refresh")
            return true
        }
        localError = ""
        if (next === "off") {
            phase = "off"
            stoppedByUs = true
        } else if (next === "starting") {
            phase = "starting"
            failedAction = "refresh"
            phaseStartedAt = Date.now()
        } else if (next === "stopping") {
            phase = "stopping"
            failedAction = "refresh"
            phaseStartedAt = Date.now()
        } else if (next === "streaming") {
            phase = "streaming"
        } else if (next === "on") {
            phase = "on"
        } else {
            // An unrecognised state stays unconfirmed; never render it On.
            phase = "unknown"
        }
        return true
    }

    function statusUnavailable() {
        statusOnline = false
        statusSource = ""
        // No status endpoint on a cold page is the expected Off state: the
        // receiver is not running. Do not turn "not started" into an error.
        if (phase === "off")
            return
        if (phase === "starting" || phase === "stopping")
            return
        if (phase === "error" && localError !== "")
            return
        fail("Receiver status unavailable", "refresh")
    }

    function checkTimeouts() {
        if (phaseStartedAt <= 0)
            return
        if (phase === "starting" && Date.now() - phaseStartedAt >= 20000)
            fail("Start timed out after 20 s", "start")
        else if (phase === "stopping" && Date.now() - phaseStartedAt >= 20000)
            fail("Stop timed out after 20 s", "stop")
    }

    function finishStop() {
        phase = "off"
        stoppedByUs = true
        localError = ""
        failedAction = "refresh"
        phaseStartedAt = 0
        if (pendingStopForHome)
            finishStopAndHome()
    }

    function finishStopAndHome() {
        if (goHomeEmitted)
            return
        goHomeEmitted = true
        root.goHome()
    }

    // ---- operations ---------------------------------------------------
    function requestStart() {
        if (!canStart)
            return
        beep()
        pendingStopForHome = false
        confirmMode = "start"
    }

    function requestStop() {
        if (!canStop)
            return
        beep()
        if (stopNeedsConfirm) {
            pendingStopForHome = true
            confirmMode = "stop"
        } else {
            beginStop(true)
        }
    }

    function beginStart() {
        if (phase === "starting" || phase === "on" || phase === "streaming"
                || phase === "stopping")
            return
        confirmMode = ""
        localError = ""
        failedAction = "start"
        pendingStopForHome = false
        goHomeEmitted = false
        phase = "starting"
        phaseStartedAt = Date.now()
        postService("start", false)
    }

    function beginStop(forHome) {
        confirmMode = ""
        localError = ""
        failedAction = "stop"
        pendingStopForHome = forHome
        if (forHome)
            goHomeEmitted = false
        phase = "stopping"
        phaseStartedAt = Date.now()
        postService("stop", forHome)
    }

    function confirmStart() {
        if (confirmMode === "start")
            beginStart()
    }

    function confirmStop() {
        if (confirmMode === "stop")
            beginStop(true)
    }

    function cancelConfirm() {
        confirmMode = ""
    }

    function retry() {
        if (failedAction === "start") {
            // Starting changes the CarPlay state, so ask again.
            confirmMode = "start"
        } else if (failedAction === "stop") {
            beginStop(pendingStopForHome)
        } else {
            refresh()
        }
    }

    function postService(action, forHome) {
        var seq = ++actionSeq
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            if (seq !== root.actionSeq)
                return
            if (xhr.status === 200) {
                if (action === "start" && root.phase === "starting") {
                    root.phaseStartedAt = Date.now()
                    root.refresh()
                } else if (action === "stop" && root.phase === "stopping") {
                    // The manager accepted the stop; wait for the status
                    // endpoint to disappear (or report off) before returning
                    // Home. A 200 is not proof the surface is gone.
                    root.refresh()
                }
            } else if (action === "start" && root.phase === "starting") {
                root.fail("Package manager control unavailable", "start")
            } else if (action === "stop" && root.phase === "stopping") {
                root.fail("Package manager control unavailable", "stop")
            }
        }
        xhr.open("POST", root.serviceUrl)
        xhr.setRequestHeader("Content-Type", "application/json")
        xhr.send('{"id":"' + root.packageId + '","action":"' + action
                 + '","approve":true}')
    }

    function setPolicy(value) {
        if (httpBase.length === 0) {
            fail("Package config unavailable", "refresh")
            return
        }
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            if (xhr.status === 200) {
                policy = value
                policyConfirm = false
                refresh()
            } else {
                fail("Policy update failed", "refresh")
            }
        }
        xhr.open("POST", root.httpBase + "/set?policy=" + value)
        xhr.send()
    }

    // ---- status polling ----------------------------------------------
    function refresh() {
        if (!requested || refreshBusy)
            return
        // statusUrl is the test/stub override. The shipped page leaves it
        // empty and reads the daemon on the config-owned http_bind.
        var url = statusUrl
        if (url.length === 0 && httpBase.length > 0)
            url = httpBase + "/status"
        if (url.length === 0) {
            statusUnavailable()
            return
        }
        refreshBusy = true

        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            // A live 200 is the only authority. A malformed answer (no
            // usable receiver state) is unavailable; it must never be
            // filled in from the one-poll-old status mirror.
            if (xhr.status === 200) {
                root.refreshBusy = false
                if (!root.applyStatus(xhr.responseText, "http"))
                    root.statusUnavailable()
                return
            }
            // A refused connection during stopping is the confirmation that
            // the receiver process is gone.
            if (root.phase === "stopping" && xhr.status === 0) {
                root.refreshBusy = false
                root.finishStop()
                return
            }
            // Only a live 200 is authority. A cached status.json mirror can be
            // one poll old and must never promote a cold page to On after stop
            // or reboot, so a non-200 answer is always unconfirmed status.
            root.refreshBusy = false
            root.statusUnavailable()
        }
        xhr.open("GET", url)
        xhr.send()
    }

    Timer {
        interval: 1000
        repeat: true
        running: root.requested && root.visible
        onTriggered: {
            root.checkTimeouts()
            root.refresh()
        }
    }

    // ---- display helpers ---------------------------------------------
    function stateText() {
        if (phase === "starting") return "Starting"
        if (phase === "on") return "On"
        if (phase === "streaming") return "Streaming"
        if (phase === "stopping") return "Stopping"
        if (phase === "error") return "Error"
        if (phase === "unknown") return "Unknown"
        return "Off"
    }

    function detailText() {
        if (phase === "off")
            return statusOnline ? "Receiver is stopped."
                                : "Receiver is not answering."
        if (phase === "starting") return "Waiting for the receiver to start."
        if (phase === "stopping") return "Waiting for the receiver to stop."
        if (phase === "error" || phase === "unknown")
            return "The receiver state is not confirmed."
        return "Video " + (videoActive ? "active" : "idle")
               + "   \u00b7   Audio " + (audioActive ? "active" : "idle")
               + "   \u00b7   Frames " + videoFrames + " / " + audioFrames
    }

    function parkText() {
        var p = parkKnown ? (park ? "parked" : "not parked") : "unknown"
        var src = statusOnline ? (statusSource === "file" ? "cached" : "live")
                               : "unavailable"
        return "mDNS " + mdnsState
               + "   \u00b7   Park " + p
               + "   \u00b7   Policy " + (policyAlways ? "always" : "park only")
               + "   \u00b7   Status " + src
    }

    function errorText() {
        if (configError !== "")
            return configError
        if (phase === "error" && localError !== "")
            return localError
        if (remoteError !== "")
            return "Receiver error: " + remoteError
        return ""
    }

    // ---- input shield + background -----------------------------------
    Rectangle {
        anchors.fill: parent
        color: "#05080b"
    }

    MouseArea {
        anchors.fill: parent
        z: 1
        visible: root.pageHost === null && !root.embedded
        preventStealing: true
        acceptedButtons: Qt.AllButtons
        onPressed: mouse.accepted = true
        onReleased: mouse.accepted = true
        onClicked: mouse.accepted = true
        onWheel: wheel.accepted = true
    }

    // ---- page content -------------------------------------------------
    Item {
        id: content
        x: root.contentX
        y: root.embedded ? 0 : root.contentY
        width: root.contentWidth
        height: root.embedded ? root.height : root.contentHeight
        z: 2

        QText {
            id: title
            x: 0
            y: 10
            visible: !root.embedded
            text: "AirPlay"
            font.pixelSize: 39
            textBold: true
            color: "#ffffff"
        }

        QText {
            anchors.right: parent.right
            anchors.verticalCenter: title.verticalCenter
            visible: !root.embedded
            text: "Experimental - car validation pending"
            font.pixelSize: 24
            color: "#a8b6c0"
        }

        QText {
            y: root.embedded ? 0 : 62
            width: parent.width
            text: "AirPlay may interrupt wireless CarPlay."
            font.pixelSize: root.embedded ? 24 : 33
            color: "#d5e2ea"
            elide: Text.ElideRight
        }

        // Reserved slot: the banner must not shift the whole page when the
        // packaged policy is "always". Embedded pages collapse it unless the
        // owner override banner is actually shown.
        Item {
            id: bannerSlot
            x: 0
            y: root.embedded ? (root.policyAlways ? 48 : 0) : 110
            width: parent.width
            height: root.embedded ? (root.policyAlways ? 64 : 0) : 64
            visible: !root.embedded || root.policyAlways

            Rectangle {
                anchors.fill: parent
                visible: root.policyAlways
                radius: 8
                color: "#8a5a1a"
                border.color: "#d5e2ea"
                border.width: 1

                QText {
                    x: 24
                    width: parent.width - 48
                    anchors.verticalCenter: parent.verticalCenter
                    text: "OWNER OVERRIDE - video continues while driving"
                    font.pixelSize: 33
                    textBold: true
                    color: "#ffffff"
                    elide: Text.ElideRight
                }
            }
        }

        Rectangle {
            id: statusPanel
            x: 0
            y: root.embedded ? (root.policyAlways ? 116 : 48) : 190
            width: parent.width
            height: 250
            radius: 10
            color: "#151b20"
            border.color: "#3a4650"
            border.width: 2

            QText {
                x: 36
                y: 24
                width: parent.width - 72
                text: root.stateText()
                font.pixelSize: 33
                textBold: true
                color: "#ffffff"
                elide: Text.ElideRight
            }

            QText {
                x: 36
                y: 74
                width: parent.width - 72
                text: root.detailText()
                font.pixelSize: 24
                color: "#d5e2ea"
                elide: Text.ElideRight
            }

            QText {
                x: 36
                y: 104
                width: parent.width - 72
                text: root.parkText()
                font.pixelSize: 24
                color: "#a8b6c0"
                elide: Text.ElideRight
            }

            QText {
                x: 36
                y: 138
                width: parent.width - 72
                text: root.errorText()
                visible: text !== ""
                font.pixelSize: 33
                color: "#d97a6a"
                wrapMode: Text.WordWrap
                maximumLineCount: 2
                elide: Text.ElideRight
            }

            Rectangle {
                id: policyButton
                visible: root.policyOverrideAllowed && root.errorText() === ""
                x: 36
                y: 188
                width: Math.min(parent.width - 72, 430)
                height: 44
                radius: 6
                color: root.policyAlways ? "#8a5a1a" : "#26313a"
                border.color: "#4d5d68"
                border.width: 1

                QText {
                    anchors.centerIn: parent
                    width: parent.width - 20
                    horizontalAlignment: Text.AlignHCenter
                    text: root.policyAlways
                          ? "Owner override ON - tap for park-only"
                          : (root.policyConfirm
                             ? "Tap again: allow while driving"
                             : "Allow while driving (owner override)")
                    font.pixelSize: 21
                    color: "#ffffff"
                    elide: Text.ElideRight
                }

                MouseArea {
                    anchors.fill: parent
                    onClicked: {
                        if (root.policyAlways) {
                            root.setPolicy("park_only")
                        } else if (root.policyConfirm) {
                            root.setPolicy("always")
                        } else {
                            root.policyConfirm = true
                        }
                    }
                }
            }
        }

        Row {
            x: 0
            y: root.embedded ? (root.policyAlways ? 376 : 310) : 466
            spacing: 44

            Rectangle {
                id: startButton
                width: root.actionWidth
                height: 78
                radius: 8
                color: startMouse.pressed && startButton.pressActive
                       ? "#3a4650" : "#2f6b4f"
                border.color: "#3a4650"
                border.width: 2
                opacity: root.canStart ? 1.0 : 0.45
                property bool pressActive: false

                QText {
                    anchors.centerIn: parent
                    text: "On, may interrupt CarPlay"
                    font.pixelSize: 21
                    color: "#ffffff"
                }

                MouseArea {
                    id: startMouse
                    anchors.fill: parent
                    enabled: root.canStart
                    onPressed: startButton.pressActive = true
                    onPositionChanged:
                        if (!containsMouse) startButton.pressActive = false
                    onReleased: {
                        if (startButton.pressActive && root.canStart) {
                            root.requestStart()
                        }
                        startButton.pressActive = false
                    }
                    onCanceled: startButton.pressActive = false
                }
            }

            Rectangle {
                id: stopButton
                width: root.actionWidth
                height: 78
                radius: 8
                color: stopMouse.pressed && stopButton.pressActive
                       ? "#3a4650" : "#151b20"
                border.color: "#3a4650"
                border.width: 2
                opacity: root.canStop ? 1.0 : 0.45
                property bool pressActive: false

                QText {
                    anchors.centerIn: parent
                    text: "Off"
                    font.pixelSize: 33
                    color: "#d5e2ea"
                }

                MouseArea {
                    id: stopMouse
                    anchors.fill: parent
                    enabled: root.canStop
                    onPressed: stopButton.pressActive = true
                    onPositionChanged:
                        if (!containsMouse) stopButton.pressActive = false
                    onReleased: {
                        if (stopButton.pressActive && root.canStop) {
                            root.requestStop()
                        }
                        stopButton.pressActive = false
                    }
                    onCanceled: stopButton.pressActive = false
                }
            }

            Rectangle {
                id: retryButton
                visible: root.showRetry
                width: root.actionWidth
                height: 78
                radius: 8
                color: retryMouse.pressed && retryButton.pressActive
                       ? "#3a4650" : "#151b20"
                border.color: "#d97a6a"
                border.width: 2
                property bool pressActive: false

                QText {
                    anchors.centerIn: parent
                    text: "Retry"
                    font.pixelSize: 33
                    color: "#d97a6a"
                }

                MouseArea {
                    id: retryMouse
                    anchors.fill: parent
                    onPressed: retryButton.pressActive = true
                    onPositionChanged:
                        if (!containsMouse) retryButton.pressActive = false
                    onReleased: {
                        if (retryButton.pressActive) {
                            root.beep()
                            root.retry()
                        }
                        retryButton.pressActive = false
                    }
                    onCanceled: retryButton.pressActive = false
                }
            }
        }

        QText {
            y: root.embedded ? (root.policyAlways ? 466 : 400) : 566
            width: parent.width
            text: "On the iPhone: Control Center > Screen Mirroring > IONIQ5 AirPlay."
            font.pixelSize: root.embedded ? 20 : 24
            color: "#a8b6c0"
            elide: Text.ElideRight
        }
    }

    // ---- confirmation card --------------------------------------------
    Rectangle {
        anchors.fill: parent
        z: 50
        visible: root.confirmMode !== ""
        color: "#05080b"
        opacity: 0.85
    }

    MouseArea {
        anchors.fill: parent
        z: 51
        visible: root.confirmMode !== ""
        onClicked: root.cancelConfirm()
    }

    Rectangle {
        id: confirmCard
        anchors.centerIn: parent
        z: 52
        visible: root.confirmMode !== ""
        width: Math.max(600, Math.min(820, root.width - 120))
        height: 320
        radius: 10
        color: "#151b20"
        border.color: "#3a4650"
        border.width: 2

        QText {
            x: 32
            y: 32
            width: parent.width - 64
            text: root.confirmMode === "start"
                  ? "Start AirPlay? It may interrupt wireless CarPlay."
                  : "Stop AirPlay and return Home?"
            font.pixelSize: 33
            color: "#ffffff"
            wrapMode: Text.WordWrap
            maximumLineCount: 3
            elide: Text.ElideRight
        }

        Rectangle {
            id: cancelButton
            x: 32
            y: parent.height - 110
            width: Math.floor((parent.width - 64 - 44) / 2)
            height: 78
            radius: 8
            color: cancelMouse.pressed && cancelButton.pressActive
                   ? "#3a4650" : "#151b20"
            border.color: "#3a4650"
            border.width: 2
            property bool pressActive: false

            QText {
                anchors.centerIn: parent
                text: "Cancel"
                font.pixelSize: 24
                color: "#d5e2ea"
            }

            MouseArea {
                id: cancelMouse
                anchors.fill: parent
                onPressed: cancelButton.pressActive = true
                onPositionChanged:
                    if (!containsMouse) cancelButton.pressActive = false
                onReleased: {
                    if (cancelButton.pressActive) {
                        root.beep()
                        root.cancelConfirm()
                    }
                    cancelButton.pressActive = false
                }
                onCanceled: cancelButton.pressActive = false
            }
        }

        Rectangle {
            id: confirmButton
            x: cancelButton.x + cancelButton.width + 44
            y: cancelButton.y
            width: cancelButton.width
            height: 78
            radius: 8
            color: confirmMouse.pressed && confirmButton.pressActive
                   ? "#3a4650" : "#2f6b4f"
            border.color: "#3a4650"
            border.width: 2
            property bool pressActive: false

            QText {
                anchors.centerIn: parent
                text: root.confirmMode === "start"
                      ? "On, may interrupt CarPlay" : "Off"
                font.pixelSize: 24
                color: "#ffffff"
            }

            MouseArea {
                id: confirmMouse
                anchors.fill: parent
                onPressed: confirmButton.pressActive = true
                onPositionChanged:
                    if (!containsMouse) confirmButton.pressActive = false
                onReleased: {
                    if (confirmButton.pressActive) {
                        root.beep()
                        if (root.confirmMode === "start")
                            root.confirmStart()
                        else
                            root.confirmStop()
                    }
                    confirmButton.pressActive = false
                }
                onCanceled: confirmButton.pressActive = false
            }
        }
    }
}
