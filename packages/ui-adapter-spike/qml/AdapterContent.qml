// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE: platform-owned tile lane for the Advanced-home content band.
// The adapter reads the registry, instantiates package tiles, and owns every
// tile's x/y/width/height/visible. Tiles carry no coordinates and never touch
// the OEM AppHomeModel or its rearrange/page models.
import QtQuick 2.0

Item {
    id: root
    clip: true

    property string registrySource: ""
    property string qmlRoot: "file:///app/share/AppHomeScreen/qml_eco3.0/"
    property int tileWidth: 306
    property int tileHeight: 249
    property int cellGap: 12
    property int maxColumns: 0
    property bool allMenusHostAvailable: false

    // Stock Advanced-home cell geometry remains the visual rhythm, but these
    // cells belong to the adapter lane, not to the OEM grid model.
    property int columns: maxColumns > 0
        ? maxColumns
        : (width >= 1800 ? 6
           : (width >= 1200 ? 4
              : Math.max(1, Math.floor((width + cellGap) / (tileWidth + cellGap)))))
    property int rows: Math.max(0, Math.floor((height + cellGap) / (tileHeight + cellGap)))
    property int capacity: columns * rows
    property int usedSlots: Math.min(registry.manifests.length, capacity)
    property int overflowCount: Math.max(0, registry.manifests.length - capacity)
    property bool hasOverflow: overflowCount > 0
    // Missing All Apps host is only a soft warning while every tile fits. If a
    // tile would overflow, placement blocks visibly instead of hiding an app.
    property bool blocked: hasOverflow && !allMenusHostAvailable
    property bool softWarning: !allMenusHostAvailable && !hasOverflow
    property var overflowEntries: {
        var list = []
        for (var i = capacity; i < registry.manifests.length; i++)
            list.push(registry.manifests[i])
        return list
    }

    property alias registry: registry
    property alias registryRevision: registry.revision
    property alias registryError: registry.error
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
        return Math.floor(index / columns) * (tileHeight + cellGap)
    }

    function delegateAt(index) {
        if (index < 0 || index >= registry.manifests.length ||
                index >= tileDelegates.length)
            return null
        return tileDelegates[index]
    }

    function tileAt(index) {
        var delegate = delegateAt(index)
        return delegate && delegate.tileItem ? delegate.tileItem : null
    }

    function generationVerifiedAt(index) {
        var delegate = delegateAt(index)
        return delegate ? delegate.generationVerified : false
    }

    function activationPendingAt(index) {
        var delegate = delegateAt(index)
        return delegate ? delegate.activationPending : true
    }

    Registry {
        id: registry
        source: root.registrySource
        qmlRoot: root.qmlRoot
        pollInterval: 120
    }

    Repeater {
        id: repeater
        model: registry.manifests

        delegate: AdapterTileDelegate {
            id: cell
            objectName: "adapterSlot" + index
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
        objectName: "placementBanner"
        visible: root.blocked || root.hasOverflow || root.softWarning
        x: root.slotX(0)
        y: root.rows > 0
           ? root.rows * root.tileHeight + (root.rows - 1) * root.cellGap + root.cellGap
           : 0
        width: Math.min(780, Math.max(0, root.width - 2 * x))
        height: 48
        radius: 6
        color: root.blocked ? "#7a2323"
             : (root.hasOverflow ? "#173a2a" : "#6b5320")
        border.color: root.blocked ? "#c65a5a"
                    : (root.hasOverflow ? "#3f8f68" : "#b08a3a")
        border.width: 2

        Text {
            anchors.fill: parent
            anchors.leftMargin: 16
            anchors.rightMargin: 16
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
            color: "#ffe3e3"
            font.pixelSize: 21
            text: root.blocked
                  ? "BLOCKED: " + root.overflowCount + " tile(s) overflow; All Apps host missing"
                  : (root.hasOverflow
                     ? root.overflowCount + " tile(s) routed to All Apps"
                     : "All Apps fallback unavailable — all " + root.usedSlots + " tiles fit")
        }
    }
}
