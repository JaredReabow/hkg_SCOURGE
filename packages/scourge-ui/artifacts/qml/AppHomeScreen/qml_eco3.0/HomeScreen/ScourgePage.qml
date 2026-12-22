// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SCOURGE_UI_PAYLOAD_V1
//
// SCOURGE full-screen overlay for the AppHomeScreen adapter. The adapter owns
// y=90, height=630, z=2000 and the input shield; this page owns its content,
// states and HTTP boundaries. The manager API follows docs/25. A reachable
// manager is used live; preview data is a marked fallback only when the
// manager cannot be reached.
import QtQuick 2.0
import "../component/common"
import "../component/scourge"
import "../component/scourge/prefs"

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
    // The stock OSK registers as a system popup. Only while the root terminal
    // command field has focus (or the input method is visible) is that popup
    // the OSK; any other system popup must still close the page and shell.
    property bool terminalOskActive: terminalOpen
                                      && (terminalScreen.inputFocused || Qt.inputMethod.visible)

    visible: requested && !atOtherApp
    focus: visible
    enabled: !(typeof AppHomeModel !== "undefined" && AppHomeModel.sysPopupShowing
               && !terminalOskActive)

    function open() {
        requested = true
        probeManager()
    }
    function close() {
        requested = false
        explainOpen = false
        reauthOpen = false
        bundleDialogOpen = false
        adoptDialogOpen = false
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
        // The stock on-screen keyboard raises sysPopupShowing; only while the
        // command field has focus is that popup the OSK. Other system popups
        // still close the page and its root shell.
        onSysPopupShowingChanged: if (AppHomeModel.sysPopupShowing
                                      && !root.terminalOskActive) root.close()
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
    property bool demoMode: false
    property bool demoLoaded: false
    property bool forcePreviewMode: false
    property string connectionState: "probing" // probing | connected | preview
    property bool probeInFlight: false
    property string apiState: "probing"
    property string managerVersion: ""
    property bool managerOk: true
    property string managerRecovery: ""
    property string managerPending: ""
    property string statusMessage: "Connecting to manager…"
    property string bundlePath: ""
    property bool bundleDialogOpen: false
    property string bundleStartPath: "/media"
    property string bundleReason: ""
    property string adoptionLegacyId: ""
    property bool adoptDialogOpen: false
    property string adoptInput: ""
    property var contributions: ({tweaks: ({}), network: ({})})
    property var lastReceipt: ({})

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
        try { var v = JSON.parse(text); return v.message || v.error || v.code || text }
        catch (e) { return "HTTP " + status + ": " + text }
    }

    // Probe the real manager. Only an unreachable manager falls back to the
    // clearly marked preview dataset; a reachable manager never shows it.
    function probeManager() {
        if (forcePreviewMode) { enterPreview("preview mode requested by the host"); return }
        if (probeInFlight) return
        probeInFlight = true
        connectionState = "probing"
        apiState = "probing"
        apiGet(baseUrl + "/health", function(code, text) {
            root.probeInFlight = false
            if (code !== 200) { root.enterPreview("manager unreachable at " + root.baseUrl); return }
            try {
                var v = JSON.parse(text)
                root.managerVersion = v.version || ""
                root.managerOk = v.ok === true
                root.managerRecovery = v.recovery || ""
                root.managerPending = v.pending_transaction || ""
                root.rootMode = v.package_mode === "root"
            } catch (e) {}
            root.connectionState = "connected"
            root.demoMode = false
            root.apiState = "online"
            root.refreshAll()
        })
    }
    function enterPreview(reason) {
        demoMode = true
        connectionState = "preview"
        apiState = "unavailable"
        if (!demoLoaded) loadDemo()
        statusMessage = "Manager unavailable — preview data"
        showNotice(reason || "Manager unreachable — showing preview data")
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
    property var layoutDoc: ({})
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
        fetchStatus(pkg.id)
    }
    function installPackage() {
        if (vehicleLocked) { showNotice("Vehicle state is not a trusted Park — install locked"); return }
        if (demoMode) { openPlanForKey("install", "packages"); return }
        openBundleDialog("packages", "Choose the signed bundle to install. The manager plan is fetched before any consent is shown.")
    }

    // ---- plan / warnings / job -----------------------------------------
    property var plan: ({})
    property var planFixtures: ({})
    property var acceptedWarningIds: []
    property bool planStaleOverride: false
    property bool h1Confirmed: false
    property string planBundle: ""
    // Owner permission for an unsigned bundle. Default OFF and reset by every
    // bundle dialog; the manager still raises its own unsigned H1, which must
    // be accepted separately. Never inferred from the bundle.
    property bool allowUnsigned: false
    property string bundlePendingBack: "packages"
    property string pendingH1WarningId: ""
    property int warningPage: 0
    // ---- package removal ------------------------------------------------
    property bool removalOpen: false
    property string removalId: ""
    property string removalName: ""
    property string removalBody: ""
    property var removalPlan: null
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
    // The manager accepts a coded hard warning by its stable code; a legacy
    // warning without a code is accepted by its ID only (`acceptedWarningIds`).
    function acceptedWarningCodes() {
        var codes = []
        for (var i = 0; i < hardWarnings.length; i++) {
            var w = hardWarnings[i]
            if (acceptedWarningIds.indexOf(w.id) >= 0 && (w.code || "").length > 0)
                codes.push(w.code)
        }
        return codes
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
        if (key.length > 0 && key.charAt(0) === "/") {
            requestPlan(key, backTo)
            return
        }
        openBundleDialog(backTo || "packages", "Choose the signed bundle to plan. The manager returns the plan ID, fingerprint and warnings.")
    }
    function openPlanFromDetail() {
        if (!demoMode) {
            openBundleDialog("detail", "Choose the signed bundle for " + (selectedPackage.name || selectedPackageId) + ".")
            return
        }
        var key = selectedPackageId === "wifi" ? "wifi"
                : selectedPackageId === "sigfree" ? "sigfree" : "install"
        openPlanForKey(key, "detail")
    }
    function openPlanFromOverview() {
        if (!demoMode) { openBundleDialog("overview", "Choose the signed bundle to plan."); return }
        openPlanForKey("wifi", "overview")
    }
    function openPlanFromMigration() {
        if (!demoMode) { openBundleDialog("migration", "Choose the WiFi migration bundle."); return }
        openPlanForKey("wifi", "migration")
    }
    function openInstallPlan() {
        if (!demoMode) { openBundleDialog("packages", "Choose the signed bundle to install."); return }
        openPlanForKey("install", "packages")
    }
    function openBundleDialog(origin, reason) {
        bundlePendingBack = origin || "packages"
        bundleReason = reason || "Choose the bundle folder on the unit."
        bundleStartPath = bundlePath.length > 0 ? bundlePath : "/media"
        allowUnsigned = false
        bundleDialogOpen = true
    }
    function acceptBundle(value, unsigned) {
        if (!value || value.length === 0) return
        bundlePath = value
        allowUnsigned = unsigned === true
        bundleDialogOpen = false
        requestPlan(value, bundlePendingBack)
    }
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
    // The manager's real removal route. An ordinary receipt is removed with
    // approve=true after the plain dialog; a migrated receipt returns a plan
    // on approve=false, whose warnings and consent are shown in the same
    // dialog. The UI never posts a preview plan to /jobs.
    function requestRemoval() {
        var p = selectedPackage
        if (!p || !p.id) return
        if (p.protected) { showNotice("Protected platform package — no uninstall."); return }
        if (demoMode) { openRemovalPlan(); return }
        removalId = p.id
        removalName = p.name || p.id
        removalPlan = null
        removalOpen = false
        apiPost(baseUrl + "/remove", {id: removalId, approve: false, allow_unsigned: true}, function(code, text) {
            if (code === 200) {
                try { removalPlan = JSON.parse(text) } catch (e) { removalPlan = null }
                removalBody = removalBodyFor(removalPlan)
                removalOpen = true
            } else if (code === 403) {
                removalBody = removalBodyFor(null)
                removalOpen = true
            } else {
                showNotice("Remove failed: " + errorText(code, text))
            }
        })
    }
    function removalBodyFor(plan) {
        var text = "Remove " + removalName + " and restore the previous files, service state and receipt. This is a destructive manager transaction."
        if (plan && plan.warnings && plan.warnings.length > 0) {
            text += "\n"
            for (var i = 0; i < plan.warnings.length; i++) {
                var w = plan.warnings[i]
                text += "\n• " + (w.title || w.body || w.code || w.id)
            }
        }
        text += "\n\nThe manager re-checks the Park state and the package owner before writing. Confirm authorizes an unsigned removal if the receipt requires it."
        return text
    }
    function removalAcceptValues(plan) {
        if (!plan) return []
        if (plan.accept_required && plan.accept_required.length > 0)
            return plan.accept_required.slice()
        var out = []
        var warnings = plan.warnings || []
        for (var i = 0; i < warnings.length; i++) {
            var w = warnings[i]
            if (w.severity === "hard" || w.accept_required === true) {
                var value = (w.code && w.code.length > 0) ? w.code : w.id
                if (value && out.indexOf(value) < 0) out.push(value)
            }
        }
        return out
    }
    function removalAcceptedIds(plan) {
        if (!plan) return []
        // accepted_warnings carries every coded warning, including soft items
        // that have no accept control; only hard warning IDs may be sent or
        // the manager rejects the consent with 403.
        var hard = {}
        var warnings = plan.warnings || []
        for (var i = 0; i < warnings.length; i++) {
            var w = warnings[i]
            if (w && w.id && (w.severity === "hard" || w.accept_required === true))
                hard[w.id] = true
        }
        var out = []
        var pairs = plan.accepted_warnings || []
        for (var j = 0; j < pairs.length; j++) {
            var pair = pairs[j]
            if (pair && pair.id && hard[pair.id] && out.indexOf(pair.id) < 0)
                out.push(pair.id)
        }
        return out
    }
    function confirmRemoval() {
        var body = {id: removalId, approve: true, allow_unsigned: true, confirm_h1: true}
        if (removalPlan) {
            body.plan_id = removalPlan.plan_id || ""
            body.consent_fp = removalPlan.consent_fp || ""
            body.accept_warnings = removalAcceptValues(removalPlan)
            body.accepted_warning_ids = removalAcceptedIds(removalPlan)
        }
        removalOpen = false
        var name = removalName
        apiPost(baseUrl + "/remove", body, function(code, text) {
            if (code === 200) {
                showNotice("Removed " + name)
                selectedPackage = ({})
                selectedPackageId = ""
                screen = "root"
                destination = 1
                refreshPackages()
                refreshOverview()
            } else {
                showNotice("Remove failed: " + errorText(code, text))
            }
        })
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
        if (demoMode) {
            if (jobUnseen) {
                jobUnseen = false
                lastSeenSeq = completionSeq
            }
            destination = 1
            previewJob(jobState)
            jobUnseen = false
            return
        }
        if (jobUnseen) markJobSeen()
        destination = 1
        screen = "job"
    }
    function markJobSeen() {
        lastSeenSeq = Math.max(completionSeq, job.completionSeq || 0)
        jobUnseen = false
        if (!demoMode)
            apiPost(baseUrl + "/ui/seen", {last_seen_seq: lastSeenSeq}, function() {})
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
            consent_fp: plan.consentFp,
            accept_warnings: acceptedWarningCodes(),
            accepted_warning_ids: acceptedWarningIds,
            confirm_h1: h1Confirmed,
            allow_unsigned: allowUnsigned
        }, function(code, text) {
            if (code !== 202) {
                if (code === 409) {
                    root.planStaleOverride = true
                    root.acceptedWarningIds = []
                    root.showNotice("Plan is stale — review the plan again")
                    return
                }
                root.showNotice("Apply failed: " + errorText(code, text))
                return
            }
            try {
                var v = JSON.parse(text)
                root.applyJobResponse(v.job || v)
                root.jobActive = true
                root.jobUnseen = false
                root.screen = "job"
                root.destination = 1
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
        interval: 800
        repeat: true
        running: false
        onTriggered: {
            if (!root.job.id) return
            root.apiGet(root.baseUrl + "/jobs/" + encodeURIComponent(root.job.id), function(code, text) {
                if (code !== 200) return
                try {
                    var v = JSON.parse(text)
                    root.applyJobResponse(v.job || v)
                    if (!root.jobActive) root.refreshPackages()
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
    property bool rootShell: true
    property int logMaxBytes: 0
    property bool auditShellCommands: true
    property string vehicleState: "parked"
    property bool mutationLocked: vehicleState !== "parked"
    property bool vehicleLocked: mutationLocked

    function openAdoption() {
        if (demoMode) {
            adoptionData = demo.adoption()
            screen = "adoption"
            destination = 0
            return
        }
        if (adoptionLegacyId.length === 0) {
            adoptInput = ""
            adoptDialogOpen = true
            return
        }
        fetchAdoption(adoptionLegacyId)
    }
    function fetchAdoption(legacyId) {
        adoptionLegacyId = legacyId
        screen = "adoption"
        destination = 0
        apiGet(baseUrl + "/adopt?legacy_id=" + encodeURIComponent(legacyId), function(code, text) {
            if (code !== 200) {
                root.adoptionData = {
                    packageName: legacyId, legacyId: legacyId,
                    managedCount: 0, matchCount: 0, modifiedCount: 0, ownerDataCount: 0,
                    blocked: true, stopReason: root.errorText(code, text),
                    currentStep: 1, steps: ["Detect", "Verify", "Snapshot", "Adopt"],
                    summary: "ADOPT BLOCKED", ownerSummary: "no writes were made",
                    inventory: [], notice: "No writes were made. Resolve the stop and verify again."
                }
                return
            }
            try {
                var v = JSON.parse(text)
                var managed = v.managed || []
                var owner = v.owner_data || []
                var rowData = []
                for (var i = 0; i < managed.length; i++)
                    rowData.push({component: managed[i], expected: "catalogued", found: "present",
                                  verdict: "match", origin: "managed"})
                for (var o = 0; o < owner.length; o++)
                    rowData.push({component: owner[o], expected: "owner data", found: "present",
                                  verdict: "owner", origin: "owner"})
                root.adoptionData = {
                    packageName: (root.findPackage(v.package).name || v.package || legacyId),
                    legacyId: legacyId,
                    managedCount: managed.length, matchCount: managed.length, modifiedCount: 0,
                    ownerDataCount: owner.length, blocked: false, stopReason: "",
                    currentStep: 2, steps: ["Detect", "Verify", "Snapshot", "Adopt"],
                    summary: "MANAGED " + managed.length + " · " + managed.length + " match · 0 modified",
                    ownerSummary: "OWNER DATA " + owner.length + " · listed only, never hash-gated",
                    inventory: rowData,
                    notice: "Adopt writes a receipt only — it does not install, start services or request MICOM grants."
                }
            } catch (e) {
                root.adoptionData = {
                    packageName: legacyId, legacyId: legacyId, managedCount: 0, matchCount: 0,
                    modifiedCount: 0, ownerDataCount: 0, blocked: true,
                    stopReason: "invalid /adopt response", currentStep: 1,
                    steps: ["Detect", "Verify", "Snapshot", "Adopt"],
                    summary: "ADOPT BLOCKED", ownerSummary: "no writes were made",
                    inventory: [], notice: "No writes were made."
                }
            }
        })
    }
    function confirmAdoptId() {
        if (adoptInput.length === 0) return
        adoptDialogOpen = false
        adoptionLegacyId = adoptInput
        fetchAdoption(adoptInput)
    }
    function confirmAdoption() {
        if (demoMode) { showNotice("Adoption preview stops on the modified file"); return }
        if (!adoptionData || adoptionData.blocked) return
        apiPost(baseUrl + "/adopt", {legacy_id: adoptionLegacyId, approve: true}, function(code, text) {
            if (code !== 200) {
                root.showNotice(root.errorText(code, text))
                return
            }
            try {
                var v = JSON.parse(text)
                root.adoptionData = {
                    packageName: v.package || root.adoptionLegacyId,
                    legacyId: root.adoptionLegacyId,
                    managedCount: (v.managed || []).length,
                    matchCount: (v.managed || []).length, modifiedCount: 0,
                    ownerDataCount: (v.owner_data || []).length,
                    blocked: false, stopReason: "", currentStep: 3,
                    steps: ["Detect", "Verify", "Snapshot", "Adopt"],
                    summary: "ADOPTED · " + (v.status || "ok"),
                    ownerSummary: "receipt provenance legacy-adopted",
                    inventory: root.adoptionData.inventory || [],
                    notice: "Receipt written. No service was started by adoption."
                }
                root.showNotice("Adoption receipt written for " + (v.package || root.adoptionLegacyId))
                root.refreshPackages()
            } catch (e) { root.showNotice("Adoption response was not valid JSON") }
        })
    }
    function openMigration() {
        if (!demoMode) {
            showNotice("WiFi migration is not exposed by this manager build; use the package plan.")
            return
        }
        migrationData = demo.migration()
        screen = "migration"
        destination = 1
    }
    function requestRebuild() {
        if (vehicleLocked) { showNotice("Vehicle state is not a trusted Park — rebuild locked"); return }
        if (demoMode) { showNotice("Rebuild preview requested; no drag or overflow page exists"); return }
        apiPost(baseUrl + "/layout/rebuild", {}, function(code, text) {
            if (code !== 200) { root.showNotice(root.errorText(code, text)); return }
            try {
                var v = JSON.parse(text)
                root.layoutDoc = v
                root.layoutData = root.normalizeLayout(v)
                root.mergeLayoutTiles(v)
                root.showNotice("Layout rebuilt · registry rev " + (v.revision || "?"))
                root.refreshSettings()
            } catch (e) { root.showNotice("Layout rebuild returned invalid JSON") }
        })
    }
    function dumpLogs() {
        if (demoMode) { showNotice("Redacted log bundle prepared (preview)"); return }
        apiPost(baseUrl + "/logs/dump", {redacted: true}, function(code, text) {
            root.showNotice(code === 200 ? "Redacted log bundle prepared" : root.errorText(code, text))
        })
    }
    // The Settings screen renders a snapshot of settingsGroups; cycling a
    // choice must rewrite the visible rows, not only the shared preferences.
    // Works for both the live rows and the preview data.
    function reflectPrefs() {
        var groups = settingsGroups || []
        var next = []
        for (var g = 0; g < groups.length; g++) {
            var group = {}
            for (var key in groups[g]) group[key] = groups[g][key]
            var rows = []
            var source = groups[g].rows || []
            for (var r = 0; r < source.length; r++) {
                var row = {}
                for (var field in source[r]) row[field] = source[r][field]
                if (row.id === "theme") row.value = ScourgePrefs.themeLabel
                else if (row.id === "type") row.value = ScourgePrefs.textSizeLabel
                rows.push(row)
            }
            group.rows = rows
            next.push(group)
        }
        settingsGroups = next
    }
    function onSettingsRow(id) {
        if (id === "package-mode" || id === "root-shell") requestRootMode()
        else if (id === "trust-keys") openReauth("trust", "Replacing or adding an owner trust key requires explicit owner confirmation.")
        else if (id === "registry" || id === "recovery") selectDestination(2)
        else if (id === "adopt") openAdoption()
        else if (id === "log-level" || id === "retention") selectDestination(3)
        else if (id === "ui-contributions") {
            var t = contributions.tweaks || ({})
            var n = contributions.network || ({})
            showNotice("ui.contributions@1 · tweaks " + (t.count || 0) + " · network " + (n.count || 0))
        }
        else if (id === "theme") {
            ScourgePrefs.cycleTheme()
            root.reflectPrefs()
            showNotice("Theme: " + ScourgePrefs.themeLabel)
        }
        else if (id === "type") {
            ScourgePrefs.cycleTextSize()
            root.reflectPrefs()
            showNotice("Text size: " + ScourgePrefs.textSizeLabel)
        }
        else if (id === "unsigned") {
            showNotice("Unsigned is chosen per bundle in Packages → Install; the dialog toggle is off by default.")
        }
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
        apiPost(termUrl + "/open", {park_confirmed: true}, function(code, text) {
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
            root.termReset()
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
        if (demoMode) {
            if (!line) return
            terminalText = terminalText + "$ " + line + "\n(preview) command accepted by the local demo\n$ "
            idleTimer.restart()
            return
        }
        // Enter on an empty line still sends a newline, like a real terminal.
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

    // ---- minimal terminal emulator -----------------------------------
    // The PTY stream contains CR, backspace, ESC[K and cursor moves that a
    // plain TextEdit append cannot render: every shell prompt redraw would
    // append a duplicate copy. Emulate a small screen buffer instead and
    // render it as plain text for the read-only console view.
    property var termScreen: [""]
    property int termCursorRow: 0
    property int termCursorCol: 0
    property string termPending: ""
    property int termMaxRows: 500
    property int termMaxCols: 1000

    function termReset() {
        termScreen = [""]
        termCursorRow = 0
        termCursorCol = 0
        termPending = ""
        terminalText = ""
    }

    function termEnsureRow(r) {
        var limit = Math.min(Math.max(0, r), termMaxRows - 1)
        while (termScreen.length <= limit) termScreen.push("")
    }

    function termPutChar(c) {
        termCursorRow = Math.min(Math.max(0, termCursorRow), termMaxRows - 1)
        if (termCursorCol >= termMaxCols) return
        termEnsureRow(termCursorRow)
        var line = termScreen[termCursorRow]
        while (line.length < termCursorCol) line += " "
        if (termCursorCol < line.length)
            line = line.substring(0, termCursorCol) + c + line.substring(termCursorCol + 1)
        else
            line += c
        termScreen[termCursorRow] = line
        termCursorCol++
    }

    function termHandleCsi(params, cmd) {
        var parts = params.split(";")
        var p1 = parseInt(parts[0]) || 0
        var n = p1 || 1
        if (cmd === "A") termCursorRow = Math.max(0, termCursorRow - n)
        else if (cmd === "B") termCursorRow = Math.min(termMaxRows - 1, termCursorRow + n)
        else if (cmd === "C") termCursorCol = Math.min(termMaxCols - 1, termCursorCol + n)
        else if (cmd === "D") termCursorCol = Math.max(0, termCursorCol - n)
        else if (cmd === "H" || cmd === "f") {
            termCursorRow = Math.min(termMaxRows - 1, Math.max(0, (parseInt(parts[0]) || 1) - 1))
            termCursorCol = Math.min(termMaxCols - 1, Math.max(0, (parseInt(parts[1]) || 1) - 1))
        }
        else if (cmd === "G") termCursorCol = Math.min(termMaxCols - 1, Math.max(0, n - 1))
        else if (cmd === "d") termCursorRow = Math.min(termMaxRows - 1, Math.max(0, n - 1))
        else if (cmd === "K") {
            termEnsureRow(termCursorRow)
            var line = termScreen[termCursorRow]
            if (p1 === 1) {
                // EL 1: blank from the start of the line through the cursor.
                var keep = Math.min(line.length, termCursorCol + 1)
                termScreen[termCursorRow] =
                    new Array(keep + 1).join(" ") + line.substring(keep)
            } else if (p1 === 2) {
                // EL 2: clear the whole line; cursor does not move.
                termScreen[termCursorRow] = ""
            } else {
                // EL 0: blank from the cursor to the end of the line.
                termScreen[termCursorRow] =
                    line.substring(0, Math.min(line.length, termCursorCol))
            }
        }
        else if (cmd === "J") {
            if (p1 === 2) {
                // ED 2: clear the screen; cursor position is unchanged.
                termScreen = [""]
            } else if (p1 === 1) {
                // ED 1: blank all rows above the cursor and through the
                // cursor column; rows below stay, cursor does not move.
                var rows = []
                for (var r = 0; r < termCursorRow; r++) rows.push("")
                termEnsureRow(termCursorRow)
                var cur = termScreen[termCursorRow]
                var keepN = Math.min(cur.length, termCursorCol + 1)
                rows.push(new Array(keepN + 1).join(" ") + cur.substring(keepN))
                for (var r2 = termCursorRow + 1; r2 < termScreen.length; r2++)
                    rows.push(termScreen[r2])
                termScreen = rows
            } else {
                // ED 0: blank from the cursor to the end of the screen.
                termEnsureRow(termCursorRow)
                termScreen[termCursorRow] =
                    termScreen[termCursorRow].substring(0, Math.min(
                        termScreen[termCursorRow].length, termCursorCol))
                termScreen = termScreen.slice(0, termCursorRow + 1)
            }
        }
        // SGR colors, mode sets/resets and all other CSI commands are ignored.
    }

    function termFeed(data) {
        var s = termPending + data
        termPending = ""
        var i = 0
        while (i < s.length) {
            var ch = s.charAt(i)
            if (ch === "\x1b") {
                if (i + 1 >= s.length) { termPending = s.substring(i); break }
                var next = s.charAt(i + 1)
                if (next === "[") {
                    var j = i + 2
                    // A CSI sequence ends at the first byte in 0x40..0x7E.
                    while (j < s.length && !/[@-~]/.test(s.charAt(j))) j++
                    if (j >= s.length) { termPending = s.substring(i); break }
                    termHandleCsi(s.substring(i + 2, j), s.charAt(j))
                    i = j + 1
                } else if (next === "]") {
                    var k = i + 2
                    while (k < s.length && s.charAt(k) !== "\x07"
                           && !(s.charAt(k) === "\x1b" && s.charAt(k + 1) === "\\")) k++
                    if (k >= s.length) { termPending = s.substring(i); break }
                    i = k + 1
                    if (s.charAt(k) === "\x1b") i++
                } else if (next === "(" || next === ")") {
                    // Character-set designation: ESC ( B / ESC ) 0.
                    if (i + 2 >= s.length) { termPending = s.substring(i); break }
                    i += 3
                } else {
                    if (next === "M") termCursorRow = Math.max(0, termCursorRow - 1)
                    else if (next === "c") { termScreen = [""]; termCursorRow = 0; termCursorCol = 0 }
                    i += 2
                }
            }
            else if (ch === "\r") { termCursorCol = 0; i++ }
            else if (ch === "\n") {
                termEnsureRow(termCursorRow)
                if (termCursorRow >= termMaxRows - 1) {
                    termScreen = termScreen.slice(1)
                    termScreen.push("")
                    termCursorRow = termMaxRows - 1
                } else {
                    termCursorRow++
                }
                i++
            }
            else if (ch === "\b") { if (termCursorCol > 0) termCursorCol--; i++ }
            else if (ch === "\t") {
                termCursorCol = Math.min(termMaxCols - 1,
                    (Math.floor(termCursorCol / 8) + 1) * 8); i++
            }
            else if (ch === "\x07" || ch === "\x7f") { i++ }
            else if (ch < " ") { i++ }
            else { termPutChar(ch); i++ }
        }
        if (termPending.length > 4096) termPending = ""
        termRender()
    }

    function termRender() {
        // Bound the screen buffer so a long-running command (yes, dmesg -w)
        // cannot grow it without limit; keep the most recent 500 rows and
        // shift the cursor row accordingly.
        if (termScreen.length > 500) {
            var drop = termScreen.length - 500
            termScreen = termScreen.slice(drop)
            termCursorRow = Math.max(0, termCursorRow - drop)
        }
        var lines = termScreen.slice()
        while (lines.length > 1 && lines[lines.length - 1] === "") lines.pop()
        var text = lines.join("\n")
        if (text.length > 60000) text = text.slice(-60000)
        terminalText = text
    }

    function toggleOsk() {
        if (Qt.inputMethod.visible) Qt.inputMethod.hide()
        else Qt.inputMethod.show()
    }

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
                if (v.lost) root.termReset()
                if (v.data) root.termFeed(v.data)
                if (v.offset !== undefined) root.terminalOffset = v.offset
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
                                           reauth: "ui-confirmed"}, function(code, text) {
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
    Component.onCompleted: probeManager()
    onDemoModeChanged: {
        if (demoMode && !demoLoaded) loadDemo()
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

    // ---- manager response normalization --------------------------------
    function normalizePackage(v) {
        var provenance = v.provenance || "manager"
        var state = v.state || "installed"
        var trust = provenance === "image-baked" ? "image-baked"
                    : provenance === "legacy-adopted" ? "owner-key" : "signed"
        return {
            id: v.id, name: v.display_name || v.id, version: v.version || "", state: state,
            trust: trust, kind: v["class"] || "app", scope: v.scope || "package",
            size: v.size || "", lineage: v.lineage || "", protected: v.protected === true,
            removable: v.removable === true,
            adopted: provenance === "legacy-adopted", legacy: state === "legacy",
            deprecated: state === "deprecated", source: provenance,
            status: v.status || "ok", installedAt: "",
            validation: [], tiles: [], services: [], capabilities: [], relations: [],
            rollback: "The manager restores the previous files, service state and receipt.",
            danger: v.protected === true ? "Protected platform package — no uninstall."
                                         : "Remove opens a plan; nothing is removed directly."
        }
    }
    function normalizeStatus(v, base) {
        var p = base || ({})
        var inst = v.installed
        p.id = v.id || p.id
        p.name = (inst && inst.display_name) || p.name || p.id
        p.version = (inst && inst.version) || p.version || ""
        p.state = "installed"
        p.protected = inst ? inst.protected === true : p.protected === true
        p.removable = inst ? inst.removable === true : p.removable === true
        p.adopted = inst ? inst.provenance === "legacy-adopted" : p.adopted === true
        p.legacyId = inst ? (inst.legacy_id || "") : ""
        p.lineage = inst ? (inst.lineage || "") : (p.lineage || "")
        p.kind = inst ? (inst["class"] || "app") : (p.kind || "app")
        p.scope = inst ? (inst.scope || "package") : (p.scope || "package")
        p.trust = inst
            ? (inst.provenance === "image-baked" ? "image-baked"
               : inst.provenance === "legacy-adopted" ? "owner-key" : "signed")
            : (p.trust || "signed")
        p.source = inst ? (inst.provenance || "manager receipt") : "manager status"
        p.size = inst ? ((inst.files || []).length + " files") : ""
        p.installedAt = inst && inst.installed_at ? String(inst.installed_at) : ""
        p.tiles = inst ? (inst.ui_tiles || []).map(function(t) {
            return {id: t.tile_id, page: "—", slot: "—", state: "declared"}
        }) : []
        p.services = inst ? (inst.services || []).map(function(s) {
            return {unit: s, state: "declared", policy: "package-owned"}
        }) : []
        p.capabilities = []
        if (inst) {
            for (var i = 0; i < (inst.provides || []).length; i++) {
                var c = inst.provides[i]
                p.capabilities.push({name: c.name || c.capability || "capability",
                                     version: c.version || 1, direction: "provides"})
            }
        }
        p.relations = []
        if (inst) {
            for (var r = 0; r < (inst.replaces || []).length; r++) {
                var rep = inst.replaces[r]
                p.relations.push({kind: "replaces", target: rep.id || rep.package || "package"})
            }
            for (var cf = 0; cf < (inst.conflicts || []).length; cf++) {
                var con = inst.conflicts[cf]
                p.relations.push({kind: "conflicts", target: con.name || con.capability || "capability",
                                  severity: con.severity || ""})
            }
        }
        var facets = []
        var verify = v.verify || []
        for (var q = 0; q < verify.length; q++) {
            var item = verify[q]
            var st = item.status === "ok" || item.status === "ok-anchors"
                     || item.status === "image-baked" ? "pass"
                     : item.status === "unprovisioned" ? "warn" : "fail"
            facets.push({label: item.name, status: st, detail: item.detail || item.status})
        }
        p.validation = facets
        p.rollback = "The manager restores the previous files, service state and receipt."
        p.danger = p.protected ? "Protected platform package — no uninstall."
                               : "Remove opens a plan; nothing is removed directly."
        p.statusLoaded = true
        return p
    }
    function fetchStatus(id) {
        if (demoMode || !id) return
        apiGet(baseUrl + "/status?id=" + encodeURIComponent(id), function(code, text) {
            if (code !== 200) return
            try {
                var v = JSON.parse(text)
                var updated = root.normalizeStatus(v, root.findPackage(v.id))
                var next = []
                for (var i = 0; i < root.packageRows.length; i++)
                    next.push(root.packageRows[i].id === updated.id ? updated : root.packageRows[i])
                root.packageRows = next
                if (root.selectedPackageId === updated.id) root.selectedPackage = updated
                root.mergeLayoutTiles(root.layoutDoc)
            } catch (e) {}
        })
    }

    function normalizePlan(v, bundle) {
        var hard = []
        var soft = []
        var multi = false
        var warnings = v.warnings || []
        for (var i = 0; i < warnings.length; i++) {
            var w = warnings[i]
            if (w.family === "multi-step") multi = true
            var entry = {id: w.id, code: w.code || "",
                         h1: w.h1 === true, title: w.title || "",
                         body: w.body || "", rollback: w.rollback || "",
                         family: w.family || "", severity: w.severity || "hard"}
            if (w.accept_required === true || w.severity === "hard") hard.push(entry)
            else soft.push(entry)
        }
        var changes = []
        var files = v.files || []
        for (var f = 0; f < files.length; f++) {
            changes.push({kind: files[f].action || "write",
                          path: files[f].destination || "",
                          detail: files[f].description || files[f].expected || ""})
        }
        var steps = v.system_steps || []
        for (var s = 0; s < steps.length; s++) {
            changes.push({kind: "system", path: steps[s], detail: "manager system change"})
        }
        var notes = v.notes || []
        var summary = notes.join(" ")
        if (summary.length === 0) summary = "Plan for " + (v.display_name || v.id || "package") + "."
        return {
            id: v.id, displayName: v.display_name || v.id, version: v.version || "",
            summary: summary, summaryLabel: (v.display_name || v.id) + " " + (v.version || ""),
            planId: v.plan_id || "", planSha256: v.plan_sha256 || "",
            consentFp: v.consent_fp || "", registryRev: v.registry_rev || 0,
            age: "just now", stale: false,
            trust: v.trust || "manager", signed: v.trust !== "unsigned",
            unsigned: v.trust === "unsigned",
            preflight: {freeBytes: "manager preflight", freeInodes: "enforced",
                        reserve: "—", fit: true,
                        detail: "Capacity and inode limits are enforced by the manager; no override."},
            changes: changes, hardWarnings: hard, softWarnings: soft,
            multiStep: multi, steps: steps,
            requiresReboot: v.requires_reboot === true,
            files: files, bundle: bundle
        }
    }
    function requestPlan(bundle, origin) {
        planBundle = bundle
        apiPost(baseUrl + "/plan", {bundle: bundle, allow_unsigned: allowUnsigned}, function(code, text) {
            if (code !== 200) {
                root.showError(code === 409 ? "bundle_invalid" : "bundle_invalid")
                return
            }
            try {
                root.plan = root.normalizePlan(JSON.parse(text), bundle)
            } catch (e) { root.showError("bundle_invalid"); return }
            root.resetConsent()
            root.planBackScreen = origin || "packages"
            root.destination = root.planBackScreen === "overview" ? 0 : 1
            root.screen = "plan"
        })
    }

    function normalizeJob(j) {
        var phases = []
        var src = j.phases || []
        for (var i = 0; i < src.length; i++) {
            var st = src[i].status
            phases.push({label: src[i].name || "phase",
                         state: st === "ok" ? "done" : st === "failed" ? "failed"
                              : st === "running" ? "active" : st === "skipped" ? "done" : "pending",
                         detail: src[i].detail || ""})
        }
        var soft = []
        var sw = j.soft_warnings || []
        for (var s = 0; s < sw.length; s++)
            soft.push({title: typeof sw[s] === "string" ? sw[s] : (sw[s].title || "soft warning"),
                       body: typeof sw[s] === "string" ? "" : (sw[s].body || "")})
        var status = j.status || j.state || "pending"
        var state = status === "running" || status === "pending" ? "running"
                    : status === "failed" ? ((j.error || "").toLowerCase().indexOf("rollback") >= 0
                                             ? "failed_rollback_incomplete" : "failed_rolled_back")
                    : (soft.length > 0 ? "success_soft" : "success")
        return {
            id: j.id || "", packageName: (j.receipt && j.receipt.package)
                        || (root.plan && root.plan.displayName) || "package",
            version: (j.receipt && j.receipt.version) || (root.plan && root.plan.version) || "",
            planId: j.plan_id || "", receiptId: j.receipt_id || "",
            completionSeq: j.completion_seq || 0,
            phases: phases, changed: j.changed || [], unchanged: j.unchanged || [],
            rolledBack: j.rolled_back || [], softWarnings: soft,
            error: j.error || "", rebootRequired: j.reboot_required === true,
            status: status
        }
    }
    function applyJobResponse(j) {
        var normalized = normalizeJob(j)
        job = normalized
        jobState = normalized.status === "running" || normalized.status === "pending"
                   ? "running" : normalized.status === "failed"
                     ? (normalized.error.toLowerCase().indexOf("rollback") >= 0
                        ? "failed_rollback_incomplete" : "failed_rolled_back")
                     : (normalized.softWarnings.length > 0 ? "success_soft" : "success")
        var running = normalized.status === "running" || normalized.status === "pending"
        jobActive = running
        jobUnseen = !running && normalized.completionSeq > lastSeenSeq
        completionSeq = Math.max(completionSeq, normalized.completionSeq)
        rebootRequired = normalized.rebootRequired
        if (running) jobPoll.restart()
        else jobPoll.stop()
    }

    function refreshPackages() {
        apiGet(baseUrl + "/packages", function(code, text) {
            if (code !== 200) {
                root.apiState = "unavailable"
                root.showError("daemon_unavailable")
                return
            }
            try {
                var rows = JSON.parse(text)
                var out = []
                for (var i = 0; i < rows.length; i++) out.push(root.normalizePackage(rows[i]))
                root.packageRows = out
                root.countsData = root.computeCounts(out)
                root.apiState = "online"
                if (!root.selectedPackage || !root.selectedPackage.id) {
                    var first = root.findPackage("wifi")
                    root.selectedPackage = first.id ? first : (out.length > 0 ? out[0] : ({}))
                    root.selectedPackageId = root.selectedPackage.id || ""
                } else {
                    root.fetchStatus(root.selectedPackageId)
                }
                root.refreshOverview()
            } catch (e) { root.showError("daemon_unavailable") }
        })
    }
    function refreshVehicle() {
        apiGet(baseUrl + "/vehicle", function(code, text) {
            if (code !== 200) { root.vehicleState = "unknown"; return }
            try {
                var v = JSON.parse(text)
                if (v.parked === true) root.vehicleState = "parked"
                else if (v.known === true) root.vehicleState = "moving"
                else root.vehicleState = "unknown"
            } catch (e) { root.vehicleState = "unknown" }
        })
    }
    function refreshConfig() {
        apiGet(baseUrl + "/config", function(code, text) {
            if (code !== 200) return
            try {
                var v = JSON.parse(text)
                root.rootMode = v.package_mode === "root"
                root.rootShell = v.root_shell !== false
                root.logMaxBytes = v.log_max_bytes || 0
                root.auditShellCommands = v.audit_shell_commands !== false
                root.refreshSettings()
            } catch (e) {}
        })
    }
    function refreshReceipt() {
        apiGet(baseUrl + "/receipts/last", function(code, text) {
            if (code !== 200) return
            try { root.lastReceipt = JSON.parse(text).receipt || ({}) } catch (e) {}
            root.refreshOverview()
        })
    }
    function refreshJobs() {
        apiGet(baseUrl + "/jobs", function(code, text) {
            if (code !== 200) return
            try {
                var v = JSON.parse(text)
                var jobs = v.jobs || v
                if (!jobs || !jobs.length) {
                    root.jobActive = false
                    root.jobUnseen = false
                    root.job = ({})
                    root.jobState = ""
                    root.completionSeq = v.completion_seq || root.completionSeq
                    root.refreshOverview()
                    return
                }
                var selected = null
                for (var i = 0; i < jobs.length; i++)
                    if (jobs[i].status === "running" || jobs[i].status === "pending") selected = jobs[i]
                if (selected === null) selected = jobs[jobs.length - 1]
                root.applyJobResponse(selected)
                root.refreshOverview()
            } catch (e) {}
        })
    }
    function normalizeLayout(v) {
        var pages = []
        for (var p = 1; p <= (v.pages || 0); p++)
            pages.push({page: p, free: [], total: v.cells_per_page || 0, freeKnown: false})
        var registry = []
        var tiles = v.tiles || []
        for (var t = 0; t < tiles.length; t++) {
            registry.push({page: tiles[t].page, cell: tiles[t].cell,
                           packageName: (tiles[t].package || "package") + " · " + (tiles[t].tile_id || "tile"),
                           state: "placed", reason: "manager first-free-cell"})
        }
        var allApps = v.all_apps || []
        var fallback = []
        for (var a = 0; a < allApps.length; a++) {
            var entry = allApps[a]
            fallback.push((entry.package || "package") + " · " + (entry.tile_id || "tile")
                          + " (no free cell)")
            registry.push({page: 0, cell: 0,
                           packageName: (entry.package || "package") + " · " + (entry.tile_id || "tile"),
                           state: "fallback", reason: "no free cell · All Apps"})
        }
        return {
            pages: pages, registry: registry, fallback: fallback,
            cellsPerPage: v.cells_per_page || 0,
            allMenusHost: v.fallback_available === true,
            basicHomeSupported: false, oemFixed: true,
            revision: v.revision || 0, rebuilt: "manager", rebuildEnabled: true
        }
    }
    function mergeLayoutTiles(v) {
        if (!v || !v.tiles || v.tiles.length === 0) return
        var placed = {}
        for (var i = 0; i < v.tiles.length; i++) placed[v.tiles[i].tile_id] = v.tiles[i]
        var next = []
        for (var p = 0; p < packageRows.length; p++) {
            var pkg = packageRows[p]
            if (pkg.statusLoaded !== true) { next.push(pkg); continue }
            var copy = {}
            for (var key in pkg) copy[key] = pkg[key]
            copy.tiles = (pkg.tiles || []).map(function(t) {
                var slot = placed[t.id]
                return {id: t.id, page: slot ? slot.page : "—",
                        slot: slot ? slot.cell : "—", state: slot ? "placed" : "declared"}
            })
            next.push(copy)
        }
        packageRows = next
        if (selectedPackageId.length > 0) selectedPackage = findPackage(selectedPackageId)
    }
    function refreshLayout() {
        apiGet(baseUrl + "/layout/tiles", function(code, text) {
            if (code !== 200) return
            try {
                var v = JSON.parse(text)
                root.layoutDoc = v
                root.layoutData = root.normalizeLayout(v)
                root.mergeLayoutTiles(v)
            } catch (e) { return }
            root.refreshSettings()
            root.refreshOverview()
        })
    }
    function refreshContributions() {
        var hosts = ["tweaks", "network"]
        for (var i = 0; i < hosts.length; i++) {
            (function(host) {
                root.apiGet(root.baseUrl + "/ui/contributions?host=" + host, function(code, text) {
                    var value = {count: 0, stateRevision: "", available: false}
                    if (code === 200) {
                        try {
                            var v = JSON.parse(text)
                            value.count = (v.descriptors || []).length
                            value.stateRevision = v.state_revision || ""
                            value.available = true
                        } catch (e) {}
                    }
                    var next = {}
                    next.tweaks = root.contributions.tweaks || ({})
                    next.network = root.contributions.network || ({})
                    next[host] = value
                    root.contributions = next
                    root.refreshSettings()
                })
            })(hosts[i])
        }
    }
    function refreshHealth() {
        apiGet(baseUrl + "/health", function(code, text) {
            if (code !== 200) return
            try {
                var v = JSON.parse(text)
                root.managerVersion = v.version || root.managerVersion
                root.managerOk = v.ok === true
                root.managerRecovery = v.recovery || ""
                root.managerPending = v.pending_transaction || ""
                var t = root.contributions.tweaks || ({})
                var n = root.contributions.network || ({})
                root.diagnosticsData = {
                    health: [
                        {name: "Manager daemon", status: root.managerOk ? "ok" : "warn",
                         detail: root.managerVersion || "connected", checked: "now"},
                        {name: "Recovery", status: root.managerRecovery.length > 0
                         || root.managerPending.length > 0 ? "warn" : "ok",
                         detail: root.managerRecovery || root.managerPending || "clean", checked: "now"},
                        {name: "Registry", status: "ok",
                         detail: "rev " + (root.layoutData.revision || "—"), checked: "now"},
                        {name: "Contributions", status: "ok",
                         detail: "tweaks " + (t.count || 0) + " · network " + (n.count || 0),
                         checked: "now"}
                    ],
                    sources: ["scourged", "scourge-term", "scourge-micomd", "scourge-logd"],
                    levels: ["all", "info", "warn", "error"],
                    logs: root.diagnosticsData.logs || []
                }
                root.refreshSettings()
                root.refreshOverview()
            } catch (e) {}
        })
    }
    function refreshLogs() {
        if (demoMode) return
        apiGet(baseUrl + "/logs?source=" + encodeURIComponent(logSource === "all" ? "scourged" : logSource)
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
    function refreshSettings() {
        if (demoMode) return
        var tweaks = contributions.tweaks || ({})
        var network = contributions.network || ({})
        var uiValue = (tweaks.available ? "tweaks " + tweaks.count : "tweaks —")
                    + " · " + (network.available ? "network " + network.count : "network —")
        var recovery = managerRecovery.length > 0 ? "recovery failed"
                     : managerPending.length > 0 ? "recovery pending" : "clean"
        settingsGroups = [
            {name: "Package mode", rows: [
                {id: "package-mode", title: "Execution mode",
                 value: rootMode ? "Root" : "Permissioned",
                 detail: rootMode ? "MICOM grant enforcement is lifted; persists across reboot."
                                  : "MICOM grants enforced"},
                {id: "root-shell", title: "Root shell",
                 value: rootShell ? "Available" : "Disabled",
                 detail: "Owner tool under Diagnostics"}
            ]},
            {name: "Trust & sources", rows: [
                {id: "trust-keys", title: "Bundle trust",
                 value: "Manager", detail: "Signed Ed25519 bundles; unsigned needs explicit hard warning"},
                {id: "unsigned", title: "Unsigned bundles",
                 value: "Per plan", detail: "Chosen in the bundle dialog; off by default"},
                {id: "bundle-source", title: "Bundle path",
                 value: bundlePath.length > 0 ? "Selected" : "Not selected",
                 detail: bundlePath.length > 0 ? bundlePath : "Choose a USB bundle from Packages → Install"}
            ]},
            {name: "Interface", rows: [
                {id: "theme", title: "Theme", value: ScourgePrefs.themeLabel,
                 detail: "Click to cycle: Follow stock · Day · Night"},
                {id: "type", title: "Text size", value: ScourgePrefs.textSizeLabel,
                 detail: "Click to cycle: Stock · Small · Large"},
                {id: "ui-contributions", title: "UI contributions", value: uiValue,
                 detail: "ui.contributions@1 from the manager registry"}
            ]},
            {name: "Registry & recovery", rows: [
                {id: "registry", title: "Registry revision",
                 value: String(layoutData.revision || "—"),
                 detail: "Manager-owned layout generation"},
                {id: "recovery", title: "Recovery state", value: recovery,
                 detail: managerPending.length > 0 ? managerPending : "No pending transaction"},
                {id: "adopt", title: "Legacy adoption", value: "Verify…",
                 detail: "Exact inventory, snapshot, legacy-adopted receipt — not install"}
            ]},
            {name: "Logging", rows: [
                {id: "log-level", title: "Log level", value: logLevel,
                 detail: "Bounded logs from the manager"},
                {id: "retention", title: "Per-file cap",
                 value: logMaxBytes > 0 ? (Math.round(logMaxBytes / 1024) + " KB") : "manager default",
                 detail: auditShellCommands ? "shell command audit on" : "shell command audit off"}
            ]},
            {name: "About", rows: [
                {id: "about", title: "SCOURGE UI", value: "0.8.0/dev",
                 detail: "offline-validated · car pending"},
                {id: "license", title: "Manager", value: managerVersion || "connected",
                 detail: "AGPL-3.0-only · no car claim"}
            ]}
        ]
    }
    function refreshOverview() {
        if (demoMode) return
        var inbox = []
        if (!managerOk || managerRecovery.length > 0 || managerPending.length > 0) {
            inbox.push({title: "Manager recovery required",
                        body: managerRecovery || managerPending || "health reports not ok",
                        tone: "danger", badge: "Open", action: "diagnostics"})
        }
        if (jobUnseen && job.id) {
            inbox.push({title: "Job finished — " + job.packageName,
                        body: "Receipt " + (job.receiptId || "pending")
                              + (rebootRequired ? " · reboot required" : ""),
                        tone: "warning", badge: "Open", action: "job"})
        }
        if (layoutData.allMenusHost === false) {
            inbox.push({title: "All Apps fallback unavailable",
                        body: "Overflow tiles cannot be placed; fix the AllMenus host patch.",
                        tone: "danger", badge: "Layout", action: "layout"})
        }
        if (inbox.length === 0) {
            inbox.push({title: "No decisions waiting",
                        body: "Manager connected · packages, layout and jobs are current",
                        tone: "success", badge: "Browse", action: "packages"})
        }
        inboxData = inbox.slice(0, 3)
        var receiptText = lastReceipt.package ? (lastReceipt.package + " " + (lastReceipt.version || "")) : "none"
        var tweaks = contributions.tweaks || ({})
        var network = contributions.network || ({})
        systemData = [
            {label: "Manager", value: managerOk ? (managerVersion || "connected") : "recovery"},
            {label: "Receipt", value: receiptText},
            {label: "Registry", value: "rev " + (layoutData.revision || "—")},
            {label: "Sources", value: "ui " + (tweaks.count || 0) + "/" + (network.count || 0)}
        ]
    }
    function refreshAll() {
        if (demoMode) { if (!demoLoaded) loadDemo(); return }
        apiState = "connecting"
        refreshPackages()
        refreshVehicle()
        refreshConfig()
        refreshJobs()
        refreshLayout()
        refreshContributions()
        refreshHealth()
        refreshReceipt()
        refreshLogs()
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
                connectionState: root.connectionState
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
                        var act = root.inboxData[index] ? root.inboxData[index].action : ""
                        if (act === "plan") root.openPlanFromOverview()
                        else if (act === "adoption") root.openAdoption()
                        else if (act === "job") root.showJob()
                        else if (act === "layout") root.selectDestination(2)
                        else if (act === "diagnostics") root.selectDestination(3)
                        else root.selectDestination(1)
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
                    onRemoveClicked: root.requestRemoval()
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
                    onAdoptClicked: root.confirmAdoption()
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
                    preview: root.demoMode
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
                    id: terminalScreen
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
                    onOskToggleRequested: root.toggleOsk()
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
        cardHeight: 460
        inputVisible: false
        primaryLabel: "Confirm"
        secondaryLabel: "Cancel"
        danger: root.reauthTarget === "h1" || root.reauthTarget === "root"
        onAccepted: root.confirmReauth()
        onDismissed: { root.reauthOpen = false; root.reauthInput = "" }
    }

    ScourgeBundlePicker {
        id: bundlePicker
        objectName: "bundlePicker"
        visible: root.bundleDialogOpen
        reason: root.bundleReason
        startPath: root.bundleStartPath
        onPicked: root.acceptBundle(bundlePicker.path, bundlePicker.allowUnsigned)
        onCancelled: root.bundleDialogOpen = false
    }

    ScourgeDialog {
        id: adoptDialog
        objectName: "adoptDialog"
        visible: root.adoptDialogOpen
        title: "Legacy adoption"
        body: "Enter the catalogued legacy id. The manager verifies the exact managed inventory and owner data before writing a legacy-adopted receipt. Adoption is not install."
        cardWidth: 678
        cardHeight: 470
        inputVisible: true
        inputPlaceholder: "Legacy id, for example battery"
        inputText: root.adoptInput
        primaryLabel: "Verify"
        secondaryLabel: "Cancel"
        onInputEdited: root.adoptInput = text
        onAccepted: root.confirmAdoptId()
        onDismissed: root.adoptDialogOpen = false
    }

    ScourgeDialog {
        id: removalDialog
        objectName: "removalDialog"
        visible: root.removalOpen
        title: "Remove " + root.removalName
        body: root.removalBody
        cardWidth: 972
        cardHeight: 480
        primaryLabel: "Remove"
        secondaryLabel: "Cancel"
        danger: true
        onAccepted: root.confirmRemoval()
        onDismissed: root.removalOpen = false
    }
}
