// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import ".."
import "../common"
import "../scourge-adapter"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

// Alpha alternate Home UI: two app-grid pages managed by the platform, no
// widget page. Launched from the AltUI tile on the stock home.
Item {
    id: root
    signal closeRequested()
    signal packageRequested(var entry)
    signal scourgeRequested()

    property bool adapterHostEnabled: false
    property var scourgeSlot: null
    property var hiddenOemIds: []
    property var managedTiles: []
    property int cellWidth: 306
    property int cellHeight: 249
    property int columns: AppHomeModel.isWideScr ? 6 : 4

    // Steering-wheel Home/Star is a session-bus event; existing car daemons
    // (battery 8088, tweaks 8091) expose its counter as home_seq.
    property string homeSeqUrl: "http://127.0.0.1:8088/status"
    property string homeSeqAltUrl: "http://127.0.0.1:8091/status"
    property int homeSeqPrimary: -1
    property bool homeSeqPrimarySeeded: false
    property int homeSeqAlt: -1
    property bool homeSeqAltSeeded: false

    function handleHomeSeq(seq, isAlt) {
        if (!isAlt) {
            if (!homeSeqPrimarySeeded) {
                homeSeqPrimary = seq
                homeSeqPrimarySeeded = true
                return
            }
            if (seq !== homeSeqPrimary) {
                homeSeqPrimary = seq
                console.log("ALTUI_KEY homeSeq " + seq)
                root.closeRequested()
            }
        } else {
            if (!homeSeqAltSeeded) {
                homeSeqAlt = seq
                homeSeqAltSeeded = true
                return
            }
            if (seq !== homeSeqAlt) {
                homeSeqAlt = seq
                console.log("ALTUI_KEY homeSeq-alt " + seq)
                root.closeRequested()
            }
        }
    }
    function pollHomeSeqSource(url, isAlt) {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            if (xhr.status !== 200)
                return
            try {
                var v = JSON.parse(xhr.responseText)
                if (typeof v.home_seq === "number")
                    root.handleHomeSeq(v.home_seq, isAlt)
            } catch (e) {}
        }
        xhr.open("GET", url)
        xhr.send()
    }
    function pollHomeSeq() {
        root.pollHomeSeqSource(root.homeSeqUrl, false)
        root.pollHomeSeqSource(root.homeSeqAltUrl, true)
    }
    Timer {
        id: homeSeqTimer
        interval: 600
        repeat: true
        running: root.visible
        onTriggered: root.pollHomeSeq()
    }

    AdapterRegistry {
        id: altRegistry
        source: root.adapterHostEnabled ? "file:///rw_data/scourge/ui/registry.json" : ""
        qmlRoot: "file:///app/share/AppHomeScreen/qml_eco3.0/"
        polling: root.visible && root.adapterHostEnabled
        pollInterval: 1000
    }
    AdapterLayout {
        id: altLayout
        source: root.adapterHostEnabled ? "file:///rw_data/scourge/ui/layout.json" : ""
        polling: root.visible && root.adapterHostEnabled
        pollInterval: 1000
    }

    QListViewHomePage {
        id: altHome
        anchors.fill: parent
        orientation: ListView.Horizontal
        model: 2
        snapMode: ListView.SnapOneItem
        highlightRangeMode: ListView.StrictlyEnforceRange
        preferredHighlightBegin: 0
        preferredHighlightEnd: 0
        boundsBehavior: Flickable.StopAtBounds
        flickDeceleration: 35000
        displayMarginBeginning: width * 2
        clip: false
        spacing: 0
        interactive: true
        pressDelay: 100
        delegate: Item {
            width: altHome.width
            height: altHome.height
            property int gridX: (width - root.columns * root.cellWidth) / 2
            property int gridY: ConstantModel.MENU_BAR_Y / 2

            AltUIGrid {
                x: gridX
                y: gridY
                width: root.columns * root.cellWidth
                height: 2 * root.cellHeight
                cellWidth: root.cellWidth
                cellHeight: root.cellHeight
                pageIndex: index
                pageModel: index === 0 ? AllMenuPage1Display
                         : index === 1 ? AllMenuPage2Display : undefined
                hiddenOemIds: root.hiddenOemIds
                managedTiles: root.managedTiles
            }
            Loader {
                id: scourgeLoader
                active: root.adapterHostEnabled && root.scourgeSlot !== null
                        && root.scourgeSlot !== undefined && root.scourgeSlot.page === index
                x: gridX + (root.scourgeSlot !== null && root.scourgeSlot !== undefined
                            ? (root.scourgeSlot.index % root.columns) * root.cellWidth : 0)
                y: gridY + (root.scourgeSlot !== null && root.scourgeSlot !== undefined
                            ? Math.floor(root.scourgeSlot.index / root.columns) * root.cellHeight : 0)
                width: root.cellWidth
                height: root.cellHeight
                z: 6
                sourceComponent: scourgeTileComponent
            }
            AdapterLane {
                id: altAdapterLane
                visible: root.adapterHostEnabled
                x: 0
                y: 0
                width: parent.width
                height: parent.height
                pageNumber: index + 1
                columns: root.columns
                cellWidth: root.cellWidth
                cellHeight: root.cellHeight
                bandHeight: root.height
                originX: gridX
                originY: gridY
                registry: altRegistry
                layout: altLayout
                z: 7
                onTileActivated: root.packageRequested(entry)
            }
            AltUIHomeTile {
                visible: index === 1
                x: gridX + (root.columns - 1) * root.cellWidth
                y: gridY + root.cellHeight
                width: root.cellWidth
                height: root.cellHeight
                z: 10
                onClicked: {
                    console.log("ALTUI_RETURN_HOME_TILE")
                    root.closeRequested()
                }
            }
        }
        Component {
            id: scourgeTileComponent
            ScourgeTile {
                width: root.cellWidth
                height: root.cellHeight
                onClicked: root.scourgeRequested()
            }
        }
        onCurrentIndexChanged: {
            if (root.visible)
                reqShowIndicator()
        }
        onMovementStarted: reqShowIndicator()
        onMovementEnded: startHideIndicator()
    }

    Row {
        id: indicatorGroup
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        width: 3 * 39 + 2 * 9
        height: 26
        spacing: 9
        visible: true
        opacity: 1
        Repeater {
            model: 3
            Q_ThemeImage {
                themeSource: (index === (altHome.currentIndex + 1)
                              ? defineModel.home_ic_indicator_w_s
                              : defineModel.home_ic_indicator_w_n)
            }
        }
    }
    Timer {
        id: timerHideIndicator
        interval: 5000
        running: false
        onTriggered: indicatorGroup.visible = false
    }
    NumberAnimation {
        id: animationHideIndicator
        target: indicatorGroup
        property: "opacity"
        from: 1
        to: 0
        duration: 5000
        running: false
    }
    function startHideIndicator() {
        if (animationHideIndicator.running)
            animationHideIndicator.restart()
        else
            animationHideIndicator.start()
    }
    function reqShowIndicator() {
        if (animationHideIndicator.running)
            animationHideIndicator.stop()
        indicatorGroup.opacity = 1
        indicatorGroup.visible = true
        startHideIndicator()
    }
    onVisibleChanged: {
        if (visible) {
            altHome.currentIndex = 0
            indicatorGroup.visible = true
            indicatorGroup.opacity = 1
            homeSeqPrimary = -1
            homeSeqPrimarySeeded = false
            homeSeqAlt = -1
            homeSeqAltSeeded = false
            reqShowIndicator()
            timerHideIndicator.restart()
            pollHomeSeq()
        } else {
            animationHideIndicator.stop()
            timerHideIndicator.stop()
            indicatorGroup.visible = false
        }
    }

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonSKHomeClicked: {
            console.log("ALTUI_KEY skHome")
            root.closeRequested()
        }
        onButtonBackClicked: {
            console.log("ALTUI_KEY back")
            root.closeRequested()
        }
        onIsAtOtherAppChanged: {
            if (AppHomeModel.isAtOtherApp) {
                console.log("ALTUI_KEY otherApp")
                root.closeRequested()
            }
        }
        onCurrentScreenChanged: {
            if (root.visible) {
                console.log("ALTUI_KEY screen " + AppHomeModel.currentScreen)
                root.closeRequested()
            }
        }
        onRequestHomeByPPChanged: {
            if (AppHomeModel.requestHomeByPP) {
                console.log("ALTUI_KEY requestHomeByPP")
                root.closeRequested()
            }
        }
        onCurrentHomeAdvancedPageIdxChanged: {
            if (root.visible) {
                console.log("ALTUI_KEY pageIdx " + AppHomeModel.currentHomeAdvancedPageIdx)
                root.closeRequested()
            }
        }
        onSysPopupShowingChanged: {
            if (AppHomeModel.sysPopupShowing && root.visible) {
                console.log("ALTUI_KEY sysPopup")
                root.closeRequested()
            }
        }
    }
}
