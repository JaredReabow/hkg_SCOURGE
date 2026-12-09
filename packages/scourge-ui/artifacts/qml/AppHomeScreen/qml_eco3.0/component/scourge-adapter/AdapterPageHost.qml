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
    property string loadedPageUrl: ""
    property string loadError: ""
    property bool loadFailed: false
    property bool atOtherApp: homeModel ? !!homeModel.isAtOtherApp : false
    property var pageItem: loader.item
    property bool pageShown: loader.visible
    property int homeSeq: 0
    property int starSeq: 0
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

    function isSameEntry(candidate) {
        return root.entry && candidate &&
               root.entry.id === candidate.id &&
               root.entry.tile_id === candidate.tile_id &&
               root.entry.qml_generation === candidate.qml_generation &&
               root.entry.page_qml === candidate.page_qml
    }

    function open(openedEntry) {
        if (!openedEntry || !openedEntry.pageUrl)
            return
        if (typeof openedEntry.qml_generation !== "number" ||
                openedEntry.qml_generation < 1) {
            root.entry = openedEntry
            root.allowDriving = openedEntry.allow_driving === true
            root.requested = false
            root.pendingOpen = false
            root.activationPending = true
            root.loadFailed = true
            root.loadError = "page QML generation is not published"
            return
        }
        if (!isSameEntry(openedEntry))
            root.drivingAcknowledged = false
        root.loadFailed = false
        if (root.drivingRestricted) {
            if (openedEntry.allow_driving === true) {
                if (!root.drivingAcknowledged) {
                    root.entry = openedEntry
                    root.pendingEntry = openedEntry
                    root.allowDriving = true
                    root.drivingWarningMode = "confirm"
                    root.drivingWarning = true
                    root.requested = false
                    root.pendingOpen = false
                    return
                }
            } else {
                root.entry = openedEntry
                root.pendingEntry = openedEntry
                root.allowDriving = false
                root.drivingWarningMode = "blocked"
                root.drivingWarning = true
                root.requested = false
                root.pendingOpen = false
                return
            }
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
        var itemMatches = loader.item && loader.item.entry &&
                          loader.item.entry.id === openedEntry.id &&
                          loader.item.entry.tile_id === openedEntry.tile_id &&
                          loader.item.entry.page_qml === openedEntry.page_qml &&
                          openedEntry.qml_generation > 0 &&
                          loader.item.qmlGeneration === openedEntry.qml_generation
        root.entry = openedEntry
        root.allowDriving = openedEntry.allow_driving === true
        root.activationPending = false
        root.loadError = ""
        if (itemMatches) {
            root.generationVerified = true
            if (loader.item) {
                loader.item.entry = openedEntry
                loader.item.pageHost = root
            }
            root.requested = true
            root.openTransitions++
            root.opened(openedEntry)
            return
        }
        var needsReload = root.loadedPageUrl !== openedEntry.pageUrl || !loader.item
        if (needsReload) {
            // Do not expose the old page while a new generation is loading.
            root.requested = false
            root.pendingOpen = true
            root.generationVerified = false
            root.loadedPageUrl = openedEntry.pageUrl
            loader.source = openedEntry.pageUrl
            return
        }
        // A loaded but unverified item must not be presented as active.
        root.requested = false
        root.activationPending = true
        root.loadFailed = true
        root.loadError = "page QML generation does not match the manifest"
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
        root.requested = false
        root.pendingOpen = false
        root.drivingWarning = false
        root.pendingEntry = null
        root.loadFailed = false
        if (!wasOpen)
            return
        root.closeTransitions++
        root.closed()
    }

    onAtOtherAppChanged: if (atOtherApp) close()
    onHomeSeqChanged: if (homeSeq > 0) close()
    onStarSeqChanged: if (starSeq > 0) close()
    onDrivingRestrictedChanged: {
        if (!drivingRestricted) {
            // A new moving session needs a fresh owner acknowledgement.
            drivingWarning = false
            drivingAcknowledged = false
            return
        }
        if (requested && !allowDriving) {
            var current = entry
            close()
            if (current) {
                entry = current
                pendingEntry = current
                drivingWarningMode = "blocked"
                drivingWarning = true
            }
        }
    }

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
            item.entry = root.entry
            item.pageHost = root
            if (item.closeRequested !== undefined)
                item.closeRequested.connect(root.close)

            var actual = item.qmlGeneration
            root.generationVerified = (typeof actual === "number" &&
                                       root.entry &&
                                       root.entry.qml_generation > 0 &&
                                       actual === root.entry.qml_generation)
            if (!root.generationVerified) {
                root.activationPending = true
                root.loadError = "page QML generation "
                    + (typeof actual === "number" ? actual : "missing")
                    + " != manifest generation "
                    + (root.entry ? root.entry.qml_generation : -1)
                root.requested = false
                if (root.pendingOpen) {
                    root.pendingOpen = false
                    root.loadFailed = true
                }
                return
            }
            root.activationPending = false
            // Never honor a late load after close(): pendingOpen is cleared by
            // close(), so this branch cannot resurrect the page. The page is
            // revealed only after its generation handshake passed.
            if (root.pendingOpen) {
                root.pendingOpen = false
                root.requested = true
                root.openTransitions++
                root.opened(root.entry)
            }
        }

        onStatusChanged: {
            if (status === Loader.Error) {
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
            x: 32
            y: 92
            width: parent.width - 64
            text: root.drivingWarningMode === "confirm"
                  ? "\"" + (root.pendingEntry ? root.pendingEntry.title : "This app")
                    + "\" is owner-approved for use while the vehicle is moving. "
                    + "Only the owner should confirm this; do not operate it as a "
                    + "driver distraction."
                  : "\"" + (root.pendingEntry ? root.pendingEntry.title : "This app")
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
