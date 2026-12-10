// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE: one adapter-owned tile cell.
// The host sets the cell geometry and passes the manifest entry. The loaded
// tile must declare qmlGeneration equal to the manifest's qml_generation; a
// matching URL alone is not accepted as proof of a reload.
import QtQuick 2.0

Item {
    id: root

    property var entry: null
    property int cellWidth: 306
    property int cellHeight: 249
    property bool generationVerified: false
    property bool activationPending: false
    property string loadError: ""
    property var tileItem: loader.item

    signal activated(var entry)
    signal activationRejected(var entry, string reason)

    width: cellWidth
    height: cellHeight
    z: 0

    function nonEmptyString(value) {
        return typeof value === "string" && value.length > 0
    }

    function expectedGeneration() {
        return root.entry ? root.entry.qml_generation : -1
    }

    onEntryChanged: {
        generationVerified = false
        activationPending = root.entry !== null
        loadError = ""
    }

    Loader {
        id: loader
        anchors.fill: parent
        source: root.entry ? root.entry.tileUrl : ""

        onLoaded: {
            if (!item) {
                root.activationPending = true
                root.loadError = "tile component is empty"
                return
            }
            // The manifest's title/subtitle/glyph are optional presentation
            // overrides. Only a non-empty string replaces what the packaged
            // tile declares; absent or empty fields leave the tile's own.
            if (root.nonEmptyString(root.entry.title) && item.title !== undefined)
                item.title = root.entry.title
            if (root.nonEmptyString(root.entry.subtitle) && item.subtitle !== undefined)
                item.subtitle = root.entry.subtitle
            if (root.nonEmptyString(root.entry.glyph) && item.glyph !== undefined)
                item.glyph = root.entry.glyph

            var actual = item.qmlGeneration
            root.generationVerified = (typeof actual === "number" &&
                                       root.expectedGeneration() > 0 &&
                                       actual === root.expectedGeneration())
            root.activationPending = !root.generationVerified
            item.enabled = root.generationVerified
            if (root.generationVerified && item.activated !== undefined) {
                item.activated.connect(function() {
                    root.activated(root.entry)
                })
            } else if (root.generationVerified) {
                root.generationVerified = false
                root.activationPending = true
                root.loadError = "tile QML does not expose signal activated()"
                root.activationRejected(root.entry, root.loadError)
            } else {
                root.loadError = "tile QML generation "
                    + (typeof actual === "number" ? actual : "missing")
                    + " != manifest generation " + root.expectedGeneration()
                root.activationRejected(root.entry, root.loadError)
            }
        }

        onStatusChanged: {
            if (status === Loader.Error) {
                root.generationVerified = false
                root.activationPending = true
                root.loadError = "tile QML failed to load"
                root.activationRejected(root.entry, root.loadError)
            }
        }
    }

    Rectangle {
        anchors.left: parent.left
        anchors.bottom: parent.bottom
        anchors.margins: 8
        visible: root.activationPending
        width: pendingText.width + 16
        height: 28
        radius: 4
        color: "#8a5a2a"
        z: 10

        Text {
            id: pendingText
            anchors.centerIn: parent
            text: "activation pending"
            color: "#ffe9c7"
            font.pixelSize: 16
            font.bold: true
        }
    }
}
