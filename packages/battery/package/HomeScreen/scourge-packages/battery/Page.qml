// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Adapter-path Battery page. This is the same page content as the legacy
// BatteryPage.qml, moved under the platform adapter contract: the adapter owns
// the clipped y=90/h=630 viewport, the width, focus and the input shield.
//
// Keep in sync with artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/
// BatteryPage.qml. The two copies differ only in imports, sizing, the input
// shield, the icon path and the Home handling; the visual tree is identical.
//
// Design: one preheat decision band (state, warm-up ETA, Start/Stop, pack
// temperature runway), then the DC payoff and the pack facts. Text and accent
// roles come from HomeThemeHelper; surfaces are the day/night pair shared with
// the SCOURGE manager overlay. No literal colours below this header.
import QtQuick 2.0
import "../../../component/scourge-packages/battery"
import "../../../component/common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

Item {
    id: root
    // Adapter handshake: must match the published qml_generation.
    property int qmlGeneration: 1
    // The platform adapter honours this only when the manifest tile also has
    // allow_driving: true; missing/unknown policy falls back to confirm.
    property string drivingPolicy: "allow"
    width: parent !== null ? parent.width
                           : (AppHomeModel.isWideScr ? DEVICE_WIDTH
                                                     : ConstantModel.SCREEN_WIDTH)
    height: parent !== null ? parent.height
                            : (DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y)

    signal goHome()

    // ---- copy ---------------------------------------------------------
    // English-only for now, but kept in one place so a later localization
    // pass can replace these strings with TranslationsModel lookups.
    readonly property var strings: ({
        title: "Battery",
        details: "Details",
        home: "\u2039 Home",
        live: "Live",
        soc: "State of charge",
        socHint: "Below 20% preheat may be refused",
        outside: "Outside temperature",
        outsideHint: "From the climate controller",
        chargeTitle: "DC charge power",
        chargeSessionTitle: "Charge session",
        predictedNow: "Predicted now",
        at21: "At 21 \u00b0C",
        learningTitle: "Learning your DC charge estimate",
        learningBody: "Two DC sessions at this state of charge are needed.",
        modelUnavailable: "DC charge estimate unavailable",
        retrying: "Retrying automatically.",
        preheatTitle: "Battery preheat",
        etaLabel: "Estimated warm-up to 21 \u00b0C",
        etaIfStarted: "If started now",
        targetReached: "Target reached",
        start: "Start preheat",
        stop: "Stop preheat",
        sending: "Sending\u2026",
        startBlocked: "Start blocked",
        doorTitle: "Charge door",
        pack: "Pack",
        target: "21 \u00b0C",
        charging: "Charging",
        notCharging: "Not charging",
        options: "Options",
        countdown: "Show preheat countdown",
        countdownHint: "Off by default; it can make the destination display flicker.",
        exportStats: "Export drive statistics",
        exportStatsHint: "Local-only, written to a USB stick. No cloud.",
        exportIdle: "Export",
        exporting: "Exporting\u2026",
        exportOk: "Exported",
        exportFailed: "Failed",
        dumpLogs: "Save diagnostic logs",
        dumpLogsHint: "Service logs and a CAN snapshot, separate from stats.",
        dumpIdle: "Save logs",
        dumping: "Saving\u2026",
        liveLog: "Service log",
        close: "Close",
        daemon: "Daemon",
        install: "Install",
        noLog: "(no log lines yet)",
        notices: "Notices",
        noNotices: "No active notices",
        statsModel: "Model",
        statsSamples: "samples",
        statsState: "storage"
    })

    // ---- foreground / home-key handling --------------------------------
    property bool requested: false
    property bool atOtherApp: typeof AppHomeModel !== "undefined"
                               ? AppHomeModel.isAtOtherApp : false
    property int homeSeq: 0
    property string homeSource: "none"
    property int lastAppKey: -1
    property bool homeMonitor: false

    visible: requested && !atOtherApp
    // Focus handoff and the clipped input shield are adapter-owned.
    enabled: !(typeof AppHomeModel !== "undefined"
               && AppHomeModel.sysPopupShowing)

    function open() {
        requested = true
        refresh()
        refreshModel()
    }
    function close() {
        requested = false
        detailsOpen = false
    }
    onRequestedChanged: if (!requested) detailsOpen = false

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonBackClicked: root.close()
        onIsAtOtherAppChanged: if (AppHomeModel.isAtOtherApp) root.close()
        onCurrentScreenChanged: root.close()
        onCurrentHomeAdvancedPageIdxChanged: root.close()
        onRequestHomeByPPChanged: if (AppHomeModel.requestHomeByPP) root.close()
    }
    onHomeSeqChanged: if (homeSeq > 0) close()

    // ---- palette / geometry -------------------------------------------
    // Text and accent roles come from the vendor theme helper (styleguide
    // §3.3); the surfaces are the documented SCOURGE day/night pair. The
    // page must stay legible in both themes, so no card, border or status
    // colour is written as a literal outside this block.
    QtObject {
        id: theme
        readonly property bool night: {
            if (typeof AppHomeModel === "undefined") return true
            if (AppHomeModel.dayLightSuffix === undefined) return true
            return AppHomeModel.dayLightSuffix !== "#GUI_DAY"
        }
        function role(name, fallback) {
            if (typeof HomeThemeHelper === "undefined") return fallback
            var value = HomeThemeHelper[name]
            if (value === undefined || value === null || value === "") return fallback
            return value
        }
        readonly property color surface: night ? "#101922" : "#FFFFFF"
        readonly property color surfaceAlt: night ? "#16222D" : "#F1F6F8"
        readonly property color surfacePressed: night ? "#1B2B38" : "#E2EDF3"
        readonly property color border: night ? "#22313D" : "#C5D5DE"
        readonly property color borderStrong: night ? "#3A4E5C" : "#A9BCC6"
        readonly property color divider: night ? "#1A2731" : "#DCE6EB"
        readonly property color text: role("normalTextColor", night ? "#B6C1C8" : "#62797F")
        readonly property color secondary: role("normalContentTextColor", night ? "#8AA0AC" : "#4D626B")
        readonly property color muted: night ? "#7E93A0" : "#5F747D"
        readonly property color accent: role("pressTextColor", night ? "#17BEB0" : "#07A8DF")
        readonly property color accentPressed: night ? "#12A597" : "#068FC0"
        readonly property color accentInk: "#04151D"
        readonly property color success: night ? "#3DDC97" : "#0A7D5A"
        readonly property color successInk: night ? "#3DDC97" : "#06614A"
        readonly property color warning: night ? "#F0B45A" : "#A86400"
        readonly property color warningInk: night ? "#F0B45A" : "#7A4A00"
        readonly property color danger: night ? "#FF6B6B" : "#C62828"
        readonly property color disabledText: night ? "#7E93A0" : "#5F747D"
        readonly property color scrim: "#B3000000"
        readonly property color fillTrack: night ? "#1E2C37" : "#DCE7EC"
        readonly property color accentWash: night ? "#14303A" : "#DCEEF5"
        readonly property color successWash: night ? "#123528" : "#DDF1E7"
        readonly property color warningWash: night ? "#3A2D14" : "#F7E9CE"
    }

    readonly property bool wide: width >= 1700
    readonly property real pageMargin: 24
    readonly property real gap: 12
    readonly property real headerH: 64
    readonly property real bandH: 228
    readonly property real contentW: width - pageMargin * 2
    readonly property real bodyTop: headerH + gap
    readonly property real bodyH: height - bodyTop - gap
    readonly property real bottomH: bodyH - bandH - gap
    // 62/38 wide, 63/37 narrow, measured on the area beside the gap.
    readonly property real packW: (contentW - gap) * (wide ? 0.38 : 0.37)
    readonly property real dcW: contentW - packW - gap
    readonly property real bandTextShare: 0.58
    readonly property real headerTop: 0
    readonly property real headerHeight: headerH
    readonly property real bodyHeight: bodyH

    readonly property string statusText: !serviceOk ? "Service unavailable"
        : !telemetryOk ? telemetryDownText() : strings.live
    readonly property color statusTone: !serviceOk ? theme.danger
        : !telemetryOk ? theme.warning : theme.success
    readonly property string outsideText: outsideTemp === "--" ? "--"
                                                                 : outsideTemp + " \u00b0C"
    readonly property bool etaNumeric: /[0-9]/.test(warmEtaText())
    readonly property bool hasChargeModel: chargeCurve.length > 0
        || chargeModelKw >= 0 || chargeModelKw21 >= 0
    readonly property var preheatPoints: (preheatCurve && preheatCurve.points)
                                         ? preheatCurve.points : []
    readonly property bool preheatCurveAvailable: preheatCurve
        && preheatCurve.available === true && preheatPoints.length >= 2
    readonly property bool preheatCurveActive: preheatCurve
        && preheatCurve.active === true
    readonly property var chargeLivePoints: (chargeLiveCurve && chargeLiveCurve.points)
                                            ? chargeLiveCurve.points : []
    readonly property bool chargeLiveAvailable: chargeLiveCurve
        && chargeLiveCurve.available === true && chargeLivePoints.length >= 2
    readonly property bool chargeLiveMode: serviceOk && charging
        && chargeLiveAvailable
    readonly property bool hasChargeChart: chargeLiveMode || hasChargeModel
    readonly property string preheatCurveCaption: {
        if (!preheatCurveAvailable) return ""
        var text = (preheatCurveActive ? "Preheating" : "Last preheat")
                   + " \u00b7 " + root.formatElapsed(preheatCurveElapsedS)
        var pts = preheatPoints
        var last = pts.length > 0 ? pts[pts.length - 1] : null
        if (preheatCurveActive && last && last.length > 2 && last[2] > 0)
            text += " \u00b7 " + (last[2] / 1000).toFixed(1) + " kW"
        return text
    }
    readonly property real preheatCurveElapsedS: (preheatCurve
        && typeof preheatCurve.elapsed_s === "number") ? preheatCurve.elapsed_s : 0
    readonly property real chargeLiveElapsedS: (chargeLiveCurve
        && typeof chargeLiveCurve.elapsed_s === "number") ? chargeLiveCurve.elapsed_s : 0
    readonly property real chargeLiveEnergyKwh: (chargeLiveCurve
        && typeof chargeLiveCurve.energy_wh === "number")
        ? chargeLiveCurve.energy_wh / 1000.0 : 0
    readonly property real chargeLivePeakKw: (chargeLiveCurve
        && typeof chargeLiveCurve.peak_kw === "number") ? chargeLiveCurve.peak_kw : 0
    readonly property real chargeLiveStartSoc: (chargeLiveCurve
        && typeof chargeLiveCurve.start_soc_pct === "number")
        ? chargeLiveCurve.start_soc_pct : 0
    // Absolute gain only: percent alone can be read as a SoC gain.
    readonly property string gainKwText: {
        if (chargeModelKw <= 0 || chargeModelKw21 < 0) return ""
        var gain = chargeModelKw21 - chargeModelKw
        return gain > 0 ? "+" + gain + " kW" : ""
    }
    readonly property bool chargeChipActive: serviceOk && charging
    readonly property string chargeChipText: {
        if (!serviceOk) return "Charge state unknown"
        if (!charging) return strings.notCharging
        return strings.charging + " \u00b7 "
               + (chargeKwValid ? chargeKw.toFixed(0) + " kW" : "active")
    }
    readonly property string heaterChipText: serviceOk ? heaterText() : "Unknown"
    readonly property string etaCaptionText: {
        if (tempHigh) return "No warm-up needed"
        if (modelStale) return "No estimate \u2014 retrying"
        if (eta21S < 0) return "No estimate yet \u2014 needs two preheats"
        return etaLabelText()
    }
    // While the heater runs, the line under the ETA carries the live
    // battery-care power (or the next check); otherwise it carries the
    // Start gate and the stop advice.
    readonly property string preheatHintLine: {
        if (!root.serviceOk) return preheatHintText()
        if (root.stopUnconfirmed) return preheatHintText()
        // Timeout leaves the heater possibly running: name the action, not
        // the live power, so the line cannot elide the tail at 1280.
        if (root.heaterState === "timeout")
            return "Not confirmed \u2014 tap Stop if it runs."
        if (root.preheatPending || root.heaterState === "stopping")
            return preheatHintText()
        if (preheatOn) return heaterSubText()
        return preheatHintText()
    }
    readonly property color preheatHintTone: {
        if (!serviceOk || blockReason || tempHigh || stopUnconfirmed
                || heaterState === "timeout" || (!ready && !preheatOn))
            return theme.warning
        if (preheatOn) return theme.success
        return theme.muted
    }
    readonly property color heaterChipTone: {
        if (heaterState === "timeout" || stopUnconfirmed) return theme.warning
        if (preheatOn) return theme.success
        return theme.muted
    }
    function kwText(kw) {
        return kw >= 0 ? (kw + " kW") : "\u2014"
    }
    function formatElapsed(sec) {
        var s = Math.max(0, Math.round(sec || 0))
        if (s < 60) return s + " s"
        var m = Math.floor(s / 60)
        if (m < 60) return m + " min"
        return Math.floor(m / 60) + " h " + ((m % 60) < 10 ? "0" : "") + (m % 60)
    }

    function paintPreheatChart(ctx, w, h) {
        ctx.clearRect(0, 0, w, h)
        var pts = root.preheatPoints
        if (w < 180 || h < 90 || !pts || pts.length < 2) return
        var padL = 48
        var padR = 18
        var padT = 34
        var padB = 26
        var cw = w - padL - padR
        var ch = h - padT - padB
        if (cw < 50 || ch < 30) return

        var i
        var minT = 1000
        var maxT = -1000
        var maxElapsed = 1
        for (i = 0; i < pts.length; i++) {
            var p = pts[i]
            if (!p || p.length < 2) continue
            if (p[1] < minT) minT = p[1]
            if (p[1] > maxT) maxT = p[1]
            if (p[0] > maxElapsed) maxElapsed = p[0]
        }
        if (minT > maxT) return
        if (root.preheatCurveElapsedS > maxElapsed)
            maxElapsed = root.preheatCurveElapsedS
        var yMin = Math.floor((Math.min(minT, 21) - 2) / 2) * 2
        var yMax = Math.ceil((Math.max(maxT, 21) + 2) / 2) * 2
        if (yMin < -40) yMin = -40
        if (yMax > 60) yMax = 60
        if (yMax - yMin < 8) {
            yMin = Math.max(-40, Math.floor((minT + maxT) / 2) - 4)
            yMax = Math.min(60, yMin + 8)
            if (yMax - yMin < 8) yMin = yMax - 8
        }
        var yStep = (yMax - yMin) > 20 ? 5 : 2
        maxElapsed = Math.max(60, Math.ceil(maxElapsed / 60) * 60)

        function xOf(t) {
            return padL + Math.max(0, Math.min(1, t / maxElapsed)) * cw
        }
        function yOf(t) {
            var f = (t - yMin) / (yMax - yMin)
            if (f < 0) f = 0
            if (f > 1) f = 1
            return padT + ch - f * ch
        }
        var chartFamily = title.font.family
        if (!chartFamily) chartFamily = "sans-serif"
        ctx.font = "20px '" + chartFamily + "'"
        ctx.lineWidth = 1
        ctx.textAlign = "right"
        ctx.textBaseline = "middle"
        for (var temp = yMin; temp <= yMax; temp += yStep) {
            var yy = yOf(temp)
            ctx.strokeStyle = theme.divider
            ctx.beginPath()
            ctx.moveTo(padL, yy)
            ctx.lineTo(padL + cw, yy)
            ctx.stroke()
            ctx.fillStyle = theme.muted
            ctx.fillText(temp + "\u00b0", padL - 8, yy)
        }
        ctx.textAlign = "center"
        ctx.textBaseline = "top"
        for (var k = 0; k <= 4; k++) {
            var tt = maxElapsed * k / 4
            var xx = xOf(tt)
            ctx.strokeStyle = theme.divider
            ctx.beginPath()
            ctx.moveTo(xx, padT)
            ctx.lineTo(xx, padT + ch)
            ctx.stroke()
            ctx.fillStyle = theme.muted
            ctx.textAlign = k === 4 ? "right" : "center"
            ctx.fillText(k === 0 ? "0" : root.formatElapsed(tt), xx, padT + ch + 6)
        }

        var targetY = yOf(21)
        if (targetY >= padT && targetY <= padT + ch) {
            ctx.strokeStyle = theme.success
            ctx.globalAlpha = 0.55
            ctx.beginPath()
            ctx.moveTo(padL, targetY)
            ctx.lineTo(padL + cw, targetY)
            ctx.stroke()
            ctx.globalAlpha = 1
            ctx.fillStyle = theme.success
            ctx.textAlign = "right"
            ctx.textBaseline = "bottom"
            ctx.fillText("21\u00b0", padL + cw, targetY - 2)
        }

        ctx.strokeStyle = theme.accent
        ctx.lineWidth = 3
        ctx.lineJoin = "round"
        ctx.lineCap = "round"
        var started = false
        ctx.beginPath()
        for (i = 0; i < pts.length; i++) {
            var q = pts[i]
            if (!q || q.length < 2) continue
            var px = xOf(q[0])
            var py = yOf(q[1])
            if (!started) {
                ctx.moveTo(px, py)
                started = true
            } else {
                ctx.lineTo(px, py)
            }
        }
        ctx.stroke()
        var last = pts[pts.length - 1]
        if (last && last.length >= 2) {
            ctx.fillStyle = theme.accent
            ctx.beginPath()
            ctx.arc(xOf(last[0]), yOf(last[1]), 5, 0, 2 * Math.PI, false)
            ctx.fill()
        }
    }

    function paintChargeLiveChart(ctx, w, h) {
        ctx.clearRect(0, 0, w, h)
        var pts = root.chargeLivePoints
        if (w < 80 || h < 50 || !pts || pts.length < 2) return
        var padL = 46
        var padR = 22
        var padT = 18
        var padB = 30
        var cw = w - padL - padR
        var ch = h - padT - padB
        if (cw < 40 || ch < 20) return

        var i
        var minS = 101
        var maxS = -1
        var dataMaxKw = 0
        for (i = 0; i < pts.length; i++) {
            var p = pts[i]
            if (!p || p.length < 2) continue
            if (p[0] < minS) minS = p[0]
            if (p[0] > maxS) maxS = p[0]
            if (p[1] > dataMaxKw) dataMaxKw = p[1]
        }
        if (maxS < 0) return
        var xMin = Math.max(0, Math.floor((minS -5) / 10) * 10)
        var xMax = Math.min(100, Math.ceil((maxS + 5) / 10) * 10)
        if (xMax - xMin < 20) {
            xMin = Math.max(0, xMax - 20)
            if (xMin === 0) xMax = Math.min(100, xMin + 20)
        }
        var maxKw = Math.max(50, Math.ceil(dataMaxKw * 1.15 / 50) * 50)
        if (maxKw > 250) maxKw = 250

        function xOf(s) {
            return padL + (s - xMin) / (xMax - xMin) * cw
        }
        function yOf(k) {
            return padT + ch - (k / maxKw) * ch
        }
        var chartFamily = title.font.family
        if (!chartFamily) chartFamily = "sans-serif"
        ctx.font = "21px '" + chartFamily + "'"
        ctx.lineWidth = 1
        ctx.textBaseline = "middle"
        ctx.textAlign = "right"
        var yStep = maxKw <= 50 ? 25 : (maxKw <= 100 ? 50 : 100)
        for (var kw = 0; kw <= maxKw; kw += yStep) {
            var yy = yOf(kw)
            ctx.strokeStyle = theme.divider
            ctx.beginPath()
            ctx.moveTo(padL, yy)
            ctx.lineTo(padL + cw, yy)
            ctx.stroke()
            ctx.fillStyle = theme.muted
            ctx.fillText(String(kw), padL - 8, yy)
        }
        ctx.textAlign = "center"
        ctx.textBaseline = "top"
        var xStep = (xMax - xMin) > 60 ? 20 : 10
        for (var s = xMin; s <= xMax; s += xStep) {
            var xx = xOf(s)
            ctx.strokeStyle = theme.divider
            ctx.beginPath()
            ctx.moveTo(xx, padT)
            ctx.lineTo(xx, padT + ch)
            ctx.stroke()
            ctx.fillStyle = theme.muted
            ctx.fillText(s + "%", xx, padT + ch + 7)
        }

        ctx.strokeStyle = theme.accent
        ctx.lineWidth = 3
        ctx.lineCap = "round"
        ctx.lineJoin = "round"
        var started = false
        ctx.beginPath()
        for (i = 0; i < pts.length; i++) {
            var q = pts[i]
            if (!q || q.length < 2) continue
            var px = xOf(q[0])
            var py = yOf(q[1])
            if (!started) {
                ctx.moveTo(px, py)
                started = true
            } else {
                ctx.lineTo(px, py)
            }
        }
        ctx.stroke()
        var last = pts[pts.length - 1]
        if (last && last.length >= 2) {
            ctx.fillStyle = theme.accent
            ctx.beginPath()
            ctx.arc(xOf(last[0]), yOf(last[1]), 5, 0, 2 * Math.PI, false)
            ctx.fill()
        }
    }

    // ---- daemon state (I-CAN) ----------------------------------------
    property bool serviceOk: false
    // Required-telemetry health reported by the daemon (issue #24): the
    // /status "ok" flag is false when the power-telemetry feed is missing,
    // stale or carries an invalid min-cell temperature, so a Start would
    // run blind.  Stop is never gated on this.
    property bool telemetryOk: true
    property string telemetryReason: ""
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

    // ---- charge door (daemon guardrail only) --------------------------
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
    property string doorBlockLocal: ""
    property bool daemonDoorAllowed: true
    property string daemonDoorBlock: ""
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

    // ---- statistics / model ------------------------------------------
    property real chargeKw: 0
    property bool chargeKwValid: false
    property real ambientC: 0
    property bool ambientValid: false
    property real daemonHeatW: 0
    property bool daemonHeatValid: false
    property bool heatTrusted: false
    property int chargeModelKw: -1
    property int chargeModelKw21: -1
    property int chargeModelN: 0
    property int chargeModel21N: 0
    property string chargeModelSource: "none"
    property string chargeModel21Source: "none"
    property bool chargeModelValid: false
    property bool modelStale: true
    property int modelTempC: 0
    property bool curveSocValid: false
    property int eta21S: -1
    property int etaLowS: -1
    property int etaHighS: -1
    property string etaSource: "none"
    property int modelVersion: 0
    property int statsSessions: 0
    property int statsSamples: 0
    property string statsState: "ok"
    property var chargeCurve: []
    property var preheatCurve: ({})
    property var chargeLiveCurve: ({})
    property real curveSoc: 0
    property double modelFetchedAt: 0

    // ---- diagnostics / details sheet ----------------------------------
    property string consoleSource: "daemon"
    property string dumpState: "idle"
    property string dumpMessage: ""
    property string dumpDir: ""
    property bool detailsOpen: false
    property string statsExportState: "idle"
    property string statsExportMessage: ""
    readonly property bool dumpBusy: dumpState === "saving"
    readonly property bool exportBusy: statsExportState === "saving"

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
        // The daemon READY fallback is only trustworthy while the required
        // telemetry is healthy; a stale feed must not read as READY.
        return telemetryOk && daemonReady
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
    // model.  This is the heater indicator; heatBatteryPercent is a rounded
    // share of total electricity use, not heater strength.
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
    readonly property string daemonHeatText: {
        if (!daemonHeatValid) return "\u2014"
        if (daemonHeatW <= 0) return "0 W"
        return (daemonHeatW / 1000).toFixed(2) + " kW"
    }
    readonly property bool heaterActive: heaterState === "preparing" || heaterState === "active"
    readonly property bool stopUnconfirmed: daemonMessage === "stop_failed"
    readonly property bool retryArmed: preheatRequested && !heaterActive
                                       && heatInstantW <= 0 && !blockReason
                                       && heaterState !== "timeout"
                                       && heaterState !== "stopping"
    readonly property bool preheatOn: preheatPending || preheatRequested
                                      || heaterActive || heaterState === "starting"
                                      || heaterState === "stopping"
                                      || heaterState === "timeout"
                                      || stopUnconfirmed
    // Keep the factory-model -> /env feed alive while a preheat is running
    // even if the overlay is hidden by Home or another app.
    readonly property bool envHeartbeatActive: visible || preheatOn
    readonly property bool socLow: socValid && socPct < 20
    readonly property bool tempHigh: battValid && battMin >= 21
    // The daemon owns the only door guardrail that is not proven unnecessary
    // (an observed charging cable).  The page does not add a Park or gear
    // gate; the VCU/factory path is the authority while driving.
    readonly property bool doorAllowed: serviceOk && daemonDoorAllowed
    readonly property bool doorOpen: doorKnown && doorState === 1
    readonly property bool doorConfirmed: doorKnown && doorSource === "can"
    readonly property string doorBlockText: doorBlockLocal !== ""
                                            ? doorBlockLocal : daemonDoorBlock

    readonly property string outsideTemp: {
        if (typeof appClimateModel !== "undefined"
                && appClimateModel.ambienTemp !== undefined
                && appClimateModel.ambienTemp !== null
                && String(appClimateModel.ambienTemp) !== "")
            return String(appClimateModel.ambienTemp)
        return "--"
    }
    readonly property real outsideTempNumber: {
        var v = parseFloat(String(outsideTemp).replace(",", "."))
        return isNaN(v) ? -999 : v
    }

    readonly property string markerNowText: chargeModelKw >= 0
        ? ("Now " + modelTempC + "\u00b0C \u00b7 " + chargeModelKw + " kW")
        : "Now \u2014"
    readonly property string marker21Text: chargeModelKw21 >= 0
        ? ("21\u00b0C \u00b7 " + chargeModelKw21 + " kW")
        : "21\u00b0C \u2014"
    readonly property bool chargeModelAvailable: chargeModelKw >= 0 || chargeModelKw21 >= 0

    function telemetryDownText() {
        if (telemetryReason === "feed_missing") return "Telemetry feed missing"
        if (telemetryReason === "feed_stale") return "Telemetry feed stale"
        if (telemetryReason === "invalid") return "Telemetry invalid"
        return "Telemetry degraded"
    }

    function reasonText(reason) {
        if (!reason) return ""
        if (reason === "feed_missing") return "Telemetry feed missing"
        if (reason === "feed_stale") return "Telemetry feed stale"
        if (reason === "invalid") return "Telemetry invalid"
        if (reason === "cable_plugged") return "Unplug the charging cable first"
        if (reason === "busy") return "Busy \u2014 try again"
        if (reason === "cooldown") return "Wait a moment and try again"
        if (reason === "no_response") return "Did not respond \u2014 check the door"
        if (reason === "send_failed") return "Command could not be sent"
        return "Blocked by the vehicle \u2014 try again"
    }

    function warmEtaText() {
        if (tempHigh) return strings.targetReached
        if (eta21S < 0) return "\u2014"
        if (eta21S === 0) return strings.targetReached
        if (eta21S < 60) return eta21S + " s"
        var m = Math.round(eta21S / 60)
        if (m < 60) return m + " min"
        var h = Math.floor(m / 60)
        var r = m % 60
        return h + " h " + (r < 10 ? "0" : "") + r
    }

    function warmEtaRangeText() {
        if (tempHigh) return ""
        if (eta21S < 0) return ""
        if (eta21S === 0) return ""
        if (eta21S < 120) {
            var loS = Math.max(1, etaLowS)
            var hiS = Math.max(loS, etaHighS)
            return loS + "\u2013" + hiS + " s"
        }
        var lo = Math.max(1, Math.round(etaLowS / 60))
        var hi = Math.max(lo, Math.round(etaHighS / 60))
        return lo + "\u2013" + hi + " min"
    }

    function etaLabelText() {
        return preheatOn ? strings.etaLabel : strings.etaIfStarted
    }

    function etaSourceText() {
        if (modelStale) return "Model unavailable \u2014 retrying"
        if (etaSource === "model") return "Model from your preheat sessions"
        if (etaSource === "model-any") return "Model, mixed ambient bands"
        if (etaSource === "2c") return "Live 2\u00b0C span"
        if (etaSource === "1c") return "Live 1\u00b0C span"
        if (etaSource === "5c") return "Live 5\u00b0C trend (not used for ETA)"
        if (etaSource === "reached") return "Target reached"
        return "Needs two full preheats for a model"
    }

    function modelSourceText() {
        if (modelStale) return "Estimate unavailable \u2014 retrying"
        var base = chargeModelValid
                   ? ("Estimate \u00b7 " + statsSessions + " DC sessions")
                   : "Not enough data at this temperature and SoC"
        if (chargeModelSource === "nearest" || chargeModel21Source === "nearest")
            base += " \u00b7 nearest cell"
        return base
    }

    function markerSourceText(source, n) {
        if (modelStale) return "unavailable"
        if (source === "nearest") return "nearest cell \u00b7 " + n + " samples"
        if (source === "model") return "model \u00b7 " + n + " samples"
        return "no data"
    }

    function preheatHintText() {
        if (!serviceOk) return "Service unavailable"
        if (preheatPending) return strings.sending
        if (heaterState === "stopping") return "Wait for the stop to complete"
        if (stopUnconfirmed) return "Tap Stop again \u2014 the heater may still be on"
        if (preheatOn) return "Tap to stop at any time"
        // Degraded required telemetry blocks Start even when the factory
        // READY gate passes (issue #24); the Stop affordance above stays.
        if (!telemetryOk) return telemetryDownText() + " \u2014 Start blocked"
        // The daemon's refusal is the most specific reason; the READY gate
        // and the SoC/utility advisories follow.
        if (blockReason) return "Blocked: " + reasonText(blockReason)
        if (tempHigh) return "Battery is at or above 21 \u00b0C"
        if (!ready) return "Put the car in READY to start"
        if (socLow) return "Below 20% \u2014 preheat may be refused"
        if (utility) return "Utility mode \u2014 preheat may be refused"
        if (charging) return "Charging \u2014 preheat may be refused"
        return "Warms the pack to 21 \u00b0C"
    }

    function preheatButtonText() {
        if (preheatPending) return strings.sending
        if (heaterState === "stopping") return "Stopping\u2026"
        if (preheatOn) return strings.stop
        if (!ready || tempHigh || blockReason || !telemetryOk) return strings.startBlocked
        return strings.start
    }

    function preheatButtonEnabled() {
        // Stop stays available while preheating even on degraded telemetry
        // (the heater may be running); only Start is gated on the daemon's
        // required-telemetry health (issue #24).
        return serviceOk && !preheatPending && heaterState !== "stopping"
               && (preheatOn
                   || (!blockReason && telemetryOk && ready && !tempHigh))
    }

    readonly property var warnings: {
        var w = []
        // Actionable failures first so routine READY/SoC notes cannot hide
        // them behind "+N more".
        if (blockReason)
            w.push("Preheat request blocked: " + reasonText(blockReason) + ".")
        if (serviceOk && !telemetryOk)
            w.push(telemetryDownText() + " \u2014 preheat Start is blocked until the feed recovers.")
        if (doorBlockLocal)
            w.push("Charge door: " + reasonText(doorBlockLocal) + ".")
        if (heaterState === "timeout")
            w.push("Preheating did not start. Retry or check the vehicle.")
        if (stopUnconfirmed)
            w.push("Stop not confirmed \u2014 the heater may still run. Tap Stop again.")
        if (heaterState === "stopped_by_vehicle"
                || daemonMessage === "stopped_by_vehicle")
            w.push("Preheating stopped by the vehicle.")
        if (doorMessage === "no_response")
            w.push("Charge door did not respond. Check the door and retry.")
        if (doorMessage === "send_failed")
            w.push("Charge door command could not be sent.")
        if (statsState === "error")
            w.push("Statistics storage error \u2014 model data may not persist.")
        if (!ready)
            w.push("Put the car in READY (green light) to start.")
        if (utility)
            w.push("Utility mode is active.")
        if (socLow)
            w.push("Battery is below 20%.")
        if (tempHigh)
            w.push(preheatOn
                   ? "Battery is at or above 21 \u00b0C \u2014 stopping is still allowed."
                   : "Start blocked: battery is at or above 21 \u00b0C.")
        if (charging)
            w.push("Charging \u2014 manual preheat may be refused.")
        return w
    }

    Component.onCompleted: {
        if (liveGearText !== "")
            lastGearText = liveGearText
    }

    function clearModelSnapshot() {
        modelStale = true
        chargeCurve = []
        preheatCurve = ({})
        chargeLiveCurve = ({})
        curveSoc = 0
        curveSocValid = false
        modelTempC = 0
        chargeModelKw = -1
        chargeModelKw21 = -1
        chargeModelN = 0
        chargeModel21N = 0
        chargeModelSource = "none"
        chargeModel21Source = "none"
        chargeModelValid = false
        eta21S = -1
        etaLowS = -1
        etaHighS = -1
        etaSource = "none"
        chart.requestPaint()
        preheatChart.requestPaint()
    }

    // ---- daemon I/O ---------------------------------------------------
    function applyStatus(d) {
        heaterState = d.state
        precondRaw = d.precond_raw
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
        // Required-telemetry health (issue #24): the daemon gates "ok" on
        // the feed being present, fresh and carrying a valid min-cell
        // temperature; surface it instead of trusting any HTTP 200.
        telemetryOk = d.ok !== false
        telemetryReason = (typeof d.telemetry_reason === "string") ? d.telemetry_reason : ""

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
        daemonDoorAllowed = d.door_allowed !== false
        daemonDoorBlock = d.door_block_reason || ""
        if (daemonDoorAllowed && !daemonDoorBlock) doorBlockLocal = ""
        if (d.blocked !== true && !preheatPending) blockReason = ""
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

        var s = d.stats || {}
        chargeKw = (typeof s.charge_kw === "number") ? s.charge_kw : 0
        chargeKwValid = s.charge_kw_valid === true
        ambientC = (typeof s.ambient_c === "number") ? s.ambient_c : 0
        ambientValid = s.ambient_valid === true
        daemonHeatW = (typeof s.heat_w === "number") ? s.heat_w : 0
        daemonHeatValid = s.heat_w_valid === true
        heatTrusted = s.heat_trusted === true
        // The chart, curve and both markers must be one /model snapshot.  If
        // that endpoint is unavailable, clear the whole snapshot rather than
        // mixing fresh status markers with an older curve/SoC.
        if (Date.now() - modelFetchedAt > 3000 && !modelStale)
            clearModelSnapshot()
        modelVersion = (typeof s.model_version === "number") ? s.model_version : 0
        statsSessions = (typeof s.stats_sessions === "number") ? s.stats_sessions : 0
        statsSamples = (typeof s.stats_samples === "number") ? s.stats_samples : 0
        statsState = s.stats_state || "ok"

        if (d.stats_export_state === "saving") {
            statsExportState = "saving"
            statsExportMessage = d.stats_export_message || ""
        } else if (d.stats_export_state === "ok") {
            statsExportState = "ok"
            statsExportMessage = d.stats_export_message || ""
        } else if (d.stats_export_state === "error") {
            statsExportState = "error"
            statsExportMessage = d.stats_export_message || ""
        } else if (statsExportState !== "saving") {
            statsExportState = "idle"
            statsExportMessage = ""
        }
    }

    function applyModel(d) {
        if (typeof d.soc_pct === "number") curveSoc = d.soc_pct
        curveSocValid = d.model_soc_valid === true
        if (typeof d.model_temp_c === "number") modelTempC = d.model_temp_c
        if (typeof d.charge_model_kw === "number") chargeModelKw = d.charge_model_kw
        if (typeof d.charge_model_kw_21 === "number") chargeModelKw21 = d.charge_model_kw_21
        if (typeof d.charge_model_n === "number") chargeModelN = d.charge_model_n
        if (typeof d.charge_model_21_n === "number") chargeModel21N = d.charge_model_21_n
        if (d.charge_model_source) chargeModelSource = d.charge_model_source
        if (d.charge_model_21_source) chargeModel21Source = d.charge_model_21_source
        if (typeof d.charge_model_valid === "boolean") chargeModelValid = d.charge_model_valid
        if (typeof d.eta_21c_s === "number") eta21S = d.eta_21c_s
        if (typeof d.eta_low_s === "number") etaLowS = d.eta_low_s
        if (typeof d.eta_high_s === "number") etaHighS = d.eta_high_s
        if (d.eta_source) etaSource = d.eta_source
        if (typeof d.model_version === "number") modelVersion = d.model_version
        chargeCurve = d.charge_curve || []
        preheatCurve = d.preheat_curve || ({})
        chargeLiveCurve = d.charge_live_curve || ({})
        modelStale = false
        modelFetchedAt = Date.now()
        chart.requestPaint()
        preheatChart.requestPaint()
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
                        if (Date.now() - modelFetchedAt > 1000) refreshModel()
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

    function refreshModel() {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status !== 200) return
            try {
                applyModel(JSON.parse(xhr.responseText))
            } catch (e) {}
        }
        xhr.open("GET", "http://127.0.0.1:8088/model")
        xhr.send()
    }

    function postEnv() {
        if (!serviceOk) return
        var q = []
        if (outsideTempNumber > -50) q.push("ambient_c=" + outsideTempNumber)
        if (heatInstantW >= 0) q.push("heat_w=" + Math.round(heatInstantW))
        if (q.length === 0) return
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {}
        xhr.open("POST", "http://127.0.0.1:8088/env?" + q.join("&"))
        xhr.send()
    }

    function refreshConsole() {
        if (!detailsOpen) return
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
        var isExport = path === "/stats/export"
        if (isExport) {
            statsExportState = "saving"
            statsExportMessage = ""
        }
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
                        root.preheatPending = false
                        root.preheatClearTimer.stop()
                        if (xhr.status !== 200) root.preheatRequested = false
                    }
                    if (isDoor) root.doorBlockLocal = reason
                }
                if (isExport) {
                    var er = {}
                    try { er = JSON.parse(xhr.responseText) } catch (e) {}
                    if (xhr.status === 200 && er.ok === true) {
                        statsExportState = "saving"
                        statsExportMessage = ""
                    } else {
                        statsExportState = "error"
                        statsExportMessage = er.error || ("http " + xhr.status)
                    }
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
        if (!serviceOk || preheatPending || heaterState === "stopping") return
        var wantOn = !preheatOn
        if (wantOn && (!ready || tempHigh || !telemetryOk)) return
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
        if (stopUnconfirmed) return "Stop not confirmed"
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
        if (stopUnconfirmed)
            return "Stop was not confirmed \u2014 the heater may still be running"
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
                   ? "Battery care " + heatInstantText + " \u00b7 next check in " + etaS + " s"
                   : "Battery heater \u00b7 next check in " + etaS + " s"
        if (heatInstantW >= 0)
            return "Battery care " + heatInstantText
        if (preheatRequested) return "Waiting for the BMS"
        return "Battery heater"
    }

    function doorSubText() {
        if (!serviceOk) return "--"
        if (doorBlockText) return reasonText(doorBlockText)
        if (doorBusy) return doorMessage === "closing" ? "Closing\u2026" : "Opening\u2026"
        if (doorKnown) {
            if (doorState === 1)
                return doorConfirmed ? "Open" : "Request sent \u00b7 open unconfirmed"
            if (doorState === 2)
                return doorConfirmed ? "Closed" : "Request sent \u00b7 close unconfirmed"
        }
        return "Tap to open"
    }

    function debugText() {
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
                   + "   \u00b7   Model v" + root.modelVersion
                   + " (" + root.statsSessions + " DC, " + root.statsSamples + " samples)"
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
        line += "   \u00b7   Stats " + root.statsState
        return line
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

    Timer {
        interval: 10000
        running: root.envHeartbeatActive
        repeat: true
        onTriggered: root.postEnv()
    }

    Timer {
        interval: 2000
        running: root.visible && root.detailsOpen
        repeat: true
        triggeredOnStart: true
        onTriggered: root.refreshConsole()
    }

    // ---- background: the stock themed home background (styleguide §3) ----
    Q_ThemeImage {
        anchors.fill: parent
        themeSource: AppHomeModel.isWideScr
                      ? defineModel.home_main_bg_01 : defineModel.home_main_bg_02
    }

    // App bar. The page lives inside the adapter's clipped 630 px band, so it
    // carries its own 64 px header instead of the 90 px stock submenu bar.
    Rectangle {
        id: headerBar
        z: 2
        x: 0
        y: 0
        width: root.width
        height: root.headerH
        color: theme.surface
    }
    Rectangle {
        z: 2
        x: 0
        y: root.headerH - 1
        width: root.width
        height: 1
        color: theme.border
    }

    Item {
        id: header
        z: 3
        x: root.pageMargin
        y: 0
        width: root.contentW
        height: root.headerH

        Image {
            id: headerIcon
            x: 0
            y: (root.headerH - 44) / 2
            width: 44
            height: 44
            smooth: true
            source: Qt.resolvedUrl("../../../component/scourge-packages/battery/assets/battery_icon_n.png")
        }

        QText {
            id: title
            x: 60
            y: 6
            text: root.strings.title
            font.pixelSize: ConstantModel.FONT_SIZE_42
            textBold: true
            color: theme.text
        }

        Row {
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: 12
            height: 52

            // Notices are progressive disclosure: a count in the bar, the
            // full list in Details. No permanent warning card on the page.
            Rectangle {
                id: noticesButton
                visible: root.warnings.length > 0
                width: noticesLabel.implicitWidth + 32
                height: 52
                color: noticesMouse.pressed && noticesPress ? theme.warningWash
                                                            : "transparent"
                border.width: 1
                border.color: theme.warning
                radius: 2
                property bool noticesPress: false

                QText {
                    id: noticesLabel
                    anchors.centerIn: parent
                    text: root.warnings.length === 1
                          ? "1 notice" : root.warnings.length + " notices"
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.warning
                }
                MouseArea {
                    id: noticesMouse
                    anchors.fill: parent
                    onPressed: noticesButton.noticesPress = true
                    onPositionChanged:
                        if (!containsMouse) noticesButton.noticesPress = false
                    onReleased: {
                        if (noticesButton.noticesPress) {
                            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                            root.detailsOpen = true
                            root.refreshConsole()
                        }
                        noticesButton.noticesPress = false
                    }
                }
            }

            Item {
                width: statusRow.width
                height: 52
                Row {
                    id: statusRow
                    spacing: 8
                    anchors.verticalCenter: parent.verticalCenter
                    Rectangle {
                        width: 8
                        height: 8
                        radius: 4
                        anchors.verticalCenter: parent.verticalCenter
                        color: root.statusTone
                    }
                    QText {
                        text: root.statusText
                        font.pixelSize: ConstantModel.FONT_SIZE_24
                        color: root.serviceOk ? theme.secondary : theme.danger
                    }
                }
            }

            Rectangle {
                id: detailsButton
                property bool pressActive: false
                width: detailsLabel.implicitWidth + 40
                height: 52
                color: detailsMouse.pressed && pressActive
                       ? theme.surfacePressed : "transparent"
                border.width: 1
                border.color: theme.border
                radius: 2

                QText {
                    id: detailsLabel
                    anchors.centerIn: parent
                    text: root.strings.details
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.text
                }
                MouseArea {
                    id: detailsMouse
                    anchors.fill: parent
                    onPressed: detailsButton.pressActive = true
                    onPositionChanged:
                        if (!containsMouse) detailsButton.pressActive = false
                    onReleased: {
                        if (detailsButton.pressActive) {
                            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                            root.detailsOpen = true
                            root.refreshConsole()
                        }
                        detailsButton.pressActive = false
                    }
                }
            }

            Rectangle {
                id: homeButton
                property bool pressActive: false
                width: homeLabel.implicitWidth + 40
                height: 52
                color: homeMouse.pressed && pressActive
                       ? theme.surfacePressed : "transparent"
                border.width: 1
                border.color: theme.border
                radius: 2

                QText {
                    id: homeLabel
                    anchors.centerIn: parent
                    text: root.strings.home
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.text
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
                            root.close()
                        }
                        homeButton.pressActive = false
                    }
                }
            }
        }
    }

    Item {
        id: content
        z: 2
        x: root.pageMargin
        y: root.bodyTop
        width: root.contentW
        height: root.bodyH

        // ---- primary band: preheat decision + temperature runway --------
        Rectangle {
            id: band
            x: 0
            y: 0
            width: parent.width
            height: root.bandH
            color: theme.surface
            border.width: 1
            border.color: theme.border
            radius: 2

            Item {
                id: bandLeft
                x: 24
                y: 16
                width: band.width * root.bandTextShare - 48
                height: band.height - 32

                QText {
                    id: bandTitle
                    text: root.strings.preheatTitle
                    font.pixelSize: ConstantModel.FONT_SIZE_33
                    color: theme.text
                }

                Rectangle {
                    id: stateChip
                    x: bandTitle.width + 16
                    y: 0
                    width: stateLabel.implicitWidth + 24
                    height: 36
                    radius: 2
                    color: !root.serviceOk ? theme.surfaceAlt
                         : (root.heaterState === "timeout" || root.stopUnconfirmed)
                           ? theme.warningWash
                           : (root.preheatOn ? theme.successWash : theme.surfaceAlt)
                    border.width: 1
                    border.color: root.heaterChipTone
                    QText {
                        id: stateLabel
                        anchors.centerIn: parent
                        text: root.heaterChipText
                        font.pixelSize: ConstantModel.FONT_SIZE_21
                        color: (root.heaterState === "timeout" || root.stopUnconfirmed)
                               ? theme.warningInk
                               : (root.preheatOn ? theme.successInk : theme.muted)
                    }
                }

                QText {
                    id: etaValue
                    y: 36
                    text: root.warmEtaText()
                    font.pixelSize: root.etaNumeric ? ConstantModel.FONT_SIZE_80
                                                    : ConstantModel.FONT_SIZE_42
                    textBold: true
                    color: root.eta21S < 0 ? theme.muted
                         : (root.preheatOn ? theme.success : theme.text)
                }

                QText {
                    id: etaRange
                    x: etaValue.x + etaValue.width + 14
                    y: root.etaNumeric ? 74 : 52
                    text: root.warmEtaRangeText()
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.muted
                }

                QText {
                    id: etaCaption
                    y: 136
                    width: parent.width
                    text: root.etaCaptionText
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.secondary
                    elide: Text.ElideRight
                }

                QText {
                    id: preheatHint
                    y: 164
                    width: parent.width
                    text: root.preheatHintLine
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: root.preheatHintTone
                    elide: Text.ElideRight
                }

                Rectangle {
                    id: preheatButton
                    property bool pressActive: false
                    property bool buttonEnabled: root.preheatButtonEnabled()
                    x: parent.width - 220
                    y: 44
                    width: 220
                    height: 78
                    radius: 2
                    color: {
                        if (!buttonEnabled) return theme.surfaceAlt
                        if (root.preheatOn)
                            return preheatMouse.pressed && pressActive
                                   ? theme.surfacePressed : theme.text
                        return preheatMouse.pressed && pressActive
                               ? theme.accentPressed : theme.accent
                    }
                    border.width: buttonEnabled ? 0 : 1
                    border.color: theme.border

                    QText {
                        anchors.centerIn: parent
                        text: root.preheatButtonText()
                        font.pixelSize: ConstantModel.FONT_SIZE_27
                        textBold: true
                        color: !preheatButton.buttonEnabled ? theme.disabledText
                             : (root.preheatOn ? theme.surface : theme.accentInk)
                    }

                    MouseArea {
                        id: preheatMouse
                        anchors.fill: parent
                        enabled: preheatButton.buttonEnabled
                        onPressed: preheatButton.pressActive = true
                        onPositionChanged:
                            if (!containsMouse) preheatButton.pressActive = false
                        onReleased: {
                            if (preheatButton.pressActive) {
                                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                                root.togglePreheat()
                            }
                            preheatButton.pressActive = false
                        }
                    }
                }
            }

            // Pack-temperature runway: where the pack is, where 21 °C is,
            // and how long the warm-up is projected to take. One diagram,
            // not a second card.
            Item {
                id: runway
                visible: !root.preheatCurveAvailable
                x: band.width * root.bandTextShare + 12
                y: 16
                width: band.width * (1 - root.bandTextShare) - 36
                height: band.height - 32

                readonly property real xMin: -10
                readonly property real xMax: 30
                readonly property real axisY: 86
                readonly property bool valid: root.battValid
                readonly property real tempC: valid
                    ? Math.max(xMin, Math.min(xMax, root.battMin)) : 0
                readonly property real curX: (tempC - xMin) / (xMax - xMin) * width
                readonly property real targetX: (21 - xMin) / (xMax - xMin) * width

                function xOf(t) {
                    return (t - xMin) / (xMax - xMin) * width
                }

                Rectangle {
                    x: 0
                    y: runway.axisY
                    width: runway.width
                    height: 2
                    color: theme.border
                }

                Repeater {
                    model: 5
                    Rectangle {
                        x: runway.xOf(-10 + index * 10)
                        y: runway.axisY - 5
                        width: 1
                        height: 12
                        color: theme.borderStrong
                    }
                }

                // The gap the heater still has to close.
                Rectangle {
                    visible: runway.valid && runway.tempC < 21
                    x: Math.min(runway.curX, runway.targetX)
                    y: runway.axisY - 2
                    width: Math.abs(runway.targetX - runway.curX)
                    height: 6
                    color: theme.accentWash
                }

                Rectangle {
                    visible: runway.valid
                    x: Math.min(runway.curX, runway.targetX)
                    y: runway.axisY - 2
                    width: Math.abs(runway.targetX - runway.curX)
                    height: 2
                    color: theme.accent
                    opacity: 0.5
                }

                Rectangle {
                    visible: runway.valid
                    x: runway.curX - 5
                    y: runway.axisY - 5
                    width: 10
                    height: 10
                    radius: 5
                    color: theme.accent
                }
                Rectangle {
                    visible: runway.valid
                    x: runway.curX - 1
                    y: runway.axisY - 22
                    width: 2
                    height: 18
                    color: theme.accent
                }

                Rectangle {
                    x: runway.targetX - 1
                    y: runway.axisY - 52
                    width: 2
                    height: 52
                    color: theme.success
                }

                QText {
                    x: Math.max(0, Math.min(runway.width - 80, runway.targetX - 40))
                    y: 4
                    width: 80
                    text: root.strings.target
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.success
                    horizontalAlignment: Text.AlignHCenter
                }

                QText {
                    x: Math.max(0, Math.min(runway.width - 150, runway.curX - 75))
                    y: 102
                    width: 150
                    text: runway.valid ? (root.battMin + " \u00b0C") : "--"
                    font.pixelSize: ConstantModel.FONT_SIZE_42
                    textBold: true
                    color: root.tempHigh ? theme.warning : theme.text
                    horizontalAlignment: Text.AlignHCenter
                }
                QText {
                    x: Math.max(0, Math.min(runway.width - 150, runway.curX - 75))
                    y: 152
                    width: 150
                    visible: !root.serviceOk && runway.valid
                    text: "Last known"
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                    horizontalAlignment: Text.AlignHCenter
                }

                QText {
                    y: 92
                    visible: !runway.valid || runway.tempC > runway.xMin + 3
                    text: runway.xMin + "\u00b0"
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                }
                QText {
                    x: runway.width - width
                    y: 92
                    visible: !runway.valid || runway.tempC < runway.xMax - 3
                    text: runway.xMax + "\u00b0"
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                }

                QText {
                    x: Math.max(0, Math.min(runway.width - 180,
                                            (runway.curX + runway.targetX) / 2 - 90))
                    y: 54
                    width: 180
                    visible: runway.valid && root.etaNumeric && root.eta21S > 0
                             && runway.targetX - runway.curX > 96
                    text: root.warmEtaText()
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.secondary
                    horizontalAlignment: Text.AlignHCenter
                }
            }

            // Raw preheat curve from the daemon's compact session log.
            // Shown in place of the static runway once a session curve exists.
            Item {
                id: preheatChartArea
                visible: root.preheatCurveAvailable
                x: runway.x
                y: runway.y
                width: runway.width
                height: runway.height
                property bool night: theme.night
                onNightChanged: preheatChart.requestPaint()

                Canvas {
                    id: preheatChart
                    anchors.fill: parent
                    onPaint: {
                        var ctx = getContext("2d")
                        root.paintPreheatChart(ctx, width, height)
                    }
                    onWidthChanged: requestPaint()
                    onHeightChanged: requestPaint()
                }

                QText {
                    x: 0
                    y: 0
                    text: root.preheatCurveCaption
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                }

                QText {
                    anchors.right: parent.right
                    y: -4
                    text: root.battValid ? "Now " + root.battMin + " \u00b0C" : "--"
                    font.pixelSize: ConstantModel.FONT_SIZE_27
                    textBold: true
                    color: root.tempHigh ? theme.warning : theme.text
                }
            }
        }

        // ---- DC charge power: now vs the 21 °C target -------------------
        Rectangle {
            id: dcPanel
            x: 0
            y: root.bandH + root.gap
            width: root.dcW
            height: root.bottomH
            color: theme.surface
            border.width: 1
            border.color: theme.border
            radius: 2

            QText {
                x: 20
                y: 16
                text: root.chargeLiveMode ? root.strings.chargeSessionTitle
                                          : root.strings.chargeTitle
                font.pixelSize: ConstantModel.FONT_SIZE_33
                color: theme.text
            }

            Rectangle {
                anchors.right: parent.right
                anchors.rightMargin: 20
                y: 16
                width: chargeChipLabel.implicitWidth + 24
                height: 36
                radius: 2
                color: root.chargeChipActive ? theme.successWash : "transparent"
                border.width: 1
                border.color: root.chargeChipActive ? theme.success : theme.border
                QText {
                    id: chargeChipLabel
                    anchors.centerIn: parent
                    text: root.chargeChipText
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: root.chargeChipActive ? theme.successInk : theme.muted
                }
            }

            Item {
                id: nowBlock
                visible: !root.chargeLiveMode && root.hasChargeModel
                x: 20
                y: 52
                width: dcPanel.width * 0.40 - 24
                height: 74
                QText {
                    y: 0
                    text: root.strings.predictedNow
                          + (root.chargeModelKw >= 0
                             ? " \u00b7 " + root.modelTempC + " \u00b0C" : "")
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.secondary
                }
                QText {
                    y: 22
                    text: root.kwText(root.chargeModelKw)
                    font.pixelSize: ConstantModel.FONT_SIZE_60
                    textBold: true
                    color: root.chargeModelKw >= 0 ? theme.text : theme.muted
                }
            }

            Rectangle {
                visible: root.hasChargeChart
                x: dcPanel.width * 0.40
                y: 56
                width: 1
                height: 64
                color: theme.divider
            }

            Item {
                id: targetBlock
                visible: !root.chargeLiveMode && root.hasChargeModel
                x: dcPanel.width * 0.40 + 20
                y: 52
                width: dcPanel.width * 0.36 - 24
                height: 74
                QText {
                    y: 0
                    text: root.strings.at21
                          + (root.gainKwText !== ""
                             ? " \u00b7 " + root.gainKwText : "")
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.secondary
                }
                QText {
                    y: 22
                    text: root.kwText(root.chargeModelKw21)
                    font.pixelSize: ConstantModel.FONT_SIZE_60
                    textBold: true
                    color: root.chargeModelKw21 >= 0 ? theme.success : theme.muted
                }
            }

            Item {
                id: liveNowBlock
                visible: root.chargeLiveMode
                x: 20
                y: 52
                width: dcPanel.width * 0.40 - 24
                height: 74
                QText {
                    y: 0
                    text: "Charging now"
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.secondary
                }
                QText {
                    y: 22
                    text: root.chargeKwValid
                          ? root.chargeKw.toFixed(0) + " kW" : "\u2014"
                    font.pixelSize: ConstantModel.FONT_SIZE_60
                    textBold: true
                    color: root.chargeKwValid ? theme.text : theme.muted
                }
            }

            Item {
                id: liveSummaryBlock
                visible: root.chargeLiveMode
                x: dcPanel.width * 0.40 + 20
                y: 52
                width: dcPanel.width * 0.60 - 40
                height: 94
                QText {
                    width: parent.width
                    text: "This session \u00b7 "
                          + root.formatElapsed(root.chargeLiveElapsedS)
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.secondary
                    elide: Text.ElideRight
                }
                QText {
                    y: 22
                    text: root.chargeLiveEnergyKwh.toFixed(1) + " kWh"
                    font.pixelSize: ConstantModel.FONT_SIZE_60
                    textBold: true
                    color: theme.success
                }
                QText {
                    width: parent.width
                    y: 84
                    text: "peak " + root.chargeLivePeakKw.toFixed(0) + " kW \u00b7 "
                          + root.chargeLiveStartSoc.toFixed(0) + "% \u2192 "
                          + (root.socValid ? root.socPct.toFixed(0) + "%" : "--")
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                    elide: Text.ElideRight
                }
            }

            Item {
                id: chartArea
                // The Canvas paints colours, so it must be told when the
                // theme flips; the QML trees rebind on their own.
                property bool night: theme.night
                onNightChanged: chart.requestPaint()
                x: 20
                y: root.hasChargeChart ? (root.chargeLiveMode ? 168 : 152) : 90
                width: parent.width - 40
                height: parent.height - y - 20

                Canvas {
                    id: chart
                    anchors.fill: parent
                    visible: root.hasChargeChart

                    onPaint: {
                        var ctx = getContext("2d")
                        var w = width
                        var h = height
                        ctx.clearRect(0, 0, w, h)
                        if (w < 80 || h < 50) return
                        if (root.chargeLiveMode) {
                            root.paintChargeLiveChart(ctx, w, h)
                            return
                        }

                        var padL = 46
                        var padR = 22
                        var padT = 18
                        var padB = 30
                        var cw = w - padL - padR
                        var ch = h - padT - padB
                        if (cw < 40 || ch < 20) return

                        var xMin = -10
                        var xMax = 40
                        var maxKw = 100
                        var i
                        var pts = []
                        for (i = 0; i < root.chargeCurve.length; i++) {
                            var p = root.chargeCurve[i]
                            if (!p || p.length < 2) continue
                            var pt = p[0]
                            var pk = p[1]
                            pts.push([pt, pk])
                            if (pk > maxKw) maxKw = pk
                            if (pt < xMin) xMin = Math.max(-20, pt)
                            if (pt > xMax) xMax = Math.min(60, pt)
                        }
                        if (root.chargeModelKw > maxKw) maxKw = root.chargeModelKw
                        if (root.chargeModelKw21 > maxKw) maxKw = root.chargeModelKw21
                        maxKw = Math.ceil(maxKw * 1.15 / 50) * 50
                        if (maxKw < 100) maxKw = 100
                        if (maxKw > 250) maxKw = 250
                        xMin = Math.floor(xMin / 10) * 10
                        xMax = Math.ceil(xMax / 10) * 10
                        if (xMax - xMin < 20) xMax = xMin + 20

                        function xOf(t) {
                            return padL + (t - xMin) / (xMax - xMin) * cw
                        }
                        function yOf(k) {
                            return padT + ch - (k / maxKw) * ch
                        }

                        ctx.lineWidth = 1
                        // Use the page's own face: HKMC_FONT_R on the car,
                        // the host default in the offscreen test.
                        var chartFamily = title.font.family
                        if (!chartFamily) chartFamily = "sans-serif"
                        ctx.font = "21px '" + chartFamily + "'"
                        ctx.textBaseline = "middle"
                        ctx.textAlign = "right"
                        var step = maxKw <= 100 ? 50 : 100
                        for (var kw = 0; kw <= maxKw; kw += step) {
                            var yy = yOf(kw)
                            ctx.strokeStyle = theme.divider
                            ctx.beginPath()
                            ctx.moveTo(padL, yy)
                            ctx.lineTo(padL + cw, yy)
                            ctx.stroke()
                            ctx.fillStyle = theme.muted
                            ctx.fillText(String(kw), padL - 8, yy)
                        }
                        ctx.textAlign = "center"
                        ctx.textBaseline = "top"
                        for (var temp = xMin; temp <= xMax; temp += 10) {
                            var xx = xOf(temp)
                            ctx.strokeStyle = theme.divider
                            ctx.beginPath()
                            ctx.moveTo(xx, padT)
                            ctx.lineTo(xx, padT + ch)
                            ctx.stroke()
                            ctx.fillStyle = theme.muted
                            ctx.fillText(temp + "\u00b0", xx, padT + ch + 7)
                        }

                        // 21 C target guide.
                        var targetX = xOf(21)
                        if (targetX >= padL && targetX <= padL + cw) {
                            ctx.strokeStyle = theme.success
                            ctx.globalAlpha = 0.5
                            ctx.beginPath()
                            ctx.moveTo(targetX, padT)
                            ctx.lineTo(targetX, padT + ch)
                            ctx.stroke()
                            ctx.globalAlpha = 1
                            ctx.fillStyle = theme.success
                            ctx.textAlign = "center"
                            ctx.textBaseline = "top"
                            ctx.fillText("21\u00b0", targetX, 0)
                        }

                        // Curve. Start a new segment when a 1 C bin is
                        // missing instead of drawing a false straight line.
                        if (pts.length > 0) {
                            ctx.strokeStyle = theme.accent
                            ctx.lineWidth = 3
                            ctx.lineCap = "round"
                            var segment = false
                            ctx.beginPath()
                            for (i = 0; i < pts.length; i++) {
                                var px = xOf(pts[i][0])
                                var py = yOf(pts[i][1])
                                if (i > 0 && pts[i][0] - pts[i - 1][0] > 1.1) {
                                    ctx.stroke()
                                    ctx.beginPath()
                                    segment = false
                                }
                                if (!segment) {
                                    ctx.moveTo(px, py)
                                    segment = true
                                } else {
                                    ctx.lineTo(px, py)
                                }
                            }
                            ctx.stroke()
                            ctx.fillStyle = theme.accent
                            for (i = 0; i < pts.length; i++) {
                                ctx.beginPath()
                                ctx.arc(xOf(pts[i][0]), yOf(pts[i][1]), 4, 0,
                                        2 * Math.PI, false)
                                ctx.fill()
                            }
                        }

                        // Cross: prediction at the current temperature.
                        if (root.chargeModelKw >= 0) {
                            var mx = xOf(root.modelTempC)
                            var my = yOf(root.chargeModelKw)
                            var r = 8
                            ctx.strokeStyle = theme.text
                            ctx.lineWidth = 3
                            ctx.lineCap = "round"
                            ctx.beginPath()
                            ctx.moveTo(mx - r, my - r)
                            ctx.lineTo(mx + r, my + r)
                            ctx.moveTo(mx + r, my - r)
                            ctx.lineTo(mx - r, my + r)
                            ctx.stroke()
                        }

                        // Ring: prediction at 21 C for the same SoC.
                        if (root.chargeModelKw21 >= 0) {
                            var rx = xOf(21)
                            var ry = yOf(root.chargeModelKw21)
                            ctx.strokeStyle = theme.success
                            ctx.lineWidth = 3
                            ctx.beginPath()
                            ctx.arc(rx, ry, 10, 0, 2 * Math.PI, false)
                            ctx.stroke()
                        }
                    }

                    onWidthChanged: requestPaint()
                    onHeightChanged: requestPaint()
                }

                Column {
                    anchors.centerIn: parent
                    spacing: 6
                    visible: !root.hasChargeChart
                    QText {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: root.modelStale ? root.strings.modelUnavailable
                                              : root.strings.learningTitle
                        font.pixelSize: ConstantModel.FONT_SIZE_27
                        color: theme.text
                    }
                    QText {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: root.modelStale ? root.strings.retrying
                                              : root.strings.learningBody
                        font.pixelSize: ConstantModel.FONT_SIZE_21
                        color: theme.muted
                    }
                }
            }
        }

        // ---- pack facts + charge door -----------------------------------
        Rectangle {
            id: packPanel
            x: root.dcW + root.gap
            y: root.bandH + root.gap
            width: root.packW
            height: root.bottomH
            color: theme.surface
            border.width: 1
            border.color: theme.border
            radius: 2

            QText {
                x: 20
                y: 16
                text: root.strings.pack
                font.pixelSize: ConstantModel.FONT_SIZE_33
                color: theme.text
            }

            Item {
                id: socRow
                x: 20
                y: 60
                width: parent.width - 40
                height: 88
                QText {
                    y: 0
                    text: root.strings.soc
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.secondary
                }
                QText {
                    anchors.right: parent.right
                    y: -12
                    text: root.socValid ? root.socPct.toFixed(1) + "%" : "--"
                    font.pixelSize: ConstantModel.FONT_SIZE_42
                    textBold: true
                    color: root.socLow ? theme.warning : theme.text
                }
                Rectangle {
                    y: 50
                    width: parent.width
                    height: 4
                    color: theme.fillTrack
                    Rectangle {
                        width: root.socValid
                               ? Math.max(0, Math.min(1, root.socPct / 100)) * parent.width
                               : 0
                        height: parent.height
                        color: root.socLow ? theme.warning : theme.accent
                    }
                    Rectangle {
                        x: parent.width * 0.20
                        y: -3
                        width: 2
                        height: 10
                        color: theme.borderStrong
                    }
                }
                QText {
                    y: 58
                    text: root.strings.socHint
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                }
            }

            Rectangle {
                x: 20
                y: 152
                width: parent.width - 40
                height: 1
                color: theme.divider
            }

            Item {
                id: outsideRow
                x: 20
                y: 160
                width: parent.width - 40
                height: 64
                QText {
                    y: 0
                    text: root.strings.outside
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.secondary
                }
                QText {
                    anchors.right: parent.right
                    y: -8
                    text: root.outsideText
                    font.pixelSize: ConstantModel.FONT_SIZE_42
                    textBold: true
                    color: theme.text
                }
                QText {
                    y: 32
                    text: root.strings.outsideHint
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                }
            }

            Rectangle {
                x: 20
                y: 228
                width: parent.width - 40
                height: 1
                color: theme.divider
            }

            Item {
                id: doorRow
                x: 20
                y: 234
                width: parent.width - 40
                height: 56
                QText {
                    y: 0
                    text: root.strings.doorTitle
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: root.doorAllowed ? theme.secondary : theme.muted
                }
                QText {
                    y: 30
                    width: parent.width - 120
                    text: root.doorSubText()
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: root.doorBlockText ? theme.warning
                         : (root.doorAllowed ? theme.text : theme.muted)
                    elide: Text.ElideRight
                }
                BatterySwitch {
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    checked: root.serviceOk && root.doorOpen
                    switchEnabled: root.doorAllowed && !root.doorBusy
                    onToggled: root.toggleDoor()
                }
            }
        }
    }

    // ---- details sheet -------------------------------------------------
    Item {
        id: detailsSheet
        anchors.fill: parent
        z: 40
        visible: root.detailsOpen

        Rectangle {
            anchors.fill: parent
            color: theme.scrim
        }
        MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.AllButtons
            onPressed: mouse.accepted = true
            onReleased: mouse.accepted = true
            onClicked: mouse.accepted = true
        }

        Rectangle {
            id: detailsCard
            x: (parent.width - width) / 2
            y: 14
            width: Math.min(parent.width - 80, 1160)
            height: 602
            radius: 2
            color: theme.surface
            border.color: theme.border
            border.width: 1

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.AllButtons
                onPressed: mouse.accepted = true
                onReleased: mouse.accepted = true
                onClicked: mouse.accepted = true
            }

            QText {
                x: 24
                y: 16
                text: root.strings.title + " " + root.strings.details
                font.pixelSize: ConstantModel.FONT_SIZE_42
                textBold: true
                color: theme.text
            }

            Rectangle {
                id: closeButton
                property bool pressActive: false
                anchors.right: parent.right
                anchors.rightMargin: 24
                y: 18
                width: closeLabel.implicitWidth + 40
                height: 52
                color: closeMouse.pressed && pressActive
                       ? theme.surfacePressed : "transparent"
                border.color: theme.border
                border.width: 1
                radius: 2

                QText {
                    id: closeLabel
                    anchors.centerIn: parent
                    text: root.strings.close
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.text
                }
                MouseArea {
                    id: closeMouse
                    anchors.fill: parent
                    onPressed: closeButton.pressActive = true
                    onPositionChanged:
                        if (!containsMouse) closeButton.pressActive = false
                    onReleased: {
                        if (closeButton.pressActive) {
                            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                            root.detailsOpen = false
                        }
                        closeButton.pressActive = false
                    }
                }
            }

            // Left pane: options, the two exports and the model summary.
            Item {
                x: 24
                y: 88
                width: 584
                height: 430

                QText {
                    text: root.strings.options
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.muted
                }
                QText {
                    y: 34
                    width: 360
                    text: root.strings.countdown
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.text
                }
                QText {
                    y: 62
                    width: 380
                    height: 44
                    text: root.strings.countdownHint
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                    wrapMode: Text.WordWrap
                }
                BatterySwitch {
                    anchors.right: parent.right
                    y: 30
                    checked: root.dashOn
                    switchEnabled: root.serviceOk
                    onToggled: root.toggleDash()
                }

                Rectangle {
                    y: 112
                    width: parent.width
                    height: 1
                    color: theme.divider
                }

                QText {
                    y: 128
                    text: root.strings.exportStats
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.text
                }
                QText {
                    y: 192
                    width: parent.width
                    text: root.statsExportMessage !== ""
                          ? root.statsExportMessage : root.strings.exportStatsHint
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: root.statsExportState === "error" ? theme.warning : theme.muted
                    elide: Text.ElideRight
                }
                Rectangle {
                    id: exportButton
                    property bool pressActive: false
                    property bool buttonEnabled: root.serviceOk && !root.exportBusy
                    anchors.right: parent.right
                    anchors.rightMargin: 0
                    y: 128
                    width: 140
                    height: 56
                    radius: 2
                    color: exportMouse.pressed && pressActive
                           ? theme.surfacePressed : "transparent"
                    border.color: theme.border
                    border.width: 1
                    QText {
                        anchors.centerIn: parent
                        text: root.statsExportState === "saving"
                              ? root.strings.exporting
                              : (root.statsExportState === "ok"
                                 ? root.strings.exportOk
                                 : (root.statsExportState === "error"
                                    ? root.strings.exportFailed
                                    : root.strings.exportIdle))
                        font.pixelSize: ConstantModel.FONT_SIZE_21
                        color: exportButton.buttonEnabled ? theme.text : theme.disabledText
                    }
                    MouseArea {
                        id: exportMouse
                        anchors.fill: parent
                        enabled: exportButton.buttonEnabled
                        onPressed: exportButton.pressActive = true
                        onPositionChanged:
                            if (!containsMouse) exportButton.pressActive = false
                        onReleased: {
                            if (exportButton.pressActive) {
                                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                                root.post("/stats/export")
                            }
                            exportButton.pressActive = false
                        }
                    }
                }

                Rectangle {
                    y: 216
                    width: parent.width
                    height: 1
                    color: theme.divider
                }

                QText {
                    y: 232
                    text: root.strings.dumpLogs
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.text
                }
                QText {
                    y: 296
                    width: parent.width
                    text: root.dumpState === "error" && root.dumpMessage !== ""
                          ? root.dumpMessage
                          : (root.dumpDir !== ""
                             ? root.dumpDir : root.strings.dumpLogsHint)
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: root.dumpState === "error" ? theme.warning : theme.muted
                    elide: Text.ElideRight
                }
                Rectangle {
                    id: dumpButton
                    property bool pressActive: false
                    property bool buttonEnabled: root.serviceOk && !root.dumpBusy
                    anchors.right: parent.right
                    y: 232
                    width: 140
                    height: 56
                    radius: 2
                    color: dumpMouse.pressed && pressActive
                           ? theme.surfacePressed : "transparent"
                    border.color: theme.border
                    border.width: 1
                    QText {
                        anchors.centerIn: parent
                        text: root.dumpBusy ? root.strings.dumping : root.strings.dumpIdle
                        font.pixelSize: ConstantModel.FONT_SIZE_21
                        color: dumpButton.buttonEnabled ? theme.text : theme.disabledText
                    }
                    MouseArea {
                        id: dumpMouse
                        anchors.fill: parent
                        enabled: dumpButton.buttonEnabled
                        onPressed: dumpButton.pressActive = true
                        onPositionChanged:
                            if (!containsMouse) dumpButton.pressActive = false
                        onReleased: {
                            if (dumpButton.pressActive) {
                                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                                root.post("/logs/dump")
                            }
                            dumpButton.pressActive = false
                        }
                    }
                }

                Rectangle {
                    y: 320
                    width: parent.width
                    height: 1
                    color: theme.divider
                }

                QText {
                    y: 332
                    width: parent.width
                    text: root.strings.statsModel + " v" + root.modelVersion
                          + "   \u00b7   " + root.statsSessions + " sessions"
                          + "   \u00b7   " + root.statsSamples + " " + root.strings.statsSamples
                          + "   \u00b7   " + root.strings.statsState + " " + root.statsState
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: root.statsState === "error" ? theme.warning : theme.text
                    elide: Text.ElideRight
                }
                QText {
                    y: 358
                    width: parent.width
                    text: "Ambient "
                          + (root.ambientValid ? root.ambientC.toFixed(1) + " \u00b0C" : "\u2014")
                          + "   \u00b7   Battery care "
                          + (root.daemonHeatValid ? root.daemonHeatText : "\u2014")
                          + (root.heatTrusted ? " (trusted)" : " (not trusted)")
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                    elide: Text.ElideRight
                }
                QText {
                    y: 384
                    width: parent.width
                    text: "Now " + root.markerSourceText(root.chargeModelSource,
                                                        root.chargeModelN)
                          + "   \u00b7   21 \u00b0C "
                          + root.markerSourceText(root.chargeModel21Source,
                                                  root.chargeModel21N)
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: (root.chargeModelSource === "nearest"
                            || root.chargeModel21Source === "nearest")
                           ? theme.warning : theme.muted
                    elide: Text.ElideRight
                }
                QText {
                    y: 410
                    width: parent.width
                    text: "Warm-up estimate \u00b7 " + root.etaSourceText()
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                    elide: Text.ElideRight
                }
            }

            // Right pane: notices first, then the live log.
            QText {
                x: 632
                y: 88
                text: root.strings.notices
                font.pixelSize: ConstantModel.FONT_SIZE_24
                color: theme.muted
            }

            Flickable {
                id: noticesFlick
                x: 632
                y: 120
                width: 504
                height: Math.min(noticesColumn.height, 168)
                contentWidth: width
                contentHeight: noticesColumn.height
                clip: true
                boundsBehavior: Flickable.StopAtBounds

                Column {
                    id: noticesColumn
                    width: parent.width
                    spacing: 2
                    Repeater {
                        model: root.warnings.length > 0 ? root.warnings
                                                         : [root.strings.noNotices]
                        QText {
                            width: noticesColumn.width
                            text: modelData
                            font.pixelSize: ConstantModel.FONT_SIZE_24
                            color: root.warnings.length > 0 ? theme.warning : theme.muted
                            wrapMode: Text.WordWrap
                        }
                    }
                }

                Rectangle {
                    visible: noticesFlick.contentHeight > noticesFlick.height
                    x: noticesFlick.width - 3
                    width: 2
                    height: Math.max(24, noticesFlick.height * noticesFlick.height
                                     / Math.max(1, noticesFlick.contentHeight))
                    y: (noticesFlick.height - height)
                       * (noticesFlick.contentY
                          / Math.max(1, noticesFlick.contentHeight - noticesFlick.height))
                    color: theme.borderStrong
                }
            }

            Rectangle {
                id: logPanel
                x: 632
                width: 504
                y: noticesFlick.y + noticesFlick.height + 16
                height: 520 - y
                color: theme.surfaceAlt
                border.width: 1
                border.color: theme.border
                radius: 2

                QText {
                    x: 16
                    y: 10
                    text: root.strings.liveLog
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: theme.secondary
                }

                Row {
                    x: 16
                    y: 42
                    spacing: 8

                    Rectangle {
                        id: daemonTab
                        property bool pressActive: false
                        width: 108
                        height: 52
                        radius: 2
                        color: root.consoleSource === "daemon" ? theme.accentWash
                                                               : (daemonMouse.pressed
                                                                  && pressActive
                                                                  ? theme.surfacePressed
                                                                  : "transparent")
                        border.width: 1
                        border.color: root.consoleSource === "daemon" ? theme.accent
                                                                      : theme.border
                        QText {
                            anchors.centerIn: parent
                            text: root.strings.daemon
                            font.pixelSize: ConstantModel.FONT_SIZE_21
                            color: root.consoleSource === "daemon" ? theme.secondary
                                                                   : theme.muted
                        }
                        MouseArea {
                            id: daemonMouse
                            anchors.fill: parent
                            onPressed: daemonTab.pressActive = true
                            onPositionChanged:
                                if (!containsMouse) daemonTab.pressActive = false
                            onReleased: {
                                if (daemonTab.pressActive) {
                                    QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                                    root.consoleSource = "daemon"
                                    root.refreshConsole()
                                }
                                daemonTab.pressActive = false
                            }
                        }
                    }

                    Rectangle {
                        id: installTab
                        property bool pressActive: false
                        width: 108
                        height: 44
                        radius: 2
                        color: root.consoleSource === "install" ? theme.accentWash
                                                                : (installMouse.pressed
                                                                   && pressActive
                                                                   ? theme.surfacePressed
                                                                   : "transparent")
                        border.width: 1
                        border.color: root.consoleSource === "install" ? theme.accent
                                                                       : theme.border
                        QText {
                            anchors.centerIn: parent
                            text: root.strings.install
                            font.pixelSize: ConstantModel.FONT_SIZE_21
                            color: root.consoleSource === "install" ? theme.secondary
                                                                    : theme.muted
                        }
                        MouseArea {
                            id: installMouse
                            anchors.fill: parent
                            onPressed: installTab.pressActive = true
                            onPositionChanged:
                                if (!containsMouse) installTab.pressActive = false
                            onReleased: {
                                if (installTab.pressActive) {
                                    QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                                    root.consoleSource = "install"
                                    root.refreshConsole()
                                }
                                installTab.pressActive = false
                            }
                        }
                    }
                }

                Rectangle {
                    x: 12
                    y: 96
                    width: parent.width - 24
                    height: parent.height - 130
                    color: theme.surface
                    border.color: theme.divider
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
                            font.pixelSize: ConstantModel.FONT_SIZE_21
                            color: theme.secondary
                            wrapMode: Text.WrapAnywhere
                        }
                        onCountChanged: positionViewAtEnd()
                        Component.onCompleted: positionViewAtEnd()
                    }

                    QText {
                        anchors.centerIn: parent
                        visible: consoleModel.count === 0
                        text: root.strings.noLog
                        font.pixelSize: ConstantModel.FONT_SIZE_21
                        color: theme.muted
                    }
                }

                QText {
                    x: 16
                    y: parent.height - 28
                    text: "Last 40 lines \u00b7 refresh every 2 s"
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: theme.muted
                }
            }

            QText {
                x: 24
                y: 536
                width: detailsCard.width - 48
                height: 52
                text: root.debugText()
                font.pixelSize: ConstantModel.FONT_SIZE_21
                color: (root.smackOk && root.dumpState !== "error")
                       ? theme.muted : theme.warning
                wrapMode: Text.Wrap
                elide: Text.ElideRight
                clip: true
            }
        }
    }

    ListModel { id: consoleModel }
}
