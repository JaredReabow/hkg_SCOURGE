// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE: adapter-owned All Apps overflow lane.
// This is deliberately not the OEM All Menus page: it receives the entries the
// Advanced lane could not place and uses the same adapter-owned tile delegate.
import QtQuick 2.0

Item {
    id: root
    clip: true

    property var entries: []
    property int tileWidth: 306
    property int tileHeight: 249
    property int cellGap: 12
    property int headerHeight: 54

    property int columns: width >= 1800 ? 6
                                   : (width >= 1200 ? 4
                                      : Math.max(1, Math.floor((width + cellGap) /
                                                               (tileWidth + cellGap))))
    property int rows: Math.max(0, Math.floor((height - headerHeight + cellGap) /
                                              (tileHeight + cellGap)))
    property int capacity: columns * rows
    property int overflowCount: Math.max(0, entries.length - capacity)
    property bool blocked: overflowCount > 0
    property var tileDelegates: []

    signal tileActivated(var entry)

    function leftMargin() {
        var rowWidth = columns * tileWidth + Math.max(0, columns - 1) * cellGap
        return Math.max(0, Math.round((width - rowWidth) / 2))
    }

    function slotX(index) {
        return leftMargin() + (index % columns) * (tileWidth + cellGap)
    }

    function slotY(index) {
        return headerHeight + Math.floor(index / columns) * (tileHeight + cellGap)
    }

    function delegateAt(index) {
        if (index < 0 || index >= entries.length || index >= tileDelegates.length)
            return null
        return tileDelegates[index]
    }

    function tileAt(index) {
        var delegate = delegateAt(index)
        return delegate && delegate.tileItem ? delegate.tileItem : null
    }

    Rectangle {
        x: 0
        y: 0
        width: parent.width
        height: root.headerHeight
        color: "#152027"

        Text {
            x: 24
            anchors.verticalCenter: parent.verticalCenter
            text: "All Apps · adapter overflow lane"
            color: "#7fd7ea"
            font.pixelSize: 27
            font.bold: true
        }

        Text {
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            text: root.entries.length + " tile(s)"
            color: "#9fb3c8"
            font.pixelSize: 21
        }
    }

    Repeater {
        id: repeater
        model: root.entries

        delegate: AdapterTileDelegate {
            id: cell
            objectName: "allMenusSlot" + index
            x: root.slotX(index)
            y: root.slotY(index)
            width: root.tileWidth
            height: root.tileHeight
            visible: index < root.capacity
            entry: modelData
            cellWidth: root.tileWidth
            cellHeight: root.tileHeight

            Component.onCompleted: root.tileDelegates[index] = cell
            onActivated: function(entry) { root.tileActivated(entry) }
        }
    }

    Rectangle {
        visible: root.blocked
        x: root.slotX(0)
        y: root.headerHeight + root.rows * (root.tileHeight + root.cellGap)
        width: Math.min(780, Math.max(0, root.width - 2 * x))
        height: 44
        radius: 6
        color: "#7a2323"
        border.color: "#c65a5a"
        border.width: 2

        Text {
            anchors.fill: parent
            anchors.leftMargin: 16
            verticalAlignment: Text.AlignVCenter
            color: "#ffe3e3"
            font.pixelSize: 21
            text: "BLOCKED: All Apps lane capacity exceeded by "
                  + root.overflowCount + " tile(s)"
        }
    }
}
