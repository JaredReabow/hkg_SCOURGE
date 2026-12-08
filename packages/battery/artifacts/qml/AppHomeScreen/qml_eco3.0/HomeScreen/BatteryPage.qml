// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// BATTERY_PAYLOAD_260128
import QtQuick 2.0
import "../component"
import "../component/common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

Item {
    id: root
    width: AppHomeModel.isWideScr ? DEVICE_WIDTH : ConstantModel.SCREEN_WIDTH
    height: DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y

    signal goHome()

    // ---- foreground / home-key handling --------------------------------
    // The overlay must only be visible while the home screen itself is the
    // foreground app.  AppHomeModel.isAtOtherApp tracks the app-manager
    // foreground: when another app owns the Wayland surface, clicks would
    // fall through to it, so the overlay closes itself instead of trying to
    // raise the window (which QML cannot do here).
    property bool requested: false
    property bool atOtherApp: typeof AppHomeModel !== "undefined"
                               ? AppHomeModel.isAtOtherApp : false
    property int homeSeq: 0
    property string homeSource: "none"
    property int lastAppKey: -1
    property bool homeMonitor: false

    visible: requested && !atOtherApp
    focus: visible
    /* Stock rule: never fight a system popup for input (styleguide §4.6). */
    enabled: !(typeof AppHomeModel !== "undefined"
               && AppHomeModel.sysPopupShowing)

    function open() {
        requested = true
        refresh()
    }
    function close() {
        requested = false
    }

    // The steering-wheel Home/Star key is delivered through the app manager
    // (session-bus NotifyRequestHomeScreen / custom_key_value), never as a
    // QML key event.  The daemon tails the session bus and bumps home_seq;
    // any navigation event also closes the overlay.
    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonBackClicked: root.close()
        onIsAtOtherAppChanged: if (AppHomeModel.isAtOtherApp) root.close()
        onCurrentScreenChanged: root.close()
        onCurrentHomeAdvancedPageIdxChanged: root.close()
        onRequestHomeByPPChanged: if (AppHomeModel.requestHomeByPP) root.close()
    }
    onHomeSeqChanged: if (homeSeq > 0) close()

    // ---- daemon state (I-CAN) ----------------------------------------
    property bool serviceOk: false
    property string heaterState: "idle"
    property int precondRaw: 0
    property int battMin: 0
    property bool battValid: false
    property string battRaw: ""
    property string tempSource: ""
    property real daemonSocPct: 0
    property bool daemonSocValid: false
    property bool daemonReady: false
    property bool daemonUtility: false
    property bool dashOn: false
    property bool factoryNav: false
    property int retries: 0
    property int etaS: 0
    property string daemonMessage: ""

    // ---- charge door (daemon + QML gear) -----------------------------
    property bool daemonPark: false
    property bool daemonParkKnown: false
    property int daemonGear: -1
    property bool cable: false
    property bool cableKnown: false
    property bool charging: false
    property int doorState: 0
    property bool doorKnown: false
    property string doorSource: "unknown"
    property int doorWarn: 0
    property int doorOpt: 0
    property bool doorBusy: false
    property string doorMessage: ""
    property string doorBlockReason: ""
    property string lastTx: ""
    property string daemonVer: ""
    property int sendOk: 0
    property int sendFail: 0
    property int battCond: 0
    property bool battCondKnown: false
    property string gearRaw: ""
    property int gearB3: -1
    property int gearB4: -1
    property string smack: ""
    property string smackExpected: ""
    property bool smackOk: true
    property string smackSend: ""
    property string smackMonitor: ""
    property int battB2: 0
    property int battB4: 0
    property int battAgeMs: -1
    property int tempByte: 2
    property string micomName: ""
    property string micomPath: ""
    // ---- live log console + USB dump ---------------------------------
    readonly property bool showConsole: width >= 1700
    property string consoleSource: "daemon"
    property string dumpState: "idle"
    property string dumpMessage: ""
    property string dumpDir: ""
    readonly property bool dumpBusy: dumpState === "saving"

    // ---- optimistic preheat ------------------------------------------
    property string blockReason: ""
    property bool preheatPending: false
    property bool preheatRequested: false
    property double preheatRequestedAt: 0
    property int preheatRetries: 0
    property int rawGear: -1
    property string lastGearText: ""

    // ---- factory models ----------------------------------------------
    readonly property string liveGearText: {
        if (typeof AppNModeModel !== "undefined") {
            var g = AppNModeModel.gearPosRightTxtImg
            if (!g) g = AppNModeModel.gearPosLeftTxtImg
            if (g) return g
        }
        if (rawGear >= 0) {
            if (rawGear === 0) return "P"
            if (rawGear === 5) return "D"
            if (rawGear === 6) return "N"
            if (rawGear === 7) return "R"
        }
        if (daemonParkKnown) {
            if (daemonGear === 0) return "P"
            if (daemonGear === 5) return "D"
            if (daemonGear === 6) return "N"
            if (daemonGear === 7) return "R"
        }
        return ""
    }
    readonly property string gearText: liveGearText !== "" ? liveGearText : lastGearText
    onLiveGearTextChanged: if (liveGearText !== "") lastGearText = liveGearText
    readonly property bool gearKnown: gearText !== ""
    readonly property bool park: gearText === "P"

    readonly property bool ready: {
        if (typeof AppPHEVModel !== "undefined"
                && typeof AppPHEVModel.vcuEvReady !== "undefined")
            return AppPHEVModel.vcuEvReady === true
                   || AppPHEVModel.vcuEvReady === 1
        return daemonReady
    }
    readonly property bool utility: {
        if (typeof AppPHEVModel !== "undefined") return AppPHEVModel.utilityMode === 2
        return daemonUtility
    }
    readonly property real socPct: {
        if (typeof AppPHEVModel !== "undefined" && AppPHEVModel.batLevel >= 0)
            return AppPHEVModel.batLevel
        return daemonSocPct
    }
    readonly property bool socValid: {
        if (typeof AppPHEVModel !== "undefined" && AppPHEVModel.batLevel >= 0) return true
        return daemonSocValid
    }
    // Battery-care instantaneous power from the factory Electricity Use
    // model.  This is the useful heater indicator: heatBatteryPercent is a
    // rounded share of total electricity use, not heater strength, so 0% does
    // not mean the heater is off.
    readonly property real heatInstantW: {
        if (typeof AppPHEVModel === "undefined") return -1
        var h = AppPHEVModel.pwrInstantHeat
        var b = AppPHEVModel.pwrInstantBattery
        if ((h === undefined || h < 0) && (b === undefined || b < 0)) return -1
        return (h > 0 ? h : 0) + (b > 0 ? b : 0)
    }
    readonly property string heatInstantText: {
        if (heatInstantW < 0) return "\u2014"
        if (heatInstantW <= 0) return "0 W"
        return (heatInstantW / 1000).toFixed(2) + " kW"
    }
    // Preconditioning state comes from the daemon (0x2AD), never from the
    // rounded electricity-use share.
    readonly property bool heaterActive: heaterState === "preparing" || heaterState === "active"
    // The 10 s retry nudge is armed only while nothing proves the heater is
    // running: the daemon state, the timeout Stop affordance, or instant power.
    readonly property bool retryArmed: preheatRequested && !heaterActive
                                       && heatInstantW <= 0 && !blockReason
                                       && heaterState !== "timeout"
    readonly property bool preheatOn: preheatPending || preheatRequested
                                      || heaterActive || heaterState === "starting"
                                      || heaterState === "timeout"
    readonly property bool socLow: socValid && socPct < 20
    readonly property bool tempHigh: battValid && battMin >= 21
    // The gear/Park signal (0x036) is unreliable; only an observed cable
    // vetoes the charge door for now.
    readonly property bool doorAllowed: serviceOk && !(cableKnown && cable)
    readonly property bool doorOpen: doorKnown && doorState === 1

    readonly property string outsideTemp: {
        if (typeof appClimateModel !== "undefined" && appClimateModel.ambienTemp)
            return appClimateModel.ambienTemp
        return "--"
    }

    readonly property var warnings: {
        var w = []
        if (!ready)
            w.push("Put the car in READY (green light) before starting \u2014 the BMS refuses preconditioning otherwise.")
        if (utility)
            w.push("Utility mode is active.")
        if (socLow)
            w.push("Battery is below 20%.")
        if (tempHigh)
            w.push(preheatOn
                   ? "Battery is above 21\u00b0C \u2014 stopping is still allowed."
                   : "Start blocked: battery is above 21\u00b0C.")
        if (charging)
            w.push("Charging \u2014 Battery Care may be active; manual preconditioning may be refused.")
        if (blockReason)
            w.push("Preheat request blocked: " + blockReason + ".")
        if (doorBlockReason)
            w.push("Charge door blocked: " + doorBlockReason + ".")
        if (heaterState === "timeout")
            w.push("Preheating did not start. Retry or check the vehicle.")
        if (heaterState === "stopped_by_vehicle")
            w.push("Preheating stopped by the vehicle.")
        if (doorMessage === "no_response")
            w.push("Charge door did not respond. Check the door and retry.")
        if (doorMessage === "send_failed")
            w.push("Charge door command could not be sent.")
        return w
    }

    readonly property var warningsShown: {
        var w = warnings
        if (w.length <= 3)
            return w
        return [w[0], w[1], "+" + (w.length - 2) + " more warnings"]
    }

    Component.onCompleted: {
        if (liveGearText !== "")
            lastGearText = liveGearText
    }

    // ---- daemon I/O ---------------------------------------------------
    function applyStatus(d) {
        heaterState = d.state
        precondRaw = d.precond_raw
        // A timeout means the burst went out but the vehicle never confirmed
        // it. Keep the request so the switch stays On and a tap sends /stop
        // (a heater may be running without a visible 0x2AD). Clear it once
        // the daemon reports idle/stopped. Ignore a request younger than
        // 2 s: its POST may still be in flight.
        if ((d.state === "idle" || d.state === "stopped") && preheatRequested &&
            Date.now() - preheatRequestedAt > 2000) {
            preheatRequested = false
            preheatRetries = 0
        }
        battMin = d.batt_min_c
        battValid = d.batt_valid
        battRaw = d.batt_raw || ""
        tempSource = d.temp_source || ""
        daemonSocPct = d.soc_pct
        daemonSocValid = d.soc_valid
        daemonReady = d.ready
        daemonUtility = d.utility
        dashOn = d.dash
        factoryNav = d.factory_nav
        retries = d.retries
        etaS = d.eta_s
        daemonMessage = d.message

        daemonPark = d.park === true
        daemonParkKnown = d.park_known === true
        daemonGear = (typeof d.gear === "number") ? d.gear : -1
        cable = d.cable === true
        cableKnown = d.cable_known === true
        charging = d.charging === true
        doorState = (typeof d.door_state === "number") ? d.door_state : 0
        doorKnown = d.door_known === true
        doorSource = d.door_source || "unknown"
        doorWarn = (typeof d.door_warn === "number") ? d.door_warn : 0
        doorOpt = (typeof d.door_opt === "number") ? d.door_opt : 0
        doorBusy = d.door_busy === true
        doorMessage = d.door_message || ""
        lastTx = d.last_tx || ""
        daemonVer = d.ver || ""
        sendOk = (typeof d.send_ok === "number") ? d.send_ok : 0
        sendFail = (typeof d.send_fail === "number") ? d.send_fail : 0
        battCond = (typeof d.batt_cond === "number") ? d.batt_cond : 0
        battCondKnown = d.batt_cond_known === true
        gearRaw = d.gear_raw || ""
        gearB3 = (typeof d.gear_b3 === "number") ? d.gear_b3 : -1
        gearB4 = (typeof d.gear_b4 === "number") ? d.gear_b4 : -1
        smack = d.smack || ""
        smackExpected = d.smack_expected || ""
        smackOk = d.smack_ok !== false
        smackSend = d.smack_send || ""
        smackMonitor = d.smack_monitor || ""
        battB2 = (typeof d.batt_b2 === "number") ? d.batt_b2 : 0
        battB4 = (typeof d.batt_b4 === "number") ? d.batt_b4 : 0
        battAgeMs = (typeof d.batt_age_ms === "number") ? d.batt_age_ms : -1
        tempByte = (typeof d.temp_byte === "number") ? d.temp_byte : 2
        micomName = d.micom_name || ""
        micomPath = d.micom_path || ""
        dumpState = d.dump_state || "idle"
        dumpMessage = d.dump_message || ""
        dumpDir = d.dump_dir || ""
        homeSeq = (typeof d.home_seq === "number") ? d.home_seq : 0
        homeSource = d.home_source || "none"
        lastAppKey = (typeof d.last_app_key === "number") ? d.last_app_key : -1
        homeMonitor = d.home_monitor === true
    }

    function refreshFromFile() {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState === XMLHttpRequest.DONE) {
                if (xhr.status === 200 || xhr.status === 0) {
                    try {
                        applyStatus(JSON.parse(xhr.responseText))
                        serviceOk = true
                    } catch (e) {
                        serviceOk = false
                    }
                } else {
                    serviceOk = false
                }
            }
        }
        xhr.open("GET", "file:///rw_data/battery/status.json")
        xhr.send()
    }

    function refresh() {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState === XMLHttpRequest.DONE) {
                if (xhr.status === 200) {
                    try {
                        applyStatus(JSON.parse(xhr.responseText))
                        serviceOk = true
                        return
                    } catch (e) {
                        // fall through to the file mirror
                    }
                }
                refreshFromFile()
            }
        }
        xhr.open("GET", "http://127.0.0.1:8088/status")
        xhr.send()
    }

    function refreshConsole() {
        if (!showConsole) return
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status !== 200) return
            try {
                var d = JSON.parse(xhr.responseText)
                var t = d.log || ""
                var lines = t.split("\n")
                var start = Math.max(0, lines.length - 40)
                consoleModel.clear()
                for (var i = start; i < lines.length; i++) {
                    if (lines[i].length > 0)
                        consoleModel.append({ line: lines[i] })
                }
            } catch (e) {}
        }
        xhr.open("GET", "http://127.0.0.1:8088/logs?source=" + consoleSource)
        xhr.send()
    }

    function post(path) {
        var isPreheat = path === "/start" || path === "/stop"
        var isDoor = path.indexOf("/chargedoor/") === 0
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState === XMLHttpRequest.DONE) {
                if (isPreheat || isDoor) {
                    var reason = ""
                    if (xhr.status === 200) {
                        reason = ""
                    } else {
                        try {
                            var r = JSON.parse(xhr.responseText)
                            reason = r.reason || r.error
                                   || ("http " + xhr.status)
                        } catch (e) {
                            reason = "http " + xhr.status
                        }
                    }
                    if (isPreheat) {
                        root.blockReason = reason
                        // The request is finished as soon as the daemon
                        // answers; do not wait for the 3 s fallback timer.
                        root.preheatPending = false
                        root.preheatClearTimer.stop()
                        // A rejected start must not leave the switch
                        // optimistically on.
                        if (xhr.status !== 200) root.preheatRequested = false
                    }
                    if (isDoor) root.doorBlockReason = reason
                }
                refresh()
            }
        }
        xhr.open("POST", "http://127.0.0.1:8088" + path)
        xhr.send()
    }

    function expireStaleRequest() {
        if (preheatRequested && !heaterActive && heaterState !== "starting"
            && heaterState !== "timeout"
            && heatInstantW <= 0
            && Date.now() - preheatRequestedAt > 320000)
            preheatRequested = false
    }

    function togglePreheat() {
        if (!serviceOk || preheatPending) return
        // Decide the direction BEFORE touching preheatPending: preheatOn
        // includes preheatPending, so setting it first made every Start
        // click take the /stop branch.
        var wantOn = !preheatOn
        if (wantOn && (!ready || tempHigh)) return
        preheatPending = true
        preheatRetries = 0
        blockReason = ""
        if (wantOn) {
            preheatRequested = true
            preheatRequestedAt = Date.now()
            post("/start")
        } else {
            preheatRequested = false
            post("/stop")
        }
        preheatClearTimer.restart()
    }

    function toggleDash() {
        if (!serviceOk) return
        post(dashOn ? "/dash/off" : "/dash/on")
    }

    function toggleDoor() {
        if (!doorAllowed || doorBusy) return
        if (doorOpen) post("/chargedoor/close")
        else post("/chargedoor/open")
    }

    function heaterText() {
        if (preheatPending) return "Requesting"
        if (heaterState === "preparing") return "Preparing"
        if (heaterState === "active") return "Active"
        if (heaterState === "timeout") return "Not confirmed"
        if (preheatRequested) return "Requested"
        if (heaterState === "starting") return "Starting"
        if (heaterState === "stopping") return "Stopping"
        return "Off"
    }

    function heaterSubText() {
        if (preheatPending) return "Sending request\u2026"
        if (heaterState === "timeout")
            return heatInstantW > 0
                   ? "Request not confirmed \u2014 battery care " + heatInstantText
                     + " \u2014 tap to stop"
                   : "Request not confirmed \u2014 tap to stop"
        if (heaterState === "starting")
            return heatInstantW >= 0
                   ? "Waiting for the BMS \u00b7 battery care " + heatInstantText
                   : "Waiting for the BMS"
        if (heaterState === "preparing" && etaS > 0)
            return heatInstantW >= 0
                   ? "Battery care " + heatInstantText + " \u00b7 about " + etaS + " s"
                   : "Battery heater \u00b7 about " + etaS + " s"
        if (heatInstantW >= 0)
            return "Battery care " + heatInstantText
        if (preheatRequested) return "Waiting for the BMS"
        return "Battery heater"
    }

    function doorSubText() {
        if (!serviceOk) return "Service unavailable"
        if (doorBlockReason) return "Blocked: " + doorBlockReason
        if (cableKnown && cable) return "Unplug the charging cable first"
        if (!cableKnown) return "Cable state unknown \u2014 allowed"
        if (doorBusy) return doorMessage === "closing" ? "Closing\u2026" : "Opening\u2026"
        if (doorKnown) {
            if (doorState === 1) return doorSource === "command" ? "Open (commanded)" : "Open"
            if (doorState === 2) return doorSource === "command" ? "Closed (commanded)" : "Closed"
        }
        return "Tap to open"
    }

    Connections {
        target: (typeof AppNModeModel !== "undefined") ? AppNModeModel : null
        onSignalGEAR_TYPE: function(value) { root.rawGear = value }
    }

    Timer {
        interval: 500
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: root.refresh()
    }

    Timer {
        id: preheatClearTimer
        interval: 3000
        onTriggered: root.preheatPending = false
    }

    Timer {
        id: preheatRetryTimer
        interval: 10000
        repeat: true
        running: root.retryArmed
        onTriggered: {
            if (root.preheatRetries < 4) {
                root.preheatRetries++
                root.post("/start")
            }
        }
    }

    Timer {
        interval: 5000
        running: true
        repeat: true
        onTriggered: root.expireStaleRequest()
    }

    // ---- background: the stock themed home background (styleguide §3) ----
    Q_ThemeImage {
        anchors.fill: parent
        themeSource: AppHomeModel.isWideScr
                      ? defineModel.home_main_bg_01 : defineModel.home_main_bg_02
    }

    // Full-screen input shield: accept every press/release/wheel so no
    // event reaches the home grid or another app's surface underneath.
    MouseArea {
        id: shield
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
        width: 1180
        height: 630
        x: root.showConsole ? 16 : (root.width - width) / 2

        Image {
            id: headerIcon
            x: 0
            y: 8
            width: 56
            height: 56
            smooth: true
            source: "file:///app/share/AppHomeScreen/battery/battery_icon_n.png"
        }

        QText {
            id: title
            x: 74
            y: 2
            text: "Battery"
            font.pixelSize: ConstantModel.FONT_SIZE_42
            textBold: true
            color: HomeThemeHelper.normalTextColor
        }

        QText {
            id: subtitle
            x: 76
            y: 56
            text: {
                var svc = root.serviceOk ? "connected" : "unavailable"
                var raw = "0x" + ("0" + root.precondRaw.toString(16)).slice(-2)
                return "Battery preconditioning   \u00b7   Service " + svc
                       + "   \u00b7   BMS " + raw
            }
            font.pixelSize: ConstantModel.FONT_SIZE_21
            color: HomeThemeHelper.normalTextColor
        }

        Rectangle {
            id: saveLogsButton
            property bool pressActive: false
            anchors.right: homeButton.left
            anchors.rightMargin: 12
            y: 8
            width: 170
            height: 50
            radius: 25
            color: saveLogsMouse.pressed && pressActive
                   ? ConstantModel.GENERAL_COLOR_FOCUS_GREY
                   : ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: 1
            opacity: (root.serviceOk && !root.dumpBusy) ? 1.0 : 0.55

            QText {
                anchors.centerIn: parent
                text: root.dumpBusy ? "Saving\u2026" : "Save logs"
                font.pixelSize: ConstantModel.FONT_SIZE_21
                color: HomeThemeHelper.normalTextColor
            }

            MouseArea {
                id: saveLogsMouse
                anchors.fill: parent
                onPressed: saveLogsButton.pressActive = true
                onPositionChanged:
                    if (!containsMouse) saveLogsButton.pressActive = false
                onReleased: {
                    if (saveLogsButton.pressActive && root.serviceOk && !root.dumpBusy)
                        root.post("/logs/dump")
                    saveLogsButton.pressActive = false
                }
            }
        }

        Rectangle {
            id: homeButton
            property bool pressActive: false
            anchors.right: parent.right
            y: 8
            width: 140
            height: 50
            radius: 25
            color: homeMouse.pressed && pressActive
                   ? ConstantModel.GENERAL_COLOR_FOCUS_GREY
                   : ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: 1

            QText {
                anchors.centerIn: parent
                text: "\u2039  Home"
                font.pixelSize: ConstantModel.FONT_SIZE_24
                color: HomeThemeHelper.normalTextColor
            }

            MouseArea {
                id: homeMouse
                anchors.fill: parent
                onPressed: homeButton.pressActive = true
                onPositionChanged:
                    if (!containsMouse) homeButton.pressActive = false
                onReleased: {
                    if (homeButton.pressActive) {
                        QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                        root.goHome()
                    }
                    homeButton.pressActive = false
                }
            }
        }

        // ---- battery temperature -------------------------------------
        Rectangle {
            x: 0
            y: 92
            width: 570
            height: 132
            radius: 14
            color: ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: 1

            QText {
                x: 28
                y: 14
                text: "Battery temperature"
                font.pixelSize: ConstantModel.FONT_SIZE_27
                color: HomeThemeHelper.normalTextColor
            }
            QText {
                x: 28
                y: 44
                text: root.battValid ? (root.battMin + "\u00b0C") : "--"
                font.pixelSize: ConstantModel.FONT_SIZE_44
                textBold: true
                color: root.tempHigh ? "#FFB300" : HomeThemeHelper.normalTextColor
            }
            QText {
                x: 28
                y: 104
                text: "Minimum cell temperature"
                font.pixelSize: ConstantModel.FONT_SIZE_21
                color: HomeThemeHelper.disableTextColor
            }
        }

        // ---- exterior temperature ------------------------------------
        Rectangle {
            x: 610
            y: 92
            width: 570
            height: 132
            radius: 14
            color: ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: 1

            QText {
                x: 28
                y: 14
                text: "Exterior temperature"
                font.pixelSize: ConstantModel.FONT_SIZE_27
                color: HomeThemeHelper.normalTextColor
            }
            QText {
                x: 28
                y: 44
                text: root.outsideTemp
                font.pixelSize: ConstantModel.FONT_SIZE_44
                textBold: true
                color: HomeThemeHelper.normalTextColor
            }
            QText {
                x: 28
                y: 104
                text: "From the climate controller"
                font.pixelSize: ConstantModel.FONT_SIZE_21
                color: HomeThemeHelper.disableTextColor
            }
        }

        // ---- state of charge -----------------------------------------
        Rectangle {
            x: 0
            y: 236
            width: 570
            height: 132
            radius: 14
            color: ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: 1

            QText {
                x: 28
                y: 14
                text: "State of charge"
                font.pixelSize: ConstantModel.FONT_SIZE_27
                color: HomeThemeHelper.normalTextColor
            }
            QText {
                x: 28
                y: 42
                text: root.socValid ? root.socPct.toFixed(1) + "%" : "--"
                font.pixelSize: ConstantModel.FONT_SIZE_42
                textBold: true
                color: root.socLow ? "#FFB300" : HomeThemeHelper.normalTextColor
            }

            Rectangle {
                x: 28
                y: 92
                width: 514
                height: 14
                radius: 7
                color: "#2C2C2C"

                Rectangle {
                    width: root.socValid ? Math.max(0, Math.min(1, root.socPct / 100)) * 514 : 0
                    height: parent.height
                    radius: 7
                    color: root.socLow ? "#E53935" : "#4CAF50"
                }
            }
            QText {
                x: 28
                y: 110
                text: "Preheating needs at least 20%"
                font.pixelSize: ConstantModel.FONT_SIZE_18
                color: HomeThemeHelper.disableTextColor
            }
        }

        // ---- battery heater ------------------------------------------
        Rectangle {
            x: 610
            y: 236
            width: 570
            height: 132
            radius: 14
            color: ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: root.preheatOn ? "#2E7D32" : ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: root.preheatOn ? 2 : 1

            QText {
                x: 28
                y: 14
                text: "Battery heater"
                font.pixelSize: ConstantModel.FONT_SIZE_27
                color: HomeThemeHelper.normalTextColor
            }
            QText {
                x: 28
                y: 44
                text: root.heaterText()
                      + (root.battCondKnown && root.battCond > 0 ? "  \u00b7  0x25D=" + root.battCond : "")
                font.pixelSize: ConstantModel.FONT_SIZE_42
                textBold: true
                color: root.heaterState === "timeout" ? "#E53935"
                     : (root.preheatOn ? "#4CAF50" : HomeThemeHelper.normalTextColor)
            }
            QText {
                x: 28
                y: 104
                text: root.heaterSubText()
                font.pixelSize: ConstantModel.FONT_SIZE_21
                color: HomeThemeHelper.disableTextColor
            }
        }

        // ---- preheat toggle ------------------------------------------
        Rectangle {
            x: 0
            y: 380
            width: 570
            height: 64
            radius: 14
            color: ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: 1

            QText {
                x: 28
                y: 8
                text: "Engage battery preheater"
                font.pixelSize: ConstantModel.FONT_SIZE_24
                color: root.serviceOk ? HomeThemeHelper.normalTextColor : HomeThemeHelper.disableTextColor
            }
            QText {
                x: 28
                y: 36
                text: (!root.ready && !root.preheatOn)
                      ? "Start blocked: put the car in READY"
                      : ((root.tempHigh && !root.preheatOn)
                      ? "Start blocked: battery above 21\u00b0C"
                      : (root.blockReason ? "Blocked: " + root.blockReason
                      : (root.preheatPending ? "Sending request\u2026"
                      : ((root.heaterState === "timeout" && !root.heaterActive)
                         ? "Not confirmed"
                         : (root.preheatOn ? "On" : "Off")))))
                font.pixelSize: ConstantModel.FONT_SIZE_18
                color: ((!root.ready && !root.preheatOn)
                        || (root.tempHigh && !root.preheatOn) || root.blockReason)
                       ? "#FFB300" : "#7A7A7A"
            }

            BatterySwitch {
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                checked: root.preheatOn
                // READY and the temperature cutoff block starting only; an
                // active heater must always be stoppable.
                switchEnabled: root.serviceOk && !root.preheatPending
                               && (root.preheatOn
                                   || (root.ready && !root.tempHigh))
                onToggled: root.togglePreheat()
            }
        }

        // ---- dash toggle ---------------------------------------------
        Rectangle {
            x: 610
            y: 380
            width: 570
            height: 64
            radius: 14
            color: ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: 1

            QText {
                x: 28
                y: 8
                text: "Show preheat countdown"
                font.pixelSize: ConstantModel.FONT_SIZE_24
                color: root.serviceOk ? HomeThemeHelper.normalTextColor : HomeThemeHelper.disableTextColor
            }
            QText {
                x: 28
                y: 36
                text: root.dashOn
                      ? (root.heaterState === "active"
                         || root.heaterState === "timeout"
                         ? "Heating \u2014 countdown stopped"
                         : "0x4E8 + 0x4CC countdown \u2014 sending")
                      : "Off \u2014 no destination flicker"
                font.pixelSize: ConstantModel.FONT_SIZE_18
                color: HomeThemeHelper.disableTextColor
            }

            BatterySwitch {
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                checked: root.dashOn
                switchEnabled: root.serviceOk
                onToggled: root.toggleDash()
            }
        }

        // ---- charge door ---------------------------------------------
        Rectangle {
            x: 0
            y: 456
            width: 1180
            height: 64
            radius: 14
            color: ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: root.doorOpen ? "#2E7D32" : ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: root.doorOpen ? 2 : 1

            QText {
                x: 28
                y: 6
                text: "Open/Close charge door"
                font.pixelSize: ConstantModel.FONT_SIZE_24
                color: root.doorAllowed ? HomeThemeHelper.normalTextColor : HomeThemeHelper.disableTextColor
            }
            QText {
                x: 28
                y: 34
                text: root.doorSubText()
                font.pixelSize: ConstantModel.FONT_SIZE_18
                color: root.doorAllowed ? HomeThemeHelper.normalTextColor : "#FFB300"
            }

            BatterySwitch {
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                checked: root.doorOpen
                switchEnabled: root.doorAllowed && !root.doorBusy
                onToggled: root.toggleDoor()
            }
        }

        // ---- warnings ------------------------------------------------
        Column {
            x: 4
            y: 528
            width: 1172
            spacing: 2

            Repeater {
                model: root.warningsShown
                QText {
                    text: "\u26a0  " + modelData
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: "#FFB300"
                }
            }
        }

        // ---- debug footer --------------------------------------------
        QText {
            x: 4
            y: 596
            text: {
                var gear = root.gearKnown ? root.gearText : "?"
                if (root.liveGearText === "" && root.lastGearText !== "")
                    gear += " (last)"
                var svc = root.serviceOk ? "ok" : "down"
                var src = root.tempSource ? root.tempSource : "?"
                var cab = root.cableKnown ? (root.cable ? "yes" : "no") : "?"
                var raw = "0x" + ("0" + root.precondRaw.toString(16)).slice(-2)
                var fg = root.atOtherApp ? "other" : "home"
                var mon = root.homeMonitor ? "on" : "off"
                var cond = root.battCondKnown ? ("Cond " + root.battCond) : "Cond ?"
                var heat = "Heat " + root.heatInstantText
                var smack = root.smack ? root.smack : "?"
                if (!root.smackOk && root.smackExpected)
                    smack += " (want " + root.smackExpected + ")"
                var age = root.battAgeMs >= 0
                          ? Math.round(root.battAgeMs / 1000) + "s" : "?"
                var micom = root.micomName ? root.micomName : "?"
                var line = "FG " + fg + "   \u00b7   " + cond
                           + "   \u00b7   " + heat
                           + "   \u00b7   Smack " + smack
                           + "   \u00b7   Micom " + micom
                           + "   \u00b7   Gear " + gear
                           + " (raw " + root.rawGear
                           + " b3=" + root.gearB3 + " b4=" + root.gearB4 + ")"
                           + "   \u00b7   Service " + svc
                           + "   \u00b7   Temp " + src
                           + " b2=" + root.battB2 + " b4=" + root.battB4
                           + " age=" + age
                           + "   \u00b7   Cable " + cab
                           + "   \u00b7   BMS " + raw
                if (root.homeSeq > 0)
                    line += "   \u00b7   Home " + root.homeSeq
                            + " (" + root.homeSource + ")"
                if (root.lastAppKey >= 0)
                    line += "   \u00b7   Key " + root.lastAppKey
                if (root.battRaw) line += "   \u00b7   2FC " + root.battRaw
                if (root.gearRaw) line += "   \u00b7   036 " + root.gearRaw
                if (root.lastTx) line += "   \u00b7   TX " + root.lastTx
                if (root.smackSend && root.smackSend !== "inherited")
                    line += "   \u00b7   SendLabel " + root.smackSend
                if (root.smackMonitor && root.smackMonitor !== "inherited")
                    line += "   \u00b7   MonLabel " + root.smackMonitor
                line += "   \u00b7   Send " + root.sendOk + " ok"
                if (root.sendFail > 0)
                    line += "/" + root.sendFail + " FAIL"
                if (root.daemonVer) line += "   \u00b7   v" + root.daemonVer
                if (root.dumpState && root.dumpState !== "idle") {
                    line += "   \u00b7   Dump " + root.dumpState
                    if (root.dumpState === "error" && root.dumpMessage)
                        line += " (" + root.dumpMessage + ")"
                }
                line += "   \u00b7   Bus " + mon
                return line
            }
            font.pixelSize: ConstantModel.FONT_SIZE_15
            color: (root.smackOk && root.dumpState !== "error")
                   ? HomeThemeHelper.disableTextColor : "#FFB300"
        }
    }

    // ---- live log console (wide layouts) -----------------------------
    Rectangle {
        id: consolePanel
        visible: root.showConsole
        x: root.width - 436
        y: 20
        width: 420
        height: 600
        radius: 12
        color: "#0B0B0B"
        border.color: "#333333"
        border.width: 1
        z: 5

        QText {
            x: 16
            y: 18
            text: "Live log" + (root.dumpState !== "idle"
                                ? "   \u00b7   " + root.dumpState : "")
            font.pixelSize: ConstantModel.FONT_SIZE_21
            color: "#9A9A9A"
        }

        Row {
            x: 16
            y: 56
            spacing: 8

            Rectangle {
                width: 120
                height: 42
                radius: 21
                color: root.consoleSource === "daemon" ? "#3A3A3A" : "#1E1E1E"
                border.color: root.consoleSource === "daemon" ? "#777777" : "#333333"
                border.width: 1
                QText {
                    anchors.centerIn: parent
                    text: "Daemon"
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: "#DDDDDD"
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: {
                        root.consoleSource = "daemon"
                        root.refreshConsole()
                    }
                }
            }

            Rectangle {
                width: 120
                height: 42
                radius: 21
                color: root.consoleSource === "install" ? "#3A3A3A" : "#1E1E1E"
                border.color: root.consoleSource === "install" ? "#777777" : "#333333"
                border.width: 1
                QText {
                    anchors.centerIn: parent
                    text: "Install"
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: "#DDDDDD"
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: {
                        root.consoleSource = "install"
                        root.refreshConsole()
                    }
                }
            }

            Rectangle {
                width: 90
                height: 42
                radius: 21
                color: "#2E2E2E"
                border.color: "#555555"
                border.width: 1
                QText {
                    anchors.centerIn: parent
                    text: "Dump"
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: "#FFFFFF"
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: root.post("/logs/dump")
                }
            }
        }

        Rectangle {
            x: 12
            y: 104
            width: 396
            height: 484
            radius: 8
            color: "#050505"
            border.color: "#222222"
            border.width: 1
            clip: true

            ListView {
                id: consoleView
                anchors.fill: parent
                anchors.margins: 10
                clip: true
                model: consoleModel
                delegate: QText {
                    width: consoleView.width
                    text: line
                    font.pixelSize: 13
                    color: "#8FD18F"
                    wrapMode: Text.WrapAnywhere
                }
                onCountChanged: positionViewAtEnd()
                Component.onCompleted: positionViewAtEnd()
            }

            QText {
                anchors.centerIn: parent
                visible: consoleModel.count === 0
                text: "(no log lines yet)"
                font.pixelSize: ConstantModel.FONT_SIZE_18
                color: "#555555"
            }
        }
    }

    ListModel { id: consoleModel }

    Timer {
        interval: 2000
        running: root.visible && root.showConsole
        repeat: true
        triggeredOnStart: true
        onTriggered: root.refreshConsole()
    }
}
