// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SCOURGE_UI_PAYLOAD_V1
//
// SCOURGE full-screen overlay for the AppHomeScreen adapter. The adapter owns
// y=90, height=630, z=2000 and the input shield; this page owns its content,
// states and HTTP boundaries. Manager API shapes follow docs/25; data is a
// clearly marked preview until the schema-2 manager endpoints exist.
import QtQuick 2.0
import "../component/common"
import "../component/scourge"

Item {
    id: root
    objectName: "scourgePage"

    width: AppHomeModel.isWideScr ? DEVICE_WIDTH : ConstantModel.SCREEN_WIDTH
    height: DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y

    signal goHome()

    // ---- overlay contract ---------------------------------------------
    property bool requested: false
    property bool atOtherApp: typeof AppHomeModel !== "undefined"
                               ? AppHomeModel.isAtOtherApp : false
    property bool homeMonitor: true
    property int homeSeq: 0
    property string homeSeqUrl: ""

    visible: requested && !atOtherApp
    focus: visible
    enabled: !(typeof AppHomeModel !== "undefined" && AppHomeModel.sysPopupShowing)

    function open() {
        requested = true
        if (demoMode && !demoLoaded) loadDemo()
        refreshAll()
    }
    function close() {
        requested = false
        explainOpen = false
        reauthOpen = false
        closeTerminal("close")
    }
    function setHomeSeq(seq) { homeSeq = seq }

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonBackClicked: root.close()
        onIsAtOtherAppChanged: if (AppHomeModel.isAtOtherApp) root.close()
        onCurrentScreenChanged: root.close()
        onCurrentHomeAdvancedPageIdxChanged: root.close()
        onRequestHomeByPPChanged: if (AppHomeModel.requestHomeByPP) root.close()
        onSysPopupShowingChanged: if (AppHomeModel.sysPopupShowing) root.close()
    }
    onHomeSeqChanged: if (homeSeq > 0) close()
    onVisibleChanged: if (!visible) closeTerminal("foreground")

    Timer {
        interval: 1000
        repeat: true
        running: root.visible && root.homeMonitor && root.homeSeqUrl.length > 0
        onTriggered: root.apiGet(root.homeSeqUrl, function(code, text) {
            if (code !== 200) return
            try {
                var v = JSON.parse(text)
                if (v.home_seq !== undefined) root.homeSeq = v.home_seq
            } catch (e) {}
        })
    }

    // ---- transport / manager boundaries -------------------------------
    property string baseUrl: "http://127.0.0.1:8094"
    property string termUrl: "http://127.0.0.1:8095"
    property bool demoMode: true
    property bool demoLoaded: false
    property string apiState: "preview"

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
        try { var v = JSON.parse(text); return v.error || v.code || text }
        catch (e) { return "HTTP " + status + ": " + text }
    }

    // ---- shell geometry / tokens --------------------------------------
    ScourgeTheme { id: theme }
    ScourgeDemoData { id: demo }

    property bool wideLayout: width >= 1600
    property int railWidth: wideLayout ? 336 : 300
    property int contentWidth: width - railWidth
    property int contentOriginY: 0
    property int railCount: 5
    property bool detailPushed: !wideLayout
    property bool planStacked: !wideLayout
    property int warningsPerScreen: wideLayout ? 0 : 1
    property string vehicleText: vehicleState === "parked"
                                  ? "Parked · gear P"
                                  : vehicleState === "moving"
                                    ? "Vehicle moving — changes locked"
                                    : "Vehicle state unknown — changes locked"
    property string vehicleTone: vehicleState === "parked" ? "ok"
                                 : vehicleState === "moving" ? "warn" : "danger"

    // ---- navigation ----------------------------------------------------
    property int destination: 0
    property string screen: "root" // root | detail | plan | warnings | job | adoption | migration
    property string planBackScreen: "detail"
    property string selectedPackageId: "wifi"
    property var selectedPackage: ({})
    property string notice: ""

    Timer { id: noticeTimer; interval: 3500; onTriggered: root.notice = "" }
    function showNotice(text) { notice = text; noticeTimer.restart() }

    function selectDestination(index) {
        destination = index
        screen = "root"
        errorCode = ""
        if (index !== 3) {
            diagnosticsTool = "home"
            closeTerminal("leave")
        }
    }
    function goBack() {
        if (errorCode.length > 0) { errorCode = ""; screen = "root"; return }
        if (diagnosticsTool === "terminal") { closeTerminal("back"); diagnosticsTool = "home"; return }
        if (screen === "warnings") { screen = "plan"; return }
        if (screen === "plan") {
            if (planBackScreen === "overview") { destination = 0; screen = "root" }
            else if (planBackScreen === "migration") { destination = 1; screen = "migration" }
            else if (planBackScreen === "packages") { destination = 1; screen = "root" }
            else { destination = 1; screen = "detail" }
            return
        }
        if (screen === "detail") { destination = 1; screen = "root"; return }
        if (screen === "job") { destination = 1; screen = "root"; return }
        if (screen === "adoption") { destination = 0; screen = "root"; return }
        if (screen === "migration") { destination = 1; screen = "detail"; return }
        screen = "root"
    }

    // ---- packages -------------------------------------------------------
    property var packageRows: []
    property var countsData: ({all: 0, installed: 0, legacy: 0, deprecated: 0})
    property string packagesFilter: "all"
    property string packageSearch: ""
    property string packageSort: "name"
    property int packageRowCount: filteredPackages.length

    property var filteredPackages: {
        var out = []
        var q = (packageSearch || "").toLowerCase()
        for (var i = 0; i < packageRows.length; i++) {
            var p = packageRows[i]
            var state = p.state || "installed"
            if (packagesFilter === "installed" && state !== "installed") continue
            if (packagesFilter === "legacy" && state !== "legacy") continue
            if (packagesFilter === "deprecated" && state !== "deprecated") continue
            if (q.length > 0) {
                var hay = ((p.name || "") + " " + (p.id || "") + " " + (p.lineage || "")).toLowerCase()
                if (hay.indexOf(q) < 0) continue
            }
            out.push(p)
        }
        if (packageSort === "name") {
            out.sort(function(a, b) {
                var an = (a.name || a.id || "").toLowerCase()
                var bn = (b.name || b.id || "").toLowerCase()
                return an < bn ? -1 : an > bn ? 1 : 0
            })
        }
        return out
    }

    function findPackage(id) {
        for (var i = 0; i < packageRows.length; i++)
            if (packageRows[i].id === id) return packageRows[i]
        return ({})
    }
    function openPackage(pkgOrId) {
        var pkg = typeof pkgOrId === "string" ? findPackage(pkgOrId) : pkgOrId
        if (!pkg || !pkg.id) return
        selectedPackage = pkg
        selectedPackageId = pkg.id
        destination = 1
        screen = "detail"
    }
    function installPackage() {
        if (vehicleLocked) { showNotice("Vehicle state is not a trusted Park — install locked"); return }
        openPlanForKey("install", "packages")
    }

    // ---- plan / warnings / job -----------------------------------------
    property var plan: ({})
    property var planFixtures: ({})
    property var acceptedWarningIds: []
    property bool planStaleOverride: false
    property bool h1Confirmed: false
    property string planBundle: ""
    property string pendingH1WarningId: ""
    property int warningPage: 0
    property var job: ({})
    property string jobState: "finished_away"
    property bool jobActive: false
    property bool jobUnseen: true
    property bool rebootRequired: true
    property int completionSeq: 0
    property int lastSeenSeq: 0
    property string errorCode: ""
    property var errorCardsData: ({})

    property var hardWarnings: plan.hardWarnings || []
    property int hardWarningCount: hardWarnings.length
    property int acceptedHardCount: {
        var n = 0
        for (var i = 0; i < hardWarnings.length; i++)
            if (acceptedWarningIds.indexOf(hardWarnings[i].id) >= 0) n++
        return n
    }
    property bool allHardAccepted: hardWarningCount === 0 || acceptedHardCount === hardWarningCount
    property bool planHasH1: {
        for (var i = 0; i < hardWarnings.length; i++)
            if (hardWarnings[i].h1 === true) return true
        return false
    }
    property bool planNeedsWarningsScreen: hardWarningCount > 3 || planHasH1 || plan.multiStep === true
    property bool planStale: plan.stale === true || planStaleOverride
    property bool planApplyEnabled: allHardAccepted && !planStale && !vehicleLocked && !planNeedsWarningsScreen
    property bool warningApplyEnabled: allHardAccepted && !planStale && !vehicleLocked
    property string consentSummary: acceptedHardCount + " of " + hardWarningCount + " warnings accepted"
    property bool installEnabled: !vehicleLocked
    property bool layoutRebuildEnabled: !vehicleLocked

    function resetConsent() {
        acceptedWarningIds = []
        planStaleOverride = false
        h1Confirmed = false
        pendingH1WarningId = ""
        warningPage = 0
    }
    function openPlanForKey(key, backTo) {
        if (demoMode) {
            if (!demoLoaded) loadDemo()
            if (planFixtures[key] === undefined) { showError("bundle_invalid"); return }
            plan = planFixtures[key]
            resetConsent()
            planBackScreen = backTo || "detail"
            destination = planBackScreen === "overview" ? 0 : 1
            screen = "plan"
            return
        }
        if (key.length === 0 || key.charAt(0) !== "/") {
            showError("bundle_invalid")
            return
        }
        planBundle = key
        apiPost(baseUrl + "/plan", {bundle: key, package_id: key, allow_unsigned: false},
                function(code, text) {
            if (code !== 200) {
                root.showError(code === 409 ? "interrupted_job" : "bundle_invalid")
                return
            }
            try { root.plan = JSON.parse(text) } catch (e) { root.showError("bundle_invalid"); return }
            root.resetConsent()
            root.planBackScreen = backTo || "detail"
            root.screen = "plan"
        })
    }
    function openPlanFromDetail() {
        var key = selectedPackageId === "wifi" ? "wifi"
                : selectedPackageId === "sigfree" ? "sigfree" : "install"
        openPlanForKey(key, "detail")
    }
    function openPlanFromOverview() { openPlanForKey("wifi", "overview") }
    function openPlanFromMigration() { openPlanForKey("wifi", "migration") }
    function openInstallPlan() { openPlanForKey("install", "packages") }
    function openRemovalPlan() {
        var p = selectedPackage
        plan = {
            id: p.id || "package", displayName: p.name || p.id || "Package",
            version: p.version || "", summary: "Remove " + (p.name || p.id || "package")
                     + " and restore the previous files, service state and receipt.",
            summaryLabel: "Removal plan", planId: "plan-remove-preview",
            planSha256: "preview-remove", registryRev: 42, age: "just now", stale: false,
            trust: p.trust === "image-baked" ? "Image-baked reference" : "Owner key 7F3A:9C21 · Ed25519",
            signed: true, unsigned: false,
            preflight: {freeBytes: "3.1 GB", freeInodes: "184k", reserve: "512 MB", fit: true,
                        detail: "fits with reserve"},
            changes: [
                {kind: "remove", path: (p.name || p.id) + " files", detail: "restores prior bytes"},
                {kind: "unit", path: (p.services && p.services.length > 0 ? p.services[0].unit : "no package unit"),
                 detail: "captures and restores prior state"},
                {kind: "receipt", path: (p.id || "package") + " receipt", detail: "retained for audit"}
            ],
            hardWarnings: [
                {id: "w-remove-package", h1: false, title: "Removes an installed package",
                 body: "Rollback restores the receipt, files and service state.",
                 rollback: "Restores the previous receipt and bytes."}
            ],
            softWarnings: [], multiStep: false,
            steps: ["Restore files", "Restore service", "Retain receipt"]
        }
        resetConsent()
        planBackScreen = "detail"
        destination = 1
        screen = "plan"
    }
    function reviewWarnings() { warningPage = 0; screen = "warnings" }
    function acceptWarning(id) {
        if (!id || planStale) return
        var found = null
        for (var i = 0; i < hardWarnings.length; i++)
            if (hardWarnings[i].id === id) found = hardWarnings[i]
        if (found === null) return
        if (acceptedWarningIds.indexOf(id) >= 0) {
            var next = []
            for (var j = 0; j < acceptedWarningIds.length; j++)
                if (acceptedWarningIds[j] !== id) next.push(acceptedWarningIds[j])
            acceptedWarningIds = next
            return
        }
        if (found.h1 === true && !h1Confirmed) {
            pendingH1WarningId = id
            openReauth("h1", "H1 warning — " + found.title)
            return
        }
        acceptedWarningIds = acceptedWarningIds.concat([id])
    }
    function simulateStalePlan() {
        planStaleOverride = true
        acceptedWarningIds = []
    }
    function previewJob(state) {
        jobTimer.stop()
        job = makeJob(state)
        jobState = state
        jobActive = state === "running"
        jobUnseen = state === "finished_away"
        rebootRequired = state === "success" || state === "success_soft" || state === "finished_away"
        destination = 1
        screen = "job"
        jobPoll.stop()
    }
    function openJob(state) {
        if (state === undefined) state = jobState
        previewJob(state)
    }
    function showJob() {
        if (jobUnseen) {
            jobUnseen = false
            lastSeenSeq = completionSeq
            if (!demoMode) apiPost(baseUrl + "/ui/seen", {last_seen_seq: lastSeenSeq}, function() {})
        }
        destination = 1
        previewJob(jobState)
        jobUnseen = false
    }
    function makeJob(state) {
        var j = demo.job()
        if (state === "running") {
            j.phases = [
                {label: "Quiesce Wifi1b", state: "done"},
                {label: "Snapshot managed files", state: "done"},
                {label: "Move data and rename account", state: "active"},
                {label: "Install adapter QML", state: "pending"},
                {label: "Commit receipt", state: "pending"}
            ]
            j.completionSeq = 6
            j.changed = []
            j.rolledBack = []
        }
        if (state === "success") {
            j.softWarnings = []
            j.phases = donePhases()
        }
        if (state === "success_soft") {
            j.phases = donePhases()
        }
        if (state === "failed_rolled_back") {
            j.rolledBack = j.changed.slice(0)
            j.changed = []
            j.error = "wifi-daemon.service did not become active; transaction rolled back."
            j.phases = [
                {label: "Quiesce Wifi1b", state: "done"},
                {label: "Snapshot managed files", state: "done"},
                {label: "Move data and rename account", state: "done"},
                {label: "Install adapter QML", state: "failed"},
                {label: "Commit receipt", state: "pending"}
            ]
        }
        if (state === "failed_rollback_incomplete") {
            j.rolledBack = j.changed.slice(0, 4)
            j.changed = j.changed.slice(4)
            j.error = "rollback stopped at data-move; receipt and journal disagree."
            j.phases = [
                {label: "Quiesce Wifi1b", state: "done"},
                {label: "Snapshot managed files", state: "done"},
                {label: "Move data and rename account", state: "done"},
                {label: "Install adapter QML", state: "failed"},
                {label: "Rollback", state: "failed"}
            ]
        }
        if (state === "finished_away") {
            j.completionSeq = 7
            j.phases = donePhases()
        }
        return j
    }
    function donePhases() {
        return [
            {label: "Quiesce Wifi1b", state: "done"},
            {label: "Snapshot managed files", state: "done"},
            {label: "Move data and rename account", state: "done"},
            {label: "Install adapter QML", state: "done"},
            {label: "Commit receipt", state: "done"}
        ]
    }
    function applyPlan() {
        var enabled = screen === "warnings" ? warningApplyEnabled : planApplyEnabled
        if (!enabled) return
        if (demoMode) {
            job = makeJob("running")
            jobState = "running"
            jobActive = true
            jobUnseen = false
            rebootRequired = false
            screen = "job"
            destination = 1
            jobTimer.restart()
            return
        }
        apiPost(baseUrl + "/jobs", {
            bundle: planBundle,
            plan_id: plan.planId,
            plan_sha256: plan.planSha256,
            consent_fp: plan.consentFp || plan.planSha256,
            accepted_warning_ids: acceptedWarningIds,
            confirm_h1: h1Confirmed
        }, function(code, text) {
            if (code !== 202) {
                root.showError(code === 409 ? "interrupted_job" : "daemon_unavailable")
                return
            }
            try {
                var v = JSON.parse(text)
                root.job = v
                root.jobState = "running"
                root.jobActive = true
                root.jobUnseen = false
                root.screen = "job"
                root.destination = 1
                root.jobPoll.restart()
            } catch (e) { root.showError("interrupted_job") }
        })
    }
    Timer {
        id: jobTimer
        interval: 1500
        repeat: false
        onTriggered: {
            if (root.jobState !== "running") return
            root.job = root.makeJob(root.plan.id === "sigfree" ? "success_soft" : "success")
            root.jobState = root.job.softWarnings && root.job.softWarnings.length > 0
                            ? "success_soft" : "success"
            root.jobActive = false
            root.jobUnseen = true
            root.rebootRequired = root.plan.id === "sigfree" || root.plan.requiresReboot === true
            root.completionSeq = (root.completionSeq || 0) + 1
        }
    }
    Timer {
        id: jobPoll
        interval: 1000
        repeat: true
        running: false
        onTriggered: {
            if (!root.job.id) return
            root.apiGet(root.baseUrl + "/jobs/" + encodeURIComponent(root.job.id), function(code, text) {
                if (code !== 200) return
                try {
                    var v = JSON.parse(text)
                    root.job = v
                    root.completionSeq = v.completion_seq || root.completionSeq
                    root.rebootRequired = v.reboot_required === true
                    if (v.state === "ok") {
                        root.jobState = (v.soft_warnings || []).length > 0 ? "success_soft" : "success"
                        root.jobActive = false
                        root.jobUnseen = true
                        root.jobPoll.stop()
                    } else if (v.state === "failed") {
                        root.jobState = v.rollback_incomplete ? "failed_rollback_incomplete" : "failed_rolled_back"
                        root.jobActive = false
                        root.jobUnseen = true
                        root.jobPoll.stop()
                    }
                } catch (e) {}
            })
        }
    }

    // ---- adoption / migration / layout / diagnostics / settings --------
    property var adoptionData: ({})
    property var migrationData: ({})
    property var layoutData: ({})
    property var diagnosticsData: ({})
    property var settingsGroups: []
    property var inboxData: []
    property var systemData: []
    property int needsYouCount: inboxData.length
    property string diagnosticsTool: "home"
    property string logSource: "all"
    property string logLevel: "all"
    property bool redactionPreview: true
    property bool rootMode: false
    property string vehicleState: "parked"
    property bool mutationLocked: vehicleState !== "parked"
    property bool vehicleLocked: mutationLocked

    function openAdoption() { adoptionData = demo.adoption(); screen = "adoption"; destination = 0 }
    function openMigration() { migrationData = demo.migration(); screen = "migration"; destination = 1 }
    function requestRebuild() {
        if (vehicleLocked) { showNotice("Vehicle state is not a trusted Park — rebuild locked"); return }
        showNotice("Rebuild preview requested; no drag or overflow page exists")
    }
    function dumpLogs() {
        if (demoMode) { showNotice("Redacted log bundle prepared (preview)"); return }
        apiPost(baseUrl + "/logs/dump", {redacted: true}, function(code, text) {
            root.showNotice(code === 200 ? "Redacted log bundle prepared" : root.errorText(code, text))
        })
    }
    function onSettingsRow(id) {
        if (id === "package-mode" || id === "root-shell") requestRootMode()
        else if (id === "trust-keys") openReauth("trust", "Replacing or adding an owner trust key requires explicit owner confirmation.")
        else if (id === "registry" || id === "recovery") selectDestination(2)
        else if (id === "log-level" || id === "retention") selectDestination(3)
        else showNotice("Setting: " + id)
    }

    // ---- terminal -------------------------------------------------------
    property bool terminalAck: false
    property bool terminalOpen: false
    property double terminalHoldProgress: 0
    property string terminalText: ""
    property string terminalSession: ""
    property string terminalNotice: "Owner root shell · parked only"
    property int terminalIdleMs: 300000
    property double terminalOffset: 0

    function openTerminalGate() {
        destination = 3
        screen = "root"
        diagnosticsTool = "terminal"
        terminalAck = false
        terminalOpen = false
        terminalHoldProgress = 0
        terminalText = ""
        terminalNotice = "Owner root shell · parked only"
    }
    function toggleTerminalAck() { terminalAck = !terminalAck }
    function beginTerminalHold() {
        if (!terminalAck) { terminalNotice = "Acknowledge the warning before holding."; return }
        terminalHoldProgress = 0
        holdTimer.start()
    }
    function cancelTerminalHold() {
        holdTimer.stop()
        if (!terminalOpen) terminalHoldProgress = 0
    }
    function openTerminal() {
        holdTimer.stop()
        terminalHoldProgress = 1
        if (demoMode) {
            terminalOpen = true
            terminalSession = "preview-session"
            terminalText = "$ uname -r\n5.4.0-gen5w\n$ id\nuid=0(root) gid=0(root)\n$ "
            idleTimer.restart()
            return
        }
        apiPost(termUrl + "/open", {ack: true, hold_ms: 650}, function(code, text) {
            if (code !== 200) {
                root.terminalNotice = root.errorText(code, text)
                root.terminalOpen = false
                return
            }
            root.terminalOpen = true
            try {
                var v = JSON.parse(text)
                root.terminalSession = v.session_id || "local"
            } catch (e) { root.terminalSession = "local" }
            root.terminalText = ""
            root.terminalOffset = 0
            idleTimer.restart()
        })
    }
    function closeTerminal(reason) {
        var wasOpen = terminalOpen
        terminalOpen = false
        terminalHoldProgress = 0
        holdTimer.stop()
        idleTimer.stop()
        if (diagnosticsTool === "terminal") diagnosticsTool = "home"
        if (wasOpen && !demoMode) apiPost(termUrl + "/close", {reason: reason}, function() {})
    }
    function sendTermLine(line) {
        if (!line) return
        if (demoMode) {
            terminalText = terminalText + "$ " + line + "\n(preview) command accepted by the local demo\n$ "
            idleTimer.restart()
            return
        }
        apiPost(termUrl + "/input", {data: line + "\n"}, function() {})
        idleTimer.restart()
    }
    function sendTermKey(key) {
        var data = key
        if (key === "Ctrl-C") data = "\u0003"
        else if (key === "Tab") data = "\t"
        else if (key === "Esc") data = "\u001b"
        else if (key === "Up") data = "\u001b[A"
        else if (key === "Down") data = "\u001b[B"
        else if (key === "Left") data = "\u001b[D"
        else if (key === "Right") data = "\u001b[C"
        else if (key === "Back") data = "\u007f"
        if (demoMode) {
            terminalText = terminalText + (key === "Ctrl-C" ? "^C\n$ " : data)
            idleTimer.restart()
            return
        }
        apiPost(termUrl + "/input", {data: data}, function() {})
        idleTimer.restart()
    }
    function shutdownTerminalIdle() { idleTimer.stop() }
    function stripAnsi(s) { return s.replace(/\x1b\[[0-9;?]*[ -\/]*[@-~]/g, "") }

    Timer {
        id: holdTimer
        interval: 30
        repeat: true
        onTriggered: {
            root.terminalHoldProgress = Math.min(1, root.terminalHoldProgress + 30 / 650)
            if (root.terminalHoldProgress >= 1) root.openTerminal()
        }
    }
    Timer { id: idleTimer; interval: root.terminalIdleMs; repeat: false; onTriggered: root.closeTerminal("idle") }
    Timer {
        id: termPoll
        interval: 150
        repeat: true
        running: root.terminalOpen && !root.demoMode && root.visible
        onTriggered: root.apiGet(root.termUrl + "/output?since=" + root.terminalOffset, function(code, text) {
            if (code !== 200) return
            try {
                var v = JSON.parse(text)
                if (v.data) root.terminalText = (root.terminalText + root.stripAnsi(v.data)).slice(-60000)
                root.terminalOffset = v.offset || root.terminalOffset
                if (v.open === false) root.closeTerminal("backend")
            } catch (e) {}
        })
    }
    onDestinationChanged: {
        if (destination !== 3) {
            terminalHoldProgress = 0
            holdTimer.stop()
            closeTerminal("leave")
        }
        screenFade.restart()
    }

    // ---- errors ---------------------------------------------------------
    property var errorCard: ({})
    property string errorTitle: errorCard.title || ""
    function showError(code) {
        errorCode = code || "daemon_unavailable"
        if (!errorCardsData[errorCode]) {
            errorCard = {
                code: errorCode, title: "Safe state",
                changed: "Unknown — no change was assumed.",
                unchanged: "Treat the last known state as authoritative until checked.",
                next: "Open Diagnostics and retry only after the state is clean.",
                primary: "Open Diagnostics", secondary: "Close"
            }
        } else {
            errorCard = errorCardsData[errorCode]
        }
    }
    function dismissError() { errorCode = ""; errorCard = ({}) }
    function handleErrorPrimary() {
        var code = errorCode
        dismissError()
        if (code === "daemon_unavailable") { refreshAll(); showNotice("Retrying the manager") }
        else if (code === "registry_corrupt") selectDestination(2)
        else if (code === "interrupted_job") selectDestination(3)
        else selectDestination(1)
    }

    // ---- reauth / explainers -------------------------------------------
    property bool explainOpen: false
    property string explainTitle: ""
    property string explainBody: ""
    property int explainWidth: 678
    property bool reauthOpen: false
    property string reauthTarget: ""
    property string reauthReason: ""
    property string reauthDesiredMode: "permissioned"
    property string reauthInput: ""

    function openExplain(key) {
        var data = demo.explain(key)
        explainTitle = data.title
        explainBody = data.body
        explainWidth = data.width || 678
        explainOpen = true
    }
    function openTrustExplain() {
        explainTitle = "Trust and sources"
        explainBody = "Bundles are trusted by an Ed25519 owner key, or explicitly accepted as unsigned for local testing. Unsigned is a hard warning and is never a silent default.\n\nThe manager re-checks the key and bundle at apply time; this page only shows the decision."
        explainWidth = 678
        explainOpen = true
    }
    function openReauth(target, reason) {
        reauthTarget = target
        reauthReason = reason || ""
        reauthInput = ""
        reauthOpen = true
    }
    function requestRootMode() {
        if (vehicleLocked) { showNotice("Vehicle state is not a trusted Park — mode change locked"); return }
        reauthDesiredMode = rootMode ? "permissioned" : "root"
        openReauth("root", reauthDesiredMode === "root"
                   ? "Enabling root mode lifts MICOM grant enforcement. It persists across reboot; this WIP build requires owner confirmation and a fresh Park, not a password."
                   : "Returning to permissioned mode enforces declared MICOM grants; this WIP build requires owner confirmation and a fresh Park.")
    }
    function confirmReauth() {
        var secret = reauthInput
        if (!secret || secret.length === 0) secret = reauthDialog.inputText
        if (!secret || secret.length === 0) { showNotice("Enter the owner confirmation."); return }
        var target = reauthTarget
        reauthOpen = false
        if (target === "h1") {
            h1Confirmed = true
            var id = pendingH1WarningId
            pendingH1WarningId = ""
            if (id.length > 0 && acceptedWarningIds.indexOf(id) < 0)
                acceptedWarningIds = acceptedWarningIds.concat([id])
            showNotice("H1 warning confirmed by the owner in this UI")
            return
        }
        if (target === "root") {
            if (demoMode) {
                rootMode = reauthDesiredMode === "root"
                showNotice(rootMode ? "Root mode ON — persists across reboot"
                                    : "Permissioned mode restored")
                return
            }
            var desired = reauthDesiredMode === "root"
            apiPost(baseUrl + "/config", {package_mode: desired ? "root" : "permissioned",
                                           approve: true, confirm_root: desired,
                                           reauth: secret}, function(code, text) {
                if (code !== 200) { root.showNotice(root.errorText(code, text)); return }
                root.rootMode = desired
                root.showNotice(desired ? "Root mode ON — persists across reboot"
                                        : "Permissioned mode restored")
            })
            return
        }
        showNotice("Trust key replacement is an owner action requiring explicit confirmation; no credential backend exists in this WIP build")
    }

    // ---- demo data / real refresh --------------------------------------
    function loadDemo() {
        packageRows = demo.packages()
        countsData = demo.counts()
        planFixtures = demo.plans()
        plan = planFixtures.wifi
        job = demo.job()
        jobState = "finished_away"
        jobActive = false
        jobUnseen = true
        rebootRequired = true
        completionSeq = job.completionSeq || 0
        lastSeenSeq = 5
        adoptionData = demo.adoption()
        migrationData = demo.migration()
        layoutData = demo.layout()
        diagnosticsData = demo.diagnostics()
        settingsGroups = demo.settings()
        inboxData = demo.inbox()
        systemData = demo.systemStrip()
        errorCardsData = demo.errorCards()
        selectedPackage = findPackage("wifi")
        demoLoaded = true
        apiState = "preview"
    }
    Component.onCompleted: if (demoMode) loadDemo()
    onDemoModeChanged: {
        if (demoMode) { if (!demoLoaded) loadDemo() }
        else refreshAll()
    }

    function computeCounts(rows) {
        var c = {all: rows.length, installed: 0, legacy: 0, deprecated: 0}
        for (var i = 0; i < rows.length; i++) {
            if (rows[i].state === "legacy") c.legacy++
            else if (rows[i].state === "deprecated") c.deprecated++
            else c.installed++
        }
        return c
    }
    function normalizePackage(v) {
        var state = v.state || (v.provenance === "legacy" ? "legacy" : "installed")
        var trust = v.trust || (v.provenance === "image-baked" ? "image-baked"
                                : v.provenance === "legacy-adopted" ? "owner-key" : "signed")
        return {
            id: v.id, name: v.display_name || v.id, version: v.version || "", state: state,
            trust: trust, kind: v["class"] || "app", scope: v.scope || "package",
            size: v.size || "", lineage: v.lineage || "", protected: v.protected === true,
            adopted: v.provenance === "legacy-adopted", legacy: state === "legacy",
            deprecated: state === "deprecated", source: v.source || "manager receipt",
            validation: v.validation || [], tiles: (v.ui && v.ui.tiles) || [],
            services: v.services || [], capabilities: v.capabilities || [],
            relations: v.relations || [],
            rollback: v.rollback || "Restores the previous files, service state and receipt.",
            danger: v.danger || "Remove opens a plan; nothing is removed directly."
        }
    }
    function refreshAll() {
        if (demoMode) { if (!demoLoaded) loadDemo(); return }
        apiState = "connecting"
        apiGet(baseUrl + "/packages", function(code, text) {
            if (code !== 200) { root.apiState = "unavailable"; root.showError("daemon_unavailable"); return }
            try {
                var rows = JSON.parse(text)
                var out = []
                for (var i = 0; i < rows.length; i++) out.push(root.normalizePackage(rows[i]))
                root.packageRows = out
                root.countsData = root.computeCounts(out)
                root.apiState = "online"
            } catch (e) { root.showError("daemon_unavailable") }
        })
        apiGet(baseUrl + "/vehicle", function(code, text) {
            if (code !== 200) { root.vehicleState = "unknown"; return }
            try {
                var v = JSON.parse(text)
                if (v.known === true) root.vehicleState = v.gear === "P" ? "parked" : "moving"
                else root.vehicleState = "unknown"
            } catch (e) { root.vehicleState = "unknown" }
        })
        apiGet(baseUrl + "/config", function(code, text) {
            if (code !== 200) return
            try { root.rootMode = JSON.parse(text).package_mode === "root" } catch (e) {}
        })
        apiGet(baseUrl + "/jobs", function(code, text) {
            if (code !== 200) return
            try {
                var jobs = JSON.parse(text)
                var selected = null
                for (var i = 0; i < jobs.length; i++) {
                    if (jobs[i].state === "running" || jobs[i].state === "pending") selected = jobs[i]
                }
                if (selected === null && jobs.length > 0) selected = jobs[jobs.length - 1]
                if (selected !== null) {
                    root.job = selected
                    root.completionSeq = selected.completion_seq || 0
                    root.jobActive = selected.state === "running" || selected.state === "pending"
                    root.jobUnseen = !root.jobActive && root.completionSeq > root.lastSeenSeq
                    root.jobState = root.jobActive ? "running"
                                    : selected.state === "failed"
                                      ? (selected.rollback_incomplete ? "failed_rollback_incomplete" : "failed_rolled_back")
                                      : ((selected.soft_warnings || []).length > 0 ? "success_soft" : "success")
                    root.rebootRequired = selected.reboot_required === true
                }
            } catch (e) {}
        })
        refreshLogs()
    }
    function refreshLogs() {
        if (demoMode) return
        apiGet(baseUrl + "/logs?source=" + encodeURIComponent(logSource === "all" ? "" : logSource)
               + "&level=" + encodeURIComponent(logLevel) + "&lines=200", function(code, text) {
            if (code !== 200) return
            try {
                var v = JSON.parse(text)
                var lines = v.lines || []
                var logs = []
                for (var i = 0; i < lines.length; i++) {
                    if (typeof lines[i] === "string")
                        logs.push({time: "", source: root.logSource === "all" ? "manager" : root.logSource,
                                   level: "info", text: lines[i]})
                    else logs.push(lines[i])
                }
                root.diagnosticsData = {
                    health: root.diagnosticsData.health || [],
                    sources: root.diagnosticsData.sources || ["scourged"],
                    levels: root.diagnosticsData.levels || ["all", "info", "warn", "error"],
                    logs: logs
                }
            } catch (e) {}
        })
    }

    // ---- frame ----------------------------------------------------------
    Rectangle { anchors.fill: parent; color: theme.bg }

    NumberAnimation {
        id: screenFade
        target: contentHost
        property: "opacity"
        from: 0.55
        to: 1.0
        duration: theme.motionPage
        easing.type: Easing.OutQuad
    }
    onScreenChanged: screenFade.restart()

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
        anchors.fill: parent
        z: 2

        ScourgeHeader {
            id: header
            objectName: "appHeader"
            width: parent.width
            height: theme.headerHeight
            mode: root.rootMode ? "root" : "permissioned"
            vehicleState: root.vehicleState
            jobVisible: root.jobActive || root.jobUnseen
            jobText: root.jobActive ? "Job running · " + (root.job.packageName || "package")
                                   : "Job finished · " + (root.job.packageName || "package")
            jobUnseen: root.jobUnseen
            wide: root.wideLayout
            onCloseClicked: root.close()
            onJobClicked: root.showJob()
        }

        Item {
            id: body
            y: theme.headerHeight
            width: parent.width
            height: theme.bodyHeight

            ScourgeRail {
                id: rail
                x: 0
                y: 0
                width: root.railWidth
                height: theme.bodyHeight
                current: root.destination
                rootMode: root.rootMode
                preview: root.demoMode
                footerState: root.wideLayout ? "OFFLINE-VALIDATED · WIP" : "WIP · offline-validated"
                onSelected: root.selectDestination(index)
            }

            Item {
                id: contentHost
                x: root.railWidth
                y: 0
                width: root.contentWidth
                height: theme.bodyHeight

                ScourgeScreenOverview {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "root" && root.destination === 0
                    wide: root.wideLayout
                    inbox: root.inboxData
                    system: root.systemData
                    quick: ["Refresh", "Packages", "Layout"]
                    onInboxActivated: {
                        if (index === 0) root.openPlanFromOverview()
                        else if (index === 1) root.openAdoption()
                        else root.openJob("finished_away")
                    }
                    onQuickActivated: {
                        if (index === 0) root.refreshAll()
                        else if (index === 1) root.selectDestination(1)
                        else root.selectDestination(2)
                    }
                }

                ScourgeScreenPackages {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "root" && root.destination === 1
                    wide: root.wideLayout
                    rows: root.filteredPackages
                    filter: root.packagesFilter
                    search: root.packageSearch
                    sort: root.packageSort
                    counts: root.countsData
                    locked: root.vehicleLocked
                    selectedId: root.selectedPackageId
                    onRowOpened: root.openPackage(pkg)
                    onInstallClicked: root.installPackage()
                    onFilterSelected: root.packagesFilter = key
                    onSearchEdited: root.packageSearch = text
                    onSortClicked: root.packageSort = root.packageSort === "name" ? "recent" : "name"
                    onBadgeClicked: root.openExplain(key)
                }

                ScourgeScreenDetail {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "detail"
                    wide: root.wideLayout
                    pkg: root.selectedPackage
                    locked: false
                    preview: root.demoMode
                    onBackClicked: root.goBack()
                    onPlanClicked: root.openPlanFromDetail()
                    onMigrationClicked: root.openMigration()
                    onRemoveClicked: root.openRemovalPlan()
                }

                ScourgeScreenPlan {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "plan"
                    wide: root.wideLayout
                    stacked: root.planStacked
                    plan: root.plan
                    acceptedIds: root.acceptedWarningIds
                    needsWarnings: root.planNeedsWarningsScreen
                    stale: root.planStale
                    vehicleLocked: root.vehicleLocked
                    h1Confirmed: root.h1Confirmed
                    preview: root.demoMode
                    onBackClicked: root.goBack()
                    onToggleWarning: root.acceptWarning(id)
                    onApplyClicked: root.applyPlan()
                    onReviewWarningsClicked: root.reviewWarnings()
                }

                ScourgeScreenWarnings {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "warnings"
                    wide: root.wideLayout
                    plan: root.plan
                    acceptedIds: root.acceptedWarningIds
                    acceptedCount: root.acceptedHardCount
                    hardCount: root.hardWarningCount
                    canApply: root.warningApplyEnabled
                    stale: root.planStale
                    locked: root.vehicleLocked
                    warningPage: root.warningPage
                    onBackClicked: root.goBack()
                    onAccept: root.acceptWarning(id)
                    onApplyClicked: root.applyPlan()
                    onPreviousClicked: if (root.warningPage > 0) root.warningPage--
                    onNextClicked: if (root.warningPage < root.hardWarningCount - 1) root.warningPage++
                }

                ScourgeScreenJob {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "job"
                    wide: root.wideLayout
                    job: root.job
                    jobState: root.jobState
                    rebootRequired: root.rebootRequired
                    preview: root.demoMode
                    onBackClicked: root.goBack()
                }

                ScourgeScreenAdoption {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "adoption"
                    wide: root.wideLayout
                    adoption: root.adoptionData
                    locked: root.vehicleLocked
                    onBackClicked: root.goBack()
                    onAdoptClicked: root.showNotice("Adopt writes a receipt only — this preview stops on the modified file")
                }

                ScourgeScreenMigration {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "migration"
                    wide: root.wideLayout
                    migration: root.migrationData
                    locked: root.vehicleLocked
                    onBackClicked: root.goBack()
                    onReviewClicked: root.openPlanFromMigration()
                }

                ScourgeScreenLayout {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "root" && root.destination === 2
                    wide: root.wideLayout
                    layout: root.layoutData
                    locked: root.vehicleLocked
                    onRebuildClicked: root.requestRebuild()
                }

                ScourgeScreenDiagnostics {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "root"
                             && root.destination === 3 && root.diagnosticsTool === "home"
                    wide: root.wideLayout
                    diagnostics: root.diagnosticsData
                    logSource: root.logSource
                    logLevel: root.logLevel
                    redaction: root.redactionPreview
                    onTerminalClicked: root.openTerminalGate()
                    onDumpClicked: root.dumpLogs()
                    onSourceClicked: root.logSource = source
                    onLevelClicked: root.logLevel = level
                    onRedactionClicked: {
                        root.redactionPreview = !root.redactionPreview
                        root.refreshLogs()
                    }
                }

                ScourgeScreenTerminal {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "root"
                             && root.destination === 3 && root.diagnosticsTool === "terminal"
                    wide: root.wideLayout
                    open: root.terminalOpen
                    acknowledged: root.terminalAck
                    holdProgress: root.terminalHoldProgress
                    text: root.terminalText
                    sessionId: root.terminalSession
                    notice: root.terminalNotice
                    onAcknowledgeToggled: root.toggleTerminalAck()
                    onHoldStarted: root.beginTerminalHold()
                    onHoldEnded: root.cancelTerminalHold()
                    onSendLine: root.sendTermLine(line)
                    onSendKey: root.sendTermKey(key)
                    onCloseRequested: root.closeTerminal("user")
                }

                ScourgeScreenSettings {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length === 0 && root.screen === "root" && root.destination === 4
                    wide: root.wideLayout
                    groups: root.settingsGroups
                    rootMode: root.rootMode
                    preview: root.demoMode
                    managerConnected: root.apiState === "online"
                    onRowClicked: root.onSettingsRow(id)
                    onRootModeClicked: root.requestRootMode()
                    onTrustClicked: root.openReauth("trust", "Replacing the owner trust key requires explicit owner confirmation.")
                }

                ScourgeScreenError {
                    width: contentHost.width
                    height: theme.bodyHeight
                    visible: root.errorCode.length > 0
                    z: 100
                    wide: root.wideLayout
                    card: root.errorCard
                    onPrimaryClicked: root.handleErrorPrimary()
                    onSecondaryClicked: root.dismissError()
                }
            }
        }
    }

    Rectangle {
        visible: root.notice.length > 0
        z: 4000
        x: root.railWidth + (root.contentWidth - width) / 2
        y: theme.headerHeight + theme.bodyHeight - 66
        width: Math.min(678, root.contentWidth - 48)
        height: 48
        radius: 6
        color: theme.surfacePressed
        border.width: 1
        border.color: theme.accent
        QText {
            anchors.centerIn: parent
            width: parent.width - 24
            text: root.notice
            color: theme.text
            font.pixelSize: theme.fontMicro
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
        }
    }

    ScourgeDialog {
        id: explainDialog
        objectName: "explainDialog"
        visible: root.explainOpen
        title: root.explainTitle
        body: root.explainBody
        cardWidth: root.explainWidth
        cardHeight: 470
        primaryLabel: "Close"
        secondaryLabel: ""
        onAccepted: root.explainOpen = false
        onDismissed: root.explainOpen = false
    }

    ScourgeDialog {
        id: reauthDialog
        objectName: "reauthDialog"
        visible: root.reauthOpen
        title: "Owner confirmation"
        body: root.reauthReason + "\n\nThis WIP manager records only an explicit confirmation and a fresh Park; it does not verify a password."
        cardWidth: 972
        cardHeight: 520
        inputVisible: true
        inputPlaceholder: "Owner confirmation"
        inputText: root.reauthInput
        primaryLabel: "Confirm"
        secondaryLabel: "Cancel"
        danger: root.reauthTarget === "h1" || root.reauthTarget === "root"
        onAccepted: root.confirmReauth()
        onDismissed: { root.reauthOpen = false; root.reauthInput = "" }
    }
}
