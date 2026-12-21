// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import ".."
import "../common"
import "../scourge-adapter"
import "AltUILayout.js" as AltUILayout
import "AltUITranslations.js" as AltUITranslations
import HMIEVENTS 1.0
import AppHome_Enum 1.0

// Experimental alternate Home UI (WIP): two app-grid pages managed by the
// platform, no widget page. Launched from the AltUI tile on the stock home.
// Host JSON (`/rw_data/scourge/ui/altui.json`) can hide/unhide OEM apps and
// supply a per-page icon order. "Reorder Icons" opens an AltUI-local edit
// mode (tap source, tap destination; page dots switch pages) and saves the
// resulting order through the loopback host writer.
Item {
    id: root
    signal closeRequested()
    signal packageRequested(var entry)
    signal scourgeRequested()

    property bool adapterHostEnabled: false
    property var scourgeSlot: null
    property int cellWidth: 306
    property int cellHeight: 249
    property int columns: AppHomeModel.isWideScr ? 6 : 4
    property int gridX: (root.width - root.columns * root.cellWidth) / 2
    property int gridY: ConstantModel.MENU_BAR_Y / 2
    property int homeCellIndex: 2 * root.columns - 1

    property bool editMode: false
    property var editPages: [[], []]
    property int selectedId: -1
    property int selectedPage: -1
    property string selectedLabelKey: ""
    property bool savingLayout: false
    property string statusKey: ""
    property string statusArg: ""
    property bool statusIsError: false
    property bool parkingPopupOpen: false
    property int languageId: (typeof AppHomeModel !== "undefined") ? AppHomeModel.language : 3
    property var grids: [null, null]
    property var pageOverflow: [false, false]
    property bool overflowActive: root.pageOverflow[0] === true
                                  || root.pageOverflow[1] === true
    property var oemCatalog: ({})
    property int oemCatalogRevision: 0
    property var adapterTiles: (root.adapterHostEnabled && altLayout.ready)
                               ? altLayout.tiles : []
    property var reservedCells: {
        var rev = altLayout.revision
        var tiles = root.adapterTiles
        var slot = root.scourgeSlot
        var cols = root.columns
        var host = root.adapterHostEnabled
        return [root.computeReservedCells(0, tiles, slot, cols, host),
                root.computeReservedCells(1, tiles, slot, cols, host)]
    }
    property bool homeCellCollision: {
        var rev = altLayout.revision
        var tiles = root.adapterTiles
        var cols = root.columns
        var host = root.adapterHostEnabled
        if (!host || !altLayout.ready)
            return false
        for (var i = 0; i < tiles.length; i++) {
            if (tiles[i].page === 2 && tiles[i].cell === (2 * cols - 1))
                return true
        }
        return false
    }

    // Steering-wheel Home/Star is a session-bus event; existing car daemons
    // (battery 8088, tweaks 8091) expose its counter as home_seq.
    property string homeSeqUrl: "http://127.0.0.1:8088/status"
    property string homeSeqAltUrl: "http://127.0.0.1:8091/status"
    property int homeSeqPrimary: -1
    property bool homeSeqPrimarySeeded: false
    property int homeSeqAlt: -1
    property bool homeSeqAltSeeded: false

    function computeReservedCells(pageIndex, tiles, slot, cols, hostEnabled) {
        var out = []
        if (pageIndex === 1 && cols > 0)
            out.push(2 * cols - 1) // fixed AltUI Home tile cell
        if (slot && slot.page === pageIndex && out.indexOf(slot.index) < 0)
            out.push(slot.index)
        if (hostEnabled && tiles) {
            for (var i = 0; i < tiles.length; i++) {
                if (tiles[i].page === pageIndex + 1 && out.indexOf(tiles[i].cell) < 0)
                    out.push(tiles[i].cell)
            }
        }
        return out
    }

    function isDriving() {
        return (typeof AppHomeModel !== "undefined")
                && AppHomeModel.drivingRestriction === true
    }

    function setStatus(key, arg, durationMs, isError) {
        root.statusKey = key
        root.statusArg = arg ? String(arg) : ""
        root.statusIsError = isError === true
        statusTimer.interval = durationMs > 0 ? durationMs : 4000
        statusTimer.restart()
    }

    function registerGrid(index, grid) {
        if (index < 0 || index > 1)
            return
        var next = [root.grids[0], root.grids[1]]
        next[index] = grid
        root.grids = next
        root.setPageOverflow(index, !!grid && grid.overflowed === true)
    }

    function setPageOverflow(index, active) {
        if (index < 0 || index > 1)
            return
        var next = [root.pageOverflow[0] === true, root.pageOverflow[1] === true]
        next[index] = active === true
        if (next[0] === root.pageOverflow[0] && next[1] === root.pageOverflow[1])
            return
        root.pageOverflow = next
    }

    function clearOemPage(pageIndex) {
        if (!root.oemCatalog)
            return
        var next = AltUILayout.pruneCatalogPage(root.oemCatalog, pageIndex)
        var oldCount = 0
        for (var oldKey in root.oemCatalog) {
            if (root.oemCatalog.hasOwnProperty(oldKey))
                oldCount += 1
        }
        var newCount = 0
        for (var newKey in next) {
            if (next.hasOwnProperty(newKey))
                newCount += 1
        }
        if (oldCount !== newCount) {
            root.oemCatalog = next
            root.oemCatalogRevision += 1
        }
    }

    function recordOemEntry(pageIndex, rowIndex, entry) {
        if (!entry || entry.itemID < 0)
            return
        var copy = {
            itemID: entry.itemID,
            label: entry.label,
            iconN: entry.iconN,
            iconP: entry.iconP,
            iconF: entry.iconF,
            iconD: entry.iconD,
            tonedown: entry.tonedown,
            isdummy: entry.isdummy,
            visible: entry.visible,
            visibleForEdit: entry.visibleForEdit,
            defaultPage: pageIndex,
            rowIndex: rowIndex
        }
        var prev = root.oemCatalog[entry.itemID]
        if (prev && prev.defaultPage === copy.defaultPage
                && prev.rowIndex === copy.rowIndex
                && prev.label === copy.label
                && prev.iconN === copy.iconN && prev.iconP === copy.iconP
                && prev.iconF === copy.iconF && prev.iconD === copy.iconD
                && prev.tonedown === copy.tonedown
                && prev.isdummy === copy.isdummy
                && prev.visible === copy.visible)
            return
        var next = {}
        for (var key in root.oemCatalog) {
            if (root.oemCatalog.hasOwnProperty(key))
                next[key] = root.oemCatalog[key]
        }
        next[entry.itemID] = copy
        root.oemCatalog = next
        root.oemCatalogRevision += 1
    }

    function defaultVisiblePages() {
        var out = [[], []]
        for (var p = 0; p < 2; p++) {
            var g = root.grids[p]
            if (g && g.visibleDefaultIds)
                out[p] = g.visibleDefaultIds()
        }
        return out
    }

    function localizedLabel(key) {
        if (!key || key.length === 0)
            return ""
        return TranslationsModel.getDefineLocalize(key)
    }

    function beginEdit() {
        var pages = [[], []]
        for (var p = 0; p < 2; p++) {
            var g = root.grids[p]
            if (g && g.displayedVisibleIds)
                pages[p] = g.displayedVisibleIds()
        }
        root.editPages = pages
        root.selectedId = -1
        root.selectedPage = -1
        root.selectedLabelKey = ""
        root.savingLayout = false
        root.statusKey = ""
        root.statusArg = ""
        root.statusIsError = false
        root.parkingPopupOpen = false
        root.editMode = true
        reqShowIndicator()
    }

    function requestEdit(fromLongPress) {
        if (root.editMode || root.savingLayout)
            return
        if (root.isDriving()) {
            root.parkingPopupOpen = true
            return
        }
        QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
        root.beginEdit()
    }

    function cancelEdit(withBeep) {
        if (!root.editMode || root.savingLayout)
            return
        if (withBeep === true)
            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
        root.editMode = false
        root.editPages = [[], []]
        root.selectedId = -1
        root.selectedPage = -1
        root.selectedLabelKey = ""
    }

    function findIdPage(id) {
        for (var p = 0; p < 2; p++) {
            if (root.editPages[p].indexOf(id) >= 0)
                return p
        }
        return -1
    }

    function handleTileTap(pageIndex, itemID, labelKey) {
        if (!root.editMode || root.savingLayout)
            return
        if (root.selectedId < 0) {
            root.selectedId = itemID
            root.selectedPage = root.findIdPage(itemID)
            root.selectedLabelKey = labelKey || ""
            return
        }
        if (root.selectedId === itemID) {
            root.selectedId = -1
            root.selectedPage = -1
            root.selectedLabelKey = ""
            return
        }
        var destIndex = root.editPages[pageIndex].indexOf(itemID)
        if (destIndex < 0)
            return
        root.moveSelected(pageIndex, destIndex)
    }

    function handleEmptyTap(pageIndex, slotIndex) {
        if (!root.editMode || root.savingLayout || root.selectedId < 0)
            return
        root.moveSelected(pageIndex, slotIndex)
    }

    function moveSelected(dstPage, rawInsertIndex) {
        var id = root.selectedId
        if (dstPage < 0 || dstPage > 1) {
            root.selectedId = -1
            root.selectedPage = -1
            root.selectedLabelKey = ""
            return
        }
        var dg = root.grids[dstPage]
        var slots = dg ? dg.nbrItemsPerPage - (dg.reservedCells ? dg.reservedCells.length : 0)
                       : 12
        var result = AltUILayout.moveSelected(root.editPages, id, dstPage,
                                             rawInsertIndex, slots)
        if (!result.ok) {
            if (result.reason === "no-slot")
                root.setStatus("noSlot", "", 3000, true)
            else {
                root.selectedId = -1
                root.selectedPage = -1
                root.selectedLabelKey = ""
            }
            return
        }
        root.editPages = result.pages
        root.selectedId = -1
        root.selectedPage = -1
        root.selectedLabelKey = ""
    }

    function applyEdit() {
        if (!root.editMode || root.savingLayout)
            return
        QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
        root.savingLayout = true
        var defaultPages = root.defaultVisiblePages()
        var includeOrder = !AltUILayout.sameOrderPages(root.editPages, defaultPages)
        if (!altConfig.saveLayout(altConfig.hiddenIds, root.editPages, includeOrder)) {
            root.savingLayout = false
            root.editMode = false
            root.setStatus("saveFailed", "not-sent", 6000, true)
            return
        }
    }

    function finishEditAfterSave(ok, code) {
        root.savingLayout = false
        root.editMode = false
        root.editPages = [[], []]
        root.selectedId = -1
        root.selectedPage = -1
        root.selectedLabelKey = ""
        if (ok) {
            root.setStatus("saved", "", 2500, false)
        } else {
            console.log("ALTUI_SAVE_FAIL " + code)
            root.setStatus("saveFailed", code, 6000, true)
        }
    }

    function editHintText() {
        if (root.savingLayout)
            return AltUITranslations.tr("saving", root.languageId)
        if (root.statusKey.length > 0) {
            if (root.statusKey === "saveFailed") {
                var detail = AltUITranslations.tr("saveFailed", root.languageId)
                if (root.statusArg.indexOf("http:") === 0)
                    detail += " (HTTP " + root.statusArg.substring(5) + ")"
                return AltUITranslations.tr("notSaved", root.languageId) + ": " + detail
            }
            return AltUITranslations.tr(root.statusKey, root.languageId)
        }
        if (root.editMode) {
            if (root.selectedId >= 0) {
                var label = root.localizedLabel(root.selectedLabelKey)
                if (label.length > 0) {
                    return AltUITranslations.tr("move", root.languageId, label)
                }
                return AltUITranslations.tr("pickDest", root.languageId)
            }
            return AltUITranslations.tr("tapIcon", root.languageId)
        }
        if (root.overflowActive)
            return AltUITranslations.tr("overflow", root.languageId)
        if (root.homeCellCollision)
            return AltUITranslations.tr("homeCollision", root.languageId)
        return ""
    }

    function switchPage(index) {
        if (!root.editMode || index < 0 || index > 1)
            return
        altHome.currentIndex = index
        altHome.positionViewAtIndex(index, ListView.Beginning)
        reqShowIndicator()
    }

    function prepareClose() {
        if (root.editMode && !root.savingLayout)
            root.cancelEdit(false)
        root.statusKey = ""
        root.statusArg = ""
        root.statusIsError = false
        root.parkingPopupOpen = false
    }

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
                root.prepareClose()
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
                root.prepareClose()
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

    AltUIConfig {
        id: altConfig
        polling: root.visible
        pollInterval: 1000
        onSaveFinished: root.finishEditAfterSave(ok, code)
    }
    Connections {
        target: altConfig
        onConfigChanged: {
            if (root.savingLayout)
                return
            if (root.editMode) {
                root.cancelEdit(false)
                root.setStatus("fileChanged", "", 4500, true)
            }
        }
        onErrorChanged: {
            if (root.visible && altConfig.error.length > 0) {
                console.log("ALTUI_CONFIG_UI_ERROR " + altConfig.error)
                root.setStatus("configError", "", 5000, true)
            }
        }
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
        interactive: !root.editMode
        pressDelay: 100
        delegate: Item {
            id: pageDelegate
            property int pageIdx: index
            width: altHome.width
            height: altHome.height
            property int delegateGridX: (width - root.columns * root.cellWidth) / 2
            property int delegateGridY: ConstantModel.MENU_BAR_Y / 2

            Component.onCompleted: root.registerGrid(pageIdx, altUiGrid)
            Component.onDestruction: {
                if (root.grids[pageIdx] === altUiGrid)
                    root.registerGrid(pageIdx, null)
            }

            AltUIGrid {
                id: altUiGrid
                x: delegateGridX
                y: delegateGridY
                width: root.columns * root.cellWidth
                height: 2 * root.cellHeight
                cellWidth: root.cellWidth
                cellHeight: root.cellHeight
                pageIndex: pageIdx
                pageModel: pageIdx === 0 ? AllMenuPage1Display
                         : pageIdx === 1 ? AllMenuPage2Display : undefined
                hiddenOemIds: altConfig.hiddenIds
                orderIds: altConfig.orderIds
                orderPresent: altConfig.orderPresent
                editMode: root.editMode
                editIds: root.editMode && root.editPages.length > pageIdx
                         ? root.editPages[pageIdx] : []
                selectedId: root.selectedId
                reservedCells: root.reservedCells[pageIdx]
                                ? root.reservedCells[pageIdx] : []
                oemCatalog: root.oemCatalog
                oemCatalogRevision: root.oemCatalogRevision
                onTileTapped: root.handleTileTap(pageIdx, itemID, label)
                onEmptyTapped: root.handleEmptyTap(pageIdx, slotIndex)
                onEditRequested: root.requestEdit(true)
                onOemEntryCaptured: root.recordOemEntry(pageIdx, rowIndex, entry)
                onOemReset: root.clearOemPage(pageIdx)
                onOverflowedChanged: root.setPageOverflow(pageIdx, overflowed)
                onOverflowDetected: if (root.visible)
                    root.setStatus("overflow", "", 4500, true)
            }
            Loader {
                id: scourgeLoader
                active: root.adapterHostEnabled && root.scourgeSlot !== null
                        && root.scourgeSlot !== undefined
                        && root.scourgeSlot.page === pageIdx
                enabled: !root.editMode
                opacity: root.editMode ? 0.4 : 1.0
                x: delegateGridX + (root.scourgeSlot !== null && root.scourgeSlot !== undefined
                            ? (root.scourgeSlot.index % root.columns) * root.cellWidth : 0)
                y: delegateGridY + (root.scourgeSlot !== null && root.scourgeSlot !== undefined
                            ? Math.floor(root.scourgeSlot.index / root.columns) * root.cellHeight : 0)
                width: root.cellWidth
                height: root.cellHeight
                z: 6
                sourceComponent: scourgeTileComponent
            }
            AdapterLane {
                id: altAdapterLane
                visible: root.adapterHostEnabled
                enabled: !root.editMode
                opacity: root.editMode ? 0.4 : 1.0
                x: 0
                y: 0
                width: parent.width
                height: parent.height
                pageNumber: pageIdx + 1
                columns: root.columns
                cellWidth: root.cellWidth
                cellHeight: root.cellHeight
                bandHeight: root.height
                originX: delegateGridX
                originY: delegateGridY
                registry: altRegistry
                layout: altLayout
                z: 7
                onTileActivated: root.packageRequested(entry)
            }
            AltUIHomeTile {
                visible: pageIdx === 1
                enabled: !root.editMode
                opacity: root.editMode ? 0.4 : 1.0
                x: delegateGridX + (root.columns - 1) * root.cellWidth
                y: delegateGridY + root.cellHeight
                width: root.cellWidth
                height: root.cellHeight
                z: 10
                onClicked: {
                    console.log("ALTUI_RETURN_HOME_TILE")
                    root.prepareClose()
                    root.closeRequested()
                }
            }
        }
        Component {
            id: scourgeTileComponent
            ScourgeTile {
                width: root.cellWidth
                height: root.cellHeight
                onClicked: {
                    root.prepareClose()
                    root.scourgeRequested()
                }
            }
        }
        onCurrentIndexChanged: {
            if (root.visible)
                reqShowIndicator()
        }
        onMovementStarted: reqShowIndicator()
        onMovementEnded: startHideIndicator()
    }

    // Bottom utility band (between the grid and the dots).
    Item {
        id: footerBand
        x: root.gridX
        y: indicatorGroup.y - height - 3
        width: root.columns * root.cellWidth
        height: 54
        z: 40

        AltUIButton {
            id: reorderButton
            visible: !root.editMode
            anchors.right: parent.right
            width: 390
            label: TranslationsModel.getDefineLocalize("STR_HOME_REARRANGE_ICONS")
                   + AppHomeModel.textUpdate
            onClicked: root.requestEdit(false)
        }
        AltUIButton {
            visible: root.editMode
            anchors.left: parent.left
            width: 220
            enabled: !root.savingLayout
            label: TranslationsModel.getDefineLocalize("STR_HOME_CANCEL")
                   + AppHomeModel.textUpdate
            onClicked: root.cancelEdit(true)
        }
        QText {
            visible: root.editMode
            anchors.centerIn: parent
            width: Math.min(620, parent.width - 470)
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            font.pixelSize: ConstantModel.FONT_SIZE_27
            color: HomeThemeHelper.normalTextColor
            opacity: 0.75
            wrapMode: Text.NoWrap
            elide: Text.ElideRight
            text: AltUITranslations.tr("fixedTile", root.languageId) + AppHomeModel.textUpdate
        }
        AltUIButton {
            visible: root.editMode
            anchors.right: parent.right
            width: 220
            emphasized: true
            enabled: !root.savingLayout
            label: TranslationsModel.getDefineLocalize("STR_HOME_OK")
                   + AppHomeModel.textUpdate
            onClicked: root.applyEdit()
        }
    }

    QText {
        id: hintText
        x: 40
        y: 2
        width: root.width - 80
        height: 41
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        font.pixelSize: ConstantModel.FONT_SIZE_27
        text: root.editHintText()
        textBold: root.statusIsError
                  || (!root.editMode
                      && (root.overflowActive || root.homeCellCollision)
                      && root.statusKey.length === 0)
        color: HomeThemeHelper.normalTextColor
        wrapMode: Text.NoWrap
        elide: Text.ElideRight
        visible: text.length > 0
        z: 41
    }
    Timer {
        id: statusTimer
        interval: 4000
        repeat: false
        running: false
        onTriggered: {
            root.statusKey = ""
            root.statusArg = ""
        }
    }

    Row {
        id: indicatorGroup
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        width: 2 * 39 + 9
        height: 26
        spacing: 9
        visible: true
        opacity: 1
        z: 45
        Repeater {
            model: 2
            Item {
                width: 39
                height: 26
                Q_ThemeImage {
                    anchors.fill: parent
                    themeSource: (index === altHome.currentIndex
                                  ? defineModel.home_ic_indicator_w_s
                                  : defineModel.home_ic_indicator_w_n)
                }
                MouseArea {
                    anchors.fill: parent
                    anchors.leftMargin: -7
                    anchors.rightMargin: -7
                    anchors.topMargin: -14
                    anchors.bottomMargin: -14
                    enabled: root.editMode
                    onClicked: root.switchPage(index)
                }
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
        if (root.editMode) {
            indicatorGroup.visible = true
            indicatorGroup.opacity = 1
            return
        }
        if (animationHideIndicator.running)
            animationHideIndicator.restart()
        else
            animationHideIndicator.start()
    }
    function reqShowIndicator() {
        if (root.editMode) {
            indicatorGroup.visible = true
            indicatorGroup.opacity = 1
            return
        }
        if (animationHideIndicator.running)
            animationHideIndicator.stop()
        indicatorGroup.opacity = 1
        indicatorGroup.visible = true
        startHideIndicator()
    }
    onEditModeChanged: {
        altHome.interactive = !root.editMode
        if (root.editMode) {
            indicatorGroup.visible = true
            indicatorGroup.opacity = 1
            animationHideIndicator.stop()
            timerHideIndicator.stop()
        } else if (root.visible) {
            reqShowIndicator()
        }
    }
    onVisibleChanged: {
        if (visible) {
            altHome.currentIndex = 0
            root.editMode = false
            root.editPages = [[], []]
            root.selectedId = -1
            root.selectedPage = -1
            root.selectedLabelKey = ""
            root.savingLayout = false
            root.statusKey = ""
            root.statusArg = ""
            root.statusIsError = false
            root.parkingPopupOpen = false
            indicatorGroup.visible = true
            indicatorGroup.opacity = 1
            homeSeqPrimary = -1
            homeSeqPrimarySeeded = false
            homeSeqAlt = -1
            homeSeqAltSeeded = false
            altConfig.refresh()
            if (altConfig.error.length > 0)
                root.setStatus("configError", "", 5000, true)
            if (root.overflowActive)
                root.setStatus("overflow", "", 4500, true)
            if (root.homeCellCollision)
                root.setStatus("homeCollision", "", 6000, true)
            reqShowIndicator()
            timerHideIndicator.restart()
            pollHomeSeq()
        } else {
            if (root.editMode)
                root.cancelEdit(false)
            root.statusKey = ""
            root.statusArg = ""
            root.statusIsError = false
            root.parkingPopupOpen = false
            animationHideIndicator.stop()
            timerHideIndicator.stop()
            indicatorGroup.visible = false
        }
    }
    onStatusKeyChanged: {
        if (root.statusKey.length > 0 && !root.editMode)
            reqShowIndicator()
    }

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonSKHomeClicked: {
            console.log("ALTUI_KEY skHome")
            root.prepareClose()
            root.closeRequested()
        }
        onButtonBackClicked: {
            console.log("ALTUI_KEY back")
            if (root.parkingPopupOpen) {
                root.parkingPopupOpen = false
                return
            }
            if (root.editMode) {
                if (!root.savingLayout)
                    root.cancelEdit(true)
                return
            }
            root.prepareClose()
            root.closeRequested()
        }
        onIsAtOtherAppChanged: {
            if (AppHomeModel.isAtOtherApp) {
                console.log("ALTUI_KEY otherApp")
                root.prepareClose()
                root.closeRequested()
            }
        }
        onCurrentScreenChanged: {
            if (root.visible) {
                console.log("ALTUI_KEY screen " + AppHomeModel.currentScreen)
                root.prepareClose()
                root.closeRequested()
            }
        }
        onRequestHomeByPPChanged: {
            if (AppHomeModel.requestHomeByPP) {
                console.log("ALTUI_KEY requestHomeByPP")
                root.prepareClose()
                root.closeRequested()
            }
        }
        onCurrentHomeAdvancedPageIdxChanged: {
            if (root.visible) {
                console.log("ALTUI_KEY pageIdx " + AppHomeModel.currentHomeAdvancedPageIdx)
                root.prepareClose()
                root.closeRequested()
            }
        }
        onSysPopupShowingChanged: {
            if (AppHomeModel.sysPopupShowing && root.visible) {
                console.log("ALTUI_KEY sysPopup")
                root.prepareClose()
                root.closeRequested()
            }
        }
        onDrivingRestrictionChanged: {
            if (AppHomeModel.drivingRestriction && root.editMode) {
                if (!root.savingLayout)
                    root.cancelEdit(false)
                root.parkingPopupOpen = true
            }
        }
    }

    Rectangle {
        id: parkingShade
        visible: root.parkingPopupOpen
        anchors.fill: parent
        color: ConstantModel.GENERAL_COLOR_BLACK
        opacity: ConstantModel.GENERAL_OPACITY_PERCENT_70
        z: 100
    }
    MouseArea {
        id: parkingOutside
        anchors.fill: parent
        visible: root.parkingPopupOpen
        enabled: root.parkingPopupOpen
        z: 101
        onClicked: {
            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
            root.parkingPopupOpen = false
        }
    }
    Item {
        id: parkingCard
        visible: root.parkingPopupOpen
        z: 102
        anchors.centerIn: parent
        width: Math.min(ConstantModel.APP_HOME_POPUP_WIDTH_MID, root.width - 80)
        height: ConstantModel.APP_HOME_POPUP_1LINE_HEIGHT
                + Math.max(0, Math.max(1, parkingMessageText.lineCount) - 1)
                  * ConstantModel.APP_HOME_POPUP_TEXT_LINE_SPACING
        MouseArea {
            anchors.fill: parent
        }
        QVerticalButton {
            anchors.fill: parent
            btnWidth: parkingCard.width
            btnHeight: parkingCard.height
            topImages: [defineModel.co_bg_popup_mid_t]
            middleImages: [defineModel.co_bg_popup_mid_m]
            botImages: [defineModel.co_bg_popup_mid_b]
        }
        Q_ThemeImage {
            anchors.horizontalCenter: parent.horizontalCenter
            y: 27
            themeSource: defineModel.co_ic_info
        }
        QText {
            id: parkingMessageText
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.verticalCenter: parent.verticalCenter
            anchors.verticalCenterOffset: -12
            width: parent.width - 84
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            font.pixelSize: ConstantModel.FONT_SIZE_39
            color: HomeThemeHelper.normalTextColor
            wrapMode: Text.Wrap
            lineHeightMode: Text.FixedHeight
            lineHeight: 45
            text: TranslationsModel.getDefineLocalize("STR_HOME_POP_TRY_AGAIN_PARKING_VEHICLE")
                  + AppHomeModel.textUpdate
        }
        AltUIButton {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.leftMargin: 12
            anchors.rightMargin: 12
            anchors.bottomMargin: 12
            height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
            emphasized: true
            label: TranslationsModel.getDefineLocalize("STR_HOME_OK")
                   + AppHomeModel.textUpdate
            onClicked: {
                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                root.parkingPopupOpen = false
            }
        }
    }
}
