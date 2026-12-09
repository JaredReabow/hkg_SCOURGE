// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE: platform-owned page host.
// The host owns the full-screen contract: the y=90/h=630 viewport, width from
// the home surface, requested/atOtherApp visibility, focus, the input shield,
// and every close hook. A package page is passive content loaded from the
// manifest's page_qml; it cannot keep itself visible after foreground loss and
// cannot reopen a page whose load completes after close().
// Driving here is a spike stand-in only: `drivingRestricted` is a local flag
// with no warning UI, no owner acknowledgement and no AppHomeModel binding.
// The production host (packages/scourge-ui/.../AdapterPageHost.qml) owns the
// blocked/confirm policy and re-checks it at reveal time; do not copy this
// spike's driving behavior into a manifest path.
import QtQuick 2.0

Item {
    id: root

    property var homeModel: null
    property var entry: null
    property bool requested: false
    property bool pendingOpen: false
    property bool activationPending: false
    property bool generationVerified: false
    property string loadedPageUrl: ""
    property string loadError: ""
    property bool atOtherApp: homeModel ? !!homeModel.isAtOtherApp : false
    property var pageItem: loader.item
    property int homeSeq: 0
    property int starSeq: 0
    property int openTransitions: 0
    property int closeTransitions: 0
    property bool drivingRestricted: false
    // Tweaks and Reboot are explicitly usable while the vehicle is moving.
    property bool allowDriving: false

    // OEM-derived width: the declaring home file supplies the panel width
    // (isWideScr ? DEVICE_WIDTH : SCREEN_WIDTH); the host owns the viewport.
    width: parent ? parent.width : 0
    y: 90
    height: 630
    z: 2000
    clip: true
    visible: requested && !atOtherApp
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
        // Idempotent: a repeated open for the already-requested page is a no-op.
        if (root.requested && isSameEntry(openedEntry))
            return
        if (root.pendingOpen && isSameEntry(openedEntry))
            return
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
                if (loader.item.entry !== undefined)
                    loader.item.entry = openedEntry
                if (loader.item.pageHost !== undefined)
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
        root.loadError = "page QML generation does not match the manifest"
    }

    function close() {
        if (!root.requested && !root.pendingOpen)
            return
        root.requested = false
        root.pendingOpen = false
        root.closeTransitions++
        root.closed()
    }

    onAtOtherAppChanged: if (atOtherApp) close()
    onHomeSeqChanged: if (homeSeq > 0) close()
    onStarSeqChanged: if (starSeq > 0) close()
    onDrivingRestrictedChanged: if (drivingRestricted && !allowDriving) close()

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
        source: ""

        onLoaded: {
            if (!item)
                return
            // docs/25 pages need not declare the adapter-private properties.
            if (item.entry !== undefined)
                item.entry = root.entry
            if (item.pageHost !== undefined)
                item.pageHost = root
            if (item.closeRequested !== undefined &&
                    typeof item.closeRequested.connect === "function")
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
                root.pendingOpen = false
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
                root.requested = false
                root.pendingOpen = false
            }
        }
    }
}
