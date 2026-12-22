// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Platform-owned adapter page host.
// The host owns the full-screen contract: y=90/h=630, width from the home
// surface, foreground visibility, focus, the input shield, the driving policy
// and every close hook. A package page is passive content loaded from the
// registry entry's page_qml; it cannot keep itself visible after foreground
// loss and cannot reopen after a late load that completed after close().
import QtQuick 2.0

Item {
    id: root

    property var homeModel: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
    property var entry: null
    property var pendingEntry: null
    property bool requested: false
    property bool pendingOpen: false
    property bool activationPending: false
    property bool generationVerified: false
    property string loadError: ""
    property bool loadFailed: false
    // Live binding to the OEM foreground state, never a one-time snapshot.
    property bool atOtherApp: homeModel
                              ? (homeModel.isAtOtherApp ? true : false)
                              : false
    // The host owns the loaded-page identity. docs/25 pages do not have to
    // expose the adapter-private entry/pageHost, so a reopen is decided from
    // this URL + entry pair, never from page-private properties.
    property var loadedEntry: null
    property string loadedPageUrl: ""
    property var pageItem: loader.item
    property bool pageShown: loader.visible
    property int openTransitions: 0
    property int closeTransitions: 0

    // The OEM driving signal is AppHomeModel.drivingRestriction. A page whose
    // manifest allows driving needs an explicit owner acknowledgement before
    // it opens while moving; every other page stays closed.
    property bool drivingRestricted: homeModel
                                     && homeModel.drivingRestriction === true
    property bool allowDriving: false
    property bool drivingWarning: false
    property string drivingWarningMode: "blocked"
    property bool drivingAcknowledged: false

    // OEM-derived width: the declaring home file supplies the panel width
    // (isWideScr ? DEVICE_WIDTH : SCREEN_WIDTH); the host owns the viewport.
    width: parent ? parent.width : 0
    y: 90
    height: 630
    z: 2100
    clip: true
    visible: (requested || drivingWarning || loadFailed) && !atOtherApp
    focus: visible

    signal opened(var openedEntry)
    signal closed()

    function sameEntry(a, b) {
        return a !== null && a !== undefined && b !== null && b !== undefined &&
               a.id === b.id &&
               a.tile_id === b.tile_id &&
               a.qml_generation === b.qml_generation &&
               a.page_qml === b.page_qml
    }

    function isSameEntry(candidate) {
        return sameEntry(root.entry, candidate)
    }

    // The docs/25 page contract does not require qmlGeneration. A page that
    // declares it is checked strictly; a minimal page is pinned by the
    // registry's generation-keyed URL (#scourge-gen=N) instead.
    function pageGenerationMatches(item, candidate) {
        if (!item || !candidate || !(candidate.qml_generation > 0))
            return false
        var actual = item.qmlGeneration
        if (actual === undefined || actual === null)
            return true
        return typeof actual === "number" && actual === candidate.qml_generation
    }

    // True only while the loader holds this exact entry/page. The page's own
    // drivingPolicy is never read from a stale or different item.
    function pageLoadedFor(candidate) {
        return !!candidate && loader.item !== null &&
               root.loadedPageUrl === candidate.pageUrl &&
               sameEntry(root.loadedEntry, candidate)
    }

    function pageDrivingPolicy(candidate) {
        if (!pageLoadedFor(candidate))
            return ""
        var item = loader.item
        return (typeof item.drivingPolicy === "string") ? item.drivingPolicy : ""
    }

    // The owner-approved driving policy in one place. A manifest block always
    // wins; an allowed page can open only when its loaded page declares
    // drivingPolicy "allow" or this moving session was acknowledged for a
    // confirm page. Missing or unknown policy means confirm.
    function drivingAllows(candidate) {
        if (!root.drivingRestricted)
            return true
        if (!candidate || candidate.allow_driving !== true)
            return false
        if (pageDrivingPolicy(candidate) === "allow")
            return true
        return root.drivingAcknowledged
    }

    function entryLabel(entry) {
        if (entry && typeof entry.title === "string" && entry.title.length > 0)
            return entry.title
        if (entry && typeof entry.id === "string" && entry.id.length > 0)
            return entry.id
        return "This app"
    }

    // Cancel a pending open and show the warning open() would have shown. The
    // loader may still cache the item; reveal stays gated by drivingAllows().
    function holdPendingForDriving() {
        var held = root.entry
        root.pendingOpen = false
        root.pendingEntry = held
        root.allowDriving = !!held && held.allow_driving === true
        root.drivingWarningMode = root.allowDriving ? "confirm" : "blocked"
        root.drivingWarning = true
        root.requested = false
    }

    function bindPage(item) {
        if (!item)
            return
        if (item.entry !== undefined)
            item.entry = root.entry
        if (item.pageHost !== undefined)
            item.pageHost = root
    }

    // docs/25 lifecycle hooks. They are idempotent; the host calls them only
    // on a verified open and on a close of a page it actually opened.
    function pageLifecycleOpen() {
        var item = loader.item
        if (!item)
            return
        if (typeof item.open === "function")
            item.open()
        else if (item.requested !== undefined)
            item.requested = true
    }

    function pageLifecycleClose() {
        var item = loader.item
        if (!item)
            return
        if (typeof item.close === "function")
            item.close()
        else if (item.requested !== undefined)
            item.requested = false
    }

    // Ends the visible session without counting it as a close transition.
    function suspendPage() {
        if (!root.requested)
            return
        root.requested = false
        pageLifecycleClose()
    }

    function open(openedEntry) {
        if (!openedEntry || !openedEntry.pageUrl)
            return
        if (typeof openedEntry.qml_generation !== "number" ||
                openedEntry.qml_generation < 1) {
            root.suspendPage()
            root.entry = openedEntry
            root.allowDriving = openedEntry.allow_driving === true
            root.pendingOpen = false
            root.activationPending = true
            root.loadFailed = true
            root.loadError = "page QML generation is not published"
            return
        }
        if (!isSameEntry(openedEntry))
            root.drivingAcknowledged = false
        root.loadFailed = false
        // A manifest block is absolute and decided before the loader runs.
        // An allowed entry proceeds to load even before acknowledgement so
        // onLoaded() can read the page's drivingPolicy; confirm pages are
        // held there, allow pages reveal with no dialog.
        if (root.drivingRestricted && openedEntry.allow_driving !== true) {
            root.suspendPage()
            root.entry = openedEntry
            root.pendingEntry = openedEntry
            root.allowDriving = false
            root.drivingWarningMode = "blocked"
            root.drivingWarning = true
            root.pendingOpen = false
            return
        }
        proceedOpen(openedEntry)
    }

    function proceedOpen(openedEntry) {
        if (!openedEntry || !openedEntry.pageUrl)
            return
        // Idempotent: a repeated open for the already-requested page is a no-op.
        if (root.requested && isSameEntry(openedEntry))
            return
        if (root.pendingOpen && isSameEntry(openedEntry))
            return
        root.drivingWarning = false
        root.pendingEntry = null
        root.loadFailed = false
        var item = loader.item
        var loaded = item && root.loadedPageUrl === openedEntry.pageUrl &&
                     sameEntry(root.loadedEntry, openedEntry)
        if (loaded) {
            root.entry = openedEntry
            root.allowDriving = openedEntry.allow_driving === true
            if (!pageGenerationMatches(item, openedEntry)) {
                // A loaded but unverified item must not be presented as active.
                root.suspendPage()
                root.generationVerified = false
                root.activationPending = true
                root.loadFailed = true
                root.loadError = "page QML generation does not match the manifest"
                return
            }
            // An already-loaded page can carry a different policy than the
            // parked session that loaded it. Re-check before reveal.
            if (root.drivingRestricted && !root.drivingAllows(openedEntry)) {
                root.holdPendingForDriving()
                return
            }
            bindPage(item)
            root.generationVerified = true
            root.activationPending = false
            root.loadError = ""
            root.requested = true
            pageLifecycleOpen()
            root.openTransitions++
            root.opened(openedEntry)
            return
        }
        // A different URL or generation (or no page at all) reloads. Close the
        // visible page first; it must not stay open behind the loader.
        root.suspendPage()
        root.entry = openedEntry
        root.allowDriving = openedEntry.allow_driving === true
        root.activationPending = false
        root.loadError = ""
        root.pendingOpen = true
        root.generationVerified = false
        root.loadedEntry = null
        root.loadedPageUrl = ""
        if (String(loader.source) === openedEntry.pageUrl) {
            // A failed load left the same URL; force a fresh read.
            loader.source = ""
        }
        loader.source = openedEntry.pageUrl
    }

    function confirmDriving() {
        if (!root.drivingWarning || root.drivingWarningMode !== "confirm")
            return
        var next = root.pendingEntry
        root.drivingWarning = false
        root.pendingEntry = null
        root.drivingAcknowledged = true
        if (next)
            proceedOpen(next)
    }

    function dismissDrivingWarning() {
        root.drivingWarning = false
        root.pendingEntry = null
        root.loadFailed = false
        root.requested = false
    }

    function close() {
        var wasOpen = root.requested || root.pendingOpen || root.drivingWarning
                      || root.loadFailed
        var wasRequested = root.requested
        root.requested = false
        root.pendingOpen = false
        root.drivingWarning = false
        root.pendingEntry = null
        root.loadFailed = false
        // Only a page that was actually visible gets its close() hook.
        if (wasRequested)
            pageLifecycleClose()
        if (!wasOpen)
            return
        root.closeTransitions++
        root.closed()
    }

    onAtOtherAppChanged: if (atOtherApp) close()
    onDrivingRestrictedChanged: {
        if (!drivingRestricted) {
            // A new moving session needs a fresh owner acknowledgement.
            drivingWarning = false
            drivingAcknowledged = false
            return
        }
        if (requested) {
            var current = entry
            var mayStay = current && pageLoadedFor(current)
                          && current.allow_driving === true
                          && (pageDrivingPolicy(current) === "allow"
                              || drivingAcknowledged)
            if (!mayStay) {
                close()
                if (current) {
                    entry = current
                    pendingEntry = current
                    allowDriving = current.allow_driving === true
                    drivingWarningMode = allowDriving ? "confirm" : "blocked"
                    drivingWarning = true
                }
                return
            }
        }
        // A pending allowed load whose page has not arrived yet is decided by
        // onLoaded(): the policy is not readable until then, so do not hold it
        // early. A manifest block still holds immediately.
        if (pendingOpen && entry) {
            if (!pageLoadedFor(entry)) {
                if (entry.allow_driving !== true)
                    holdPendingForDriving()
                return
            }
            if (!drivingAllows(entry))
                holdPendingForDriving()
        }
    }

    // Home/Star is a session-bus event, not a QML signal: AppHomeModel does
    // not expose it and the host owns no daemon poll. A page that watches its
    // own daemon reports it through the optional closeRequested signal.
    Connections {
        target: root.homeModel
        ignoreUnknownSignals: true
        onButtonBackClicked: root.close()
        onIsAtOtherAppChanged: if (root.homeModel.isAtOtherApp) root.close()
        onSysPopupShowingChanged: if (root.homeModel.sysPopupShowing) root.close()
        onCurrentScreenChanged: root.close()
        onCurrentHomeAdvancedPageIdxChanged: root.close()
        onRequestHomeByPPChanged: if (root.homeModel.requestHomeByPP) root.close()
    }

    Rectangle {
        anchors.fill: parent
        color: "#0e151a"
        z: 0
    }

    // Platform-owned input shield. Package content sits above it; empty areas
    // are consumed here instead of reaching the home grid underneath.
    MouseArea {
        objectName: "adapterInputShield"
        anchors.fill: parent
        z: 1
        preventStealing: true
        acceptedButtons: Qt.AllButtons
        onPressed: mouse.accepted = true
        onReleased: mouse.accepted = true
        onClicked: mouse.accepted = true
        onWheel: wheel.accepted = true
    }

    // A page may dismiss itself through its own Close/Home action (for
    // example Networking/Battery set requested = false) instead of the
    // optional closeRequested signal. Close the host as well so its input
    // shield/background cannot outlive the page. Host-driven close() clears
    // root.requested before pageLifecycleClose(), so this is idempotent.
    Connections {
        target: loader.item
        ignoreUnknownSignals: true
        onRequestedChanged: {
            if (root.requested && loader.item && loader.item.requested === false)
                root.close()
        }
    }

    Loader {
        id: loader
        anchors.fill: parent
        z: 2
        asynchronous: true
        // Never expose a previously loaded page while a new one is pending, a
        // generation check failed, or the driving warning is up.
        visible: root.requested
        source: ""

        onLoaded: {
            if (!item) {
                if (root.pendingOpen) {
                    root.pendingOpen = false
                    root.activationPending = true
                    root.loadFailed = true
                    root.loadError = "page component is empty"
                }
                return
            }
            // Ignore a load that completed after the host moved to another URL.
            if (!root.entry || root.entry.pageUrl !== String(loader.source))
                return
            root.loadedEntry = root.entry
            root.loadedPageUrl = root.entry.pageUrl
            bindPage(item)
            if (item.closeRequested !== undefined &&
                    typeof item.closeRequested.connect === "function")
                item.closeRequested.connect(root.close)

            root.generationVerified = pageGenerationMatches(item, root.entry)
            if (!root.generationVerified) {
                root.activationPending = true
                root.loadError = "page QML generation "
                    + (typeof item.qmlGeneration === "number"
                       ? item.qmlGeneration : "missing")
                    + " != manifest generation " + root.entry.qml_generation
                root.requested = false
                if (root.pendingOpen) {
                    root.pendingOpen = false
                    root.loadFailed = true
                }
                return
            }
            root.activationPending = false
            // Defensive: the driving policy is authoritative at reveal time.
            // If the restriction arrived after the decision that started this
            // load, hold the page instead of opening it; the in-flight load
            // must never reopen on a stale parked decision.
            if (root.pendingOpen && !root.drivingAllows(root.entry)) {
                root.holdPendingForDriving()
                return
            }
            // Never honor a late load after close(): pendingOpen is cleared by
            // close(), so this branch cannot resurrect the page. The page is
            // revealed only after its generation handshake passed.
            if (root.pendingOpen) {
                root.pendingOpen = false
                root.requested = true
                pageLifecycleOpen()
                root.openTransitions++
                root.opened(root.entry)
            }
        }

        onStatusChanged: {
            if (status === Loader.Error) {
                root.loadedEntry = null
                root.loadedPageUrl = ""
                root.generationVerified = false
                root.activationPending = true
                root.loadError = "page QML failed to load"
                if (root.pendingOpen) {
                    root.pendingOpen = false
                    root.loadFailed = true
                }
                root.requested = false
            }
        }
    }

    Rectangle {
        objectName: "adapterWarningDim"
        anchors.fill: parent
        color: "#000000"
        opacity: 0.55
        visible: root.drivingWarning || root.loadFailed
        z: 3
    }

    Rectangle {
        objectName: "adapterDrivingWarning"
        visible: root.drivingWarning
        anchors.centerIn: parent
        width: Math.min(860, Math.max(0, parent.width - 96))
        height: 320
        radius: 10
        color: "#152027"
        border.color: root.drivingWarningMode === "confirm" ? "#7fd7ea" : "#c65a5a"
        border.width: 2
        z: 4

        MouseArea {
            anchors.fill: parent
            onClicked: mouse.accepted = true
        }

        Text {
            id: drivingTitle
            x: 32
            y: 28
            width: parent.width - 64
            text: root.drivingWarningMode === "confirm"
                  ? "Use while driving?"
                  : "Not available while driving"
            color: "#f2f5f8"
            font.pixelSize: 42
            font.bold: true
            elide: Text.ElideRight
        }

        Text {
            objectName: "adapterDrivingBody"
            x: 32
            y: 92
            width: parent.width - 64
            text: root.drivingWarningMode === "confirm"
                  ? "\"" + root.entryLabel(root.pendingEntry)
                    + "\" is owner-approved for use while the vehicle is moving. "
                    + "Only the owner should confirm this; do not operate it as a "
                    + "driver distraction."
                  : "\"" + root.entryLabel(root.pendingEntry)
                    + "\" is not available while the vehicle is moving. Park the "
                    + "vehicle and try again."
            color: "#c7d5e3"
            font.pixelSize: 27
            wrapMode: Text.WordWrap
        }

        Rectangle {
            objectName: "adapterDrivingCancel"
            x: 32
            y: parent.height - 76
            width: 160
            height: 52
            radius: 8
            color: cancelArea.pressed ? "#2b3947" : "#1d2731"

            Text {
                anchors.centerIn: parent
                text: root.drivingWarningMode === "confirm" ? "Cancel" : "Close"
                color: "#e6edf5"
                font.pixelSize: 26
            }

            MouseArea {
                id: cancelArea
                anchors.fill: parent
                onClicked: root.dismissDrivingWarning()
            }
        }

        Rectangle {
            objectName: "adapterDrivingContinue"
            visible: root.drivingWarningMode === "confirm"
            x: 208
            y: parent.height - 76
            width: 190
            height: 52
            radius: 8
            color: continueArea.pressed ? "#243642" : "#12303a"
            border.color: "#7fd7ea"
            border.width: 2

            Text {
                anchors.centerIn: parent
                text: "Continue"
                color: "#7fd7ea"
                font.pixelSize: 26
                font.bold: true
            }

            MouseArea {
                id: continueArea
                anchors.fill: parent
                onClicked: root.confirmDriving()
            }
        }
    }

    Rectangle {
        objectName: "adapterLoadError"
        visible: root.loadFailed && !root.drivingWarning
        anchors.centerIn: parent
        width: Math.min(860, Math.max(0, parent.width - 96))
        height: 240
        radius: 10
        color: "#152027"
        border.color: "#8a5a2a"
        border.width: 2
        z: 4

        MouseArea {
            anchors.fill: parent
            onClicked: mouse.accepted = true
        }

        Text {
            x: 32
            y: 28
            width: parent.width - 64
            text: "Activation pending"
            color: "#ffe9c7"
            font.pixelSize: 40
            font.bold: true
        }

        Text {
            x: 32
            y: 88
            width: parent.width - 64
            text: root.loadError.length > 0 ? root.loadError
                                            : "The page QML did not verify."
            color: "#c7d5e3"
            font.pixelSize: 26
            wrapMode: Text.WordWrap
        }

        Rectangle {
            objectName: "adapterLoadErrorClose"
            x: 32
            y: parent.height - 72
            width: 140
            height: 48
            radius: 8
            color: errorClose.pressed ? "#2b3947" : "#1d2731"

            Text {
                anchors.centerIn: parent
                text: "Close"
                color: "#e6edf5"
                font.pixelSize: 24
            }

            MouseArea {
                id: errorClose
                anchors.fill: parent
                onClicked: root.close()
            }
        }
    }
}
