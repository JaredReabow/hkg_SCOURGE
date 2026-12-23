// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import Qt.labs.settings 1.0

Item {
    id: root
    width: parent !== null ? parent.width : 1920
    height: parent !== null ? parent.height : 630
    clip: true
    visible: false
    focus: visible

    signal closed()

    property string serviceHost: "127.0.0.1"
    property int servicePort: 48768
    property string serviceBase: "http://" + (serviceHost.indexOf(":") >= 0 ? "[" + serviceHost + "]" : serviceHost) + ":" + servicePort
    property bool requested: false
    property bool loading: false
    property bool stale: false
    property bool hasResponse: false
    property string message: "Weather has not been refreshed."
    property string sourceName: "Open-Meteo"
    property string fetchedAt: ""
    property double lastRequestAt: 0
    property int requestSerial: 0
    property int cityIndex: savedLocation.cityIndex >= 0 && savedLocation.cityIndex < cities.length ? savedLocation.cityIndex : 0
    property int refreshMinimumMs: 10000
    property bool firstHttpRetryUsed: false
    property bool retryPending: false
    property var activeRequest: null
    property var current: ({ temperatureC: null, humidityPct: null, weatherCode: null, windKmh: null, observationTime: "" })
    property var days: []
    readonly property string uiVersion: "0.2.3"

    // The selection survives closing the page and restarting Home. Keep the
    // setting as an index into the fixed public city list; invalid old values
    // fall back to Sydney rather than producing an undefined forecast request.
    Settings {
        id: savedLocation
        category: "scourge-weather"
        property int cityIndex: 0
        property bool useGPS: true
    }

    property var cities: [
        { name: "Sydney · AU", lat: -33.8688, lon: 151.2093 },
        { name: "Melbourne · AU", lat: -37.8136, lon: 144.9631 },
        { name: "Brisbane · AU", lat: -27.4698, lon: 153.0251 },
        { name: "Perth · AU", lat: -31.9505, lon: 115.8605 },
        { name: "Adelaide · AU", lat: -34.9285, lon: 138.6007 },
        { name: "Canberra · AU", lat: -35.2809, lon: 149.1300 },
        { name: "Hobart · AU", lat: -42.8821, lon: 147.3272 },
        { name: "Darwin · AU", lat: -12.4634, lon: 130.8456 },
        { name: "London · UK", lat: 51.5072, lon: -0.1276 },
        { name: "Manchester · UK", lat: 53.4808, lon: -2.2426 },
        { name: "New York · US", lat: 40.7128, lon: -74.0060 },
        { name: "Los Angeles · US", lat: 34.0522, lon: -118.2437 },
        { name: "Toronto · CA", lat: 43.6532, lon: -79.3832 },
        { name: "Vancouver · CA", lat: 49.2827, lon: -123.1207 },
        { name: "Berlin · DE", lat: 52.5200, lon: 13.4050 },
        { name: "Munich · DE", lat: 48.1351, lon: 11.5820 },
        { name: "Paris · FR", lat: 48.8566, lon: 2.3522 },
        { name: "Lyon · FR", lat: 45.7640, lon: 4.8357 }
    ]
    readonly property var selectedCity: cities[cityIndex]
    readonly property bool useGPS: savedLocation.useGPS
    readonly property string locationName: useGPS ? "Vehicle GPS" : selectedCity.name

    function validLoopbackEndpoint() {
        return (serviceHost === "127.0.0.1" || serviceHost === "localhost" || serviceHost === "::1")
                && servicePort >= 1 && servicePort <= 65535
    }
    function open() {
        if (requested && visible) return
        requested = true; visible = true; firstHttpRetryUsed = false; retryPending = false; retryTimer.stop(); refresh(true)
    }
    function close() {
        if (!requested && !visible) return
        requested = false; visible = false; requestSerial++; cancelRequest(); retryTimer.stop(); retryPending = false; closed()
    }
    function cancelRequest() {
        timeoutTimer.stop()
        if (activeRequest) activeRequest.abort()
        activeRequest = null; loading = false; retryPending = false; retryTimer.stop()
    }
    onVisibleChanged: {
        if (visible && !requested) { requested = true; refresh(true) }
        else if (!visible && requested) { requested = false; requestSerial++; cancelRequest() }
    }
    function safeText(value, fallback, limit) {
        if (value === undefined || value === null) return fallback
        var s = String(value).replace(/[\r\n\t]+/g, " ").replace(/\s{2,}/g, " ").replace(/^\s+|\s+$/g, "")
        if (s.length > limit) s = s.substring(0, limit - 1) + "…"
        return s.length ? s : fallback
    }
    function numberOrNull(value, low, high) {
        var n = Number(value)
        return value !== null && value !== undefined && isFinite(n) && n >= low && n <= high ? n : null
    }
    function parsePayload(payload) {
        if (!payload || !payload.current || Object.prototype.toString.call(payload.daily) !== "[object Array]")
            throw new Error("The weather service returned an invalid forecast.")
        var c = payload.current
        var parsedCurrent = {
            temperatureC: numberOrNull(c.temperatureC, -80, 70),
            humidityPct: numberOrNull(c.humidityPct, 0, 100),
            weatherCode: numberOrNull(c.weatherCode, 0, 99),
            windKmh: numberOrNull(c.windKmh, 0, 500),
            observationTime: safeText(c.observationTime, "Observation time unavailable", 48)
        }
        var parsedDays = []
        for (var i = 0; i < Math.min(payload.daily.length, 3); ++i) {
            var d = payload.daily[i]
            if (!d || typeof d !== "object") continue
            parsedDays.push({
                date: safeText(d.date, "Date unavailable", 20),
                minC: numberOrNull(d.minC, -80, 70),
                maxC: numberOrNull(d.maxC, -80, 70),
                rainChancePct: numberOrNull(d.rainChancePct, 0, 100)
            })
        }
        return { current: parsedCurrent, daily: parsedDays,
                 source: safeText(payload.source, "Open-Meteo", 64),
                 fetchedAt: safeText(payload.fetchedAt, "Fetch time unavailable", 48),
                 stale: payload.stale === true }
    }
    function refresh(force) {
        if (loading) return
        retryPending = false
        retryTimer.stop()
        if (!validLoopbackEndpoint()) { stale = true; message = "Weather service must use a valid loopback address and port."; return }
        var now = Date.now()
        if (!force && lastRequestAt > 0 && now - lastRequestAt < refreshMinimumMs) { message = "Please wait before refreshing again."; return }
        requestSerial++
        var serial = requestSerial
        var city = selectedCity
        var locationLabel = locationName
        var xhr = new XMLHttpRequest()
        activeRequest = xhr; loading = true; message = "Updating forecast for " + locationLabel + "…"; lastRequestAt = now
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE || serial !== requestSerial) return
            timeoutTimer.stop(); activeRequest = null; loading = false
            if (xhr.status !== 200) {
                stale = true
                if (root.useGPS && xhr.status === 503) {
                    // The backend reports a missing or stale fix separately from a feed error.
                    try {
                        if (JSON.parse(xhr.responseText).code === "gps_unavailable") {
                            message = "Vehicle GPS unavailable. Refresh or choose a city."
                            return
                        }
                    } catch (e) {}
                }
                try {
                    var errorPayload = JSON.parse(xhr.responseText)
                    if (errorPayload && errorPayload.stale === true && errorPayload.current
                            && Object.prototype.toString.call(errorPayload.daily) === "[object Array]"
                            && errorPayload.daily.length > 0) {
                        var staleResult = parsePayload(errorPayload)
                        current = staleResult.current; days = staleResult.daily; sourceName = staleResult.source
                        fetchedAt = staleResult.fetchedAt; hasResponse = true; stale = true
                        retryPending = false; retryTimer.stop()
                        message = "Weather refresh unavailable. Showing expired data."
                        return
                    }
                } catch (e) {}
                if (!firstHttpRetryUsed && root.requested && root.visible) {
                    firstHttpRetryUsed = true; retryPending = true
                    message = "Weather service not ready. Retrying once…"
                    retryTimer.restart()
                } else message = "Weather unavailable. Previous data, if shown, is stale."
                return
            }
            try {
                var result = parsePayload(JSON.parse(xhr.responseText))
                current = result.current; days = result.daily; sourceName = result.source
                fetchedAt = result.fetchedAt; hasResponse = true; stale = result.stale
                message = stale ? "Weather refresh unavailable. Showing expired data." : "Forecast updated for " + locationLabel + "."
            } catch (e) { stale = true; message = "Weather service response could not be read." }
        }
        var path = useGPS ? "/weather?location=gps"
                          : "/weather?lat=" + encodeURIComponent(city.lat.toFixed(4)) + "&lon=" + encodeURIComponent(city.lon.toFixed(4))
        xhr.open("GET", serviceBase + path)
        xhr.send(); timeoutTimer.restart()
    }
    function manualRefresh() {
        retryTimer.stop(); retryPending = false
        refresh(false)
    }
    function selectGPS() {
        if (useGPS) return
        savedLocation.useGPS = true
        reloadLocation()
    }
    function selectCity(index) {
        if (index < 0 || index >= cities.length || (!useGPS && index === cityIndex)) return
        savedLocation.cityIndex = index
        savedLocation.useGPS = false
        reloadLocation()
    }
    function reloadLocation() {
        requestSerial++
        cancelRequest()
        firstHttpRetryUsed = false
        hasResponse = false; current = ({ temperatureC: null, humidityPct: null, weatherCode: null, windKmh: null, observationTime: "" }); days = []
        stale = true
        refresh(true)
    }
    function condition(code) {
        if (code === null) return "Conditions unavailable"
        if (code === 0) return "Clear sky"
        if (code <= 3) return "Partly cloudy"
        if (code <= 48) return "Fog"
        if (code <= 67) return "Rain"
        if (code <= 77) return "Snow"
        if (code <= 82) return "Showers"
        if (code <= 86) return "Snow showers"
        if (code <= 99) return "Thunderstorms"
        return "Conditions unavailable"
    }
    function metric(value, suffix) { return value === null ? "—" : Math.round(value) + suffix }

    Timer {
        id: timeoutTimer; interval: 50000; repeat: false
        onTriggered: {
            if (!root.loading || !root.activeRequest) return
            root.requestSerial++; root.activeRequest.abort(); root.activeRequest = null
            root.loading = false; root.stale = true; root.message = "Weather request timed out. Previous data, if shown, is stale."
        }
    }
    Timer { id: retryTimer; interval: 1200; repeat: false; onTriggered: root.refresh(true) }
    Timer { interval: 600000; repeat: true; running: root.requested && root.visible; onTriggered: root.refresh(false) }

    Rectangle { anchors.fill: parent; color: "#111216" }
    MouseArea { anchors.fill: parent; z: 1; preventStealing: true; acceptedButtons: Qt.AllButtons; onPressed: mouse.accepted = true; onReleased: mouse.accepted = true; onClicked: mouse.accepted = true }

    Item {
        id: body; z: 2; anchors.fill: parent; anchors.margins: 16
        Rectangle {
            id: topBar; x: 0; y: 0; width: parent.width; height: 64; radius: 10; color: "#1C1D22"; border.color: "#343740"
            Text { x: 24; anchors.verticalCenter: parent.verticalCenter; text: "SCOURGE  /  WEATHER"; color: "#F5F6F8"; font.pixelSize: 27; font.bold: true }
            Text { x: 410; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 900; text: root.loading ? "Updating public forecast…" : root.message; color: root.loading || root.retryPending ? "#51B8E8" : root.stale ? "#E7B84C" : "#C7CBD2"; font.pixelSize: 20; elide: Text.ElideRight }
            Rectangle {
                width: 230; height: 52; radius: 9; anchors.right: refreshButton.left; anchors.rightMargin: 8; anchors.verticalCenter: parent.verticalCenter
                color: selectMouse.pressed ? "#294A60" : "#22394A"; border.color: "#429AC7"
                Text { anchors.centerIn: parent; text: root.locationName + "  v"; color: "white"; font.pixelSize: 18; font.bold: true }
                MouseArea { id: selectMouse; anchors.fill: parent; onClicked: cityPopup.visible = !cityPopup.visible }
            }
            Rectangle {
                id: refreshButton; width: 140; height: 52; radius: 9; anchors.right: closeButton.left; anchors.rightMargin: 8; anchors.verticalCenter: parent.verticalCenter
                color: refreshMouse.pressed ? "#294A60" : "#22394A"; border.color: "#429AC7"
                Text { anchors.centerIn: parent; text: root.loading ? "Refreshing…" : "Refresh"; color: "white"; font.pixelSize: 21; font.bold: true }
                MouseArea { id: refreshMouse; anchors.fill: parent; enabled: !root.loading && !root.retryPending; onClicked: root.manualRefresh() }
            }
            Rectangle {
                id: closeButton; width: 110; height: 52; radius: 9; anchors.right: parent.right; anchors.rightMargin: 10; anchors.verticalCenter: parent.verticalCenter
                color: closeMouse.pressed ? "#383940" : "#292B31"; border.color: "#686B74"
                Text { anchors.centerIn: parent; text: "Close"; color: "white"; font.pixelSize: 21; font.bold: true }
                MouseArea { id: closeMouse; anchors.fill: parent; onClicked: root.close() }
            }
        }
        Rectangle {
            id: cityPopup
            visible: false; z: 5; x: parent.width - 506; y: 68; width: 230
            readonly property int rowHeight: 52
            height: Math.max(0, Math.min(locationRows.height + 8, parent.height - y - 8))
            radius: 8; color: "#24262C"; border.color: "#429AC7"
            Flickable {
                id: locationList
                anchors.fill: parent; anchors.margins: 4
                clip: true
                contentWidth: width
                contentHeight: locationRows.height
                flickableDirection: Flickable.VerticalFlick
                boundsBehavior: Flickable.StopAtBounds
                Column {
                    id: locationRows
                    width: locationList.width - 6
                    Rectangle {
                        width: locationRows.width; height: cityPopup.rowHeight; radius: 5
                        color: root.useGPS ? "#294A60" : gpsMouse.pressed ? "#383940" : "transparent"
                        Text { anchors.left: parent.left; anchors.leftMargin: 14; anchors.verticalCenter: parent.verticalCenter; text: "Vehicle GPS"; color: "#F5F6F8"; font.pixelSize: 18 }
                        MouseArea { id: gpsMouse; anchors.fill: parent; onClicked: { cityPopup.visible = false; root.selectGPS() } }
                    }
                    Repeater {
                        model: root.cities
                        delegate: Rectangle {
                            width: locationRows.width; height: cityPopup.rowHeight; radius: 5
                            color: !root.useGPS && root.cityIndex === index ? "#294A60" : cityMouse.pressed ? "#383940" : "transparent"
                            Text { anchors.left: parent.left; anchors.leftMargin: 14; anchors.verticalCenter: parent.verticalCenter; text: modelData.name; color: "#F5F6F8"; font.pixelSize: 18 }
                            MouseArea { id: cityMouse; anchors.fill: parent; onClicked: { cityPopup.visible = false; root.selectCity(index) } }
                        }
                    }
                }
            }
            // Show that more locations are available below the touch viewport.
            Rectangle {
                visible: locationList.contentHeight > locationList.height
                anchors.right: parent.right; anchors.rightMargin: 5
                y: locationList.y + locationList.height * locationList.visibleArea.yPosition
                width: 3; radius: 1.5
                height: locationList.height * locationList.visibleArea.heightRatio
                color: "#429AC7"
            }
        }
        Rectangle {
            id: statusStrip; x: 0; y: 72; width: parent.width; height: 42; radius: 8; color: root.loading || root.retryPending || root.hasResponse && !root.stale ? "#192D39" : "#30291B"; border.color: root.loading || root.retryPending || root.hasResponse && !root.stale ? "#2D7192" : "#B58D3D"
            Text { x: 18; anchors.verticalCenter: parent.verticalCenter; text: root.loading && !root.hasResponse || root.retryPending ? "LOADING FORECAST" : !root.hasResponse ? "NO CURRENT DATA" : root.stale ? "STALE / CHECK SOURCE" : "PUBLIC FORECAST · CURRENT"; color: root.loading || root.retryPending ? "#70C4E9" : root.stale || !root.hasResponse ? "#F1C96F" : "#70C4E9"; font.pixelSize: 16; font.bold: true }
            Text { x: 310; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 330; text: "Forecast: " + root.locationName + "   ·   " + (root.hasResponse ? "Fetched: " + root.fetchedAt : "No successful weather response yet"); color: "#D0D2D8"; font.pixelSize: 16; elide: Text.ElideRight }
        }
        Rectangle {
            id: progressTrack; x: 0; y: 118; width: parent.width; height: 3; color: "#282A30"; visible: root.loading || root.retryPending
            Rectangle { id: progressBar; width: parent.width * 0.36; height: parent.height; color: "#E3B341"
                NumberAnimation on x { from: 0; to: progressTrack.width - progressBar.width; duration: 1100; loops: Animation.Infinite; running: root.loading }
            }
        }
        Rectangle {
            id: currentCard; x: 0; y: 132; width: parent.width * 0.39; height: parent.height - 176; radius: 12; color: "#1C1D22"; border.color: "#393B42"
            Text { x: 28; y: 22; text: root.locationName; color: "#F5F6F8"; font.pixelSize: 31; font.bold: true }
            Text { x: 28; y: 64; text: "Current conditions"; color: "#9DA3AE"; font.pixelSize: 18 }
            Text { x: 30; y: 112; text: root.metric(root.current.temperatureC, "°C"); color: "#F5F6F8"; font.pixelSize: 90; font.bold: true }
            Text { x: 34; y: 220; text: root.condition(root.current.weatherCode); color: "#70C4E9"; font.pixelSize: 25; font.bold: true }
            Rectangle { x: 28; y: 264; width: parent.width - 56; height: 1; color: "#393B42" }
            Text { x: 32; y: 282; text: "HUMIDITY"; color: "#9DA3AE"; font.pixelSize: 15; font.bold: true }
            Text { x: 32; y: 306; text: root.metric(root.current.humidityPct, "%"); color: "#F5F6F8"; font.pixelSize: 26 }
            Text { x: 270; y: 282; text: "WIND"; color: "#9DA3AE"; font.pixelSize: 15; font.bold: true }
            Text { x: 270; y: 306; text: root.metric(root.current.windKmh, " km/h"); color: "#F5F6F8"; font.pixelSize: 26 }
            Text { x: 32; y: 350; width: parent.width - 64; text: "Observed: " + root.current.observationTime; color: "#9DA3AE"; font.pixelSize: 15; elide: Text.ElideRight }
            Text { x: 32; y: 378; width: parent.width - 64; height: 28; text: root.useGPS ? "Vehicle GPS forecast · approximate location" : "Selected city forecast"; color: "#E6BB55"; font.pixelSize: 14; wrapMode: Text.WordWrap; elide: Text.ElideRight }
        }
        Text { x: parent.width * 0.42; y: 132; text: "THREE-DAY FORECAST"; color: "#E6BB55"; font.pixelSize: 18; font.bold: true }
        Row {
            x: parent.width * 0.42; y: 164; width: parent.width * 0.58; height: parent.height - 210; spacing: 14
            Repeater {
                model: root.days
                delegate: Rectangle {
                    width: (parent.width - 28) / 3; height: parent.height; radius: 12; color: "#1C1D22"; border.color: "#393B42"
                    Rectangle { x: 0; y: 18; width: 4; height: parent.height - 36; color: "#429AC7" }
                    Text { x: 22; y: 20; width: parent.width - 44; text: modelData.date; color: "#F5F6F8"; font.pixelSize: 22; font.bold: true; elide: Text.ElideRight }
                    Text { x: 22; y: 72; text: root.metric(modelData.maxC, "°"); color: "#F5F6F8"; font.pixelSize: 46; font.bold: true }
                    Text { x: 24; y: 126; text: "HIGH"; color: "#9DA3AE"; font.pixelSize: 14; font.bold: true }
                    Text { x: 22; y: 164; text: root.metric(modelData.minC, "°"); color: "#70C4E9"; font.pixelSize: 32 }
                    Text { x: 24; y: 205; text: "LOW"; color: "#9DA3AE"; font.pixelSize: 14; font.bold: true }
                    Rectangle { x: 22; y: 246; width: parent.width - 44; height: 1; color: "#393B42" }
                    Text { x: 24; y: 265; text: "RAIN CHANCE"; color: "#9DA3AE"; font.pixelSize: 14; font.bold: true }
                    Text { x: 22; y: 292; text: root.metric(modelData.rainChancePct, "%"); color: "#E6BB55"; font.pixelSize: 28 }
                }
            }
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter; y: 310; width: parent.width - 120; height: 72
            visible: !root.loading && (!root.hasResponse || root.days.length === 0)
            text: !root.hasResponse ? "Weather results are unavailable. Check the service and refresh." : "Forecast details are incomplete. Refresh to try again."
            color: "#E7B84C"; font.pixelSize: 23; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; wrapMode: Text.WordWrap
        }
        Rectangle {
            id: footer; x: 0; y: parent.height - 26; width: parent.width; height: 22; color: "transparent"
            Text { anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 310; height: parent.height; text: "Source: Open-Meteo"; color: "#8F949E"; font.pixelSize: 15; elide: Text.ElideRight; verticalAlignment: Text.AlignVCenter; textFormat: Text.PlainText }
            Text { anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; width: 290; height: parent.height; text: "By github.com/JaredReabow"; color: "#8F949E"; font.pixelSize: 15; horizontalAlignment: Text.AlignRight; verticalAlignment: Text.AlignVCenter; textFormat: Text.PlainText }
        }
    }
}
