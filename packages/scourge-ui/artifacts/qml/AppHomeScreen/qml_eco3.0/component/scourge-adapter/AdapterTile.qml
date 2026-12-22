// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Platform-owned adapter tile cell.
// The lane sets x/y/width/height/z and passes the joined registry+layout entry.
// The loaded package tile must declare qmlGeneration equal to the manifest's
// qml_generation; a matching URL alone is not proof of a reload. A mismatched
// or missing generation shows "activation pending" and cannot open a page.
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
    property string boundKey: ""
    property var boundItem: null
    property var authoredItem: null
    property string authoredTitle: ""
    property string authoredSubtitle: ""
    property string authoredGlyph: ""
    property bool titleOverridden: false
    property bool subtitleOverridden: false
    property bool glyphOverridden: false

    signal activated(var entry)
    signal activationRejected(var entry, string reason)

    width: cellWidth
    height: cellHeight

    function expectedGeneration() {
        return root.entry ? root.entry.qml_generation : -1
    }

    function nonEmptyString(value) {
        return typeof value === "string" && value.length > 0
    }

    function connectItem() {
        if (!loader.item || root.boundItem === loader.item)
            return
        root.boundItem = loader.item
        if (loader.item.activated !== undefined)
            loader.item.activated.connect(function() {
                root.activated(root.entry)
            })
        else if (loader.item.clicked !== undefined)
            loader.item.clicked.connect(function() {
                root.activated(root.entry)
            })
    }

    function rememberAuthored(item) {
        if (root.authoredItem === item)
            return
        root.authoredItem = item
        root.authoredTitle = item.title !== undefined ? String(item.title) : ""
        root.authoredSubtitle = item.subtitle !== undefined ? String(item.subtitle) : ""
        root.authoredGlyph = item.glyph !== undefined ? String(item.glyph) : ""
        root.titleOverridden = false
        root.subtitleOverridden = false
        root.glyphOverridden = false
    }

    function applyEntry() {
        if (!loader.item || !root.entry)
            return
        var item = loader.item
        rememberAuthored(item)
        // title/subtitle/glyph are optional presentation overrides: only a
        // non-empty manifest string replaces what the packaged tile declares,
        // and a previously applied override reverts to the authored value
        // when a same-key metadata update omits it again.
        if (item.title !== undefined) {
            if (root.nonEmptyString(root.entry.title)) {
                item.title = root.entry.title
                root.titleOverridden = true
            } else if (root.titleOverridden) {
                item.title = root.authoredTitle
                root.titleOverridden = false
            }
        }
        if (item.subtitle !== undefined) {
            if (root.nonEmptyString(root.entry.subtitle)) {
                item.subtitle = root.entry.subtitle
                root.subtitleOverridden = true
            } else if (root.subtitleOverridden) {
                item.subtitle = root.authoredSubtitle
                root.subtitleOverridden = false
            }
        }
        if (item.glyph !== undefined) {
            if (root.nonEmptyString(root.entry.glyph)) {
                item.glyph = root.entry.glyph
                root.glyphOverridden = true
            } else if (root.glyphOverridden) {
                item.glyph = root.authoredGlyph
                root.glyphOverridden = false
            }
        }
        if (item.icon !== undefined)
            item.icon = root.entry.icon
        if (item.entry !== undefined)
            item.entry = root.entry

        var actual = item.qmlGeneration
        root.generationVerified = (typeof actual === "number" &&
                                   root.expectedGeneration() > 0 &&
                                   actual === root.expectedGeneration())
        root.activationPending = !root.generationVerified
        item.enabled = root.generationVerified
        if (!root.generationVerified) {
            root.loadError = "tile QML generation "
                + (typeof actual === "number" ? actual : "missing")
                + " != manifest generation " + root.expectedGeneration()
            root.activationRejected(root.entry, root.loadError)
            return
        }
        if (item.activated === undefined && item.clicked === undefined) {
            root.generationVerified = false
            root.activationPending = true
            root.loadError = "tile QML exposes neither activated() nor clicked()"
            root.activationRejected(root.entry, root.loadError)
            return
        }
        root.loadError = ""
    }

    onEntryChanged: {
        generationVerified = false
        activationPending = root.entry !== null
        loadError = ""
        // Never let a click reach the previous tile while the new entry (or
        // generation) is still loading.
        if (loader.item)
            loader.item.enabled = false
        // Same key: metadata or generation changed while the component stayed
        // loaded. Re-apply without forcing a reload; a generation bump changes
        // the URL and the Loader reloads on its own.
        if (!root.entry || !loader.item)
            return
        if (root.boundKey === root.entry.key) {
            applyEntry()
        } else if (String(loader.source) === String(root.entry.tileUrl)) {
            // Two entries may share the same component; no reload will fire.
            root.boundKey = root.entry.key
            connectItem()
            applyEntry()
        }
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
            root.boundKey = root.entry ? root.entry.key : ""
            connectItem()
            applyEntry()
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
        objectName: "adapterPendingBadge"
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
