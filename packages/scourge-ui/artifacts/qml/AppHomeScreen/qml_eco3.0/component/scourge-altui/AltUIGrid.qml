// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import ".."
import "../common"
import "AltUILayout.js" as AltUILayout
import HMIEVENTS 1.0
import AppHome_Enum 1.0

// Experimental AltUI platform-managed Home grid page (WIP).
// Enumerates the live C++ OEM page model and renders it with the stock
// delegate. With no host order it preserves stock cells, including blanks for
// invisible/dummy/hidden rows. A host order compacts visible OEM rows into
// non-reserved cells; package/Home cells are reserved and never overlapped.
// Edit mode previews a draft order and supports tap-select, tap-destination.
Item {
    id: root
    property var pageModel
    property int pageIndex: 0
    property int cellWidth: 306
    property int cellHeight: 249
    property int nbrItemsPerPage: AppHomeModel.isWideScr ? 12 : 8
    property var hiddenOemIds: []
    property var orderIds: [[], []]
    property bool orderPresent: false
    property bool editMode: false
    property var editIds: []
    property int selectedId: -1
    property var reservedCells: []
    property string imgPath: defineModel.prefixImg99
    property string imageP: defineModel.home_bg_icon_p
    property string imageEditBG: isWideScreen ? defineModel.home_bg_icon_edit_p : defineModel.home_bg_icon_edit_s_p
    property var oemCatalog: ({})
    property int oemCatalogRevision: 0
    property bool isWideScreen: AppHomeModel.isWideScr
    property bool overflowed: false

    property var oemCollected: []
    property int oemCaptured: 0
    property bool built: false
    property bool ready: false

    signal tileTapped(int itemID, string label)
    signal emptyTapped(int slotIndex)
    signal editRequested()
    signal overflowDetected()
    signal oemEntryCaptured(int rowIndex, var entry)
    signal oemReset()

    function recordOem(idx, id, label, n, p, f, d, tone, dummy, vis, visEdit) {
        if (oemCollected[idx] === undefined)
            oemCaptured += 1
        oemCollected[idx] = {
            itemID: id, label: label,
            iconN: n, iconP: p, iconF: f, iconD: d,
            tonedown: tone, isdummy: dummy,
            visible: vis, visibleForEdit: visEdit
        }
        root.oemEntryCaptured(idx, oemCollected[idx])
        maybeBuild()
    }

    function combinedCatalog() {
        var out = {}
        var i
        if (root.oemCatalog)
            out = AltUILayout.filterCatalog(root.oemCatalog)
        for (i = 0; i < oemCollected.length; i++) {
            var e = oemCollected[i]
            if (isUsable(e))
                out[e.itemID] = e
        }
        return out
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
        for (var i = 0; i < hiddenOemIds.length; i++) {
            if (hiddenOemIds[i] === id)
                return true
        }
        return false
    }

    function isUsable(entry) {
        return !!entry && entry.visible === true && !entry.isdummy
                && entry.itemID >= 0
    }

    function isReserved(cell) {
        for (var i = 0; i < reservedCells.length; i++) {
            if (reservedCells[i] === cell)
                return true
        }
        return false
    }

    function defaultUsableEntries() {
        var out = []
        for (var i = 0; i < oemCollected.length; i++) {
            var entry = oemCollected[i]
            if (isUsable(entry))
                out.push(entry)
        }
        return out
    }

    function defaultAllIds() {
        var entries = defaultUsableEntries()
        var out = []
        for (var i = 0; i < entries.length; i++)
            out.push(entries[i].itemID)
        return out
    }

    function visibleDefaultIds() {
        var entries = defaultUsableEntries()
        var out = []
        for (var i = 0; i < entries.length; i++) {
            if (!isHidden(entries[i].itemID))
                out.push(entries[i].itemID)
        }
        return out
    }

    function displayedVisibleIds() {
        if (editMode) {
            var draft = []
            for (var d = 0; d < editIds.length; d++) {
                if (draft.indexOf(editIds[d]) < 0)
                    draft.push(editIds[d])
            }
            return draft
        }
        if (orderPresent) {
            return AltUILayout.mergeCatalogOrder(orderIds, hiddenOemIds,
                                                 pageIndex, defaultAllIds(),
                                                 combinedCatalog())
        }
        return visibleDefaultIds()
    }

    function appendEntry(kind, id, label, entry, slotIndex, cellIndex) {
        gridModel.append({
            kind: kind,
            itemID: id,
            label: label,
            iconN: entry ? entry.iconN : "",
            iconP: entry ? entry.iconP : "",
            iconF: entry ? entry.iconF : "",
            iconD: entry ? entry.iconD : "",
            tonedown: entry ? entry.tonedown : false,
            isdummy: entry ? entry.isdummy : false,
            visibleForEdit: entry ? entry.visibleForEdit : false,
            slotIndex: slotIndex,
            cellIndex: cellIndex
        })
    }

    function buildBaseRows(byId) {
        var seen = 0
        for (var cell = 0; cell < nbrItemsPerPage; cell++) {
            if (isReserved(cell)) {
                appendEntry("reserved", -1, "", null, -1, cell)
                continue
            }
            var e = oemCollected[cell]
            if (isUsable(e) && !isHidden(e.itemID)) {
                appendEntry("oem", e.itemID, e.label, e, seen, cell)
                seen += 1
            } else {
                appendEntry("empty", -1, "", null, seen, cell)
            }
        }
    }

    function buildOrderedRows(ids, byId) {
        var placed = AltUILayout.placeInCells(ids, reservedCells, nbrItemsPerPage)
        root.overflowed = placed.overflow
        var slot = 0
        for (var cell = 0; cell < nbrItemsPerPage; cell++) {
            if (isReserved(cell)) {
                appendEntry("reserved", -1, "", null, -1, cell)
                continue
            }
            var id = placed.cells[cell]
            if (id >= 0 && byId[id] !== undefined) {
                var e = byId[id]
                appendEntry("oem", id, e.label, e, slot, cell)
            } else {
                appendEntry("empty", -1, "", null, slot, cell)
            }
            // Every non-reserved cell owns the next slot index, so trailing
            // blank cells get distinct indices and an empty-cell tap maps to
            // a unique insertion position.
            slot += 1
        }
        return placed.overflow
    }

    function buildGrid() {
        if (!ready)
            return
        built = false
        gridModel.clear()
        root.overflowed = false

        var byId = combinedCatalog()

        var overflow = false
        if (editMode) {
            var draft = []
            for (var d = 0; d < editIds.length; d++) {
                var id = editIds[d]
                if (byId[id] !== undefined && draft.indexOf(id) < 0)
                    draft.push(id)
            }
            overflow = buildOrderedRows(draft, byId)
        } else if (orderPresent) {
            var merged = AltUILayout.mergeCatalogOrder(orderIds, hiddenOemIds,
                                                       pageIndex, defaultAllIds(),
                                                       byId)
            overflow = buildOrderedRows(merged, byId)
            if (overflow) {
                // Never silently drop live icons: fail this page open to the
                // base layout and surface the condition to the page.
                console.log("ALTUI_GRID_OVERFLOW page=" + pageIndex
                            + " wants=" + merged.length
                            + " capacity=" + nbrItemsPerPage)
                gridModel.clear()
                root.overflowed = true
                buildBaseRows(byId)
                root.overflowDetected()
            }
        } else {
            buildBaseRows(byId)
            var slotsAvailable = Math.max(0, nbrItemsPerPage - reservedCells.length)
            if (visibleDefaultIds().length > slotsAvailable) {
                root.overflowed = true
                console.log("ALTUI_GRID_OVERFLOW page=" + pageIndex
                            + " base wants=" + visibleDefaultIds().length
                            + " capacity=" + nbrItemsPerPage)
                root.overflowDetected()
            }
        }
        built = true
        root.overflowed = root.overflowed || overflow
        console.log("ALTUI_GRID page=" + root.pageIndex
                    + " cells=" + gridModel.count
                    + " orderOn=" + (root.orderPresent ? "1" : "0")
                    + " edit=" + (root.editMode ? "1" : "0"))
    }

    function reload() {
        if (!ready)
            return
        built = false
        root.overflowed = false
        root.oemReset()
        oemCollected = []
        oemCaptured = 0
        gridModel.clear()
        oemRepeater.model = null
        oemRepeater.model = root.pageModel
        buildTimer.restart()
    }

    function entries() {
        var out = []
        for (var i = 0; i < gridModel.count; i++) {
            var e = gridModel.get(i)
            out.push({
                kind: e.kind,
                itemID: e.itemID,
                cellIndex: e.cellIndex,
                slotIndex: e.slotIndex
            })
        }
        return out
    }

    function scheduleRebuild() {
        if (built)
            buildGrid()
    }

    function activate(kind, id, tonedown) {
        if (kind !== "oem")
            return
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
    onHiddenOemIdsChanged: scheduleRebuild()
    onOrderIdsChanged: scheduleRebuild()
    onOrderPresentChanged: scheduleRebuild()
    onReservedCellsChanged: scheduleRebuild()
    onEditModeChanged: scheduleRebuild()
    onEditIdsChanged: scheduleRebuild()
    onOemCatalogRevisionChanged: {
        if (root.built && (root.orderPresent || root.editMode))
            catalogRebuildTimer.restart()
    }

    Timer {
        id: catalogRebuildTimer
        interval: 80
        repeat: false
        running: false
        onTriggered: if (root.built) root.buildGrid()
    }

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
                               tonedown, isdummy, model.visible === true,
                               model.visibleForEdit === true)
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
            property bool atPressState: false
            property bool longPressFired: false
            property bool isOem: model.kind === "oem"
            property bool isSelected: root.editMode && itemContent.isOem
                                        && root.selectedId === model.itemID
            property bool showDropHint: root.editMode && model.kind === "empty"
                                         && root.selectedId >= 0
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

            Loader {
                id: menuItem
                sourceComponent: itemContent.isOem ? idItemAllmenus : null
                anchors.fill: parent
                property int pageIndex: root.pageIndex
                property int itemIndex: index
                property int itemId: itemContent.isOem ? model.itemID : -1
                property int fontSize: 39

                QEnlargedMouseArea {
                    id: mouseArea
                    enabled: root.editMode ? model.kind !== "reserved"
                                           : itemContent.isOem
                    widthLeftMultiple: (menuItem.itemIndex % (root.nbrItemsPerPage / 2) === 0) ? 1.25 : 1.0
                    widthRightMultiple: ((menuItem.itemIndex + 1) % (root.nbrItemsPerPage / 2) === 0) ? 1.25 : 1.0
                    heightTopMultiple: menuItem.itemIndex < root.nbrItemsPerPage / 2 ? 1.5 : 1.0
                    heightBottomMultiple: menuItem.itemIndex >= root.nbrItemsPerPage / 2 ? 1.5 : 1.0

                    onPressed: {
                        itemContent.atPressState = true
                        itemContent.longPressFired = false
                        if (!root.editMode && itemContent.isOem)
                            timerLongPress.restart()
                    }
                    onReleased: {
                        timerLongPress.stop()
                        var pressed = itemContent.atPressState
                        var held = itemContent.longPressFired
                        itemContent.atPressState = false
                        itemContent.longPressFired = false
                        if (held || !pressed)
                            return
                        if (root.editMode) {
                            if (itemContent.isOem) {
                                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                                root.tileTapped(model.itemID, model.label)
                            } else if (model.kind === "empty"
                                       && root.selectedId >= 0
                                       && model.slotIndex >= 0) {
                                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                                root.emptyTapped(model.slotIndex)
                            }
                        } else if (itemContent.isOem) {
                            root.activate(model.kind, model.itemID, model.tonedown)
                        }
                    }
                    onPositionChanged: {
                        if (!containsMouse && itemContent.atPressState) {
                            itemContent.atPressState = false
                            itemContent.longPressFired = false
                            timerLongPress.stop()
                        }
                    }
                    onCanceled: {
                        timerLongPress.stop()
                        itemContent.atPressState = false
                        itemContent.longPressFired = false
                    }
                    Timer {
                        id: timerLongPress
                        interval: 650
                        running: false
                        repeat: false
                        onTriggered: {
                            if (root.editMode || !itemContent.atPressState)
                                return
                            itemContent.longPressFired = true
                            itemContent.atPressState = false
                            root.editRequested()
                        }
                    }
                }
            }

            // Selected target: accent ring plus a drawn check badge (shape cue,
            // not colour alone) and the page hint names the selected icon.
            Rectangle {
                visible: itemContent.isSelected
                anchors.fill: parent
                anchors.margins: 6
                radius: 22
                color: "transparent"
                border.width: 4
                border.color: HomeThemeHelper.pressTextColor
                z: 5
            }
            Canvas {
                id: selectedBadge
                visible: itemContent.isSelected
                width: 46
                height: 46
                anchors.right: parent.right
                anchors.rightMargin: 18
                anchors.top: parent.top
                anchors.topMargin: 56
                z: 6
                onVisibleChanged: if (visible) requestPaint()
                onPaint: {
                    var ctx = getContext("2d")
                    ctx.clearRect(0, 0, width, height)
                    ctx.strokeStyle = String(HomeThemeHelper.pressTextColor)
                    ctx.lineWidth = 4
                    ctx.lineCap = "round"
                    ctx.lineJoin = "round"
                    ctx.beginPath()
                    ctx.arc(23, 23, 18, 0, Math.PI * 2)
                    ctx.stroke()
                    ctx.beginPath()
                    ctx.moveTo(14, 23)
                    ctx.lineTo(21, 30)
                    ctx.lineTo(33, 16)
                    ctx.stroke()
                }
            }

            Rectangle {
                visible: itemContent.showDropHint
                anchors.fill: parent
                anchors.margins: 12
                radius: 18
                color: "transparent"
                border.width: 2
                border.color: HomeThemeHelper.normalTextColor
                opacity: 0.35
                z: 4
                QText {
                    anchors.centerIn: parent
                    text: "+"
                    font.pixelSize: 39
                    color: HomeThemeHelper.normalTextColor
                }
            }
        }
    }
}
