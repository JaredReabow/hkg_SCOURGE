// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0

Item {
    id: root
    width: parent ? parent.width : 1920
    height: 630
    visible: false
    focus: visible

    signal closed()

    // Can be overridden by the embedding host. The service must bind to
    // loopback; this page never contacts a remote host directly.
    property string serviceHost: "127.0.0.1"
    property int servicePort: 48767
    property string serviceBase: "http://" + serviceHost + ":" + servicePort
    property bool requested: false
    property bool loading: false
    property bool stale: true
    property bool hasResponse: false
    property string message: "Traffic feed has not been refreshed."
    property string sourceName: ""
    property string publishedAt: ""
    property double lastRequestAt: 0
    property int requestSerial: 0
    property string location: ""
    property bool autoLocation: true
    property bool locating: false
    property var gpsRequest: null
    property var incidents: []
    property int refreshMinimumMs: 10000
    readonly property string uiVersion: "0.3.3"

    readonly property string locationLabel: location === "london" ? "London" : location === "nsw" ? "NSW" : ""
    readonly property string defaultSource: location === "london" ? "Transport for London" : location === "nsw" ? "Transport for NSW Live Traffic" : ""

    onLocationChanged: {
        requestSerial++
        cancelRequest()
        incidents = []
        sourceName = defaultSource
        publishedAt = ""
        hasResponse = false
        stale = true
        lastRequestAt = 0
        message = "Traffic feed has not been refreshed."
    }

    function validLoopbackEndpoint() {
        return serviceHost === "127.0.0.1"
                && servicePort >= 1 && servicePort <= 65535
    }

    function open() {
        if (requested && visible) return
        requested = true
        visible = true
        refreshCurrentLocation(true)
    }

    function refreshCurrentLocation(force) {
        if (loading || locating) return
        if (autoLocation) refreshVehicleLocation(force)
        else refresh(force)
    }

    function refreshVehicleLocation(force) {
        if (!requested || !visible || !validLoopbackEndpoint()) {
            message = "Traffic service must use a valid loopback address and port."
            return
        }
        locating = true
        message = "Checking vehicle GPS…"
        var xhr = new XMLHttpRequest()
        gpsRequest = xhr
        xhr.open("GET", serviceBase + "/location")
        xhr.onreadystatechange = function() {
            // Cancelled replies can arrive after a manual choice or a close.
            if (xhr.readyState !== XMLHttpRequest.DONE || gpsRequest !== xhr) return
            gpsTimeoutTimer.stop()
            gpsRequest = null
            locating = false
            var region = ""
            var reason = "Vehicle GPS unavailable. Choose NSW or London manually."
            if (xhr.status === 200) {
                try {
                    var result = JSON.parse(xhr.responseText)
                    reason = safeText(result.message, reason, 140)
                    if (result.available === true && result.supported === true
                            && (result.region === "nsw" || result.region === "london"))
                        region = result.region
                } catch (e) {
                    reason = "Vehicle GPS response could not be read. Choose a region manually."
                }
            }
            location = region
            if (region) refresh(force)
            else message = reason
        }
        gpsTimeoutTimer.restart()
        xhr.send()
    }

    function cancelGPSRequest() {
        gpsTimeoutTimer.stop()
        var pending = gpsRequest
        gpsRequest = null
        locating = false
        if (pending) pending.abort()
    }

    function setManualRegion(region) {
        cancelGPSRequest()
        autoLocation = false
        location = region
        if (requested && visible) refresh(true)
    }

    function useVehicleGPS() {
        if (autoLocation && locating) return
        requestSerial++
        cancelRequest()
        autoLocation = true
        location = ""
        refreshVehicleLocation(true)
    }

    function close() {
        if (!requested && !visible) return
        requested = false
        visible = false
        requestSerial++
        cancelRequest()
        cancelGPSRequest()
        closed()
    }

    function cancelRequest() {
        timeoutTimer.stop()
        if (activeRequest) activeRequest.abort()
        activeRequest = null
        loading = false
    }

    onVisibleChanged: {
        if (visible && !requested) {
            requested = true
            refreshCurrentLocation(true)
        } else if (!visible && requested) {
            requested = false
            requestSerial++
            cancelRequest()
            cancelGPSRequest()
        }
    }

    function safeText(value, fallback, limit) {
        if (value === undefined || value === null) return fallback
        var s = String(value).replace(/[\r\n\t]+/g, " ")
        s = s.replace(/\s{2,}/g, " ").replace(/^\s+|\s+$/g, "")
        if (s.length > limit) s = s.substring(0, limit - 1) + "…"
        return s.length ? s : fallback
    }

    function validCoordinate(value, low, high) {
        return typeof value === "number" && isFinite(value)
                && value >= low && value <= high
    }

    function locationText(road, suburb) {
        return suburb ? road + " · " + suburb : road
    }

    function parseIncidents(payload) {
        if (!payload || Object.prototype.toString.call(payload.incidents) !== "[object Array]")
            throw new Error("The traffic service returned an invalid incident list.")

        var rows = []
        var london = location === "london"
        var limit = Math.min(payload.incidents.length, 100)
        for (var i = 0; i < limit; ++i) {
            var item = payload.incidents[i]
            if (!item || typeof item !== "object") continue
            rows.push({
                id: safeText(item.id, "Incident " + (i + 1), 48),
                category: safeText(item.category, "Traffic update", 48),
                title: safeText(item.title, "Traffic update", 140),
                road: safeText(item.road, "Road details unavailable", 100),
                suburb: safeText(item.suburb, "", 80),
                advice: safeText(item.advice, "Check official traffic information before travel.", 180),
                latitude: validCoordinate(item.latitude, london ? 51.25 : -45, london ? 51.75 : -9) ? item.latitude : null,
                longitude: validCoordinate(item.longitude, london ? -0.6 : 110, london ? 0.4 : 160) ? item.longitude : null
            })
        }
        return rows
    }

    function refresh(force) {
        if (loading || !location) return
        if (!validLoopbackEndpoint()) {
            stale = true
            message = "Traffic service must use a valid loopback address and port."
            return
        }
        var now = Date.now()
        if (!force && lastRequestAt > 0 && now - lastRequestAt < refreshMinimumMs) {
            message = "Please wait before refreshing again."
            return
        }

        requestSerial++
        var serial = requestSerial
        var xhr = new XMLHttpRequest()
        activeRequest = xhr
        loading = true
        message = "Refreshing " + locationLabel + " traffic incidents…"
        lastRequestAt = now

        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE || serial !== requestSerial) return
            timeoutTimer.stop()
            activeRequest = null
            loading = false

            if (xhr.status !== 200) {
                stale = true
                var unavailable = "Traffic feed unavailable. Showing any previous results as stale."
                try {
                    var failure = JSON.parse(xhr.responseText)
                    unavailable = safeText(failure.error, unavailable, 160)
                } catch (e) {}
                message = unavailable
                return
            }

            try {
                var payload = JSON.parse(xhr.responseText)
                var nextRows = parseIncidents(payload)
                var serverStale = payload.stale === true
                incidents = nextRows
                sourceName = safeText(payload.source, defaultSource, 90)
                publishedAt = safeText(payload.lastPublished, "Update time unavailable", 48)
                hasResponse = true
                stale = serverStale
                message = serverStale
                         ? "Feed data is stale. Check the source before relying on it."
                         : (nextRows.length ? nextRows.length + " " + locationLabel + " incidents" : "No open incidents reported.")
            } catch (e) {
                stale = true
                message = "Traffic service response could not be read."
            }
        }

        xhr.open("GET", serviceBase + "/incidents?location=" + encodeURIComponent(location))
        xhr.send()
        timeoutTimer.restart()
    }

    property var activeRequest: null

    Timer {
        id: timeoutTimer
        interval: 50000
        repeat: false
        onTriggered: {
            if (!root.loading || !root.activeRequest) return
            root.requestSerial++
            root.activeRequest.abort()
            root.activeRequest = null
            root.loading = false
            root.stale = true
            root.message = "Traffic request timed out. Showing any previous results as stale."
        }
    }

    Timer {
        id: gpsTimeoutTimer
        interval: 3000
        repeat: false
        onTriggered: {
            root.cancelGPSRequest()
            root.location = ""
            root.message = "Vehicle GPS timed out. Choose NSW or London manually."
        }
    }

    Timer {
        interval: 120000
        repeat: true
        running: root.requested && root.visible
        onTriggered: root.refreshCurrentLocation(false)
    }

    Rectangle { anchors.fill: parent; color: "#111216" }

    // Consume background presses so a tap on the traffic page does not fall
    // through to AppNavi. Child controls remain above this shield.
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
        id: body
        z: 2
        anchors.fill: parent
        anchors.margins: 20

        Rectangle {
            id: topBar
            x: 0; y: 0; width: parent.width; height: 76
            radius: 10; color: "#1C1D22"; border.color: "#343740"

            Text {
                x: 24; anchors.verticalCenter: parent.verticalCenter
                text: "SCOURGE  /  LIVE TRAFFIC"
                color: "#F5F6F8"; font.pixelSize: 27; font.bold: true
            }
            Text {
                anchors.left: gpsButton.right; anchors.leftMargin: 20
                anchors.right: refreshButton.left; anchors.rightMargin: 16
                anchors.verticalCenter: parent.verticalCenter
                text: root.message
                color: root.loading ? "#51B8E8" : root.stale ? "#E7B84C" : "#C7CBD2"
                font.pixelSize: 20; elide: Text.ElideRight
                textFormat: Text.PlainText
            }

            Row {
                id: locationButtons
                x: 400
                spacing: 8
                anchors.verticalCenter: parent.verticalCenter
                Repeater {
                    model: ["nsw", "london"]
                    Rectangle {
                        width: 105; height: 58; radius: 9
                        color: locationMouse.pressed ? "#294A60" : !root.autoLocation && root.location === modelData ? "#22394A" : "#292B31"
                        border.color: !root.autoLocation && root.location === modelData ? "#E7B84C" : "#686B74"
                        Text {
                            anchors.centerIn: parent
                            text: modelData === "london" ? "London" : "NSW"
                            color: "white"; font.pixelSize: 21
                        }
                        MouseArea {
                            id: locationMouse
                            anchors.fill: parent
                            Accessible.role: Accessible.Button
                            Accessible.name: modelData === "london" ? "London traffic" : "NSW traffic"
                            onClicked: root.setManualRegion(modelData)
                        }
                    }
                }
            }

            Rectangle {
                id: gpsButton
                width: 132; height: 58; radius: 9
                anchors.left: locationButtons.right; anchors.leftMargin: 8
                anchors.verticalCenter: parent.verticalCenter
                color: gpsMouse.pressed ? "#294A60" : root.autoLocation ? "#22394A" : "#292B31"
                border.color: root.autoLocation ? "#E7B84C" : "#686B74"
                Text { anchors.centerIn: parent; text: root.autoLocation ? "GPS Auto" : "Use GPS"; color: "white"; font.pixelSize: 19 }
                MouseArea {
                    id: gpsMouse
                    anchors.fill: parent
                    Accessible.role: Accessible.Button
                    Accessible.name: root.autoLocation ? "GPS automatic" : "Use vehicle GPS"
                    onClicked: root.useVehicleGPS()
                }
            }

            Rectangle {
                id: refreshButton
                width: 172; height: 58; radius: 9
                anchors.right: closeButton.left; anchors.rightMargin: 10
                anchors.verticalCenter: parent.verticalCenter
                color: refreshMouse.pressed ? "#294A60" : "#22394A"
                border.color: "#429AC7"
                Text { anchors.centerIn: parent; text: root.locating ? "Locating…" : root.loading ? "Refreshing…" : "Refresh"; color: "white"; font.pixelSize: 21; font.bold: true }
                MouseArea {
                    id: refreshMouse
                    anchors.fill: parent
                    enabled: !root.loading && !root.locating
                    Accessible.role: Accessible.Button
                    Accessible.name: "Refresh traffic"
                    onClicked: root.refreshCurrentLocation(false)
                }
            }
            Rectangle {
                id: closeButton
                width: 140; height: 58; radius: 9
                anchors.right: parent.right; anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                color: closeMouse.pressed ? "#383940" : "#292B31"
                border.color: "#686B74"
                Text { anchors.centerIn: parent; text: "Close"; color: "white"; font.pixelSize: 21; font.bold: true }
                MouseArea {
                    id: closeMouse
                    anchors.fill: parent
                    Accessible.role: Accessible.Button
                    Accessible.name: "Close traffic"
                    onClicked: root.close()
                }
            }
        }

        Rectangle {
            id: statusStrip
            x: 0; y: 88; width: parent.width; height: 52
            radius: 8
            color: root.stale ? "#30291B" : "#192D39"
            border.color: root.stale ? "#B58D3D" : "#2D7192"
            Text {
                x: 18; anchors.verticalCenter: parent.verticalCenter
                text: root.stale ? "STALE / UNAVAILABLE" : "PUBLIC FEED · CURRENT"
                color: root.stale ? "#F1C96F" : "#70C4E9"
                font.pixelSize: 17; font.bold: true
            }
            Text {
                x: 280; anchors.verticalCenter: parent.verticalCenter
                width: parent.width - 300
                text: root.hasResponse ? ((root.autoLocation ? "Vehicle GPS · " : "") + (root.location === "london" ? "Latest update: " : "Published: ") + root.publishedAt) : "No successful traffic response yet"
                color: "#D0D2D8"; font.pixelSize: 17; elide: Text.ElideRight
                textFormat: Text.PlainText
            }
        }

        Rectangle {
            id: progressTrack
            x: 0; y: 148; width: parent.width; height: 4
            color: "#282A30"; visible: root.loading
            Rectangle {
                id: progressBar
                width: parent.width * 0.36; height: parent.height
                color: "#E3B341"
                x: 0
                NumberAnimation on x {
                    from: 0
                    to: progressTrack.width - progressBar.width
                    duration: 1100
                    loops: Animation.Infinite
                    running: root.loading
                }
            }
        }

        GridView {
            id: incidentGrid
            x: 0; y: 160; width: parent.width; height: parent.height - 220
            clip: true
            cellWidth: Math.floor(width / 3)
            cellHeight: 205
            model: root.incidents
            delegate: Rectangle {
                width: incidentGrid.cellWidth - 12; height: incidentGrid.cellHeight - 12
                radius: 10; color: "#1C1D22"; border.color: "#393B42"
                Rectangle { x: 0; y: 14; width: 4; height: parent.height - 28; color: "#E3B341" }
                Text {
                    x: 18; y: 12; width: parent.width - 34; height: 24
                    text: modelData.category.toUpperCase()
                    color: "#E6BB55"; font.pixelSize: 15; font.bold: true
                    elide: Text.ElideRight; textFormat: Text.PlainText
                }
                Text {
                    x: 18; y: 38; width: parent.width - 36; height: 36
                    text: modelData.title
                    color: "#F5F6F8"; font.pixelSize: 21; font.bold: true
                    elide: Text.ElideRight; textFormat: Text.PlainText
                }
                Text {
                    x: 18; y: 76; width: parent.width - 36; height: 24
                    text: root.locationText(modelData.road, modelData.suburb)
                    color: "#B8BDC7"; font.pixelSize: 17
                    elide: Text.ElideRight; textFormat: Text.PlainText
                }
                Text {
                    x: 18; y: 106; width: parent.width - 36; height: 62
                    text: modelData.advice
                    color: "#D3D5DA"; font.pixelSize: 17
                    wrapMode: Text.WordWrap; maximumLineCount: 3
                    elide: Text.ElideRight; textFormat: Text.PlainText
                }
            }
        }

        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            y: 350; width: parent.width - 80; height: 80
            visible: !root.loading && root.incidents.length === 0
            text: root.hasResponse && !root.stale
                  ? "No open incidents are currently listed."
                  : "Traffic results are unavailable. Check your connection and refresh."
            color: root.stale ? "#E7B84C" : "#AEB4BF"
            font.pixelSize: 24; horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter; wrapMode: Text.WordWrap
        }

        Rectangle {
            id: footer
            x: 0; y: parent.height - 48; width: parent.width; height: 40
            color: "transparent"
            Text {
                anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter
                width: parent.width - 310; height: parent.height
                text: root.location ? "Source: " + root.sourceName + "  ·  " + root.locationLabel + " public incident feed" : "Feeds: Transport for NSW  ·  Transport for London"
                color: "#8F949E"; font.pixelSize: 15; elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter; textFormat: Text.PlainText
            }
            Text {
                anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter
                width: 290; height: parent.height
                text: "By github.com/JaredReabow"
                color: "#8F949E"; font.pixelSize: 15
                horizontalAlignment: Text.AlignRight
                verticalAlignment: Text.AlignVCenter; textFormat: Text.PlainText
            }
        }
    }
}
