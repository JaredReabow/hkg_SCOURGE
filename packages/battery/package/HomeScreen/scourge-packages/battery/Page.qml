// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Adapter-path Battery page. This is the same page content as the legacy
// BatteryPage.qml, moved under the platform adapter contract: the adapter owns
// the clipped y=90/h=630 viewport, the width, focus and the input shield.
import QtQuick 2.0
import "../../../component/scourge-packages/battery"
import "../../../component/common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

Item {
    id: root
    // Adapter handshake: must match the published qml_generation.
    property int qmlGeneration: 1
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
        subtitle: "Battery care, DC charge estimate and preheat",
        details: "Details",
        home: "\u2039  Home",
        batteryTemp: "Battery temperature",
        minCell: "Minimum cell",
        soc: "State of charge",
        socHint: "Preheat needs at least 20%",
        outside: "Outside temperature",
        outsideHint: "From the climate controller",
        chargeTitle: "DC charge power",
        predictedNow: "Predicted now",
        at21: "At 21 \u00b0C",
        learningTitle: "Learning the DC charge curve",
        learningBody: "Two DC sessions at this state of charge are needed.",
        preheatTitle: "Battery preheat",
        etaLabel: "Estimated warm-up to 21 \u00b0C",
        etaIfStarted: "If started now",
        targetReached: "Target reached",
        start: "Start preheat",
        stop: "Stop preheat",
        sending: "Sending\u2026",
        startBlocked: "Start blocked",
        doorTitle: "Charge door",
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
        liveLog: "Live log",
        close: "Close",
        daemon: "Daemon",
        install: "Install",
        noLog: "(no log lines yet)",
        statsModel: "Model",
        statsSessions: "DC sessions",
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
    readonly property string cardBg: ConstantModel.GENERAL_COLOR_BUTTON_GREY
    readonly property string cardBorder: ConstantModel.GENERAL_COLOR_FOCUS_GREY
    readonly property string accentGreen: "#4CAF50"
    readonly property string accentRed: "#E53935"
    readonly property string warnColor: "#FFB300"
    readonly property string dimText: HomeThemeHelper.disableTextColor
    readonly property bool wide: width >= 1700
    readonly property real margin: 24
    readonly property real gap: 12
    readonly property real leftW: wide ? 384 : 720
    readonly property real rightW: wide ? 504 : 500
    readonly property real centerW: wide ? width - margin * 2 - leftW - rightW - gap * 2 : 0
    readonly property real headerTop: header.y
    readonly property real headerHeight: header.height
    readonly property real bodyTop: content.y
    readonly property real bodyHeight: content.height
    readonly property real narrowStatusWidth: narrowStatus.width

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
    readonly property bool chargeModelLowConfidence: chargeModelSource === "nearest"
                                                     || chargeModel21Source === "nearest"
                                                     || (chargeModelN > 0 && chargeModelN < 40)

    function reasonText(reason) {
        if (!reason) return ""
        if (reason === "cable_plugged") return "Unplug the charging cable first"
        if (reason === "busy") return "Busy \u2014 try again"
        if (reason === "cooldown") return "Wait a moment and try again"
        if (reason === "no_response") return "Did not respond \u2014 check the door"
        if (reason === "send_failed") return "Command could not be sent"
        return reason
    }

    function warmEtaText() {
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
        if (modelStale) return "Model endpoint unavailable \u2014 retrying"
        var base = chargeModelValid
                   ? ("Model \u00b7 " + statsSessions + " DC sessions")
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
        if (!ready) return "Put the car in READY to start"
        if (tempHigh) return "Battery is at or above 21\u00b0C"
        if (blockReason) return "Blocked: " + reasonText(blockReason)
        return "Warms the pack to 21\u00b0C"
    }

    function preheatButtonText() {
        if (preheatPending) return strings.sending
        if (heaterState === "stopping") return "Stopping\u2026"
        if (preheatOn) return strings.stop
        if (!ready || tempHigh || blockReason) return strings.startBlocked
        return strings.start
    }

    function preheatButtonEnabled() {
        return serviceOk && !preheatPending && heaterState !== "stopping"
               && !blockReason
               && (preheatOn || (ready && !tempHigh))
    }

    readonly property var warnings: {
        var w = []
        // Actionable failures first so routine READY/SoC notes cannot hide
        // them behind "+N more".
        if (blockReason)
            w.push("Preheat request blocked: " + reasonText(blockReason) + ".")
        if (doorBlockLocal)
            w.push("Charge door: " + reasonText(doorBlockLocal) + ".")
        if (heaterState === "timeout")
            w.push("Preheating did not start. Retry or check the vehicle.")
        if (stopUnconfirmed)
            w.push("Stop was not confirmed \u2014 the heater may still be running. Tap Stop again.")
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
            w.push("Put the car in READY (green light) before starting \u2014 the BMS refuses preconditioning otherwise.")
        if (utility)
            w.push("Utility mode is active.")
        if (socLow)
            w.push("Battery is below 20%.")
        if (tempHigh)
            w.push(preheatOn
                   ? "Battery is at or above 21\u00b0C \u2014 stopping is still allowed."
                   : "Start blocked: battery is at or above 21\u00b0C.")
        if (charging)
            w.push("Charging \u2014 Battery Care may be active; manual preconditioning may be refused.")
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

    function clearModelSnapshot() {
        modelStale = true
        chargeCurve = []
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
        modelStale = false
        modelFetchedAt = Date.now()
        chart.requestPaint()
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
        if (!serviceOk) return "Service unavailable"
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

    // The adapter paints the input shield below/around this page; the page
    // owns only its content and detail-sheet modality.
    Item {
        id: header
        z: 3
        x: root.margin
        y: 0
        width: root.width - root.margin * 2
        height: 64

        Image {
            id: headerIcon
            x: 0
            y: 2
            width: 48
            height: 48
            smooth: true
            source: Qt.resolvedUrl("../../../component/scourge-packages/battery/assets/battery_icon_n.png")
        }

        QText {
            id: title
            x: 60
            y: -2
            text: root.strings.title
            font.pixelSize: ConstantModel.FONT_SIZE_42
            textBold: true
            color: HomeThemeHelper.normalTextColor
        }

        QText {
            id: subtitle
            x: 62
            y: 40
            text: root.strings.subtitle
                  + "   \u00b7   Service " + (root.serviceOk ? "connected" : "unavailable")
            font.pixelSize: ConstantModel.FONT_SIZE_18
            color: root.dimText
        }

        Rectangle {
            id: detailsButton
            property bool pressActive: false
            anchors.right: homeButton.left
            anchors.rightMargin: 12
            y: 0
            width: 150
            height: 56
            radius: 28
            color: detailsMouse.pressed && pressActive
                   ? ConstantModel.GENERAL_COLOR_FOCUS_GREY
                   : ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: 1

            QText {
                anchors.centerIn: parent
                text: root.strings.details
                font.pixelSize: ConstantModel.FONT_SIZE_21
                color: HomeThemeHelper.normalTextColor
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
            anchors.right: parent.right
            y: 0
            width: 130
            height: 56
            radius: 28
            color: homeMouse.pressed && pressActive
                   ? ConstantModel.GENERAL_COLOR_FOCUS_GREY
                   : ConstantModel.GENERAL_COLOR_BUTTON_GREY
            border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
            border.width: 1

            QText {
                anchors.centerIn: parent
                text: root.strings.home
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
                        // Keep the legacy signal for a bootstrap host, but
                        // close the adapter page authoritatively.
                        root.goHome()
                        root.close()
                    }
                    homeButton.pressActive = false
                }
            }
        }
    }

    Item {
        id: content
        z: 2
        x: root.margin
        y: 76
        width: root.width - root.margin * 2
        height: 534

        // ---- wide left column ----------------------------------------
        Column {
            id: leftCol
            visible: root.wide
            width: root.leftW
            spacing: root.gap

            Rectangle {
                width: parent.width
                height: 170
                radius: 14
                color: root.cardBg
                border.color: root.cardBorder
                border.width: 1

                QText {
                    x: 20
                    y: 14
                    text: root.strings.batteryTemp
                    font.pixelSize: ConstantModel.FONT_SIZE_27
                    color: HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 20
                    y: 48
                    text: root.battValid ? (root.battMin + "\u00b0C") : "--"
                    font.pixelSize: ConstantModel.FONT_SIZE_44
                    textBold: true
                    color: root.tempHigh ? root.warnColor : HomeThemeHelper.normalTextColor
                }
                Rectangle {
                    x: 20
                    y: 116
                    width: parent.width - 40
                    height: 8
                    radius: 4
                    color: "#2C2C2C"
                    Rectangle {
                        width: root.battValid
                               ? Math.max(0, Math.min(1,
                                   (root.battMin + 20) / 50)) * parent.width
                               : 0
                        height: parent.height
                        radius: 4
                        color: root.tempHigh ? root.warnColor : root.accentGreen
                    }
                }
                QText {
                    x: 20
                    y: 136
                    text: root.strings.minCell + " \u00b7 " + (root.tempSource || "0x2FC")
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                }
            }

            Rectangle {
                width: parent.width
                height: 170
                radius: 14
                color: root.cardBg
                border.color: root.cardBorder
                border.width: 1

                QText {
                    x: 20
                    y: 14
                    text: root.strings.soc
                    font.pixelSize: ConstantModel.FONT_SIZE_27
                    color: HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 20
                    y: 46
                    text: root.socValid ? root.socPct.toFixed(1) + "%" : "--"
                    font.pixelSize: ConstantModel.FONT_SIZE_44
                    textBold: true
                    color: root.socLow ? root.warnColor : HomeThemeHelper.normalTextColor
                }
                Rectangle {
                    x: 20
                    y: 112
                    width: parent.width - 40
                    height: 14
                    radius: 7
                    color: "#2C2C2C"
                    Rectangle {
                        width: root.socValid
                               ? Math.max(0, Math.min(1, root.socPct / 100)) * parent.width
                               : 0
                        height: parent.height
                        radius: 7
                        color: root.socLow ? root.accentRed : root.accentGreen
                    }
                }
                QText {
                    x: 20
                    y: 138
                    text: root.strings.socHint
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                }
            }

            Rectangle {
                width: parent.width
                height: 170
                radius: 14
                color: root.cardBg
                border.color: root.cardBorder
                border.width: 1

                QText {
                    x: 20
                    y: 14
                    text: root.strings.outside
                    font.pixelSize: ConstantModel.FONT_SIZE_27
                    color: HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 20
                    y: 46
                    text: root.outsideTemp
                    font.pixelSize: ConstantModel.FONT_SIZE_44
                    textBold: true
                    color: HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 20
                    y: 108
                    text: root.strings.outsideHint
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                }
                Rectangle {
                    x: 20
                    y: 134
                    width: parent.width - 40
                    height: 24
                    radius: 12
                    color: root.charging ? "#1E3A1E" : "#2A2A2A"
                    QText {
                        anchors.centerIn: parent
                        text: root.charging
                              ? ("Charging \u00b7 " + (root.chargeKwValid
                                 ? root.chargeKw.toFixed(0) + " kW" : "active"))
                              : "Not charging"
                        font.pixelSize: ConstantModel.FONT_SIZE_15
                        color: root.charging ? root.accentGreen : root.dimText
                    }
                }
            }
        }

        // ---- narrow status strip -------------------------------------
        Row {
            id: narrowStatus
            visible: !root.wide
            width: root.leftW
            height: 120
            spacing: root.gap

            Rectangle {
                width: (parent.width - root.gap * 2) / 3
                height: 120
                radius: 14
                color: root.cardBg
                border.color: root.cardBorder
                border.width: 1
                QText {
                    x: 16
                    y: 10
                    text: root.strings.batteryTemp
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                }
                QText {
                    x: 16
                    y: 34
                    text: root.battValid ? (root.battMin + "\u00b0C") : "--"
                    font.pixelSize: ConstantModel.FONT_SIZE_42
                    textBold: true
                    color: root.tempHigh ? root.warnColor : HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 16
                    y: 90
                    text: root.strings.minCell
                    font.pixelSize: ConstantModel.FONT_SIZE_15
                    color: root.dimText
                }
            }

            Rectangle {
                width: (parent.width - root.gap * 2) / 3
                height: 120
                radius: 14
                color: root.cardBg
                border.color: root.cardBorder
                border.width: 1
                QText {
                    x: 16
                    y: 10
                    text: root.strings.soc
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                }
                QText {
                    x: 16
                    y: 34
                    text: root.socValid ? root.socPct.toFixed(1) + "%" : "--"
                    font.pixelSize: ConstantModel.FONT_SIZE_42
                    textBold: true
                    color: root.socLow ? root.warnColor : HomeThemeHelper.normalTextColor
                }
                Rectangle {
                    x: 16
                    y: 92
                    width: parent.width - 32
                    height: 10
                    radius: 5
                    color: "#2C2C2C"
                    Rectangle {
                        width: root.socValid
                               ? Math.max(0, Math.min(1, root.socPct / 100)) * parent.width
                               : 0
                        height: parent.height
                        radius: 5
                        color: root.socLow ? root.accentRed : root.accentGreen
                    }
                }
            }

            Rectangle {
                width: (parent.width - root.gap * 2) / 3
                height: 120
                radius: 14
                color: root.cardBg
                border.color: root.cardBorder
                border.width: 1
                QText {
                    x: 16
                    y: 10
                    text: root.strings.outside
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                }
                QText {
                    x: 16
                    y: 34
                    text: root.outsideTemp
                    font.pixelSize: ConstantModel.FONT_SIZE_42
                    textBold: true
                    color: HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 16
                    y: 92
                    text: root.charging
                          ? ("Charging \u00b7 " + (root.chargeKwValid
                             ? root.chargeKw.toFixed(0) + " kW" : "active"))
                          : "Not charging"
                    font.pixelSize: ConstantModel.FONT_SIZE_15
                    color: root.charging ? root.accentGreen : root.dimText
                }
            }
        }

        // ---- centre: charge curve ------------------------------------
        Rectangle {
            id: chartCard
            x: root.wide ? root.leftW + root.gap : 0
            y: root.wide ? 0 : 132
            width: root.wide ? root.centerW : root.leftW
            height: root.wide ? 534 : 402
            radius: 14
            color: root.cardBg
            border.color: root.cardBorder
            border.width: 1

            QText {
                x: 24
                y: 14
                text: root.strings.chargeTitle
                font.pixelSize: ConstantModel.FONT_SIZE_27
                color: HomeThemeHelper.normalTextColor
            }
            QText {
                x: 24
                y: 46
                text: "At " + (root.curveSocValid ? root.curveSoc.toFixed(1) : "--")
                      + "% SoC   \u00b7   " + root.modelSourceText()
                font.pixelSize: ConstantModel.FONT_SIZE_18
                color: root.dimText
            }

            Rectangle {
                x: parent.width - 208
                y: 16
                width: 184
                height: 34
                radius: 17
                color: root.charging ? "#1E3A1E" : "#2A2A2A"
                border.color: root.charging ? root.accentGreen : root.cardBorder
                border.width: 1
                QText {
                    anchors.centerIn: parent
                    text: root.charging
                          ? ("Charging \u00b7 " + (root.chargeKwValid
                             ? root.chargeKw.toFixed(0) + " kW" : "active"))
                          : "Not charging"
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.charging ? root.accentGreen : root.dimText
                }
            }

            QText {
                x: 24
                y: 78
                text: "\u2715"
                font.pixelSize: ConstantModel.FONT_SIZE_18
                color: root.accentRed
            }
            QText {
                x: 42
                y: 78
                text: root.strings.predictedNow
                      + (root.chargeModelKw >= 0
                         ? " \u00b7 " + root.modelTempC + "\u00b0C" : "")
                font.pixelSize: ConstantModel.FONT_SIZE_18
                color: root.dimText
            }
            QText {
                x: 42
                y: 100
                text: root.chargeModelKw >= 0 ? (root.chargeModelKw + " kW") : "\u2014"
                font.pixelSize: ConstantModel.FONT_SIZE_42
                textBold: true
                color: root.chargeModelKw >= 0
                       ? HomeThemeHelper.normalTextColor : root.dimText
            }
            QText {
                x: 42
                y: 152
                text: root.markerSourceText(root.chargeModelSource, root.chargeModelN)
                font.pixelSize: ConstantModel.FONT_SIZE_15
                color: root.chargeModelSource === "nearest"
                       ? root.warnColor : root.dimText
            }
            QText {
                x: 300
                y: 78
                text: "\u25cb"
                font.pixelSize: ConstantModel.FONT_SIZE_21
                color: root.accentRed
            }
            QText {
                x: 322
                y: 78
                text: root.strings.at21
                font.pixelSize: ConstantModel.FONT_SIZE_18
                color: root.dimText
            }
            QText {
                x: 322
                y: 100
                text: root.chargeModelKw21 >= 0 ? (root.chargeModelKw21 + " kW") : "\u2014"
                font.pixelSize: ConstantModel.FONT_SIZE_42
                textBold: true
                color: root.chargeModelKw21 >= 0 ? root.accentGreen : root.dimText
            }
            QText {
                x: 322
                y: 152
                text: root.markerSourceText(root.chargeModel21Source, root.chargeModel21N)
                font.pixelSize: ConstantModel.FONT_SIZE_15
                color: root.chargeModel21Source === "nearest"
                       ? root.warnColor : root.dimText
            }

            Item {
                id: chartArea
                x: 70
                y: 174
                width: parent.width - 94
                height: parent.height - 214

                Canvas {
                    id: chart
                    anchors.fill: parent

                    onPaint: {
                        var ctx = getContext("2d")
                        var w = width
                        var h = height
                        ctx.clearRect(0, 0, w, h)
                        if (w < 40 || h < 40) return

                        var padL = 44
                        var padR = 10
                        var padT = 22
                        var padB = 42
                        var cw = w - padL - padR
                        var ch = h - padT - padB
                        if (cw < 20 || ch < 20) return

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
                        if (maxKw < 50) maxKw = 50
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
                        ctx.font = "16px sans-serif"
                        ctx.textBaseline = "middle"
                        ctx.textAlign = "right"
                        var step = maxKw <= 100 ? 25 : 50
                        for (var kw = 0; kw <= maxKw; kw += step) {
                            var yy = yOf(kw)
                            ctx.strokeStyle = "#343434"
                            ctx.beginPath()
                            ctx.moveTo(padL, yy)
                            ctx.lineTo(padL + cw, yy)
                            ctx.stroke()
                            ctx.fillStyle = root.dimText
                            ctx.fillText(String(kw), padL - 8, yy)
                        }

                        ctx.textAlign = "center"
                        ctx.textBaseline = "top"
                        for (var temp = xMin; temp <= xMax; temp += 10) {
                            var xx = xOf(temp)
                            ctx.strokeStyle = "#343434"
                            ctx.beginPath()
                            ctx.moveTo(xx, padT)
                            ctx.lineTo(xx, padT + ch)
                            ctx.stroke()
                            ctx.fillStyle = root.dimText
                            ctx.fillText(temp + "\u00b0", xx, padT + ch + 7)
                        }
                        ctx.textAlign = "left"
                        ctx.textBaseline = "middle"
                        ctx.fillText("kW", 4, 10)
                        ctx.textAlign = "center"
                        ctx.textBaseline = "bottom"
                        ctx.fillText("Battery temperature (\u00b0C)", padL + cw / 2, h - 4)

                        // 21 C target guide.
                        var targetX = xOf(21)
                        if (targetX >= padL && targetX <= padL + cw) {
                            ctx.strokeStyle = "#2E5E32"
                            ctx.lineWidth = 1
                            ctx.beginPath()
                            ctx.moveTo(targetX, padT)
                            ctx.lineTo(targetX, padT + ch)
                            ctx.stroke()
                        }

                        // Model curve.  Start a new segment when a 1 C bin
                        // is missing instead of drawing a false straight line.
                        if (pts.length > 0) {
                            ctx.strokeStyle = root.accentGreen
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
                            ctx.fillStyle = root.accentGreen
                            for (i = 0; i < pts.length; i++) {
                                ctx.beginPath()
                                ctx.arc(xOf(pts[i][0]), yOf(pts[i][1]), 3.5, 0,
                                        2 * Math.PI, false)
                                ctx.fill()
                            }
                        }

                        // Solid red X: prediction at the current temperature.
                        if (root.chargeModelKw >= 0) {
                            var mx = xOf(root.modelTempC)
                            var my = yOf(root.chargeModelKw)
                            var r = 7
                            ctx.strokeStyle = root.accentRed
                            ctx.lineWidth = 4
                            ctx.lineCap = "round"
                            ctx.beginPath()
                            ctx.moveTo(mx - r, my - r)
                            ctx.lineTo(mx + r, my + r)
                            ctx.moveTo(mx + r, my - r)
                            ctx.lineTo(mx - r, my + r)
                            ctx.stroke()
                        }

                        // Red ring: prediction at 21 C for the same SoC.
                        if (root.chargeModelKw21 >= 0) {
                            var rx = xOf(21)
                            var ry = yOf(root.chargeModelKw21)
                            ctx.strokeStyle = root.accentRed
                            ctx.lineWidth = 4
                            ctx.beginPath()
                            ctx.arc(rx, ry, 9, 0, 2 * Math.PI, false)
                            ctx.stroke()
                        }
                    }

                    onWidthChanged: requestPaint()
                    onHeightChanged: requestPaint()
                }

                Column {
                    anchors.centerIn: parent
                    spacing: 6
                    visible: !root.chargeModelAvailable
                    QText {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: root.modelStale ? "Model endpoint unavailable"
                                              : root.strings.learningTitle
                        font.pixelSize: ConstantModel.FONT_SIZE_24
                        color: HomeThemeHelper.normalTextColor
                    }
                    QText {
                        anchors.horizontalCenter: parent.horizontalCenter
                        text: root.modelStale ? "Retrying \u2014 no estimate shown"
                                              : root.strings.learningBody
                        font.pixelSize: ConstantModel.FONT_SIZE_18
                        color: root.dimText
                    }
                }
            }
        }

        // ---- right column: preheat / door / warnings ------------------
        Column {
            id: rightCol
            x: root.wide ? root.leftW + root.gap + root.centerW + root.gap
                         : root.leftW + root.gap
            y: 0
            width: root.rightW
            spacing: root.gap

            Rectangle {
                id: preheatCard
                width: parent.width
                height: 372
                radius: 14
                color: root.cardBg
                border.color: root.preheatOn ? root.accentGreen : root.cardBorder
                border.width: root.preheatOn ? 2 : 1

                QText {
                    x: 20
                    y: 14
                    text: root.strings.preheatTitle
                    font.pixelSize: ConstantModel.FONT_SIZE_27
                    color: HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 20
                    y: 44
                    text: root.heaterText()
                    font.pixelSize: ConstantModel.FONT_SIZE_42
                    textBold: true
                    color: (root.heaterState === "timeout" || root.stopUnconfirmed)
                         ? root.accentRed
                         : (root.preheatOn ? root.accentGreen
                                           : HomeThemeHelper.normalTextColor)
                }

                QText {
                    x: 20
                    y: 98
                    text: root.etaLabelText()
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                }
                QText {
                    x: 20
                    y: 120
                    text: root.warmEtaText()
                    font.pixelSize: ConstantModel.FONT_SIZE_44
                    textBold: true
                    color: root.eta21S < 0 ? root.dimText
                         : (root.preheatOn ? root.accentGreen
                                           : HomeThemeHelper.normalTextColor)
                }
                QText {
                    x: 180
                    y: 142
                    text: root.warmEtaRangeText()
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                }
                QText {
                    x: 20
                    y: 174
                    width: parent.width - 40
                    text: root.etaSourceText()
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                    elide: Text.ElideRight
                }
                QText {
                    x: 20
                    y: 202
                    text: root.daemonHeatValid && root.heatTrusted
                          ? ("Battery care " + root.daemonHeatText)
                          : (root.heatInstantW >= 0
                             ? ("Battery care " + root.heatInstantText)
                             : "Battery care \u2014")
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.heatTrusted ? root.accentGreen : root.dimText
                }
                QText {
                    x: 20
                    y: 228
                    width: parent.width - 40
                    height: 48
                    text: root.preheatHintText()
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: (!root.ready && !root.preheatOn) || root.tempHigh
                           || root.blockReason ? root.warnColor : root.dimText
                    wrapMode: Text.WordWrap
                    clip: true
                }

                Rectangle {
                    id: preheatButton
                    property bool pressActive: false
                    property bool buttonEnabled: root.preheatButtonEnabled()
                    x: 20
                    y: parent.height - 92
                    width: parent.width - 40
                    height: 76
                    radius: 38
                    color: !buttonEnabled
                           ? ConstantModel.GENERAL_COLOR_BUTTON_GREY
                           : (root.preheatOn ? "#2E7D32"
                                             : (preheatMouse.pressed && pressActive
                                                ? ConstantModel.GENERAL_COLOR_FOCUS_GREY
                                                : ConstantModel.GENERAL_COLOR_BUTTON_GREY))
                    border.color: root.preheatOn ? root.accentGreen
                                : (buttonEnabled ? root.accentGreen : root.cardBorder)
                    border.width: 2
                    opacity: buttonEnabled ? 1.0 : 0.4

                    QText {
                        anchors.centerIn: parent
                        text: root.preheatButtonText()
                        font.pixelSize: ConstantModel.FONT_SIZE_27
                        textBold: true
                        color: root.preheatOn ? "#FFFFFF"
                             : (root.preheatButtonEnabled()
                                ? root.accentGreen : root.dimText)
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

            Rectangle {
                id: doorCard
                width: parent.width
                height: 80
                radius: 14
                color: root.cardBg
                border.color: (root.doorOpen && root.doorConfirmed)
                              ? root.accentGreen : root.cardBorder
                border.width: (root.doorOpen && root.doorConfirmed) ? 2 : 1

                QText {
                    x: 20
                    y: 8
                    text: root.strings.doorTitle
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: root.doorAllowed ? HomeThemeHelper.normalTextColor
                                            : root.dimText
                }
                QText {
                    x: 20
                    y: 40
                    width: parent.width - 170
                    text: root.doorSubText()
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.doorBlockText ? root.warnColor
                         : (root.doorAllowed ? HomeThemeHelper.normalTextColor
                                             : root.dimText)
                    elide: Text.ElideRight
                }

                BatterySwitch {
                    anchors.right: parent.right
                    anchors.rightMargin: 20
                    anchors.verticalCenter: parent.verticalCenter
                    checked: root.doorOpen
                    switchEnabled: root.doorAllowed && !root.doorBusy
                    onToggled: root.toggleDoor()
                }
            }

            Rectangle {
                id: warningsCard
                width: parent.width
                height: 58
                radius: 14
                color: root.warnings.length > 0 ? "#2A2118" : root.cardBg
                border.color: root.warnings.length > 0 ? "#7A5A00" : root.cardBorder
                border.width: 1

                QText {
                    x: 16
                    y: 8
                    visible: root.warnings.length === 0
                    text: "No active warnings"
                    font.pixelSize: ConstantModel.FONT_SIZE_15
                    color: root.dimText
                }

                Column {
                    x: 16
                    y: 6
                    width: parent.width - 32
                    spacing: 1
                    Repeater {
                        model: root.warningsShown
                        QText {
                            width: parent.width
                            text: "\u26a0  " + modelData
                            font.pixelSize: ConstantModel.FONT_SIZE_15
                            color: root.warnColor
                            elide: Text.ElideRight
                        }
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    enabled: root.warnings.length > 0
                    onClicked: {
                        root.detailsOpen = true
                        root.refreshConsole()
                    }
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
            color: "#000000"
            opacity: 0.72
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
            width: Math.min(parent.width - 80, 1180)
            height: 602
            radius: 16
            color: "#1B1B1B"
            border.color: "#3A3A3A"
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
                y: 14
                text: root.strings.title + " " + root.strings.details
                font.pixelSize: ConstantModel.FONT_SIZE_42
                textBold: true
                color: HomeThemeHelper.normalTextColor
            }

            Rectangle {
                id: closeButton
                property bool pressActive: false
                anchors.right: parent.right
                anchors.rightMargin: 24
                y: 14
                width: 130
                height: 56
                radius: 28
                color: closeMouse.pressed && pressActive
                       ? ConstantModel.GENERAL_COLOR_FOCUS_GREY
                       : ConstantModel.GENERAL_COLOR_BUTTON_GREY
                border.color: ConstantModel.GENERAL_COLOR_FOCUS_GREY
                border.width: 1

                QText {
                    anchors.centerIn: parent
                    text: root.strings.close
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: HomeThemeHelper.normalTextColor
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

            // Left pane: options, stats and diagnostics.
            Rectangle {
                x: 24
                y: 76
                width: 540
                height: 430
                radius: 12
                color: root.cardBg
                border.color: root.cardBorder
                border.width: 1

                QText {
                    x: 20
                    y: 10
                    text: root.strings.options
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: HomeThemeHelper.normalTextColor
                }

                QText {
                    x: 20
                    y: 44
                    text: root.strings.countdown
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 20
                    y: 72
                    width: 380
                    text: root.strings.countdownHint
                    font.pixelSize: ConstantModel.FONT_SIZE_15
                    color: root.dimText
                    wrapMode: Text.WordWrap
                }
                BatterySwitch {
                    anchors.right: parent.right
                    anchors.rightMargin: 20
                    y: 44
                    checked: root.dashOn
                    switchEnabled: root.serviceOk
                    onToggled: root.toggleDash()
                }

                Rectangle {
                    x: 20
                    y: 112
                    width: parent.width - 40
                    height: 1
                    color: root.cardBorder
                }

                QText {
                    x: 20
                    y: 126
                    text: root.strings.exportStats
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 20
                    y: 154
                    width: 320
                    height: 38
                    text: root.statsExportMessage !== ""
                          ? root.statsExportMessage : root.strings.exportStatsHint
                    font.pixelSize: ConstantModel.FONT_SIZE_15
                    color: root.statsExportState === "error"
                           ? root.warnColor : root.dimText
                    wrapMode: Text.WordWrap
                    elide: Text.ElideRight
                    clip: true
                }
                Rectangle {
                    id: exportButton
                    property bool pressActive: false
                    property bool buttonEnabled: root.serviceOk && !root.exportBusy
                    anchors.right: parent.right
                    anchors.rightMargin: 20
                    y: 128
                    width: 160
                    height: 56
                    radius: 28
                    color: exportMouse.pressed && pressActive
                           ? ConstantModel.GENERAL_COLOR_FOCUS_GREY
                           : ConstantModel.GENERAL_COLOR_BUTTON_GREY
                    border.color: root.cardBorder
                    border.width: 1
                    opacity: buttonEnabled ? 1.0 : 0.45
                    QText {
                        anchors.centerIn: parent
                        text: root.statsExportState === "saving"
                              ? root.strings.exporting
                              : (root.statsExportState === "ok"
                                 ? root.strings.exportOk
                                 : (root.statsExportState === "error"
                                    ? root.strings.exportFailed
                                    : root.strings.exportIdle))
                        font.pixelSize: ConstantModel.FONT_SIZE_18
                        color: HomeThemeHelper.normalTextColor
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
                    x: 20
                    y: 196
                    width: parent.width - 40
                    height: 1
                    color: root.cardBorder
                }

                QText {
                    x: 20
                    y: 210
                    text: root.strings.dumpLogs
                    font.pixelSize: ConstantModel.FONT_SIZE_24
                    color: HomeThemeHelper.normalTextColor
                }
                QText {
                    x: 20
                    y: 238
                    width: 320
                    text: root.dumpState === "error" && root.dumpMessage !== ""
                          ? root.dumpMessage
                          : (root.dumpDir !== ""
                             ? root.dumpDir : root.strings.dumpLogsHint)
                    font.pixelSize: ConstantModel.FONT_SIZE_15
                    color: root.dumpState === "error" ? root.warnColor : root.dimText
                    elide: Text.ElideRight
                }
                Rectangle {
                    id: dumpButton
                    property bool pressActive: false
                    property bool buttonEnabled: root.serviceOk && !root.dumpBusy
                    anchors.right: parent.right
                    anchors.rightMargin: 20
                    y: 212
                    width: 160
                    height: 56
                    radius: 28
                    color: dumpMouse.pressed && pressActive
                           ? ConstantModel.GENERAL_COLOR_FOCUS_GREY
                           : ConstantModel.GENERAL_COLOR_BUTTON_GREY
                    border.color: root.cardBorder
                    border.width: 1
                    opacity: buttonEnabled ? 1.0 : 0.45
                    QText {
                        anchors.centerIn: parent
                        text: root.dumpBusy ? root.strings.dumping : root.strings.dumpIdle
                        font.pixelSize: ConstantModel.FONT_SIZE_18
                        color: HomeThemeHelper.normalTextColor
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
                    x: 20
                    y: 280
                    width: parent.width - 40
                    height: 1
                    color: root.cardBorder
                }

                QText {
                    x: 20
                    y: 294
                    width: parent.width - 40
                    text: root.strings.statsModel + " v" + root.modelVersion
                          + "   \u00b7   " + root.statsSessions + " " + root.strings.statsSessions
                          + "   \u00b7   " + root.statsSamples + " " + root.strings.statsSamples
                          + "   \u00b7   " + root.strings.statsState + " " + root.statsState
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.statsState === "error" ? root.warnColor
                                                       : HomeThemeHelper.normalTextColor
                    elide: Text.ElideRight
                }
                QText {
                    x: 20
                    y: 322
                    width: parent.width - 40
                    text: "Ambient "
                          + (root.ambientValid ? root.ambientC.toFixed(1) + "\u00b0C" : "\u2014")
                          + "   \u00b7   Battery care "
                          + (root.daemonHeatValid ? root.daemonHeatText : "\u2014")
                          + (root.heatTrusted ? " (trusted)" : " (not trusted)")
                    font.pixelSize: ConstantModel.FONT_SIZE_18
                    color: root.dimText
                    elide: Text.ElideRight
                }
                QText {
                    x: 20
                    y: 350
                    width: parent.width - 40
                    text: "Charge model " + (root.chargeModelValid ? "ready" : "learning")
                          + "   \u00b7   " + root.modelSourceText()
                    font.pixelSize: ConstantModel.FONT_SIZE_15
                    color: root.dimText
                    elide: Text.ElideRight
                }
                QText {
                    x: 20
                    y: 376
                    width: parent.width - 40
                    text: "ETA " + (root.eta21S >= 0 ? root.warmEtaText() : "\u2014")
                          + "   \u00b7   " + root.etaSourceText()
                    font.pixelSize: ConstantModel.FONT_SIZE_15
                    color: root.dimText
                    elide: Text.ElideRight
                }
            }

            // Right pane: live log.
            Rectangle {
                x: 588
                y: 76
                width: detailsCard.width - 612
                height: 430
                radius: 12
                color: "#0B0B0B"
                border.color: "#333333"
                border.width: 1

                QText {
                    x: 16
                    y: 12
                    text: root.strings.liveLog
                    font.pixelSize: ConstantModel.FONT_SIZE_21
                    color: "#9A9A9A"
                }

                Row {
                    x: 16
                    y: 40
                    spacing: 8

                    Rectangle {
                        width: 110
                        height: 48
                        radius: 24
                        color: root.consoleSource === "daemon" ? "#3A3A3A" : "#1E1E1E"
                        border.color: root.consoleSource === "daemon" ? "#777777" : "#333333"
                        border.width: 1
                        QText {
                            anchors.centerIn: parent
                            text: root.strings.daemon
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
                        width: 110
                        height: 48
                        radius: 24
                        color: root.consoleSource === "install" ? "#3A3A3A" : "#1E1E1E"
                        border.color: root.consoleSource === "install" ? "#777777" : "#333333"
                        border.width: 1
                        QText {
                            anchors.centerIn: parent
                            text: root.strings.install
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
                }

                Rectangle {
                    x: 12
                    y: 90
                    width: parent.width - 24
                    height: 328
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
                        text: root.strings.noLog
                        font.pixelSize: ConstantModel.FONT_SIZE_18
                        color: "#555555"
                    }
                }

                QText {
                    x: 16
                    y: 424
                    text: "Last 40 lines \u00b7 refresh every 2 s"
                    font.pixelSize: ConstantModel.FONT_SIZE_15
                    color: "#666666"
                }
            }

            QText {
                x: 24
                y: 516
                width: detailsCard.width - 48
                height: 76
                text: root.debugText()
                font.pixelSize: ConstantModel.FONT_SIZE_15
                color: (root.smackOk && root.dumpState !== "error")
                       ? "#777777" : root.warnColor
                wrapMode: Text.Wrap
                elide: Text.ElideRight
                clip: true
            }
        }
    }

    ListModel { id: consoleModel }
}
