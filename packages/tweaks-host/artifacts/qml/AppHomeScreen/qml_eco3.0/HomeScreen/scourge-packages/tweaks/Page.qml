// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Tweaks settings host. AdapterPageHost owns y=90/h=630, visibility, focus and
// the input shield, and provides a fallback background; this page paints its
// own 630-band day/night surface and renders only standard contribution
// delegates through the docs/26 control API. Colors come from HomeThemeHelper,
// images from defineModel/Q_ThemeImage and sizes from ConstantModel, so
// day/night follows the head unit theme.
import QtQuick 2.0
import "../../../component"
import "../../../component/common"
import "../../../component/scourge-packages/tweaks"

Item {
    id: root
    // Passive package content. The adapter owns the viewport, visibility and
    // focus; this page exposes the generation handshake and requests close
    // through the host.
    property int qmlGeneration: 1
    property var entry: null
    property var pageHost: null
    signal closeRequested()

    property string registryUrl: "file:///rw_data/scourge/ui/registry/tweaks.json"
    property string coreUrl: "http://127.0.0.1:8091"
    // Apply goes through the core's loopback bridge, not to /control/<id>.
    property string bridgeUrl: "http://127.0.0.1:8091/v1/apply"
    property string packagesRoot: "file:///rw_data/scourge/packages"

    width: parent ? parent.width : ConstantModel.SCREEN_WIDTH
    height: parent ? parent.height : ConstantModel.CONTENT_WITH_MENUBAR_AREA_HEIGHT
    clip: true
    objectName: "tweaksPage"

    // The adapter host paints its own dark band; the page supplies the stock
    // day/night surface so the day palette never lands on a night background.
    readonly property bool dayMode: typeof AppHomeModel === "undefined"
                                    || AppHomeModel.dayLightSuffix === "#GUI_DAY"
    readonly property int confirmBodyLines: 7

    function tr(label) {
        return TweaksText.tr(label)
    }

    readonly property int pageGutter: 33
    readonly property int contentWidth: Math.min(width - 48, 1400)
    readonly property int contentX: (width - contentWidth) / 2
    readonly property int headerHeight: 120
    readonly property int closeWidth: 220

    // Registry-derived display model. `groups` keeps the package-wide order
    // and identity: one header per group, rows below it.
    property var controls: []
    property var groups: []
    property var values: ({})
    property var zoneCatalog: ({})
    // Runtime GET /control/<id> hints: dynamic option lists (dlt.context) and
    // multi-line row metadata (DLT context level/footprint). Keyed by id.
    property var dynamicOptions: ({})
    property var controlMeta: ({})
    // id -> { busy: bool, error: string }. Page-level so a registry refresh
    // never loses a pending write or an error.
    property var rowStates: ({})
    // id -> value before the optimistic write, so a failed bridge call can
    // revert the row immediately instead of waiting for a read that may also
    // fail when the core is down.
    property var pendingPrevious: ({})
    // id -> {id, value|run}. Kept after a failed write so Retry can replay
    // every failed row, not just the most recent one.
    property var failedIntents: ({})
    // The manager's registration generation. The bridge sends this as
    // `state_revision`; it is not the core's own read revision.
    property string registryRevision: ""
    // The core's read revision from /control; a liveness counter, never the
    // manager registry generation.
    property string stateRevision: ""
    // idle | loading | ok | empty | error
    property string registryState: "idle"
    property string statusText: ""
    property bool statusError: false
    // Three consecutive unreadable values mean the core is down; one 404 on a
    // single id (an action may not expose state) must not trip the banner.
    property int valueFailures: 0
    property var groupOrder: ["Night mode", "Display", "Safety", "Clock",
                              "Updates", "Debloat", "Diagnostics"]
    // The two known control pairs. A generic depends_on belongs in
    // ui.contributions@1 and is deliberately not invented here.
    property var dependencies: ({
        "auto-dst.zone": { "parent": "auto-dst.enabled",
                           "hint": "Enable Automatic DST first." },
        "disclaimer.timeout": { "parent": "disclaimer.enabled",
                                "hint": "Enable auto-accept first." }
    })

    // Page-level overlays. Both survive a registry refresh by id.
    property var pickerControl: null
    property var pickerOptions: []
    property string pickerLevel: "region"
    property string pickerValue: ""
    property var confirmControl: null
    // Keep the in-flight bridge request referenced from the page. A local
    // `var xhr` can be collected while a slow apply is in flight, which turns
    // a valid response into status 0.
    property var bridgeXhr: null

    // Qt 5.4 has no Qt.callLater(); a zero-interval Timer defers the
    // selected-zone scroll until the picker delegates have laid out.
    Timer {
        id: pickerScrollTimer
        interval: 0
        repeat: false
        onTriggered: root.scrollPickerToSelected()
    }

    readonly property int pendingCount: countPending()
    readonly property bool serviceUnavailable: valueFailures >= 3
    readonly property string countText: buildCountText()
    readonly property bool hostRequested: pageHost !== null
                                          && pageHost !== undefined
                                          && pageHost.requested !== undefined
                                          ? pageHost.requested === true
                                          : true
    readonly property bool retryVisible: registryState === "ok"
                                         && !serviceUnavailable
                                         && failedIntentCount() > 0
    readonly property string stateText: registryState === "loading"
                                        ? tr("Loading tweaks…")
                                        : (registryState === "empty"
                                           ? tr("No tweak packages installed")
                                           : "")
    readonly property string bannerText: registryState === "error"
                                         ? tr("No Tweaks registry available.")
                                         : (serviceUnavailable
                                            ? tr("Tweaks service unavailable — changes are locked.")
                                            : (statusText.length > 0 && statusError
                                               ? statusText
                                               : (pendingCount > 0
                                                  ? tr("Applying change…")
                                                  : statusText)))
    readonly property bool bannerError: registryState === "error" || statusError
                                        || serviceUnavailable
    readonly property int bannerHeight: bannerText.length > 0
                                        ? (retryVisible ? 78 : 52)
                                        : 0

    // Foreground loss closes the overlays. The adapter also closes the page
    // itself; this binding covers a reused page and the offscreen test.
    readonly property bool atOtherApp: typeof AppHomeModel !== "undefined"
                                       && AppHomeModel.isAtOtherApp

    onAtOtherAppChanged: if (atOtherApp) closeOverlays()
    onHostRequestedChanged: if (!hostRequested) closeOverlays()
    onVisibleChanged: if (!visible) closeOverlays()

    // The adapter paints its own dark band behind the page. Supply the stock
    // surface here so the day palette is never drawn on the night background
    // (and vice versa); both tokens are ConstantModel values.
    Rectangle {
        objectName: "tweaksBackground"
        anchors.fill: parent
        z: -100
        color: root.dayMode ? ConstantModel.GENERAL_COLOR_BRIGHT_GREY
                            : ConstantModel.GENERAL_COLOR_BLACK_HMC
    }

    function valueFor(id, fallback) {
        return values[id] === undefined ? fallback : values[id]
    }

    function zonesFor(id) {
        return zoneCatalog[id] === undefined ? [] : zoneCatalog[id]
    }

    function controlById(id) {
        for (var i = 0; i < controls.length; i++)
            if (controls[i].id === id) return controls[i]
        return null
    }

    function rowBusy(id) {
        return rowStates[id] !== undefined && rowStates[id].busy === true
    }

    function rowErrorFor(id) {
        return rowStates[id] !== undefined && rowStates[id].error
               ? rowStates[id].error : ""
    }

    function setRowState(id, busy, error) {
        var next = {}
        for (var key in rowStates) next[key] = rowStates[key]
        next[id] = { busy: busy, error: error ? error : "" }
        rowStates = next
    }

    function rememberPrevious(id, previous) {
        var next = {}
        for (var key in pendingPrevious) next[key] = pendingPrevious[key]
        next[id] = previous
        pendingPrevious = next
    }

    function clearPrevious(id) {
        var next = {}
        for (var key in pendingPrevious)
            if (key !== id) next[key] = pendingPrevious[key]
        pendingPrevious = next
    }

    function restorePrevious(id) {
        // An explicit undefined previous value is still a captured value:
        // hasOwnProperty distinguishes it from "no rollback recorded".
        if (!Object.prototype.hasOwnProperty.call(pendingPrevious, id)) return
        var previous = pendingPrevious[id]
        if (previous !== undefined) {
            setLocalValue(id, previous)
            return
        }
        var control = controlById(id)
        setLocalValue(id, control ? control.default : undefined)
    }

    function failedIntentCount() {
        var total = 0
        for (var key in failedIntents) total++
        return total
    }

    function rememberFailedIntent(id, intent) {
        if (!intent) return
        var next = {}
        for (var key in failedIntents) next[key] = failedIntents[key]
        next[id] = intent
        failedIntents = next
    }

    function clearFailedIntent(id) {
        if (failedIntents[id] === undefined) return
        var next = {}
        for (var key in failedIntents)
            if (key !== id) next[key] = failedIntents[key]
        failedIntents = next
    }

    function refreshFailureBanner() {
        var message = ""
        for (var key in failedIntents) {
            message = rowErrorFor(key)
            if (message.length > 0) break
        }
        statusText = message
        statusError = message.length > 0
    }

    function refreshStateRevision() {
        // Actions have no value; borrow a value-bearing row so a mixed page
        // recovers its core revision before running an action.
        for (var i = 0; i < controls.length; i++) {
            if (controls[i].kind === "action") continue
            if (rowBusy(controls[i].id)) continue
            refreshValue(controls[i].id)
            return true
        }
        return false
    }

    function keepRowStates(allControls) {
        var keep = {}
        for (var i = 0; i < allControls.length; i++)
            keep[allControls[i].id] = true
        var nextStates = {}
        for (var id in rowStates)
            if (keep[id]) nextStates[id] = rowStates[id]
        rowStates = nextStates
        var nextPrevious = {}
        for (var pending in pendingPrevious)
            if (keep[pending]) nextPrevious[pending] = pendingPrevious[pending]
        pendingPrevious = nextPrevious
        var nextFailed = {}
        for (var failed in failedIntents)
            if (keep[failed]) nextFailed[failed] = failedIntents[failed]
        failedIntents = nextFailed
    }

    function countPending() {
        var total = 0
        for (var key in rowStates)
            if (rowStates[key].busy === true) total++
        return total
    }

    function buildCountText() {
        if (controls.length === 0) return ""
        var actions = 0
        for (var i = 0; i < controls.length; i++)
            if (controls[i].kind === "action") actions++
        var settings = controls.length - actions
        var text = settings + " " + tr(settings === 1 ? "setting" : "settings")
        if (actions > 0)
            text += " · " + actions + " " + tr(actions === 1 ? "action" : "actions")
        return text
    }

    function titleFor(id) {
        var control = controlById(id)
        return control ? control.title : id
    }

    function groupRank(name) {
        var rank = groupOrder.indexOf(name)
        return rank < 0 ? groupOrder.length : rank
    }

    function dependencyHint(id) {
        var dependency = dependencies[id]
        if (!dependency) return ""
        var parent = controlById(dependency.parent)
        if (!parent) return ""
        return valueFor(parent.id, parent.default) === true
               ? "" : tr(dependency.hint)
    }

    function actionVerb(control) {
        if (!control) return ""
        if (control.id === "night-mode.identify-front") return tr("Identify")
        if (control.id === "night-mode.release") return tr("Release")
        return tr("Run")
    }

    function setLocalValue(id, value) {
        var next = {}
        for (var key in values) next[key] = values[key]
        next[id] = value
        values = next
    }

    function regionOf(zone) {
        var text = String(zone)
        var index = text.indexOf("/")
        return index < 0 ? text : text.substring(0, index)
    }

    function regionNames() {
        var zones = zonesFor(pickerControl ? pickerControl.id : "")
        var names = []
        for (var i = 0; i < zones.length; i++) {
            var region = regionOf(zones[i])
            if (names.indexOf(region) < 0) names.push(region)
        }
        names.sort()
        return names
    }

    function zonesInRegion(region) {
        var zones = zonesFor(pickerControl ? pickerControl.id : "")
        var out = []
        for (var i = 0; i < zones.length; i++)
            if (regionOf(zones[i]) === region) out.push(zones[i])
        out.sort()
        return out
    }

    function optionEntries(control) {
        if (!control) return []
        var dynamic = dynamicOptions[control.id]
        if (dynamic !== undefined && dynamic !== null) return dynamic
        return control.options ? control.options : []
    }

    function metaFor(id) {
        return controlMeta[id] !== undefined ? controlMeta[id] : ""
    }

    function refreshDltControls() {
        if (controlById("dlt.context") !== null) refreshValue("dlt.context")
        if (controlById("dlt.level") !== null) refreshValue("dlt.level")
    }

    function pickerOptionId(option) {
        return typeof option === "string" ? option : String(option.id)
    }

    function pickerOptionLabel(option) {
        if (typeof option === "string") return option
        return option.label ? option.label : String(option.id)
    }

    function pickerIsSelected(option) {
        if (pickerLevel === "region")
            return regionOf(pickerValue) === String(option)
        return pickerValue === pickerOptionId(option)
    }

    function openPicker(control) {
        if (!control) return
        pickerValue = String(valueFor(control.id, control.default))
        pickerControl = control
        if (control.kind === "timezone") {
            pickerLevel = "region"
            pickerOptions = regionNames()
        } else {
            pickerLevel = "options"
            pickerOptions = optionEntries(control)
        }
        pickerScrollTimer.restart()
    }

    function scrollPickerToSelected() {
        if (pickerList.contentHeight <= 0) return
        for (var i = 0; i < pickerOptions.length; i++) {
            if (!pickerIsSelected(pickerOptions[i])) continue
            var rowTop = i * 78
            var visibleTop = pickerList.contentY
            var visibleBottom = visibleTop + pickerList.height
            if (rowTop >= visibleTop && rowTop + 78 <= visibleBottom) return
            var maxY = Math.max(0, pickerList.contentHeight - pickerList.height)
            pickerList.contentY = Math.max(0, Math.min(maxY,
                rowTop - pickerList.height / 2 + 39))
            return
        }
    }

    function pickerBack() {
        pickerLevel = "region"
        pickerOptions = regionNames()
        pickerScrollTimer.restart()
    }

    function pickerSelect(option) {
        if (pickerLevel === "region") {
            var region = String(option)
            var zones = zonesInRegion(region)
            // A single-level zone such as UTC is a complete choice: select it
            // instead of showing a one-row sub-list.
            if (zones.length === 1 && zones[0] === region) {
                var flatTarget = pickerControl
                closePicker()
                if (flatTarget) applyValue(flatTarget.id, region)
                return
            }
            pickerOptions = zones
            pickerLevel = "zone"
            pickerScrollTimer.restart()
            return
        }
        var target = pickerControl
        if (!target) return
        var selected = pickerOptionId(option)
        closePicker()
        applyValue(target.id, selected)
    }

    function closePicker() {
        pickerControl = null
        pickerOptions = []
        pickerLevel = "region"
    }

    function openConfirm(control) {
        if (!control) return
        closePicker()
        confirmControl = control
    }

    function closeConfirm() {
        confirmControl = null
    }

    function acceptConfirm() {
        var control = confirmControl
        closeConfirm()
        if (control) runAction(control.id)
    }

    function closeOverlays() {
        closePicker()
        closeConfirm()
    }

    function refresh() {
        loadRegistry()
    }

    function loadControlOptions() {
        for (var i = 0; i < controls.length; i++) {
            var control = controls[i]
            if (control.kind !== "timezone" || !control.options_file) continue
            loadTimezoneOptions(control)
        }
    }

    function loadTimezoneOptions(control) {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status !== 200 && xhr.status !== 0) return
            try {
                var data = JSON.parse(xhr.responseText)
                var zones = data.zones ? data.zones : data
                var next = {}
                for (var key in zoneCatalog) next[key] = zoneCatalog[key]
                next[control.id] = zones
                zoneCatalog = next
                // options_sha256 is verified by the manager/receipt before the
                // registry is published; the host trusts that receipt.
            } catch (e) {}
        }
        xhr.open("GET", packagesRoot + "/" + encodeURIComponent(control.package)
                 + "/ui/" + encodeURIComponent(control.options_file))
        xhr.send()
    }

    function flattenRegistry(doc) {
        if (!doc || doc.contract !== "ui.contributions@1" ||
            doc.schema !== 1 || doc.host !== "tweaks" ||
            !doc.state_revision || !doc.descriptors)
            return null
        var out = []
        for (var i = 0; i < doc.descriptors.length; i++) {
            var desc = doc.descriptors[i]
            if (!desc || desc.type !== "control" || !desc.controls) continue
            for (var j = 0; j < desc.controls.length; j++) {
                var control = desc.controls[j]
                control.package = desc.package
                control.group = control.group ? control.group : "Other"
                control.description = control.description ? control.description : ""
                out.push(control)
            }
        }
        out.sort(function(a, b) {
            var rankA = groupRank(a.group)
            var rankB = groupRank(b.group)
            if (rankA !== rankB) return rankA - rankB
            if (a.group !== b.group) return a.group < b.group ? -1 : 1
            if (a.order !== b.order) return a.order - b.order
            if (a.package !== b.package) return a.package < b.package ? -1 : 1
            return a.id < b.id ? -1 : (a.id > b.id ? 1 : 0)
        })
        var groups = []
        var indexByName = {}
        for (var k = 0; k < out.length; k++) {
            var name = out[k].group
            if (indexByName[name] === undefined) {
                indexByName[name] = groups.length
                groups.push({ name: name, packages: [], packagesText: "",
                              controls: [] })
            }
            var group = groups[indexByName[name]]
            group.controls.push(out[k])
            if (group.packages.indexOf(out[k].package) < 0)
                group.packages.push(out[k].package)
        }
        for (var g = 0; g < groups.length; g++) {
            // Keep package ids visible when a group spans several packages.
            groups[g].packagesText = groups[g].packages.join(" · ")
        }
        return { controls: out, groups: groups, revision: doc.state_revision }
    }

    function applyRegistry(flat) {
        // Rebuild the row model only when the registration generation moves;
        // a poll that repeats the same revision updates values in place.
        var rebuild = registryRevision !== flat.revision || controls.length === 0
        registryRevision = flat.revision
        if (rebuild) {
            controls = flat.controls
            groups = flat.groups
            stateRevision = ""
            // A pending write and its error belong to the control id, not to
            // the delegate instance: keep them across a generation bump and
            // drop only ids that left the registry.
            keepRowStates(flat.controls)
            loadControlOptions()
            if (pickerControl !== null) {
                var picker = controlById(pickerControl.id)
                if (picker) pickerControl = picker
                else closePicker()
            }
            if (confirmControl !== null) {
                var confirm = controlById(confirmControl.id)
                if (confirm) confirmControl = confirm
                else closeConfirm()
            }
        }
        registryState = controls.length > 0 ? "ok" : "empty"
        refreshValues()
    }

    function loadRegistry() {
        if (registryState === "idle") registryState = "loading"
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status === 200 || xhr.status === 0) {
                try {
                    var flat = flattenRegistry(JSON.parse(xhr.responseText))
                    if (flat) {
                        applyRegistry(flat)
                        return
                    }
                } catch (e) {}
            }
            controls = []
            groups = []
            values = ({})
            zoneCatalog = ({})
            dynamicOptions = ({})
            controlMeta = ({})
            rowStates = ({})
            pendingPrevious = ({})
            failedIntents = ({})
            closeOverlays()
            registryRevision = ""
            stateRevision = ""
            registryState = "error"
        }
        xhr.open("GET", registryUrl)
        xhr.send()
    }

    function refreshValues() {
        for (var i = 0; i < controls.length; i++) {
            // Actions expose no value; reading one only earns a 404.
            if (controls[i].kind === "action") continue
            var id = controls[i].id
            if (!rowBusy(id)) refreshValue(id)
        }
    }

    function refreshValue(id) {
        var control = controlById(id)
        if (control && control.kind === "action") return
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status !== 200) {
                valueFailures += 1
                return
            }
            try {
                var data = JSON.parse(xhr.responseText)
                if (!data.ok) {
                    valueFailures += 1
                    return
                }
                valueFailures = 0
                setLocalValue(id, data.value)
                if (data.state_revision) stateRevision = data.state_revision
                if (data.options !== undefined && data.options !== null) {
                    var nextOptions = {}
                    for (var optionKey in dynamicOptions)
                        nextOptions[optionKey] = dynamicOptions[optionKey]
                    nextOptions[id] = data.options
                    dynamicOptions = nextOptions
                }
                if (typeof data.metadata === "string") {
                    var nextMeta = {}
                    for (var metaKey in controlMeta)
                        nextMeta[metaKey] = controlMeta[metaKey]
                    nextMeta[id] = data.metadata
                    controlMeta = nextMeta
                }
            } catch (e) {
                statusText = tr("Invalid control response.")
                statusError = true
            }
        }
        xhr.open("GET", coreUrl + "/control/" + encodeURIComponent(id))
        xhr.send()
    }

    // The control plane is the loopback bridge: Qt 5.4 cannot POST to a Unix
    // socket, so the body carries {host,id,value|run,state_revision} and the
    // bridge mints the capability on /run/scourge/control.sock. Nothing secret
    // travels in a query string, and the capability never reaches this page.
    // The car's stock QML network stack has been observed to fail a POST with
    // status 0; the core accepts the same body as a GET query payload. A
    // status-0 **value** apply is idempotent, so it falls back to that proven
    // path. An action is never replayed automatically: it may already have run
    // before the response was lost, and the page must not run it twice.
    function bridgeApply(id, payload, intent) {
        var title = titleFor(id)
        payload.host = "tweaks"
        payload.id = id
        // The manager's capability route checks the registry generation.
        // `stateRevision` is the core's own read counter and would be a
        // stale/future generation (the car has core 9 vs registry 23).
        payload.state_revision = registryRevision
        var body = JSON.stringify(payload)
        var allowFallback = intent.value !== undefined
        bridgePost(body, intent, title, allowFallback)
    }

    function bridgePost(body, intent, title, allowFallback) {
        var xhr = new XMLHttpRequest()
        root.bridgeXhr = xhr
        xhr.open("POST", bridgeUrl)
        // The core does not read this header; text/plain keeps the request
        // simple on network stacks that dislike a JSON content type.
        xhr.setRequestHeader("Content-Type", "text/plain;charset=UTF-8")
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (root.bridgeXhr === xhr) root.bridgeXhr = null
            if (xhr.status === 0) {
                if (allowFallback) {
                    bridgeGet(body, intent, title)
                } else {
                    bridgeResult(xhr, intent, title)
                }
                return
            }
            bridgeResult(xhr, intent, title)
        }
        xhr.send(body)
    }

    function bridgeGet(body, intent, title) {
        var xhr = new XMLHttpRequest()
        root.bridgeXhr = xhr
        xhr.open("GET", bridgeUrl + "?payload="
                 + encodeURIComponent(body))
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (root.bridgeXhr === xhr) root.bridgeXhr = null
            bridgeResult(xhr, intent, title)
        }
        xhr.send()
    }

    function bridgeResult(xhr, intent, title) {
        if (xhr.status !== 200) {
            failedApply(intent.id, title, tr("Could not apply") + " " + title
                        + " (HTTP " + xhr.status + ").", intent)
            return
        }
        try {
            var data = JSON.parse(xhr.responseText)
            if (data.ok === false) {
                failedApply(intent.id, title, title + " " + tr("was rejected")
                            + (data.error ? ": " + data.error : "."), intent)
                return
            }
            if (data.value !== undefined) setLocalValue(intent.id, data.value)
            // The bridge returns the manager's current registry generation.
            if (data.state_revision) registryRevision = data.state_revision
            clearPrevious(intent.id)
            clearFailedIntent(intent.id)
            setRowState(intent.id, false, "")
            refreshFailureBanner()
            // A DLT selection changes both controls' values and metadata.
            if (intent.id === "dlt.context" || intent.id === "dlt.level")
                refreshDltControls()
        } catch (e) {
            failedApply(intent.id, title, tr("Invalid bridge response."), intent)
        }
    }

    function failedApply(id, title, message, intent) {
        // Revert the optimistic value first; the follow-up read is a
        // correction, not the only path back to the real state. An explicit
        // undefined previous value restores the descriptor default.
        restorePrevious(id)
        clearPrevious(id)
        setRowState(id, false, message)
        rememberFailedIntent(id, intent)
        statusText = message
        statusError = true
        refreshValue(id)
    }

    function applyValue(id, value) {
        if (serviceUnavailable) {
            statusText = tr("Tweaks service unavailable — changes are locked.")
            statusError = true
            return
        }
        if (registryState !== "ok") {
            statusText = tr("Tweaks are not available — change not applied.")
            statusError = true
            return
        }
        if (rowBusy(id)) return
        if (!stateRevision) {
            refreshValue(id)
            statusText = tr("Refreshing control state…")
            statusError = false
            return
        }
        var previous = valueFor(id, undefined)
        clearFailedIntent(id)
        setLocalValue(id, value)
        rememberPrevious(id, previous)
        setRowState(id, true, "")
        refreshFailureBanner()
        bridgeApply(id, { value: value }, { id: id, value: value })
    }

    function runAction(id) {
        if (serviceUnavailable) {
            statusText = tr("Tweaks service unavailable — changes are locked.")
            statusError = true
            return
        }
        if (registryState !== "ok") {
            statusText = tr("Tweaks are not available — action not run.")
            statusError = true
            return
        }
        if (rowBusy(id)) return
        if (!stateRevision) {
            if (refreshStateRevision()) {
                statusText = tr("Refreshing control state…")
                statusError = false
            } else {
                // An action-only page has no value-bearing row to borrow the
                // core revision from; that needs a state endpoint.
                statusText = tr("Control state unavailable — actions are locked.")
                statusError = true
            }
            return
        }
        clearFailedIntent(id)
        setRowState(id, true, "")
        refreshFailureBanner()
        bridgeApply(id, { run: true }, { id: id, run: true })
    }

    function retryFailed() {
        if (serviceUnavailable) return
        // One failed row per click, in registry order. Replaying several at
        // once would send the same state_revision twice and the bridge would
        // reject the later writes as stale.
        for (var id in failedIntents) {
            var intent = failedIntents[id]
            if (intent.run === true) runAction(intent.id)
            else applyValue(intent.id, intent.value)
            return
        }
    }

    Timer {
        objectName: "tweaksPollTimer"
        interval: 5000
        // `visible` alone is the page's own flag; the adapter hides its Loader
        // without touching it, so also honor the host's requested state.
        running: visible && (pageHost === null || pageHost === undefined
                             || pageHost.requested === undefined
                             || pageHost.requested === true)
        repeat: true
        onTriggered: root.refresh()
    }

    Component.onCompleted: refresh()

    QText {
        id: pageTitle
        objectName: "tweaksTitle"
        x: root.contentX
        y: 8
        width: root.contentWidth - root.closeWidth - 24
        text: root.tr("Tweaks")
        font.pixelSize: ConstantModel.FONT_SIZE_48
        textBold: true
        color: HomeThemeHelper.normalTextColor
        elide: Text.ElideRight
    }

    QText {
        id: pageCount
        objectName: "tweaksCount"
        x: root.contentX
        y: 72
        width: root.contentWidth - root.closeWidth - 24
        text: root.countText
        font.pixelSize: ConstantModel.FONT_SIZE_33
        color: HomeThemeHelper.normalContentTextColor
        elide: Text.ElideRight
    }

    QHMI_ToggleButton {
        id: closeButton
        objectName: "tweaksClose"
        x: root.contentX + root.contentWidth - root.closeWidth
        y: 6
        width: root.closeWidth
        height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
        label: root.tr("Close")
        labelSize: ConstantModel.FONT_SIZE_39
        labelColor: HomeThemeHelper.normalTextColor
        onBtnRelease: root.closeRequested()
    }

    QText {
        id: banner
        objectName: "tweaksBanner"
        x: root.contentX
        y: root.headerHeight
        width: root.contentWidth - (root.retryVisible ? 204 : 0)
        height: root.bannerHeight
        visible: text.length > 0
        text: root.bannerText
        font.pixelSize: ConstantModel.FONT_SIZE_33
        color: root.bannerError ? ConstantModel.NMODE_COLOR_SPORT
                                : HomeThemeHelper.normalContentTextColor
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }

    QHMI_ToggleButton {
        id: retryButton
        objectName: "tweaksRetry"
        x: root.contentX + root.contentWidth - 180
        y: root.headerHeight
        width: 180
        height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
        visible: root.retryVisible
        label: root.tr("Retry")
        labelSize: ConstantModel.FONT_SIZE_39
        labelColor: HomeThemeHelper.normalTextColor
        onBtnRelease: root.retryFailed()
    }

    QText {
        id: stateLabel
        objectName: "tweaksState"
        x: root.contentX
        y: root.headerHeight + root.bannerHeight
        width: root.contentWidth
        height: visible ? 56 : 0
        visible: text.length > 0
        text: root.stateText
        font.pixelSize: ConstantModel.FONT_SIZE_39
        elide: Text.ElideRight
        color: HomeThemeHelper.normalContentTextColor
        verticalAlignment: Text.AlignVCenter
    }

    Flickable {
        id: list
        objectName: "tweaksList"
        x: root.contentX
        y: root.headerHeight + root.bannerHeight
           + (stateLabel.visible ? 56 : 0) + 8
        width: root.contentWidth - 30
        height: root.height - y - 12
        clip: true
        contentWidth: width
        contentHeight: listColumn.height + 24
        boundsBehavior: Flickable.StopAtBounds
        flickableDirection: Flickable.VerticalFlick

        Column {
            id: listColumn
            width: list.width
            spacing: 0

            Repeater {
                model: root.groups
                delegate: Item {
                    width: listColumn.width
                    height: groupHeader.height + 8 + rowsColumn.height + 8

                    QText {
                        id: groupHeader
                        objectName: "tweaksGroup-" + modelData.name
                        x: root.pageGutter
                        y: 8
                        width: parent.width - root.pageGutter * 2
                               - groupPackages.width - 24
                        text: modelData.name
                        font.pixelSize: ConstantModel.FONT_SIZE_33
                        textBold: true
                        color: HomeThemeHelper.normalContentTextColor
                        elide: Text.ElideRight
                    }

                    QText {
                        id: groupPackages
                        objectName: "tweaksGroupPackages-" + modelData.name
                        anchors.right: parent.right
                        anchors.rightMargin: root.pageGutter
                        y: 15
                        // Size to the joined package ids so a group spanning
                        // several packages keeps every id visible.
                        width: Math.min(implicitWidth,
                                        parent.width - root.pageGutter * 2 - 260)
                        text: modelData.packagesText
                        font.pixelSize: ConstantModel.FONT_SIZE_24
                        horizontalAlignment: Text.AlignRight
                        color: HomeThemeHelper.disableTextColor
                        elide: Text.ElideRight
                    }

                    Column {
                        id: rowsColumn
                        y: groupHeader.height + 8
                        width: parent.width

                        Repeater {
                            model: modelData.controls
                            delegate: ControlRow {
                                id: rowDelegate
                                width: rowsColumn.width
                                control: modelData
                                value: root.valueFor(modelData.id, modelData.default)
                                busy: root.rowBusy(modelData.id)
                                locked: root.serviceUnavailable
                                rowError: root.rowErrorFor(modelData.id)
                                hint: root.dependencyHint(modelData.id)
                                meta: root.metaFor(modelData.id)
                                optionList: root.optionEntries(modelData)
                                verbLabel: root.actionVerb(modelData)
                                onValueEdited: root.applyValue(rowDelegate.control.id,
                                                              rowDelegate.editedValue)
                                onPickerRequested: root.openPicker(rowDelegate.control)
                                onActionRequested: root.openConfirm(rowDelegate.control)
                            }
                        }
                    }
                }
            }
        }
    }

    Q_StraightScrollBar_Opt {
        objectName: "tweaksScrollBar"
        x: root.contentX + list.width + 15
        y: list.y
        width: ConstantModel.STRAIGHT_SCROLL_WIDTH
        height: list.height
        heightSet: list.height
        listContentY: list.contentY
        listContentHeight: list.contentHeight
        listHeight: list.height
        visible: list.contentHeight > list.height + 1
    }

    // ---- in-page picker (select and timezone) -------------------------------
    Item {
        id: pickerLayer
        objectName: "tweaksPicker"
        anchors.fill: parent
        z: 60
        visible: root.pickerControl !== null

        Rectangle {
            anchors.fill: parent
            color: ConstantModel.GENERAL_COLOR_BLACK
            opacity: ConstantModel.GENERAL_OPACITY_PERCENT_70
        }

        MouseArea {
            objectName: "tweaksPickerDismiss"
            anchors.fill: parent
            onClicked: root.closePicker()
        }

        Item {
            id: pickerCard
            objectName: "tweaksPickerCard"
            anchors.centerIn: parent
            width: Math.min(720, root.width - 120)
            height: Math.min(520, root.height - 40)

            QVerticalButton {
                anchors.fill: parent
                topImages: [defineModel.co_bg_popup_mid_t]
                middleImages: [defineModel.co_bg_popup_mid_m]
                botImages: [defineModel.co_bg_popup_mid_b]
            }

            MouseArea {
                objectName: "tweaksPickerCardDismiss"
                anchors.fill: parent
            }

            QText {
                id: pickerTitle
                objectName: "tweaksPickerTitle"
                x: pickerBack.visible ? pickerBack.width + 18 : 24
                y: 18
                width: parent.width - x - 24
                text: root.pickerControl ? root.pickerControl.title : ""
                font.pixelSize: ConstantModel.FONT_SIZE_42
                textBold: true
                color: HomeThemeHelper.normalTextColor
                elide: Text.ElideRight
            }

            QHMI_ToggleButton {
                id: pickerBack
                objectName: "tweaksPickerBack"
                x: 12
                y: 6
                width: 150
                height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
                visible: root.pickerLevel === "zone"
                label: root.tr("Back")
                labelSize: ConstantModel.FONT_SIZE_33
                labelColor: HomeThemeHelper.normalTextColor
                onBtnRelease: root.pickerBack()
            }

            Flickable {
                id: pickerList
                objectName: "tweaksPickerList"
                x: 12
                y: 90
                width: parent.width - 24
                height: parent.height - 90 - 90
                clip: true
                contentWidth: width
                contentHeight: pickerColumn.height
                boundsBehavior: Flickable.StopAtBounds
                flickableDirection: Flickable.VerticalFlick
                // Delegates lay out after openPicker()'s callLater, so retry
                // the selected-zone scroll once the content height is known.
                onContentHeightChanged: {
                    if (root.pickerControl !== null)
                        pickerScrollTimer.restart()
                }

                Column {
                    id: pickerColumn
                    width: pickerList.width

                    Repeater {
                        model: root.pickerOptions
                        delegate: Item {
                            width: pickerColumn.width
                            height: 78

                            QHMI_ToggleButton {
                                objectName: "tweaksPickerOption-"
                                            + root.pickerOptionId(modelData)
                                anchors.fill: parent
                                label: ""
                                labelSize: ConstantModel.FONT_SIZE_33
                                labelColor: HomeThemeHelper.normalTextColor
                                onBtnRelease: root.pickerSelect(modelData)
                            }

                            Q_ThemeImage {
                                anchors.left: parent.left
                                anchors.leftMargin: 21
                                anchors.verticalCenter: parent.verticalCenter
                                width: 40
                                height: 40
                                visible: root.pickerIsSelected(modelData)
                                themeSource: defineModel.co_btn_check_on_n
                            }

                            // First-party elided label: a long IANA name must
                            // not run under the check icon or the card edge.
                            QText {
                                objectName: "tweaksPickerOptionText-"
                                            + root.pickerOptionId(modelData)
                                x: 70
                                width: parent.width - 94
                                height: parent.height
                                text: root.pickerOptionLabel(modelData)
                                font.pixelSize: ConstantModel.FONT_SIZE_33
                                color: root.pickerIsSelected(modelData)
                                       ? HomeThemeHelper.pressTextColor
                                       : HomeThemeHelper.normalTextColor
                                elide: Text.ElideRight
                                horizontalAlignment: Text.AlignHCenter
                                verticalAlignment: Text.AlignVCenter
                            }
                        }
                    }
                }
            }

            QHMI_ToggleButton {
                objectName: "tweaksPickerCancel"
                x: 12
                y: parent.height - ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT - 12
                width: parent.width - 24
                height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
                label: root.tr("Cancel")
                labelSize: ConstantModel.FONT_SIZE_39
                labelColor: HomeThemeHelper.normalTextColor
                onBtnRelease: root.closePicker()
            }
        }
    }

    // ---- action confirmation (stock popup anatomy) --------------------------
    Item {
        id: confirmLayer
        objectName: "tweaksConfirm"
        anchors.fill: parent
        z: 70
        visible: root.confirmControl !== null

        Rectangle {
            anchors.fill: parent
            color: ConstantModel.GENERAL_COLOR_BLACK
            opacity: ConstantModel.GENERAL_OPACITY_PERCENT_70
        }

        MouseArea {
            objectName: "tweaksConfirmDismiss"
            anchors.fill: parent
            onClicked: root.closeConfirm()
        }

        Item {
            id: confirmCard
            objectName: "tweaksConfirmCard"
            anchors.centerIn: parent
            width: Math.min(972, root.width - 96)
            // Stock one-line minimum, seven body lines maximum, and never
            // taller than the 630 band the adapter gives this page.
            height: Math.min(root.height - 40,
                             Math.max(297, confirmBody.y
                                      + Math.min(confirmBody.implicitHeight,
                                                 root.confirmBodyLines
                                                 * ConstantModel.APP_HOME_POPUP_TEXT_LINE_SPACING)
                                      + 96))

            QVerticalButton {
                anchors.fill: parent
                topImages: [defineModel.co_bg_popup_mid_t]
                middleImages: [defineModel.co_bg_popup_mid_m]
                botImages: [defineModel.co_bg_popup_mid_b]
            }

            MouseArea {
                objectName: "tweaksConfirmCardDismiss"
                anchors.fill: parent
            }

            QText {
                id: confirmWarning
                objectName: "tweaksConfirmWarning"
                x: 24
                y: 20
                width: parent.width - 48
                height: visible ? 33 : 0
                visible: root.confirmControl !== null && root.confirmControl.danger === true
                text: root.tr("Warning")
                font.pixelSize: ConstantModel.FONT_SIZE_33
                textBold: true
                color: ConstantModel.NMODE_COLOR_SPORT
                horizontalAlignment: Text.AlignHCenter
            }

            QText {
                id: confirmBody
                objectName: "tweaksConfirmBody"
                x: 42
                y: confirmWarning.visible ? 60 : 30
                width: parent.width - 84
                height: Math.min(implicitHeight, parent.height - y
                                 - ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT - 18)
                text: root.confirmControl ? root.confirmControl.confirm : ""
                font.pixelSize: ConstantModel.FONT_SIZE_39
                color: HomeThemeHelper.normalTextColor
                wrapMode: Text.WordWrap
                maximumLineCount: root.confirmBodyLines
                elide: Text.ElideRight
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                lineHeightMode: Text.FixedHeight
                lineHeight: ConstantModel.APP_HOME_POPUP_TEXT_LINE_SPACING
            }

            QHMI_ToggleButton {
                objectName: "tweaksConfirmOk"
                x: 12
                y: parent.height - ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT - 12
                width: (parent.width - 36) / 2
                height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
                label: root.tr("OK")
                labelSize: ConstantModel.FONT_SIZE_39
                labelColor: HomeThemeHelper.normalTextColor
                onBtnRelease: root.acceptConfirm()
            }

            QHMI_ToggleButton {
                objectName: "tweaksConfirmCancel"
                x: parent.width - width - 12
                y: parent.height - ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT - 12
                width: (parent.width - 36) / 2
                height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
                label: root.tr("Cancel")
                labelSize: ConstantModel.FONT_SIZE_39
                labelColor: HomeThemeHelper.normalTextColor
                onBtnRelease: root.closeConfirm()
            }
        }
    }
}
