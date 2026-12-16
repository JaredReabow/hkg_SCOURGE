// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import ".."
import "../common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

// Alpha platform-managed Home grid page.
// Reads the live C++ OEM page model, filters hidden OEM itemIDs, merges managed
// tiles at configured positions, and renders OEM tiles with the stock delegate.
Item {
    id: root
    property var pageModel
    property int pageIndex: 0
    property int cellWidth: 306
    property int cellHeight: 249
    property int nbrItemsPerPage: AppHomeModel.isWideScr ? 12 : 8
    property var hiddenOemIds: []
    property var managedTiles: []
    property string imgPath: defineModel.prefixImg99
    property string imageP: defineModel.home_bg_icon_p
    property string imageEditBG: isWideScreen ? defineModel.home_bg_icon_edit_p : defineModel.home_bg_icon_edit_s_p
    property bool isWideScreen: AppHomeModel.isWideScr

    property var oemCollected: []
    property int oemCaptured: 0
    property bool built: false
    property bool ready: false
    property string lastManaged: ""
    property bool managedOpen: false

    function recordOem(idx, id, label, n, p, f, d, tone, dummy, vis, visEdit) {
        if (oemCollected[idx] === undefined)
            oemCaptured += 1
        oemCollected[idx] = {
            itemID: id, label: label,
            iconN: n, iconP: p, iconF: f, iconD: d,
            tonedown: tone, isdummy: dummy,
            visible: vis, visibleForEdit: visEdit
        }
        maybeBuild()
    }

    function maybeBuild() {
        var total = oemRepeater.count
        if (total <= 0)
            return
        if (oemCaptured < total)
            return
        buildGrid()
    }

    function isHidden(id) {
        for (var i = 0; i < hiddenOemIds.length; i++)
            if (hiddenOemIds[i] === id)
                return true
        return false
    }

    function managedForPage() {
        var out = []
        for (var i = 0; i < managedTiles.length; i++)
            if (managedTiles[i].page === root.pageIndex)
                out.push(managedTiles[i])
        return out
    }

    function appendEntry(kind, tileId, id, label, n, p, f, d, tone, dummy, visEdit) {
        gridModel.append({
            kind: kind, tileId: tileId, itemID: id, label: label,
            iconN: n, iconP: p, iconF: f, iconD: d,
            tonedown: tone, isdummy: dummy,
            visible: true, visibleForEdit: visEdit
        })
    }

    function buildGrid() {
        built = false
        gridModel.clear()
        var rows = []
        var oemVisible = 0
        for (var i = 0; i < oemCollected.length; i++) {
            var e = oemCollected[i]
            var usable = e && e.visible === true && !e.isdummy && e.itemID >= 0
                         && !isHidden(e.itemID)
            if (usable)
                oemVisible += 1
            // Keep one grid entry per OEM model row so invisible/dummy rows
            // preserve the stock cell geometry (blank cell, no compaction).
            rows.push(usable ? e : null)
        }
        var managed = managedForPage()
        var nextManaged = 0
        for (var pos = 0; pos <= rows.length; pos++) {
            while (nextManaged < managed.length && managed[nextManaged].pos === pos) {
                var m = managed[nextManaged]
                appendEntry("package", m.tileId, -1, m.label, "", "", "", "", false, false, false)
                nextManaged += 1
            }
            if (pos < rows.length) {
                var o = rows[pos]
                if (o) {
                    appendEntry("oem", "", o.itemID, o.label, o.iconN, o.iconP, o.iconF, o.iconD,
                                o.tonedown, o.isdummy, o.visibleForEdit)
                } else {
                    appendEntry("empty", "", -1, "", "", "", "", "", false, false, false)
                }
            }
        }
        while (nextManaged < managed.length) {
            var mm = managed[nextManaged]
            appendEntry("package", mm.tileId, -1, mm.label, "", "", "", "", false, false, false)
            nextManaged += 1
        }
        built = true
        console.log("ALTUI_GRID page=" + root.pageIndex + " oemVisible=" + oemVisible
                    + " rows=" + rows.length + " cells=" + gridModel.count
                    + " managed=" + managed.length)
    }

    function reload() {
        if (!ready)
            return
        built = false
        oemCollected = []
        oemCaptured = 0
        gridModel.clear()
        oemRepeater.model = null
        oemRepeater.model = root.pageModel
        buildTimer.restart()
    }

    function activate(itemKind, tileId, id, tonedown) {
        if (itemKind === "empty")
            return
        if (itemKind === "package") {
            lastManaged = tileId
            managedOpen = true
            managedTimer.restart()
            console.log("ALTUI_MANAGED_ACTIVATE " + tileId)
            return
        }
        if (!tonedown) {
            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_MAIN_LIST_ITEMCLICKED, id)
        }
    }

    Component.onCompleted: {
        ready = true
        reload()
    }
    onPageModelChanged: reload()
    onHiddenOemIdsChanged: if (built) buildGrid()
    onManagedTilesChanged: if (built) buildGrid()

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onRequestUpdateAllMenu: root.reload()
        onAllMenuEnableUpdated: root.reload()
        onMenuListUpdated: root.reload()
    }

    Repeater {
        id: oemRepeater
        model: null
        delegate: Item {
            visible: false
            Component.onCompleted: {
                root.recordOem(index, itemID, label, iconN, iconP, iconF, iconD,
                               tonedown, isdummy, model.visible === true, model.visibleForEdit === true)
            }
        }
    }
    Timer {
        id: buildTimer
        interval: 150
        repeat: false
        running: false
        onTriggered: if (!root.built) root.buildGrid()
    }

    ListModel { id: gridModel }

    GridView {
        id: grid
        anchors.fill: parent
        model: gridModel
        cellWidth: root.cellWidth
        cellHeight: root.cellHeight
        interactive: false
        delegate: Item {
            id: itemContent
            property bool atPressState: true
            width: grid.cellWidth
            height: grid.cellHeight

            Component {
                id: idItemAllmenus
                QMenuItemNoDrag {
                    id: idCusMenuItem
                    firstPress: itemContent.atPressState
                    isEmptyItem: false
                }
            }
            Component {
                id: idManagedTile
                Item {
                    anchors.fill: parent
                    Rectangle {
                        anchors.horizontalCenter: parent.horizontalCenter
                        y: 51; width: 99; height: 99; radius: 22
                        color: AppHomeModel.dayLightSuffix === "#GUI_DAY" ? "#d8edf7" : "#173247"
                        border.width: 2; border.color: "#07a8df"
                        QText {
                            anchors.centerIn: parent
                            width: parent.width - 12
                            horizontalAlignment: Text.AlignHCenter
                            text: String(model.label).charAt(0)
                            font.pixelSize: 48
                            font.bold: true
                            color: HomeThemeHelper.normalTextColor
                        }
                    }
                    QText {
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.verticalCenter: parent.bottom
                        anchors.verticalCenterOffset: -78
                        width: parent.width - 10
                        horizontalAlignment: Text.AlignHCenter
                        text: model.label
                        font.pixelSize: 39
                    }
                }
            }

            Timer { id: delayPressTimer; interval: 100 }

            Loader {
                id: menuItem
                sourceComponent: model.kind === "oem" ? idItemAllmenus
                               : model.kind === "package" ? idManagedTile : null
                anchors.fill: parent
                property int pageIndex: root.pageIndex
                property int itemIndex: index
                property int itemId: model.kind === "oem" ? model.itemID : -1
                property int fontSize: 39
                QEnlargedMouseArea {
                    id: mouseArea
                    enabled: model.kind !== "empty"
                    widthLeftMultiple: (menuItem.itemIndex % (root.nbrItemsPerPage / 2) == 0) ? 1.25 : 1.0
                    widthRightMultiple: ((menuItem.itemIndex + 1) % (root.nbrItemsPerPage / 2) == 0) ? 1.25 : 1.0
                    heightTopMultiple: menuItem.itemIndex < root.nbrItemsPerPage / 2 ? 1.5 : 1.0
                    heightBottomMultiple: menuItem.itemIndex >= root.nbrItemsPerPage / 2 ? 1.5 : 1.0
                    onReleased: {
                        timerLongPress.stop()
                        if (itemContent.atPressState && !model.tonedown) {
                            root.activate(model.kind, model.tileId, model.itemID, model.tonedown)
                        }
                        itemContent.atPressState = false
                    }
                    onPressed: {
                        delayPressTimer.start()
                        timerLongPress.start()
                        itemContent.atPressState = true
                    }
                    function onLongPress() {
                        if (itemContent.atPressState) {
                            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                            if (model.kind === "package")
                                console.log("ALTUI_MANAGED_LONGPRESS " + model.tileId)
                            else {
                                AppHomeModel.fromPage0 = false
                                AppHomeModel.editHomeWidgetPos = 0
                                QML_Handler.qmlChangeTopMsg(HMIEVENTS.EVT_GOTO_SCREEN_ALL_MENUS_REARRANGE_ADVANCED)
                            }
                        }
                        timerLongPress.stop()
                    }
                    onPositionChanged: {
                        if (!containsMouse && itemContent.atPressState)
                            itemContent.atPressState = false
                    }
                    Timer {
                        id: timerLongPress
                        interval: 650
                        running: false
                        repeat: false
                        onTriggered: mouseArea.onLongPress()
                    }
                    onCanceled: {
                        timerLongPress.stop()
                        itemContent.atPressState = false
                    }
                }
            }
        }
    }

    Rectangle {
        visible: root.managedOpen
        z: 100
        anchors.centerIn: parent
        width: 420; height: 140; radius: 16
        color: "#173247"; border.width: 2; border.color: "#07a8df"
        QText {
            anchors.centerIn: parent
            text: "Managed tile: " + root.lastManaged
            font.pixelSize: 33
            color: "#ffffff"
        }
    }
    Timer {
        id: managedTimer
        interval: 1500
        repeat: false
        onTriggered: root.managedOpen = false
    }
}
